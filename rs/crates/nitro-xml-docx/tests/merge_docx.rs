// SPDX-License-Identifier: MIT
// Catches: a Word three-way merge (#698) that loses either side's edit, lets an edit land on the
// wrong paragraph after the other side inserted or deleted paragraphs, breaks a carried link or
// picture, carries a block whose comment the stored copy lacks, or drops anything silently.

use nitro_xml_docx::editor::DocxEditor;
use nitro_xml_docx::merge3::{merge3, MergeOptions, Prefer};
use nitro_xml_docx::para_ids::for_each_body_paragraph;
use nitro_xml_docx::save_docx;
use nitro_xml_opc::opc::{relationships_part_for, Package};
use nitro_xml_opc::write::PackageWriter;
use serde_json::{json, Value};

fn fixture(rel: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures")
            .join(rel),
    )
    .unwrap()
}

/// Apply editor commands to `bytes` and save, as an app or agent would.
fn edit(bytes: &[u8], cmds: &[(&str, Value)]) -> Vec<u8> {
    let mut ed = DocxEditor::open(bytes).unwrap();
    for (cmd, args) in cmds {
        ed.dispatch_command(cmd, args)
            .unwrap_or_else(|e| panic!("{cmd} {args}: {e:?}"));
    }
    save_docx(&ed.session.host, bytes).unwrap()
}

/// Plain text of every body paragraph, table cells included, in order.
fn texts(bytes: &[u8]) -> Vec<String> {
    let ed = DocxEditor::open(bytes).unwrap();
    let mut out = Vec::new();
    for_each_body_paragraph(&ed.session.host.blocks, &mut |p: &Value| {
        out.push(
            p["runs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r["text"].as_str())
                .collect(),
        );
    });
    out
}

/// Top-level block index of the paragraph whose text is `text`.
fn block_of(bytes: &[u8], text: &str) -> usize {
    let ed = DocxEditor::open(bytes).unwrap();
    ed.session
        .host
        .blocks
        .iter()
        .position(|b| {
            b["type"] == "paragraph"
                && b["runs"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| r["text"].as_str())
                    .collect::<String>()
                    == text
        })
        .unwrap_or_else(|| panic!("no paragraph {text:?}"))
}

fn part_text(bytes: &[u8], part: &str) -> String {
    Package::open(bytes)
        .unwrap()
        .text(part)
        .unwrap()
        .unwrap_or_default()
        .to_owned()
}

/// Rewrite parts of a package with plain string edits, as Word or another tool saving the file.
fn rewrite(bytes: &[u8], f: &dyn Fn(&str, String) -> String, parts: &[&str]) -> Vec<u8> {
    let mut w = PackageWriter::open(bytes).unwrap();
    for part in parts {
        let xml = f(part, part_text(bytes, part));
        w.replace(part, xml.into_bytes());
    }
    w.finish().unwrap()
}

/// What Word does to a file without paragraph ids: every paragraph gets a new random one.
fn word_like_ids(bytes: &[u8], seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(2_654_435_761).max(1);
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state & 0x7FFF_FFFF).max(1)
    };
    let xml = part_text(bytes, "word/document.xml");
    let mut out = String::with_capacity(xml.len() + xml.len() / 4);
    let mut rest = xml.as_str();
    while let Some(at) = rest.find("<w:p") {
        let after = &rest[at + 4..];
        out.push_str(&rest[..at + 4]);
        rest = after;
        if after.starts_with(' ') || after.starts_with('>') || after.starts_with('/') {
            let end = after.find('>').unwrap();
            let tag = &after[..end];
            let id = format!("{:08X}", next());
            if let Some(p) = tag.find("w14:paraId=\"") {
                out.push_str(&tag[..p + 12]);
                out.push_str(&id);
                out.push_str(&tag[p + 20..]);
            } else {
                out.push_str(&format!(" w14:paraId=\"{id}\""));
                out.push_str(tag);
            }
            rest = &after[end..];
        }
    }
    out.push_str(rest);
    if !out.contains("xmlns:w14=") {
        out = out.replacen(
            "<w:document ",
            "<w:document xmlns:w14=\"http://schemas.microsoft.com/office/word/2010/wordml\" ",
            1,
        );
    }
    let mut w = PackageWriter::open(bytes).unwrap();
    w.replace("word/document.xml", out.into_bytes());
    w.finish().unwrap()
}

fn merge(base: &[u8], mine: &[u8], theirs: &[u8], prefer: Prefer) -> (Vec<u8>, Value) {
    let out = merge3(base, mine, theirs, &MergeOptions { prefer }).unwrap();
    (out.bytes, out.report)
}

#[test]
fn edits_to_different_paragraphs_both_survive() {
    let base = fixture("generated/docx/pages_10.docx");
    let mine = edit(
        &base,
        &[(
            "setParagraphText",
            json!({"blockIndex": block_of(&base, "Page 3 seed=4"), "text": "Page 3 from the agent"}),
        )],
    );
    let theirs = edit(
        &base,
        &[(
            "setParagraphText",
            json!({"blockIndex": block_of(&base, "Page 8 seed=4"), "text": "Page 8 from OneDrive"}),
        )],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let t = texts(&bytes);
    assert!(t.contains(&"Page 3 from the agent".to_string()), "{t:?}");
    assert!(t.contains(&"Page 8 from OneDrive".to_string()), "{t:?}");
    assert_eq!(t.len(), texts(&base).len());
    assert_eq!(report["result"], "merged");
    assert_eq!(report["conflictCount"], 0, "{report}");
    assert_eq!(report["applied"]["blocksChanged"], 1, "{report}");
    assert!(
        report["unmerged"].as_array().unwrap().is_empty(),
        "{report}"
    );
}

#[test]
fn same_paragraph_changed_on_both_sides_is_a_conflict() {
    let base = fixture("generated/docx/pages_10.docx");
    let bi = block_of(&base, "Page 5 seed=4");
    let mine = edit(
        &base,
        &[(
            "setParagraphText",
            json!({"blockIndex": bi, "text": "mine"}),
        )],
    );
    let theirs = edit(
        &base,
        &[(
            "setParagraphText",
            json!({"blockIndex": bi, "text": "theirs"}),
        )],
    );

    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let t = texts(&bytes);
    assert!(
        t.contains(&"theirs".into()) && !t.contains(&"mine".into()),
        "{t:?}"
    );
    assert_eq!(report["conflictCount"], 1);
    let c = &report["conflicts"][0];
    assert_eq!(c["kind"], "changedBothSides");
    assert_eq!(c["base"], "Page 5 seed=4");
    assert_eq!(c["mine"], "mine");
    assert_eq!(c["theirs"], "theirs");
    assert_eq!(c["kept"], "theirs");

    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Mine);
    let t = texts(&bytes);
    assert!(
        t.contains(&"mine".into()) && !t.contains(&"theirs".into()),
        "{t:?}"
    );
    assert_eq!(report["conflicts"][0]["kept"], "mine");
}

#[test]
fn inserted_paragraph_lands_after_its_neighbour_when_the_other_side_deleted_above() {
    let base = fixture("generated/docx/pages_10.docx");
    // Mine splits page 6 into two paragraphs; theirs joins pages 1 and its break (a deletion
    // above), so block positions differ between the copies.
    let mine = edit(
        &base,
        &[(
            "splitParagraph",
            json!({"blockIndex": block_of(&base, "Page 6 seed=4"), "offset": 6}),
        )],
    );
    let theirs = edit(
        &base,
        &[(
            "joinParagraphs",
            json!({"blockIndex": block_of(&base, "Page 1 seed=4")}),
        )],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(report["conflictCount"], 0, "{report}");
    let t = texts(&bytes);
    let at = t.iter().position(|s| s == "Page 6").expect("left half");
    assert_eq!(t[at + 1], " seed=4", "{t:?}");
    assert_eq!(t.len(), texts(&theirs).len() + 1, "{t:?}");
    assert!(!t.contains(&"Page 6 seed=4".into()));
}

#[test]
fn deleted_here_changed_there_keeps_theirs_by_default() {
    let base = fixture("generated/docx/pages_10.docx");
    let bi = block_of(&base, "Page 2 seed=4");
    // Mine joins page 2 with the page break after it, which deletes that break paragraph... so
    // instead delete page 2's text block by joining the break before it into page 2.
    let mine = edit(&base, &[("joinParagraphs", json!({"blockIndex": bi - 1}))]);
    let theirs = edit(
        &base,
        &[(
            "setParagraphText",
            json!({"blockIndex": bi, "text": "kept"}),
        )],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert!(texts(&bytes).contains(&"kept".into()));
    assert!(report["conflictCount"].as_u64().unwrap() >= 1, "{report}");
}

#[test]
fn table_cells_changed_on_each_side_merge_cell_by_cell() {
    let base = fixture("generated/docx/pages_10.docx");
    let ed = DocxEditor::open(&base).unwrap();
    let tbl = ed
        .session
        .host
        .blocks
        .iter()
        .position(|b| b["type"] == "table")
        .unwrap();
    let mine = edit(
        &base,
        &[(
            "setTableCellText",
            json!({"blockIndex": tbl, "row": 0, "col": 0, "text": "A mine"}),
        )],
    );
    let theirs = edit(
        &base,
        &[(
            "setTableCellText",
            json!({"blockIndex": tbl, "row": 0, "col": 1, "text": "B theirs"}),
        )],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let t = texts(&bytes);
    assert!(t.contains(&"A mine".into()), "{t:?}");
    assert!(t.contains(&"B theirs".into()), "{t:?}");
    assert_eq!(report["applied"]["tablesMergedByCell"], 1, "{report}");
    assert_eq!(report["conflictCount"], 0, "{report}");
}

/// Comments of a saved file as the editor reads them back (id, author, text, resolved, parentId).
fn comments(bytes: &[u8]) -> Vec<Value> {
    DocxEditor::open(bytes)
        .unwrap()
        .session
        .host
        .comments
        .clone()
        .unwrap_or_default()
}

fn comment<'a>(all: &'a [Value], text: &str) -> &'a Value {
    all.iter()
        .find(|c| c["text"] == text)
        .unwrap_or_else(|| panic!("no comment {text:?} in {all:?}"))
}

/// Comment ids the body of a saved file points at with a `w:commentReference`.
fn referenced_comment_ids(bytes: &[u8]) -> Vec<String> {
    let doc = part_text(bytes, "word/document.xml");
    doc.match_indices("<w:commentReference w:id=\"")
        .map(|(i, m)| {
            let rest = &doc[i + m.len()..];
            rest[..rest.find('"').unwrap()].to_owned()
        })
        .collect()
}

#[test]
fn a_comment_added_here_is_carried_with_its_paragraph() {
    // Catches: a comment the agent added being dropped or reported instead of landing in the
    // stored copy next to the other side's edit.
    let base = fixture("generated/docx/pages_10.docx");
    let bi = block_of(&base, "Page 4 seed=4");
    let mine = edit(
        &base,
        &[
            (
                "setParagraphText",
                json!({"blockIndex": bi, "text": "Page 4 reviewed"}),
            ),
            (
                "addComment",
                json!({"blockIndex": bi, "author": "Agent", "text": "Checked"}),
            ),
        ],
    );
    let theirs = edit(
        &base,
        &[(
            "setParagraphText",
            json!({"blockIndex": block_of(&base, "Page 9 seed=4"), "text": "Page 9 edited"}),
        )],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let t = texts(&bytes);
    assert!(t.contains(&"Page 9 edited".into()), "{t:?}");
    assert!(t.contains(&"Page 4 reviewed".into()), "{t:?}");
    let all = comments(&bytes);
    let c = comment(&all, "Checked");
    assert_eq!(c["author"], "Agent");
    assert!(
        referenced_comment_ids(&bytes).contains(&c["id"].as_str().unwrap().to_owned()),
        "the body should point at the carried comment"
    );
    assert_eq!(report["applied"]["comments"], 1, "{report}");
    assert!(
        report["unmerged"].as_array().unwrap().is_empty(),
        "{report}"
    );
}

#[test]
fn comments_added_on_both_sides_keep_distinct_ids() {
    // Catches: two new comments that both took the next free id colliding, so one paragraph's
    // marker points at the other side's comment.
    let base = fixture("generated/docx/pages_10.docx");
    let mine = edit(
        &base,
        &[(
            "addComment",
            json!({"blockIndex": block_of(&base, "Page 2 seed=4"), "author": "Agent", "text": "From the agent"}),
        )],
    );
    let theirs = edit(
        &base,
        &[(
            "addComment",
            json!({"blockIndex": block_of(&base, "Page 7 seed=4"), "author": "Dana", "text": "From OneDrive"}),
        )],
    );
    let mine_id = comment(&comments(&mine), "From the agent")["id"].clone();
    let theirs_id = comment(&comments(&theirs), "From OneDrive")["id"].clone();
    assert_eq!(
        mine_id, theirs_id,
        "the test needs both sides to pick the same id"
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let all = comments(&bytes);
    let a = comment(&all, "From the agent")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let o = comment(&all, "From OneDrive")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(a, o);
    let refs = referenced_comment_ids(&bytes);
    assert!(refs.contains(&a) && refs.contains(&o), "{refs:?}");
    // Each marker sits in its own paragraph.
    let doc = part_text(&bytes, "word/document.xml");
    let page2 = doc.find("Page 2 seed=4").unwrap();
    let page7 = doc.find("Page 7 seed=4").unwrap();
    let mark = |id: &str| {
        doc.find(&format!("<w:commentReference w:id=\"{id}\""))
            .unwrap()
    };
    assert!(mark(&a) > page2 && mark(&a) < page7, "agent comment moved");
    assert!(mark(&o) > page7, "OneDrive comment moved");
    assert_eq!(report["applied"]["comments"], 1, "{report}");
}

#[test]
fn replies_and_resolved_state_added_here_are_carried() {
    // Catches: a reply or a resolve made by an agent on an existing comment (no body marker of
    // its own) being lost when the other side saved first.
    let base0 = fixture("generated/docx/pages_10.docx");
    let base = edit(
        &base0,
        &[(
            "addComment",
            json!({"blockIndex": block_of(&base0, "Page 3 seed=4"), "author": "Dana", "text": "Is this right?"}),
        )],
    );
    let parent = comment(&comments(&base), "Is this right?")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mine = edit(
        &base,
        &[
            (
                "replyToComment",
                json!({"parentId": parent, "author": "Agent", "text": "Yes, checked against the source"}),
            ),
            ("resolveComment", json!({"id": parent})),
        ],
    );
    let theirs = edit(
        &base,
        &[(
            "setParagraphText",
            json!({"blockIndex": block_of(&base, "Page 8 seed=4"), "text": "Page 8 edited"}),
        )],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert!(texts(&bytes).contains(&"Page 8 edited".into()));
    let all = comments(&bytes);
    let reply = comment(&all, "Yes, checked against the source");
    assert_eq!(reply["parentId"], parent.as_str(), "{all:?}");
    assert_eq!(comment(&all, "Is this right?")["resolved"], true, "{all:?}");
    assert!(
        report["unmerged"].as_array().unwrap().is_empty(),
        "{report}"
    );
    assert!(
        report["conflicts"].as_array().unwrap().is_empty(),
        "{report}"
    );
}

#[test]
fn a_comment_deleted_here_goes_and_one_edited_there_wins_by_default() {
    // Catches: a comment deleted by the agent coming back, or a deletion here silently
    // overriding the other side's change to the same comment.
    let base0 = fixture("generated/docx/pages_10.docx");
    let base = edit(
        &base0,
        &[
            (
                "addComment",
                json!({"blockIndex": block_of(&base0, "Page 2 seed=4"), "author": "Dana", "text": "Old note"}),
            ),
            (
                "addComment",
                json!({"blockIndex": block_of(&base0, "Page 5 seed=4"), "author": "Dana", "text": "Shared note"}),
            ),
        ],
    );
    let all = comments(&base);
    let old = comment(&all, "Old note")["id"].as_str().unwrap().to_owned();
    let shared = comment(&all, "Shared note")["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mine = edit(
        &base,
        &[
            ("deleteComment", json!({"id": old})),
            ("deleteComment", json!({"id": shared})),
        ],
    );
    let theirs = edit(&base, &[("resolveComment", json!({"id": shared}))]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let all = comments(&bytes);
    assert!(all.iter().all(|c| c["text"] != "Old note"), "{all:?}");
    assert!(!referenced_comment_ids(&bytes).contains(&old));
    assert_eq!(comment(&all, "Shared note")["resolved"], true, "{all:?}");
    assert_eq!(report["applied"]["commentsDeleted"], 1, "{report}");
    assert!(
        report["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["kind"] == "commentDeletedHereChangedThere"),
        "{report}"
    );
    // Preferring this side removes the shared one too.
    let (bytes, _) = merge(&base, &mine, &theirs, Prefer::Mine);
    assert!(comments(&bytes).iter().all(|c| c["text"] != "Shared note"));
}

/// `numId` of the paragraph with `text`, as the editor reads it back.
fn num_id(bytes: &[u8], text: &str) -> Option<u64> {
    let ed = DocxEditor::open(bytes).unwrap();
    let b = &ed.session.host.blocks[block_of(bytes, text)];
    b["numbering"]["numId"].as_u64().filter(|n| *n != 0)
}

/// Turn on a list (`numbering` or `bullets`, as the ribbon buttons) for each paragraph.
fn listed(bytes: &[u8], button: &str, texts: &[&str]) -> Vec<u8> {
    let mut ed = DocxEditor::open(bytes).unwrap();
    for t in texts {
        ed.set_caret_block(block_of(bytes, t), 0);
        ed.dispatch_command(button, &json!({})).unwrap();
    }
    save_docx(&ed.session.host, bytes).unwrap()
}

#[test]
fn a_numbered_list_added_here_is_carried_with_its_definition() {
    // Catches: a numbered paragraph carried with a numId the stored copy lacks, or both sides'
    // new lists sharing one id so one side's list turns into the other's.
    let base = fixture("generated/docx/pages_10.docx");
    let mine = listed(&base, "numbering", &["Page 2 seed=4"]);
    let theirs = listed(&base, "bullets", &["Page 6 seed=4"]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let mine_num = num_id(&bytes, "Page 2 seed=4").expect("numbered paragraph carried");
    let theirs_num = num_id(&bytes, "Page 6 seed=4").expect("their bullet kept");
    assert_ne!(mine_num, theirs_num, "{report}");
    let numbering = part_text(&bytes, "word/numbering.xml");
    assert!(
        numbering.contains(&format!("<w:num w:numId=\"{mine_num}\"")),
        "definition carried: {numbering}"
    );
    // Word wants every abstractNum before the first num.
    let last_abs = numbering.rfind("<w:abstractNum ").unwrap();
    let first_num = numbering.find("<w:num ").unwrap();
    assert!(last_abs < first_num, "{numbering}");
    assert_eq!(report["applied"]["lists"], 1, "{report}");
    assert!(
        report["unmerged"].as_array().unwrap().is_empty(),
        "{report}"
    );
    // The editor reads the carried list back as numbered.
    let ed = DocxEditor::open(&bytes).unwrap();
    let fmt = ed
        .session
        .host
        .numbering_catalog
        .as_ref()
        .and_then(|c| c.get("nums"))
        .and_then(|n| n.get(mine_num.to_string()));
    assert!(fmt.is_some(), "catalog lacks numId {mine_num}");
}

#[test]
fn carried_link_and_picture_resolve_in_the_merged_copy() {
    let base = fixture("generated/docx/pages_10.docx");
    // Mine: add a hyperlink paragraph and a paragraph with a new picture, as another editor
    // would write them.
    let png = part_bytes(&base, "word/media/image1.png");
    let mut new_png = png.clone();
    new_png.extend_from_slice(b"mine");
    let mine = {
        let doc = part_text(&base, "word/document.xml").replacen(
            "<w:p><w:r><w:t>Page 2 seed=4",
            "<w:p><w:hyperlink r:id=\"rId900\"><w:r><w:t>See the spec</w:t></w:r></w:hyperlink></w:p>\
                 <w:p><w:r><w:drawing><wp:inline xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"><wp:extent cx=\"914400\" cy=\"914400\"/><wp:docPr id=\"77\" name=\"new\"/><a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:nvPicPr><pic:cNvPr id=\"77\" name=\"new\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rId901\"/></pic:blipFill><pic:spPr/></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>\
                 <w:p><w:r><w:t>Page 2 seed=4",
            1,
        );
        let rels_part = relationships_part_for("word/document.xml");
        let rels = part_text(&base, &rels_part).replace(
            "</Relationships>",
            "<Relationship Id=\"rId900\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"https://example.com/spec\" TargetMode=\"External\"/>\
             <Relationship Id=\"rId901\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/image1.png\"/></Relationships>",
        );
        let mut w = PackageWriter::open(&base).unwrap();
        w.replace("word/document.xml", doc.into_bytes());
        w.replace(&rels_part, rels.into_bytes());
        w.replace("word/media/image1.png", new_png.clone());
        w.finish().unwrap()
    };
    // Theirs edits elsewhere and keeps the original picture bytes.
    let theirs = edit(
        &base,
        &[(
            "setParagraphText",
            json!({"blockIndex": block_of(&base, "Page 9 seed=4"), "text": "Page 9 edited"}),
        )],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(report["applied"]["blocksInserted"], 2, "{report}");
    let mut pkg = Package::open(&bytes).unwrap();
    let rels = pkg.rels("word/document.xml").unwrap().clone();
    let doc = pkg.text("word/document.xml").unwrap().unwrap().to_owned();
    let link = rels
        .values()
        .find(|r| r.target == "https://example.com/spec")
        .expect("hyperlink relationship added");
    assert!(
        doc.contains(&format!("r:id=\"{}\"", link.id)),
        "link points at it"
    );
    let blip_id = doc
        .split("r:embed=\"")
        .skip(1)
        .map(|s| &s[..s.find('"').unwrap()])
        .find(|id| {
            let r = &rels[*id];
            r.target != "media/image1.png"
        })
        .expect("the new picture refers to a new part");
    let part = format!("word/{}", rels[blip_id].target);
    assert_eq!(
        pkg.read(&part).unwrap().unwrap(),
        new_png,
        "new picture bytes carried"
    );
    assert_eq!(
        pkg.read("word/media/image1.png").unwrap().unwrap(),
        png,
        "their picture untouched"
    );
    assert!(pkg.content_type(&part).is_some());
    assert!(texts(&bytes).contains(&"Page 9 edited".into()));
}

fn part_bytes(bytes: &[u8], part: &str) -> Vec<u8> {
    Package::open(bytes).unwrap().read(part).unwrap().unwrap()
}

#[test]
fn unchanged_side_returns_the_other_copy_byte_for_byte() {
    let base = fixture("generated/docx/pages_10.docx");
    let theirs = edit(
        &base,
        &[("setParagraphText", json!({"blockIndex": 0, "text": "x"}))],
    );
    let (bytes, report) = merge(&base, &base, &theirs, Prefer::Theirs);
    assert_eq!(bytes, theirs);
    assert_eq!(report["result"], "theirs");
    let (bytes, report) = merge(&base, &theirs, &base, Prefer::Theirs);
    assert_eq!(bytes, theirs);
    assert_eq!(report["result"], "mine");
}

/// Every real Word file: mine edits the first text paragraph in the editor, theirs is saved the
/// way Word saves a file (fresh random paragraph ids where it had none) with the last text run
/// changed. Both edits must survive, with nothing else lost.
#[test]
fn corpus_merge_keeps_both_sides_on_real_word_files() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/real/docx");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".docx") || n.ends_with(".docm"))
        .collect();
    names.sort();
    let mut exercised = Vec::new();
    for name in names {
        let base = std::fs::read(dir.join(&name)).unwrap();
        let Ok(ed) = DocxEditor::open(&base) else {
            continue;
        };
        let Some(first) = ed.session.host.blocks.iter().position(|b| {
            b["type"] == "paragraph"
                && b["runs"].as_array().is_some_and(|r| {
                    r.iter()
                        .filter_map(|x| x["text"].as_str())
                        .collect::<String>()
                        .len()
                        > 3
                })
        }) else {
            continue;
        };
        let mut ed = ed;
        if ed
            .dispatch_command(
                "insertText",
                &json!({"blockIndex": first, "offset": 0, "text": "MINE "}),
            )
            .is_err()
        {
            continue;
        }
        let Ok(mine) = save_docx(&ed.session.host, &base) else {
            continue;
        };
        // Theirs: change the last text run in the body, Word style.
        let doc = part_text(&base, "word/document.xml");
        let Some(at) = doc.rfind("</w:t>") else {
            continue;
        };
        let open = doc[..at].rfind('>').unwrap() + 1;
        let theirs_doc = format!("{}THEIRS {}", &doc[..open], &doc[open..]);
        let theirs = word_like_ids(
            &rewrite(&base, &|_, _| theirs_doc.clone(), &["word/document.xml"]),
            name.len() as u32,
        );
        let mine_text = texts(&mine);
        let theirs_text = texts(&theirs);
        let target = mine_text
            .iter()
            .position(|s| s.starts_with("MINE "))
            .unwrap();
        let Some(theirs_at) = theirs_text.iter().position(|s| s.contains("THEIRS ")) else {
            continue; // the last run is outside the paragraphs the editor lists (a text box)
        };
        if theirs_at == target {
            continue;
        }
        let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
        let got = texts(&bytes);
        assert!(
            got.iter().any(|s| s.starts_with("MINE ")),
            "{name}: mine lost: {report}"
        );
        assert!(
            got.iter().any(|s| s.contains("THEIRS ")),
            "{name}: theirs lost: {report}"
        );
        assert_eq!(
            got.len(),
            theirs_text.len(),
            "{name}: paragraphs lost or added: {report}"
        );
        assert_eq!(report["conflictCount"], 0, "{name}: {report}");
        // Every other paragraph reads as in theirs.
        let differ = got.iter().zip(&theirs_text).filter(|(a, b)| a != b).count();
        assert_eq!(
            differ, 1,
            "{name}: only mine's paragraph differs from theirs: {report}"
        );
        exercised.push(name);
    }
    assert!(
        exercised.len() >= 12,
        "too few files exercised: {exercised:?}"
    );
}
