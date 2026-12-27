// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/read/sheet-props.ts; changes listed in
// PROVENANCE.md.
//! Worksheet view, column widths, and format properties.

use nitro_xml_opc::xml::Element;

use crate::address::parse_address;
use crate::address::parse_range;
use crate::model::{
    AutoFilter, AutoFilterValues, CellAddress, CellRange, ColumnInfo, CustomFilter, CustomFilters,
    FilterColumn, FreezePane, RowInfo, SheetFormat, SheetView, SortCondition, SortState,
};
use crate::xml_util::{
    att, bool_attr, bool_attr_or, descendants, first_ns, num_attr, x_children, x_first, x_text,
};

pub fn default_sheet_view() -> SheetView {
    SheetView {
        show_grid_lines: true,
        show_headers: true,
        show_zeros: true,
        right_to_left: false,
        zoom: 100.0,
        freeze: None,
        top_left: None,
        selection: None,
        show_formulas: None,
        grid_color_id: None,
    }
}

use crate::model::DataValidation;

pub fn read_data_validations(node: Option<&Element>) -> Vec<DataValidation> {
    let Some(node) = node else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for dv in x_children(node, "dataValidation") {
        let ranges = parse_sqref(att(Some(dv), "sqref").unwrap_or(""));
        if ranges.is_empty() {
            continue;
        }
        let validation_type = att(Some(dv), "type").unwrap_or("none").to_string();
        let hide_drop_down = bool_attr(Some(dv), "showDropDown") == Some(true);
        let show_drop_down = if validation_type == "list" {
            Some(!hide_drop_down)
        } else if hide_drop_down {
            Some(false)
        } else {
            None
        };
        let text = |name: &str| {
            let t = x_text(x_first(Some(dv), name));
            let t = t.trim();
            (!t.is_empty()).then(|| t.to_owned())
        };
        out.push(DataValidation {
            ranges,
            validation_type,
            show_drop_down,
            operator: att(Some(dv), "operator").map(str::to_owned),
            allow_blank: bool_attr(Some(dv), "allowBlank") == Some(true),
            show_input_message: bool_attr(Some(dv), "showInputMessage") == Some(true),
            show_error_message: bool_attr(Some(dv), "showErrorMessage") == Some(true),
            error_style: att(Some(dv), "errorStyle").map(str::to_owned),
            error_title: att(Some(dv), "errorTitle").map(str::to_owned),
            error: att(Some(dv), "error").map(str::to_owned),
            prompt_title: att(Some(dv), "promptTitle").map(str::to_owned),
            prompt: att(Some(dv), "prompt").map(str::to_owned),
            formula1: text("formula1"),
            formula2: text("formula2"),
            from_ext: false,
        });
    }
    out
}

const NS_X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
const NS_XM: &str = "http://schemas.microsoft.com/office/excel/2006/main";

/// Excel 2010+ writes a list whose source is on another sheet into `extLst` as
/// `x14:dataValidation` (`xm:f` formulas, `xm:sqref`) instead of the main element.
pub fn read_x14_data_validations(ext_lst: &Element) -> Vec<DataValidation> {
    let mut out = Vec::new();
    for dv in descendants(ext_lst, "dataValidation", NS_X14) {
        let sqref = first_ns(dv, "sqref", NS_XM)
            .map(|e| e.text_content())
            .unwrap_or_default();
        let ranges = parse_sqref(&sqref);
        if ranges.is_empty() {
            continue;
        }
        let formula = |name: &str| {
            first_ns(dv, name, NS_X14)
                .and_then(|f| first_ns(f, "f", NS_XM))
                .map(|f| f.text_content().trim().to_owned())
                .filter(|t| !t.is_empty())
        };
        let validation_type = att(Some(dv), "type").unwrap_or("none").to_string();
        let hide_drop_down = bool_attr(Some(dv), "showDropDown") == Some(true);
        out.push(DataValidation {
            ranges,
            show_drop_down: (validation_type == "list").then_some(!hide_drop_down),
            validation_type,
            operator: att(Some(dv), "operator").map(str::to_owned),
            allow_blank: bool_attr(Some(dv), "allowBlank") == Some(true),
            show_input_message: bool_attr(Some(dv), "showInputMessage") == Some(true),
            show_error_message: bool_attr(Some(dv), "showErrorMessage") == Some(true),
            error_style: att(Some(dv), "errorStyle").map(str::to_owned),
            error_title: att(Some(dv), "errorTitle").map(str::to_owned),
            error: att(Some(dv), "error").map(str::to_owned),
            prompt_title: att(Some(dv), "promptTitle").map(str::to_owned),
            prompt: att(Some(dv), "prompt").map(str::to_owned),
            formula1: formula("formula1"),
            formula2: formula("formula2"),
            from_ext: true,
        });
    }
    out
}

pub fn parse_sqref(sqref: &str) -> Vec<CellRange> {
    sqref
        .split_whitespace()
        .filter(|p| !p.is_empty())
        .filter_map(parse_range)
        .collect()
}

pub fn read_sheet_view(sheet_views: Option<&Element>) -> SheetView {
    let mut view = default_sheet_view();
    let node = x_first(sheet_views, "sheetView");
    let Some(node) = node else { return view };
    view.show_grid_lines = bool_attr_or(Some(node), "showGridLines", true);
    view.show_headers = bool_attr_or(Some(node), "showRowColHeaders", true);
    if !bool_attr_or(Some(node), "defaultGridColor", true) {
        view.grid_color_id = num_attr(Some(node), "colorId").map(|n| n as u32);
    }
    view.show_zeros = bool_attr_or(Some(node), "showZeros", true);
    view.right_to_left = bool_attr_or(Some(node), "rightToLeft", false);
    view.zoom = num_attr(Some(node), "zoomScale").unwrap_or(100.0);
    if bool_attr(Some(node), "showFormulas") == Some(true) {
        view.show_formulas = Some(true);
    }
    let pane = x_first(Some(node), "pane");
    let state = att(pane, "state");
    let frozen = pane.is_some() && (state == Some("frozen") || state == Some("frozenSplit"));
    if frozen {
        let rows = num_attr(pane, "ySplit").unwrap_or(0.0).round().max(0.0) as u32;
        let cols = num_attr(pane, "xSplit").unwrap_or(0.0).round().max(0.0) as u32;
        if rows > 0 || cols > 0 {
            // The sheetView's own topLeftCell is where the frozen band starts; what is above or left
            // of it is scrolled out of view and stays hidden behind the pane.
            let band = att(Some(node), "topLeftCell").and_then(parse_address);
            let origin_row = if rows > 0 {
                band.map_or(0, |a| a.row)
            } else {
                0
            };
            let origin_col = if cols > 0 {
                band.map_or(0, |a| a.col)
            } else {
                0
            };
            view.freeze = Some(FreezePane {
                rows: origin_row + rows,
                cols: origin_col + cols,
                origin_row,
                origin_col,
            });
        }
    }
    let top_left_ref = if frozen {
        att(pane, "topLeftCell")
    } else {
        att(Some(node), "topLeftCell")
    };
    if let Some(addr) = top_left_ref.and_then(parse_address) {
        view.top_left = Some(addr);
    }
    let selections = x_children(node, "selection");
    let active_pane = att(pane, "activePane").unwrap_or("topLeft");
    let selection = selections
        .iter()
        .find(|sel| att(Some(*sel), "pane").unwrap_or("topLeft") == active_pane)
        .or_else(|| selections.first());
    if let Some(selection) = selection {
        let sq = att(Some(selection), "sqref")
            .or_else(|| att(Some(selection), "activeCell"))
            .unwrap_or("A1");
        let ranges = parse_sqref(sq);
        let active = att(Some(selection), "activeCell")
            .and_then(parse_address)
            .or_else(|| ranges.first().map(|r| r.start))
            .unwrap_or(CellAddress { row: 0, col: 0 });
        view.selection = Some(crate::model::SheetSelection {
            active,
            anchor: active,
            ranges: if ranges.is_empty() {
                vec![CellRange {
                    start: active,
                    end: active,
                }]
            } else {
                ranges
            },
        });
    }
    view
}

pub fn read_sheet_format(format: Option<&Element>) -> (f64, Option<f64>, Option<SheetFormat>) {
    let default_row_height = num_attr(format, "defaultRowHeight").unwrap_or(15.0);
    let default_col_width = num_attr(format, "defaultColWidth");
    let mut flags = SheetFormat::default();
    for key in ["zeroHeight", "customHeight", "thickTop", "thickBottom"] {
        if let Some(v) = bool_attr(format, key) {
            match key {
                "zeroHeight" => flags.zero_height = Some(v),
                "customHeight" => flags.custom_height = Some(v),
                "thickTop" => flags.thick_top = Some(v),
                "thickBottom" => flags.thick_bottom = Some(v),
                _ => {}
            }
        }
    }
    if let Some(base) = num_attr(format, "baseColWidth") {
        flags.base_col_width = Some(base);
    }
    let format_out = if flags == SheetFormat::default() {
        None
    } else {
        Some(flags)
    };
    (default_row_height, default_col_width, format_out)
}

pub fn read_columns(cols: Option<&Element>, xf_map: &[u32]) -> Vec<ColumnInfo> {
    let mut out = Vec::new();
    for col in cols.map(|c| x_children(c, "col")).unwrap_or_default() {
        // A damaged file's column 0 or 99999999999 is read as the first or the last one.
        let at = |n: f64| (n as u32).clamp(1, crate::address::MAX_COL + 1) - 1;
        let min = at(num_attr(Some(col), "min").unwrap_or(1.0));
        let max = num_attr(Some(col), "max").map_or(min, at);
        if max < min {
            continue;
        }
        let mut info = ColumnInfo {
            min,
            max,
            width: None,
            custom_width: None,
            hidden: None,
            style_id: None,
            outline_level: None,
            collapsed: None,
            best_fit: None,
        };
        if let Some(w) = num_attr(Some(col), "width") {
            info.width = Some(w);
        }
        if bool_attr(Some(col), "customWidth") == Some(true) {
            info.custom_width = Some(true);
        }
        if bool_attr(Some(col), "hidden") == Some(true) {
            info.hidden = Some(true);
        }
        let style = num_attr(Some(col), "style");
        let style_id = match style {
            None => 0,
            Some(s) => xf_map.get(s as usize).copied().unwrap_or(0),
        };
        if style_id > 0 {
            info.style_id = Some(style_id);
        }
        if let Some(o) = num_attr(Some(col), "outlineLevel") {
            if o > 0.0 {
                info.outline_level = Some(o);
            }
        }
        if bool_attr(Some(col), "collapsed") == Some(true) {
            info.collapsed = Some(true);
        }
        if bool_attr(Some(col), "bestFit") == Some(true) {
            info.best_fit = Some(true);
        }
        out.push(info);
    }
    out
}

pub fn read_row_info(row_el: &Element, xf_map: &[u32]) -> Option<RowInfo> {
    let mut info = RowInfo::default();
    if let Some(h) = num_attr(Some(row_el), "ht") {
        info.height = Some(h);
    }
    if bool_attr(Some(row_el), "customHeight") == Some(true) {
        info.custom_height = Some(true);
    }
    if bool_attr(Some(row_el), "hidden") == Some(true) {
        info.hidden = Some(true);
    }
    if bool_attr(Some(row_el), "customFormat") == Some(true) {
        let s = num_attr(Some(row_el), "s");
        let style_id = match s {
            None => 0,
            Some(s) => xf_map.get(s as usize).copied().unwrap_or(0),
        };
        if style_id > 0 {
            info.style_id = Some(style_id);
        }
    }
    if let Some(o) = num_attr(Some(row_el), "outlineLevel") {
        if o > 0.0 {
            info.outline_level = Some(o);
        }
    }
    if bool_attr(Some(row_el), "collapsed") == Some(true) {
        info.collapsed = Some(true);
    }
    if info == RowInfo::default() {
        None
    } else {
        Some(info)
    }
}

pub fn read_auto_filter(node: Option<&Element>) -> Option<AutoFilter> {
    let node = node?;
    let range = att(Some(node), "ref").and_then(parse_range)?;
    let mut filter_columns = Vec::new();
    for fc in x_children(node, "filterColumn") {
        let Some(col_id) = num_attr(Some(fc), "colId").map(|v| v.max(0.0) as u32) else {
            continue;
        };
        let hidden_button = bool_attr(Some(fc), "hiddenButton");
        let show_button = bool_attr(Some(fc), "showButton");
        let mut filters = None;
        let mut custom = None;
        let mut raw = String::new();
        for child in &fc.children {
            let nitro_xml_opc::xml::Node::Element(el) = child else {
                continue;
            };
            match el.local.as_str() {
                "filters" if filters.is_none() && is_plain_value_list(el) => {
                    let blank = bool_attr_or(Some(el), "blank", false);
                    let values = x_children(el, "filter")
                        .into_iter()
                        .filter_map(|f| att(Some(f), "val").map(str::to_owned))
                        .collect();
                    filters = Some(AutoFilterValues { blank, values });
                }
                "customFilters" if custom.is_none() => {
                    let items: Vec<CustomFilter> = x_children(el, "customFilter")
                        .into_iter()
                        .map(|f| CustomFilter {
                            operator: att(Some(f), "operator").unwrap_or("equal").to_owned(),
                            val: att(Some(f), "val").unwrap_or("").to_owned(),
                        })
                        .collect();
                    if items.is_empty() || items.len() > 2 || !items.iter().all(known_operator) {
                        push_element_xml(el, &mut raw);
                    } else {
                        custom = Some(CustomFilters {
                            and: bool_attr_or(Some(el), "and", false),
                            items,
                        });
                    }
                }
                _ => push_element_xml(el, &mut raw),
            }
        }
        filter_columns.push(FilterColumn {
            col_id,
            hidden_button,
            show_button,
            filters,
            custom,
            raw_xml: (!raw.is_empty()).then_some(raw),
        });
    }
    let sort_state = x_first(Some(node), "sortState").and_then(read_sort_state);
    Some(AutoFilter {
        range,
        filter_columns,
        sort_state,
    })
}

/// A `<filters>` list of plain `<filter val/>` items. Date groups (`dateGroupItem`) and calendar
/// types are not evaluated here, so those lists stay raw.
fn is_plain_value_list(el: &Element) -> bool {
    el.attrs.iter().all(|a| matches!(a.local.as_str(), "blank"))
        && el.children.iter().all(|c| match c {
            nitro_xml_opc::xml::Node::Element(e) => {
                e.local == "filter" && e.attrs.iter().all(|a| a.local == "val")
            }
            _ => true,
        })
}

fn known_operator(f: &CustomFilter) -> bool {
    matches!(
        f.operator.as_str(),
        "equal"
            | "notEqual"
            | "greaterThan"
            | "greaterThanOrEqual"
            | "lessThan"
            | "lessThanOrEqual"
    )
}

pub(crate) fn read_sort_state(el: &Element) -> Option<SortState> {
    let range = att(Some(el), "ref").and_then(parse_range)?;
    let plain = el.attrs.iter().all(|a| matches!(a.local.as_str(), "ref"))
        && el.children.iter().all(|c| match c {
            nitro_xml_opc::xml::Node::Element(e) => {
                e.local == "sortCondition"
                    && e.attrs
                        .iter()
                        .all(|a| matches!(a.local.as_str(), "ref" | "descending"))
            }
            _ => true,
        });
    let mut conditions = Vec::new();
    if plain {
        for c in x_children(el, "sortCondition") {
            conditions.push(SortCondition {
                range: att(Some(c), "ref").and_then(parse_range)?,
                descending: bool_attr_or(Some(c), "descending", false),
            });
        }
    }
    let raw_xml = (!plain).then(|| {
        let mut s = String::new();
        push_element_xml(el, &mut s);
        s
    });
    Some(SortState {
        range,
        conditions,
        raw_xml,
    })
}

fn push_element_xml(el: &Element, out: &mut String) {
    out.push('<');
    out.push_str(&el.local);
    for a in &el.attrs {
        out.push(' ');
        out.push_str(&a.local);
        out.push_str("=\"");
        for ch in a.value.chars() {
            match ch {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                _ => out.push(ch),
            }
        }
        out.push('"');
    }
    if el.children.is_empty() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    for child in &el.children {
        match child {
            nitro_xml_opc::xml::Node::Element(c) => push_element_xml(c, out),
            nitro_xml_opc::xml::Node::Text(t) => {
                for ch in t.chars() {
                    match ch {
                        '&' => out.push_str("&amp;"),
                        '<' => out.push_str("&lt;"),
                        '>' => out.push_str("&gt;"),
                        _ => out.push(ch),
                    }
                }
            }
        }
    }
    out.push_str("</");
    out.push_str(&el.local);
    out.push('>');
}
