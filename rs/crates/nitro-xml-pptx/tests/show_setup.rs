// SPDX-License-Identifier: MIT
//! Slide Show > Set Up Slide Show (#1443): the show type, looping, timings, animations and slide range are saved in
//! the deck's presentation properties, as PowerPoint keeps them, and come back when the deck is opened again.
use std::io::{Cursor, Read};

use nitro_xml_pptx::edit::show_setup::ShowSetup;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");
const NO_PROPS: &[u8] = include_bytes!("../../../../fixtures/bidi/arabic-hebrew-slides.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id} {args}: {e}"));
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).expect("zip");
    let mut f = zip.by_name(name).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).expect("utf8");
    Some(s)
}

#[test]
fn catches_set_up_slide_show_lost_on_save_or_dropping_the_rest_of_the_properties() {
    // Catches: the dialog's choices living only in the session (gone after reopening), the properties part rewritten
    // without the extensions PowerPoint keeps there, a range written 0-based, or an unchanged dialog marking the deck
    // edited.
    let mut ed = PptxEditor::open(DECK).expect("open");
    assert_eq!(*ed.session.host.current_show_setup(), ShowSetup::default());
    run(&mut ed, "slideshow.setup", json!({}));
    assert!(!ed.session.host.is_dirty(), "nothing changed");
    run(
        &mut ed,
        "slideshow.setup",
        json!({ "kind": "kiosk", "timings": true, "animations": false, "from": 2, "to": 2 }),
    );
    let saved = ed.save().expect("save");
    let props = part(&saved, "ppt/presProps.xml").expect("presProps");
    assert!(
        props.contains(r#"<p:showPr showAnimation="0">"#) || props.contains("showAnimation=\"0\""),
        "{props}"
    );
    assert!(props.contains("<p:kiosk"), "{props}");
    assert!(props.contains(r#"<p:sldRg st="2" en="2"/>"#), "{props}");
    assert!(
        props.contains("p14:defaultImageDpi"),
        "extensions kept: {props}"
    );
    assert!(
        props.find("<p:showPr").unwrap() < props.find("<p:extLst").unwrap(),
        "showPr comes before extLst: {props}"
    );

    let ed = PptxEditor::open(&saved).expect("reopen");
    let back = ed.session.host.current_show_setup();
    assert_eq!(back.kind, "kiosk");
    assert!(back.loops(), "a kiosk loops");
    assert!(!back.animations);
    assert_eq!(back.range, Some((2, 2)));
}

#[test]
fn catches_set_up_slide_show_on_a_deck_without_presentation_properties() {
    // Catches: saving the setup of a deck that has no presProps part (some generators leave it out) failing, or
    // writing the part without the relationship and content type PowerPoint needs to find it.
    let mut ed = PptxEditor::open(NO_PROPS).expect("open");
    run(&mut ed, "slideshow.setup", json!({ "loop": true }));
    run(&mut ed, "slideshow.use-timings", json!({}));
    let saved = ed.save().expect("save");
    let rels = part(&saved, "ppt/_rels/presentation.xml.rels").expect("rels");
    assert!(rels.contains("relationships/presProps"), "{rels}");
    let types = part(&saved, "[Content_Types].xml").expect("types");
    assert!(types.contains("presentationml.presProps+xml"), "{types}");
    let ed = PptxEditor::open(&saved).expect("reopen");
    let back = ed.session.host.current_show_setup();
    assert!(back.loop_);
    assert!(!back.timings, "Use Timings toggled off");
}

#[test]
fn catches_set_up_slide_show_accepting_bad_values_or_missing_undo() {
    // Catches: an unknown show type or a range past the last slide saved (PowerPoint then plays nothing), or the
    // change not undoable.
    let mut ed = PptxEditor::open(DECK).expect("open");
    for args in [
        json!({ "kind": "cinema" }),
        json!({ "from": 0 }),
        json!({ "from": 2, "to": 3 }),
        json!({ "from": 2, "to": 1 }),
        json!({ "loop": "yes" }),
    ] {
        assert!(
            ed.dispatch_command("slideshow.setup", &args).is_err(),
            "{args} should be refused"
        );
    }
    run(
        &mut ed,
        "slideshow.setup",
        json!({ "kind": "browse", "from": 1, "to": 1 }),
    );
    assert_eq!(ed.session.host.current_show_setup().kind, "browse");
    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    assert_eq!(*ed.session.host.current_show_setup(), ShowSetup::default());
    assert!(!ed.session.host.is_dirty());
}
