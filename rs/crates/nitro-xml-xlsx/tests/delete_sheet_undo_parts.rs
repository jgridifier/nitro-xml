// SPDX-License-Identifier: MIT
//! Delete Sheet then Undo must give back every part the sheet owned (drawing, charts, images,
//! comments, tables), so a later save is the same package as one that never deleted it.
use nitro_xml_opc::zip::ZipPackage;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::{ActiveWorksheet, DrawingObject};
use serde_json::json;
use std::collections::BTreeMap;

const OPENPYXL: &[u8] =
    include_bytes!("../../../../fixtures/upstream/xlsx/2f38830758e8_openpyxl-features.xlsx");
const EXCEL: &[u8] =
    include_bytes!("../../../../fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx");

fn parts(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut zip = ZipPackage::open(bytes).unwrap();
    let names: Vec<String> = zip.part_names().map(str::to_owned).collect();
    names
        .into_iter()
        .map(|n| {
            let data = zip.read(&n).unwrap().unwrap();
            (n, data)
        })
        .collect()
}

fn undo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .unwrap();
}
fn redo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.redo", &SelectionTarget::cell(0, 0, 0))
        .unwrap();
}

fn assert_same_package(
    label: &str,
    want: &BTreeMap<String, Vec<u8>>,
    got: &BTreeMap<String, Vec<u8>>,
) {
    let missing: Vec<_> = want.keys().filter(|k| !got.contains_key(*k)).collect();
    let extra: Vec<_> = got.keys().filter(|k| !want.contains_key(*k)).collect();
    let changed: Vec<_> = want
        .iter()
        .filter(|(k, v)| got.get(*k).is_some_and(|g| g != *v))
        .map(|(k, _)| k)
        .collect();
    assert!(
        missing.is_empty() && extra.is_empty() && changed.is_empty(),
        "{label}: missing {missing:?}, extra {extra:?}, changed {changed:?}"
    );
}

fn assert_model(label: &str, want: &ActiveWorksheet, got: &ActiveWorksheet) {
    assert_eq!(got.drawings, want.drawings, "{label}: drawings");
    assert_eq!(
        got.sparkline_groups, want.sparkline_groups,
        "{label}: sparklines"
    );
    assert_eq!(got.ext_lst, want.ext_lst, "{label}: extLst");
    assert_eq!(
        got.conditional_formats, want.conditional_formats,
        "{label}: conditional formats"
    );
    assert_eq!(got.format, want.format, "{label}: sheet format");
    assert_eq!(got.dimension, want.dimension, "{label}: dimension");
}

fn check(book: &[u8], sheet: u32, charted: bool) {
    // Catches: undo of Delete Sheet rebuilding the sheet without its drawing, charts, images,
    // comments or tables, so the next save silently drops them.
    let base = EditorSession::open(book).unwrap().save(book).unwrap();
    let want = parts(&base);
    let mut s = EditorSession::open(book).unwrap();
    let before = s.host().sheets[sheet as usize].clone();
    assert_eq!(
        before
            .drawings
            .iter()
            .any(|d| matches!(d, DrawingObject::Chart { .. })),
        charted,
        "fixture sheet {sheet}"
    );
    s.apply_raw("deleteSheet", json!({ "index": sheet }))
        .unwrap();
    undo(&mut s);
    assert_same_package("undo", &want, &parts(&s.save(book).unwrap()));
    // The package copies drawing parts from the source, so also check the model the viewer and chart edits read.
    assert_model("undo", &before, &s.host().sheets[sheet as usize]);
    redo(&mut s);
    undo(&mut s);
    assert_same_package("redo+undo", &want, &parts(&s.save(book).unwrap()));
    assert_model("redo+undo", &before, &s.host().sheets[sheet as usize]);
}

#[test]
fn undo_delete_restores_openpyxl_chart_image_table_sheet() {
    check(OPENPYXL, 1, true);
}

#[test]
fn undo_delete_restores_openpyxl_comment_sheet() {
    check(OPENPYXL, 0, false);
}

#[test]
fn undo_delete_restores_excel_chart_sheet() {
    check(EXCEL, 0, false);
    check(EXCEL, 1, true);
}
