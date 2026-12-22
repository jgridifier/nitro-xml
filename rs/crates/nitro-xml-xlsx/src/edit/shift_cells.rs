// SPDX-License-Identifier: MIT
//! Insert and delete a block of cells, shifting the cells below or to the right of it (#728).
//!
//! Excel's Insert / Delete dialog (Ctrl+Shift+= and Ctrl+-) on a cell range: "shift cells down/right"
//! and "shift cells up/left". Only the columns (or rows) the range covers move; the rest of the sheet,
//! the row heights and the column widths stay put. Whole rows and columns go through
//! [`super::shift`] instead.
//!
//! Moved with the cells: values, formulas, styles and merges that lie wholly inside the band. Formulas anywhere
//! (every sheet, defined names, hyperlink locations) follow a reference that lies wholly inside the band.
//!
//! Conditional formats and data validations follow the cells like Excel's: the part of each area inside the band
//! moves (an area partly inside is split in two or three), the part deleted is gone and a rule left with no area is
//! removed. The model is updated here; the carried `sqref`s and formulas are rewritten at save from the band shift
//! recorded on the host (see [`super::shift::BandedShift`]), so both use the same function ([`super::shift::shift_range_banded`]).
//!
//! Refused, with a message naming the object (see [`refuse_objects`]): a shift whose moved cells or the cells it
//! pushes reach a table, the autofilter, a hyperlink, a comment, a drawing, or a defined name / print area that
//! straddles the band. Those are copied from the source part on save, so moving cells under them would leave the
//! file out of step with its cells.

use std::collections::HashSet;

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};

use crate::address::{parse_range, MAX_COL, MAX_ROW};
use crate::model::{
    ActiveWorksheet, CellRange, ConditionalFormat, ConditionalRule, DataValidation, DumpCell,
};

use super::host::{AxisShiftRecord, CfShiftEntry, XlsxHost};
use super::shift::{
    arg_u32, blank_styled, cell_blocks_insert, formula_straddles, host_mut, point_in_range,
    pushed_off, ranges_intersect, rewrite_formulas_in, sheet_err, shift_formula_in, shift_index,
    shift_range, shift_range_banded, Axis, AxisShift, BandedShift, ShiftSpec,
};

/// Which way the neighbouring cells move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellShift {
    Down,
    Up,
    Right,
    Left,
}

impl CellShift {
    fn parse(text: &str, insert: bool) -> Option<Self> {
        match (text, insert) {
            ("down", true) | ("right", true) | ("up", false) | ("left", false) => {
                Some(match text {
                    "down" => Self::Down,
                    "right" => Self::Right,
                    "up" => Self::Up,
                    _ => Self::Left,
                })
            }
            _ => None,
        }
    }

    fn axis(self) -> Axis {
        match self {
            Self::Down | Self::Up => Axis::Row,
            Self::Right | Self::Left => Axis::Col,
        }
    }
}

fn refuse(message: &str) -> EditError {
    EditError::Other {
        message: message.into(),
    }
}

/// `(first, last)` of `range` along the shift axis, and the band `(first, last)` across it.
fn spans(range: &CellRange, axis: Axis) -> ((u32, u32), (u32, u32)) {
    let rows = (
        range.start.row.min(range.end.row),
        range.start.row.max(range.end.row),
    );
    let cols = (
        range.start.col.min(range.end.col),
        range.start.col.max(range.end.col),
    );
    match axis {
        Axis::Row => (rows, cols),
        Axis::Col => (cols, rows),
    }
}

fn along(row: u32, col: u32, axis: Axis) -> u32 {
    match axis {
        Axis::Row => row,
        Axis::Col => col,
    }
}

fn across(row: u32, col: u32, axis: Axis) -> u32 {
    match axis {
        Axis::Row => col,
        Axis::Col => row,
    }
}

/// The cells a shift can touch: the band from the range's first line to the edge of the sheet.
fn affected_area(range: &CellRange, axis: Axis) -> CellRange {
    let (line, band) = spans(range, axis);
    let (r0, r1, c0, c1) = match axis {
        Axis::Row => (line.0, MAX_ROW, band.0, band.1),
        Axis::Col => (band.0, band.1, line.0, MAX_COL),
    };
    CellRange {
        start: crate::model::CellAddress { row: r0, col: c0 },
        end: crate::model::CellAddress { row: r1, col: c1 },
    }
}

fn in_band(range: &CellRange, axis: Axis, band: (u32, u32)) -> bool {
    let (_, across) = spans(range, axis);
    across.0 >= band.0 && across.1 <= band.1
}

fn validate(
    host: &XlsxHost,
    sheet_index: u32,
    sheet: &ActiveWorksheet,
    range: &CellRange,
    shift: &AxisShift,
    band: (u32, u32),
) -> Result<(), EditError> {
    let axis = shift.axis;
    let area = affected_area(range, axis);
    refuse_objects(host, sheet_index, &area, shift, band)?;
    let count = shift.count.unsigned_abs();
    let (line, _) = spans(range, axis);
    let max = if axis == Axis::Row { MAX_ROW } else { MAX_COL };
    for cell in &sheet.cells {
        if !point_in_range(cell.row, cell.col, &area) {
            continue;
        }
        if cell.array_range().is_some() || cell.spill_anchor().is_some() {
            return Err(refuse("You can't change part of an array."));
        }
        if shift.count > 0
            && along(cell.row, cell.col, axis) + count > max
            && cell_blocks_insert(cell)
        {
            return Err(pushed_off());
        }
    }
    for merge in &sheet.merges {
        if !ranges_intersect(merge, &area) {
            continue;
        }
        let (m_line, _) = spans(merge, axis);
        let crosses_start = m_line.0 < line.0;
        let splits_deleted = shift.count < 0 && m_line.1 > line.1 && m_line.0 <= line.1;
        let partly_deleted = shift.count < 0 && m_line.0 <= line.1 && m_line.1 > line.1;
        if !in_band(merge, axis, band) || crosses_start || splits_deleted || partly_deleted {
            return Err(refuse(
                "You can't do that to a merged cell. Unmerge the cells first.",
            ));
        }
    }
    Ok(())
}

/// Everything the writer copies from the source part (or a defined name that cannot follow) is not moved by a cell
/// shift, so a shift that reaches it is refused rather than leaving the file out of step with its cells.
fn refuse_objects(
    host: &XlsxHost,
    sheet_index: u32,
    area: &CellRange,
    shift: &AxisShift,
    band: (u32, u32),
) -> Result<(), EditError> {
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let verb = if shift.count > 0 { "insert" } else { "delete" };
    let no = |what: String| {
        refuse(&format!(
            "You can't {verb} cells here: the cells that would move are part of {what}. Move or remove it first."
        ))
    };
    let carried = host
        .carried
        .as_ref()
        .ok_or_else(|| refuse("The tables and autofilter of the source file were not read."))?;
    for c in carried.get(&sheet.sheet_id).into_iter().flatten() {
        // Tables are modelled now (and change in a session), so the live list answers for them;
        // what was scanned from the source file still answers for the sheet's autofilter.
        if !c.what.starts_with("table ") && ranges_intersect(&c.range, area) {
            return Err(no(format!("a {}", c.describe())));
        }
    }
    // A table goes with its cells when all of it is in the columns (or rows) that move.
    for table in crate::table::live_tables(sheet).filter(|t| ranges_intersect(&t.range, area)) {
        let named = format!(
            "a table \"{}\" ({})",
            table.display_name,
            crate::address::format_range(&table.range)
        );
        if !in_band(&table.range, shift.axis, band) {
            return Err(no(named));
        }
        // The rows its filter hides belong to the sheet and stay where they are.
        if shift.axis == Axis::Row && !table.filter_columns.is_empty() {
            return Err(EditError::refused(
                "table_filtered",
                format!(
                    "You can't {verb} cells while {} is filtered. Clear its filter first.",
                    table.display_name
                ),
            ));
        }
    }
    if let Some(data) = sheet
        .data_tables
        .iter()
        .find(|d| ranges_intersect(&d.range, area))
    {
        return Err(no(format!(
            "a data table ({})",
            crate::address::format_range(&data.range)
        )));
    }
    if let Some(link) = sheet
        .hyperlinks
        .iter()
        .find(|h| ranges_intersect(&h.range, area) && !in_band(&h.range, shift.axis, band))
    {
        return Err(no(format!(
            "a hyperlink ({})",
            crate::address::format_range(&link.range)
        )));
    }
    let band = (band.0 as i32, band.1 as i32);
    let names: Vec<String> = host.sheets.iter().map(|s| s.name.clone()).collect();
    for defined in &host.workbook.defined_names {
        let home = defined
            .local_sheet
            .and_then(|i| names.get(i as usize))
            .map_or("", String::as_str);
        if formula_straddles(&defined.formula, home, &sheet.name, shift.axis, band, area) {
            let kind = if defined.name.ends_with("Print_Area") {
                "the print area"
            } else {
                "the name"
            };
            return Err(no(format!("{kind} {} ({})", defined.name, defined.formula)));
        }
    }
    Ok(())
}

/// The most areas one rule may be split into before the shift is refused instead.
pub(super) const MAX_SPLIT_AREAS: usize = 64;

fn refuse_code(code: &'static str, message: &str) -> EditError {
    EditError::refused(code, message)
}

/// A sheet's conditional formats and data validations after the shift.
pub(super) struct Moved {
    pub(super) sheet: usize,
    pub(super) conditional_formats: Vec<ConditionalFormat>,
    pub(super) data_validations: Vec<DataValidation>,
}

/// Puts the conditional formats and data validations [`moved_cf_dv`] planned in place, logging each changed
/// conditional-format model so undo can pick it.
pub(super) fn apply_moved(host: &mut XlsxHost, moved: Vec<Moved>) {
    for m in moved {
        let id = host.sheets[m.sheet].sheet_id;
        if m.conditional_formats != host.sheets[m.sheet].conditional_formats {
            let entry = CfShiftEntry {
                sheet_id: id,
                before: host.sheets[m.sheet].conditional_formats.clone(),
                after: m.conditional_formats.clone(),
            };
            host.cf_shift_log.push(entry);
            host.cf_shift_applied.push(host.cf_shift_log.len() - 1);
        }
        let target = &mut host.sheets[m.sheet];
        target.conditional_formats = m.conditional_formats;
        target.data_validations = m.data_validations;
        host.dirty_sheets.insert(m.sheet as u32);
    }
}

fn move_areas(ranges: &[CellRange], banded: &BandedShift) -> Result<Vec<CellRange>, EditError> {
    let moved: Vec<CellRange> = ranges
        .iter()
        .flat_map(|r| shift_range_banded(r, banded))
        .collect();
    if moved.len() > MAX_SPLIT_AREAS {
        return Err(refuse_code(
            "shift_cells_split_too_far",
            "You can't do that here: it would split a conditional format or data validation into too many areas.",
        ));
    }
    Ok(moved)
}

/// A rule's formulas after the shift; a `cfvo` formula threshold (kept as an attribute in the carried part, which a
/// cell shift does not rewrite) that would change refuses.
pub(super) fn move_rule(
    rule: &ConditionalRule,
    holder: &str,
    rewrite: &dyn Fn(&str, &str) -> String,
) -> Result<ConditionalRule, EditError> {
    let f = |text: &String| rewrite(text, holder);
    let thresholds = |list: &[crate::model::CfvoThreshold]| -> Result<(), EditError> {
        for t in list {
            if let (true, Some(value)) = (t.kind == "formula", t.value.as_ref()) {
                if f(value) != *value {
                    return Err(refuse_code(
                        "shift_cells_cf_threshold_formula",
                        "You can't do that here: a conditional format uses a formula for a colour scale, data bar or icon set value that refers to the cells that would move.",
                    ));
                }
            }
        }
        Ok(())
    };
    let mut next = rule.clone();
    match &mut next {
        ConditionalRule::CellIs { formulas, .. } => {
            *formulas = formulas.iter().map(f).collect();
        }
        ConditionalRule::Expression { formula, .. } => *formula = f(formula),
        ConditionalRule::ColorScale { thresholds: t, .. }
        | ConditionalRule::IconSet { thresholds: t, .. } => thresholds(t)?,
        ConditionalRule::DataBar { min, max, .. } => {
            thresholds(std::slice::from_ref(min))?;
            thresholds(std::slice::from_ref(max))?;
        }
        _ => {}
    }
    Ok(next)
}

/// What every sheet's conditional formats and data validations become, or the reason to refuse. Nothing is changed.
pub(super) fn moved_cf_dv(
    host: &XlsxHost,
    sheet_index: u32,
    banded: &BandedShift,
    rewrite: &dyn Fn(&str, &str) -> String,
) -> Result<Vec<Moved>, EditError> {
    let mut out = Vec::new();
    for (index, sheet) in host.sheets.iter().enumerate() {
        let own = index == sheet_index as usize;
        let mut cfs = Vec::new();
        for block in &sheet.conditional_formats {
            let ranges = if own {
                move_areas(&block.ranges, banded)?
            } else {
                block.ranges.clone()
            };
            if ranges != block.ranges
                && block.rules.iter().any(|r| {
                    matches!(
                        r,
                        ConditionalRule::DataBar {
                            extension_id: Some(_),
                            ..
                        }
                    )
                })
            {
                return Err(refuse_code(
                    "shift_cells_ext_conditional_format",
                    "You can't do that here: a data bar defined in the file's extension data would not follow the cells.",
                ));
            }
            if ranges.is_empty() {
                continue;
            }
            let rules = block
                .rules
                .iter()
                .map(|r| move_rule(r, &sheet.name, rewrite))
                .collect::<Result<Vec<_>, _>>()?;
            cfs.push(ConditionalFormat {
                uid: block.uid,
                ranges,
                rules,
            });
        }
        let mut dvs = Vec::new();
        for rule in &sheet.data_validations {
            let ranges = if own {
                move_areas(&rule.ranges, banded)?
            } else {
                rule.ranges.clone()
            };
            if rule.from_ext && ranges != rule.ranges {
                return Err(refuse_code(
                    "shift_cells_ext_validation",
                    "You can't do that here: a data validation defined in the file's extension data would not follow the cells.",
                ));
            }
            if ranges.is_empty() {
                continue;
            }
            let mut next = rule.clone();
            next.ranges = ranges;
            for f in [&mut next.formula1, &mut next.formula2]
                .into_iter()
                .flatten()
            {
                *f = rewrite(f, &sheet.name);
            }
            dvs.push(next);
        }
        let changed_cf = cfs != sheet.conditional_formats;
        let changed_dv = dvs != sheet.data_validations;
        if !(changed_cf || changed_dv) {
            continue;
        }
        if changed_cf && host.cf_authored(sheet.sheet_id) {
            return Err(refuse_code(
                "shift_cells_cf_authored",
                "You can't do that here: this sheet's conditional formats were edited in this session and would not follow the cells. Save and reopen the file first.",
            ));
        }
        if !host.sheet_renames.is_empty() {
            return Err(refuse_code(
                "shift_cells_cfdv_after_rename",
                "You can't do that here: a sheet was renamed in this session, so the references in conditional formats and data validations cannot be followed. Save and reopen the file first.",
            ));
        }
        out.push(Moved {
            sheet: index,
            conditional_formats: cfs,
            data_validations: dvs,
        });
    }
    Ok(out)
}

/// Moves the band's cells; `None` from the index map means the cell was deleted.
fn move_cells(sheet: &mut ActiveWorksheet, shift: &AxisShift, band: (u32, u32)) {
    let axis = shift.axis;
    let old = std::mem::take(&mut sheet.cells);
    let mut cells: Vec<DumpCell> = Vec::with_capacity(old.len());
    for mut cell in old {
        let (a, x) = (
            along(cell.row, cell.col, axis),
            across(cell.row, cell.col, axis),
        );
        if x < band.0 || x > band.1 {
            cells.push(cell);
            continue;
        }
        let Some(moved) = shift_index(a, shift) else {
            continue;
        };
        match axis {
            Axis::Row => cell.row = moved,
            Axis::Col => cell.col = moved,
        }
        cells.push(cell);
    }
    cells.sort_by_key(|c| (c.row, c.col));
    sheet.replace_cells(cells);
}

/// The cells opened by an insert take the format of the cell above (or to the left).
fn inherit_formats(
    sheet: &mut ActiveWorksheet,
    axis: Axis,
    first: u32,
    count: u32,
    band: (u32, u32),
) {
    if first == 0 {
        return;
    }
    let mut occupied: HashSet<(u32, u32)> = sheet.cells.iter().map(|c| (c.row, c.col)).collect();
    let source: Vec<(u32, u32)> = sheet
        .cells
        .iter()
        .filter(|c| along(c.row, c.col, axis) == first - 1)
        .filter(|c| (band.0..=band.1).contains(&across(c.row, c.col, axis)))
        .filter_map(|c| {
            c.style_id
                .filter(|id| *id != 0)
                .map(|id| (across(c.row, c.col, axis), id))
        })
        .collect();
    for (x, style_id) in source {
        for a in first..first + count {
            let (row, col) = match axis {
                Axis::Row => (a, x),
                Axis::Col => (x, a),
            };
            if occupied.insert((row, col)) {
                sheet.push_cell(blank_styled(row, col, style_id));
            }
        }
    }
}

fn move_markup(sheet: &mut ActiveWorksheet, shift: &AxisShift, band: (u32, u32)) {
    let axis = shift.axis;
    let mut keep = |range: &CellRange| -> Option<CellRange> {
        if in_band(range, axis, band) {
            shift_range(range, shift)
        } else {
            Some(range.clone())
        }
    };
    sheet.merges = sheet
        .merges
        .iter()
        .filter_map(&mut keep)
        .filter(|m| !super::shift::single_cell(m))
        .collect();
    // Links and notes go with their cells, and with the cells that are deleted.
    sheet.hyperlinks.retain_mut(|link| match keep(&link.range) {
        Some(range) => {
            link.range = range;
            true
        }
        None => false,
    });
    sheet.notes.retain_mut(|note| {
        let at = note.address();
        match keep(&CellRange { start: at, end: at }) {
            Some(range) => {
                (note.row, note.col) = (range.start.row, range.start.col);
                true
            }
            None => false,
        }
    });
}

/// Insert (`insert`) or delete the cells of `range`, moving their neighbours `how`.
pub fn shift_cell_block(
    host: &mut XlsxHost,
    sheet_index: u32,
    range: &CellRange,
    how: CellShift,
    insert: bool,
) -> Result<(), EditError> {
    let axis = how.axis();
    let (line, band) = spans(range, axis);
    let n = (line.1 - line.0 + 1) as i32;
    let shift = AxisShift {
        axis,
        at: line.0,
        count: if insert { n } else { -n },
    };
    crate::pivot::refuse_pivot_shift(
        host.sheet(sheet_index).map_err(sheet_err)?,
        &shift,
        Some(band),
    )?;
    let sheet_name = host.sheet(sheet_index).map_err(sheet_err)?.name.clone();
    validate(
        host,
        sheet_index,
        host.sheet(sheet_index).map_err(sheet_err)?,
        range,
        &shift,
        band,
    )?;
    let spec = ShiftSpec {
        sheet: sheet_name,
        axis,
        at: shift.at as i32,
        count: shift.count,
    };
    let banded = BandedShift {
        shift,
        band: Some(band),
        rect: None,
    };
    let band_i = (band.0 as i32, band.1 as i32);
    // Everything that can refuse has run before the first change.
    let moved = moved_cf_dv(host, sheet_index, &banded, &|formula, holder| {
        shift_formula_in(formula, holder, &spec, Some(band_i))
    })?;
    let charts = super::chart_refs::plan_shift(host, sheet_index, &banded)?;
    let tables = super::table_live::plan_shift(
        host.sheet(sheet_index).map_err(sheet_err)?,
        &shift,
        Some(band),
    )?;
    rewrite_formulas_in(host, &spec, Some(band_i));
    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
    move_cells(sheet, &shift, band);
    let linked = (!sheet.hyperlinks.is_empty()).then_some(sheet.sheet_id);
    move_markup(sheet, &shift, band);
    if insert {
        inherit_formats(sheet, axis, line.0, n as u32, band);
    }
    host.link_authored.extend(linked);
    super::sparkline_ops::move_hosts(host, sheet_index as usize, &|at| {
        super::shift::shift_range_banded(at, &banded)
            .into_iter()
            .next()
    });
    tables.apply(host, sheet_index)?;
    super::pivots::follow_shift(host, sheet_index, &shift, Some(band))?;
    charts.apply(host);
    apply_moved(host, moved);
    host.axis_shifts.push(AxisShiftRecord {
        sheet: sheet_index,
        row: axis == Axis::Row,
        at: shift.at,
        count: shift.count,
        band: Some(band),
        rect: None,
    });
    host.dirty_sheets.insert(sheet_index);
    Ok(())
}

/// Cells inside a table can't be pushed on their own: as in Excel, its whole row (or column) is inserted or deleted, over
/// the table's width and nothing beside it.
fn whole_table_line(sheet: &ActiveWorksheet, range: CellRange, axis: Axis) -> CellRange {
    let within = |t: &&crate::table::Table| {
        let (outer, inner) = (&t.range, &range);
        outer.start.row <= inner.start.row
            && outer.end.row >= inner.end.row
            && outer.start.col <= inner.start.col
            && outer.end.col >= inner.end.col
    };
    let Some(table) = crate::table::live_tables(sheet).find(within) else {
        return range;
    };
    let mut out = range.clone();
    match axis {
        Axis::Row => (out.start.col, out.end.col) = (table.range.start.col, table.range.end.col),
        Axis::Col => (out.start.row, out.end.row) = (table.range.start.row, table.range.end.row),
    }
    out
}

fn register(registry: &mut CommandRegistry, id: &'static str, insert: bool) {
    registry.register(Command::stub(id, id).with_runner(move |host, args| {
        let h = host_mut(host)?;
        let sheet = arg_u32(args, "sheet")?;
        let text = args
            .get("range")
            .and_then(|v| v.as_str())
            .ok_or_else(|| refuse("missing `range`"))?;
        let range = parse_range(text).ok_or_else(|| refuse(&format!("bad range {text}")))?;
        let how = args
            .get("shift")
            .and_then(|v| v.as_str())
            .and_then(|s| CellShift::parse(s, insert))
            .ok_or_else(|| refuse("missing or invalid `shift`"))?;
        let range = whole_table_line(h.sheet(sheet).map_err(sheet_err)?, range, how.axis());
        shift_cell_block(h, sheet, &range, how, insert)?;
        Ok(ChangeSet::new(ChangeKind::Structure, id)
            .with_sheet(sheet)
            .structural())
    }));
}

/// Register `insertCells` (shift `down` / `right`) and `deleteCells` (shift `up` / `left`).
pub fn register_shift_cells_commands(registry: &mut CommandRegistry) {
    register(registry, "insertCells", true);
    register(registry, "deleteCells", false);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::cells::write_input;

    fn host_with(cells: &[(&str, &str)]) -> XlsxHost {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let mut host = XlsxHost::open(&std::fs::read(path).expect("fixture")).expect("open");
        let n = host.sheet(0).expect("sheet").cells.len();
        assert!(n > 0);
        // Start from a clean block so the assertions read the cells written here.
        host.sheet_mut(0).expect("sheet").replace_cells(Vec::new());
        host.carried = Some(Default::default());
        let blank = host.sheet_mut(0).expect("sheet");
        blank.conditional_formats.clear();
        blank.data_validations.clear();
        blank.hyperlinks.clear();
        blank.notes.clear();
        blank.drawings.clear();
        blank.merges.clear();
        for (at, text) in cells {
            let a = parse_range(at).expect("addr").start;
            write_input(&mut host, 0, a.row, a.col, text).expect("write");
        }
        host
    }

    fn text(host: &XlsxHost, at: &str) -> Option<String> {
        let a = parse_range(at).expect("addr").start;
        host.sheet(0)
            .expect("sheet")
            .cells
            .iter()
            .find(|c| c.row == a.row && c.col == a.col)
            .map(|c| match (&c.formula, &c.value) {
                (Some(f), _) => format!("={f}"),
                (None, v) => format!("{v:?}"),
            })
    }

    #[test]
    fn catches_shift_down_moving_the_whole_column_or_the_neighbour_columns() {
        // Catches: Insert Cells (shift down) shifting entire rows, or leaving a formula pointing at the cell that moved.
        let mut host = host_with(&[
            ("A1", "1"),
            ("A2", "2"),
            ("A3", "3"),
            ("B2", "keep"),
            ("C1", "=A3"),
            ("C2", "=SUM(A1:A3)"),
        ]);
        let before_b2 = text(&host, "B2");
        let range = parse_range("A2:A3").expect("range");
        shift_cell_block(&mut host, 0, &range, CellShift::Down, true).expect("insert");
        assert_eq!(text(&host, "A2"), None, "the opened cell is empty");
        assert_eq!(text(&host, "A3"), None);
        assert!(text(&host, "A4").is_some() && text(&host, "A5").is_some());
        assert_eq!(text(&host, "B2"), before_b2, "column B did not move");
        assert_eq!(text(&host, "C1").as_deref(), Some("=A5"));
        assert_eq!(text(&host, "C2").as_deref(), Some("=SUM(A1:A5)"));
    }

    #[test]
    fn catches_shift_left_keeping_cells_the_delete_removed_or_refs_into_them() {
        // Catches: Delete Cells (shift left) keeping the deleted cells, or a reference into them not becoming #REF!.
        let mut host = host_with(&[
            ("A1", "a"),
            ("B1", "b"),
            ("C1", "c"),
            ("A2", "=B1"),
            ("A3", "=C1"),
        ]);
        let c1 = text(&host, "C1");
        let range = parse_range("B1").expect("range");
        shift_cell_block(&mut host, 0, &range, CellShift::Left, false).expect("delete");
        assert_eq!(text(&host, "B1"), c1, "C1 moved into B1");
        assert_eq!(text(&host, "C1"), None);
        assert_eq!(text(&host, "A2").as_deref(), Some("=#REF!"));
        assert_eq!(text(&host, "A3").as_deref(), Some("=B1"));
    }

    #[test]
    fn catches_insert_discarding_a_cell_pushed_off_the_sheet() {
        // Catches: Insert Cells silently discarding a non-empty cell pushed past the last row.
        let mut host = host_with(&[("A1048576", "last")]);
        let range = parse_range("A1").expect("range");
        let err = shift_cell_block(&mut host, 0, &range, CellShift::Down, true);
        assert!(err.is_err());
        assert!(
            text(&host, "A1048576").is_some(),
            "the refused edit changed nothing"
        );
    }

    fn refused(host: &mut XlsxHost, sheet: u32, at: &str, how: CellShift, insert: bool) -> String {
        let range = parse_range(at).expect("range");
        match shift_cell_block(host, sheet, &range, how, insert) {
            Err(EditError::Other { message }) => message,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    fn fixture(rel: &str) -> Vec<u8> {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures")
            .join(rel);
        std::fs::read(path).expect("fixture")
    }

    #[test]
    fn catches_shift_cells_moving_under_a_table_or_the_autofilter() {
        // Catches: Insert/Delete Cells moving cells under a table or autofilter (copied from the source), leaving a table that no longer matches its cells (Excel offers to repair the file).
        let bytes = fixture("real/xlsx/poi-DataTableCities.xlsx");
        let mut host = XlsxHost::open(&bytes).expect("open");
        host.load_carried(&bytes).expect("carried");
        let id = *host
            .carried
            .as_ref()
            .expect("loaded")
            .keys()
            .next()
            .expect("a sheet with a table");
        let sheet = host
            .sheets
            .iter()
            .position(|s| s.sheet_id == id)
            .expect("sheet") as u32;
        let before = host.sheet(sheet).expect("sheet").cells.clone();
        let msg = refused(&mut host, sheet, "C3", CellShift::Down, true);
        assert!(msg.contains("table \"BigCity\""), "{msg}");
        assert!(
            refused(&mut host, sheet, "C5", CellShift::Up, false).contains("BigCity"),
            "deleting inside the table"
        );
        assert!(
            refused(&mut host, sheet, "A3:C3", CellShift::Right, true).contains("table"),
            "a row shift that reaches the table"
        );
        assert_eq!(
            host.sheet(sheet).expect("sheet").cells,
            before,
            "a refusal changes nothing"
        );
        let below = parse_range("C30").expect("range");
        shift_cell_block(&mut host, sheet, &below, CellShift::Up, false)
            .expect("below the table nothing is under it");
        let bytes = fixture("upstream/xlsx/2f38830758e8_openpyxl-features.xlsx");
        let mut host = XlsxHost::open(&bytes).expect("open");
        host.load_carried(&bytes).expect("carried");
        let id = host
            .carried
            .as_ref()
            .expect("loaded")
            .iter()
            .find(|(_, v)| v.iter().any(|c| c.what == "autofilter"))
            .map(|(k, _)| *k)
            .expect("a sheet with an autofilter");
        let sheet = host
            .sheets
            .iter()
            .position(|s| s.sheet_id == id)
            .expect("sheet") as u32;
        assert!(
            refused(&mut host, sheet, "A2", CellShift::Down, true).contains("autofilter (A1:B10)")
        );
    }

    #[test]
    fn catches_shift_cells_refusing_without_knowing_the_tables() {
        // Catches: a shift run before the tables and autofilter were read silently skipping that check.
        let mut host = host_with(&[("A1", "1")]);
        host.carried = None;
        assert!(refused(&mut host, 0, "A1", CellShift::Down, true).contains("were not read"));
    }

    #[test]
    fn catches_shift_cells_moving_under_carried_markup_or_straddling_names() {
        // Catches: Insert/Delete Cells leaving a hyperlink or comment behind, dragging a drawing that only part of moves, or leaving a defined name (print area) that no longer matches its cells.
        use crate::model::{
            DefinedName, DrawingAnchor, DrawingMarker, DrawingObject, HyperlinkInfo,
        };
        let rng = |t: &str| parse_range(t).expect("range");
        let base = || host_with(&[("A1", "1")]);
        assert!(
            shift_cell_block(&mut base(), 0, &rng("C2"), CellShift::Down, true).is_ok(),
            "an unrelated column is free"
        );
        let mut h = base();
        h.sheet_mut(0).expect("s").hyperlinks.push(HyperlinkInfo {
            range: rng("B5"),
            tooltip: None,
            target: None,
            location: None,
        });
        h.sheet_mut(0).expect("s").hyperlinks.push(HyperlinkInfo {
            range: rng("C5"),
            tooltip: None,
            target: None,
            location: None,
        });
        shift_cell_block(&mut h, 0, &rng("B2"), CellShift::Down, true).expect("it follows");
        let at = |h: &XlsxHost| -> Vec<String> {
            let links = h.sheets[0].hyperlinks.iter();
            links
                .map(|l| crate::address::format_range(&l.range))
                .collect()
        };
        assert_eq!(at(&h), ["B6", "C5"]);
        shift_cell_block(&mut h, 0, &rng("B6"), CellShift::Up, false).expect("deleted with it");
        assert_eq!(at(&h), ["C5"]);
        h.sheet_mut(0).expect("s").hyperlinks[0].range = rng("B5:C5");
        assert!(refused(&mut h, 0, "B2", CellShift::Down, true).contains("hyperlink (B5:C5)"));
        let mut h = base();
        h.sheet_mut(0)
            .expect("s")
            .notes
            .push(crate::notes::Note::made(4, 1, "Author", "x").expect("note"));
        shift_cell_block(&mut h, 0, &rng("B2"), CellShift::Down, true).expect("it follows");
        assert_eq!((h.sheets[0].notes[0].row, h.sheets[0].notes[0].col), (5, 1));
        let mut h = base();
        let marker = |row, col| DrawingMarker {
            row,
            col,
            row_offset: 0,
            col_offset: 0,
        };
        h.sheet_mut(0)
            .expect("s")
            .drawings
            .push(DrawingObject::Unsupported {
                anchor: DrawingAnchor {
                    from: marker(4, 1),
                    to: Some(marker(8, 3)),
                    ext: None,
                    edit_as: Default::default(),
                },
                description: "shape".into(),
            });
        let was = h.sheets[0].drawings[0].anchor().clone();
        shift_cell_block(&mut h, 0, &rng("B2"), CellShift::Down, true).expect("it stays");
        assert_eq!(
            h.sheets[0].drawings[0].anchor(),
            &was,
            "only part of it moves"
        );
        shift_cell_block(&mut h, 0, &rng("A2:F2"), CellShift::Down, true).expect("it follows");
        assert_eq!(h.sheets[0].drawings[0].anchor().from.row, was.from.row + 1);
        let name = h.sheet(0).expect("s").name.clone();
        let defined = |formula: String| DefinedName {
            name: "_xlnm.Print_Area".into(),
            formula,
            local_sheet: Some(0),
            hidden: None,
            comment: None,
        };
        let mut h = base();
        h.workbook
            .defined_names
            .push(defined(format!("'{name}'!$B$3:$D$20")));
        assert!(
            refused(&mut h, 0, "B2", CellShift::Down, true).contains("print area"),
            "a name wider than the band cannot follow"
        );
        let mut h = base();
        h.workbook
            .defined_names
            .push(defined(format!("'{name}'!$B$3:$B$20")));
        shift_cell_block(&mut h, 0, &rng("B2"), CellShift::Down, true)
            .expect("a name wholly in the band follows");
        assert_eq!(
            h.workbook.defined_names[0].formula,
            format!("'{name}'!$B$4:$B$21")
        );
    }

    /// cells_1k with a CF over B1:T10, an expression CF over D12:E13 (`D12>D20`), and two validations (D30:D31 a
    /// list over A1:A5, D40:D41 a whole number between D2 and 100) in its sheet XML.
    fn cf_dv_fixture() -> Vec<u8> {
        let original = fixture("generated/xlsx/cells_1k.xlsx");
        let mut package = nitro_xml_opc::opc::Package::open(&original).expect("package");
        let xml = package
            .text("xl/worksheets/sheet1.xml")
            .expect("read")
            .expect("sheet part")
            .to_owned();
        let extra = "<conditionalFormatting sqref=\"D12:E13\"><cfRule type=\"expression\" priority=\"2\"><formula>D12&gt;D20</formula></cfRule></conditionalFormatting><dataValidations count=\"2\"><dataValidation type=\"list\" sqref=\"D30:D31\"><formula1>$A$1:$A$5</formula1></dataValidation><dataValidation type=\"whole\" operator=\"between\" sqref=\"D40:D41\"><formula1>D2</formula1><formula2>100</formula2></dataValidation></dataValidations>";
        let patched = xml.replace("<pageMargins", &format!("{extra}<pageMargins"));
        assert_ne!(patched, xml);
        let mut writer = nitro_xml_opc::write::PackageWriter::open(&original).expect("writer");
        writer.replace("xl/worksheets/sheet1.xml", patched.into_bytes());
        writer.finish().expect("finish")
    }

    fn open_cf_dv() -> (Vec<u8>, XlsxHost) {
        let bytes = cf_dv_fixture();
        let mut host = XlsxHost::open(&bytes).expect("open");
        host.load_carried(&bytes).expect("carried");
        host.carried = Some(Default::default());
        (bytes, host)
    }

    fn cf_ranges(host: &XlsxHost) -> Vec<String> {
        host.sheet(0)
            .expect("sheet")
            .conditional_formats
            .iter()
            .map(|b| {
                b.ranges
                    .iter()
                    .map(crate::address::format_range)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    }

    fn saved_sheet(host: &XlsxHost, bytes: &[u8]) -> String {
        let saved = crate::write::save_xlsx(host, bytes).expect("save");
        nitro_xml_opc::opc::Package::open(&saved)
            .expect("package")
            .text("xl/worksheets/sheet1.xml")
            .expect("read")
            .expect("sheet part")
            .to_owned()
    }

    #[test]
    fn catches_cf_wholly_in_the_band_staying_put_or_a_partly_covered_one_not_splitting() {
        // Catches: Insert Cells (shift down) leaving a conditional format that sits in the shifted columns behind, or moving the whole of one that only partly lies in them instead of splitting it.
        let (_, mut host) = open_cf_dv();
        assert_eq!(cf_ranges(&host), ["B1:T10", "D12:E13"]);
        let range = parse_range("D2:E3").expect("range");
        shift_cell_block(&mut host, 0, &range, CellShift::Down, true).expect("insert");
        assert_eq!(
            cf_ranges(&host),
            ["B1:C10 D1:E12 F1:T10", "D14:E15"],
            "the wide one is split at the band, the one inside moves"
        );
    }

    #[test]
    fn catches_a_validation_over_deleted_cells_surviving_with_no_cells_to_guard() {
        // Catches: Delete Cells (shift up) keeping a data validation whose cells were all deleted (saved as sqref="", which Excel rejects) or dropping the one beside it.
        let (bytes, mut host) = open_cf_dv();
        let range = parse_range("D40:E41").expect("range");
        shift_cell_block(&mut host, 0, &range, CellShift::Up, false).expect("delete");
        let rules = &host.sheet(0).expect("sheet").data_validations;
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].formula1.as_deref(), Some("$A$1:$A$5"));
        let xml = saved_sheet(&host, &bytes);
        assert!(!xml.contains("sqref=\"\""), "{xml}");
        assert!(xml.contains("<dataValidations count=\"1\">"), "{xml}");
        assert!(xml.contains("sqref=\"D30:D31\""), "{xml}");
    }

    #[test]
    fn catches_cf_and_validation_formulas_not_following_the_moved_cells() {
        // Catches: Insert Cells moving a conditional format or validation but leaving its formula pointing at the old cells, in the model or in the saved XML.
        let (bytes, mut host) = open_cf_dv();
        let range = parse_range("D2:E3").expect("range");
        shift_cell_block(&mut host, 0, &range, CellShift::Down, true).expect("insert");
        let sheet = host.sheet(0).expect("sheet");
        match &sheet.conditional_formats[1].rules[0] {
            crate::model::ConditionalRule::Expression { formula, .. } => {
                assert_eq!(formula, "D14>D22")
            }
            other => panic!("expected an expression rule, got {other:?}"),
        }
        assert_eq!(sheet.data_validations[1].formula1.as_deref(), Some("D4"));
        assert_eq!(
            sheet.data_validations[0].formula1.as_deref(),
            Some("$A$1:$A$5"),
            "column A is outside the band"
        );
        let xml = saved_sheet(&host, &bytes);
        assert!(xml.contains("<formula>D14&gt;D22</formula>"), "{xml}");
        assert!(xml.contains("<formula1>D4</formula1>"), "{xml}");
        assert!(xml.contains("<formula1>$A$1:$A$5</formula1>"), "{xml}");
        assert!(xml.contains("sqref=\"B1:C10 D1:E12 F1:T10\""), "{xml}");
        assert!(xml.contains("sqref=\"D14:E15\""), "{xml}");
        assert!(xml.contains("sqref=\"D32:D33\""), "{xml}");
        let reopened =
            XlsxHost::open(&crate::write::save_xlsx(&host, &bytes).expect("save")).expect("reopen");
        assert_eq!(
            cf_ranges(&reopened),
            cf_ranges(&host),
            "the saved file reads back as the edited model"
        );
        assert_eq!(
            reopened.sheet(0).expect("sheet").data_validations,
            host.sheet(0).expect("sheet").data_validations
        );
    }

    #[test]
    fn catches_undo_of_a_cell_shift_not_restoring_cf_and_dv_ranges_and_formulas() {
        // Catches: undoing Insert Cells putting the cells back but leaving the conditional format and validation areas or formulas where the shift moved them (or redo losing them again).
        use nitro_xml_opc::edit::EditHost;
        let (bytes, mut host) = open_cf_dv();
        let before = host.sheet(0).expect("sheet").clone();
        let snap = host.capture(&[]).expect("capture");
        let range = parse_range("D2:E3").expect("range");
        shift_cell_block(&mut host, 0, &range, CellShift::Down, true).expect("insert");
        let after = host.sheet(0).expect("sheet").clone();
        let after_snap = host.capture(&[]).expect("capture");
        assert_ne!(after.conditional_formats, before.conditional_formats);
        host.restore(&snap).expect("restore");
        let undone = host.sheet(0).expect("sheet");
        assert_eq!(undone.conditional_formats, before.conditional_formats);
        assert_eq!(undone.data_validations, before.data_validations);
        assert!(
            host.axis_shifts.is_empty(),
            "the save no longer shifts sqrefs"
        );
        let xml = saved_sheet(&host, &bytes);
        assert!(xml.contains("<formula>D12&gt;D20</formula>"), "{xml}");
        host.restore(&after_snap).expect("restore");
        let redone = host.sheet(0).expect("sheet");
        assert_eq!(redone.conditional_formats, after.conditional_formats);
        assert_eq!(redone.data_validations, after.data_validations);
    }
}
