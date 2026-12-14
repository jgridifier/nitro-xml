// SPDX-License-Identifier: MIT
// Catches: paragraph ids that do not survive a save (#698): Word's w14:paraId dropped or renamed,
// files without ids getting none, a split copying its id onto both halves, or an edit addressed
// by paraId landing on the wrong paragraph.

use std::collections::HashSet;

use nitro_xml_docx::editor::DocxEditor;
use nitro_xml_docx::para_ids::{for_each_body_paragraph, parse_para_id};
use nitro_xml_docx::save_docx;
use nitro_xml_opc::opc::Package;
use serde_json::{json, Value};

fn fixture(rel: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures")
            .join(rel),
    )
    .unwrap()
}

/// (paraId, plain text) of every body paragraph, table cells included, in document order.
fn ids(editor: &DocxEditor) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for_each_body_paragraph(&editor.session.host.blocks, &mut |p: &Value| {
        let text: String = p["runs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r["text"].as_str())
            .collect();
        out.push((p["paraId"].as_str().unwrap_or("").to_owned(), text));
    });
    out
}

fn assert_valid_unique(list: &[(String, String)]) {
    let set: HashSet<_> = list.iter().map(|(id, _)| id).collect();
    assert_eq!(set.len(), list.len(), "repeated ids: {list:?}");
    assert!(
        list.iter().all(|(id, _)| parse_para_id(id).is_some()),
        "invalid ids: {list:?}"
    );
}

fn first_text_paragraph(list: &[(String, String)]) -> usize {
    list.iter()
        .position(|(_, t)| t.chars().count() > 3)
        .expect("a paragraph with text")
}

fn roundtrip(rel: &str) {
    let bytes = fixture(rel);
    let mut ed = DocxEditor::open(&bytes).unwrap();
    let opened = ids(&ed);
    assert_valid_unique(&opened);

    // Address by paraId: type at the start of a paragraph found by id, split one in the middle
    // and one at its start.
    let target = first_text_paragraph(&opened);
    let (tid, ttext) = opened[target].clone();
    ed.dispatch_command(
        "insertText",
        &json!({"paraId": tid, "offset": 0, "text": "Z"}),
    )
    .unwrap();
    let after_insert = ids(&ed);
    let row = after_insert.iter().find(|(id, _)| *id == tid).unwrap();
    assert_eq!(
        row.1,
        format!("Z{ttext}"),
        "insertText by paraId hit the wrong paragraph"
    );

    ed.dispatch_command("splitParagraph", &json!({"paraId": tid, "offset": 2}))
        .unwrap();
    let after_split = ids(&ed);
    assert_valid_unique(&after_split);
    let kept = after_split.iter().find(|(id, _)| *id == tid).unwrap();
    assert!(
        format!("Z{ttext}").starts_with(&kept.1),
        "split moved the id off the left half: {kept:?}"
    );

    ed.dispatch_command("splitParagraph", &json!({"paraId": tid, "offset": 0}))
        .unwrap();
    let after_front = ids(&ed);
    assert_valid_unique(&after_front);
    let kept = after_front.iter().find(|(id, _)| *id == tid).unwrap();
    assert!(
        !kept.1.is_empty(),
        "Enter at the start took the id away from the text"
    );

    // Unknown ids are refused, not guessed.
    assert!(ed
        .dispatch_command(
            "insertText",
            &json!({"paraId": "7FFFFFFE", "offset": 0, "text": "Q"})
        )
        .is_err());

    // Every id comes back after a save and a fresh open; untouched paragraphs keep theirs.
    let saved = save_docx(&ed.session.host, &bytes).unwrap();
    let reopened = ids(&DocxEditor::open(&saved).unwrap());
    assert_eq!(
        reopened, after_front,
        "{rel}: ids or text changed across save"
    );
    for (id, _) in &opened {
        assert!(
            reopened.iter().any(|(r, _)| r == id),
            "{rel}: opened id {id} lost on save"
        );
    }
    let xml = Package::open(&saved)
        .unwrap()
        .text("word/document.xml")
        .unwrap()
        .unwrap()
        .to_owned();
    assert!(xml.contains("w14:paraId="), "{rel}");
    assert!(xml.contains("xmlns:w14="), "{rel}");
    let ignorable = xml
        .split("mc:Ignorable=\"")
        .nth(1)
        .map(|s| s[..s.find('"').unwrap()].to_owned());
    assert!(
        ignorable.is_some_and(|v| v.split_whitespace().any(|t| t == "w14")),
        "{rel}: w14 not ignorable"
    );

    // Undo brings back the ids as they were before the edit.
    ed.session.undo().unwrap();
    assert_eq!(ids(&ed), after_split);
}

#[test]
fn ids_from_word_survive_edits_and_save() {
    roundtrip("real/docx/python-docx-comments-rich-para.docx");
    roundtrip("real/docx/python-docx-sct-section-props.docx");
}

#[test]
fn files_without_ids_get_stable_ones() {
    roundtrip("generated/docx/pages_10.docx");
    // Same file, same ids: two sessions agree without talking to each other.
    let bytes = fixture("generated/docx/pages_10.docx");
    assert_eq!(
        ids(&DocxEditor::open(&bytes).unwrap()),
        ids(&DocxEditor::open(&bytes).unwrap())
    );
}
