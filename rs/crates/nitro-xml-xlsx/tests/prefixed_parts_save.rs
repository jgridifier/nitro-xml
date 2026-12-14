// SPDX-License-Identifier: MIT
//! Parts written with a namespace prefix (`<x:worksheet>`, as the Open XML SDK can write them)
//! still save as well-formed XML after an edit.

mod common;

use nitro_xml_xlsx::edit::cells::write_input;
use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::model::DumpCellValue;
use nitro_xml_xlsx::write::save_xlsx;

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn book() -> Vec<u8> {
    let ct = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    common::zip(&[
        (
            "[Content_Types].xml",
            format!("<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"{ct}.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"{ct}.worksheet+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"{ct}.styles+xml\"/></Types>"),
        ),
        (
            "_rels/.rels",
            format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"),
        ),
        (
            "xl/workbook.xml",
            format!("<x:workbook xmlns:r=\"{REL}\" xmlns:x=\"{NS}\"><x:sheets><x:sheet name=\"Data\" sheetId=\"1\" r:id=\"rId1\"/></x:sheets></x:workbook>"),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"{REL}/styles\" Target=\"styles.xml\"/></Relationships>"),
        ),
        (
            "xl/styles.xml",
            format!("<x:styleSheet xmlns:x=\"{NS}\"><x:fonts count=\"1\"><x:font><x:sz val=\"11\"/><x:name val=\"Calibri\"/></x:font></x:fonts><x:fills count=\"1\"><x:fill><x:patternFill patternType=\"none\"/></x:fill></x:fills><x:borders count=\"1\"><x:border/></x:borders><x:cellXfs count=\"1\"><x:xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></x:cellXfs></x:styleSheet>"),
        ),
        (
            "xl/worksheets/sheet1.xml",
            format!("<x:worksheet xmlns:r=\"{REL}\" xmlns:x=\"{NS}\"><x:sheetPr codeName=\"Sheet1\"/><x:dimension ref=\"A1:B1\"/><x:sheetData><x:row r=\"1\"><x:c r=\"A1\" t=\"inlineStr\"><x:is><x:t>Name</x:t></x:is></x:c><x:c r=\"B1\"><x:v>7</x:v></x:c></x:row></x:sheetData><x:pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/></x:worksheet>"),
        ),
    ])
}

#[test]
fn an_edited_prefixed_sheet_saves_as_well_formed_xml() {
    // Catches: carried `<x:sheetPr>` and `<x:pageMargins>` written under a new root that declares
    // no `x` prefix, so the saved sheet is not XML and reopens with no cells.
    let bytes = book();
    let mut host = XlsxHost::open(&bytes).unwrap();
    // Catches too: the prefixed `<x:is><x:t>` inline string sent the rows down a parse path that
    // declared no `x`, so the whole sheet read as empty.
    assert_eq!(host.sheets[0].cells.len(), 2, "{:?}", host.sheets[0].cells);
    write_input(&mut host, 0, 2, 0, "42").unwrap();
    let saved = save_xlsx(&host, &bytes).unwrap();
    let sheet = common::part(&saved, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<x:pageMargins"), "carried element kept");
    nitro_xml_opc::xml::parse_xml_str(&sheet).expect("saved sheet is well-formed XML");
    let reopened = XlsxHost::open(&saved).unwrap();
    let value = |row, col| {
        reopened.sheets[0]
            .cells
            .iter()
            .find(|c| c.row == row && c.col == col)
            .map(|c| c.value.clone())
    };
    assert_eq!(value(0, 0), Some(DumpCellValue::String("Name".into())));
    assert_eq!(value(0, 1), Some(DumpCellValue::Number(7.0)));
    assert_eq!(value(2, 0), Some(DumpCellValue::Number(42.0)));
}
