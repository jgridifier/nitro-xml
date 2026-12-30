// SPDX-License-Identifier: MIT
//! The Design tab's changes to the package:
//! - `{"op":"theme","colors":{"name","colors":{slot:RRGGBB}},"fonts":{"name","major","minor"}}`: the theme's colour scheme, its
//!   Latin fonts, or both.
//! - `{"op":"watermark","text","color","diagonal":bool,"faint":bool}`: the words behind the text of every page; no text takes them away.
//! - `{"op":"pageColor","color":RRGGBB|""}`.

use serde_json::Value;

use nitro_xml_opc::xml::{ns, parse_xml_str, Attr, Element, Node};

use super::super::element::{make_w, set_w_attr};
use super::super::picture::el;
use super::header_footer::shown_headers;
use super::package::{PackageEdit, DOCUMENT};

const REL_THEME: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme";
const REL_SETTINGS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings";
/// What Word names its watermarks, and how it (and the reader) knows one.
const WATERMARK: &str = "PowerPlusWaterMarkObject";

fn child<'a>(e: &'a mut Element, local: &str) -> Option<&'a mut Element> {
    e.children.iter_mut().find_map(|n| match n {
        Node::Element(c) if c.local == local => Some(c),
        _ => None,
    })
}

fn set_attr(e: &mut Element, local: &str, value: &str) {
    match e.attrs.iter_mut().find(|a| a.local == local) {
        Some(a) => a.value = value.to_owned(),
        None => e.attrs.push(Attr {
            ns: None,
            local: local.to_owned(),
            value: value.to_owned(),
        }),
    }
}

pub(super) fn theme(package: &mut PackageEdit<'_>, op: &Value) -> Result<(), String> {
    let part = package
        .related_part(DOCUMENT, REL_THEME)?
        .ok_or("the document has no theme")?;
    let root = package
        .part(&part)?
        .ok_or_else(|| format!("{part} missing"))?;
    let elements = child(root, "themeElements").ok_or("the theme has no elements")?;
    if let (Some(set), Some(scheme)) = (op.get("colors"), child(elements, "clrScheme")) {
        if let Some(name) = set.get("name").and_then(Value::as_str) {
            set_attr(scheme, "name", name);
        }
        for (slot, hex) in set
            .get("colors")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            let (Some(slot), Some(hex)) = (child(scheme, slot), hex.as_str()) else {
                continue;
            };
            let mut color = el(ns::A, "srgbClr");
            set_attr(&mut color, "val", hex);
            slot.children = vec![Node::Element(color)];
        }
    }
    if let (Some(set), Some(scheme)) = (op.get("fonts"), child(elements, "fontScheme")) {
        if let Some(name) = set.get("name").and_then(Value::as_str) {
            set_attr(scheme, "name", name);
        }
        for (key, local) in [("major", "majorFont"), ("minor", "minorFont")] {
            let latin = child(scheme, local).and_then(|f| child(f, "latin"));
            if let (Some(latin), Some(face)) = (latin, set.get(key).and_then(Value::as_str)) {
                set_attr(latin, "typeface", face);
                latin.attrs.retain(|a| a.local != "panose");
            }
        }
    }
    Ok(())
}

fn holds_watermark(e: &Element) -> bool {
    e.attrs
        .iter()
        .any(|a| a.local == "id" && a.value.starts_with(WATERMARK))
        || e.children
            .iter()
            .any(|n| matches!(n, Node::Element(c) if holds_watermark(c)))
}

/// Take the runs that hold a watermark away, and a paragraph that holds nothing else.
fn remove_watermarks(e: &mut Element) {
    e.children.retain_mut(|n| {
        let Node::Element(c) = n else { return true };
        if !holds_watermark(c) {
            return true;
        }
        if c.local == "r" {
            return false;
        }
        remove_watermarks(c);
        // The paragraph Word or this put in for the watermark alone.
        !(matches!(c.local.as_str(), "p" | "sdtContent" | "sdt")
            && !c.children.iter().any(
                |n| matches!(n, Node::Element(k) if !matches!(k.local.as_str(), "pPr" | "sdtPr")),
            ))
    });
}

pub(super) fn watermark(package: &mut PackageEdit<'_>, op: &Value) -> Result<(), String> {
    let get = |key: &str| op.get(key).and_then(Value::as_str).unwrap_or("");
    let text = get("text").trim();
    for (i, part) in shown_headers(package, !text.is_empty())?.iter().enumerate() {
        let root = package
            .part(part)?
            .ok_or_else(|| format!("{part} missing"))?;
        remove_watermarks(root);
        if !root.children.iter().any(|n| matches!(n, Node::Element(_))) {
            root.children.push(Node::Element(make_w("p")));
        }
        if text.is_empty() {
            continue;
        }
        let diagonal = op.get("diagonal").and_then(Value::as_bool) != Some(false);
        let faint = op.get("faint").and_then(Value::as_bool) != Some(false);
        let run = watermark_run(text, get("color"), diagonal, faint, i)?;
        // In the first paragraph, as Word puts it: a line of its own would push the text down.
        match child(root, "p") {
            Some(p) => {
                let at = usize::from(
                    matches!(p.children.first(), Some(Node::Element(e)) if e.local == "pPr"),
                );
                p.children.insert(at, Node::Element(run));
            }
            None => {
                let mut p = make_w("p");
                p.children.push(Node::Element(run));
                root.children.insert(0, Node::Element(p));
            }
        }
    }
    Ok(())
}

fn watermark_run(
    text: &str,
    color: &str,
    diagonal: bool,
    faint: bool,
    n: usize,
) -> Result<Element, String> {
    let escape = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('"', "&quot;")
    };
    // As wide as the text column of a letter page, each letter about as wide as 0.6 of its height.
    let letters = text.chars().count().max(1) as f64;
    let width = if diagonal { 494.9 } else { 468.0 };
    let height = (width / (letters * 0.6)).clamp(24.0, 198.0);
    let width = width.min(height * letters * 0.75);
    let turn = if diagonal { "rotation:315;" } else { "" };
    let color = if color.is_empty() { "silver" } else { color };
    let opacity = if faint { ".5" } else { "1" };
    let xml = format!(
        r##"<w:r xmlns:w="{}" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:w10="urn:schemas-microsoft-com:office:word"><w:rPr><w:noProof/></w:rPr><w:pict><v:shapetype id="_x0000_t136" coordsize="21600,21600" o:spt="136" adj="10800" path="m@7,l@8,m@5,21600l@6,21600e"><v:formulas><v:f eqn="sum #0 0 10800"/><v:f eqn="prod #0 2 1"/><v:f eqn="sum 21600 0 @1"/><v:f eqn="sum 0 0 @2"/><v:f eqn="sum 21600 0 @3"/><v:f eqn="if @0 @3 0"/><v:f eqn="if @0 21600 @1"/><v:f eqn="if @0 0 @2"/><v:f eqn="if @0 @4 21600"/><v:f eqn="mid @5 @6"/><v:f eqn="mid @8 @5"/><v:f eqn="mid @7 @8"/><v:f eqn="mid @6 @7"/><v:f eqn="sum @6 0 @5"/></v:formulas><v:path textpathok="t" o:connecttype="custom" o:connectlocs="@9,0;@10,10800;@11,21600;@12,10800" o:connectangles="270,180,90,0"/><v:textpath on="t" fitshape="t"/><v:handles><v:h position="#0,bottomRight" xrange="6629,14971"/></v:handles><o:lock v:ext="edit" text="t" shapetype="t"/></v:shapetype><v:shape id="{WATERMARK}{}" o:spid="_x0000_s{}" type="#_x0000_t136" style="position:absolute;margin-left:0;margin-top:0;width:{width:.1}pt;height:{height:.1}pt;{turn}z-index:-251658752;mso-position-horizontal:center;mso-position-horizontal-relative:margin;mso-position-vertical:center;mso-position-vertical-relative:margin" o:allowincell="f" fillcolor="{}" stroked="f"><v:fill opacity="{opacity}"/><v:textpath style="font-family:&quot;Calibri&quot;;font-size:1pt" string="{}"/><w10:wrap anchorx="margin" anchory="margin"/></v:shape></w:pict></w:r>"##,
        ns::W,
        357_476_642 + n,
        2049 + n,
        escape(color),
        escape(text)
    );
    Ok(parse_xml_str(&xml).map_err(|e| e.to_string())?.root)
}

pub(super) fn page_color(package: &mut PackageEdit<'_>, op: &Value) -> Result<(), String> {
    let color = op.get("color").and_then(Value::as_str).unwrap_or("");
    let root = package.document()?;
    root.children
        .retain(|n| !matches!(n, Node::Element(e) if e.local == "background"));
    if !color.is_empty() {
        let mut background = make_w("background");
        set_w_attr(&mut background, "color", color);
        root.children.insert(0, Node::Element(background));
    }
    // Word shows the colour only with this setting on.
    let part = match package.related_part(DOCUMENT, REL_SETTINGS)? {
        Some(part) => part,
        None if color.is_empty() => return Ok(()),
        None => {
            package.put_part(
                "word/settings.xml",
                &format!(r#"<w:settings xmlns:w="{}"/>"#, ns::W),
                "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml",
            )?;
            package.relate(DOCUMENT, REL_SETTINGS, "settings.xml", false)?;
            "word/settings.xml".to_owned()
        }
    };
    if let Some(settings) = package.part(&part)? {
        settings
            .children
            .retain(|n| !matches!(n, Node::Element(e) if e.local == "displayBackgroundShape"));
        if !color.is_empty() {
            let before = [
                "writeProtection",
                "view",
                "zoom",
                "removePersonalInformation",
                "removeDateAndTime",
                "doNotDisplayPageBoundaries",
            ];
            let at = settings
                .children
                .iter()
                .rposition(|n| matches!(n, Node::Element(e) if before.contains(&e.local.as_str())))
                .map_or(0, |i| i + 1);
            settings
                .children
                .insert(at, Node::Element(make_w("displayBackgroundShape")));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use crate::edit::DocxHost;
    use crate::write::save_docx;

    const NOTES: &[u8] = include_bytes!("../../../../../../demo/samples/notes.docx");

    fn after(ops: Vec<Value>) -> crate::body::DocumentModel {
        let mut host = DocxHost::open(NOTES).expect("open");
        host.package_ops = ops;
        let saved = save_docx(&host, NOTES).expect("save");
        crate::body::read_package(&saved).expect("reopen").model
    }

    #[test]
    fn catches_design_changes_the_saved_file_does_not_show() {
        // Catches: a theme, page colour, page border or watermark that is gone (or doubled) when the file is opened again.
        let m = after(vec![
            json!({"op":"theme","colors":{"name":"Mine","colors":{"accent1":"AA0011"}},"fonts":{"name":"Mine","major":"Georgia","minor":"Verdana"}}),
            json!({"op":"watermark","text":"DRAFT","color":"red"}),
            json!({"op":"watermark","text":"CONFIDENTIAL","color":"","diagonal":false}),
            json!({"op":"pageColor","color":"FFF2CC"}),
            json!({"op":"section","at":"*","borders":{"style":"double","size":6,"color":"auto"}}),
        ]);
        let theme = m.theme.as_ref().expect("theme");
        assert_eq!(theme["colors"]["accent1"], "AA0011");
        assert_eq!(theme["fonts"]["minor"]["latin"], "Verdana");
        assert_eq!(m.page_background.as_deref(), Some("#FFF2CC"));
        let sections = m.sections.as_ref().expect("sections");
        assert_eq!(sections[0]["pageBorders"]["top"]["style"], "double");
        let header = sections[0]["headers"]["default"].to_string();
        assert!(
            header.contains(r#""text":"CONFIDENTIAL""#) && !header.contains("DRAFT"),
            "{header}"
        );
        assert!(header.contains(r#""layout":"horizontal""#));

        let gone = after(vec![
            json!({"op":"watermark","text":"DRAFT","color":""}),
            json!({"op":"watermark","text":""}),
            json!({"op":"pageColor","color":"FFF2CC"}),
            json!({"op":"pageColor","color":""}),
            json!({"op":"section","at":"*","borders":{"style":"single","size":4,"color":"auto"}}),
            json!({"op":"section","at":"*","borders":{}}),
        ]);
        assert_eq!(gone.page_background, None);
        let sections = json!(gone.sections);
        assert!(
            !sections.to_string().contains("DRAFT")
                && !sections.to_string().contains("pageBorders")
        );
    }

    #[test]
    fn catches_a_footnote_without_its_text_or_with_the_old_one() {
        // Catches: a reference whose note is missing from the file (Word calls that file damaged), and an edited note kept twice.
        let mut host = DocxHost::open(NOTES).expect("open");
        host.ensure_base_blocks();
        let id =
            crate::edit::references::insert_note(&mut host, 1, 3, "footnote", 0).expect("note");
        host.package_ops = vec![
            json!({"op":"note","kind":"footnote","id":id,"text":"first"}),
            json!({"op":"note","kind":"footnote","id":id,"text":"R&D <2>\nmore"}),
        ];
        let saved = save_docx(&host, NOTES).expect("save");
        let model = crate::body::read_package(&saved).expect("reopen").model;
        let notes = model.footnotes.as_ref().expect("footnotes");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["blocks"].as_array().map(Vec::len), Some(2));
        assert!(notes[0].to_string().contains("R&D <2>"));
        let runs = model.blocks[1]["runs"].to_string();
        assert!(
            runs.contains("noteReference") && runs.contains("superscript"),
            "{runs}"
        );
    }
}
