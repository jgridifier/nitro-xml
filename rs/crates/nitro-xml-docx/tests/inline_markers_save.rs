// SPDX-License-Identifier: MIT
//! Paragraphs with spelling marks, cached page breaks and runs that mix text with tabs and line
//! breaks: typing in them saves instead of failing with "unsupported inline content".

use nitro_xml_docx::edit::host::DocxHost;
use nitro_xml_docx::edit::register_docx_command_registry;
use nitro_xml_docx::save_docx;
use nitro_xml_opc::edit::CommandRegistry;
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::write::PackageWriter;
use serde_json::json;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn docx(paragraph_inner: &str) -> Vec<u8> {
    let base = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/docx/pages_10.docx"),
    )
    .unwrap();
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}"><w:body><w:p>{paragraph_inner}</w:p></w:body></w:document>"#
    );
    let mut w = PackageWriter::open(base.as_slice()).unwrap();
    w.add_text("word/document.xml", xml, None);
    w.finish().unwrap()
}

fn type_at_start(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut r = CommandRegistry::new();
    register_docx_command_registry(&mut r);
    let mut h = DocxHost::open(bytes).unwrap();
    r.run(
        "insertText",
        &mut h,
        &json!({"blockIndex": 0, "offset": 0, "text": "ZQ"}),
    )
    .map_err(|e| format!("{e:?}"))?;
    save_docx(&h, bytes)
}

fn paragraph_text(bytes: &[u8]) -> String {
    let h = DocxHost::open(bytes).unwrap();
    h.blocks[0]["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["text"].as_str().unwrap_or(""))
        .collect()
}

#[test]
fn typing_in_a_paragraph_with_spelling_marks_tabs_and_page_hints_saves() {
    // Catches: the writer refusing the whole paragraph ("unsupported inline content") because of
    // w:proofErr marks, a w:lastRenderedPageBreak hint, or a run holding text + tab + line break,
    // so typing into most real Word documents could not be saved.
    let bytes = docx(concat!(
        r#"<w:proofErr w:type="spellStart"/><w:r><w:t>Helo</w:t></w:r><w:proofErr w:type="spellEnd"/>"#,
        r#"<w:r><w:lastRenderedPageBreak/><w:t xml:space="preserve"> one</w:t><w:tab/><w:t>two</w:t><w:br/><w:t>three</w:t></w:r>"#,
    ));
    assert_eq!(paragraph_text(&bytes), "Helo one\ttwo\nthree");
    let saved = type_at_start(&bytes).expect("save");
    assert_eq!(paragraph_text(&saved), "ZQHelo one\ttwo\nthree");
    let xml = Package::open(&saved)
        .unwrap()
        .text("word/document.xml")
        .unwrap()
        .unwrap()
        .to_owned();
    assert!(xml.contains("<w:tab/>") && xml.contains("<w:br/>"), "{xml}");
}

#[test]
fn a_page_break_sharing_a_run_with_text_is_still_refused() {
    // Negative control: a page break written inside a text run would come back as a plain line
    // break, so that paragraph must still be refused rather than saved wrongly.
    let bytes = docx(r#"<w:r><w:t>before</w:t><w:br w:type="page"/><w:t>after</w:t></w:r>"#);
    let err = type_at_start(&bytes).expect_err("page break inside a text run");
    assert!(err.contains("unsupported inline content"), "{err}");
}
