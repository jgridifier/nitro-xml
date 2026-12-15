// SPDX-License-Identifier: MIT
//! Saving keeps each cell's formatting when the source `styles.xml` lists the same `xf` twice
//! (Excel writes such duplicates all the time; the model folds them into one style id).

mod common;

use nitro_xml_xlsx::address::parse_address;
use nitro_xml_xlsx::edit::cells::{patch_range, write_input};
use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::edit::style_patch::style_patch_from_value;
use nitro_xml_xlsx::model::{CellRange, Font};
use nitro_xml_xlsx::write::save_xlsx;

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

/// cellXfs: 0 plain, 1 plain again (a duplicate of 0), 2 bold. A1 is bold on both sheets.
fn book() -> Vec<u8> {
    let styles = format!(
        "<styleSheet xmlns=\"{NS}\"><fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"3\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"0\" fontId=\"1\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\"/></cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>"
    );
    let sheet = |text: &str| {
        format!(
            "<worksheet xmlns=\"{NS}\"><sheetData><row r=\"1\"><c r=\"A1\" s=\"2\" t=\"inlineStr\"><is><t>{text}</t></is></c><c r=\"B1\"><v>1</v></c></row></sheetData></worksheet>"
        )
    };
    let ct = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    common::zip(&[
        (
            "[Content_Types].xml",
            format!("<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"{ct}.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"{ct}.worksheet+xml\"/><Override PartName=\"/xl/worksheets/sheet2.xml\" ContentType=\"{ct}.worksheet+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"{ct}.styles+xml\"/></Types>"),
        ),
        (
            "_rels/.rels",
            format!("<Relationships xmlns=\"{PKG_REL}\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"),
        ),
        (
            "xl/workbook.xml",
            format!("<workbook xmlns=\"{NS}\" xmlns:r=\"{REL}\"><sheets><sheet name=\"One\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"Two\" sheetId=\"2\" r:id=\"rId2\"/></sheets></workbook>"),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            format!("<Relationships xmlns=\"{PKG_REL}\"><Relationship Id=\"rId1\" Type=\"{REL}/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"{REL}/worksheet\" Target=\"worksheets/sheet2.xml\"/><Relationship Id=\"rId3\" Type=\"{REL}/styles\" Target=\"styles.xml\"/></Relationships>"),
        ),
        ("xl/styles.xml", styles),
        ("xl/worksheets/sheet1.xml", sheet("Title one")),
        ("xl/worksheets/sheet2.xml", sheet("Title two")),
    ])
}

fn font_at(host: &XlsxHost, sheet: usize, a1: &str) -> Font {
    let at = parse_address(a1).unwrap();
    let id = host.sheets[sheet]
        .cells
        .iter()
        .find(|c| c.row == at.row && c.col == at.col)
        .and_then(|c| c.style_id)
        .unwrap_or(0);
    host.workbook.styles[id as usize].font.clone()
}

fn bold(font: &Font) -> bool {
    font.bold == Some(true)
}

#[test]
fn a_value_edit_keeps_bold_on_a_sheet_whose_styles_have_duplicates() {
    // Catches: a regenerated sheet writing the model's folded style id (1) against the kept
    // styles.xml, where index 1 is the plain duplicate, so A1 lost its bold on save.
    let bytes = book();
    let mut host = XlsxHost::open(&bytes).unwrap();
    // Negative control: the fixture really folds a duplicate, or the test proves nothing.
    assert_eq!(host.workbook.xf_map, vec![0, 0, 1]);
    assert!(bold(&font_at(&host, 0, "A1")));

    write_input(&mut host, 0, 4, 0, "42").unwrap();
    let saved = save_xlsx(&host, &bytes).unwrap();
    assert_eq!(
        common::part(&saved, "xl/styles.xml"),
        common::part(&bytes, "xl/styles.xml"),
        "a value edit keeps styles.xml as it was"
    );
    let reopened = XlsxHost::open(&saved).unwrap();
    assert!(bold(&font_at(&reopened, 0, "A1")), "edited sheet lost bold");
    assert!(bold(&font_at(&reopened, 1, "A1")), "other sheet lost bold");
}

#[test]
fn a_format_edit_keeps_bold_on_the_sheets_it_did_not_touch() {
    // Catches: styles.xml rewritten with one entry per folded style while an untouched sheet is
    // copied as it was, so that sheet's s="2" pointed at the new italic style instead of bold.
    let bytes = book();
    let mut host = XlsxHost::open(&bytes).unwrap();
    let italic = style_patch_from_value(&serde_json::json!({"font": {"italic": true}})).unwrap();
    let b1 = parse_address("B1").unwrap();
    patch_range(&mut host, 0, &CellRange { start: b1, end: b1 }, &italic).unwrap();
    let saved = save_xlsx(&host, &bytes).unwrap();
    let reopened = XlsxHost::open(&saved).unwrap();
    assert!(
        font_at(&reopened, 0, "B1").italic == Some(true),
        "the edit itself was lost"
    );
    for sheet in [0, 1] {
        let a1 = font_at(&reopened, sheet, "A1");
        assert!(bold(&a1), "sheet {sheet} A1 lost bold");
        assert!(a1.italic != Some(true), "sheet {sheet} A1 turned italic");
    }
}
