// SPDX-License-Identifier: MIT
//! Change Layout remaps the slide's placeholders the way PowerPoint does, and the Bullets / Numbering buttons toggle
//! one marker per paragraph, also over a marker the list style or master supplies (#1213).
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::{pressed_commands, PptxEditor};
use nitro_xml_pptx::{paint_slide_frame, Presentation, SlidePaintViewport};
use nitro_xml_render::measure::{MeasureBatch, OutlineBatch};
use nitro_xml_render::{CommandBuffer, LayoutReadBatch};
use serde_json::{json, Value};

/// Slide 1 is Title and Content: a title, a body (three paragraphs, no own geometry or bullets), a picture, a table.
const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");
/// Slide 1: a title and a body that both carry their own `a:xfrm`.
const POI: &[u8] = include_bytes!("../../../../fixtures/real/pptx/poi-60810.pptx");

fn slide_xml(bytes: &[u8]) -> String {
    Package::open(bytes)
        .expect("open")
        .text("ppt/slides/slide1.xml")
        .expect("read")
        .expect("slide1")
        .to_owned()
}

/// The `p:sp` of `xml` that mentions `needle`.
fn sp_with<'a>(xml: &'a str, needle: &str) -> &'a str {
    xml.split("<p:sp>")
        .find(|s| s.contains(needle))
        .and_then(|s| s.split("</p:sp>").next())
        .unwrap_or_else(|| panic!("no shape with {needle}: {xml}"))
}

struct Rec(Vec<String>);

impl nitro_xml_pptx::render::StringIntern for Rec {
    fn intern(&mut self, s: &str) -> u32 {
        self.0.push(s.to_owned());
        (self.0.len() - 1) as u32
    }
}

/// How many list markers slide 1 paints.
fn painted_markers(bytes: &[u8]) -> usize {
    let mut pres = Presentation::open(bytes).expect("open");
    let mut intern = Rec(Vec::new());
    paint_slide_frame(
        &mut CommandBuffer::new(),
        &mut intern,
        &mut MeasureBatch::default(),
        &mut OutlineBatch::default(),
        &mut LayoutReadBatch::default(),
        &mut pres,
        &mut Default::default(),
        &SlidePaintViewport {
            slide_index: 0,
            scale: 1.0,
            ..SlidePaintViewport::default()
        },
    )
    .expect("paint");
    intern
        .0
        .iter()
        .filter(|s| *s == "data-pptx-bullet-marker")
        .count()
}

#[test]
fn catches_change_layout_leaving_the_body_behind_or_keeping_a_stale_box() {
    // Catches: Change Layout leaving the old body text outside the new layout's first content placeholder (so it
    // overlaps two empty prompts), the title losing its role, or the change taking more than one undo step.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let before = ed.session.host.slides[0].elements.len();
    ed.dispatch_command("home.layout", &json!({ "layout": "Two Content" }))
        .expect("layout");
    let xml = slide_xml(&ed.save().expect("save"));
    let body = sp_with(&xml, "First bullet");
    assert!(
        body.contains(r#"<p:ph idx="1""#),
        "body keeps its slot: {body}"
    );
    assert!(
        !body.contains("<a:xfrm"),
        "body inherits the layout's box: {body}"
    );
    let second = sp_with(&xml, r#"idx="2""#);
    assert!(
        !second.contains("<a:t>"),
        "the second content placeholder is an empty prompt: {second}"
    );
    let title = sp_with(&xml, "Agent fixture");
    assert!(title.contains(r#"<p:ph type="title""#), "{title}");
    assert_eq!(xml.matches("First bullet").count(), 1, "{xml}");

    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    assert!(!ed.can_undo(), "the layout change was more than one step");
    assert_eq!(ed.session.host.layout_index_of(0), Some(1));
    assert_eq!(ed.session.host.slides[0].elements.len(), before);
}

#[test]
fn catches_a_matched_placeholder_keeping_its_old_box_after_the_layout_changes() {
    // Catches: a placeholder the user had sized keeping its own `a:xfrm` after Layout (PowerPoint re-inherits the new
    // layout's box), and an unmatched body that has content being dropped or moved.
    let mut ed = PptxEditor::open(POI).expect("open");
    ed.dispatch_command("home.layout", &json!({ "layout": "Title Only" }))
        .expect("layout");
    let xml = slide_xml(&ed.save().expect("save"));
    let title = sp_with(&xml, "Today");
    assert!(
        !title.contains("<a:xfrm"),
        "title inherits the box: {title}"
    );
    let body = sp_with(&xml, "Purpose");
    assert!(
        body.contains(r#"<a:off x="534391""#),
        "a body with content and no match stays as it was: {body}"
    );
}

#[test]
fn catches_the_list_buttons_doubling_or_missing_the_marker_a_style_supplies() {
    // Catches: the Bullets / Numbering toggle drawing a second marker (its marker text saved as a run next to the
    // `a:buChar`), a button that cannot turn off a bullet the master supplies, and a button not reading as pressed.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let body = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| {
            e.text
                .as_deref()
                .is_some_and(|t| t.contains("First bullet"))
        })
        .expect("body")
        .id
        .clone();
    ed.select_elements([body.clone()]);
    let pressed = |ed: &PptxEditor| pressed_commands(&ed.session, 0, Some(&body));
    let saved = ed.save().expect("save");
    assert_eq!(painted_markers(&saved), 3, "the master's bullets, one each");
    assert!(pressed(&ed).contains(&"home.bullets"));

    ed.dispatch_command("home.bullets", &Value::Null)
        .expect("off");
    let xml = slide_xml(&ed.save().expect("save"));
    assert_eq!(
        xml.matches("<a:buNone/>").count(),
        3,
        "off is explicit: {xml}"
    );
    assert_eq!(painted_markers(&ed.save().expect("save")), 0);
    assert!(!pressed(&ed).contains(&"home.bullets"));

    ed.dispatch_command("home.bullets", &Value::Null)
        .expect("on");
    let xml = slide_xml(&ed.save().expect("save"));
    assert_eq!(xml.matches(r#"<a:buChar char="•"/>"#).count(), 3, "{xml}");
    assert_eq!(painted_markers(&ed.save().expect("save")), 3);
    assert!(pressed(&ed).contains(&"home.bullets"));

    // Text edited after the toggle is written without the marker's text.
    let q = nitro_xml_pptx::edit::find::TextQuery {
        query: "Second".into(),
        match_case: true,
        whole_word: true,
    };
    ed.replace_text(&q, "Next", None).expect("replace");
    let saved = ed.save().expect("save");
    let xml = slide_xml(&saved);
    assert!(xml.contains("Next bullet") && !xml.contains("• "), "{xml}");
    assert_eq!(painted_markers(&saved), 3, "still one marker per paragraph");

    ed.dispatch_command("home.numbering", &Value::Null)
        .expect("numbering");
    let saved = ed.save().expect("save");
    let xml = slide_xml(&saved);
    assert_eq!(xml.matches("<a:buAutoNum").count(), 3, "{xml}");
    assert!(!xml.contains("<a:t>1."), "{xml}");
    assert_eq!(painted_markers(&saved), 3);
}

#[test]
fn catches_the_inherited_marker_being_lost_when_a_paragraph_is_added() {
    // Catches: the Bullets button reading "off" (and taking two clicks to turn off) after Enter adds a paragraph to a
    // body whose bullets come from the master, because the inherited marker was matched to paragraphs by position.
    use nitro_xml_pptx::edit::shapes::TextSegmentSnap;
    let mut ed = PptxEditor::open(DECK).expect("open");
    let host = &mut ed.session.host;
    let path = host.slides[0].path.clone();
    let el = host.slides[0]
        .elements
        .iter_mut()
        .find(|e| {
            e.text
                .as_deref()
                .is_some_and(|t| t.contains("First bullet"))
        })
        .expect("body");
    el.text_segments.push(TextSegmentSnap {
        text: "\n".into(),
        is_paragraph_break: true,
        ..TextSegmentSnap::default()
    });
    el.text_segments.push(TextSegmentSnap {
        text: "Added line".into(),
        ..TextSegmentSnap::default()
    });
    el.text = Some(format!(
        "{}\nAdded line",
        el.text.clone().unwrap_or_default()
    ));
    let id = el.id.clone();
    host.dirty_parts.insert(path);
    ed.select_elements([id.clone()]);
    assert!(pressed_commands(&ed.session, 0, Some(&id)).contains(&"home.bullets"));
    ed.dispatch_command("home.bullets", &Value::Null)
        .expect("off");
    let xml = slide_xml(&ed.save().expect("save"));
    assert_eq!(xml.matches("<a:buNone/>").count(), 4, "{xml}");
    assert!(!xml.contains("<a:buChar"), "{xml}");
}

#[test]
fn catches_enter_in_a_bulleted_paragraph_splitting_at_the_marker_or_losing_it() {
    // Catches: pasteText's flat-text offsets counting a paragraph's list marker as text (Enter mid-line then breaks two
    // code points early), the new paragraph losing its marker or pPr, and a numbered marker copied as text ("1." twice)
    // instead of renumbered.
    use nitro_xml_pptx::edit::shapes::{flat_text_of, TextSegmentSnap};
    let mut ed = PptxEditor::open(DECK).expect("open");
    let body_id = |ed: &PptxEditor| {
        ed.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.text_segments.iter().any(|s| s.text.starts_with("Second")))
            .expect("body")
            .id
            .clone()
    };
    let id = body_id(&ed);
    ed.select_elements([id.clone()]);
    // Master bullets: off, then on as the shape's own markers.
    ed.dispatch_command("home.bullets", &Value::Null)
        .expect("off");
    ed.dispatch_command("home.bullets", &Value::Null)
        .expect("on");
    let segs = |ed: &PptxEditor| -> Vec<TextSegmentSnap> {
        ed.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.id == id)
            .expect("body")
            .text_segments
            .clone()
    };
    assert_eq!(flat_text_of(&segs(&ed)).split('\n').count(), 3);
    // "First bullet\nSecond bullet": Enter after "Second" is flat offset 19 (the marker is not a code point).
    let split = |ed: &mut PptxEditor| {
        ed.dispatch_command(
            "pasteText",
            &json!({ "slideIndex": 0, "elementId": id, "offset": 19, "text": "\n" }),
        )
        .expect("split");
    };
    split(&mut ed);
    let after = segs(&ed);
    let flat = flat_text_of(&after);
    let paras: Vec<&str> = flat.split('\n').collect();
    assert_eq!(&paras[..3], ["First bullet", "Second", " bullet"], "{flat}");
    assert_eq!(
        after.iter().filter(|s| s.is_list_marker).count(),
        4,
        "one marker per paragraph, the new one included"
    );
    assert!(after
        .iter()
        .filter(|s| s.is_list_marker)
        .all(|s| s.bullet_info.as_ref().is_some_and(|b| b.char.is_some())));
    let xml = slide_xml(&ed.save().expect("save"));
    assert_eq!(xml.matches(r#"<a:buChar char="•"/>"#).count(), 4, "{xml}");
    assert!(
        !xml.contains("• "),
        "the marker is never saved as text: {xml}"
    );

    // Numbered: the paragraph the split adds is numbered by its place, not a copy of "2.".
    ed.dispatch_command("home.numbering", &Value::Null)
        .expect("numbering");
    split(&mut ed);
    let markers: Vec<String> = segs(&ed)
        .iter()
        .filter(|s| s.is_list_marker)
        .map(|s| s.text.clone())
        .collect();
    assert_eq!(markers, ["1.", "2.", "3.", "4.", "5."]);
    let xml = slide_xml(&ed.save().expect("save"));
    assert_eq!(xml.matches("<a:buAutoNum").count(), 5, "{xml}");
    assert!(!xml.contains("<a:t>1."), "{xml}");
}
