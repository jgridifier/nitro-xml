// SPDX-License-Identifier: MIT
//! Comment edits saved to a package and read back: parts, relationships, content types and the
//! range markers in `word/document.xml`.

use nitro_xml_docx::comment_model::list_threads;
use nitro_xml_docx::edit::host::DocxHost;
use nitro_xml_docx::edit::register_docx_command_registry;
use nitro_xml_docx::save_docx;
use nitro_xml_opc::edit::CommandRegistry;
use nitro_xml_opc::opc::Package;
use serde_json::{json, Value};

fn fixture(name: &str) -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures")
        .join(name);
    std::fs::read(p).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn registry() -> CommandRegistry {
    let mut r = CommandRegistry::new();
    register_docx_command_registry(&mut r);
    r
}

fn run(r: &CommandRegistry, h: &mut DocxHost, cmd: &str, args: Value) {
    r.run(cmd, h, &args)
        .unwrap_or_else(|e| panic!("{cmd} failed: {e}"));
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    Package::open(bytes)
        .unwrap()
        .text(name)
        .unwrap()
        .map(str::to_owned)
}

fn threads(bytes: &[u8]) -> Vec<Value> {
    let h = DocxHost::open(bytes).expect("reopen");
    list_threads(&h.blocks, h.comments.as_deref().unwrap_or(&[]))
}

#[test]
fn catches_new_comments_part_missing_its_rel_content_type_or_thread_links() {
    // Catches: a document with no comments part saving a comment that Word cannot open
    // (part without relationship or content type), or a reply and a resolved flag that come back
    // as unrelated, open comments because commentsExtended.xml was not written.
    let bytes = fixture("generated/docx/pages_10.docx");
    assert!(part(&bytes, "word/comments.xml").is_none());
    let r = registry();
    let mut h = DocxHost::open(&bytes).unwrap();
    let first = h.blocks[0]["id"].as_str().unwrap().to_owned();
    run(
        &r,
        &mut h,
        "commentAddRange",
        json!({
            "range": {"start": {"paragraph": first, "offset": 0}, "end": {"paragraph": first, "offset": 4}},
            "author": "Ada", "initials": "A", "date": "2026-01-02T03:04:05Z", "text": "look <here> & \"there\"",
        }),
    );
    let root = h.comments.as_ref().unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    run(
        &r,
        &mut h,
        "commentReply",
        json!({"parentId": root, "author": "Bo", "text": "agreed", "date": "2026-01-03T00:00:00Z"}),
    );
    run(
        &r,
        &mut h,
        "commentResolve",
        json!({"id": root, "done": true}),
    );
    let saved = save_docx(&h, &bytes).expect("save");

    let mut pkg = Package::open(&saved).unwrap();
    let ct = pkg.text("[Content_Types].xml").unwrap().unwrap().to_owned();
    assert!(
        ct.contains("/word/comments.xml") && ct.contains("/word/commentsExtended.xml"),
        "{ct}"
    );
    let rels = pkg.rels("word/document.xml").unwrap().clone();
    for ty in ["relationships/comments", "relationships/commentsExtended"] {
        assert!(
            rels.values().any(|r| r.type_.ends_with(ty)),
            "missing rel {ty}"
        );
    }
    let doc = part(&saved, "word/document.xml").unwrap();
    assert_eq!(
        doc.matches("<w:commentRangeStart").count(),
        2,
        "parent and reply each get a range"
    );
    assert_eq!(doc.matches("<w:commentReference").count(), 2);

    let t = threads(&saved);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0]["text"], "look <here> & \"there\"");
    assert_eq!(
        t[0]["excerpt"],
        h.blocks[0]["runs"][0]["text"]
            .as_str()
            .map(|s| &s[..4])
            .unwrap()
    );
    assert_eq!(t[0]["resolved"], true);
    assert_eq!(t[0]["replies"].as_array().unwrap().len(), 1);
    assert_eq!(t[0]["replies"][0]["author"], "Bo");
}

#[test]
fn catches_delete_leaving_markers_durable_ids_or_other_comments_changed() {
    // Catches: deleting a thread in a Word-authored file leaving its range markers, its
    // commentsIds / commentsExtensible entries, or rewriting the comments it did not touch.
    let bytes = fixture("real/docx/python-docx-comments-rich-para.docx");
    let before = part(&bytes, "word/comments.xml").unwrap();
    let r = registry();
    let mut h = DocxHost::open(&bytes).unwrap();
    run(
        &r,
        &mut h,
        "commentReply",
        json!({"parentId": "1", "author": "Ada", "text": "r1"}),
    );
    run(&r, &mut h, "commentDelete", json!({"id": "1"}));
    let saved = save_docx(&h, &bytes).expect("save");
    let doc = part(&saved, "word/document.xml").unwrap();
    assert!(
        !doc.contains("w:id=\"1\""),
        "markers of the deleted thread remain"
    );
    for keep in ["0", "2", "4"] {
        assert!(
            doc.contains(&format!("<w:commentRangeStart w:id=\"{keep}\"")),
            "lost comment {keep}"
        );
    }
    let after = part(&saved, "word/comments.xml").unwrap();
    let span = |xml: &str, id: &str| {
        let a = xml
            .find(&format!("<w:comment w:id=\"{id}\""))
            .unwrap_or_else(|| panic!("no {id}"));
        xml[a..a + xml[a..].find("</w:comment>").unwrap()].to_owned()
    };
    for keep in ["0", "2", "4"] {
        assert_eq!(
            span(&before, keep),
            span(&after, keep),
            "comment {keep} was rewritten"
        );
    }
    assert!(!after.contains("w:id=\"1\""));
    let ids = part(&saved, "word/commentsIds.xml").unwrap();
    let ids_before = part(&bytes, "word/commentsIds.xml").unwrap();
    assert_eq!(
        ids.matches("commentId ").count() + 1,
        ids_before.matches("commentId ").count()
    );
    assert_eq!(threads(&saved).len(), 3);
}

#[test]
fn catches_typing_inside_a_comment_range_losing_the_comment_or_its_edges() {
    // Catches: editing a commented paragraph failing to save (unsupported inline content), or
    // moving the range markers so the comment ends up around nothing.
    let bytes = fixture("real/docx/poi-testComment.docx");
    let r = registry();
    let mut h = DocxHost::open(&bytes).unwrap();
    let before = list_threads(&h.blocks, h.comments.as_deref().unwrap());
    assert_eq!(before[0]["excerpt"], "comment");
    run(
        &r,
        &mut h,
        "insertText",
        json!({"blockIndex": 0, "offset": 13, "text": "XY"}),
    );
    run(
        &r,
        &mut h,
        "commentEdit",
        json!({"id": "0", "author": "poi", "text": "changed"}),
    );
    let saved = save_docx(&h, &bytes).expect("save");
    let t = threads(&saved);
    assert_eq!(t.len(), 1);
    assert!(
        t[0]["excerpt"].as_str().unwrap().contains("XY"),
        "{}",
        t[0]["excerpt"]
    );
    assert_eq!(t[0]["text"], "changed");
    assert!(
        part(&saved, "word/commentsIds.xml").is_some()
            && part(&saved, "word/commentsExtensible.xml").is_some()
    );
}
