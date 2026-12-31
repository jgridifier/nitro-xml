// SPDX-License-Identifier: MIT
//! `{"op":"section","at":<paraId|null>, ...}`: change one section's `w:sectPr`.
//!
//! `at` is the `paraId` of the paragraph that ends the section, `null` for the document's last section, `"*"` for every
//! section. Each other key is one property; a missing key leaves that property alone:
//! `margins` `{top,right,bottom,left}` (twips), `size` `{w,h}` (twips, the paper upright), `orient`
//! `"portrait"|"landscape"`, `columns` `{count,space?,separator?,widths?:[[w,space],...]}`, `titlePage` (a first page
//! without the others' header and footer), `headerDistance` / `footerDistance` (twips from the edge of the page), `borders` `{style,size,color}` (the same line on the four sides of the page, 24
//! points in from its edge; `size` in eighths of a point; `{}` takes them away).

use serde_json::Value;

use nitro_xml_opc::xml::{ns, Element, Node};

use super::super::element::{first_w_mut, make_w, remove_w_children, set_w_attr};
use super::PackageEdit;
use crate::xml_util::{first_w, get_w};

/// `CT_SectPr`'s children in schema order.
const ORDER: &[&str] = &[
    "headerReference",
    "footerReference",
    "footnotePr",
    "endnotePr",
    "type",
    "pgSz",
    "pgMar",
    "paperSrc",
    "pgBorders",
    "lnNumType",
    "pgNumType",
    "cols",
    "formProt",
    "vAlign",
    "noEndnote",
    "titlePg",
    "textDirection",
    "bidi",
    "rtlGutter",
    "docGrid",
    "printerSettings",
    "sectPrChange",
];

pub(super) fn apply(package: &mut PackageEdit<'_>, op: &Value) -> Result<(), String> {
    let at = op.get("at").and_then(Value::as_str);
    let mut touched = 0;
    for_each_section(package.document()?, at, &mut |sect| {
        touched += 1;
        change(sect, op)
    })?;
    if touched == 0 {
        // The paragraph that ended the section was deleted since: its section is gone with it.
        return Ok(());
    }
    Ok(())
}

/// Call `f` with the `w:sectPr` the paragraph `at` ends (`None`: the last section, made when the body has none;
/// `"*"`: every section, in order).
pub(crate) fn for_each_section(
    root: &mut Element,
    at: Option<&str>,
    f: &mut dyn FnMut(&mut Element) -> Result<(), String>,
) -> Result<(), String> {
    let body = body_mut(root).ok_or("w:body not found")?;
    if at.is_none_or(|a| a == "*") && first_w_mut(body, "sectPr").is_none() {
        body.children.push(Node::Element(make_w("sectPr")));
    }
    if at.is_some() {
        in_paragraphs(body, at.filter(|a| *a != "*"), f)?;
    }
    if at.is_none_or(|a| a == "*") {
        if let Some(sect) = body.children.iter_mut().rev().find_map(|n| match n {
            Node::Element(e) if e.local == "sectPr" && e.ns.as_deref() == Some(ns::W) => Some(e),
            _ => None,
        }) {
            f(sect)?;
        }
    }
    Ok(())
}

pub(crate) fn body_mut(root: &mut Element) -> Option<&mut Element> {
    root.children.iter_mut().find_map(|n| match n {
        Node::Element(e) if e.local == "body" && e.ns.as_deref() == Some(ns::W) => Some(e),
        _ => None,
    })
}

fn in_paragraphs(
    parent: &mut Element,
    para_id: Option<&str>,
    f: &mut dyn FnMut(&mut Element) -> Result<(), String>,
) -> Result<(), String> {
    for child in &mut parent.children {
        let Node::Element(e) = child else { continue };
        if e.ns.as_deref() == Some(ns::W) && e.local == "p" {
            let named = para_id.is_none_or(|id| {
                e.attrs
                    .iter()
                    .any(|a| a.local == "paraId" && a.value.eq_ignore_ascii_case(id))
            });
            if named {
                if let Some(sect) = first_w_mut(e, "pPr").and_then(|p| first_w_mut(p, "sectPr")) {
                    f(sect)?;
                }
            }
        } else if matches!(e.local.as_str(), "sdt" | "sdtContent" | "customXml") {
            in_paragraphs(e, para_id, f)?;
        }
    }
    Ok(())
}

/// The child `local`, made in its schema place when the section has none.
pub(crate) fn child<'a>(sect: &'a mut Element, local: &str) -> &'a mut Element {
    if first_w_mut(sect, local).is_none() {
        let rank = |name: &str| ORDER.iter().position(|o| *o == name).unwrap_or(ORDER.len());
        let at = sect
            .children
            .iter()
            .position(|n| matches!(n, Node::Element(e) if rank(&e.local) > rank(local)))
            .unwrap_or(sect.children.len());
        sect.children.insert(at, Node::Element(make_w(local)));
    }
    // The element was there or has just been put there.
    #[allow(clippy::unwrap_used)]
    first_w_mut(sect, local).unwrap()
}

fn int(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(Value::as_i64)
}

fn attr_int(e: &Element, local: &str) -> Option<i64> {
    get_w(Some(e), local).and_then(|v| v.parse().ok())
}

fn change(sect: &mut Element, op: &Value) -> Result<(), String> {
    if let Some(size) = op.get("size") {
        let (Some(w), Some(h)) = (int(size, "w"), int(size, "h")) else {
            return Err("section size needs w and h".into());
        };
        let page = child(sect, "pgSz");
        let landscape = get_w(Some(page), "orient").as_deref() == Some("landscape");
        let (w, h) = if landscape { (h, w) } else { (w, h) };
        set_w_attr(page, "w", &w.to_string());
        set_w_attr(page, "h", &h.to_string());
        page.attrs.retain(|a| a.local != "code");
    }
    if let Some(orient) = op.get("orient").and_then(Value::as_str) {
        turn_page(sect, orient == "landscape");
    }
    if let Some(m) = op.get("margins") {
        let had = first_w(Some(sect), "pgMar").is_some();
        let margins = child(sect, "pgMar");
        for side in ["top", "right", "bottom", "left"] {
            if let Some(v) = int(m, side) {
                set_w_attr(margins, side, &v.to_string());
            }
        }
        if !had {
            for (name, v) in [("header", "720"), ("footer", "720"), ("gutter", "0")] {
                set_w_attr(margins, name, v);
            }
        }
    }
    for (key, side) in [("headerDistance", "header"), ("footerDistance", "footer")] {
        if let Some(twips) = int(op, key) {
            let had = first_w(Some(sect), "pgMar").is_some();
            let margins = child(sect, "pgMar");
            if !had {
                for (name, v) in [
                    ("top", "1440"),
                    ("right", "1440"),
                    ("bottom", "1440"),
                    ("left", "1440"),
                    ("header", "720"),
                    ("footer", "720"),
                    ("gutter", "0"),
                ] {
                    set_w_attr(margins, name, v);
                }
            }
            set_w_attr(margins, side, &twips.to_string());
        }
    }
    if let Some(on) = op.get("titlePage").and_then(Value::as_bool) {
        remove_w_children(sect, "titlePg");
        if on {
            child(sect, "titlePg");
        }
    }
    if let Some(b) = op.get("borders") {
        remove_w_children(sect, "pgBorders");
        if let Some(style) = b.get("style").and_then(Value::as_str) {
            let borders = child(sect, "pgBorders");
            set_w_attr(borders, "offsetFrom", "page");
            for side in ["top", "left", "bottom", "right"] {
                let mut line = make_w(side);
                set_w_attr(&mut line, "val", style);
                set_w_attr(&mut line, "sz", &int(b, "size").unwrap_or(4).to_string());
                set_w_attr(&mut line, "space", "24");
                let color = b.get("color").and_then(Value::as_str).unwrap_or("auto");
                set_w_attr(&mut line, "color", color);
                borders.children.push(Node::Element(line));
            }
        }
    }
    if let Some(c) = op.get("columns") {
        remove_w_children(sect, "cols");
        let cols = child(sect, "cols");
        let count = int(c, "count").unwrap_or(1).clamp(1, 45);
        if count > 1 {
            set_w_attr(cols, "num", &count.to_string());
        }
        set_w_attr(cols, "space", &int(c, "space").unwrap_or(720).to_string());
        if c.get("separator").and_then(Value::as_bool) == Some(true) {
            set_w_attr(cols, "sep", "1");
        }
        if let Some(widths) = c.get("widths").and_then(Value::as_array) {
            set_w_attr(cols, "equalWidth", "0");
            for w in widths {
                let mut col = make_w("col");
                let part = |i: usize| w.get(i).and_then(Value::as_i64);
                set_w_attr(&mut col, "w", &part(0).unwrap_or(0).to_string());
                if let Some(space) = part(1).filter(|s| *s > 0) {
                    set_w_attr(&mut col, "space", &space.to_string());
                }
                cols.children.push(Node::Element(col));
            }
        }
    }
    Ok(())
}

/// Turn the paper: width and height swap, and the margins turn with it as Word turns them (the top margin becomes the
/// left one when a portrait page is laid on its side).
fn turn_page(sect: &mut Element, landscape: bool) {
    let page = child(sect, "pgSz");
    let w = attr_int(page, "w").unwrap_or(12240);
    let h = attr_int(page, "h").unwrap_or(15840);
    let is_landscape = get_w(Some(page), "orient").as_deref() == Some("landscape") || w > h;
    if is_landscape == landscape {
        return;
    }
    set_w_attr(page, "w", &h.to_string());
    set_w_attr(page, "h", &w.to_string());
    page.attrs
        .retain(|a| a.local != "orient" && a.local != "code");
    if landscape {
        set_w_attr(page, "orient", "landscape");
    }
    if let Some(m) = first_w_mut(sect, "pgMar") {
        let side = |name: &str| attr_int(m, name).unwrap_or(1440);
        let (top, right, bottom, left) = (side("top"), side("right"), side("bottom"), side("left"));
        let turned = if landscape {
            [
                ("top", left),
                ("right", top),
                ("bottom", right),
                ("left", bottom),
            ]
        } else {
            [
                ("top", right),
                ("right", bottom),
                ("bottom", left),
                ("left", top),
            ]
        };
        for (name, v) in turned {
            set_w_attr(m, name, &v.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::edit::host::DocxHost;

    const NOTES: &[u8] = include_bytes!("../../../../../../demo/samples/notes.docx");

    fn saved_section(ops: Vec<serde_json::Value>) -> serde_json::Value {
        let mut host = DocxHost::open(NOTES).expect("open");
        host.package_ops = ops;
        assert!(host.is_dirty());
        let saved = crate::save_docx(&host, NOTES).expect("save");
        let again = DocxHost::open(&saved).expect("reopen");
        assert_eq!(again.blocks.len(), host.blocks.len());
        again.sections.expect("sections")[0].clone()
    }

    #[test]
    fn page_setup_ops_land_in_the_saved_section() {
        // Catches: margins, paper size, orientation or columns picked on the Layout tab missing from the saved file.
        let s = saved_section(vec![
            json!({"op":"section","at":null,"margins":{"top":720,"right":1080,"bottom":720,"left":1080}}),
            json!({"op":"section","at":null,"size":{"w":11906,"h":16838}}),
            json!({"op":"section","at":null,"columns":{"count":2,"space":720,"separator":true}}),
        ]);
        assert_eq!(s["marginTopTwips"], 720);
        assert_eq!(s["marginLeftTwips"], 1080);
        assert_eq!(
            (&s["pageWidthTwips"], &s["pageHeightTwips"]),
            (&json!(11906), &json!(16838))
        );
        assert_eq!(s["columns"]["count"], 2);
        assert_eq!(s["columns"]["separator"], true);
    }

    #[test]
    fn landscape_swaps_the_paper_and_back_restores_it() {
        // Catches: Orientation leaving w:orient or the margins turned after Landscape then Portrait.
        let plain = saved_section(vec![
            json!({"op":"section","at":null,"margins":{"top":100,"right":200,"bottom":300,"left":400}}),
        ]);
        let turned = |orients: &[&str]| {
            let mut ops = vec![
                json!({"op":"section","at":null,"margins":{"top":100,"right":200,"bottom":300,"left":400}}),
            ];
            ops.extend(
                orients
                    .iter()
                    .map(|o| json!({"op":"section","at":"*","orient":o})),
            );
            saved_section(ops)
        };
        let wide = turned(&["landscape"]);
        assert_eq!(wide["orientation"], "landscape");
        assert_eq!(wide["pageWidthTwips"], plain["pageHeightTwips"]);
        assert_eq!(wide["marginLeftTwips"], 300);
        assert_eq!(turned(&["landscape", "portrait"]), plain);
        assert_eq!(turned(&["portrait"]), plain);
    }
}
