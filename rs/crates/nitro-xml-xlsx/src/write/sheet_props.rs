// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/write/sheet-props.ts
// (dimension, sheetViews, sheetFormat, cols, mergeCells); changes listed in PROVENANCE.md.
//! Worksheet shell fragments the simple edit fixtures need.

use crate::address::{format_address, format_range};
use crate::model::{ActiveWorksheet, CellAddress, CellRange, SheetView};
use nitro_xml_opc::small_sort::SmallSort;

use super::xml_out::{attr_bool, attr_f64, attr_str, attr_u32, el};

pub fn dimension_xml(sheet: &ActiveWorksheet) -> String {
    let mut min_row = u32::MAX;
    let mut max_row = 0u32;
    let mut min_col = u32::MAX;
    let mut max_col = 0u32;
    let mut any = false;
    for cell in &sheet.cells {
        any = true;
        min_row = min_row.min(cell.row);
        max_row = max_row.max(cell.row);
        min_col = min_col.min(cell.col);
        max_col = max_col.max(cell.col);
    }
    let range = if any {
        format_range(&CellRange {
            start: CellAddress {
                row: min_row,
                col: min_col,
            },
            end: CellAddress {
                row: max_row,
                col: max_col,
            },
        })
    } else {
        "A1".into()
    };
    format!("<dimension ref=\"{range}\"/>")
}

pub fn sheet_views_xml(sheet: &ActiveWorksheet, tab_selected: bool) -> String {
    let view = &sheet.view;
    let (inner, pane) = pane_and_selection(view);
    let attrs = format!(
        "{}{}{}{}{}{}{}{}{}{}",
        attr_bool("tabSelected", tab_selected.then_some(true)),
        attr_bool("showGridLines", (!view.show_grid_lines).then_some(false)),
        attr_bool("showRowColHeaders", (!view.show_headers).then_some(false)),
        grid_color_attrs(view.grid_color_id),
        attr_bool("showZeros", (!view.show_zeros).then_some(false)),
        attr_bool("rightToLeft", view.right_to_left.then_some(true)),
        attr_str(
            "topLeftCell",
            sheet_top_left(view).map(|a| format_address(&a)).as_deref(),
        ),
        attr_bool("showFormulas", view.show_formulas.filter(|v| *v)),
        zoom_attrs(view.zoom),
        attr_u32("workbookViewId", Some(0)),
    );
    let _ = pane;
    let view_el = if inner.is_empty() {
        format!("<sheetView{attrs}/>")
    } else {
        format!("<sheetView{attrs}>{inner}</sheetView>")
    };
    format!("<sheetViews>{view_el}</sheetViews>")
}

/// `sheetView` attributes the model does not carry. A rewritten sheet keeps them from the source
/// part (a Page Break Preview sheet stays one when only its gridlines were toggled).
const CARRIED_VIEW_ATTRS: &[&str] = &[
    "view",
    "showOutlineSymbols",
    "showRuler",
    "showWhiteSpace",
    "windowProtection",
    "zoomScaleSheetLayoutView",
    "zoomScalePageLayoutView",
];

/// Copy [`CARRIED_VIEW_ATTRS`] from the first `<sheetView>` of `source` (the carried `<sheetViews>`
/// element) onto the one in `generated`.
pub fn carry_view_attrs(generated: String, source: &str) -> String {
    let Some(src_at) = source.find("<sheetView ") else {
        return generated;
    };
    let Some(src_len) = source[src_at..].find('>') else {
        return generated;
    };
    let src_tag = &source[src_at..src_at + src_len];
    let mut carried = String::new();
    for name in CARRIED_VIEW_ATTRS {
        let needle = format!(" {name}=\"");
        let Some(at) = src_tag.find(&needle) else {
            continue;
        };
        let start = at + needle.len();
        let Some(len) = src_tag[start..].find('"') else {
            continue;
        };
        carried.push_str(&format!(" {name}=\"{}\"", &src_tag[start..start + len]));
    }
    if carried.is_empty() {
        return generated;
    }
    let Some(at) = generated.find("<sheetView ") else {
        return generated;
    };
    let mut out = generated;
    out.insert_str(at + "<sheetView".len(), &carried);
    out
}

fn grid_color_attrs(id: Option<u32>) -> String {
    match id {
        Some(id) => format!(" defaultGridColor=\"0\" colorId=\"{id}\""),
        None => String::new(),
    }
}

fn zoom_attrs(zoom: f64) -> String {
    if (zoom - 100.0).abs() < f64::EPSILON {
        String::new()
    } else {
        format!(
            "{}{}",
            attr_f64("zoomScale", Some(zoom)),
            attr_f64("zoomScaleNormal", Some(zoom))
        )
    }
}

/// `sheetView/@topLeftCell`: the first visible cell of the unsplit view. For a frozen pane it is the
/// start of the frozen band (Excel keeps it there while the pane's own `topLeftCell` is the
/// scrolling part), so a pane frozen while scrolled reopens with the same rows hidden.
fn sheet_top_left(view: &SheetView) -> Option<CellAddress> {
    let Some(freeze) = view.freeze.as_ref() else {
        return view.top_left;
    };
    let scroll = view.top_left.unwrap_or(CellAddress {
        row: freeze.rows,
        col: freeze.cols,
    });
    let origin = CellAddress {
        row: if freeze.rows > 0 {
            freeze.origin_row
        } else {
            scroll.row
        },
        col: if freeze.cols > 0 {
            freeze.origin_col
        } else {
            scroll.col
        },
    };
    (origin.row > 0 || origin.col > 0).then_some(origin)
}

fn pane_and_selection(view: &SheetView) -> (String, Option<&'static str>) {
    let mut inner = String::new();
    let mut pane = None;
    if let Some(freeze) = &view.freeze {
        if freeze.rows > 0 || freeze.cols > 0 {
            let pane_name = if freeze.rows > 0 && freeze.cols > 0 {
                "bottomRight"
            } else if freeze.rows > 0 {
                "bottomLeft"
            } else {
                "topRight"
            };
            pane = Some(pane_name);
            let top_row = view
                .top_left
                .as_ref()
                .map(|addr| addr.row)
                .unwrap_or(freeze.rows)
                .max(freeze.rows);
            let top_col = view
                .top_left
                .as_ref()
                .map(|addr| addr.col)
                .unwrap_or(freeze.cols)
                .max(freeze.cols);
            let attrs = format!(
                "{}{}{}{}{}",
                attr_u32(
                    "xSplit",
                    (freeze.cols > 0).then_some(freeze.cols - freeze.origin_col)
                ),
                attr_u32(
                    "ySplit",
                    (freeze.rows > 0).then_some(freeze.rows - freeze.origin_row)
                ),
                attr_str(
                    "topLeftCell",
                    Some(&format_address(&CellAddress {
                        row: top_row,
                        col: top_col,
                    }))
                ),
                attr_str("activePane", Some(pane_name)),
                attr_str("state", Some("frozen")),
            );
            inner.push_str(&el("pane", &attrs, ""));
            // Excel names a selection for every pane of the split, the idle ones on their first cell;
            // the active pane carries the real selection (written below).
            if freeze.rows > 0 && freeze.cols > 0 {
                for (name, row, col) in [
                    ("topRight", freeze.origin_row, freeze.cols),
                    ("bottomLeft", freeze.rows, freeze.origin_col),
                ] {
                    inner.push_str(&idle_selection(name, row, col));
                }
            }
        }
    }
    if let Some(selection) = &view.selection {
        let sqref = if selection.ranges.is_empty() {
            format_address(&selection.active)
        } else {
            selection
                .ranges
                .iter()
                .map(format_range)
                .collect::<Vec<_>>()
                .join(" ")
        };
        let attrs = format!(
            "{}{}{}",
            attr_str("pane", pane),
            attr_str("activeCell", Some(&format_address(&selection.active))),
            attr_str("sqref", Some(&sqref)),
        );
        inner.push_str(&el("selection", &attrs, ""));
    }
    (inner, pane)
}

fn idle_selection(pane: &str, row: u32, col: u32) -> String {
    let cell = format_address(&CellAddress { row, col });
    let attrs = format!(
        "{}{}{}",
        attr_str("pane", Some(pane)),
        attr_str("activeCell", Some(&cell)),
        attr_str("sqref", Some(&cell)),
    );
    el("selection", &attrs, "")
}

pub fn sheet_format_xml(sheet: &ActiveWorksheet, source: Option<&str>) -> String {
    let format = sheet.format.as_ref();
    let row_level = sheet
        .row_info
        .values()
        .filter_map(|info| info.outline_level)
        .fold(0.0_f64, f64::max);
    let col_level = sheet
        .columns
        .iter()
        .filter_map(|col| col.outline_level)
        .fold(0.0_f64, f64::max);
    let custom_height = format.and_then(|f| f.custom_height).or(
        if (sheet.default_row_height - 15.0).abs() > f64::EPSILON {
            Some(true)
        } else {
            None
        },
    );
    let attrs = format!(
        "{}{}{}{}{}{}{}{}{}",
        attr_f64("baseColWidth", format.and_then(|f| f.base_col_width)),
        attr_f64("defaultColWidth", sheet.default_col_width),
        attr_f64("defaultRowHeight", Some(sheet.default_row_height)),
        attr_bool("customHeight", custom_height),
        attr_bool(
            "zeroHeight",
            format.and_then(|f| f.zero_height).filter(|v| *v)
        ),
        attr_bool("thickTop", format.and_then(|f| f.thick_top).filter(|v| *v)),
        attr_bool(
            "thickBottom",
            format.and_then(|f| f.thick_bottom).filter(|v| *v)
        ),
        attr_f64("outlineLevelRow", (row_level > 0.0).then_some(row_level)),
        attr_f64("outlineLevelCol", (col_level > 0.0).then_some(col_level)),
    );
    // mergedAttrs in upstream retains unknown/prefixed attributes such as x14ac:dyDescent.
    let owned = [
        "baseColWidth",
        "defaultColWidth",
        "defaultRowHeight",
        "customHeight",
        "zeroHeight",
        "thickTop",
        "thickBottom",
        "outlineLevelRow",
        "outlineLevelCol",
    ];
    static ATTRS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"\s+([^\s=]+)\s*=\s*(?:"[^"]*"|'[^']*')"#).expect("constant regex")
    });
    let carried: String = ATTRS
        .captures_iter(source.unwrap_or(""))
        .filter(|c| !owned.contains(&&c[1]))
        .map(|c| c[0].to_owned())
        .collect();
    format!("<sheetFormatPr{attrs}{carried}/>")
}

pub fn cols_xml(sheet: &ActiveWorksheet, xf_of: &[u32]) -> String {
    let mut sorted = sheet.columns.clone();
    sorted.small_sort_by_key(|col| col.min);
    let mut previous = -1i64;
    let mut out = String::new();
    for column in sorted {
        let min = column.min.max((previous + 1) as u32);
        if column.max < min {
            continue;
        }
        previous = i64::from(column.max);
        let style = super::sheet_data::style_attr(column.style_id, xf_of);
        let attrs = format!(
            "{}{}{}{}{}{}{}{}{}",
            attr_u32("min", Some(min + 1)),
            attr_u32("max", Some(column.max + 1)),
            attr_f64("width", column.width),
            attr_u32("style", style),
            attr_bool("hidden", column.hidden.filter(|v| *v)),
            attr_bool("bestFit", column.best_fit.filter(|v| *v)),
            attr_bool("customWidth", column.custom_width.filter(|v| *v)),
            attr_f64("outlineLevel", column.outline_level.filter(|v| *v != 0.0)),
            attr_bool("collapsed", column.collapsed.filter(|v| *v)),
        );
        out.push_str(&el("col", &attrs, ""));
    }
    if out.is_empty() {
        String::new()
    } else {
        format!("<cols>{out}</cols>")
    }
}

pub fn merge_cells_xml(sheet: &ActiveWorksheet) -> String {
    if sheet.merges.is_empty() {
        return String::new();
    }
    let cells: String = sheet
        .merges
        .iter()
        .map(|range| format!("<mergeCell ref=\"{}\"/>", format_range(range)))
        .collect();
    format!(
        "<mergeCells count=\"{}\">{cells}</mergeCells>",
        sheet.merges.len()
    )
}

pub fn auto_filter_xml(sheet: &ActiveWorksheet) -> String {
    let Some(af) = &sheet.auto_filter else {
        return String::new();
    };
    auto_filter_element(af)
}

/// The `<autoFilter>` element of `af`: the sheet's own, or a table's (`xl/tables/tableN.xml`).
pub fn auto_filter_element(af: &crate::model::AutoFilter) -> String {
    let ref_attr = attr_str("ref", Some(&format_range(&af.range)));
    let mut cols = String::new();
    for fc in &af.filter_columns {
        let mut fc_attrs = attr_u32("colId", Some(fc.col_id));
        fc_attrs.push_str(&attr_bool("hiddenButton", fc.hidden_button));
        fc_attrs.push_str(&attr_bool("showButton", fc.show_button));
        let mut inner = String::new();
        if let Some(fl) = &fc.filters {
            let blank_attr = if fl.blank { " blank=\"1\"" } else { "" };
            let items: String = fl
                .values
                .iter()
                .map(|v| format!("<filter{}/>", attr_str("val", Some(v))))
                .collect();
            inner.push_str(&el("filters", blank_attr, &items));
        }
        if let Some(cf) = &fc.custom {
            let items: String = cf
                .items
                .iter()
                .map(|i| {
                    let op = if i.operator == "equal" {
                        String::new()
                    } else {
                        attr_str("operator", Some(&i.operator))
                    };
                    format!("<customFilter{op}{}/>", attr_str("val", Some(&i.val)))
                })
                .collect();
            let and = if cf.and { " and=\"1\"" } else { "" };
            inner.push_str(&el("customFilters", and, &items));
        }
        if let Some(raw) = &fc.raw_xml {
            inner.push_str(raw);
        }
        cols.push_str(&el("filterColumn", &fc_attrs, &inner));
    }
    if let Some(ss) = &af.sort_state {
        if let Some(raw) = &ss.raw_xml {
            cols.push_str(raw);
        } else if !ss.conditions.is_empty() {
            let conds: String = ss
                .conditions
                .iter()
                .map(|c| {
                    let desc = if c.descending {
                        " descending=\"1\""
                    } else {
                        ""
                    };
                    format!(
                        "<sortCondition{desc}{}/>",
                        attr_str("ref", Some(&format_range(&c.range)))
                    )
                })
                .collect();
            cols.push_str(&el(
                "sortState",
                &attr_str("ref", Some(&format_range(&ss.range))),
                &conds,
            ));
        }
    }
    el("autoFilter", &ref_attr, &cols)
}
