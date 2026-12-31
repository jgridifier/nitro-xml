// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/write/worksheet.ts (shell + sheetData);
// unmodelled children are copied from the source part. Changes listed in PROVENANCE.md.
//! One worksheet part. Comments, tables, drawings and conditional-format rewrite stay carried.

use std::collections::HashMap;
use std::io::Write;

use nitro_xml_opc::xml::ns;

use crate::edit::cf_journal::ext_xml;
use crate::edit::shift::{
    rewrite_carried_formulas, rewrite_carried_sqrefs, Axis, BandedShift, FormulaShift,
};
use crate::model::ActiveWorksheet;

use super::cross_markup::SheetMarkup;
use super::fragments::direct_child_xml;
use super::page_breaks::shift_breaks;
use super::shared_strings::SharedStringTable;
use super::sheet_data::write_sheet_data;
use super::sheet_props::{
    auto_filter_xml, carry_view_attrs, cols_xml, dimension_xml, merge_cells_xml, sheet_format_xml,
    sheet_views_xml,
};
use super::xml_out::XML_HEADER;
use crate::edit::sparkline_ops::{with_sparklines, without_ext, without_sparklines};

const NS_XR2: &str = "http://schemas.microsoft.com/office/spreadsheetml/2015/revision2";
const NS_XR3: &str = "http://schemas.microsoft.com/office/spreadsheetml/2016/revision3";

/// Child order from `CT_Worksheet`. Generated names replace the source; the rest are copied.
const ORDER: &[&str] = &[
    "sheetPr",
    "dimension",
    "sheetViews",
    "sheetFormatPr",
    "cols",
    "sheetData",
    "sheetCalcPr",
    "sheetProtection",
    "protectedRanges",
    "scenarios",
    "autoFilter",
    "sortState",
    "dataConsolidate",
    "customSheetViews",
    "mergeCells",
    "phoneticPr",
    "conditionalFormatting",
    "dataValidations",
    "hyperlinks",
    "printOptions",
    "pageMargins",
    "pageSetup",
    "headerFooter",
    "rowBreaks",
    "colBreaks",
    "customProperties",
    "cellWatches",
    "ignoredErrors",
    "smartTags",
    "drawing",
    "legacyDrawing",
    "legacyDrawingHF",
    "drawingHF",
    "picture",
    "oleObjects",
    "controls",
    "webPublishItems",
    "tableParts",
    "extLst",
];

const OWNED: &[&str] = &[
    "dimension",
    "sheetViews",
    "sheetFormatPr",
    "cols",
    "sheetData",
    "autoFilter",
    "mergeCells",
];

/// Shift log and dynamic-array flag threaded through one worksheet write.
pub struct SheetWriteExtra<'a> {
    pub shifts: &'a [BandedShift],
    /// The shifts of every sheet: references in carried validation formulas follow them.
    pub formula_shifts: &'a [FormulaShift],
    pub dynamic_cm: u32,
    pub dynamic_used: &'a mut bool,
    /// Relationship id of a drawing part the writer just created for this sheet (Insert Chart).
    pub new_drawing_rid: Option<&'a str>,
    /// Relationship id of the VML drawing a sheet got with its first note: it gets a `<legacyDrawing>`.
    pub legacy_drawing_rid: Option<&'a str>,
    /// The sheet's last note went and its VML drawing with it: the carried `<legacyDrawing>` is dropped.
    pub drop_legacy_drawing: bool,
    /// Validations edited this session: the sheet's `<dataValidations>` is regenerated from them.
    pub validations: Option<&'a [crate::model::DataValidation]>,
    /// Tab colour edited this session: `Some(Some("RRGGBB"))` sets, `Some(None)` clears (#684).
    pub tab_color: Option<Option<&'a str>>,
    /// Sheet renames this session: carried `<hyperlinks>` locations follow them.
    pub renames: &'a [(String, String)],
    /// Conditional formats and hyperlinks after the session's edits: they replace the carried ones.
    pub moved_markup: Option<&'a SheetMarkup>,
    /// Sparklines changed this session: they replace the ones in the carried `<extLst>`. `None` keeps those.
    pub sparklines: Option<&'a [crate::model::SparklineGroup]>,
    /// The extensions that list the sheet's slicer parts, when its slicers changed: they replace the carried ones.
    pub slicer_lists: Option<&'a str>,
    /// Tables added or removed this session: the sheet's `<tableParts>` is regenerated from these
    /// relationship ids. `None` keeps the carried element.
    pub table_parts: Option<&'a [String]>,
    /// Ignore Error edited this sheet's list this session: `<ignoredErrors>` is regenerated from it (and left out when
    /// it is empty). `None` keeps the carried element, which follows row and column shifts.
    pub ignored_errors: Option<&'a [crate::error_check::IgnoredError]>,
    /// The Page Layout tab edited this sheet's print setup: its elements replace the carried ones. `None` keeps them.
    pub page_layout: Option<&'a crate::page_layout::PageLayout>,
}

/// Write the part to `out`. The rows go out as they are made: only the rest of the sheet is ever text in memory.
pub fn write_worksheet<'a>(
    out: &mut dyn Write,
    sheet: &'a ActiveWorksheet,
    tab_selected: bool,
    xf_of: &[u32],
    strings: &mut SharedStringTable<'_, 'a>,
    source_xml: Option<&str>,
    extra: SheetWriteExtra<'_>,
) -> Result<(), String> {
    let mut generated: HashMap<&str, String> = HashMap::new();
    generated.insert("dimension", dimension_xml(sheet));
    generated.insert("sheetViews", sheet_views_xml(sheet, tab_selected));
    let source = source_xml.map(direct_child_xml).unwrap_or_default();
    let source_format = source
        .iter()
        .find(|(name, _)| name == "sheetFormatPr")
        .map(|(_, xml)| xml.as_str());
    generated.insert("sheetFormatPr", sheet_format_xml(sheet, source_format));
    generated.insert("cols", cols_xml(sheet, xf_of));
    generated.insert("autoFilter", auto_filter_xml(sheet));
    generated.insert("mergeCells", merge_cells_xml(sheet));
    let mut grouped: HashMap<String, Vec<String>> = HashMap::new();
    for (name, xml) in source {
        grouped.entry(name).or_default().push(xml);
    }
    if let Some(src_views) = grouped.get("sheetViews").and_then(|v| v.first()) {
        let views = generated.remove("sheetViews").unwrap_or_default();
        generated.insert("sheetViews", carry_view_attrs(views, src_views));
    }
    if let Some(color) = extra.tab_color {
        let carried = grouped.remove("sheetPr").unwrap_or_default();
        if let Some(xml) = rewrite_sheet_pr(carried.first().map(String::as_str), color) {
            grouped.insert("sheetPr".to_owned(), vec![xml]);
        }
    }
    if extra.sparklines.is_some() {
        // The model's groups go in after the carried extensions have followed the shifts.
        let kept = grouped
            .remove("extLst")
            .and_then(|e| e.first().and_then(|x| without_sparklines(x)));
        if let Some(kept) = kept {
            grouped.insert("extLst".to_owned(), vec![kept]);
        }
    }
    if let Some(lists) = extra.slicer_lists {
        let kept = grouped
            .remove("extLst")
            .and_then(|e| e.first().and_then(|x| without_ext(x, "slicerList")));
        let next = match kept.as_deref().and_then(|e| Some((e, e.rfind("</")?))) {
            Some((e, at)) => format!("{}{lists}{}", &e[..at], &e[at..]),
            None if lists.is_empty() => String::new(),
            None => format!("<extLst>{lists}</extLst>"),
        };
        if !next.is_empty() {
            grouped.insert("extLst".to_owned(), vec![next]);
        }
    }
    if let Some(layout) = extra.page_layout {
        layout.rewrite(&mut grouped);
    }
    if !extra.renames.is_empty() {
        if let Some(chunks) = grouped.get_mut("hyperlinks") {
            for chunk in chunks {
                if let Some(next) = crate::edit::sheet_refs::rename_in_xml(chunk, extra.renames) {
                    *chunk = next;
                }
            }
        }
    }
    if extra.drop_legacy_drawing {
        grouped.remove("legacyDrawing");
    }
    for (name, axis) in [("rowBreaks", Axis::Row), ("colBreaks", Axis::Col)] {
        if let Some(chunks) = grouped.get_mut(name) {
            chunks.retain_mut(|chunk| match shift_breaks(chunk, axis, extra.shifts) {
                Some(next) => {
                    *chunk = next;
                    true
                }
                None => false,
            });
        }
    }
    let moves: Vec<_> = extra.shifts.iter().filter_map(|b| b.rect).collect();
    if !moves.is_empty() {
        if let Some(chunks) = grouped.get_mut("hyperlinks") {
            for chunk in chunks {
                *chunk = crate::edit::move_cells::rewrite_hyperlink_refs(chunk, &moves);
            }
        }
    }
    // The replay of the journal already applied every shift to the conditional formats, so they skip the shifts below.
    let mut ext_cf = None;
    if let Some(markup) = extra.moved_markup {
        grouped.insert(
            "conditionalFormatting".to_owned(),
            markup.conditional_formats.clone(),
        );
        if let Some(rules) = &markup.ext_conditional_formats {
            drop_ext(&mut grouped, "conditionalFormattings");
            ext_cf = Some(ext_xml(rules));
        }
        if let Some(links) = &markup.hyperlinks {
            if links.is_empty() {
                grouped.remove("hyperlinks");
            } else {
                grouped.insert("hyperlinks".to_owned(), vec![links.clone()]);
            }
        }
    }
    // Every validation is in the model's list now: none is left for the extension.
    if extra
        .validations
        .is_some_and(|rules| rules.iter().all(|r| !r.from_ext))
    {
        drop_ext(&mut grouped, "dataValidations");
    }
    // Carried children keep their source prefixes (`<x:pageMargins>` from a prefixed part).
    let attrs = super::fragments::root_namespaces(
        source_xml,
        &[
            ("", ns::X),
            ("r", ns::R),
            ("mc", ns::MC),
            ("x14ac", ns::X14AC),
            ("xr", ns::XR),
            ("xr2", NS_XR2),
            ("xr3", NS_XR3),
        ],
        &["x14ac", "xr", "xr2", "xr3"],
    );
    let mut body = format!("{XML_HEADER}<worksheet{attrs}>");
    for name in ORDER {
        if *name == "sheetData" {
            out.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
            body.clear();
            write_sheet_data(
                out,
                strings,
                xf_of,
                extra.dynamic_cm,
                extra.dynamic_used,
                sheet,
            )
            .map_err(|e| e.to_string())?;
        } else if OWNED.contains(name) {
            if let Some(xml) = generated.get(name) {
                if !xml.is_empty() {
                    body.push_str(xml);
                }
            }
        } else if *name == "drawing" && !grouped.contains_key("drawing") {
            if let Some(rid) = extra.new_drawing_rid {
                body.push_str(&format!("<drawing r:id=\"{rid}\"/>"));
            }
        } else if *name == "legacyDrawing" && !grouped.contains_key("legacyDrawing") {
            if let Some(rid) = extra.legacy_drawing_rid {
                body.push_str(&format!("<legacyDrawing r:id=\"{rid}\"/>"));
            }
        } else if let (true, Some(rids)) = (*name == "tableParts", extra.table_parts) {
            body.push_str(&super::table_parts::table_parts_xml(rids));
        } else if let (true, Some(rules)) = (*name == "dataValidations", extra.validations) {
            body.push_str(&crate::edit::dv::validations_xml(rules));
        } else if let (true, Some(list)) = (*name == "ignoredErrors", extra.ignored_errors) {
            body.push_str(&crate::error_check::ignored_errors_xml(list));
        } else if *name == "extLst" {
            let carried = grouped.get(*name).and_then(|c| c.first());
            let followed = carried.map(|chunk| {
                let kept = if extra.shifts.is_empty() {
                    chunk.clone()
                } else {
                    drop_empty_ext_validations(
                        rewrite_carried_sqrefs(chunk, extra.shifts).unwrap_or_default(),
                    )
                };
                rewrite_carried_formulas(&kept, &sheet.name, extra.formula_shifts)
            });
            let grown = match (&followed, ext_cf.as_deref().filter(|x| !x.is_empty())) {
                (Some(list), Some(rules)) => list
                    .rfind("</")
                    .map(|at| format!("{}{rules}{}", &list[..at], &list[at..])),
                (None, Some(rules)) => Some(format!("<extLst>{rules}</extLst>")),
                (_, None) => followed,
            };
            let done = match extra.sparklines {
                Some(groups) => with_sparklines(grown.as_deref(), groups),
                None => grown,
            };
            body.push_str(&done.unwrap_or_default());
        } else if let Some(chunks) = grouped.get(*name) {
            for chunk in chunks {
                if *name == "conditionalFormatting" {
                    body.push_str(chunk);
                    continue;
                }
                let kept = if extra.shifts.is_empty() || !chunk.contains("sqref") {
                    Some(chunk.clone())
                } else {
                    rewrite_carried_sqrefs(chunk, extra.shifts)
                };
                let Some(kept) = kept else { continue };
                if *name == "dataValidations" && !extra.formula_shifts.is_empty() {
                    body.push_str(&rewrite_carried_formulas(
                        &kept,
                        &sheet.name,
                        extra.formula_shifts,
                    ));
                } else {
                    body.push_str(&kept);
                }
            }
        }
    }
    body.push_str("</worksheet>");
    out.write_all(body.as_bytes()).map_err(|e| e.to_string())
}

/// Take the extension that holds the element `named` out of the carried `<extLst>`.
fn drop_ext(grouped: &mut HashMap<String, Vec<String>>, named: &str) {
    let Some(list) = grouped.get("extLst").and_then(|e| e.first()) else {
        return;
    };
    match without_ext(list, named) {
        Some(kept) => grouped.insert("extLst".to_owned(), vec![kept]),
        None => grouped.remove("extLst"),
    };
}

/// `ext_lst` without the validations whose cells were all deleted (Excel rejects an empty `xm:sqref`), the list's
/// `count` put right, and without the list when it is left empty.
fn drop_empty_ext_validations(ext_lst: String) -> String {
    const OPEN: &str = "<x14:dataValidation ";
    const CLOSE: &str = "</x14:dataValidation>";
    let empty = |x: &str| x.contains("<xm:sqref></xm:sqref>") || x.contains("<xm:sqref/>");
    if !empty(&ext_lst) || !ext_lst.contains(OPEN) {
        return ext_lst;
    }
    let mut out = String::with_capacity(ext_lst.len());
    let mut rest = ext_lst.as_str();
    let mut left = 0usize;
    while let Some(at) = rest.find(OPEN) {
        out.push_str(&rest[..at]);
        let Some(end) = rest[at..].find(CLOSE).map(|e| at + e + CLOSE.len()) else {
            break;
        };
        if !empty(&rest[at..end]) {
            out.push_str(&rest[at..end]);
            left += 1;
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    if left == 0 {
        return without_ext(&out, "dataValidations").unwrap_or_default();
    }
    const LIST: &str = "<x14:dataValidations";
    if let Some(at) = out.find(LIST) {
        let open_end = out[at..].find('>').map_or(out.len(), |e| at + e);
        if let Some(value) = out[at..open_end].find(" count=\"").map(|c| at + c + 8) {
            if let Some(len) = out[value..].find('"') {
                out.replace_range(value..value + len, &left.to_string());
            }
        }
    }
    out
}

/// `sheetPr` with its `tabColor` replaced (or dropped for `None`); other children stay as carried.
/// `None` back means the part needs no `sheetPr` at all.
fn rewrite_sheet_pr(carried: Option<&str>, color: Option<&str>) -> Option<String> {
    let tab = color.map(|c| format!("<tabColor rgb=\"FF{}\"/>", c.trim_start_matches('#')));
    let Some(xml) = carried else {
        return tab.map(|t| format!("<sheetPr>{t}</sheetPr>"));
    };
    // Drop any carried `<tabColor …/>` (it is always self-closing).
    let mut kept = xml.to_owned();
    if let Some(at) = kept.find("<tabColor") {
        if let Some(len) = kept[at..].find("/>") {
            kept.replace_range(at..at + len + 2, "");
        }
    }
    let Some(tab) = tab else {
        return if kept.trim_end_matches("/>").trim() == "<sheetPr" || kept == "<sheetPr></sheetPr>"
        {
            None
        } else {
            Some(kept)
        };
    };
    if let Some(head) = kept.strip_suffix("/>") {
        // `<sheetPr a="b"/>` → open it up around the new child.
        return Some(format!("{head}>{tab}</sheetPr>"));
    }
    // `tabColor` is the first child of `sheetPr`.
    let open_end = kept.find('>')? + 1;
    kept.insert_str(open_end, &tab);
    Some(kept)
}
