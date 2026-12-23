// SPDX-License-Identifier: MIT
//! Per-sheet state read from the source package (tables, autofilter) must follow its sheet through
//! Delete, Insert and Move Sheet and their undo and redo, not stay at the old sheet index.
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use serde_json::json;

const EXCEL: &[u8] =
    include_bytes!("../../../../fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx");

fn index(s: &EditorSession, name: &str) -> u32 {
    s.host()
        .sheets
        .iter()
        .position(|sh| sh.name == name)
        .unwrap_or_else(|| panic!("no sheet {name}")) as u32
}

/// True when Insert Cells over C2:D2 of the named sheet is refused because only C2 sits inside a table.
fn refused(s: &mut EditorSession, name: &str) -> bool {
    let sheet = index(s, name);
    let r = s.apply_raw(
        "insertCells",
        json!({ "sheet": sheet, "range": "C2:D2", "shift": "down" }),
    );
    if r.is_ok() {
        undo(s);
    }
    r.err().is_some_and(|e| format!("{e:?}").contains("table"))
}

fn undo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .unwrap();
}
fn redo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.redo", &SelectionTarget::cell(0, 0, 0))
        .unwrap();
}

fn assert_follows(label: &str, s: &mut EditorSession) {
    // Second owns the table A1:C6; Main owns the validations and hyperlinks; Secret owns nothing.
    assert!(refused(s, "Second"), "{label}: table must guard Second");
    for other in ["Secret", "Main", "New"] {
        if s.host().sheets.iter().any(|sh| sh.name == other) {
            assert!(!refused(s, other), "{label}: {other} has no table");
        }
    }
    if let Some(main) = s.host().sheets.iter().find(|sh| sh.name == "Main") {
        assert_eq!(main.data_validations.len(), 2, "{label}: validations");
        assert_eq!(main.hyperlinks.len(), 2, "{label}: hyperlinks");
    }
    let second = &s.host().sheets[index(s, "Second") as usize];
    assert!(second.data_validations.is_empty() && second.hyperlinks.is_empty());
}

fn check(label: &str, op: &str, args: serde_json::Value) {
    // Catches: tables and the autofilter keyed by sheet index, so after a sheet is deleted,
    // inserted or moved the table guards the wrong sheet and Insert Cells corrupts the real one.
    let mut s = EditorSession::open(EXCEL).unwrap();
    s.host_mut().load_carried(EXCEL).unwrap();
    assert_follows("open", &mut s);
    s.apply_raw(op, args).unwrap();
    assert_follows(label, &mut s);
    undo(&mut s);
    assert_follows(&format!("{label} undo"), &mut s);
    redo(&mut s);
    assert_follows(&format!("{label} redo"), &mut s);
    undo(&mut s);
    redo(&mut s);
    let saved = s.save(EXCEL).unwrap();
    let mut re = EditorSession::open(&saved).unwrap();
    re.host_mut().load_carried(&saved).unwrap();
    assert_follows(&format!("{label} reopened"), &mut re);
}

#[test]
fn delete_sheet_before_the_table_sheet() {
    check("delete", "deleteSheet", json!({ "index": 0 }));
}

#[test]
fn insert_sheet_before_the_table_sheet() {
    check("insert", "addSheet", json!({ "name": "New", "at": 0 }));
}

#[test]
fn move_sheet_across_the_table_sheet() {
    check("move", "moveSheet", json!({ "from": 0, "to": 2 }));
    check("move back", "moveSheet", json!({ "from": 2, "to": 0 }));
}

const CF: &[u8] =
    include_bytes!("../../../../fixtures/real/xlsx/poi-ConditionalFormattingSamples.xlsx");

/// Conditional-format `sqref`s of the named sheet as written by a save.
fn cf_sqrefs(book: &[u8], name: &str) -> Vec<String> {
    let s = EditorSession::open(book).unwrap();
    let part = s.host().sheets[index(&s, name) as usize]
        .part_name
        .clone()
        .unwrap();
    let mut zip = nitro_xml_opc::zip::ZipPackage::open(book).unwrap();
    let xml = String::from_utf8(zip.read(part.trim_start_matches('/')).unwrap().unwrap()).unwrap();
    xml.split("<conditionalFormatting sqref=\"")
        .skip(1)
        .map(|t| t.split('"').next().unwrap().to_owned())
        .collect()
}

fn insert_rows_then(op: &str, args: serde_json::Value) -> Vec<String> {
    let mut s = EditorSession::open(CF).unwrap();
    let sheet = index(&s, "Products2");
    s.apply_raw("insertRows", json!({ "sheet": sheet, "at": 0, "count": 2 }))
        .unwrap();
    if !op.is_empty() {
        s.apply_raw(op, args).unwrap();
        undo(&mut s);
        redo(&mut s);
        undo(&mut s);
        redo(&mut s);
    }
    cf_sqrefs(&s.save(CF).unwrap(), "Products2")
}

#[test]
fn row_shift_log_stays_with_its_sheet_through_structure_edits() {
    // Catches: the row/column shift log keyed by sheet index, so after a sheet is deleted,
    // inserted or moved (or undone) the conditional-format ranges of another sheet get shifted.
    let want = insert_rows_then("", json!(null));
    assert_ne!(want, cf_sqrefs(CF, "Products2"), "the shift must show");
    assert_eq!(insert_rows_then("deleteSheet", json!({ "index": 0 })), want);
    assert_eq!(
        insert_rows_then("addSheet", json!({ "name": "New", "at": 0 })),
        want
    );
    assert_eq!(
        insert_rows_then("moveSheet", json!({ "from": 4, "to": 0 })),
        want
    );
    assert_eq!(
        insert_rows_then("moveSheet", json!({ "from": 0, "to": 4 })),
        want
    );
}
