// SPDX-License-Identifier: MIT
//! Home > Cells > Format: hide and unhide, the size dialogs' answers, and the new number formats.
mod common;

use common::workbook;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use serde_json::json;

fn target(range: &str) -> SelectionTarget {
    let r = nitro_xml_xlsx::address::parse_range(range).unwrap();
    SelectionTarget {
        sheet: 0,
        row: r.start.row,
        col: r.start.col,
        range: range.to_owned(),
        top_left: (0, 0),
        extra_ranges: Vec::new(),
    }
}

fn open() -> EditorSession {
    EditorSession::open(&workbook("")).unwrap()
}

fn undo(ed: &mut EditorSession) {
    ed.dispatch_chrome("edit.undo", &target("A1")).unwrap();
}

fn row_hidden(ed: &EditorSession, row: u32) -> bool {
    ed.host().sheets[0]
        .row_info
        .get(&row)
        .is_some_and(|i| i.hidden == Some(true))
}

fn col_hidden(ed: &EditorSession, col: u32) -> bool {
    ed.host().sheets[0]
        .columns
        .iter()
        .any(|c| c.hidden == Some(true) && (c.min..=c.max).contains(&col))
}

#[test]
fn hide_keeps_the_size_unhide_is_scoped_to_the_selection_and_each_is_one_undo() {
    // Catches: Hide writing height 0 (so Unhide loses the row's size), Unhide revealing rows outside the selection,
    // and a hide of several rows taking more than one undo.
    let mut ed = open();
    ed.apply_raw(
        "setRowHeight",
        json!({"sheet": 0, "rows": [2], "height": 30.0}),
    )
    .unwrap();
    ed.dispatch_chrome("format.hide-rows", &target("A3:B5"))
        .unwrap();
    for r in 2..=4 {
        assert!(row_hidden(&ed, r), "row {r}");
    }
    assert_eq!(ed.host().sheets[0].row_info[&2].height, Some(30.0));
    ed.dispatch_chrome("format.hide-rows", &target("A8"))
        .unwrap();
    ed.dispatch_chrome("format.unhide-rows", &target("A2:A6"))
        .unwrap();
    assert!(!row_hidden(&ed, 2) && !row_hidden(&ed, 4));
    assert!(row_hidden(&ed, 7), "row 8 is outside the selection");
    undo(&mut ed);
    assert!(row_hidden(&ed, 2) && row_hidden(&ed, 4));
    undo(&mut ed);
    undo(&mut ed);
    assert!(!row_hidden(&ed, 2) && !row_hidden(&ed, 4));

    ed.dispatch_chrome("format.hide-columns", &target("B1:C2"))
        .unwrap();
    assert!(col_hidden(&ed, 1) && col_hidden(&ed, 2) && !col_hidden(&ed, 0));
    undo(&mut ed);
    assert!(!col_hidden(&ed, 1) && !col_hidden(&ed, 2));
}

#[test]
fn size_answers_are_validated_and_scaled_and_the_last_visible_sheet_stays() {
    // Catches: a typed Column Width stored raw (8.43 must be 64 px wide), a negative or absurd answer accepted, and
    // the only visible sheet being hidden.
    let mut ed = open();
    ed.dispatch_chrome("format.column-width:8.43", &target("C1"))
        .unwrap();
    let col = ed.host().sheets[0]
        .columns
        .iter()
        .find(|c| (c.min..=c.max).contains(&2))
        .unwrap();
    // 8.43 characters plus the cell padding is 64 px, which the file stores as 9.140625 (px / 7).
    assert!(
        (col.width.unwrap() - 9.140625).abs() < 0.01,
        "{:?}",
        col.width
    );
    for bad in [
        "format.column-width:-1",
        "format.column-width:256",
        "format.row-height:410",
        "format.row-height:abc",
        "format.default-width:0",
    ] {
        let err = ed.dispatch_chrome(bad, &target("A1")).unwrap_err();
        assert!(err.to_string().contains("_invalid"), "{bad}: {err}");
    }
    ed.dispatch_chrome("format.default-width:12", &target("A1"))
        .unwrap();
    assert!(ed.host().sheets[0].default_col_width.is_some());
    assert!(ed.dispatch_chrome("sheet.hide", &target("A1")).is_err());
    assert!(ed.host().sheets[0].state == nitro_xml_xlsx::model::SheetState::Visible);
}

#[test]
fn new_number_formats_use_excel_ids_and_codes() {
    // Catches: Fraction or Text mapped to a custom code (Excel's built-in ids 12 and 49 are what other readers
    // expect) and Long Date saved without its weekday and month names.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    ed.dispatch_chrome("home.format-fraction", &target("A1"))
        .unwrap();
    ed.dispatch_chrome("home.format-text", &target("A2"))
        .unwrap();
    ed.dispatch_chrome("home.format-long-date", &target("A3"))
        .unwrap();
    let saved = ed.save_settled(&bytes).unwrap();
    let styles = common::part(&saved, "xl/styles.xml");
    assert!(styles.contains("numFmtId=\"12\""), "{styles}");
    assert!(styles.contains("numFmtId=\"49\""), "{styles}");
    assert!(styles.contains("dddd"), "{styles}");
    let re = EditorSession::open(&saved).unwrap();
    let code = |row: u32| {
        let id = re
            .host()
            .sheet(0)
            .unwrap()
            .cells
            .iter()
            .find(|c| c.row == row && c.col == 0)
            .and_then(|c| c.style_id);
        nitro_xml_xlsx::styles::style_at(&re.host().workbook.styles, id)
            .num_fmt
            .clone()
    };
    assert_eq!(code(0), "# ?/?");
    assert_eq!(code(1), "@");
    assert!(code(2).contains("dddd"));
}

#[test]
fn format_menu_sizes_and_hidden_rows_and_columns_survive_save_and_reopen() {
    // Catches: #629 — a Row Height answer applied to only the active row or in several undo steps, Unhide Columns
    // revealing columns outside the selection, or Home > Format's heights, widths and hidden rows/columns being
    // dropped when the workbook is saved and reopened.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    ed.dispatch_chrome("format.row-height:24", &target("A2:B4"))
        .unwrap();
    for r in 1..=3 {
        assert_eq!(
            ed.host().sheets[0].row_info[&r].height,
            Some(24.0),
            "row {r}"
        );
    }
    undo(&mut ed);
    assert!(
        (1..=3).all(|r| ed.host().sheets[0]
            .row_info
            .get(&r)
            .is_none_or(|i| i.height != Some(24.0))),
        "one undo step clears every row"
    );
    ed.dispatch_chrome("format.row-height:24", &target("A2:B4"))
        .unwrap();
    ed.dispatch_chrome("format.column-width:20", &target("D1:E1"))
        .unwrap();
    ed.dispatch_chrome("format.hide-rows", &target("A6:A7"))
        .unwrap();
    ed.dispatch_chrome("format.hide-columns", &target("G1:I1"))
        .unwrap();
    ed.dispatch_chrome("format.unhide-columns", &target("G1:H1"))
        .unwrap();
    assert!(!col_hidden(&ed, 6) && !col_hidden(&ed, 7));
    assert!(col_hidden(&ed, 8), "column I is outside the selection");

    let saved = ed.save_settled(&bytes).unwrap();
    let re = EditorSession::open(&saved).unwrap();
    let sheet = &re.host().sheets[0];
    for r in 1..=3 {
        let info = sheet.row_info.get(&r).expect("row kept");
        assert_eq!(
            (info.height, info.custom_height),
            (Some(24.0), Some(true)),
            "row {r}"
        );
    }
    for c in [3, 4] {
        let col = sheet
            .columns
            .iter()
            .find(|i| (i.min..=i.max).contains(&c))
            .expect("column kept");
        assert!(
            col.width.is_some_and(|w| w > 20.0),
            "column {c}: {:?}",
            col.width
        );
        assert_eq!(col.custom_width, Some(true), "column {c}");
    }
    assert!(row_hidden(&re, 5) && row_hidden(&re, 6) && !row_hidden(&re, 7));
    assert!(col_hidden(&re, 8) && !col_hidden(&re, 6) && !col_hidden(&re, 7));
}
