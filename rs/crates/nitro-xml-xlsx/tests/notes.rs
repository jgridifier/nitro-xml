// SPDX-License-Identifier: MIT
//! Notes (legacy comments) through the editor and the writer, on the Excel-written fixture
//! `fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx`: sheet 1 holds a note on A2 ("Legacy note text", author
//! "Fixture Author", bold run) and the shadow note of a threaded comment on A3; sheet 3 holds none.
use std::collections::BTreeMap;

use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::xml::parse_xml_str;
use nitro_xml_opc::zip::ZipPackage;
use nitro_xml_xlsx::edit::XlsxHost;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::notes::Note;
use serde_json::json;

const EXCEL: &[u8] =
    include_bytes!("../../../../fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx");

fn parts(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut zip = ZipPackage::open(bytes).unwrap();
    let names: Vec<String> = zip.part_names().map(str::to_owned).collect();
    names
        .into_iter()
        .map(|n| {
            let data = zip.read(&n).unwrap().unwrap();
            (n, data)
        })
        .collect()
}

fn text_of(parts: &BTreeMap<String, Vec<u8>>, name: &str) -> String {
    String::from_utf8(
        parts
            .get(name)
            .unwrap_or_else(|| panic!("{name} missing; has {:?}", parts.keys().collect::<Vec<_>>()))
            .clone(),
    )
    .unwrap()
}

fn open(bytes: &[u8]) -> EditorSession {
    let mut s = EditorSession::open(bytes).expect("open");
    s.host_mut().load_carried(bytes).expect("carried");
    s
}

fn notes(bytes: &[u8], sheet: usize) -> Vec<Note> {
    XlsxHost::open(bytes).expect("reopen").sheets[sheet]
        .notes
        .clone()
}

fn code(r: Result<(), EditError>) -> &'static str {
    r.expect_err("must refuse").kind()
}

fn set_note(
    s: &mut EditorSession,
    sheet: u32,
    row: u32,
    col: u32,
    text: &str,
) -> Result<(), EditError> {
    s.apply_raw(
        "setNote",
        json!({ "sheet": sheet, "row": row, "col": col, "text": text, "author": "Reviewer" }),
    )
}

fn undo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .unwrap();
}

fn well_formed(parts: &BTreeMap<String, Vec<u8>>, name: &str) {
    parse_xml_str(&text_of(parts, name)).unwrap_or_else(|e| panic!("{name} is not XML: {e}"));
}

#[test]
fn untouched_notes_and_their_parts_survive_an_edit_of_the_sheet_byte_for_byte() {
    // Catches: a save that regenerates comments1.xml and the VML drawing of a sheet whose notes did not change (the
    // rich-text run, xr:uid and every shape are lost) just because another cell of that sheet was edited.
    let mut s = open(EXCEL);
    s.apply_raw(
        "setCellInput",
        json!({ "sheet": 0, "row": 20, "col": 5, "text": "7" }),
    )
    .unwrap();
    let after = parts(&s.save(EXCEL).unwrap());
    let before = parts(EXCEL);
    for name in [
        "xl/comments1.xml",
        "xl/drawings/vmlDrawing1.vml",
        "xl/threadedComments/threadedComment1.xml",
        "xl/worksheets/_rels/sheet1.xml.rels",
    ] {
        assert_eq!(before[name], after[name], "{name} changed");
    }
}

#[test]
fn inserting_a_note_writes_every_part_a_reader_needs_and_reopens_with_the_same_notes() {
    // Catches: a first note on a sheet saved without its comments part, VML drawing, sheet relationships, content type or
    // <legacyDrawing>, or with text Excel would reject, so the note vanishes or the file needs repair.
    let mut s = open(EXCEL);
    let text = "Reviewer:\nCheck this & that <ok>";
    set_note(&mut s, 2, 1, 1, text).unwrap();
    let out = s.save(EXCEL).unwrap();
    let p = parts(&out);
    for name in ["xl/comments2.xml", "xl/drawings/vmlDrawing2.vml"] {
        well_formed(&p, name);
    }
    let vml = text_of(&p, "xl/drawings/vmlDrawing2.vml");
    assert!(vml.contains("ObjectType=\"Note\""));
    assert!(vml.contains("<x:Row>1</x:Row>") && vml.contains("<x:Column>1</x:Column>"));
    let comments = text_of(&p, "xl/comments2.xml");
    assert!(comments.contains("<author>Reviewer</author>") && comments.contains("ref=\"B2\""));
    assert!(
        comments.contains("<b/>"),
        "the author's line is bold, as Excel types it"
    );
    let rels = text_of(&p, "xl/worksheets/_rels/sheet3.xml.rels");
    assert!(rels.contains("../comments2.xml") && rels.contains("../drawings/vmlDrawing2.vml"));
    assert!(text_of(&p, "xl/worksheets/sheet3.xml").contains("<legacyDrawing r:id="));
    let types = text_of(&p, "[Content_Types].xml");
    assert!(types.contains("/xl/comments2.xml") && types.contains("spreadsheetml.comments+xml"));

    let back = notes(&out, 2);
    assert_eq!(back.len(), 1);
    assert_eq!((back[0].row, back[0].col), (1, 1));
    assert_eq!(back[0].author, "Reviewer");
    assert_eq!(back[0].text(), text);
    // The notes the file already had are the same notes.
    assert_eq!(notes(&out, 0), notes(EXCEL, 0));
    for name in ["xl/comments1.xml", "xl/drawings/vmlDrawing1.vml"] {
        assert_eq!(parts(EXCEL)[name], p[name], "{name} changed");
    }
}

#[test]
fn editing_a_note_keeps_the_other_notes_and_the_threaded_conversation() {
    // Catches: Edit Note rewriting the whole comments part from plain text (the shadow note of the threaded comment
    // loses its xr:uid and the tc= author, so Excel drops the conversation) or leaving the old text in the file.
    let mut s = open(EXCEL);
    set_note(&mut s, 0, 1, 0, "Fixture Author:\nnew words").unwrap();
    let out = s.save(EXCEL).unwrap();
    let p = parts(&out);
    well_formed(&p, "xl/comments1.xml");
    let comments = text_of(&p, "xl/comments1.xml");
    assert!(comments.contains("new words") && !comments.contains("Legacy note text"));
    assert!(comments.contains("xr:uid=\"{25AB8A16-5B76-4506-8058-D0056FBA0EEA}\""));
    assert!(comments.contains("<author>tc={25AB8A16-5B76-4506-8058-D0056FBA0EEA}</author>"));
    assert_eq!(
        parts(EXCEL)["xl/threadedComments/threadedComment1.xml"],
        p["xl/threadedComments/threadedComment1.xml"]
    );
    let back = notes(&out, 0);
    assert_eq!(back.len(), 2);
    assert_eq!(back[0].text(), "Fixture Author:\nnew words");
    assert_eq!(back[1], notes(EXCEL, 0)[1]);
}

#[test]
fn deleting_the_last_note_removes_its_parts_and_the_legacy_drawing() {
    // Catches: the last note deleted but its comments part, VML drawing, relationships or <legacyDrawing> left behind,
    // so a viewer opens a sheet pointing at an empty drawing, or a dangling relationship needs repair.
    let mut s = open(EXCEL);
    set_note(&mut s, 2, 1, 1, "Reviewer:\nx").unwrap();
    let with = s.save(EXCEL).unwrap();
    let mut s = open(&with);
    s.apply_raw("deleteNote", json!({ "sheet": 2, "range": "B2" }))
        .unwrap();
    let out = s.save(&with).unwrap();
    let p = parts(&out);
    assert!(!p.contains_key("xl/comments2.xml") && !p.contains_key("xl/drawings/vmlDrawing2.vml"));
    assert!(!text_of(&p, "xl/worksheets/sheet3.xml").contains("legacyDrawing"));
    assert!(!text_of(&p, "[Content_Types].xml").contains("comments2"));
    if let Some(rels) = p.get("xl/worksheets/_rels/sheet3.xml.rels") {
        let rels = String::from_utf8(rels.clone()).unwrap();
        assert!(!rels.contains("comments2") && !rels.contains("vmlDrawing2"));
    }
    assert!(notes(&out, 2).is_empty());
}

#[test]
fn undo_puts_back_the_notes_and_leaves_their_parts_byte_identical() {
    // Catches: Insert, Edit and Delete Note not being one undo step each (the note stays or stays gone), and an undone
    // edit still regenerating the comments part instead of carrying the source bytes.
    let before = notes(EXCEL, 0);
    let mut s = open(EXCEL);
    set_note(&mut s, 2, 4, 4, "Reviewer:\nx").unwrap();
    assert_eq!(s.host().sheets[2].notes.len(), 1);
    undo(&mut s);
    assert!(s.host().sheets[2].notes.is_empty());

    set_note(&mut s, 0, 1, 0, "Fixture Author:\nchanged").unwrap();
    undo(&mut s);
    assert_eq!(s.host().sheets[0].notes, before);

    s.apply_raw("deleteNote", json!({ "sheet": 0, "range": "A2" }))
        .unwrap();
    assert_eq!(s.host().sheets[0].notes.len(), 1);
    undo(&mut s);
    assert_eq!(s.host().sheets[0].notes, before);
    let after = parts(&s.save(EXCEL).unwrap());
    assert_eq!(parts(EXCEL)["xl/comments1.xml"], after["xl/comments1.xml"]);
    assert_eq!(
        parts(EXCEL)["xl/drawings/vmlDrawing1.vml"],
        after["xl/drawings/vmlDrawing1.vml"]
    );
}

#[test]
fn cut_paste_moves_the_note_with_its_cell_on_the_same_sheet() {
    // Catches: a cut-paste that leaves the note on the emptied cell (or refuses it): the saved comments part and VML
    // shape must name the destination, and the shape's box must move with it.
    let mut s = open(EXCEL);
    s.apply_raw(
        "moveCells",
        json!({ "sheet": 0, "toSheet": 0, "range": "A2", "row": 9, "col": 8 }),
    )
    .unwrap();
    let out = s.save(EXCEL).unwrap();
    let back = notes(&out, 0);
    let moved = back.iter().find(|n| !n.is_threaded()).expect("note");
    assert_eq!((moved.row, moved.col), (9, 8));
    assert_eq!(moved.text(), "Legacy note text");
    let p = parts(&out);
    let vml = text_of(&p, "xl/drawings/vmlDrawing1.vml");
    assert!(vml.contains("<x:Row>9</x:Row>") && vml.contains("<x:Column>8</x:Column>"));
    assert!(
        vml.contains("9, 10, 8, 13, 11, 18, 12, 18"),
        "anchor follows: {vml}"
    );
    assert!(text_of(&p, "xl/comments1.xml").contains("ref=\"I10\""));
}

#[test]
fn cut_paste_to_another_sheet_takes_the_note_and_gives_that_sheet_its_parts() {
    // Catches: a note cut to another sheet staying in the source sheet's comments part, or arriving on a sheet that has
    // no comments part without the relationships, drawing and <legacyDrawing> that make it show.
    let mut s = open(EXCEL);
    s.apply_raw(
        "moveCells",
        json!({ "sheet": 0, "toSheet": 2, "range": "A2", "row": 1, "col": 1 }),
    )
    .unwrap();
    let out = s.save(EXCEL).unwrap();
    let arrived = notes(&out, 2);
    assert_eq!(arrived.len(), 1);
    assert_eq!((arrived[0].row, arrived[0].col), (1, 1));
    assert_eq!(arrived[0].text(), "Legacy note text");
    let left = notes(&out, 0);
    assert_eq!(left.len(), 1);
    assert!(left[0].is_threaded());
    let p = parts(&out);
    assert!(text_of(&p, "xl/worksheets/sheet3.xml").contains("<legacyDrawing r:id="));
    well_formed(&p, "xl/comments1.xml");
    assert!(!text_of(&p, "xl/comments1.xml").contains("Legacy note text"));
}

#[test]
fn copy_paste_copies_the_note_and_keeps_the_original() {
    // Catches: a paste that copies the cell's text but not its note, or that moves the note instead of copying it.
    let mut s = open(EXCEL);
    s.apply_raw(
        "setCellBlock",
        json!({ "sheet": 2, "row": 6, "col": 3, "rows": [["x"]], "fromRow": 1, "fromCol": 0, "fromSheet": 0 }),
    )
    .unwrap();
    s.apply_raw(
        "setCellBlock",
        json!({ "sheet": 0, "row": 9, "col": 0, "rows": [["y"]], "fromRow": 1, "fromCol": 0, "fromSheet": 0 }),
    )
    .unwrap();
    let out = s.save(EXCEL).unwrap();
    let there = notes(&out, 2);
    assert_eq!(
        (there[0].row, there[0].col, there[0].text().as_str()),
        (6, 3, "Legacy note text")
    );
    let here = notes(&out, 0);
    assert!(
        here.iter().any(|n| (n.row, n.col) == (1, 0)),
        "original stays"
    );
    assert!(here.iter().any(|n| (n.row, n.col) == (9, 0)), "copy lands");
    undo(&mut s);
    assert_eq!(
        s.host().sheets[0].notes.len(),
        2,
        "one undo step takes the copy back"
    );
}

#[test]
fn a_shadow_note_without_its_conversation_is_refused_not_dropped_by_edit_delete_move_and_paste() {
    // Catches: the shadow note of a threaded comment whose conversation the file lacks silently edited, deleted, moved or
    // copied (Excel then repairs the file or drops it), and a comment's shadow note edited as if it were a note.
    let mut s = open(EXCEL);
    assert_eq!(code(set_note(&mut s, 0, 2, 0, "x")), "note_threaded");
    for n in &mut s.host_mut().sheets[0].notes {
        n.thread = None;
    }
    assert_eq!(code(set_note(&mut s, 0, 2, 0, "x")), "note_threaded");
    assert_eq!(
        code(s.apply_raw("deleteNote", json!({ "sheet": 0, "range": "A3" }))),
        "note_threaded"
    );
    for to in [0, 2] {
        assert_eq!(
            code(s.apply_raw(
                "moveCells",
                json!({ "sheet": 0, "toSheet": to, "range": "A3", "row": 8, "col": 4 })
            )),
            "move_cells_note_threaded"
        );
    }
    assert_eq!(
        code(s.apply_raw(
            "setCellBlock",
            json!({ "sheet": 2, "row": 0, "col": 0, "rows": [["x"]], "fromRow": 2, "fromCol": 0, "fromSheet": 0 })
        )),
        "paste_note_threaded"
    );
    assert_eq!(s.host().sheets[0].notes.len(), 2);
}

#[test]
fn rows_inserted_above_a_threaded_comment_move_its_conversation_with_it() {
    // Catches: Insert Row moving a threaded comment's shadow note in comments1.xml but not the ref of its conversation,
    // so the two part files name different cells.
    let mut s = open(EXCEL);
    s.dispatch_chrome("cells.insert-rows", &SelectionTarget::cell(0, 0, 0))
        .unwrap();
    let out = s.save(EXCEL).unwrap();
    let p = parts(&out);
    assert!(text_of(&p, "xl/comments1.xml").contains("ref=\"A4\""));
    assert!(text_of(&p, "xl/threadedComments/threadedComment1.xml").contains("ref=\"A4\""));
    assert!(!text_of(&p, "xl/threadedComments/threadedComment1.xml").contains("ref=\"A3\""));
}

const EXT_LST: &str = "<extLst><ext uri=\"{B3E1E1A0-0000-4000-8000-000000000001}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\"><x14:kept a=\"1\"/></ext></extLst>";
const BUTTON: &str = "<v:shape id=\"_x0000_s9999\" type=\"#_x0000_t201\" style='position:absolute;margin-left:300pt;margin-top:200pt;width:60pt;height:20pt;z-index:3'>\n  <x:ClientData ObjectType=\"Button\">\n   <x:Anchor>\n    9, 0, 20, 0, 11, 0, 22, 0</x:Anchor>\n   <x:Row>20</x:Row>\n   <x:Column>9</x:Column>\n  </x:ClientData>\n </v:shape>";

/// The Excel fixture with `edit` applied to the text of one part.
fn with_part(name: &str, edit: impl Fn(&str) -> String) -> Vec<u8> {
    let mut w = nitro_xml_opc::write::PackageWriter::open(EXCEL).unwrap();
    let text = text_of(&parts(EXCEL), name);
    w.replace(name, edit(&text).into_bytes());
    w.finish().unwrap()
}

fn with_foreign_content() -> Vec<u8> {
    let comments = with_part("xl/comments1.xml", |t| {
        let at = t.rfind("</comments>").unwrap();
        format!("{}{EXT_LST}{}", &t[..at], &t[at..])
    });
    let mut w = nitro_xml_opc::write::PackageWriter::open(&comments).unwrap();
    let vml = text_of(&parts(EXCEL), "xl/drawings/vmlDrawing1.vml");
    let at = vml.rfind("</xml>").unwrap();
    w.replace(
        "xl/drawings/vmlDrawing1.vml",
        format!("{}{BUTTON}{}", &vml[..at], &vml[at..]).into_bytes(),
    );
    w.finish().unwrap()
}

#[test]
fn an_edit_keeps_the_comments_extension_list_and_the_drawings_non_note_shapes() {
    // Catches: Edit Note regenerating the comments part from the notes alone (an <extLst> of the root is silently
    // dropped) or the VML drawing losing a form-control shape, its v:shapetype or its o:shapelayout.
    let src = with_foreign_content();
    let mut s = open(&src);
    set_note(&mut s, 0, 1, 0, "Fixture Author:\nnew words").unwrap();
    let out = s.save(&src).unwrap();
    let p = parts(&out);
    well_formed(&p, "xl/comments1.xml");
    well_formed(&p, "xl/drawings/vmlDrawing1.vml");
    let comments = text_of(&p, "xl/comments1.xml");
    assert!(comments.contains(EXT_LST), "the extLst changed or went");
    assert!(comments.contains("new words") && !comments.contains("Legacy note text"));
    assert!(comments.find("</commentList>").unwrap() < comments.find("<extLst>").unwrap());
    assert!(comments.contains("mc:Ignorable=\"xr\""));
    let vml = text_of(&p, "xl/drawings/vmlDrawing1.vml");
    assert!(vml.contains(BUTTON), "the Button shape changed or went");
    let before = text_of(&parts(&src), "xl/drawings/vmlDrawing1.vml");
    for keep in ["<o:shapelayout", "<v:shapetype"] {
        assert_eq!(vml.matches(keep).count(), before.matches(keep).count());
    }
    let back = notes(&out, 0);
    assert_eq!(back.len(), 2);
    assert_eq!(back[0].text(), "Fixture Author:\nnew words");
}

#[test]
fn an_edit_that_cannot_keep_the_comments_part_as_it_was_is_refused_with_a_code() {
    // Catches: foreign elements inside <commentList> being dropped on save, and deleting the last note throwing away a
    // comments part that holds an extension list, without a word.
    let list = with_part("xl/comments1.xml", |t| {
        t.replacen(
            "<commentList>",
            "<commentList><x:foreign xmlns:x=\"urn:x\"/>",
            1,
        )
    });
    let mut s = open(&list);
    set_note(&mut s, 0, 1, 0, "Fixture Author:\nnew words").unwrap();
    let err = s.save(&list).expect_err("must refuse");
    assert!(err.starts_with("note_comments_unknown_content"), "{err}");

    let ext = with_part("xl/comments1.xml", |t| {
        let at = t.rfind("</comments>").unwrap();
        format!("{}{EXT_LST}{}", &t[..at], &t[at..])
    });
    let mut s = open(&ext);
    s.host_mut().sheets[0].notes.clear();
    s.host_mut().dirty_sheets.insert(0);
    let err = s.save(&ext).expect_err("must refuse");
    assert!(err.starts_with("note_comments_unknown_content"), "{err}");
}

#[test]
fn clearing_all_the_text_of_a_note_keeps_an_empty_note() {
    // Catches: an edit that empties a note's text deleting the note (Excel keeps an empty note box; only Delete Note
    // removes one), so the red mark and the shape vanish behind the user's back.
    let mut s = open(EXCEL);
    set_note(&mut s, 0, 1, 0, "").unwrap();
    let out = s.save(EXCEL).unwrap();
    let back = notes(&out, 0);
    assert_eq!(back.len(), 2);
    assert_eq!((back[0].row, back[0].col), (1, 0));
    assert_eq!(back[0].text(), "");
    assert!(text_of(&parts(&out), "xl/drawings/vmlDrawing1.vml").contains("<x:Row>1</x:Row>"));
}
