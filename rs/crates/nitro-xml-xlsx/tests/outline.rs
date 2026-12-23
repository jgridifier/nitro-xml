// SPDX-License-Identifier: MIT
//! Data > Group, Ungroup, Show and Hide Detail (#1466): nested groups, one undo step each, saved the way Excel reads them.
mod common;

use common::part;
use nitro_xml_xlsx::edit::outline::{groups, Axis};
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::DumpCellValue;
use serde_json::{json, Value};

const FIXTURE: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");

fn session() -> EditorSession {
    EditorSession::open(FIXTURE).expect("open")
}

fn outline(s: &mut EditorSession, args: Value) {
    let mut all = json!({"sheet": 0, "axis": "row"});
    for (k, v) in args.as_object().expect("object") {
        all[k] = v.clone();
    }
    s.apply_raw("setOutline", all).expect("setOutline");
}

fn hidden(s: &EditorSession) -> Vec<u32> {
    let mut rows: Vec<u32> = s.host().sheets[0]
        .row_info
        .iter()
        .filter(|(_, i)| i.hidden == Some(true))
        .map(|(r, _)| *r)
        .collect();
    rows.sort_unstable();
    rows
}

/// `(level, from, to, summary, collapsed)` of every group.
fn list(s: &EditorSession, axis: Axis) -> Vec<(u8, u32, u32, Option<u32>, bool)> {
    groups(&s.host().sheets[0], axis)
        .iter()
        .map(|g| (g.level, g.from, g.to, g.summary, g.collapsed))
        .collect()
}

fn undo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .expect("undo");
}

#[test]
fn catches_nested_groups_opening_or_closing_the_wrong_rows() {
    // Catches: opening an outer group also opening an inner one that was closed on its own, a level button hiding the
    // wrong depth, ungrouping a closed group leaving its rows hidden for good, or an undo that keeps rows hidden.
    let mut s = session();
    outline(&mut s, json!({"action": "group", "from": 10, "to": 20}));
    outline(&mut s, json!({"action": "group", "from": 12, "to": 14}));
    assert_eq!(
        list(&s, Axis::Row),
        [(1, 10, 20, Some(21), false), (2, 12, 14, Some(15), false)]
    );
    outline(&mut s, json!({"action": "collapse", "from": 13, "to": 13}));
    assert_eq!(hidden(&s), [12, 13, 14], "the innermost group closes");
    outline(&mut s, json!({"action": "collapse", "from": 10, "to": 10}));
    assert_eq!(hidden(&s), (10..=20).collect::<Vec<_>>());
    outline(&mut s, json!({"action": "expand", "from": 21, "to": 21}));
    assert_eq!(hidden(&s), [12, 13, 14], "the inner group stays closed");
    outline(&mut s, json!({"action": "level", "level": 1}));
    assert_eq!(hidden(&s).len(), 11);
    outline(&mut s, json!({"action": "level", "level": 2}));
    assert_eq!(hidden(&s), [12, 13, 14]);
    outline(&mut s, json!({"action": "level", "level": 3}));
    assert_eq!(hidden(&s), [0u32; 0]);
    undo(&mut s);
    assert_eq!(hidden(&s), [12, 13, 14]);
    outline(&mut s, json!({"action": "ungroup", "from": 12, "to": 14}));
    assert_eq!(hidden(&s), [0u32; 0], "ungrouped rows show again");
    assert_eq!(list(&s, Axis::Row), [(1, 10, 20, Some(21), false)]);
    let none = s.apply_raw(
        "setOutline",
        json!({"sheet": 0, "axis": "row", "action": "ungroup", "from": 40, "to": 41}),
    );
    assert!(none.is_err(), "nothing to ungroup is said, not ignored");
}

#[test]
fn catches_group_commands_acting_on_the_wrong_axis_or_not_saved() {
    // Catches: Group on whole columns grouping a million rows, Hide Detail on a column group doing nothing, SUBTOTAL(109)
    // still counting hidden detail, and a save that drops the level, the hidden flag or the closed mark.
    let mut s = session();
    for (r, text) in ["1", "2", "4", "=SUBTOTAL(109,AA1:AA3)"].iter().enumerate() {
        s.apply_raw(
            "setCellInput",
            json!({"sheet": 0, "row": r, "col": 26, "text": text}),
        )
        .expect("seed");
    }
    let sum = |s: &EditorSession| {
        let ws = &s.host().sheets[0];
        match &ws.cells[ws.find_cell_pos(3, 26).expect("sum")].value {
            DumpCellValue::Number(n) => *n,
            other => panic!("{other:?}"),
        }
    };
    let mut rows = SelectionTarget::cell(0, 1, 26);
    rows.range = "AA2:AA3".into();
    s.dispatch_chrome("data.group", &rows).expect("group rows");
    s.dispatch_chrome("data.hide-detail", &rows).expect("hide");
    assert_eq!(hidden(&s), [1, 2]);
    assert_eq!(sum(&s), 1.0);
    let mut cols = SelectionTarget::cell(0, 0, 2);
    cols.range = "C1:E1048576".into();
    s.dispatch_chrome("data.group", &cols)
        .expect("group columns");
    let inside = SelectionTarget::cell(0, 30, 3);
    s.dispatch_chrome("data.hide-detail", &inside)
        .expect("hide");
    assert_eq!(list(&s, Axis::Col), [(1, 2, 4, Some(5), true)]);

    let saved = s.save_settled(FIXTURE).expect("save");
    let xml = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(
        xml.contains("outlineLevelRow=\"1\"") && xml.contains("outlineLevelCol=\"1\""),
        "sheetFormatPr says how deep the outline is"
    );
    let row = |n: u32| {
        let at = xml.find(&format!("<row r=\"{n}\"")).expect("row");
        xml[at..].split('>').next().expect("tag").to_owned()
    };
    assert!(row(2).contains("outlineLevel=\"1\"") && row(2).contains("hidden=\"1\""));
    assert!(row(4).contains("collapsed=\"1\""), "{}", row(4));
    let mut s = EditorSession::open(&saved).expect("reopen");
    assert_eq!(list(&s, Axis::Row), [(1, 1, 2, Some(3), true)]);
    assert_eq!(list(&s, Axis::Col), [(1, 2, 4, Some(5), true)]);
    s.dispatch_chrome("data.show-detail", &SelectionTarget::cell(0, 3, 26))
        .expect("show from the summary row");
    assert_eq!(sum(&s), 7.0);
    s.dispatch_chrome("data.clear-outline", &inside)
        .expect("clear");
    assert!(list(&s, Axis::Row).is_empty() && list(&s, Axis::Col).is_empty());
    assert!(
        s.host().sheets[0]
            .columns
            .iter()
            .all(|c| c.hidden != Some(true) && c.collapsed != Some(true)),
        "cleared columns show again"
    );
}
