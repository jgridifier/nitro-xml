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

#[test]
fn catches_comments_without_para_ids_saved_with_empty_or_duplicate_ones() {
    // Catches: a threaded save of a file whose comments carry no w14:paraId writing an empty or
    // repeated paraId (invalid OOXML) in commentsExtended.xml / comments.xml, or panicking.
    let bytes = fixture("real/docx/python-docx-comments-rich-para.docx");
    let mut w = nitro_xml_opc::write::PackageWriter::open(&bytes).unwrap();
    let mut xml = part(&bytes, "word/comments.xml").unwrap();
    while let Some(a) = xml.find(" w14:paraId=\"") {
        let end = a + 13 + xml[a + 13..].find('"').unwrap() + 1;
        xml.replace_range(a..end, "");
    }
    w.replace("word/comments.xml", xml.into_bytes());
    for p in [
        "word/commentsExtended.xml",
        "word/commentsIds.xml",
        "word/commentsExtensible.xml",
    ] {
        w.remove(p);
    }
    let stripped = w.finish().unwrap();
    let r = registry();
    let mut h = DocxHost::open(&stripped).unwrap();
    run(
        &r,
        &mut h,
        "commentReply",
        json!({"parentId": "0", "author": "Ada", "text": "r"}),
    );
    run(
        &r,
        &mut h,
        "commentResolve",
        json!({"id": "0", "done": true}),
    );
    let saved = save_docx(&h, &stripped).expect("save");
    let ext = part(&saved, "word/commentsExtended.xml").unwrap();
    let mut ids: Vec<&str> = ext
        .split("w15:paraId=\"")
        .skip(1)
        .map(|s| s.split('"').next().unwrap())
        .collect();
    let n = ids.len();
    assert_eq!(
        n,
        threads(&saved)
            .iter()
            .map(|t| 1 + t["replies"].as_array().unwrap().len())
            .sum::<usize>()
    );
    assert!(ids.iter().all(|i| !i.is_empty()), "empty paraId: {ext}");
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), n, "duplicate paraId: {ext}");
    let comments = part(&saved, "word/comments.xml").unwrap();
    for id in ids {
        assert!(
            comments.contains(&format!("w14:paraId=\"{id}\"")),
            "{id} not on a comment paragraph"
        );
    }
}

#[test]
fn catches_resolved_or_reply_written_for_a_multi_paragraph_comment_not_reading_back() {
    // Catches: entries keyed by a paragraph the reader does not link through (Word links through
    // the last paragraph), so a resolve or reply on a multi-line comment of ours vanished on reopen.
    let bytes = fixture("generated/docx/pages_10.docx");
    let r = registry();
    let mut h = DocxHost::open(&bytes).unwrap();
    let para = h.blocks[0]["id"].as_str().unwrap().to_owned();
    run(
        &r,
        &mut h,
        "commentAddRange",
        json!({"author": "Ada", "text": "line one\nline two",
               "range": {"start": {"paragraph": para, "offset": 0}, "end": {"paragraph": para, "offset": 4}}}),
    );
    let id = h.comments.as_ref().unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    run(
        &r,
        &mut h,
        "commentReply",
        json!({"parentId": id, "author": "Bo", "text": "ok"}),
    );
    run(
        &r,
        &mut h,
        "commentResolve",
        json!({"id": id, "done": true}),
    );
    let saved = save_docx(&h, &bytes).expect("save");
    let t = threads(&saved);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0]["resolved"], true, "resolved state lost on reopen");
    assert_eq!(
        t[0]["replies"].as_array().unwrap().len(),
        1,
        "reply lost on reopen"
    );
}

/// A Word-authored thread: a two-paragraph parent whose `commentEx` is keyed on its LAST
/// paragraph (`7AD47A87`) and is resolved, plus a one-paragraph reply (`0000AA01`).
fn word_thread() -> Vec<u8> {
    let bytes = fixture("real/docx/poi-testComment.docx");
    let mut w = nitro_xml_opc::write::PackageWriter::open(&bytes).unwrap();
    let mut comments = part(&bytes, "word/comments.xml").unwrap();
    let reply = "<w:comment w:id=\"1\" w:author=\"Bo\" w:initials=\"B\"><w:p w14:paraId=\"0000AA01\"><w:r><w:t>agreed</w:t></w:r></w:p></w:comment>";
    comments = comments.replace("</w:comments>", &format!("{reply}</w:comments>"));
    w.replace("word/comments.xml", comments.into_bytes());
    let ext = part(&bytes, "word/commentsExtended.xml")
        .unwrap()
        .replace(
            "<w15:commentEx w15:paraId=\"7AD47A87\" w15:done=\"0\"/>",
            "<w15:commentEx w15:paraId=\"7AD47A87\" w15:done=\"1\"/><w15:commentEx w15:paraId=\"0000AA01\" w15:paraIdParent=\"7AD47A87\" w15:done=\"0\"/>",
        );
    assert!(ext.contains("0000AA01"));
    w.replace("word/commentsExtended.xml", ext.into_bytes());
    w.finish().unwrap()
}

fn entries(bytes: &[u8]) -> Vec<String> {
    let ext = part(bytes, "word/commentsExtended.xml").unwrap();
    ext.split("<w15:commentEx ")
        .skip(1)
        .map(|e| e.split("/>").next().unwrap().to_owned())
        .collect()
}

#[test]
fn catches_word_multi_paragraph_thread_losing_replies_or_resolved_state_on_view_or_save() {
    // Catches: a thread whose parent has several paragraphs (Word keys commentEx on the LAST
    // one) showing no reply and no resolved state, or a save keying the entries on the first
    // paragraph so Word reads them as unlinked, or a save that rewrites an untouched file.
    let bytes = word_thread();
    let r = registry();
    let h = DocxHost::open(&bytes).unwrap();
    let t = list_threads(&h.blocks, h.comments.as_deref().unwrap());
    assert_eq!(t.len(), 1);
    assert_eq!(t[0]["resolved"], true);
    assert_eq!(t[0]["replies"].as_array().unwrap().len(), 1);
    assert_eq!(
        save_docx(&h, &bytes).expect("save"),
        bytes,
        "no edits must keep bytes"
    );

    // Reply: the new entry points at the parent's last paragraph; the parent entry is kept once.
    let mut h = DocxHost::open(&bytes).unwrap();
    run(
        &r,
        &mut h,
        "commentReply",
        json!({"parentId": "0", "author": "Cy", "text": "me too"}),
    );
    let saved = save_docx(&h, &bytes).expect("save");
    let e = entries(&saved);
    assert_eq!(e.len(), 3, "{e:?}");
    assert!(e
        .iter()
        .any(|x| x.contains("paraId=\"7AD47A87\" w15:done=\"1\"")));
    assert_eq!(
        e.iter()
            .filter(|x| x.contains("paraIdParent=\"7AD47A87\""))
            .count(),
        2
    );
    assert!(
        !e.iter().any(|x| x.contains("61B76416")),
        "first-paragraph key written"
    );
    assert_eq!(threads(&saved)[0]["replies"].as_array().unwrap().len(), 2);

    // Resolve flips `done` on the last-paragraph entry.
    let mut h = DocxHost::open(&bytes).unwrap();
    run(
        &r,
        &mut h,
        "commentResolve",
        json!({"id": "0", "done": false}),
    );
    let saved = save_docx(&h, &bytes).expect("save");
    assert!(entries(&saved)
        .iter()
        .any(|x| x.contains("paraId=\"7AD47A87\" w15:done=\"0\"")));
    assert_eq!(threads(&saved)[0]["resolved"], false);

    // Editing to a different paragraph count moves the key to the new last paragraph and the
    // reply still points at it.
    let mut h = DocxHost::open(&bytes).unwrap();
    run(
        &r,
        &mut h,
        "commentEdit",
        json!({"id": "0", "author": "poi", "text": "one\ntwo\nthree"}),
    );
    let saved = save_docx(&h, &bytes).expect("save");
    let xml = part(&saved, "word/comments.xml").unwrap();
    let keyed = xml.find("w14:paraId=\"7AD47A87\"").expect("key kept");
    assert!(xml[keyed..].contains("three") && !xml[..keyed].contains("three"));
    assert_eq!(xml.matches("w14:paraId=\"7AD47A87\"").count(), 1);
    let e = entries(&saved);
    assert!(e
        .iter()
        .any(|x| x.contains("paraId=\"7AD47A87\" w15:done=\"1\"")));
    assert!(e.iter().any(|x| x.contains("paraIdParent=\"7AD47A87\"")));
    let t = threads(&saved);
    assert_eq!(
        (
            t[0]["resolved"].clone(),
            t[0]["replies"].as_array().unwrap().len()
        ),
        (json!(true), 1)
    );

    // Delete drops the thread's entries.
    let mut h = DocxHost::open(&bytes).unwrap();
    run(&r, &mut h, "commentDelete", json!({"id": "0"}));
    let saved = save_docx(&h, &bytes).expect("save");
    assert!(entries(&saved).is_empty(), "{:?}", entries(&saved));
}
