// SPDX-License-Identifier: MIT
//! Save slicers (#1466): their parts, the lists that name them in the sheet and the workbook, and their boxes.
//!
//! A sheet whose slicers are as they were opened is left alone. Otherwise its slicer parts are written again from the
//! model (a slicer this editor cannot read is carried as it came), and a cache is written only when it is new or changed.
//! The boxes go into the drawing with the charts' ([`super::charts`]).

use std::collections::{BTreeMap, HashMap, HashSet};

use nitro_xml_opc::opc::{relationships_part_for, Package, Relationship};
use nitro_xml_opc::write::PackageWriter;

use crate::edit::slicers::file_anchor;
use crate::edit::XlsxHost;
use crate::model::DrawingAnchor;
use crate::slicer::{
    pivots_of, table_of, PivotLink, Slicer, SlicerSource, NS_DRAWING_SLICER, NS_X14, NS_X15,
    REL_SLICER, REL_SLICER_CACHE,
};

use crate::view::sheets_ref::AllSheetsRef;

use super::charts::{marker_xml, unique_part, SheetPlanCharts};
use super::cross_markup::rels_for;
use super::fragments::direct_child_xml;
use super::table_parts::TablePlan;
use super::workbook_part::{patch_defined_names, patch_ext_list};
use super::xml_out::{escape_attr, escape_text, relative_target, XML_HEADER};
use super::{internal_target, owned_rels, part_text, RelSet};

const CT_SLICER: &str = "application/vnd.ms-excel.slicer+xml";
const CT_CACHE: &str = "application/vnd.ms-excel.slicerCache+xml";
/// Extensions of a sheet that list its slicers: of tables, and of PivotTables.
const EXT_SHEET_TABLE: &str = "{3A4CF648-6AED-40f4-86FF-DC5316D8AED3}";
const EXT_SHEET_PIVOT: &str = "{A8765BA9-456A-4dab-B4F3-ACF838C121DE}";
/// The same for the workbook's caches.
const EXT_BOOK_TABLE: &str = "{46BE6895-7355-4a93-B00E-2C351335B9C9}";
const EXT_BOOK_PIVOT: &str = "{BBE1A952-AA13-448e-AADC-164F8A28A991}";
const EXT_TABLE_CACHE: &str = "{2F2917AC-EB37-4324-AD4E-5DD8C200BD13}";
/// Of a PivotTable's cache: "Hide items with no data".
const EXT_HIDE_NO_DATA: &str = "{470722E0-AACD-4C17-9CDC-17EF765DBC7E}";
const NS_MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

/// The slicers a save writes for the sheet at `index`: those whose table is still there.
fn live(host: &XlsxHost, index: usize) -> Vec<&Slicer> {
    host.slicers_on(index)
        .filter(|s| host.slicer_is_live(s))
        .collect()
}

fn opened(host: &XlsxHost, index: usize) -> Vec<&Slicer> {
    let id = host.sheets[index].sheet_id;
    host.slicers
        .opened()
        .iter()
        .filter(|s| s.sheet_id == id)
        .collect()
}

/// Whether the slicers of a sheet differ from the file's in more than their boxes.
fn relisted(host: &XlsxHost, index: usize) -> bool {
    let plain = |all: Vec<&Slicer>| -> Vec<Slicer> {
        let mut out: Vec<Slicer> = all.into_iter().cloned().collect();
        for s in &mut out {
            s.anchor.clone_from(&DrawingAnchor {
                from: Default::default(),
                to: None,
                ext: None,
                edit_as: Default::default(),
            });
        }
        out
    };
    plain(live(host, index)) != plain(opened(host, index))
}

/// Where each slicer of the file on the sheet at `index` goes, by name: `None` for one that is gone. The ones that stay
/// where the file has them are left out.
pub(super) fn boxes(host: &XlsxHost, index: usize) -> HashMap<String, Option<DrawingAnchor>> {
    let now = live(host, index);
    let sheet = &host.sheets[index];
    opened(host, index)
        .into_iter()
        .filter_map(|was| {
            let Some(s) = now.iter().find(|s| s.name == was.name) else {
                return Some((was.name.clone(), None));
            };
            let next = file_anchor(sheet, &s.anchor);
            (host.slicers.corner_at_open(&s.name) != Some(&next))
                .then(|| (s.name.clone(), Some(next)))
        })
        .collect()
}

/// The slicers of a sheet that have no box in the file yet.
pub(super) fn new_on(host: &XlsxHost, index: usize) -> Vec<&Slicer> {
    let was = opened(host, index);
    live(host, index)
        .into_iter()
        .filter(|s| !was.iter().any(|o| o.name == s.name))
        .collect()
}

/// The sheets that get a box they had not.
pub(super) fn sheets_with_new(host: &XlsxHost) -> impl Iterator<Item = usize> + '_ {
    let any = !host.slicers.is_empty();
    (0..host.sheets.len()).filter(move |i| any && !new_on(host, *i).is_empty())
}

/// The name of the slicer whose frame is in this piece of a drawing.
pub(super) fn name_in(chunk: &str) -> Option<String> {
    let at = chunk.find(":slicer ")?;
    let tag = &chunk[at..at + chunk[at..].find('>')?];
    let v = &tag[tag.find(" name=\"")? + 7..];
    crate::edit::chart_refs::xml_unescape(&v[..v.find('"')?])
}

/// The box of a new slicer.
pub(super) fn anchor_xml(host: &XlsxHost, s: &Slicer, shape_id: u32) -> Result<String, String> {
    let sheet = host
        .sheet_index_by_id(s.sheet_id)
        .and_then(|i| host.sheets.get(i))
        .ok_or_else(|| format!("slicer {} has no sheet", s.name))?;
    let a = file_anchor(sheet, &s.anchor);
    let to =
        a.to.as_ref()
            .ok_or_else(|| format!("slicer {} has no box", s.name))?;
    let (prefix, ns, what) = if s.is_pivot() {
        (
            "a14",
            "http://schemas.microsoft.com/office/drawing/2010/main",
            "This shape represents a slicer. Slicers are supported in Excel 2010 or later.",
        )
    } else {
        (
            "sle15",
            "http://schemas.microsoft.com/office/drawing/2012/slicer",
            "This shape represents a table slicer. Table slicers are supported in Excel 2013 or later.",
        )
    };
    let name = escape_attr(&s.name);
    let edit_as = a
        .edit_as
        .attr()
        .map_or(String::new(), |e| format!(" editAs=\"{e}\""));
    Ok(format!(
        "<xdr:twoCellAnchor xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"{edit_as}>{}{}<mc:AlternateContent xmlns:mc=\"{NS_MC}\" xmlns:{prefix}=\"{ns}\"><mc:Choice Requires=\"{prefix}\"><xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"{shape_id}\" name=\"{name}\"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm><a:graphic><a:graphicData uri=\"{NS_DRAWING_SLICER}\"><sle:slicer xmlns:sle=\"{NS_DRAWING_SLICER}\" name=\"{name}\"/></a:graphicData></a:graphic></xdr:graphicFrame></mc:Choice><mc:Fallback><xdr:sp macro=\"\" textlink=\"\"><xdr:nvSpPr><xdr:cNvPr id=\"0\" name=\"\"/><xdr:cNvSpPr><a:spLocks noTextEdit=\"1\"/></xdr:cNvSpPr></xdr:nvSpPr><xdr:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"1828800\" cy=\"2381250\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:solidFill><a:prstClr val=\"white\"/></a:solidFill><a:ln w=\"1\"><a:solidFill><a:prstClr val=\"green\"/></a:solidFill></a:ln></xdr:spPr><xdr:txBody><a:bodyPr vertOverflow=\"clip\" horzOverflow=\"clip\"/><a:lstStyle/><a:p><a:r><a:rPr lang=\"en-US\" sz=\"1100\"/><a:t>{}</a:t></a:r></a:p></xdr:txBody></xdr:sp></mc:Fallback></mc:AlternateContent><xdr:clientData/></xdr:twoCellAnchor>",
        marker_xml("from", &a.from),
        marker_xml("to", to),
        escape_text(what),
    ))
}

fn slicer_xml(s: &Slicer) -> String {
    let mut a = format!(
        " name=\"{}\" cache=\"{}\" caption=\"{}\"",
        escape_attr(&s.name),
        escape_attr(&s.cache),
        escape_attr(&s.caption)
    );
    let mut put = |k: &str, v: String| a.push_str(&format!(" {k}=\"{v}\""));
    if let Some(n) = s.start_item {
        put("startItem", n.to_string());
    }
    if s.columns != 1 {
        put("columnCount", s.columns.to_string());
    }
    if !s.show_caption {
        put("showCaption", "0".into());
    }
    if s.level != 0 {
        put("level", s.level.to_string());
    }
    if let Some(style) = &s.style {
        put("style", escape_attr(style));
    }
    if s.locked {
        put("lockedPosition", "1".into());
    }
    put("rowHeight", s.row_height.to_string());
    format!("<slicer{a}/>")
}

fn cache_xml(host: &XlsxHost, s: &Slicer, pivots: &PivotIds) -> Result<String, String> {
    let (table, column) = match &s.source {
        SlicerSource::Table { table, column } => (table, column),
        SlicerSource::Pivot(link) => return pivot_cache_xml(host, s, link, pivots),
    };
    let source = table_of(AllSheetsRef::Dense(&host.sheets), s)
        .and_then(|(_, _, t, col)| t.columns.get(col as usize).cloned())
        .ok_or_else(|| format!("slicer {} has no column", s.name))?;
    let mut a = format!(" tableId=\"{table}\" column=\"{column}\"");
    if s.descending {
        a.push_str(" sortOrder=\"descending\"");
    }
    if !s.custom_list_sort {
        a.push_str(" customListSort=\"0\"");
    }
    if s.cross_filter != Default::default() {
        a.push_str(&format!(" crossFilter=\"{}\"", s.cross_filter.as_str()));
    }
    Ok(format!(
        "{XML_HEADER}<slicerCacheDefinition xmlns=\"{NS_X14}\" xmlns:mc=\"{NS_MC}\" mc:Ignorable=\"x\" xmlns:x=\"{}\" name=\"{}\" sourceName=\"{}\"><extLst><x:ext uri=\"{EXT_TABLE_CACHE}\" xmlns:x15=\"{NS_X15}\"><x15:tableSlicerCache{a}/></x:ext></extLst></slicerCacheDefinition>",
        nitro_xml_opc::xml::ns::X,
        escape_attr(&s.cache),
        escape_attr(&source),
    ))
}

fn pivot_cache_xml(
    host: &XlsxHost,
    s: &Slicer,
    link: &PivotLink,
    pivots: &PivotIds,
) -> Result<String, String> {
    let sheets = AllSheetsRef::Dense(&host.sheets);
    let every = PivotLink {
        hide_no_data: false,
        ..link.clone()
    };
    let (mut items, _) = crate::edit::pivot_slicers::items(&host.workbook, sheets, &every, true)
        .ok_or_else(|| format!("slicer {} has no field", s.name))?;
    if s.descending {
        items.reverse();
    }
    let live: Vec<(u32, &str)> = pivots_of(sheets, link)
        .into_iter()
        .map(|(i, at)| {
            let sheet = &host.sheets[i];
            (sheet.sheet_id, sheet.pivot_tables[at].name.as_str())
        })
        .collect();
    let id = live
        .iter()
        .find_map(|(id, name)| pivots.get(&(*id, (*name).to_owned())).copied())
        .or(link.cache_id)
        .ok_or_else(|| format!("the data of slicer {} has no number", s.name))?;
    let tables: String = live
        .iter()
        .map(|(id, name)| {
            format!(
                "<pivotTable tabId=\"{id}\" name=\"{}\"/>",
                escape_attr(name)
            )
        })
        .collect();
    let mut a = String::new();
    if s.descending {
        a.push_str(" sortOrder=\"descending\"");
    }
    if !s.custom_list_sort {
        a.push_str(" customListSort=\"0\"");
    }
    if !link.show_missing {
        a.push_str(" showMissing=\"0\"");
    }
    if s.cross_filter != Default::default() {
        a.push_str(&format!(" crossFilter=\"{}\"", s.cross_filter.as_str()));
    }
    let list: String = items
        .iter()
        .map(|i| {
            let flag = |on: bool, text: &'static str| if on { text } else { "" };
            format!(
                "<i x=\"{}\"{}{}/>",
                i.at,
                flag(i.button.selected, " s=\"1\""),
                flag(!i.button.data, " nd=\"1\"")
            )
        })
        .collect();
    let ext = if link.hide_no_data {
        format!("<extLst><x:ext uri=\"{EXT_HIDE_NO_DATA}\" xmlns:x15=\"{NS_X15}\"><x15:slicerCacheHideItemsWithNoData/></x:ext></extLst>")
    } else {
        String::new()
    };
    Ok(format!(
        "{XML_HEADER}<slicerCacheDefinition xmlns=\"{NS_X14}\" xmlns:mc=\"{NS_MC}\" mc:Ignorable=\"x\" xmlns:x=\"{}\" name=\"{}\" sourceName=\"{}\"><pivotTables>{tables}</pivotTables><data><tabular pivotCacheId=\"{id}\"{a}><items count=\"{}\">{list}</items></tabular></data>{ext}</slicerCacheDefinition>",
        nitro_xml_opc::xml::ns::X,
        escape_attr(&s.cache),
        escape_attr(&link.field),
        items.len(),
    ))
}

/// What the source package holds that a save of changed slicers needs.
#[derive(Default)]
pub(super) struct Source {
    /// Relationships of the sheets whose slicers changed, and the text of the slicer parts they name.
    sheets: HashMap<usize, Vec<Relationship>>,
    parts: HashMap<String, String>,
}

pub(super) fn gather(package: &mut Package<'_>, host: &XlsxHost) -> Result<Source, String> {
    let mut out = Source::default();
    if host.slicers.is_empty() {
        return Ok(out);
    }
    for (index, sheet) in host.sheets.iter().enumerate() {
        if !relisted(host, index) {
            continue;
        }
        let rels = match &sheet.part_name {
            Some(part) => owned_rels(package, part)?,
            None => Vec::new(),
        };
        if let Some(part) = &sheet.part_name {
            for rel in rels.iter().filter(|r| r.type_ == REL_SLICER) {
                if let Some(target) = internal_target(part, rel) {
                    if let Some(text) = part_text(package, Some(&target))? {
                        out.parts.insert(target, text);
                    }
                }
            }
        }
        out.sheets.insert(index, rels);
    }
    Ok(out)
}

/// For each PivotTable a save writes again (its sheet's id, its name): the number of its data ([`super::pivot_parts`]).
pub(super) type PivotIds = HashMap<(u32, String), u32>;

#[derive(Default)]
pub(super) struct Plan {
    /// By sheet index: the extensions that list its slicer parts, in place of the ones it came with.
    pub lists: HashMap<usize, String>,
    writes: Vec<(String, String, &'static str)>,
    removes: Vec<String>,
    /// Caches to list in the workbook: whether of a table, the relationship id and the cache's name.
    add: Vec<(bool, String, String)>,
    /// Relationship ids and names of the caches that go.
    drop: Vec<(String, String)>,
}

/// Whether the sheet at `index` has to be written because of its slicers.
pub(super) fn changed(host: &XlsxHost, index: usize) -> bool {
    !host.slicers.is_empty() && (relisted(host, index) || !new_on(host, index).is_empty())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan(
    host: &XlsxHost,
    source: &Source,
    parts: &[&str],
    book_part: &str,
    source_book_rels: &[Relationship],
    book_rels: &mut RelSet,
    taken: &mut HashSet<String>,
    chart_plans: &mut HashMap<usize, SheetPlanCharts>,
    table_plans: &mut HashMap<usize, TablePlan>,
    own: &mut HashMap<usize, (String, RelSet)>,
    pivots: &PivotIds,
) -> Result<Plan, String> {
    let mut plan = Plan::default();
    if host.slicers.is_empty() {
        return Ok(plan);
    }
    let mut indexes: Vec<usize> = source.sheets.keys().copied().collect();
    indexes.sort_unstable();
    for index in indexes {
        let src_rels = &source.sheets[&index];
        let was = opened(host, index);
        let now = live(host, index);
        let mut list = String::new();
        for pivot in [true, false] {
            let mut had: Vec<&String> = was
                .iter()
                .filter(|s| s.is_pivot() == pivot)
                .filter_map(|s| s.part.as_ref())
                .collect();
            had.dedup();
            let mut body = String::new();
            // Slicers this editor could not read stay as they came.
            for part in &had {
                for (_, xml) in source
                    .parts
                    .get(*part)
                    .map(|x| direct_child_xml(x))
                    .unwrap_or_default()
                {
                    let known = xml
                        .split_once(" name=\"")
                        .and_then(|(_, v)| v.split('"').next())
                        .and_then(crate::edit::chart_refs::xml_unescape)
                        .is_some_and(|n| was.iter().any(|s| s.name == n));
                    if !known {
                        body.push_str(&xml);
                    }
                }
            }
            for s in now.iter().filter(|s| s.is_pivot() == pivot) {
                body.push_str(&slicer_xml(s));
            }
            let keep = (!body.is_empty())
                .then(|| had.first().map(|p| (*p).clone()))
                .flatten();
            let rels = rels_for(index, parts[index], src_rels, chart_plans, table_plans, own);
            for part in had.iter().filter(|p| Some(**p) != keep.as_ref()) {
                if let Some(rel) = src_rels
                    .iter()
                    .find(|r| internal_target(parts[index], r).as_ref() == Some(*part))
                {
                    rels.remove(&rel.id);
                }
                plan.removes.push((*part).clone());
            }
            if body.is_empty() {
                continue;
            }
            let (part, rid) = match &keep {
                Some(part) => {
                    let rel = src_rels
                        .iter()
                        .find(|r| internal_target(parts[index], r).as_ref() == Some(part))
                        .ok_or_else(|| format!("{part} has no relationship"))?;
                    (part.clone(), rel.id.clone())
                }
                None => {
                    let part = unique_part(taken, "xl/slicers", "slicer");
                    let rid = rels.add(REL_SLICER, relative_target(parts[index], &part), false);
                    (part, rid)
                }
            };
            let xml = format!(
                "{XML_HEADER}<slicers xmlns=\"{NS_X14}\" xmlns:x=\"{}\">{body}</slicers>",
                nitro_xml_opc::xml::ns::X
            );
            plan.writes.push((part, xml, CT_SLICER));
            let r = nitro_xml_opc::xml::ns::R;
            let inner = format!(
                "<x14:slicerList><x14:slicer r:id=\"{rid}\" xmlns:r=\"{r}\"/></x14:slicerList>"
            );
            list.push_str(&if pivot {
                format!("<ext uri=\"{EXT_SHEET_PIVOT}\" xmlns:x14=\"{NS_X14}\">{inner}</ext>")
            } else {
                format!(
                    "<ext uri=\"{EXT_SHEET_TABLE}\" xmlns:x15=\"{NS_X15}\">{}</ext>",
                    inner.replacen(
                        "<x14:slicerList>",
                        &format!("<x14:slicerList xmlns:x14=\"{NS_X14}\">"),
                        1
                    )
                )
            });
        }
        plan.lists.insert(index, list);
    }
    // The caches: one for each name still in use.
    let mut used: BTreeMap<&str, &Slicer> = BTreeMap::new();
    for index in 0..host.sheets.len() {
        for s in live(host, index) {
            used.entry(&s.cache).or_insert(s);
        }
    }
    for s in used.values() {
        // A PivotTable written again numbers its values anew.
        let renumbered = s
            .pivot()
            .is_some_and(|l| l.tables.iter().any(|t| pivots.contains_key(t)));
        let same = |o: &&Slicer| {
            (o.descending, o.cross_filter, o.custom_list_sort, &o.source)
                == (s.descending, s.cross_filter, s.custom_list_sort, &s.source)
        };
        let before = host.slicers.opened().iter().find(|o| o.cache == s.cache);
        match (&s.cache_part, before) {
            (Some(_), Some(o)) if same(&o) && !renumbered => {}
            (Some(part), _) => {
                plan.writes
                    .push((part.clone(), cache_xml(host, s, pivots)?, CT_CACHE))
            }
            (None, _) => {
                let part = unique_part(taken, "xl/slicerCaches", "slicerCache");
                let rid = book_rels.add(REL_SLICER_CACHE, relative_target(book_part, &part), false);
                plan.writes
                    .push((part, cache_xml(host, s, pivots)?, CT_CACHE));
                plan.add.push((!s.is_pivot(), rid, s.cache.clone()));
            }
        }
    }
    let mut gone: Vec<(&String, &str)> = host
        .slicers
        .opened()
        .iter()
        .filter(|s| !used.contains_key(s.cache.as_str()))
        .filter_map(|s| Some((s.cache_part.as_ref()?, s.cache.as_str())))
        .collect();
    gone.dedup();
    for (part, name) in gone {
        if let Some(rel) = source_book_rels
            .iter()
            .find(|r| internal_target(book_part, r).as_ref() == Some(part))
        {
            book_rels.remove(&rel.id);
            plan.drop.push((rel.id.clone(), name.to_owned()));
        }
        plan.removes.push(part.clone());
    }
    Ok(plan)
}

/// Write the parts, and give the workbook's text with its caches listed (`None` when the list stays).
pub(super) fn write(
    writer: &mut PackageWriter<'_>,
    plan: Plan,
    book_xml: Option<&str>,
) -> Result<Option<String>, String> {
    for (part, xml, ct) in plan.writes {
        writer.add_text(&part, xml, Some(ct));
    }
    for part in plan.removes {
        writer
            .content_types_mut()
            .overrides
            .remove(&format!("/{part}"));
        writer.remove(&part);
        writer.remove(&relationships_part_for(&part));
    }
    if plan.add.is_empty() && plan.drop.is_empty() {
        return Ok(None);
    }
    let bad = || "The workbook part could not be changed to list its slicers.".to_owned();
    let mut book = book_xml.ok_or_else(bad)?.to_owned();
    let gone: Vec<&str> = plan.drop.iter().map(|(rid, _)| rid.as_str()).collect();
    for table in [false, true] {
        let entries: String = plan
            .add
            .iter()
            .filter(|(t, _, _)| *t == table)
            .map(|(_, rid, _)| {
                format!(
                    "<x14:slicerCache xmlns:x14=\"{NS_X14}\" xmlns:r=\"{}\" r:id=\"{}\"/>",
                    nitro_xml_opc::xml::ns::R,
                    escape_attr(rid)
                )
            })
            .collect();
        let (uri, prefix, ns) = if table {
            (EXT_BOOK_TABLE, "x15", NS_X15)
        } else {
            (EXT_BOOK_PIVOT, "x14", NS_X14)
        };
        book = patch_ext_list(
            &book,
            uri,
            (
                &format!("{prefix}:slicerCaches"),
                &format!("xmlns:{prefix}=\"{ns}\""),
            ),
            &entries,
            &gone,
        )
        .ok_or_else(bad)?;
    }
    let add: Vec<(&str, &str)> = plan
        .add
        .iter()
        .map(|(_, _, n)| (n.as_str(), "#N/A"))
        .collect();
    let drop: Vec<&str> = plan.drop.iter().map(|(_, n)| n.as_str()).collect();
    patch_defined_names(&book, &add, &drop)
        .map(Some)
        .ok_or_else(bad)
}
