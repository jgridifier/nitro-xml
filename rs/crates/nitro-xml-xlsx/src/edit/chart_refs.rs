// SPDX-License-Identifier: MIT
//! Charts follow row and column inserts and deletes, and Insert / Delete Cells (#606).
//!
//! Three things move with a shift, the way Excel moves them:
//! - the series formulas (`c:f`) of every chart that reads the shifted sheet, whatever sheet the chart sits on: a
//!   range that loses some cells shrinks, one that gains cells inside it expands, one that is deleted whole becomes
//!   `#REF!` (the series stays);
//! - the anchor (`from` / `to` markers), honouring `editAs`: `twoCell` moves and sizes, `oneCell` moves, `absolute`
//!   stays;
//! - the same two things for charts made this session ([`super::chart::InsertedChart`]), which hold their refs as a model.
//!
//! A chart part that cannot be rewritten with certainty (a formula that is not a plain list of sheet-qualified
//! references, a chart on a chart sheet, a chart of a newer type this model does not read) refuses the whole shift
//! with [`SHIFT_REF_UNSUPPORTED`] instead of being left stale. Nothing changes when any chart refuses.
//!
//! Charts loaded from the file keep their XML in the drawing model; save writes that text back as the chart part and
//! replays the recorded shifts over the carried drawing part's anchors ([`shift_drawing_xml`]).

use nitro_xml_opc::edit::EditError;

use crate::address::{MAX_COL, MAX_ROW};
use crate::formula::{tokenize, RefKind, TokenKind};
use crate::model::{CellRange, DrawingAnchor, DrawingMarker, DrawingObject, EditAs};
use crate::write::xml_out::escape_text;

use super::chart::{InsertedChart, SESSION_PART_PREFIX};
use super::host::XlsxHost;
use super::shift::{formula_straddles, shift_formula_in, Axis, AxisShift, BandedShift, ShiftSpec};

/// A chart's formulas or anchor could not be moved with the cells, so the shift is refused.
pub const SHIFT_REF_UNSUPPORTED: &str = "shift_chart_ref_unsupported";
/// A chart's anchor spans the edge of the cells an Insert / Delete Cells moves.
pub const SHIFT_ANCHOR_UNSUPPORTED: &str = "shift_chart_anchor_unsupported";

const CHART_URI: &str = "drawingml/2006/chart";

fn axis_max(axis: Axis) -> u32 {
    match axis {
        Axis::Row => MAX_ROW,
        Axis::Col => MAX_COL,
    }
}

fn verb(count: i32) -> &'static str {
    if count > 0 {
        "insert"
    } else {
        "delete"
    }
}

fn along(m: &DrawingMarker, axis: Axis) -> u32 {
    match axis {
        Axis::Row => m.row,
        Axis::Col => m.col,
    }
}

fn across(m: &DrawingMarker, axis: Axis) -> u32 {
    match axis {
        Axis::Row => m.col,
        Axis::Col => m.row,
    }
}

fn with_along(m: &DrawingMarker, axis: Axis, index: u32, offset: i64) -> DrawingMarker {
    let mut next = m.clone();
    match axis {
        Axis::Row => {
            next.row = index;
            next.row_offset = offset;
        }
        Axis::Col => {
            next.col = index;
            next.col_offset = offset;
        }
    }
    next
}

fn offset_along(m: &DrawingMarker, axis: Axis) -> i64 {
    match axis {
        Axis::Row => m.row_offset,
        Axis::Col => m.col_offset,
    }
}

/// A marker after the shift: cells at or after the insert point move, a marker inside deleted cells collapses to
/// the start of the deletion.
fn shift_marker(m: &DrawingMarker, shift: &AxisShift) -> DrawingMarker {
    let index = along(m, shift.axis);
    let offset = offset_along(m, shift.axis);
    let at = shift.at;
    if shift.count > 0 {
        if index >= at {
            let moved = index
                .saturating_add(shift.count as u32)
                .min(axis_max(shift.axis));
            return with_along(m, shift.axis, moved, offset);
        }
        return m.clone();
    }
    let n = shift.count.unsigned_abs();
    let last = at + n - 1;
    if index < at {
        m.clone()
    } else if index <= last {
        with_along(m, shift.axis, at, 0)
    } else {
        with_along(m, shift.axis, index - n, offset)
    }
}

/// `m` moved by the same number of cells as `from_old` -> `from_new` (a `oneCell` anchor keeps its size).
fn follow(
    m: &DrawingMarker,
    axis: Axis,
    from_old: &DrawingMarker,
    from_new: &DrawingMarker,
) -> DrawingMarker {
    let delta = i64::from(along(from_new, axis)) - i64::from(along(from_old, axis));
    let moved = (i64::from(along(m, axis)) + delta).clamp(0, i64::from(axis_max(axis)));
    with_along(m, axis, moved as u32, offset_along(m, axis))
}

fn refuse_anchor(shift: &AxisShift) -> EditError {
    EditError::refused(
        SHIFT_ANCHOR_UNSUPPORTED,
        format!(
            "You can't {} cells here: a chart sits across the edge of the cells that would move. Move or resize the chart first.",
            verb(shift.count)
        ),
    )
}

/// The anchor after `shift`. For Insert / Delete Cells `band` is the span across the axis the shift moves; an anchor
/// partly inside it (and reaching the moved cells) cannot follow and is refused.
pub fn shift_anchor(
    anchor: &DrawingAnchor,
    shift: &AxisShift,
    band: Option<(u32, u32)>,
) -> Result<DrawingAnchor, EditError> {
    if anchor.edit_as == EditAs::Absolute {
        return Ok(anchor.clone());
    }
    if anchor.edit_as == EditAs::Unrecognised {
        return Err(EditError::refused(
            SHIFT_ANCHOR_UNSUPPORTED,
            "You can't change these rows or columns here: a chart's `editAs` setting is not one this editor knows, so it cannot tell whether the chart moves with the cells.",
        ));
    }
    let to_ref = anchor.to.as_ref().unwrap_or(&anchor.from);
    let axis = shift.axis;
    if along(&anchor.from, axis).max(along(to_ref, axis)) < shift.at {
        return Ok(anchor.clone());
    }
    if let Some((b0, b1)) = band {
        let (x0, x1) = (
            across(&anchor.from, axis).min(across(to_ref, axis)),
            across(&anchor.from, axis).max(across(to_ref, axis)),
        );
        if x1 < b0 || x0 > b1 {
            return Ok(anchor.clone());
        }
        if x0 < b0 || x1 > b1 {
            return Err(refuse_anchor(shift));
        }
    }
    let from = shift_marker(&anchor.from, shift);
    let to = anchor.to.as_ref().map(|t| match anchor.edit_as {
        EditAs::OneCell => follow(t, axis, &anchor.from, &from),
        _ => shift_marker(t, shift),
    });
    Ok(DrawingAnchor {
        from,
        to,
        ext: anchor.ext,
        edit_as: anchor.edit_as,
    })
}

/// The name a sheet had when the file was opened: chart parts keep the names they were read with, and a rename is
/// applied to them only when saving.
pub(crate) fn name_at_open(host: &XlsxHost, index: usize) -> String {
    let sheet = &host.sheets[index];
    if sheet.part_name.is_none() {
        return sheet.name.clone();
    }
    let mut name = sheet.name.clone();
    for (old, new) in host.sheet_renames.iter().rev() {
        if name.eq_ignore_ascii_case(new) {
            name = old.clone();
        }
    }
    name
}

fn unsupported_formula(formula: &str, why: &str, shift: &AxisShift) -> EditError {
    EditError::refused(
        SHIFT_REF_UNSUPPORTED,
        format!(
            "You can't {} {} here: a chart refers to the cells with `{formula}`, which {why}. Delete the chart or edit its data first.",
            verb(shift.count),
            if shift.axis == Axis::Row { "rows" } else { "columns" },
        ),
    )
}

/// One chart formula after the shift; `Ok(None)` when it does not change.
fn shift_chart_formula(
    formula: &str,
    spec: &ShiftSpec,
    shift: &AxisShift,
    band: Option<(i32, i32)>,
    area: Option<&CellRange>,
) -> Result<Option<String>, EditError> {
    if formula.trim().is_empty() {
        return Ok(None);
    }
    let tokens = tokenize(formula).map_err(|_| {
        unsupported_formula(formula, "is not a formula this editor can read", shift)
    })?;
    for token in &tokens {
        match token.kind {
            TokenKind::Ref => {
                let Some(prefix) = &token.prefix else {
                    return Err(unsupported_formula(
                        formula,
                        "has a reference without a sheet name",
                        shift,
                    ));
                };
                if prefix.sheet2.is_some() {
                    return Err(unsupported_formula(formula, "spans several sheets", shift));
                }
                // `Sheet!#REF!` is what an earlier delete left behind: nothing to move.
                let lost = token.reference.is_none() && token.text.ends_with("#REF!");
                if !lost
                    && token.reference.is_none_or(|r| {
                        !matches!(
                            r.kind,
                            RefKind::Cell | RefKind::Area | RefKind::Rows | RefKind::Cols
                        )
                    })
                {
                    return Err(unsupported_formula(
                        formula,
                        "has an unreadable reference",
                        shift,
                    ));
                }
            }
            TokenKind::Error
            | TokenKind::Ws
            | TokenKind::Comma
            | TokenKind::Open
            | TokenKind::Close => {}
            TokenKind::Op if token.text == ":" => {}
            _ => {
                return Err(unsupported_formula(
                    formula,
                    "is not a plain list of cell references",
                    shift,
                ))
            }
        }
    }
    if let (Some(b), Some(area)) = (band, area) {
        if formula_straddles(formula, "", &spec.sheet, shift.axis, b, area) {
            return Err(unsupported_formula(
                formula,
                "reaches past the cells being moved, so it could not follow them",
                shift,
            ));
        }
    }
    let next = shift_formula_in(formula, "", spec, band);
    Ok((next != formula).then_some(next))
}

/// `&amp;`-style escapes of element text back to characters. `None` for an entity this does not know.
pub(crate) fn xml_unescape(text: &str) -> Option<String> {
    if !text.contains('&') {
        return Some(text.to_owned());
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let end = tail.find(';')?;
        out.push(match &tail[1..end] {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            num => {
                let code = num.strip_prefix("#x").map_or_else(
                    || num.strip_prefix('#').and_then(|d| d.parse::<u32>().ok()),
                    |h| u32::from_str_radix(h, 16).ok(),
                )?;
                char::from_u32(code)?
            }
        });
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// Local name of the tag that starts at `s[at..]` (`<c:f>` -> `f`), whether it is a closing tag, and where it ends.
pub(crate) fn tag_at(s: &str, at: usize) -> Option<(&str, bool, usize)> {
    let rest = s.get(at + 1..)?;
    let closing = rest.starts_with('/');
    let body = if closing { &rest[1..] } else { rest };
    if body.starts_with(['?', '!']) {
        return None;
    }
    let name_end = body.find(|c: char| c.is_whitespace() || c == '>' || c == '/')?;
    let name = &body[..name_end];
    let local = name.rsplit(':').next().unwrap_or(name);
    let gt = s[at..].find('>')? + at;
    Some((local, closing, gt))
}

/// Spans `(start, end)` of the text of every `f` element (`<c:f>…</c:f>`) in a chart part.
pub(crate) fn formula_spans(xml: &str) -> Result<Vec<(usize, usize)>, EditError> {
    let mut spans = Vec::new();
    let mut at = 0;
    while let Some(i) = xml[at..].find('<') {
        let open = at + i;
        let Some((local, closing, gt)) = tag_at(xml, open) else {
            at = open + 1;
            continue;
        };
        if local == "f" && !closing && !xml[open..gt].ends_with('/') {
            let end = xml[gt + 1..].find('<').map(|e| e + gt + 1).ok_or_else(|| {
                EditError::refused(SHIFT_REF_UNSUPPORTED, "A chart part is not well-formed.")
            })?;
            spans.push((gt + 1, end));
            at = end;
        } else {
            at = gt + 1;
        }
    }
    Ok(spans)
}

/// A chart part's `c:f` formulas after `shift`; `Ok(None)` when none of them change.
pub fn shift_chart_xml(
    xml: &str,
    spec: &ShiftSpec,
    shift: &AxisShift,
    band: Option<(i32, i32)>,
    area: Option<&CellRange>,
) -> Result<Option<String>, EditError> {
    let mut out = String::new();
    let mut copied = 0;
    for (start, end) in formula_spans(xml)? {
        let raw = &xml[start..end];
        let text = xml_unescape(raw).ok_or_else(|| {
            unsupported_formula(raw, "has an escape this editor cannot read", shift)
        })?;
        if let Some(next) = shift_chart_formula(&text, spec, shift, band, area)? {
            out.push_str(&xml[copied..start]);
            out.push_str(&escape_text(&next));
            copied = end;
        }
    }
    if copied == 0 {
        return Ok(None);
    }
    out.push_str(&xml[copied..]);
    Ok(Some(out))
}

/// A chart part's `c:f` formulas through `rewrite`; `Ok(None)` when none of them change (a cut-paste follows the
/// cells with it, see `move_cells`).
pub(crate) fn rewrite_chart_xml(
    xml: &str,
    rewrite: &dyn Fn(&str) -> String,
) -> Result<Option<String>, EditError> {
    let mut out = String::new();
    let mut copied = 0;
    for (start, end) in formula_spans(xml)? {
        let raw = &xml[start..end];
        let text = xml_unescape(raw).ok_or_else(|| {
            EditError::refused(
                SHIFT_REF_UNSUPPORTED,
                format!("A chart formula (`{raw}`) has an escape this editor cannot read."),
            )
        })?;
        let next = rewrite(&text);
        if next != text {
            out.push_str(&xml[copied..start]);
            out.push_str(&escape_text(&next));
            copied = end;
        }
    }
    if copied == 0 {
        return Ok(None);
    }
    out.push_str(&xml[copied..]);
    Ok(Some(out))
}

/// The cells an Insert / Delete Cells can move: the band from the shift point to the edge of the sheet.
fn affected_area(shift: &AxisShift, band: (u32, u32)) -> CellRange {
    use crate::model::CellAddress;
    let (r0, r1, c0, c1) = match shift.axis {
        Axis::Row => (shift.at, MAX_ROW, band.0, band.1),
        Axis::Col => (band.0, band.1, shift.at, MAX_COL),
    };
    CellRange {
        start: CellAddress { row: r0, col: c0 },
        end: CellAddress { row: r1, col: c1 },
    }
}

/// What a shift does to every chart, worked out before anything changes.
#[derive(Debug, Default)]
pub struct ChartShiftPlan {
    session: Vec<(usize, InsertedChart)>,
    /// `(sheet index, drawing index, chart part text, anchor)` of loaded charts that change.
    loaded: Vec<(usize, usize, Option<String>, Option<DrawingAnchor>)>,
    /// Slicers whose box moves, by their place in the host's list.
    slicers: Vec<(usize, DrawingAnchor)>,
    /// `(drawing index, anchor)` of the pictures and shapes that move, all on one sheet.
    pictures: Vec<(usize, DrawingAnchor)>,
    pictures_on: usize,
}

fn is_session(part_name: &str) -> bool {
    part_name.starts_with(SESSION_PART_PREFIX)
}

/// Work out what `banded` does to every chart in the workbook, or why it must be refused. Changes nothing.
pub fn plan_shift(
    host: &XlsxHost,
    sheet_index: u32,
    banded: &BandedShift,
) -> Result<ChartShiftPlan, EditError> {
    let shift = &banded.shift;
    let target = sheet_index as usize;
    let no_chart_sheet = |name: &str, what: &str| {
        EditError::refused(
            SHIFT_REF_UNSUPPORTED,
            format!(
                "You can't {} {} here: {what} ({name}) refers to cells this editor does not read, so it would be left out of step. Remove it first.",
                verb(shift.count),
                if shift.axis == Axis::Row { "rows" } else { "columns" },
            ),
        )
    };
    for sheet in &host.sheets {
        if sheet
            .part_name
            .as_deref()
            .is_some_and(|p| p.starts_with("xl/chartsheets/"))
        {
            return Err(no_chart_sheet(&sheet.name, "the chart sheet"));
        }
        for drawing in &sheet.drawings {
            if let DrawingObject::Unsupported { description, .. } = drawing {
                if description.starts_with("chart (newer type)") {
                    return Err(no_chart_sheet(&sheet.name, "a chart of a newer type"));
                }
            }
        }
    }
    let spec = ShiftSpec {
        sheet: name_at_open(host, target),
        axis: shift.axis,
        at: shift.at as i32,
        count: shift.count,
    };
    let band_i = banded.band.map(|(a, b)| (a as i32, b as i32));
    let area = banded.band.map(|b| affected_area(shift, b));
    let mut plan = ChartShiftPlan {
        pictures_on: target,
        ..ChartShiftPlan::default()
    };
    for (si, sheet) in host.sheets.iter().enumerate() {
        for (di, drawing) in sheet.drawings.iter().enumerate() {
            let DrawingObject::Chart {
                part_name,
                chart_xml,
                anchor,
                ..
            } = drawing
            else {
                // A picture that can't follow (cells moved under a part of it) stays where it is; it reads no cell.
                if si == target && !matches!(drawing, DrawingObject::Slicer(_)) {
                    let next = shift_anchor(drawing.anchor(), shift, banded.band).ok();
                    if let Some(next) = next.filter(|n| n != drawing.anchor()) {
                        plan.pictures.push((di, next));
                    }
                }
                continue;
            };
            if is_session(part_name) {
                continue;
            }
            let xml = shift_chart_xml(chart_xml, &spec, shift, band_i, area.as_ref())?;
            let moved = if si == target {
                let next = shift_anchor(anchor, shift, banded.band)?;
                (next != *anchor).then_some(next)
            } else {
                None
            };
            if xml.is_some() || moved.is_some() {
                plan.loaded.push((si, di, xml, moved));
            }
        }
    }
    let sheet_id = host.sheets[target].sheet_id;
    for (i, slicer) in host.slicers.list.iter().enumerate() {
        if slicer.sheet_id == sheet_id {
            let next = shift_anchor(&slicer.anchor, shift, banded.band)?;
            if next != slicer.anchor {
                plan.slicers.push((i, next));
            }
        }
    }
    for (ci, chart) in host.charts.iter().enumerate() {
        let next = chart.shifted(sheet_id, shift, banded.band)?;
        if next != *chart {
            plan.session.push((ci, next));
        }
    }
    Ok(plan)
}

/// What a block move does to every chart: the series formulas of loaded charts through `rewrite`, and the charts
/// made this session through `session`. Worked out before anything changes.
pub(crate) fn plan_move(
    host: &XlsxHost,
    rewrite: &dyn Fn(&str) -> String,
    session: &dyn Fn(&InsertedChart) -> Result<InsertedChart, EditError>,
) -> Result<ChartShiftPlan, EditError> {
    let mut plan = ChartShiftPlan::default();
    for (si, sheet) in host.sheets.iter().enumerate() {
        for (di, drawing) in sheet.drawings.iter().enumerate() {
            let DrawingObject::Chart {
                part_name,
                chart_xml,
                ..
            } = drawing
            else {
                continue;
            };
            if is_session(part_name) {
                continue;
            }
            if let Some(xml) = rewrite_chart_xml(chart_xml, rewrite)? {
                plan.loaded.push((si, di, Some(xml), None));
            }
        }
    }
    for (ci, chart) in host.charts.iter().enumerate() {
        let next = session(chart)?;
        if next != *chart {
            plan.session.push((ci, next));
        }
    }
    Ok(plan)
}

impl ChartShiftPlan {
    /// Make the planned changes; the sheets they touch are marked changed so save writes them.
    pub fn apply(self, host: &mut XlsxHost) {
        for (si, di, xml, anchor) in self.loaded {
            if let DrawingObject::Chart {
                chart_xml,
                anchor: slot,
                ..
            } = &mut host.sheets[si].drawings[di]
            {
                if let Some(xml) = xml {
                    *chart_xml = xml;
                }
                if let Some(anchor) = anchor {
                    *slot = anchor;
                }
            }
            host.dirty_sheets.insert(si as u32);
        }
        for (ci, chart) in self.session {
            if let Some(si) = host.sheet_index_by_id(chart.sheet_id) {
                host.dirty_sheets.insert(si as u32);
            }
            host.charts[ci] = chart;
        }
        for (i, anchor) in self.slicers {
            host.slicers.list[i].anchor = anchor;
        }
        for (di, anchor) in self.pictures {
            let drawing = &mut host.sheets[self.pictures_on].drawings[di];
            if let Some(slot) = drawing.picture_box_mut() {
                *slot = anchor;
            }
        }
        host.refresh_charts();
        host.refresh_slicers();
    }
}

// ---- saving: the carried drawing part's chart anchors follow the recorded shifts ----

fn parse_i64(text: &str, what: &str) -> Result<i64, String> {
    text.trim()
        .parse::<i64>()
        .map_err(|_| format!("drawing anchor {what} `{text}` is not a whole number"))
}

/// `(start, end)` of the text of the first child element named `local` inside `s`.
fn child_text(s: &str, local: &str) -> Option<(usize, usize)> {
    let mut at = 0;
    while let Some(i) = s[at..].find('<') {
        let open = at + i;
        let Some((name, closing, gt)) = tag_at(s, open) else {
            at = open + 1;
            continue;
        };
        if name == local && !closing && !s[open..gt].ends_with('/') {
            let end = s[gt + 1..].find('<')? + gt + 1;
            return Some((gt + 1, end));
        }
        at = gt + 1;
    }
    None
}

/// The element `local` (`from` / `to`) inside `chunk`: `(start, end)` of its inner text.
fn element_inner(chunk: &str, local: &str) -> Option<(usize, usize)> {
    let mut at = 0;
    while let Some(i) = chunk[at..].find('<') {
        let open = at + i;
        let Some((name, closing, gt)) = tag_at(chunk, open) else {
            at = open + 1;
            continue;
        };
        if name == local && !closing {
            let mut j = gt + 1;
            while let Some(k) = chunk[j..].find('<') {
                let close = j + k;
                if let Some((n2, true, _)) = tag_at(chunk, close) {
                    if n2 == local {
                        return Some((gt + 1, close));
                    }
                }
                j = close + 1;
            }
            return None;
        }
        at = gt + 1;
    }
    None
}

struct MarkerSpans {
    col: (usize, usize),
    col_off: (usize, usize),
    row: (usize, usize),
    row_off: (usize, usize),
}

fn read_marker(chunk: &str, local: &str) -> Result<Option<(DrawingMarker, MarkerSpans)>, String> {
    let Some((s, e)) = element_inner(chunk, local) else {
        return Ok(None);
    };
    let inner = &chunk[s..e];
    let find = |name: &str| {
        child_text(inner, name)
            .map(|(a, b)| (a + s, b + s))
            .ok_or_else(|| format!("drawing anchor `{local}` has no `{name}`"))
    };
    let spans = MarkerSpans {
        col: find("col")?,
        col_off: find("colOff")?,
        row: find("row")?,
        row_off: find("rowOff")?,
    };
    let num = |span: (usize, usize), what: &str| parse_i64(&chunk[span.0..span.1], what);
    let marker = DrawingMarker {
        row: u32::try_from(num(spans.row, "row")?).map_err(|_| "drawing anchor row is negative")?,
        col: u32::try_from(num(spans.col, "col")?).map_err(|_| "drawing anchor col is negative")?,
        row_offset: num(spans.row_off, "rowOff")?,
        col_offset: num(spans.col_off, "colOff")?,
    };
    Ok(Some((marker, spans)))
}

fn edit_as_of(chunk: &str) -> EditAs {
    let open = &chunk[..chunk.find('>').unwrap_or(chunk.len())];
    // An absent `editAs` is `twoCell` (ECMA-376 ST_EditAs default); a present but unknown value is kept as such.
    open.find("editAs=\"").map_or_else(EditAs::default, |i| {
        let rest = &open[i + 8..];
        rest.find('"')
            .and_then(|e| EditAs::parse(&rest[..e]))
            .unwrap_or(EditAs::Unrecognised)
    })
}

pub(crate) fn shift_anchor_chunk(
    chunk: &str,
    one_cell: bool,
    shifts: &[BandedShift],
) -> Result<Option<String>, String> {
    if tag_at(chunk, 0).is_some_and(|(name, _, _)| name == "absoluteAnchor") {
        return Ok(None);
    }
    let Some((from, from_spans)) = read_marker(chunk, "from")? else {
        return Err("a chart anchor has no `from` marker".into());
    };
    let to = read_marker(chunk, "to")?;
    let mut anchor = DrawingAnchor {
        from,
        to: to.as_ref().map(|(m, _)| m.clone()),
        ext: None,
        edit_as: if one_cell {
            EditAs::OneCell
        } else {
            edit_as_of(chunk)
        },
    };
    let original = anchor.clone();
    for banded in shifts {
        anchor = shift_anchor(&anchor, &banded.shift, banded.band).map_err(|e| e.to_string())?;
    }
    if anchor == original {
        return Ok(None);
    }
    let mut edits: Vec<((usize, usize), String)> = vec![
        (from_spans.col, anchor.from.col.to_string()),
        (from_spans.col_off, anchor.from.col_offset.to_string()),
        (from_spans.row, anchor.from.row.to_string()),
        (from_spans.row_off, anchor.from.row_offset.to_string()),
    ];
    if let (Some((_, spans)), Some(m)) = (&to, &anchor.to) {
        edits.push((spans.col, m.col.to_string()));
        edits.push((spans.col_off, m.col_offset.to_string()));
        edits.push((spans.row, m.row.to_string()));
        edits.push((spans.row_off, m.row_offset.to_string()));
    }
    edits.sort_by_key(|(span, _)| std::cmp::Reverse(span.0));
    let mut out = chunk.to_owned();
    for ((s, e), text) in edits {
        out.replace_range(s..e, &text);
    }
    Ok(Some(out))
}

/// A drawing part's anchors after `shifts` (in order); `Ok(None)` when none moves.
pub fn shift_drawing_xml(xml: &str, shifts: &[BandedShift]) -> Result<Option<String>, String> {
    if shifts.is_empty() {
        return Ok(None);
    }
    map_anchors(xml, |chunk, one| settle_anchor_chunk(chunk, one, shifts))
}

/// [`shift_anchor_chunk`] of a chart, a slicer, a picture or a shape. The last two stay when they can't follow, as they
/// do on the sheet.
pub(crate) fn settle_anchor_chunk(
    chunk: &str,
    one_cell: bool,
    shifts: &[BandedShift],
) -> Result<Option<String>, String> {
    let data = chunk.contains(CHART_URI) || chunk.contains(crate::slicer::NS_DRAWING_SLICER);
    let mut out: Option<String> = None;
    for shift in shifts {
        let now = out.as_deref().unwrap_or(chunk);
        match shift_anchor_chunk(now, one_cell, std::slice::from_ref(shift)) {
            Ok(next) => out = next.or(out),
            Err(e) if data => return Err(e),
            Err(_) => {}
        }
    }
    Ok(out)
}

/// `chunk` (a chart's anchor) with `anchor` in place of where it was, in the form Excel has for it.
pub(crate) fn anchored_chunk(chunk: &str, anchor: &DrawingAnchor) -> Result<String, String> {
    let bad = || "a chart anchor is unreadable".to_owned();
    let (_, _, gt) = tag_at(chunk, 0).ok_or_else(bad)?;
    let name = chunk[1..gt]
        .split(|c: char| c.is_whitespace())
        .next()
        .unwrap_or_default();
    let p = name.rfind(':').map_or("", |i| &name[..=i]);
    let mut attrs = chunk[1 + name.len()..gt].to_owned();
    if let Some(at) = attrs.find(" editAs=\"") {
        let end = attrs[at + 9..].find('"').ok_or_else(bad)? + at + 10;
        attrs.replace_range(at..end, "");
    }
    // What follows the old markers: the chart itself, and the client data.
    let mut at = gt + 1;
    while let Some(open) = chunk[at..].find('<').map(|i| at + i) {
        let (local, closing, end) = tag_at(chunk, open).ok_or_else(bad)?;
        if closing || !matches!(local, "from" | "to" | "pos" | "ext") {
            at = open;
            break;
        }
        if chunk[open..end].ends_with('/') {
            at = end + 1;
            continue;
        }
        let close = format!("</{p}{local}>");
        at = chunk[end..].find(&close).ok_or_else(bad)? + end + close.len();
    }
    let body = &chunk[at..chunk.rfind("</").ok_or_else(bad)?];
    let marker = |tag: &str, m: &DrawingMarker| {
        format!(
            "<{p}{tag}><{p}col>{}</{p}col><{p}colOff>{}</{p}colOff><{p}row>{}</{p}row><{p}rowOff>{}</{p}rowOff></{p}{tag}>",
            m.col, m.col_offset, m.row, m.row_offset
        )
    };
    let ext = anchor.ext.unwrap_or_default();
    let ext = format!("<{p}ext cx=\"{}\" cy=\"{}\"/>", ext.0, ext.1);
    let (tag, attr, place) = match (&anchor.to, anchor.edit_as) {
        (Some(to), how) => (
            "twoCellAnchor",
            match how {
                EditAs::OneCell => " editAs=\"oneCell\"",
                EditAs::Absolute => " editAs=\"absolute\"",
                _ => "",
            },
            marker("from", &anchor.from) + &marker("to", to),
        ),
        (None, EditAs::Absolute) => (
            "absoluteAnchor",
            "",
            format!(
                "<{p}pos x=\"{}\" y=\"{}\"/>{ext}",
                anchor.from.col_offset, anchor.from.row_offset
            ),
        ),
        (None, _) => ("oneCellAnchor", "", marker("from", &anchor.from) + &ext),
    };
    Ok(format!("<{p}{tag}{attrs}{attr}>{place}{body}</{p}{tag}>"))
}

/// `xml` with every anchor passed through `each` (its text, and whether it is a one-cell anchor), which gives
/// the text to put there, or `None` to leave it. `Ok(None)` when all stay.
pub(crate) fn map_anchors(
    xml: &str,
    mut each: impl FnMut(&str, bool) -> Result<Option<String>, String>,
) -> Result<Option<String>, String> {
    let mut out = String::with_capacity(xml.len());
    let mut copied = 0;
    let mut at = 0;
    while let Some(i) = xml[at..].find('<') {
        let open = at + i;
        let Some((local, closing, gt)) = tag_at(xml, open) else {
            at = open + 1;
            continue;
        };
        let one = local == "oneCellAnchor";
        if closing
            || !(one || matches!(local, "twoCellAnchor" | "absoluteAnchor"))
            || xml[open..gt].ends_with('/')
        {
            at = gt + 1;
            continue;
        }
        let mut close = None;
        let mut j = gt + 1;
        while let Some(k) = xml[j..].find('<') {
            let c = j + k;
            if let Some((n2, true, cgt)) = tag_at(xml, c) {
                if n2 == local {
                    close = Some(cgt + 1);
                    break;
                }
            }
            j = c + 1;
        }
        let end = close.ok_or("a drawing anchor is not closed")?;
        let chunk = &xml[open..end];
        if let Some(next) = each(chunk, one)? {
            out.push_str(&xml[copied..open]);
            out.push_str(&next);
            copied = end;
        }
        at = end;
    }
    if copied == 0 {
        return Ok(None);
    }
    out.push_str(&xml[copied..]);
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::format_range;
    use crate::edit::chart::ChartRef;
    use crate::editor::{EditorSession, SelectionTarget};
    use nitro_xml_opc::opc::{relationship_types as rt, Package};
    use serde_json::json;
    use std::path::Path;

    fn fixture(rel: &str) -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures")
            .join(rel);
        std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    const FEATURES: &str = "upstream/xlsx/2ad922a2a025_excel-features.xlsx";

    fn undo(s: &mut EditorSession) {
        s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
            .expect("undo");
    }

    /// A column chart over AE51:AG53 (header row, label column, two series) of cells_1k's first sheet.
    fn session_chart() -> EditorSession {
        let mut s = EditorSession::open(&fixture("generated/xlsx/cells_1k.xlsx")).expect("open");
        let rows = [
            ["Region", "Q1", "Q2"],
            ["North", "5", "7"],
            ["South", "9", "4"],
        ];
        for (r, row) in rows.iter().enumerate() {
            for (c, text) in row.iter().enumerate() {
                s.apply_raw(
                    "setCellInput",
                    json!({ "sheet": 0, "row": 50 + r, "col": 30 + c, "text": text }),
                )
                .expect("cell");
            }
        }
        s.apply_raw(
            "insertChart",
            json!({ "sheet": 0, "range": "AE51:AG53", "kind": "column" }),
        )
        .expect("chart");
        s
    }

    /// `(name, values)` of each series as A1 text (`#REF!` once lost) plus the category range.
    fn refs(s: &EditorSession) -> (Vec<(String, String)>, String) {
        let text = |r: &Option<ChartRef>| match r {
            None => "-".to_owned(),
            Some(ChartRef::At(range)) => format_range(range),
            Some(ChartRef::On(..)) => "another sheet".to_owned(),
            Some(ChartRef::Lost) => "#REF!".to_owned(),
        };
        let chart = &s.host().charts[0];
        let series = chart
            .series
            .iter()
            .map(|x| (text(&x.name), text(&Some(x.values.clone()))))
            .collect();
        (series, text(&chart.cat))
    }

    fn apply(s: &mut EditorSession, op: &str, at: u32, count: u32) -> Result<(), String> {
        s.apply_raw(op, json!({ "sheet": 0, "at": at, "count": count }))
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    #[test]
    fn catches_chart_ranges_that_do_not_move_grow_shrink_or_become_ref_like_excel() {
        // Catches: a chart series range that stays put when rows or columns are inserted or deleted, one that does not
        // expand for an insert inside it or shrink for a partial delete, a fully deleted range that drops its series
        // instead of turning into #REF!, and a header cell that is not tracked apart from the data under it.
        let before = refs(&session_chart());
        assert_eq!(before.0[0], ("AF51".into(), "AF52:AF53".into()));
        assert_eq!(before.1, "AE52:AE53");
        let case = |op: &str, at: u32, count: u32| {
            let mut s = session_chart();
            apply(&mut s, op, at, count).expect(op);
            refs(&s)
        };
        // Insert before, inside, at the first data row (the header stays), at the first header row, and after.
        assert_eq!(
            case("insertRows", 10, 2).0[0],
            ("AF53".into(), "AF54:AF55".into())
        );
        assert_eq!(
            case("insertRows", 52, 1).0[0],
            ("AF51".into(), "AF52:AF54".into())
        );
        assert_eq!(
            case("insertRows", 51, 1).0[0],
            ("AF51".into(), "AF53:AF54".into())
        );
        assert_eq!(
            case("insertRows", 50, 1).0[0],
            ("AF52".into(), "AF53:AF54".into())
        );
        assert_eq!(
            case("insertRows", 53, 5).0[0],
            ("AF51".into(), "AF52:AF53".into())
        );
        assert_eq!(case("insertRows", 500, 5), before);
        // Delete before, inside (shrinks), across the end (shrinks), over the data (#REF!, series kept), after.
        assert_eq!(
            case("deleteRows", 10, 2).0[0],
            ("AF49".into(), "AF50:AF51".into())
        );
        assert_eq!(
            case("deleteRows", 52, 1).0[0],
            ("AF51".into(), "AF52".into())
        );
        assert_eq!(
            case("deleteRows", 52, 40).0[0],
            ("AF51".into(), "AF52".into())
        );
        let lost = case("deleteRows", 51, 2);
        assert_eq!(lost.0.len(), 2, "a series whose values were deleted stays");
        assert_eq!(lost.0[0], ("AF51".into(), "#REF!".into()));
        assert_eq!(lost.1, "#REF!");
        assert_eq!(
            case("deleteRows", 50, 1).0[0],
            ("#REF!".into(), "AF51:AF52".into())
        );
        assert_eq!(case("deleteRows", 60, 1), before);
        // Columns: an insert between the series moves only what is right of it; deleting a series column loses it.
        let cols = case("insertColumns", 32, 1);
        assert_eq!(cols.0[0].1, "AF52:AF53");
        assert_eq!(cols.0[1].1, "AH52:AH53");
        assert_eq!(
            case("deleteColumns", 31, 1).0[0],
            ("#REF!".into(), "#REF!".into())
        );
    }

    #[test]
    fn catches_chart_ref_shift_that_is_not_one_exact_undo_step() {
        // Catches: a row insert that rewrites a chart's references without undo restoring the references, the
        // anchor, and the painted drawing exactly (or leaving the chart painted from the shifted data).
        let mut s = session_chart();
        let (before, anchor, painted) = {
            let h = s.host();
            (
                refs(&s),
                h.charts[0].anchor.clone(),
                h.sheets[0].drawings.clone(),
            )
        };
        apply(&mut s, "deleteRows", 51, 2).expect("delete");
        assert_ne!(refs(&s), before);
        undo(&mut s);
        assert_eq!(refs(&s), before);
        assert_eq!(s.host().charts[0].anchor, anchor);
        assert_eq!(s.host().sheets[0].drawings, painted);
        apply(&mut s, "insertColumns", 0, 3).expect("insert");
        assert_ne!(s.host().charts[0].anchor, anchor);
        undo(&mut s);
        assert_eq!(s.host().charts[0].anchor, anchor);
    }

    fn marker(row: u32, col: u32, row_offset: i64) -> DrawingMarker {
        DrawingMarker {
            row,
            col,
            row_offset,
            col_offset: 0,
        }
    }

    fn two_cell(edit_as: EditAs) -> DrawingAnchor {
        DrawingAnchor {
            from: marker(4, 1, 10),
            to: Some(marker(9, 5, 20)),
            ext: None,
            edit_as,
        }
    }

    fn rows(at: u32, count: i32) -> AxisShift {
        AxisShift {
            axis: Axis::Row,
            at,
            count,
        }
    }

    #[test]
    fn catches_anchor_that_ignores_edit_as_or_collapses_wrongly_on_delete() {
        // Catches: an anchor that moves with rows although editAs is absolute, that resizes although it is oneCell,
        // that does not stretch for an insert inside it under twoCell, or whose corner inside deleted rows does not
        // collapse to the start of the deletion.
        let rows_of = |a: DrawingAnchor| (a.from.row, a.to.map(|t| t.row));
        let moved = |edit_as, shift: AxisShift| {
            rows_of(shift_anchor(&two_cell(edit_as), &shift, None).expect("anchor"))
        };
        assert_eq!(moved(EditAs::TwoCell, rows(2, 3)), (7, Some(12)));
        assert_eq!(
            moved(EditAs::TwoCell, rows(6, 3)),
            (4, Some(12)),
            "inside: grows"
        );
        assert_eq!(moved(EditAs::TwoCell, rows(20, 3)), (4, Some(9)));
        assert_eq!(
            moved(EditAs::OneCell, rows(6, 3)),
            (4, Some(9)),
            "oneCell keeps its size"
        );
        assert_eq!(moved(EditAs::OneCell, rows(2, 3)), (7, Some(12)));
        assert_eq!(moved(EditAs::Absolute, rows(2, 3)), (4, Some(9)));
        assert_eq!(
            moved(EditAs::TwoCell, rows(5, -2)),
            (4, Some(7)),
            "inside: shrinks"
        );
        let top = shift_anchor(&two_cell(EditAs::TwoCell), &rows(3, -3), None).expect("anchor");
        assert_eq!(
            (top.from.row, top.from.row_offset),
            (3, 0),
            "corner in deleted rows collapses"
        );
        assert_eq!(top.to.expect("to").row, 6);
        let all = shift_anchor(&two_cell(EditAs::TwoCell), &rows(0, -20), None).expect("anchor");
        assert_eq!((all.from.row, all.to.expect("to").row), (0, 0));
        // Insert / Delete Cells: an anchor across the band's edge cannot follow.
        let band = Some((2, 3));
        let err =
            shift_anchor(&two_cell(EditAs::TwoCell), &rows(0, 2), band).expect_err("straddles");
        assert!(err.to_string().contains(SHIFT_ANCHOR_UNSUPPORTED), "{err}");
        let inside = DrawingAnchor {
            from: marker(4, 2, 0),
            to: Some(marker(9, 3, 0)),
            ext: None,
            edit_as: EditAs::TwoCell,
        };
        assert_eq!(
            shift_anchor(&inside, &rows(0, 2), band)
                .expect("in band")
                .from
                .row,
            6
        );
        let outside = shift_anchor(&two_cell(EditAs::TwoCell), &rows(0, 2), Some((8, 9)));
        assert_eq!(outside.expect("outside band"), two_cell(EditAs::TwoCell));
    }

    fn formulas_of(xml: &str) -> Vec<String> {
        formula_spans(xml)
            .expect("spans")
            .into_iter()
            .map(|(a, b)| xml[a..b].to_owned())
            .collect()
    }

    fn insert_in(
        s: &mut EditorSession,
        sheet: u32,
        op: &str,
        at: u32,
        count: u32,
    ) -> Result<(), String> {
        s.apply_raw(op, json!({ "sheet": sheet, "at": at, "count": count }))
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn loaded_chart(s: &EditorSession, sheet: usize) -> (String, DrawingAnchor) {
        s.host().sheets[sheet]
            .drawings
            .iter()
            .find_map(|d| match d {
                DrawingObject::Chart {
                    chart_xml, anchor, ..
                } => Some((chart_xml.clone(), anchor.clone())),
                _ => None,
            })
            .expect("a loaded chart")
    }

    #[test]
    fn catches_loaded_chart_formulas_and_anchor_left_stale_or_rewritten_for_the_wrong_sheet() {
        // Catches: a chart read from the file keeping `Second!$A$2:$A$5` after rows are inserted above it, a chart on
        // one sheet not following a shift of the sheet its data is on (cross-sheet), a shift of an unrelated sheet
        // touching it, undo that leaves the rewritten part, and a fully deleted range that is dropped.
        let bytes = fixture(FEATURES);
        let mut s = EditorSession::open(&bytes).expect("open");
        let (xml0, anchor0) = loaded_chart(&s, 1);
        assert!(formulas_of(&xml0).contains(&"Second!$A$2:$A$5".to_owned()));
        // The shifted sheet is not the one the chart reads: nothing changes.
        insert_in(&mut s, 0, "insertRows", 0, 3).expect("insert on Main");
        assert_eq!(loaded_chart(&s, 1), (xml0.clone(), anchor0.clone()));
        undo(&mut s);
        // The chart sits on `Second` and reads `Second`: inside the range it grows, the anchor below it moves.
        insert_in(&mut s, 1, "insertRows", 3, 2).expect("insert inside");
        let (xml, anchor) = loaded_chart(&s, 1);
        let f = formulas_of(&xml);
        assert!(f.contains(&"Second!$A$2:$A$7".to_owned()), "{f:?}");
        assert!(f.contains(&"Second!$B$1".to_owned()));
        assert_eq!(
            (anchor.from.row, anchor.to.as_ref().expect("to").row),
            (0, 17)
        );
        undo(&mut s);
        assert_eq!(
            loaded_chart(&s, 1),
            (xml0.clone(), anchor0.clone()),
            "undo restores the part and anchor"
        );
        // Cross-sheet: the same chart text, read as data on `Main`, follows a shift of `Main` while sitting on `Second`.
        for d in &mut s.host_mut().sheets[1].drawings {
            if let DrawingObject::Chart { chart_xml, .. } = d {
                *chart_xml = chart_xml.replace("Second!", "Main!");
            }
        }
        insert_in(&mut s, 0, "deleteRows", 1, 4).expect("delete on Main");
        let f = formulas_of(&loaded_chart(&s, 1).0);
        assert!(
            f.contains(&"Main!#REF!".to_owned()),
            "a fully deleted range is #REF!, not dropped: {f:?}"
        );
        assert!(f.contains(&"Main!$B$1".to_owned()));
        assert_eq!(f.len(), formulas_of(&xml0).len(), "no series dropped");
        assert_eq!(
            loaded_chart(&s, 1).1,
            anchor0,
            "the chart's own sheet did not move"
        );
    }

    #[test]
    fn catches_structural_edit_leaving_a_chart_it_cannot_rewrite_stale() {
        // Catches: a chart formula that is not a plain list of sheet-qualified references (a function, a name), a chart
        // sheet, or a data range straddling an Insert Cells band being silently left stale (or half rewritten),
        // instead of an explicit refusal that changes nothing.
        let bytes = fixture(FEATURES);
        let mut s = EditorSession::open(&bytes).expect("open");
        for d in &mut s.host_mut().sheets[1].drawings {
            if let DrawingObject::Chart { chart_xml, .. } = d {
                *chart_xml = chart_xml.replacen("Second!$B$1", "SUM(Second!$B$1:$B$3)", 1);
            }
        }
        let positions = |s: &EditorSession| {
            s.host().sheets[1]
                .cells
                .iter()
                .map(|c| (c.row, c.col, c.formula.clone()))
                .collect::<Vec<_>>()
        };
        let cells_before = positions(&s);
        let err = insert_in(&mut s, 1, "insertRows", 0, 1).expect_err("must refuse");
        assert!(err.contains(SHIFT_REF_UNSUPPORTED), "{err}");
        assert_eq!(
            positions(&s),
            cells_before,
            "a refused shift changes nothing"
        );
        assert!(s.host().axis_shifts.is_empty());

        let mut s =
            EditorSession::open(&fixture("real/xlsx/poi-WithChartSheet.xlsx")).expect("open");
        let err = insert_in(&mut s, 0, "insertRows", 0, 1).expect_err("chart sheet");
        assert!(err.contains(SHIFT_REF_UNSUPPORTED), "{err}");

        // Insert Cells that moves only row 52 to the right while a chart reads AF52:AF53: the data straddles the band.
        let mut s = session_chart();
        s.host_mut()
            .load_carried(&fixture("generated/xlsx/cells_1k.xlsx"))
            .expect("carried");
        let err = s
            .apply_raw(
                "insertCells",
                json!({ "sheet": 0, "range": "AA52:AB52", "shift": "right" }),
            )
            .expect_err("straddles");
        assert!(err.to_string().contains(SHIFT_REF_UNSUPPORTED), "{err}");
        // ...a band that holds the data but not the chart's box refuses for the box...
        let err = s
            .apply_raw(
                "insertCells",
                json!({ "sheet": 0, "range": "AA51:AB53", "shift": "right" }),
            )
            .expect_err("the box straddles");
        assert!(err.to_string().contains(SHIFT_ANCHOR_UNSUPPORTED), "{err}");
        // ...and a band that holds the whole chart moves its data and box with the cells.
        let from = s.host().charts[0].anchor.from.col;
        s.apply_raw(
            "insertCells",
            json!({ "sheet": 0, "range": "AA51:AB66", "shift": "right" }),
        )
        .expect("band covers the chart");
        assert_eq!(refs(&s).0[0], ("AH51".into(), "AH52:AH53".into()));
        assert_eq!(s.host().charts[0].anchor.from.col, from + 2);
    }

    fn part(bytes: &[u8], name: &str) -> String {
        Package::open(bytes)
            .expect("reopen")
            .text(name)
            .expect("read")
            .unwrap_or_else(|| panic!("{name} missing"))
            .to_owned()
    }

    #[test]
    fn catches_saved_chart_and_drawing_out_of_step_with_the_edited_rows() {
        // Catches: a save that writes the original chart part and drawing anchors after rows were shifted (the file
        // opens with the chart over the wrong cells), leaves the picture and the shape under them behind, drops a fully deleted
        // series, loses a relationship or content type, or writes a #REF! chart that cannot be shifted again.
        let original = fixture(FEATURES);
        let mut s = EditorSession::open(&original).expect("open");
        insert_in(&mut s, 1, "insertRows", 3, 2).expect("insert");
        let bytes = s.save(&original).expect("save");
        let chart = part(&bytes, "xl/charts/chart1.xml");
        assert!(chart.contains("<c:f>Second!$A$2:$A$7</c:f>"), "{chart}");
        assert!(chart.contains("<c:f>Second!$B$1</c:f>"));
        let drawing = part(&bytes, "xl/drawings/drawing1.xml");
        let src = part(&original, "xl/drawings/drawing1.xml");
        assert!(
            drawing.contains("<xdr:row>17</xdr:row>"),
            "chart bottom edge moved"
        );
        assert!(src.contains("<xdr:row>15</xdr:row>"));
        assert_eq!(
            drawing.matches("<xdr:row>15</xdr:row>").count(),
            src.matches("<xdr:row>13</xdr:row>").count(),
            "the picture (oneCell) and the shape (twoCell) under the new rows move down with their cells"
        );
        let names = |b: &[u8]| {
            let mut v: Vec<String> = Package::open(b)
                .expect("open")
                .part_names()
                .map(str::to_owned)
                .collect();
            v.sort();
            v
        };
        let mut baseline = EditorSession::open(&original).expect("open");
        baseline
            .apply_raw(
                "setCellInput",
                json!({ "sheet": 0, "row": 30, "col": 0, "text": "x" }),
            )
            .expect("an edit elsewhere");
        let untouched = baseline.save(&original).expect("save");
        assert_eq!(
            names(&bytes),
            names(&untouched),
            "the edit changed which parts the file has"
        );
        let mut pkg = Package::open(&bytes).expect("reopen");
        assert_eq!(
            pkg.content_type("xl/charts/chart1.xml"),
            Package::open(&original)
                .expect("open")
                .content_type("xl/charts/chart1.xml")
        );
        let sheet2 = s.host().sheets[1].part_name.clone().expect("part");
        assert!(pkg
            .target_of_type(&sheet2, rt::DRAWING)
            .expect("rels")
            .is_some());

        // The saved file opens as a chart on the shifted cells, and its anchor is the model's.
        let mut again = EditorSession::open(&bytes).expect("open saved");
        let (xml, anchor) = loaded_chart(&again, 1);
        assert!(formulas_of(&xml).contains(&"Second!$A$2:$A$7".to_owned()));
        assert_eq!(anchor.to.expect("to").row, 17);
        // Delete the whole data range, save, reopen: the series stay with #REF!, and the file still shifts.
        insert_in(&mut again, 1, "deleteRows", 1, 20).expect("delete data");
        let bytes2 = again.save(&bytes).expect("save");
        let chart2 = part(&bytes2, "xl/charts/chart1.xml");
        assert_eq!(
            chart2.matches("<c:ser>").count(),
            chart.matches("<c:ser>").count()
        );
        assert!(chart2.contains("<c:f>Second!#REF!</c:f>"), "{chart2}");
        let mut third = EditorSession::open(&bytes2).expect("open #REF! file");
        insert_in(&mut third, 1, "insertRows", 0, 1)
            .expect("a chart already holding #REF! still shifts");
    }

    #[test]
    fn catches_session_chart_saved_after_rows_moved_with_stale_refs_or_anchor() {
        // Catches: a chart made this session being written from its first range after rows were inserted inside it,
        // and a saved chart whose cache does not cover the expanded range.
        let mut s = session_chart();
        apply(&mut s, "insertRows", 52, 1).expect("insert inside");
        s.apply_raw(
            "setCellInput",
            json!({ "sheet": 0, "row": 52, "col": 31, "text": "6" }),
        )
        .expect("fill the new row");
        let original = fixture("generated/xlsx/cells_1k.xlsx");
        let bytes = s.save(&original).expect("save");
        let sheet = s.host().sheets[0].name.clone();
        let chart = part(&bytes, "xl/charts/chart1.xml");
        assert!(
            chart.contains(&format!("<c:f>{sheet}!$AF$52:$AF$54</c:f>")),
            "{chart}"
        );
        assert!(chart.contains("<c:ptCount val=\"3\"/>"));
    }

    #[test]
    fn catches_unknown_edit_as_or_malformed_entity_guessed_instead_of_refused() {
        // Catches: an `editAs` that is present but unknown being treated as twoCell, and a `c:f` with a malformed
        // entity being skipped (left stale) instead of refusing the shift, in the model and in the saved drawing.
        let mut a = two_cell(EditAs::Unrecognised);
        let err = shift_anchor(&a, &rows(0, 1), None).expect_err("unknown editAs");
        assert!(err.to_string().contains(SHIFT_ANCHOR_UNSUPPORTED), "{err}");
        a.edit_as = EditAs::TwoCell;
        assert!(shift_anchor(&a, &rows(0, 1), None).is_ok());
        let chunk = |attr: &str| {
            format!(
                "<xdr:wsDr><xdr:twoCellAnchor{attr}><xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>1</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>2</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>5</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"/></xdr:twoCellAnchor></xdr:wsDr>"
            )
        };
        let shifts = [BandedShift {
            shift: rows(0, 1),
            band: None,
            rect: None,
        }];
        assert!(shift_drawing_xml(&chunk(" editAs=\"sideways\""), &shifts).is_err());
        let moved = shift_drawing_xml(&chunk(""), &shifts).expect("absent editAs is twoCell");
        assert!(moved.expect("moved").contains("<xdr:row>6</xdr:row>"));

        let spec = ShiftSpec {
            sheet: "S".into(),
            axis: Axis::Row,
            at: 0,
            count: 1,
        };
        for bad in ["S!$A$1:$A$3&bogus;", "S!$A$1&#xZZ;", "S!$A$1&amp"] {
            let xml = format!("<c:f>{bad}</c:f>");
            let err = shift_chart_xml(&xml, &spec, &rows(0, 1), None, None).expect_err(bad);
            assert!(err.to_string().contains(SHIFT_REF_UNSUPPORTED), "{err}");
        }
    }
}
