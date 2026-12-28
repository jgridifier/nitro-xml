// SPDX-License-Identifier: MIT
//! Paragraphs inside block-level content controls (`w:sdt` around paragraphs) and block-level
//! custom XML are shown in reading order (#1390), and edits save with each wrapper still around
//! the paragraphs it held.

use nitro_xml_docx::edit::host::DocxHost;
use nitro_xml_docx::edit::register_docx_command_registry;
use nitro_xml_docx::save_docx;
use nitro_xml_opc::edit::CommandRegistry;
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::write::PackageWriter;
use serde_json::{json, Value};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn para(text: &str) -> String {
    format!(r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

/// Intro, a content control holding Name and Address (Address inside custom XML), then Outro.
fn body() -> String {
    format!(
        r#"{}<w:sdt><w:sdtPr><w:alias w:val="Contact"/><w:tag w:val="contact"/></w:sdtPr><w:sdtContent>{}<w:customXml w:element="address">{}</w:customXml></w:sdtContent></w:sdt>{}<w:sectPr/>"#,
        para("Intro"),
        para("Name"),
        para("Address"),
        para("Outro")
    )
}

fn docx(body: &str) -> Vec<u8> {
    let base = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/docx/pages_10.docx"),
    )
    .unwrap();
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#
    );
    let mut w = PackageWriter::open(base.as_slice()).unwrap();
    w.add_text("word/document.xml", xml, None);
    w.finish().unwrap()
}

fn shown(h: &DocxHost) -> Vec<String> {
    h.blocks
        .iter()
        .map(|b| {
            b["runs"]
                .as_array()
                .map(|runs| {
                    runs.iter()
                        .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect()
}

fn edit_and_save(bytes: &[u8], edits: &[(&str, Value)]) -> (String, Vec<u8>) {
    let mut r = CommandRegistry::new();
    register_docx_command_registry(&mut r);
    let mut h = DocxHost::open(bytes).unwrap();
    for (command, args) in edits {
        r.run(command, &mut h, args).expect(command);
    }
    let saved = save_docx(&h, bytes).expect("save");
    let xml = Package::open(&saved)
        .unwrap()
        .text("word/document.xml")
        .unwrap()
        .unwrap()
        .to_owned();
    (xml, saved)
}

/// The text between `<w:sdtContent>` and `</w:sdtContent>`, paragraph by paragraph.
fn inside_control(xml: &str) -> Vec<String> {
    let start = xml
        .find("<w:sdtContent>")
        .expect("the content control is kept")
        + 14;
    let end = xml.find("</w:sdtContent>").unwrap();
    xml[start..end]
        .split("</w:p>")
        .filter_map(|p| {
            let t: String = p
                .split("<w:t")
                .skip(1)
                .filter_map(|s| s.split_once('>').map(|(_, rest)| rest))
                .map(|s| s.split("</w:t>").next().unwrap_or(""))
                .collect();
            p.contains("<w:p").then_some(t)
        })
        .collect()
}

#[test]
fn paragraphs_inside_block_content_controls_are_shown_in_order() {
    // Catches: the reader skipping body-level w:sdt and w:customXml, so a form's filled-in fields
    // (Word shows Intro, Name, Address, Outro) come out as just Intro and Outro.
    let h = DocxHost::open(&docx(&body())).unwrap();
    assert_eq!(shown(&h), ["Intro", "Name", "Address", "Outro"]);
    // Negative control: the same paragraphs without wrappers read the same.
    let plain = format!(
        "{}{}{}{}<w:sectPr/>",
        para("Intro"),
        para("Name"),
        para("Address"),
        para("Outro")
    );
    assert_eq!(
        shown(&DocxHost::open(&docx(&plain)).unwrap()),
        ["Intro", "Name", "Address", "Outro"]
    );
}

#[test]
fn typing_inside_a_block_control_saves_inside_it() {
    // Catches: the writer mapping model paragraphs onto body children only, so an edit to Name
    // lands on Outro (or the control's text is written twice), and the control or its custom XML
    // dropped on save.
    let bytes = docx(&body());
    let (xml, saved) = edit_and_save(
        &bytes,
        &[(
            "insertText",
            json!({"blockIndex": 1, "offset": 4, "text": ": Ada"}),
        )],
    );
    assert_eq!(inside_control(&xml), ["Name: Ada", "Address"], "{xml}");
    assert!(xml.contains(r#"<w:alias w:val="Contact"/>"#), "{xml}");
    assert!(
        xml.contains(r#"<w:customXml w:element="address">"#),
        "{xml}"
    );
    assert_eq!(xml.matches("Outro").count(), 1, "{xml}");
    let h = DocxHost::open(&saved).unwrap();
    assert_eq!(shown(&h), ["Intro", "Name: Ada", "Address", "Outro"]);
}

#[test]
fn new_paragraphs_stay_on_their_side_of_the_control() {
    // Catches: a positional write that moves a paragraph into or out of the control when a
    // paragraph is added before it (Enter at the end of Intro) or inside it (Enter at the end of
    // Name), and sectPr no longer last.
    let bytes = docx(&body());
    let (xml, saved) = edit_and_save(
        &bytes,
        &[
            ("splitParagraph", json!({"blockIndex": 0, "offset": 5})),
            (
                "insertText",
                json!({"blockIndex": 1, "offset": 0, "text": "Before"}),
            ),
            ("splitParagraph", json!({"blockIndex": 2, "offset": 4})),
            (
                "insertText",
                json!({"blockIndex": 3, "offset": 0, "text": "Phone"}),
            ),
        ],
    );
    assert_eq!(inside_control(&xml), ["Name", "Phone", "Address"], "{xml}");
    let h = DocxHost::open(&saved).unwrap();
    assert_eq!(
        shown(&h),
        ["Intro", "Before", "Name", "Phone", "Address", "Outro"]
    );
    assert!(
        xml.trim_end()
            .ends_with("</w:sectPr></w:body></w:document>"),
        "{xml}"
    );
}

#[test]
fn joining_out_of_the_control_keeps_the_rest_inside() {
    // Catches: deleting the paragraph break between Intro and Name (the model drops Name) taking
    // the whole control with it, or leaving Address outside it.
    let bytes = docx(&body());
    let (xml, saved) = edit_and_save(&bytes, &[("joinParagraphs", json!({"blockIndex": 0}))]);
    let h = DocxHost::open(&saved).unwrap();
    assert_eq!(shown(&h), ["IntroName", "Address", "Outro"], "{xml}");
    assert_eq!(inside_control(&xml), ["Address"], "{xml}");
}

#[test]
fn a_table_whose_cells_span_more_columns_than_its_grid_is_laid_out() {
    // Catches: a document failing to open because a row spans more columns than `w:tblGrid` lists, or one of its widths
    // or spans is not a number a table can have (#882).
    let cell = |span: &str| {
        format!(
            r#"<w:tc><w:tcPr><w:gridSpan w:val="{span}"/></w:tcPr>{}</w:tc>"#,
            para("In the cell")
        )
    };
    for (grid, span) in [
        ("1440", "3"),
        ("abc", "1"),
        ("1440", "0"),
        ("1440", "4294967295"),
    ] {
        let body = format!(
            r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="{grid}"/><w:gridCol w:w="1440"/></w:tblGrid><w:tr>{}{}</w:tr></w:tbl>{}"#,
            cell(span),
            cell("1"),
            para("After")
        );
        let laid = nitro_xml_docx::dump::dump_docx_layout(&docx(&body)).expect("lays out");
        assert!(
            laid.contains("In the cell") || laid.contains("cell"),
            "{laid}"
        );
    }
}

/// A table whose second row, one cell and one cell's paragraph each sit in a content control.
fn wrapped_table() -> String {
    let cell = |inner: &str| format!("<w:tc><w:tcPr><w:tcW w:w=\"2400\"/></w:tcPr>{inner}</w:tc>");
    let sdt = |tag: &str, inner: &str| {
        format!(
            r#"<w:sdt><w:sdtPr><w:tag w:val="{tag}"/></w:sdtPr><w:sdtContent>{inner}</w:sdtContent></w:sdt>"#
        )
    };
    format!(
        r#"{}<w:tbl><w:tblGrid><w:gridCol w:w="2400"/><w:gridCol w:w="2400"/></w:tblGrid><w:tr>{}{}</w:tr>{}</w:tbl>{}<w:sectPr/>"#,
        para("Intro"),
        cell(&sdt("in-cell", &para("Client name"))),
        sdt("cell", &cell(&para("Acme"))),
        sdt(
            "row",
            &format!("<w:tr>{}{}</w:tr>", cell(&para("Fee")), cell(&para("100")))
        ),
        para("Outro")
    )
}

fn cell_texts(h: &DocxHost) -> Vec<Vec<String>> {
    let table = h.blocks.iter().find(|b| b["type"] == "table").unwrap();
    let text = |cell: &Value| -> String {
        cell["paragraphs"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|p| p["runs"].as_array().unwrap())
            .filter_map(|r| r["text"].as_str())
            .collect()
    };
    let rows = table["rows"].as_array().unwrap();
    rows.iter()
        .map(|r| r.as_array().unwrap().iter().map(text).collect())
        .collect()
}

#[test]
fn text_in_content_controls_inside_a_table_shows_and_saves_in_its_control() {
    // Catches: a form's filled-in fields missing from the page when their content control sits in a table
    // cell, around a cell or around a row (#1390), and an edit there dropping the control on save.
    let bytes = docx(&wrapped_table());
    let mut h = DocxHost::open(&bytes).unwrap();
    assert_eq!(cell_texts(&h), [["Client name", "Acme"], ["Fee", "100"]]);
    let n = h.blocks.len();
    let mut r = CommandRegistry::new();
    register_docx_command_registry(&mut r);
    // The four cell paragraphs are addressed after the top-level blocks.
    for (k, text) in ["A: ", "B: ", "C: ", "D: "].iter().enumerate() {
        r.run(
            "insertText",
            &mut h,
            &json!({ "blockIndex": n + k, "offset": 0, "text": text }),
        )
        .expect("insertText");
    }
    let saved = save_docx(&h, &bytes).expect("save");
    let again = DocxHost::open(&saved).unwrap();
    assert_eq!(
        cell_texts(&again),
        [["A: Client name", "B: Acme"], ["C: Fee", "D: 100"]]
    );
    let xml = Package::open(&saved)
        .unwrap()
        .text("word/document.xml")
        .unwrap()
        .unwrap()
        .to_owned();
    for (tag, held) in [("in-cell", "A: "), ("cell", "B: "), ("row", "C: ")] {
        let at = xml.find(&format!("w:val=\"{tag}\"")).expect(tag);
        let end = at + xml[at..].find("</w:sdt>").unwrap();
        assert!(xml[at..end].contains(held), "{tag}: {}", &xml[at..end]);
    }
}
