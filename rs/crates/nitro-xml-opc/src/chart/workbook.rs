// SPDX-License-Identifier: MIT
//! The workbook embedded beside a chart (#1449). PowerPoint and Word open it for Edit Data and draw the chart again from
//! it, so data changed in the chart has to change there too: single cells where the data kept its shape, else a sheet
//! laid out for the new data.

use crate::opc::{Package, RelMode};
use crate::write::{PackageWriter, PartWrite};

use super::data_edit::{column, number, CellValue, ChartData, DataCell};
use super::restyle::{attr_of, children, esc, unesc, Span};

const WORKBOOK: &str = "xl/workbook.xml";
const REL_SHEET: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet";
const SHEET_CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
const SML: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

fn err(e: impl std::fmt::Display) -> String {
    format!("chart_workbook: {e}")
}

fn child(xml: &str, of: &Span, name: &str) -> Option<Span> {
    children(xml, of.inner).into_iter().find(|s| s.name == name)
}

fn root(xml: &str) -> Result<Span, String> {
    children(xml, (0, xml.len()))
        .into_iter()
        .next()
        .ok_or_else(|| err("an empty part"))
}

/// The sheets of the workbook: name and part.
fn sheets(pkg: &mut Package<'_>) -> Result<Vec<(String, String)>, String> {
    let xml = pkg
        .text(WORKBOOK)
        .map_err(err)?
        .ok_or_else(|| err("no workbook part"))?
        .to_owned();
    let rels = pkg.rels(WORKBOOK).map_err(err)?.clone();
    let book = root(&xml)?;
    let list = child(&xml, &book, "sheets").ok_or_else(|| err("no sheets"))?;
    Ok(children(&xml, list.inner)
        .iter()
        .filter_map(|s| {
            let rel = rels.get(attr_of(&xml, s, "r:id")?)?;
            if rel.mode == RelMode::External {
                return None;
            }
            Some((unesc(attr_of(&xml, s, "name")?), pkg.target(WORKBOOK, rel)?))
        })
        .collect())
}

pub fn sheet_count(bytes: &[u8]) -> Result<usize, String> {
    Ok(sheets(&mut Package::open(bytes).map_err(err)?)?.len())
}

fn cell_xml(name: &str, style: Option<&str>, value: &CellValue) -> String {
    let s = style.map(|s| format!(" s=\"{s}\"")).unwrap_or_default();
    match value {
        CellValue::Empty => format!("<c r=\"{name}\"{s}/>"),
        CellValue::Number(v) => format!("<c r=\"{name}\"{s}><v>{}</v></c>", number(*v)),
        CellValue::Text(t) => format!(
            "<c r=\"{name}\"{s} t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
            esc(t)
        ),
    }
}

fn col_of(name: &str) -> u32 {
    name.bytes()
        .take_while(u8::is_ascii_alphabetic)
        .fold(0, |n, b| {
            n * 26 + u32::from(b.to_ascii_uppercase() - b'A') + 1
        })
}

/// Put one value into a sheet's text. Whether a formula went with it.
fn put_cell(xml: &mut String, cell: &DataCell) -> Result<bool, String> {
    let sheet = root(xml)?;
    let data = child(xml, &sheet, "sheetData").ok_or_else(|| err("no cells"))?;
    if !xml[data.start..].starts_with("<sheetData") {
        return Err(err("a sheet written with a namespace prefix"));
    }
    let name = format!("{}{}", column(cell.col), cell.row + 1);
    if data.inner.0 == data.end {
        let row = format!(
            "<sheetData><row r=\"{}\">{}</row></sheetData>",
            cell.row + 1,
            cell_xml(&name, None, &cell.value)
        );
        xml.replace_range(data.start..data.end, &row);
        return Ok(false);
    }
    let rows = children(xml, data.inner);
    let number_of = |s: &Span| attr_of(xml, s, "r").and_then(|r| r.parse::<u32>().ok());
    if rows.iter().any(|r| number_of(r).is_none()) {
        return Err(err("rows without numbers"));
    }
    let Some(row) = rows.iter().find(|r| number_of(r) == Some(cell.row + 1)) else {
        let at = rows
            .iter()
            .find(|r| number_of(r) > Some(cell.row + 1))
            .map_or(data.inner.1, |r| r.start);
        let new = format!(
            "<row r=\"{}\">{}</row>",
            cell.row + 1,
            cell_xml(&name, None, &cell.value)
        );
        xml.insert_str(at, &new);
        return Ok(false);
    };
    if row.inner.0 == row.end {
        // `<row .../>`: open it.
        let head = xml[row.start..row.end].trim_end_matches("/>").to_owned();
        let new = format!("{head}>{}</row>", cell_xml(&name, None, &cell.value));
        xml.replace_range(row.start..row.end, &new);
        return Ok(false);
    }
    let cells = children(xml, row.inner);
    if cells.iter().any(|c| attr_of(xml, c, "r").is_none()) {
        return Err(err("cells without names"));
    }
    if let Some(old) = cells
        .iter()
        .find(|c| attr_of(xml, c, "r") == Some(name.as_str()))
    {
        let formula = child(xml, old, "f").is_some();
        let new = cell_xml(&name, attr_of(xml, old, "s"), &cell.value);
        xml.replace_range(old.start..old.end, &new);
        return Ok(formula);
    }
    let at = cells
        .iter()
        .find(|c| attr_of(xml, c, "r").map(col_of) > Some(cell.col + 1))
        .map_or(row.inner.1, |c| c.start);
    xml.insert_str(at, &cell_xml(&name, None, &cell.value));
    Ok(false)
}

/// The workbook with `cells` written into it; everything else in it stays.
pub fn patch_workbook(bytes: &[u8], cells: &[DataCell]) -> Result<Vec<u8>, String> {
    let mut pkg = Package::open(bytes).map_err(err)?;
    let list = sheets(&mut pkg)?;
    let mut writer = PackageWriter::open(bytes).map_err(err)?;
    let mut formula = false;
    for (name, part) in &list {
        let mut here = cells
            .iter()
            .filter(|c| c.sheet.eq_ignore_ascii_case(name))
            .peekable();
        if here.peek().is_none() {
            continue;
        }
        let mut xml = pkg
            .text(part)
            .map_err(err)?
            .ok_or_else(|| err(format!("{part} is missing")))?
            .to_owned();
        for cell in here {
            formula |= put_cell(&mut xml, cell)?;
        }
        writer.replace(part, xml.into_bytes());
    }
    if cells
        .iter()
        .any(|c| !list.iter().any(|(n, _)| n.eq_ignore_ascii_case(&c.sheet)))
    {
        return Err(err("the chart names a sheet the workbook doesn't have"));
    }
    // A formula's place in the calculation order goes with it, or Excel repairs the file.
    if formula && pkg.has("xl/calcChain.xml") {
        let rels_part = "xl/_rels/workbook.xml.rels";
        let mut rels = pkg
            .text(rels_part)
            .map_err(err)?
            .unwrap_or_default()
            .to_owned();
        let list = root(&rels)?;
        if let Some(chain) = children(&rels, list.inner)
            .iter()
            .find(|r| attr_of(&rels, r, "Target").is_some_and(|t| t.ends_with("calcChain.xml")))
        {
            rels.replace_range(chain.start..chain.end, "");
        }
        writer.replace(rels_part, rels.into_bytes());
        writer.remove("xl/calcChain.xml");
        writer
            .content_types_mut()
            .overrides
            .remove("/xl/calcChain.xml");
    }
    writer.finish().map_err(err)
}

/// `data` as a sheet: series names across row 1, categories down column A.
pub fn data_sheet_xml(data: &ChartData) -> String {
    let text = |r: String, t: &str| cell_xml(&r, None, &CellValue::Text(t.to_owned()));
    let mut rows = String::from("<row r=\"1\">");
    for (k, s) in data.series.iter().enumerate() {
        rows.push_str(&text(format!("{}1", column(k as u32 + 1)), &s.name));
    }
    rows.push_str("</row>");
    for (i, c) in data.categories.iter().enumerate() {
        let r = i + 2;
        rows.push_str(&format!("<row r=\"{r}\">{}", text(format!("A{r}"), c)));
        for (k, s) in data.series.iter().enumerate() {
            if let Some(v) = s.values.get(i).copied().flatten() {
                rows.push_str(&cell_xml(
                    &format!("{}{r}", column(k as u32 + 1)),
                    None,
                    &CellValue::Number(v),
                ));
            }
        }
        rows.push_str("</row>");
    }
    let dim = format!(
        "A1:{}{}",
        column(data.series.len() as u32),
        data.categories.len() + 1
    );
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"{SML}\"><dimension ref=\"{dim}\"/><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><sheetData>{rows}</sheetData><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/></worksheet>"
    )
}

/// The workbook with a sheet of its own for `data`, and the sheet's name. The sheets it had stay as they were.
pub fn add_data_sheet(bytes: &[u8], data: &ChartData) -> Result<(Vec<u8>, String), String> {
    let mut pkg = Package::open(bytes).map_err(err)?;
    let list = sheets(&mut pkg)?;
    let free = |stem: &str, taken: &dyn Fn(&str) -> bool| {
        (1u32..)
            .map(|n| {
                if n == 1 && !stem.contains("{n}") {
                    stem.to_owned()
                } else if stem.contains("{n}") {
                    stem.replace("{n}", &n.to_string())
                } else {
                    format!("{stem}{n}")
                }
            })
            .find(|s| !taken(s))
            .unwrap_or_default()
    };
    let name = free("ChartData", &|s| {
        list.iter().any(|(n, _)| n.eq_ignore_ascii_case(s))
    });
    let part = free("xl/worksheets/sheet{n}.xml", &|s| pkg.has(s));
    let rels_part = "xl/_rels/workbook.xml.rels";
    let mut rels = pkg
        .text(rels_part)
        .map_err(err)?
        .ok_or_else(|| err("no workbook relationships"))?
        .to_owned();
    let rid = free("rIdData{n}", &|s| rels.contains(&format!("\"{s}\"")));
    let at = root(&rels)?.inner.1;
    rels.insert_str(
        at,
        &format!("<Relationship Id=\"{rid}\" Type=\"{REL_SHEET}\" Target=\"/{part}\"/>"),
    );
    let mut xml = pkg
        .text(WORKBOOK)
        .map_err(err)?
        .ok_or_else(|| err("no workbook part"))?
        .to_owned();
    let book = root(&xml)?;
    let holder = child(&xml, &book, "sheets").ok_or_else(|| err("no sheets"))?;
    let ids = children(&xml, holder.inner)
        .iter()
        .filter_map(|s| attr_of(&xml, s, "sheetId")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    if !xml[holder.start..].starts_with("<sheets") || !xml.contains("xmlns:r=") {
        return Err(err("a workbook written with other namespace prefixes"));
    }
    xml.insert_str(
        holder.inner.1,
        &format!(
            "<sheet name=\"{name}\" sheetId=\"{}\" r:id=\"{rid}\"/>",
            ids + 1
        ),
    );
    let mut writer = PackageWriter::open(bytes).map_err(err)?;
    writer.replace(WORKBOOK, xml.into_bytes());
    writer.replace(rels_part, rels.into_bytes());
    writer.add(
        part,
        PartWrite::bytes(data_sheet_xml(data).into_bytes()).with_content_type(SHEET_CT),
    );
    Ok((writer.finish().map_err(err)?, name))
}
