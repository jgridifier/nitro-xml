// SPDX-License-Identifier: MIT
//! Move a block of cells: Excel's cut and paste (#1190).
//!
//! A cut-paste is a move, not a copy plus a clear. The block's cells keep their formulas and styles and land at the
//! destination; the references that follow are the ones that pointed *into the block*:
//! - a reference (a cell, or an area wholly inside the block) in any formula of the workbook (cells of every sheet,
//!   hyperlink locations, defined names, conditional-format and validation formulas) is rewritten to the new place,
//!   whether the formula is in the block or not;
//! - a reference that is not inside the block stays as written, even a relative one in a moved formula (unlike a
//!   copy, which shifts every relative reference);
//! - an area that only partly overlaps the block is left as it is;
//! - a reference to a destination cell the move overwrites becomes `#REF!`.
//!
//! The merges inside the block move with it; conditional-format and data-validation areas move the part of each
//! area inside the block and lose the part the move overwrites. The model is changed here; the carried `sqref`s and
//! formulas of the source part are rewritten at save from the [`MoveRect`] recorded on the host, through the same
//! functions the cell shifts use ([`super::shift::shift_range_banded`], [`super::shift::rewrite_carried_formulas`]).
//!
//! Refused with a message naming the object, before anything changes: a move to another sheet, off the sheet, onto
//! or out of a PivotTable, an array or spill, a merge the block or its destination cuts, a table, the autofilter, a
//! hyperlink or a comment in either area, a chart that reads either area, and what the cell shifts refuse for
//! conditional formats and validations.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use crate::address::{parse_range, MAX_COL, MAX_ROW};
use crate::formula::{rewrite_ref, tokenize, RefKind, RefSpec, TokenKind};
use crate::model::{CellAddress, CellRange, DrawingObject};

use super::host::{AxisShiftRecord, XlsxHost};
use super::shift::{
    arg_u32, host_mut, merge_spaced_areas, rewrite_formulas_with, sheet_err, Axis, AxisShift,
    BandedShift,
};
use super::shift_cells::{apply_moved, moved_cf_dv};

/// Refusal codes of `moveCells`, which the host reports as the error's `code`.
pub const MOVE_REFUSAL_CODES: &[&str] = &[
    "move_cells_other_sheet",
    "move_cells_off_sheet",
    "move_cells_same_place",
    "move_cells_array",
    "move_cells_merge",
    "move_cells_object",
    "move_cells_chart",
];

/// The block that moved (inclusive, zero-based) and the offset it moved by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveRect {
    pub r0: u32,
    pub c0: u32,
    pub r1: u32,
    pub c1: u32,
    pub dr: i32,
    pub dc: i32,
}

/// A [`MoveRect`] on a named sheet, as formulas see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveSpec {
    pub sheet: String,
    pub rect: MoveRect,
}

/// `(row0, col0, row1, col1)`, inclusive.
type Rect = (i64, i64, i64, i64);

impl MoveRect {
    fn src(&self) -> Rect {
        (
            i64::from(self.r0),
            i64::from(self.c0),
            i64::from(self.r1),
            i64::from(self.c1),
        )
    }

    fn dest(&self) -> Rect {
        let (r0, c0, r1, c1) = self.src();
        let (dr, dc) = (i64::from(self.dr), i64::from(self.dc));
        (r0 + dr, c0 + dc, r1 + dr, c1 + dc)
    }

    pub fn to_json(self) -> Value {
        json!([self.r0, self.c0, self.r1, self.c1, self.dr, self.dc])
    }

    /// `null` is no move; anything else must be the six numbers [`Self::to_json`] writes.
    pub fn from_json(v: &Value) -> Result<Option<Self>, String> {
        if v.is_null() {
            return Ok(None);
        }
        let bad = || format!("axisShifts rect must be six numbers, got {v}");
        let a = v.as_array().filter(|a| a.len() == 6).ok_or_else(bad)?;
        let u = |i: usize| {
            a[i].as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(bad)
        };
        let s = |i: usize| {
            a[i].as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .ok_or_else(bad)
        };
        Ok(Some(Self {
            r0: u(0)?,
            c0: u(1)?,
            r1: u(2)?,
            c1: u(3)?,
            dr: s(4)?,
            dc: s(5)?,
        }))
    }
}

fn inside(inner: Rect, outer: Rect) -> bool {
    inner.0 >= outer.0 && inner.1 >= outer.1 && inner.2 <= outer.2 && inner.3 <= outer.3
}

fn overlap(a: Rect, b: Rect) -> Option<Rect> {
    let r = (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3));
    (r.0 <= r.2 && r.1 <= r.3).then_some(r)
}

fn rect_of(range: &CellRange) -> Rect {
    (
        i64::from(range.start.row.min(range.end.row)),
        i64::from(range.start.col.min(range.end.col)),
        i64::from(range.start.row.max(range.end.row)),
        i64::from(range.start.col.max(range.end.col)),
    )
}

/// `rect` must lie on the sheet.
fn range_of(rect: Rect) -> CellRange {
    CellRange {
        start: CellAddress {
            row: rect.0 as u32,
            col: rect.1 as u32,
        },
        end: CellAddress {
            row: rect.2 as u32,
            col: rect.3 as u32,
        },
    }
}

/// What is left of `k` once `cut` is removed (up to four rectangles).
fn subtract(k: Rect, cut: Rect) -> Vec<Rect> {
    let Some(o) = overlap(k, cut) else {
        return vec![k];
    };
    let mut out = Vec::new();
    if k.0 < o.0 {
        out.push((k.0, k.1, o.0 - 1, k.3));
    }
    if o.2 < k.2 {
        out.push((o.2 + 1, k.1, k.2, k.3));
    }
    if k.1 < o.1 {
        out.push((o.0, k.1, o.2, o.1 - 1));
    }
    if o.3 < k.3 {
        out.push((o.0, o.3 + 1, o.2, k.3));
    }
    out
}

/// `range` after the move: the part inside the block goes with it, the part the move overwrites is gone and the rest
/// stays. A range the move does not touch comes back as it was.
pub(crate) fn move_range(range: &CellRange, m: &MoveRect) -> Vec<CellRange> {
    let (src, dest) = (m.src(), m.dest());
    let r = rect_of(range);
    let (in_src, in_dest) = (overlap(r, src), overlap(r, dest));
    if in_src.is_none() && in_dest.is_none() {
        return vec![range.clone()];
    }
    let mut out: Vec<Rect> = vec![r];
    for cut in [src, dest] {
        out = out.into_iter().flat_map(|k| subtract(k, cut)).collect();
    }
    if let Some(o) = in_src {
        let (dr, dc) = (i64::from(m.dr), i64::from(m.dc));
        out.push((o.0 + dr, o.1 + dc, o.2 + dr, o.3 + dc));
    }
    out.into_iter().map(range_of).collect()
}

/// `formula` (living on `formula_sheet`) after the move; see the module docs for what follows.
pub(crate) fn move_formula(formula: &str, formula_sheet: &str, spec: &MoveSpec) -> String {
    if formula.is_empty() {
        return String::new();
    }
    let Ok(raw) = tokenize(formula) else {
        return formula.to_owned();
    };
    let sheet = spec.sheet.to_lowercase();
    let own = formula_sheet.to_lowercase() == sheet;
    let (src, dest) = (spec.rect.src(), spec.rect.dest());
    let (dr, dc) = (spec.rect.dr, spec.rect.dc);
    let mut out = String::with_capacity(formula.len());
    for token in merge_spaced_areas(raw) {
        let Some(reference) = token.reference.filter(|_| token.kind == TokenKind::Ref) else {
            out.push_str(&token.text);
            continue;
        };
        let applies = match &token.prefix {
            Some(p) if p.book.is_none() && p.sheet2.is_none() => p.sheet.to_lowercase() == sheet,
            Some(_) => false,
            None => own,
        };
        if !applies || !matches!(reference.kind, RefKind::Cell | RefKind::Area) {
            out.push_str(&token.text);
            continue;
        }
        let (s, e) = (reference.start, reference.end);
        let at = (
            i64::from(s.row.min(e.row)),
            i64::from(s.col.min(e.col)),
            i64::from(s.row.max(e.row)),
            i64::from(s.col.max(e.col)),
        );
        let next = if inside(at, src) {
            let mut moved = reference;
            moved.start.row += dr;
            moved.start.col += dc;
            moved.end.row += dr;
            moved.end.col += dc;
            Some(moved)
        } else if inside(at, dest) && overlap(at, src).is_none() {
            None
        } else {
            out.push_str(&token.text);
            continue;
        };
        let prefix = token.prefix.as_ref().map(|p| p.text.as_str()).unwrap_or("");
        out.push_str(&rewrite_ref(prefix, token.spill, next.as_ref()));
    }
    out
}

/// True when a reference of `formula` on the moved sheet reaches into any of `rects`.
fn reads_any(formula: &str, formula_sheet: &str, sheet: &str, rects: &[Rect]) -> bool {
    let Ok(raw) = tokenize(formula) else {
        return false;
    };
    let sheet = sheet.to_lowercase();
    let own = formula_sheet.to_lowercase() == sheet;
    merge_spaced_areas(raw).into_iter().any(|token| {
        let Some(reference) = token.reference.filter(|_| token.kind == TokenKind::Ref) else {
            return false;
        };
        let applies = match &token.prefix {
            Some(p) if p.book.is_none() => p.sheet.to_lowercase() == sheet,
            Some(_) => false,
            None => own,
        };
        applies && rects.iter().any(|r| ref_hits(&reference, *r))
    })
}

fn ref_hits(reference: &RefSpec, rect: Rect) -> bool {
    let (s, e) = (reference.start, reference.end);
    let (mut r0, mut r1) = (i64::from(s.row.min(e.row)), i64::from(s.row.max(e.row)));
    let (mut c0, mut c1) = (i64::from(s.col.min(e.col)), i64::from(s.col.max(e.col)));
    match reference.kind {
        RefKind::Cols => (r0, r1) = (0, i64::from(MAX_ROW)),
        RefKind::Rows => (c0, c1) = (0, i64::from(MAX_COL)),
        _ => {}
    }
    overlap((r0, c0, r1, c1), rect).is_some()
}

fn refuse(code: &'static str, message: impl Into<String>) -> EditError {
    EditError::refused(code, message)
}

/// Everything that can refuse, before the first change. `src` is the block, `dest` where it lands.
fn validate(
    host: &XlsxHost,
    sheet_index: u32,
    m: &MoveRect,
    spec: &MoveSpec,
) -> Result<(), EditError> {
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let (src, dest) = (m.src(), m.dest());
    let both = [src, dest];
    let touches = |r: &CellRange| both.iter().any(|b| overlap(rect_of(r), *b).is_some());
    for rect in both {
        crate::pivot::refuse_pivot_range(sheet, &range_of(rect))?;
    }
    for cell in &sheet.cells {
        let at = (
            i64::from(cell.row),
            i64::from(cell.col),
            i64::from(cell.row),
            i64::from(cell.col),
        );
        if both.iter().any(|b| inside(at, *b))
            && (cell.array_range().is_some() || cell.spill_anchor().is_some())
        {
            return Err(refuse(
                "move_cells_array",
                "You can't change part of an array.",
            ));
        }
    }
    for merge in &sheet.merges {
        let r = rect_of(merge);
        // A merge wholly inside the block moves with it; any other that the block or its destination reaches would
        // be cut in two or covered.
        if !inside(r, src) && touches(merge) {
            return Err(refuse(
                "move_cells_merge",
                "You can't do that to a merged cell. Unmerge the cells first.",
            ));
        }
    }
    let carried = host.carried.as_ref().ok_or_else(|| {
        refuse(
            "move_cells_object",
            "The tables and autofilter of the source file were not read.",
        )
    })?;
    let no = |what: String| {
        refuse(
            "move_cells_object",
            format!("You can't move cells here: the cells that would move or be replaced are part of {what}. Move or remove it first."),
        )
    };
    for c in carried.get(&sheet.sheet_id).into_iter().flatten() {
        if touches(&c.range) {
            return Err(no(format!("a {}", c.describe())));
        }
    }
    if let Some(link) = sheet.hyperlinks.iter().find(|h| touches(&h.range)) {
        return Err(no(format!(
            "a hyperlink ({})",
            crate::address::format_range(&link.range)
        )));
    }
    if let Some(at) = sheet.comment_addresses.iter().find(|a| {
        let p = (
            i64::from(a.row),
            i64::from(a.col),
            i64::from(a.row),
            i64::from(a.col),
        );
        both.iter().any(|b| inside(p, *b))
    }) {
        return Err(no(format!(
            "a comment ({})",
            crate::address::format_address(at)
        )));
    }
    check_charts(host, spec, &both)
}

/// A chart's series follow the cells in Excel; this editor cannot rewrite them for a move, so a chart that reads
/// either area refuses the move instead of being left reading the wrong cells.
fn check_charts(host: &XlsxHost, spec: &MoveSpec, both: &[Rect]) -> Result<(), EditError> {
    let no = |name: &str| {
        refuse(
            "move_cells_chart",
            format!("You can't move cells here: a chart ({name}) reads them, and this editor cannot move a chart's data. Remove the chart first."),
        )
    };
    for sheet in &host.sheets {
        for drawing in &sheet.drawings {
            let DrawingObject::Chart {
                part_name,
                chart_xml,
                ..
            } = drawing
            else {
                continue;
            };
            if part_name.starts_with(super::chart::SESSION_PART_PREFIX) {
                continue;
            }
            for (start, end) in super::chart_refs::formula_spans(chart_xml)? {
                let Some(text) = super::chart_refs::xml_unescape(&chart_xml[start..end]) else {
                    return Err(no(part_name));
                };
                if reads_any(&text, "", &spec.sheet, both) {
                    return Err(no(part_name));
                }
            }
        }
    }
    for chart in &host.charts {
        let Some(home) = host.sheets.iter().find(|s| s.sheet_id == chart.sheet_id) else {
            continue;
        };
        if !home.name.eq_ignore_ascii_case(&spec.sheet) {
            continue;
        }
        let refs = chart
            .cat
            .iter()
            .chain(chart.series.iter().flat_map(|s| s.name.iter()))
            .chain(chart.series.iter().map(|s| &s.values));
        for r in refs {
            if let super::chart::ChartRef::At(range) = r {
                if both.iter().any(|b| overlap(rect_of(range), *b).is_some()) {
                    return Err(no(&format!("chart {}", chart.id)));
                }
            }
        }
    }
    Ok(())
}

/// Moves the cells of `src` on `sheet_index` so the block's top-left cell lands on `(row, col)`.
pub fn move_cell_block(
    host: &mut XlsxHost,
    sheet_index: u32,
    src: &CellRange,
    row: u32,
    col: u32,
) -> Result<(), EditError> {
    let (r0, c0, r1, c1) = rect_of(src);
    let (dr, dc) = (i64::from(row) - r0, i64::from(col) - c0);
    if r1 + dr > i64::from(MAX_ROW) || c1 + dc > i64::from(MAX_COL) {
        return Err(refuse(
            "move_cells_off_sheet",
            "You can't move cells past the last row or column of the sheet.",
        ));
    }
    if dr == 0 && dc == 0 {
        return Err(refuse(
            "move_cells_same_place",
            "The cells are already there.",
        ));
    }
    let rect = MoveRect {
        r0: r0 as u32,
        c0: c0 as u32,
        r1: r1 as u32,
        c1: c1 as u32,
        dr: dr as i32,
        dc: dc as i32,
    };
    let spec = MoveSpec {
        sheet: host.sheet(sheet_index).map_err(sheet_err)?.name.clone(),
        rect,
    };
    validate(host, sheet_index, &rect, &spec)?;
    let banded = BandedShift {
        shift: AxisShift {
            axis: Axis::Row,
            at: 0,
            count: 0,
        },
        band: None,
        rect: Some(rect),
    };
    // Everything that can refuse has run before the first change.
    let moved = moved_cf_dv(host, sheet_index, &banded, &|formula, holder| {
        move_formula(formula, holder, &spec)
    })?;
    rewrite_formulas_with(host, &|formula, holder| {
        move_formula(formula, holder, &spec)
    });
    let (src_rect, dest_rect) = (rect.src(), rect.dest());
    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
    let old = std::mem::take(&mut sheet.cells);
    let mut cells = Vec::with_capacity(old.len());
    let mut touched = Vec::new();
    for mut cell in old {
        let at = (
            i64::from(cell.row),
            i64::from(cell.col),
            i64::from(cell.row),
            i64::from(cell.col),
        );
        if inside(at, src_rect) {
            touched.push((cell.row, cell.col));
            cell.row = (i64::from(cell.row) + dr) as u32;
            cell.col = (i64::from(cell.col) + dc) as u32;
            touched.push((cell.row, cell.col));
            cells.push(cell);
        } else if inside(at, dest_rect) {
            touched.push((cell.row, cell.col));
        } else {
            cells.push(cell);
        }
    }
    cells.sort_by_key(|c| (c.row, c.col));
    sheet.replace_cells(cells);
    for merge in &mut sheet.merges {
        if inside(rect_of(merge), src_rect) {
            merge.start.row = (i64::from(merge.start.row) + dr) as u32;
            merge.end.row = (i64::from(merge.end.row) + dr) as u32;
            merge.start.col = (i64::from(merge.start.col) + dc) as u32;
            merge.end.col = (i64::from(merge.end.col) + dc) as u32;
        }
    }
    for (r, c) in touched {
        host.mark_touched(sheet_index, r, c);
    }
    apply_moved(host, moved);
    host.axis_shifts.push(AxisShiftRecord {
        sheet: sheet_index,
        row: true,
        at: 0,
        count: 0,
        band: None,
        rect: Some(rect),
    });
    host.dirty_sheets.insert(sheet_index);
    // Formulas read other cells now: what each one reads is no longer what the table says.
    host.reset_stale_table();
    host.all_formulas_stale = true;
    Ok(())
}

/// Register `moveCells`: `{sheet, range, row, col}` moves `range` so its top-left cell lands on the zero-based
/// `row`, `col` of the same sheet; `toSheet`, when given, must be `sheet` (a move to another sheet is refused).
pub fn register_move_cells_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("moveCells", "moveCells").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32(args, "sheet")?;
            let text = args
                .get("range")
                .and_then(Value::as_str)
                .ok_or_else(|| EditError::Other {
                    message: "moveCells missing `range`".into(),
                })?;
            let range = parse_range(text).ok_or_else(|| EditError::Other {
                message: format!("bad range {text}"),
            })?;
            let row = arg_u32(args, "row")?;
            let col = arg_u32(args, "col")?;
            if let Some(to) = args.get("toSheet") {
                let to = to
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| EditError::Other {
                        message: "missing or invalid `toSheet`".into(),
                    })?;
                if to != sheet {
                    return Err(refuse(
                        "move_cells_other_sheet",
                        "You can't move cells to another sheet here: their references would not follow.",
                    ));
                }
            }
            move_cell_block(h, sheet, &range, row, col)?;
            Ok(ChangeSet::new(ChangeKind::Structure, "moveCells")
                .with_sheet(sheet)
                .structural())
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::super::shift::FormulaShift;
    use super::*;
    use crate::editor::{EditorSession, SelectionTarget};
    use crate::model::{DataValidation, DefinedName, DumpCellValue};

    /// Sheet 0 of cells_1k emptied, plus a second sheet named `Other`.
    fn session() -> EditorSession {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let mut s = EditorSession::open(&std::fs::read(path).expect("fixture")).expect("open");
        let host = s.host_mut();
        host.carried = Some(Default::default());
        let sheet = host.sheet_mut(0).expect("sheet");
        sheet.replace_cells(Vec::new());
        sheet.conditional_formats.clear();
        sheet.data_validations.clear();
        sheet.hyperlinks.clear();
        sheet.comment_addresses.clear();
        sheet.drawings.clear();
        sheet.merges.clear();
        s.apply_raw("addSheet", serde_json::json!({ "name": "Other" }))
            .expect("add sheet");
        s
    }

    fn put(s: &mut EditorSession, sheet: u32, at: &str, text: &str) {
        let a = parse_range(at).expect("address").start;
        s.apply_raw(
            "setCellInput",
            json!({ "sheet": sheet, "row": a.row, "col": a.col, "text": text }),
        )
        .expect("write");
    }

    fn mv(s: &mut EditorSession, range: &str, to: &str) -> Result<(), EditError> {
        let a = parse_range(to).expect("address").start;
        s.apply_raw(
            "moveCells",
            json!({ "sheet": 0, "range": range, "row": a.row, "col": a.col }),
        )
    }

    fn input(s: &EditorSession, sheet: u32, at: &str) -> String {
        let a = parse_range(at).expect("address").start;
        s.input_text(sheet, a.row, a.col)
    }

    fn number(s: &EditorSession, at: &str) -> Option<f64> {
        let a = parse_range(at).expect("address").start;
        let cell = s
            .host()
            .sheet(0)
            .ok()?
            .cells
            .iter()
            .find(|c| c.row == a.row && c.col == a.col)?;
        match cell.value {
            DumpCellValue::Number(n) => Some(n),
            _ => None,
        }
    }

    fn history(s: &mut EditorSession, id: &str) {
        s.dispatch_chrome(id, &SelectionTarget::cell(0, 0, 0))
            .expect("history step");
    }

    #[test]
    fn catches_cut_paste_leaving_formulas_on_the_old_cells_or_shifting_outside_refs() {
        // Catches: #1190, a cut-paste that kept `=A3*10` after moving A3:B3 (the formula read the emptied A3 and showed 0),
        // and a formula outside the block that kept pointing at the cell that left.
        let mut s = session();
        put(&mut s, 0, "A3", "3");
        put(&mut s, 0, "B3", "=A3*10");
        mv(&mut s, "A3:B3", "G5").expect("move");
        assert_eq!(input(&s, 0, "G5"), "3");
        assert_eq!(input(&s, 0, "H5"), "=G5*10");
        assert_eq!(
            (input(&s, 0, "A3"), input(&s, 0, "B3")),
            (String::new(), String::new())
        );
        assert_eq!(number(&s, "H5"), Some(30.0));

        let mut s = session();
        put(&mut s, 0, "A1", "3");
        put(&mut s, 0, "B1", "=A1*10");
        mv(&mut s, "A1", "D9").expect("move");
        assert_eq!(input(&s, 0, "B1"), "=D9*10");
        assert_eq!(number(&s, "B1"), Some(30.0));
    }

    #[test]
    fn catches_move_shifting_refs_the_block_does_not_hold_or_missing_other_sheets_and_names() {
        // Catches: a moved formula's relative reference to a cell outside the block shifting like a copy would,
        // a range partly inside the block following it, one wholly inside not following it, a formula on another
        // sheet or a defined name left pointing at the old place, a merge staying behind.
        let mut s = session();
        let home = s.host().sheet(0).expect("sheet").name.clone();
        put(&mut s, 0, "A1", "1");
        put(&mut s, 0, "A2", "2");
        put(&mut s, 0, "A3", "3");
        put(&mut s, 0, "B1", "=A3+A1");
        put(&mut s, 0, "C1", "=SUM(A1:A2)");
        put(&mut s, 0, "C2", "=SUM(A1:A3)");
        put(&mut s, 1, "A1", &format!("={home}!A2+1"));
        s.host_mut().workbook.defined_names.push(DefinedName {
            name: "Pair".into(),
            formula: format!("{home}!$A$1:$A$2"),
            local_sheet: None,
            hidden: None,
            comment: None,
        });
        s.host_mut()
            .sheet_mut(0)
            .expect("sheet")
            .merges
            .push(parse_range("A1:A2").expect("merge"));
        mv(&mut s, "A1:B2", "E5").expect("move");
        // B1 moved along with A1; A3 is outside the block, so it keeps reading A3 (a copy would read E7).
        assert_eq!(input(&s, 0, "F5"), "=A3+E5");
        assert_eq!(
            input(&s, 0, "C1"),
            "=SUM(E5:E6)",
            "wholly inside the block follows"
        );
        assert_eq!(
            input(&s, 0, "C2"),
            "=SUM(A1:A3)",
            "only partly inside the block: untouched"
        );
        assert_eq!(input(&s, 1, "A1"), format!("={home}!E6+1"));
        let host = s.host();
        assert_eq!(
            host.workbook.defined_names[0].formula,
            format!("{home}!$E$5:$E$6")
        );
        assert_eq!(
            host.sheet(0).expect("sheet").merges,
            vec![parse_range("E5:E6").expect("merge")]
        );
    }

    #[test]
    fn catches_references_to_overwritten_cells_surviving_the_move() {
        // Catches: a formula reading a destination cell the move overwrites silently reading the moved value instead of #REF!.
        let mut s = session();
        put(&mut s, 0, "A1", "1");
        put(&mut s, 0, "D9", "7");
        put(&mut s, 0, "B1", "=D9");
        put(&mut s, 0, "C1", "=A1");
        mv(&mut s, "A1", "D9").expect("move");
        assert_eq!(input(&s, 0, "B1"), "=#REF!");
        assert_eq!(input(&s, 0, "C1"), "=D9");
        assert_eq!(input(&s, 0, "D9"), "1");
    }

    #[test]
    fn catches_move_that_is_not_one_exact_undo_step_or_does_not_redo() {
        // Catches: a cut-paste that takes several undo steps, or whose undo leaves a rewritten formula (on the moved
        // cell, another cell or another sheet) or a moved merge behind.
        let mut s = session();
        let home = s.host().sheet(0).expect("sheet").name.clone();
        put(&mut s, 0, "A1", "3");
        put(&mut s, 0, "B1", "=A1*10");
        put(&mut s, 0, "D9", "7");
        put(&mut s, 1, "A1", &format!("={home}!B1+{home}!D9"));
        s.host_mut()
            .sheet_mut(0)
            .expect("sheet")
            .merges
            .push(parse_range("A1:B1").expect("merge"));
        let snap = |s: &EditorSession| {
            (
                ["A1", "B1", "D9"].map(|a| input(s, 0, a)),
                input(s, 1, "A1"),
                s.host().sheet(0).expect("sheet").merges.clone(),
            )
        };
        let before = snap(&s);
        mv(&mut s, "A1:B1", "D9").expect("move");
        let after = snap(&s);
        assert_ne!(before, after);
        history(&mut s, "edit.undo");
        assert_eq!(snap(&s), before);
        history(&mut s, "edit.redo");
        assert_eq!(snap(&s), after);
        assert_eq!(
            number(&s, "E9"),
            Some(30.0),
            "redo recalculates the moved formula"
        );
    }

    #[test]
    fn catches_refusals_that_change_something_or_are_silent() {
        // Catches: a move to another sheet, onto itself, off the sheet or through a merge succeeding (or half applying) instead of refusing, and a malformed `toSheet` being ignored.
        let mut s = session();
        put(&mut s, 0, "A1", "1");
        put(&mut s, 0, "B1", "=A1");
        s.host_mut()
            .sheet_mut(0)
            .expect("sheet")
            .merges
            .push(parse_range("D1:E1").expect("merge"));
        let args = |extra: Value| {
            let mut v = json!({ "sheet": 0, "range": "A1", "row": 4, "col": 4 });
            v.as_object_mut()
                .expect("object")
                .extend(extra.as_object().expect("object").clone());
            v
        };
        for (extra, code) in [
            (json!({ "toSheet": 1 }), "move_cells_other_sheet"),
            (json!({ "row": 0, "col": 0 }), "move_cells_same_place"),
            (json!({ "row": 1_048_576 }), "move_cells_off_sheet"),
            (json!({ "row": 0, "col": 3 }), "move_cells_merge"),
        ] {
            let err = s.apply_raw("moveCells", args(extra)).expect_err(code);
            assert!(err.to_string().contains(code), "{err}");
        }
        assert!(s
            .apply_raw("moveCells", args(json!({ "toSheet": "x" })))
            .is_err());
        assert!(s
            .apply_raw("moveCells", args(json!({ "row": null })))
            .is_err());
        assert_eq!(input(&s, 0, "A1"), "1");
        assert_eq!(input(&s, 0, "B1"), "=A1");
    }

    #[test]
    fn catches_validation_and_carried_sqrefs_not_following_the_block() {
        // Catches: a data validation or a carried conditional-format `sqref` staying on the cells the block left, one
        // partly over the block moving whole, one over the overwritten cells surviving, and the save-time rewrite
        // disagreeing with the model.
        let mut s = session();
        put(&mut s, 0, "A1", "1");
        let dv = |range: &str| DataValidation {
            ranges: vec![parse_range(range).expect("range")],
            validation_type: "whole".into(),
            show_drop_down: None,
            operator: None,
            allow_blank: true,
            show_input_message: false,
            show_error_message: false,
            error_style: None,
            error_title: None,
            error: None,
            prompt_title: None,
            prompt: None,
            formula1: Some("A1".into()),
            formula2: None,
            from_ext: false,
        };
        s.host_mut().sheet_mut(0).expect("sheet").data_validations =
            vec![dv("A1:A2"), dv("A2:A4"), dv("E5")];
        mv(&mut s, "A1:A2", "E5").expect("move");
        let ranges: Vec<String> = s
            .host()
            .sheet(0)
            .expect("sheet")
            .data_validations
            .iter()
            .map(|v| {
                v.ranges
                    .iter()
                    .map(crate::address::format_range)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        // The first moves whole; the second keeps A3:A4 and its A2 moves to E6; the third was overwritten.
        assert_eq!(ranges, ["E5:E6", "A3:A4 E6"]);
        // A validation formula that read the block follows it.
        assert_eq!(
            s.host().sheet(0).expect("sheet").data_validations[0]
                .formula1
                .as_deref(),
            Some("E5")
        );

        let rect = MoveRect {
            r0: 0,
            c0: 0,
            r1: 1,
            c1: 0,
            dr: 4,
            dc: 4,
        };
        let banded = BandedShift {
            shift: AxisShift {
                axis: Axis::Row,
                at: 0,
                count: 0,
            },
            band: None,
            rect: Some(rect),
        };
        let xml = "<conditionalFormatting sqref=\"A1:A4 E5\"><cfRule type=\"expression\"><formula>A1&gt;0</formula></cfRule></conditionalFormatting>";
        let out = super::super::shift::rewrite_carried_sqrefs(xml, &[banded]).expect("kept");
        assert!(out.contains("sqref=\"A3:A4 E5:E6\""), "{out}");
        let spec = FormulaShift::Move(MoveSpec {
            sheet: "S".into(),
            rect,
        });
        let out = super::super::shift::rewrite_carried_formulas(&out, "S", &[spec]);
        assert!(out.contains("<formula>E5&gt;0</formula>"), "{out}");
    }
}
