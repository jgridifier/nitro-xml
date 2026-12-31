// SPDX-License-Identifier: MIT
//! Shape Format > Size commands (`format.*`): what they do to every selected shape, to the undo history and to the
//! saved `noChangeAspect` lock.
use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::edit::picture::INSERTED_PNG;
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::save_pptx;
use serde_json::json;

const DECK: &[u8] = include_bytes!("../../../../fixtures/generated/pptx/slides_10.pptx");
const TABLE_DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/pptxgenjs.pptx");

/// Three rectangles of different proportions on slide 1, all selected.
fn open() -> PptxEditor {
    let mut ed = PptxEditor::open(DECK).expect("open");
    for (i, (w, h)) in [(200.0, 100.0), (300.0, 60.0), (120.0, 120.0)]
        .into_iter()
        .enumerate()
    {
        ed.dispatch_command(
            "insert.shape",
            &json!({ "shapeType": "rect", "x": 50 + i * 100, "y": 50, "width": w, "height": h, "id": format!("sf-{i}") }),
        )
        .expect("insert");
    }
    ed.select_elements(["sf-0", "sf-1", "sf-2"].map(String::from));
    ed
}

fn size_of(ed: &PptxEditor, id: &str) -> (f64, f64) {
    let el = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.id == id)
        .expect("shape");
    (el.width, el.height)
}

fn depth(ed: &PptxEditor) -> usize {
    ed.session.history.done().len()
}

fn saved_xml(ed: &PptxEditor, original: &[u8]) -> String {
    let bytes = save_pptx(&ed.session.host, original).expect("save");
    Package::open(&bytes)
        .expect("package")
        .text("ppt/slides/slide1.xml")
        .expect("text")
        .expect("slide part")
        .to_owned()
}

fn run(ed: &mut PptxEditor, id: &str, value: &str) -> Result<(), EditError> {
    ed.dispatch_command(id, &json!({ "value": value }))
}

#[test]
fn catches_typed_size_reaching_one_shape_or_costing_one_undo_step_per_shape() {
    // Catches: a typed Height or Width applied only to the first selected shape (or the last), or one history step per
    // shape so a single Ctrl+Z puts back one shape and leaves the others resized.
    let mut ed = open();
    let start = depth(&ed);
    run(&mut ed, "format.height", "2 in").expect("height");
    for (id, w) in [("sf-0", 200.0), ("sf-1", 300.0), ("sf-2", 120.0)] {
        assert_eq!(size_of(&ed, id), (w, 192.0), "{id}");
    }
    assert_eq!(depth(&ed), start + 1, "not one history step");
    run(&mut ed, "format.width", "5 cm").expect("width");
    for id in ["sf-0", "sf-1", "sf-2"] {
        let (w, h) = size_of(&ed, id);
        assert!((w - 5.0 * 96.0 / 2.54).abs() < 1e-9 && h == 192.0, "{id}");
    }
    assert_eq!(depth(&ed), start + 2);
    // The saved file carries the new heights (192 px is 1828800 EMU) on all three.
    let xml = saved_xml(&ed, DECK);
    assert_eq!(xml.matches(r#"cy="1828800""#).count(), 3, "{xml}");
    ed.dispatch_command("edit.undo", &json!({})).expect("undo");
    assert_eq!(size_of(&ed, "sf-1").0, 300.0, "one undo undoes the width");
    assert_eq!(size_of(&ed, "sf-2").0, 120.0);
    assert_eq!(size_of(&ed, "sf-0").1, 192.0, "and only the width");
}

#[test]
fn catches_lock_aspect_not_scaling_each_shape_or_not_written_and_read_back() {
    // Catches: Lock Aspect Ratio changing only the typed side (the shape distorts), scaling every shape by the first
    // shape's ratio instead of its own, `noChangeAspect` not written to the saved locks, written on unlocked shapes
    // after unlocking, or not read back on reopen.
    let mut ed = open();
    let plain = saved_xml(&ed, DECK).matches("noChangeAspect").count();
    let start = depth(&ed);
    ed.dispatch_command("format.lock-aspect", &json!({}))
        .expect("lock");
    assert_eq!(depth(&ed), start + 1);
    assert!(ed.session.host.slides[0]
        .elements
        .iter()
        .filter(|e| e.id.starts_with("sf-"))
        .all(|e| e.lock_aspect == Some(true)));
    let locked = saved_xml(&ed, DECK);
    assert_eq!(
        locked.matches(r#"noChangeAspect="1""#).count(),
        3,
        "{locked}"
    );
    run(&mut ed, "format.height", "1 in").expect("height");
    assert_eq!(size_of(&ed, "sf-0"), (192.0, 96.0));
    assert_eq!(size_of(&ed, "sf-1"), (480.0, 96.0));
    assert_eq!(size_of(&ed, "sf-2"), (96.0, 96.0));
    run(&mut ed, "format.width", "2 in").expect("width");
    assert_eq!(size_of(&ed, "sf-0"), (192.0, 96.0), "already 2 in wide");
    assert_eq!(size_of(&ed, "sf-1"), (192.0, 38.4));
    assert_eq!(size_of(&ed, "sf-2"), (192.0, 192.0));
    // Reopen the saved file: the lock is read back.
    let bytes = save_pptx(&ed.session.host, DECK).expect("save");
    let again = PptxEditor::open(&bytes).expect("reopen");
    let reread = again.session.host.slides[0]
        .elements
        .iter()
        .filter(|e| e.lock_aspect == Some(true))
        .count();
    assert_eq!(reread, 3, "the saved locks were not read back");
    // The button turns the lock off for all when every shape has it, and the attribute goes.
    ed.dispatch_command("format.lock-aspect", &json!({}))
        .expect("unlock");
    assert!(ed.session.host.slides[0]
        .elements
        .iter()
        .filter(|e| e.id.starts_with("sf-"))
        .all(|e| !e.aspect_locked()));
    assert_eq!(
        saved_xml(&ed, DECK).matches("noChangeAspect").count(),
        plain,
        "unlocking left the attribute behind"
    );
    // A mixed selection locks all on the next press.
    ed.select_elements(["sf-0"].map(String::from));
    ed.dispatch_command("format.lock-aspect", &json!({}))
        .expect("lock one");
    ed.select_elements(["sf-0", "sf-1"].map(String::from));
    ed.dispatch_command("format.lock-aspect", &json!({}))
        .expect("lock both");
    assert!(ed.session.host.slides[0]
        .elements
        .iter()
        .filter(|e| e.id == "sf-0" || e.id == "sf-1")
        .all(|e| e.lock_aspect == Some(true)));
}

#[test]
fn catches_a_picture_starting_unlocked_or_its_unlock_not_surviving_a_save() {
    // Catches: an inserted picture saved without its aspect lock (so it distorts on the first Height or Width typed), and
    // an unlocked picture saved with no statement, which reads back as locked.
    let mut ed = PptxEditor::open(DECK).expect("open");
    ed.session
        .run(
            "insert.picture",
            nitro_xml_opc::edit::ChangeKind::Structure,
            vec![nitro_xml_opc::edit::EditScope::Workbook],
            |host| {
                host.add_picture(0, "pic-1", INSERTED_PNG, None)
                    .map_err(|message| EditError::Other { message })
            },
        )
        .expect("insert picture");
    ed.select_elements(["pic-1".to_owned()]);
    let pic = |ed: &PptxEditor| {
        ed.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.id == "pic-1")
            .expect("picture")
            .clone()
    };
    assert!(pic(&ed).aspect_locked(), "a picture starts locked");
    assert!(saved_xml(&ed, DECK).contains(r#"<a:picLocks noChangeAspect="1"/>"#));
    // The picture is square (1 x 1 px, scaled to fit): the height asked for sets the width too.
    let (w0, h0) = size_of(&ed, "pic-1");
    run(&mut ed, "format.height", "1 in").expect("height");
    let (w1, h1) = size_of(&ed, "pic-1");
    assert!((w1 / h1 - w0 / h0).abs() < 1e-9 && h1 == 96.0);
    ed.dispatch_command("format.lock-aspect", &json!({}))
        .expect("unlock");
    assert!(!pic(&ed).aspect_locked());
    let xml = saved_xml(&ed, DECK);
    assert!(xml.contains(r#"<a:picLocks noChangeAspect="0"/>"#), "{xml}");
    let bytes = save_pptx(&ed.session.host, DECK).expect("save");
    let again = PptxEditor::open(&bytes).expect("reopen");
    let reread = again.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == "picture" && e.lock_aspect.is_some())
        .expect("the picture");
    assert_eq!(reread.lock_aspect, Some(false));
    assert!(
        !reread.aspect_locked(),
        "the unlocked picture read back locked"
    );
    run(&mut ed, "format.width", "3 in").expect("width");
    let (w2, h2) = size_of(&ed, "pic-1");
    assert!(
        w2 == 288.0 && h2 == 96.0,
        "an unlocked picture still scaled"
    );
}

#[test]
fn catches_invalid_size_input_changing_shapes_or_leaving_history_steps() {
    // Catches: 0, a negative, a non-number, a unit that is not one or more than 56 in being applied (or half applied to
    // some of the shapes), a refusal recorded as an undo step, and a table taking the size boxes.
    let mut ed = open();
    let before = saved_xml(&ed, DECK);
    let start = depth(&ed);
    for bad in ["0", "-1 in", "abc", "", "3 parsecs", "56.5 in", "1e9"] {
        for id in ["format.height", "format.width"] {
            let err = run(&mut ed, id, bad).expect_err(bad);
            assert!(
                matches!(&err, EditError::Refused { code, .. } if *code == "size_invalid"),
                "{id} {bad}: {err:?}"
            );
        }
    }
    let err = run(&mut ed, "format.rotation", "forty").expect_err("rotation");
    assert!(matches!(&err, EditError::Refused { code, .. } if *code == "rotation_invalid"));
    assert_eq!(depth(&ed), start, "a refusal left a history step");
    assert_eq!(saved_xml(&ed, DECK), before, "a refusal changed a shape");
    // A locked shape whose other side would pass 56 in: refused for all, nothing half applied.
    ed.dispatch_command("format.lock-aspect", &json!({}))
        .expect("lock");
    let after_lock = saved_xml(&ed, DECK);
    let err = run(&mut ed, "format.height", "50 in").expect_err("past the limit");
    assert!(matches!(&err, EditError::Refused { .. }), "{err:?}");
    assert_eq!(saved_xml(&ed, DECK), after_lock);
    // Nothing selected: refused, never aimed at some shape.
    ed.select_elements(Vec::<String>::new());
    let err = run(&mut ed, "format.height", "1 in").expect_err("no selection");
    assert!(matches!(&err, EditError::Refused { code, .. } if *code == "no_selection"));
    // A table is sized by its rows and columns.
    let mut tables = PptxEditor::open(TABLE_DECK).expect("open");
    let table = tables.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == "table")
        .expect("the fixture has a table")
        .id
        .clone();
    tables.select_elements([table]);
    let err = run(&mut tables, "format.height", "1 in").expect_err("table");
    assert!(matches!(&err, EditError::Refused { code, .. } if *code == "no_applicable_shape"));
}

#[test]
fn catches_rotation_box_reaching_one_shape_or_taking_one_undo_step_each() {
    // Catches: the Rotation box turning only one of the selected shapes, or once per shape on the undo stack, and a
    // typed negative angle not landing as its 0..360 equivalent.
    let mut ed = open();
    let start = depth(&ed);
    run(&mut ed, "format.rotation", "-30").expect("rotate");
    assert_eq!(depth(&ed), start + 1);
    for id in ["sf-0", "sf-1", "sf-2"] {
        let el = ed.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.id == id)
            .expect("shape");
        assert_eq!(el.rotation, 330.0, "{id}");
    }
    assert!(saved_xml(&ed, DECK).matches(r#"rot="19800000""#).count() >= 3);
    run(&mut ed, "format.height-step", "0.1").expect("step");
    assert!((size_of(&ed, "sf-0").1 - 109.6).abs() < 1e-9);
    run(&mut ed, "format.width-step", "-0.1").expect("step");
    assert!((size_of(&ed, "sf-2").0 - 110.4).abs() < 1e-9);
}

#[test]
fn new_shapes_have_powerpoints_names() {
    // Catches: every text box, oval and arrow called "Rectangle" in the Selection Pane, here and in PowerPoint.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let args =
        |shape: &str| json!({ "x": 100, "y": 100, "width": 80, "height": 60, "shapeType": shape });
    ed.dispatch_command("insert.text-box", &args(""))
        .expect("text box");
    for shape in ["ellipse", "rightArrow"] {
        ed.dispatch_command("insert.shape", &args(shape))
            .expect(shape);
    }
    let again = PptxEditor::open(&ed.save().expect("save")).expect("reopen");
    let names: Vec<&str> = (again.session.host.slides[0].elements.iter())
        .filter_map(|e| e.name.as_deref())
        .collect();
    for kind in ["TextBox ", "Oval ", "Arrow: Right "] {
        assert!(
            names.iter().any(|n| n.starts_with(kind)),
            "{kind}: {names:?}"
        );
    }
}

#[test]
fn catches_typed_position_reaching_one_shape_or_read_in_the_wrong_unit_or_from_the_wrong_corner() {
    // Catches: the pane's Horizontal position moving only the first of several shapes or resizing them, taking an undo
    // step per shape, `cm` read as inches, "From: Center" measured from the corner, or a table refused (it has a
    // position, though no size boxes).
    let mut ed = open();
    let at = |ed: &PptxEditor, id: &str| {
        let el = ed.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.id == id)
            .expect("shape");
        (el.x, el.y)
    };
    let start = depth(&ed);
    ed.dispatch_command("format.position", &json!({ "x": "2.54 cm" }))
        .expect("x");
    for id in ["sf-0", "sf-1", "sf-2"] {
        assert!(
            (at(&ed, id).0 - 96.0).abs() < 1e-9 && at(&ed, id).1 == 50.0,
            "{id}"
        );
    }
    assert_eq!(size_of(&ed, "sf-1"), (300.0, 60.0));
    assert_eq!(depth(&ed), start + 1, "not one history step");
    let (w, h) = ed.session.host.slide_px;
    ed.dispatch_command(
        "format.position",
        &json!({ "x": "-1", "y": "0", "from": "center" }),
    )
    .expect("centre");
    assert_eq!(at(&ed, "sf-2"), (w / 2.0 - 96.0, h / 2.0));
    ed.dispatch_command("format.position", &json!({ "dy": -0.5 }))
        .expect("step");
    assert_eq!(at(&ed, "sf-0").1, h / 2.0 - 48.0);
    let steps = depth(&ed);
    for bad in [
        json!({}),
        json!({ "x": "far" }),
        json!({ "x": "200" }),
        json!({ "x": "1", "from": "moon" }),
    ] {
        assert!(
            ed.dispatch_command("format.position", &bad).is_err(),
            "{bad}"
        );
    }
    assert_eq!(depth(&ed), steps);

    let mut ed = PptxEditor::open(TABLE_DECK).expect("open");
    let (slide, table) = ed
        .session
        .host
        .slides
        .iter()
        .enumerate()
        .find_map(|(i, s)| {
            let t = s.elements.iter().find(|e| e.type_ == "table")?;
            Some((i as u32, t.id.clone()))
        })
        .expect("a table");
    ed.set_slide(slide).expect("slide");
    ed.select_elements([table.clone()]);
    ed.dispatch_command("format.position", &json!({ "x": "1", "y": "1" }))
        .expect("a table can be placed");
    let el = ed.session.host.slides[slide as usize]
        .elements
        .iter()
        .find(|e| e.id == table)
        .expect("table");
    assert_eq!((el.x, el.y), (96.0, 96.0));
}
