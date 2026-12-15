// SPDX-License-Identifier: MIT
//! The slide rail's multi-selection (#1214): delete, duplicate, hide and move of a set of slides, each one undo step.
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

/// Two slides; duplicating each (below) makes a deck of four.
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

fn hidden(ed: &PptxEditor) -> Vec<bool> {
    ed.session.host.slides.iter().map(|s| s.hidden).collect()
}

/// A deck of four slides, so a set can be neither contiguous nor everything.
fn four() -> PptxEditor {
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(&mut ed, "insert.duplicate-slide", Value::Null).expect("dup first");
    ed.set_slide(2).expect("slide 3");
    run(&mut ed, "insert.duplicate-slide", Value::Null).expect("dup third");
    assert_eq!(ed.session.host.slides.len(), 4);
    ed
}

#[test]
fn catches_a_multi_slide_command_hitting_the_wrong_slides_or_taking_more_than_one_undo_step() {
    // Catches: deleting or duplicating a set from the front (so a later index names a different slide once an earlier one
    // moved), a moved set not landing together in order at `to`, Hide Slide on a mixed set not hiding all of it, or any of
    // the four taking more than one Ctrl+Z to take back.
    let mut ed = four();
    let start = ids(&ed);

    run(&mut ed, "home.delete-slides", json!({ "slides": [3, 0] })).expect("delete");
    assert_eq!(ids(&ed), vec![start[1].clone(), start[2].clone()]);
    run(&mut ed, "edit.undo", Value::Null).expect("undo delete");
    assert_eq!(ids(&ed), start, "one undo restores both");

    run(
        &mut ed,
        "insert.duplicate-slides",
        json!({ "slides": [0, 2] }),
    )
    .expect("duplicate");
    let dup = ids(&ed);
    assert_eq!(dup.len(), 6);
    assert_eq!(
        [&dup[0], &dup[2], &dup[3], &dup[5]],
        [&start[0], &start[1], &start[2], &start[3]],
        "originals keep their order with each copy right after its original"
    );
    assert!(
        !start.contains(&dup[1]) && !start.contains(&dup[4]),
        "the copies are new slides"
    );
    assert_eq!(ed.selection.slide_index, 1, "the first copy is current");
    run(&mut ed, "edit.undo", Value::Null).expect("undo duplicate");
    assert_eq!(ids(&ed), start, "one undo takes back every copy");

    run(
        &mut ed,
        "insert.move-slides-to",
        json!({ "slides": [0, 2], "to": 1 }),
    )
    .expect("move");
    assert_eq!(
        ids(&ed),
        vec![
            start[1].clone(),
            start[0].clone(),
            start[2].clone(),
            start[3].clone()
        ],
        "the set lands together, in order, starting at `to`"
    );
    run(&mut ed, "edit.undo", Value::Null).expect("undo move");
    assert_eq!(ids(&ed), start, "one undo");

    run(&mut ed, "home.hide-slides", json!({ "slides": [0, 1] })).expect("hide");
    assert_eq!(hidden(&ed), vec![true, true, false, false]);
    run(&mut ed, "home.hide-slides", json!({ "slides": [1, 2] })).expect("hide mixed");
    assert_eq!(
        hidden(&ed),
        vec![true, true, true, false],
        "a mixed set is hidden"
    );
    run(&mut ed, "home.hide-slides", json!({ "slides": [0, 1, 2] })).expect("show all");
    assert_eq!(hidden(&ed), vec![false; 4], "a fully hidden set is shown");
    run(&mut ed, "edit.undo", Value::Null).expect("undo show");
    assert_eq!(hidden(&ed), vec![true, true, true, false]);
    run(&mut ed, "edit.undo", Value::Null).expect("undo mixed");
    run(&mut ed, "edit.undo", Value::Null).expect("undo hide");
    assert_eq!(hidden(&ed), vec![false; 4]);
}

#[test]
fn catches_a_bad_slide_list_being_guessed_at_instead_of_refused() {
    // Catches: a duplicate index deleting or copying one slide twice, an out-of-range index being skipped or clamped, an empty
    // or non-integer list acting on the current slide, a delete that would empty the deck, or a refusal that still changed
    // the deck or left a half-done undo step behind.
    let mut ed = four();
    let start = ids(&ed);
    for (id, args) in [
        ("home.delete-slides", json!({ "slides": [1, 1] })),
        ("home.delete-slides", json!({ "slides": [4] })),
        ("home.delete-slides", json!({ "slides": [] })),
        ("home.delete-slides", json!({ "slides": [0, 1, 2, 3] })),
        ("home.delete-slides", json!({ "slides": [-1] })),
        ("home.delete-slides", json!({ "slides": ["1"] })),
        ("home.delete-slides", json!({ "slides": [1.5] })),
        ("home.delete-slides", json!({})),
        ("insert.duplicate-slides", json!({ "slides": [2, 2] })),
        ("insert.duplicate-slides", json!({ "slides": [0, 9] })),
        ("home.hide-slides", json!({ "slides": [3, 3] })),
        ("home.hide-slides", json!({ "slides": [7] })),
        (
            "insert.move-slides-to",
            json!({ "slides": [0, 0], "to": 0 }),
        ),
        (
            "insert.move-slides-to",
            json!({ "slides": [0, 4], "to": 0 }),
        ),
        (
            "insert.move-slides-to",
            json!({ "slides": [0, 1], "to": 3 }),
        ),
        ("insert.move-slides-to", json!({ "slides": [0, 1] })),
    ] {
        run(&mut ed, id, args.clone()).expect_err(&format!("{id} {args} must be refused"));
        assert_eq!(ids(&ed), start, "{id} {args} changed the deck");
        assert_eq!(hidden(&ed), vec![false; 4], "{id} {args} hid a slide");
    }
    // Nothing was recorded: the two set-up duplicates are the only steps left to undo.
    run(&mut ed, "edit.undo", Value::Null).expect("undo");
    run(&mut ed, "edit.undo", Value::Null).expect("undo");
    assert_eq!(ed.save().expect("save"), DECK);
}
