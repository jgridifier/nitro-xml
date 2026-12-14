// SPDX-License-Identifier: MIT
//! Typing in a paragraph that holds a field (PAGE, a cross-reference) or a symbol saves, and the
//! field markup comes back unchanged.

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

#[test]
fn typing_beside_a_field_keeps_the_field_markup() {
    // Catches: a paragraph with a complex field (w:fldChar / w:instrText) or a w:sym refusing to
    // save after typing, or the writer turning the field characters into empty text.
    let field = concat!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        r#"<w:r><w:t>7</w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
    );
    let sym = r#"<w:r><w:sym w:font="Wingdings" w:char="F0E8"/></w:r>"#;
    let bytes = docx(&format!(
        r#"<w:r><w:t xml:space="preserve">Page </w:t></w:r>{field}{sym}"#
    ));
    let saved = type_at_start(&bytes).expect("save");
    let xml = Package::open(&saved)
        .unwrap()
        .text("word/document.xml")
        .unwrap()
        .unwrap()
        .to_owned();
    assert!(xml.contains("ZQPage "), "{xml}");
    assert!(xml.contains(field), "field markup changed: {xml}");
    assert!(
        xml.contains(r#"w:char="F0E8""#) && xml.contains(r#"w:font="Wingdings""#),
        "symbol changed: {xml}"
    );
}

#[test]
fn a_run_the_writer_cannot_copy_is_still_refused() {
    // Negative control: ruby (phonetic guide) text is neither rebuilt nor copied, so the
    // paragraph must still be refused rather than saved without it.
    let bytes = docx(concat!(
        r#"<w:r><w:t>a</w:t></w:r>"#,
        r#"<w:r><w:ruby><w:rubyPr/><w:rt><w:r><w:t>x</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>y</w:t></w:r></w:rubyBase></w:ruby></w:r>"#,
    ));
    let err = type_at_start(&bytes).expect_err("ruby run");
    assert!(err.contains("unsupported inline content"), "{err}");
}
