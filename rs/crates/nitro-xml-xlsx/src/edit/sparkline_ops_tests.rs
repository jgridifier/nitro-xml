// SPDX-License-Identifier: MIT
use super::*;
use crate::editor::{EditorSession, SelectionTarget};

const FIXTURE: &[u8] =
    include_bytes!("../../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");
const WITH_SPARKLINES: &[u8] =
    include_bytes!("../../../../../fixtures/upstream/xlsx/8b581ee14978_excel-sparklines.xlsx");

/// A sheet with B2:D4 filled.
fn sheet() -> (EditorSession, u32) {
    let mut s = EditorSession::open(FIXTURE).unwrap();
    s.apply_raw("addSheet", json!({ "name": "My data" }))
        .unwrap();
    let sheet = s.host().sheets.len() as u32 - 1;
    let rows = json!([["1", "3", "2"], ["4", "-1", "6"], ["2", "2", "9"]]);
    s.apply_raw(
        "setCellBlock",
        json!({ "sheet": sheet, "row": 1, "col": 1, "rows": rows }),
    )
    .unwrap();
    (s, sheet)
}

fn insert_args(sheet: u32, kind: &str, data: &str, location: &str) -> Value {
    json!({ "sheet": sheet, "kind": kind, "data": data, "location": location })
}

/// `host=formula` of every sparkline of the sheet.
fn lines(s: &EditorSession, sheet: u32) -> Vec<String> {
    s.host().sheets[sheet as usize]
        .sparkline_groups
        .iter()
        .flat_map(|g| &g.sparklines)
        .map(|l| {
            format!(
                "{}={}",
                format_range(&l.host),
                l.formula.as_deref().unwrap_or("")
            )
        })
        .collect()
}

fn undo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .unwrap();
}

#[test]
fn catches_sparklines_that_read_the_wrong_cells_or_are_lost_by_a_save() {
    // Catches: one sparkline per row reading columns, groups missing from the saved file, and Undo that leaves them.
    let (mut s, sheet) = sheet();
    s.apply_raw(
        "insertSparklines",
        insert_args(sheet, "column", "B2:D4", "E2:E4"),
    )
    .unwrap();
    let want = [
        "E2='My data'!B2:D2",
        "E3='My data'!B3:D3",
        "E4='My data'!B4:D4",
    ];
    assert_eq!(lines(&s, sheet), want);
    let args = json!({ "sheet": sheet, "row": 2, "col": 4, "kind": "line", "markers": true, "negative": true, "color": "#C00000", "sameScale": true });
    s.apply_raw("setSparklines", args).unwrap();
    let saved = s.save(FIXTURE).unwrap();
    let again = EditorSession::open(&saved).unwrap();
    assert_eq!(lines(&again, sheet), want);
    assert_eq!(
        again.host().sheets[sheet as usize].sparkline_groups,
        s.host().sheets[sheet as usize].sparkline_groups
    );
    let state = state_at(&again.host().sheets[sheet as usize], 3, 4).unwrap();
    assert_eq!(
        (&state["kind"], &state["markers"], &state["sameScale"]),
        (&json!("line"), &json!(true), &json!(true))
    );
    undo(&mut s);
    assert_eq!(
        state_at(&s.host().sheets[sheet as usize], 3, 4).unwrap()["kind"],
        "column"
    );
    undo(&mut s);
    assert!(lines(&s, sheet).is_empty());
}

#[test]
fn catches_a_range_that_does_not_fit_and_columns_read_as_rows() {
    // Catches: sparklines made over a mismatched location, and a row of cells under the data reading its rows.
    let (mut s, sheet) = sheet();
    for (data, location) in [
        ("B2:D4", "E2:E3"),
        ("B2:D4", "E2"),
        ("B2:D4", "E2:F4"),
        ("nonsense", "E2"),
        ("Gone!A1:A3", "E2"),
        ("B2:D2", "Sheet1!E2"),
    ] {
        let r = s.apply_raw(
            "insertSparklines",
            insert_args(sheet, "line", data, location),
        );
        assert!(
            r.is_err_and(|e| e.to_string().contains("sparkline_")),
            "{data} {location}"
        );
    }
    s.apply_raw(
        "insertSparklines",
        insert_args(sheet, "winloss", "B2:D4", "B6:D6"),
    )
    .unwrap();
    assert_eq!(lines(&s, sheet)[1], "C6='My data'!C2:C4");
    // A second sparkline in a cell takes the first one's place.
    s.apply_raw(
        "insertSparklines",
        insert_args(sheet, "line", "B2:D2", "C6"),
    )
    .unwrap();
    assert_eq!(
        lines(&s, sheet),
        [
            "B6='My data'!B2:B4",
            "D6='My data'!D2:D4",
            "C6='My data'!B2:D2"
        ]
    );
}

#[test]
fn catches_sparklines_left_behind_by_the_cells_they_belong_to() {
    // Catches: inserted rows, a cut and paste, a renamed or copied sheet after which a sparkline shows other cells or
    // sits in the wrong one, in the editor or in the saved file.
    let (mut s, sheet) = sheet();
    s.apply_raw(
        "insertSparklines",
        insert_args(sheet, "line", "B2:D4", "E2:E4"),
    )
    .unwrap();
    s.apply_raw("insertRows", json!({ "sheet": sheet, "at": 2, "count": 2 }))
        .unwrap();
    assert_eq!(
        lines(&s, sheet),
        [
            "E2='My data'!B2:D2",
            "E5='My data'!B5:D5",
            "E6='My data'!B6:D6"
        ]
    );
    s.host_mut().load_carried(FIXTURE).unwrap();
    s.apply_raw(
        "moveCells",
        json!({ "sheet": sheet, "range": "B6:E6", "row": 9, "col": 1 }),
    )
    .unwrap();
    s.apply_raw("renameSheet", json!({ "index": sheet, "name": "Plan" }))
        .unwrap();
    let want = ["E2=Plan!B2:D2", "E5=Plan!B5:D5", "E10=Plan!B10:D10"];
    assert_eq!(lines(&s, sheet), want);
    s.apply_raw("duplicateSheet", json!({ "index": sheet }))
        .unwrap();
    let again = EditorSession::open(&s.save(FIXTURE).unwrap()).unwrap();
    assert_eq!(lines(&again, sheet), want);
    assert_eq!(lines(&again, sheet + 1)[0], "E2='Plan (2)'!B2:D2");
    for _ in 0..4 {
        undo(&mut s);
    }
    assert_eq!(lines(&s, sheet)[2], "E4='My data'!B4:D4");
    s.apply_raw("deleteRows", json!({ "sheet": sheet, "at": 1, "count": 1 }))
        .unwrap();
    assert_eq!(
        lines(&s, sheet),
        ["E2='My data'!B2:D2", "E3='My data'!B3:D3"]
    );
}

#[test]
fn catches_a_files_own_sparklines_changed_by_an_edit_elsewhere() {
    // Catches: groups of an opened file that lose a setting when they are written back, or its other extensions going.
    let mut s = EditorSession::open(WITH_SPARKLINES).unwrap();
    let index = s
        .host()
        .sheets
        .iter()
        .position(|sh| !sh.sparkline_groups.is_empty())
        .unwrap();
    let groups = s.host().sheets[index].sparkline_groups.clone();
    let snap = to_snap(&s.host().sheets[index]);
    assert_eq!(from_snap(&snap).unwrap(), groups);
    let first = groups[0].sparklines[0].host.start;
    let args = json!({ "sheet": index, "row": first.row, "col": first.col, "low": !groups[0].low });
    s.apply_raw("setSparklines", args).unwrap();
    let again = EditorSession::open(&s.save(WITH_SPARKLINES).unwrap()).unwrap();
    let saved = &again.host().sheets[index].sparkline_groups;
    assert_eq!(saved.len(), groups.len());
    assert_eq!(saved[1..], groups[1..]);
    assert_eq!(saved[0].low, !groups[0].low);
    let other = "<extLst><ext uri=\"{X}\"><x14:conditionalFormattings/></ext><ext uri=\"{Y}\"><x14:sparklineGroups/></ext></extLst>";
    let kept = without_sparklines(other).unwrap();
    assert_eq!(
        kept,
        "<extLst><ext uri=\"{X}\"><x14:conditionalFormattings/></ext></extLst>"
    );
    let both = with_sparklines(Some(&kept), &groups).unwrap();
    assert!(
        both.contains("conditionalFormattings")
            && both.ends_with("</x14:sparklineGroups></ext></extLst>")
    );
}

#[test]
fn catches_clear_that_takes_too_much_or_too_little() {
    // Catches: Clear Selected Sparklines taking the whole group, and Clear Selected Sparkline Groups leaving some of it.
    let (mut s, sheet) = sheet();
    s.apply_raw(
        "insertSparklines",
        insert_args(sheet, "line", "B2:D4", "E2:E4"),
    )
    .unwrap();
    s.apply_raw(
        "clearSparklines",
        json!({ "sheet": sheet, "range": "E3:E3" }),
    )
    .unwrap();
    assert_eq!(lines(&s, sheet).len(), 2);
    s.apply_raw(
        "clearSparklines",
        json!({ "sheet": sheet, "range": "E2:E2", "group": true }),
    )
    .unwrap();
    assert!(lines(&s, sheet).is_empty());
    let again = EditorSession::open(&s.save(FIXTURE).unwrap()).unwrap();
    assert!(lines(&again, sheet).is_empty());
}

#[test]
fn sparklines_go_along_with_the_fill_handle_and_a_paste() {
    // Catches: a sparkline dragged down copying nothing, every copy reading the first row's numbers, a second undo step, a
    // copy that is not in the group (so restyling one leaves the others), or an old sparkline left under a new one.
    let (mut s, sheet) = sheet();
    s.apply_raw(
        "insertSparklines",
        insert_args(sheet, "line", "B2:D2", "E2"),
    )
    .unwrap();
    s.apply_raw(
        "insertSparklines",
        insert_args(sheet, "column", "B4:D4", "E4"),
    )
    .unwrap();
    let before = lines(&s, sheet);
    let fill =
        json!({ "sheet": sheet, "range": "E2", "direction": "down", "mode": "copy", "count": 2 });
    s.apply_raw("fillRange", fill).unwrap();
    let filled = [
        "E2='My data'!B2:D2",
        "E3='My data'!B3:D3",
        "E4='My data'!B4:D4",
    ];
    assert_eq!(lines(&s, sheet), filled);
    assert_eq!(s.host().sheets[sheet as usize].sparkline_groups.len(), 1);
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(sheet, 0, 0))
        .unwrap();
    assert_eq!(lines(&s, sheet), before);
    s.dispatch_chrome("edit.redo", &SelectionTarget::cell(sheet, 0, 0))
        .unwrap();
    assert_eq!(lines(&s, sheet), filled);

    // Copied two columns to the right and one row down, on this sheet.
    let clip = crate::edit::paste_cells::capture_clip(
        s.host(),
        sheet,
        &parse_range("E2:E3").unwrap(),
        1000,
    )
    .unwrap()
    .expect("a small copy");
    let paste = json!({ "sheet": sheet, "row": 2, "col": 6, "mode": "all", "clip": clip });
    s.apply_raw("pasteCells", paste).unwrap();
    assert_eq!(
        lines(&s, sheet)[3..],
        ["G3='My data'!D3:F3", "G4='My data'!D4:F4"]
    );
    let saved = s.save(FIXTURE).unwrap();
    let again = EditorSession::open(&saved).unwrap();
    assert_eq!(lines(&again, sheet), lines(&s, sheet));
}

#[test]
fn catches_edit_data_that_loses_the_look_or_the_other_sparklines() {
    // Catches: Edit Data that starts with the wrong ranges, forgets the group's look, or changes the whole group when it
    // is no longer one block.
    let (mut s, sheet) = sheet();
    let at = |s: &EditorSession, row: u32, col: u32| {
        state_at(&s.host().sheets[sheet as usize], row, col).unwrap()
    };
    s.apply_raw(
        "insertSparklines",
        insert_args(sheet, "column", "B2:D4", "E2:E4"),
    )
    .unwrap();
    let set = |more: Value| {
        let mut args = json!({ "sheet": sheet, "row": 2, "col": 4 });
        (args.as_object_mut().unwrap()).extend(more.as_object().unwrap().clone());
        args
    };
    s.apply_raw("setSparklines", set(json!({ "high": true })))
        .unwrap();
    let now = at(&s, 2, 4);
    assert_eq!(
        (&now["data"], &now["location"], &now["one"]),
        (&json!("'My data'!B2:D4"), &json!("E2:E4"), &json!(false))
    );
    let wrong = set(json!({ "data": "B2:C3" }));
    assert!(s.apply_raw("setSparklines", wrong).is_err());
    s.apply_raw(
        "setSparklines",
        set(json!({ "data": "B2:C3", "location": "F2:F3" })),
    )
    .unwrap();
    let want = ["F2='My data'!B2:C2", "F3='My data'!B3:C3"];
    assert_eq!(lines(&s, sheet), want);
    assert_eq!(
        (&at(&s, 1, 5)["high"], &at(&s, 1, 5)["kind"]),
        (&json!(true), &json!("column"))
    );
    undo(&mut s);
    assert_eq!(lines(&s, sheet).len(), 3);
    // A row put between them: each is changed by itself.
    s.apply_raw("insertRows", json!({ "sheet": sheet, "at": 2, "count": 1 }))
        .unwrap();
    let now = at(&s, 3, 4);
    assert_eq!(
        (&now["data"], &now["location"], &now["one"]),
        (&json!("'My data'!B4:D4"), &json!("E4"), &json!(true))
    );
    let args = json!({ "sheet": sheet, "row": 3, "col": 4, "data": "B4:C4", "location": "E4", "one": true });
    s.apply_raw("setSparklines", args).unwrap();
    let mut left = lines(&s, sheet);
    left.sort();
    assert_eq!(
        left,
        [
            "E2='My data'!B2:D2",
            "E4='My data'!B4:C4",
            "E5='My data'!B5:D5"
        ]
    );
    assert_eq!(s.host().sheets[sheet as usize].sparkline_groups.len(), 1);
}
