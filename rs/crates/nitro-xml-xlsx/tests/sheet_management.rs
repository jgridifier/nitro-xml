// SPDX-License-Identifier: MIT
//! Sheet-tab operations through the editor session, saved and reopened (#684).
use nitro_xml_xlsx::editor::{ChromeEffect, EditorSession, SelectionTarget};
use nitro_xml_xlsx::load_workbook_meta;
use nitro_xml_xlsx::model::SheetState;
use nitro_xml_xlsx::tab_color::read_tab_colors;
use serde_json::json;

const FIXTURE: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");

fn names(s: &EditorSession) -> Vec<String> {
    s.host().sheets.iter().map(|x| x.name.clone()).collect()
}

fn session_with_three() -> EditorSession {
    let mut s = EditorSession::open(FIXTURE).unwrap();
    s.apply_raw("addSheet", json!({"name": "Second"})).unwrap();
    s.apply_raw("addSheet", json!({"name": "Third"})).unwrap();
    s
}

#[test]
fn added_sheet_saves_and_reopens_in_order() {
    // Catches: Insert sheet producing a workbook whose new sheet has no part, so it reopens broken.
    let s = session_with_three();
    assert_eq!(s.host().workbook.active_sheet, 4);
    let saved = s.save(FIXTURE).unwrap();
    let meta = load_workbook_meta(&saved).unwrap();
    let got: Vec<_> = meta.sheets.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(
        got,
        ["Sheet1", "References", "Unchanged", "Second", "Third"]
    );
}

#[test]
fn move_hide_and_colour_survive_save_and_undo_restores_order() {
    // Catches: reorder/hide/tab colour lost on save, or undo of a reorder leaving the tabs shuffled.
    let mut s = session_with_three();
    s.apply_raw("moveSheet", json!({"from": 4, "to": 0}))
        .unwrap();
    assert_eq!(
        names(&s),
        ["Third", "Sheet1", "References", "Unchanged", "Second"]
    );
    s.apply_raw("setSheetState", json!({"index": 4, "state": "hidden"}))
        .unwrap();
    s.apply_raw("setTabColor", json!({"index": 1, "color": "#C00000"}))
        .unwrap();

    let saved = s.save(FIXTURE).unwrap();
    let meta = load_workbook_meta(&saved).unwrap();
    let got: Vec<_> = meta
        .sheets
        .iter()
        .map(|x| (x.name.as_str(), x.state))
        .collect();
    assert_eq!(
        got,
        [
            ("Third", SheetState::Visible),
            ("Sheet1", SheetState::Visible),
            ("References", SheetState::Visible),
            ("Unchanged", SheetState::Visible),
            ("Second", SheetState::Hidden)
        ]
    );
    let colors = read_tab_colors(&saved, &meta).unwrap();
    let sheet1_id = meta.sheets[1].sheet_id;
    assert_eq!(colors.get(&sheet1_id).map(String::as_str), Some("#C00000"));
    assert_eq!(colors.len(), 1);

    let target = SelectionTarget::cell(0, 0, 0);
    for _ in 0..3 {
        assert!(matches!(
            s.dispatch_chrome("edit.undo", &target).unwrap(),
            ChromeEffect::Applied { .. }
        ));
    }
    assert_eq!(
        names(&s),
        ["Sheet1", "References", "Unchanged", "Second", "Third"]
    );
    assert!(s
        .host()
        .sheets
        .iter()
        .all(|x| x.state == SheetState::Visible));
    assert!(s.host().tab_color_edits.is_empty());
}

#[test]
fn rename_follows_formulas_and_defined_names_and_enforces_rules() {
    // Catches: renaming a sheet leaving formulas and defined names on the old name, or accepting a bad name.
    let mut s = EditorSession::open(FIXTURE).unwrap();
    s.apply_raw("addSheet", json!({"name": "Calc"})).unwrap();
    s.apply_raw(
        "setCellInput",
        json!({"sheet": 3, "row": 0, "col": 0, "text": "=SUM(Sheet1!A1:A3)+'Sheet1'!B1"}),
    )
    .unwrap();
    s.apply_raw("renameSheet", json!({"index": 0, "name": "My Data"}))
        .unwrap();
    let f = s.host().sheets[3].cells[0].formula.clone().unwrap();
    assert_eq!(f, "SUM('My Data'!A1:A3)+'My Data'!B1");
    assert!(s
        .host()
        .workbook
        .defined_names
        .iter()
        .all(|n| !n.formula.contains("Sheet1!")));

    for bad in ["", "a:b", "x[1]", "My data", &"x".repeat(32)] {
        assert!(
            s.apply_raw("renameSheet", json!({"index": 3, "name": bad}))
                .is_err(),
            "{bad:?} must be refused (blank, illegal character, duplicate ignoring case, over 31)"
        );
    }
    let saved = s.save(FIXTURE).unwrap();
    let reopened = EditorSession::open(&saved).unwrap();
    assert_eq!(
        reopened.host().sheets[3].cells[0].formula.as_deref(),
        Some("SUM('My Data'!A1:A3)+'My Data'!B1")
    );
}

#[test]
fn duplicate_copies_cells_and_the_last_visible_sheet_cannot_hide() {
    // Catches: Duplicate sharing the source part (both tabs edit one sheet) and a workbook left with no visible tab.
    let mut s = EditorSession::open(FIXTURE).unwrap();
    s.apply_raw("duplicateSheet", json!({"index": 0})).unwrap();
    assert_eq!(
        names(&s),
        ["Sheet1", "Sheet1 (2)", "References", "Unchanged"]
    );
    assert_eq!(
        s.host().sheets[0].cells.len(),
        s.host().sheets[1].cells.len()
    );
    assert_ne!(s.host().sheets[0].sheet_id, s.host().sheets[1].sheet_id);
    for i in 0..3 {
        s.apply_raw("setSheetState", json!({"index": i, "state": "hidden"}))
            .unwrap();
    }
    assert!(s
        .apply_raw("setSheetState", json!({"index": 3, "state": "hidden"}))
        .is_err());
    assert_eq!(s.host().workbook.active_sheet, 3);
}
