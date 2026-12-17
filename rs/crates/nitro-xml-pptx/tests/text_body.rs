// SPDX-License-Identifier: MIT
//! The text box settings of `a:bodyPr` (#1423): Align Text, Text Direction, AutoFit, Wrap text in shape and the internal
//! margins. Each is one undo step on every selected shape, saves as the attribute PowerPoint reads, keeps what the edit
//! did not touch, and comes back when the deck is reopened.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::{shape_text_body_state, PptxEditor};
use nitro_xml_pptx::{paint_slide_frame, Presentation, SlidePaintViewport};
use nitro_xml_render::measure::{MeasureBatch, OutlineBatch};
use nitro_xml_render::{CommandBuffer, LayoutReadBatch};
use serde_json::{json, Value};

/// Slide 1 is "Title and Content": a title and a content placeholder, a picture and a table.
const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) -> Result<(), String> {
    ed.dispatch_command(id, &args).map_err(|e| e.to_string())
}

fn value(v: &str) -> Value {
    json!({ "value": v })
}

fn element_id(ed: &PptxEditor, kind: &str) -> String {
    ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == kind)
        .unwrap_or_else(|| panic!("a {kind} on slide 1"))
        .id
        .clone()
}

/// The `a:bodyPr` element of the shape named `name` in slide 1 of `bytes`.
fn body_pr(bytes: &[u8], name: &str) -> String {
    let mut pkg = Package::open(bytes).expect("package");
    let xml = pkg
        .text("ppt/slides/slide1.xml")
        .expect("read")
        .expect("slide part")
        .to_owned();
    let shape = &xml[xml.find(&format!("name=\"{name}\"")).expect(name)..];
    let start = shape.find("<a:bodyPr").expect("bodyPr");
    let end = shape[start..]
        .find("</a:bodyPr>")
        .map(|e| start + e + "</a:bodyPr>".len())
        .filter(|e| *e < start + shape[start..].find("</p:txBody>").unwrap_or(usize::MAX))
        .unwrap_or_else(|| start + shape[start..].find("/>").expect("end") + 2);
    shape[start..end].to_owned()
}

struct Rec(Vec<String>);

impl nitro_xml_pptx::render::StringIntern for Rec {
    fn intern(&mut self, s: &str) -> u32 {
        if let Some(i) = self.0.iter().position(|e| e == s) {
            return i as u32;
        }
        self.0.push(s.to_owned());
        (self.0.len() - 1) as u32
    }
}

/// Every string slide 1 of `bytes` paints (styles included).
fn painted(bytes: &[u8]) -> Vec<String> {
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
    intern.0
}

#[test]
fn catches_text_box_settings_not_saving_not_undoing_in_one_step_or_dropping_what_they_did_not_touch(
) {
    // Catches: Align Text / Text Direction / Wrap / margins / AutoFit changing only the model (nothing in a:bodyPr on
    // save), taking more than one undo step, missing a selected shape, writing two AutoFit choices, or not reading back
    // on reopen; and Text Direction painting the text horizontally.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let shapes: Vec<String> = ed.session.host.slides[0]
        .elements
        .iter()
        .filter(|e| e.type_ != "picture" && e.type_ != "table")
        .map(|e| e.id.clone())
        .collect();
    assert_eq!(shapes.len(), 2, "title and content");
    ed.select_elements(shapes.clone());
    let ids: Vec<&str> = shapes.iter().map(String::as_str).collect();
    // Placeholders inherit these from the layout: nothing is checked until the shapes state their own.
    assert_eq!(
        shape_text_body_state(&ed.session, 0, &ids),
        [None, None, None, None]
    );

    run(&mut ed, "home.align-text", value("middle")).expect("align text");
    run(&mut ed, "home.text-direction", value("rotate-90")).expect("direction");
    run(&mut ed, "format.autofit", value("shrink-text")).expect("autofit");
    run(&mut ed, "format.wrap-text", Value::Null).expect("wrap toggles off");
    run(&mut ed, "format.text-margins", value("narrow")).expect("margins");
    assert_eq!(
        shape_text_body_state(&ed.session, 0, &ids),
        [
            Some("middle"),
            Some("rotate-90"),
            Some("shrink-text"),
            Some("off")
        ]
    );
    // One Ctrl+Z takes back the margins only.
    run(&mut ed, "edit.undo", Value::Null).expect("undo");
    let title = &ed.session.host.slides[0].elements[0];
    assert_eq!(title.body.inset_left, None);
    assert_eq!(title.body.wrap, Some(false));
    run(&mut ed, "edit.redo", Value::Null).expect("redo");
    // Exact margins from code, in points: only the named sides change.
    ed.select_elements([shapes[1].clone()]);
    run(
        &mut ed,
        "format.text-margins",
        json!({ "left": 18, "bottom": 0 }),
    )
    .expect("exact margins");

    let saved = ed.save().expect("save");
    let title_body = body_pr(&saved, "Title 1");
    for attr in [
        "anchor=\"ctr\"",
        "vert=\"vert\"",
        "wrap=\"none\"",
        "lIns=\"45720\"",
        "tIns=\"45720\"",
        "rIns=\"45720\"",
        "bIns=\"45720\"",
        "<a:normAutofit/>",
    ] {
        assert!(title_body.contains(attr), "{attr} in {title_body}");
    }
    let content_body = body_pr(&saved, "Content Placeholder 2");
    assert!(
        content_body.contains("lIns=\"228600\"") && content_body.contains("bIns=\"0\""),
        "{content_body}"
    );
    assert!(
        content_body.contains("tIns=\"45720\"") && content_body.contains("rIns=\"45720\""),
        "the sides not named keep the preset: {content_body}"
    );
    let strings = painted(&saved);
    assert!(
        strings.iter().any(|s| s == "vertical-rl"),
        "rotated text paints in a vertical writing mode"
    );

    // Reopened, the settings are read back; changing AutoFit replaces the choice rather than adding a second one, and a
    // setting nobody touched keeps its bytes.
    let mut again = PptxEditor::open(&saved).expect("reopen");
    let reopened: Vec<String> = again.session.host.slides[0]
        .elements
        .iter()
        .take(2)
        .map(|e| e.id.clone())
        .collect();
    let ids: Vec<&str> = reopened.iter().map(String::as_str).collect();
    assert_eq!(
        shape_text_body_state(&again.session, 0, &ids),
        [
            Some("middle"),
            Some("rotate-90"),
            Some("shrink-text"),
            Some("off")
        ]
    );
    again.select_elements([reopened[0].clone()]);
    run(&mut again, "format.autofit", value("resize-shape")).expect("resize shape");
    run(&mut again, "format.wrap-text", value("on")).expect("wrap on");
    let resaved = again.save().expect("resave");
    let body = body_pr(&resaved, "Title 1");
    assert!(body.contains("<a:spAutoFit/>"), "{body}");
    assert!(!body.contains("normAutofit"), "one AutoFit choice: {body}");
    assert!(body.contains("wrap=\"square\""), "{body}");
    assert!(
        body.contains("anchor=\"ctr\"") && body.contains("vert=\"vert\""),
        "{body}"
    );
}

#[test]
fn catches_a_new_text_box_losing_its_settings_or_a_bad_value_or_target_changing_anything() {
    // Catches: a text box inserted this session saving without its Align Text, an unknown value being guessed at, a
    // picture or table taking text box settings, or a refused command leaving an undo step.
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(&mut ed, "insert.text-box", json!({ "text": "New box" })).expect("text box");
    run(&mut ed, "home.align-text", value("bottom")).expect("align bottom");
    run(&mut ed, "home.text-direction", value("stacked")).expect("stacked");
    let saved = ed.save().expect("save");
    let mut pkg = Package::open(&saved).expect("package");
    let xml = pkg
        .text("ppt/slides/slide1.xml")
        .expect("read")
        .expect("slide")
        .to_owned();
    let new_box = &xml[xml
        .find("New box")
        .map(|i| xml[..i].rfind("<p:sp>").expect("sp"))
        .expect("box")..];
    let body = &new_box[new_box.find("<a:bodyPr").expect("bodyPr")..];
    let body = &body[..body.find('>').expect("tag end")];
    assert!(
        body.contains("anchor=\"b\"") && body.contains("vert=\"wordArtVert\""),
        "{body}"
    );

    let mut ed = PptxEditor::open(DECK).expect("open");
    let before = ed.session.host.slides[0].clone();
    ed.select_elements([element_id(&ed, "picture")]);
    let err =
        run(&mut ed, "home.align-text", value("middle")).expect_err("a picture holds no text");
    assert!(err.contains("hold text"), "{err}");
    ed.select_elements([element_id(&ed, "table")]);
    assert!(run(&mut ed, "home.text-direction", value("rotate-90")).is_err());
    let title = ed.session.host.slides[0].elements[0].id.clone();
    ed.select_elements([title]);
    for (id, bad) in [
        ("home.align-text", "sideways"),
        ("home.text-direction", "diagonal"),
        ("format.autofit", "grow"),
        ("format.wrap-text", "maybe"),
        ("format.text-margins", "huge"),
    ] {
        let err = run(&mut ed, id, value(bad)).expect_err(bad);
        assert!(err.contains(bad), "{id}: {err}");
    }
    assert!(
        run(&mut ed, "format.text-margins", json!({ "left": 500 })).is_err(),
        "over 4 inches"
    );
    assert!(
        run(&mut ed, "home.align-text", Value::Null).is_err(),
        "no value"
    );
    ed.select_elements(Vec::<String>::new());
    assert!(
        run(&mut ed, "home.align-text", value("top")).is_err(),
        "nothing selected"
    );
    assert_eq!(ed.session.host.slides[0], before, "nothing changed");
    assert!(run(&mut ed, "edit.undo", Value::Null).is_err() || ed.session.host.slides[0] == before);
}

#[test]
fn catches_columns_not_saving_not_read_back_or_taking_bad_counts() {
    // Catches: Home > Columns changing only the model (no a:bodyPr/@numCol or @spcCol on save), the columns not read
    // back on reopen, One Column leaving numCol="2" behind, a refused count (0, 17) leaving an undo step, or
    // Columns taking more than one undo step.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let content = ed.session.host.slides[0].elements[1].id.clone();
    ed.select_elements([content.clone()]);
    run(
        &mut ed,
        "home.columns",
        json!({ "value": "2", "spacing": 18 }),
    )
    .expect("two columns");
    let saved = ed.save().expect("save");
    let name = "Content Placeholder 2";
    let body = body_pr(&saved, name);
    assert!(
        body.contains(r#"numCol="2""#) && body.contains(r#"spcCol="228600""#),
        "{body}"
    );
    // Reopened, the editor reads the columns back.
    let again = PptxEditor::open(&saved).expect("reopen");
    assert_eq!(
        again.session.host.slides[0].elements[1].body.columns,
        Some(2)
    );
    let done = ed.session.history.done().len();
    for bad in [
        json!({ "value": "0" }),
        json!({ "value": "17" }),
        json!({ "value": "two" }),
    ] {
        assert!(run(&mut ed, "home.columns", bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(
        ed.session.history.done().len(),
        done,
        "refusals leave no undo step"
    );
    run(&mut ed, "home.columns", value("1")).expect("one column");
    let body = body_pr(&ed.save().expect("save"), name);
    assert!(!body.contains("numCol"), "{body}");
    run(&mut ed, "edit.undo", Value::Null).expect("undo");
    let body = body_pr(&ed.save().expect("save"), name);
    assert!(body.contains(r#"numCol="2""#), "one undo step: {body}");
}
