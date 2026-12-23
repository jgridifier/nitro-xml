// SPDX-License-Identifier: MIT
//! Text inside inline content controls (`w:sdt`), smart tags and custom XML is shown (#1390), and
//! typing beside one saves with the wrapper unchanged.

use nitro_xml_docx::edit::host::DocxHost;
use nitro_xml_docx::edit::register_docx_command_registry;
use nitro_xml_docx::save_docx;
use nitro_xml_opc::edit::CommandRegistry;
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::write::PackageWriter;
use serde_json::{json, Value};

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

fn shown_text(bytes: &[u8]) -> String {
    let h = DocxHost::open(bytes).unwrap();
    h.blocks[0]["runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
        .collect()
}

fn edit_and_save(bytes: &[u8], command: &str, args: Value) -> Result<String, String> {
    let mut r = CommandRegistry::new();
    register_docx_command_registry(&mut r);
    let mut h = DocxHost::open(bytes).unwrap();
    r.run(command, &mut h, &args)
        .map_err(|e| format!("{e:?}"))?;
    let saved = save_docx(&h, bytes)?;
    Ok(Package::open(&saved)
        .unwrap()
        .text("word/document.xml")
        .unwrap()
        .unwrap()
        .to_owned())
}

const SMART_TAG: &str = r#"<w:smartTag w:element="metricconverter" w:uri="urn:schemas-microsoft-com:office:smarttags"><w:smartTagPr><w:attr w:name="ProductID" w:val="2003 г"/></w:smartTagPr><w:r><w:t>2003 г</w:t></w:r></w:smartTag>"#;
const CONTROL: &str = r#"<w:sdt><w:sdtPr><w:alias w:val="Name"/></w:sdtPr><w:sdtContent><w:r><w:t xml:space="preserve">Ada </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>Lovelace</w:t></w:r></w:sdtContent></w:sdt>"#;
const CUSTOM_XML: &str =
    r#"<w:customXml w:element="city"><w:r><w:t>Paris</w:t></w:r></w:customXml>"#;

#[test]
fn text_inside_smart_tags_content_controls_and_custom_xml_is_shown() {
    // Catches: the reader dropping the runs of w:smartTag, inline w:sdt and w:customXml, so Word
    // shows "In 2003 г Ada Lovelace was in Paris" and nitro shows "In  was in ".
    let bytes = docx(&format!(
        r#"<w:r><w:t xml:space="preserve">In </w:t></w:r>{SMART_TAG}<w:r><w:t xml:space="preserve"> </w:t></w:r>{CONTROL}<w:r><w:t xml:space="preserve"> was in </w:t></w:r>{CUSTOM_XML}"#
    ));
    assert_eq!(shown_text(&bytes), "In 2003 г Ada Lovelace was in Paris");
}

#[test]
fn typing_beside_a_content_control_keeps_it_whole() {
    // Catches: a paragraph with an inline content control or smart tag refusing to save after
    // typing, or the writer flattening the control into plain runs or writing its text twice.
    let bytes = docx(&format!(
        r#"<w:r><w:t xml:space="preserve">Dear </w:t></w:r>{CONTROL}<w:r><w:t xml:space="preserve">, see </w:t></w:r>{SMART_TAG}"#
    ));
    let xml = edit_and_save(
        &bytes,
        "insertText",
        json!({"blockIndex": 0, "offset": 0, "text": "ZQ"}),
    )
    .expect("save");
    assert!(xml.contains("ZQDear "), "{xml}");
    assert!(xml.contains(CONTROL), "content control changed: {xml}");
    assert!(xml.contains(SMART_TAG), "smart tag changed: {xml}");
    assert_eq!(xml.matches("Lovelace").count(), 1, "{xml}");
    let control_at = xml.find("<w:sdt>").unwrap();
    assert!(
        xml.find("ZQDear").unwrap() < control_at && control_at < xml.find(", see ").unwrap(),
        "the control stays between the runs around it: {xml}"
    );
}

#[test]
fn typing_inside_a_content_control_is_refused() {
    // Negative control: the writer can only copy a control back whole, so an edit to its text
    // must be refused rather than saved outside the control or lost.
    let bytes = docx(&format!(
        r#"<w:r><w:t xml:space="preserve">Dear </w:t></w:r>{CONTROL}"#
    ));
    let err = edit_and_save(
        &bytes,
        "insertText",
        json!({"blockIndex": 0, "offset": 7, "text": "ZQ"}),
    )
    .expect_err("an edit inside the control must not save");
    assert!(err.contains("unsupported inline content"), "{err}");
}
