// SPDX-License-Identifier: MIT
//! What a cut-paste to another sheet does to conditional formats, data validations and hyperlinks (#1203).
//!
//! Excel moves the formatting of the cells it moves. Where a conditional-format or validation area covers the block,
//! the source sheet's area loses the block's cells (the area is split) and the destination sheet gains an equivalent
//! rule over the destination cells; the destination's own areas lose the cells the paste overwrites. Hyperlinks inside
//! the block go with it, and the ones the paste lands on are removed.
//!
//! The rule's formulas are stored relative to the top-left cell of its area. A piece of an area (the cells that moved,
//! or the cells that stayed) has its own top-left cell, so the formula is first re-read at that cell (relative parts
//! shift by the distance between the two top-left cells), and then follows the move like a formula of a moved cell:
//! a reference into the block follows it, one to a cell that stayed keeps pointing there (gaining the old sheet's name
//! on the destination). Imported rules rank below every rule the destination already has.
//!
//! Two representations follow: the model is changed at once ([`moved_cf_dv_cross`], the hyperlinks in
//! `move_cell_block`), and the carried markup of the source part is rewritten at save by [`simulate`], which replays
//! the recorded shifts over each sheet's carried conditional formats and hyperlinks in order. Data validations are
//! regenerated from the model at save (`dv_authored`), so they need no replay.

use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::opc::{RelMode, Relationship};

use crate::address::{format_range, parse_range};
use crate::cf::author::{block_sqref, max_priority, sqref_of, top_left};
use crate::formula_translate::translate_formula;
use crate::model::{
    ActiveWorksheet, CellRange, ConditionalFormat, ConditionalRule, DataValidation,
};
use crate::sheet_props::parse_sqref;

use super::host::XlsxHost;
use super::move_cells::{
    move_formula, move_formula_moved, move_hyperlink_range, overlap, range_of, rect_of, shifted,
    subtract, MoveSpec, Rect,
};
use super::shift::{
    banded_of, formula_shift_of, map_carried_formulas, rewrite_carried_formulas,
    rewrite_carried_sqrefs, sheet_err, FormulaShift,
};
use super::shift_cells::{move_rule, Moved, MAX_SPLIT_AREAS};

/// Uids of conditional-format blocks a cut-paste brought onto a sheet start here. The saved markup holds no block for
/// them under the position the uid would otherwise name, so editing the rules of such a sheet is refused until it is
/// saved and reopened.
pub const IMPORTED_UID_BASE: u32 = 2_000_000_000;

fn refuse(code: &'static str, message: &str) -> EditError {
    EditError::refused(code, message)
}

/// What is left of `ranges` once `area` is cut out, and the parts of `ranges` inside `area`.
fn cut(ranges: &[CellRange], area: Rect) -> (Vec<CellRange>, Vec<CellRange>) {
    let mut stay = Vec::new();
    let mut inside = Vec::new();
    for range in ranges {
        let rect = rect_of(range);
        stay.extend(subtract(rect, area).into_iter().map(range_of));
        if let Some(part) = overlap(rect, area) {
            inside.push(range_of(part));
        }
    }
    (stay, inside)
}

/// How far the top-left cell of `after` lies from that of `before`.
fn offset(before: &[CellRange], after: &[CellRange]) -> (i32, i32) {
    match (top_left(before), top_left(after)) {
        (Some(b), Some(a)) => (a.0 as i32 - b.0 as i32, a.1 as i32 - b.1 as i32),
        _ => (0, 0),
    }
}

/// `formula` read at the top-left cell of a piece of its area, `by` away from the cell it was written for.
fn rebased(formula: &str, by: (i32, i32)) -> String {
    if by == (0, 0) {
        formula.to_owned()
    } else {
        translate_formula(formula, by.0, by.1)
    }
}

fn priority_mut(rule: &mut ConditionalRule) -> &mut i32 {
    match rule {
        ConditionalRule::CellIs { priority, .. }
        | ConditionalRule::Expression { priority, .. }
        | ConditionalRule::ColorScale { priority, .. }
        | ConditionalRule::DataBar { priority, .. }
        | ConditionalRule::IconSet { priority, .. }
        | ConditionalRule::Text { priority, .. }
        | ConditionalRule::Top10 { priority, .. }
        | ConditionalRule::AboveAverage { priority, .. }
        | ConditionalRule::UniqueDup { priority, .. }
        | ConditionalRule::Other { priority, .. } => priority,
    }
}

/// Whether a rule of the file's extension data (x14) covers a cell of `area`. The model does not carry those rules, so
/// they could not follow the cells.
fn ext_overlaps(sheet: &ActiveWorksheet, area: Rect) -> bool {
    sheet
        .ext_lst
        .iter()
        .filter(|ext| {
            ext.contains("x14:conditionalFormatting") || ext.contains("x14:dataValidation")
        })
        .any(|ext| {
            ext.split("<xm:sqref>")
                .skip(1)
                .filter_map(|tail| tail.split("</xm:sqref>").next())
                .flat_map(parse_sqref)
                .any(|r| overlap(rect_of(&r), area).is_some())
        })
}

enum Role {
    From,
    To,
    Other,
}

/// What every sheet's conditional formats and data validations become after a move to another sheet, or the reason to
/// refuse. Nothing is changed.
pub(super) fn moved_cf_dv_cross(host: &XlsxHost, spec: &MoveSpec) -> Result<Vec<Moved>, EditError> {
    let m = spec.rect;
    let (src, dest) = (m.src(), m.dest());
    let from = host.sheet(m.from).map_err(sheet_err)?;
    let to = host.sheet(m.to).map_err(sheet_err)?;
    for (sheet, area) in [(from, src), (to, dest)] {
        if ext_overlaps(sheet, area) {
            return Err(refuse(
                "move_cells_cfdv_ext",
                "You can't move cells here: a conditional format or data validation stored in the file's extension data covers them, and this editor cannot move those between sheets yet.",
            ));
        }
    }
    let too_many = || {
        refuse(
            "move_cells_cfdv_split",
            "You can't do that here: it would split a conditional format or data validation into too many areas.",
        )
    };

    // What moves onto the destination sheet.
    let dest_max = to
        .conditional_formats
        .iter()
        .flat_map(|b| b.rules.iter().cloned())
        .map(|mut r| *priority_mut(&mut r))
        .max()
        .unwrap_or(0);
    let mut imported_cf = Vec::new();
    for block in &from.conditional_formats {
        let (_, inside) = cut(&block.ranges, src);
        if inside.is_empty() {
            continue;
        }
        let by = offset(&block.ranges, &inside);
        let rules = block
            .rules
            .iter()
            .map(|rule| {
                let mut next = move_rule(rule, &from.name, &|f, _| {
                    move_formula_moved(&rebased(f, by), spec)
                })?;
                *priority_mut(&mut next) += dest_max;
                Ok(next)
            })
            .collect::<Result<Vec<_>, EditError>>()?;
        imported_cf.push(ConditionalFormat {
            uid: 0,
            ranges: inside
                .iter()
                .map(|r| range_of(shifted(rect_of(r), &m)))
                .collect(),
            rules,
        });
    }
    let mut imported_dv = Vec::new();
    for rule in &from.data_validations {
        let (_, inside) = cut(&rule.ranges, src);
        if inside.is_empty() {
            continue;
        }
        let by = offset(&rule.ranges, &inside);
        let mut next = rule.clone();
        next.ranges = inside
            .iter()
            .map(|r| range_of(shifted(rect_of(r), &m)))
            .collect();
        for f in [&mut next.formula1, &mut next.formula2]
            .into_iter()
            .flatten()
        {
            *f = move_formula_moved(&rebased(f, by), spec);
        }
        imported_dv.push(next);
    }

    let mut out = Vec::new();
    for (index, sheet) in host.sheets.iter().enumerate() {
        let (role, area) = match index {
            i if i == m.from as usize => (Role::From, src),
            i if i == m.to as usize => (Role::To, dest),
            _ => (Role::Other, src),
        };
        let trim = |ranges: &[CellRange]| match role {
            Role::Other => (ranges.to_vec(), (0, 0)),
            Role::From | Role::To => {
                let (stay, _) = cut(ranges, area);
                let by = offset(ranges, &stay);
                (stay, by)
            }
        };
        let mut cfs = Vec::new();
        for block in &sheet.conditional_formats {
            let (ranges, by) = trim(&block.ranges);
            if ranges.len() > MAX_SPLIT_AREAS {
                return Err(too_many());
            }
            if ranges.is_empty() {
                continue;
            }
            let rules = block
                .rules
                .iter()
                .map(|r| {
                    move_rule(r, &sheet.name, &|f, home| {
                        move_formula(&rebased(f, by), home, spec)
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            cfs.push(ConditionalFormat {
                uid: block.uid,
                ranges,
                rules,
            });
        }
        let mut dvs = Vec::new();
        for rule in &sheet.data_validations {
            let (ranges, by) = trim(&rule.ranges);
            if ranges.len() > MAX_SPLIT_AREAS {
                return Err(too_many());
            }
            if ranges.is_empty() {
                continue;
            }
            let mut next: DataValidation = rule.clone();
            next.ranges = ranges;
            for f in [&mut next.formula1, &mut next.formula2]
                .into_iter()
                .flatten()
            {
                *f = move_formula(&rebased(f, by), &sheet.name, spec);
            }
            dvs.push(next);
        }
        if matches!(role, Role::To) {
            let first_uid = cfs
                .iter()
                .map(|b| b.uid)
                .filter(|u| *u >= IMPORTED_UID_BASE)
                .max()
                .map_or(IMPORTED_UID_BASE, |u| u + 1);
            for (uid, block) in (first_uid..).zip(&imported_cf) {
                cfs.push(ConditionalFormat {
                    uid,
                    ..block.clone()
                });
            }
            dvs.extend(imported_dv.iter().cloned());
        }
        let changed_cf = cfs != sheet.conditional_formats;
        let changed_dv = dvs != sheet.data_validations;
        if !(changed_cf || changed_dv) {
            continue;
        }
        if changed_cf && host.cf_authored(sheet.sheet_id) {
            return Err(refuse(
                "move_cells_cfdv_authored",
                "You can't do that here: this sheet's conditional formats were edited in this session and would not follow the cells. Save and reopen the file first.",
            ));
        }
        if !host.sheet_renames.is_empty() {
            return Err(refuse(
                "move_cells_cfdv_rename",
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

/// What the conditional formats of sheet `rect.to` become when the cells `rect.src()` of sheet `rect.from` are copied
/// onto it (`rect.dest()`), as Excel's Paste does (#778): the rules that cover the block arrive over the pasted cells
/// (formulas read at the new place, ranking below every rule the sheet has), and the sheet's own rules lose the cells
/// the paste covers. `None` when nothing changes; the reason to refuse otherwise. Nothing is changed.
pub(super) fn copied_cf_cross(
    host: &XlsxHost,
    rect: &super::move_cells::MoveRect,
) -> Result<Option<Moved>, EditError> {
    let (src, dest) = (rect.src(), rect.dest());
    let from = host.sheet(rect.from).map_err(sheet_err)?;
    let to = host.sheet(rect.to).map_err(sheet_err)?;
    let imports = from
        .conditional_formats
        .iter()
        .any(|b| !cut(&b.ranges, src).1.is_empty());
    let replaces = to
        .conditional_formats
        .iter()
        .any(|b| !cut(&b.ranges, dest).1.is_empty());
    if !imports && !replaces {
        return Ok(None);
    }
    for (sheet, area) in [(from, src), (to, dest)] {
        if ext_overlaps(sheet, area) {
            return Err(refuse(
                "paste_cells_cf_ext",
                "You can't paste here: a conditional format stored in the file's extension data covers these cells, and this editor cannot copy those between sheets yet.",
            ));
        }
    }
    let dest_max = to
        .conditional_formats
        .iter()
        .flat_map(|b| b.rules.iter().cloned())
        .map(|mut r| *priority_mut(&mut r))
        .max()
        .unwrap_or(0);
    let mut imported = Vec::new();
    for block in &from.conditional_formats {
        let (_, inside) = cut(&block.ranges, src);
        if inside.is_empty() {
            continue;
        }
        let (by_r, by_c) = offset(&block.ranges, &inside);
        let by = (by_r + rect.dr, by_c + rect.dc);
        let rules = block
            .rules
            .iter()
            .map(|rule| {
                let mut next = move_rule(rule, &from.name, &|f, _| rebased(f, by))?;
                *priority_mut(&mut next) += dest_max;
                Ok(next)
            })
            .collect::<Result<Vec<_>, EditError>>()?;
        imported.push(ConditionalFormat {
            uid: 0,
            ranges: inside
                .iter()
                .map(|r| range_of(shifted(rect_of(r), rect)))
                .collect(),
            rules,
        });
    }
    let mut cfs = Vec::new();
    for block in &to.conditional_formats {
        let (stay, _) = cut(&block.ranges, dest);
        if stay.len() > MAX_SPLIT_AREAS {
            return Err(refuse(
                "paste_cells_cf_split",
                "You can't paste here: it would split a conditional format into too many areas.",
            ));
        }
        if stay.is_empty() {
            continue;
        }
        let by = offset(&block.ranges, &stay);
        let rules = block
            .rules
            .iter()
            .map(|r| move_rule(r, &to.name, &|f, _| rebased(f, by)))
            .collect::<Result<Vec<_>, _>>()?;
        cfs.push(ConditionalFormat {
            uid: block.uid,
            ranges: stay,
            rules,
        });
    }
    let first_uid = cfs
        .iter()
        .map(|b| b.uid)
        .filter(|u| *u >= IMPORTED_UID_BASE)
        .max()
        .map_or(IMPORTED_UID_BASE, |u| u + 1);
    for (uid, block) in (first_uid..).zip(imported) {
        cfs.push(ConditionalFormat { uid, ..block });
    }
    if cfs == to.conditional_formats {
        return Ok(None);
    }
    let authored = |id: u32| host.cf_authored(id);
    if (imports && authored(from.sheet_id)) || authored(to.sheet_id) {
        return Err(refuse(
            "paste_cells_cf_authored",
            "You can't paste here: the conditional formats of one of these sheets were edited in this session and would not follow the cells. Save and reopen the file first.",
        ));
    }
    if !host.sheet_renames.is_empty() {
        return Err(refuse(
            "paste_cells_cf_rename",
            "You can't paste here: a sheet was renamed in this session, so the references in conditional formats cannot be followed. Save and reopen the file first.",
        ));
    }
    Ok(Some(Moved {
        sheet: rect.to as usize,
        conditional_formats: cfs,
        data_validations: to.data_validations.clone(),
    }))
}

/// The carried markup after one copy to another sheet (see [`copied_cf_cross`]): the source keeps its rules, the
/// destination loses the cells the paste covers and gains the pieces of the source's rules over the block.
fn replay_copy(sheets: &mut [SimSheet], rect: &super::move_cells::MoveRect) -> Result<(), String> {
    let (src, dest) = (rect.src(), rect.dest());
    let (fi, ti) = (rect.from as usize, rect.to as usize);
    if fi >= sheets.len() || ti >= sheets.len() {
        return Err(format!("copy recorded for missing sheet {}", fi.max(ti)));
    }
    let to_before = std::mem::take(&mut sheets[ti].cf);
    let dest_max = max_priority(&to_before.concat());
    let mut imported = Vec::new();
    for chunk in &sheets[fi].cf {
        let Some((span, ranges)) = area_of(chunk)? else {
            continue;
        };
        let (_, inside) = cut(&ranges, src);
        if inside.is_empty() {
            continue;
        }
        let (by_r, by_c) = offset(&ranges, &inside);
        let by = (by_r + rect.dr, by_c + rect.dc);
        let moved: Vec<CellRange> = inside
            .iter()
            .map(|r| range_of(shifted(rect_of(r), rect)))
            .collect();
        let text = without_uids(&with_sqref(chunk, span, &moved));
        let text = map_carried_formulas(&text, &|f| rebased(f, by));
        imported.push(bump_priorities(&text, dest_max));
    }
    let mut stay = Vec::new();
    for chunk in to_before {
        let (kept, _, _) = trim_chunk(&chunk, dest, &|f| f.to_owned())?;
        stay.extend(kept);
    }
    stay.extend(imported);
    sheets[ti].cf = stay;
    Ok(())
}

/// Replays the copies recorded after `at` shifts and before the next one.
fn replay_copies(host: &XlsxHost, sheets: &mut [SimSheet], at: usize) -> Result<(), String> {
    for copy in host.cf_copies.iter().filter(|c| c.at as usize == at) {
        replay_copy(sheets, &copy.rect)?;
    }
    Ok(())
}

/// How a link on the source sheet names its target, so it can be given to another sheet's relationships.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinkRel {
    pub type_: String,
    pub target: String,
    pub external: bool,
}

/// One `<hyperlink>` of a sheet's carried part.
#[derive(Debug, Clone)]
pub(crate) struct Link {
    /// The element as read (self-closing), with its `ref` and `r:id` as of the part it came from.
    pub tag: String,
    pub range: CellRange,
    pub rel: Option<LinkRel>,
    /// Still on the sheet whose part it was read from, so its `r:id` still names that part's relationship.
    pub native: bool,
}

/// A sheet's carried conditional formats (one `<conditionalFormatting>` element each) and hyperlinks.
#[derive(Debug, Clone, Default)]
pub(crate) struct SimSheet {
    pub cf: Vec<String>,
    pub links: Vec<Link>,
}

/// The span of the value of attribute `name` (written ` name="`) in `tag`.
fn attr_span(tag: &str, name: &str) -> Option<(usize, usize)> {
    let key = format!(" {name}=\"");
    let start = tag.find(&key)? + key.len();
    let len = tag[start..].find('"')?;
    Some((start, start + len))
}

/// The span of a hyperlink's relationship id, whatever prefix the file gave the relationships namespace.
fn rid_span(tag: &str) -> Option<(usize, usize)> {
    let at = tag.find(":id=\"")? + ":id=\"".len();
    let len = tag[at..].find('"')?;
    Some((at, at + len))
}

fn with_span(text: &str, span: (usize, usize), value: &str) -> String {
    format!("{}{value}{}", &text[..span.0], &text[span.1..])
}

/// The links of a carried `<hyperlinks>` chunk, each with the relationship it names.
pub(crate) fn parse_links(chunk: &str, rels: &[Relationship]) -> Result<Vec<Link>, String> {
    let mut out = Vec::new();
    let mut rest = chunk;
    while let Some(at) = rest.find("<hyperlink ") {
        let tail = &rest[at..];
        let end = tail.find('>').ok_or("a hyperlink element is not closed")? + 1;
        let tag = &tail[..end];
        if !tag.ends_with("/>") {
            return Err("a hyperlink element with content cannot be moved".into());
        }
        let range = attr_span(tag, "ref")
            .and_then(|(s, e)| parse_range(&tag[s..e]))
            .ok_or_else(|| format!("hyperlink {tag} has no readable ref"))?;
        let rel = match rid_span(tag) {
            None => None,
            Some((s, e)) => {
                let id = &tag[s..e];
                let rel = rels
                    .iter()
                    .find(|r| r.id == id)
                    .ok_or_else(|| format!("hyperlink relationship {id} is missing"))?;
                Some(LinkRel {
                    type_: rel.type_.clone(),
                    target: rel.target.clone(),
                    external: rel.mode == RelMode::External,
                })
            }
        };
        out.push(Link {
            tag: tag.to_owned(),
            range,
            rel,
            native: true,
        });
        rest = &tail[end..];
    }
    Ok(out)
}

/// The (escaped) value of attribute `name` on a link's tag.
pub(crate) fn link_attr<'a>(link: &'a Link, name: &str) -> Option<&'a str> {
    attr_span(&link.tag, name).map(|(s, e)| &link.tag[s..e])
}

/// The relationship id a link's tag names.
pub(crate) fn link_rid(link: &Link) -> Option<&str> {
    rid_span(&link.tag).map(|(s, e)| &link.tag[s..e])
}

/// `<hyperlinks>` for `links` (empty for none). A link that came from another sheet gets the id `rid_of` answers for
/// its relationship; one that never left keeps its own.
pub(crate) fn render_links(
    links: &[Link],
    rid_of: &mut dyn FnMut(&LinkRel) -> String,
) -> Result<String, String> {
    if links.is_empty() {
        return Ok(String::new());
    }
    let mut out = String::from("<hyperlinks>");
    for link in links {
        let mut tag = link.tag.clone();
        if let Some(span) = attr_span(&tag, "ref") {
            tag = with_span(&tag, span, &format_range(&link.range));
        }
        if let (false, Some(rel)) = (link.native, &link.rel) {
            let span = rid_span(&tag).ok_or("a hyperlink lost its relationship id")?;
            tag = with_span(&tag, span, &rid_of(rel));
        }
        out.push_str(&tag);
    }
    out.push_str("</hyperlinks>");
    Ok(out)
}

/// `chunk` with its `sqref` replaced.
fn with_sqref(chunk: &str, span: (usize, usize), ranges: &[CellRange]) -> String {
    with_span(chunk, span, &sqref_of(ranges))
}

/// Where the `sqref` value of a chunk is, and its ranges.
type Area = ((usize, usize), Vec<CellRange>);

/// What [`trim_chunk`] leaves of a chunk, the cells it cut out, and the ranges it started with.
type Trimmed = (Option<String>, Vec<CellRange>, Vec<CellRange>);

/// The area of a `<conditionalFormatting>` chunk: where its `sqref` value is, and the ranges.
fn area_of(chunk: &str) -> Result<Option<Area>, String> {
    let Some(span) = block_sqref(chunk) else {
        return Ok(None);
    };
    let text = &chunk[span.0..span.1];
    let ranges = parse_sqref(text);
    if ranges.len() != text.split_whitespace().count() {
        return Err(format!(
            "the conditional-format area {text:?} cannot be read"
        ));
    }
    Ok(Some((span, ranges)))
}

fn bump_priorities(xml: &str, by: i32) -> String {
    const KEY: &str = " priority=\"";
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(at) = rest.find(KEY) {
        let value = at + KEY.len();
        out.push_str(&rest[..value]);
        rest = &rest[value..];
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        match rest[..digits].parse::<i32>() {
            Ok(n) => out.push_str(&(n + by).to_string()),
            Err(_) => out.push_str(&rest[..digits]),
        }
        rest = &rest[digits..];
    }
    out.push_str(rest);
    out
}

fn without_uids(xml: &str) -> String {
    const KEY: &str = " xr:uid=\"";
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(at) = rest.find(KEY) {
        out.push_str(&rest[..at]);
        let value = &rest[at + KEY.len()..];
        rest = value.find('"').map_or("", |q| &value[q + 1..]);
    }
    out.push_str(rest);
    out
}

/// A chunk that stays on its sheet when `area` is cut out of its `sqref`, with its formulas read at the new top-left
/// cell and rewritten by `follow`; `None` when nothing of it is left. The cells cut out come back second.
fn trim_chunk(chunk: &str, area: Rect, follow: &dyn Fn(&str) -> String) -> Result<Trimmed, String> {
    let Some((span, ranges)) = area_of(chunk)? else {
        return Ok((
            Some(map_carried_formulas(chunk, &|f| follow(f))),
            Vec::new(),
            Vec::new(),
        ));
    };
    let (stay, inside) = cut(&ranges, area);
    if stay.is_empty() {
        return Ok((None, inside, ranges));
    }
    let by = offset(&ranges, &stay);
    let text = if stay == ranges {
        chunk.to_owned()
    } else {
        with_sqref(chunk, span, &stay)
    };
    let kept = map_carried_formulas(&text, &|f| follow(&rebased(f, by)));
    Ok((Some(kept), inside, ranges))
}

/// The carried markup after every recorded shift, in order. A move to another sheet splits the conditional formats of
/// the source and hands the destination the pieces inside the block, and moves the block's hyperlinks along.
pub(crate) fn simulate(host: &XlsxHost, start: Vec<SimSheet>) -> Result<Vec<SimSheet>, String> {
    let mut sheets = start;
    let names: Vec<String> = host.sheets.iter().map(|s| s.name.clone()).collect();
    for (i, rec) in host.axis_shifts.iter().enumerate() {
        replay_copies(host, &mut sheets, i)?;
        let formula = formula_shift_of(host, rec)?;
        let Some(rect) = rec.rect.filter(|m| m.from != m.to) else {
            let banded = [banded_of(rec)];
            let sheet = sheets
                .get_mut(rec.sheet as usize)
                .ok_or_else(|| format!("cell shift recorded for missing sheet {}", rec.sheet))?;
            sheet.cf = std::mem::take(&mut sheet.cf)
                .into_iter()
                .filter_map(|chunk| rewrite_carried_sqrefs(&chunk, &banded))
                .collect();
            if let Some(m) = rec.rect {
                sheet.links = std::mem::take(&mut sheet.links)
                    .into_iter()
                    .filter_map(|mut link| {
                        move_hyperlink_range(&link.range, &m).map(|range| {
                            link.range = range;
                            link
                        })
                    })
                    .collect();
            }
            if let Some(shift) = formula {
                for (sheet, name) in sheets.iter_mut().zip(&names) {
                    for chunk in &mut sheet.cf {
                        *chunk =
                            rewrite_carried_formulas(chunk, name, std::slice::from_ref(&shift));
                    }
                }
            }
            continue;
        };
        let Some(FormulaShift::Move(spec)) = formula else {
            return Err("a move recorded no formula shift".into());
        };
        let (src, dest) = (rect.src(), rect.dest());
        let (fi, ti) = (rect.from as usize, rect.to as usize);
        let missing = |i: usize| format!("move recorded for missing sheet {i}");
        if fi >= sheets.len() || ti >= sheets.len() {
            return Err(missing(fi.max(ti)));
        }
        // Conditional formats.
        let to_before = std::mem::take(&mut sheets[ti].cf);
        let dest_max = max_priority(&to_before.concat());
        let mut stay_from = Vec::new();
        let mut imported = Vec::new();
        for chunk in std::mem::take(&mut sheets[fi].cf) {
            let (kept, inside, ranges) =
                trim_chunk(&chunk, src, &|f| move_formula(f, &names[fi], &spec))?;
            if !inside.is_empty() {
                let Some((span, _)) = area_of(&chunk)? else {
                    return Err("a conditional format lost its area".into());
                };
                let by = offset(&ranges, &inside);
                let moved: Vec<CellRange> = inside
                    .iter()
                    .map(|r| range_of(shifted(rect_of(r), &rect)))
                    .collect();
                let text = without_uids(&with_sqref(&chunk, span, &moved));
                let text =
                    map_carried_formulas(&text, &|f| move_formula_moved(&rebased(f, by), &spec));
                imported.push(bump_priorities(&text, dest_max));
            }
            stay_from.extend(kept);
        }
        let mut stay_to = Vec::new();
        for chunk in to_before {
            let (kept, _, _) = trim_chunk(&chunk, dest, &|f| move_formula(f, &names[ti], &spec))?;
            stay_to.extend(kept);
        }
        stay_to.extend(imported);
        for (i, (sheet, name)) in sheets.iter_mut().zip(&names).enumerate() {
            if i != fi && i != ti {
                for chunk in &mut sheet.cf {
                    *chunk = map_carried_formulas(chunk, &|f| move_formula(f, name, &spec));
                }
            }
        }
        sheets[fi].cf = stay_from;
        sheets[ti].cf = stay_to;
        // Hyperlinks: the ones inside the block move, the ones the paste lands on go.
        let mut carried = Vec::new();
        let mut left = Vec::new();
        for mut link in std::mem::take(&mut sheets[fi].links) {
            let at = rect_of(&link.range);
            if at.0 >= src.0 && at.1 >= src.1 && at.2 <= src.2 && at.3 <= src.3 {
                link.range = range_of(shifted(at, &rect));
                link.native = false;
                carried.push(link);
            } else {
                left.push(link);
            }
        }
        sheets[fi].links = left;
        sheets[ti]
            .links
            .retain(|link| overlap(rect_of(&link.range), dest).is_none());
        sheets[ti].links.extend(carried);
    }
    replay_copies(host, &mut sheets, host.axis_shifts.len())?;
    Ok(sheets)
}
