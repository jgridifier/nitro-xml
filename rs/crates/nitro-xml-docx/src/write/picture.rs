// SPDX-License-Identifier: MIT
//! Inline pictures: the `w:drawing` of a run. [`super::refs`] adds the media part and the relationship.

use indexmap::IndexMap;
use serde_json::Value;

use crate::picture_look::PictureLook;
use nitro_xml_opc::drawingml::pixels_to_emu;
use nitro_xml_opc::opc::{RelMode, Relationship};
use nitro_xml_opc::xml::{ns, Attr, Element, Node};

const SVG_NS: &str = "http://schemas.microsoft.com/office/drawing/2016/SVG/main";
const PICTURE_URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";

/// `w:drawing` for a picture put in this session (`inserted`). A picture that came with the file has no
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
    let mut drawing = drawing_tree(
        text("partName")?,
        text("svgPartName"),
        text("altText"),
        id,
        emu("widthPx"),
        emu("heightPx"),
    );
    let look = PictureLook::of(image);
    if !look.is_plain() {
        look.write(&mut drawing, emu("widthPx"), emu("heightPx"));
    }
    place(&mut drawing, image);
    Some(drawing)
}

/// Whether `now` is the picture `was` with other settings (size, wrapping, description, another file), rather than another
/// picture that stands where it stood: an edit keeps the relationship id the file gave it.
pub fn is_edit_of(was: &Value, now: &Value) -> bool {
    let id = |v: &Value| Some(v.get("image")?.get("relId")?.as_str()?.to_owned());
    id(was).is_some_and(|w| !w.is_empty() && id(now) == Some(w))
}

/// The run `el` of a picture that came with the file, with what the session changed about it.
pub fn edit_picture_run(el: &mut Element, was: &Value, now: &Value) {
    let (Some(was), Some(now)) = (was.get("image"), now.get("image")) else {
        return;
    };
    let Some(drawing) = child_mut(el, ns::W, "drawing") else {
        return;
    };
    let changed = |key: &str| was.get(key) != now.get(key);
    let emu = |key: &str| now.get(key).and_then(Value::as_f64).map(pixels_to_emu);
    if changed("widthPx") || changed("heightPx") {
        if let (Some(cx), Some(cy)) = (emu("widthPx"), emu("heightPx")) {
            each_mut(drawing, &mut |e| {
                let is = |uri: &str, local: &str| e.ns.as_deref() == Some(uri) && e.local == local;
                let shape = is(ns::A, "ext") && e.attrs.iter().any(|a| a.local == "cx");
                if is(ns::WP, "extent") || shape {
                    put(e, "cx", &cx.to_string());
                    put(e, "cy", &cy.to_string());
                }
            });
        }
    }
    if changed("altText") {
        let alt = now.get("altText").and_then(Value::as_str).unwrap_or("");
        each_mut(drawing, &mut |e| {
            if e.ns.as_deref() == Some(ns::WP) && e.local == "docPr" {
                put(e, "descr", alt);
            }
        });
    }
    if changed("partName") {
        let part = now.get("partName").and_then(Value::as_str).unwrap_or("");
        let svg = now.get("svgPartName").and_then(Value::as_str);
        each_mut(drawing, &mut |e| {
            if e.ns.as_deref() == Some(ns::A) && e.local == "blip" {
                e.attrs.retain(|a| a.local != "embed" && a.local != "link");
                e.attrs.push(embed(part));
                // The old file's vector copy and colour changes go with it.
                e.children.clear();
                e.children.extend(svg.map(svg_extension));
            }
            // A crop was for the old file.
            e.children
                .retain(|c| !matches!(c, Node::Element(c) if c.local == "srcRect"));
        });
    }
    let (look, sized) = (
        PictureLook::of(now),
        changed("widthPx") || changed("heightPx"),
    );
    if changed("look") || (sized && look.rot != 0) {
        if let (Some(cx), Some(cy)) = (emu("widthPx"), emu("heightPx")) {
            look.write(drawing, cx, cy);
        }
    }
    if changed("anchored") || changed("placement") {
        place(drawing, now);
    }
}

/// `wp:inline` or `wp:anchor`, and where and how an anchored picture sits, as `image` says.
fn place(drawing: &mut Element, image: &Value) {
    let anchored = image.get("anchored").and_then(Value::as_bool) == Some(true);
    let Some(frame) = drawing.children.iter_mut().find_map(|n| match n {
        Node::Element(e) if e.ns.as_deref() == Some(ns::WP) => Some(e),
        _ => None,
    }) else {
        return;
    };
    if !anchored && frame.local == "inline" {
        return;
    }
    let mut keep: Vec<(String, Element)> = Vec::new();
    for child in &frame.children {
        if let Node::Element(e) = child {
            keep.push((e.local.clone(), e.clone()));
        }
    }
    let mut out = el(ns::WP, if anchored { "anchor" } else { "inline" });
    let mut children: Vec<Element> = Vec::new();
    let tail = |children: &mut Vec<Element>, names: &[&str]| {
        for name in names {
            children.extend(
                keep.iter()
                    .filter(|(n, _)| n == name)
                    .map(|(_, e)| e.clone()),
            );
        }
    };
    if !anchored {
        for side in ["distT", "distB", "distL", "distR"] {
            set_bare(&mut out, side, "0");
        }
        tail(
            &mut children,
            &[
                "extent",
                "effectExtent",
                "docPr",
                "cNvGraphicFramePr",
                "graphic",
            ],
        );
    } else {
        let at = image.get("placement");
        let text = |key: &str| at.and_then(|p| p.get(key)?.as_str());
        let px = |key: &str| at.and_then(|p| p.get(key)?.as_f64()).unwrap_or(0.0);
        let behind = at.and_then(|p| p.get("behindText")?.as_bool()) == Some(true);
        // Word's own distances to the text beside a picture.
        for (key, value) in [
            ("distT", "0"),
            ("distB", "0"),
            ("distL", "114300"),
            ("distR", "114300"),
            ("simplePos", "0"),
            ("relativeHeight", "251658240"),
            ("behindDoc", if behind { "1" } else { "0" }),
            ("locked", "0"),
            ("layoutInCell", "1"),
            ("allowOverlap", "1"),
        ] {
            let was = frame.attrs.iter().find(|a| a.local == key);
            let own = was.map(|a| a.value.clone()).filter(|_| key != "behindDoc");
            set_bare(&mut out, key, own.as_deref().unwrap_or(value));
        }
        let mut simple = el(ns::WP, "simplePos");
        set_bare(&mut simple, "x", "0");
        set_bare(&mut simple, "y", "0");
        children.push(simple);
        let mut h = el(ns::WP, "positionH");
        set_bare(
            &mut h,
            "relativeFrom",
            text("relativeFrom").unwrap_or("column"),
        );
        h.children.push(Node::Element(match text("align") {
            Some(side) => with_text(ns::WP, "align", side),
            None => with_text(
                ns::WP,
                "posOffset",
                &pixels_to_emu(px("offsetXPx")).to_string(),
            ),
        }));
        children.push(h);
        let mut v = el(ns::WP, "positionV");
        set_bare(
            &mut v,
            "relativeFrom",
            text("relativeFromV").unwrap_or("paragraph"),
        );
        v.children.push(Node::Element(with_text(
            ns::WP,
            "posOffset",
            &pixels_to_emu(px("offsetYPx")).to_string(),
        )));
        children.push(v);
        tail(&mut children, &["extent", "effectExtent"]);
        children.push(wrap_element(text("wrap").unwrap_or("square")));
        tail(
            &mut children,
            &[
                "docPr",
                "cNvGraphicFramePr",
                "graphic",
                "sizeRelH",
                "sizeRelV",
            ],
        );
    }
    out.children = children.into_iter().map(Node::Element).collect();
    *frame = out;
}

fn wrap_element(kind: &str) -> Element {
    let (local, sides) = match kind {
        "tight" => ("wrapTight", true),
        "through" => ("wrapThrough", true),
        "topAndBottom" => ("wrapTopAndBottom", false),
        "none" => ("wrapNone", false),
        _ => ("wrapSquare", true),
    };
    let mut wrap = el(ns::WP, local);
    if sides {
        set_bare(&mut wrap, "wrapText", "bothSides");
    }
    if matches!(kind, "tight" | "through") {
        // The outline the text follows: the picture's own rectangle.
        let mut polygon = el(ns::WP, "wrapPolygon");
        set_bare(&mut polygon, "edited", "0");
        for (i, (x, y)) in [(0, 0), (0, 21600), (21600, 21600), (21600, 0), (0, 0)]
            .into_iter()
            .enumerate()
        {
            let mut point = el(ns::WP, if i == 0 { "start" } else { "lineTo" });
            set_bare(&mut point, "x", &x.to_string());
            set_bare(&mut point, "y", &y.to_string());
            polygon.children.push(Node::Element(point));
        }
        wrap.children.push(Node::Element(polygon));
    }
    wrap
}

fn with_text(uri: &str, local: &str, text: &str) -> Element {
    let mut e = el(uri, local);
    e.children.push(Node::Text(text.to_owned()));
    e
}

fn child_mut<'e>(parent: &'e mut Element, uri: &str, local: &str) -> Option<&'e mut Element> {
    parent.children.iter_mut().find_map(|n| match n {
        Node::Element(e) if e.ns.as_deref() == Some(uri) && e.local == local => Some(e),
        _ => None,
    })
}

fn each_mut(e: &mut Element, f: &mut dyn FnMut(&mut Element)) {
    f(e);
    for child in &mut e.children {
        if let Node::Element(c) = child {
            each_mut(c, f);
        }
    }
}

/// Set an attribute without a namespace; an empty value takes it away.
fn put(e: &mut Element, local: &str, value: &str) {
    e.attrs.retain(|a| a.local != local || a.ns.is_some());
    if !value.is_empty() {
        set_bare(e, local, value);
    }
}

/// `a:extLst` with the vector picture beside its PNG copy, as Word keeps one.
fn svg_extension(svg: &str) -> Node {
    let mut svg_blip = el(SVG_NS, "svgBlip");
    svg_blip.attrs.push(embed(svg));
    let mut ext = el(ns::A, "ext");
    set_bare(&mut ext, "uri", "{96DAC541-7B7A-43D3-8B79-37D633B846F1}");
    ext.children.push(Node::Element(svg_blip));
    let mut list = el(ns::A, "extLst");
    list.children.push(Node::Element(ext));
    Node::Element(list)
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
    blip.children.extend(svg.map(svg_extension));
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

pub(super) fn el(uri: &str, local: &str) -> Element {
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
