// SPDX-License-Identifier: MIT
//! Typing in a paragraph that holds a hyperlink saves, and the link keeps its target.

use nitro_xml_docx::edit::host::DocxHost;
use nitro_xml_docx::edit::register_docx_command_registry;
use nitro_xml_docx::save_docx;
use nitro_xml_opc::edit::CommandRegistry;
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::write::PackageWriter;
use serde_json::{json, Value};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const LINK_REL: &str = r#"<Relationship Id="rId90" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/a" TargetMode="External"/>"#;

fn docx(paragraph_inner: &str) -> Vec<u8> {
    let base = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/docx/pages_10.docx"),
    )
    .unwrap();
    let rels = Package::open(&base)
        .unwrap()
        .text("word/_rels/document.xml.rels")
        .unwrap()
        .unwrap()
        .replace("</Relationships>", &format!("{LINK_REL}</Relationships>"));
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}" xmlns:r="{R}"><w:body><w:p>{paragraph_inner}</w:p></w:body></w:document>"#
    );
    let mut w = PackageWriter::open(base.as_slice()).unwrap();
    w.add_text("word/document.xml", xml, None);
    w.add_text("word/_rels/document.xml.rels", rels, None);
    w.finish().unwrap()
}

fn edit(bytes: &[u8], cmd: &str, args: Value) -> Result<Vec<u8>, String> {
    let mut r = CommandRegistry::new();
    register_docx_command_registry(&mut r);
    let mut h = DocxHost::open(bytes).unwrap();
    r.run(cmd, &mut h, &args).map_err(|e| format!("{e:?}"))?;
    save_docx(&h, bytes)
}

fn runs(bytes: &[u8]) -> Vec<(String, Option<Value>)> {
    let h = DocxHost::open(bytes).unwrap();
    h.blocks[0]["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["text"].as_str().unwrap_or("").to_owned(),
                r.get("link").cloned(),
            )
        })
        .collect()
}

fn document_xml(bytes: &[u8]) -> String {
    Package::open(bytes)
        .unwrap()
        .text("word/document.xml")
        .unwrap()
        .unwrap()
        .to_owned()
}

#[test]
fn typing_beside_and_inside_a_link_keeps_the_link_and_its_target() {
    // Catches: a paragraph with a w:hyperlink failing to save ("unsupported inline content"), or
    // the rewrite dropping the hyperlink wrapper so the text stops being a link.
    let bytes = docx(concat!(
        r#"<w:r><w:t xml:space="preserve">See </w:t></w:r>"#,
        r#"<w:hyperlink r:id="rId90" w:history="1"><w:r><w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t>the site</w:t></w:r></w:hyperlink>"#,
        r#"<w:r><w:t xml:space="preserve"> or </w:t></w:r>"#,
        r#"<w:hyperlink w:anchor="top"><w:r><w:t>the top</w:t></w:r></w:hyperlink>"#,
    ));
    let before = runs(&bytes);
    assert_eq!(before.len(), 4);
    let (site_link, top_link) = (before[1].1.clone(), before[3].1.clone());
    assert!(site_link.is_some() && top_link.is_some());

    let saved = edit(
        &bytes,
        "insertText",
        json!({"blockIndex": 0, "offset": 0, "text": "ZQ"}),
    )
    .expect("save after typing before the link");
    let after = runs(&saved);
    assert_eq!(after[0].0, "ZQSee ");
    assert_eq!((after[1].0.as_str(), &after[1].1), ("the site", &site_link));
    assert_eq!((after[3].0.as_str(), &after[3].1), ("the top", &top_link));
    let xml = document_xml(&saved);
    assert!(
        xml.contains(r#"r:id="rId90""#) && xml.contains(r#"w:anchor="top""#),
        "{xml}"
    );

    // Typing inside the link text keeps it inside the link.
    let saved = edit(
        &bytes,
        "insertText",
        json!({"blockIndex": 0, "offset": 8, "text": "new "}),
    )
    .expect("save after typing in the link");
    let after = runs(&saved);
    assert_eq!(
        (after[1].0.as_str(), &after[1].1),
        ("the new site", &site_link)
    );
    // Negative control: the plain runs around the links stay plain.
    assert_eq!(after[0].1, None);
    assert_eq!(after[2].1, None);
}
