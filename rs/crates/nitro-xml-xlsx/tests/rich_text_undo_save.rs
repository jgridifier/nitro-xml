// SPDX-License-Identifier: MIT
//! Undo of an edit leaves a rich-text cell's saved XML as it was: its `<c>` element and the shared
//! string it points at (#1090), whether the undone edit was to another cell or to the rich-text cell.
use nitro_xml_opc::zip::ZipPackage;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use serde_json::json;

/// Excel's own file. Sheet 0 (`Main`) has `A10` as shared string 9: "Rich" in Aptos Narrow with a red run.
const EXCEL: &[u8] =
    include_bytes!("../../../../fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx");

fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = ZipPackage::open(bytes).unwrap();
    String::from_utf8(zip.read(name).unwrap().unwrap()).unwrap()
}

/// The `<c r="A10">` element and the `<si>` element its shared-string index names, from one package.
fn rich_cell(bytes: &[u8]) -> (String, String) {
    let sheet = part(bytes, "xl/worksheets/sheet1.xml");
    let start = sheet.find("<c r=\"A10\"").expect("A10");
    let end = start + sheet[start..].find("</c>").expect("end of A10") + "</c>".len();
    let cell = sheet[start..end].to_owned();
    let index: usize = cell
        .split("<v>")
        .nth(1)
        .and_then(|v| v.split("</v>").next())
        .and_then(|v| v.parse().ok())
        .expect("shared string index");
    let strings = part(bytes, "xl/sharedStrings.xml");
    // A missing entry is reported as text, so a failing assertion shows what the save wrote.
    let Some(si) = strings.match_indices("<si>").nth(index).map(|(i, _)| i) else {
        return (cell, format!("no shared string {index}"));
    };
    let end = si + strings[si..].find("</si>").expect("end of si") + "</si>".len();
    (cell, strings[si..end].to_owned())
}

fn set(s: &mut EditorSession, row: u32, col: u32, text: &str) {
    s.apply_raw(
        "setCellInput",
        json!({ "sheet": 0, "row": row, "col": col, "text": text }),
    )
    .expect("edit");
}

fn undo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .expect("undo");
}

// An undo that returns the workbook to its opened state saves the original bytes untouched, so each
// test first edits C2 and keeps that edit: the save then rewrites the sheet from the model.

#[test]
fn undo_of_an_edit_to_another_cell_saves_the_rich_text_cell_unchanged() {
    // Catches: an undo that restores a sheet-wide snapshot rebuilding a rich-text cell without its runs,
    // so the next save writes a different cell and shared string than the file it was opened from.
    let (cell, si) = rich_cell(EXCEL);
    let mut s = EditorSession::open(EXCEL).expect("open");
    set(&mut s, 1, 2, "2.5");
    // Sorting B2:C6 moves cells sheet-wide and never touches A10; its undo restores A10 from the snapshot.
    s.apply_raw(
        "sortRange",
        json!({ "sheet": 0, "row": 1, "col": 1, "header": false, "range": "B2:C6", "ascending": true }),
    )
    .expect("sort");
    undo(&mut s);
    let saved = s.save(EXCEL).expect("save");
    assert_eq!(rich_cell(&saved), (cell, si));
}

#[test]
fn undo_of_an_edit_to_the_rich_text_cell_saves_it_unchanged() {
    // Catches: an undo that restores the rich-text cell without its runs (`richText` not read back), so
    // the saved cell and shared string differ from the ones the file was opened with.
    let (cell, si) = rich_cell(EXCEL);
    let mut s = EditorSession::open(EXCEL).expect("open");
    set(&mut s, 1, 2, "2.5");
    set(&mut s, 9, 0, "plain");
    undo(&mut s);
    let saved = s.save(EXCEL).expect("save");
    assert_eq!(rich_cell(&saved), (cell, si));
}
