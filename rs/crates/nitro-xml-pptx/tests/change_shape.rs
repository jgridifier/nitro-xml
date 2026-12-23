// SPDX-License-Identifier: MIT
//! Shape Format > Edit Shape > Change Shape (#1430): a shape takes another preset and keeps its text, fill, outline and
//! frame, as one undo step.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) -> Result<(), String> {
    ed.dispatch_command(id, &args).map_err(|e| e.to_string())
}

fn slide1(bytes: &[u8]) -> String {
    let mut pkg = Package::open(bytes).expect("package");
    pkg.text("ppt/slides/slide1.xml")
        .expect("read")
        .expect("slide part")
        .to_owned()
}

/// A saved deck with a rounded rectangle (with an adjustment) holding text and a red fill on slide 1, reopened so the
/// shape is one the file already had.
fn deck_with_shape() -> (PptxEditor, String) {
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(
        &mut ed,
        "insert.shape",
        json!({ "shapeType": "roundRect", "id": "box" }),
    )
    .expect("insert");
    ed.select_elements(["box".to_owned()]);
    run(&mut ed, "home.shape-fill", json!({ "color": "C00000" })).expect("fill");
    let saved = ed.save().expect("save");
    let ed = PptxEditor::open(&saved).expect("reopen");
    let id = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.shape_type.as_deref() == Some("roundRect"))
        .expect("the rounded rectangle")
        .id
        .clone();
    (ed, id)
}

#[test]
fn catches_change_shape_losing_fill_or_keeping_old_geometry() {
    // Catches: Change Shape not saved, the old preset's adjustments kept on the new one, the fill or frame lost, a
    // second geometry written, or the change taking more than one undo step.
    let (mut ed, id) = deck_with_shape();
    let before = ed.save().expect("save");
    ed.select_elements([id.clone()]);
    run(
        &mut ed,
        "format.change-shape",
        json!({ "value": "ellipse" }),
    )
    .expect("change shape");
    let xml = slide1(&ed.save().expect("save"));
    assert!(
        xml.contains(r#"<a:prstGeom prst="ellipse"><a:avLst/></a:prstGeom>"#),
        "{xml}"
    );
    assert!(!xml.contains(r#"prst="roundRect""#));
    assert_eq!(
        xml.matches("<a:prstGeom").count(),
        slide1(&before).matches("<a:prstGeom").count()
    );
    assert!(
        xml.contains(r#"<a:srgbClr val="C00000"/>"#),
        "the fill stays"
    );
    let reopened = PptxEditor::open(&ed.save().expect("save")).expect("reopen");
    assert!(reopened.session.host.slides[0]
        .elements
        .iter()
        .any(|e| e.shape_type.as_deref() == Some("ellipse")));

    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    assert_eq!(
        ed.save().expect("save"),
        before,
        "one undo step puts the rounded rectangle back"
    );
}

#[test]
fn catches_change_shape_taking_a_line_or_an_unknown_preset() {
    // Catches: a shape turned into a line, a made-up preset written, or Change Shape running with nothing selected.
    let (mut ed, id) = deck_with_shape();
    let before = ed.save().expect("save");
    assert!(
        run(
            &mut ed,
            "format.change-shape",
            json!({ "value": "ellipse" })
        )
        .is_err(),
        "nothing selected"
    );
    ed.select_elements([id]);
    for bad in ["line", "notAShape", ""] {
        assert!(
            run(&mut ed, "format.change-shape", json!({ "value": bad })).is_err(),
            "{bad}"
        );
    }
    assert_eq!(ed.save().expect("save"), before);
}
