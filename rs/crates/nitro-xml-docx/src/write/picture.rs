// SPDX-License-Identifier: MIT
//! Inline pictures: the `w:drawing` of a run. [`super::refs`] adds the media part and the relationship.

use indexmap::IndexMap;
use serde_json::Value;

use nitro_xml_opc::drawingml::pixels_to_emu;
use nitro_xml_opc::opc::{RelMode, Relationship};
use nitro_xml_opc::xml::{ns, Attr, Element, Node};

const SVG_NS: &str = "http://schemas.microsoft.com/office/drawing/2016/SVG/main";
const PICTURE_URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";

/// `w:drawing` / `wp:inline` for a picture put in this session (`inserted`). A picture that came with the file has no
/// such mark, so this returns `None` and the caller keeps the old drawing.
pub fn inline_drawing(image: &Value) -> Option<Element> {
    if image.get("inserted").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let text = |key: &str| {
        image
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let emu = |key: &str| {
        let px = image.get(key).and_then(Value::as_f64).unwrap_or(64.0);
        pixels_to_emu(px.max(1.0))
    };
    let id = image.get("docPrId").and_then(Value::as_i64).unwrap_or(1);
    Some(drawing_tree(
        text("partName")?,
        text("svgPartName"),
        text("altText"),
        id,
        emu("widthPx"),
        emu("heightPx"),
    ))
}

fn embed(part: &str) -> Attr {
    Attr {
        ns: Some(ns::R.into()),
        local: "embed".to_owned(),
        value: format!("{}{part}", super::refs::MEDIA),
    }
}

fn drawing_tree(
    part: &str,
    svg: Option<&str>,
    alt: Option<&str>,
    doc_id: i64,
    cx: i64,
    cy: i64,
) -> Element {
    let mut blip = el(ns::A, "blip");
    blip.attrs.push(embed(part));
    if let Some(svg) = svg {
        // The vector picture beside its PNG copy, as Word keeps one.
        let mut svg_blip = el(SVG_NS, "svgBlip");
        svg_blip.attrs.push(embed(svg));
        let mut ext = el(ns::A, "ext");
        set_bare(&mut ext, "uri", "{96DAC541-7B7A-43D3-8B79-37D633B846F1}");
        ext.children.push(Node::Element(svg_blip));
        let mut list = el(ns::A, "extLst");
        list.children.push(Node::Element(ext));
        blip.children.push(Node::Element(list));
    }
    let mut stretch = el(ns::A, "stretch");
    stretch.children.push(Node::Element(el(ns::A, "fillRect")));
    let mut blip_fill = el(ns::PIC, "blipFill");
    blip_fill.children.push(Node::Element(blip));
    blip_fill.children.push(Node::Element(stretch));

    let mut off = el(ns::A, "off");
    set_bare(&mut off, "x", "0");
    set_bare(&mut off, "y", "0");
    let mut ext = el(ns::A, "ext");
    set_bare(&mut ext, "cx", &cx.to_string());
    set_bare(&mut ext, "cy", &cy.to_string());
    let mut xfrm = el(ns::A, "xfrm");
    xfrm.children.push(Node::Element(off));
    xfrm.children.push(Node::Element(ext));
    let mut geom = el(ns::A, "prstGeom");
    set_bare(&mut geom, "prst", "rect");
    geom.children.push(Node::Element(el(ns::A, "avLst")));
    let mut sp_pr = el(ns::PIC, "spPr");
    sp_pr.children.push(Node::Element(xfrm));
    sp_pr.children.push(Node::Element(geom));

    let mut c_nv_pr = el(ns::PIC, "cNvPr");
    set_bare(&mut c_nv_pr, "id", "0");
    set_bare(&mut c_nv_pr, "name", "Picture");
    let mut nv = el(ns::PIC, "nvPicPr");
    nv.children.push(Node::Element(c_nv_pr));
    nv.children.push(Node::Element(el(ns::PIC, "cNvPicPr")));

    let mut pic = el(ns::PIC, "pic");
    pic.children.push(Node::Element(nv));
    pic.children.push(Node::Element(blip_fill));
    pic.children.push(Node::Element(sp_pr));

    let mut data = el(ns::A, "graphicData");
    set_bare(&mut data, "uri", PICTURE_URI);
    data.children.push(Node::Element(pic));
    let mut graphic = el(ns::A, "graphic");
    graphic.children.push(Node::Element(data));

    let mut extent = el(ns::WP, "extent");
    set_bare(&mut extent, "cx", &cx.to_string());
    set_bare(&mut extent, "cy", &cy.to_string());
    let mut doc_pr = el(ns::WP, "docPr");
    set_bare(&mut doc_pr, "id", &doc_id.to_string());
    set_bare(&mut doc_pr, "name", &format!("Picture {doc_id}"));
    if let Some(alt) = alt {
        set_bare(&mut doc_pr, "descr", alt);
    }
    let mut inline = el(ns::WP, "inline");
    inline.children.push(Node::Element(extent));
    inline.children.push(Node::Element(doc_pr));
    inline.children.push(Node::Element(graphic));

    let mut drawing = el(ns::W, "drawing");
    drawing.children.push(Node::Element(inline));
    drawing
}

fn el(uri: &str, local: &str) -> Element {
    Element {
        ns: Some(uri.into()),
        local: local.to_owned(),
        attrs: Vec::new(),
        children: Vec::new(),
    }
}

fn set_bare(element: &mut Element, local: &str, value: &str) {
    element.attrs.push(Attr {
        ns: None,
        local: local.to_owned(),
        value: value.to_owned(),
    });
}

pub(crate) fn rels_xml(rels: &IndexMap<String, Relationship>) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for rel in rels.values() {
        out.push_str("<Relationship Id=\"");
        out.push_str(&xml_attr(&rel.id));
        out.push_str("\" Type=\"");
        out.push_str(&xml_attr(&rel.type_));
        out.push_str("\" Target=\"");
        out.push_str(&xml_attr(&rel.target));
        out.push('"');
        if rel.mode == RelMode::External {
            out.push_str(" TargetMode=\"External\"");
        }
        out.push_str("/>");
    }
    out.push_str("</Relationships>");
    out
}

fn xml_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}
