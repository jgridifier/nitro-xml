// SPDX-License-Identifier: MIT
//! Switching to a sheet nobody has visited opens it on the cell its file saved, as Excel does.
#![cfg(test)]

use std::io::{Cursor, Write};

use crate::handle::Handle;

const NS: &str = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

/// Two sheets; the second saved its cursor on D5 (`sqref` D5:E6), the first has no selection.
fn workbook(second_view: &str) -> Vec<u8> {
    let sheet = |view: &str, cells: &str| {
        format!("{XML}<worksheet {NS}>{view}<sheetData>{cells}</sheetData></worksheet>")
    };
    let parts: Vec<(&str, String)> = vec![
        ("[Content_Types].xml", format!("{XML}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/><Override PartName=\"/xl/worksheets/sheet2.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/></Types>")),
        ("_rels/.rels", format!("{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>")),
        ("xl/workbook.xml", format!("{XML}<workbook {NS} xmlns:r=\"{REL}\"><sheets><sheet name=\"One\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"Two\" sheetId=\"2\" r:id=\"rId2\"/></sheets></workbook>")),
        ("xl/_rels/workbook.xml.rels", format!("{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"{REL}/worksheet\" Target=\"worksheets/sheet2.xml\"/></Relationships>")),
        ("xl/worksheets/sheet1.xml", sheet("", "<row r=\"1\"><c r=\"A1\"><v>1</v></c></row>")),
        ("xl/worksheets/sheet2.xml", sheet(second_view, "<row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>top</t></is></c></row><row r=\"5\"><c r=\"D5\" t=\"inlineStr\"><is><t>saved-cursor</t></is></c></row>")),
    ];
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    for (name, body) in parts {
        out.start_file(name, opts).expect("start");
        out.write_all(body.as_bytes()).expect("write");
    }
    out.finish().expect("finish").into_inner()
}

fn editor(bytes: Vec<u8>) -> Handle {
    let mut h = Handle::new(bytes);
    h.open_document("two.xlsx").expect("open");
    h.load_editor_chrome();
    h.set_read_only(false);
    h.apply_edit(r#"{"command":"setCellInput","sheet":0,"row":0,"col":3,"text":"warm"}"#)
        .expect("ensure_edit");
    h
}

fn formula_bar(h: &Handle) -> String {
    h.xlsx.as_ref().expect("xlsx").formula_bar_html(false)
}

#[test]
fn catches_unvisited_sheet_opening_on_a1_instead_of_its_saved_cell() {
    // Catches: a sheet switch selecting A1 (or keeping the old sheet's cell) when the file saved the cursor on D5.
    let view = "<sheetViews><sheetView workbookViewId=\"0\"><selection activeCell=\"D5\" sqref=\"D5:E6\"/></sheetView></sheetViews>";
    let mut h = editor(workbook(view));
    h.shell_action("sheet", "1").expect("switch");
    assert_eq!(h.shell.selection_ref, "D5:E6", "shell selection");
    let bar = formula_bar(&h);
    assert!(bar.contains("data-addr=\"D5:E6\""), "name box: {bar}");
    assert!(bar.contains("saved-cursor"), "bar reads D5: {bar}");
}

#[test]
fn catches_sheet_without_a_saved_selection_not_opening_on_a1() {
    // Catches: a sheet whose file has no selection keeping the previous sheet's cell in the shell.
    let mut h = editor(workbook(""));
    h.shell_action("sheet", "1").expect("switch");
    assert_eq!(h.shell.selection_ref, "A1");
    assert!(formula_bar(&h).contains(">top<"), "bar reads A1");
}
