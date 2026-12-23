// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/read/drawing.ts; changes listed in
// PROVENANCE.md.
//! Spreadsheet drawing part (`xdr:wsDr`) → sheet drawing objects for the live grid.

use nitro_xml_opc::opc::relationship_types;
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::xml::{ns, parse_xml_str, Element};

use crate::model::{DrawingAnchor, DrawingMarker, DrawingObject, EditAs};
use crate::xml_util::{a_first, att, children_ns, elements, first_ns, rel_attr};

const ANCHOR_PARTS: &[&str] = &["from", "to", "ext", "pos", "clientData"];

/// Office 2011 chart style relationship (not in the ECMA OPC rel-types list).
const CHART_STYLE_REL: &str = "http://schemas.microsoft.com/office/2011/relationships/chartStyle";

#[derive(Debug, Clone, Copy, Default)]
struct ChartStyleFonts {
    axis_pt: Option<f64>,
    legend_pt: Option<f64>,
    title_pt: Option<f64>,
}

fn chart_style_fonts(pkg: &mut Package, chart_part: &str) -> ChartStyleFonts {
    let Some(style_part) = pkg
        .target_of_type(chart_part, CHART_STYLE_REL)
        .ok()
        .flatten()
    else {
        return ChartStyleFonts::default();
    };
    let Some(xml) = nitro_xml_opc::opc::repair::ok_or_note(&style_part, pkg.text(&style_part))
    else {
        return ChartStyleFonts::default();
    };
    let Ok(doc) = parse_xml_str(xml) else {
        return ChartStyleFonts::default();
    };
    let mut out = ChartStyleFonts::default();
    for node in elements(&doc.root) {
        let pt = elements(node)
            .find(|e| e.local == "defRPr")
            .and_then(|e| att(Some(e), "sz"))
            .and_then(|s| s.parse::<f64>().ok())
            .map(|sz| sz / 100.0);
        match node.local.as_str() {
            "valueAxis" | "categoryAxis" => {
                if out.axis_pt.is_none() {
                    out.axis_pt = pt;
                }
            }
            "legend" => out.legend_pt = pt,
            "title" => out.title_pt = pt,
            _ => {}
        }
    }
    out
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let (chunks, rest) = data.as_chunks::<3>();
    for chunk in chunks {
        let n = ((chunk[0] as u32) << 16) | ((chunk[1] as u32) << 8) | chunk[2] as u32;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
    }
    if rest.len() == 1 {
        let n = (rest[0] as u32) << 16;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rest.len() == 2 {
        let n = ((rest[0] as u32) << 16) | ((rest[1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push('=');
    }
    out
}

fn xdr_first<'a>(parent: Option<&'a Element>, local: &str) -> Option<&'a Element> {
    parent.and_then(|p| first_ns(p, local, ns::XDR))
}

fn int_child(parent: Option<&Element>, local: &str) -> i64 {
    xdr_first(parent, local)
        .map(|el| el.text_content())
        .and_then(|t| t.trim().parse::<f64>().ok())
        .map(|n| n.round() as i64)
        .unwrap_or(0)
}

fn marker(node: Option<&Element>) -> DrawingMarker {
    DrawingMarker {
        col: int_child(node, "col").max(0) as u32,
        col_offset: int_child(node, "colOff"),
        row: int_child(node, "row").max(0) as u32,
        row_offset: int_child(node, "rowOff"),
    }
}

fn read_anchor(anchor: &Element) -> DrawingAnchor {
    if anchor.local == "absoluteAnchor" {
        let pos = xdr_first(Some(anchor), "pos");
        let mut result = DrawingAnchor {
            from: DrawingMarker {
                row: 0,
                col: 0,
                col_offset: att(pos, "x").and_then(|v| v.parse().ok()).unwrap_or(0),
                row_offset: att(pos, "y").and_then(|v| v.parse().ok()).unwrap_or(0),
            },
            to: None,
            ext: None,
            edit_as: EditAs::Absolute,
        };
        if let Some(ext) = xdr_first(Some(anchor), "ext") {
            result.ext = Some((
                att(Some(ext), "cx")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0),
                att(Some(ext), "cy")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0),
            ));
        }
        return result;
    }
    let edit_as = if anchor.local == "oneCellAnchor" {
        EditAs::OneCell
    } else {
        // An absent `editAs` is `twoCell` (ECMA-376 ST_EditAs default); a present but unknown value is kept as such.
        att(Some(anchor), "editAs").map_or_else(EditAs::default, |v| {
            EditAs::parse(v).unwrap_or(EditAs::Unrecognised)
        })
    };
    let mut result = DrawingAnchor {
        from: marker(xdr_first(Some(anchor), "from")),
        to: None,
        ext: None,
        edit_as,
    };
    if let Some(to) = xdr_first(Some(anchor), "to") {
        result.to = Some(marker(Some(to)));
    }
    if let Some(ext) = xdr_first(Some(anchor), "ext") {
        result.ext = Some((
            att(Some(ext), "cx")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            att(Some(ext), "cy")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
        ));
    }
    result
}

fn non_visual(content: &Element) -> Option<&Element> {
    let nv = elements(content).find(|node| node.local.starts_with("nv"));
    xdr_first(nv, "cNvPr")
}

fn describe(content: &Element) -> String {
    match content.local.as_str() {
        "sp" => {
            let nv = xdr_first(Some(content), "nvSpPr");
            let c_nv = xdr_first(nv, "cNvSpPr");
            if att(c_nv, "txBox") == Some("1") {
                "text box".into()
            } else {
                "shape".into()
            }
        }
        "grpSp" => "group".into(),
        "cxnSp" => "connector".into(),
        "contentPart" => "ink".into(),
        "AlternateContent" => "form control or extended object".into(),
        other => other.to_string(),
    }
}

fn unsupported(anchor: DrawingAnchor, description: impl Into<String>) -> DrawingObject {
    DrawingObject::Unsupported {
        anchor,
        description: description.into(),
    }
}

/// Parse `xdr:wsDr` into drawing objects (pictures/charts modelled; else unsupported).
pub fn parse_drawing(
    pkg: &mut Package,
    part_name: &str,
    worksheet_part: &str,
    warn: &mut impl FnMut(String),
) -> Vec<DrawingObject> {
    let Some(xml) = nitro_xml_opc::opc::repair::ok_or_note(part_name, pkg.text(part_name))
        .map(|s| s.to_owned())
    else {
        return Vec::new();
    };
    let doc = match parse_xml_str(&xml) {
        Ok(doc) => doc,
        Err(e) => {
            nitro_xml_opc::opc::repair::note(
                part_name,
                nitro_xml_opc::opc::repair::What::Dropped,
                format!(
                    "the drawing could not be parsed ({e}); its pictures and charts were dropped"
                ),
            );
            return Vec::new();
        }
    };
    let root = &doc.root;
    let rels = match pkg.rels(part_name) {
        Ok(rels) => Some(rels.clone()),
        Err(e) => {
            nitro_xml_opc::opc::repair::note(
                part_name,
                nitro_xml_opc::opc::repair::What::Dropped,
                format!("the drawing's relationships could not be read ({e}); its pictures and charts were dropped"),
            );
            None
        }
    };
    let mut out = Vec::new();
    let mut slicers = if xml.contains(crate::slicer::NS_DRAWING_SLICER) {
        crate::slicer::read_slicers(pkg, worksheet_part)
    } else {
        Default::default()
    };
    for anchor_el in elements(root) {
        if !matches!(
            anchor_el.local.as_str(),
            "twoCellAnchor" | "oneCellAnchor" | "absoluteAnchor"
        ) {
            continue;
        }
        let anchor = read_anchor(anchor_el);
        let content = elements(anchor_el).find(|node| !ANCHOR_PARTS.contains(&node.local.as_str()));
        let Some(content) = content else {
            continue;
        };
        if let Some(mut s) = crate::slicer::slicer_name(content).and_then(|n| slicers.remove(n)) {
            s.anchor = anchor;
            out.push(DrawingObject::Slicer(Box::new(s)));
            continue;
        }
        let c_nv = non_visual(content);
        let name = att(c_nv, "name").map(|s| s.to_owned());
        if content.local == "pic" {
            let blip_fill = xdr_first(Some(content), "blipFill");
            let blip = a_first(blip_fill, "blip");
            let rid = rel_attr(blip, "embed").unwrap_or("");
            let target = rels
                .as_ref()
                .and_then(|map| map.get(rid).and_then(|rel| pkg.target(part_name, rel)));
            if let Some(target) = target.filter(|t| pkg.has(t)) {
                let content_type = pkg
                    .content_type(&target)
                    .unwrap_or("application/octet-stream")
                    .to_owned();
                let data_url = match pkg.read(&target) {
                    Ok(Some(bytes)) => Some(format!(
                        "data:{content_type};base64,{}",
                        base64_encode(&bytes)
                    )),
                    Ok(None) => None,
                    Err(e) => {
                        nitro_xml_opc::opc::repair::note(
                            part_name,
                            nitro_xml_opc::opc::repair::What::Dropped,
                            format!("picture {target} could not be read ({e}); it is not shown"),
                        );
                        None
                    }
                };
                out.push(DrawingObject::Image {
                    anchor,
                    part_name: target,
                    content_type,
                    name,
                    description: att(c_nv, "descr").map(|s| s.to_owned()),
                    data_url,
                });
            } else {
                out.push(unsupported(anchor, "linked picture"));
            }
            continue;
        }
        if content.local == "graphicFrame" {
            let graphic = a_first(Some(content), "graphic");
            let data = a_first(graphic, "graphicData");
            let chart_ref = data.and_then(|d| first_ns(d, "chart", ns::C));
            let rid = rel_attr(chart_ref, "id").unwrap_or("");
            let target = rels
                .as_ref()
                .and_then(|map| map.get(rid).and_then(|rel| pkg.target(part_name, rel)));
            if let Some(target) = target {
                match pkg.text(&target).map(|t| t.map(|s| s.to_owned())) {
                    Ok(Some(chart_xml)) => {
                        let fonts = chart_style_fonts(pkg, &target);
                        out.push(DrawingObject::Chart {
                            anchor,
                            part_name: target,
                            name,
                            chart_xml,
                            axis_font_size_pt: fonts.axis_pt,
                            legend_font_size_pt: fonts.legend_pt,
                            title_font_size_pt: fonts.title_pt,
                        });
                    }
                    _ => {
                        nitro_xml_opc::opc::repair::note(
                            part_name,
                            nitro_xml_opc::opc::repair::What::Dropped,
                            format!("chart {target} could not be read; it is not shown"),
                        );
                        warn(format!(
                            "Chart {target} could not be read; it is kept but not shown."
                        ));
                        out.push(unsupported(anchor, "chart"));
                    }
                }
                continue;
            }
            let uri = att(data, "uri").unwrap_or("");
            let desc = if uri.contains("diagram") {
                "smartArt"
            } else if uri.contains("chartex") {
                "chart (newer type)"
            } else {
                "graphic frame"
            };
            out.push(unsupported(anchor, desc));
            continue;
        }
        out.push(unsupported(anchor, describe(content)));
    }
    out
}

/// Load drawings for a worksheet part via its `drawing` relationship (or `<drawing r:id>`).
///
/// Rel lookup stays in the thin wrapper; `parse_drawing` is never-inlined so drawing-free
/// sheets (xlsx S gate) do not TurboFan-compile the chart/image parse path on first open (#30).
pub fn load_sheet_drawings(
    pkg: &mut Package,
    worksheet_part: &str,
    sheet_xml_root: Option<&Element>,
    warn: &mut impl FnMut(String),
) -> Vec<DrawingObject> {
    let Some(target) = resolve_drawing_part(pkg, worksheet_part, sheet_xml_root) else {
        return Vec::new();
    };
    parse_drawing_outlined(pkg, &target, worksheet_part, warn)
}

fn resolve_drawing_part(
    pkg: &mut Package,
    worksheet_part: &str,
    sheet_xml_root: Option<&Element>,
) -> Option<String> {
    if let Some(root) = sheet_xml_root {
        if let Some(drawing) = children_ns(root, "drawing", ns::X)
            .into_iter()
            .next()
            .or_else(|| elements(root).find(|e| e.local == "drawing"))
        {
            if let Some(rid) = rel_attr(Some(drawing), "id") {
                let rel = pkg
                    .rels(worksheet_part)
                    .ok()
                    .and_then(|rels| rels.get(rid).cloned());
                if let Some(rel) = rel {
                    if let Some(target) = pkg.target(worksheet_part, &rel) {
                        return Some(target);
                    }
                }
            }
        }
    }
    pkg.target_of_type(worksheet_part, relationship_types::DRAWING)
        .ok()
        .flatten()
}

#[inline(never)]
fn parse_drawing_outlined(
    pkg: &mut Package,
    target: &str,
    worksheet_part: &str,
    warn: &mut impl FnMut(String),
) -> Vec<DrawingObject> {
    parse_drawing(pkg, target, worksheet_part, warn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_excel_with_attachments_missing_unsupported_placeholders() {
        // Catches: ExcelWithAttachments shapes/groups never become .xg-obj-unsupported drawings.
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../fixtures/real/xlsx/poi-ExcelWithAttachments.xlsm"
        ))
        .expect("fixture");
        let mut pkg = Package::open(&bytes).expect("pkg");
        let sheet = "xl/worksheets/sheet1.xml";
        let mut warns = Vec::new();
        let mut warn = |m: String| warns.push(m);
        let drawings = load_sheet_drawings(&mut pkg, sheet, None, &mut warn);
        assert!(
            drawings
                .iter()
                .any(|d| matches!(d, DrawingObject::Unsupported { .. })),
            "expected unsupported drawing placeholders, got {drawings:?}"
        );
    }
}
