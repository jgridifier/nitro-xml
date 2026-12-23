// SPDX-License-Identifier: MIT
//! Threaded comments: New, Reply, Edit, Resolve and Delete, what a move, a copy, a deleted row and an undo do to a
//! conversation, and the parts a save writes. `2ad922a2a025_excel-features.xlsx` was written by Excel: sheet 1 has a note
//! on A2 and a comment with one reply on A3, both by "Fixture Person".

use std::collections::BTreeMap;

use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::xml::parse_xml_str;
use nitro_xml_xlsx::edit::comments::list_json;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use serde_json::{json, Value};

const EXCEL: &[u8] =
    include_bytes!("../../../../fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx");
const PLAIN: &[u8] = include_bytes!("../../../../fixtures/generated/xlsx/cells_1k.xlsx");
const ROOT: &str = "{25AB8A16-5B76-4506-8058-D0056FBA0EEA}";

fn open(bytes: &[u8]) -> EditorSession {
    let mut s = EditorSession::open(bytes).expect("open");
    s.host_mut().load_carried(bytes).expect("carried");
    s
}

fn list(s: &EditorSession) -> Vec<Value> {
    list_json(s.host()).as_array().expect("list").clone()
}

fn parts(bytes: &[u8]) -> BTreeMap<String, String> {
    let mut pkg = Package::open(bytes).expect("package");
    let names: Vec<String> = pkg.part_names().map(str::to_owned).collect();
    names
        .into_iter()
        .filter_map(|n| {
            let text = pkg.text(&n).ok().flatten()?.to_owned();
            Some((n, text))
        })
        .collect()
}

fn code(r: Result<(), EditError>) -> &'static str {
    r.expect_err("must refuse").kind()
}

fn add(s: &mut EditorSession, sheet: u32, row: u32, col: u32, text: &str) {
    s.apply_raw(
        "addComment",
        json!({ "sheet": sheet, "row": row, "col": col, "text": text, "author": "Ann Lee", "created": "2026-12-22T10:00:00Z" }),
    )
    .expect("add");
}

fn undo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .expect("undo");
}

#[test]
fn a_first_comment_writes_every_part_excel_reads_and_comes_back_the_same() {
    // Catches: a comment saved without its conversation part, its author in the person list, the shadow note older
    // versions show, or one of their relationships and content types, so Excel shows nothing or repairs the file.
    let mut s = open(PLAIN);
    add(&mut s, 0, 1, 1, "Why <this> & not that?\nSee Q3.");
    let id = list(&s)[0]["id"].as_str().expect("id").to_owned();
    s.apply_raw(
        "replyToComment",
        json!({ "parentId": id, "text": "Because.", "author": "Bo", "created": "2026-12-22T10:05:00Z" }),
    )
    .expect("reply");
    s.apply_raw("resolveComment", json!({ "id": id }))
        .expect("resolve");
    let before = list(&s);
    let out = s.save(PLAIN).expect("save");
    let p = parts(&out);
    for (name, xml) in &p {
        if name.ends_with(".xml") || name.ends_with(".rels") {
            parse_xml_str(xml).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }
    let conversation = &p["xl/threadedComments/threadedComment1.xml"];
    assert!(conversation.contains("ref=\"B2\"") && conversation.contains("done=\"1\""));
    assert!(conversation.contains(&format!("parentId=\"{id}\"")));
    let people = &p["xl/persons/person.xml"];
    assert!(people.contains("displayName=\"Ann Lee\"") && people.contains("displayName=\"Bo\""));
    let shadow = &p["xl/comments1.xml"];
    assert!(shadow.contains(&format!("<author>tc={id}</author>")));
    assert!(shadow.contains("Reply:\n    Because."));
    let types = &p["[Content_Types].xml"];
    assert!(types.contains("application/vnd.ms-excel.threadedcomments+xml"));
    assert!(types.contains("application/vnd.ms-excel.person+xml"));
    assert!(p["xl/_rels/workbook.xml.rels"].contains("relationships/person\""));
    assert!(p["xl/worksheets/_rels/sheet1.xml.rels"].contains("relationships/threadedComment\""));
    assert_eq!(list(&open(&out)), before);
}

#[test]
fn a_comment_from_excel_can_be_answered_edited_resolved_and_deleted() {
    // Catches: the messages that were not touched rewritten (their times, authors and mentions lost), a second person made
    // for an author the file already lists, and parts left behind once the last comment is gone.
    let mut s = open(EXCEL);
    let first = list(&s);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["author"], "Fixture Person");
    assert_eq!(first[0]["replies"][0]["text"], "A reply");
    s.apply_raw(
        "replyToComment",
        json!({ "parentId": ROOT, "text": "Second reply", "author": "Fixture Person" }),
    )
    .expect("reply");
    let p = parts(&s.save(EXCEL).expect("save"));
    let xml = &p["xl/threadedComments/threadedComment1.xml"];
    assert!(xml.contains("dT=\"2026-10-02T21:29:04.91\""));
    assert!(xml.contains("<text>Second reply</text>"));
    assert_eq!(
        xml.matches("{D34AC4A0-E1A3-465F-ACE4-864B28A66785}")
            .count(),
        3
    );
    assert_eq!(p["xl/persons/person.xml"].matches("<person ").count(), 1);
    assert!(p["xl/comments1.xml"].contains("Legacy note text"));

    let reply = list(&s)[0]["replies"][0]["id"].clone();
    s.apply_raw("editComment", json!({ "id": reply, "text": "Reworded" }))
        .expect("edit");
    assert_eq!(list(&s)[0]["replies"][0]["text"], "Reworded");
    s.apply_raw("deleteComment", json!({ "id": reply }))
        .expect("delete reply");
    assert_eq!(list(&s)[0]["replies"].as_array().expect("replies").len(), 1);
    s.apply_raw("deleteComment", json!({ "id": ROOT }))
        .expect("delete");
    let out = s.save(EXCEL).expect("save");
    let p = parts(&out);
    assert!(!p.keys().any(|n| n.starts_with("xl/threadedComments/")));
    assert!(!p["xl/worksheets/_rels/sheet1.xml.rels"].contains("threadedComment"));
    assert!(p["xl/comments1.xml"].contains("Legacy note text"));
    assert!(list(&open(&out)).is_empty());
    for _ in 0..4 {
        undo(&mut s);
    }
    assert_eq!(list(&s), first);
}

#[test]
fn an_edit_that_has_nothing_to_do_with_comments_keeps_the_list_of_their_authors() {
    // Catches: the person list dropped by any save, so every comment in the file lost its author's name.
    let mut s = open(EXCEL);
    s.apply_raw(
        "setCellInput",
        json!({ "sheet": 1, "row": 20, "col": 5, "text": "7" }),
    )
    .expect("edit");
    let out = s.save(EXCEL).expect("save");
    assert!(parts(&out)["xl/_rels/workbook.xml.rels"].contains("relationships/person\""));
    assert_eq!(list(&open(&out)), list(&open(EXCEL)));
}

#[test]
fn a_conversation_follows_its_cell_when_it_is_moved_copied_or_its_row_goes() {
    // Catches: a comment left on the old cell by a cut and paste, a copy that shares its ids with the original (Excel
    // repairs a file with two comments of one id), and a conversation kept after its row was deleted.
    let mut s = open(EXCEL);
    s.apply_raw(
        "moveCells",
        json!({ "sheet": 0, "toSheet": 2, "range": "A3", "row": 8, "col": 4 }),
    )
    .expect("move");
    s.apply_raw(
        "setCellBlock",
        json!({ "sheet": 2, "row": 0, "col": 0, "rows": [["x"]], "fromRow": 8, "fromCol": 4, "fromSheet": 2 }),
    )
    .expect("copy");
    let out = s.save(EXCEL).expect("save");
    let now = list(&open(&out));
    let at: Vec<_> = now
        .iter()
        .map(|c| {
            (
                c["sheet"].clone(),
                c["cell"].clone(),
                c["replies"][0]["text"].clone(),
            )
        })
        .collect();
    assert_eq!(
        at,
        [
            (json!(2), json!("A1"), json!("A reply")),
            (json!(2), json!("E9"), json!("A reply")),
        ]
    );
    assert_ne!(now[0]["id"], now[1]["id"]);
    assert_eq!(now[1]["id"], ROOT);
    s.dispatch_chrome("cells.delete-rows", &SelectionTarget::cell(2, 8, 0))
        .expect("delete row");
    assert_eq!(list(&s).len(), 1);
}

#[test]
fn notes_and_comments_on_a_new_or_duplicated_sheet_are_saved() {
    // Catches: the notes and comments of a sheet made since the file was opened missing from the saved file, and a copied
    // sheet whose comments share their ids with the original's.
    let mut s = open(EXCEL);
    s.apply_raw("duplicateSheet", json!({ "index": 0 }))
        .expect("duplicate");
    s.apply_raw(
        "setNote",
        json!({ "sheet": 1, "row": 9, "col": 9, "text": "made here", "author": "Ann" }),
    )
    .expect("note");
    let out = s.save(EXCEL).expect("save");
    let back = open(&out);
    let notes: Vec<_> = back.host().sheets[1]
        .notes
        .iter()
        .map(|n| (n.row, n.shape_at.is_some()))
        .collect();
    assert_eq!(notes, [(1, true), (2, true), (9, true)]);
    let all = list(&back);
    assert_eq!(all.len(), 2);
    assert_ne!(all[0]["id"], all[1]["id"]);
}

#[test]
fn what_cannot_be_done_is_refused_with_a_code_and_changes_nothing() {
    // Catches: a second comment put on a commented cell, a comment over a note, an empty comment, and an unknown id
    // reported as success.
    let mut s = open(EXCEL);
    let before = list(&s);
    let at = |row: u32, text: &str| json!({ "sheet": 0, "row": row, "col": 0, "text": text });
    assert_eq!(
        code(s.apply_raw("addComment", at(2, "x"))),
        "comment_exists"
    );
    assert_eq!(
        code(s.apply_raw("addComment", at(1, "x"))),
        "comment_note_here"
    );
    assert_eq!(code(s.apply_raw("addComment", at(7, "  "))), "comment_text");
    assert_eq!(
        code(s.apply_raw("resolveComment", json!({ "id": "{0}" }))),
        "comment_not_found"
    );
    assert_eq!(list(&s), before);
}
