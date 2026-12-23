// SPDX-License-Identifier: MIT
//! The slide clipboard (#1422): Copy Slide, Cut Slide and Paste Slides on the rail, each change one undo step, and the
//! pasted slides saved as real slides with the content they had when copied.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

/// Two slides: 1 is "Title and Content" (layout 2), 2 is "Blank" (layout 7).
const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) -> Result<(), String> {
    ed.dispatch_command(id, &args).map_err(|e| e.to_string())
}

fn ids(ed: &PptxEditor) -> Vec<String> {
    ed.session
        .host
        .slides
        .iter()
        .map(|s| s.id.clone())
        .collect()
}

/// Each saved slide's layout file and XML, in deck order.
fn saved_slides(bytes: &[u8]) -> Vec<(String, String)> {
    let mut pres = nitro_xml_pptx::Presentation::open(bytes).expect("reopen");
    let mut pkg = Package::open(bytes).expect("package");
    (0..pres.slide_count())
        .map(|i| {
            let slide = pres.slide(i).expect("slide");
            let layout = slide
                .layout_path
                .clone()
                .unwrap_or_default()
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_owned();
            let xml = pkg
                .text(&slide.path)
                .expect("read")
                .expect("part")
                .to_owned();
            (layout, xml)
        })
        .collect()
}

#[test]
fn catches_pasted_slides_landing_in_the_wrong_place_losing_edits_or_taking_several_undo_steps() {
    // Catches: Paste Slides putting the copy anywhere but after the current slide (or at `at`), a copy saved without the
    // edits its slide had when copied, a cut slide whose part was deleted coming back blank, a paste that copies the
    // slide's notes relationship or shares element ids, or Cut / Paste needing more than one Ctrl+Z.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let start = ids(&ed);
    let title = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ != "picture")
        .expect("a text shape")
        .id
        .clone();
    run(
        &mut ed,
        "setShapeText",
        json!({ "slideIndex": 0, "id": title, "text": "Copied edit" }),
    )
    .expect("edit title");

    // Copy changes nothing and is no undo step; Paste lands right after the current slide.
    run(&mut ed, "home.copy-slide", Value::Null).expect("copy");
    assert_eq!(ids(&ed), start);
    run(&mut ed, "home.paste-slides", Value::Null).expect("paste");
    let pasted = ids(&ed);
    assert_eq!(pasted.len(), 3);
    assert_eq!([&pasted[0], &pasted[2]], [&start[0], &start[1]]);
    assert!(!start.contains(&pasted[1]), "the copy is a new slide");
    assert_eq!(ed.selection.slide_index, 1, "the copy is current");
    let copy_ids: Vec<_> = ed.session.host.slides[1]
        .elements
        .iter()
        .map(|e| e.id.clone())
        .collect();
    assert!(
        ed.session.host.slides[0]
            .elements
            .iter()
            .all(|e| !copy_ids.contains(&e.id)),
        "the copy's shapes get their own ids"
    );
    run(&mut ed, "edit.undo", Value::Null).expect("undo paste");
    assert_eq!(ids(&ed), start, "one undo takes the paste back");
    run(&mut ed, "edit.redo", Value::Null).expect("redo paste");
    assert_eq!(ids(&ed).len(), 3);

    // Cut the last slide (the Blank one), then paste it first: one undo step each.
    ed.set_slide(2).expect("slide 3");
    run(&mut ed, "home.cut-slide", Value::Null).expect("cut");
    assert_eq!(ids(&ed), pasted[..2].to_vec());
    assert_eq!(
        ed.selection.slide_index, 1,
        "the slide before the cut one is current"
    );
    run(&mut ed, "home.paste-slides", json!({ "at": 0 })).expect("paste at 0");
    assert_eq!(ids(&ed).len(), 3);
    assert_eq!(ed.selection.slide_index, 0);
    // The clipboard keeps the slide: a second paste at the end adds another copy.
    run(&mut ed, "home.paste-slides", json!({ "at": 3 })).expect("paste at end");
    assert_eq!(ids(&ed).len(), 4);
    let ids_now = ids(&ed);
    assert_ne!(ids_now[0], ids_now[3], "two pastes are two slides");

    let saved = ed.save().expect("save");
    let slides = saved_slides(&saved);
    let layouts: Vec<&str> = slides.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(
        layouts,
        [
            "slideLayout7.xml",
            "slideLayout2.xml",
            "slideLayout2.xml",
            "slideLayout7.xml"
        ],
        "each pasted slide keeps its own layout"
    );
    assert!(
        slides[1].1.contains("Copied edit"),
        "the original keeps its edit"
    );
    assert!(
        slides[2].1.contains("Copied edit"),
        "the copy has the edit made before Copy"
    );
    // Reopening the saved deck in the editor works and keeps four slides.
    assert_eq!(PptxEditor::open(&saved).expect("reopen").slide_count(), 4);
}

#[test]
fn catches_an_empty_paste_or_cutting_every_slide_changing_the_deck() {
    // Catches: Paste Slides with nothing copied inserting a blank slide, or Cut emptying the deck, either leaving an undo step.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let start = ids(&ed);
    let err = run(&mut ed, "home.paste-slides", Value::Null).expect_err("nothing copied");
    assert!(err.contains("copy or cut a slide first"), "{err}");
    let err = run(&mut ed, "home.cut-slides", json!({ "slides": [0, 1] })).expect_err("cut all");
    assert!(err.contains("at least one slide"), "{err}");
    let err =
        run(&mut ed, "home.paste-slides", Value::Null).expect_err("refused cut keeps nothing");
    assert!(err.contains("copy or cut a slide first"), "{err}");
    run(&mut ed, "home.copy-slides", json!({ "slides": [0, 1] })).expect("copy both");
    let err = run(&mut ed, "home.paste-slides", json!({ "at": 3 })).expect_err("past the end");
    assert!(err.contains("`at`"), "{err}");
    assert_eq!(ids(&ed), start);
    assert!(!ed.can_undo(), "no refused command left an undo step");
    // Copying both and pasting at the end keeps their order.
    run(&mut ed, "home.paste-slides", json!({ "at": 2 })).expect("paste both");
    let saved = ed.save().expect("save");
    let layouts: Vec<String> = saved_slides(&saved).into_iter().map(|(l, _)| l).collect();
    assert_eq!(
        layouts,
        [
            "slideLayout2.xml",
            "slideLayout7.xml",
            "slideLayout2.xml",
            "slideLayout7.xml"
        ]
    );
}
