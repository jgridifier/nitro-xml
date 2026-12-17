// SPDX-License-Identifier: MIT
//! Insert > Icons and SVG pictures (#1434): an SVG is saved as PowerPoint saves one, the `.svg` part named by
//! `asvg:svgBlip` beside a PNG copy on the blip (or SVG-only when no copy was given), so it draws on reopen.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::edit::picture::{encode_base64, INSERTED_PNG};
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

const PLAIN: &[u8] = include_bytes!("../../../../demo/samples/deck.pptx");
const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 20h16M4 4v16" stroke="#000" fill="none"/></svg>"##;

fn run(ed: &mut PptxEditor, id: &str, args: Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id} {args}: {e}"));
}

fn text(bytes: &[u8], part: &str) -> Option<String> {
    let mut pkg = Package::open(bytes).expect("package");
    pkg.text(part).expect("read").map(str::to_owned)
}

fn rel_target<'a>(rels: &'a str, id: &str) -> &'a str {
    let at = rels
        .find(&format!("Id=\"{id}\""))
        .unwrap_or_else(|| panic!("{id} in {rels}"));
    let tail = &rels[at..];
    let t = tail.find("Target=\"").unwrap() + 8;
    &tail[t..t + tail[t..].find('"').unwrap()]
}

fn attr_after<'a>(xml: &'a str, marker: &str, attr: &str) -> Option<&'a str> {
    let at = xml.find(marker)?;
    let tail = &xml[at..];
    let a = tail.find(&format!("{attr}=\""))? + attr.len() + 2;
    Some(&tail[a..a + tail[a..].find('"')?])
}

#[test]
fn catches_icon_saved_without_svg_blip_or_png_copy() {
    // Catches: an inserted SVG saved without its `.svg` part, without the svgBlip extension PowerPoint reads, with the
    // PNG copy missing from the blip, with no svg content type, at the wrong size, or gone after reopen.
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    let before = ed.session.host.slides[0].elements.len();
    run(
        &mut ed,
        "insert.picture",
        json!({"data": encode_base64(ICON.as_bytes()), "fallback": encode_base64(INSERTED_PNG), "width": 96}),
    );
    let el = ed.session.host.slides[0].elements.last().unwrap();
    assert_eq!((el.width.round(), el.height.round()), (96.0, 96.0));
    let saved = ed.save().expect("save");
    let slide = text(&saved, "ppt/slides/slide1.xml").unwrap();
    let rels = text(&saved, "ppt/slides/_rels/slide1.xml.rels").unwrap();
    assert!(
        slide.contains("{96DAC541-7B7A-43D3-8B79-37D633B846F1}"),
        "{slide}"
    );
    let png_rel = attr_after(&slide, "<a:blip ", "r:embed").expect("png on blip");
    let svg_rel = attr_after(&slide, "svgBlip", "r:embed").expect("svg rel");
    assert!(rel_target(&rels, png_rel).ends_with(".png"));
    let svg_target = rel_target(&rels, svg_rel);
    assert!(svg_target.ends_with(".svg"), "{svg_target}");
    let svg_part = format!("ppt/{}", svg_target.trim_start_matches("../"));
    assert_eq!(text(&saved, &svg_part).as_deref(), Some(ICON));
    let ct = text(&saved, "[Content_Types].xml").unwrap();
    assert!(
        ct.contains("Extension=\"svg\" ContentType=\"image/svg+xml\""),
        "{ct}"
    );
    let reopened = PptxEditor::open(&saved).expect("reopen");
    assert_eq!(reopened.session.host.slides[0].elements.len(), before + 1);
}

#[test]
fn catches_svg_only_picture_left_without_an_image() {
    // Catches: an SVG inserted with no PNG copy saved with an empty `r:embed` (PowerPoint repairs the file) or with
    // no image at all, and an SVG with no size not placed at PowerPoint's one-inch default.
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    let svg =
        r#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg"><circle r="4"/></svg>"#;
    run(
        &mut ed,
        "insert.picture",
        json!({"data": encode_base64(svg.as_bytes())}),
    );
    let el = ed.session.host.slides[0].elements.last().unwrap();
    assert_eq!((el.width, el.height), (96.0, 96.0));
    let saved = ed.save().expect("save");
    let slide = text(&saved, "ppt/slides/slide1.xml").unwrap();
    assert!(!slide.contains("r:embed=\"\""), "{slide}");
    let svg_rel = attr_after(&slide, "svgBlip", "r:embed").expect("svg rel");
    let rels = text(&saved, "ppt/slides/_rels/slide1.xml.rels").unwrap();
    assert!(rel_target(&rels, svg_rel).ends_with(".svg"));
    // A picture with an SVG on it reads back as a picture.
    let reopened = PptxEditor::open(&saved).expect("reopen");
    let last = reopened.session.host.slides[0].elements.last().unwrap();
    assert_eq!(last.type_, "picture");
    // Not an SVG, not a picture: refused, nothing added.
    let n = ed.session.host.slides[0].elements.len();
    assert!(ed
        .dispatch_command(
            "insert.picture",
            &json!({"data": encode_base64(b"<html></html>")})
        )
        .is_err());
    assert_eq!(ed.session.host.slides[0].elements.len(), n);
}
