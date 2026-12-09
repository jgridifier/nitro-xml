// SPDX-License-Identifier: MIT
//! The New Slide and Layout galleries' engine (#1172): `insert.slide` and `home.layout` take
//! `{"layout": <index or name>}`; with no argument they keep the behaviour the embedded toolbar relies on.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::edit::layouts::layout_preview_deck;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

/// Two slides: 1 is "Title and Content" (layout 2, a title and a body with text), 2 is "Blank" (layout 7).
const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn part(bytes: &[u8], name: &str) -> String {
    Package::open(bytes)
        .expect("open")
        .text(name)
        .expect("read")
        .unwrap_or_else(|| panic!("no part {name}"))
        .to_owned()
}

fn layout_of(bytes: &[u8], slide: usize) -> String {
    let rels = part(bytes, &format!("ppt/slides/_rels/slide{slide}.xml.rels"));
    let at = rels.find("slideLayouts/").expect("layout rel") + "slideLayouts/".len();
    rels[at..rels[at..].find('"').expect("end") + at].to_owned()
}

fn run(ed: &mut PptxEditor, id: &str, args: Value) -> Result<(), String> {
    ed.dispatch_command(id, &args).map_err(|e| e.to_string())
}

#[test]
fn catches_new_slide_ignoring_the_current_layout_or_the_picked_one() {
    // Catches: New Slide always taking Title and Content (the deck's first "obj" layout) instead of the current slide's
    // layout, and `{"layout"}` by index or by name not reaching the saved slide's layout relationship.
    let mut ed = PptxEditor::open(DECK).expect("open");
    ed.set_slide(1).expect("slide 2");
    run(&mut ed, "insert.slide", Value::Null).expect("blank");
    let saved = ed.save().expect("save");
    assert_eq!(
        layout_of(&saved, 3),
        "slideLayout7.xml",
        "Blank begets Blank"
    );
    assert!(!part(&saved, "ppt/slides/slide3.xml").contains("<p:ph"));

    let mut ed = PptxEditor::open(DECK).expect("open");
    run(&mut ed, "insert.slide", json!({ "layout": 5 })).expect("by index");
    run(&mut ed, "insert.slide", json!({ "layout": "title only" })).expect("by name");
    let saved = ed.save().expect("save");
    // New slides are numbered after the two it opened with, wherever they sit in the order.
    for slide in [3, 4] {
        assert_eq!(layout_of(&saved, slide), "slideLayout6.xml");
        let xml = part(&saved, &format!("ppt/slides/slide{slide}.xml"));
        assert_eq!(
            xml.matches("<p:ph").count(),
            1,
            "Title Only has the title: {xml}"
        );
        assert!(xml.contains(r#"<p:ph type="title""#), "{xml}");
    }
}

#[test]
fn catches_a_bad_layout_changing_the_deck_or_the_undo_history() {
    // Catches: an unknown name, an out-of-range index or an empty value being clamped, guessed at or applied part
    // way: each is refused with the deck byte-for-byte as it was and nothing to undo.
    let mut ed = PptxEditor::open(DECK).expect("open");
    for id in ["insert.slide", "home.layout"] {
        for bad in [
            json!({ "layout": "No Such Layout" }),
            json!({ "layout": 11 }),
            json!({ "layout": "" }),
            json!({ "layout": "  " }),
            json!({ "layout": -1 }),
            json!({ "layout": 1.5 }),
            json!({ "layout": true }),
        ] {
            let err = run(&mut ed, id, bad.clone()).expect_err(&format!("{id} {bad}"));
            assert!(err.to_lowercase().contains("layout"), "{err}");
        }
    }
    assert!(!ed.can_undo());
    assert_eq!(ed.session.host.slides.len(), 2);
    assert_eq!(ed.save().expect("save"), DECK);
}

#[test]
fn catches_layout_dropping_placeholder_text_or_leaving_the_slide_on_the_old_layout() {
    // Catches: applying a layout repointing the relationship but losing the title text, leaving a title typed
    // `title` where the layout has `ctrTitle` (so it inherits nothing), or throwing a typed placeholder away.
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(&mut ed, "home.layout", json!({ "layout": "Title Slide" })).expect("apply");
    let saved = ed.save().expect("save");
    assert_eq!(layout_of(&saved, 1), "slideLayout1.xml");
    let xml = part(&saved, "ppt/slides/slide1.xml");
    assert!(
        xml.contains(r#"<p:ph type="ctrTitle""#),
        "title matched ctrTitle: {xml}"
    );
    assert!(
        xml.contains(r#"<p:ph idx="1" type="subTitle"/>"#),
        "body matched subTitle: {xml}"
    );
    assert!(
        xml.contains("Agent fixture") && xml.contains("First bullet"),
        "{xml}"
    );
    assert!(
        xml.contains("Host link"),
        "formatting and links ride along: {xml}"
    );

    // Title Only has nowhere for the body: its text stays as it is.
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(&mut ed, "home.layout", json!({ "layout": 5 })).expect("title only");
    let xml = part(&ed.save().expect("save"), "ppt/slides/slide1.xml");
    assert!(
        xml.contains(r#"<p:ph idx="1""#) && xml.contains("First bullet"),
        "{xml}"
    );

    // Two Content: the body keeps idx 1, the second content placeholder is added empty.
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(&mut ed, "home.layout", json!({ "layout": 3 })).expect("two content");
    let xml = part(&ed.save().expect("save"), "ppt/slides/slide1.xml");
    assert!(xml.contains("First bullet"), "{xml}");
    assert!(
        xml.contains(r#"idx="2""#),
        "second placeholder added: {xml}"
    );

    // An empty placeholder with no match goes, as PowerPoint drops it.
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(&mut ed, "insert.slide", json!({ "layout": 1 })).expect("content slide");
    run(&mut ed, "home.layout", json!({ "layout": "Title Only" })).expect("title only");
    let xml = part(&ed.save().expect("save"), "ppt/slides/slide3.xml");
    assert_eq!(xml.matches("<p:ph").count(), 1, "{xml}");
    run(&mut ed, "edit.undo", Value::Null).expect("undo");
    assert_eq!(ed.session.host.layout_index_of(1), Some(1));
}

#[test]
fn catches_argumentless_layout_commands_changing() {
    // Catches: the embedded toolbar's `home.layout` (no argument) stopping cycling to the next layout, or
    // `insert.slide` with no argument failing on a slide whose layout it cannot name.
    let mut ed = PptxEditor::open(DECK).expect("open");
    assert_eq!(ed.session.host.layout_index_of(0), Some(1));
    run(&mut ed, "home.layout", Value::Null).expect("cycle");
    assert_eq!(ed.session.host.layout_index_of(0), Some(2));
    assert_eq!(layout_of(&ed.save().expect("save"), 1), "slideLayout3.xml");
    run(&mut ed, "insert.slide", json!({})).expect("empty object is the argument-less form");
    assert_eq!(ed.session.host.slides.len(), 3);
}

#[test]
fn catches_new_slide_after_a_title_slide_repeating_the_title_layout() {
    // Catches: New Slide after a Title Slide giving another Title Slide; PowerPoint follows it with Title and Content.
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(&mut ed, "home.layout", json!({ "layout": "Title Slide" })).expect("title slide");
    run(&mut ed, "insert.slide", Value::Null).expect("next");
    assert_eq!(ed.session.host.layout_index_of(1), Some(1));
}

#[test]
fn catches_layout_preview_deck_missing_layouts_or_carrying_the_decks_content() {
    // Catches: the gallery thumbnails' deck dropping a layout, losing the placeholder prompts they show, or
    // shipping the deck's own slides and pictures along.
    let deck = layout_preview_deck(DECK).expect("preview");
    let mut pres = nitro_xml_pptx::Presentation::open(&deck).expect("open");
    assert_eq!(pres.slide_count(), 11);
    let pkg = Package::open(&deck).expect("pkg");
    assert!(
        !pkg.part_names().any(|n| n.contains("media/image1.png")),
        "slide picture shipped"
    );
    let slide = pres.slide(0).expect("slide");
    assert_eq!(
        slide.layout_path.as_deref(),
        Some("ppt/slideLayouts/slideLayout1.xml")
    );
    let text: String = slide
        .elements
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(text.contains("Click to add title"), "{text}");
    assert!(text.contains("Click to add subtitle"), "{text}");
}
