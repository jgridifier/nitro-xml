// SPDX-License-Identifier: MIT
//! Live xlsx edit session: `XlsxHost` + history + chrome command dispatch (#69).
//!
//! TODO(#62): crash recovery replays a loader op journal into a fresh worker.
//! This session does not write that journal.

use nitro_xml_opc::edit::{
    ChangeKind, CommandRegistry, EditError, EditHistory, EditHost, EditScope, EditSession,
    HistoryEntry,
};
use serde_json::Value;
use std::sync::Mutex;
use std::time::Duration;

use crate::address::{format_address, format_range};
use crate::edit::autosize;
use crate::edit::borders::Ink;
use crate::edit::painter::{self, FormatClip};
use crate::edit::{
    fill_area, register_border_commands, register_cell_commands, register_cf_commands,
    register_chart_commands, register_dv_commands, register_error_fix_commands,
    register_fill_commands, register_filter_commands, register_link_commands,
    register_merge_commands, register_move_cells_commands, register_name_commands,
    register_note_commands, register_page_layout_commands, register_painter_commands,
    register_paste_cells_commands, register_replace_commands, register_shift_cells_commands,
    register_shift_commands, register_sort_commands, register_structure_commands,
    register_table_commands, XlsxHost,
};
use crate::find::{find_cells, replace_text, FindSpec, LookIn};
use crate::formula_translate::translate_formula;
use crate::model::{CellAddress, CellRange};
use crate::validation::{self, Verdict};
use crate::view::sheets_ref::AllSheetsRef;
use crate::write::save_xlsx;

use super::cell_editor::CellEditor;
use super::color_pick;
use super::commands::{
    map_chrome_command, MappedCommand, SelectionTarget, BORDERS_BUTTON, BORDER_COMMANDS,
};
use super::formula_bar::FormulaBarView;
use super::input_text::cell_input_text;
use super::session_calc::{
    needs_open_calc, needs_open_calc_before_paint, SessionCalculator, StepMode, WarmProgress,
};

/// Most cells one Ctrl+Enter enters into (`commit_edit_into`).
pub const ENTER_INTO_CELLS_CAP: u64 = 100_000;

/// Format Painter button: copy the selection's formatting (the painter then arms itself).
const FORMAT_COPY_ID: &str = "home.format-painter";
/// Ctrl+Shift+C: the same copy.
const FORMAT_COPY_SHORTCUT_ID: &str = "home.format-copy";
/// Paint the copied formatting over the selection (the painter's click, Ctrl+Shift+V).
pub const FORMAT_PASTE_ID: &str = "home.format-paste";
/// Calculate Now (F9): recalculate the volatile formulas (`NOW`, `TODAY`) and anything left uncalculated.
pub const CALCULATE_NOW_ID: &str = "formulas.calculate-now";

/// What a Replace did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplaceReport {
    /// Occurrences replaced (a cell with two matches counts two).
    pub replacements: usize,
    /// Formula cells whose shown value matched but that Values mode leaves alone.
    pub skipped_formulas: usize,
    /// The cells written, as `(sheet, row, col)`.
    pub changed: Vec<(u32, u32, u32)>,
}

/// Result of a ribbon, shortcut, or headless chrome command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChromeEffect {
    Applied { structure: bool },
    Save,
    Unmapped,
}

/// What an undo or redo put back, so a viewer re-reads just that (see [`EditorSession::restored_scope`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoredScope {
    /// A sheet's view or page settings: gridlines, headings, formulas, freeze panes, zoom, page setup.
    Settings { sheet: u32 },
    /// A sheet's column widths, row heights, hidden rows and columns and default sizes. Hiding rows can change
    /// what SUBTOTAL and AGGREGATE return, so formula values may have changed unless `values_unchanged`.
    Layout { sheet: u32, values_unchanged: bool },
    /// Cells of one sheet in `ranges`, and the sizes an entry changed; recalculation may have changed
    /// formula values on any sheet.
    Cells { sheet: u32, ranges: Vec<String> },
}

/// Open workbook plus the formula-bar buffer.
pub struct EditorSession {
    session: EditSession<XlsxHost, EditHistory>,
    registry: CommandRegistry,
    cell: CellEditor,
    // Box keeps the unopened session small; Mutex preserves Sync for the Python host.
    calculator: Option<Box<Mutex<SessionCalculator>>>,
    /// The host calls [`Self::warm_calc`] on idle ticks, so an edit may leave the engine build to
    /// them instead of finishing it first.
    driven: bool,
    /// Pen colour object (`{rgb}` or `{theme, tint?}`) the Borders presets draw with; `None` is automatic
    /// (Excel's Borders > Line Color).
    border_color: Option<Value>,
    /// Line style (one of the file format's) that replaces the plain thin line of later Borders presets;
    /// `None` is Excel's default thin line (Borders > Line Style).
    border_line_style: Option<String>,
    /// Last Borders preset applied: what a click on the Borders button itself repeats.
    last_border: Option<&'static str>,
    /// Formatting copied by Format Painter, painted by `home.format-paste`.
    format_clip: Option<FormatClip>,
    /// Cells the last Format Painter paint wrote (the viewer re-reads them).
    last_paint: Option<CellRange>,
    /// The last command F4 (Repeat) can run again on a new selection: a format, an insert or delete of
    /// rows or columns, or a Format Painter paste.
    last_repeat: Option<String>,
    /// What the last undo or redo put back, when the viewer can re-read just that (see [`Self::restored_scope`]).
    restored: Option<RestoredScope>,
    /// See [`Self::take_followed`].
    followed: bool,
}

/// Command id of Excel's Repeat (F4 outside editing; inside a formula F4 cycles a reference instead).
pub const REPEAT_ID: &str = "edit.repeat";

/// Whether F4 can run `id` again: the format commands (font, fill and font colour, borders, alignment, number
/// format, Format Cells), insert and delete of rows or columns, and a Format Painter paste. Everything else
/// (a dialog's OK, sort, fill, undo, selection) is not repeatable, and F4 then does nothing.
fn is_repeatable(id: &str) -> bool {
    const EXACT: &[&str] = &[
        "home.bold",
        "home.italic",
        "home.underline",
        "home.underline-double",
        "home.strikethrough",
        "home.grow-font",
        "home.shrink-font",
        "home.wrap-text",
        "home.align-top",
        "home.align-middle",
        "home.align-bottom",
        "home.align-left",
        "home.align-center",
        "home.align-right",
        "home.indent-increase",
        "home.indent-decrease",
        "home.accounting",
        "home.percent",
        "home.comma",
        "home.decimal-increase",
        "home.decimal-decrease",
        "home.format-general",
        "home.format-currency",
        "home.format-percent",
        "home.format-scientific",
        "home.format-date",
        "home.format-time",
        "home.format-number",
        "cells.insert-rows",
        "cells.delete-rows",
        "cells.insert-columns",
        "cells.delete-columns",
        FORMAT_PASTE_ID,
    ];
    EXACT.contains(&id)
        || BORDER_COMMANDS.contains(&id)
        || id.starts_with(super::commands::NUMBER_FORMAT_PREFIX)
        || super::commands::orientation_pick(id).is_some()
        || id.starts_with(super::commands::FORMAT_APPLY_PREFIX)
        || color_pick::split_color_id(id).is_some()
        || super::font_pick::split_font_id(id).is_some()
}

/// Every op the live session can run.
pub(crate) fn editor_registry() -> CommandRegistry {
    let mut registry = CommandRegistry::new();
    register_cell_commands(&mut registry);
    register_border_commands(&mut registry);
    register_fill_commands(&mut registry);
    register_filter_commands(&mut registry);
    register_cf_commands(&mut registry);
    register_dv_commands(&mut registry);
    register_sort_commands(&mut registry);
    register_structure_commands(&mut registry);
    register_shift_commands(&mut registry);
    register_shift_cells_commands(&mut registry);
    register_move_cells_commands(&mut registry);
    register_note_commands(&mut registry);
    crate::edit::register_comment_commands(&mut registry);
    register_merge_commands(&mut registry);
    register_replace_commands(&mut registry);
    register_chart_commands(&mut registry);
    register_painter_commands(&mut registry);
    register_paste_cells_commands(&mut registry);
    register_name_commands(&mut registry);
    register_page_layout_commands(&mut registry);
    register_link_commands(&mut registry);
    register_table_commands(&mut registry);
    register_error_fix_commands(&mut registry);
    crate::edit::register_data_tool_commands(&mut registry);
    crate::edit::register_flash_fill_command(&mut registry);
    crate::edit::register_subtotal_command(&mut registry);
    crate::edit::register_outline_commands(&mut registry);
    crate::edit::register_protection_commands(&mut registry);
    crate::edit::register_sparkline_commands(&mut registry);
    crate::edit::register_pivot_commands(&mut registry);
    crate::edit::register_slicer_commands(&mut registry);
    registry
}

impl EditorSession {
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        let host = XlsxHost::open(bytes)?;
        Ok(Self::from_host(host))
    }

    pub fn from_host(host: XlsxHost) -> Self {
        let now = needs_open_calc(&host);
        Self::from_host_with(host, now)
    }

    /// As [`Self::from_host`], but a formula that only reads the clock (`NOW`, `TODAY`) keeps its cached value
    /// for now: a long calculation is not on the way to the first paint, the load report or a scroll. The values
    /// of those formulas and of what depends on them are replaced by today's when the background build of the
    /// engine ([`Self::warm_calc`]) is done, by the first calculation an edit needs before that, or by Calculate
    /// Now, whichever comes first (Excel recalculates volatile cells on open too).
    pub fn from_host_clock_later(host: XlsxHost) -> Self {
        let now = needs_open_calc_before_paint(&host);
        Self::from_host_with(host, now)
    }

    fn from_host_with(host: XlsxHost, calculate_now: bool) -> Self {
        let mut host = host;
        // #680: a formula without a cached value (openpyxl output) must show its computed
        // value from open, not only after the first edit recalculates — otherwise the grid
        // the editor paints goes blank the moment editing starts. Nothing is marked dirty,
        // so an unedited save still returns the original bytes (#68).
        if calculate_now {
            let mut calc = SessionCalculator::from_host(&host);
            calc.calculate_on_open(&mut host);
        }
        Self {
            session: EditSession::new(host, EditHistory::new()),
            registry: editor_registry(),
            cell: CellEditor::default(),
            calculator: None,
            driven: false,
            border_color: None,
            border_line_style: None,
            last_border: None,
            format_clip: None,
            last_paint: None,
            last_repeat: None,
            restored: None,
            followed: false,
        }
    }

    /// Build the calculation engine in the background, `budget` at a time, so the first edit
    /// does not pay for it. Does nothing for a workbook without formulas (the engine is built
    /// when an edit first needs it).
    pub fn warm_calc(&mut self, budget: Duration) -> WarmProgress {
        self.driven = true;
        let deadline_ms = crate::clock::now_ms() + budget.as_secs_f64() * 1000.0;
        if self.calculator.is_none() {
            let has_formulas = self
                .session
                .host
                .sheets
                .iter()
                .any(|sheet| sheet.cells.iter().any(|cell| cell.formula.is_some()));
            if !has_formulas {
                return WarmProgress::Ready;
            }
            self.calculator = Some(Box::new(Mutex::new(SessionCalculator::begin(
                &self.session.host,
            ))));
        }
        if let Some(calc) = self.calculator.as_mut() {
            let calc = calc.get_mut().expect("calculator lock");
            if let WarmProgress::Working(percent) = calc.warm_step(&self.session.host, budget) {
                // The engine is nine tenths of the work; the stale-mark table is the rest.
                return WarmProgress::Working((u32::from(percent) * 9 / 10) as u8);
            }
        }
        if !self.session.host.warm_stale_table(deadline_ms) {
            return WarmProgress::Working(95);
        }
        let applied = self.apply_deferred();
        // The engine is built and holds the file's values: the clock formulas take today's, on that engine.
        let clock = match self.calculator.as_mut() {
            Some(calc) => calc
                .get_mut()
                .expect("calculator lock")
                .settle_clock(&mut self.session.host),
            None => false,
        };
        if clock {
            self.session.host.refresh_charts();
        }
        if applied || clock {
            WarmProgress::Applied
        } else {
            WarmProgress::Ready
        }
    }

    /// Calculate Now: every volatile formula takes the current time, and edits the engine has not
    /// taken yet are calculated. No undo step, as in Excel.
    pub fn calculate_now(&mut self) {
        self.flush_deferred();
        let calc = self.calculator.get_or_insert_with(|| {
            Box::new(Mutex::new(SessionCalculator::begin(&self.session.host)))
        });
        calc.get_mut()
            .expect("calculator lock")
            .now(&mut self.session.host, false);
        self.session.host.refresh_charts();
    }

    /// Goal Seek (What-If Analysis): the value the cell `input` needs for the formula in `goal` to give `target`.
    /// Nothing is written; the caller enters the answer if the person keeps it.
    pub fn goal_seek(
        &mut self,
        sheet: u32,
        goal: CellAddress,
        target: f64,
        input: CellAddress,
    ) -> Result<crate::formula::goal_seek::Found, EditError> {
        let refuse = |code: &'static str, message: &str| Err(EditError::refused(code, message));
        let ws = self
            .session
            .host
            .sheet(sheet)
            .map_err(|message| EditError::Other { message })?;
        let cell = |at: CellAddress| ws.find_cell_pos(at.row, at.col).map(|i| &ws.cells[i]);
        if cell(goal).is_none_or(|c| c.formula.is_none()) {
            return refuse("goal_seek_formula", "Cell must contain a formula.");
        }
        if cell(input).is_some_and(|c| {
            c.formula.is_some()
                || !matches!(
                    c.value,
                    crate::model::DumpCellValue::Null
                        | crate::model::DumpCellValue::Number(_)
                        | crate::model::DumpCellValue::NumberRaw(_)
                )
        }) {
            return refuse("goal_seek_input", "Cell must contain a value.");
        }
        crate::edit::cells::refuse_in_pivot(&self.session.host, sheet, input.row, input.col)?;
        crate::edit::protection::refuse_locked_cell(
            &self.session.host,
            sheet,
            input.row,
            input.col,
        )?;
        self.flush_deferred();
        let calc = self.calculator.get_or_insert_with(|| {
            Box::new(Mutex::new(SessionCalculator::begin(&self.session.host)))
        });
        let calc = calc.get_mut().expect("calculator lock");
        calc.finish_warm(&self.session.host);
        self.session.host.finish_stale_table();
        if !calc.values_current() {
            calc.now(&mut self.session.host, false);
        }
        calc.goal_seek(sheet, goal, target, input).ok_or_else(|| {
            EditError::refused(
                "goal_seek_value",
                "The formula gives an error or text, not a number, so there is nothing to seek from.",
            )
        })
    }

    /// Finish the engine build now, and calculate the edits taken during it. For what restores
    /// an earlier workbook (undo, redo), which needs the stale marks and values of those edits.
    fn flush_deferred(&mut self) {
        let Some(calc) = self.calculator.as_mut() else {
            return;
        };
        let calc = calc.get_mut().expect("calculator lock");
        if !calc.has_pending() {
            return;
        }
        calc.finish_warm(&self.session.host);
        self.session.host.finish_stale_table();
        self.apply_deferred();
    }

    /// Calculate the edits taken while the engine was being built. True when there were any.
    fn apply_deferred(&mut self) -> bool {
        let Some(calc) = self.calculator.as_mut() else {
            return false;
        };
        let calc = calc.get_mut().expect("calculator lock");
        let pending = calc.take_pending();
        if pending.is_empty() {
            return false;
        }
        let edited: Vec<(u32, u32, u32)> = pending
            .iter()
            .map(|cell| (cell.sheet, cell.row, cell.col))
            .collect();
        self.session.host.settle_deferred_stale(&edited);
        calc.after_external(&mut self.session.host, false, &pending);
        self.session.host.refresh_charts();
        true
    }

    /// Whether edits are waiting for the engine build to finish.
    pub fn calc_pending(&self) -> bool {
        self.calculator
            .as_ref()
            .is_some_and(|calc| calc.lock().expect("calculator lock").is_warming())
    }

    pub fn host(&self) -> &XlsxHost {
        &self.session.host
    }

    pub fn host_mut(&mut self) -> &mut XlsxHost {
        &mut self.session.host
    }

    /// Names the document state the undo history is at, with persisted settings (see `EditHistory::stamp`).
    pub fn history_stamp(&self) -> f64 {
        self.session.history.stamp()
    }

    /// How many undo steps are done and how many undone ones wait for a redo: the shape of the history, which
    /// (unlike `history_stamp`) does not move for changes a save writes that are not undo steps.
    pub fn history_shape(&self) -> (usize, usize) {
        (
            self.session.history.done().len(),
            self.session.history.undone().len(),
        )
    }

    /// The Undo and Redo lists in Excel's words, each newest first (the next Undo or Redo is the first entry).
    /// A step whose label has no name is an error, never an id on screen.
    pub fn history_labels(&self) -> Result<(Vec<String>, Vec<String>), EditError> {
        let history = &self.session.history;
        let name = |stored: &str| {
            super::undo_names::display_label(stored).ok_or_else(|| EditError::Other {
                message: format!("the undo step `{stored}` has no name for the history list"),
            })
        };
        Ok((
            history.done_labels().map(name).collect::<Result<_, _>>()?,
            history
                .undone_labels()
                .map(name)
                .collect::<Result<_, _>>()?,
        ))
    }

    /// A change a save writes that is not an undo step (see `EditHistory::note_persisted_change`).
    pub fn note_persisted_change(&mut self) {
        self.session.history.note_persisted_change();
    }

    pub fn cell(&self) -> &CellEditor {
        &self.cell
    }

    pub fn cell_mut(&mut self) -> &mut CellEditor {
        &mut self.cell
    }

    /// Formula cells whose shown value is a leftover, for the grid's corner mark. The host's stale set
    /// also says which formulas a save must flag for recalculation on open (#68); that set is kept
    /// whether or not the engine has since calculated them. A formula the engine has calculated
    /// (typed, edited, or reading an edited cell) shows its current value, so the mark is only for
    /// values nothing has recalculated: calculation off or manual, or an edit still waiting on the
    /// engine build (#1192).
    pub fn stale_cells(&self, sheet: u32) -> Vec<(u32, u32)> {
        let current = self
            .calculator
            .as_ref()
            .is_some_and(|calc| calc.lock().expect("calculator lock").values_current());
        if current {
            Vec::new()
        } else {
            self.session.host.stale_cells(sheet)
        }
    }

    pub fn input_text(&self, sheet: u32, row: u32, col: u32) -> String {
        let Ok(ws) = self.session.host.sheet(sheet) else {
            return String::new();
        };
        cell_input_text(&self.session.host.workbook, ws, row, col)
    }

    /// A cell's text for a person: as [`Self::input_text`], with a table's formulas in Excel's short form (`[@Price]`).
    /// Typed back, it is the same formula.
    pub fn shown_text(&self, sheet: u32, row: u32, col: u32) -> String {
        let text = self.input_text(sheet, row, col);
        let Some(formula) = text.strip_prefix('=').filter(|f| f.contains('[')) else {
            return text;
        };
        let home = (self.session.host.sheet(sheet).ok())
            .and_then(|ws| crate::table::table_at(ws, row, col))
            .map(|t| t.display_name.as_str());
        crate::edit::table_refs::shown(formula, home).map_or(text.clone(), |f| format!("={f}"))
    }

    /// Whether the formula bar and Evaluate Formula keep a cell's formula from view (Format Cells > Protection > Hidden
    /// on a protected sheet).
    pub fn hides_formula(&self, sheet: u32, row: u32, col: u32) -> bool {
        let host = &self.session.host;
        host.sheet(sheet)
            .is_ok_and(|ws| crate::edit::protection::hides_formula(&host.workbook, ws, row, col))
    }

    /// The defined name a sole selection is exactly (what the Name Box shows instead of its address).
    fn defined_name_of(&self, target: &SelectionTarget, address: &str) -> Option<String> {
        if !target.extra_ranges.is_empty() {
            return None;
        }
        let range = crate::address::parse_range(address)?;
        let host = &self.session.host;
        let sheets: Vec<String> = host.sheets.iter().map(|s| s.name.clone()).collect();
        // The loader lifts a sheet's Print_Area out of the names into its page setup.
        let print_area = host
            .workbook
            .sheets
            .get(target.sheet as usize)
            .and_then(|s| s.page_setup.as_ref())
            .and_then(|p| p.print_area.as_ref());
        crate::names::name_for_range(
            &sheets,
            &host.workbook.defined_names,
            target.sheet,
            &range,
            print_area,
        )
    }

    pub fn formula_bar(&self, target: &SelectionTarget, read_only: bool) -> FormulaBarView {
        let (text, caret, editing) = if self.cell.is_editing() {
            (self.cell.text().to_owned(), self.cell.focus(), true)
        } else {
            let text = if self.hides_formula(target.sheet, target.row, target.col) {
                String::new()
            } else {
                self.shown_text(target.sheet, target.row, target.col)
            };
            (text, 0, false)
        };
        let active = format_address(&CellAddress {
            row: target.row,
            col: target.col,
        });
        let name = if target.range.is_empty() {
            active.clone()
        } else {
            target.range.clone()
        };
        let sheets = &self.session.host.workbook.sheets;
        FormulaBarView {
            read_only,
            sheet: sheets
                .get(target.sheet as usize)
                .map(|s| s.name.clone())
                .unwrap_or_default(),
            defined_name: self.defined_name_of(target, &name),
            name,
            active,
            text,
            caret,
            editing,
            mode: self.cell.mode(),
            expanded: self.cell.expanded(),
        }
    }

    pub fn save(&self, original: &[u8]) -> Result<Vec<u8>, String> {
        save_xlsx(&self.session.host, original)
    }

    /// [`Self::save`] after finishing the engine build and calculating the edits taken during it,
    /// as Excel calculates before it saves: the cached values written are current, not stale
    /// values for a reader to recalculate. The host's idle ticks drive the build ahead of this
    /// (and show its progress); this finishes whatever is left.
    pub fn save_settled(&mut self, original: &[u8]) -> Result<Vec<u8>, String> {
        self.flush_deferred();
        self.save(original)
    }

    /// Ribbon, shortcut, and headless chrome ids. A repeatable command that was applied becomes what F4 repeats.
    pub fn dispatch_chrome(
        &mut self,
        id: &str,
        target: &SelectionTarget,
    ) -> Result<ChromeEffect, EditError> {
        let effect = self.dispatch_chrome_now(id, target)?;
        if matches!(effect, ChromeEffect::Applied { .. }) {
            // The Borders button repeats as the preset it drew.
            let ran = if id == BORDERS_BUTTON {
                self.last_border
            } else {
                Some(id)
            };
            // Excel repeats the last action: one that cannot be repeated (undo, a sort, a fill) leaves F4 with nothing.
            self.last_repeat = ran.filter(|ran| is_repeatable(ran)).map(str::to_owned);
        }
        Ok(effect)
    }

    /// The command F4 runs again, when there is one.
    pub fn repeat_command(&self) -> Option<&str> {
        self.last_repeat.as_deref()
    }

    fn dispatch_chrome_now(
        &mut self,
        id: &str,
        target: &SelectionTarget,
    ) -> Result<ChromeEffect, EditError> {
        if self.cell.is_editing() && !matches!(id, "edit.undo" | "edit.redo" | "file.save") {
            self.commit_edit()?;
        }
        if self.begin_autosum_edit(id, target)? {
            return Ok(ChromeEffect::Unmapped);
        }
        // Line Color and Line Style only set the pen for later presets; they edit nothing and take no undo step.
        // A bad value is refused and leaves the pen as it was.
        if let Some(value) = color_pick::split_border_color_id(id) {
            self.border_color = color_pick::border_color_choice(value)
                .map_err(|message| EditError::Other { message })?;
            return Ok(ChromeEffect::Unmapped);
        }
        if let Some(style) = color_pick::split_border_line_style_id(id) {
            Ink::new(None, Some(style))?;
            self.border_line_style = Some(style.to_owned());
            return Ok(ChromeEffect::Unmapped);
        }
        // The Borders button itself repeats the last preset used (Excel starts at Bottom Border).
        let id = if id == BORDERS_BUTTON {
            self.last_border.unwrap_or("home.border-bottom")
        } else {
            id
        };
        if let Some(known) = BORDER_COMMANDS.iter().find(|c| **c == id) {
            self.last_border = Some(known);
        }
        match id {
            FORMAT_COPY_ID | FORMAT_COPY_SHORTCUT_ID => {
                self.copy_format(target)?;
                return Ok(ChromeEffect::Unmapped);
            }
            FORMAT_PASTE_ID => return self.paste_format(target),
            CALCULATE_NOW_ID => {
                self.calculate_now();
                return Ok(ChromeEffect::Applied { structure: false });
            }
            _ => {}
        }
        match map_chrome_command(id, target, &self.session.host) {
            MappedCommand::Save => Ok(ChromeEffect::Save),
            MappedCommand::Undo => {
                let restored = self
                    .session
                    .history
                    .done()
                    .last()
                    .and_then(restored_scope_of);
                let step = self
                    .session
                    .history
                    .done()
                    .last()
                    .map(crate::edit::editor_step_from_history);
                self.flush_deferred();
                self.session.undo()?;
                if let (Some(calc), Some(step)) = (&mut self.calculator, step) {
                    calc.get_mut().expect("calculator lock").after_step(
                        &mut self.session.host,
                        &step,
                        StepMode::Undo,
                    );
                }
                self.cell.cancel();
                let structure = restored.is_none();
                if !matches!(
                    restored,
                    Some(RestoredScope::Settings { .. } | RestoredScope::Layout { .. })
                ) {
                    // Gridlines, headings, freeze panes, zoom, page setup or sizes change no cell, chart or
                    // formula; anything else may have.
                    self.session.host.restale_after_restore();
                    self.session.host.refresh_charts();
                }
                self.restored = restored;
                Ok(ChromeEffect::Applied { structure })
            }
            MappedCommand::Redo => {
                let restored = self
                    .session
                    .history
                    .undone()
                    .last()
                    .and_then(restored_scope_of);
                let step = self
                    .session
                    .history
                    .undone()
                    .last()
                    .map(crate::edit::editor_step_from_history);
                self.flush_deferred();
                self.session.redo()?;
                if let (Some(calc), Some(step)) = (&mut self.calculator, step) {
                    calc.get_mut().expect("calculator lock").after_step(
                        &mut self.session.host,
                        &step,
                        StepMode::Redo,
                    );
                }
                self.cell.cancel();
                let structure = restored.is_none();
                if !matches!(
                    restored,
                    Some(RestoredScope::Settings { .. } | RestoredScope::Layout { .. })
                ) {
                    // Gridlines, headings, freeze panes, zoom, page setup or sizes change no cell, chart or
                    // formula; anything else may have.
                    self.session.host.restale_after_restore();
                    self.session.host.refresh_charts();
                }
                self.restored = restored;
                Ok(ChromeEffect::Applied { structure })
            }
            MappedCommand::Refused(e) => Err(e),
            MappedCommand::Unmapped => Ok(ChromeEffect::Unmapped),
            MappedCommand::Op {
                id: op,
                args,
                structure,
                label,
            } => {
                let mut args = args;
                if op == "applyBorders" {
                    if let Some(obj) = args.as_object_mut() {
                        if let Some(color) = &self.border_color {
                            obj.insert("color".into(), color.clone());
                        }
                        if let Some(style) = &self.border_line_style {
                            obj.insert("style".into(), Value::String(style.clone()));
                        }
                    }
                }
                self.apply_op(op, args, label, structure)?;
                Ok(ChromeEffect::Applied { structure })
            }
        }
    }

    /// Format Painter: snapshot the formatting under the selection. A refused copy leaves the
    /// previous snapshot alone.
    fn copy_format(&mut self, target: &SelectionTarget) -> Result<(), EditError> {
        self.refuse_chart_sheet(target.sheet)?;
        let range = target_range(target)?;
        self.format_clip = Some(painter::capture(&self.session.host, target.sheet, &range)?);
        Ok(())
    }

    /// Format Painter: paint the snapshot over the selection as one undo step.
    fn paste_format(&mut self, target: &SelectionTarget) -> Result<ChromeEffect, EditError> {
        let Some(clip) = self.format_clip.as_ref() else {
            return Err(EditError::refused(
                "painter_nothing_copied",
                "Copy formatting first: select the cells to copy from, then click Format Painter.",
            ));
        };
        // A click inside a merged range paints the whole range: resolve it before sizing the paint.
        let range =
            painter::resolve_target(&self.session.host, target.sheet, &target_range(target)?)?;
        let args = serde_json::json!({
            "sheet": target.sheet,
            "range": format_range(&range),
            "clip": clip.to_json(),
        });
        let extent = painter::extent_of(clip, &range)?;
        self.apply_op("paintFormat", args, "Format Painter", false)?;
        self.last_paint = Some(extent);
        Ok(ChromeEffect::Applied { structure: false })
    }

    /// What the last `edit.undo` or `edit.redo` put back, when it was only a sheet's settings, its sizes or some
    /// of its cells; `None` when the viewer must re-read the workbook (the command then reports `structure`).
    /// The viewer re-reads just that instead of copying the grid.
    pub fn restored_scope(&self) -> Option<&RestoredScope> {
        self.restored.as_ref()
    }

    /// The cells the last Format Painter paint wrote.
    pub fn last_paint(&self) -> Option<&CellRange> {
        self.last_paint.as_ref()
    }

    /// Find & Replace's write: replace the matches of `spec` (all of them, or only the one at `only`)
    /// with `with`, as ONE undo step. Nothing changed means no undo step at all.
    ///
    /// In Values mode formula cells are found but not replaced (their displayed result is not
    /// something to type over); in Formulas mode the formula text is edited and re-parsed.
    pub fn replace_matches(
        &mut self,
        spec: &FindSpec,
        with: &str,
        only: Option<(u32, u32, u32)>,
    ) -> Result<ReplaceReport, EditError> {
        let host = &self.session.host;
        let hits = find_cells(&host.workbook, AllSheetsRef::Dense(&host.sheets), spec);
        let mut cells = Vec::new();
        let mut report = ReplaceReport::default();
        for hit in hits {
            if only.is_some_and(|o| o != (hit.sheet, hit.row, hit.col)) {
                continue;
            }
            if spec.look_in == LookIn::Values && hit.is_formula {
                report.skipped_formulas += 1;
                continue;
            }
            let Some((text, n)) = replace_text(&hit.text, spec, with) else {
                continue;
            };
            report.replacements += n;
            cells.push(serde_json::json!({
                "sheet": hit.sheet, "row": hit.row, "col": hit.col, "text": text,
            }));
            report.changed.push((hit.sheet, hit.row, hit.col));
        }
        if cells.is_empty() {
            return Ok(report);
        }
        self.apply_op(
            "replaceCells",
            serde_json::json!({ "cells": cells }),
            "replaceCells",
            false,
        )?;
        Ok(report)
    }

    /// The cells of the selection that error checking flags, in row-major order: those of every range of `target`
    /// that sit in a stored cell of its sheet.
    pub fn error_findings(
        &self,
        target: &SelectionTarget,
    ) -> Result<Vec<(u32, u32, crate::error_check::Finding)>, EditError> {
        let sheet = self
            .session
            .host
            .sheet(target.sheet)
            .map_err(|message| EditError::Other { message })?;
        let mut ranges = Vec::new();
        for text in std::iter::once(&target.range).chain(&target.extra_ranges) {
            ranges.push(crate::address::parse_range(text).ok_or_else(|| {
                EditError::refused(
                    "error_check_bad_selection",
                    format!("`{text}` is not a cell range"),
                )
            })?);
        }
        let get = |r: u32, c: u32| sheet.find_cell_pos(r, c).and_then(|i| sheet.cells.get(i));
        let mut out = Vec::new();
        for cell in &sheet.cells {
            let inside = ranges.iter().any(|r| {
                cell.row >= r.start.row
                    && cell.row <= r.end.row
                    && cell.col >= r.start.col
                    && cell.col <= r.end.col
            });
            if !inside {
                continue;
            }
            if let Some(finding) = crate::error_check::check_sheet(sheet, &get, cell.row, cell.col)
            {
                out.push((cell.row, cell.col, finding));
            }
        }
        out.sort_by_key(|(r, c, _)| (*r, *c));
        Ok(out)
    }

    /// Convert to Number: the cells hold a number as text; every one of them becomes a number, as ONE undo step.
    pub fn convert_to_number(&mut self, cells: &[(u32, u32, u32)]) -> Result<(), EditError> {
        let list: Vec<Value> = cells
            .iter()
            .map(|(sheet, row, col)| serde_json::json!({ "sheet": sheet, "row": row, "col": col }))
            .collect();
        self.apply_op(
            "convertToNumber",
            serde_json::json!({ "cells": list }),
            "convertToNumber",
            false,
        )
    }

    /// Copy Formula from Above / Left: the cell takes its neighbour's formula, moved to it, as one undo step.
    /// Refused unless error checking flags the cell and the neighbour on that side is the formula to copy.
    pub fn copy_neighbour_formula(
        &mut self,
        sheet: u32,
        row: u32,
        col: u32,
        above: bool,
    ) -> Result<(), EditError> {
        let ws = self
            .session
            .host
            .sheet(sheet)
            .map_err(|message| EditError::Other { message })?;
        let get = |r: u32, c: u32| ws.find_cell_pos(r, c).and_then(|i| ws.cells.get(i));
        let offered = match crate::error_check::check(&ws.ignored_errors, &get, row, col) {
            Some(crate::error_check::Finding::Inconsistent { above: a, left: l }) => {
                if above {
                    a
                } else {
                    l
                }
            }
            _ => false,
        };
        let side = if above { "above" } else { "to the left" };
        if !offered {
            return Err(EditError::refused(
                "error_check_no_fix",
                format!(
                    "{} has no formula {side} to copy: it is not flagged as an inconsistent formula.",
                    format_address(&CellAddress { row, col })
                ),
            ));
        }
        let formula = crate::error_check::formula_from_neighbour(&get, row, col, above)
            .ok_or_else(|| {
                EditError::refused(
                    "error_check_no_fix",
                    format!("There is no formula {side} to copy."),
                )
            })?;
        self.apply_op(
            "setCellBlock",
            serde_json::json!({
                "sheet": sheet,
                "row": row,
                "col": col,
                "rows": [[format!("={formula}")]],
            }),
            "setCellBlock",
            false,
        )
    }

    /// Ignore Error: leave the check that flagged these cells off for them. Not an undo step (Excel's is not
    /// either); a save writes `<ignoredErrors>`.
    pub fn ignore_errors(
        &mut self,
        sheet: u32,
        rule: crate::error_check::Rule,
        cells: &[(u32, u32)],
    ) -> Result<(), EditError> {
        crate::edit::error_fix::ignore_errors(&mut self.session.host, sheet, rule, cells)?;
        self.note_persisted_change();
        Ok(())
    }

    /// Direct #66/#67 op (`setCellInput`, `applyStyle`, `addSheet`, …).
    pub fn apply_raw(&mut self, id: &str, args: Value) -> Result<(), EditError> {
        let structure = matches!(
            id,
            "addSheet"
                | "renameSheet"
                | "deleteSheet"
                | "moveSheet"
                | "duplicateSheet"
                | "setSheetState"
                | "setTabColor"
                | "insertRows"
                | "deleteRows"
                | "insertColumns"
                | "deleteColumns"
                | "insertCells"
                | "deleteCells"
                | "mergeCells"
                | "unmerge"
                | "moveCells"
                | "createTable"
                | "convertTableToRange"
        );
        self.apply_op(id, args, id, structure)
    }

    pub fn begin_edit(
        &mut self,
        target: &SelectionTarget,
        seed: Option<String>,
    ) -> Result<(), EditError> {
        self.refuse_chart_sheet(target.sheet)?;
        // A PivotTable cell cannot be changed: refuse before an editor opens, so nothing is typed into it.
        crate::edit::cells::refuse_in_pivot(
            &self.session.host,
            target.sheet,
            target.row,
            target.col,
        )?;
        crate::edit::protection::refuse_locked_cell(
            &self.session.host,
            target.sheet,
            target.row,
            target.col,
        )?;
        if self.cell.is_editing()
            && (self.cell.sheet() != target.sheet
                || self.cell.row() != target.row
                || self.cell.col() != target.col)
        {
            self.commit_edit()?;
        }
        if self.cell.is_editing() && seed.is_none() {
            return Ok(());
        }
        let edit_mode = seed.is_none();
        let text = match seed {
            Some(s) => s,
            None => self.shown_text(target.sheet, target.row, target.col),
        };
        self.cell
            .begin(target.sheet, target.row, target.col, text, edit_mode);
        Ok(())
    }

    /// AutoComplete (Excel's "Enable AutoComplete for cell values"): after a key was typed, offer the one text entry of
    /// the cells right above and below, down to the first blank, that starts with what is typed.
    pub fn complete_entry(&mut self) {
        /// Cells read above, and below: a column of any length must not slow a key down.
        const REACH: u32 = 5_000;
        let Some(typed) = self.cell.completable() else {
            return;
        };
        let (row, col) = (self.cell.row(), self.cell.col());
        let Ok(sheet) = self.session.host.sheet(self.cell.sheet()) else {
            return;
        };
        let typed: Vec<char> = typed.chars().collect();
        let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
        let starts = |entry: &str| {
            let mut chars = entry.chars();
            typed
                .iter()
                .all(|t| chars.next().is_some_and(|c| same(c, *t)))
                && chars.next().is_some()
        };
        let mut found: Option<&str> = None;
        let up = (row.saturating_sub(REACH)..row).rev();
        let down = row + 1..=row.saturating_add(REACH);
        for side in [
            &mut up.into_iter() as &mut dyn Iterator<Item = u32>,
            &mut down.into_iter(),
        ] {
            for at in side {
                let Some(cell) = crate::edit::cells::get_cell(sheet, at, col) else {
                    break;
                };
                let entry = match &cell.value {
                    crate::model::DumpCellValue::String(s) if cell.formula.is_none() => &**s,
                    crate::model::DumpCellValue::Null if cell.formula.is_none() => break,
                    _ => continue,
                };
                if entry.is_empty() {
                    break;
                }
                if entry.contains('\n') || !starts(entry) {
                    continue;
                }
                match found {
                    None => found = Some(entry),
                    Some(other) if other.to_lowercase() == entry.to_lowercase() => {}
                    // Two different entries start this way: nothing is offered until one is left.
                    Some(_) => return,
                }
            }
        }
        if let Some(entry) = found.map(str::to_owned) {
            self.cell.complete(&entry);
        }
    }

    /// AutoSum on one cell: Excel does not write the total, it enters the formula for editing with the
    /// proposed range pointed at, so Enter commits it and a click or arrow changes the range.
    /// Returns false when the command is not an AutoSum or the selection is more than one cell.
    fn begin_autosum_edit(
        &mut self,
        id: &str,
        target: &SelectionTarget,
    ) -> Result<bool, EditError> {
        let Some(proposal) = super::autosum::edit_proposal(id, target, &self.session.host) else {
            return Ok(false);
        };
        self.begin_edit(target, Some(String::new()))?;
        let at = (target.sheet, target.row, target.col);
        match proposal.pointed {
            Some((span, range)) => self.cell.begin_pointing(at, proposal.text, span, range),
            None => self.cell.begin_at(at, proposal.text, proposal.caret),
        }
        Ok(true)
    }

    pub fn cancel_edit(&mut self) {
        self.cell.cancel();
    }

    /// Data-validation verdict for text typed into a cell (#777); the host grid is not touched.
    pub fn validate_input(&self, sheet: u32, row: u32, col: u32, text: &str) -> Verdict {
        validation::validate(&self.session.host, sheet, row, col, text)
    }

    /// Arrow, list items and input message for a cell, for the loader's dropdown (#777).
    pub fn validation_info(&self, sheet: u32, row: u32, col: u32) -> Option<serde_json::Value> {
        validation::rule_info(&self.session.host, sheet, row, col)
    }

    /// The rule covering a cell, as the `nitro-validation` event reports it.
    pub fn validation_rule_json(
        &self,
        sheet: u32,
        row: u32,
        col: u32,
    ) -> Option<serde_json::Value> {
        validation::rule_json_at(&self.session.host, sheet, row, col)
    }

    /// Verdict on the text now being edited in the cell editor, with its address; `None` when no
    /// edit is open.
    pub fn pending_edit_verdict(&self) -> Option<Verdict> {
        if !self.cell.is_editing() {
            return None;
        }
        Some(self.validate_input(
            self.cell.sheet(),
            self.cell.row(),
            self.cell.col(),
            self.cell.text(),
        ))
    }

    pub fn commit_edit(&mut self) -> Result<bool, EditError> {
        let Some((sheet, row, col, mut text)) = self.cell.take_commit() else {
            return Ok(false);
        };
        // Excel closes the parentheses a formula left open when Enter is pressed.
        if let Some(closed) = super::formula_refs::complete_parens(&text) {
            text = closed;
        }
        self.apply_op_wrapping(
            "setCellInput",
            serde_json::json!({
                "sheet": sheet,
                "row": row,
                "col": col,
                "text": text,
                "typed": true,
            }),
            "setCellInput",
            false,
            true,
        )?;
        Ok(true)
    }

    /// Ctrl+Enter: the text being edited goes into every cell of `ranges` (the selection), as ONE undo step. A formula
    /// is entered as typed in the cell being edited and its relative references move with each cell, as when it is
    /// filled there. Returns the cells written, or `None` when no cell was being edited.
    ///
    /// A cell that is part of a merged block but not its top-left corner is left alone. The cell being edited always
    /// gets the entry. A selection of more than [`ENTER_INTO_CELLS_CAP`] cells is refused and the editor stays open.
    pub fn commit_edit_into(
        &mut self,
        ranges: &[CellRange],
    ) -> Result<Option<Vec<(u32, u32)>>, EditError> {
        if !self.cell.is_editing() {
            return Ok(None);
        }
        let (sheet, row, col) = (self.cell.sheet(), self.cell.row(), self.cell.col());
        let span = |r: &CellRange| {
            let rows = u64::from(r.start.row.abs_diff(r.end.row)) + 1;
            let cols = u64::from(r.start.col.abs_diff(r.end.col)) + 1;
            rows * cols
        };
        let area: u64 = ranges.iter().map(span).sum();
        if area <= 1 {
            return Ok(self.commit_edit()?.then(|| vec![(row, col)]));
        }
        if area > ENTER_INTO_CELLS_CAP {
            return Err(EditError::refused(
                "enter_selection_too_large",
                format!(
                    "Ctrl+Enter enters into at most {ENTER_INTO_CELLS_CAP} cells at once; the selection has {area}. Select fewer cells."
                ),
            ));
        }
        let merges = self
            .session
            .host
            .sheet(sheet)
            .map_err(|message| EditError::Other { message })?
            .merges
            .clone();
        let hidden_by_merge = |r: u32, c: u32| {
            merges.iter().any(|m| {
                let (r0, r1) = (m.start.row.min(m.end.row), m.start.row.max(m.end.row));
                let (c0, c1) = (m.start.col.min(m.end.col), m.start.col.max(m.end.col));
                (r0..=r1).contains(&r) && (c0..=c1).contains(&c) && (r, c) != (r0, c0)
            })
        };
        let mut targets: std::collections::BTreeSet<(u32, u32)> = std::collections::BTreeSet::new();
        for range in ranges {
            let (r0, r1) = (
                range.start.row.min(range.end.row),
                range.start.row.max(range.end.row),
            );
            let (c0, c1) = (
                range.start.col.min(range.end.col),
                range.start.col.max(range.end.col),
            );
            for r in r0..=r1 {
                for c in c0..=c1 {
                    if !hidden_by_merge(r, c) {
                        targets.insert((r, c));
                    }
                }
            }
        }
        targets.insert((row, col));
        let Some((_, _, _, mut text)) = self.cell.take_commit() else {
            return Ok(None);
        };
        if let Some(closed) = super::formula_refs::complete_parens(&text) {
            text = closed;
        }
        let is_formula = text.starts_with('=');
        let cells: Vec<Value> = targets
            .iter()
            .map(|&(r, c)| {
                let input = if is_formula {
                    translate_formula(&text, r as i32 - row as i32, c as i32 - col as i32)
                } else {
                    text.clone()
                };
                serde_json::json!({ "sheet": sheet, "row": r, "col": c, "text": input })
            })
            .collect();
        self.apply_op(
            "replaceCells",
            serde_json::json!({ "cells": cells, "typed": true }),
            "replaceCells",
            false,
        )?;
        Ok(Some(targets.into_iter().collect()))
    }

    /// Ctrl+; and Ctrl+Shift+: while a cell is edited: `text` goes in at the caret, replacing the selection.
    /// Returns `false` when no cell is being edited (the caller then enters the value into the active cell).
    pub fn insert_at_caret(&mut self, text: &str) -> bool {
        if !self.cell.is_editing() {
            return false;
        }
        let (anchor, focus) = (self.cell.anchor(), self.cell.focus());
        let (start, end) = (anchor.min(focus), anchor.max(focus));
        let mut buffer = self.cell.text().to_owned();
        buffer.replace_range(start..end, text);
        let caret = start + text.len();
        self.cell.set_buffer(buffer, caret, caret);
        true
    }

    /// `fx`: start a formula, or prefix `=` onto the buffer already being edited.
    pub fn insert_function(&mut self, target: &SelectionTarget) -> Result<(), EditError> {
        if !self.cell.is_editing() {
            return self.begin_edit(target, Some("=".into()));
        }
        if !self.cell.text().starts_with('=') {
            let text = format!("={}", self.cell.text());
            let end = text.len();
            self.cell.set_buffer(text, end, end);
        }
        Ok(())
    }

    /// F4 while a cell is edited: cycle the reference at the caret (or every one in the selection) through
    /// `A1`, `$A$1`, `A$1`, `$A1`. False when no cell is edited or no reference is there; nothing changes then.
    pub fn cycle_reference(&mut self) -> bool {
        if !self.cell.is_editing() {
            return false;
        }
        let Some(cycled) = super::ref_cycle::cycle_references(
            self.cell.text(),
            self.cell.anchor(),
            self.cell.focus(),
        ) else {
            return false;
        };
        self.cell
            .set_buffer(cycled.text, cycled.anchor, cycled.focus);
        true
    }

    /// Insert Function's OK: `NAME(` goes in at the caret of the formula being edited (replacing its selection),
    /// or starts a formula in the active cell, and the caret sits after the parenthesis. A cell holding plain
    /// text is replaced by the formula, as Excel does. `name` must be a function the engine implements.
    pub fn insert_function_call(
        &mut self,
        target: &SelectionTarget,
        name: &str,
    ) -> Result<(), EditError> {
        let name = name.to_ascii_uppercase();
        if !crate::formula::function_names().any(|known| known == name) {
            return Err(EditError::refused(
                "unknown_function",
                format!("{name} is not a function this workbook can calculate."),
            ));
        }
        let call = format!("{name}(");
        if !self.cell.is_editing() {
            return self.begin_edit(target, Some(format!("={call}")));
        }
        if !self.cell.text().starts_with('=') {
            let text = format!("={call}");
            let end = text.len();
            self.cell.set_buffer(text, end, end);
            return Ok(());
        }
        let (anchor, focus) = (self.cell.anchor(), self.cell.focus());
        let (start, end) = (anchor.min(focus), anchor.max(focus));
        let mut buffer = self.cell.text().to_owned();
        buffer.replace_range(start..end, &call);
        let caret = start + call.len();
        self.cell.set_buffer(buffer, caret, caret);
        Ok(())
    }

    /// A chart sheet has no cells: an edit aimed at its (invisible) grid is refused, not applied.
    /// Sheet-level commands name the sheet by `index` or `from`, not `sheet`, and still run.
    fn refuse_chart_sheet(&self, sheet: u32) -> Result<(), EditError> {
        match self.session.host.sheet(sheet) {
            Ok(s) if s.is_chart_sheet() => Err(EditError::refused(
                "chart_sheet_no_cells",
                format!(
                    "{} is a chart sheet: it has no cells to change. Switch to a worksheet to edit cells.",
                    s.name
                ),
            )),
            _ => Ok(()),
        }
    }

    fn apply_op(
        &mut self,
        id: &str,
        args: Value,
        label: &str,
        structure: bool,
    ) -> Result<(), EditError> {
        self.apply_op_wrapping(id, args, label, structure, false)
    }

    /// [`Self::apply_op`]. `wrap_newlines` turns Wrap Text on for the written cell when its text holds a line
    /// break, as Excel does for Alt+Enter, inside the same undo step.
    fn apply_op_wrapping(
        &mut self,
        id: &str,
        mut args: Value,
        label: &str,
        structure: bool,
        wrap_newlines: bool,
    ) -> Result<(), EditError> {
        if id == "pasteCells" {
            crate::edit::paste_cells::resolve_source(&self.session.host, &mut args)?;
        }
        if let Some(sheet) = args.get("sheet").and_then(Value::as_u64) {
            self.refuse_chart_sheet(sheet as u32)?;
        }
        // Typing, pasting and every other edit is now the last action: F4 no longer repeats an older one.
        self.last_repeat = None;
        // The step reads in Excel's words in the Undo list ("Typing 'abc' in B2", "Bold"), never as an op id.
        let label = super::undo_names::step_label(id, &args, label);
        // `replaceCells` names the cells to snapshot: refuse a malformed list before anything is scoped or run.
        let (kind, mut scopes) = if id == "replaceCells" {
            (
                ChangeKind::Cells,
                replace_scopes(&crate::edit::replace::cells_from_args(&args)?),
            )
        } else if id == "convertToNumber" {
            // The cells to convert are the scope: one undo step restores them (and the style table) together.
            let cells: Vec<_> = crate::edit::error_fix::cells_from_args(&args)?
                .into_iter()
                .map(|at| crate::edit::replace::CellText {
                    sheet: at.sheet,
                    row: at.row,
                    col: at.col,
                    text: String::new(),
                })
                .collect();
            (ChangeKind::Cells, replace_scopes(&cells))
        } else if id == "paintFormat" {
            painter::op_scope(&args)?
        } else if id == "pasteCells" {
            crate::edit::paste_cells::op_scope(&self.session.host, &args)?
        } else if let Some(scopes) = (id == "fillRange")
            .then(|| crate::edit::fill::fill_scopes(&self.session.host, &args))
            .flatten()
        {
            (ChangeKind::Cells, scopes)
        } else if id == "sortRange" {
            crate::edit::sort::op_scope(&self.session.host, &args)?
        } else if matches!(id, "removeDuplicates" | "textToColumns" | "createDataTable") {
            crate::edit::data_tools::op_scope(&self.session.host, id, &args)?
        } else if matches!(
            id,
            "setPivotTable" | "refreshPivotTables" | "removePivotTable"
        ) {
            crate::edit::pivots::op_scope(&self.session.host, id, &args)?
        } else if let Some(scopes) =
            crate::edit::pivot_slicers::op_scope(&self.session.host, id, &args)?
        {
            scopes
        } else if crate::edit::comments::COMMANDS.contains(&id) {
            crate::edit::comments::op_scope(&self.session.host, id, &args)?
        } else if id == "flashFill" {
            crate::edit::flash_fill::op_scope(&self.session.host, &args)?
        } else if id == "setCellBlock"
            && crate::edit::cells::clears_data_table(&self.session.host, &args)
        {
            // Clearing a data table's results deletes the table, which the cells alone don't bring back.
            let sheet = args.get("sheet").and_then(Value::as_u64).unwrap_or(0) as u32;
            (ChangeKind::Structure, vec![EditScope::Sheet { sheet }])
        } else if id == "fillSeries" {
            // A stop value on one seed decides how far the series runs: the host's values say, so plan it now.
            let area = crate::edit::series_area(&self.session.host, &args)?;
            let sheet = args.get("sheet").and_then(Value::as_u64).ok_or_else(|| {
                EditError::refused(
                    "fill_bad_argument",
                    "`sheet` must be a non-negative integer",
                )
            })? as u32;
            (
                ChangeKind::Cells,
                vec![EditScope::Cells {
                    sheet,
                    ranges: vec![format_range(&area)],
                }],
            )
        } else if id == "addTableRow" {
            let num = |key: &str| args.get(key).and_then(Value::as_u64).unwrap_or(0) as u32;
            crate::edit::table_design::add_row_scopes(
                &self.session.host,
                num("sheet"),
                num("row"),
                num("col"),
            )?
        } else if id == "setSlicerItems" {
            let scopes = crate::edit::slicers::press_scope(&self.session.host, &args);
            (ChangeKind::Structure, scopes)
        } else if self.filters_a_table(id, &args) {
            // A table keeps its own filter: the sheet's snapshot carries the tables.
            let sheet = args.get("sheet").and_then(Value::as_u64).unwrap_or(0) as u32;
            (ChangeKind::Structure, vec![EditScope::Sheet { sheet }])
        } else {
            op_meta(id, &args, structure)
        };
        crate::edit::protection::check(&self.session.host, id, &args, &scopes)?;
        // Adding or deleting a chart or a slicer changes no value, unless a PivotTable is worked out again with it.
        let keeps_values = changes_no_values(id, &args)
            && (!matches!(id, "insertSlicer" | "deleteSlicer" | "deleteChart")
                || !scopes.iter().any(|s| matches!(s, EditScope::Cells { .. })));
        // Excel sizes columns and rows after a typed value or a format change; the sizes join the edit's snapshot.
        let sizing = autosize::plan(id, &args)?;
        let wrap_cell = if wrap_newlines {
            wrap_target(id, &args)?
        } else {
            None
        };
        if let Some(plan) = &sizing {
            let whole_sheet = scopes
                .iter()
                .any(|s| matches!(s, EditScope::Sheet { .. } | EditScope::Workbook));
            if !whole_sheet {
                match plan.scope_parts() {
                    Some(parts) => scopes.push(EditScope::Parts {
                        sheet: plan.sheet,
                        parts,
                    }),
                    None => scopes = vec![EditScope::Sheet { sheet: plan.sheet }],
                }
            }
        }
        // A view or page setup setting changes nothing a formula or a chart reads: no calculation
        // engine is built, finished or run for it.
        if matches!(id, "setSheetView" | "setPageLayout" | "protectSheet")
            && sizing.is_none()
            && wrap_cell.is_none()
        {
            let registry = &self.registry;
            self.session.run(label, kind, scopes, |host| {
                registry.run(id, host.as_any(), &args).map(|_| ())
            })?;
            // Its undo and redo skip recalculation too.
            self.session.history.mark_last_values_unchanged();
            return Ok(());
        }
        // No engine at open: allocate only when a command first needs calculation.
        let existed = self.calculator.is_some();
        let calc = self.calculator.get_or_insert_with(|| {
            Box::new(Mutex::new(SessionCalculator::begin(&self.session.host)))
        });
        // Rows hidden or shown, by hand or by a filter: no cell changes.
        let hides_rows = matches!(
            id,
            "setHidden"
                | "setOutline"
                | "toggleAutoFilter"
                | "applyColumnFilter"
                | "clearAutoFilter"
                | "filterByCellValue"
                | "applyTableFilter"
        ) || id == "setSlicerItems" && kind == ChangeKind::Structure;
        // Commands that rewrite formulas other than cell by cell (a cell shift, a sort, a sheet
        // rename) leave the stale-mark table describing formulas that are gone.
        let rewrites_formulas = !matches!(
            kind,
            ChangeKind::Cells | ChangeKind::Format | ChangeKind::Meta
        ) && !keeps_values
            && !hides_rows;
        // An engine the idle ticks are still building is not waited for: the edit lands in the
        // host (and paints) now, and what depends on it is calculated when the build is done.
        let defer = self.driven
            && existed
            && !rewrites_formulas
            // Hidden rows (by hand or by a filter) are read by the build as a set it copied already.
            && !hides_rows
            // A sort moves cells the build may already have copied.
            && !matches!(id, "sortRange" | "removeDuplicates")
            && calc.get_mut().expect("calculator lock").is_warming();
        // Cells are only ever appended while a build is under way; a removal would shift the ones
        // the build has yet to copy, so an edit that removes cells is calculated in full instead.
        let lens: Vec<usize> = if defer {
            self.session.host.set_defer_stale(true);
            self.session
                .host
                .sheets
                .iter()
                .map(|s| s.cells.len())
                .collect()
        } else {
            // A build the idle ticks have not finished completes now, from the workbook as it was
            // before this edit; only what is left of it costs the edit anything.
            calc.get_mut()
                .expect("calculator lock")
                .finish_warm(&self.session.host);
            self.session.host.finish_stale_table();
            Vec::new()
        };
        let current_before = !defer && calc.get_mut().expect("calculator lock").results_current();
        let registry = &self.registry;
        let ran = self.session.run(label, kind, scopes, |host| {
            registry.run(id, host.as_any(), &args)?;
            if let Some((sheet, row, col)) = wrap_cell {
                let wrap = serde_json::json!({
                    "sheet": sheet,
                    "range": format_address(&CellAddress { row, col }),
                    "patch": { "alignment": { "wrapText": true } },
                });
                registry.run("applyStyle", host.as_any(), &wrap)?;
            }
            if let Some(plan) = &sizing {
                autosize::apply(host, plan)?;
            }
            Ok(())
        });
        if defer {
            self.session.host.set_defer_stale(false);
        }
        if rewrites_formulas {
            self.session.host.reset_stale_table();
        }
        ran?;
        if current_before {
            self.session.history.mark_last_calculated_before();
        }
        if keeps_values {
            self.session.history.mark_last_values_unchanged();
        }
        if let Some(step) = self.session.history.done().last() {
            let step = crate::edit::editor_step_from_history(step);
            let calc = calc.get_mut().expect("calculator lock");
            let shrank = defer
                && self
                    .session
                    .host
                    .sheets
                    .iter()
                    .zip(&lens)
                    .any(|(sheet, &before)| sheet.cells.len() < before);
            let deferred = if defer && !shrank {
                calc.defer_step(&step)
            } else {
                None
            };
            if let Some(cells) = deferred {
                // Marked stale, with the calculation, when the build is done; a formula that
                // reads only plain values shows its result now.
                calc.show_lone_results(&mut self.session.host, &cells);
            } else {
                if defer {
                    self.session.host.settle_deferred_stale(&[]);
                }
                calc.after_step(&mut self.session.host, &step, StepMode::Apply);
                self.widen_for_result(sizing.as_ref())?;
            }
        }
        // Chart caches follow the cells, including values the calculator just recomputed.
        self.session.host.refresh_charts();
        self.tables_follow(id, &args)
    }
}

impl EditorSession {
    /// What an entry means for the tables of its sheet, as in Excel: a changed header cell renames the column (in the
    /// entry's own undo step); an entry right under or beside a table joins it, and a formula alone in a table column
    /// fills the column (each its own undo step, so one Undo keeps the entry and takes only that back).
    fn tables_follow(&mut self, id: &str, args: &Value) -> Result<(), EditError> {
        use crate::edit::table_live;
        let Some(sheet) = args
            .get("sheet")
            .and_then(Value::as_u64)
            .map(|n| n as u32)
            .filter(|n| {
                self.session
                    .host
                    .sheet(*n)
                    // As in Excel, a table on a protected sheet does not follow what is typed.
                    .is_ok_and(|s| {
                        !crate::edit::protection::is_protected(s)
                            && crate::table::live_tables(s).next().is_some()
                    })
            })
        else {
            return Ok(());
        };
        let ranges: Vec<CellRange> = match self.session.history.done().last() {
            Some(step) if step.change.kind == ChangeKind::Cells => step
                .change
                .ranges
                .iter()
                .filter_map(|r| crate::edit::host::parse_edit_scope_range(r))
                .collect(),
            _ => return Ok(()),
        };
        let on_header = |t: &crate::table::Table| {
            t.header_row
                && ranges.iter().any(|r| {
                    (r.start.row..=r.end.row).contains(&t.range.start.row)
                        && r.start.col <= t.range.end.col
                        && r.end.col >= t.range.start.col
                })
        };
        let header = self
            .session
            .host
            .sheet(sheet)
            .is_ok_and(|s| crate::table::live_tables(s).any(on_header));
        if let Some(plan) = header
            .then(|| table_live::plan_headers(&self.session.host, sheet))
            .flatten()
        {
            self.rename_headers(plan)?;
        }
        let typed = args.get("typed").and_then(Value::as_bool) == Some(true);
        let entered = match id {
            "setCellInput" => typed,
            "setCellBlock" => true,
            "pasteCells" => crate::edit::paste_special::enters(args),
            _ => false,
        };
        let [entry] = ranges.as_slice() else {
            return Ok(());
        };
        if !entered {
            return Ok(());
        }
        if let Some(growth) = table_live::growth_for(&self.session.host, sheet, entry) {
            self.run_after_entry("growTable", growth.scopes(), |host| {
                table_live::grow(host, &growth)
            })?;
        }
        let (row, col) = (entry.start.row, entry.start.col);
        if typed && entry.start == entry.end {
            if let Some(area) = table_live::column_fill_at(&self.session.host, sheet, row, col) {
                let scopes = vec![EditScope::Cells {
                    sheet,
                    ranges: vec![format_range(&area)],
                }];
                self.run_after_entry("fillTableColumn", scopes, |host| {
                    table_live::fill_column(host, sheet, &area, row)
                })?;
            }
        }
        Ok(())
    }

    /// Rename table columns after their header cells, inside the undo step of the entry that changed them.
    fn rename_headers(
        &mut self,
        plan: crate::edit::table_live::HeaderSync,
    ) -> Result<(), EditError> {
        self.flush_deferred();
        let scopes = plan.scopes();
        let host = &mut self.session.host;
        let before = host.capture(&scopes)?;
        plan.apply(host)?;
        host.settle();
        host.reset_stale_table();
        let after = host.capture(&scopes)?;
        self.session
            .history
            .extend_last_change(HistoryEntry { before, after }, &scopes);
        self.calculate_last(false);
        self.followed = true;
        Ok(())
    }

    /// Run an edit an entry brought about as its own undo step.
    fn run_after_entry(
        &mut self,
        label: &str,
        scopes: Vec<EditScope>,
        mut edit: impl FnMut(&mut XlsxHost) -> Result<(), EditError>,
    ) -> Result<(), EditError> {
        self.flush_deferred();
        let current = self
            .calculator
            .as_mut()
            .is_some_and(|c| c.get_mut().expect("calculator lock").results_current());
        self.session
            .run(label, ChangeKind::Cells, scopes, |host| edit(host))?;
        self.calculate_last(current);
        self.followed = true;
        Ok(())
    }

    /// Recalculate for the newest history step.
    fn calculate_last(&mut self, current_before: bool) {
        if current_before {
            self.session.history.mark_last_calculated_before();
        }
        let step = self
            .session
            .history
            .done()
            .last()
            .map(crate::edit::editor_step_from_history);
        if let (Some(calc), Some(step)) = (&mut self.calculator, step) {
            calc.get_mut().expect("calculator lock").after_step(
                &mut self.session.host,
                &step,
                StepMode::Apply,
            );
        }
        self.session.host.refresh_charts();
    }

    /// Whether a filter command acts on the table under the cell it names, rather than on the sheet's filter.
    fn filters_a_table(&self, id: &str, args: &Value) -> bool {
        let num = |key: &str| {
            args.get(key)
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
        };
        matches!(
            id,
            "toggleAutoFilter" | "filterByCellValue" | "clearAutoFilter" | "reapplyAutoFilter"
        ) && num("sheet")
            .and_then(|n| self.session.host.sheet(n).ok())
            .zip(num("row").zip(num("col")))
            .is_some_and(|(s, (row, col))| crate::table::table_at(s, row, col).is_some())
    }

    /// Whether an entry since the last call changed more than its own cells (a table grew, a column was filled or
    /// renamed): a viewer holding copies of the cells reads them all again.
    pub fn take_followed(&mut self) -> bool {
        std::mem::take(&mut self.followed)
    }

    /// Widens the column of a formula just typed whose result does not fit, inside the entry's own undo step.
    fn widen_for_result(&mut self, sizing: Option<&autosize::AutoSize>) -> Result<(), EditError> {
        let host = &mut self.session.host;
        let Some(plan) = sizing.and_then(|p| autosize::result_plan(host, p)) else {
            return Ok(());
        };
        let scopes = [EditScope::Parts {
            sheet: plan.sheet,
            parts: vec![autosize::SIZES_PART.to_owned()],
        }];
        let before = host.capture(&scopes)?;
        if autosize::apply(host, &plan)? {
            let after = host.capture(&scopes)?;
            self.session
                .history
                .extend_last(HistoryEntry { before, after });
        }
        Ok(())
    }
}

/// What `step` can have changed, when the viewer can re-read just that: a sheet's view or page settings, its
/// column and row records, or cells of one sheet (with the sizes an entry may have changed).
fn restored_scope_of(step: &nitro_xml_opc::edit::HistoryStep) -> Option<RestoredScope> {
    use crate::edit::autosize::{ROW_PART_PREFIX, SIZES_PART};
    use crate::edit::host::{LAYOUT_PART, SETTINGS_PART};
    let change = &step.change;
    let sheet = change.sheet?;
    let only = |name: &str| !change.parts.is_empty() && change.parts.iter().all(|p| p == name);
    if change.ranges.is_empty() && change.values_unchanged && only(SETTINGS_PART) {
        return Some(RestoredScope::Settings { sheet });
    }
    if change.ranges.is_empty() && only(LAYOUT_PART) {
        return Some(RestoredScope::Layout {
            sheet,
            values_unchanged: change.values_unchanged,
        });
    }
    let sizes_only = change
        .parts
        .iter()
        .all(|p| p == SIZES_PART || p.starts_with(ROW_PART_PREFIX));
    if !step.structural
        && !change.ranges.is_empty()
        && sizes_only
        && matches!(change.kind, ChangeKind::Cells | ChangeKind::Format)
    {
        return Some(RestoredScope::Cells {
            sheet,
            // A step may name a cell the replay way (`R80C2`): the host reads addresses.
            ranges: change
                .ranges
                .iter()
                .map(|r| {
                    crate::edit::host::parse_edit_scope_range(r)
                        .map_or_else(|| r.clone(), |range| crate::format_range(&range))
                })
                .collect(),
        });
    }
    None
}

/// Commands that change no cell value and nothing a formula reads: formats, borders, sizes, the view, page
/// setup, notes, validation, conditional formats and charts. Their steps skip recalculation when applied,
/// undone or redone (Excel does not recalculate for them either). `formatCells` merges, and a merge clears
/// cells, so it counts only without `merge`.
fn changes_no_values(id: &str, args: &Value) -> bool {
    match id {
        "formatCells" => args.get("merge").is_none_or(Value::is_null),
        "pasteCells" => crate::edit::paste_special::keeps_values(args),
        // SUBTOTAL and AGGREGATE skip hidden rows, never hidden columns.
        "setHidden" => args.get("axis").and_then(Value::as_str) == Some("col"),
        "setOutline" => {
            args.get("axis").and_then(Value::as_str) == Some("col")
                || args.get("action").and_then(Value::as_str) == Some("group")
        }
        "applyStyle"
        | "applyCellStyle"
        | "applyBorders"
        | "paintFormat"
        | "setColumnWidth"
        | "setRowHeight"
        | "autoFitRowHeight"
        | "setDefaultColumnWidth"
        | "setSheetView"
        | "setPageLayout"
        | "protectSheet"
        | "insertSparklines"
        | "setSparklines"
        | "clearSparklines"
        | "setTabColor"
        | "setDataValidation"
        | "clearDataValidation"
        | "setNote"
        | "addComment"
        | "replyToComment"
        | "editComment"
        | "resolveComment"
        | "deleteComment"
        | "deleteNote"
        | "showNote"
        | "showAllNotes"
        | "updateCfRule"
        | "deleteCfRule"
        | "moveCfRule"
        | "setCfRuleRange"
        | "applyCfChanges"
        | "addConditionalFormat"
        | "clearConditionalFormats"
        | "insertChart"
        | "setChartBox"
        | "nudgeChart"
        | "deleteChart"
        | "setChartType"
        | "setChartLook"
        | "setChartRange"
        | "setChartTitle"
        | "insertSlicer"
        | "setSlicer"
        | "deleteSlicer" => true,
        _ => false,
    }
}

/// The cell `setCellInput` writes when its text holds a line break (Excel turns Wrap Text on for it).
fn wrap_target(id: &str, args: &Value) -> Result<Option<(u32, u32, u32)>, EditError> {
    if id != "setCellInput" {
        return Ok(None);
    }
    let num = |key: &str| -> Result<u32, EditError> {
        args.get(key)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| EditError::Other {
                message: format!("missing or invalid `{key}`"),
            })
    };
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| EditError::Other {
            message: "setCellInput missing text".into(),
        })?;
    if !text.contains('\n') {
        return Ok(None);
    }
    Ok(Some((num("sheet")?, num("row")?, num("col")?)))
}

/// Selection's range as the cells it covers (a single cell when the selection names none).
fn target_range(target: &SelectionTarget) -> Result<CellRange, EditError> {
    crate::address::parse_range(&target.range).ok_or_else(|| {
        EditError::refused(
            "painter_bad_argument",
            format!("`{}` is not a cell range", target.range),
        )
    })
}

/// Undo scopes for a validated `replaceCells` list: per-sheet cell ranges, or the sheet once it is large.
fn replace_scopes(cells: &[crate::edit::replace::CellText]) -> Vec<EditScope> {
    let mut by_sheet: std::collections::BTreeMap<u32, Vec<String>> = Default::default();
    let mut big = std::collections::BTreeSet::new();
    for c in cells {
        let list = by_sheet.entry(c.sheet).or_default();
        // Past a few thousand cells a per-cell scope costs more than snapshotting the sheet.
        if list.len() >= 4_096 {
            big.insert(c.sheet);
        } else {
            list.push(format!("R{}C{}", c.row, c.col));
        }
    }
    by_sheet
        .into_iter()
        .map(|(sheet, ranges)| {
            if big.contains(&sheet) {
                EditScope::Sheet { sheet }
            } else {
                EditScope::Cells { sheet, ranges }
            }
        })
        .collect()
}

fn op_meta(id: &str, args: &Value, structure: bool) -> (ChangeKind, Vec<EditScope>) {
    let sheet = args.get("sheet").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    if matches!(
        id,
        "insertChart"
            | "setChartBox"
            | "nudgeChart"
            | "deleteChart"
            | "setChartType"
            | "setChartLook"
            | "setChartRange"
            | "setChartTitle"
            | "insertSlicer"
            | "setSlicer"
            | "deleteSlicer"
    ) {
        let of_file = args
            .get("id")
            .and_then(Value::as_u64)
            .and_then(|id| u32::try_from(id).ok())
            .is_some_and(crate::edit::file_charts::is_file_chart);
        return (
            ChangeKind::Other,
            vec![EditScope::Parts {
                sheet,
                parts: vec![if of_file {
                    crate::edit::host::FILE_CHARTS_SCOPE.to_owned()
                } else {
                    crate::edit::host::CHARTS_SCOPE.to_owned()
                }],
            }],
        );
    }
    // Inserted or deleted lines: the snapshot is the workbook, and the shift tells the recalculation where to look.
    if let (
        "insertRows" | "deleteRows" | "insertColumns" | "deleteColumns",
        Some(at),
        Some(count),
    ) = (
        id,
        args.get("at").and_then(Value::as_u64),
        args.get("count").and_then(Value::as_u64),
    ) {
        let count = i32::try_from(count).unwrap_or(i32::MAX);
        return (
            ChangeKind::Sheets,
            vec![
                EditScope::Workbook,
                EditScope::Shift {
                    sheet,
                    axis: if id.ends_with("Rows") { "row" } else { "col" }.to_owned(),
                    at: at as u32,
                    count: if id.starts_with("insert") {
                        count
                    } else {
                        -count
                    },
                },
            ],
        );
    }
    if structure
        || matches!(
            id,
            "addSheet"
                | "renameSheet"
                | "deleteSheet"
                | "moveSheet"
                | "duplicateSheet"
                | "setSheetState"
                | "setTabColor"
                // Rows inserted or deleted at many places: references move all over the workbook.
                | "subtotal"
                // A report on a sheet of its own.
                | "createPivotTable"
                | "showPivotDetails"
        )
    {
        return (ChangeKind::Sheets, vec![EditScope::Workbook]);
    }
    if id == "setTableOptions" {
        return crate::edit::table_design::scopes(args, sheet);
    }
    // Column/row size edits change one sheet's column and row records only: the snapshot is those records
    // (a whole-workbook copy took most of a second on 100,000 formulas).
    if matches!(
        id,
        "setColumnWidth"
            | "setRowHeight"
            | "autoFitRowHeight"
            | "setHidden"
            | "setOutline"
            | "setDefaultColumnWidth"
    ) {
        return (
            ChangeKind::Structure,
            vec![EditScope::Parts {
                sheet,
                parts: vec![crate::edit::host::LAYOUT_PART.to_owned()],
            }],
        );
    }
    // A filter changes one sheet's row visibility and AutoFilter, never its cells.
    if matches!(
        id,
        "toggleAutoFilter" | "applyColumnFilter" | "clearAutoFilter" | "filterByCellValue"
    ) {
        return (
            ChangeKind::Structure,
            vec![EditScope::Parts {
                sheet,
                parts: vec![crate::edit::host::FILTER_PART.to_owned()],
            }],
        );
    }
    // A table's own filter lives in the table, and hides rows.
    if id == "applyTableFilter" {
        return (
            ChangeKind::Structure,
            vec![EditScope::Parts {
                sheet,
                parts: vec![
                    crate::edit::host::TABLE_FILTER_PART.to_owned(),
                    crate::edit::host::LAYOUT_PART.to_owned(),
                ],
            }],
        );
    }
    // Sorting moves cells (and Reapply may sort after filtering): snapshot the sheet. A table's own filter, sort and
    // style live in the table (carried by the sheet snapshot) as well as in the rows it hides.
    if matches!(
        id,
        "sortRange" | "reapplyAutoFilter" | "sortTable" | "setTableStyle"
    ) {
        return (ChangeKind::Structure, vec![EditScope::Sheet { sheet }]);
    }
    // A validation edit changes one sheet's data validations, never its cells.
    if matches!(id, "setDataValidation" | "clearDataValidation") {
        return (
            ChangeKind::Format,
            vec![EditScope::Parts {
                sheet,
                parts: vec![crate::edit::host::DV_PART.to_owned()],
            }],
        );
    }
    if matches!(id, "insertSparklines" | "setSparklines" | "clearSparklines") {
        return (
            ChangeKind::Format,
            vec![EditScope::Parts {
                sheet,
                parts: vec![crate::edit::host::SPARK_PART.to_owned()],
            }],
        );
    }
    // A hyperlink edit changes the cell it names (text and look) and the sheet's links.
    if matches!(id, "setHyperlink" | "removeHyperlink") {
        let num = |k: &str| args.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
        return (
            ChangeKind::Format,
            vec![
                EditScope::Cells {
                    sheet,
                    ranges: vec![format!("R{}C{}", num("row"), num("col"))],
                },
                EditScope::Parts {
                    sheet,
                    parts: vec![crate::edit::host::LINK_PART.to_owned()],
                },
            ],
        );
    }
    // A note edit changes one sheet's notes, never its cells.
    if matches!(id, "setNote" | "deleteNote" | "showNote" | "showAllNotes") {
        return (
            ChangeKind::Format,
            vec![EditScope::Parts {
                sheet,
                parts: vec![crate::edit::host::NOTES_PART.to_owned()],
            }],
        );
    }
    // Manage Rules edits a sheet's conditional-format ops; the compact undo snapshot carries them.
    if matches!(
        id,
        "updateCfRule" | "deleteCfRule" | "moveCfRule" | "setCfRuleRange" | "applyCfChanges"
    ) {
        return (
            ChangeKind::Format,
            vec![EditScope::Cells {
                sheet,
                ranges: Vec::new(),
            }],
        );
    }
    // A view setting (gridlines, headings, formulas, zoom, freeze panes) or a page setup setting
    // (Page Layout tab) changes one sheet's settings: the undo snapshot is those settings, not the
    // workbook (a whole-workbook copy took seconds per click on a large file).
    if matches!(id, "setSheetView" | "setPageLayout" | "protectSheet") {
        return (
            ChangeKind::Meta,
            vec![EditScope::Parts {
                sheet,
                parts: vec![crate::edit::host::SETTINGS_PART.to_owned()],
            }],
        );
    }
    // Defining a name changes the workbook part and what the calculator resolves: the whole-workbook snapshot.
    if matches!(id, "defineName" | "setPrintArea" | "setPrintTitles") {
        return (ChangeKind::Meta, vec![EditScope::Workbook]);
    }
    if id == "fillRange" {
        let ranges = fill_area(args)
            .map(|r| vec![format_range(&r)])
            .unwrap_or_default();
        return (ChangeKind::Cells, vec![EditScope::Cells { sheet, ranges }]);
    }
    let kind = if matches!(id, "applyStyle" | "applyBorders" | "formatCells") {
        ChangeKind::Format
    } else {
        ChangeKind::Cells
    };
    // A whole row or column is formatted through its row and column style as well as its stored
    // cells, and can create cells where styled rows and columns cross: snapshot the sheet.
    if matches!(
        id,
        "applyStyle" | "applyCellStyle" | "applyBorders" | "formatCells"
    ) {
        // Borders carry every range of a multi-range selection in `ranges`; the others one `range`.
        let specs: Vec<&str> = match args.get("ranges").and_then(|v| v.as_array()) {
            Some(list) => list.iter().filter_map(|v| v.as_str()).collect(),
            None => args
                .get("range")
                .and_then(|v| v.as_str())
                .into_iter()
                .collect(),
        };
        let whole = specs
            .into_iter()
            .filter_map(crate::address::parse_range)
            .any(|r| crate::edit::is_whole_line_range(&r));
        if whole {
            return (kind, vec![EditScope::Sheet { sheet }]);
        }
    }
    // The history snapshot only covers the ranges named here; an empty scope captured nothing,
    // so Undo of a typed or pasted cell did nothing.
    let num = |k: &str| args.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
    let ranges = match id {
        "setCellInput" | "setCellValue" => vec![format!("R{}C{}", num("row"), num("col"))],
        "applyBorders" => args
            .get("ranges")
            .and_then(|v| v.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|r| r.as_str())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        "applyStyle" | "applyCellStyle" | "formatCells" => args
            .get("range")
            .and_then(|v| v.as_str())
            .map(|r| vec![r.to_owned()])
            .unwrap_or_default(),
        "setCellBlock" => {
            let rows = args.get("rows").and_then(|v| v.as_array());
            let h = rows.map_or(0, |r| r.len() as u64);
            let w = rows
                .and_then(|r| {
                    r.iter()
                        .map(|l| l.as_array().map_or(0, |a| a.len() as u64))
                        .max()
                })
                .unwrap_or(0);
            if h == 0 || w == 0 {
                Vec::new()
            } else {
                let (r0, c0) = (num("row") as u32, num("col") as u32);
                let block = crate::model::CellRange {
                    start: CellAddress { row: r0, col: c0 },
                    end: CellAddress {
                        row: r0.saturating_add(h as u32 - 1),
                        col: c0.saturating_add(w as u32 - 1),
                    },
                };
                match crate::edit::paste_cells::banded_ranges(&block) {
                    Some(ranges) => ranges,
                    // Too many cells for per-cell absences: fall back to the whole-workbook snapshot.
                    None => return (kind, vec![EditScope::Workbook]),
                }
            }
        }
        _ => Vec::new(),
    };
    let mut scopes = vec![EditScope::Cells { sheet, ranges }];
    // A paste that copies the notes of the cells it pastes changes the destination sheet's notes too.
    if id == "setCellBlock" && args.get("fromSheet").is_some() {
        scopes.push(EditScope::Parts {
            sheet,
            parts: vec![crate::edit::host::NOTES_PART.to_owned()],
        });
    }
    (kind, scopes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ConditionalRule;
    use crate::render::{paint_grid_frame_with_hints, EditorPaintHints, GridPaintViewport};
    use crate::styles::style_at;
    use serde_json::json;
    use std::path::Path;

    fn cells_1k() -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    fn openpyxl() -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/agent-generated/openpyxl.xlsx");
        std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    #[test]
    fn open_computes_unvalued_formula_and_unedited_save_stays_lossless() {
        // Catches: formulas without a cached value (openpyxl output, fullCalcOnLoad) opening blank in the editor (#680).
        use crate::model::DumpCellValue;
        let bytes = openpyxl();
        let session = EditorSession::open(&bytes).expect("open");
        let host = session.host();
        let b3 = host.sheets[0]
            .cells
            .iter()
            .find(|cell| cell.row == 2 && cell.col == 1)
            .expect("B3");
        assert_eq!(b3.formula.as_deref(), Some("SUM(B2:B2)"));
        assert!(
            matches!(b3.value, DumpCellValue::Number(n) if n == 42.0),
            "B3 must compute SUM(B2:B2) to 42 on open, got {:?}",
            b3.value
        );
        assert!(
            !host.is_dirty(),
            "open-time calc must not mark the host dirty (unedited save stays lossless, #68)"
        );
        let saved = session.save(&bytes).expect("save");
        assert_eq!(
            saved, bytes,
            "an unedited save must return the original bytes (#68)"
        );
    }

    #[test]
    fn catches_resized_sizes_not_surviving_save_and_reopen() {
        // Catches: a dragged column width, drag-to-zero hide, per-column AutoFit widths or row height being dropped on save (customWidth / hidden / customHeight lost).
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        session
            .apply_raw(
                "setColumnWidth",
                serde_json::json!({"sheet": 0, "cols": [1, 2], "widths": [22.5, null]}),
            )
            .expect("per-column widths");
        session
            .apply_raw(
                "setColumnWidth",
                serde_json::json!({"sheet": 0, "cols": [3], "width": 0}),
            )
            .expect("hide column");
        session
            .apply_raw(
                "setRowHeight",
                serde_json::json!({"sheet": 0, "rows": [1], "height": 40.0}),
            )
            .expect("row height");
        let saved = session.save(&bytes).expect("save");
        let reopened = EditorSession::open(&saved).expect("reopen");
        let sheet = &reopened.host().sheets[0];
        let col = |c: u32| sheet.columns.iter().find(|i| i.min <= c && c <= i.max);
        let b = col(1).expect("B kept");
        assert_eq!((b.width, b.custom_width), (Some(22.5), Some(true)));
        assert!(
            col(2).is_none_or(|i| i.custom_width.is_none()),
            "a null width must clear the override"
        );
        let d = col(3).expect("D kept");
        assert_eq!((d.width, d.hidden), (Some(0.0), Some(true)));
        let r = sheet.row_info.get(&1).expect("row 2 kept");
        assert_eq!((r.height, r.custom_height), (Some(40.0), Some(true)));
    }

    #[test]
    fn catches_malformed_size_commands_being_accepted_silently() {
        // Catches: setColumnWidth / setRowHeight dropping bad cols/rows entries or treating a missing array, a negative, non-number or non-finite size as a no-op or a clamp.
        use serde_json::json;
        let mut session = EditorSession::open(&cells_1k()).expect("open");
        let bad = [
            ("setColumnWidth", json!({"sheet": 0, "width": 10})),
            (
                "setColumnWidth",
                json!({"sheet": 0, "cols": [], "width": 10}),
            ),
            (
                "setColumnWidth",
                json!({"sheet": 0, "cols": "B", "width": 10}),
            ),
            (
                "setColumnWidth",
                json!({"sheet": 0, "cols": [1, "x"], "width": 10}),
            ),
            (
                "setColumnWidth",
                json!({"sheet": 0, "cols": [1, -1], "width": 10}),
            ),
            (
                "setColumnWidth",
                json!({"sheet": 0, "cols": [1.5], "width": 10}),
            ),
            (
                "setColumnWidth",
                json!({"sheet": 0, "cols": [1], "width": -3}),
            ),
            (
                "setColumnWidth",
                json!({"sheet": 0, "cols": [1], "width": "wide"}),
            ),
            (
                "setColumnWidth",
                json!({"sheet": 0, "cols": [1], "widths": [1, 2]}),
            ),
            (
                "setColumnWidth",
                json!({"sheet": 0, "cols": [1, 2], "widths": [5, -1]}),
            ),
            (
                "setColumnWidth",
                json!({"sheet": 0, "cols": [1], "widths": ["a"]}),
            ),
            (
                "setColumnWidth",
                json!({"sheet": 0, "cols": [1], "widths": 5}),
            ),
            ("setRowHeight", json!({"sheet": 0, "height": 20})),
            (
                "setRowHeight",
                json!({"sheet": 0, "rows": [], "height": 20}),
            ),
            (
                "setRowHeight",
                json!({"sheet": 0, "rows": [0, -2], "height": 20}),
            ),
            (
                "setRowHeight",
                json!({"sheet": 0, "rows": ["a"], "height": 20}),
            ),
            ("setRowHeight", json!({"sheet": 0, "rows": [0]})),
            (
                "setRowHeight",
                json!({"sheet": 0, "rows": [0], "height": null}),
            ),
            (
                "setRowHeight",
                json!({"sheet": 0, "rows": [0], "height": -1}),
            ),
            (
                "setRowHeight",
                json!({"sheet": 0, "rows": [0], "height": "tall"}),
            ),
        ];
        for (cmd, args) in bad {
            assert!(
                session.apply_raw(cmd, args.clone()).is_err(),
                "{cmd} {args} must be rejected"
            );
        }
        // Reset to default stays valid.
        session
            .apply_raw(
                "setColumnWidth",
                json!({"sheet": 0, "cols": [1], "width": null}),
            )
            .expect("null width resets");
        session
            .apply_raw("setColumnWidth", json!({"sheet": 0, "cols": [1]}))
            .expect("absent width resets");
    }

    #[test]
    fn catches_set_column_width_apply_raw() {
        // Catches: setColumnWidth not reaching EditorSession::apply_raw (command missing or not dispatched).
        use crate::view::metrics::{create_grid_metrics, GridMetricsOptions};
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        let w_before =
            create_grid_metrics(&session.host().sheets[0], GridMetricsOptions::default())
                .col_width(1);
        session
            .apply_raw(
                "setColumnWidth",
                serde_json::json!({"sheet": 0, "cols": [1], "width": 22.4}),
            )
            .expect("setColumnWidth must succeed");
        let w_after = create_grid_metrics(&session.host().sheets[0], GridMetricsOptions::default())
            .col_width(1);
        assert!(
            w_after > w_before,
            "col B must widen: {w_before} -> {w_after}"
        );
    }

    #[test]
    fn commit_marks_formula_dependents_and_paint_class() {
        // Catches: committing the cell editor must stale formula dependents and paint xg-stale.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        session
            .apply_raw(
                "setCellInput",
                serde_json::json!({"sheet": 0, "row": 0, "col": 2, "text": "=A1+1"}),
            )
            .expect("formula");
        let target = SelectionTarget::cell(0, 0, 0);
        session
            .begin_edit(&target, Some("99".into()))
            .expect("begin");
        assert!(session.commit_edit().expect("commit"));
        // Catches: the grid flagging a formula the engine just calculated (#1192): a typed or dependent
        // formula shows its current value, so the grid marks nothing, while the host keeps the set
        // that tells a save to flag the workbook for recalculation on open.
        assert!(
            session.stale_cells(0).is_empty(),
            "calculated formulas must not be flagged: {:?}",
            session.stale_cells(0)
        );
        let stale = session.host().stale_cells(0);
        assert!(
            stale.contains(&(0, 2)),
            "C1 should be stale after editing A1, got {stale:?}"
        );
        let host = session.host();
        let sheet = host.sheet(0).expect("sheet");
        let sheets: Vec<Option<_>> = host.sheets.iter().cloned().map(Some).collect();
        let viewport = GridPaintViewport {
            scroll_x: 0,
            scroll_y: 0,
            width: 800,
            height: 600,
            frozen_rows: 0,
            frozen_cols: 0,
            zoom_pct: None,
            gridlines: None,
            headings: None,
            hide_pivots: false,
        };
        let hints = EditorPaintHints {
            stale: stale.clone(),
            edit: None,
            ..EditorPaintHints::default()
        };
        let mut strings = Vec::new();
        let mut intern = |s: &str| {
            strings.push(s.to_owned());
            (strings.len() - 1) as u32
        };
        let _ = paint_grid_frame_with_hints(
            &mut intern,
            &host.workbook,
            sheet,
            0,
            &sheets,
            &viewport,
            &hints,
        );
        assert!(
            strings.iter().any(|s| s.contains("xg-stale")),
            "paint must mark stale formula cells, classes: {strings:?}"
        );
    }

    #[test]
    fn f2_begin_edit_seeds_integer_without_point_zero() {
        // Catches: F2 seeding `16.0` so typing `9` stored 16.09 instead of 169 (#599).
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        let target = SelectionTarget::cell(0, 0, 0);
        session
            .apply_raw(
                "setCellInput",
                serde_json::json!({"sheet": 0, "row": 0, "col": 0, "text": "16"}),
            )
            .expect("set 16");
        session.begin_edit(&target, None).expect("begin edit");
        assert_eq!(session.cell().text(), "16");
        session.cancel_edit();
        session
            .apply_raw(
                "setCellInput",
                serde_json::json!({"sheet": 0, "row": 0, "col": 0, "text": "2.5"}),
            )
            .expect("set 2.5");
        session.begin_edit(&target, None).expect("begin edit");
        assert_eq!(session.cell().text(), "2.5");
    }

    #[test]
    fn home_bold_applies_style_and_undoes() {
        // Catches: ribbon home.bold must run applyStyle on the selection, not stay a chrome stub.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        let target = SelectionTarget::cell(0, 0, 0);
        let before = {
            let host = session.host();
            let id = host.sheet(0).ok().and_then(|sh| {
                sh.cells
                    .iter()
                    .find(|c| c.row == 0 && c.col == 0)
                    .and_then(|c| c.style_id)
            });
            style_at(&host.workbook.styles, id).font.bold
        };
        let effect = session.dispatch_chrome("home.bold", &target).expect("bold");
        assert_eq!(effect, ChromeEffect::Applied { structure: false });
        let after = {
            let host = session.host();
            let id = host.sheet(0).ok().and_then(|sh| {
                sh.cells
                    .iter()
                    .find(|c| c.row == 0 && c.col == 0)
                    .and_then(|c| c.style_id)
            });
            style_at(&host.workbook.styles, id).font.bold
        };
        assert_ne!(before == Some(true), after == Some(true));
        session.dispatch_chrome("edit.undo", &target).expect("undo");
        let undone = {
            let host = session.host();
            let id = host.sheet(0).ok().and_then(|sh| {
                sh.cells
                    .iter()
                    .find(|c| c.row == 0 && c.col == 0)
                    .and_then(|c| c.style_id)
            });
            style_at(&host.workbook.styles, id).font.bold
        };
        assert_eq!(undone == Some(true), before == Some(true));
    }

    #[test]
    fn catches_f4_repeating_the_wrong_action_or_as_more_than_one_undo_step() {
        // Catches: Repeat replaying an older action after a newer one that cannot repeat (undo, clear), acting on the
        // old selection instead of the new one, or taking more than one undo step per repeat.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        let bold_at = |s: &EditorSession, row: u32, col: u32| {
            let host = s.host();
            let id = host.sheet(0).ok().and_then(|sh| {
                sh.cells
                    .iter()
                    .find(|c| c.row == row && c.col == col)
                    .and_then(|c| c.style_id)
            });
            style_at(&host.workbook.styles, id).font.bold == Some(true)
        };
        let (a1, b2) = (
            SelectionTarget::cell(0, 0, 0),
            SelectionTarget::cell(0, 1, 1),
        );
        assert_eq!(session.repeat_command(), None, "nothing to repeat yet");
        session.dispatch_chrome("home.bold", &a1).expect("bold A1");
        assert_eq!(session.repeat_command(), Some("home.bold"));
        let steps = session.history_shape().0;
        let again = session.repeat_command().map(str::to_owned).expect("repeat");
        session.dispatch_chrome(&again, &b2).expect("repeat on B2");
        assert!(
            bold_at(&session, 0, 0) && bold_at(&session, 1, 1),
            "the new selection took it"
        );
        assert_eq!(session.history_shape().0, steps + 1, "one undo step");
        session.dispatch_chrome("edit.undo", &b2).expect("undo");
        assert!(
            bold_at(&session, 0, 0) && !bold_at(&session, 1, 1),
            "the undo took only the repeat"
        );
        assert_eq!(session.repeat_command(), None, "an undo is not repeatable");
        // A fill colour repeats with its colour, a clear is the last action and cannot repeat.
        session
            .dispatch_chrome("home.fill-color=FFFF00", &a1)
            .expect("fill");
        assert_eq!(session.repeat_command(), Some("home.fill-color=FFFF00"));
        session
            .dispatch_chrome("home.clear-contents", &a1)
            .expect("clear");
        assert_eq!(session.repeat_command(), None, "a clear forgets the fill");
        // Typing is an edit too.
        session.dispatch_chrome("home.italic", &a1).expect("italic");
        session
            .apply_raw(
                "setCellInput",
                json!({ "sheet": 0, "row": 0, "col": 0, "text": "x" }),
            )
            .expect("type");
        assert_eq!(session.repeat_command(), None, "typing forgets the italic");
        // Insert rows repeats on the new selection, once.
        let rows = |row: u32| SelectionTarget {
            range: format!("A{0}:B{0}", row + 1),
            ..SelectionTarget::cell(0, row, 0)
        };
        session
            .dispatch_chrome("cells.insert-rows", &rows(4))
            .expect("insert");
        assert_eq!(session.repeat_command(), Some("cells.insert-rows"));
        let steps = session.history_shape().0;
        let before = session.input_text(0, 11, 0);
        session
            .dispatch_chrome("cells.insert-rows", &rows(9))
            .expect("repeat insert");
        assert_eq!(session.history_shape().0, steps + 1, "one undo step");
        assert_eq!(
            session.input_text(0, 12, 0),
            before,
            "rows moved down by one"
        );
    }

    #[test]
    fn catches_insert_function_replacing_text_it_should_keep_or_leaving_the_caret_outside() {
        // Catches: Insert Function appending a call after the typed text instead of at the caret, losing the "=",
        // accepting a name the engine cannot calculate, or leaving the caret before the open parenthesis.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        let cell = SelectionTarget::cell(0, 2, 2);
        session.insert_function_call(&cell, "sum").expect("start");
        assert_eq!(session.cell().text(), "=SUM(");
        assert_eq!((session.cell().anchor(), session.cell().focus()), (5, 5));
        session.cell_mut().set_buffer("=1+()".into(), 4, 4);
        session
            .insert_function_call(&cell, "AVERAGE")
            .expect("insert");
        assert_eq!(session.cell().text(), "=1+(AVERAGE()");
        assert_eq!(
            session.cell().focus(),
            12,
            "inside the new call, after its ("
        );
        session.cell_mut().set_buffer("=1+2".into(), 1, 4);
        session
            .insert_function_call(&cell, "ABS")
            .expect("replace selection");
        assert_eq!(session.cell().text(), "=ABS(");
        session.cell_mut().set_buffer("text".into(), 4, 4);
        session
            .insert_function_call(&cell, "ABS")
            .expect("over text");
        assert_eq!(
            session.cell().text(),
            "=ABS(",
            "plain text is replaced by the formula"
        );
        let refused = session.insert_function_call(&cell, "NOSUCHFN");
        assert!(refused.is_err());
        assert_eq!(session.cell().text(), "=ABS(", "a refusal changes nothing");
    }

    #[test]
    fn ribbon_insert_delete_rows_and_columns_span_the_selection_and_undo() {
        // Catches: ribbon Insert/Delete Sheet Rows/Columns left unmapped (dead button) or acting on one line when several are selected.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        let at = |s: &EditorSession, r: u32, c: u32| s.input_text(0, r, c);
        let (a1, a3, c1) = (at(&session, 0, 0), at(&session, 2, 0), at(&session, 0, 2));
        let rows = SelectionTarget {
            sheet: 0,
            row: 0,
            col: 0,
            range: "A1:B2".into(),
            top_left: (0, 0),
            extra_ranges: Vec::new(),
        };
        let eff = session
            .dispatch_chrome("cells.insert-rows", &rows)
            .expect("insert");
        assert_eq!(eff, ChromeEffect::Applied { structure: true });
        assert_eq!(at(&session, 2, 0), a1, "two rows inserted above A1");
        assert_eq!(at(&session, 0, 0), "");
        session
            .dispatch_chrome("cells.delete-rows", &rows)
            .expect("delete");
        assert_eq!(at(&session, 0, 0), a1);
        assert_eq!(at(&session, 2, 0), a3);
        let cols = SelectionTarget {
            sheet: 0,
            row: 0,
            col: 0,
            range: "A1:B2".into(),
            top_left: (0, 0),
            extra_ranges: Vec::new(),
        };
        session
            .dispatch_chrome("cells.insert-columns", &cols)
            .expect("insert col");
        assert_eq!(at(&session, 0, 4), c1, "two columns inserted left of A");
        session
            .dispatch_chrome("cells.delete-columns", &cols)
            .expect("delete col");
        assert_eq!(at(&session, 0, 2), c1);
        session.dispatch_chrome("edit.undo", &cols).expect("undo");
        // Undo re-serialises numbers ("3.0" -> "3"), so compare values, not text.
        let num = |t: String| t.parse::<f64>().ok();
        assert_eq!(
            num(at(&session, 0, 4)),
            num(c1),
            "undo restores the inserted state"
        );
    }

    #[test]
    fn insert_and_delete_cells_shift_only_the_range_columns_undo_in_one_step_and_survive_save() {
        // Catches: Insert/Delete Cells (shift down/up) moving the neighbouring columns, taking more than one undo step, or not surviving a save and reopen.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        session.host_mut().load_carried(&bytes).expect("carried");
        let at = |s: &EditorSession, r: u32, c: u32| s.input_text(0, r, c);
        let (a1, a2, b1, b2) = (
            at(&session, 0, 0),
            at(&session, 1, 0),
            at(&session, 0, 1),
            at(&session, 1, 1),
        );
        let steps = |s: &EditorSession| s.session.history.done().len();
        let target = SelectionTarget {
            sheet: 0,
            row: 0,
            col: 0,
            range: "A1".into(),
            top_left: (0, 0),
            extra_ranges: Vec::new(),
        };
        let before = steps(&session);
        session
            .dispatch_chrome("cells.insert-shift-down", &target)
            .expect("insert");
        assert_eq!(steps(&session), before + 1, "one undo step");
        assert_eq!(at(&session, 0, 0), "");
        assert_eq!(at(&session, 1, 0), a1);
        assert_eq!(at(&session, 2, 0), a2);
        assert_eq!(
            (at(&session, 0, 1), at(&session, 1, 1)),
            (b1.clone(), b2.clone()),
            "column B stays"
        );
        let reopened = EditorSession::open(&session.save(&bytes).expect("save")).expect("reopen");
        assert_eq!(
            at(&reopened, 1, 0),
            a1,
            "the shift survives save and reopen"
        );
        assert_eq!(at(&reopened, 0, 1), b1);
        session
            .dispatch_chrome("cells.delete-shift-up", &target)
            .expect("delete");
        assert_eq!(at(&session, 0, 0), a1);
        assert_eq!(steps(&session), before + 2);
        session.dispatch_chrome("edit.undo", &target).expect("undo");
        assert_eq!(at(&session, 0, 0), "", "one undo reverts the whole delete");
        assert_eq!(at(&session, 1, 0), a1);
    }

    #[test]
    fn fill_range_is_one_undo_step_and_extends_the_series() {
        // Catches: a fill-handle drag leaving partial cells on undo, or taking several undo steps.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        let at = |s: &EditorSession, r: u32| {
            let t = s.input_text(0, r, 20);
            t.strip_suffix(".0").map_or(t.clone(), str::to_owned)
        };
        session
            .apply_raw(
                "setCellInput",
                json!({"sheet":0,"row":0,"col":20,"text":"1"}),
            )
            .unwrap();
        session
            .apply_raw(
                "setCellInput",
                json!({"sheet":0,"row":1,"col":20,"text":"3"}),
            )
            .unwrap();
        session
            .apply_raw(
                "fillRange",
                json!({"sheet":0,"range":"U1:U2","direction":"down","count":2,"mode":"series"}),
            )
            .unwrap();
        assert_eq!((at(&session, 2), at(&session, 3)), ("5".into(), "7".into()));
        let target = SelectionTarget {
            sheet: 0,
            row: 0,
            col: 20,
            range: "U1".into(),
            top_left: (0, 0),
            extra_ranges: Vec::new(),
        };
        session.dispatch_chrome("edit.undo", &target).unwrap();
        assert_eq!((at(&session, 2), at(&session, 3)), ("".into(), "".into()));
        assert_eq!(at(&session, 1), "3");
    }

    fn cf_part(bytes: &[u8], part: &str) -> String {
        let mut package = nitro_xml_opc::opc::Package::open(bytes).expect("package");
        package
            .text(part)
            .expect("text")
            .expect("part exists")
            .to_owned()
    }

    fn cf_target(range: &str) -> SelectionTarget {
        SelectionTarget {
            sheet: 0,
            row: 0,
            col: 0,
            range: range.into(),
            top_left: (0, 0),
            extra_ranges: Vec::new(),
        }
    }

    #[test]
    fn cf_authoring_saves_valid_rules_beside_untouched_ones_and_undoes() {
        // Catches: Home > Conditional Formatting writing nothing (or rewriting the rules the file
        // already had), a styled rule saved without its dxf, and undo leaving the rule painted.
        let bytes = cells_1k();
        let carried = "<conditionalFormatting sqref=\"B1:T10\"><cfRule type=\"colorScale\" priority=\"1\"><colorScale><cfvo type=\"min\"/><cfvo type=\"max\"/><color rgb=\"FFF8696B\"/><color rgb=\"FF63BE7B\"/></colorScale></cfRule></conditionalFormatting>";
        let mut session = EditorSession::open(&bytes).expect("open");
        assert_eq!(
            session.host().sheet(0).unwrap().conditional_formats.len(),
            1
        );

        session
            .dispatch_chrome("home.cf-bar-blue", &cf_target("U1:U20"))
            .expect("data bar");
        session
            .dispatch_chrome("home.cf-top10-items", &cf_target("V1:V20"))
            .expect("top 10");
        assert_eq!(
            session.host().sheet(0).unwrap().conditional_formats.len(),
            3
        );

        let saved = session.save(&bytes).expect("save");
        let sheet = cf_part(&saved, "xl/worksheets/sheet1.xml");
        assert!(
            sheet.contains(carried),
            "carried block must stay byte-identical"
        );
        assert!(
            sheet.contains("sqref=\"U1:U20\"><cfRule type=\"dataBar\" priority=\"2\">"),
            "{sheet}"
        );
        assert!(
            sheet.contains("type=\"top10\" dxfId=\"0\" priority=\"3\" rank=\"10\""),
            "{sheet}"
        );
        assert!(cf_part(&saved, "xl/styles.xml").contains("<dxfs count=\"1\"><dxf>"));

        let reopened = XlsxHost::open(&saved).expect("reopen");
        let blocks = &reopened.sheet(0).unwrap().conditional_formats;
        assert_eq!(blocks.len(), 3);
        match &blocks[2].rules[0] {
            ConditionalRule::Top10 { style, .. } => {
                assert!(style.fill.is_some(), "top 10 must reopen with its fill")
            }
            other => panic!("expected top10, got {other:?}"),
        }

        session
            .dispatch_chrome("edit.undo", &cf_target("V1"))
            .expect("undo");
        assert_eq!(
            session.host().sheet(0).unwrap().conditional_formats.len(),
            2
        );
        session
            .dispatch_chrome("edit.undo", &cf_target("V1"))
            .expect("undo");
        assert_eq!(
            session.host().sheet(0).unwrap().conditional_formats.len(),
            1
        );
        session
            .dispatch_chrome("edit.redo", &cf_target("V1"))
            .expect("redo");
        assert_eq!(
            session.host().sheet(0).unwrap().conditional_formats.len(),
            2
        );
    }

    #[test]
    fn cf_clear_rules_cuts_the_selection_and_clear_sheet_removes_everything() {
        // Catches: Clear Rules from Selected Cells leaving the selection coloured, dropping the
        // part of a rule outside the selection, or Clear Rules from Entire Sheet keeping blocks.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        session
            .dispatch_chrome("home.cf-clear-selection", &cf_target("B1:T5"))
            .expect("clear");
        let saved = session.save(&bytes).expect("save");
        let sheet = cf_part(&saved, "xl/worksheets/sheet1.xml");
        assert!(
            sheet.contains("<conditionalFormatting sqref=\"B6:T10\">"),
            "{sheet}"
        );

        session
            .dispatch_chrome("home.cf-clear-sheet", &cf_target("A1"))
            .expect("clear sheet");
        assert!(session
            .host()
            .sheet(0)
            .unwrap()
            .conditional_formats
            .is_empty());
        let saved = session.save(&bytes).expect("save");
        assert!(!cf_part(&saved, "xl/worksheets/sheet1.xml").contains("conditionalFormatting"));
        session
            .dispatch_chrome("edit.undo", &cf_target("A1"))
            .expect("undo");
        assert_eq!(
            session.host().sheet(0).unwrap().conditional_formats.len(),
            1
        );
    }

    #[test]
    fn fill_down_copies_the_top_row_with_formulas_translated_and_is_one_undo_step() {
        // Catches: Ctrl+D doing nothing, stepping a lone "Item 1" into a series, or leaving V7:V8 empty.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        let text = |s: &EditorSession, r: u32, c: u32| {
            let t = s.input_text(0, r, c);
            t.strip_suffix(".0").map_or(t.clone(), str::to_owned)
        };
        let set = |s: &mut EditorSession, r: u32, c: u32, t: &str| {
            s.apply_raw("setCellInput", json!({"sheet":0,"row":r,"col":c,"text":t}))
                .unwrap();
        };
        set(&mut session, 5, 21, "42");
        set(&mut session, 5, 22, "Item 1");
        set(&mut session, 5, 23, "=B2+C2");
        let mut target = SelectionTarget::cell(0, 5, 21);
        target.range = "V6:X8".into();
        session.dispatch_chrome("home.fill-down", &target).unwrap();
        for r in [6, 7] {
            assert_eq!(text(&session, r, 21), "42");
            assert_eq!(session.input_text(0, r, 22), "Item 1");
        }
        assert_eq!(session.input_text(0, 6, 23), "=B3+C3");
        assert_eq!(session.input_text(0, 7, 23), "=B4+C4");
        session.dispatch_chrome("edit.undo", &target).unwrap();
        assert_eq!(text(&session, 6, 21), "");
        assert_eq!(text(&session, 5, 21), "42");
    }

    #[test]
    fn autosum_guesses_the_run_above_then_left_stops_at_blank_and_text_and_undoes_in_one_step() {
        // Catches: AutoSum summing past a blank or a text header, ignoring the left fallback, or
        // needing several undo steps for a block of column totals.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        let set = |s: &mut EditorSession, r: u32, c: u32, t: &str| {
            s.apply_raw("setCellInput", json!({"sheet":0,"row":r,"col":c,"text":t}))
                .unwrap();
        };
        // Column X (23): header, 1, 2, blank, 3, 4, 5 then the target row 20.
        set(&mut session, 10, 23, "Header");
        for (i, v) in ["1", "2", "", "3", "4", "5"].iter().enumerate() {
            set(&mut session, 11 + i as u32, 23, v);
        }
        // On one cell AutoSum opens the formula for editing (Enter commits), nothing is written yet.
        let t = SelectionTarget::cell(0, 17, 23);
        session.dispatch_chrome("home.autosum", &t).unwrap();
        assert_eq!(session.cell().text(), "=SUM(X15:X17)");
        assert_eq!(session.input_text(0, 17, 23), "");
        assert!(session.commit_edit().unwrap());
        assert_eq!(session.input_text(0, 17, 23), "=SUM(X15:X17)");
        // Left fallback: nothing above Y1 (row 0), numbers to its left.
        set(&mut session, 40, 24, "7");
        set(&mut session, 40, 25, "9");
        let t = SelectionTarget::cell(0, 40, 26);
        session.dispatch_chrome("home.autosum-max", &t).unwrap();
        assert_eq!(session.cell().text(), "=MAX(Y41:Z41)");
        assert!(session.commit_edit().unwrap());
        assert_eq!(session.input_text(0, 40, 26), "=MAX(Y41:Z41)");
        // Nothing to add up: the empty call opens with the caret inside it.
        let t = SelectionTarget::cell(0, 60, 30);
        session.dispatch_chrome("home.autosum", &t).unwrap();
        assert_eq!(
            (session.cell().text(), session.cell().focus()),
            ("=SUM()", 5)
        );
        session.cancel_edit();
        // Block: totals in the row below for every column, one undo step.
        let mut block = SelectionTarget::cell(0, 11, 23);
        block.range = "X12:Y17".into();
        session
            .dispatch_chrome("home.autosum-count", &block)
            .unwrap();
        assert_eq!(session.input_text(0, 17, 23), "=COUNT(X12:X17)");
        assert_eq!(session.input_text(0, 17, 24), "=COUNT(Y12:Y17)");
        session.dispatch_chrome("edit.undo", &block).unwrap();
        assert_eq!(session.input_text(0, 17, 24), "");
        assert_eq!(session.input_text(0, 17, 23), "=SUM(X15:X17)");
    }

    #[test]
    fn catches_autosum_menu_functions_and_totals_not_surviving_save() {
        // Catches: #613 — an AutoSum menu entry writing the wrong function, the text header being summed,
        // an earlier total folded into a new total, a one-row selection's total not landing to its right,
        // or the totals (formula or cached value) being lost on save and reopen.
        use crate::model::DumpCellValue;
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        let set = |s: &mut EditorSession, r: u32, c: u32, t: &str| {
            s.apply_raw("setCellInput", json!({"sheet":0,"row":r,"col":c,"text":t}))
                .unwrap();
        };
        // Columns AB..AF (27..=31): a text header in row 101, then 2, 4, 6 in rows 102-104.
        let menu = [
            ("home.autosum", "SUM", 12.0),
            ("home.autosum-average", "AVERAGE", 4.0),
            ("home.autosum-count", "COUNT", 3.0),
            ("home.autosum-max", "MAX", 6.0),
            ("home.autosum-min", "MIN", 2.0),
        ];
        for (i, _) in menu.iter().enumerate() {
            let c = 27 + i as u32;
            set(&mut session, 100, c, "Qty");
            for (r, v) in [(101, "2"), (102, "4"), (103, "6")] {
                set(&mut session, r, c, v);
            }
        }
        let column = |c: u32| crate::address::format_address(&CellAddress { row: 0, col: c });
        for (i, (id, func, _)) in menu.iter().enumerate() {
            let c = 27 + i as u32;
            let col = column(c).trim_end_matches('1').to_owned();
            session
                .dispatch_chrome(id, &SelectionTarget::cell(0, 104, c))
                .unwrap();
            assert!(session.commit_edit().unwrap(), "{id}");
            assert_eq!(
                session.input_text(0, 104, c),
                format!("={func}({col}102:{col}104)"),
                "{id}: the header in row 101 stays out"
            );
        }
        // Under a total the run above ends at that total, and nothing is to its left: an empty call.
        session
            .dispatch_chrome("home.autosum", &SelectionTarget::cell(0, 105, 27))
            .unwrap();
        assert_eq!(session.cell().text(), "=SUM()");
        session.cancel_edit();
        // One row selected: the total goes in the next column, written at once.
        let mut row = SelectionTarget::cell(0, 101, 27);
        row.range = "AB102:AF102".into();
        session
            .dispatch_chrome("home.autosum-average", &row)
            .unwrap();
        assert_eq!(session.input_text(0, 101, 32), "=AVERAGE(AB102:AF102)");

        let saved = session.save_settled(&bytes).expect("save");
        let reopened = EditorSession::open(&saved).expect("reopen");
        let value = |r: u32, c: u32| {
            reopened.host().sheets[0]
                .cells
                .iter()
                .find(|cell| cell.row == r && cell.col == c)
                .map(|cell| cell.value.clone())
        };
        for (i, (id, func, want)) in menu.iter().enumerate() {
            let c = 27 + i as u32;
            assert!(
                reopened
                    .input_text(0, 104, c)
                    .starts_with(&format!("={func}(")),
                "{id} formula after reopen"
            );
            assert!(
                matches!(value(104, c), Some(DumpCellValue::Number(n)) if n == *want),
                "{id} value after reopen: {:?}",
                value(104, c)
            );
        }
        assert!(matches!(value(101, 32), Some(DumpCellValue::Number(n)) if n == 2.0));
    }

    #[test]
    fn enter_closes_the_parentheses_a_formula_left_open() {
        // Catches: `=SUM(X15:X17` committing as typed (#NAME?) instead of Excel's `=SUM(X15:X17)`, or
        // a plain-text cell that merely contains "(" being given a ")".
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        let t = SelectionTarget::cell(0, 17, 23);
        session
            .begin_edit(&t, Some("=SUM(X15:X17".to_owned()))
            .unwrap();
        assert!(session.commit_edit().unwrap());
        assert_eq!(session.input_text(0, 17, 23), "=SUM(X15:X17)");
        session
            .begin_edit(&t, Some("note (draft".to_owned()))
            .unwrap();
        assert!(session.commit_edit().unwrap());
        assert_eq!(session.input_text(0, 17, 23), "note (draft");
    }

    #[test]
    fn fill_right_and_one_row_fill_down_copy_from_the_neighbour() {
        // Catches: Ctrl+R ignored, and Ctrl+D on one cell not copying the cell above.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        session
            .apply_raw(
                "setCellInput",
                json!({"sheet":0,"row":10,"col":1,"text":"=A1"}),
            )
            .unwrap();
        let mut target = SelectionTarget::cell(0, 10, 1);
        target.range = "B11:D11".into();
        session.dispatch_chrome("home.fill-right", &target).unwrap();
        assert_eq!(session.input_text(0, 10, 2), "=B1");
        assert_eq!(session.input_text(0, 10, 3), "=C1");
        let below = SelectionTarget::cell(0, 11, 1);
        session.dispatch_chrome("home.fill-down", &below).unwrap();
        assert_eq!(session.input_text(0, 11, 1), "=A2");
    }

    #[test]
    fn set_cell_block_with_origin_translates_formulas_but_not_text() {
        // Catches: pasting a copied formula cell as its old references (or as nothing).
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        session
            .apply_raw(
                "setCellBlock",
                json!({"sheet":0,"row":3,"col":20,"fromRow":2,"fromCol":20,
                       "rows":[["=B2+C2","=$B$2"],["Item 1","7"]]}),
            )
            .unwrap();
        assert_eq!(session.input_text(0, 3, 20), "=B3+C3");
        assert_eq!(session.input_text(0, 3, 21), "=$B$2");
        assert_eq!(session.input_text(0, 4, 20), "Item 1");
    }

    fn block(top_left: (u32, u32), bottom_right: (u32, u32)) -> CellRange {
        CellRange {
            start: CellAddress {
                row: top_left.0,
                col: top_left.1,
            },
            end: CellAddress {
                row: bottom_right.0,
                col: bottom_right.1,
            },
        }
    }

    #[test]
    fn ctrl_enter_rebases_each_cell_skips_merged_cover_and_is_one_undo_step() {
        // Catches: Ctrl+Enter writing the formula verbatim into every cell (every row reading row 1), writing into the
        // covered cells of a merged block, or taking one undo step per cell.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        // The block is AO3001:AP3002; AP3002 is covered by the merged AO3002:AP3002.
        session
            .apply_raw(
                "mergeCells",
                json!({"sheet":0,"range":"AO3002:AP3002","mode":"merge"}),
            )
            .expect("merge");
        let t = SelectionTarget::cell(0, 3000, 40);
        session.begin_edit(&t, Some("=A1+$B$1".to_owned())).unwrap();
        let written = session
            .commit_edit_into(&[block((3000, 40), (3001, 41))])
            .unwrap()
            .expect("entered");
        assert_eq!(written, vec![(3000, 40), (3000, 41), (3001, 40)]);
        assert_eq!(session.input_text(0, 3000, 40), "=A1+$B$1");
        assert_eq!(session.input_text(0, 3000, 41), "=B1+$B$1");
        assert_eq!(session.input_text(0, 3001, 40), "=A2+$B$1");
        assert_eq!(session.input_text(0, 3001, 41), "", "covered by the merge");
        session.dispatch_chrome("edit.undo", &t).unwrap();
        for (row, col) in [(3000, 40), (3000, 41), (3001, 40)] {
            assert_eq!(session.input_text(0, row, col), "", "R{row}C{col}");
        }
    }

    #[test]
    fn ctrl_enter_over_too_many_cells_is_refused_and_keeps_the_editor_open() {
        // Catches: a whole-column Ctrl+Enter building a million-cell edit (a hung tab), or one that is refused after the
        // text was already taken from the editor, losing what was typed.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        let t = SelectionTarget::cell(0, 3000, 40);
        session.begin_edit(&t, Some("7".to_owned())).unwrap();
        let err = session
            .commit_edit_into(&[block((0, 40), (1_048_575, 40))])
            .expect_err("too many cells");
        assert!(
            err.to_string().contains("enter_selection_too_large"),
            "{err}"
        );
        assert!(session.cell().is_editing());
        assert_eq!(session.cell().text(), "7");
        assert_eq!(session.input_text(0, 3000, 40), "");
    }

    #[test]
    fn format_size_and_view_edits_do_not_recalculate() {
        // Catches: bold on a whole column, a column width or the zoom rebuilding and recalculating the whole
        // workbook (seconds on 100,000 formulas). A recalculation would give RAND a new value.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        session
            .apply_raw(
                "setCellInput",
                serde_json::json!({"sheet": 0, "row": 0, "col": 20, "text": "=RAND()"}),
            )
            .expect("formula");
        let rand = |session: &EditorSession| {
            session.host().sheets[0]
                .cells
                .iter()
                .find(|cell| cell.row == 0 && cell.col == 20)
                .and_then(|cell| match &cell.value {
                    crate::model::DumpCellValue::Number(n) => Some(*n),
                    crate::model::DumpCellValue::NumberRaw(raw) => raw.parse().ok(),
                    _ => None,
                })
                .expect("U1 holds a number")
        };
        let before = rand(&session);
        let undo = SelectionTarget::cell(0, 0, 0);
        for (id, args) in [
            (
                "applyStyle",
                serde_json::json!({"sheet": 0, "range": "B:B", "patch": {"font": {"bold": true}}}),
            ),
            (
                "applyStyle",
                serde_json::json!({"sheet": 0, "range": "B2:C9", "patch": {"numFmt": "0.00"}}),
            ),
            (
                "setColumnWidth",
                serde_json::json!({"sheet": 0, "cols": [1], "width": 20}),
            ),
            ("setSheetView", serde_json::json!({"sheet": 0, "zoom": 120})),
            (
                "setHidden",
                serde_json::json!({"sheet": 0, "axis": "col", "indices": [3], "hidden": true}),
            ),
        ] {
            session.apply_raw(id, args).expect(id);
            assert_eq!(rand(&session), before, "{id} must not recalculate");
            session.dispatch_chrome("edit.undo", &undo).expect("undo");
            assert_eq!(rand(&session), before, "undo of {id} must not recalculate");
            session.dispatch_chrome("edit.redo", &undo).expect("redo");
            assert_eq!(rand(&session), before, "redo of {id} must not recalculate");
        }
        // A value edit still recalculates the volatile formula.
        session
            .apply_raw(
                "setCellInput",
                serde_json::json!({"sheet": 0, "row": 0, "col": 21, "text": "5"}),
            )
            .expect("value");
        assert_ne!(rand(&session), before, "a value edit recalculates RAND");
    }

    #[test]
    fn a_sort_recalculates_from_its_cells_and_its_undo_restores_them() {
        // Catches: a sort that keeps a moved formula's stored result although it now reads another row, or a
        // formula outside the range that reads the sorted cells; or an undo that leaves sorted cells, cells
        // the sort filled, or a moved note behind (the sort now snapshots and recalculates only its range).
        let mut session = EditorSession::open(&cells_1k()).expect("open");
        let set = |session: &mut EditorSession, row: u32, col: u32, text: &str| {
            session
                .apply_raw(
                    "setCellInput",
                    serde_json::json!({"sheet": 0, "row": row, "col": col, "text": text}),
                )
                .expect(text);
        };
        // AY holds 30 down to 1 with gaps in AZ; AZ reads its own row and BC, which the sort leaves in place.
        for row in 0..30u32 {
            set(&mut session, row, 50, &(30 - row).to_string());
            set(&mut session, row, 54, &(row * 10).to_string());
            if row % 3 != 0 {
                set(
                    &mut session,
                    row,
                    51,
                    &format!("=AY{}*2+BC{}", row + 1, row + 1),
                );
            }
        }
        let outside = [
            "=SUM(AY1:AY5)",
            "=AY3",
            "=MATCH(1,AY1:AY30,0)",
            "=SUM(AZ1:AZ30)",
            "=AZ2",
            "=COUNTA(AZ1:AZ10)",
        ];
        for (row, formula) in outside.iter().enumerate() {
            set(&mut session, row as u32, 56, formula);
        }
        let check = |session: &EditorSession, what: &str| {
            let host = session.host();
            for ((sheet, row, col), want) in crate::editor::session_calc::full_formula_values(host)
            {
                let cell = host.sheets[sheet as usize]
                    .cells
                    .iter()
                    .find(|cell| cell.row == row && cell.col == col)
                    .expect("formula cell");
                assert_eq!(
                    cell.value, want,
                    "{what}: {:?} at R{row}C{col}",
                    cell.formula
                );
            }
        };
        check(&session, "typed");
        // A snapshot keeps a typed number as its text; both are the same number.
        let shown = |value: &crate::model::DumpCellValue| match value {
            crate::model::DumpCellValue::NumberRaw(raw) => raw
                .parse::<f64>()
                .map(|n| format!("{:?}", crate::model::DumpCellValue::Number(n)))
                .unwrap_or_else(|_| format!("{value:?}")),
            other => format!("{other:?}"),
        };
        let before: Vec<_> = {
            let mut cells: Vec<_> = session.host().sheets[0]
                .cells
                .iter()
                .map(|c| (c.row, c.col, c.formula.clone(), shown(&c.value)))
                .collect();
            cells.sort();
            cells
        };
        session
            .apply_raw(
                "sortRange",
                serde_json::json!({"sheet": 0, "row": 0, "col": 50, "range": "AY1:AZ30", "header": false}),
            )
            .expect("sort");
        let step = session.session.history.done().last().expect("sort step");
        assert!(
            matches!(step.change.kind, ChangeKind::Cells) && !step.structural,
            "a sort of 60 cells snapshots its cells, not the workbook"
        );
        let first = session.host().sheets[0]
            .cells
            .iter()
            .find(|c| c.row == 0 && c.col == 50)
            .map(|c| format!("{:?}", c.value));
        assert!(first.is_some_and(|v| v.contains('1')), "sorted A to Z");
        check(&session, "sorted");
        let undo = SelectionTarget::cell(0, 0, 0);
        session.dispatch_chrome("edit.undo", &undo).expect("undo");
        check(&session, "undone");
        let after: Vec<_> = {
            let mut cells: Vec<_> = session.host().sheets[0]
                .cells
                .iter()
                .map(|c| (c.row, c.col, c.formula.clone(), shown(&c.value)))
                .collect();
            cells.sort();
            cells
        };
        let gone: Vec<_> = before.iter().filter(|c| !after.contains(c)).collect();
        let extra: Vec<_> = after.iter().filter(|c| !before.contains(c)).collect();
        assert!(
            gone.is_empty() && extra.is_empty(),
            "undo puts every cell back, and empties those the sort filled: missing {gone:?}, extra {extra:?}"
        );
        session.dispatch_chrome("edit.redo", &undo).expect("redo");
        check(&session, "redone");
    }

    #[test]
    fn a_filter_recalculates_the_subtotals_and_its_undo_shows_the_rows_again() {
        // Catches: a filter that leaves SUBTOTAL or AGGREGATE counting the rows it hid (or, undone, not
        // counting the rows it shows again); filters now recalculate only what reads hidden rows. Also
        // SUBTOTAL(9) counting rows a filter hid (Excel skips them for every function number) while still
        // counting a row hidden by hand.
        let mut session = EditorSession::open(&cells_1k()).expect("open");
        let set = |session: &mut EditorSession, row: u32, col: u32, text: &str| {
            session
                .apply_raw(
                    "setCellInput",
                    serde_json::json!({"sheet": 0, "row": row, "col": col, "text": text}),
                )
                .expect(text);
        };
        set(&mut session, 0, 50, "kind");
        set(&mut session, 0, 51, "amount");
        for row in 1..=20u32 {
            set(&mut session, row, 50, if row % 2 == 0 { "a" } else { "b" });
            set(&mut session, row, 51, &row.to_string());
        }
        let outside = [
            "=SUBTOTAL(9,AZ2:AZ21)",
            "=SUBTOTAL(109,AZ2:AZ21)",
            "=SUBTOTAL(3,AY2:AY21)",
            "=AGGREGATE(9,5,AZ2:AZ21)",
            "=SUM(AZ2:AZ21)",
        ];
        for (row, formula) in outside.iter().enumerate() {
            set(&mut session, row as u32, 56, formula);
        }
        let check = |session: &EditorSession, what: &str| {
            let host = session.host();
            for ((sheet, row, col), want) in crate::editor::session_calc::full_formula_values(host)
            {
                let cell = host.sheets[sheet as usize]
                    .cells
                    .iter()
                    .find(|cell| cell.row == row && cell.col == col)
                    .expect("formula cell");
                assert_eq!(
                    cell.value, want,
                    "{what}: {:?} at R{row}C{col}",
                    cell.formula
                );
            }
        };
        let at = |session: &EditorSession, row: u32| {
            session.host().sheets[0]
                .cells
                .iter()
                .find(|c| c.row == row && c.col == 56)
                .map(|c| format!("{:?}", c.value))
                .unwrap_or_default()
        };
        // SUBTOTAL(109, ...).
        let total = |session: &EditorSession| at(session, 1);
        check(&session, "typed");
        let all = total(&session);
        let all_nine = at(&session, 0);
        assert_eq!(all_nine, "Number(210.0)");
        session
            .apply_raw(
                "toggleAutoFilter",
                serde_json::json!({"sheet": 0, "row": 0, "col": 50, "range": "AY1:AZ21"}),
            )
            .expect("filter on");
        session
            .apply_raw(
                "applyColumnFilter",
                serde_json::json!({"sheet": 0, "colId": 0, "values": ["a"]}),
            )
            .expect("filter a");
        let step = session.session.history.done().last().expect("filter step");
        assert!(
            step.change.ranges.is_empty(),
            "a filter changes no cell ranges"
        );
        check(&session, "filtered");
        assert_ne!(total(&session), all, "SUBTOTAL leaves out the hidden rows");
        // Only the even rows 2..20 hold "a": 110.
        assert_eq!(
            at(&session, 0),
            "Number(110.0)",
            "SUBTOTAL(9) leaves out rows a filter hid"
        );
        assert_eq!(
            at(&session, 2),
            "Number(10.0)",
            "SUBTOTAL(3) counts shown rows"
        );
        // The same file saved and calculated from its bytes knows which rows the filter hid.
        let saved = session.save(&cells_1k()).expect("save");
        let mut reopened = crate::formula::load_calc_engine(&saved).expect("load");
        reopened.recalculate_all();
        let reloaded = reopened
            .export_calculated()
            .into_iter()
            .find(|cell| cell.sheet == 0 && cell.row == 0 && cell.col == 56)
            .map(|cell| format!("{:?}", cell.value));
        assert_eq!(
            reloaded.as_deref(),
            Some("Number(110.0)"),
            "SUBTOTAL(9) after reopening"
        );
        let undo = SelectionTarget::cell(0, 0, 0);
        session.dispatch_chrome("edit.undo", &undo).expect("undo");
        check(&session, "undone");
        assert_eq!(total(&session), all, "undo counts every row again");
        session.dispatch_chrome("edit.redo", &undo).expect("redo");
        check(&session, "redone");
        session
            .apply_raw("clearAutoFilter", serde_json::json!({"sheet": 0}))
            .expect("clear");
        check(&session, "cleared");
        assert_eq!(total(&session), all, "a cleared filter shows every row");
        // A later typed value marks only its own readers, not every formula.
        assert!(!session.host().all_formulas_stale);
        set(&mut session, 2, 51, "100");
        check(&session, "typed after filter");
        // A row hidden by hand, with no filter: SUBTOTAL(9) still counts it, SUBTOTAL(109) does not.
        let nine = at(&session, 0);
        session
            .apply_raw(
                "setHidden",
                serde_json::json!({"sheet": 0, "axis": "row", "indices": [2], "hidden": true}),
            )
            .expect("hide");
        check(&session, "hidden by hand");
        assert_eq!(
            at(&session, 0),
            nine,
            "SUBTOTAL(9) counts a row hidden by hand"
        );
        assert_ne!(total(&session), nine, "SUBTOTAL(109) skips it");
    }

    #[test]
    fn row_and_column_shifts_and_their_undo_keep_every_result_right() {
        // Catches: an inserted or deleted row or column (or its undo) keeping a stored result it changed: a
        // range that grew or lost its last row, ROW() of a moved cell, a reference deleted to #REF!, or a
        // formula on another sheet that reads the moved cells.
        let mut session = EditorSession::open(&cells_1k()).expect("open");
        let set = |session: &mut EditorSession, sheet: u32, row: u32, col: u32, text: &str| {
            session
                .apply_raw(
                    "setCellInput",
                    serde_json::json!({"sheet": sheet, "row": row, "col": col, "text": text}),
                )
                .expect(text);
        };
        for row in 0..30u32 {
            set(&mut session, 0, row, 50, &(row + 1).to_string());
        }
        session
            .apply_raw("addSheet", serde_json::json!({"at": 1}))
            .expect("sheet");
        let name = session.host().sheets[0].name.clone();
        let formulas = [
            "=SUM(AY1:AY30)",
            "=ROW()",
            "=ROW(AY10)",
            "=AY15*2",
            "=COUNTA(AY5:AY12)",
            "=ROWS(AY1:AY30)",
            "=SUM(AY20:AY25)",
            "=AY25",
            "=MATCH(7,AY1:AY30,0)",
            "=INDEX(AY1:AY30,5)",
            "=AVERAGE(AY10:AY12)",
            "=COUNTBLANK(AY1:AY40)",
            "=COLUMN(AY1)",
            "=SUM(AY21:AY22)",
            "=BA1+1",
            "=RAND()",
        ];
        for (row, formula) in formulas.iter().enumerate() {
            set(&mut session, 0, row as u32, 52, formula);
        }
        set(&mut session, 1, 0, 0, &format!("='{name}'!AY10*3"));
        set(&mut session, 1, 1, 0, &format!("=SUM('{name}'!AY1:AY30)"));
        set(&mut session, 1, 2, 0, &format!("=ROW('{name}'!AY10)"));
        let check = |session: &EditorSession, what: &str| {
            let number = |value: &crate::model::DumpCellValue| match value {
                crate::model::DumpCellValue::NumberRaw(raw) => raw
                    .parse::<f64>()
                    .map(crate::model::DumpCellValue::Number)
                    .unwrap_or_else(|_| value.clone()),
                other => other.clone(),
            };
            let host = session.host();
            for ((sheet, row, col), want) in crate::editor::session_calc::full_formula_values(host)
            {
                let cell = host.sheets[sheet as usize]
                    .cells
                    .iter()
                    .find(|cell| cell.row == row && cell.col == col)
                    .expect("formula cell");
                if cell.formula.as_deref().is_some_and(|f| f.contains("RAND")) {
                    continue;
                }
                assert_eq!(
                    number(&cell.value),
                    number(&want),
                    "{what}: {:?} at sheet {sheet} R{row}C{col}",
                    cell.formula
                );
            }
        };
        check(&session, "typed");
        let undo = SelectionTarget::cell(0, 0, 0);
        let steps = [
            ("insertRows", 5, 2),
            ("deleteRows", 20, 3),
            ("insertColumns", 51, 1),
            ("deleteRows", 0, 1),
            ("deleteColumns", 50, 1),
            ("insertRows", 40, 1),
        ];
        for (id, at, count) in steps {
            session
                .apply_raw(
                    id,
                    serde_json::json!({"sheet": 0, "at": at, "count": count}),
                )
                .expect(id);
            check(&session, id);
        }
        for (id, ..) in steps.iter().rev() {
            session.dispatch_chrome("edit.undo", &undo).expect("undo");
            check(&session, &format!("undo of {id}"));
        }
        for (id, ..) in steps {
            session.dispatch_chrome("edit.redo", &undo).expect("redo");
            check(&session, &format!("redo of {id}"));
        }
    }

    #[test]
    fn a_paste_past_4096_cells_snapshots_and_recalculates_its_cells() {
        // Catches: a 5,000-cell paste copying the whole workbook for undo and recalculating every formula, or
        // the banded cell snapshot leaving pasted cells behind on undo or a formula reading them stale.
        let mut session = EditorSession::open(&cells_1k()).expect("open");
        for (row, text) in ["=SUM(BI1:BI5000)", "=BI4999*2", "=COUNT(BI:BI)"]
            .iter()
            .enumerate()
        {
            session
                .apply_raw(
                    "setCellInput",
                    serde_json::json!({"sheet": 0, "row": row, "col": 62, "text": text}),
                )
                .expect(text);
        }
        let value = |session: &EditorSession, row: u32| {
            session.host().sheets[0]
                .cells
                .iter()
                .find(|cell| cell.row == row && cell.col == 62)
                .and_then(|cell| match &cell.value {
                    crate::model::DumpCellValue::Number(n) => Some(*n),
                    crate::model::DumpCellValue::NumberRaw(raw) => raw.parse().ok(),
                    _ => None,
                })
                .unwrap_or(f64::NAN)
        };
        let pasted = |session: &EditorSession| {
            session.host().sheets[0]
                .cells
                .iter()
                .filter(|cell| cell.col == 60)
                .count()
        };
        let block: Vec<Value> = (1..=5000).map(|i| json!([i.to_string()])).collect();
        session
            .apply_raw(
                "setCellBlock",
                json!({"sheet": 0, "row": 0, "col": 60, "rows": block}),
            )
            .expect("paste");
        let step = session.session.history.done().last().expect("step");
        assert!(!step.structural, "a paste is not a whole-workbook step");
        assert_eq!(step.change.ranges.len(), 2, "two bands of rows");
        let full = (value(&session, 0), value(&session, 1), value(&session, 2));
        assert_eq!(full, (12_502_500.0, 9998.0, 5000.0));
        let undo = SelectionTarget::cell(0, 0, 0);
        session.dispatch_chrome("edit.undo", &undo).expect("undo");
        assert!(
            matches!(session.restored_scope(), Some(RestoredScope::Cells { .. })),
            "undo puts back only the pasted cells"
        );
        assert_eq!(pasted(&session), 0, "undo removes every pasted cell");
        assert_eq!(
            (value(&session, 0), value(&session, 1), value(&session, 2)),
            (0.0, 0.0, 0.0)
        );
        session.dispatch_chrome("edit.redo", &undo).expect("redo");
        assert_eq!(pasted(&session), 5000);
        assert_eq!(
            (value(&session, 0), value(&session, 1), value(&session, 2)),
            full
        );
    }

    #[test]
    fn size_and_hide_undo_restore_only_the_sheet_layout() {
        // Catches: undoing a column width, row height or hidden row copying the whole workbook back (and the
        // viewer re-reading every cell), or the sheet-sized snapshot losing a height, a hidden flag or SUBTOTAL's
        // answer over hidden rows.
        let mut session = EditorSession::open(&cells_1k()).expect("open");
        for row in 0..5u32 {
            session
                .apply_raw(
                    "setCellInput",
                    serde_json::json!({"sheet": 0, "row": row, "col": 30, "text": "1"}),
                )
                .expect("number");
        }
        session
            .apply_raw(
                "setCellInput",
                serde_json::json!({"sheet": 0, "row": 6, "col": 30, "text": "=SUBTOTAL(109,AE1:AE5)"}),
            )
            .expect("subtotal");
        let total = |session: &EditorSession| {
            session.host().sheets[0]
                .cells
                .iter()
                .find(|cell| cell.row == 6 && cell.col == 30)
                .and_then(|cell| match &cell.value {
                    crate::model::DumpCellValue::Number(n) => Some(*n),
                    crate::model::DumpCellValue::NumberRaw(raw) => raw.parse().ok(),
                    _ => None,
                })
                .expect("AE7 holds a number")
        };
        let layout = |session: &EditorSession| {
            let sh = &session.host().sheets[0];
            serde_json::json!({
                "columns": sh.columns.iter().map(|c| c.to_json()).collect::<Vec<_>>(),
                "rows": sh.row_info.iter().map(|(r, i)| (r, i.to_json())).collect::<Vec<_>>(),
                "default": sh.default_col_width,
            })
        };
        assert_eq!(total(&session), 5.0);
        let undo = SelectionTarget::cell(0, 0, 0);
        for (id, args, hidden_total) in [
            (
                "setColumnWidth",
                serde_json::json!({"sheet": 0, "cols": [1, 2], "width": 31}),
                5.0,
            ),
            (
                "setRowHeight",
                serde_json::json!({"sheet": 0, "rows": [3], "height": 40}),
                5.0,
            ),
            (
                "setHidden",
                serde_json::json!({"sheet": 0, "axis": "row", "indices": [1, 2], "hidden": true}),
                3.0,
            ),
            (
                "setDefaultColumnWidth",
                serde_json::json!({"sheet": 0, "width": 12}),
                5.0,
            ),
        ] {
            let before = layout(&session);
            session.apply_raw(id, args).expect(id);
            let after = layout(&session);
            assert_ne!(before, after, "{id} changes the layout");
            assert_eq!(total(&session), hidden_total, "{id}");
            session.dispatch_chrome("edit.undo", &undo).expect("undo");
            assert!(
                matches!(
                    session.restored_scope(),
                    Some(RestoredScope::Layout { sheet: 0, .. })
                ),
                "undo of {id} restores only the layout, got {:?}",
                session.restored_scope()
            );
            assert_eq!(layout(&session), before, "undo of {id}");
            assert_eq!(total(&session), 5.0, "undo of {id}");
            session.dispatch_chrome("edit.redo", &undo).expect("redo");
            assert_eq!(layout(&session), after, "redo of {id}");
            assert_eq!(total(&session), hidden_total, "redo of {id}");
            session
                .dispatch_chrome("edit.undo", &undo)
                .expect("undo again");
            assert_eq!(layout(&session), before, "second undo of {id}");
        }
    }

    #[test]
    fn criteria_sums_follow_edits_to_the_blocks_they_read() {
        // Catches: SUMIFS reusing a block of numbers it read before an edit, an undo or a formula inside
        // the block changed, and so showing a stale total.
        let bytes = cells_1k();
        let mut session = EditorSession::open(&bytes).expect("open");
        let rows: Vec<serde_json::Value> = (1..=40)
            .map(|i| serde_json::json!([format!("{i}")]))
            .collect();
        session
            .apply_raw(
                "setCellBlock",
                serde_json::json!({"sheet": 0, "row": 0, "col": 23, "rows": rows}),
            )
            .expect("block");
        let input = |session: &mut EditorSession, row: u32, col: u32, text: &str| {
            session
                .apply_raw(
                    "setCellInput",
                    serde_json::json!({"sheet": 0, "row": row, "col": col, "text": text}),
                )
                .expect("input");
        };
        // Y1 reads a block of plain numbers; Z1 reads one that holds a formula (X40 = X1*10).
        input(&mut session, 0, 24, "=SUMIFS(X1:X39,X1:X39,\">0\")");
        input(&mut session, 39, 23, "=X1*10");
        input(&mut session, 0, 25, "=SUMIFS(X1:X40,X1:X40,\">0\")");
        let value = |session: &EditorSession, col: u32| {
            session.host().sheets[0]
                .cells
                .iter()
                .find(|cell| cell.row == 0 && cell.col == col)
                .and_then(|cell| match &cell.value {
                    crate::model::DumpCellValue::Number(n) => Some(*n),
                    crate::model::DumpCellValue::NumberRaw(raw) => raw.parse().ok(),
                    _ => None,
                })
                .expect("a number")
        };
        assert_eq!(value(&session, 24), 780.0);
        assert_eq!(value(&session, 25), 790.0);
        input(&mut session, 4, 23, "100");
        assert_eq!(value(&session, 24), 875.0, "Y1 sees the new X5");
        let undo = SelectionTarget::cell(0, 0, 0);
        session.dispatch_chrome("edit.undo", &undo).expect("undo");
        assert_eq!(value(&session, 24), 780.0, "Y1 after undo");
        input(&mut session, 5, 23, "0");
        assert_eq!(
            value(&session, 24),
            774.0,
            "Y1 after an edit that follows an undo"
        );
        input(&mut session, 0, 23, "2");
        assert_eq!(
            value(&session, 25),
            774.0 + 1.0 + 20.0,
            "Z1 sees X1 and the formula that reads it"
        );
    }

    #[test]
    fn repeated_criteria_share_one_match_and_still_follow_edits() {
        // Catches: SUMIFS, COUNTIFS and AVERAGEIFS that repeat a criterion over one range sharing a match
        // the run kept, and so showing a total from before an edit, an undo, or a formula inside the range
        // that changed in the same recalculation.
        let mut session = EditorSession::open(&cells_1k()).expect("open");
        let rows: Vec<serde_json::Value> = (1..=40)
            .map(|i| serde_json::json!([format!("{i}"), format!("{i}")]))
            .collect();
        // W1:W40 and X1:X40 hold 1 to 40.
        session
            .apply_raw(
                "setCellBlock",
                serde_json::json!({"sheet": 0, "row": 0, "col": 22, "rows": rows}),
            )
            .expect("block");
        let input = |session: &mut EditorSession, row: u32, col: u32, text: &str| {
            session
                .apply_raw(
                    "setCellInput",
                    serde_json::json!({"sheet": 0, "row": row, "col": col, "text": text}),
                )
                .expect("input");
        };
        // W5 reads X1, so W1:W40 holds a formula.
        input(&mut session, 4, 22, "=X1*3");
        let limit = |i: u32| (i % 3) * 10;
        for i in 0..30 {
            let k = limit(i);
            input(
                &mut session,
                i,
                26,
                &format!("=SUMIFS($X$1:$X$40,$X$1:$X$40,\">\"&{k})"),
            );
            input(
                &mut session,
                i,
                27,
                &format!("=COUNTIFS($X$1:$X$40,\">\"&{k})"),
            );
            input(
                &mut session,
                i,
                28,
                &format!("=AVERAGEIFS($X$1:$X$40,$X$1:$X$40,\">\"&{k})"),
            );
            input(
                &mut session,
                i,
                29,
                &format!("=SUMIFS($W$1:$W$40,$W$1:$W$40,\">\"&{k})"),
            );
        }
        let value = |session: &EditorSession, row: u32, col: u32| {
            session.host().sheets[0]
                .cells
                .iter()
                .find(|cell| cell.row == row && cell.col == col)
                .and_then(|cell| match &cell.value {
                    crate::model::DumpCellValue::Number(n) => Some(*n),
                    crate::model::DumpCellValue::NumberRaw(raw) => raw.parse().ok(),
                    _ => None,
                })
                .expect("a number")
        };
        // What every formula should show when X holds `xs` and W holds `ws`.
        let check = |session: &EditorSession, xs: &[f64], ws: &[f64], when: &str| {
            for i in 0..30 {
                let k = f64::from(limit(i));
                let over: Vec<f64> = xs.iter().copied().filter(|x| *x > k).collect();
                let sum: f64 = over.iter().sum();
                let w_sum: f64 = ws.iter().filter(|w| **w > k).sum();
                assert_eq!(value(session, i, 26), sum, "SUMIFS row {i} {when}");
                assert_eq!(
                    value(session, i, 27),
                    over.len() as f64,
                    "COUNTIFS row {i} {when}"
                );
                assert_eq!(
                    value(session, i, 28),
                    sum / over.len() as f64,
                    "AVERAGEIFS row {i} {when}"
                );
                assert_eq!(value(session, i, 29), w_sum, "W SUMIFS row {i} {when}");
            }
            let host = session.host();
            for ((sheet, row, col), want) in crate::editor::session_calc::full_formula_values(host)
            {
                let got = host.sheets[sheet as usize]
                    .cells
                    .iter()
                    .find(|cell| cell.row == row && cell.col == col)
                    .map(|cell| cell.value.clone());
                assert_eq!(got, Some(want), "{row},{col} {when}");
            }
        };
        let xs: Vec<f64> = (1..=40).map(f64::from).collect();
        let ws_of = |xs: &[f64]| -> Vec<f64> {
            let mut ws: Vec<f64> = (1..=40).map(f64::from).collect();
            ws[4] = xs[0] * 3.0;
            ws
        };
        check(&session, &xs, &ws_of(&xs), "at first");
        input(&mut session, 0, 23, "100");
        let mut edited = xs.clone();
        edited[0] = 100.0;
        check(&session, &edited, &ws_of(&edited), "after X1 = 100");
        session
            .dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 23))
            .expect("undo");
        check(&session, &xs, &ws_of(&xs), "after undo");
        input(&mut session, 9, 23, "-5");
        let mut edited = xs.clone();
        edited[9] = -5.0;
        check(&session, &edited, &ws_of(&edited), "after X10 = -5");
    }

    #[test]
    fn inserted_and_deleted_rows_keep_every_formula_following_its_cells() {
        // Catches: a row insert, row delete, column insert, or the undo of one, moving the formulas'
        // precedents along instead of reading every formula again, and losing a reference the move grew or a
        // delete cut short, so a later edit to a cell next to the change leaves a total stale.
        let mut session = EditorSession::open(&cells_1k()).expect("open");
        let rows: Vec<serde_json::Value> = (1..=20)
            .map(|i| serde_json::json!([format!("{i}")]))
            .collect();
        // X1:X20 hold 1 to 20.
        session
            .apply_raw(
                "setCellBlock",
                serde_json::json!({"sheet": 0, "row": 0, "col": 23, "rows": rows}),
            )
            .expect("block");
        let input = |session: &mut EditorSession, row: u32, col: u32, text: &str| {
            session
                .apply_raw(
                    "setCellInput",
                    serde_json::json!({"sheet": 0, "row": row, "col": col, "text": text}),
                )
                .expect("input");
        };
        for i in 0..20 {
            input(&mut session, i, 24, &format!("=X{}*2", i + 1));
        }
        for (row, formula) in [
            "=SUM(X1:X20)",
            "=SUM($X$5:$X$8)",
            "=X10+X11",
            "=SUM(X1:X6)",
            "=SUM(X9:X20)",
            "=ROW(X12)",
            "=SUM(X:X)",
            "=SUMIFS(X1:X20,X1:X20,\">5\")",
            "=SUM(Y7:Y9)",
        ]
        .iter()
        .enumerate()
        {
            input(&mut session, row as u32, 26, formula);
        }
        let check = |session: &EditorSession, when: &str| {
            let host = session.host();
            for ((sheet, row, col), want) in crate::editor::session_calc::full_formula_values(host)
            {
                let got = host.sheets[sheet as usize]
                    .cells
                    .iter()
                    .find(|cell| cell.row == row && cell.col == col)
                    .map(|cell| cell.value.clone());
                assert_eq!(got, Some(want), "{row},{col} {when}");
            }
        };
        let undo = |session: &mut EditorSession| {
            session
                .dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
                .expect("undo");
        };
        // Every edit next to or inside the lines a step moved, typed after the step and after its undo.
        let probe = |session: &mut EditorSession, when: &str| {
            for row in [4, 5, 6, 7, 8, 9, 10, 11] {
                input(session, row, 23, "1000");
                check(session, &format!("{when}, X{} = 1000", row + 1));
                undo(session);
                check(session, &format!("{when}, X{} undone", row + 1));
            }
        };
        check(&session, "at first");
        for (op, args) in [
            (
                "insertRows",
                serde_json::json!({"sheet": 0, "at": 6, "count": 2}),
            ),
            (
                "deleteRows",
                serde_json::json!({"sheet": 0, "at": 5, "count": 3}),
            ),
            (
                "deleteRows",
                serde_json::json!({"sheet": 0, "at": 0, "count": 1}),
            ),
            (
                "insertColumns",
                serde_json::json!({"sheet": 0, "at": 23, "count": 1}),
            ),
        ] {
            session.apply_raw(op, args.clone()).expect(op);
            check(&session, &format!("after {op} {args}"));
            probe(&mut session, &format!("after {op} {args}"));
            undo(&mut session);
            check(&session, &format!("after undoing {op} {args}"));
            probe(&mut session, &format!("after undoing {op} {args}"));
        }
    }

    #[test]
    fn view_toggles_snapshot_only_the_sheet_view() {
        // Catches: Gridlines / Headings / Freeze Panes / zoom / Print Gridlines copying the whole workbook
        // into the undo history (twice) and building the calculation engine, which took 15-30 s a click
        // on a 2-million-cell workbook, while undo and redo still put the settings back.
        let mut s = EditorSession::open(&cells_1k()).expect("open");
        let engine_before = s.calculator.is_some();
        let target = SelectionTarget::cell(0, 4, 2);
        for id in [
            "view.gridlines",
            "view.headings",
            "view.formulas",
            "view.freeze-panes",
        ] {
            let r = s.dispatch_chrome(id, &target).expect(id);
            assert!(matches!(r, ChromeEffect::Applied { .. }), "{id}: {r:?}");
            let step = s.session.history.done().last().expect("an undo step");
            for e in &step.entries {
                let (before, after) = (e.before.0.len(), e.after.0.len());
                assert!(
                    before < 2_048 && after < 2_048,
                    "{id}: snapshot {before} / {after} bytes, not just the view"
                );
            }
        }
        s.apply_raw("setSheetView", json!({ "sheet": 0, "zoom": 150 }))
            .expect("zoom");
        // Page Layout > Gridlines > Print is the same kind of setting.
        let print_before = s.host().sheets[0].page_layout.clone();
        let r = s
            .dispatch_chrome("page.gridlines-print", &target)
            .expect("print gridlines");
        assert!(matches!(r, ChromeEffect::Applied { .. }), "{r:?}");
        let step = s.session.history.done().last().expect("an undo step");
        assert!(step
            .entries
            .iter()
            .all(|e| e.before.0.len() < 2_048 && e.after.0.len() < 2_048));
        assert_ne!(s.host().sheets[0].page_layout, print_before);
        assert_eq!(s.calculator.is_some(), engine_before, "no engine built");
        let view = &s.host().sheets[0].view;
        assert!(!view.show_grid_lines && !view.show_headers && view.freeze.is_some());
        assert_eq!(view.zoom, 150.0);
        assert_eq!(s.host().dirty_sheets.len(), 1);

        for _ in 0..6 {
            s.dispatch_chrome("edit.undo", &target).expect("undo");
        }
        assert_eq!(s.host().sheets[0].page_layout, print_before);
        let view = &s.host().sheets[0].view;
        assert!(view.show_grid_lines && view.show_headers && view.freeze.is_none());
        assert_eq!(view.show_formulas, None);
        assert_ne!(view.zoom, 150.0);
        assert!(
            s.host().dirty_sheets.is_empty(),
            "undo clears the dirty sheet"
        );
        s.dispatch_chrome("edit.redo", &target).expect("redo");
        assert!(!s.host().sheets[0].view.show_grid_lines);
        assert_eq!(s.host().dirty_sheets.len(), 1);
    }
}
