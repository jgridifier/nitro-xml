// SPDX-License-Identifier: MIT
//! Paragraphs holding equations: editing the text around one saves with the equation where it was.

use nitro_xml_docx::edit::host::DocxHost;
use nitro_xml_docx::edit::register_docx_command_registry;
use nitro_xml_docx::save_docx;
use nitro_xml_opc::edit::CommandRegistry;
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::write::PackageWriter;
use serde_json::json;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

fn docx(paragraph_inner: &str) -> Vec<u8> {
    let base = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/docx/pages_10.docx"),
    )
    .unwrap();
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}" xmlns:m="{M}"><w:body><w:p>{paragraph_inner}</w:p></w:body></w:document>"#
    );
    let mut w = PackageWriter::open(base.as_slice()).unwrap();
    w.add_text("word/document.xml", xml, None);
    w.finish().unwrap()
}

fn body(bytes: &[u8]) -> String {
    Package::open(bytes)
        .unwrap()
        .text("word/document.xml")
        .unwrap()
        .unwrap()
        .to_owned()
}

// Catches: typing in a paragraph that holds an inline equation saving the equation moved to the end of the paragraph
// (the writer lays the new runs out where the first old run was and leaves the equation behind them).
#[test]
fn catches_typing_beside_inline_equation_moving_it() {
    let bytes = docx(concat!(
        r#"<w:r><w:t xml:space="preserve">Let </w:t></w:r>"#,
        r#"<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>"#,
        r#"<w:r><w:t xml:space="preserve"> be small.</w:t></w:r>"#,
    ));
    let mut r = CommandRegistry::new();
    register_docx_command_registry(&mut r);
    let mut h = DocxHost::open(&bytes).unwrap();
    let runs = h.blocks[0]["runs"].as_array().unwrap().clone();
    assert!(runs[1].get("equation").is_some(), "{runs:?}");
    r.run(
        "insertText",
        &mut h,
        &json!({"blockIndex": 0, "offset": 0, "text": "Now l"}),
    )
    .unwrap();
    r.run(
        "insertText",
        &mut h,
        &json!({"blockIndex": 0, "offset": 9, "text": "Q"}),
    )
    .unwrap();
    let saved = save_docx(&h, &bytes).expect("save");
    let xml = body(&saved);
    let eq = xml.find("<m:oMath>").expect("equation kept");
    let after = xml.find("be small").expect("text");
    assert!(
        eq < after,
        "the equation stays before the text after it: {xml}"
    );
    assert_eq!(xml.matches("<m:oMath>").count(), 1, "{xml}");
}

// Catches: a changed or added equation refusing the paragraph ("unsupported inline content") or saving the old one,
// and a paragraph with an equation and nothing else edited losing it.
#[test]
fn catches_changed_or_added_equation_not_saving() {
    let bytes = docx(concat!(
        r#"<w:r><w:t xml:space="preserve">Area: </w:t></w:r>"#,
        r#"<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>"#,
    ));
    let mut h = DocxHost::open(&bytes).unwrap();
    let new_eq = r#"<m:oMath><m:r><m:t>A=πr</m:t></m:r><m:sSup><m:e><m:r><m:t>r</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup></m:oMath>"#;
    h.blocks[0]["runs"][1]["equation"]["omml"] = json!(new_eq);
    let added = json!({ "text": "", "equation": { "omml": "<m:oMath><m:r><m:t>y</m:t></m:r></m:oMath>", "display": false } });
    h.blocks[0]["runs"].as_array_mut().unwrap().push(added);
    h.mark_touched(0);
    let saved = save_docx(&h, &bytes).expect("save");
    let xml = body(&saved);
    assert!(
        xml.contains("<m:t>A=πr</m:t>") && !xml.contains("<m:t>x</m:t>"),
        "{xml}"
    );
    assert!(xml.contains("<m:t>y</m:t>"), "{xml}");
    let again = DocxHost::open(&saved).unwrap();
    let runs = again.blocks[0]["runs"].as_array().unwrap();
    assert_eq!(
        runs.iter().filter(|r| r.get("equation").is_some()).count(),
        2,
        "{runs:?}"
    );
}
