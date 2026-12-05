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
//! Refused, with a message naming the object (see [`refuse_objects`]): a shift whose moved cells or the cells it
//! pushes reach a table, the autofilter, a conditional format, a data validation, a hyperlink, a comment, a drawing,
//! or a defined name / print area that straddles the band. Those are copied from the source part on save, so moving
//! cells under them would leave the file out of step with its cells.

use std::collections::HashSet;

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};

use crate::address::{parse_range, MAX_COL, MAX_ROW};
use crate::model::{ActiveWorksheet, CellRange, DumpCell};

use super::host::XlsxHost;
use super::shift::{
    arg_u32, blank_styled, cell_blocks_insert, formula_straddles, host_mut, point_in_range,
    pushed_off, ranges_intersect, rewrite_formulas_in, sheet_err, shift_index, shift_range, Axis,
    AxisShift, ShiftSpec,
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
        if cell.array_range.is_some() || cell.spill_anchor.is_some() {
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

fn drawing_range(anchor: &crate::model::DrawingAnchor) -> CellRange {
    let to = anchor.to.as_ref().unwrap_or(&anchor.from);
    CellRange {
        start: crate::model::CellAddress {
            row: anchor.from.row.min(to.row),
            col: anchor.from.col.min(to.col),
        },
        end: crate::model::CellAddress {
            row: anchor.from.row.max(to.row),
            col: anchor.from.col.max(to.col),
        },
    }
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
    for c in carried.get(&sheet_index).into_iter().flatten() {
        if ranges_intersect(&c.range, area) {
            return Err(no(format!("a {}", c.describe())));
        }
    }
    if let Some(cf) = sheet
        .conditional_formats
        .iter()
        .find(|cf| cf.ranges.iter().any(|r| ranges_intersect(r, area)))
    {
        let at = cf
            .ranges
            .iter()
            .map(crate::address::format_range)
            .collect::<Vec<_>>()
            .join(" ");
        return Err(no(format!("a conditional format ({at})")));
    }
    if let Some(dv) = sheet
        .data_validations
        .iter()
        .find(|dv| dv.ranges.iter().any(|r| ranges_intersect(r, area)))
    {
        let at = dv
            .ranges
            .iter()
            .map(crate::address::format_range)
            .collect::<Vec<_>>()
            .join(" ");
        return Err(no(format!("a data validation ({at})")));
    }
    if let Some(link) = sheet
        .hyperlinks
        .iter()
        .find(|h| ranges_intersect(&h.range, area))
    {
        return Err(no(format!(
            "a hyperlink ({})",
            crate::address::format_range(&link.range)
        )));
    }
    if let Some(at) = sheet
        .comment_addresses
        .iter()
        .find(|a| point_in_range(a.row, a.col, area))
    {
        return Err(no(format!(
            "a comment ({})",
            crate::address::format_address(at)
        )));
    }
    if let Some(d) = sheet
        .drawings
        .iter()
        .find(|d| ranges_intersect(&drawing_range(d.anchor()), area))
    {
        return Err(no(format!(
            "a chart, picture or shape ({})",
            crate::address::format_range(&drawing_range(d.anchor()))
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
    rewrite_formulas_in(host, &spec, Some((band.0 as i32, band.1 as i32)));
    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
    move_cells(sheet, &shift, band);
    move_markup(sheet, &shift, band);
    if insert {
        inherit_formats(sheet, axis, line.0, n as u32, band);
    }
    host.dirty_sheets.insert(sheet_index);
    Ok(())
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
        blank.comment_addresses.clear();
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
        let sheet = *host
            .carried
            .as_ref()
            .expect("loaded")
            .keys()
            .next()
            .expect("a sheet with a table");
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
        let sheet = host
            .carried
            .as_ref()
            .expect("loaded")
            .iter()
            .find(|(_, v)| v.iter().any(|c| c.what == "autofilter"))
            .map(|(k, _)| *k)
            .expect("a sheet with an autofilter");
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
        // Catches: Insert/Delete Cells leaving a conditional format, data validation, hyperlink, comment, drawing or defined name (print area) behind that no longer matches its cells.
        use crate::model::{
            CellAddress, ConditionalFormat, DataValidation, DefinedName, DrawingAnchor,
            DrawingMarker, DrawingObject, HyperlinkInfo,
        };
        let rng = |t: &str| parse_range(t).expect("range");
        let base = || host_with(&[("A1", "1")]);
        let mut h = base();
        h.sheet_mut(0)
            .expect("s")
            .conditional_formats
            .push(ConditionalFormat {
                ranges: vec![rng("B5:B9")],
                rules: vec![],
            });
        assert!(
            refused(&mut h, 0, "B2", CellShift::Down, true).contains("conditional format (B5:B9)")
        );
        assert!(
            shift_cell_block(&mut h, 0, &rng("C2"), CellShift::Down, true).is_ok(),
            "another column is free"
        );
        let mut h = base();
        h.sheet_mut(0)
            .expect("s")
            .data_validations
            .push(DataValidation {
                ranges: vec![rng("B5:B9")],
                ..Default::default()
            });
        assert!(refused(&mut h, 0, "B2", CellShift::Down, true).contains("data validation (B5:B9)"));
        let mut h = base();
        h.sheet_mut(0).expect("s").hyperlinks.push(HyperlinkInfo {
            range: rng("B5"),
            tooltip: None,
            target: None,
            location: None,
        });
        assert!(refused(&mut h, 0, "B2", CellShift::Down, true).contains("hyperlink (B5)"));
        let mut h = base();
        h.sheet_mut(0)
            .expect("s")
            .comment_addresses
            .push(CellAddress { row: 4, col: 1 });
        assert!(refused(&mut h, 0, "B2", CellShift::Down, true).contains("comment (B5)"));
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
                },
                description: "shape".into(),
            });
        assert!(refused(&mut h, 0, "B2", CellShift::Down, true).contains("chart, picture or shape"));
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
}
