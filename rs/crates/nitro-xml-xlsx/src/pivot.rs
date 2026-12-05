// SPDX-License-Identifier: MIT
//! Read-only PivotTable definitions (#624 M1): the layout facts needed to paint a pivot as a
//! pivot (header band, row-label column, grand totals). The part itself is never rewritten, so
//! save keeps `pivotTables/*` and the cache bytes as they were. Refresh and edit are M2/M3.

use nitro_xml_opc::opc::{relationship_types, Package};
use nitro_xml_opc::xml::{parse_xml_str, Element};

use crate::address::parse_range;
use crate::model::{Border, BorderEdge, CellRange, Color, DifferentialStyle, Fill, Font};
use crate::xml_util::{att, bool_attr_or, x_children, x_first};

/// What a cell is inside a pivot's `location` range.
#[derive(Debug, Clone, PartialEq)]
pub struct PivotTable {
    pub name: String,
    /// `location/@ref`: the body only (page filters sit above it).
    pub location: CellRange,
    /// Offset of the first data row from `location` top; rows before it are the header band.
    pub first_data_row: u32,
    /// Offset of the first data column from `location` left; columns before it are row labels.
    pub first_data_col: u32,
    /// `rowItems` ends in a grand-total row.
    pub grand_total_row: bool,
    /// `colItems` ends in a grand-total column.
    pub grand_total_col: bool,
    pub style_name: Option<String>,
    pub show_row_headers: bool,
    pub show_col_headers: bool,
    pub show_row_stripes: bool,
    pub show_last_column: bool,
    /// Captions of the value fields (`dataField/@name`).
    pub data_fields: Vec<String>,
    /// Page (report filter) field indexes into `pivotFields`.
    pub page_fields: Vec<u32>,
}

fn has_grand(items: Option<&Element>) -> bool {
    items.is_some_and(|i| {
        x_children(i, "i")
            .iter()
            .any(|n| att(Some(n), "t") == Some("grand"))
    })
}

fn parse_pivot_table(xml: &str) -> Result<PivotTable, String> {
    let root = parse_xml_str(xml).map_err(|e| e.to_string())?;
    let location =
        x_first(Some(&root), "location").ok_or("pivotTableDefinition has no location")?;
    let location_ref = att(Some(location), "ref").ok_or("pivot location has no ref")?;
    let range = parse_range(location_ref)
        .ok_or_else(|| format!("pivot location ref '{location_ref}' is not a range"))?;
    let offset = |name: &str| att(Some(location), name).and_then(|v| v.parse::<u32>().ok());
    let style = x_first(Some(&root), "pivotTableStyleInfo");
    Ok(PivotTable {
        name: att(Some(&root), "name").unwrap_or_default().to_owned(),
        location: range,
        first_data_row: offset("firstDataRow").unwrap_or(1),
        first_data_col: offset("firstDataCol").unwrap_or(1),
        grand_total_row: has_grand(x_first(Some(&root), "rowItems")),
        grand_total_col: has_grand(x_first(Some(&root), "colItems")),
        style_name: att(style, "name").map(str::to_owned),
        show_row_headers: bool_attr_or(style, "showRowHeaders", true),
        show_col_headers: bool_attr_or(style, "showColHeaders", true),
        show_row_stripes: bool_attr_or(style, "showRowStripes", false),
        show_last_column: bool_attr_or(style, "showLastColumn", false),
        data_fields: x_first(Some(&root), "dataFields")
            .map(|d| {
                x_children(d, "dataField")
                    .iter()
                    .filter_map(|f| att(Some(f), "name").map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        page_fields: x_first(Some(&root), "pageFields")
            .map(|d| {
                x_children(d, "pageField")
                    .iter()
                    .filter_map(|f| att(Some(f), "fld").and_then(|v| v.parse().ok()))
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// The pivot tables a worksheet part owns (`pivotTable` relationships). A part that cannot be
/// read becomes a warning, never a silent skip.
pub fn read_pivot_tables(
    pkg: &mut Package,
    worksheet_part: &str,
    warn: &mut dyn FnMut(String),
) -> Vec<PivotTable> {
    let rels: Vec<_> = match pkg.rels(worksheet_part) {
        Ok(m) => m
            .values()
            .filter(|r| r.type_ == relationship_types::PIVOT_TABLE)
            .cloned()
            .collect(),
        Err(e) => {
            warn(format!(
                "Pivot tables on {worksheet_part} could not be read: {e}"
            ));
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for rel in rels {
        let Some(part) = pkg.target(worksheet_part, &rel) else {
            continue;
        };
        let parsed = match pkg.text(&part) {
            Ok(Some(xml)) => parse_pivot_table(xml),
            Ok(None) => Err("part is missing".to_owned()),
            Err(e) => Err(e.to_string()),
        };
        match parsed {
            Ok(p) => out.push(p),
            Err(e) => warn(format!(
                "Pivot table {part} is kept on save but not shown: {e}"
            )),
        }
    }
    out
}

fn accent(tint: f64) -> Color {
    Color {
        rgb: None,
        theme: Some(4.0),
        tint: Some(tint),
        indexed: None,
        auto: None,
    }
}

fn edge() -> Option<BorderEdge> {
    Some(BorderEdge {
        style: "thin".into(),
        color: Some(accent(0.0)),
    })
}

fn bold() -> Font {
    Font {
        name: None,
        size: None,
        bold: Some(true),
        italic: None,
        underline: None,
        strike: None,
        color: None,
        vert_align: None,
        family: None,
        scheme: None,
    }
}

/// Paint overlay for the cell, or `None` outside every pivot. One generic light look (header
/// band, bold row labels, ruled bold grand totals) whatever `pivotTableStyleInfo/@name` is;
/// per-style tables (Medium/Dark, stripes) are a follow-up of #624 M1.
pub fn pivot_style_at(pivots: &[PivotTable], row: u32, col: u32) -> Option<DifferentialStyle> {
    for p in pivots {
        let r = &p.location;
        if row < r.start.row || row > r.end.row || col < r.start.col || col > r.end.col {
            continue;
        }
        let dr = row - r.start.row;
        let dc = col - r.start.col;
        let header = dr < p.first_data_row && p.show_col_headers;
        let grand_row = p.grand_total_row && row == r.end.row;
        let grand_col = p.grand_total_col && p.show_last_column && col == r.end.col;
        let row_label = dc < p.first_data_col && p.show_row_headers;
        if header {
            return Some(DifferentialStyle {
                font: Some(bold()),
                fill: Some(Fill::Pattern {
                    pattern: "solid".into(),
                    fg_color: Some(accent(0.7999816888943144)),
                    bg_color: None,
                }),
                border: Some(Border {
                    bottom: edge(),
                    ..Border::default()
                }),
                num_fmt: None,
            });
        }
        if grand_row {
            return Some(DifferentialStyle {
                font: Some(bold()),
                fill: None,
                border: Some(Border {
                    top: edge(),
                    ..Border::default()
                }),
                num_fmt: None,
            });
        }
        if grand_col || row_label {
            return Some(DifferentialStyle {
                font: Some(bold()),
                fill: None,
                border: None,
                num_fmt: None,
            });
        }
        return None;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::parse_address;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!(
            "{}/../../../fixtures/real/xlsx/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    fn corpus_pivots(sheet_part: &str) -> Vec<PivotTable> {
        let bytes = fixture("poi-ExcelPivotTableSample.xlsx");
        let mut pkg = Package::open(&bytes).unwrap();
        let mut warnings = Vec::new();
        let out = read_pivot_tables(&mut pkg, sheet_part, &mut |w| warnings.push(w));
        assert!(warnings.is_empty(), "{warnings:?}");
        out
    }

    #[test]
    fn corpus_pivot_with_column_field_reads_layout() {
        // Catches: a pivot with a column field has a two-row header band; reading
        // firstDataRow as 1 would paint the second header row as data.
        let p = &corpus_pivots("xl/worksheets/sheet2.xml")[0];
        assert_eq!(p.location, parse_range("A3:D7").unwrap());
        assert_eq!((p.first_data_row, p.first_data_col), (2, 1));
        assert!(p.grand_total_row && p.grand_total_col);
        assert_eq!(p.style_name.as_deref(), Some("PivotStyleLight16"));
        assert_eq!(p.data_fields, vec!["Summe von Field2".to_owned()]);
    }

    #[test]
    fn corpus_pivot_with_page_filter_reads_page_field() {
        // Catches: the report-filter field (Tabelle3's "(Multiple Items)" dropdown) must be
        // surfaced, not folded into the row fields.
        let p = &corpus_pivots("xl/worksheets/sheet3.xml")[0];
        assert_eq!(p.location, parse_range("A3:B6").unwrap());
        assert_eq!(p.page_fields, vec![2]);
        assert!(!p.grand_total_col);
    }

    #[test]
    fn overlay_marks_header_labels_and_grand_total_only() {
        // Catches: the overlay leaking onto data cells or cells outside the pivot.
        let p = corpus_pivots("xl/worksheets/sheet3.xml");
        let at = |a: &str| {
            let a = parse_address(a).unwrap();
            pivot_style_at(&p, a.row, a.col)
        };
        assert!(at("A3").unwrap().fill.is_some(), "header band");
        assert!(at("A4").unwrap().font.is_some() && at("A4").unwrap().fill.is_none());
        assert!(at("B4").is_none(), "data cell stays plain");
        assert!(
            at("B6").unwrap().border.unwrap().top.is_some(),
            "grand total rule"
        );
        assert!(at("B1").is_none() && at("A8").is_none());
    }
}
