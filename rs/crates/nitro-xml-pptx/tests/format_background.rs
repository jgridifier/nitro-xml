// SPDX-License-Identifier: MIT
//! Design > Format Background (#1429): a slide's own solid background, Reset Background, Hide background graphics,
//! and Apply to All, each one undo step.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::Presentation;
use serde_json::{json, Value};

/// Two slides with no background of their own.
const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) -> Result<(), String> {
    ed.dispatch_command(id, &args).map_err(|e| e.to_string())
}

fn slide_xml(bytes: &[u8], n: usize) -> String {
    let mut pkg = Package::open(bytes).expect("package");
    pkg.text(&format!("ppt/slides/slide{n}.xml"))
        .expect("read")
        .expect("slide part")
        .to_owned()
}

#[test]
fn catches_format_background_not_saved_or_not_one_undo_step() {
    // Catches: the colour not written as the slide's p:bg (or written after p:spTree, which PowerPoint rejects), the
    // other slide changed by "this slide", Hide background graphics not written, or the change taking more than one
    // undo step.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let before = ed.save().expect("save");
    assert!(!slide_xml(&before, 1).contains("<p:bg>"));
    run(
        &mut ed,
        "design.background",
        json!({ "color": "1F4E79", "hideGraphics": true }),
    )
    .expect("background");
    let saved = ed.save().expect("save");
    let xml = slide_xml(&saved, 1);
    let bg = xml.find("<p:bg>").expect("slide 1 has its own background");
    assert!(
        bg < xml.find("<p:spTree>").expect("spTree"),
        "p:bg comes first in p:cSld"
    );
    assert!(xml.contains(r#"<a:srgbClr val="1F4E79"/>"#), "{xml}");
    assert!(xml.contains(r#"showMasterSp="0""#));
    assert_eq!(
        slide_xml(&saved, 2),
        slide_xml(&before, 2),
        "slide 2 is untouched"
    );
    let mut pres = Presentation::open(&saved).expect("reopen");
    let slide = pres.slide(0).expect("slide 1");
    assert_eq!(slide.show_master_shapes, Some(false));
    assert!(
        slide
            .background_color
            .as_deref()
            .is_some_and(|c| c.to_ascii_uppercase().contains("1F4E79")),
        "the viewer paints the new colour: {:?}",
        slide.background_color
    );

    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    let undone = ed.save().expect("save");
    assert!(!slide_xml(&undone, 1).contains("<p:bg>"));
    assert!(!slide_xml(&undone, 1).contains("showMasterSp"));
}

#[test]
fn catches_apply_to_all_and_reset_background() {
    // Catches: Apply to All missing a slide, Reset Background leaving the slide's own fill, a theme colour flattened
    // to RGB, or bad arguments changing anything.
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(
        &mut ed,
        "design.background",
        json!({ "scheme": "accent1", "lumMod": 20000, "lumOff": 80000, "applyTo": "all" }),
    )
    .expect("apply to all");
    let saved = ed.save().expect("save");
    for n in [1, 2] {
        let xml = slide_xml(&saved, n);
        assert!(
            xml.contains(r#"<a:schemeClr val="accent1"><a:lumMod val="20000"/><a:lumOff val="80000"/></a:schemeClr>"#),
            "slide {n}: {xml}"
        );
    }
    run(&mut ed, "design.background", json!({ "reset": true })).expect("reset");
    let reset = ed.save().expect("save");
    assert!(
        !slide_xml(&reset, 1).contains("<p:bg>"),
        "slide 1 follows its layout again"
    );
    assert!(
        slide_xml(&reset, 2).contains("<p:bg>"),
        "reset is for this slide only"
    );

    for bad in [
        json!({}),
        json!({ "color": "zz" }),
        json!({ "color": "FFFFFF", "reset": true }),
        json!({ "color": "FFFFFF", "applyTo": "section" }),
        json!({ "fill": "red" }),
    ] {
        assert!(
            run(&mut ed, "design.background", bad.clone()).is_err(),
            "{bad}"
        );
    }
    assert_eq!(
        ed.save().expect("save"),
        reset,
        "refused arguments change nothing"
    );
}

#[test]
fn catches_gradient_or_picture_background_not_saved_or_not_painted() {
    // Catches: Format Background's Gradient fill not written as the slide's p:bg/p:bgPr/a:gradFill (or as a gradient of
    // a colour other than the one picked), the Picture fill's blip naming no image relationship or its bytes not
    // written (PowerPoint repairs the file), the viewer not painting either, Apply to All giving slide 2 no picture,
    // or two fills at once taken instead of refused.
    use nitro_xml_pptx::edit::picture::{encode_base64, INSERTED_PNG};
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(
        &mut ed,
        "design.background",
        json!({ "color": "1F4E79", "gradient": "light-down" }),
    )
    .expect("gradient");
    let saved = ed.save().expect("save");
    let xml = slide_xml(&saved, 1);
    let bg = &xml[xml.find("<p:bg>").expect("p:bg")..xml.find("</p:bg>").unwrap()];
    assert!(bg.contains("<a:gradFill"), "{bg}");
    assert!(bg.contains(r#"<a:lin ang="5400000" scaled="1"/>"#), "{bg}");
    assert_eq!(bg.matches(r#"<a:srgbClr val="1F4E79">"#).count(), 3, "{bg}");
    let mut pres = Presentation::open(&saved).expect("reopen");
    let slide = pres.slide(0).expect("slide 1");
    assert!(
        slide
            .background_gradient
            .as_deref()
            .is_some_and(|g| g.contains("gradient")),
        "the viewer paints the gradient: {:?}",
        slide.background_gradient
    );

    run(
        &mut ed,
        "design.background",
        json!({ "data": encode_base64(INSERTED_PNG), "applyTo": "all" }),
    )
    .expect("picture");
    let saved = ed.save().expect("save");
    let mut pkg = Package::open(&saved).expect("package");
    for n in 1..=2 {
        let xml = slide_xml(&saved, n);
        let bg = &xml[xml
            .find("<p:bg>")
            .unwrap_or_else(|| panic!("slide {n}: {xml}"))
            ..xml.find("</p:bg>").unwrap()];
        assert!(!bg.contains("gradFill"), "{bg}");
        let a = bg.find("r:embed=\"").unwrap_or_else(|| panic!("{bg}")) + 9;
        let rid = &bg[a..a + bg[a..].find('"').unwrap()];
        let rels = pkg
            .text(&format!("ppt/slides/_rels/slide{n}.xml.rels"))
            .unwrap()
            .unwrap()
            .to_owned();
        let at = rels
            .find(&format!("Id=\"{rid}\""))
            .unwrap_or_else(|| panic!("{rid} in {rels}"));
        let rel = &rels[rels[..at].rfind('<').unwrap()..];
        let rel = &rel[..rel.find("/>").unwrap()];
        assert!(rel.contains("/image\""), "{rel}");
        let t = rel.find("Target=\"").unwrap() + 8;
        let part = format!("ppt/slides/{}", &rel[t..t + rel[t..].find('"').unwrap()])
            .replace("ppt/slides/../", "ppt/");
        assert_eq!(
            pkg.read(&part).unwrap().map(|b| b.to_vec()).as_deref(),
            Some(INSERTED_PNG),
            "{part}"
        );
    }
    let mut pres = Presentation::open(&saved).expect("reopen");
    let slide = pres.slide(1).expect("slide 2");
    assert!(
        slide.background_image.is_some(),
        "the viewer paints the picture"
    );
    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    assert!(slide_xml(&ed.save().expect("save"), 1).contains("<a:gradFill"));

    for bad in [
        json!({ "gradient": "sideways" }),
        json!({ "gradient": "light-down", "reset": true }),
        json!({ "data": encode_base64(INSERTED_PNG), "color": "FF0000" }),
        json!({ "data": "bm90IGFuIGltYWdl" }),
    ] {
        assert!(
            run(&mut ed, "design.background", bad.clone()).is_err(),
            "{bad} refused"
        );
    }
}
