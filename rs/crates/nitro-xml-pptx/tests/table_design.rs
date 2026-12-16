// SPDX-License-Identifier: MIT
//! Table Design (#1427): the Table Style Options checks and the Table Styles gallery. Each is one undo step on the
//! selected tables, saved as `a:tblPr` flags and `a:tableStyleId`; the rest of `a:tblPr` stays.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::{table_look_state, PptxEditor};
use serde_json::{json, Value};

/// Slide 1 holds a 2 x 2 table whose `a:tblPr` is empty (no options on, no style).
const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/pptxgenjs.pptx");

fn open() -> (PptxEditor, String) {
    let mut ed = PptxEditor::open(DECK).expect("open");
    let id = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == "table")
        .expect("the fixture has a table")
        .id
        .clone();
    ed.select_elements([id.clone()]);
    (ed, id)
}

fn run(ed: &mut PptxEditor, id: &str, args: Value) -> Result<(), String> {
    ed.dispatch_command(id, &args).map_err(|e| e.to_string())
}

/// The saved slide 1's `a:tblPr` element, start tag to end.
fn tbl_pr(bytes: &[u8]) -> String {
    let mut pkg = Package::open(bytes).expect("package");
    let xml = pkg
        .text("ppt/slides/slide1.xml")
        .expect("read")
        .expect("slide part")
        .to_owned();
    let at = xml.find("<a:tblPr").expect("tblPr");
    let rest = &xml[at..];
    let end = match (rest.find("/>"), rest.find("</a:tblPr>")) {
        (Some(s), Some(e)) if e < s || rest[..s].contains('>') => e + "</a:tblPr>".len(),
        (Some(s), _) => s + 2,
        (None, Some(e)) => e + "</a:tblPr>".len(),
        _ => panic!("unterminated tblPr"),
    };
    rest[..end].to_owned()
}

fn state(ed: &PptxEditor, id: &str) -> ([bool; 6], String) {
    table_look_state(&ed.session, 0, &[id]).expect("a table is selected")
}

#[test]
fn catches_table_style_options_not_saving_or_not_toggling() {
    // Catches: a check that does not reach a:tblPr, a flag written when off, a toggle with no value that does not flip
    // what the table shows, an explicit value toggling instead, or the change taking more than one undo step.
    let (mut ed, id) = open();
    assert_eq!(state(&ed, &id), ([false; 6], String::new()));
    run(&mut ed, "tabledesign.header-row", Value::Null).expect("header row on");
    run(
        &mut ed,
        "tabledesign.banded-columns",
        json!({ "value": "on" }),
    )
    .expect("bands on");
    run(
        &mut ed,
        "tabledesign.banded-columns",
        json!({ "value": "on" }),
    )
    .expect("still on");
    run(&mut ed, "tabledesign.total-row", json!({ "value": true })).expect("total on");
    run(&mut ed, "tabledesign.total-row", Value::Null).expect("total toggled off");
    assert_eq!(
        state(&ed, &id).0,
        [true, false, false, false, false, true],
        "header row and banded columns"
    );
    let pr = tbl_pr(&ed.save().expect("save"));
    assert!(
        pr.contains(r#"firstRow="1""#) && pr.contains(r#"bandCol="1""#),
        "{pr}"
    );
    assert!(!pr.contains("lastRow") && !pr.contains("bandRow"), "{pr}");
    // One undo takes back the last toggle only.
    run(&mut ed, "edit.undo", Value::Null).expect("undo");
    assert!(state(&ed, &id).0[1], "total row back on");
    // Refused: a value that is not on or off, and no table selected.
    assert!(run(
        &mut ed,
        "tabledesign.header-row",
        json!({ "value": "maybe" })
    )
    .is_err());
    ed.select_elements(Vec::<String>::new());
    assert!(run(&mut ed, "tabledesign.header-row", Value::Null)
        .unwrap_err()
        .contains("table"));
}

#[test]
fn catches_table_style_gallery_not_saving_the_style_or_accepting_unknown_names() {
    // Catches: the gallery's name not reaching a:tableStyleId as the built-in GUID, an unknown name written to the
    // file, Clear Table not taking No Style, No Grid, or the chrome not naming the style back.
    let (mut ed, id) = open();
    run(
        &mut ed,
        "tabledesign.style",
        json!({ "value": "Medium Style 2 - Accent 1" }),
    )
    .expect("style");
    assert_eq!(state(&ed, &id).1, "Medium Style 2 - Accent 1");
    let pr = tbl_pr(&ed.save().expect("save"));
    assert!(
        pr.contains("<a:tableStyleId>{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}</a:tableStyleId>"),
        "{pr}"
    );
    // The saved deck opens with the style and its options intact.
    let mut again = PptxEditor::open(&ed.save().expect("save")).expect("reopen");
    let el = again.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == "table")
        .expect("table")
        .id
        .clone();
    again.select_elements([el.clone()]);
    assert_eq!(state(&again, &el).1, "Medium Style 2 - Accent 1");

    let err = run(
        &mut ed,
        "tabledesign.style",
        json!({ "value": "Fancy Style" }),
    )
    .unwrap_err();
    assert!(err.contains("table style"), "{err}");
    assert_eq!(
        state(&ed, &id).1,
        "Medium Style 2 - Accent 1",
        "refusal changes nothing"
    );

    run(&mut ed, "tabledesign.style", json!({ "value": "clear" })).expect("clear");
    assert_eq!(state(&ed, &id).1, "No Style, No Grid");
    let pr = tbl_pr(&ed.save().expect("save"));
    assert_eq!(pr.matches("<a:tableStyleId>").count(), 1, "{pr}");
    assert!(
        pr.contains("{2D5ABB26-0587-4C30-8999-92F81FD0307C}"),
        "{pr}"
    );
}
