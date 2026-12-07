// SPDX-License-Identifier: MIT
//! Sort and AutoFilter (#577): behaviour the differential suites cannot see.

use nitro_xml_opc::opc::Package;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use serde_json::json;

const FIXTURE: &[u8] = include_bytes!("../../../../fixtures/generated/xlsx/cells_1k.xlsx");
const MERGES: &[u8] = include_bytes!("../../../../fixtures/generated/xlsx/cells_1k_merges.xlsx");

/// Column offset of the table the tests write, clear of the fixture's own cells (A:T).
const C0: u32 = 30;

fn session_with(rows: &[&[&str]]) -> EditorSession {
    let mut s = EditorSession::open(FIXTURE).expect("open");
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            s.apply_raw(
                "setCellInput",
                json!({ "sheet": 0, "row": 100 + r, "col": C0 as usize + c, "text": text }),
            )
            .expect("seed");
        }
    }
    s
}

fn at(s: &EditorSession, r: u32, c: u32) -> String {
    s.input_text(0, 100 + r, C0 + c)
}

fn col(s: &EditorSession, c: u32, rows: u32) -> Vec<String> {
    (0..rows).map(|r| at(s, r, c)).collect()
}

fn cursor(r: u32, c: u32) -> SelectionTarget {
    SelectionTarget::cell(0, 100 + r, C0 + c)
}

fn hidden(s: &EditorSession, r: u32) -> bool {
    s.host().sheets[0]
        .row_info
        .get(&(100 + r))
        .and_then(|i| i.hidden)
        == Some(true)
}

fn sheet_xml(bytes: &[u8]) -> String {
    let mut pkg = Package::open(bytes).expect("package");
    String::from_utf8(
        pkg.read("xl/worksheets/sheet1.xml")
            .expect("read")
            .expect("sheet1"),
    )
    .expect("utf8")
}

#[test]
fn sort_is_stable_multi_key_keeps_the_header_and_puts_blanks_last() {
    // Catches: ties reordering (unstable or case-split), a second key ignored, the header row
    // sorted into the data, or blanks coming first in a descending sort.
    let mut s = session_with(&[
        &["Name", "Qty"],
        &["b", "2"],
        &["A", "9"],
        &["", "1"],
        &["a", "3"],
        &["B", "1"],
    ]);
    // Name A to Z: "A"/"a" tie and "b"/"B" tie keep their file order; the blank row is last.
    s.dispatch_chrome("data.sort-asc", &cursor(1, 0)).unwrap();
    assert_eq!(col(&s, 0, 6), ["Name", "A", "a", "b", "B", ""]);
    assert_eq!(col(&s, 1, 6), ["Qty", "9", "3", "2", "1", "1"]);
    // Z to A reverses the order but the blank row is still last and ties still keep their order.
    s.dispatch_chrome("data.sort-desc", &cursor(1, 0)).unwrap();
    assert_eq!(col(&s, 0, 6), ["Name", "b", "B", "A", "a", ""]);
    // Two levels: Name A to Z, then Qty descending inside equal names.
    s.apply_raw(
        "sortRange",
        json!({ "sheet": 0, "row": 100, "col": C0, "header": true,
                "range": "AE101:AF106",
                "levels": [{ "col": C0, "ascending": true }, { "col": C0 + 1, "ascending": false }] }),
    )
    .unwrap();
    assert_eq!(col(&s, 0, 6), ["Name", "A", "a", "b", "B", ""]);
    assert_eq!(col(&s, 1, 6), ["Qty", "9", "3", "2", "1", "1"]);
    // With "no header" the first row is data and sorts with the rest.
    s.apply_raw(
        "sortRange",
        json!({ "sheet": 0, "row": 100, "col": C0 + 1, "header": false,
                "range": "AE101:AF106", "ascending": true }),
    )
    .unwrap();
    assert_eq!(col(&s, 1, 6), ["1", "1", "2", "3", "9", "Qty"]);
    // One undo step returns the previous order.
    s.dispatch_chrome("edit.undo", &cursor(0, 0)).unwrap();
    assert_eq!(col(&s, 1, 6), ["Qty", "9", "3", "2", "1", "1"]);
}

#[test]
fn sorted_formulas_move_like_a_copy_relative_shifts_absolute_stays() {
    // Catches: a moved formula keeping its old row references (so it reads another row's data), or
    // an absolute reference being shifted.
    let mut s = session_with(&[
        &["Item", "Qty", "Double", "Plus top"],
        &["c", "3", "=B2*2", "=B2+$B$2"],
        &["a", "1", "=B3*2", "=B3+$B$2"],
        &["b", "2", "=B4*2", "=B4+$B$2"],
    ]);
    s.dispatch_chrome("data.sort-asc", &cursor(1, 0)).unwrap();
    assert_eq!(col(&s, 0, 4), ["Item", "a", "b", "c"]);
    assert_eq!(col(&s, 2, 4), ["Double", "=B2*2", "=B3*2", "=B4*2"]);
    assert_eq!(
        col(&s, 3, 4),
        ["Plus top", "=B2+$B$2", "=B3+$B$2", "=B4+$B$2"]
    );
}

#[test]
fn sort_refuses_merged_cells_of_different_sizes_and_changes_nothing() {
    // Catches: a sort scrambling a range that has a merged cell (Excel refuses it), or a refusal
    // that still leaves an undo step or moved cells behind.
    let mut s = EditorSession::open(MERGES).expect("open");
    let before = s.input_text(0, 3, 0);
    let steps = s.host().sheets[0].cells.len();
    let err = s
        .apply_raw(
            "sortRange",
            json!({ "sheet": 0, "row": 0, "col": 2, "range": "A1:C10", "header": true, "ascending": false }),
        )
        .expect_err("merged cells must refuse");
    assert!(
        err.to_string()
            .contains("merged cells need to be the same size"),
        "{err}"
    );
    assert_eq!(s.input_text(0, 3, 0), before);
    assert_eq!(s.host().sheets[0].cells.len(), steps);
    // Below the merge the same sort is fine.
    s.apply_raw(
        "sortRange",
        json!({ "sheet": 0, "row": 3, "col": 2, "range": "A4:C10", "header": false, "ascending": false }),
    )
    .expect("a range clear of the merge sorts");
    assert_ne!(s.input_text(0, 3, 0), before);
}

#[test]
fn filters_hide_rows_by_value_and_by_condition_and_reapply_sees_new_data() {
    // Catches: a checklist hiding the wrong rows, `*` wildcards or numeric conditions comparing as
    // text, blanks ignored, the records count lying, and Reapply not re-reading edited cells.
    let mut s = session_with(&[
        &["Name", "Qty"],
        &["Apple", "5"],
        &["Avocado", "20"],
        &["Banana", "100"],
        &["", "7"],
    ]);
    s.dispatch_chrome("data.filter", &cursor(1, 0)).unwrap();
    s.apply_raw(
        "applyColumnFilter",
        json!({ "sheet": 0, "colId": 0, "blank": false, "values": ["Apple", "Banana"] }),
    )
    .unwrap();
    assert!(!hidden(&s, 1) && hidden(&s, 2) && !hidden(&s, 3) && hidden(&s, 4));
    assert_eq!(
        nitro_xml_xlsx::edit::filter::record_counts(&s.host().sheets[0]),
        Some((2, 4))
    );
    // Begins with "A" on the name column.
    s.apply_raw(
        "applyColumnFilter",
        json!({ "sheet": 0, "colId": 0, "custom": { "and": true,
            "items": [{ "operator": "equal", "val": "A*" }] } }),
    )
    .unwrap();
    assert!(!hidden(&s, 1) && !hidden(&s, 2) && hidden(&s, 3) && hidden(&s, 4));
    // Qty > 6 alone: 100 passes (a text comparison would put "100" before "6").
    s.apply_raw(
        "applyColumnFilter",
        json!({ "sheet": 0, "colId": 0, "clear": true }),
    )
    .unwrap();
    s.apply_raw(
        "applyColumnFilter",
        json!({ "sheet": 0, "colId": 1, "custom": { "and": true,
            "items": [{ "operator": "greaterThan", "val": "6" }] } }),
    )
    .unwrap();
    assert!(hidden(&s, 1) && !hidden(&s, 2) && !hidden(&s, 3) && !hidden(&s, 4));
    // Edit a hidden row's value, then Reapply shows it.
    s.apply_raw(
        "setCellInput",
        json!({ "sheet": 0, "row": 101, "col": C0 + 1, "text": "50" }),
    )
    .unwrap();
    assert!(hidden(&s, 1), "an edit alone does not re-filter");
    s.dispatch_chrome("data.filter-reapply", &cursor(0, 0))
        .unwrap();
    assert!(!hidden(&s, 1));
    // Clear shows everything and keeps the arrows; undo brings the filter back in one step.
    s.dispatch_chrome("data.filter-clear", &cursor(0, 0))
        .unwrap();
    assert!((1..=4).all(|r| !hidden(&s, r)));
    assert!(s.host().sheets[0].auto_filter.is_some());
    s.dispatch_chrome("edit.undo", &cursor(0, 0)).unwrap();
    assert!(
        !hidden(&s, 1)
            && !hidden(&s, 3)
            && !hidden(&s, 4)
            && s.host().sheets[0].auto_filter.is_some()
    );
}

#[test]
fn sort_skips_hidden_rows_and_filter_and_sort_state_survive_save_and_reopen() {
    // Catches: a sort moving filtered-out rows, and the autoFilter / filterColumn / customFilters /
    // sortState markup (or the hidden flags) being lost or malformed on save.
    let mut s = session_with(&[
        &["Name", "Qty"],
        &["c", "3"],
        &["x", "99"],
        &["a", "1"],
        &["b", "2"],
    ]);
    s.dispatch_chrome("data.filter", &cursor(1, 0)).unwrap();
    s.apply_raw(
        "applyColumnFilter",
        json!({ "sheet": 0, "colId": 0, "blank": false, "values": ["a", "b", "c"] }),
    )
    .unwrap();
    assert!(hidden(&s, 2));
    s.dispatch_chrome("data.sort-asc", &cursor(1, 0)).unwrap();
    assert_eq!(
        col(&s, 0, 5),
        ["Name", "a", "x", "b", "c"],
        "hidden row 'x' stays at row 3"
    );

    let saved = s.save(FIXTURE).expect("save");
    let xml = sheet_xml(&saved);
    assert!(
        xml.contains(r#"<autoFilter ref="AE101:AF105"><filterColumn colId="0"><filters><filter val="a"/><filter val="b"/><filter val="c"/></filters></filterColumn><sortState ref="AE102:AF105"><sortCondition ref="AE102:AE105"/></sortState></autoFilter>"#),
        "{}",
        &xml[xml.find("<autoFilter").unwrap_or(0)..][..400.min(xml.len())]
    );
    let reopened = EditorSession::open(&saved).expect("reopen");
    let af = reopened.host().sheets[0]
        .auto_filter
        .as_ref()
        .expect("autoFilter");
    assert_eq!(af.filter_columns.len(), 1);
    assert_eq!(af.sort_state.as_ref().unwrap().conditions.len(), 1);
    assert!(hidden(&reopened, 2), "the file opens filtered");
    assert_eq!(
        nitro_xml_xlsx::edit::filter::record_counts(&reopened.host().sheets[0]),
        Some((3, 4))
    );

    // A condition filter and a descending sort state round-trip too.
    s.apply_raw(
        "applyColumnFilter",
        json!({ "sheet": 0, "colId": 1, "custom": { "and": false, "items": [
            { "operator": "greaterThan", "val": "1" }, { "operator": "equal", "val": "1" }] } }),
    )
    .unwrap();
    s.dispatch_chrome("data.sort-desc", &cursor(1, 1)).unwrap();
    let xml = sheet_xml(&s.save(FIXTURE).expect("save"));
    assert!(xml.contains(r#"<customFilters><customFilter operator="greaterThan" val="1"/><customFilter val="1"/></customFilters>"#), "customFilters");
    assert!(
        xml.contains(r#"<sortCondition descending="1" ref="AF102:AF105"/>"#),
        "descending sortState"
    );
}

#[test]
fn malformed_host_input_is_refused_never_defaulted() {
    // Catches: a missing sheet/row/col/colId quietly acting on sheet 0 or A1, a condition with no operator or
    // value becoming `equal ""`, a non-string in `values` being dropped, or a wrong-typed flag read as absent.
    let mut s = session_with(&[&["Name", "Qty"], &["b", "2"], &["a", "1"]]);
    s.dispatch_chrome("data.filter", &cursor(1, 0)).unwrap();
    let before = col(&s, 0, 3);
    let (r, c) = (100, C0);
    let bad = [
        ("toggleAutoFilter", json!({ "row": r, "col": c })),
        ("toggleAutoFilter", json!({ "sheet": 0, "col": c })),
        (
            "toggleAutoFilter",
            json!({ "sheet": 0, "row": r, "col": c, "range": 5 }),
        ),
        ("clearAutoFilter", json!({})),
        ("reapplyAutoFilter", json!({ "sheet": "0" })),
        ("applyColumnFilter", json!({ "sheet": 0, "values": ["a"] })),
        ("applyColumnFilter", json!({ "sheet": 0, "colId": 0 })),
        (
            "applyColumnFilter",
            json!({ "sheet": 0, "colId": 0, "values": ["a", 1] }),
        ),
        (
            "applyColumnFilter",
            json!({ "sheet": 0, "colId": 0, "values": ["a"], "blank": "no" }),
        ),
        (
            "applyColumnFilter",
            json!({ "sheet": 0, "colId": 0, "clear": "yes" }),
        ),
        (
            "applyColumnFilter",
            json!({ "sheet": 0, "colId": 0, "custom": { "items": [{ "val": "a" }] } }),
        ),
        (
            "applyColumnFilter",
            json!({ "sheet": 0, "colId": 0, "custom": { "items": [{ "operator": "equal" }] } }),
        ),
        (
            "applyColumnFilter",
            json!({ "sheet": 0, "colId": 0, "custom": { "items": [{ "operator": "like", "val": "a" }] } }),
        ),
        (
            "applyColumnFilter",
            json!({ "sheet": 0, "colId": 0, "custom": { "and": 1, "items": [{ "operator": "equal", "val": "a" }] } }),
        ),
        ("sortRange", json!({ "row": r, "col": c })),
        ("sortRange", json!({ "sheet": 0, "col": c })),
        ("sortRange", json!({ "sheet": 0, "row": r })),
        (
            "sortRange",
            json!({ "sheet": 0, "row": r, "col": c, "ascending": "yes" }),
        ),
        (
            "sortRange",
            json!({ "sheet": 0, "row": r, "col": c, "header": 1 }),
        ),
        (
            "sortRange",
            json!({ "sheet": 0, "row": r, "col": c, "levels": {} }),
        ),
        (
            "sortRange",
            json!({ "sheet": 0, "row": r, "col": c, "levels": [{ "col": c, "ascending": 0 }] }),
        ),
    ];
    for (cmd, args) in bad {
        assert!(
            s.apply_raw(cmd, args.clone()).is_err(),
            "{cmd} {args} must be refused"
        );
    }
    assert_eq!(col(&s, 0, 3), before, "a refusal changes nothing");
    assert!(!hidden(&s, 1) && !hidden(&s, 2));
}

#[test]
fn filter_by_cell_value_turns_the_filter_on_and_undoes_in_one_step_and_a_refusal_leaves_no_arrows()
{
    // Catches: the right-click "Filter by Selected Cell's Value" being two undo steps (arrows, then rows), a
    // header-row cell being filtered by its own title, and a refused one leaving the AutoFilter switched on.
    let mut s = session_with(&[
        &["Name", "Qty"],
        &["Apple", "5"],
        &["Banana", "7"],
        &["Apple", "9"],
    ]);
    let err = s
        .dispatch_chrome("data.filter-cell-value", &cursor(0, 0))
        .expect_err("a header cell has nothing to filter by");
    assert!(err.to_string().contains("below the header row"), "{err}");
    assert!(
        s.host().sheets[0].auto_filter.is_none(),
        "refusal must not leave the arrows on"
    );
    s.dispatch_chrome("data.filter-cell-value", &cursor(1, 0))
        .unwrap();
    assert!(s.host().sheets[0].auto_filter.is_some());
    assert!(!hidden(&s, 1) && hidden(&s, 2) && !hidden(&s, 3));
    s.dispatch_chrome("edit.undo", &cursor(1, 0)).unwrap();
    assert!(s.host().sheets[0].auto_filter.is_none() && (1..=3).all(|r| !hidden(&s, r)));
}
