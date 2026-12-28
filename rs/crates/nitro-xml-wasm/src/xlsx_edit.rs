// SPDX-License-Identifier: MIT
//! Wasm glue for the xlsx editor UI (#69): text surface keys, chrome commands, save.

use nitro_xml_xlsx::address::{format_address, MAX_COL, MAX_ROW};
use nitro_xml_xlsx::edit::XlsxHost;
use nitro_xml_xlsx::editor::{ChromeEffect, EditorSession, RestoredScope, SelectionTarget};
use nitro_xml_xlsx::model::{CellAddress, CellRange, SheetSelection};
use nitro_xml_xlsx::render::{select_cell, selection_ref};
use nitro_xml_xlsx::validation::{AlertStyle, Verdict, Violation};

use crate::text::{apply_key, cut_plain, KeyAction, KeyEvent, TextField};
use crate::xlsx::XlsxState;

/// Most characters a cell holds (Excel's limit, and what the writer keeps).
const MAX_CELL_TEXT: usize = 32_767;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorKeyEffect {
    Ignored,
    Handled,
    /// Commit or a navigation key; row/col deltas move the active cell afterwards.
    Move {
        row: i32,
        col: i32,
    },
}

/// A commit the data-validation rules refused (#777). The cell editor stays open with the typed
/// text; the loader shows the alert and answers with `validation-resolve`.
#[derive(Debug, Clone)]
pub struct PendingValidation {
    pub violation: Violation,
    pub sheet: u32,
    pub row: u32,
    pub col: u32,
    pub text: String,
    pub rule: Option<serde_json::Value>,
    /// The entry is a formula that cannot be read, not a value a rule refused.
    pub formula: bool,
}

impl PendingValidation {
    pub fn to_json(&self) -> serde_json::Value {
        let mut v = self.violation.to_json();
        let obj = v.as_object_mut().expect("violation is an object");
        obj.insert("sheet".into(), self.sheet.into());
        obj.insert("row".into(), self.row.into());
        obj.insert("col".into(), self.col.into());
        obj.insert(
            "cell".into(),
            format_address(&CellAddress {
                row: self.row,
                col: self.col,
            })
            .into(),
        );
        obj.insert("text".into(), self.text.clone().into());
        obj.insert("rule".into(), self.rule.clone().unwrap_or_default());
        if self.formula {
            obj.insert("formula".into(), true.into());
        }
        v
    }
}

/// Prefix of the error `applyEdit` raises for a `setCellInput` a Stop rule refuses.
pub const VALIDATION_BLOCKED: &str = "validation_blocked: ";

/// The ten theme colours the colour menus' grid is built from (`RRGGBB`, theme index 0..=9: lt1, dk1, lt2, dk2,
/// accent1..6), or `None` when the workbook's theme does not carry ten valid colours (the menus then omit the grid).
pub(crate) fn picker_theme_colors(theme_colors: &[String]) -> Option<Vec<String>> {
    let colors: Vec<String> = theme_colors
        .iter()
        .take(10)
        .map(|c| c.trim_start_matches('#').to_ascii_uppercase())
        .collect();
    (colors.len() == 10
        && colors
            .iter()
            .all(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit())))
    .then_some(colors)
}

impl XlsxState {
    pub fn pending_validation_json(&self) -> Option<serde_json::Value> {
        self.pending_validation
            .as_ref()
            .map(PendingValidation::to_json)
    }

    /// Read-only data-validation queries and the alert answer (#777). `None` for other ops.
    ///
    /// `validation-rule` (arg `{sheet,row,col}`, empty = active cell), `validation-check` (arg
    /// `{sheet,row,col,text}`), `validation-pending`, `validation-resolve` (`retry` | `cancel` |
    /// `allow`).
    pub fn validation_op(&mut self, op: &str, arg: &str) -> Option<Result<String, String>> {
        if !op.starts_with("validation-") {
            return None;
        }
        Some(self.validation_op_inner(op, arg))
    }

    /// The Format Cells dialog's question (`format-cells`): the active cell's format, or the code, verdict and
    /// sample of a changed choice. A read: no undo step.
    pub fn number_dialog(&mut self, bytes: &[u8], arg: &str) -> Result<serde_json::Value, String> {
        self.ensure_edit(bytes)?;
        let target = self.selection_target();
        let edit = self.edit.as_ref().ok_or("no edit session")?;
        let mut info = nitro_xml_xlsx::editor::number_dialog(edit.host(), &target, arg)?;
        // The theme colours the dialog's colour pickers build their grid from, as the Fill Color and Font Color menus
        // do (empty when the theme has no ten colours: the grid is then left out).
        if info["state"].is_object() {
            info["theme"] = picker_theme_colors(&self.workbook.theme.colors)
                .unwrap_or_default()
                .into();
        }
        Ok(info)
    }

    /// Manage Rules list (`host-cf-rules`). The arg names what to list: `{"scope":"selection"}` (rules
    /// touching the selection), `{"scope":"sheet"}` (every rule of the active sheet) or an explicit
    /// `{"sheet": n, "range"?: "A1:B2"}`. A read: it opens the edit session but changes nothing and
    /// adds no undo step. The answer also says which sheet and selection it was asked about.
    pub fn cf_rules(&mut self, bytes: &[u8], arg: &str) -> Result<serde_json::Value, String> {
        let spec: serde_json::Value =
            serde_json::from_str(arg).map_err(|e| format!("bad host-cf-rules argument: {e}"))?;
        let target = self.selection_target();
        let (sheet, range) = match spec.get("scope") {
            Some(serde_json::Value::String(s)) if s == "selection" => {
                (target.sheet, Some(target.range.clone()))
            }
            Some(serde_json::Value::String(s)) if s == "sheet" => (target.sheet, None),
            Some(_) => return Err("`scope` must be \"selection\" or \"sheet\"".into()),
            None => {
                let sheet = spec
                    .get("sheet")
                    .and_then(|v| v.as_u64())
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or("host-cf-rules needs a `scope` or a `sheet` number")?;
                let range = match spec.get("range") {
                    None | Some(serde_json::Value::Null) => None,
                    Some(serde_json::Value::String(r)) => Some(r.clone()),
                    Some(_) => return Err("`range` must be a string".into()),
                };
                (sheet, range)
            }
        };
        self.ensure_edit(bytes)?;
        let edit = self.edit.as_ref().ok_or("no edit session")?;
        let mut out = nitro_xml_xlsx::cf::manage::list_json(edit.host(), sheet, range.as_deref())
            .map_err(|e| e.to_string())?;
        out["selection"] = target.range.into();
        out["activeSheet"] = target.sheet.into();
        Ok(out)
    }

    /// What the table commands need to know (`host-table-detect`). Arg `{"range"?: "A1:C9", "onlyTable"?: true}`
    /// (default: the selection). Answers `{sheet, range, hasHeaders, name}` for Create Table, or the refusal as an
    /// error, plus `selection`, `row`, `col` and `table` (the name of the live table under the active cell, else
    /// null) for Convert to Range; `onlyTable` skips the Create Table half. A read: it adds no undo step.
    pub fn table_detect(&mut self, bytes: &[u8], arg: &str) -> Result<serde_json::Value, String> {
        let spec: serde_json::Value = if arg.trim().is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_str(arg).map_err(|e| format!("bad host-table-detect argument: {e}"))?
        };
        let target = self.selection_target();
        let range = match spec.get("range") {
            None | Some(serde_json::Value::Null) => target.range.clone(),
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(_) => return Err("`range` must be a string".into()),
        };
        self.ensure_edit(bytes)?;
        let edit = self.edit.as_mut().ok_or("no edit session")?;
        let table = edit
            .host()
            .sheets
            .get(target.sheet as usize)
            .and_then(|s| nitro_xml_xlsx::table::table_at(s, target.row, target.col))
            .map(|t| t.display_name.to_string());
        let mut out = if spec.get("onlyTable").and_then(|v| v.as_bool()) == Some(true) {
            serde_json::json!({})
        } else {
            nitro_xml_xlsx::edit::tables::detect_json(edit.host_mut(), target.sheet, &range)
                .map_err(|e| e.to_string())?
        };
        out["selection"] = target.range.into();
        out["sheet"] = target.sheet.into();
        out["row"] = target.row.into();
        out["col"] = target.col.into();
        out["table"] = table.into();
        Ok(out)
    }

    /// The data validation of a cell, for the Data Validation dialog (`host-dv-get`). The arg is
    /// `{"sheet"?: n, "row"?: r, "col"?: c}` with all three or none (none = the active cell). A read: it opens
    /// the edit session but changes nothing and adds no undo step. The answer is `{"rule": null | {...}}` plus
    /// `sheet`, `row`, `col`, and `selection` (the selected range).
    pub fn dv_get(&mut self, bytes: &[u8], arg: &str) -> Result<serde_json::Value, String> {
        let spec: serde_json::Value = if arg.trim().is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_str(arg).map_err(|e| format!("bad host-dv-get argument: {e}"))?
        };
        let target = self.selection_target();
        let num = |key: &str| -> Result<Option<u32>, String> {
            match spec.get(key) {
                None | Some(serde_json::Value::Null) => Ok(None),
                Some(v) => v
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .map(Some)
                    .ok_or_else(|| format!("`{key}` must be a non-negative integer")),
            }
        };
        let (sheet, row, col) = match (num("sheet")?, num("row")?, num("col")?) {
            (None, None, None) => (target.sheet, target.row, target.col),
            (Some(s), Some(r), Some(c)) => (s, r, c),
            _ => return Err("host-dv-get needs `sheet`, `row` and `col` together, or none".into()),
        };
        self.ensure_edit(bytes)?;
        let edit = self.edit.as_ref().ok_or("no edit session")?;
        let mut out = nitro_xml_xlsx::edit::dv::get_json(edit.host(), sheet, row, col)
            .map_err(|e| e.to_string())?;
        out["sheet"] = sheet.into();
        out["row"] = row.into();
        out["col"] = col.into();
        out["selection"] = target.range.into();
        Ok(out)
    }

    /// The notes of a sheet for the note boxes (`xlsx-notes`). The arg is `{"sheet"?: n}` (none = the active
    /// sheet). A read: it changes nothing and adds no undo step. The answer is
    /// `{"sheet": n, "notes": [{row, col, author, text, visible, threaded}]}`, text being what Excel shows in the box.
    pub fn notes_get(&mut self, bytes: &[u8], arg: &str) -> Result<serde_json::Value, String> {
        let spec: serde_json::Value = if arg.trim().is_empty() {
            serde_json::json!({})
        } else {
            serde_json::from_str(arg).map_err(|e| format!("bad xlsx-notes argument: {e}"))?
        };
        let sheet = match spec.get("sheet") {
            None | Some(serde_json::Value::Null) => self.active,
            Some(v) => v
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("`sheet` must be a non-negative integer")?,
        };
        // The sheet being painted already carries its notes; the edit session is opened only when it is not loaded.
        if self.sheet_ref(sheet).is_none() {
            self.ensure_edit(bytes)?;
        }
        let ws = self
            .sheet_ref(sheet)
            .ok_or_else(|| format!("no sheet {sheet}"))?;
        let notes: Vec<serde_json::Value> = ws
            .notes
            .iter()
            .map(|n| {
                serde_json::json!({
                    "row": n.row,
                    "col": n.col,
                    "author": n.author,
                    "text": n.display_text(),
                    "visible": n.visible,
                    "threaded": n.is_threaded(),
                })
            })
            .collect();
        Ok(serde_json::json!({ "sheet": sheet, "notes": notes }))
    }

    /// Every threaded comment of the workbook (`xlsx-comments`), from the open edits when there are any, otherwise from
    /// the comment parts alone: a viewer never opens an edit session for it. `at` is the active cell.
    pub fn comments_get(&self, bytes: &[u8]) -> Result<serde_json::Value, String> {
        let comments = match &self.edit {
            Some(edit) => nitro_xml_xlsx::edit::comments::list_json(edit.host()),
            None => nitro_xml_xlsx::edit::comments::read_json(bytes, &self.workbook.sheets)?,
        };
        let at = self.selection_target();
        Ok(serde_json::json!({
            "schema": 1,
            "comments": comments,
            "at": { "sheet": at.sheet, "row": at.row, "col": at.col },
        }))
    }

    /// What a rule spec looks like in the Manage Rules list (`host-cf-describe`), or why it is refused.
    /// Arg `{"sheet": n, "rule": {...}, "id"?: "uid.rule"}`; a read, like [`Self::cf_rules`].
    pub fn cf_describe(&mut self, bytes: &[u8], arg: &str) -> Result<serde_json::Value, String> {
        let spec: serde_json::Value =
            serde_json::from_str(arg).map_err(|e| format!("bad host-cf-describe argument: {e}"))?;
        let sheet = spec
            .get("sheet")
            .and_then(|v| v.as_u64())
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("host-cf-describe needs a `sheet` number")?;
        let rule = spec.get("rule").ok_or("host-cf-describe needs a `rule`")?;
        let id = match spec.get("id") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(s)) => Some(s.as_str()),
            Some(_) => return Err("`id` must be a string".into()),
        };
        self.ensure_edit(bytes)?;
        let edit = self.edit.as_ref().ok_or("no edit session")?;
        nitro_xml_xlsx::cf::manage::describe_json(edit.host(), sheet, rule, id)
            .map_err(|e| e.to_string())
    }

    /// Whether the active sheet of the viewer model has any validation rule. Answers without
    /// opening the edit session, so a workbook with no rules never pays for one.
    pub fn active_sheet_has_validations(&self) -> bool {
        self.sheet_ref(self.active)
            .is_some_and(|s| !s.data_validations.is_empty())
    }

    fn validation_op_inner(&mut self, op: &str, arg: &str) -> Result<String, String> {
        match op {
            "validation-pending" => {
                return Ok(serde_json::json!({ "v": self.pending_validation_json() }).to_string())
            }
            "validation-resolve" => {
                match arg {
                    "retry" => {}
                    "cancel" => self.formula_cancel(),
                    "allow" => self.validation_allow = self.pending_validation.is_some(),
                    other => return Err(format!("unknown validation answer {other}")),
                }
                if arg != "allow" {
                    self.validation_allow = false;
                }
                self.pending_validation = None;
                return Ok(serde_json::json!({ "v": null }).to_string());
            }
            "validation-rule" | "validation-check" => {}
            other => return Err(format!("unknown validation op {other}")),
        }
        let active = self.selection_target();
        let edit = self
            .edit
            .as_ref()
            .ok_or_else(|| "no edit session".to_string())?;
        let spec: serde_json::Value = if arg.trim_start().starts_with('{') {
            serde_json::from_str(arg).map_err(|e| format!("bad validation argument: {e}"))?
        } else {
            serde_json::Value::Null
        };
        let coord = |key: &str, fallback: u32| {
            spec.get(key)
                .and_then(|v| v.as_u64())
                .map_or(fallback, |v| v as u32)
        };
        let (sheet, row, col) = (
            coord("sheet", active.sheet),
            coord("row", active.row),
            coord("col", active.col),
        );
        let out = if op == "validation-rule" {
            serde_json::json!({ "v": {
                "sheet": sheet, "row": row, "col": col,
                "info": edit.validation_info(sheet, row, col),
            }})
        } else {
            let text = spec
                .get("text")
                .and_then(|v| v.as_str())
                .ok_or("validation-check needs a text")?;
            let v = match edit.validate_input(sheet, row, col, text) {
                Verdict::Valid => serde_json::json!({ "valid": true }),
                Verdict::Invalid(v) => {
                    let mut j = v.to_json();
                    j["valid"] = false.into();
                    j
                }
            };
            serde_json::json!({ "v": v })
        };
        Ok(out.to_string())
    }

    /// Build the calculation engine for about `budget`: -1 when there is nothing left to build, -2
    /// when that is so and edits taken during the build were just calculated, else the percent done. Does nothing before the edit session exists.
    pub fn warm_calc(&mut self, budget: std::time::Duration) -> i32 {
        use nitro_xml_xlsx::editor::WarmProgress;
        match self.edit.as_mut().map(|edit| edit.warm_calc(budget)) {
            Some(WarmProgress::Working(percent)) => i32::from(percent),
            Some(WarmProgress::Ready) | None => -1,
            Some(WarmProgress::Applied) => {
                // Edits taken during the build, or the clock formulas, now hold calculated values: a grid
                // that is not the edit host's own takes them.
                self.sync_cells_from_edit(0, &[]);
                -2
            }
        }
    }

    /// Read the sheets the editor needs until `out_of_time()` (#1399): the percent read, or -1
    /// when there is nothing (left) to read before [`Self::ensure_edit`].
    pub fn warm_edit(&mut self, out_of_time: impl FnMut() -> bool) -> i32 {
        if self.edit.is_some() {
            return -1;
        }
        self.lazy_first_view_mut()
            .map_or(-1, |lazy| lazy.warm_edit(out_of_time))
    }

    pub fn ensure_edit(&mut self, bytes: &[u8]) -> Result<(), String> {
        if self.edit.is_some() {
            return Ok(());
        }
        if self.lazy_first_view_mut().is_some() {
            // Soft-share reloads every sheet via parse_worksheet (full part + merges/CF).
            // Skip ensure_sheet_complete SeekTail — it re-streams sheetData only to be discarded.
            self.clear_pending_tail_complete();
            // What the person selected while the document was read-only (a click made while a big sheet was still
            // being read for editing): the sheets editing reads come from the file and hold the file's selection.
            let selections: Vec<_> = self
                .sheets
                .iter()
                .map(|sheet| sheet.as_ref().and_then(|s| s.view.selection.clone()))
                .collect();
            let lazy = self.lazy_first_view_mut().expect("lazy first view");
            let (workbook, mut sheets) = lazy.materialize_worksheets_for_edit()?;
            for (sheet, selection) in sheets.iter_mut().zip(selections) {
                if selection.is_some() {
                    sheet.view.selection = selection;
                }
            }
            let host = XlsxHost::from_parts(workbook, sheets)?;
            self.edit = Some(EditorSession::from_host_clock_later(host));
            self.workbook = self.edit.as_ref().expect("edit").host().workbook.clone();
            self.sheets = vec![None; self.workbook.sheets.len()];
            self.grid_in_host = true;
            let active_sheet = self.workbook.active_sheet as usize;
            if self.active >= self.sheets.len() {
                self.active = active_sheet.min(self.sheets.len().saturating_sub(1));
            }
        } else {
            self.edit = Some(EditorSession::from_host_clock_later(XlsxHost::open(bytes)?));
            self.sync_model_from_edit();
        }
        self.seed_tab_color_base();
        Ok(())
    }

    /// Read the source file's tables and autofilter once, before the first Insert/Delete Cells shift checks them.
    pub fn load_carried(&mut self, bytes: &[u8]) -> Result<(), String> {
        match self.edit.as_mut() {
            Some(edit) if edit.host().carried.is_none() => edit.host_mut().load_carried(bytes),
            _ => Ok(()),
        }
    }

    /// Hand the file's tab colours to the edit host so Duplicate can inherit them.
    fn seed_tab_color_base(&mut self) {
        let base = self
            .tab_colors_snapshot()
            .into_iter()
            .map(|(id, c)| (id, c.trim_start_matches('#').to_owned()))
            .collect();
        if let Some(edit) = self.edit.as_mut() {
            edit.host_mut().tab_color_base = base;
        }
    }

    /// Full host→viewer copy. Required after structure edits and on first `ensure_edit` from bytes (non-lazy).
    /// Cell typing must not use this: cloning every DumpCell on cells_100k/1m is ~150 ms/edit.
    pub fn sync_model_from_edit(&mut self) {
        self.slicers_for = None;
        if self.grid_in_host {
            // The painter already reads the host's sheets: refresh the workbook settings and the sheet list,
            // never copy the grid (an undo or an inserted row copied every cell, and from then on every edit
            // worked on a copy).
            let Some(edit) = self.edit.as_mut() else {
                return;
            };
            for sh in edit.host_mut().sheets.iter_mut() {
                sh.ensure_cell_pos();
            }
            self.workbook = edit.host().workbook.clone();
            self.sheets = vec![None; self.workbook.sheets.len()];
            let active_sheet = self.workbook.active_sheet as usize;
            if self.active >= self.sheets.len() {
                self.active = active_sheet.min(self.sheets.len().saturating_sub(1));
            }
            return;
        }
        let Some(edit) = self.edit.as_ref() else {
            return;
        };
        let workbook = edit.host().workbook.clone();
        let host_sheets = edit.host().sheets.clone();
        let active_sheet = workbook.active_sheet as usize;
        let sels: Vec<Option<SheetSelection>> = self
            .sheets
            .iter()
            .map(|s| s.as_ref().and_then(|sh| sh.view.selection.clone()))
            .collect();
        let mut sheets: Vec<Option<_>> = host_sheets.into_iter().map(Some).collect();
        for (i, sel) in sels.into_iter().enumerate() {
            if let (Some(sel), Some(Some(sh))) = (sel, sheets.get_mut(i)) {
                sh.view.selection = Some(sel);
            }
        }
        // Host open rebuilds cell_pos; cloning keeps it. Re-ensure so paint never falls
        // back to CellIndex::build over 1M cells after a partial clone path.
        for sh in sheets.iter_mut().flatten() {
            sh.ensure_cell_pos();
        }
        self.workbook = workbook;
        self.sheets = sheets;
        self.grid_in_host = false;
        if self.active >= self.sheets.len() {
            self.active = active_sheet.min(self.sheets.len().saturating_sub(1));
        }
    }

    /// `chart.type-*`: change the selected chart to `kind`, one undo step.
    fn set_selected_chart_type(&mut self, kind: &str) -> Result<ChromeEffect, String> {
        let id = self.selected_chart_id()?;
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.apply_raw(
            "setChartType",
            serde_json::json!({ "id": id, "kind": kind }),
        )
        .map_err(|e| e.to_string())?;
        self.sync_drawings_from_edit();
        Ok(ChromeEffect::Applied { structure: false })
    }

    /// Chart Design (`chart.type=bar-stacked`, `chart.legend=top`, `chart.labels=value`, `chart.gridlines=off`,
    /// `chart.titles={json}`, `chart.range=A1:C6`): change the selected chart, one undo step.
    fn set_selected_chart_look(&mut self, what: &str, value: &str) -> Result<ChromeEffect, String> {
        let id = self.selected_chart_id()?;
        let op = if what == "range" {
            "setChartRange"
        } else {
            "setChartLook"
        };
        let mut args = match what {
            // Switch Row/Column (`chart.switch`) keeps the cells and turns the series the other way.
            "range" if value.is_empty() => {
                let now = self.edit.as_ref().and_then(|e| e.host().describe_chart(id));
                let rows = now.is_some_and(|c| c["seriesIn"] == "rows");
                serde_json::json!({ "seriesIn": if rows { "columns" } else { "rows" } })
            }
            "range" => serde_json::json!({ what: value }),
            "type" => serde_json::json!({ "kind": value }),
            "legend" | "labels" => serde_json::json!({ what: value }),
            "gridlines" => serde_json::json!({ what: value == "on" }),
            "titles" => serde_json::from_str(value)
                .ok()
                .filter(serde_json::Value::is_object)
                .ok_or("chart_bad_argument: chart.titles takes a JSON object")?,
            other => return Err(format!("chart_bad_argument: no chart setting `{other}`")),
        };
        args["id"] = id.into();
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.apply_raw(op, args).map_err(|e| e.to_string())?;
        self.sync_drawings_from_edit();
        Ok(ChromeEffect::Applied { structure: false })
    }

    /// Table Design on the table under the active cell: `table.name=Peers`, `table.resize=A4:F20`, and the options
    /// (`table.total-row`, ...), which turn over, or take `=on` and `=off`. `None` for any other command.
    fn table_design(
        &mut self,
        id: &str,
        target: &SelectionTarget,
    ) -> Option<Result<ChromeEffect, String>> {
        let (what, value) = match id.split_once('=') {
            Some((what, value)) => (what, Some(value)),
            None => (id, None),
        };
        let option = match what {
            "table.name" => "name",
            "table.resize" => "range",
            "table.header-row" => "headerRow",
            "table.total-row" => "totalsRow",
            "table.filter-button" => "filterButton",
            "table.banded-rows" => "bandedRows",
            "table.banded-columns" => "bandedColumns",
            "table.first-column" => "firstColumn",
            "table.last-column" => "lastColumn",
            _ => return None,
        };
        Some(self.set_table_option(option, value, target))
    }

    /// The Sparkline tab on the group under the active cell: `kind=line|column|winloss`, `color=accent1` or `=#RRGGBB`,
    /// the points and the axis (which turn over, or take `=on` and `=off`), `clear` and `clear-group`.
    fn sparkline(&mut self, what: &str, target: &SelectionTarget) -> Result<ChromeEffect, String> {
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        let now = edit
            .host()
            .sheets
            .get(target.sheet as usize)
            .and_then(|s| nitro_xml_xlsx::edit::sparkline_ops::state_at(s, target.row, target.col))
            .ok_or("sparkline_not_found: Select a cell with a sparkline first.")?;
        let (what, value) = match what.split_once('=') {
            Some((what, value)) => (what, Some(value)),
            None => (what, None),
        };
        let mut args = serde_json::json!({ "sheet": target.sheet });
        let command = if matches!(what, "clear" | "clear-group") {
            args["range"] = target.range.as_str().into();
            args["group"] = (what == "clear-group").into();
            "clearSparklines"
        } else {
            args["row"] = target.row.into();
            args["col"] = target.col.into();
            let key = if what == "same-scale" {
                "sameScale"
            } else {
                what
            };
            args[key] = match (now[key].as_bool(), value) {
                (Some(on), None) => (!on).into(),
                (Some(_), Some("on")) => true.into(),
                (Some(_), Some("off")) => false.into(),
                (None, Some(text)) if matches!(key, "kind" | "color") => text.into(),
                _ => return Err(format!("sparkline_invalid: `{what}` can't take that value")),
            };
            "setSparklines"
        };
        edit.apply_raw(command, args).map_err(|e| e.to_string())?;
        self.sync_model_from_edit();
        Ok(ChromeEffect::Applied { structure: false })
    }

    fn set_table_option(
        &mut self,
        option: &str,
        value: Option<&str>,
        target: &SelectionTarget,
    ) -> Result<ChromeEffect, String> {
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        let now = edit
            .host()
            .sheets
            .get(target.sheet as usize)
            .and_then(|s| nitro_xml_xlsx::edit::table_design::options_at(s, target.row, target.col))
            .ok_or("table_not_found: Select a cell in the table you want to change.")?;
        let next = match (now[option].as_bool(), value) {
            (Some(on), None) => (!on).into(),
            (Some(_), Some("on")) => true.into(),
            (Some(_), Some("off")) => false.into(),
            (None, Some(text)) => text.into(),
            _ => return Err(format!("bad_argument: `{option}` can't take that value")),
        };
        let mut args = serde_json::json!({
            "sheet": target.sheet, "row": target.row, "col": target.col,
        });
        args[option] = next;
        edit.apply_raw("setTableOptions", args)
            .map_err(|e| e.to_string())?;
        self.sync_model_from_edit();
        Ok(ChromeEffect::Applied { structure: false })
    }

    /// `chart.nudge-*` (arrow keys on a selected chart): move it one pixel, one undo step per press. A chart at the
    /// sheet's top-left edge stays put and nothing is recorded, as in Excel.
    fn nudge_selected_chart(&mut self, way: &str) -> Result<ChromeEffect, String> {
        let (dx, dy) = match way {
            "left" => (-1, 0),
            "right" => (1, 0),
            "up" => (0, -1),
            "down" => (0, 1),
            other => return Err(format!("chart_bad_argument: no chart nudge `{other}`")),
        };
        let id = self.selected_chart_id()?;
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        match edit.apply_raw(
            "nudgeChart",
            serde_json::json!({ "id": id, "dx": dx, "dy": dy }),
        ) {
            Ok(_) => {}
            // At the sheet's edge the arrow moves nothing: that is no edit and no error.
            Err(
                nitro_xml::opc::edit::EditError::Refused {
                    code: "chart_no_change",
                    ..
                }
                | nitro_xml::opc::edit::EditError::Rollback {
                    code: Some("chart_no_change"),
                    ..
                },
            ) => return Ok(ChromeEffect::Applied { structure: false }),
            Err(e) => return Err(e.to_string()),
        }
        self.sync_drawings_from_edit();
        Ok(ChromeEffect::Applied { structure: false })
    }

    /// The selected chart, when it still exists.
    fn selected_chart_id(&self) -> Result<u32, String> {
        self.selected_chart
            .filter(|id| {
                self.edit
                    .as_ref()
                    .is_some_and(|e| e.host().chart_part(*id).is_some())
            })
            .ok_or_else(|| "chart_not_selected: select a chart first".to_owned())
    }

    /// What the loader's chart menu and ribbon tab need about the selected chart.
    pub(crate) fn selected_chart_json(&self) -> Option<serde_json::Value> {
        self.edit
            .as_ref()?
            .host()
            .describe_chart(self.selected_chart?)
    }

    /// Delete key / `chart.delete`: remove the selected chart, one undo step.
    fn delete_selected_chart(&mut self) -> Result<ChromeEffect, String> {
        let id = self
            .selected_chart
            .filter(|id| {
                self.edit
                    .as_ref()
                    .is_some_and(|e| e.host().chart_part(*id).is_some())
            })
            .ok_or_else(|| "chart_not_selected: select a chart first".to_owned())?;
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.apply_raw("deleteChart", serde_json::json!({ "id": id }))
            .map_err(|e| e.to_string())?;
        self.selected_chart = None;
        self.sync_drawings_from_edit();
        Ok(ChromeEffect::Applied { structure: false })
    }

    /// Copy every sheet's drawings host → viewer (charts moved, inserted or deleted), without
    /// touching cells, selection or scroll. Nothing to copy while the host's grid is painted directly.
    pub(crate) fn sync_drawings_from_edit(&mut self) {
        self.slicers_for = None;
        if self.grid_in_host {
            return;
        }
        let Some(edit) = self.edit.as_ref() else {
            return;
        };
        if self.sheets.len() != edit.host().sheets.len() {
            self.sync_model_from_edit();
            return;
        }
        for (view, source) in self.sheets.iter_mut().zip(&edit.host().sheets) {
            if let Some(view) = view {
                view.drawings = source.drawings.clone();
            }
        }
    }

    /// Copy one sheet's conditional-format rules (and the dxf-resolved styles) host → viewer, so
    /// the painter shows a rule the moment it is authored without cloning the grid.
    fn sync_conditional_formats_from_edit(&mut self, sheet: u32) {
        if self.grid_in_host {
            return;
        }
        let Some(edit) = self.edit.as_ref() else {
            return;
        };
        let Some(host_sh) = edit.host().sheets.get(sheet as usize) else {
            self.sync_model_from_edit();
            return;
        };
        let blocks = host_sh.conditional_formats.clone();
        match self.sheets.get_mut(sheet as usize) {
            Some(Some(sh)) => sh.conditional_formats = blocks,
            _ => self.sync_model_from_edit(),
        }
    }

    /// Copy one sheet's notes host → viewer, so the red indicator follows an insert, delete or move at once.
    /// Nothing to copy while the host's grid is painted directly.
    pub(crate) fn sync_notes_from_edit(&mut self, sheet: u32) {
        if self.grid_in_host {
            return;
        }
        let Some(edit) = self.edit.as_ref() else {
            return;
        };
        let Some(host_sh) = edit.host().sheets.get(sheet as usize) else {
            self.sync_model_from_edit();
            return;
        };
        let notes = host_sh.notes.clone();
        match self.sheets.get_mut(sheet as usize) {
            Some(Some(sh)) => sh.notes = notes,
            _ => self.sync_model_from_edit(),
        }
    }

    /// An explicit gridlines / headings edit supersedes the host `gridlines` / `headings`
    /// options: the sheet's state becomes what is on screen, so the toggle flips what the user sees.
    fn adopt_view_overrides(&mut self, sheet: u32) {
        let (grid, heads) = (self.gridlines.take(), self.headings.take());
        if let Some(host_sh) = self
            .edit
            .as_mut()
            .and_then(|e| e.host_mut().sheets.get_mut(sheet as usize))
        {
            if let Some(v) = grid {
                host_sh.view.show_grid_lines = v;
            }
            if let Some(v) = heads {
                host_sh.view.show_headers = v;
            }
        }
    }

    /// Remember the shell zoom as the active sheet's `zoomScale`: kept per sheet for the session
    /// and, in an editable viewer, saved (the sheet is rewritten with it). No history entry, as
    /// in Excel where zoom is not an undo step.
    pub fn persist_zoom(&mut self, bytes: &[u8], read_only: bool) -> Result<(), String> {
        let Some(zoom) = self.zoom_pct else {
            return Ok(());
        };
        let sheet = self.active as u32;
        if read_only {
            if let Some(sh) = self.sheet_mut(self.active) {
                sh.view.zoom = zoom;
            }
            return Ok(());
        }
        if self
            .sheet_ref(self.active)
            .is_none_or(|s| s.view.zoom == zoom)
        {
            return Ok(());
        }
        self.ensure_edit(bytes)?;
        if let Some(host_sh) = self
            .edit
            .as_mut()
            .and_then(|e| e.host_mut().sheets.get_mut(sheet as usize))
        {
            host_sh.view.zoom = zoom;
        }
        if let Some(e) = self.edit.as_mut() {
            e.host_mut().dirty_sheets.insert(sheet);
            // The sheet is rewritten with the zoomScale: a change a save writes, though not an undo step.
            e.note_persisted_change();
        }
        self.sync_view_flags_from_edit(sheet);
        Ok(())
    }

    /// Copy one sheet's gridlines / headings flags host → viewer (View > Show) without touching
    /// the viewer's selection or scroll, so the next paint reflects the toggle.
    fn sync_view_flags_from_edit(&mut self, sheet: u32) {
        if self.grid_in_host {
            return;
        }
        let Some(edit) = self.edit.as_ref() else {
            return;
        };
        let Some(host_sh) = edit.host().sheets.get(sheet as usize) else {
            self.sync_model_from_edit();
            return;
        };
        let v = &host_sh.view;
        let (grid, headers, formulas, color, zoom) = (
            v.show_grid_lines,
            v.show_headers,
            v.show_formulas,
            v.grid_color_id,
            v.zoom,
        );
        let (freeze, top_left) = (v.freeze.clone(), v.top_left);
        match self.sheets.get_mut(sheet as usize) {
            Some(Some(sh)) => {
                sh.view.show_grid_lines = grid;
                sh.view.show_headers = headers;
                sh.view.show_formulas = formulas;
                sh.view.grid_color_id = color;
                sh.view.zoom = zoom;
                sh.view.freeze = freeze;
                sh.view.top_left = top_left;
            }
            _ => self.sync_model_from_edit(),
        }
    }

    /// The widths the grid's font paints with changed: rows fitted to wrapped text are shown at the height it needs
    /// now. Nothing is edited. Returns whether the grid must be painted again.
    pub(crate) fn refit_shown_rows(&mut self) -> bool {
        let Some(edit) = self.edit.as_mut() else {
            return false;
        };
        if !nitro_xml_xlsx::edit::autosize::refit_shown(edit.host_mut()) {
            return false;
        }
        for (view, source) in self.sheets.iter_mut().zip(&edit.host().sheets) {
            if let Some(view) = view {
                view.fitted = source.fitted.clone();
            }
        }
        true
    }

    /// Copy one sheet's column widths, row heights, hidden lines and default sizes host → viewer, plus every
    /// formula value (hiding rows changes what SUBTOTAL returns), without copying the grid.
    fn sync_layout_from_edit(&mut self, sheet: u32) {
        self.slicers_for = None;
        if !self.grid_in_host {
            let Some(edit) = self.edit.as_ref() else {
                return;
            };
            let Some(host_sh) = edit.host().sheets.get(sheet as usize) else {
                self.sync_model_from_edit();
                return;
            };
            let (columns, row_info) = (host_sh.columns.clone(), host_sh.row_info.clone());
            let (row_h, col_w) = (host_sh.default_row_height, host_sh.default_col_width);
            match self.sheets.get_mut(sheet as usize) {
                Some(Some(sh)) => {
                    sh.columns = columns;
                    sh.row_info = row_info;
                    sh.fitted = host_sh.fitted.clone();
                    sh.default_row_height = row_h;
                    sh.default_col_width = col_w;
                }
                _ => {
                    self.sync_model_from_edit();
                    return;
                }
            }
        }
        self.sync_cells_from_edit(sheet, &[]);
    }

    /// Patch styles + the addressed cells only (keeps viewer sheet `cells` vec identity).
    pub(crate) fn sync_cells_from_edit(&mut self, sheet: u32, coords: &[(u32, u32)]) {
        self.slicers_after_cells(sheet, coords);
        // An entry that made a table grow, filled its column or renamed one changed more than the cells it names.
        let followed = self.edit.as_mut().is_some_and(|e| e.take_followed());
        if followed && !self.grid_in_host {
            self.sync_model_from_edit();
            return;
        }
        let Some(edit) = self.edit.as_ref() else {
            return;
        };
        let host = edit.host();
        // Styles stay small; SST / sheet grids must not be cloned per keystroke. With the grid in
        // the host the cells are already current, but a style interned by the edit (a new border,
        // say) must still reach the painter's table or the cell paints with the default style.
        self.workbook.styles = host.workbook.styles.clone();
        self.workbook.active_sheet = host.workbook.active_sheet;
        if self.grid_in_host {
            return;
        }
        let Some(host_sh) = host.sheets.get(sheet as usize) else {
            self.sync_model_from_edit();
            return;
        };
        let Some(Some(sh)) = self.sheets.get_mut(sheet as usize) else {
            self.sync_model_from_edit();
            return;
        };
        sh.ensure_cell_pos();
        for &(row, col) in coords {
            let host_cell = host_sh
                .find_cell_pos(row, col)
                .map(|i| host_sh.cells[i].clone());
            match host_cell {
                Some(cell) => sh.upsert_dump_cell(cell),
                None => sh.remove_cell_at_coord(row, col),
            }
            // The edit may have sized the column or the row automatically (an entry that no longer fit, Wrap Text).
            match host_sh.row_info.get(&row) {
                Some(info) => sh.row_info.insert(row, info.clone()),
                None => sh.row_info.remove(&row),
            };
        }
        if sh.columns != host_sh.columns {
            sh.columns = host_sh.columns.clone();
        }
        if sh.fitted != host_sh.fitted {
            sh.fitted = host_sh.fitted.clone();
        }
        // Recalculation can update dependents on any sheet, including spill cells.
        for (index, source) in host.sheets.iter().enumerate() {
            if let Some(Some(view)) = self.sheets.get_mut(index) {
                for cell in &source.cells {
                    if cell.formula.is_some() || cell.spill_anchor().is_some() {
                        view.upsert_dump_cell(cell.clone());
                    }
                }
            }
        }
    }

    pub fn selection_target(&self) -> SelectionTarget {
        let sheet = self.active as u32;
        let sel = self
            .sheet_ref(self.active)
            .and_then(|s| s.view.selection.as_ref());
        match sel {
            Some(sel) => {
                let range = sel
                    .ranges
                    .first()
                    .map(nitro_xml_xlsx::format_range)
                    .unwrap_or_else(|| format_address(&sel.active));
                SelectionTarget {
                    sheet,
                    row: sel.active.row,
                    col: sel.active.col,
                    range,
                    top_left: (0, 0),
                    extra_ranges: sel
                        .ranges
                        .iter()
                        .skip(1)
                        .map(nitro_xml_xlsx::format_range)
                        .collect(),
                }
            }
            None => SelectionTarget::cell(sheet, 0, 0),
        }
    }

    /// The active cell's address (`B3` for the range `A1:C5` with the cursor on B3).
    pub fn active_cell_ref(&self) -> String {
        let target = self.selection_target();
        format_address(&CellAddress {
            row: target.row,
            col: target.col,
        })
    }

    /// Home toggles on for the active cell's style (empty before the edit session opens).
    pub fn pressed_commands(&self) -> Vec<&'static str> {
        self.edit.as_ref().map_or_else(Vec::new, |edit| {
            nitro_xml_xlsx::editor::pressed_commands(&self.selection_target(), edit.host())
        })
    }

    /// What Home's Number Format box reads for the active cell (`None` before the edit session opens).
    pub fn number_format_name(&self) -> Option<&'static str> {
        self.edit.as_ref().map(|edit| {
            nitro_xml_xlsx::editor::number_format_category(edit.host(), &self.selection_target())
        })
    }

    /// What Home's Font and Font Size boxes read for the active cell: its face and size, each empty when the
    /// style does not name one (`None` before the edit session opens).
    pub fn cell_font_text(&self) -> Option<(String, String)> {
        self.edit.as_ref().map(|edit| {
            let (name, size) = nitro_xml_xlsx::editor::font_pick::active_font(
                edit.host(),
                &self.selection_target(),
            );
            (
                name.unwrap_or_default(),
                size.map(|s| s.to_string()).unwrap_or_default(),
            )
        })
    }

    pub fn formula_bar_html(&self, read_only: bool) -> String {
        let Some(edit) = &self.edit else {
            return String::new();
        };
        let view = edit.formula_bar(&self.selection_target(), read_only);
        nitro_xml_xlsx::editor::formula_bar_html(&view)
    }

    pub fn save_bytes(&mut self, original: &[u8]) -> Result<Vec<u8>, String> {
        match &mut self.edit {
            Some(edit) => edit.save_settled(original),
            None => Ok(original.to_vec()),
        }
    }

    /// F4: inside a formula it cycles the reference at the caret; otherwise it runs the last repeatable command
    /// again on the current selection (one undo step, like the original). With nothing to cycle or repeat it does
    /// nothing, as in Excel.
    fn repeat_or_cycle(&mut self) -> Result<ChromeEffect, String> {
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        if edit.cell().is_editing() {
            return Ok(if edit.cycle_reference() {
                ChromeEffect::Applied { structure: false }
            } else {
                ChromeEffect::Unmapped
            });
        }
        let Some(last) = edit.repeat_command().map(str::to_owned) else {
            return Ok(ChromeEffect::Unmapped);
        };
        self.dispatch_chrome(&last)
    }

    /// Insert Function's OK: `NAME(` at the caret of the cell being edited, or a new formula in the active cell.
    pub fn insert_function_call(&mut self, name: &str) -> Result<(), String> {
        let target = self.selection_target();
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.insert_function_call(&target, name)
            .map_err(|e| refusal_message(&e))
    }

    /// The cells of the selection that error checking flags (see `EditorSession::error_findings`).
    pub fn error_findings(
        &self,
    ) -> Result<Vec<(u32, u32, nitro_xml_xlsx::error_check::Finding)>, String> {
        let target = self.selection_target();
        let edit = self
            .edit
            .as_ref()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.error_findings(&target)
            .map_err(|e| refusal_message(&e))
    }

    /// Convert to Number on `cells` of the active sheet, one undo step.
    pub fn error_convert_to_number(&mut self, cells: &[(u32, u32)]) -> Result<(), String> {
        let sheet = self.active as u32;
        let at: Vec<(u32, u32, u32)> = cells.iter().map(|&(r, c)| (sheet, r, c)).collect();
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.convert_to_number(&at)
            .map_err(|e| refusal_message(&e))?;
        self.sync_cells_from_edit(sheet, cells);
        Ok(())
    }

    /// Copy Formula from Above / Left into one cell of the active sheet, one undo step.
    pub fn error_copy_formula(&mut self, row: u32, col: u32, above: bool) -> Result<(), String> {
        let sheet = self.active as u32;
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.copy_neighbour_formula(sheet, row, col, above)
            .map_err(|e| refusal_message(&e))?;
        self.sync_cells_from_edit(sheet, &[(row, col)]);
        Ok(())
    }

    /// Ignore Error for `cells` of the active sheet; the viewer's copy of the list follows.
    pub fn error_ignore(
        &mut self,
        rule: nitro_xml_xlsx::error_check::Rule,
        cells: &[(u32, u32)],
    ) -> Result<(), String> {
        let sheet = self.active as u32;
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.ignore_errors(sheet, rule, cells)
            .map_err(|e| refusal_message(&e))?;
        if !self.grid_in_host {
            let list = self
                .edit
                .as_ref()
                .and_then(|e| e.host().sheets.get(sheet as usize))
                .map(|s| s.ignored_errors.clone())
                .ok_or_else(|| "no active sheet".to_string())?;
            if let Some(Some(view)) = self.sheets.get_mut(sheet as usize) {
                view.ignored_errors = list;
            }
        }
        Ok(())
    }

    pub fn dispatch_chrome(&mut self, id: &str) -> Result<ChromeEffect, String> {
        if id == nitro_xml_xlsx::editor::REPEAT_ID {
            return self.repeat_or_cycle();
        }
        self.last_fill = None;
        let frozen = self.frozen_state();
        // The bare Fill / Font Color command applies the last-used colour; a pick carries its colour in the id.
        let last_used;
        let id = match id {
            "home.fill-color" => {
                last_used = format!("{id}={}", self.last_fill_color);
                last_used.as_str()
            }
            "home.font-color" => {
                last_used = format!("{id}={}", self.last_font_color);
                last_used.as_str()
            }
            _ => id,
        };
        let effect = self.dispatch_chrome_inner(id)?;
        if let Some((command, value)) = nitro_xml_xlsx::editor::color_pick::split_color_id(id) {
            if command == nitro_xml_xlsx::editor::color_pick::FILL_COLOR {
                self.last_fill_color = value.to_owned();
            } else {
                self.last_font_color = value.to_owned();
            }
        }
        self.rehome_scroll_if_split_moved(frozen);
        Ok(effect)
    }

    /// Scroll offsets are measured from the frozen band's edge, so when a freeze, unfreeze, undo or
    /// redo moves a split the view starts again from the band's edge on that axis (every cell stays
    /// reachable). An axis whose split did not move keeps its scroll position.
    fn rehome_scroll_if_split_moved(&mut self, before: (u32, u32, u32, u32)) {
        let after = self.frozen_state();
        if (after.0, after.2) != (before.0, before.2) {
            self.scroll_y = 0;
        }
        if (after.1, after.3) != (before.1, before.3) {
            self.scroll_x = 0;
        }
    }

    fn dispatch_chrome_inner(&mut self, id: &str) -> Result<ChromeEffect, String> {
        // Formulas > Show Formulas (Ctrl+`) is View > Show > Formulas: one switch, one view-flag sync below.
        let id = if id == "formulas.show-formulas" {
            "view.formulas"
        } else {
            id
        };
        let mut target = self.selection_target();
        if id.starts_with("view.freeze-") || id == "view.unfreeze-panes" {
            // Read now, from the live scroll offsets (never cached): a freeze acts on what is on screen.
            target.top_left = self.visible_top_left();
        }
        // A multi-range selection reaches the engine as `<id>@<range>,<range>…` for the Borders
        // commands, so the whole selection is one command and one undo step.
        let id = match id.split_once('@') {
            Some((base, list)) if base.starts_with("home.border") => {
                let mut ranges = Vec::new();
                for range in list.split(',') {
                    if range.is_empty() || nitro_xml_xlsx::parse_range(range).is_none() {
                        return Err(format!(
                            "bad selection range \"{range}\" in the Borders command"
                        ));
                    }
                    ranges.push(range.to_owned());
                }
                let mut ranges = ranges.into_iter();
                target.range = ranges.next().ok_or("Borders needs at least one range")?;
                target.extra_ranges = ranges.collect();
                base
            }
            _ => id,
        };
        if id.starts_with("home.border")
            && !id.starts_with("home.border-color")
            && !id.starts_with("home.border-line-style")
        {
            // A block is drawn cell by cell, so one past the style cap is refused up front (nothing is
            // edited) instead of drawing on the wrong cells. Whole rows and columns are drawn through
            // their row and column styles and pass.
            for range in std::iter::once(&target.range).chain(&target.extra_ranges) {
                let whole = nitro_xml_xlsx::parse_range(range)
                    .is_some_and(|r| nitro_xml_xlsx::edit::is_whole_line_range(&r));
                if !whole && coords_for_style_range(range).is_none() {
                    return Err(format!(
                        "Borders cannot cover {range}: more than {BORDER_CELL_CAP} cells"
                    ));
                }
            }
        }
        let id = whole_line_command(id, &target)?;
        let id = id.as_str();
        if id == "chart.delete" {
            return self.delete_selected_chart();
        }
        if let Some(kind) = id.strip_prefix("chart.type-") {
            return self.set_selected_chart_type(kind);
        }
        if let Some((
            what @ ("chart.type" | "chart.legend" | "chart.labels" | "chart.gridlines"
            | "chart.titles" | "chart.range"),
            value,
        )) = id
            .split_once('=')
            .or((id == "chart.switch").then_some(("chart.range", "")))
        {
            return self.set_selected_chart_look(&what["chart.".len()..], value);
        }
        if let Some(result) = self.table_design(id, &target) {
            return result;
        }
        if let Some(what) = id.strip_prefix("sparkline.") {
            return self.sparkline(what, &target);
        }
        if let Some(way) = id.strip_prefix("chart.nudge-") {
            return self.nudge_selected_chart(way);
        }
        // Ctrl+Space / Shift+Space arrive here as the shortcut table's commands.
        if let Some(lines) = match id {
            "edit.select-column" => Some((false, true)),
            "edit.select-row" => Some((true, false)),
            _ => None,
        } {
            // While a cell is edited Space is text: nothing is selected.
            if self.edit.as_ref().is_some_and(|e| e.cell().is_editing()) {
                return Ok(ChromeEffect::Unmapped);
            }
            return Ok(if self.select_lines(lines.0, lines.1) {
                ChromeEffect::Applied { structure: false }
            } else {
                ChromeEffect::Unmapped
            });
        }
        // Ctrl+; and Ctrl+Shift+:.
        if matches!(id, "edit.insert-date" | "edit.insert-time") {
            return self.insert_now(id == "edit.insert-date");
        }
        // Insert/Delete Rows/Columns keep the selection on the same cells (the engine shifts it with the content).
        let keep_selection = id
            .starts_with("cells.")
            .then(|| {
                self.sheet_ref(self.active)
                    .and_then(|s| s.view.selection.clone())
            })
            .flatten();
        if matches!(id, "view.gridlines" | "view.headings") {
            self.adopt_view_overrides(target.sheet);
        }
        // Insert Chart places the chart in the window the person is looking at.
        let view = if id.starts_with("insert.chart") {
            self.visible_plane_box()
        } else {
            None
        };
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.host_mut().chart_view_px = view;
        let dispatched = edit.dispatch_chrome(id, &target);
        edit.host_mut().chart_view_px = None;
        let effect = dispatched.map_err(|e| {
            // Only sort and filter show the bare sentence; every other command's refusal keeps its
            // `code: message` text, which the shell parses (Insert Chart's `chart_*` codes).
            if id.starts_with("data.sort") || id.starts_with("data.filter") {
                refusal_message(&e)
            } else {
                e.to_string()
            }
        })?;
        if matches!(effect, ChromeEffect::Applied { .. }) {
            let structure = matches!(effect, ChromeEffect::Applied { structure: true });
            if structure {
                self.sync_model_from_edit();
                self.adopt_host_active_sheet();
                if let Some(sel) = keep_selection {
                    let active = self.active;
                    if let Some(sheet) = self.sheet_mut(active) {
                        sheet.view.selection = Some(sel);
                    }
                }
            } else if matches!(id, "edit.undo" | "edit.redo") {
                // An undo or redo that put back only a sheet's view settings (gridlines, headings, freeze
                // panes, zoom), its sizes, or a few cells: re-read just that, never the whole grid.
                let restored = self.edit.as_ref().and_then(|e| e.restored_scope().cloned());
                match &restored {
                    Some(RestoredScope::Settings { sheet }) => {
                        self.sync_view_flags_from_edit(*sheet)
                    }
                    Some(RestoredScope::Layout { sheet, .. }) => self.sync_layout_from_edit(*sheet),
                    Some(RestoredScope::Cells { sheet, ranges }) => {
                        let coords: Option<Vec<(u32, u32)>> = ranges
                            .iter()
                            .map(|r| coords_for_style_range(r))
                            .collect::<Option<Vec<_>>>()
                            .map(|v| v.concat());
                        match coords {
                            Some(coords) if coords.len() <= BORDER_CELL_CAP as usize => {
                                self.sync_cells_from_edit(*sheet, &coords)
                            }
                            _ => self.sync_model_from_edit(),
                        }
                    }
                    None => self.sync_model_from_edit(),
                }
                if let Some(RestoredScope::Cells { sheet, ranges }) = &restored {
                    self.show_restored_cells(*sheet as usize, ranges);
                }
            } else if id.starts_with("data.") {
                // Sort and filter rewrite rows and row visibility; with the grid in the host the
                // painter already reads them.
                if !self.grid_in_host {
                    self.sync_model_from_edit();
                }
            } else if id.starts_with("review.") || id == "home.clear-comments" {
                self.sync_notes_from_edit(target.sheet);
            } else if id.starts_with("view.") {
                self.sync_view_flags_from_edit(target.sheet);
            } else if id.starts_with("page.") {
                // Print setup and names only: nothing the grid paints, no cell copied.
            } else if id.starts_with("home.cf-") {
                self.sync_conditional_formats_from_edit(target.sheet);
            } else if id == nitro_xml_xlsx::editor::CALCULATE_NOW_ID {
                // Only formula values changed: carry them to the viewer on every sheet.
                self.sync_cells_from_edit(target.sheet, &[]);
            } else if id.starts_with("insert.chart") {
                self.sync_drawings_from_edit();
                self.selected_chart = self
                    .edit
                    .as_ref()
                    .and_then(|e| e.host().charts.last())
                    .map(|c| c.id);
            } else if matches!(
                id,
                "home.fill-down"
                    | "home.fill-up"
                    | "home.fill-right"
                    | "home.fill-left"
                    | "home.autosum"
                    | "home.autosum-average"
                    | "home.autosum-count"
                    | "home.autosum-max"
                    | "home.autosum-min"
                    | "format.autofit-rows"
            ) {
                // Fill writes every selected cell (and, for a one-line selection, the line it copies);
                // AutoFit Row Height sets the height of every row of the selection that holds a cell.
                self.sync_model_from_edit();
            } else if is_sheet_layout_command(id) {
                // Row heights, column widths and hidden lines are the sheet's layout, not cells: re-read the
                // layout (and formula values, which SUBTOTAL over hidden rows can change), never the grid.
                self.sync_layout_from_edit(target.sheet);
            } else if id == nitro_xml_xlsx::editor::FORMAT_PASTE_ID {
                // Format Painter paints the copied block's extent, which a single-cell click grows past
                // the selection, and whole rows or columns carry their sizes: re-read what it wrote.
                let painted = self
                    .edit
                    .as_ref()
                    .and_then(|e| e.last_paint())
                    .map(nitro_xml_xlsx::format_range)
                    .and_then(|range| coords_for_style_range(&range));
                match painted {
                    Some(coords) => self.sync_cells_from_edit(target.sheet, &coords),
                    None => self.sync_model_from_edit(),
                }
            } else {
                // Bold / number-format / Borders write every selected cell: sync the selected range, not
                // just the active cell (the rest would keep painting their old style), and not the grid.
                // A whole row or column also sets its row or column style, which a full sync carries.
                match coords_for_style_range(&target.range) {
                    Some(coords) if target.extra_ranges.is_empty() => {
                        self.sync_cells_from_edit(target.sheet, &coords)
                    }
                    // A multi-range Borders command wrote more than the first range.
                    _ => self.sync_model_from_edit(),
                }
            }
        }
        Ok(effect)
    }

    /// Ctrl+; (`date`) and Ctrl+Shift+: (the time): while a cell is edited the text goes in at the caret; otherwise
    /// it is entered into the active cell as a typed value, so the cell takes a date or time number format (and
    /// the column widens to show it), through the same validation and one undo step as typing.
    fn insert_now(&mut self, date: bool) -> Result<ChromeEffect, String> {
        let text = if date {
            nitro_xml_xlsx::current_date_text()
        } else {
            nitro_xml_xlsx::current_time_text()
        };
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        if edit.insert_at_caret(&text) {
            return Ok(ChromeEffect::Applied { structure: false });
        }
        let target = self.selection_target();
        let spec = serde_json::json!({
            "command": "setCellInput",
            "sheet": target.sheet,
            "row": target.row,
            "col": target.col,
            "text": text,
            "typed": true,
        });
        self.apply_raw_edit(&spec.to_string())
    }

    pub fn apply_raw_edit(&mut self, spec: &str) -> Result<ChromeEffect, String> {
        self.last_fill = None;
        let frozen = self.frozen_state();
        let effect = self.apply_raw_edit_inner(spec)?;
        self.rehome_scroll_if_split_moved(frozen);
        Ok(effect)
    }

    fn apply_raw_edit_inner(&mut self, spec: &str) -> Result<ChromeEffect, String> {
        let (command, mut args) = crate::edit_spec::parse_edit_spec(spec)?;
        if is_chrome_id(&command) {
            return self.dispatch_chrome(&command);
        }
        // A comment or reply is dated now unless the caller gave a time.
        if matches!(command.as_str(), "addComment" | "replyToComment")
            && args.get("created").is_none()
        {
            args["created"] = crate::docx_review::now_iso().into();
        }
        if command == "setSheetView" {
            let sheet = args.get("sheet").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            self.adopt_view_overrides(sheet);
        }
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        if command == "setCellInput" {
            // A host write goes through the same rules as typing; Stop refuses it. Warning and
            // Information cannot ask a person here, so they allow it.
            let at = |k: &str| args.get(k).and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            let text = args.get("text").and_then(|x| x.as_str()).unwrap_or("");
            if let Verdict::Invalid(v) =
                edit.validate_input(at("sheet"), at("row"), at("col"), text)
            {
                if v.style == AlertStyle::Stop {
                    return Err(format!("{VALIDATION_BLOCKED}{}", v.message));
                }
            }
        }
        edit.apply_raw(&command, args.clone())
            .map_err(|e| e.to_string())?;
        if command == "defineName" {
            // Only the workbook part changed: the viewer's names follow, and no cell is copied.
            self.workbook.defined_names = edit.host().workbook.defined_names.clone();
            return Ok(ChromeEffect::Applied { structure: false });
        }
        if matches!(
            command.as_str(),
            "setPageLayout" | "setPrintArea" | "setPrintTitles" | "protectSheet"
        ) {
            // Only the sheet's print setup and the workbook's names changed: nothing the grid paints, no cell copied.
            return Ok(ChromeEffect::Applied { structure: false });
        }
        if matches!(
            command.as_str(),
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
            self.sync_drawings_from_edit();
            if command == "insertSlicer" {
                self.select_new_slicer();
            }
            return Ok(ChromeEffect::Applied { structure: false });
        }
        let structure = matches!(
            command.as_str(),
            "addSheet"
                | "renameSheet"
                | "deleteSheet"
                | "moveSheet"
                | "duplicateSheet"
                | "setSheetState"
                | "setTabColor"
                | "createPivotTable"
                | "showPivotDetails"
        );
        if structure
            || matches!(
                command.as_str(),
                "createTable"
                    | "convertTableToRange"
                    | "applyTableFilter"
                    | "setSlicerItems"
                    | "sortTable"
                    | "setTableStyle"
                    | "setPivotTable"
                    | "refreshPivotTables"
                    | "removePivotTable"
                    | "insertSparklines"
                    | "setSparklines"
                    | "clearSparklines"
                    | "insertRows"
                    | "deleteRows"
                    | "subtotal"
                    | "insertColumns"
                    | "deleteColumns"
                    | "mergeCells"
                    | "unmerge"
                    | "moveCells"
            )
        {
            self.sync_model_from_edit();
            if structure {
                self.adopt_host_active_sheet();
            }
        } else if matches!(
            command.as_str(),
            "toggleAutoFilter"
                | "filterByCellValue"
                | "applyColumnFilter"
                | "clearAutoFilter"
                | "reapplyAutoFilter"
                | "sortRange"
                | "textToColumns"
        ) {
            if !self.grid_in_host {
                self.sync_model_from_edit();
            }
        } else if command == "setOutline" {
            let sheet = args.get("sheet").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            self.sync_layout_from_edit(sheet);
        } else if command == "setSheetView" {
            let sheet = args.get("sheet").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            self.sync_view_flags_from_edit(sheet);
        } else if matches!(
            command.as_str(),
            "setCellInput" | "setCellValue" | "setHyperlink" | "removeHyperlink"
        ) {
            let sheet = args.get("sheet").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            let row = args.get("row").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            let col = args.get("col").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            self.sync_cells_from_edit(sheet, &[(row, col)]);
        } else if matches!(
            command.as_str(),
            "setNote" | "deleteNote" | "showNote" | "showAllNotes"
        ) {
            // Only the sheet's notes changed: no cell is copied.
            let sheet = args.get("sheet").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            self.sync_notes_from_edit(sheet);
        } else if nitro_xml_xlsx::edit::comments::COMMANDS.contains(&command.as_str()) {
            // A comment is named by its id, on whichever sheet it is.
            for sheet in 0..self.sheets.len() {
                if self.sheets[sheet].is_some() {
                    self.sync_notes_from_edit(sheet as u32);
                }
            }
        } else if command == "setCellBlock" {
            let sheet = args.get("sheet").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            let row = args.get("row").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            let col = args.get("col").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            let rows = args.get("rows").and_then(|x| x.as_array());
            let h = rows.map_or(0, |r| r.len() as u32);
            let w = rows
                .and_then(|r| r.iter().map(|l| l.as_array().map_or(0, |a| a.len())).max())
                .unwrap_or(0) as u32;
            if h.saturating_mul(w) <= 4_096 {
                let coords: Vec<(u32, u32)> = (row..row + h)
                    .flat_map(|r| (col..col + w).map(move |c| (r, c)))
                    .collect();
                self.sync_cells_from_edit(sheet, &coords);
                if args.get("fromSheet").is_some() {
                    // A paste from a copied range carries its notes along.
                    self.sync_notes_from_edit(sheet);
                }
            } else {
                self.sync_model_from_edit();
            }
        } else if matches!(
            command.as_str(),
            "applyStyle" | "applyCellStyle" | "applyBorders"
        ) {
            let sheet = args.get("sheet").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            let range = args.get("range").and_then(|x| x.as_str()).unwrap_or("");
            if let Some(coords) = coords_for_style_range(range) {
                self.sync_cells_from_edit(sheet, &coords);
            } else {
                self.sync_model_from_edit();
            }
        } else {
            self.sync_model_from_edit();
        }
        Ok(ChromeEffect::Applied { structure })
    }

    pub fn editor_key(
        &mut self,
        key: &str,
        shift: bool,
        ctrl: bool,
        meta: bool,
        alt: bool,
        mac: bool,
    ) -> Result<EditorKeyEffect, String> {
        self.last_fill = None;
        let target = self.selection_target();
        let editing = self
            .edit
            .as_ref()
            .map(|edit| edit.cell().is_editing())
            .unwrap_or(false);
        if !editing {
            return self.editor_key_idle(key, shift, ctrl, meta, alt, &target);
        }
        if !ctrl && !meta && !alt {
            let edit = self
                .edit
                .as_mut()
                .ok_or_else(|| "no edit session".to_string())?;
            // F2 flips between Edit mode (arrows move the caret) and Enter / Point mode.
            if key == "F2" {
                edit.cell_mut().toggle_edit_mode();
                return Ok(EditorKeyEffect::Handled);
            }
            if let Some((d_row, d_col)) = arrow_delta(key) {
                // Up and Down belong to the function-name list while it is showing.
                if d_row != 0 && edit.cell_mut().move_suggestion(d_row as isize) {
                    return Ok(EditorKeyEffect::Handled);
                }
                // Point mode: an arrow where a reference is expected moves the pointed cell.
                if edit.cell_mut().point_arrow(d_row, d_col, shift) {
                    if let Some((row, col)) = edit.cell().pointed_cell() {
                        self.scroll_to_cell(row, col);
                    }
                    return Ok(EditorKeyEffect::Handled);
                }
                // Enter mode: the arrow enters what was typed and goes to the next cell its way.
                if !shift && !edit.cell().in_edit_mode() {
                    self.formula_commit()?;
                    if self.pending_validation.is_some() {
                        return Ok(EditorKeyEffect::Handled);
                    }
                    return Ok(self.step_by_arrow(key));
                }
            }
        }
        // Ctrl+Enter enters into every selected cell and leaves the selection and the active cell where they are.
        if key == "Enter" && (ctrl || meta) && !alt && !shift {
            let ranges = self.selected_ranges();
            self.commit_into(Some(&ranges))?;
            return Ok(EditorKeyEffect::Handled);
        }
        let effect = {
            let edit = self
                .edit
                .as_mut()
                .ok_or_else(|| "no edit session".to_string())?;
            apply_surface_key(edit, key, shift, ctrl, meta, alt, mac)
        };
        match effect {
            Surface::Commit => {
                self.formula_commit()?;
                if self.pending_validation.is_some() {
                    return Ok(EditorKeyEffect::Handled);
                }
                let (row, col) = self.advance_after(key, shift, &target);
                Ok(EditorKeyEffect::Move { row, col })
            }
            Surface::Cancel => {
                self.formula_cancel();
                Ok(EditorKeyEffect::Handled)
            }
            Surface::Edited => Ok(EditorKeyEffect::Handled),
            Surface::Ignored => Ok(EditorKeyEffect::Ignored),
        }
    }

    /// Insert plain text at the caret of the cell being edited (replacing its selection) as one
    /// operation, the way Excel pastes into a cell in edit mode: the line breaks stay in the cell
    /// (CRLF and CR become the LF that Alt+Enter types) and tabs stay. Control characters XML
    /// cannot carry are removed; the count comes back. Refusals are `code: message`.
    pub fn paste_into_edit(&mut self, text: &str) -> Result<usize, String> {
        let Some(edit) = self.edit.as_mut().filter(|e| e.cell().is_editing()) else {
            return Err("paste_not_editing: no cell is being edited".to_owned());
        };
        let mut removed = 0;
        let clean: String = text
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .chars()
            .filter(|c| {
                let drop = !matches!(c, '\n' | '\t')
                    && (c.is_control() || matches!(c, '\u{FFFE}' | '\u{FFFF}'));
                removed += usize::from(drop);
                !drop
            })
            .collect();
        if clean.is_empty() {
            return Err(format!(
                "paste_bad_argument: nothing to paste ({removed} control characters removed)"
            ));
        }
        let cell = edit.cell();
        let mut field = TextField::new(cell.text());
        field.set_caret(cell.anchor());
        field.extend_to(cell.focus());
        let selected = field.selected_text().chars().count();
        let after = field.text().chars().count() - selected + clean.chars().count();
        if after > MAX_CELL_TEXT {
            return Err(format!(
                "paste_bad_range: the cell would hold {after} characters; the limit is {MAX_CELL_TEXT}"
            ));
        }
        field.insert(&clean);
        edit.cell_mut()
            .set_buffer(field.text().to_owned(), field.anchor(), field.focus());
        Ok(removed)
    }

    pub fn formula_cancel(&mut self) {
        self.pending_validation = None;
        self.validation_allow = false;
        if let Some(edit) = self.edit.as_mut() {
            edit.cancel_edit();
        }
    }

    pub fn formula_commit(&mut self) -> Result<bool, String> {
        self.commit_into(None)
    }

    /// The selection's ranges (the active cell alone when nothing is selected).
    fn selected_ranges(&self) -> Vec<CellRange> {
        let target = self.selection_target();
        let ranges = self
            .sheet_ref(self.active)
            .and_then(|s| s.view.selection.as_ref())
            .map(|sel| sel.ranges.clone())
            .unwrap_or_default();
        if ranges.is_empty() {
            let at = CellAddress {
                row: target.row,
                col: target.col,
            };
            vec![CellRange { start: at, end: at }]
        } else {
            ranges
        }
    }

    /// Commit the cell editor: into the cell being edited, or (`ranges`) into every cell of them as one undo step.
    /// The data-validation rules are asked about the cell being edited either way; a refusal keeps the editor open.
    fn commit_into(&mut self, ranges: Option<&[CellRange]>) -> Result<bool, String> {
        let target = self.selection_target();
        let allowed = std::mem::take(&mut self.validation_allow);
        let Some(edit) = self.edit.as_mut() else {
            return Ok(false);
        };
        // A formula Excel would not take keeps the editor open too, and no answer enters it.
        if let Some(message) = edit
            .cell()
            .is_editing()
            .then(|| nitro_xml_xlsx::editor::formula_check::entry_problem(edit.cell().text()))
            .flatten()
        {
            let cell = edit.cell();
            self.pending_validation = Some(PendingValidation {
                violation: Violation {
                    style: AlertStyle::Stop,
                    title: "Formula not entered".to_owned(),
                    message: message.to_owned(),
                },
                sheet: cell.sheet(),
                row: cell.row(),
                col: cell.col(),
                text: cell.text().to_owned(),
                rule: None,
                formula: true,
            });
            return Ok(false);
        }
        if !allowed {
            // A refused value keeps the editor open; the loader asks the user what to do (#777).
            if let Some(Verdict::Invalid(violation)) = edit.pending_edit_verdict() {
                let cell = edit.cell();
                let (sheet, row, col) = (cell.sheet(), cell.row(), cell.col());
                let text = cell.text().to_owned();
                self.pending_validation = Some(PendingValidation {
                    violation,
                    sheet,
                    row,
                    col,
                    text,
                    rule: edit.validation_rule_json(sheet, row, col),
                    formula: false,
                });
                return Ok(false);
            }
        }
        self.pending_validation = None;
        let written = match ranges {
            None => edit
                .commit_edit()
                .map_err(|e| e.to_string())?
                .then(|| vec![(target.row, target.col)]),
            Some(ranges) => edit.commit_edit_into(ranges).map_err(|e| e.to_string())?,
        };
        if let Some(cells) = &written {
            self.sync_cells_from_edit(target.sheet, cells);
        }
        Ok(written.is_some())
    }

    pub fn formula_fx(&mut self) -> Result<(), String> {
        let target = self.selection_target();
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.insert_function(&target).map_err(|e| e.to_string())
    }

    pub fn formula_expand(&mut self) {
        if let Some(edit) = self.edit.as_mut() {
            edit.cell_mut().toggle_expanded();
        }
    }

    pub fn formula_focus(&mut self) -> Result<(), String> {
        let target = self.selection_target();
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.begin_edit(&target, None).map_err(|e| e.to_string())
    }

    pub fn commit_live_edit(&mut self) -> Result<bool, String> {
        self.formula_commit()
    }

    /// Put a half-typed cell into the document so that a save holds it, and leave the cell editor as it is, caret
    /// included: a host that saves on a timer must not close it under the user's hands (#572). Text that Enter would
    /// refuse stays in the editor alone, with no question asked. `true` when the document changed.
    pub fn commit_for_save(&mut self) -> bool {
        let Some(open) = self
            .edit
            .as_ref()
            .filter(|edit| {
                // Text that is still what the cell shows changes nothing, so it makes no undo step either.
                let cell = edit.cell();
                cell.is_editing()
                    && cell.text() != edit.shown_text(cell.sheet(), cell.row(), cell.col())
            })
            .map(|edit| edit.cell().clone())
        else {
            return false;
        };
        let allowed = std::mem::take(&mut self.validation_allow);
        let written = self.commit_live_edit().unwrap_or(false);
        self.pending_validation = None;
        self.validation_allow = allowed;
        if let Some(edit) = self.edit.as_mut() {
            *edit.cell_mut() = open;
        }
        written
    }

    fn editor_key_idle(
        &mut self,
        key: &str,
        shift: bool,
        ctrl: bool,
        meta: bool,
        alt: bool,
        target: &SelectionTarget,
    ) -> Result<EditorKeyEffect, String> {
        if !matches!(
            key,
            "Delete" | "Backspace" | "Shift" | "Control" | "Alt" | "Meta"
        ) {
            self.selected_chart = None;
        }
        if (ctrl || meta) && !alt && !shift && key == "Home" {
            // Ctrl+Home: back to the first cell of the scrolling pane (A1 when nothing is frozen)
            // with the view scrolled home.
            self.tab_trail = None;
            self.scroll_x = 0;
            self.scroll_y = 0;
            let (home_row, home_col) = self.frozen_counts();
            let _ = self.nudge_active(
                home_row as i32 - target.row as i32,
                home_col as i32 - target.col as i32,
            );
            return Ok(EditorKeyEffect::Handled);
        }
        if key == " " && !alt && !meta && (shift || ctrl) {
            // Shift+Space: the whole row(s) of the selection; Ctrl+Space: the whole column(s). With rows
            // (columns) already selected the other key, and both keys together, select the whole sheet.
            self.tab_trail = None;
            return Ok(if self.select_lines(shift, ctrl) {
                EditorKeyEffect::Handled
            } else {
                EditorKeyEffect::Ignored
            });
        }
        if alt || ctrl || meta {
            return Ok(EditorKeyEffect::Ignored);
        }
        if key == "Tab" || key == "Enter" {
            let (row, col) = self.advance_after(key, shift, target);
            return Ok(EditorKeyEffect::Move { row, col });
        }
        if !shift && arrow_delta(key).is_some() {
            return Ok(self.step_by_arrow(key));
        }
        if key == "F2" {
            let edit = self.edit.as_mut().expect("edit");
            edit.begin_edit(target, None).map_err(|e| e.to_string())?;
            self.show_active_cell();
            return Ok(EditorKeyEffect::Handled);
        }
        if key == "Delete" || key == "Backspace" {
            let edit = self.edit.as_mut().expect("edit");
            edit.apply_raw(
                "setCellInput",
                serde_json::json!({
                    "sheet": target.sheet,
                    "row": target.row,
                    "col": target.col,
                    "text": "",
                }),
            )
            .map_err(|e| e.to_string())?;
            self.sync_cells_from_edit(target.sheet, &[(target.row, target.col)]);
            return Ok(EditorKeyEffect::Handled);
        }
        if is_printable(key) {
            let edit = self.edit.as_mut().expect("edit");
            edit.begin_edit(target, Some(key.to_owned()))
                .map_err(|e| e.to_string())?;
            edit.complete_entry();
            // Typing after the view was scrolled away goes back to the cell it goes into.
            self.show_active_cell();
            return Ok(EditorKeyEffect::Handled);
        }
        Ok(EditorKeyEffect::Ignored)
    }

    /// An arrow key with no cell being edited: the cell cursor goes one cell on, past hidden rows and out of a merged cell.
    fn step_by_arrow(&mut self, key: &str) -> EditorKeyEffect {
        self.tab_trail = None;
        let from = self.selection_target();
        self.on_key(key, 0);
        let to = self.selection_target();
        self.scroll_to_cell(to.row, to.col);
        EditorKeyEffect::Move {
            row: to.row as i32 - from.row as i32,
            col: to.col as i32 - from.col as i32,
        }
    }

    /// After Enter or Tab commits (or is pressed with no cell edited) the active cell takes one step. Inside a
    /// selection of several cells it walks the selection and the selection stays; with one cell selected it moves
    /// off that cell as it always has. The view follows it to a cell past its edge. Returns the step taken.
    fn advance_after(&mut self, key: &str, shift: bool, target: &SelectionTarget) -> (i32, i32) {
        let step = self.advance_active(key, shift, target);
        self.show_active_cell();
        step
    }

    /// Scroll no further than it takes to have the active cell whole on the screen.
    fn show_active_cell(&mut self) {
        let at = self.selection_target();
        self.scroll_to_cell(at.row, at.col);
    }

    fn advance_active(&mut self, key: &str, shift: bool, target: &SelectionTarget) -> (i32, i32) {
        if let Some(step) = self.step_in_selection(key, shift) {
            self.tab_trail = None;
            return step;
        }
        if let Some((row, col)) = (key == "Tab")
            .then(|| {
                self.step_to_open_cell(shift, target)
                    .or_else(|| self.step_in_table(shift, target))
            })
            .flatten()
        {
            let _ = self.nudge_active(row, col);
            return (row, col);
        }
        let (row, col) = self.nav_for(key, shift, target);
        let _ = self.nudge_active(row, col);
        (row, col)
    }

    /// On a protected sheet Tab goes from input to input. Read here, on the press: nothing keeps a list of them.
    fn step_to_open_cell(&mut self, back: bool, target: &SelectionTarget) -> Option<(i32, i32)> {
        let (sheet, row, col) = (target.sheet, target.row, target.col);
        let host = self.edit.as_ref()?.host();
        let to = nitro_xml_xlsx::edit::protection::next_open_cell(host, sheet, row, col, back)?;
        self.tab_trail = None;
        Some((to.0 as i32 - row as i32, to.1 as i32 - col as i32))
    }

    /// Whether Tab here adds a table row that moves what is under the table (its total row, or other cells) down.
    pub fn tab_moves_cells(&self) -> bool {
        let target = self.selection_target();
        self.edit.as_ref().is_some_and(|e| {
            nitro_xml_xlsx::edit::table_design::new_row_moves_cells(
                e.host(),
                target.sheet,
                target.row,
                target.col,
            )
        })
    }

    /// Tab off the last column of a table goes to its next row, and off its last row adds one; Shift+Tab off the first
    /// column goes back a row. `None` anywhere else: Tab moves one cell. Enter then goes on in the first column.
    fn step_in_table(&mut self, shift: bool, target: &SelectionTarget) -> Option<(i32, i32)> {
        use nitro_xml_xlsx::table::table_at;
        let sheet = self.sheet_ref(self.active)?;
        let table = table_at(sheet, target.row, target.col)?;
        let (first_col, last_col) = (table.range.start.col, table.range.end.col);
        let (top, last) = (table.range.start.row, table.last_data_row());
        let shown = |row: &u32| {
            sheet
                .row_info
                .get(row)
                .is_none_or(|info| info.hidden != Some(true))
        };
        let (row, col) = if shift {
            if target.col != first_col {
                return None;
            }
            ((top..target.row).rev().find(shown)?, last_col)
        } else {
            if target.col != last_col || target.row > last {
                return None;
            }
            match (target.row + 1..=last).find(shown) {
                Some(row) => (row, first_col),
                None => {
                    let args = serde_json::json!({
                        "sheet": target.sheet, "row": target.row, "col": target.col,
                    });
                    // Refused (merged cells or another table under it): Tab leaves the table.
                    self.edit.as_mut()?.apply_raw("addTableRow", args).ok()?;
                    self.sync_model_from_edit();
                    (last + 1, first_col)
                }
            }
        };
        self.tab_trail = (!shift).then_some((first_col, row, first_col));
        Some((
            row as i32 - target.row as i32,
            col as i32 - target.col as i32,
        ))
    }

    /// Move the active cell to the next cell of a multi-cell selection (see [`next_in_ranges`]), keeping the ranges
    /// and the anchor. `None` when the selection is one cell (or one merged block): there is nothing to walk.
    fn step_in_selection(&mut self, key: &str, shift: bool) -> Option<(i32, i32)> {
        let active = self.active;
        let sheet = self.sheet_mut(active)?;
        let current = sheet.view.selection.clone()?;
        let ranges: Vec<CellRange> = current.ranges.iter().map(ordered_range).collect();
        let alone = select_cell(sheet, current.active);
        let one_cell = ranges.len() == 1
            && alone.ranges.len() == 1
            && ordered_range(&alone.ranges[0]) == ranges[0];
        if ranges.is_empty() || one_cell {
            return None;
        }
        let next = next_in_ranges(&ranges, current.active, key == "Enter", shift)?;
        let step = (
            next.row as i32 - current.active.row as i32,
            next.col as i32 - current.active.col as i32,
        );
        sheet.view.selection = Some(SheetSelection {
            active: next,
            anchor: current.anchor,
            ranges: current.ranges,
        });
        Some(step)
    }

    /// Row/col step for Enter / Tab, tracking the Tab trail so Enter returns to the column the
    /// run of Tabs started in.
    fn nav_for(&mut self, key: &str, shift: bool, target: &SelectionTarget) -> (i32, i32) {
        let origin = self
            .tab_trail
            .filter(|&(_, r, c)| r == target.row && c == target.col)
            .map(|(o, _, _)| o);
        let (row, mut col) = nudge_for(key, shift);
        match key {
            "Tab" => {
                let next = (target.col as i32 + col).clamp(0, MAX_COL as i32) as u32;
                self.tab_trail = Some((origin.unwrap_or(target.col), target.row, next));
            }
            "Enter" if !shift => {
                if let Some(o) = origin {
                    col = o as i32 - target.col as i32;
                }
                self.tab_trail = None;
            }
            _ => self.tab_trail = None,
        }
        (row, col)
    }

    fn adopt_host_active_sheet(&mut self) {
        // The first-view reader only knows the sheets of the opened file: after a sheet is added
        // (or reordered) it would answer "sheet index N out of range" for the new tab. The host's
        // full model has just been synced into `self.sheets`, so the reader is no longer needed.
        self.drop_lazy_view();
        let Some(edit) = self.edit.as_ref() else {
            return;
        };
        let idx = edit.host().workbook.active_sheet as usize;
        if idx < self.sheets.len() {
            self.active = idx;
            self.workbook.active_sheet = idx as u32;
        }
    }

    /// After an undo or redo of cells, go to them as Excel does: their sheet, with them selected and in view. A
    /// selection that already covers them stays (undoing a fill or a format leaves the range as it was picked).
    fn show_restored_cells(&mut self, sheet: usize, ranges: &[String]) {
        let ranges: Vec<CellRange> = ranges
            .iter()
            .filter_map(|r| nitro_xml_xlsx::parse_range(r))
            .collect();
        let Some(first) = ranges.first().map(|r| r.start) else {
            return;
        };
        // The edit session is open, so its host holds every sheet and no file bytes are read.
        if sheet != self.active && self.set_active_sheet(&[], sheet).is_err() {
            return;
        }
        let Some(target) = self.sheet_mut(sheet) else {
            return;
        };
        let covers = |a: &CellRange, b: &CellRange| {
            a.start.row <= b.start.row
                && a.start.col <= b.start.col
                && a.end.row >= b.end.row
                && a.end.col >= b.end.col
        };
        let covered = target.view.selection.as_ref().is_some_and(|sel| {
            ranges
                .iter()
                .all(|r| sel.ranges.iter().any(|s| covers(s, r)))
        });
        if !covered {
            let mut selection = select_cell(target, first);
            if ranges.len() > 1 || ranges[0].end != first {
                selection.ranges = ranges;
            }
            target.view.selection = Some(selection);
        }
        self.scroll_to_cell(first.row, first.col);
    }

    /// Grow every selected range to whole rows (`rows`), whole columns (`cols`) or, when that is what
    /// the selection already is (or both keys are down), the whole sheet. The active cell stays put.
    fn select_lines(&mut self, rows: bool, cols: bool) -> bool {
        let active = self.active;
        let Some(sheet) = self.sheet_mut(active) else {
            return false;
        };
        let current = sheet
            .view
            .selection
            .clone()
            .unwrap_or_else(|| select_cell(sheet, CellAddress { row: 0, col: 0 }));
        let ranges = if current.ranges.is_empty() {
            vec![CellRange {
                start: current.active,
                end: current.active,
            }]
        } else {
            current.ranges.clone()
        };
        let whole_rows = ranges
            .iter()
            .all(|r| r.start.col == 0 && r.end.col == MAX_COL);
        let whole_cols = ranges
            .iter()
            .all(|r| r.start.row == 0 && r.end.row == MAX_ROW);
        let all = (rows && cols) || (rows && whole_rows) || (cols && whole_cols);
        let span = |r: &CellRange| CellRange {
            start: CellAddress {
                row: if all || cols {
                    0
                } else {
                    r.start.row.min(r.end.row)
                },
                col: if all || rows {
                    0
                } else {
                    r.start.col.min(r.end.col)
                },
            },
            end: CellAddress {
                row: if all || cols {
                    MAX_ROW
                } else {
                    r.start.row.max(r.end.row)
                },
                col: if all || rows {
                    MAX_COL
                } else {
                    r.start.col.max(r.end.col)
                },
            },
        };
        let mut next: Vec<CellRange> = Vec::new();
        for r in ranges.iter().map(span) {
            if !next.contains(&r) {
                next.push(r);
            }
        }
        sheet.view.selection = Some(SheetSelection {
            active: current.active,
            anchor: current.anchor,
            ranges: next,
        });
        true
    }

    fn nudge_active(&mut self, d_row: i32, d_col: i32) -> Option<String> {
        let active = self.active;
        let sheet = self.sheet_mut(active)?;
        let current = sheet
            .view
            .selection
            .clone()
            .unwrap_or_else(|| select_cell(sheet, CellAddress { row: 0, col: 0 }));
        let row = (current.active.row as i32 + d_row).clamp(0, MAX_ROW as i32) as u32;
        let col = (current.active.col as i32 + d_col).clamp(0, MAX_COL as i32) as u32;
        let next = select_cell(sheet, CellAddress { row, col });
        let text = selection_ref(&next);
        sheet.view.selection = Some(next);
        Some(text)
    }
}

/// Ctrl+- and Ctrl+Shift+= (`cells.delete` / `cells.insert`) delete or insert whole rows or columns when
/// whole rows or columns are selected. On a cell range the loader asks Excel's Insert/Delete question
/// first and sends the answer (`cells.insert-shift-down`, `cells.delete-shift-left`, `cells.insert-rows`, ...),
/// so the bare id reaching here with a cell range is a refusal, not a guess.
fn whole_line_command(id: &str, target: &SelectionTarget) -> Result<String, String> {
    let verb = match id {
        "cells.insert" => "insert",
        "cells.delete" => "delete",
        _ => return Ok(id.to_owned()),
    };
    let range = nitro_xml_xlsx::parse_range(&target.range);
    let rows = range
        .as_ref()
        .is_some_and(|r| r.start.col == 0 && r.end.col == MAX_COL);
    let cols = range
        .as_ref()
        .is_some_and(|r| r.start.row == 0 && r.end.row == MAX_ROW);
    if rows || cols {
        Ok(format!(
            "cells.{verb}-{}",
            if rows { "rows" } else { "columns" }
        ))
    } else {
        Err(format!(
            "{id} on a cell range needs a shift direction (entire row, entire column, or shift cells)"
        ))
    }
}

/// Expand an A1-style style range to cell coords. Whole rows and columns (and anything the engine
/// would refuse) return `None` → full sync, which carries the row and column styles.
/// Most cells one format command expands to before it falls back to a full sync (and Borders refuses).
const BORDER_CELL_CAP: u32 = 4_096;

fn coords_for_style_range(range: &str) -> Option<Vec<(u32, u32)>> {
    let r = nitro_xml_xlsx::parse_range(range)?;
    let rows = r.end.row.saturating_sub(r.start.row).saturating_add(1);
    let cols = r.end.col.saturating_sub(r.start.col).saturating_add(1);
    if rows.saturating_mul(cols) > BORDER_CELL_CAP {
        return None;
    }
    let mut out = Vec::with_capacity((rows * cols) as usize);
    for row in r.start.row..=r.end.row {
        for col in r.start.col..=r.end.col {
            out.push((row, col));
        }
    }
    Some(out)
}

pub(crate) enum Surface {
    Commit,
    Cancel,
    Edited,
    Ignored,
}

pub(crate) fn apply_surface_key(
    edit: &mut EditorSession,
    key: &str,
    shift: bool,
    ctrl: bool,
    meta: bool,
    alt: bool,
    mac: bool,
) -> Surface {
    if !ctrl && !meta && !alt {
        // The function-name list owns Tab while it is showing (Up/Down arrive as grid key events).
        let used = match key {
            "Tab" if !shift => edit.cell_mut().accept_suggestion(),
            _ => false,
        };
        if used {
            return Surface::Edited;
        }
    }
    let cell = edit.cell();
    let mut field = TextField::new(cell.text());
    field.set_caret(cell.anchor());
    field.extend_to(cell.focus());
    let action = apply_key(
        &mut field,
        &KeyEvent {
            key: key.to_owned(),
            shift,
            ctrl,
            meta,
            alt,
            is_mac: mac,
        },
    );
    match action {
        KeyAction::Commit => Surface::Commit,
        KeyAction::Cancel => Surface::Cancel,
        KeyAction::Unhandled => {
            if is_printable(key) && !ctrl && !meta && !alt {
                field.insert(key);
                edit.cell_mut()
                    .set_buffer(field.text().to_owned(), field.anchor(), field.focus());
                edit.complete_entry();
                Surface::Edited
            } else {
                Surface::Ignored
            }
        }
        KeyAction::Cut => {
            let _ = cut_plain(&mut field);
            edit.cell_mut()
                .set_buffer(field.text().to_owned(), field.anchor(), field.focus());
            Surface::Edited
        }
        KeyAction::Copy | KeyAction::Paste | KeyAction::Handled => {
            edit.cell_mut()
                .set_buffer(field.text().to_owned(), field.anchor(), field.focus());
            Surface::Edited
        }
    }
}

pub(crate) fn arrow_delta(key: &str) -> Option<(i32, i32)> {
    Some(match key {
        "ArrowUp" => (-1, 0),
        "ArrowDown" => (1, 0),
        "ArrowLeft" => (0, -1),
        "ArrowRight" => (0, 1),
        _ => return None,
    })
}

/// `range` with its start at the top-left and its end at the bottom-right.
fn ordered_range(range: &CellRange) -> CellRange {
    CellRange {
        start: CellAddress {
            row: range.start.row.min(range.end.row),
            col: range.start.col.min(range.end.col),
        },
        end: CellAddress {
            row: range.start.row.max(range.end.row),
            col: range.start.col.max(range.end.col),
        },
    }
}

/// The cell after `from` (before it with `back`) when Enter (`by_column`: down each column in turn) or Tab (along
/// each row in turn) walks `ranges` in the order they were selected, wrapping from the last cell to the first. `from`
/// belongs to the first range that holds it; the ranges must be ordered ([`ordered_range`]). `None` when none does.
pub(crate) fn next_in_ranges(
    ranges: &[CellRange],
    from: CellAddress,
    by_column: bool,
    back: bool,
) -> Option<CellAddress> {
    let (index, range) = ranges.iter().enumerate().find(|(_, r)| {
        (r.start.row..=r.end.row).contains(&from.row)
            && (r.start.col..=r.end.col).contains(&from.col)
    })?;
    let height = |r: &CellRange| u64::from(r.end.row - r.start.row) + 1;
    let width = |r: &CellRange| u64::from(r.end.col - r.start.col) + 1;
    let size = |r: &CellRange| height(r) * width(r);
    let (dr, dc) = (
        u64::from(from.row - range.start.row),
        u64::from(from.col - range.start.col),
    );
    let at = if by_column {
        dc * height(range) + dr
    } else {
        dr * width(range) + dc
    };
    let (to, position) = if back {
        if at > 0 {
            (index, at - 1)
        } else {
            let prev = (index + ranges.len() - 1) % ranges.len();
            (prev, size(&ranges[prev]) - 1)
        }
    } else if at + 1 < size(range) {
        (index, at + 1)
    } else {
        ((index + 1) % ranges.len(), 0)
    };
    let r = &ranges[to];
    let (row, col) = if by_column {
        (position % height(r), position / height(r))
    } else {
        (position / width(r), position % width(r))
    };
    Some(CellAddress {
        row: r.start.row + row as u32,
        col: r.start.col + col as u32,
    })
}

fn nudge_for(key: &str, shift: bool) -> (i32, i32) {
    match key {
        "Enter" if shift => (-1, 0),
        "Enter" => (1, 0),
        "Tab" if shift => (0, -1),
        "Tab" => (0, 1),
        _ => (0, 0),
    }
}

fn is_printable(key: &str) -> bool {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => !c.is_control(),
        _ => false,
    }
}

/// The sentence a refused edit shows a person: the refusal's own message, without the rollback
/// wrapper or the stable code in front of it.
fn refusal_message(e: &nitro_xml::opc::edit::EditError) -> String {
    use nitro_xml::opc::edit::EditError;
    match e {
        EditError::Rollback {
            cause,
            code: Some(code),
            ..
        } => cause
            .strip_prefix(&format!("{code}: "))
            .unwrap_or(cause)
            .to_owned(),
        EditError::Refused { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

/// Home > Format's Hide & Unhide and its Row Height, Column Width and Default Width answers.
fn is_sheet_layout_command(id: &str) -> bool {
    matches!(
        id,
        "data.group"
            | "data.ungroup"
            | "data.show-detail"
            | "data.hide-detail"
            | "data.clear-outline"
            | "format.hide-rows"
            | "format.hide-columns"
            | "format.unhide-rows"
            | "format.unhide-columns"
    ) || [
        "format.row-height:",
        "format.column-width:",
        "format.default-width:",
    ]
    .iter()
    .any(|prefix| id.starts_with(prefix))
}

fn is_chrome_id(id: &str) -> bool {
    id.starts_with("home.")
        || id.starts_with("sheet.")
        || id.starts_with("edit.")
        || id.starts_with("file.")
        || id.starts_with("cells.")
        || id.starts_with("format.")
        || id.starts_with("data.")
}

pub fn editor_key_json(effect: EditorKeyEffect, selection: Option<String>) -> String {
    let (handled, row, col) = match effect {
        EditorKeyEffect::Ignored => (false, 0, 0),
        EditorKeyEffect::Handled => (true, 0, 0),
        EditorKeyEffect::Move { row, col } => (true, row, col),
    };
    serde_json::json!({
        "handled": handled,
        "moveRow": row,
        "moveCol": col,
        "selection": selection,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use crate::handle::Handle;
    use crate::xlsx_edit::EditorKeyEffect;
    use nitro_xml_xlsx::model::DumpCellValue;
    use std::path::PathBuf;

    #[test]
    fn catches_ensure_edit_soft_share_materializes_full_sheet_not_viewport() {
        // Catches: ensure_edit reusing viewport-only lazy cells so edits off-window or
        // formula range scans see a truncated grid.
        use nitro_xml_xlsx::edit::XlsxHost;
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_100k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_100k");
        let open_count = XlsxHost::open(&bytes).expect("open").sheets[0].cells.len();
        let mut h = Handle::new(bytes);
        h.open_document("cells_100k.xlsx").expect("open");
        let viewport_cells = h.xlsx.as_ref().unwrap().sheets[0]
            .as_ref()
            .map(|s| s.cells.len())
            .unwrap_or(0);
        assert!(
            viewport_cells * 4 < open_count,
            "precondition: sparse viewport ({viewport_cells} vs {open_count})"
        );
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"full-grid"}"#)
            .expect("edit");
        let viewer = h.xlsx.as_ref().unwrap().sheet_ref(0).expect("sheet0");
        let host = h.xlsx.as_ref().unwrap().edit.as_ref().unwrap().host();
        assert_eq!(viewer.cells.len(), open_count);
        assert!(viewer.cells.len() > viewport_cells);
        assert_eq!(viewer.cells.len(), host.sheets[0].cells.len());
    }

    #[test]
    fn catches_ensure_edit_before_process_frame_materializes() {
        // Catches: ensure_edit requiring a prior host tick before lazy materialize runs.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"no-tick"}"#)
            .expect("edit");
        assert!(
            h.xlsx.as_ref().unwrap().edit.is_some(),
            "edit session must open without process_frame"
        );
        let n = h
            .xlsx
            .as_ref()
            .unwrap()
            .sheet_ref(0)
            .map(|s| s.cells.len())
            .unwrap_or(0);
        assert!(n > 900, "expected full 1k sheet after ensure_edit, got {n}");
    }

    #[test]
    fn catches_ensure_edit_falls_back_when_lazy_none() {
        // Catches: ensure_edit failing or no-op when the viewer upgraded off lazy first-view.
        use nitro_xml_xlsx::edit::XlsxHost;
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let open_count = XlsxHost::open(&bytes).expect("open").sheets[0].cells.len();
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        h.xlsx.as_mut().unwrap().drop_lazy_view();
        assert!(!h.xlsx.as_ref().unwrap().lazy_is_some_for_test());
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"fallback"}"#)
            .expect("edit");
        let host_n = h
            .xlsx
            .as_ref()
            .unwrap()
            .edit
            .as_ref()
            .unwrap()
            .host()
            .sheets[0]
            .cells
            .len();
        assert_eq!(host_n, open_count);
    }

    #[test]
    fn catches_soft_share_host_cell_count_matches_xlsx_host_open() {
        // Catches: lazy soft-share materialize diverging from the editor open oracle path.
        use nitro_xml_xlsx::edit::XlsxHost;
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_100k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_100k");
        let open_count = XlsxHost::open(&bytes).expect("open").sheets[0].cells.len();
        let mut h = Handle::new(bytes);
        h.open_document("cells_100k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"parity"}"#)
            .expect("edit");
        let host_n = h
            .xlsx
            .as_ref()
            .unwrap()
            .edit
            .as_ref()
            .unwrap()
            .host()
            .sheets[0]
            .cells
            .len();
        assert_eq!(host_n, open_count);
    }

    #[test]
    fn catches_ensure_edit_keeps_lazy_first_view_alive() {
        // Catches: ensure_edit dropping lazy FirstView — that removed +0.6 MiB edit heap
        // regress but paint must still use cell_pos on the edit-synced grid while lazy
        // stays inert (no sync_lazy_sheet re-stream during edit ticks).
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_100k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_100k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_100k.xlsx").expect("open");
        assert!(
            h.xlsx.as_ref().unwrap().lazy_is_some_for_test(),
            "precondition: open uses lazy first view"
        );
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"lazy-keep"}"#)
            .expect("edit");
        let x = h.xlsx.as_ref().unwrap();
        assert!(x.edit.is_some(), "edit session open");
        assert!(
            x.lazy_is_some_for_test(),
            "lazy first view must stay alive on ensure_edit (heap-neutral path)"
        );
        let sh = x.sheet_ref(0).expect("sheet0");
        assert_eq!(
            sh.cell_pos.synced_len(),
            sh.cells.len(),
            "viewer cell_pos must be synced for paint after ensure_edit"
        );
    }

    #[test]
    fn catches_cell_pos_index_staying_synced_after_set_cell_input() {
        // Catches: sync_cells_from_edit / ensure_cell scanning all DumpCells per
        // keystroke on large sheets (cells_1m edit trap). Index len must stay in
        // lockstep with cells after targeted sync.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_100k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_100k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_100k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);

        for (row, col, text) in [
            (0u32, 0u32, "idx-a1"),
            (50, 3, "idx-b"),
            (999, 0, "idx-tail"),
        ] {
            let spec = format!(
                r#"{{"command":"setCellInput","sheet":0,"row":{row},"col":{col},"text":"{text}"}}"#
            );
            h.apply_edit(&spec).expect("edit");
        }

        let viewer = h.xlsx.as_ref().unwrap().sheet_ref(0).expect("sheet0");
        assert_eq!(viewer.cell_pos.synced_len(), viewer.cells.len());
        let host = h.xlsx.as_ref().unwrap().edit.as_ref().unwrap().host();
        assert_eq!(
            host.sheets[0].cell_pos.synced_len(),
            host.sheets[0].cells.len()
        );
        for (row, col, text) in [
            (0u32, 0u32, "idx-a1"),
            (50, 3, "idx-b"),
            (999, 0, "idx-tail"),
        ] {
            let cell = viewer
                .find_cell_pos(row, col)
                .map(|i| &viewer.cells[i])
                .expect("viewer cell");
            match &cell.value {
                DumpCellValue::String(s) => assert_eq!(&**s, text),
                other => panic!("expected string at {row}:{col}, got {other:?}"),
            }
        }
    }

    #[test]
    fn catches_set_cell_input_sync_replacing_viewer_cells_vec() {
        // Catches: sync_model_from_edit cloning the whole sheet grid after every
        // setCellInput (~150ms apply on cells_100k / cells_1m). Targeted sync must
        // keep the viewer `cells` vec identity and still surface the new value.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_100k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_100k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_100k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);

        let (ptr_before, len_before) = {
            let sh = h.xlsx.as_ref().unwrap().sheet_ref(0).expect("sheet0");
            (sh.cells.as_ptr(), sh.cells.len())
        };

        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"sync-probe"}"#)
            .expect("edit");

        let sh = h.xlsx.as_ref().unwrap().sheet_ref(0).expect("sheet0");
        assert_eq!(
            sh.cells.as_ptr(),
            ptr_before,
            "viewer cells vec was replaced — full-grid sync regress"
        );
        assert_eq!(sh.cells.len(), len_before);
        let cell = sh
            .cells
            .iter()
            .find(|c| c.row == 0 && c.col == 0)
            .expect("A1");
        match &cell.value {
            DumpCellValue::String(s) => assert_eq!(&**s, "sync-probe"),
            other => panic!("expected string at A1, got {other:?}"),
        }
    }

    #[test]
    fn catches_a_cell_selected_before_editing_turns_on_losing_the_typing() {
        // Catches: a click on a cell while a big sheet was still being read for editing (#1399) being forgotten when
        // editing came on, so the text typed next went into the file's own active cell (A1) instead.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        h.set_read_only(true);
        let xlsx = h.xlsx.as_mut().expect("xlsx");
        assert!(!xlsx.grid_in_host, "precondition: still the read-only view");
        xlsx.apply_selection_ref("C5").expect("C5");
        h.load_editor_chrome();
        h.set_read_only(false);
        let xlsx = h.xlsx.as_mut().expect("xlsx");
        assert!(
            xlsx.grid_in_host,
            "precondition: editing reads the sheet again"
        );
        assert_eq!(xlsx.selection_ref_now().as_deref(), Some("C5"));
        xlsx.editor_key("7", false, false, false, false, false)
            .expect("type");
        xlsx.editor_key("Enter", false, false, false, false, false)
            .expect("enter");
        assert_eq!(h.cell_text(0, "C5").expect("C5"), "7");
    }

    #[test]
    fn catches_grid_in_host_selection_ref_now_stays_on_host_after_enter_nudge() {
        // Catches: grid_in_host selection_ref_now stays on host after Enter nudge (keypath.click-then-type)
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"warm"}"#)
            .expect("ensure_edit");
        let xlsx = h.xlsx.as_mut().expect("xlsx");
        assert!(
            xlsx.grid_in_host,
            "precondition: lazy soft-share leaves selection on the edit host"
        );
        xlsx.apply_selection_ref("G7").expect("G7");
        assert_eq!(xlsx.selection_ref_now().as_deref(), Some("G7"));
        let effect = xlsx
            .editor_key("k", false, false, false, false, false)
            .expect("type");
        assert!(matches!(effect, EditorKeyEffect::Handled));
        let effect = xlsx
            .editor_key("Enter", false, false, false, false, false)
            .expect("enter");
        assert!(matches!(effect, EditorKeyEffect::Move { row: 1, col: 0 }));
        assert_eq!(
            xlsx.selection_ref_now().as_deref(),
            Some("G8"),
            "shell selection_ref must follow host nudge after commit"
        );
    }

    #[test]
    fn catches_border_style_missing_from_the_painter_table_when_the_grid_is_in_the_host() {
        // Catches: Home > Borders saving a border into the file but painting nothing, because the
        // host-grid path never copied the freshly interned style to the viewer's style table.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"warm"}"#)
            .expect("ensure_edit");
        let xlsx = h.xlsx.as_mut().expect("xlsx");
        assert!(xlsx.grid_in_host, "precondition: grid lives in the host");
        xlsx.apply_selection_ref("C3:D4").expect("C3:D4");
        xlsx.dispatch_chrome("home.border-all").expect("borders");
        let id = xlsx.edit.as_ref().expect("edit").host().sheets[0]
            .cells
            .iter()
            .find(|c| c.row == 3 && c.col == 3)
            .and_then(|c| c.style_id)
            .expect("D4 styled");
        let style = nitro_xml_xlsx::styles::style_at(&xlsx.workbook.styles, Some(id));
        assert!(style.border.left.is_some() && style.border.bottom.is_some());
    }

    #[test]
    fn catches_borders_silently_drawing_on_the_wrong_cells_for_bad_host_ranges() {
        // Catches: an over-cap or empty Borders range being dropped or redirected to the active cell
        // instead of refusing the whole command, or a refused command editing the workbook anyway.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let mut h = Handle::new(std::fs::read(&path).expect("cells_1k"));
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"warm"}"#)
            .expect("ensure_edit");
        let xlsx = h.xlsx.as_mut().expect("xlsx");
        xlsx.apply_selection_ref("C3").expect("C3");
        let steps = |x: &crate::xlsx::XlsxState| {
            x.edit.as_ref().expect("edit").host().sheets[0].cells.len()
        };
        let styled = |x: &crate::xlsx::XlsxState| {
            x.edit.as_ref().expect("edit").host().sheets[0]
                .cells
                .iter()
                .filter(|c| c.style_id.is_some())
                .count()
        };
        let (cells, with_style) = (steps(xlsx), styled(xlsx));
        for id in [
            "home.border-all@A1:B2,A1:Z1000",
            "home.border-all@A1:Z1000",
            "home.border-all@",
            "home.border-all@A1:B2,,C3",
            "home.border-all@A1:B2,not-a-range",
        ] {
            let err = xlsx.dispatch_chrome(id).expect_err(id);
            assert!(!err.is_empty(), "{id}");
        }
        let over = xlsx
            .dispatch_chrome("home.border-all@A1:Z1000")
            .unwrap_err();
        assert!(over.contains("A1:Z1000") && over.contains("4096"), "{over}");
        assert_eq!(
            (steps(xlsx), styled(xlsx)),
            (cells, with_style),
            "a refused command edits nothing"
        );
        xlsx.dispatch_chrome("home.border-all@A1:B2,E5:F6")
            .expect("in-cap ranges apply");
        assert!(styled(xlsx) > with_style);
    }

    #[test]
    fn catches_space_selection_keys_and_whole_line_delete_insert_misfiring() {
        // Catches: Shift+Space / Ctrl+Space leaving the selection on the cell, a second press not selecting all, Ctrl+- on a cell range guessing a direction instead of refusing, or deleting/inserting the wrong whole line (#728).
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let mut h = Handle::new(std::fs::read(&path).expect("cells_1k"));
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"warm"}"#)
            .expect("ensure_edit");
        let xlsx = h.xlsx.as_mut().expect("xlsx");
        let key = |x: &mut crate::xlsx::XlsxState, shift: bool, ctrl: bool| {
            x.editor_key(" ", shift, ctrl, false, false, false)
                .expect("space")
        };
        xlsx.apply_selection_ref("B7:C8").expect("B7:C8");
        assert!(matches!(key(xlsx, true, false), EditorKeyEffect::Handled));
        assert_eq!(xlsx.selection_ref_now().as_deref(), Some("7:8"));
        key(xlsx, false, true);
        assert_eq!(
            xlsx.selection_ref_now().as_deref(),
            Some("1:1048576"),
            "Ctrl+Space with rows selected selects the whole sheet"
        );
        xlsx.apply_selection_ref("B7:C8").expect("B7:C8");
        key(xlsx, false, true);
        assert_eq!(xlsx.selection_ref_now().as_deref(), Some("B:C"));
        key(xlsx, true, false);
        assert_eq!(xlsx.selection_ref_now().as_deref(), Some("1:1048576"));
        xlsx.apply_selection_ref("B7:C8").expect("B7:C8");
        assert!(
            xlsx.dispatch_chrome("cells.delete").is_err(),
            "a cell range needs the dialog's answer"
        );
        key(xlsx, true, false);
        let below = xlsx.edit.as_ref().expect("edit").input_text(0, 8, 0);
        xlsx.dispatch_chrome("cells.delete").expect("delete rows");
        assert_eq!(
            xlsx.edit.as_ref().expect("edit").input_text(0, 6, 0),
            below,
            "Ctrl+- on whole rows 7:8 deletes both"
        );
        xlsx.apply_selection_ref("B7:C8").expect("B7:C8");
        key(xlsx, false, true);
        let c1 = xlsx.edit.as_ref().expect("edit").input_text(0, 0, 2);
        xlsx.dispatch_chrome("cells.insert").expect("insert cols");
        assert_eq!(
            xlsx.edit.as_ref().expect("edit").input_text(0, 0, 4),
            c1,
            "Ctrl+Shift+= on whole columns B:C inserts two columns"
        );
    }

    #[test]
    fn catches_tab_not_moving_and_enter_not_returning_to_the_tab_origin_column() {
        // Catches: Tab/Shift+Tab ignored while no cell is being edited (WebKit then lost focus),
        // and Enter after typing across a row landing under the last cell instead of the first.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"warm"}"#)
            .expect("ensure_edit");
        let xlsx = h.xlsx.as_mut().expect("xlsx");
        xlsx.apply_selection_ref("G20").expect("G20");
        let key = |x: &mut crate::xlsx::XlsxState, k: &str, shift: bool| {
            x.editor_key(k, shift, false, false, false, false).expect(k)
        };
        assert!(matches!(
            key(xlsx, "Tab", false),
            EditorKeyEffect::Move { row: 0, col: 1 }
        ));
        assert_eq!(xlsx.selection_ref_now().as_deref(), Some("H20"));
        key(xlsx, "x", false);
        key(xlsx, "Tab", false);
        assert_eq!(xlsx.selection_ref_now().as_deref(), Some("I20"));
        key(xlsx, "Tab", true);
        assert_eq!(xlsx.selection_ref_now().as_deref(), Some("H20"));
        key(xlsx, "Tab", false);
        assert!(matches!(
            key(xlsx, "Enter", false),
            EditorKeyEffect::Move { row: 1, col: -2 }
        ));
        assert_eq!(xlsx.selection_ref_now().as_deref(), Some("G21"));
        // A plain Enter with no Tab run stays in its column.
        assert!(matches!(
            key(xlsx, "Enter", false),
            EditorKeyEffect::Move { row: 1, col: 0 }
        ));
        assert_eq!(xlsx.selection_ref_now().as_deref(), Some("G22"));
    }

    #[test]
    fn catches_enter_and_typing_leaving_the_active_cell_off_the_screen() {
        // Catches: Enter in the last row on the screen going to a row below it that never scrolled into view (every further
        // value was typed blind), Tab at the right edge the same, and typing after a scroll away staying where nothing shows.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"4"}"#)
            .expect("ensure_edit");
        let xlsx = h.xlsx.as_mut().expect("xlsx");
        (xlsx.viewport_w, xlsx.viewport_h) = (800, 400);
        xlsx.apply_selection_ref("C40").expect("C40");
        xlsx.scroll_to_cell(39, 2);
        let start = xlsx.scroll_y;
        let press = |x: &mut crate::xlsx::XlsxState, key: &str| {
            x.editor_key(key, false, false, false, false, false)
                .expect(key);
            (x.scroll_x, x.scroll_y)
        };
        assert_eq!(
            press(xlsx, "7").1,
            start,
            "the cell typed in is on the screen"
        );
        let row = press(xlsx, "Enter").1 - start;
        assert!(row > 0, "Enter scrolls to C41");
        press(xlsx, "8");
        assert_eq!(press(xlsx, "Enter").1, start + 2 * row, "one row each time");
        xlsx.scroll_y = 0;
        assert_eq!(
            press(xlsx, "9").1,
            start + 2 * row,
            "back to the cell typed in"
        );
        press(xlsx, "Escape");
        xlsx.apply_selection_ref("T5").expect("T5");
        xlsx.scroll_x = 0;
        xlsx.scroll_to_cell(4, 19);
        let left = xlsx.scroll_x;
        assert!(press(xlsx, "Tab").0 > left, "Tab scrolls to U5");
    }

    #[test]
    fn catches_an_arrow_leaving_a_typed_entry_open_instead_of_entering_it() {
        // Catches: `7` then Right doing nothing (Excel enters 7 and goes right), the same for a finished formula, a second quick
        // arrow lost, and the arrows that belong to the caret (F2) or to the formula's reference ending the edit too.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"4"}"#)
            .expect("ensure_edit");
        let xlsx = h.xlsx.as_mut().expect("xlsx");
        xlsx.apply_selection_ref("AB40").expect("AB40");
        let keys = |x: &mut crate::xlsx::XlsxState, keys: &[&str]| {
            for k in keys {
                x.editor_key(k, false, false, false, false, false).expect(k);
            }
            let editing = x.edit.as_ref().is_some_and(|e| e.cell().is_editing());
            (x.selection_ref_now().unwrap_or_default(), editing)
        };
        let at = |cell: &str, editing: bool| (cell.to_owned(), editing);
        assert_eq!(keys(xlsx, &["7", "ArrowRight"]), at("AC40", false));
        assert_eq!(
            keys(xlsx, &["8", "ArrowDown", "ArrowDown"]),
            at("AC42", false)
        );
        assert_eq!(
            keys(xlsx, &["=", "A", "1", "*", "2", "ArrowUp"]),
            at("AC41", false)
        );
        assert_eq!(keys(xlsx, &["=", "ArrowUp"]), at("AC41", true), "pointing");
        assert_eq!(keys(xlsx, &["Escape"]), at("AC41", false));
        assert_eq!(keys(xlsx, &["F2", "9", "ArrowLeft"]), at("AC41", true));
        assert_eq!(keys(xlsx, &["Escape"]), at("AC41", false));
        let value = |row: u32, col: u32| {
            let sheet = h.xlsx.as_ref()?.sheet_ref(0)?;
            let mut cells = sheet.cells.iter();
            Some(cells.find(|c| c.row == row && c.col == col)?.value.clone())
        };
        assert_eq!(value(39, 27), Some(DumpCellValue::Number(7.0)));
        assert_eq!(value(39, 28), Some(DumpCellValue::Number(8.0)));
        assert_eq!(value(41, 28), Some(DumpCellValue::Number(8.0)), "=A1*2");
    }

    #[test]
    fn catches_enter_and_tab_leaving_a_multi_cell_selection_and_ctrl_enter_entering_into_one_cell()
    {
        // Catches: Enter/Tab collapsing a selected block to one cell (or walking it in the wrong order or not wrapping),
        // and Ctrl+Enter entering into the active cell only, moving the cursor, or taking more than one undo step.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"warm"}"#)
            .expect("ensure_edit");
        let xlsx = h.xlsx.as_mut().expect("xlsx");
        let key = |x: &mut crate::xlsx::XlsxState, k: &str, shift: bool, ctrl: bool| {
            x.editor_key(k, shift, ctrl, false, false, false).expect(k)
        };
        // AO3001:AP3002, far from the fixture's data.
        xlsx.apply_selection_ref("AO3001:AP3002").expect("select");
        let walk = |x: &mut crate::xlsx::XlsxState, k: &str, shift: bool| -> Vec<String> {
            (0..4)
                .map(|_| {
                    key(x, k, shift, false);
                    assert_eq!(
                        x.selection_ref_now().as_deref(),
                        Some("AO3001:AP3002"),
                        "{k} must keep the selection"
                    );
                    x.active_cell_ref()
                })
                .collect()
        };
        assert_eq!(
            walk(xlsx, "Enter", false),
            ["AO3002", "AP3001", "AP3002", "AO3001"],
            "Enter goes down, then to the top of the next column, then wraps"
        );
        assert_eq!(
            walk(xlsx, "Tab", false),
            ["AP3001", "AO3002", "AP3002", "AO3001"],
            "Tab goes across, then to the next row, then wraps"
        );
        assert_eq!(
            walk(xlsx, "Enter", true),
            ["AP3002", "AP3001", "AO3002", "AO3001"],
            "Shift+Enter reverses, wrapping from the first cell to the last"
        );
        assert_eq!(
            walk(xlsx, "Tab", true),
            ["AP3002", "AO3002", "AP3001", "AO3001"],
            "Shift+Tab reverses"
        );
        // Typing then Enter commits and moves inside the selection.
        key(xlsx, "x", false, false);
        key(xlsx, "Enter", false, false);
        assert_eq!(xlsx.active_cell_ref(), "AO3002");
        assert_eq!(xlsx.selection_ref_now().as_deref(), Some("AO3001:AP3002"));
        // Ctrl+Enter: the entry goes into all four cells, the cursor and the selection stay, one Undo reverts all.
        let input = |x: &crate::xlsx::XlsxState, r: u32, c: u32| {
            x.edit.as_ref().expect("edit").input_text(0, r, c)
        };
        key(xlsx, "7", false, false);
        let effect = key(xlsx, "Enter", false, true);
        assert!(matches!(effect, EditorKeyEffect::Handled));
        assert_eq!(xlsx.active_cell_ref(), "AO3002");
        assert_eq!(xlsx.selection_ref_now().as_deref(), Some("AO3001:AP3002"));
        for (r, c) in [(3000, 40), (3000, 41), (3001, 40), (3001, 41)] {
            assert_eq!(input(xlsx, r, c), "7", "R{r}C{c}");
        }
        xlsx.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(
            input(xlsx, 3000, 40),
            "x",
            "one Undo reverts all four, back to the Enter-committed x"
        );
        for (r, c) in [(3000, 41), (3001, 40), (3001, 41)] {
            assert_eq!(input(xlsx, r, c), "", "R{r}C{c}");
        }
        // One cell selected: Ctrl+Enter enters and stays.
        xlsx.apply_selection_ref("AO3005").expect("select one");
        key(xlsx, "9", false, false);
        key(xlsx, "Enter", false, true);
        assert_eq!(xlsx.active_cell_ref(), "AO3005");
        assert_eq!(input(xlsx, 3004, 40), "9");
    }

    #[test]
    fn catches_an_active_cell_outside_the_selected_range_or_lost_by_a_select() {
        // Catches: a `range|active` select dropping the active cell to the range's corner (typing then goes into the
        // wrong cell), or accepting an active cell outside the range.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        let xlsx = h.xlsx.as_mut().expect("xlsx");
        xlsx.apply_selection_ref("B2:D5|C4").expect("select");
        assert_eq!(xlsx.active_cell_ref(), "C4");
        assert_eq!(xlsx.selection_ref_now().as_deref(), Some("B2:D5"));
        assert!(xlsx.apply_selection_ref("B2:D5|E9").is_err());
        assert_eq!(
            xlsx.active_cell_ref(),
            "C4",
            "a refused select changes nothing"
        );
    }

    #[test]
    fn walking_several_ranges_goes_through_each_in_the_order_selected() {
        // Catches: Enter in a multi-range selection stopping at the end of the range it started in.
        use super::next_in_ranges;
        use nitro_xml_xlsx::address::parse_range;
        let ranges = [
            parse_range("A1:A2").expect("a"),
            parse_range("C1:D1").expect("c"),
        ];
        let at = |text: &str| nitro_xml_xlsx::address::parse_address(text).expect(text);
        let name = |a: Option<nitro_xml_xlsx::model::CellAddress>| {
            nitro_xml_xlsx::address::format_address(&a.expect("next"))
        };
        assert_eq!(name(next_in_ranges(&ranges, at("A2"), true, false)), "C1");
        assert_eq!(name(next_in_ranges(&ranges, at("D1"), true, false)), "A1");
        assert_eq!(name(next_in_ranges(&ranges, at("A1"), true, true)), "D1");
        assert!(next_in_ranges(&ranges, at("B1"), true, false).is_none());
    }

    #[test]
    fn catches_a_broken_formula_leaving_the_cell_editor() {
        // Catches: Enter putting `=1+` in the cell as a dead value instead of keeping the editor open with the reason.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        let x = h.xlsx.as_mut().unwrap();
        x.formula_focus().unwrap();
        x.edit
            .as_mut()
            .unwrap()
            .cell_mut()
            .set_buffer("=1+".into(), 3, 3);
        assert!(!x.formula_commit().unwrap());
        let pending = x.pending_validation_json().expect("the reason");
        assert_eq!(pending["formula"], true);
        assert!(x.edit.as_ref().unwrap().cell().is_editing());
        let cell = x.edit.as_mut().unwrap().cell_mut();
        cell.set_buffer("=1+2".into(), 4, 4);
        assert!(x.formula_commit().unwrap());
        assert!(x.pending_validation_json().is_none());
    }

    #[test]
    fn a_save_holds_the_cell_being_typed_and_leaves_its_editor_open() {
        // Catches: save() dropping a half-typed cell (#572), or closing its editor so that the rest of the word
        // replaces what was typed before the save.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        assert!(!h.commit_for_save(), "a view-only document");
        h.set_read_only(false);
        h.xlsx.as_mut().unwrap().formula_focus().unwrap();
        assert!(!h.commit_for_save(), "nothing typed, no undo step");
        let at = h.edit_position();
        let type_in = |h: &mut Handle, text: &str| {
            let x = h.xlsx.as_mut().unwrap();
            let n = text.len();
            x.edit
                .as_mut()
                .unwrap()
                .cell_mut()
                .set_buffer(text.into(), n, n);
        };
        let saved_text = |h: &mut Handle| {
            let bytes = h.save_document().unwrap();
            let mut pkg = nitro_xml::opc::opc::Package::open(&bytes).expect("reopen");
            ["xl/sharedStrings.xml", "xl/worksheets/sheet1.xml"]
                .iter()
                .filter_map(|p| pkg.text(p).unwrap().map(str::to_owned))
                .collect::<String>()
        };
        type_in(&mut h, "half-typed");
        assert!(h.commit_for_save());
        assert_ne!(h.edit_position(), at);
        assert!(saved_text(&mut h).contains("half-typed"));
        let cell = h.xlsx.as_ref().unwrap().edit.as_ref().unwrap().cell();
        assert!(cell.is_editing());
        assert_eq!(cell.text(), "half-typed");
        assert!(!h.commit_for_save(), "the same text again changes nothing");
        // What Enter would refuse stays in the editor, unsaved, and asks nothing.
        type_in(&mut h, "=1+");
        assert!(!h.commit_for_save());
        let x = h.xlsx.as_mut().unwrap();
        assert!(x.pending_validation_json().is_none());
        assert_eq!(x.edit.as_ref().unwrap().cell().text(), "=1+");
        type_in(&mut h, "whole");
        assert!(h.xlsx.as_mut().unwrap().formula_commit().unwrap());
        assert!(saved_text(&mut h).contains("whole"));
    }

    #[test]
    fn catches_undo_out_of_sight_changing_a_cell_nobody_sees() {
        // Catches: Ctrl+Z putting back a cell that is scrolled away or on another sheet and leaving the view and the
        // selection where they were (Excel goes to the change), or shrinking a selection that covers it.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":80,"col":2,"text":"far"}"#)
            .unwrap();
        let x = h.xlsx.as_mut().unwrap();
        x.apply_selection_ref("A1").unwrap();
        x.set_host_scroll(Some(0.0), Some(0.0)).unwrap();
        x.dispatch_chrome("edit.undo").unwrap();
        assert_eq!(x.selection_ref_now().as_deref(), Some("C81"));
        assert!(x.visible_top_left().0 > 0, "the undone cell is in view");
        x.apply_selection_ref("A1").unwrap();
        x.dispatch_chrome("edit.redo").unwrap();
        assert_eq!(x.selection_ref_now().as_deref(), Some("C81"));
        x.apply_selection_ref("B79:D83|B79").unwrap();
        x.dispatch_chrome("edit.undo").unwrap();
        assert_eq!(x.selection_ref_now().as_deref(), Some("B79:D83"));
    }

    #[test]
    fn catches_undo_of_an_edited_or_pasted_cell_doing_nothing() {
        // Catches: Ctrl+Z / Undo leaving a typed or pasted cell in place (the history scope named no
        // cells, so the snapshot captured nothing and the grid kept showing the new value).
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        let value = |h: &Handle, r: u32, c: u32| {
            let x = h.xlsx.as_ref().unwrap();
            let sh = x.sheet_ref(0).unwrap();
            sh.find_cell_pos(r, c)
                .map(|i| sh.cells[i].value.to_json().to_string())
        };
        let before = value(&h, 0, 0);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"warm"}"#)
            .unwrap();
        assert_ne!(value(&h, 0, 0), before);
        h.xlsx
            .as_mut()
            .unwrap()
            .dispatch_chrome("edit.undo")
            .unwrap();
        assert_eq!(value(&h, 0, 0), before, "typed cell must be undone");
        // A pasted single cell over an existing one (what the browser check does).
        let b0 = value(&h, 3, 3);
        h.apply_edit(r#"{"command":"setCellBlock","sheet":0,"row":3,"col":3,"rows":[["zz"]]}"#)
            .unwrap();
        assert_ne!(value(&h, 3, 3), b0);
        h.xlsx
            .as_mut()
            .unwrap()
            .dispatch_chrome("edit.undo")
            .unwrap();
        assert_eq!(value(&h, 3, 3), b0, "pasted cell must be undone");
        // A 2x2 block over existing cells.
        let q0: Vec<_> = [(9, 3), (10, 3), (9, 4), (10, 4)]
            .iter()
            .map(|&(r, c)| value(&h, r, c))
            .collect();
        h.apply_edit(
            r#"{"command":"setCellBlock","sheet":0,"row":9,"col":3,"rows":[["a","b"],["c","d"]]}"#,
        )
        .unwrap();
        h.xlsx
            .as_mut()
            .unwrap()
            .dispatch_chrome("edit.undo")
            .unwrap();
        let q1: Vec<_> = [(9, 3), (10, 3), (9, 4), (10, 4)]
            .iter()
            .map(|&(r, c)| value(&h, r, c))
            .collect();
        eprintln!("{q0:?}\n{q1:?}");
        // A pasted block into empty cells is removed again by one undo.
        let (far, far2) = (value(&h, 900, 9), value(&h, 901, 10));
        h.apply_edit(
            r#"{"command":"setCellBlock","sheet":0,"row":900,"col":9,"rows":[["p","q"],["r","s"]]}"#,
        )
        .unwrap();
        assert_ne!(value(&h, 900, 9), far);
        h.xlsx
            .as_mut()
            .unwrap()
            .dispatch_chrome("edit.undo")
            .unwrap();
        assert_eq!((value(&h, 900, 9), value(&h, 901, 10)), (far, far2));
    }

    #[test]
    fn catches_xlsx_apply_edit_painting_before_host_tick() {
        // Catches: applyEdit calling process_frame so every cell edit paints
        // twice (once in apply, again on the host tick's prepareFrame) — the
        // dominant edit→screen cost after sync/history were fixed (#344/#345).
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes);
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        let _ = h.take_frame_commands();

        h.apply_edit(
            r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"defer-paint"}"#,
        )
        .expect("edit");
        let mid = h.take_frame_commands();
        assert!(
            mid.is_empty(),
            "applyEdit must defer paint to prepareFrame; got {} cmd bytes",
            mid.len()
        );

        h.prepare_frame();
        let painted = h.take_frame_commands();
        assert!(
            !painted.is_empty(),
            "prepareFrame after applyEdit should emit paint commands"
        );
    }

    #[test]
    fn catches_a_read_only_viewer_filter_dirtying_the_file_or_a_refused_sort_losing_its_message() {
        // Catches: a filter in a read-only viewer writing an edit session (the file would save
        // changed), the rows not hiding, and a sort Excel refuses surfacing without its sentence.
        use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
        let fixtures =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/generated/xlsx");
        let plain = std::fs::read(fixtures.join("cells_1k.xlsx")).expect("cells_1k");
        let mut s = EditorSession::open(&plain).expect("open");
        s.dispatch_chrome("data.filter", &SelectionTarget::cell(0, 0, 0))
            .expect("filter on");
        let bytes = s.save(&plain).expect("save with autoFilter");

        let mut h = Handle::new(bytes.clone());
        h.open_document("f.xlsx").expect("open");
        h.set_read_only(true);
        h.shell_action(
            "view-filter",
            r#"{"colId":0,"blank":false,"values":["row-1","row-2"]}"#,
        )
        .expect("a read-only viewer filters");
        let hidden = |h: &Handle| {
            let x = h.xlsx.as_ref().unwrap();
            (0..5u32)
                .map(|r| {
                    x.sheet_ref(0)
                        .unwrap()
                        .row_info
                        .get(&r)
                        .and_then(|i| i.hidden)
                        == Some(true)
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            hidden(&h),
            [false, false, false, true, true],
            "the header and rows 1-2 stay, the rest hide"
        );
        assert!(
            h.xlsx.as_ref().unwrap().edit.is_none(),
            "no edit session was opened"
        );
        assert_eq!(
            h.save_document().expect("save"),
            bytes,
            "the file is not changed"
        );

        let merged = std::fs::read(fixtures.join("cells_1k_merges.xlsx")).unwrap();
        let mut e = Handle::new(merged.clone());
        e.open_document("m.xlsx").expect("open");
        let x = e.xlsx.as_mut().unwrap();
        x.ensure_edit(&merged).expect("edit session");
        let err = x
            .dispatch_chrome("data.sort-asc")
            .expect_err("a sort across a merged cell is refused");
        assert_eq!(
            err,
            "To sort, all the merged cells need to be the same size."
        );
    }

    #[test]
    fn catches_set_column_width_and_set_row_height_round_trip() {
        // Catches: setColumnWidth / setRowHeight commands not registered so applyEdit rejects them,
        // or sync_model_from_edit not propagating the new sizes so the grid metrics stay stale.
        use nitro_xml_xlsx::editor::EditorSession;
        use nitro_xml_xlsx::view::metrics::{create_grid_metrics, GridMetricsOptions};
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut session = EditorSession::open(&bytes).expect("open cells_1k");

        fn col_width(session: &EditorSession, col: u32) -> i32 {
            create_grid_metrics(&session.host().sheets[0], GridMetricsOptions::default())
                .col_width(col)
        }
        fn row_height(session: &EditorSession, row: u32) -> i32 {
            create_grid_metrics(&session.host().sheets[0], GridMetricsOptions::default())
                .row_height(row)
        }

        let w_before = col_width(&session, 1);
        session
            .apply_raw(
                "setColumnWidth",
                serde_json::json!({"sheet": 0, "cols": [1], "width": 22.4}),
            )
            .expect("setColumnWidth must succeed");
        let w_after = col_width(&session, 1);
        assert!(
            w_after > w_before,
            "column B should be wider after setColumnWidth: before={w_before} after={w_after}"
        );
        // Edit host must carry customWidth=true.
        let has_custom = session
            .host()
            .sheets
            .first()
            .map(|s| {
                s.columns
                    .iter()
                    .any(|c| c.min <= 1 && c.max >= 1 && c.custom_width == Some(true))
            })
            .unwrap_or(false);
        assert!(
            has_custom,
            "column B must have customWidth=true after setColumnWidth"
        );
        // Undo restores original width.
        let target = nitro_xml_xlsx::editor::SelectionTarget::cell(0, 0, 0);
        session.dispatch_chrome("edit.undo", &target).unwrap();
        assert_eq!(
            col_width(&session, 1),
            w_before,
            "undo must restore column B width"
        );

        // Set row 2 (index 1) to 40 points (~53 px at 96 dpi).
        let h_before = row_height(&session, 1);
        session
            .apply_raw(
                "setRowHeight",
                serde_json::json!({"sheet": 0, "rows": [1], "height": 40.0}),
            )
            .expect("setRowHeight must succeed");
        let h_after = row_height(&session, 1);
        assert!(
            h_after > h_before,
            "row 2 should be taller after setRowHeight: before={h_before} after={h_after}"
        );
    }

    #[test]
    fn catches_edit_paste_splitting_lines_dropping_the_selection_or_skipping_the_limit() {
        // Catches: a multi-line paste into a cell being edited keeping only its first line (Excel keeps the line breaks in the cell), not replacing the selected text, dropping tabs, writing control characters, or letting a cell grow past Excel's 32,767 characters.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).expect("cells_1k");
        let mut h = Handle::new(bytes.clone());
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"warm"}"#)
            .expect("ensure_edit");
        let x = h.xlsx.as_mut().expect("xlsx");
        x.apply_selection_ref("Z50").expect("Z50");
        let err = x.paste_into_edit("a").expect_err("not editing");
        assert!(err.starts_with("paste_not_editing: "), "{err}");
        for ch in "ab".chars() {
            x.editor_key(&ch.to_string(), false, false, false, false, false)
                .expect("type");
        }
        let removed = x.paste_into_edit("X\r\nY\tZ\u{7}\rW").expect("paste");
        assert_eq!(removed, 1);
        assert_eq!(x.edit.as_ref().unwrap().cell().text(), "abX\nY\tZ\nW");
        let err = x.paste_into_edit("\u{0}").expect_err("only controls");
        assert!(err.starts_with("paste_bad_argument: "), "{err}");
        let err = x
            .paste_into_edit(&"z".repeat(32_767))
            .expect_err("too long");
        assert!(err.starts_with("paste_bad_range: "), "{err}");
        assert_eq!(x.edit.as_ref().unwrap().cell().text(), "abX\nY\tZ\nW");
        x.editor_key("Enter", false, false, false, false, false)
            .expect("commit");
        assert_eq!(cell_text(x, &bytes, "Z50"), "abX\nY\tZ\nW");
    }

    /// IRPPCalc!O3 of this real workbook carries a list rule `"1,0"` with the default Stop alert.
    fn validated_handle() -> Handle {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/real/xlsx/poi-61652.xlsx");
        let bytes = std::fs::read(&path).expect("poi-61652");
        let mut h = Handle::new(bytes);
        h.open_document("poi-61652.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"warm"}"#)
            .expect("ensure_edit");
        h
    }

    fn type_text(x: &mut crate::xlsx::XlsxState, text: &str) {
        for ch in text.chars() {
            x.editor_key(&ch.to_string(), false, false, false, false, false)
                .expect("type");
        }
    }

    fn cell_text(x: &mut crate::xlsx::XlsxState, bytes: &[u8], at: &str) -> String {
        x.cell_text(bytes, 0, at).expect("cell text")
    }

    #[test]
    fn catches_enter_committing_a_value_the_stop_rule_refuses() {
        // Catches: Enter writing "5" into a cell whose list rule is Stop, and the alert never reaching the loader.
        let mut h = validated_handle();
        let bytes = h.bytes.clone();
        let x = h.xlsx.as_mut().unwrap();
        x.apply_selection_ref("O3").expect("O3");
        type_text(x, "5");
        let effect = x
            .editor_key("Enter", false, false, false, false, false)
            .expect("enter");
        assert!(matches!(effect, EditorKeyEffect::Handled), "{effect:?}");
        let pending = x.pending_validation_json().expect("alert raised");
        assert_eq!(pending["style"], "stop");
        assert_eq!(pending["cell"], "O3");
        assert_eq!(pending["text"], "5");
        assert!(
            x.edit.as_ref().unwrap().cell().is_editing(),
            "editor must stay open"
        );
        assert_eq!(
            x.selection_ref_now().as_deref(),
            Some("O3"),
            "must not move off the cell"
        );
        assert_ne!(cell_text(x, &bytes, "O3"), "5");

        // Cancel reverts and leaves nothing pending.
        x.validation_op("validation-resolve", "cancel")
            .unwrap()
            .unwrap();
        assert!(x.pending_validation_json().is_none());
        assert!(!x.edit.as_ref().unwrap().cell().is_editing());
        assert_ne!(cell_text(x, &bytes, "O3"), "5");
    }

    #[test]
    fn catches_a_valid_value_or_an_accepted_warning_being_held_back() {
        // Catches: valid entries raising the alert, and "allow" not letting the very same commit through.
        let mut h = validated_handle();
        let bytes = h.bytes.clone();
        let x = h.xlsx.as_mut().unwrap();
        x.apply_selection_ref("O3").expect("O3");
        type_text(x, "1");
        let effect = x
            .editor_key("Enter", false, false, false, false, false)
            .expect("enter");
        assert!(
            matches!(effect, EditorKeyEffect::Move { row: 1, col: 0 }),
            "{effect:?}"
        );
        assert!(x.pending_validation_json().is_none());
        assert_eq!(cell_text(x, &bytes, "O3"), "1");

        x.apply_selection_ref("O3").expect("O3");
        type_text(x, "7");
        x.editor_key("Enter", false, false, false, false, false)
            .expect("enter");
        assert!(x.pending_validation_json().is_some());
        x.validation_op("validation-resolve", "allow")
            .unwrap()
            .unwrap();
        let effect = x
            .editor_key("Enter", false, false, false, false, false)
            .expect("replayed enter");
        assert!(
            matches!(effect, EditorKeyEffect::Move { row: 1, col: 0 }),
            "{effect:?}"
        );
        assert_eq!(cell_text(x, &bytes, "O3"), "7");
        // The allowance is one commit only.
        x.apply_selection_ref("O3").expect("O3");
        type_text(x, "8");
        x.editor_key("Enter", false, false, false, false, false)
            .expect("enter");
        assert!(x.pending_validation_json().is_some());
    }

    #[test]
    fn catches_apply_edit_bypassing_a_stop_rule() {
        // Catches: a host's applyEdit setCellInput writing a value typing would be refused.
        let mut h = validated_handle();
        let x = h.xlsx.as_mut().unwrap();
        let err = x
            .apply_raw_edit(r#"{"command":"setCellInput","sheet":0,"row":2,"col":14,"text":"9"}"#)
            .expect_err("Stop must refuse");
        assert!(
            err.starts_with(crate::xlsx_edit::VALIDATION_BLOCKED),
            "{err}"
        );
        x.apply_raw_edit(r#"{"command":"setCellInput","sheet":0,"row":2,"col":14,"text":"0"}"#)
            .expect("a listed value is accepted");
        x.apply_raw_edit(r#"{"command":"setCellInput","sheet":0,"row":2,"col":13,"text":"free"}"#)
            .expect("a cell without a rule is unaffected");
    }

    #[test]
    fn catches_validation_queries_failing_on_plain_cells_or_reporting_a_refusal_as_valid() {
        // Catches: the rule/check queries erroring on a plain cell, or reporting a refusal as valid (items come back in file order).
        let mut h = validated_handle();
        let x = h.xlsx.as_mut().unwrap();
        x.apply_selection_ref("O3").expect("O3");
        let rule: serde_json::Value =
            serde_json::from_str(&x.validation_op("validation-rule", "").unwrap().unwrap())
                .unwrap();
        assert_eq!(rule["v"]["row"], 2);
        assert_eq!(rule["v"]["info"]["items"], serde_json::json!(["1", "0"]));
        let bad: serde_json::Value = serde_json::from_str(
            &x.validation_op(
                "validation-check",
                r#"{"sheet":0,"row":2,"col":14,"text":"nope"}"#,
            )
            .unwrap()
            .unwrap(),
        )
        .unwrap();
        assert_eq!(bad["v"]["valid"], false);
        let plain: serde_json::Value = serde_json::from_str(
            &x.validation_op("validation-rule", r#"{"sheet":0,"row":0,"col":0}"#)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert!(plain["v"]["info"].is_null());
    }

    #[test]
    fn catches_the_colour_menu_missing_its_theme_or_the_bare_button_forgetting_the_last_pick() {
        // Catches: the workbook's ten theme colours never reaching the ribbon state (the menu would have no theme grid),
        // the face button re-applying its built-in default instead of the colour last picked, and a bad pick that is
        // applied or defaulted instead of refused.
        use nitro_xml_xlsx::edit::XlsxHost;
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let mut h = Handle::new(std::fs::read(&path).expect("cells_1k"));
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        assert_eq!(h.editor.picker_theme.split(',').count(), 10);
        assert!(h
            .editor
            .ribbon_state_html()
            .contains(&format!("data-ptheme=\"{}\"", h.editor.picker_theme)));
        h.shell_action("cmd", "home.fill-color=theme:4:0.39997558519241921")
            .expect("pick");
        h.xlsx.as_mut().unwrap().apply_selection_ref("C3").unwrap();
        h.shell_action("cmd", "home.fill-color").expect("face");
        let host: &XlsxHost = h.xlsx.as_ref().unwrap().edit.as_ref().unwrap().host();
        let id = host.sheets[0]
            .cells
            .iter()
            .find(|c| (c.row, c.col) == (2, 2))
            .and_then(|c| c.style_id);
        let fill = &nitro_xml_xlsx::styles::style_at(&host.workbook.styles, id).fill;
        let nitro_xml_xlsx::model::Fill::Pattern { fg_color, .. } = fill else {
            panic!("C3 should have a pattern fill, got {fill:?}");
        };
        let fg = fg_color.as_ref().expect("fg");
        assert_eq!((fg.theme, fg.tint), (Some(4.0), Some(0.3999755851924192)));
        let x = h.xlsx.as_mut().unwrap();
        assert!(x.dispatch_chrome("home.font-color=nope").is_err());
        assert!(x.dispatch_chrome("home.fill-color=theme:99").is_err());
    }

    fn cells_handle() -> Handle {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let mut h = Handle::new(std::fs::read(&path).expect("cells_1k"));
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"warm"}"#)
            .expect("ensure_edit");
        h
    }

    /// The last row and column the active sheet's print plan reaches (zero-based).
    fn printed_extent(x: &mut crate::xlsx::XlsxState, bytes: &[u8]) -> (u64, u64) {
        let plan = x.print_plan(bytes).map_err(|e| e.message).expect("plan");
        let pages = plan["pages"].as_array().expect("pages");
        let max = |axis: &str| {
            pages
                .iter()
                .map(|p| p[axis][1].as_u64().expect("page extent"))
                .max()
                .expect("a page")
        };
        (max("rows"), max("cols"))
    }

    #[test]
    fn catches_print_ignoring_cells_a_fill_wrote() {
        // Catches: print planning the sheet as it was opened (the file re-parsed), not as edited, once a fill
        // had synced the viewer: Ctrl+D, Ctrl+R and Home > Fill > Series printed the old extent, and an
        // empty file reported "has nothing to print". The cells of cells_1k end at row 50, column T.
        for (label, fill) in [("down", "home.fill-down"), ("right", "home.fill-right")] {
            let mut h = cells_handle();
            let bytes = h.bytes.clone();
            let x = h.xlsx.as_mut().unwrap();
            x.apply_raw_edit(
                r#"{"command":"setCellInput","sheet":0,"row":69,"col":25,"text":"1"}"#,
            )
            .expect("seed");
            x.apply_selection_ref(if label == "down" {
                "Z70:Z72"
            } else {
                "Z70:AB70"
            })
            .expect("select");
            x.dispatch_chrome(fill).expect(fill);
            let (rows, cols) = printed_extent(x, &bytes);
            let (want_rows, want_cols) = if label == "down" { (71, 25) } else { (69, 27) };
            assert_eq!((rows, cols), (want_rows, want_cols), "fill {label}");
        }
        let mut h = cells_handle();
        let bytes = h.bytes.clone();
        let x = h.xlsx.as_mut().unwrap();
        x.apply_raw_edit(r#"{"command":"setCellInput","sheet":0,"row":69,"col":25,"text":"1"}"#)
            .expect("seed");
        x.apply_selection_ref("Z70:Z75").expect("select");
        x.fill_series(r#"{"axis":"columns","type":"linear","step":1,"stop":null}"#)
            .expect("series");
        assert_eq!(printed_extent(x, &bytes), (74, 25), "series fill");
    }

    #[test]
    fn catches_fill_up_and_left_doing_nothing_and_a_fill_with_nothing_to_copy_passing_silently() {
        // Catches: Fill Up / Left copying the wrong end of the selection or taking more than one undo step, and a
        // Fill on a cell with no neighbouring line to copy (A1 Down / Right) changing nothing without an error.
        let mut h = cells_handle();
        let bytes = h.bytes.clone();
        let x = h.xlsx.as_mut().unwrap();
        let put = |x: &mut crate::xlsx::XlsxState, row: u32, col: u32, text: &str| {
            x.apply_raw_edit(&format!(
                r#"{{"command":"setCellInput","sheet":0,"row":{row},"col":{col},"text":"{text}"}}"#
            ))
            .expect("put");
        };
        put(x, 51, 25, "bottom");
        x.apply_selection_ref("Z50:Z52").expect("select");
        x.dispatch_chrome("home.fill-up").expect("fill up");
        assert_eq!(cell_text(x, &bytes, "Z50"), "bottom");
        assert_eq!(cell_text(x, &bytes, "Z51"), "bottom");
        x.dispatch_chrome("edit.undo").expect("one undo");
        assert_eq!(cell_text(x, &bytes, "Z50"), "");
        assert_eq!(cell_text(x, &bytes, "Z51"), "");
        assert_eq!(cell_text(x, &bytes, "Z52"), "bottom");

        put(x, 59, 29, "right end");
        x.apply_selection_ref("AB60:AD60").expect("select");
        x.dispatch_chrome("home.fill-left").expect("fill left");
        assert_eq!(cell_text(x, &bytes, "AB60"), "right end");
        assert_eq!(cell_text(x, &bytes, "AC60"), "right end");
        x.dispatch_chrome("edit.undo").expect("one undo");
        assert_eq!(cell_text(x, &bytes, "AB60"), "");

        x.apply_selection_ref("A1").expect("select");
        for id in ["home.fill-down", "home.fill-right"] {
            let err = x.dispatch_chrome(id).expect_err(id);
            assert!(err.contains("fill_nothing"), "{id}: {err}");
        }
    }

    #[test]
    fn catches_a_refused_font_size_changing_cells_or_the_boxes_showing_the_old_cell() {
        // Catches: a typed size of 0, 410 or "abc" being applied, and Home's Font Size box not following the
        // selection (it must read the active cell's size, and apply a good one as a single undo step).
        let mut h = cells_handle();
        let x = h.xlsx.as_mut().unwrap();
        x.apply_selection_ref("Z70").expect("select");
        let (before_name, before) = x.cell_font_text().expect("session");
        for bad in ["0", "410", "abc", "1e2", ""] {
            let err = x
                .dispatch_chrome(&format!("home.font-size={bad}"))
                .expect_err(bad);
            assert!(err.contains("font_size_invalid"), "{bad}: {err}");
        }
        assert_eq!(x.cell_font_text().unwrap().1, before);
        x.dispatch_chrome("home.font-size=18").expect("18");
        x.dispatch_chrome("home.font-name=Verdana").expect("name");
        assert_eq!(
            x.cell_font_text().unwrap(),
            ("Verdana".to_owned(), "18".to_owned())
        );
        x.apply_selection_ref("Z71").expect("other cell");
        assert_eq!(x.cell_font_text().unwrap().1, before);
        x.apply_selection_ref("Z70").expect("back");
        x.dispatch_chrome("edit.undo").expect("undo name");
        assert_eq!(x.cell_font_text().unwrap().0, before_name);
        x.dispatch_chrome("edit.undo").expect("undo size");
        assert_eq!(x.cell_font_text().unwrap().1, before);
    }
}
