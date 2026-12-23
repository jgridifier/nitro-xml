// SPDX-License-Identifier: MIT
use super::*;
use crate::editor::{EditorSession, SelectionTarget};

const FIXTURE: &[u8] =
    include_bytes!("../../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");

/// A sheet with A1:C3 filled and B2 unlocked, protected with `allow`.
fn protected_sheet(allow: Value) -> (EditorSession, u32) {
    let mut s = EditorSession::open(FIXTURE).unwrap();
    s.apply_raw("addSheet", json!({ "name": "Inputs" }))
        .unwrap();
    let sheet = s.host().sheets.len() as u32 - 1;
    let rows = json!([
        ["Name", "Rate", "Out"],
        ["a", "3", "=B2*2"],
        ["b", "1", "=B3*2"]
    ]);
    s.apply_raw(
        "setCellBlock",
        json!({ "sheet": sheet, "row": 0, "col": 0, "rows": rows }),
    )
    .unwrap();
    let open =
        json!({ "sheet": sheet, "range": "B2:B2", "patch": { "protection": { "locked": false } } });
    s.apply_raw("applyStyle", open).unwrap();
    s.apply_raw("protectSheet", json!({ "sheet": sheet, "allow": allow }))
        .unwrap();
    (s, sheet)
}

fn is_refused(r: Result<impl Sized, EditError>) -> bool {
    r.is_err_and(|e| e.to_string().contains("sheet_protected: "))
}

#[test]
fn catches_a_protected_sheet_that_takes_edits_or_locks_its_input_cells() {
    // Catches: typing over a locked formula on a protected sheet, or an input cell that cannot be typed into.
    let (mut s, sheet) = protected_sheet(json!({}));
    let set = |row: u32, col: u32, text: &str| json!({ "sheet": sheet, "row": row, "col": col, "text": text });
    assert!(is_refused(s.apply_raw("setCellInput", set(1, 2, "9"))));
    assert!(is_refused(s.apply_raw("setCellInput", set(20, 20, "9"))));
    assert!(is_refused(s.begin_edit(
        &SelectionTarget::cell(sheet, 1, 2),
        Some("9".into())
    )));
    s.apply_raw("setCellInput", set(1, 1, "5")).unwrap();
    assert_eq!(s.input_text(sheet, 1, 1), "5");
    assert_eq!(s.input_text(sheet, 1, 2), "=B2*2");
    s.begin_edit(&SelectionTarget::cell(sheet, 1, 1), Some("7".into()))
        .unwrap();
    s.commit_edit().unwrap();
    assert_eq!(s.input_text(sheet, 1, 1), "7");
    // A block that covers one locked cell changes nothing.
    let block = json!({ "sheet": sheet, "row": 1, "col": 1, "rows": [["1", "2"]] });
    assert!(is_refused(s.apply_raw("setCellBlock", block)));
    assert_eq!(s.input_text(sheet, 1, 1), "7");
}

#[test]
fn catches_a_command_the_protection_does_not_cover() {
    // Catches: a format, row, sort, chart, table or merge change that slips past a protected sheet.
    let (mut s, sheet) = protected_sheet(json!({}));
    let bold = json!({ "font": { "bold": true } });
    for (id, args) in [
        ("applyStyle", json!({ "range": "B2:B2", "patch": bold })),
        (
            "applyStyle",
            json!({ "range": "A1:C3", "patch": { "protection": { "locked": false } } }),
        ),
        ("insertRows", json!({ "at": 1, "count": 1 })),
        ("deleteRows", json!({ "at": 1, "count": 1 })),
        ("insertColumns", json!({ "at": 1, "count": 1 })),
        ("setColumnWidth", json!({ "col": 1, "width": 20 })),
        (
            "setHidden",
            json!({ "axis": "row", "indices": [1], "hidden": true }),
        ),
        (
            "sortRange",
            json!({ "row": 1, "col": 0, "ascending": false }),
        ),
        ("moveCells", json!({ "range": "B2:B2", "row": 8, "col": 1 })),
        ("mergeCells", json!({ "range": "A1:B1" })),
        ("createTable", json!({ "range": "A1:C3", "headers": true })),
        ("setNote", json!({ "row": 0, "col": 0, "text": "n" })),
        (
            "fillRange",
            json!({ "range": "B2:B3", "direction": "down" }),
        ),
        (
            "setHyperlink",
            json!({ "row": 1, "col": 1, "url": "https://example.com" }),
        ),
    ] {
        let mut args = args;
        args["sheet"] = json!(sheet);
        assert!(is_refused(s.apply_raw(id, args)), "{id}");
    }
    // Sheets, views and other sheets are not the protection's business.
    s.apply_raw("renameSheet", json!({ "index": sheet, "name": "Locked" }))
        .unwrap();
    s.apply_raw("setSheetView", json!({ "sheet": sheet, "zoom": 120 }))
        .unwrap();
    s.apply_raw(
        "setCellInput",
        json!({ "sheet": 0, "row": 0, "col": 0, "text": "x" }),
    )
    .unwrap();
}

#[test]
fn catches_an_allowance_that_does_not_allow() {
    // Catches: "Format cells" or "Sort" ticked in the dialog and still refused, or taken for more than it says.
    let (mut s, sheet) =
        protected_sheet(json!({ "formatCells": true, "insertRows": true, "sort": true }));
    let style = |patch: Value| json!({ "sheet": sheet, "range": "A1:C3", "patch": patch });
    s.apply_raw("applyStyle", style(json!({ "font": { "bold": true } })))
        .unwrap();
    assert!(is_refused(s.apply_raw(
        "applyStyle",
        style(json!({ "protection": { "locked": false } }))
    )));
    // Excel sorts a protected sheet only where every cell of the range is unlocked.
    let sort = json!({ "sheet": sheet, "row": 1, "col": 0, "ascending": false });
    assert!(is_refused(s.apply_raw("sortRange", sort)));
    s.apply_raw("insertRows", json!({ "sheet": sheet, "at": 5, "count": 1 }))
        .unwrap();
    assert!(is_refused(s.apply_raw(
        "deleteRows",
        json!({ "sheet": sheet, "at": 5, "count": 1 })
    )));
}

#[test]
fn catches_a_whole_unlocked_column_read_as_locked() {
    // Catches: a column formatted as unlocked (no stored cells) that refuses a clear or a paste over it.
    let mut s = EditorSession::open(FIXTURE).unwrap();
    s.apply_raw("addSheet", json!({ "name": "Inputs" }))
        .unwrap();
    let sheet = s.host().sheets.len() as u32 - 1;
    let open =
        json!({ "sheet": sheet, "range": "E:E", "patch": { "protection": { "locked": false } } });
    s.apply_raw("applyStyle", open).unwrap();
    s.apply_raw("protectSheet", json!({ "sheet": sheet }))
        .unwrap();
    let whole = parse_range("E:E").unwrap();
    assert!(refuse_locked(s.host(), sheet, &whole).is_ok());
    let wider = parse_range("E1:F3").unwrap();
    assert!(refuse_locked(s.host(), sheet, &wider).is_err());
    let block = json!({ "sheet": sheet, "row": 3, "col": 4, "rows": [["1"], ["2"]] });
    s.apply_raw("setCellBlock", block).unwrap();
}

#[test]
fn catches_a_protection_that_is_lost_by_save_or_undo() {
    // Catches: Protect Sheet that the saved file does not carry, or that Undo cannot take back.
    let hash = password_hash("secret", &[7; 16]);
    let mut s = EditorSession::open(FIXTURE).unwrap();
    let args = json!({ "sheet": 0, "allow": { "sort": true, "objects": false, "selectLockedCells": true }, "hash": hash });
    s.apply_raw("protectSheet", args).unwrap();
    assert_eq!(state(&s.host().sheets[0]), "2");
    let saved = s.save(FIXTURE).unwrap();
    let mut again = EditorSession::open(&saved).unwrap();
    let tag = again.host().sheets[0]
        .page_layout
        .protection
        .clone()
        .unwrap();
    assert!(
        tag.contains(" sheet=\"1\"") && tag.contains(" sort=\"0\""),
        "{tag}"
    );
    assert!(
        tag.contains(" objects=\"1\"") && !tag.contains("selectLockedCells"),
        "{tag}"
    );
    let edit = json!({ "sheet": 0, "row": 0, "col": 0, "text": "x" });
    assert!(is_refused(again.apply_raw("setCellInput", edit.clone())));
    // The right password opens it, and nothing else does.
    let off = |hash: &str| json!({ "sheet": 0, "protect": false, "hash": hash });
    assert!(again.apply_raw("protectSheet", off("")).is_err());
    assert!(matching_hash(&again.host().sheets[0], "Secret").is_err());
    let right = matching_hash(&again.host().sheets[0], "secret").unwrap();
    again.apply_raw("protectSheet", off(&right)).unwrap();
    again.apply_raw("setCellInput", edit).unwrap();
    let reopened = EditorSession::open(&again.save(&saved).unwrap()).unwrap();
    assert_eq!(reopened.host().sheets[0].page_layout.protection, None);
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .unwrap();
    assert_eq!(state(&s.host().sheets[0]), "");
}

#[test]
fn catches_a_password_hash_excel_would_not_accept() {
    // Catches: a hash that differs from the standard's (values computed apart with Python's hashlib; the short ones
    // are the published ones of the 16-bit algorithm).
    let salt: Vec<u8> = (0..16).collect();
    let hash = password_hash("Tëst 1", &salt);
    assert_eq!(hash["saltValue"], "AAECAwQFBgcICQoLDA0ODw==");
    assert_eq!(
        hash["hashValue"],
        "a9zRuggRNGnb+0L/gzw++6WuTPWnmMxMVRId+yldmNOLyptimQ2c9zUWumQk0a+uzh3pzs4GiQchAjkqaGZUvg=="
    );
    assert_eq!(
        spun::<Sha256>("abc", &salt, 3),
        "wvigDeDHgoJhokBiTVK2EsEKZ5f8kaB336dl/KtpXm0="
    );
    assert_eq!(unbase64(&base64(&salt)).unwrap(), salt);
    assert_eq!(short_hash("password"), "83AF");
    assert_eq!(short_hash("This is a longer phrase"), "D14E");
}

#[test]
fn catches_a_range_the_file_leaves_open_being_refused() {
    // Catches: "Allow Edit Ranges" ranges without a password that refuse typing, or ones with a password that take it.
    let xml = r#"<worksheet><sheetData/><sheetProtection sheet="1"/><protectedRanges><protectedRange sqref="B2:B4 D1" name="in"/><protectedRange password="83AF" sqref="F1" name="own"/></protectedRanges></worksheet>"#;
    let layout = PageLayout::read(xml);
    let mut s = EditorSession::open(FIXTURE).unwrap();
    s.host_mut().sheets[0].page_layout = layout.clone();
    let set = |row: u32, col: u32| json!({ "sheet": 0, "row": row, "col": col, "text": "9" });
    s.apply_raw("setCellInput", set(3, 1)).unwrap();
    s.apply_raw("setCellInput", set(0, 3)).unwrap();
    assert!(is_refused(s.apply_raw("setCellInput", set(0, 5))));
    assert_eq!(PageLayout::from_snap(&layout.to_snap()).unwrap(), layout);
}

#[test]
fn tab_goes_from_input_to_input_on_a_protected_sheet() {
    // Catches: Tab stopping on locked or hidden cells of a protected form, stuck at the last input, or changed on an open sheet.
    let (mut s, sheet) = protected_sheet(json!({}));
    s.apply_raw("protectSheet", json!({ "sheet": sheet, "protect": false }))
        .unwrap();
    let at = |s: &EditorSession, row: u32, col: u32, back: bool| {
        next_open_cell(s.host(), sheet, row, col, back)
    };
    assert_eq!(at(&s, 0, 0, false), None, "an open sheet");
    for range in ["C1:C1", "A3:C3"] {
        let open = json!({ "sheet": sheet, "range": range, "patch": { "protection": { "locked": false } } });
        s.apply_raw("applyStyle", open).unwrap();
    }
    let hide = json!({ "sheet": sheet, "axis": "col", "indices": [0], "hidden": true });
    s.apply_raw("setHidden", hide).unwrap();
    s.apply_raw("protectSheet", json!({ "sheet": sheet }))
        .unwrap();
    // C1, B2, B3, C3; A3 is open too but hidden.
    let mut to = (0, 0);
    let mut walk = Vec::new();
    for _ in 0..5 {
        to = at(&s, to.0, to.1, false).expect("an input");
        walk.push(to);
    }
    assert_eq!(walk, [(0, 2), (1, 1), (2, 1), (2, 2), (0, 2)]);
    assert_eq!(at(&s, 0, 2, true), Some((2, 2)));
    assert_eq!(at(&s, 2, 1, true), Some((1, 1)));
}

#[test]
fn catches_a_hidden_formula_that_still_shows_on_a_protected_sheet() {
    // Catches: Format Cells > Protection > Hidden that does nothing once the sheet is protected.
    let (mut s, sheet) = protected_sheet(json!({}));
    let bar = |s: &EditorSession, row: u32| {
        s.formula_bar(&SelectionTarget::cell(sheet, row, 2), false)
            .text
    };
    let unprotect = json!({ "sheet": sheet, "protect": false });
    s.apply_raw("protectSheet", unprotect.clone()).unwrap();
    let hide =
        json!({ "sheet": sheet, "range": "C2:C2", "patch": { "protection": { "hidden": true } } });
    s.apply_raw("applyStyle", hide).unwrap();
    assert_eq!(bar(&s, 1), "=B2*2", "only a protected sheet hides it");
    s.apply_raw("protectSheet", json!({ "sheet": sheet }))
        .unwrap();
    assert_eq!(bar(&s, 1), "");
    assert_eq!(bar(&s, 2), "=B3*2");
    // The file keeps the setting.
    let saved = s.save(FIXTURE).unwrap();
    let again = EditorSession::open(&saved).unwrap();
    assert_eq!(bar(&again, 1), "");
    s.apply_raw("protectSheet", unprotect).unwrap();
    assert_eq!(bar(&s, 1), "=B2*2");
}
