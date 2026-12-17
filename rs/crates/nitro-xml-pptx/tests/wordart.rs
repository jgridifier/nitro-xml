// SPDX-License-Identifier: MIT
//! Insert > WordArt and Shape Format > WordArt Styles (#1434): text fill, Text Outline and Text Effects > Shadow on every
//! run of the selected shapes' text, each one undo step.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::Presentation;
use serde_json::{json, Value};

const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id} {args}: {e}"));
}

fn slide1(ed: &mut PptxEditor) -> String {
    let saved = ed.save().expect("save");
    Package::open(&saved)
        .expect("package")
        .text("ppt/slides/slide1.xml")
        .unwrap()
        .unwrap()
        .to_owned()
}

/// The last `p:sp` of the slide: the shape the test inserted.
fn last_shape(xml: &str) -> &str {
    let at = xml.rfind("<p:sp>").expect("a shape");
    &xml[at..at + xml[at..].find("</p:sp>").unwrap()]
}

#[test]
fn catches_wordart_without_its_outline_shadow_or_fill_or_in_several_undo_steps() {
    // Catches: Insert > WordArt adding a plain text box (no text fill, outline or shadow on the run), the outline or
    // shadow written out of a:rPr's schema order (a:ln first, a:effectLst after the fill), the paragraph end missing them
    // (text typed later would be plain), the viewer not painting the outline and shadow, or the insert taking more
    // than one undo step.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let before = slide1(&mut ed);
    run(
        &mut ed,
        "insert.wordart",
        json!({ "style": "white-outline-accent2-shadow" }),
    );
    let xml = slide1(&mut ed);
    let sp = last_shape(&xml);
    assert!(sp.contains(">Your text here</a:t>"), "{sp}");
    let rpr = &sp[sp.find("<a:rPr").unwrap()..sp.find("</a:rPr>").unwrap()];
    assert!(rpr.contains(r#"sz="5400""#), "{rpr}");
    let ln = rpr
        .find(r#"<a:ln w="12700"><a:solidFill><a:schemeClr val="accent2"/></a:solidFill></a:ln>"#);
    let fill = rpr.find(r#"<a:solidFill><a:schemeClr val="bg1"/></a:solidFill>"#);
    let fx = rpr.find("<a:effectLst><a:outerShdw");
    assert!(
        matches!((ln, fill, fx), (Some(a), Some(b), Some(c)) if a < b && b < c),
        "a:ln, the fill, then a:effectLst: {rpr}"
    );
    if let Some(at) = sp.find("<a:endParaRPr") {
        assert!(
            sp[at..].contains("<a:outerShdw"),
            "the paragraph end carries the style too: {sp}"
        );
    }
    let saved = ed.save().expect("save");
    let mut pres = Presentation::open(&saved).expect("reopen");
    let slide = pres.slide(0).expect("slide");
    let el = slide.elements.last().expect("painted");
    assert!(el.text_stroke_width_px.is_some(), "outline painted");
    assert!(el.text_shadow.is_some(), "shadow painted");
    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    assert_eq!(slide1(&mut ed), before, "one undo removes it");
}

#[test]
fn catches_wordart_styles_outline_and_shadow_not_reaching_the_selected_text() {
    // Catches: WordArt Styles, Text Outline or Text Effects > Shadow on a selected text box not written to its runs,
    // No Outline / No Shadow leaving the old ones, a style taking several undo steps, or unknown values taken.
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(
        &mut ed,
        "insert.text-box",
        json!({ "text": "Quarterly results" }),
    );
    run(
        &mut ed,
        "format.wordart-style",
        json!({ "value": "accent1-shadow" }),
    );
    let xml = slide1(&mut ed);
    let sp = last_shape(&xml);
    assert!(sp.contains(r#"<a:schemeClr val="accent1"/>"#), "{sp}");
    assert!(sp.contains("<a:outerShdw"), "{sp}");
    assert!(sp.contains("<a:ln><a:noFill/></a:ln>"), "{sp}");
    run(
        &mut ed,
        "format.text-outline",
        json!({ "color": "C00000", "weight": 1.5 }),
    );
    run(&mut ed, "format.text-shadow", json!({ "value": "none" }));
    let xml = slide1(&mut ed);
    let sp = last_shape(&xml);
    assert!(
        sp.contains(
            r#"<a:ln w="19050"><a:solidFill><a:srgbClr val="C00000"/></a:solidFill></a:ln>"#
        ),
        "{sp}"
    );
    assert!(!sp.contains("outerShdw"), "{sp}");
    assert!(sp.contains("<a:effectLst/>"), "{sp}");
    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    let sp_xml = slide1(&mut ed);
    let sp = last_shape(&sp_xml);
    assert!(
        sp.contains("<a:ln><a:noFill/></a:ln>") && sp.contains("<a:outerShdw"),
        "{sp}"
    );
    // Text Outline > Weight alone outlines in text colour 1 where there is no outline, and keeps a colour that is there.
    run(&mut ed, "format.text-outline", json!({ "weight": 3 }));
    let xml = slide1(&mut ed);
    assert!(
        last_shape(&xml).contains(
            r#"<a:ln w="38100"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill></a:ln>"#
        ),
        "{xml}"
    );
    run(&mut ed, "format.text-outline", json!({ "color": "C00000" }));
    run(&mut ed, "format.text-outline", json!({ "weight": 0.5 }));
    let xml = slide1(&mut ed);
    assert!(
        last_shape(&xml).contains(
            r#"<a:ln w="6350"><a:solidFill><a:srgbClr val="C00000"/></a:solidFill></a:ln>"#
        ),
        "{xml}"
    );
    for (id, args) in [
        ("format.wordart-style", json!({ "value": "rainbow" })),
        ("format.text-shadow", json!({ "value": "sideways" })),
        ("insert.wordart", json!({ "style": "rainbow" })),
    ] {
        assert!(ed.dispatch_command(id, &args).is_err(), "{id} {args}");
    }
}
