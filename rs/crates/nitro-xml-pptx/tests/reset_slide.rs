// SPDX-License-Identifier: MIT
//! Home > Slides > Reset: the slide's placeholders go back to the layout's position, size and character format, a
//! deleted placeholder comes back empty, and the text, its links and the other shapes stay, in one undo step.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

/// Slide 1 is "Title and Content": a title, a body with text (one run links), a picture and a table.
const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn slide1(ed: &mut PptxEditor) -> String {
    let saved = ed.save().expect("save");
    Package::open(&saved)
        .expect("package")
        .text("ppt/slides/slide1.xml")
        .unwrap()
        .unwrap()
        .to_owned()
}

/// The `p:sp` holding `text`.
fn sp_with(xml: &str, text: &str) -> String {
    let at = xml
        .find(text)
        .unwrap_or_else(|| panic!("no {text} in {xml}"));
    let start = xml[..at].rfind("<p:sp>").expect("sp start");
    xml[start..at + xml[at..].find("</p:sp>").unwrap()].to_owned()
}

fn id_of(ed: &PptxEditor, name: &str) -> String {
    ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no {name}"))
        .id
        .clone()
}

#[test]
fn catches_reset_leaving_moved_or_formatted_placeholders_or_dropping_content() {
    // Catches: Reset leaving a resized title where it was, keeping its bold and red, not bringing back a deleted
    // content placeholder, or losing the title's text, the body's link, the picture's place, or taking more than one
    // undo step to put it all back.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let original = slide1(&mut ed);
    let title = id_of(&ed, "Title 1");
    ed.select_elements([title.clone()]);
    for (id, args) in [
        ("format.width", json!({ "value": "3 in" })),
        ("home.bold", Value::Null),
        ("home.font-color", json!({ "color": "FF0000" })),
    ] {
        ed.dispatch_command(id, &args)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let edited = slide1(&mut ed);
    let t = sp_with(&edited, "Agent fixture");
    assert!(
        t.contains("<a:xfrm") && t.contains(r#"b="1""#) && t.contains("FF0000"),
        "{t}"
    );

    run_reset(&mut ed);
    let reset = slide1(&mut ed);
    let t = sp_with(&reset, "Agent fixture");
    assert!(
        !t.contains("<a:xfrm"),
        "the title inherits the layout's box again: {t}"
    );
    assert!(
        !t.contains(r#"b="1""#) && !t.contains("FF0000"),
        "the title's format is cleared: {t}"
    );
    let body = sp_with(&reset, "Host link");
    assert!(body.contains("<a:hlinkClick"), "the link stays: {body}");
    assert!(
        reset.contains(r#"<a:off x="6400800" y="914400"/>"#),
        "the picture is not a placeholder"
    );

    // A deleted content placeholder comes back, empty.
    let mut ed = PptxEditor::open(DECK).expect("open");
    ed.select_elements([id_of(&ed, "Content Placeholder 2")]);
    ed.dispatch_command("home.delete", &Value::Null)
        .expect("delete");
    assert_eq!(slide1(&mut ed).matches("<p:ph").count(), 1);
    run_reset(&mut ed);
    let back = slide1(&mut ed);
    assert_eq!(
        back.matches("<p:ph").count(),
        original.matches("<p:ph").count(),
        "{back}"
    );
    assert!(back.contains(r#"idx="1""#), "{back}");
    assert!(
        !back.contains("First bullet"),
        "the deleted text does not come back"
    );
    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    assert_eq!(slide1(&mut ed).matches("<p:ph").count(), 1, "one undo step");
}

fn run_reset(ed: &mut PptxEditor) {
    ed.dispatch_command("home.reset-slide", &Value::Null)
        .expect("reset");
}
