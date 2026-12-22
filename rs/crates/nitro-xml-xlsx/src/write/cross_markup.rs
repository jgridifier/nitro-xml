// SPDX-License-Identifier: MIT
//! Save the conditional formats and hyperlinks of sheets a cut-paste moved cells between (#1203).
//!
//! The carried markup of each sheet is replayed through every recorded shift ([`simulate`]), so a block moved to
//! another sheet leaves its rules and links on the source part and arrives on the destination's. A link that arrives
//! needs a hyperlink relationship in the destination sheet's relationships: one with the same target is reused,
//! otherwise one is made, and the relationship of a link that left is dropped when nothing on its sheet still uses it.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use nitro_xml_opc::opc::{relationship_types as rt, relationships_part_for, Package, Relationship};
use nitro_xml_opc::write::PackageWriter;

use crate::edit::move_cells_cfdv::{
    link_attr, link_rid, parse_links, render_links, simulate, Link, LinkRel, SimSheet,
};
use crate::edit::XlsxHost;

use super::charts::SheetPlanCharts;
use super::fragments::direct_child_xml;
use super::table_parts::TablePlan;
use super::{owned_rels, RelSet};

/// A sheet's carried conditional formats and hyperlinks after the moves; `None` leaves the usual path to write them.
pub(super) struct SheetMarkup {
    pub conditional_formats: Option<Vec<String>>,
    /// The whole `<hyperlinks>` element, empty for none.
    pub hyperlinks: Option<String>,
}

pub(super) struct CrossPlan {
    pub markup: HashMap<usize, SheetMarkup>,
    /// Relationships of sheets (by index) that no chart or table plan writes: `(sheet part, relationships)`.
    pub own_rels: HashMap<usize, (String, RelSet)>,
}

/// The sheets a move to another sheet left or entered.
fn moved(host: &XlsxHost) -> BTreeSet<usize> {
    host.axis_shifts
        .iter()
        .filter_map(|rec| rec.rect)
        .filter(|m| m.from != m.to)
        .flat_map(|m| [m.from as usize, m.to as usize])
        // A paste of cells with conditional formats onto another sheet: that sheet's markup changes.
        .chain(host.cf_copies.iter().map(|c| c.rect.to as usize))
        .collect()
}

/// The sheets whose links were edited this session (Link, Edit Link, Remove Link).
fn link_edited(host: &XlsxHost) -> BTreeSet<usize> {
    host.sheets
        .iter()
        .enumerate()
        .filter(|(_, s)| host.link_authored.contains(&s.sheet_id))
        .map(|(i, _)| i)
        .collect()
}

/// Sheets whose markup this plan writes: those a move touched and those with edited links.
fn involved(host: &XlsxHost) -> BTreeSet<usize> {
    moved(host).union(&link_edited(host)).copied().collect()
}

/// The escaped text `value` takes inside a double-quoted attribute.
fn attr(value: &str) -> String {
    crate::write::xml_out::escape_attr(value)
}

/// `<hyperlinks>` for a sheet whose links were edited: one element per link of the model. A link the source part
/// already held (same cells, target and ScreenTip) keeps its element, so its `display` and uid survive; every
/// hyperlink relationship is made again from what the links name, so one that no link uses any more is dropped.
fn model_links(
    host: &XlsxHost,
    index: usize,
    chunks: &[(String, String)],
    source: &[Relationship],
    rels: &mut RelSet,
) -> Result<String, String> {
    let mut held = Vec::new();
    for (_, chunk) in chunks.iter().filter(|(name, _)| name == "hyperlinks") {
        held.extend(parse_links(chunk, source)?);
    }
    let mut links = Vec::new();
    // A link says the same when its target, place in the workbook and ScreenTip are the same. One that went with its
    // cells keeps its element with the new place in it.
    type Says = (Option<String>, Option<String>, Option<String>);
    let mut free: HashMap<Says, VecDeque<usize>> = HashMap::new();
    for (i, h) in held.iter().enumerate() {
        let says = (
            h.rel.as_ref().map(|r| r.target.clone()),
            link_attr(h, "location").map(str::to_owned),
            link_attr(h, "tooltip").map(str::to_owned),
        );
        free.entry(says).or_default().push_back(i);
    }
    for model in &host.sheets[index].hyperlinks {
        let range = &model.range;
        let says = (
            model.target.clone(),
            model.location.as_deref().map(attr),
            model.tooltip.as_deref().map(attr),
        );
        // The one on the same cells, else in the order of the file, which rows and columns moving does not change.
        let found = free.get_mut(&says).and_then(|left| {
            let at = left.iter().position(|i| held[*i].range == *range);
            left.remove(at.unwrap_or(0))
        });
        if let Some(i) = found {
            let was = &held[i];
            let old = link_attr(was, "ref").map(|r| format!(" ref=\"{r}\""));
            let new = format!(" ref=\"{}\"", crate::format_range(range));
            links.push(Link {
                tag: match old.filter(|_| was.range != *range) {
                    Some(old) => was.tag.replacen(&old, &new, 1),
                    None => was.tag.clone(),
                },
                range: range.clone(),
                rel: was.rel.clone(),
                native: false,
            });
            continue;
        }
        let mut tag = format!("<hyperlink ref=\"{}\"", crate::format_range(range));
        let rel = model.target.as_ref().map(|target| {
            tag.push_str(" r:id=\"\"");
            LinkRel {
                type_: rt::HYPERLINK.to_owned(),
                target: target.clone(),
                external: true,
            }
        });
        if let Some(location) = &model.location {
            tag.push_str(&format!(" location=\"{}\"", attr(location)));
        }
        if let Some(tip) = &model.tooltip {
            tag.push_str(&format!(" tooltip=\"{}\"", attr(tip)));
        }
        tag.push_str("/>");
        links.push(Link {
            tag,
            range: range.clone(),
            rel,
            native: false,
        });
    }
    // A relationship a kept link still holds stays under its id; every other hyperlink relationship of the source
    // part belongs to a link that is gone or changed.
    let in_use: HashSet<&str> = links.iter().filter_map(link_rid).collect();
    for rel in source.iter().filter(|r| r.type_ == rt::HYPERLINK) {
        if !in_use.contains(rel.id.as_str()) {
            rels.remove(&rel.id);
        }
    }
    let mut rid_of = |rel: &LinkRel| -> String {
        let existing = rels.entries.iter().find(|(_, r)| {
            r.type_ == rel.type_ && r.target == rel.target && r.external == rel.external
        });
        match existing {
            Some((id, _)) => id.clone(),
            None => rels.add(&rel.type_, rel.target.clone(), rel.external),
        }
    };
    render_links(&links, &mut rid_of)
}

/// The relationships of the source part of each sheet a move to another sheet touched (by sheet index), read before
/// the package is dropped.
pub(super) fn gather(
    package: &mut Package<'_>,
    host: &XlsxHost,
) -> Result<HashMap<usize, Vec<Relationship>>, String> {
    let mut out = HashMap::new();
    for index in involved(host) {
        let sheet = host
            .sheets
            .get(index)
            .ok_or_else(|| format!("move recorded for missing sheet {index}"))?;
        if let Some(part) = sheet.part_name.as_deref() {
            out.insert(index, owned_rels(package, part)?);
        }
    }
    Ok(out)
}

/// The relationships of the sheet at `index`: the ones its chart or table plan writes, else its own set.
pub(super) fn rels_for<'a>(
    index: usize,
    part: &str,
    source: &[Relationship],
    chart_plans: &'a mut HashMap<usize, SheetPlanCharts>,
    table_plans: &'a mut HashMap<usize, TablePlan>,
    own: &'a mut HashMap<usize, (String, RelSet)>,
) -> &'a mut RelSet {
    if let Some(plan) = chart_plans.get_mut(&index) {
        return plan.rels_mut();
    }
    if let Some(rels) = table_plans
        .get_mut(&index)
        .and_then(TablePlan::own_rels_mut)
    {
        return rels;
    }
    &mut own
        .entry(index)
        .or_insert_with(|| {
            let mut rels = RelSet::reserving(source);
            for rel in source {
                rels.keep(rel);
            }
            (part.to_owned(), rels)
        })
        .1
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan(
    host: &XlsxHost,
    sheet_sources: &HashMap<String, String>,
    source_rels: HashMap<usize, Vec<Relationship>>,
    parts: &[&str],
    reused: &[bool],
    chart_plans: &mut HashMap<usize, SheetPlanCharts>,
    table_plans: &mut HashMap<usize, TablePlan>,
) -> Result<CrossPlan, String> {
    let involved = involved(host);
    let moved = moved(host);
    let edited = link_edited(host);
    let mut plan = CrossPlan {
        markup: HashMap::new(),
        own_rels: HashMap::new(),
    };
    if involved.is_empty() {
        return Ok(plan);
    }
    let none: Vec<Relationship> = Vec::new();
    let mut start = Vec::with_capacity(host.sheets.len());
    for (index, sheet) in host.sheets.iter().enumerate() {
        let xml = sheet
            .part_name
            .as_deref()
            .filter(|_| reused[index])
            .and_then(|p| sheet_sources.get(p));
        let chunks = xml.map(|x| direct_child_xml(x)).unwrap_or_default();
        let rels = source_rels
            .get(&index)
            .filter(|_| reused[index])
            .unwrap_or(&none);
        let mut links = Vec::new();
        if moved.contains(&index) {
            for (_, chunk) in chunks.iter().filter(|(name, _)| name == "hyperlinks") {
                links.extend(parse_links(chunk, rels)?);
            }
        }
        start.push(SimSheet {
            cf: chunks
                .iter()
                .filter(|(name, _)| name == "conditionalFormatting")
                .map(|(_, chunk)| chunk.clone())
                .collect(),
            links,
        });
    }
    let original: Vec<HashSet<String>> = start
        .iter()
        .map(|s| {
            s.links
                .iter()
                .filter_map(|l| link_rid(l).map(str::to_owned))
                .collect()
        })
        .collect();
    let end = simulate(host, start)?;

    let mut own: HashMap<usize, (String, RelSet)> = HashMap::new();
    for index in involved {
        let sheet = &host.sheets[index];
        let sheet_end = &end[index];
        let authored = host
            .cf_ops
            .get(&sheet.sheet_id)
            .is_some_and(|ops| !ops.is_empty());
        let source: &[Relationship] = if reused[index] {
            source_rels.get(&index).map_or(&[], Vec::as_slice)
        } else {
            &[]
        };
        let kept: HashSet<&str> = sheet_end
            .links
            .iter()
            .filter(|l| l.native)
            .filter_map(link_rid)
            .collect();
        let orphaned: Vec<&str> = original[index]
            .iter()
            .map(String::as_str)
            .filter(|id| !kept.contains(id))
            .filter(|id| {
                source
                    .iter()
                    .any(|r| r.id == *id && r.type_ == rt::HYPERLINK)
            })
            .collect();
        let arrived = sheet_end.links.iter().any(|l| !l.native && l.rel.is_some());
        let hyperlinks = if edited.contains(&index) {
            // Edited links come from the model; the simulation of the moves does not apply.
            let chunks = sheet
                .part_name
                .as_deref()
                .filter(|_| reused[index])
                .and_then(|p| sheet_sources.get(p))
                .map(|x| direct_child_xml(x))
                .unwrap_or_default();
            let rels = rels_for(
                index,
                parts[index],
                source,
                chart_plans,
                table_plans,
                &mut own,
            );
            model_links(host, index, &chunks, source, rels)?
        } else if arrived || !orphaned.is_empty() {
            let rels = rels_for(
                index,
                parts[index],
                source,
                chart_plans,
                table_plans,
                &mut own,
            );
            for id in &orphaned {
                rels.remove(id);
            }
            let mut rid_of = |rel: &LinkRel| -> String {
                let existing = rels.entries.iter().find(|(_, r)| {
                    r.type_ == rel.type_ && r.target == rel.target && r.external == rel.external
                });
                match existing {
                    Some((id, _)) => id.clone(),
                    None => rels.add(&rel.type_, rel.target.clone(), rel.external),
                }
            };
            render_links(&sheet_end.links, &mut rid_of)?
        } else {
            render_links(&sheet_end.links, &mut |_| String::new())?
        };
        plan.markup.insert(
            index,
            SheetMarkup {
                // A sheet only its links were edited on keeps its carried formats on the usual path.
                conditional_formats: (!authored && moved.contains(&index))
                    .then(|| sheet_end.cf.clone()),
                hyperlinks: Some(hyperlinks),
            },
        );
    }
    plan.own_rels = own;
    Ok(plan)
}

/// Write the relationships of the sheets no chart or table plan wrote.
pub(super) fn write(writer: &mut PackageWriter<'_>, own_rels: HashMap<usize, (String, RelSet)>) {
    for (part, rels) in own_rels.into_values() {
        writer.add_text(relationships_part_for(&part), rels.xml(), None);
    }
}
