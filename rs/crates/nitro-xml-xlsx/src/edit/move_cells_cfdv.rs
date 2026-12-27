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
//! `move_cell_block`), and the file's own markup at save, by the replay of the journal (`edit::cf_journal`). Data
//! validations are regenerated from the model at save (`dv_authored`), so they need no replay.

use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::opc::{RelMode, Relationship};

use crate::address::{format_range, parse_range};
use crate::model::{CellRange, ConditionalFormat, ConditionalRule};

use super::cf_journal::{
    attr_span, cut, map_rule, map_validation, next_import_uid, offset, rebased, too_many, with_span,
};
use super::host::XlsxHost;
use super::move_cells::{
    move_formula, move_formula_moved, range_of, rect_of, shifted, MoveRect, MoveSpec,
};
use super::shift::sheet_err;
use super::shift_cells::{Moved, MAX_SPLIT_AREAS};

/// Uids of conditional-format blocks that came from another sheet start here.
pub const IMPORTED_UID_BASE: u32 = 2_000_000_000;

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

/// The pieces of the blocks of `from` inside the block `rect` moves or copies, where they land, each with its rules
/// ranking below `below`. `follow` rewrites a formula read at the piece's own top-left cell on the source sheet.
fn pieces(
    from: &[ConditionalFormat],
    rect: &MoveRect,
    below: i32,
    follow: &dyn Fn(&str) -> String,
) -> Vec<ConditionalFormat> {
    let mut out = Vec::new();
    for block in from {
        let (_, inside) = cut(&block.ranges, rect.src());
        if inside.is_empty() {
            continue;
        }
        let by = offset(&block.ranges, &inside);
        let mut rules: Vec<ConditionalRule> = block
            .rules
            .iter()
            .map(|r| map_rule(r, &|f| follow(&rebased(f, by))))
            .collect();
        for rule in &mut rules {
            *priority_mut(rule) += below;
        }
        out.push(ConditionalFormat {
            uid: 0,
            ranges: inside
                .iter()
                .map(|r| range_of(shifted(rect_of(r), rect)))
                .collect(),
            rules,
        });
    }
    out
}

fn top_priority(blocks: &[ConditionalFormat]) -> i32 {
    blocks
        .iter()
        .flat_map(|b| b.rules.iter().cloned())
        .map(|mut r| *priority_mut(&mut r))
        .max()
        .unwrap_or(0)
}

/// `blocks` with `imported` after them, under uids of their own.
fn with_imported(blocks: &mut Vec<ConditionalFormat>, imported: Vec<ConditionalFormat>) {
    let first = next_import_uid(blocks.iter().map(|b| b.uid));
    for (uid, block) in (first..).zip(imported) {
        blocks.push(ConditionalFormat { uid, ..block });
    }
}

/// What every sheet's conditional formats and data validations become after a move to another sheet, or the reason to
/// refuse. Nothing is changed.
pub(super) fn moved_cf_dv_cross(host: &XlsxHost, spec: &MoveSpec) -> Result<Vec<Moved>, EditError> {
    let m = spec.rect;
    let from = host.sheet(m.from).map_err(sheet_err)?;
    let to = host.sheet(m.to).map_err(sheet_err)?;

    // What moves onto the destination sheet.
    let follow = |f: &str| move_formula_moved(f, spec);
    let mut imported_cf = pieces(
        &from.conditional_formats,
        &m,
        top_priority(&to.conditional_formats),
        &follow,
    );
    let mut imported_dv = Vec::new();
    for rule in &from.data_validations {
        let (_, inside) = cut(&rule.ranges, m.src());
        if inside.is_empty() {
            continue;
        }
        let by = offset(&rule.ranges, &inside);
        let mut next = map_validation(rule, &|f| follow(&rebased(f, by)));
        next.ranges = inside
            .iter()
            .map(|r| range_of(shifted(rect_of(r), &m)))
            .collect();
        next.from_ext = false;
        imported_dv.push(next);
    }

    let mut out = Vec::new();
    for (index, sheet) in host.sheets.iter().enumerate() {
        let lands = index == m.to as usize;
        let area = if index == m.from as usize {
            Some(m.src())
        } else {
            lands.then(|| m.dest())
        };
        let trim = |ranges: &[CellRange]| -> Result<(Vec<CellRange>, (i32, i32)), EditError> {
            let Some(area) = area else {
                return Ok((ranges.to_vec(), (0, 0)));
            };
            let (stay, _) = cut(ranges, area);
            if stay.len() > MAX_SPLIT_AREAS && stay.len() > ranges.len() {
                return Err(too_many("move_cells_cfdv_split"));
            }
            let by = offset(ranges, &stay);
            Ok((stay, by))
        };
        let mut cfs = Vec::new();
        for block in &sheet.conditional_formats {
            let (ranges, by) = trim(&block.ranges)?;
            if ranges.is_empty() {
                continue;
            }
            let map = |f: &str| move_formula(&rebased(f, by), &sheet.name, spec);
            cfs.push(ConditionalFormat {
                uid: block.uid,
                ranges,
                rules: block.rules.iter().map(|r| map_rule(r, &map)).collect(),
            });
        }
        let mut dvs = Vec::new();
        for rule in &sheet.data_validations {
            let (ranges, by) = trim(&rule.ranges)?;
            if ranges.is_empty() {
                continue;
            }
            let mut next =
                map_validation(rule, &|f| move_formula(&rebased(f, by), &sheet.name, spec));
            next.ranges = ranges;
            dvs.push(next);
        }
        if lands {
            with_imported(&mut cfs, std::mem::take(&mut imported_cf));
            dvs.append(&mut imported_dv);
        }
        if cfs != sheet.conditional_formats || dvs != sheet.data_validations {
            out.push(Moved {
                sheet: index,
                conditional_formats: cfs,
                data_validations: dvs,
            });
        }
    }
    Ok(out)
}

/// What the conditional formats of sheet `rect.to` become when the cells `rect.src()` of sheet `rect.from` are copied
/// onto it (`rect.dest()`), as Excel's Paste does (#778): the rules that cover the block arrive over the pasted cells
/// (formulas read at the new place, ranking below every rule the sheet has), and the sheet's own rules lose the cells
/// the paste covers. `None` when nothing changes; the reason to refuse otherwise. Nothing is changed.
pub(super) fn copied_cf_cross(
    host: &XlsxHost,
    rect: &MoveRect,
) -> Result<Option<Moved>, EditError> {
    let from = host.sheet(rect.from).map_err(sheet_err)?;
    let to = host.sheet(rect.to).map_err(sheet_err)?;
    let by = (rect.dr, rect.dc);
    let imported = pieces(
        &from.conditional_formats,
        rect,
        top_priority(&to.conditional_formats),
        &|f| rebased(f, by),
    );
    let mut cfs = Vec::new();
    for block in &to.conditional_formats {
        let (stay, _) = cut(&block.ranges, rect.dest());
        if stay.len() > MAX_SPLIT_AREAS && stay.len() > block.ranges.len() {
            return Err(EditError::refused(
                "paste_cells_cf_split",
                "You can't paste here: it would split a conditional format into too many areas.",
            ));
        }
        if stay.is_empty() {
            continue;
        }
        let by = offset(&block.ranges, &stay);
        cfs.push(ConditionalFormat {
            uid: block.uid,
            ranges: stay,
            rules: block
                .rules
                .iter()
                .map(|r| map_rule(r, &|f| rebased(f, by)))
                .collect(),
        });
    }
    with_imported(&mut cfs, imported);
    // A rule only the file's extension data holds is not in the model: it is copied at save.
    let ext = [from, to].iter().any(|s| {
        s.ext_lst
            .iter()
            .any(|x| x.contains("x14:conditionalFormatting"))
    });
    if cfs == to.conditional_formats && !ext {
        return Ok(None);
    }
    Ok(Some(Moved {
        sheet: rect.to as usize,
        conditional_formats: cfs,
        data_validations: to.data_validations.clone(),
    }))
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

/// The span of a hyperlink's relationship id, whatever prefix the file gave the relationships namespace.
fn rid_span(tag: &str) -> Option<(usize, usize)> {
    let at = tag.find(":id=\"")? + ":id=\"".len();
    let len = tag[at..].find('"')?;
    Some((at, at + len))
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
