// SPDX-License-Identifier: MIT
//! PivotTables made, changed or removed this session (#624): their definition, cache and records parts, the
//! relationships that reach them, and the workbook's `<pivotCaches>`. One that was not changed keeps its parts byte for
//! byte; only the range its cache reads follows a renamed sheet or moved cells.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use nitro_xml_opc::opc::relationship_types as rt;
use nitro_xml_opc::xml::{ns, parse_xml_str};

use super::charts::SheetPlanCharts;
use super::cross_markup::rels_for;
use super::table_parts::TablePlan;
use super::workbook_part::patch_pivot_caches;
use super::xml_out::relative_target;
use super::{
    internal_target, owned_rels, part_text, relationships_part_for, Package, PackageWriter, RelSet,
    Relationship,
};
use crate::address::format_range;
use crate::edit::XlsxHost;
use crate::model::CellRange;
use crate::pivot::PivotTable;
use crate::pivot_engine::{work_out, PivotCache};
use crate::pivot_xml::{
    cache_xml, custom_formats, definition_xml, records_xml, slicer_cache_id, PivotDef, PivotSource,
};
use crate::xml_util::{att, elements};

const CT_TABLE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotTable+xml";
const CT_CACHE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml";
const CT_RECORDS: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheRecords+xml";
const RT_RECORDS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotCacheRecords";

/// A cache as the opened file has it.
struct SourceCache {
    /// `cacheId` and relationship id in the workbook.
    book: Option<(u32, String)>,
    records: Option<(String, String)>,
    xml: Option<String>,
    /// The PivotTable parts that read it.
    users: Vec<String>,
}

/// What the opened file holds, read only when a PivotTable changed.
#[derive(Default)]
pub(super) struct Source {
    /// Sheets whose list of PivotTables changed.
    sheets: HashMap<usize, Vec<Relationship>>,
    caches: HashMap<String, SourceCache>,
    /// The PivotTable parts whose place on their sheet changed and nothing else.
    moved: HashMap<String, String>,
    next_id: u32,
}

/// A cache to write.
struct CacheJob {
    part: String,
    id: u32,
    records: String,
    records_rid: String,
    source: PivotSource,
    cache: Arc<PivotCache>,
    axes: BTreeSet<usize>,
    /// The number slicers know it by.
    slicers: Option<u32>,
}

struct TableJob {
    part: String,
    sheet: usize,
    at: usize,
    cache: usize,
}

#[derive(Default)]
pub(super) struct Plan {
    tables: Vec<TableJob>,
    caches: Vec<CacheJob>,
    writes: Vec<(String, String)>,
    removes: Vec<String>,
    /// New entries of `<pivotCaches>` (id, relationship id) and the relationship ids of the ones that go.
    add: Vec<(u32, String)>,
    drop: Vec<String>,
    /// For each PivotTable written again (its sheet's id, its name): the number its slicers name its data by.
    pub(super) slicer_ids: HashMap<(u32, String), u32>,
}

fn changed(host: &XlsxHost, index: usize) -> bool {
    let sheet = &host.sheets[index];
    host.pivot_log.changed(sheet.sheet_id) || sheet.pivot_tables.iter().any(|p| p.part.is_none())
}

/// Whether a PivotTable of the file that nobody changed stands on other cells now.
fn went(host: &XlsxHost, sheet: u32, p: &PivotTable) -> bool {
    let opened = host.pivot_log.opened(sheet).unwrap_or(&[]);
    let was = opened.iter().find(|o| o.part.is_some() && o.part == p.part);
    !p.authored && was.is_some_and(|was| was.location != p.location)
}

/// The definition with its `<location ref>` at `at`, every other byte kept.
fn with_location(xml: &str, at: &CellRange) -> Option<String> {
    let tag = xml.find("<location ").or_else(|| xml.find(":location "))?;
    let end = tag + xml[tag..].find('>')?;
    let from = tag + xml[tag..end].find(" ref=\"")? + " ref=\"".len();
    let to = from + xml[from..end].find('"')?;
    Some(format!(
        "{}{}{}",
        &xml[..from],
        format_range(at),
        &xml[to..]
    ))
}

pub(super) fn gather(
    package: &mut Package<'_>,
    host: &XlsxHost,
    book_part: &str,
    book_rels: &[Relationship],
    book_xml: Option<&str>,
) -> Result<Source, String> {
    let mut out = Source::default();
    for index in 0..host.sheets.len() {
        if changed(host, index) {
            let rels = match host.sheets[index].part_name.as_deref() {
                Some(part) => owned_rels(package, part)?,
                None => Vec::new(),
            };
            out.sheets.insert(index, rels);
        }
    }
    if out.sheets.is_empty() {
        return Ok(out);
    }
    let sheets = out.sheets.keys().map(|i| &host.sheets[*i]);
    for p in sheets.flat_map(|s| s.pivot_tables.iter().filter(|p| went(host, s.sheet_id, p))) {
        if let Some(part) = &p.part {
            if let Some(xml) = part_text(package, Some(part))? {
                out.moved.insert(part.clone(), xml);
            }
        }
    }
    let ids: Vec<(u32, String)> = book_xml.map(cache_ids).unwrap_or_default();
    out.next_id = ids.iter().map(|(id, _)| id + 1).max().unwrap_or(1);
    let tables: Vec<String> = package
        .part_names()
        .filter(|n| n.contains("pivotTables/") && !n.contains("_rels/"))
        .map(str::to_owned)
        .collect();
    for table in tables {
        let Some(part) = package
            .target_of_type(&table, rt::PIVOT_CACHE_DEFINITION)
            .map_err(|e| e.to_string())?
        else {
            continue;
        };
        if let Some(cache) = out.caches.get_mut(&part) {
            cache.users.push(table);
            continue;
        }
        let records = owned_rels(package, &part)?
            .iter()
            .find(|r| r.type_ == RT_RECORDS)
            .and_then(|r| Some((r.id.clone(), internal_target(&part, r)?)));
        let rid = book_rels
            .iter()
            .find(|r| internal_target(book_part, r).as_deref() == Some(part.as_str()))
            .map(|r| r.id.clone());
        let book = rid.and_then(|rid| ids.iter().find(|(_, r)| *r == rid).cloned());
        let xml = part_text(package, Some(&part))?;
        let cache = SourceCache {
            book,
            records,
            xml,
            users: vec![table],
        };
        out.caches.insert(part, cache);
    }
    Ok(out)
}

/// `(cacheId, r:id)` of every entry of the workbook's `<pivotCaches>`.
fn cache_ids(xml: &str) -> Vec<(u32, String)> {
    let Ok(doc) = parse_xml_str(xml) else {
        return Vec::new();
    };
    let list = elements(&doc.root).find(|e| e.local == "pivotCaches");
    let all = list.into_iter().flat_map(elements);
    all.filter_map(|e| {
        let id = att(Some(e), "cacheId")?.parse().ok()?;
        let rid = e.attrs.iter().find(|a| a.local == "id" && a.ns.is_some())?;
        Some((id, rid.value.clone()))
    })
    .collect()
}

fn unique(taken: &mut HashSet<String>, stem: &str) -> String {
    let mut n = 1;
    loop {
        let name = format!("{stem}{n}.xml");
        if taken.insert(name.clone()) {
            return name;
        }
        n += 1;
    }
}

fn axes(def: &PivotDef) -> impl Iterator<Item = usize> + '_ {
    let r = &def.report;
    let axes = r.rows.iter().chain(&r.cols).chain(&r.filters);
    axes.chain(&r.sliced).copied()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan(
    host: &XlsxHost,
    source: &Source,
    parts: &[&str],
    book_part: &str,
    book_rels: &mut RelSet,
    taken: &mut HashSet<String>,
    chart_plans: &mut HashMap<usize, SheetPlanCharts>,
    table_plans: &mut HashMap<usize, TablePlan>,
    own: &mut HashMap<usize, (String, RelSet)>,
) -> Plan {
    let mut plan = Plan::default();
    let mut next_id = source.next_id;
    // Parts that no longer read the cache they came with.
    let mut left: Vec<String> = Vec::new();
    let mut indexes: Vec<usize> = source.sheets.keys().copied().collect();
    indexes.sort_unstable();
    for index in indexes {
        let sheet = &host.sheets[index];
        let src_rels = &source.sheets[&index];
        for (at, p) in sheet.pivot_tables.iter().enumerate() {
            let (true, Ok(def), Some(cache)) = (p.authored, &p.def, &p.cache) else {
                follow_source(host, source, sheet.sheet_id, at, &mut plan);
                let xml = p.part.as_ref().and_then(|part| source.moved.get(part));
                if let Some((part, xml)) = p.part.as_ref().zip(xml) {
                    let next = with_location(xml, &p.location);
                    plan.writes.extend(next.map(|xml| (part.clone(), xml)));
                }
                continue;
            };
            let known = p
                .cache_part
                .as_ref()
                .and_then(|c| Some((c, source.caches.get(c)?)));
            let made = match known {
                Some((part, was)) => {
                    let done = plan.caches.iter().position(|c| c.part == *part);
                    done.unwrap_or_else(|| {
                        let (rid, records) = was.records.clone().unwrap_or_else(|| {
                            (
                                "rId1".to_owned(),
                                unique(taken, "xl/pivotCache/pivotCacheRecords"),
                            )
                        });
                        let id = was.book.as_ref().map_or_else(
                            || {
                                next_id += 1;
                                next_id - 1
                            },
                            |b| b.0,
                        );
                        plan.caches.push(CacheJob {
                            part: part.clone(),
                            id,
                            records,
                            records_rid: rid,
                            source: def.source.clone(),
                            cache: Arc::clone(cache),
                            axes: BTreeSet::new(),
                            slicers: was.xml.as_deref().and_then(slicer_cache_id),
                        });
                        plan.caches.len() - 1
                    })
                }
                None => {
                    let part = unique(taken, "xl/pivotCache/pivotCacheDefinition");
                    let records = unique(taken, "xl/pivotCache/pivotCacheRecords");
                    let target = relative_target(book_part, &part);
                    let rid = book_rels.add(rt::PIVOT_CACHE_DEFINITION, target, false);
                    plan.add.push((next_id, rid));
                    plan.caches.push(CacheJob {
                        part,
                        id: next_id,
                        records,
                        records_rid: "rId1".to_owned(),
                        source: def.source.clone(),
                        cache: Arc::clone(cache),
                        axes: BTreeSet::new(),
                        slicers: None,
                    });
                    next_id += 1;
                    plan.caches.len() - 1
                }
            };
            plan.caches[made].axes.extend(axes(def));
            let part = match &p.part {
                Some(part) => {
                    if known.is_none() {
                        left.push(part.clone());
                    }
                    part.clone()
                }
                None => {
                    let part = unique(taken, "xl/pivotTables/pivotTable");
                    let rels =
                        rels_for(index, parts[index], src_rels, chart_plans, table_plans, own);
                    rels.add(rt::PIVOT_TABLE, relative_target(parts[index], &part), false);
                    part
                }
            };
            plan.tables.push(TableJob {
                part,
                sheet: index,
                at,
                cache: made,
            });
        }
        // The ones the sheet no longer has.
        let was = host.pivot_log.opened(sheet.sheet_id).unwrap_or(&[]);
        for part in was.iter().filter_map(|p| p.part.as_ref()) {
            if sheet
                .pivot_tables
                .iter()
                .any(|p| p.part.as_ref() == Some(part))
            {
                continue;
            }
            if let Some(rel) = src_rels
                .iter()
                .find(|r| internal_target(parts[index], r).as_ref() == Some(part))
            {
                rels_for(index, parts[index], src_rels, chart_plans, table_plans, own)
                    .remove(&rel.id);
            }
            plan.removes.push(part.clone());
            left.push(part.clone());
        }
    }
    number_for_slicers(host, source, &mut plan);
    for (part, cache) in &source.caches {
        if cache.users.iter().all(|u| left.contains(u)) {
            plan.removes.push(part.clone());
            plan.removes
                .extend(cache.records.iter().map(|r| r.1.clone()));
            if let Some((_, rid)) = &cache.book {
                book_rels.remove(rid);
                plan.drop.push(rid.clone());
            }
        }
    }
    plan
}

/// Data that slicers filter needs a number of its own in the workbook, which their caches name.
fn number_for_slicers(host: &XlsxHost, source: &Source, plan: &mut Plan) {
    let links: Vec<_> = host.slicers.list.iter().filter_map(|s| s.pivot()).collect();
    let xml = source.caches.values().filter_map(|c| c.xml.as_deref());
    let mut next = xml.filter_map(slicer_cache_id).max().unwrap_or(0) + 1;
    for job in &plan.tables {
        let sheet = &host.sheets[job.sheet];
        let key = (sheet.sheet_id, sheet.pivot_tables[job.at].name.clone());
        if !links.iter().any(|l| l.tables.contains(&key)) {
            continue;
        }
        let id = *plan.caches[job.cache].slicers.get_or_insert_with(|| {
            next += 1;
            next - 1
        });
        plan.slicer_ids.insert(key, id);
    }
}

/// The range a PivotTable nobody changed reads its data from, when that moved or its sheet was renamed.
fn follow_source(host: &XlsxHost, source: &Source, sheet: u32, at: usize, plan: &mut Plan) {
    let Some(index) = host.sheet_index_by_id(sheet) else {
        return;
    };
    let p = &host.sheets[index].pivot_tables[at];
    let opened = host.pivot_log.opened(sheet).unwrap_or(&[]);
    let was = opened.iter().find(|o| o.part.is_some() && o.part == p.part);
    let (Ok(now), Some(Ok(was)), Some(part)) = (&p.def, was.map(|o| &o.def), &p.cache_part) else {
        return;
    };
    if now.source == was.source || plan.writes.iter().any(|(w, _)| w == part) {
        return;
    }
    let xml = source.caches.get(part).and_then(|c| c.xml.as_deref());
    if let Some(next) = xml.and_then(|xml| with_source(xml, &now.source)) {
        plan.writes.push((part.clone(), next));
    }
}

/// The cache definition with its `worksheetSource` reading `source`, every other byte kept.
fn with_source(xml: &str, source: &PivotSource) -> Option<String> {
    let name = xml.find("worksheetSource")?;
    let start = xml[..name].rfind('<')?;
    let end = name + xml[name..].find('>')?;
    let close = if xml[..end].ends_with('/') { "/" } else { "" };
    let tag = &xml[start..name + "worksheetSource".len()];
    Some(format!(
        "{}{tag} {}{close}{}",
        &xml[..start],
        source.attrs(),
        &xml[end..]
    ))
}

/// Ids of the number formats in the saved `styles.xml`.
fn format_ids(styles: Option<&str>) -> HashMap<String, u32> {
    let doc = styles.and_then(|xml| parse_xml_str(xml).ok());
    let all = doc.map(|doc| custom_formats(&doc.root)).unwrap_or_default();
    all.into_iter().map(|(id, code)| (code, id)).collect()
}

/// Write the parts, and give back `workbook.xml` with its `<pivotCaches>` when that changed.
pub(super) fn write(
    writer: &mut PackageWriter<'_>,
    host: &XlsxHost,
    plan: Plan,
    styles: Option<&str>,
    book_xml: Option<&str>,
) -> Result<Option<String>, String> {
    if plan.tables.is_empty() && plan.writes.is_empty() && plan.removes.is_empty() {
        return Ok(None);
    }
    let date1904 = host.workbook.date1904;
    let formats = format_ids(styles);
    let ids = |code: &str| formats.get(code).copied();
    for job in &plan.tables {
        let p = &host.sheets[job.sheet].pivot_tables[job.at];
        let cache = &plan.caches[job.cache];
        let def = p.def.as_ref().map_err(Clone::clone)?;
        let grid = work_out(&cache.cache, &def.report)?;
        let xml = definition_xml(
            &p.name,
            cache.id,
            def,
            &cache.cache,
            &grid,
            &p.location,
            &p.style,
            &ids,
        );
        writer.add_text(&job.part, xml, Some(CT_TABLE));
        let mut rels = RelSet::new();
        rels.add(
            rt::PIVOT_CACHE_DEFINITION,
            relative_target(&job.part, &cache.part),
            false,
        );
        writer.add_text(relationships_part_for(&job.part), rels.xml(), None);
    }
    for job in &plan.caches {
        let rid = Some(job.records_rid.as_str());
        let xml = cache_xml(
            &job.source,
            &job.cache,
            &job.axes,
            rid,
            job.slicers,
            date1904,
            &ids,
        );
        writer.add_text(&job.part, xml, Some(CT_CACHE));
        let records = records_xml(&job.cache, &job.axes, date1904);
        writer.add_text(&job.records, records, Some(CT_RECORDS));
        writer.add_text(
            relationships_part_for(&job.part),
            format!(
                "{}<Relationships xmlns=\"{}\"><Relationship Id=\"{}\" Type=\"{RT_RECORDS}\" Target=\"{}\"/></Relationships>",
                super::xml_out::XML_HEADER,
                ns::RELS,
                super::escape_attr(&job.records_rid),
                super::escape_attr(&relative_target(&job.part, &job.records)),
            ),
            None,
        );
    }
    for (part, xml) in plan.writes {
        if !plan.caches.iter().any(|c| c.part == part) {
            writer.replace(&part, xml.into_bytes());
        }
    }
    for part in plan.removes {
        let rels = relationships_part_for(&part);
        writer
            .content_types_mut()
            .overrides
            .remove(&format!("/{part}"));
        writer.remove(&part);
        writer.remove(&rels);
    }
    if plan.add.is_empty() && plan.drop.is_empty() {
        return Ok(None);
    }
    let book = book_xml.ok_or("The workbook part could not be read to list its PivotTables.")?;
    patch_pivot_caches(book, &plan.add, &plan.drop)
        .map(Some)
        .ok_or_else(|| "The workbook part could not be changed to list its PivotTables.".to_owned())
}
