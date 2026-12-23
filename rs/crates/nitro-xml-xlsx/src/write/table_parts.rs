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
use crate::model::{ActiveWorksheet, DumpCellValue};
use crate::table::Table;

use super::charts::{unique_part, SheetPlanCharts};
use super::xml_out::{attr_bool, attr_str, escape_attr, escape_text, relative_target, XML_HEADER};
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
        new_parts.push((part, table_xml_for(sheet, table)?));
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

fn table_xml_for(sheet: &ActiveWorksheet, table: &Table) -> Result<String, String> {
    table_xml(sheet, table, &column_names(sheet, table))
}

/// The `<autoFilter>` of a table: its range, filter criteria and last sort. Empty when the table shows no buttons.
fn filter_xml(table: &Table) -> String {
    table
        .filter_model()
        .map(|af| super::sheet_props::auto_filter_element(&af))
        .unwrap_or_default()
}

fn style_info_xml(table: &Table) -> String {
    format!(
        "<tableStyleInfo{}{}{}{}{}/>",
        attr_str("name", table.style_name.as_deref()),
        attr_bool("showFirstColumn", Some(table.show_first_column)),
        attr_bool("showLastColumn", Some(table.show_last_column)),
        attr_bool("showRowStripes", Some(table.show_row_stripes)),
        attr_bool("showColumnStripes", Some(table.show_column_stripes)),
    )
}

/// The end of the element named `name` that starts at `from` in `xml` (`<name .../>` or `<name ...>...</name>`).
fn element_end(xml: &str, name: &str, from: usize) -> Option<usize> {
    let bytes = xml.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = from;
    while i < bytes.len() {
        match (quote, bytes[i]) {
            (Some(q), b) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(bytes[i]),
            (None, b'>') => {
                if bytes[i - 1] == b'/' {
                    return Some(i + 1);
                }
                let close = format!("</{name}>");
                return xml[i..].find(&close).map(|at| i + at + close.len());
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// The byte span of the first `<name>` element in `xml` at or after `from`.
fn element_span(xml: &str, name: &str, from: usize) -> Result<Option<(usize, usize)>, String> {
    let open = format!("<{name}");
    let mut at = from;
    while let Some(found) = xml[at..].find(&open) {
        let start = at + found;
        let after = xml.as_bytes().get(start + open.len()).copied();
        if matches!(after, Some(b' ' | b'/' | b'>' | b'\t' | b'\r' | b'\n')) {
            let end = element_end(xml, name, start + open.len())
                .ok_or_else(|| format!("the table part's <{name}> element is not closed"))?;
            return Ok(Some((start, end)));
        }
        at = start + open.len();
    }
    Ok(None)
}

/// `xml` with its first `<name>` element replaced by `with`. A part that has no `tableStyleInfo` gets one
/// directly after `</tableColumns>`, where CT_Table puts it (before its `<extLst>`, never inside a column's).
fn replace_element(xml: &str, name: &str, with: &str) -> Result<String, String> {
    if let Some((start, end)) = element_span(xml, name, 0)? {
        return Ok(format!("{}{with}{}", &xml[..start], &xml[end..]));
    }
    if name == "autoFilter" {
        return Err("the table part has no <autoFilter> element to rewrite".into());
    }
    let at = xml
        .find("</tableColumns>")
        .map(|i| i + "</tableColumns>".len())
        .ok_or("the table part has no </tableColumns> end tag (a prefixed table part is not rewritten)")?;
    Ok(format!("{}{with}{}", &xml[..at], &xml[at..]))
}

/// `xml` without a table-level `<sortState>` (a sibling of `<autoFilter>`, before `<tableColumns>`). The one
/// inside `<autoFilter>` is not touched.
fn drop_table_sort_state(xml: &str) -> Result<String, String> {
    let columns = xml.find("<tableColumns").unwrap_or(xml.len());
    let mut at = 0;
    while let Some((start, end)) = element_span(xml, "sortState", at)? {
        if start >= columns {
            break;
        }
        let inside_filter =
            element_span(xml, "autoFilter", 0)?.is_some_and(|(fs, fe)| start > fs && end <= fe);
        if !inside_filter {
            return Ok(format!("{}{}", &xml[..start], &xml[end..]));
        }
        at = end;
    }
    Ok(xml.to_owned())
}

/// `tag` (an element's text, opening tag first) with the attribute `name` of its opening tag set to `value`, or
/// without it for `None`.
fn with_attr(tag: &str, name: &str, value: Option<&str>) -> Result<String, String> {
    let bytes = tag.as_bytes();
    let mut quote: Option<u8> = None;
    let mut end = None;
    let mut found: Option<(usize, usize)> = None;
    let mut i = 0;
    while i < bytes.len() {
        match (quote, bytes[i]) {
            (Some(q), b) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'>') => {
                end = Some(if bytes[i - 1] == b'/' { i - 1 } else { i });
                break;
            }
            (None, b'"' | b'\'') => quote = Some(bytes[i]),
            (None, b' ' | b'\t' | b'\r' | b'\n') if found.is_none() => {
                let rest = &tag[i + 1..];
                let open = rest
                    .strip_prefix(name)
                    .and_then(|r| r.strip_prefix('='))
                    .and_then(|r| r.chars().next().filter(|q| matches!(q, '"' | '\'')));
                if let Some(q) = open {
                    let from = i + 1 + name.len() + 2;
                    let close = tag[from..]
                        .find(q)
                        .ok_or_else(|| format!("the attribute {name} is not closed"))?;
                    found = Some((i, from + close + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    let end = end.ok_or("an opening tag of the table part is not closed")?;
    let text = value.map_or(String::new(), |v| format!(" {name}=\"{}\"", escape_attr(v)));
    Ok(match found {
        Some((from, to)) => format!("{}{text}{}", &tag[..from], &tag[to..]),
        None => format!("{}{text}{}", tag[..end].trim_end(), &tag[end..]),
    })
}

fn attr_of(tag: &str, name: &str) -> Option<String> {
    let doc = nitro_xml_opc::xml::parse_xml_str(tag).ok()?;
    crate::xml_util::att(Some(&*doc), name).map(str::to_owned)
}

/// The number SUBTOTAL uses for each function a totals row offers, and the name the part gives it.
const TOTALS: &[(u32, &str)] = &[
    (101, "average"),
    (102, "countNums"),
    (103, "count"),
    (104, "max"),
    (105, "min"),
    (107, "stdDev"),
    (109, "sum"),
    (110, "var"),
];

/// What a totals cell means to its column in the part.
#[derive(Debug, PartialEq)]
enum TotalsCell {
    Empty,
    Label(String),
    Function(&'static str),
    Formula(String),
}

fn totals_cell(sheet: &ActiveWorksheet, table: &Table, i: usize) -> TotalsCell {
    let Some(cell) = sheet
        .find_cell_pos(table.range.end.row, table.range.start.col + i as u32)
        .map(|p| &sheet.cells[p])
    else {
        return TotalsCell::Empty;
    };
    if let Some(formula) = &cell.formula {
        let column = crate::edit::table_refs::structured_text(
            &table.display_name,
            &crate::formula::StructuredRef {
                table: None,
                specials: Vec::new(),
                column: table.columns.get(i).cloned(),
                column2: None,
            },
        );
        let known = TOTALS
            .iter()
            .find(|(n, _)| formula.eq_ignore_ascii_case(&format!("SUBTOTAL({n},{column})")));
        return match known {
            Some((_, name)) => TotalsCell::Function(name),
            None => TotalsCell::Formula(formula.clone()),
        };
    }
    match &cell.value {
        DumpCellValue::Null => TotalsCell::Empty,
        DumpCellValue::String(s) => TotalsCell::Label(s.to_string()),
        // A value typed over a total: the part can only say so as a formula.
        DumpCellValue::Number(n) => TotalsCell::Formula(n.to_string()),
        DumpCellValue::NumberRaw(n) => TotalsCell::Formula(n.to_string()),
        DumpCellValue::Bool(b) => TotalsCell::Formula(b.to_string().to_uppercase()),
        _ => TotalsCell::Empty,
    }
}

/// The formula every data cell of column `i` holds, word for word: the part names it, so Excel gives it to new rows.
fn calculated_formula(sheet: &ActiveWorksheet, table: &Table, i: usize) -> Option<String> {
    let col = table.range.start.col + i as u32;
    let at = |row: u32| {
        sheet
            .find_cell_pos(row, col)
            .and_then(|p| sheet.cells[p].formula.as_deref())
    };
    let (first, last) = (table.first_data_row(), table.last_data_row());
    let formula = at(first)?;
    (first..=last)
        .all(|row| at(row) == Some(formula))
        .then(|| formula.to_owned())
}

/// The `<tableColumn>` of column `i`: the source part's own element (with whatever else it says about the column), with
/// the name and the totals as they are now, or a new one.
fn column_xml(
    sheet: &ActiveWorksheet,
    table: &Table,
    i: usize,
    name: &str,
    source: Option<&str>,
) -> Result<String, String> {
    let id = table.column_ids.get(i).copied().unwrap_or(i as u32 + 1);
    let (mut xml, new) = match source {
        Some(xml) => (xml.to_owned(), false),
        None => (format!("<tableColumn id=\"{id}\"/>"), true),
    };
    // Excel writes a line break in a name this way.
    let name = name.replace("\r\n", "\n").replace('\n', "_x000a_");
    if attr_of(&xml, "name").map(|n| n.replace('\n', "_x000a_")) != Some(name.clone()) {
        xml = with_attr(&xml, "name", Some(&name))?;
    }
    if new {
        if let Some(formula) = calculated_formula(sheet, table, i) {
            let tag = xml.trim_end_matches("/>").to_owned();
            xml = format!(
                "{tag}><calculatedColumnFormula>{}</calculatedColumnFormula></tableColumn>",
                escape_text(&formula)
            );
        }
    }
    if !table.totals_row {
        return Ok(xml);
    }
    let told = match (
        attr_of(&xml, "totalsRowFunction").as_deref(),
        attr_of(&xml, "totalsRowLabel"),
    ) {
        (None | Some("none"), None) => TotalsCell::Empty,
        (None | Some("none"), Some(label)) => TotalsCell::Label(label),
        (Some("custom"), _) => {
            let formula = element_span(&xml, "totalsRowFormula", 0)?.map(|(from, to)| {
                let inner = &xml[from..to];
                let open = inner.find('>').map_or(0, |at| at + 1);
                let close = inner.rfind("</").unwrap_or(inner.len());
                crate::edit::chart_refs::xml_unescape(&inner[open..close.max(open)])
                    .unwrap_or_default()
            });
            TotalsCell::Formula(formula.unwrap_or_default())
        }
        (Some(f), _) => TOTALS
            .iter()
            .find(|(_, name)| *name == f)
            .map_or(TotalsCell::Empty, |(_, name)| TotalsCell::Function(name)),
    };
    let now = totals_cell(sheet, table, i);
    if now == told {
        return Ok(xml);
    }
    if let Some((from, to)) = element_span(&xml, "totalsRowFormula", 0)? {
        xml = format!("{}{}", &xml[..from], &xml[to..]);
    }
    let (label, function) = match &now {
        TotalsCell::Empty => (None, None),
        TotalsCell::Label(text) => (Some(text.as_str()), None),
        TotalsCell::Function(name) => (None, Some(*name)),
        TotalsCell::Formula(_) => (None, Some("custom")),
    };
    xml = with_attr(&xml, "totalsRowLabel", label)?;
    xml = with_attr(&xml, "totalsRowFunction", function)?;
    if let TotalsCell::Formula(formula) = &now {
        let child = format!(
            "<totalsRowFormula>{}</totalsRowFormula>",
            escape_text(formula)
        );
        // CT_TableColumn: calculatedColumnFormula, totalsRowFormula, then the rest.
        xml = if xml.ends_with("/>") {
            format!("{}>{child}</tableColumn>", xml.trim_end_matches("/>"))
        } else {
            let at = match element_span(&xml, "calculatedColumnFormula", 0)? {
                Some((_, to)) => to,
                None => xml.find('>').map_or(xml.len(), |i| i + 1),
            };
            format!("{}{child}{}", &xml[..at], &xml[at..])
        };
    }
    Ok(xml)
}

/// The `<tableColumns>` of `table`, keeping the elements `source` (the part as it was) has for its columns.
fn columns_xml(
    sheet: &ActiveWorksheet,
    table: &Table,
    names: &[String],
    source: Option<&str>,
) -> Result<String, String> {
    let mut known: HashMap<u32, String> = HashMap::new();
    if let Some((from, to)) = source.map_or(Ok(None), |xml| element_span(xml, "tableColumns", 0))? {
        let list = &source.unwrap_or_default()[from..to];
        let mut at = 0;
        while let Some((start, end)) = element_span(list, "tableColumn", at)? {
            let element = &list[start..end];
            if let Some(id) = attr_of(element, "id").and_then(|id| id.parse().ok()) {
                known.entry(id).or_insert_with(|| element.to_owned());
            }
            at = end;
        }
    }
    let mut out = String::new();
    for (i, name) in names.iter().enumerate() {
        let own = table.column_ids.get(i).and_then(|id| known.get(id));
        out.push_str(&column_xml(sheet, table, i, name, own.map(String::as_str))?);
    }
    Ok(format!(
        "<tableColumns count=\"{}\">{out}</tableColumns>",
        names.len()
    ))
}

/// The parts of tables read from the file that were changed this session, with their new text: the source part with its
/// range, names, columns, `<autoFilter>` and `<tableStyleInfo>` as they are now and nothing else touched.
pub(super) fn edited_parts(
    package: &mut Package<'_>,
    host: &XlsxHost,
) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for sheet in &host.sheets {
        for table in &sheet.tables {
            let (Some(part), true, false) = (&table.part_name, table.part_edited, table.removed)
            else {
                continue;
            };
            let source = package
                .text(part)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("table part {part} is missing from the package"))?
                .to_owned();
            let xml = edited_part(sheet, table, source).map_err(|e| format!("{part}: {e}"))?;
            out.push((part.clone(), xml));
        }
    }
    Ok(out)
}

fn edited_part(sheet: &ActiveWorksheet, table: &Table, source: String) -> Result<String, String> {
    let mut xml = source;
    let filter = filter_xml(table);
    let has_filter = element_span(&xml, "autoFilter", 0)?;
    match (filter.is_empty(), has_filter) {
        (false, Some(_)) => {
            // The sort now lives inside <autoFilter>; a sibling <sortState> would contradict it.
            if filter.contains("<sortState") {
                xml = drop_table_sort_state(&xml)?;
            }
            xml = replace_element(&xml, "autoFilter", &filter)?;
        }
        (false, None) => {
            // CT_Table: the filter comes first.
            let (start, _) =
                element_span(&xml, "table", 0)?.ok_or("the table part has no <table> element")?;
            let at = open_tag_end(&xml, start)?;
            xml = format!("{}{filter}{}", &xml[..at], &xml[at..]);
        }
        (true, Some((from, to))) => xml = format!("{}{}", &xml[..from], &xml[to..]),
        (true, None) => {}
    }
    xml = replace_element(&xml, "tableStyleInfo", &style_info_xml(table))?;
    let names = column_names(sheet, table);
    let columns = columns_xml(sheet, table, &names, Some(&xml))?;
    xml = replace_element(&xml, "tableColumns", &columns)?;

    let (start, _) =
        element_span(&xml, "table", 0)?.ok_or("the table part has no <table> element")?;
    let end = open_tag_end(&xml, start)?;
    let mut tag = xml[start..end].to_owned();
    for (name, value) in [
        ("name", table.name.as_str()),
        ("displayName", table.display_name.as_str()),
    ] {
        if attr_of_open(&tag, name).as_deref() != Some(value) {
            tag = with_attr(&tag, name, Some(value))?;
        }
    }
    tag = with_attr(&tag, "ref", Some(&format_range(&table.range)))?;
    let had_header = attr_of_open(&tag, "headerRowCount").is_none_or(|n| n != "0");
    if had_header != table.header_row {
        tag = with_attr(&tag, "headerRowCount", (!table.header_row).then_some("0"))?;
    }
    let had_totals = attr_of_open(&tag, "totalsRowCount").is_some_and(|n| n != "0");
    if had_totals != table.totals_row {
        tag = with_attr(&tag, "totalsRowCount", table.totals_row.then_some("1"))?;
        tag = with_attr(&tag, "totalsRowShown", (!table.totals_row).then_some("0"))?;
    }
    Ok(format!("{}{tag}{}", &xml[..start], &xml[end..]))
}

/// The end of the opening tag that starts at `start`.
fn open_tag_end(xml: &str, start: usize) -> Result<usize, String> {
    let mut quote: Option<u8> = None;
    for (i, b) in xml.bytes().enumerate().skip(start) {
        match (quote, b) {
            (Some(q), b) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'>') => return Ok(i + 1),
            _ => {}
        }
    }
    Err("an opening tag of the table part is not closed".into())
}

/// An attribute of an opening tag on its own (its element is not closed).
fn attr_of_open(tag: &str, name: &str) -> Option<String> {
    let closed = match tag.strip_suffix("/>") {
        Some(_) => tag.to_owned(),
        None => format!("{}/>", tag.strip_suffix('>')?),
    };
    attr_of(&closed, name)
}

/// The table part for `table`, with `names` as its column names.
fn table_xml(sheet: &ActiveWorksheet, table: &Table, names: &[String]) -> Result<String, String> {
    let range = format_range(&table.range);
    let filter = filter_xml(table);
    let columns = columns_xml(sheet, table, names, None)?;
    let style = style_info_xml(table);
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
    Ok(format!(
        "{XML_HEADER}<table xmlns=\"{}\"{head}>{filter}{columns}{style}</table>",
        ns::X
    ))
}
