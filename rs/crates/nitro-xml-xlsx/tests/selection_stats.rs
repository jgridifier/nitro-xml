// SPDX-License-Identifier: MIT
//! The status bar's numbers for a selection, and columns that widen for a format, a result or a table header.

use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::selection_stats::selection_stats;
use serde_json::{json, Value};

fn open() -> EditorSession {
    EditorSession::open(include_bytes!("../../../../demo/samples/sample.xlsx")).expect("open")
}

/// Types `text` at (`row`, `col`), well to the right of the sample's own data.
fn put(s: &mut EditorSession, row: u32, col: u32, text: &str) {
    s.apply_raw(
        "setCellInput",
        json!({"sheet": 0, "row": row, "col": col, "text": text, "typed": true}),
    )
    .expect("type");
}

fn format(s: &mut EditorSession, range: &str, code: &str) {
    s.apply_raw(
        "applyStyle",
        json!({"sheet": 0, "range": range, "patch": {"numFmt": code}}),
    )
    .expect("format");
}

fn stats(s: &EditorSession, refs: &str) -> Value {
    let host = s.host();
    selection_stats(&host.workbook, &host.sheets[0], refs)
        .expect("range")
        .unwrap_or(Value::Null)
}

fn width(s: &EditorSession, col: u32) -> Option<f64> {
    s.host().sheets[0]
        .columns
        .iter()
        .find(|c| c.min <= col && col <= c.max)
        .and_then(|c| c.width)
}

#[test]
fn sums_come_from_the_values_not_the_text_shown() {
    // Catches: a negative shown as `($500.00)` counted as 500, 15% counted as 15, and cents lost to a rounded format.
    let mut s = open();
    put(&mut s, 0, 30, "-500");
    put(&mut s, 1, 30, "300.004");
    put(&mut s, 2, 30, "0.004");
    format(&mut s, "AE1:AE3", "$#,##0.00_);($#,##0.00)");
    let told = stats(&s, "AE1:AE3");
    assert_eq!(told["sum"], "($199.99)");
    assert_eq!(told["minimum"], "($500.00)");
    assert_eq!(told["count"], "3");
    put(&mut s, 0, 31, "0.15");
    put(&mut s, 1, 31, "0.2");
    format(&mut s, "AF1:AF2", "0%");
    assert_eq!(stats(&s, "AF1:AF2")["sum"], "35%");
    assert_eq!(stats(&s, "AF1:AF2")["average"], "18%");
}

#[test]
fn hidden_rows_errors_text_and_several_ranges_count_as_in_excel() {
    // Catches: filtered-out rows added to the sum, a sum shown over an error, a header's format used for the numbers,
    // whole columns showing nothing, and a second range ignored.
    let mut s = open();
    for (row, text) in ["Total", "10", "20", "40"].iter().enumerate() {
        put(&mut s, row as u32, 30, text);
    }
    format(&mut s, "AE2:AE4", "0.0");
    let told = stats(&s, "AE:AE");
    assert_eq!(
        (&told["sum"], &told["count"]),
        (&json!("70.0"), &json!("4"))
    );
    assert_eq!(told["numerical-count"], "3");
    s.apply_raw(
        "setHidden",
        json!({"sheet": 0, "axis": "row", "indices": [2], "hidden": true}),
    )
    .expect("hide");
    assert_eq!(stats(&s, "AE1:AE4")["sum"], "50.0");
    assert_eq!(stats(&s, "AE2:AE2,AE4:AE4")["sum"], "50.0");
    put(&mut s, 4, 30, "=1/0");
    let told = stats(&s, "AE1:AE5");
    assert_eq!((&told["count"], &told["sum"]), (&json!("4"), &Value::Null));
    assert_eq!(stats(&s, "AE1:AE1"), Value::Null, "one cell shows nothing");
}

#[test]
fn a_format_widens_the_columns_of_formulas_too() {
    // Catches: currency on calculated cells leaving `########` where typed numbers get a wider column.
    let mut s = open();
    put(&mut s, 0, 30, "=1000000*12.5");
    assert_eq!(width(&s, 30), None, "General results do not widen");
    format(&mut s, "AE1", "$#,##0.00_);($#,##0.00)");
    assert!(width(&s, 30).expect("widened") > 12.0);
}

#[test]
fn a_typed_formula_widens_for_its_result_in_the_same_undo_step() {
    // Catches: a formula whose formatted result does not fit showing `########`, and the widening being an undo step of
    // its own or lost by redo.
    let mut s = open();
    format(&mut s, "AE1", "$#,##0.00_);($#,##0.00)");
    put(&mut s, 0, 30, "=1000000*12.5");
    let wide = width(&s, 30).expect("widened");
    assert!(wide > 12.0);
    let at = SelectionTarget::cell(0, 0, 30);
    s.dispatch_chrome("edit.undo", &at).expect("undo");
    assert_eq!(width(&s, 30), None);
    assert!(s.host().sheets[0]
        .find_cell_pos(0, 30)
        .is_none_or(|p| s.host().sheets[0].cells[p].formula.is_none()));
    s.dispatch_chrome("edit.redo", &at).expect("redo");
    assert_eq!(width(&s, 30), Some(wide));
}

#[test]
fn a_new_table_makes_room_for_its_header_names() {
    // Catches: header names cut off by the filter buttons Create Table adds.
    let mut s = open();
    put(&mut s, 0, 30, "Revenue");
    put(&mut s, 0, 31, "Q1");
    put(&mut s, 1, 30, "5");
    put(&mut s, 1, 31, "6");
    s.apply_raw(
        "createTable",
        json!({"sheet": 0, "range": "AE1:AF2", "headers": true}),
    )
    .expect("table");
    assert!(width(&s, 30).expect("widened") > 9.0);
    assert_eq!(width(&s, 31), None, "a short name fits as it is");
}

#[test]
fn the_filter_menu_knows_a_column_of_dates_from_one_of_numbers() {
    // Catches: a date column offered "Sort Smallest to Largest", or a number column "Sort Oldest to Newest".
    let mut s = open();
    for (row, (a, b)) in [("Day", "Sales"), ("2026-01-05", "5"), ("2026-02-05", "7")]
        .iter()
        .enumerate()
    {
        put(&mut s, row as u32, 30, a);
        put(&mut s, row as u32, 31, b);
    }
    s.apply_raw(
        "createTable",
        json!({"sheet": 0, "range": "AE1:AF3", "headers": true}),
    )
    .expect("table");
    let host = s.host();
    let sheet = &host.sheets[0];
    let af = sheet.tables[0].filter_model().expect("filter");
    let menu = |col| {
        nitro_xml_xlsx::edit::filter::autofilter_menu_json_on(
            &af,
            &host.workbook,
            sheet,
            0,
            None,
            col,
        )
        .expect("menu")
    };
    assert_eq!(menu(0)["dates"], true);
    assert_eq!(menu(1)["dates"], false);
    assert_eq!(menu(1)["numeric"], true);
}
