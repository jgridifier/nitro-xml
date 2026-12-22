// SPDX-License-Identifier: MIT
//! Move a block of cells: Excel's cut and paste (#1190).
//!
//! A cut-paste is a move, not a copy plus a clear. The block's cells keep their formulas and styles and land at the
//! destination; the references that follow are the ones that pointed *into the block*:
//! - a reference (a cell, or an area wholly inside the block) in any formula of the workbook (cells of every sheet,
//!   hyperlink locations, defined names, conditional-format and validation formulas, chart series) is rewritten to the
//!   new place, whether the formula is in the block or not;
//! - a reference that is not inside the block stays as written, even a relative one in a moved formula (unlike a
//!   copy, which shifts every relative reference);
//! - an area that only partly overlaps the block is left as it is;
//! - a reference to a destination cell the move overwrites becomes `#REF!`.
//!
//! To another sheet, a formula that read the block reads it on the destination sheet (`=Sheet2!D9`, or `=D9` on that
//! sheet), and a moved formula's unqualified references to cells that stayed gain the old sheet's name.
//!
//! The merges inside the block move with it, and so do the hyperlinks and the notes (a note the paste lands on is
//! removed; the notes are written from the model at save). Conditional-format and data-validation areas
//! move the part of each area inside the block and lose the part the move overwrites; to another sheet, the part
//! inside the block becomes a rule of the destination sheet ([`super::move_cells_cfdv`]). The model is changed here;
//! the carried `sqref`s, hyperlink `ref`s and formulas of the source part are rewritten at save from the [`MoveRect`]
//! recorded on the host, through the same functions the cell shifts use ([`super::shift::shift_range_banded`],
//! [`super::shift::rewrite_carried_formulas`]), and, for a move to another sheet, by replaying the records over the
//! carried markup ([`super::move_cells_cfdv::simulate`]).
//!
//! A table or the autofilter is not touched by a move inside or out of its body, nor by one wholly outside it; a block
//! or destination that cuts its header or totals rows, or covers all of it, is refused.
//!
//! Refused with a message naming the object, before anything changes: off the sheet, onto itself, onto or out of a
//! PivotTable, an array or spill, a merge the block or its destination cuts, a table's header or totals row or a whole
//! table, a threaded comment in either area (its conversation lives in a part this editor does not move), and, to another sheet, a
//! chart made this session that reaches the block or its destination, a rule stored in the file's extension data, or
//! a link that jumps to a cell of its own sheet, plus what the cell shifts refuse for conditional formats and
//! validations.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use crate::address::{parse_range, MAX_COL, MAX_ROW};
use crate::formula::{prefix_text, rewrite_ref, tokenize, RefKind, SheetPrefix, TokenKind};
use crate::model::{CellAddress, CellRange, DumpCell};

use super::carried::Carried;
use super::chart::{ChartRef, InsertedChart};
use super::host::{AxisShiftRecord, XlsxHost};
use super::move_cells_cfdv::moved_cf_dv_cross;
use super::shift::{
    arg_u32, host_mut, merge_spaced_areas, rewrite_formulas_with, sheet_err, Axis, AxisShift,
    BandedShift,
};
use super::shift_cells::{apply_moved, moved_cf_dv};

/// Refusal codes of `moveCells`, which the host reports as the error's `code`.
pub const MOVE_REFUSAL_CODES: &[&str] = &[
    "move_cells_off_sheet",
    "move_cells_same_place",
    "move_cells_array",
    "move_cells_merge",
    "move_cells_table_header",
    "move_cells_table_whole",
    "move_cells_note_threaded",
    "move_cells_hyperlink",
    "move_cells_cfdv_ext",
    "move_cells_cfdv_split",
    "move_cells_cfdv_authored",
    "move_cells_cfdv_rename",
    "move_cells_chart",
    "move_cells_object",
];

/// The block that moved (inclusive, zero-based), the offset it moved by and the sheets it left and entered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoveRect {
    pub r0: u32,
    pub c0: u32,
    pub r1: u32,
    pub c1: u32,
    pub dr: i32,
    pub dc: i32,
    /// Index of the sheet the block left.
    pub from: u32,
    /// Index of the sheet it landed on (`from` for a move within one sheet).
    pub to: u32,
}

/// A [`MoveRect`] with its sheets' names, as formulas see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveSpec {
    /// The sheet the block left.
    pub sheet: String,
    /// The sheet it landed on.
    pub to_sheet: String,
    pub rect: MoveRect,
}

/// `(row0, col0, row1, col1)`, inclusive.
pub(super) type Rect = (i64, i64, i64, i64);

impl MoveRect {
    pub(super) fn src(&self) -> Rect {
        (
            i64::from(self.r0),
            i64::from(self.c0),
            i64::from(self.r1),
            i64::from(self.c1),
        )
    }

    pub(super) fn dest(&self) -> Rect {
        let (r0, c0, r1, c1) = self.src();
        let (dr, dc) = (i64::from(self.dr), i64::from(self.dc));
        (r0 + dr, c0 + dc, r1 + dr, c1 + dc)
    }

    fn cross(&self) -> bool {
        self.from != self.to
    }

    pub fn to_json(self) -> Value {
        json!([self.r0, self.c0, self.r1, self.c1, self.dr, self.dc, self.from, self.to])
    }

    /// `null` is no move; anything else must be the eight numbers [`Self::to_json`] writes.
    pub fn from_json(v: &Value) -> Result<Option<Self>, String> {
        if v.is_null() {
            return Ok(None);
        }
        let bad = || format!("axisShifts rect must be eight numbers, got {v}");
        let a = v.as_array().filter(|a| a.len() == 8).ok_or_else(bad)?;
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
            from: u(6)?,
            to: u(7)?,
        }))
    }
}

fn inside(inner: Rect, outer: Rect) -> bool {
    inner.0 >= outer.0 && inner.1 >= outer.1 && inner.2 <= outer.2 && inner.3 <= outer.3
}

pub(super) fn overlap(a: Rect, b: Rect) -> Option<Rect> {
    let r = (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3));
    (r.0 <= r.2 && r.1 <= r.3).then_some(r)
}

fn cell_rect(row: u32, col: u32) -> Rect {
    (
        i64::from(row),
        i64::from(col),
        i64::from(row),
        i64::from(col),
    )
}

pub(super) fn rect_of(range: &CellRange) -> Rect {
    (
        i64::from(range.start.row.min(range.end.row)),
        i64::from(range.start.col.min(range.end.col)),
        i64::from(range.start.row.max(range.end.row)),
        i64::from(range.start.col.max(range.end.col)),
    )
}

/// `rect` must lie on the sheet.
pub(super) fn range_of(rect: Rect) -> CellRange {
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

pub(super) fn shifted(rect: Rect, m: &MoveRect) -> Rect {
    let (dr, dc) = (i64::from(m.dr), i64::from(m.dc));
    (rect.0 + dr, rect.1 + dc, rect.2 + dr, rect.3 + dc)
}

/// What is left of `k` once `cut` is removed (up to four rectangles).
pub(super) fn subtract(k: Rect, cut: Rect) -> Vec<Rect> {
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
    // To another sheet the areas on this one are left alone (a move that would reach one is refused).
    if m.cross() {
        return vec![range.clone()];
    }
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
        out.push(shifted(o, m));
    }
    out.into_iter().map(range_of).collect()
}

/// A hyperlink's cells after a move on one sheet: it goes with the block when wholly inside it and is replaced
/// (`None`) when the move lands on it. To another sheet it stays (a move that would reach one is refused).
pub(crate) fn move_hyperlink_range(range: &CellRange, m: &MoveRect) -> Option<CellRange> {
    if m.cross() {
        return Some(range.clone());
    }
    let r = rect_of(range);
    if inside(r, m.src()) {
        Some(range_of(shifted(r, m)))
    } else if overlap(r, m.dest()).is_some() {
        None
    } else {
        Some(range.clone())
    }
}

/// A carried `<hyperlinks>` chunk with each `ref` moved by `moves` in order; a link the move lands on is dropped, and
/// the chunk is empty when none is left.
pub(crate) fn rewrite_hyperlink_refs(xml: &str, moves: &[MoveRect]) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    let mut kept = 0;
    while let Some(at) = rest.find("<hyperlink ") {
        out.push_str(&rest[..at]);
        let Some(end) = rest[at..].find('>').map(|e| e + at + 1) else {
            rest = &rest[at..];
            break;
        };
        let tag = &rest[at..end];
        rest = &rest[end..];
        let current = tag.find(" ref=\"").and_then(|i| {
            let s = i + 6;
            tag[s..].find('"').map(|e| (s, s + e))
        });
        let mut next = current.and_then(|(s, e)| parse_range(&tag[s..e]));
        for m in moves {
            next = next.and_then(|r| move_hyperlink_range(&r, m));
        }
        match (current, next) {
            (Some((s, e)), Some(range)) => {
                out.push_str(&tag[..s]);
                out.push_str(&crate::address::format_range(&range));
                out.push_str(&tag[e..]);
                kept += 1;
            }
            (None, _) => {
                out.push_str(tag);
                kept += 1;
            }
            (Some(_), None) => {}
        }
    }
    out.push_str(rest);
    if kept == 0 && xml.contains("<hyperlink ") {
        String::new()
    } else {
        out
    }
}

fn sheet_prefix(name: &str) -> String {
    prefix_text(&SheetPrefix {
        text: String::new(),
        sheet: name.to_owned(),
        sheet2: None,
        book: None,
    })
}

/// `formula` (living on `home`) after the move; see the module docs for what follows. A cell the move took along
/// goes through [`move_formula_moved`] instead.
pub(crate) fn move_formula(formula: &str, home: &str, spec: &MoveSpec) -> String {
    rewrite_formula(formula, home, spec, false)
}

/// The formula of a cell the move took along (it lived on the source sheet and lives on the destination now).
pub(crate) fn move_formula_moved(formula: &str, spec: &MoveSpec) -> String {
    rewrite_formula(formula, &spec.sheet, spec, true)
}

fn rewrite_formula(formula: &str, home: &str, spec: &MoveSpec, moved: bool) -> String {
    if formula.is_empty() {
        return String::new();
    }
    let Ok(raw) = tokenize(formula) else {
        return formula.to_owned();
    };
    let (from, to) = (spec.sheet.to_lowercase(), spec.to_sheet.to_lowercase());
    let home = home.to_lowercase();
    let cross = spec.rect.cross();
    // Where the formula lives once the move is done: the formula bar shows no sheet name for its own sheet.
    let lives_on_dest = moved || home == to;
    let (src, dest) = (spec.rect.src(), spec.rect.dest());
    let mut out = String::with_capacity(formula.len());
    for token in merge_spaced_areas(raw) {
        let Some(reference) = token.reference.filter(|_| token.kind == TokenKind::Ref) else {
            out.push_str(&token.text);
            continue;
        };
        let target = match &token.prefix {
            Some(p) if p.book.is_none() && p.sheet2.is_none() => p.sheet.to_lowercase(),
            Some(_) => {
                out.push_str(&token.text);
                continue;
            }
            None => home.clone(),
        };
        let (on_src, on_dest) = (target == from, target == to);
        let qualified = token.prefix.is_some();
        let (s, e) = (reference.start, reference.end);
        let at = (
            i64::from(s.row.min(e.row)),
            i64::from(s.col.min(e.col)),
            i64::from(s.row.max(e.row)),
            i64::from(s.col.max(e.col)),
        );
        let simple = matches!(reference.kind, RefKind::Cell | RefKind::Area);
        let prefix = token.prefix.as_ref().map(|p| p.text.as_str()).unwrap_or("");
        if simple && on_src && inside(at, src) {
            let mut next = reference;
            next.start.row += spec.rect.dr;
            next.start.col += spec.rect.dc;
            next.end.row += spec.rect.dr;
            next.end.col += spec.rect.dc;
            let shown = if !cross {
                prefix.to_owned()
            } else if lives_on_dest {
                String::new()
            } else {
                sheet_prefix(&spec.to_sheet)
            };
            out.push_str(&rewrite_ref(&shown, token.spill, Some(&next)));
        } else if simple && on_dest && inside(at, dest) && (cross || overlap(at, src).is_none()) {
            out.push_str(&rewrite_ref(prefix, token.spill, None));
        } else {
            // A moved formula's own-sheet reference to a cell that stayed behind must say which sheet it is on.
            if moved && cross && !qualified && on_src {
                out.push_str(&sheet_prefix(&spec.sheet));
            }
            out.push_str(&token.text);
        }
    }
    out
}

fn refuse(code: &'static str, message: impl Into<String>) -> EditError {
    EditError::refused(code, message)
}

/// A table or the autofilter against one area a move reaches: its header and totals rows may not be cut, nor all of it
/// covered; its body may be moved into, out of and within.
fn check_carried(c: &Carried, area: Rect) -> Result<(), EditError> {
    check_table(&c.describe(), &c.range, c.header_rows, c.totals_rows, area)
}

fn check_table(
    what: &str,
    range: &CellRange,
    header_rows: u32,
    totals_rows: u32,
    area: Rect,
) -> Result<(), EditError> {
    let r = rect_of(range);
    if overlap(area, r).is_none() {
        return Ok(());
    }
    if inside(r, area) {
        return Err(refuse(
            "move_cells_table_whole",
            format!(
                "You can't move cells here: they cover all of a {what}. Move the whole table another way."
            ),
        ));
    }
    let (header, totals) = (i64::from(header_rows), i64::from(totals_rows));
    let header_band = (r.0, r.1, r.0 + header - 1, r.3);
    let totals_band = (r.2 - totals + 1, r.1, r.2, r.3);
    if (header > 0 && overlap(area, header_band).is_some())
        || (totals > 0 && overlap(area, totals_band).is_some())
    {
        return Err(refuse(
            "move_cells_table_header",
            format!("You can't move cells here: they reach the header or totals row of a {what}."),
        ));
    }
    Ok(())
}

/// Everything that can refuse, before the first change.
fn validate(host: &XlsxHost, m: &MoveRect) -> Result<(), EditError> {
    let (src, dest) = (m.src(), m.dest());
    let (from, to) = (
        host.sheet(m.from).map_err(sheet_err)?,
        host.sheet(m.to).map_err(sheet_err)?,
    );
    for (sheet, rect) in [(from, src), (to, dest)] {
        crate::pivot::refuse_pivot_range(sheet, &range_of(rect))?;
        for cell in &sheet.cells {
            if inside(cell_rect(cell.row, cell.col), rect)
                && (cell.array_range().is_some() || cell.spill_anchor().is_some())
            {
                return Err(refuse(
                    "move_cells_array",
                    "You can't change part of an array.",
                ));
            }
        }
    }
    let merged = || {
        refuse(
            "move_cells_merge",
            "You can't do that to a merged cell. Unmerge the cells first.",
        )
    };
    // A merge wholly inside the block moves with it; any other that the block or its destination reaches would be
    // cut in two or covered.
    for merge in &from.merges {
        let r = rect_of(merge);
        if !inside(r, src) && overlap(r, src).is_some() {
            return Err(merged());
        }
    }
    for merge in &to.merges {
        let r = rect_of(merge);
        if overlap(r, dest).is_some() && !(!m.cross() && inside(r, src)) {
            return Err(merged());
        }
    }
    let carried = host.carried.as_ref().ok_or_else(|| {
        refuse(
            "move_cells_object",
            "The tables and autofilter of the source file were not read.",
        )
    })?;
    for (sheet, rect) in [(from, src), (to, dest)] {
        for c in carried.get(&sheet.sheet_id).into_iter().flatten() {
            check_carried(c, rect)?;
        }
        // Tables of the model: the ones read from the file and those made this session.
        for t in crate::table::live_tables(sheet) {
            check_table(
                &format!("table \"{}\"", t.display_name),
                &t.range,
                u32::from(t.header_row),
                u32::from(t.totals_row),
                rect,
            )?;
        }
        // A note moves with its cell; a threaded comment's conversation is a separate part, so it cannot follow.
        if let Some(note) = sheet
            .notes
            .iter()
            .find(|n| n.is_threaded() && inside(cell_rect(n.row, n.col), rect))
        {
            return Err(refuse(
                "move_cells_note_threaded",
                format!(
                    "You can't move cells here: {} has a threaded comment, and this editor cannot move those yet. Delete the comment first.",
                    crate::address::format_address(&note.address())
                ),
            ));
        }
    }
    if m.cross() {
        // A link that jumps to a cell of its own sheet would jump to the other sheet's cell once it moved.
        if let Some(link) = from.hyperlinks.iter().find(|h| {
            inside(rect_of(&h.range), src)
                && h.location
                    .as_deref()
                    .is_some_and(|l| !l.contains('!') && parse_range(l).is_some())
        }) {
            return Err(refuse(
                "move_cells_hyperlink",
                format!(
                    "You can't move cells to another sheet here: the hyperlink on {} jumps to a cell of this sheet, and would jump to the other sheet's cell once moved.",
                    crate::address::format_range(&link.range)
                ),
            ));
        }
        for (sheet, rect) in [(from, src), (to, dest)] {
            for chart in host.charts.iter().filter(|c| c.sheet_id == sheet.sheet_id) {
                if chart_refs(chart)
                    .any(|r| matches!(r, ChartRef::At(a) if overlap(rect_of(a), rect).is_some()))
                {
                    return Err(refuse(
                        "move_cells_chart",
                        format!(
                            "You can't move cells to another sheet here: chart {} reads them, and this editor cannot point a chart at another sheet's cells yet.",
                            chart.id
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn chart_refs(chart: &InsertedChart) -> impl Iterator<Item = &ChartRef> {
    chart
        .cat
        .iter()
        .chain(chart.series.iter().flat_map(|s| s.name.iter()))
        .chain(chart.series.iter().map(|s| &s.values))
}

/// A series range of a chart made this session after a move on its own sheet.
fn move_chart_ref(r: &ChartRef, m: &MoveRect) -> ChartRef {
    let ChartRef::At(range) = r else {
        return ChartRef::Lost;
    };
    let at = rect_of(range);
    if inside(at, m.src()) {
        ChartRef::At(range_of(shifted(at, m)))
    } else if inside(at, m.dest()) && overlap(at, m.src()).is_none() {
        ChartRef::Lost
    } else {
        r.clone()
    }
}

/// Moves the cells of `src` on `from` so the block's top-left cell lands on `(row, col)` of `to`.
pub fn move_cell_block(
    host: &mut XlsxHost,
    from: u32,
    to: u32,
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
    if dr == 0 && dc == 0 && from == to {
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
        from,
        to,
    };
    let spec = MoveSpec {
        sheet: host.sheet(from).map_err(sheet_err)?.name.clone(),
        to_sheet: host.sheet(to).map_err(sheet_err)?.name.clone(),
        rect,
    };
    validate(host, &rect)?;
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
    let moved = if rect.cross() {
        moved_cf_dv_cross(host, &spec)?
    } else {
        moved_cf_dv(host, from, &banded, &|formula, holder| {
            move_formula(formula, holder, &spec)
        })?
    };
    let from_id = host.sheet(from).map_err(sheet_err)?.sheet_id;
    let charts = super::chart_refs::plan_move(
        host,
        &|formula| move_formula(formula, "", &spec),
        &|chart| {
            if chart.sheet_id != from_id || rect.cross() {
                return Ok(chart.clone());
            }
            let mut next = chart.clone();
            next.cat = chart.cat.as_ref().map(|r| move_chart_ref(r, &rect));
            for (n, old) in next.series.iter_mut().zip(&chart.series) {
                n.name = old.name.as_ref().map(|r| move_chart_ref(r, &rect));
                n.values = move_chart_ref(&old.values, &rect);
            }
            Ok(next)
        },
    )?;

    let (src_rect, dest_rect) = (rect.src(), rect.dest());
    let mut touched: Vec<(u32, u32, u32)> = Vec::new();
    // The block's cells are set aside, and the cells it overwrites dropped, so the rewrite below reads the formulas
    // that stay put and the moved ones are rewritten on their own.
    let mut taken: Vec<DumpCell> = Vec::new();
    {
        let sheet = host.sheet_mut(from).map_err(sheet_err)?;
        let old = std::mem::take(&mut sheet.cells);
        let mut rest = Vec::with_capacity(old.len());
        for cell in old {
            if inside(cell_rect(cell.row, cell.col), src_rect) {
                touched.push((from, cell.row, cell.col));
                taken.push(cell);
            } else if from == to && inside(cell_rect(cell.row, cell.col), dest_rect) {
                touched.push((to, cell.row, cell.col));
            } else {
                rest.push(cell);
            }
        }
        sheet.replace_cells(rest);
    }
    if from != to {
        let sheet = host.sheet_mut(to).map_err(sheet_err)?;
        let old = std::mem::take(&mut sheet.cells);
        let mut rest = Vec::with_capacity(old.len());
        for cell in old {
            if inside(cell_rect(cell.row, cell.col), dest_rect) {
                touched.push((to, cell.row, cell.col));
            } else {
                rest.push(cell);
            }
        }
        sheet.replace_cells(rest);
    }
    rewrite_formulas_with(host, &|formula, holder| {
        move_formula(formula, holder, &spec)
    });
    for cell in &mut taken {
        if let Some(f) = &cell.formula {
            cell.formula = Some(move_formula_moved(f, &spec));
        }
        cell.row = (i64::from(cell.row) + dr) as u32;
        cell.col = (i64::from(cell.col) + dc) as u32;
        touched.push((to, cell.row, cell.col));
    }
    {
        let sheet = host.sheet_mut(to).map_err(sheet_err)?;
        let mut cells = std::mem::take(&mut sheet.cells);
        cells.extend(taken);
        cells.sort_by_key(|c| (c.row, c.col));
        sheet.replace_cells(cells);
    }
    // Merges inside the block go with it.
    let mut carried_merges = Vec::new();
    {
        let sheet = host.sheet_mut(from).map_err(sheet_err)?;
        let mut kept = Vec::with_capacity(sheet.merges.len());
        for merge in std::mem::take(&mut sheet.merges) {
            if inside(rect_of(&merge), src_rect) {
                carried_merges.push(range_of(shifted(rect_of(&merge), &rect)));
            } else {
                kept.push(merge);
            }
        }
        sheet.merges = kept;
        // A move on one sheet also replaces the links its destination covers.
        if !rect.cross() {
            sheet.hyperlinks = std::mem::take(&mut sheet.hyperlinks)
                .into_iter()
                .filter_map(|mut link| {
                    move_hyperlink_range(&link.range, &rect).map(|range| {
                        link.range = range;
                        link
                    })
                })
                .collect();
        }
    }
    // To another sheet, the links inside the block go with it and the ones the paste lands on are removed.
    let mut carried_links = Vec::new();
    if rect.cross() {
        let sheet = host.sheet_mut(from).map_err(sheet_err)?;
        let mut left = Vec::with_capacity(sheet.hyperlinks.len());
        for mut link in std::mem::take(&mut sheet.hyperlinks) {
            if inside(rect_of(&link.range), src_rect) {
                link.range = range_of(shifted(rect_of(&link.range), &rect));
                carried_links.push(link);
            } else {
                left.push(link);
            }
        }
        sheet.hyperlinks = left;
        host.sheet_mut(to)
            .map_err(sheet_err)?
            .hyperlinks
            .retain(|link| overlap(rect_of(&link.range), dest_rect).is_none());
    }
    // The notes inside the block go with it; the ones the paste lands on are removed. Another sheet's drawing has no
    // shape for a note that arrives, so it gets a new one.
    let mut carried_notes = Vec::new();
    {
        let sheet = host.sheet_mut(from).map_err(sheet_err)?;
        let mut left = Vec::with_capacity(sheet.notes.len());
        for mut note in std::mem::take(&mut sheet.notes) {
            if inside(cell_rect(note.row, note.col), src_rect) {
                note.row = (i64::from(note.row) + dr) as u32;
                note.col = (i64::from(note.col) + dc) as u32;
                if rect.cross() {
                    note.shape_at = None;
                }
                carried_notes.push(note);
            } else {
                left.push(note);
            }
        }
        sheet.notes = left;
    }
    {
        let landed = host.sheet_mut(to).map_err(sheet_err)?;
        landed.merges.extend(carried_merges);
        landed.hyperlinks.extend(carried_links);
        landed
            .notes
            .retain(|n| !inside(cell_rect(n.row, n.col), dest_rect));
        landed.notes.extend(carried_notes);
    }
    super::sparkline_ops::carry(host, from as usize, to as usize, &|at| {
        let own = cell_rect(at.start.row, at.start.col);
        if inside(own, src_rect) {
            return super::sparkline_ops::Carry::Goes(
                (i64::from(at.start.row) + dr) as u32,
                (i64::from(at.start.col) + dc) as u32,
            );
        }
        super::sparkline_ops::Carry::Stays
    });
    charts.apply(host);
    for (sheet, r, c) in touched {
        host.mark_touched(sheet, r, c);
    }
    if rect.cross() {
        // The validations of both sheets are written from the model at save, so they follow the cells.
        for m in &moved {
            let own = m.sheet == from as usize || m.sheet == to as usize;
            if own && m.data_validations != host.sheets[m.sheet].data_validations {
                let id = host.sheets[m.sheet].sheet_id;
                host.dv_authored.insert(id);
            }
        }
    }
    apply_moved(host, moved);
    host.axis_shifts.push(AxisShiftRecord {
        sheet: from,
        row: true,
        at: 0,
        count: 0,
        band: None,
        rect: Some(rect),
    });
    host.dirty_sheets.insert(from);
    host.dirty_sheets.insert(to);
    // Formulas read other cells now: what each one reads is no longer what the table says.
    host.reset_stale_table();
    host.all_formulas_stale = true;
    Ok(())
}

/// Register `moveCells`: `{sheet, range, row, col}` moves `range` so its top-left cell lands on the zero-based
/// `row`, `col` of the sheet `toSheet` (the same sheet when absent).
pub fn register_move_cells_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("moveCells", "moveCells").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32(args, "sheet")?;
            let text =
                args.get("range")
                    .and_then(Value::as_str)
                    .ok_or_else(|| EditError::Other {
                        message: "moveCells missing `range`".into(),
                    })?;
            let range = parse_range(text).ok_or_else(|| EditError::Other {
                message: format!("bad range {text}"),
            })?;
            let row = arg_u32(args, "row")?;
            let col = arg_u32(args, "col")?;
            let to = match args.get("toSheet") {
                None => sheet,
                Some(v) => v
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| EditError::Other {
                        message: "missing or invalid `toSheet`".into(),
                    })?,
            };
            move_cell_block(h, sheet, to, &range, row, col)?;
            Ok(ChangeSet::new(ChangeKind::Structure, "moveCells")
                .with_sheet(to)
                .structural())
        }),
    );
}

#[cfg(test)]
#[path = "move_cells_tests.rs"]
mod tests;
