// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/write/tables.ts (tableXml, resolveTableColumns);
// the part, relationship and content-type bookkeeping for a table made or converted this session is
// not upstream. Changes listed in PROVENANCE.md.
//! Save the tables of a session: a table made by Format as Table gets a `xl/tables/tableN.xml`
//! part, a sheet relationship, a content-type override and a `<tablePart>`; a table converted to a
//! range loses all four. A table nobody touched keeps its part, relationship and `<tablePart>`
//! byte for byte, so a workbook saved after unrelated edits still carries its tables unchanged.

use std::collections::{HashMap, HashSet};

use nitro_xml_opc::opc::{relationship_types as rt, relationships_part_for, Package, Relationship};
use nitro_xml_opc::write::PackageWriter;
use nitro_xml_opc::xml::ns;

use crate::address::format_range;
use crate::edit::XlsxHost;
use crate::model::{ActiveWorksheet, CellAddress, CellRange, DumpCellValue};
use crate::table::Table;

use super::charts::{unique_part, SheetPlanCharts};
use super::xml_out::{attr_bool, attr_str, escape_attr, relative_target, XML_HEADER};
use super::{internal_target, owned_rels, RelSet};

const CT_TABLE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml";

/// Whether this session added or removed a table of `sheet`.
pub(super) fn changed(sheet: &ActiveWorksheet) -> bool {
    sheet
        .tables
        .iter()
        .any(|t| (t.part_name.is_none() && !t.removed) || (t.part_name.is_some() && t.removed))
}

/// The relationships the source package holds for each sheet whose tables changed (by sheet
/// index), read before the package is dropped.
pub(super) fn gather(
    package: &mut Package<'_>,
    host: &XlsxHost,
) -> Result<HashMap<usize, Vec<Relationship>>, String> {
    let mut out = HashMap::new();
    for (index, sheet) in host.sheets.iter().enumerate() {
        if !changed(sheet) {
            continue;
        }
        let Some(part) = sheet.part_name.as_deref() else {
            continue;
        };
        out.insert(index, owned_rels(package, part)?);
    }
    Ok(out)
}

/// What save does for one sheet whose tables changed.
pub(super) struct TablePlan {
    /// Relationship ids of the sheet's `<tablePart>`s, in order: the source's that stay, then new ones.
    pub rids: Vec<String>,
    new_parts: Vec<(String, String)>,
    removed_parts: Vec<String>,
    /// The sheet's relationships when no chart plan carries them.
    own_rels: Option<(String, RelSet)>,
}

fn source_table_rids(sheet_xml: &str) -> Vec<String> {
    let Some((_, chunk)) = super::fragments::direct_child_xml(sheet_xml)
        .into_iter()
        .find(|(name, _)| name == "tableParts")
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut rest = chunk.as_str();
    while let Some(at) = rest.find("<tablePart ") {
        rest = &rest[at..];
        let end = rest.find('>').unwrap_or(rest.len());
        let tag = &rest[..end];
        if let Some(i) = tag.find("id=\"") {
            let tail = &tag[i + 4..];
            if let Some(q) = tail.find('"') {
                out.push(tail[..q].to_owned());
            }
        }
        rest = &rest[end..];
    }
    out
}

/// Plan the tables of the sheet at `index` (its part is `sheet_part`; `reused` says the part is the
/// source's own). Rides on the sheet's chart plan when it has one, which then writes the relationships.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan(
    host: &XlsxHost,
    index: usize,
    sheet_part: &str,
    reused: bool,
    source_rels: Option<&Vec<Relationship>>,
    sheet_xml: Option<&str>,
    taken: &mut HashSet<String>,
    chart_plans: &mut HashMap<usize, SheetPlanCharts>,
) -> Result<TablePlan, String> {
    let sheet = &host.sheets[index];
    let source_rels: &[Relationship] = if reused {
        source_rels.map_or(&[], Vec::as_slice)
    } else {
        &[]
    };
    // The part of every source table relationship, by relationship id.
    let source: HashMap<String, String> = source_rels
        .iter()
        .filter(|r| r.type_ == rt::TABLE)
        .filter_map(|r| internal_target(sheet_part, r).map(|t| (r.id.clone(), t)))
        .collect();
    let mut removed_parts = Vec::new();
    let mut gone_rids: HashSet<String> = HashSet::new();
    for table in sheet.tables.iter().filter(|t| t.removed) {
        let Some(part) = &table.part_name else {
            continue;
        };
        let rid = source
            .iter()
            .find(|(_, target)| *target == part)
            .map(|(rid, _)| rid.clone())
            .ok_or_else(|| {
                format!(
                    "table {} ({part}) has no relationship on {sheet_part}; it cannot be removed",
                    table.display_name
                )
            })?;
        gone_rids.insert(rid);
        removed_parts.push(part.clone());
    }

    let (mut own, borrowed) = match chart_plans.get_mut(&index) {
        Some(plan) => (None, Some(plan)),
        None => {
            let mut rels = RelSet::reserving(source_rels);
            for rel in source_rels.iter().filter(|r| !gone_rids.contains(&r.id)) {
                rels.keep(rel);
            }
            (Some(rels), None)
        }
    };
    let mut rids: Vec<String> = sheet_xml
        .map(source_table_rids)
        .unwrap_or_default()
        .into_iter()
        .filter(|rid| !gone_rids.contains(rid))
        .collect();
    let rels: &mut RelSet = match (&mut own, borrowed) {
        (Some(own), _) => own,
        (None, Some(plan)) => {
            let rels = plan.rels_mut();
            for rid in &gone_rids {
                rels.remove(rid);
            }
            rels
        }
        (None, None) => unreachable!("either a chart plan or an own relationship set"),
    };

    let mut new_parts = Vec::new();
    for table in sheet
        .tables
        .iter()
        .filter(|t| t.part_name.is_none() && !t.removed)
    {
        let part = unique_part(taken, "xl/tables", "table");
        let rid = rels.add(rt::TABLE, relative_target(sheet_part, &part), false);
        new_parts.push((part, table_xml_for(sheet, table)));
        rids.push(rid);
    }
    Ok(TablePlan {
        rids,
        new_parts,
        removed_parts,
        own_rels: own.map(|rels| (sheet_part.to_owned(), rels)),
    })
}

impl TablePlan {
    /// The sheet's relationships, when this plan (and not a chart plan) writes them.
    pub(super) fn own_rels_mut(&mut self) -> Option<&mut RelSet> {
        self.own_rels.as_mut().map(|(_, rels)| rels)
    }
}

/// Write the new table parts, drop the removed ones and, when no chart plan does, the sheet's relationships.
pub(super) fn write(writer: &mut PackageWriter<'_>, plan: TablePlan) {
    for (part, xml) in plan.new_parts {
        writer.add_text(&part, xml, Some(CT_TABLE));
    }
    if !plan.removed_parts.is_empty() {
        let ct = writer.content_types_mut();
        for part in &plan.removed_parts {
            ct.overrides.remove(&format!("/{part}"));
            ct.overrides
                .remove(&format!("/{}", relationships_part_for(part)));
        }
        for part in &plan.removed_parts {
            writer.remove(part);
            writer.remove(&relationships_part_for(part));
        }
    }
    if let Some((sheet_part, rels)) = plan.own_rels {
        writer.add_text(relationships_part_for(&sheet_part), rels.xml(), None);
    }
}

/// The `<tableParts>` element for these relationship ids (empty when there are none).
pub(super) fn table_parts_xml(rids: &[String]) -> String {
    if rids.is_empty() {
        return String::new();
    }
    let parts: String = rids
        .iter()
        .map(|rid| format!("<tablePart r:id=\"{}\"/>", escape_attr(rid)))
        .collect();
    format!("<tableParts count=\"{}\">{parts}</tableParts>", rids.len())
}

/// Column names Excel will accept: they equal the header cells' text and are unique (case
/// insensitive). A header cell holding something other than text keeps the name the table had.
fn column_names(sheet: &ActiveWorksheet, table: &Table) -> Vec<String> {
    let width = (table.range.end.col - table.range.start.col + 1) as usize;
    let mut used: HashSet<String> = HashSet::new();
    (0..width)
        .map(|i| {
            let col = table.range.start.col + i as u32;
            let from_cell = table
                .header_row
                .then(|| {
                    sheet
                        .find_cell_pos(table.range.start.row, col)
                        .and_then(|p| match &sheet.cells[p].value {
                            DumpCellValue::String(s) if !s.trim().is_empty() => Some(s.to_string()),
                            _ => None,
                        })
                })
                .flatten();
            let mut name = from_cell
                .or_else(|| {
                    table
                        .columns
                        .get(i)
                        .filter(|n| !n.trim().is_empty())
                        .cloned()
                })
                .unwrap_or_else(|| format!("Column{}", i + 1));
            let base = name.clone();
            let mut n = 2;
            while !used.insert(name.to_lowercase()) {
                name = format!("{base}{n}");
                n += 1;
            }
            name
        })
        .collect()
}

fn table_xml_for(sheet: &ActiveWorksheet, table: &Table) -> String {
    table_xml(table, &column_names(sheet, table))
}

/// The table part for `table`, with `names` as its column names.
pub fn table_xml(table: &Table, names: &[String]) -> String {
    let range = format_range(&table.range);
    let filter = if table.auto_filter && table.header_row {
        let end = CellAddress {
            row: table.range.end.row - u32::from(table.totals_row),
            col: table.range.end.col,
        };
        let filter_range = CellRange {
            start: table.range.start,
            end,
        };
        format!("<autoFilter ref=\"{}\"/>", format_range(&filter_range))
    } else {
        String::new()
    };
    let columns: String = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            format!(
                "<tableColumn id=\"{}\" name=\"{}\"/>",
                i + 1,
                escape_attr(name)
            )
        })
        .collect();
    let style = format!(
        "<tableStyleInfo{}{}{}{}{}/>",
        attr_str("name", table.style_name.as_deref()),
        attr_bool("showFirstColumn", Some(table.show_first_column)),
        attr_bool("showLastColumn", Some(table.show_last_column)),
        attr_bool("showRowStripes", Some(table.show_row_stripes)),
        attr_bool("showColumnStripes", Some(table.show_column_stripes)),
    );
    let head = format!(
        " id=\"{}\" name=\"{}\" displayName=\"{}\" ref=\"{}\"{}{}",
        table.id,
        escape_attr(&table.name),
        escape_attr(&table.display_name),
        range,
        if table.header_row {
            ""
        } else {
            " headerRowCount=\"0\""
        },
        if table.totals_row {
            " totalsRowCount=\"1\""
        } else {
            " totalsRowShown=\"0\""
        },
    );
    format!(
        "{XML_HEADER}<table xmlns=\"{}\"{head}>{filter}<tableColumns count=\"{}\">{columns}</tableColumns>{style}</table>",
        ns::X,
        names.len()
    )
}
