// SPDX-License-Identifier: MIT
//! Insert > Shape gives a shape Office's own style: `p:style` references to the theme, text centred in the light colour.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::{save_pptx, Presentation};
use serde_json::json;

const DECK: &[u8] = include_bytes!("../../../../fixtures/generated/pptx/slides_10.pptx");

fn insert(ed: &mut PptxEditor, shape: &str) {
    ed.dispatch_command(
        "insert.shape",
        &json!({ "shapeType": shape, "x": 50, "y": 50, "width": 200, "height": 100, "id": "new" }),
    )
    .expect("insert");
}

/// The saved deck, and the `p:sp` of its slide 1's last shape.
fn saved(ed: &PptxEditor) -> (Vec<u8>, String) {
    let bytes = save_pptx(&ed.session.host, DECK).expect("save");
    let xml = Package::open(&bytes)
        .expect("package")
        .text("ppt/slides/slide1.xml")
        .expect("text")
        .expect("slide part")
        .to_owned();
    let sp = xml[xml.rfind("<p:sp>").expect("shape")..].to_owned();
    (bytes, sp)
}

#[test]
fn catches_new_shapes_with_a_fixed_blue_fill_and_black_text_in_the_corner() {
    // Catches: an inserted shape saved with a hard-coded #4472C4 fill, no outline and no `p:style`, so it ignores the
    // deck's theme and the text typed in it is black and top left instead of light and centred.
    let mut ed = PptxEditor::open(DECK).expect("open");
    insert(&mut ed, "rect");
    ed.dispatch_command(
        "setShapeText",
        &json!({ "slideIndex": 0, "elementId": "new", "text": "One\nTwo" }),
    )
    .expect("type");
    let (bytes, sp) = saved(&ed);
    for part in [
        r#"<a:lnRef idx="2"><a:schemeClr val="accent1"><a:shade val="15000"/></a:schemeClr></a:lnRef>"#,
        r#"<a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef>"#,
        r#"<a:effectRef idx="0"><a:schemeClr val="accent1"/></a:effectRef>"#,
        r#"<a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef>"#,
        r#"<a:bodyPr rtlCol="0" anchor="ctr"/>"#,
    ] {
        assert!(sp.contains(part), "{part} missing: {sp}");
    }
    assert!(
        !sp.contains("srgbClr") && !sp.contains("<a:solidFill"),
        "{sp}"
    );
    assert_eq!(sp.matches(r#"<a:pPr algn="ctr"/>"#).count(), 2, "{sp}");
    let order = ["<p:spPr", "<p:style", "<p:txBody"].map(|t| sp.find(t).expect(t));
    assert!(order.is_sorted(), "{sp}");
    // What the viewer paints: the theme's accent 1, an outline, and the light text colour.
    let mut pres = Presentation::open(&bytes).expect("reopen");
    let slide = pres.slide(0).expect("slide");
    let el = slide.own_elements().last().expect("shape");
    assert_eq!(el.fill_mode.as_deref(), Some("solid"));
    assert!(el.fill_color.is_some() && el.stroke_color.is_some());
    assert_eq!(el.text_color.as_deref(), Some("#FFFFFF"));
}

#[test]
fn catches_a_chosen_fill_or_alignment_lost_to_the_new_shape_style() {
    // Catches: the style winning over what the user picks next (a fill, No Fill, Align Left), the first of them written
    // as nothing because the shape already has a style.
    let mut ed = PptxEditor::open(DECK).expect("open");
    insert(&mut ed, "ellipse");
    ed.dispatch_command("home.shape-fill", &json!({ "color": "C00000" }))
        .expect("fill");
    ed.dispatch_command(
        "setShapeText",
        &json!({ "slideIndex": 0, "elementId": "new", "text": "One" }),
    )
    .expect("type");
    ed.dispatch_command("home.align-left", &json!({}))
        .expect("left");
    let (_, sp) = saved(&ed);
    assert!(sp.contains(r#"<a:srgbClr val="C00000"/>"#), "{sp}");
    assert!(sp.contains(r#"<a:pPr algn="l"/>"#), "{sp}");
    ed.dispatch_command("home.shape-fill", &json!({ "none": true }))
        .expect("no fill");
    let (_, sp) = saved(&ed);
    assert!(sp.contains("<a:noFill/>"), "{sp}");
}

#[test]
fn catches_text_boxes_and_lines_taking_the_shape_style() {
    // Catches: a text box filled with accent 1 (or its text turned light, so invisible), or a line given a second style.
    let mut ed = PptxEditor::open(DECK).expect("open");
    ed.dispatch_command("insert.text-box", &json!({ "text": "Box" }))
        .expect("text box");
    assert!(!saved(&ed).1.contains("<p:style"));
    insert(&mut ed, "line");
    assert!(!saved(&ed).1.contains("<p:style"));
}
