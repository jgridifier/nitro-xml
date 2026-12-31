// SPDX-License-Identifier: MIT
//! Save the conditional formats of every sheet, and the hyperlinks of sheets a cut-paste moved cells between (#1203).
//!
//! The carried markup of each sheet is replayed through the session's journal ([`replay`]), so a block moved to
//! another sheet leaves its rules and links on the source part and arrives on the destination's. A link that arrives
//! needs a hyperlink relationship in the destination sheet's relationships: one with the same target is reused,
//! otherwise one is made, and the relationship of a link that left is dropped when nothing on its sheet still uses it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use nitro_xml_opc::opc::{relationship_types as rt, relationships_part_for, Package, Relationship};
use nitro_xml_opc::write::PackageWriter;

use crate::cf::author::max_priority;
use crate::edit::cf_journal::{replay, split_ext, CfEvent, SimSheet};
use crate::edit::move_cells_cfdv::{link_attr, link_rid, parse_links, render_links, Link, LinkRel};
use crate::edit::sheet_refs::rename_in_xml;
use crate::edit::XlsxHost;
use crate::model::ActiveWorksheet;

use super::charts::SheetPlanCharts;
use super::fragments::direct_child_xml;
use super::sheet_source::SheetSources;
use super::table_parts::TablePlan;
use super::{owned_rels, RelSet};

/// A sheet's carried conditional formats and hyperlinks after the session's edits.
pub(super) struct SheetMarkup {
    pub conditional_formats: Vec<String>,
    /// The x14 rules of the extension list; `None` when they are as the file has them.
    pub ext_conditional_formats: Option<Vec<String>>,
    /// The whole `<hyperlinks>` element, empty for none; `None` leaves the usual path to write them.
    pub hyperlinks: Option<String>,
}

pub(super) struct CrossPlan {
    /// By sheet index. Empty when nothing changed conditional formats or moved links.
    pub markup: HashMap<usize, SheetMarkup>,
    /// Relationships of sheets (by index) that no chart or table plan writes: `(sheet part, relationships)`.
    pub own_rels: HashMap<usize, (String, RelSet)>,
}

/// The sheets, by id, a move to another sheet left or entered. One may have been deleted since.
fn moved(host: &XlsxHost) -> BTreeSet<u32> {
    host.cf_log
        .events()
        .into_iter()
        .filter_map(|e| match e {
            CfEvent::Move { from, to, .. } => Some([*from, *to]),
            _ => None,
        })
        .flatten()
        .collect()
}

/// The sheets that left the workbook but still take part in the journal: cells were cut or copied from them.
pub(super) fn departed(host: &XlsxHost) -> impl Iterator<Item = &ActiveWorksheet> {
    host.removed_sheets.values().filter(|s| {
        host.sheet_index_by_id(s.sheet_id).is_none() && host.cf_log.mentions(s.sheet_id)
    })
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

/// The sheets whose links this plan writes: those a move touched and those with edited links.
fn involved(host: &XlsxHost) -> BTreeSet<usize> {
    moved(host)
        .into_iter()
        .filter_map(|id| host.sheet_index_by_id(id))
        .chain(link_edited(host))
        .collect()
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
        // The model's links already name renamed sheets by their new names.
        let renamed = rename_in_xml(chunk, &host.sheet_renames);
        held.extend(parse_links(renamed.as_deref().unwrap_or(chunk), source)?);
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

/// The relationships of the source part of each sheet whose links this plan writes or that links were moved from (by
/// sheet id), read before the package is dropped.
pub(super) fn gather(
    package: &mut Package<'_>,
    host: &XlsxHost,
) -> Result<HashMap<u32, Vec<Relationship>>, String> {
    let mut out = HashMap::new();
    let live = involved(host).into_iter().map(|i| &host.sheets[i]);
    for sheet in live.chain(departed(host)) {
        if let Some(part) = sheet.part_name.as_deref() {
            out.insert(sheet.sheet_id, owned_rels(package, part)?);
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
    sheet_sources: &SheetSources<'_>,
    source_rels: HashMap<u32, Vec<Relationship>>,
    parts: &[&str],
    reused: &[bool],
    first_dxf: usize,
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
    let events = host.cf_log.events();
    if involved.is_empty() && events.is_empty() {
        return Ok(plan);
    }
    let none: Vec<Relationship> = Vec::new();
    let mut start: BTreeMap<u32, SimSheet> = BTreeMap::new();
    let live = host
        .sheets
        .iter()
        .zip(reused)
        .filter(|(_, reused)| **reused);
    let sources = live.map(|(s, _)| s).chain(departed(host));
    for sheet in sources {
        let xml = sheet
            .part_name
            .as_deref()
            .and_then(|p| sheet_sources.get(p));
        let chunks = xml.map(|x| direct_child_xml(x)).unwrap_or_default();
        let id = sheet.sheet_id;
        let mut links = Vec::new();
        if moved.contains(&id) {
            let rels = source_rels.get(&id).unwrap_or(&none);
            for (_, chunk) in chunks.iter().filter(|(name, _)| name == "hyperlinks") {
                links.extend(parse_links(chunk, rels)?);
            }
        }
        let named = |want: &'static str| {
            chunks
                .iter()
                .filter(move |(name, _)| name == want)
                .map(|(_, chunk)| chunk)
        };
        start.insert(
            id,
            SimSheet {
                name: String::new(),
                cf: (0..).zip(named("conditionalFormatting").cloned()).collect(),
                ext: named("extLst").flat_map(|x| split_ext(x)).collect(),
                links,
                priority: xml.map_or(0, |x| max_priority(x)),
            },
        );
    }
    // Every sheet takes part under the name it has now, also one with no part in the file.
    for sheet in host.sheets.iter().chain(departed(host)) {
        start
            .entry(sheet.sheet_id)
            .or_default()
            .name
            .clone_from(&sheet.name);
    }
    let original: HashMap<u32, HashSet<String>> = start
        .iter()
        .map(|(id, s)| {
            let ids = s.links.iter().filter_map(link_rid);
            (*id, ids.map(str::to_owned).collect())
        })
        .collect();
    let ext_before: HashMap<u32, Vec<String>> =
        start.iter().map(|(id, s)| (*id, s.ext.clone())).collect();
    let mut end = replay(&events, start, first_dxf)?;
    for (index, sheet) in host.sheets.iter().enumerate() {
        let Some(held) = end.get_mut(&sheet.sheet_id) else {
            continue;
        };
        let ext = std::mem::take(&mut held.ext);
        plan.markup.insert(
            index,
            SheetMarkup {
                conditional_formats: std::mem::take(&mut held.cf)
                    .into_iter()
                    .map(|(_, c)| c)
                    .collect(),
                ext_conditional_formats: (ext_before.get(&sheet.sheet_id) != Some(&ext))
                    .then_some(ext),
                hyperlinks: None,
            },
        );
    }

    let mut own: HashMap<usize, (String, RelSet)> = HashMap::new();
    for index in involved {
        let sheet = &host.sheets[index];
        let id = sheet.sheet_id;
        let sheet_end = &end[&id];
        let source: &[Relationship] = if reused[index] {
            source_rels.get(&id).map_or(&[], Vec::as_slice)
        } else {
            &[]
        };
        let kept: HashSet<&str> = sheet_end
            .links
            .iter()
            .filter(|l| l.native)
            .filter_map(link_rid)
            .collect();
        let orphaned: Vec<&str> = original[&id]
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
        if let Some(markup) = plan.markup.get_mut(&index) {
            markup.hyperlinks = Some(hyperlinks);
        }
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
