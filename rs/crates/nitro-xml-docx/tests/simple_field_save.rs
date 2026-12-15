// SPDX-License-Identifier: MIT
//! Typing in a paragraph that holds a simple field (`w:fldSimple`) or a spelling mark inside a
//! tracked insertion saves, and the field comes back unchanged.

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

fn type_at_start(bytes: &[u8]) -> Result<String, String> {
    edit_and_save(
        bytes,
        "insertText",
        json!({"blockIndex": 0, "offset": 0, "text": "ZQ"}),
    )
}

const SIMPLE_FIELD: &str =
    r#"<w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>12</w:t></w:r></w:fldSimple>"#;

#[test]
fn typing_beside_a_simple_field_keeps_the_field() {
    // Catches: a paragraph with a w:fldSimple (a page count, a date) refusing to save after
    // typing ("unsupported inline content"), or the writer dropping or flattening the field.
    let bytes = docx(&format!(
        r#"<w:r><w:t xml:space="preserve">Page 3 of </w:t></w:r>{SIMPLE_FIELD}<w:r><w:t xml:space="preserve"> pages</w:t></w:r>"#
    ));
    let xml = type_at_start(&bytes).expect("save");
    assert!(xml.contains("ZQPage 3 of "), "{xml}");
    assert!(xml.contains(SIMPLE_FIELD), "field changed: {xml}");
    assert!(xml.contains(" pages"), "text after the field: {xml}");
    let field_at = xml.find("fldSimple").unwrap();
    assert!(
        xml.find("ZQPage").unwrap() < field_at && field_at < xml.find(" pages").unwrap(),
        "the field stays between the two runs: {xml}"
    );
}

#[test]
fn replacing_the_text_that_holds_a_simple_field_is_still_refused() {
    // Negative control: setting the paragraph's text removes the field's run from the model, so
    // the writer must refuse rather than save the paragraph without the field or with it doubled.
    let bytes = docx(&format!(r#"<w:r><w:t>a</w:t></w:r>{SIMPLE_FIELD}"#));
    let err = edit_and_save(
        &bytes,
        "setParagraphText",
        json!({"blockIndex": 0, "text": "plain"}),
    )
    .expect_err("field removed");
    assert!(err.contains("unsupported inline content"), "{err}");
}

#[test]
fn typing_in_a_paragraph_with_a_spelling_mark_inside_a_tracked_insertion_saves() {
    // Catches: a w:proofErr inside w:ins refusing the whole paragraph on save.
    let bytes = docx(concat!(
        r#"<w:r><w:t xml:space="preserve">Hello </w:t></w:r>"#,
        r#"<w:ins w:id="1" w:author="A" w:date="2024-01-01T00:00:00Z"><w:proofErr w:type="spellStart"/><w:r><w:t>wrold</w:t></w:r><w:proofErr w:type="spellEnd"/></w:ins>"#,
    ));
    let xml = type_at_start(&bytes).expect("save");
    assert!(xml.contains("ZQHello "), "{xml}");
    assert!(
        xml.contains("<w:ins") && xml.contains("wrold"),
        "the tracked insertion survives: {xml}"
    );
    assert!(
        !xml.contains("proofErr"),
        "stale spelling marks dropped: {xml}"
    );
}
