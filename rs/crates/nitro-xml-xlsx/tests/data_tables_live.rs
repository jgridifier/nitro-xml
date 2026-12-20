// SPDX-License-Identifier: MIT
//! Excel What-If data tables ({=TABLE()} grids) calculate, follow edits, survive row inserts and undo, and are
//! saved back as data tables (#1451). The DCF test model has a two-input table (Sensitivity!C4:G8, price by
//! growth and WACC) next to the same grid written as formulas (C13:G17), and a one-input column table
//! (J5:J9, exit price by exit multiple) next to its formula twin (K5:K9).
mod common;

use std::time::Duration;

use common::part;

use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget, WarmProgress};
use nitro_xml_xlsx::model::DumpCellValue;
use serde_json::json;

const DCF: &[u8] = include_bytes!("../../../../fixtures/product-test/xlsx/dcf.xlsx");
const SENS: usize = 2;

fn open(bytes: &[u8]) -> EditorSession {
    let mut s = EditorSession::open(bytes).expect("open");
    while matches!(
        s.warm_calc(Duration::from_millis(50)),
        WarmProgress::Working(_)
    ) {}
    s
}

fn num(s: &EditorSession, row: u32, col: u32) -> f64 {
    let cell = s.host().sheets[SENS]
        .cells
        .iter()
        .find(|c| c.row == row && c.col == col)
        .unwrap_or_else(|| panic!("Sensitivity cell {row},{col} missing"));
    match &cell.value {
        DumpCellValue::Number(n) => *n,
        DumpCellValue::NumberRaw(t) => t.parse().expect("number"),
        other => panic!("Sensitivity cell {row},{col} = {other:?}"),
    }
}

/// Every table cell equals its formula twin; `shift` rows are inserted above both blocks.
fn assert_tables_match_formulas(s: &EditorSession, shift: u32, what: &str) {
    for r in 0..5 {
        for c in 2..7 {
            let (table, formula) = (num(s, 3 + shift + r, c), num(s, 12 + shift + r, c));
            assert!(
                (table - formula).abs() < 1e-9,
                "{what}: two-input table R{}C{c} = {table}, formula grid = {formula}",
                3 + shift + r
            );
        }
        let (table, formula) = (num(s, 4 + shift + r, 9), num(s, 4 + shift + r, 10));
        assert!(
            (table - formula).abs() < 1e-9,
            "{what}: one-input table row {} = {table}, formula = {formula}",
            4 + shift + r
        );
    }
}

fn sheet_xml(xlsx: &[u8]) -> String {
    part(xlsx, "xl/worksheets/sheet3.xml")
}

#[test]
fn catches_data_table_left_blank_or_stale_after_an_input_edit() {
    // Catches: TABLE() grids were never calculated (blank in a file without cached values, stale after any edit), so a
    // banker's price-by-WACC-and-growth sensitivity showed numbers from before the revenue change.
    let mut s = open(DCF);
    assert_tables_match_formulas(&s, 0, "open");
    let before = num(&s, 5, 4);
    s.apply_raw(
        "setCellInput",
        json!({"sheet": 1, "row": 3, "col": 2, "text": "5000"}),
    )
    .expect("revenue");
    assert_ne!(num(&s, 5, 4), before, "the table did not move with revenue");
    assert_tables_match_formulas(&s, 0, "revenue edit");
    // The one-input table's own input (exit multiple used, B23) must be back at its value after the table runs.
    s.apply_raw(
        "setCellInput",
        json!({"sheet": SENS, "row": 22, "col": 1, "text": "12"}),
    )
    .expect("exit multiple");
    assert_tables_match_formulas(&s, 0, "exit multiple edit");
    assert!(
        (num(&s, 3, 9) - num(&s, 7, 9)).abs() < 1e-9,
        "J4 (the exit price at the model's 12x) must equal the table's 12x row: input not restored"
    );
}

#[test]
fn catches_data_table_dropped_on_save_and_lost_on_row_insert() {
    // Catches: saving after an edit wrote the table's master cell as `<c r="C4"/>` (the What-If table was deleted
    // from the file), and inserting rows above it left the table at its old address with stale input cells.
    let mut s = open(DCF);
    s.apply_raw("insertRows", json!({"sheet": SENS, "at": 0, "count": 1}))
        .expect("insert row");
    s.apply_raw(
        "setCellInput",
        json!({"sheet": SENS, "row": 21, "col": 1, "text": "9%"}),
    )
    .expect("WACC used");
    assert_tables_match_formulas(&s, 1, "after inserting a row above");
    let saved = s.save_settled(DCF).expect("save");
    let xml = sheet_xml(&saved);
    assert!(
        xml.contains(r#"<f t="dataTable" ref="C5:G9" dt2D="1" dtr="1" r1="B21" r2="B22"/>"#),
        "two-input table not saved at its shifted place"
    );
    assert!(
        xml.contains(r#"<f t="dataTable" ref="J6:J10" dt2D="0" dtr="0" r1="B24"/>"#),
        "one-input table not saved at its shifted place"
    );
    let again = open(&saved);
    assert_tables_match_formulas(&again, 1, "reopened");

    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(SENS as u32, 0, 0))
        .expect("undo WACC");
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(SENS as u32, 0, 0))
        .expect("undo insert");
    assert_tables_match_formulas(&s, 0, "undo");
    let xml = sheet_xml(&s.save_settled(DCF).expect("save"));
    assert!(xml.contains(r#"ref="C4:G8" dt2D="1" dtr="1" r1="B20" r2="B21""#));
}
