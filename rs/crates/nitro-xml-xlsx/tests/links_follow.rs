// SPDX-License-Identifier: MIT
//! Links and notes follow their cells when rows, columns or cells are inserted and deleted: on screen and in the file.
use nitro_xml_xlsx::address::{format_address, format_range};
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use serde_json::json;

const FILE: &[u8] =
    include_bytes!("../../../../fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx");

fn links(s: &EditorSession, sheet: usize) -> Vec<String> {
    let all = s.host().sheets[sheet].hyperlinks.iter();
    all.map(|h| format_range(&h.range)).collect()
}

fn notes(s: &EditorSession, sheet: usize) -> Vec<String> {
    let all = s.host().sheets[sheet].notes.iter();
    all.map(|n| format_address(&n.address())).collect()
}

#[test]
fn links_and_notes_of_the_file_follow_inserted_rows() {
    // Catches: a link or a note that moves on screen and is saved over the cell it stood on before.
    let mut s = EditorSession::open(FILE).expect("open");
    let sheet = (0..s.host().sheets.len())
        .find(|i| !links(&s, *i).is_empty())
        .expect("a sheet with links");
    let was = (links(&s, sheet), notes(&s, sheet));
    s.apply_raw("insertRows", json!({"sheet": sheet, "at": 0, "count": 2}))
        .expect("insert");
    let now = (links(&s, sheet), notes(&s, sheet));
    assert_ne!(now.0, was.0);
    let saved = s.save(FILE).expect("save");
    let again = EditorSession::open(&saved).expect("reopen");
    assert_eq!(
        (links(&again, sheet), notes(&again, sheet)),
        now,
        "was {was:?}"
    );
}

#[test]
fn links_and_notes_follow_inserted_and_deleted_cells() {
    // Catches: Insert Cells refused because a link or a note stands under it, one saved on its old cell, a link deleted with
    // its cell that comes back in the file, and an undo that leaves them moved.
    let mut s = EditorSession::open(FILE).expect("open");
    let sheet = (0..s.host().sheets.len())
        .find(|i| links(&s, *i) == ["H2", "H3"])
        .expect("the sheet with links");
    s.host_mut().load_carried(FILE).expect("carried");
    let was = (links(&s, sheet), notes(&s, sheet));
    let tag = |bytes: &[u8]| {
        let mut p = nitro_xml_opc::opc::Package::open(bytes).expect("package");
        let part = s_part(bytes, sheet);
        let xml = p.text(&part).expect("read").expect("sheet").to_owned();
        let from = xml.find("<hyperlinks").expect("links");
        xml[from..]
            .split("</hyperlinks>")
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    let kept = tag(FILE);
    let cells = |s: &mut EditorSession, id: &str, range: &str, shift: &str| {
        s.apply_raw(id, json!({"sheet": sheet, "range": range, "shift": shift}))
            .unwrap_or_else(|e| panic!("{id} {range}: {e}"));
    };
    cells(&mut s, "insertCells", "H1", "down");
    assert_eq!(links(&s, sheet), ["H3", "H4"]);
    let saved = s.save(FILE).expect("save");
    // Only the place changed: the display text and the ids the file gave them are still there.
    let moved = kept.replace("\"H3\"", "\"H4\"").replace("\"H2\"", "\"H3\"");
    assert_eq!(tag(&saved), moved);
    cells(&mut s, "deleteCells", "H3", "up");
    assert_eq!(links(&s, sheet), ["H3"]);
    let saved = s.save(FILE).expect("save");
    assert_eq!(
        links(&EditorSession::open(&saved).expect("reopen"), sheet),
        ["H3"]
    );
    for _ in 0..2 {
        s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
            .expect("undo");
    }
    assert_eq!((links(&s, sheet), notes(&s, sheet)), was);
}

/// The part of the sheet at `index`.
fn s_part(bytes: &[u8], index: usize) -> String {
    let s = EditorSession::open(bytes).expect("open");
    s.host().sheets[index].part_name.clone().expect("part")
}
