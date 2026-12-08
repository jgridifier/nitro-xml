// SPDX-License-Identifier: MIT
//! Find & Replace through the editor session: Replace All is one undo step, Values and Formulas modes
//! edit different text, and the result survives save and reopen.
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::find::{find_cells, FindScope, FindSpec, LookIn};
use nitro_xml_xlsx::view::sheets_ref::AllSheetsRef;
use serde_json::json;

const FIXTURE: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");

fn put(s: &mut EditorSession, row: u32, col: u32, text: &str) {
    s.apply_raw(
        "setCellInput",
        json!({"sheet": 0, "row": row, "col": col, "text": text}),
    )
    .unwrap();
}

fn spec(q: &str, look_in: LookIn) -> FindSpec {
    FindSpec {
        query: q.into(),
        scope: FindScope::Workbook,
        look_in,
        by_columns: false,
        match_case: false,
        match_entire: false,
    }
}

fn session() -> EditorSession {
    let mut s = EditorSession::open(FIXTURE).unwrap();
    put(&mut s, 40, 0, "apple pie");
    put(&mut s, 40, 1, "Apple");
    put(&mut s, 41, 0, "1");
    put(&mut s, 41, 1, "=A42+1");
    put(&mut s, 42, 0, "=\"apple\"&\"x\"");
    s
}

fn input(s: &EditorSession, r: u32, c: u32) -> String {
    s.input_text(0, r, c)
}

#[test]
fn replace_all_is_one_undo_step_and_undo_restores_every_cell() {
    // Catches: Replace All writing cell by cell (many Ctrl+Z presses) or Undo leaving some cells replaced.
    let mut s = session();
    let r = s
        .replace_matches(&spec("apple", LookIn::Values), "pear", None)
        .unwrap();
    assert_eq!(r.replacements, 2);
    assert_eq!(r.skipped_formulas, 1, "the formula's shown value matched");
    assert_eq!(input(&s, 40, 0), "pear pie");
    assert_eq!(input(&s, 40, 1), "pear");
    let t = SelectionTarget {
        sheet: 0,
        row: 40,
        col: 0,
        range: "A41".into(),
        top_left: (0, 0),
        extra_ranges: Vec::new(),
    };
    s.dispatch_chrome("edit.undo", &t).unwrap();
    assert_eq!(input(&s, 40, 0), "apple pie");
    assert_eq!(input(&s, 40, 1), "Apple");
    assert_eq!(
        input(&s, 41, 1),
        "=A42+1",
        "the one undo went no further back than the replace"
    );
}

#[test]
fn formulas_mode_edits_formula_text_and_values_mode_never_does() {
    // Catches: Replace in Values mode overwriting a formula with its result, or Formulas mode editing the shown value.
    let mut s = session();
    let nothing = s
        .replace_matches(&spec("A42", LookIn::Values), "B1", None)
        .unwrap();
    assert_eq!(nothing.replacements, 0);
    let r = s
        .replace_matches(&spec("A42", LookIn::Formulas), "A1", None)
        .unwrap();
    assert_eq!(r.replacements, 1);
    assert_eq!(input(&s, 41, 1), "=A1+1");
    let host = s.host();
    let hits = find_cells(
        &host.workbook,
        AllSheetsRef::Dense(&host.sheets),
        &spec("a1+1", LookIn::Formulas),
    );
    assert_eq!(hits.len(), 1);
    assert!(hits[0].is_formula);
}

#[test]
fn replacement_survives_save_and_reopen() {
    // Catches: a replaced cell shown in the grid but missing from the saved file.
    let mut s = session();
    s.replace_matches(&spec("apple", LookIn::Values), "pear", None)
        .unwrap();
    let saved = s.save(FIXTURE).unwrap();
    let again = EditorSession::open(&saved).unwrap();
    assert_eq!(input(&again, 40, 0), "pear pie");
    assert_eq!(input(&again, 40, 1), "pear");
}

#[test]
fn replace_one_touches_only_the_chosen_cell() {
    // Catches: Replace (single) replacing every match, like Replace All.
    let mut s = session();
    let r = s
        .replace_matches(&spec("apple", LookIn::Values), "pear", Some((0, 40, 1)))
        .unwrap();
    assert_eq!(r.replacements, 1);
    assert_eq!(input(&s, 40, 0), "apple pie");
    assert_eq!(input(&s, 40, 1), "pear");
}

#[test]
fn replace_cells_with_a_malformed_list_is_refused_and_changes_nothing() {
    // Catches: a cell entry missing sheet/row/col (or a missing `cells`) being snapshotted as R0C0 on sheet 0, so undo restores the wrong cells.
    let mut s = session();
    for args in [
        json!({}),
        json!({"cells": "A1"}),
        json!({"cells": [{"row": 40, "col": 0, "text": "x"}]}),
        json!({"cells": [{"sheet": 0, "row": "40", "col": 0, "text": "x"}]}),
        json!({"cells": [{"sheet": 0, "row": 40, "col": 0}]}),
    ] {
        assert!(s.apply_raw("replaceCells", args.clone()).is_err(), "{args}");
    }
    assert_eq!(
        input(&s, 0, 0),
        input(&session(), 0, 0),
        "R0C0 was not touched"
    );
    assert_eq!(input(&s, 40, 0), "apple pie");
}
