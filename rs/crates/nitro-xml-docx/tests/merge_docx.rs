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

#[test]
fn a_paragraph_with_a_new_comment_is_reported_not_carried() {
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
    assert!(t.contains(&"Page 9 edited".into()));
    assert!(t.contains(&"Page 4 seed=4".into()), "{t:?}");
    let unmerged = report["unmerged"].as_array().unwrap();
    assert!(
        unmerged
            .iter()
            .any(|u| u["what"] == "comment" && u["text"] == "Page 4 reviewed"),
        "{report}"
    );
    assert!(
        unmerged.iter().any(|u| u["what"] == "comments"),
        "the comments part should be listed: {report}"
    );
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
