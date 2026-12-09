// SPDX-License-Identifier: MIT
//! The cell right-click menu's engine side (#1248): the Pick From Drop-down List entries, the New Name dialog's
//! rules and scope, and Link / Remove Link saved and reopened.
mod common;

use common::{part, workbook_with_names};
use nitro_xml_xlsx::autocomplete::autocomplete_values;
use nitro_xml_xlsx::edit::cells::cell_style_id;
use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::DumpCellValue;
use nitro_xml_xlsx::names::{NAME_INVALID, NAME_TAKEN};
use nitro_xml_xlsx::write::save_xlsx;
use serde_json::json;

fn target(range: &str) -> SelectionTarget {
    let r = nitro_xml_xlsx::address::parse_range(range).unwrap();
    SelectionTarget {
        sheet: 0,
        row: r.start.row,
        col: r.start.col,
        range: range.to_owned(),
        top_left: (0, 0),
        extra_ranges: Vec::new(),
    }
}

fn put(ed: &mut EditorSession, row: u32, col: u32, text: &str) {
    ed.apply_raw(
        "setCellInput",
        json!({"sheet": 0, "row": row, "col": col, "text": text}),
    )
    .unwrap();
}

#[test]
fn pick_list_is_the_text_of_the_block_touching_the_cell_sorted_and_deduped() {
    // Catches: a list that reaches across a blank cell into another block, keeps numbers or a case-variant
    // repeat, or sorts capitals first: none of which is Excel's AutoComplete list.
    let bytes = workbook_with_names("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    // Column D: rows 1-2 and 4-8 are blocks, row 3 and row 9 are blank, row 10 is further down.
    for (row, text) in [
        (0, "Zebra"),
        (1, "apple"),
        (3, "cherry"),
        (4, "7"),
        (5, "Apple"),
        (6, "banana"),
        (9, "far away"),
    ] {
        put(&mut ed, row, 3, text);
    }
    let sheet = ed.host().sheet(0).unwrap();
    // On the blank cell between the blocks, both touch it.
    assert_eq!(
        autocomplete_values(sheet, 2, 3),
        ["apple", "banana", "cherry", "Zebra"]
    );
    // On the first cell of the lower block the upper one is out of reach, and the 7 and the case repeat are out.
    assert_eq!(
        autocomplete_values(sheet, 3, 3),
        ["Apple", "banana", "cherry"]
    );
    // A cell with no neighbours has nothing to offer.
    assert!(autocomplete_values(sheet, 20, 3).is_empty());
}

#[test]
fn a_new_name_keeps_its_scope_and_comment_and_bad_ones_are_refused() {
    // Catches: a New Name that ignores the chosen scope or comment (lost on save), a name allowed twice in one
    // scope or refused for another sheet's scope, and spaced, cell-like, digit-leading or over-long names let in.
    let bytes =
        workbook_with_names("<definedName name=\"Revenue\">Sheet1!$A$1:$A$20</definedName>");
    let mut ed = EditorSession::open(&bytes).unwrap();
    let define = |ed: &mut EditorSession, name: &str, local: Option<u32>, comment: Option<&str>| {
        let mut args = json!({"name": name, "formula": "Sheet1!$A$1:$B$4"});
        if let Some(s) = local {
            args["localSheet"] = json!(s);
        }
        if let Some(c) = comment {
            args["comment"] = json!(c);
        }
        ed.apply_raw("defineName", args)
    };
    define(&mut ed, "Q1_Total", Some(1), Some("from the cell menu")).unwrap();
    // The same spelling in another scope is a different name.
    define(&mut ed, "Q1_Total", None, None).unwrap();
    let before = ed.host().workbook.defined_names.len();

    let too_long = "a".repeat(256);
    for (name, local, code, message) in [
        ("q1_total", Some(1), "name_exists", NAME_TAKEN),
        ("Q1_TOTAL", None, "name_exists", NAME_TAKEN),
        ("two words", None, "name_invalid", NAME_INVALID),
        ("A1", None, "name_invalid", NAME_INVALID),
        ("R1C1", None, "name_invalid", NAME_INVALID),
        ("1st", None, "name_invalid", NAME_INVALID),
        (too_long.as_str(), None, "name_invalid", NAME_INVALID),
    ] {
        let err = define(&mut ed, name, local, None)
            .expect_err(name)
            .to_string();
        assert!(err.contains(code), "{name}: {err}");
        assert!(err.contains(message), "{name}: {err}");
    }
    assert_eq!(ed.host().workbook.defined_names.len(), before);

    let saved = save_xlsx(ed.host(), &bytes).unwrap();
    let xml = part(&saved, "xl/workbook.xml");
    assert!(xml.contains("localSheetId=\"1\""), "{xml}");
    let reopened = XlsxHost::open(&saved).unwrap();
    let names = &reopened.workbook.defined_names;
    let local = names
        .iter()
        .find(|n| n.name == "Q1_Total" && n.local_sheet == Some(1))
        .expect("sheet-scoped name survives");
    assert_eq!(local.comment.as_deref(), Some("from the cell menu"));
    assert!(names
        .iter()
        .any(|n| n.name == "Q1_Total" && n.local_sheet.is_none()));
}

fn text_of(host: &XlsxHost, row: u32, col: u32) -> Option<String> {
    host.sheet(0)
        .unwrap()
        .cells
        .iter()
        .find(|c| c.row == row && c.col == col)
        .and_then(|c| match &c.value {
            DumpCellValue::String(s) => Some(s.to_string()),
            _ => None,
        })
}

#[test]
fn remove_link_keeps_the_text_drops_the_link_and_its_relationship_and_round_trips() {
    // Catches: Remove Link deleting the cell's text, leaving the link in the saved sheet (or its relationship
    // behind), keeping the blue underline, or a link that does not survive a save and reopen.
    let bytes = workbook_with_names("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    ed.apply_raw(
        "setHyperlink",
        json!({"sheet": 0, "row": 1, "col": 1, "address": "www.example.com", "tooltip": "Go"}),
    )
    .unwrap();
    ed.apply_raw(
        "setHyperlink",
        json!({"sheet": 0, "row": 3, "col": 1, "location": "'My Sheet'!A1"}),
    )
    .unwrap();

    let linked = save_xlsx(ed.host(), &bytes).unwrap();
    let sheet = part(&linked, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<hyperlinks>"), "{sheet}");
    let rels = part(&linked, "xl/worksheets/_rels/sheet1.xml.rels");
    assert!(rels.contains("Target=\"http://www.example.com\""), "{rels}");
    assert!(rels.contains("TargetMode=\"External\""), "{rels}");
    let reopened = XlsxHost::open(&linked).unwrap();
    let links = &reopened.sheet(0).unwrap().hyperlinks;
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].target.as_deref(), Some("http://www.example.com"));
    assert_eq!(links[0].tooltip.as_deref(), Some("Go"));
    assert_eq!(links[1].location.as_deref(), Some("'My Sheet'!A1"));
    // The cell keeps its text and takes the link look.
    assert_eq!(text_of(&reopened, 1, 1).as_deref(), Some("Open"));
    let look = |h: &XlsxHost| {
        let s = h.sheet(0).unwrap();
        h.workbook.styles[cell_style_id(s, 1, 1).unwrap_or(0) as usize]
            .font
            .underline
            .clone()
    };
    assert_eq!(look(&reopened).as_deref(), Some("single"));

    ed.apply_raw("removeHyperlink", json!({"sheet": 0, "row": 1, "col": 1}))
        .unwrap();
    let removed = save_xlsx(ed.host(), &bytes).unwrap();
    let reopened = XlsxHost::open(&removed).unwrap();
    let links = &reopened.sheet(0).unwrap().hyperlinks;
    assert_eq!(links.len(), 1, "only the other link is left");
    assert_eq!(links[0].location.as_deref(), Some("'My Sheet'!A1"));
    assert_eq!(text_of(&reopened, 1, 1).as_deref(), Some("Open"));
    assert_eq!(look(&reopened), None);
    let rels = part(&removed, "xl/worksheets/_rels/sheet1.xml.rels");
    assert!(!rels.contains("example.com"), "{rels}");

    // One undo brings the link back, one more takes it away again.
    ed.dispatch_chrome("edit.undo", &target("A1")).unwrap();
    let back = XlsxHost::open(&save_xlsx(ed.host(), &bytes).unwrap()).unwrap();
    assert_eq!(back.sheet(0).unwrap().hyperlinks.len(), 2);
    assert_eq!(look(&back).as_deref(), Some("single"));

    // Nothing to remove is a refusal, not a silent no-op.
    let err = ed
        .apply_raw("removeHyperlink", json!({"sheet": 0, "row": 9, "col": 9}))
        .expect_err("no link there")
        .to_string();
    assert!(err.contains("link_none"), "{err}");
}
