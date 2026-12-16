// SPDX-License-Identifier: MIT
//! The Bullets and Numbering galleries (#1425): a pick sets that marker (`a:buChar` / `a:buAutoNum@type,@startAt`)
//! on the selected paragraphs as one undo step, is never a toggle, and a style no gallery has is refused untouched.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

/// Slide 1's "Content Placeholder 2" has three paragraphs with the layout's bullets.
const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) -> Result<(), String> {
    ed.dispatch_command(id, &args).map_err(|e| e.to_string())
}

/// The `p:sp` named `name` in slide 1 of `bytes`.
fn shape_xml(bytes: &[u8], name: &str) -> String {
    let mut pkg = Package::open(bytes).expect("package");
    let xml = pkg
        .text("ppt/slides/slide1.xml")
        .expect("read")
        .expect("slide part")
        .to_owned();
    let at = xml.find(&format!("name=\"{name}\"")).expect(name);
    let end = at + xml[at..].find("</p:sp>").expect("end");
    xml[at..end].to_owned()
}

/// The marker text each paragraph of the content placeholder shows, in the editor's model.
fn markers(ed: &PptxEditor) -> Vec<String> {
    ed.session.host.slides[0].elements[1]
        .text_segments
        .iter()
        .filter(|s| s.is_list_marker)
        .map(|s| s.text.trim().to_owned())
        .collect()
}

fn content(ed: &mut PptxEditor) {
    let id = ed.session.host.slides[0].elements[1].id.clone();
    ed.select_elements([id]);
}

#[test]
fn catches_a_gallery_pick_toggling_saving_the_default_marker_or_taking_two_undo_steps() {
    // Catches: a gallery pick behaving like the button (turning a list off), saving the default "1." / "•" instead of
    // the picked scheme, dropping Start at, counting from 1 when Start at is 3, or needing more than one Ctrl+Z.
    let mut ed = PptxEditor::open(DECK).expect("open");
    content(&mut ed);
    run(
        &mut ed,
        "home.numbering",
        json!({ "value": "a)", "startAt": 3 }),
    )
    .expect("a) from c");
    assert_eq!(markers(&ed), ["c)", "d)", "e)"]);
    // Picking the same again keeps it (not a toggle).
    run(
        &mut ed,
        "home.numbering",
        json!({ "value": "alphaLcParenR", "startAt": 3 }),
    )
    .expect("again");
    assert_eq!(markers(&ed), ["c)", "d)", "e)"]);
    let saved = ed.save().expect("save");
    let sp = shape_xml(&saved, "Content Placeholder 2");
    assert_eq!(
        sp.matches(r#"<a:buAutoNum type="alphaLcParenR" startAt="3"/>"#)
            .count(),
        3,
        "{sp}"
    );

    // Only the second paragraph becomes a check bullet; the others keep their numbers, counted again.
    run(
        &mut ed,
        "home.bullets",
        json!({ "value": "check", "fromParagraph": 1, "toParagraph": 1 }),
    )
    .expect("check");
    assert_eq!(markers(&ed), ["c)", "✓", "c)"]);
    let saved = ed.save().expect("save");
    let sp = shape_xml(&saved, "Content Placeholder 2");
    assert!(sp.contains(r#"<a:buChar char="✓"/>"#), "{sp}");
    run(&mut ed, "edit.undo", Value::Null).expect("undo");
    assert_eq!(
        markers(&ed),
        ["c)", "d)", "e)"],
        "one undo takes the check back"
    );

    // `none` turns the list off on the named paragraphs.
    run(&mut ed, "home.bullets", json!({ "value": "none" })).expect("none");
    let saved = ed.save().expect("save");
    let sp = shape_xml(&saved, "Content Placeholder 2");
    assert_eq!(sp.matches("<a:buNone/>").count(), 3, "{sp}");

    // Reopened, a numbering pick still reads as numbers in the model.
    let mut again = PptxEditor::open(&saved).expect("reopen");
    content(&mut again);
    run(&mut again, "home.numbering", json!({ "value": "I." })).expect("roman");
    assert_eq!(markers(&again), ["I.", "II.", "III."]);
}

#[test]
fn catches_a_style_no_gallery_has_changing_the_text() {
    // Catches: an unknown scheme, a Start at of 0, or a two-letter "bullet" being written (PowerPoint would refuse the
    // file or show nothing) or recorded as an empty undo step.
    let mut ed = PptxEditor::open(DECK).expect("open");
    content(&mut ed);
    let before = ed.session.host.slides[0].elements[1].text_segments.clone();
    for (id, args) in [
        ("home.numbering", json!({ "value": "hexPeriod" })),
        ("home.numbering", json!({ "value": "1.", "startAt": 0 })),
        (
            "home.numbering",
            json!({ "value": "1.", "startAt": "three" }),
        ),
        ("home.bullets", json!({ "value": "ab" })),
        ("home.bullets", json!({ "value": 7 })),
    ] {
        assert!(run(&mut ed, id, args.clone()).is_err(), "{id} {args}");
    }
    assert_eq!(ed.session.host.slides[0].elements[1].text_segments, before);
    assert!(
        run(&mut ed, "edit.undo", Value::Null).is_err()
            || ed.session.host.slides[0].elements[1].text_segments == before,
        "nothing was recorded"
    );
}
