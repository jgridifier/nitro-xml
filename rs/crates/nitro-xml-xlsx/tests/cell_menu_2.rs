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

// ---- the saved hyperlinks: `<hyperlinks>` and their relationships, from a file that already holds links ----

const LINK_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";
const UID_ONE: &str = "{11111111-1111-1111-1111-111111111111}";

/// The two-sheet workbook (`Sheet1`, `My Sheet`) whose Sheet1 carries two external links: `B2` (rId1, with a
/// `display` and an `xr:uid`) and `B4` (rId2, with a ScreenTip).
fn linked_workbook() -> Vec<u8> {
    let base = workbook_with_names("");
    let name = |n: &str| part(&base, n);
    let sheet = name("xl/worksheets/sheet1.xml")
        .replace(
            "<worksheet ",
            "<worksheet xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" ",
        )
        .replace(
            "</worksheet>",
            &format!(
                "<hyperlinks><hyperlink ref=\"B2\" r:id=\"rId1\" display=\"One\" xr:uid=\"{UID_ONE}\"/><hyperlink ref=\"B4\" r:id=\"rId2\" tooltip=\"Two\"/></hyperlinks></worksheet>"
            ),
        );
    let rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{LINK_REL}\" Target=\"http://one.example/\" TargetMode=\"External\"/><Relationship Id=\"rId2\" Type=\"{LINK_REL}\" Target=\"http://two.example/\" TargetMode=\"External\"/></Relationships>"
    );
    common::zip(&[
        ("[Content_Types].xml", name("[Content_Types].xml")),
        ("_rels/.rels", name("_rels/.rels")),
        ("xl/workbook.xml", name("xl/workbook.xml")),
        (
            "xl/_rels/workbook.xml.rels",
            name("xl/_rels/workbook.xml.rels"),
        ),
        ("xl/styles.xml", name("xl/styles.xml")),
        ("xl/worksheets/sheet1.xml", sheet),
        ("xl/worksheets/_rels/sheet1.xml.rels", rels),
        ("xl/worksheets/sheet2.xml", name("xl/worksheets/sheet2.xml")),
    ])
}

fn opt_part(bytes: &[u8], name: &str) -> String {
    let mut package = nitro_xml_opc::opc::Package::open(bytes).expect("package");
    package
        .text(name)
        .expect("text")
        .map(str::to_owned)
        .unwrap_or_default()
}

fn attr_of(tag: &str, name: &str) -> Option<String> {
    let tag = &format!(" {tag}");
    let key = format!(" {name}=\"");
    let from = tag.find(&key)? + key.len();
    Some(tag[from..from + tag[from..].find('"')?].to_owned())
}

/// A sheet's saved links as `(ref, target-or-location, display, uid)`; the hyperlink relationships it declares must
/// be exactly the ones its links use (a missing or an unused one is a failure).
fn saved_links(bytes: &[u8], sheet: u32) -> Vec<(String, String, Option<String>, Option<String>)> {
    let xml = part(bytes, &format!("xl/worksheets/sheet{sheet}.xml"));
    let rels = opt_part(bytes, &format!("xl/worksheets/_rels/sheet{sheet}.xml.rels"));
    let declared: Vec<(String, String)> = rels
        .split("<Relationship ")
        .skip(1)
        .filter(|t| t.contains(LINK_REL))
        .map(|t| (attr_of(t, "Id").unwrap(), attr_of(t, "Target").unwrap()))
        .collect();
    let mut used = Vec::new();
    let links = xml
        .split("<hyperlink ")
        .skip(1)
        .map(|t| {
            let at = attr_of(t, "ref").unwrap();
            let place = match attr_of(t, "r:id") {
                Some(id) => {
                    let target = declared
                        .iter()
                        .find(|(i, _)| *i == id)
                        .unwrap_or_else(|| panic!("{id} has no relationship: {rels}"));
                    used.push(id);
                    target.1.clone()
                }
                None => {
                    assert!(attr_of(t, "r:id").is_none());
                    attr_of(t, "location").expect("a link names a target or a location")
                }
            };
            (at, place, attr_of(t, "display"), attr_of(t, "xr:uid"))
        })
        .collect();
    for (id, target) in &declared {
        assert!(
            used.contains(id),
            "orphan relationship {id} -> {target}: {rels}"
        );
    }
    links
}

fn link(at: &str, place: &str) -> (String, String, Option<String>, Option<String>) {
    (at.to_owned(), place.to_owned(), None, None)
}

#[test]
fn a_new_external_link_is_saved_with_its_screentip_one_relationship_and_the_cell_kept() {
    // Catches: a saved link that loses its ScreenTip, is written without its relationship (or with two), or
    // rewrites the cell it sits on.
    let bytes = workbook_with_names("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    ed.apply_raw(
        "setHyperlink",
        json!({"sheet": 0, "row": 1, "col": 1, "address": "https://docs.example/a?x=1&y=2", "tooltip": "The docs"}),
    )
    .unwrap();
    let saved = save_xlsx(ed.host(), &bytes).unwrap();
    let rels = opt_part(&saved, "xl/worksheets/_rels/sheet1.xml.rels");
    assert_eq!(rels.matches("<Relationship ").count(), 1, "{rels}");
    assert_eq!(rels.matches("TargetMode=\"External\"").count(), 1, "{rels}");
    assert_eq!(
        saved_links(&saved, 1),
        [link("B2", "https://docs.example/a?x=1&amp;y=2")]
    );
    let reopened = XlsxHost::open(&saved).unwrap();
    let held = &reopened.sheet(0).unwrap().hyperlinks;
    assert_eq!(held.len(), 1);
    assert_eq!(
        held[0].target.as_deref(),
        Some("https://docs.example/a?x=1&y=2")
    );
    assert_eq!(held[0].tooltip.as_deref(), Some("The docs"));
    assert_eq!(text_of(&reopened, 1, 1).as_deref(), Some("Open"));
}

#[test]
fn editing_one_link_replaces_its_relationship_and_leaves_the_other_exactly_as_it_was() {
    // Catches: an edit that rewrites every link (the other one losing its `display`, `xr:uid` or r:id), leaves the
    // old target's relationship behind, or leaves the new one without a relationship.
    let bytes = linked_workbook();
    let mut ed = EditorSession::open(&bytes).unwrap();
    ed.apply_raw(
        "setHyperlink",
        json!({"sheet": 0, "row": 3, "col": 1, "address": "http://three.example/", "tooltip": "Two"}),
    )
    .unwrap();
    let saved = save_xlsx(ed.host(), &bytes).unwrap();
    let links = saved_links(&saved, 1);
    assert_eq!(links.len(), 2, "{links:?}");
    assert_eq!(
        links[0],
        (
            "B2".into(),
            "http://one.example/".into(),
            Some("One".into()),
            Some(UID_ONE.into())
        )
    );
    assert_eq!(links[1].0, "B4");
    assert_eq!(links[1].1, "http://three.example/");
    let xml = part(&saved, "xl/worksheets/sheet1.xml");
    let tag = xml.split("<hyperlink ").nth(1).unwrap_or_default();
    assert!(tag.starts_with("ref=\"B2\" r:id=\"rId1\""), "{tag}");
    let rels = opt_part(&saved, "xl/worksheets/_rels/sheet1.xml.rels");
    assert!(!rels.contains("two.example"), "{rels}");
    assert_eq!(rels.matches("<Relationship ").count(), 2, "{rels}");
}

#[test]
fn a_link_to_a_place_has_a_location_and_no_relationship_and_a_bad_place_is_refused() {
    // Catches: an in-workbook link written as an external one (an r:id and a relationship), a location dropped on
    // save, or a link to a sheet or name that does not exist accepted.
    let bytes = workbook_with_names("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    ed.apply_raw(
        "setHyperlink",
        json!({"sheet": 0, "row": 1, "col": 1, "location": "'My Sheet'!A1"}),
    )
    .unwrap();
    for bad in ["Nowhere!A1", "NoSuchName"] {
        let err = ed
            .apply_raw(
                "setHyperlink",
                json!({"sheet": 0, "row": 2, "col": 1, "location": bad}),
            )
            .expect_err(bad)
            .to_string();
        assert!(err.contains("reference_invalid"), "{bad}: {err}");
    }
    let saved = save_xlsx(ed.host(), &bytes).unwrap();
    let xml = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("location=\"'My Sheet'!A1\""), "{xml}");
    assert!(!xml.contains("r:id="), "{xml}");
    assert!(
        !opt_part(&saved, "xl/worksheets/_rels/sheet1.xml.rels").contains("hyperlink"),
        "a place link needs no relationship"
    );
    assert_eq!(saved_links(&saved, 1), [link("B2", "'My Sheet'!A1")]);
}

#[test]
fn undo_and_redo_of_a_link_and_of_its_removal_save_what_the_state_at_that_point_holds() {
    // Catches: undo or redo of a link edit restoring the cells but not the saved links or their relationships
    // (a link that outlives its undo, a removal that does not come back, an orphaned relationship).
    let bytes = linked_workbook();
    let mut ed = EditorSession::open(&bytes).unwrap();
    let saved = |ed: &EditorSession| saved_links(&save_xlsx(ed.host(), &bytes).unwrap(), 1);
    let (one, two) = (
        link("B2", "http://one.example/"),
        link("B4", "http://two.example/"),
    );
    let strip = |l: Vec<(String, String, Option<String>, Option<String>)>| {
        l.into_iter()
            .map(|(a, p, _, _)| link(&a, &p))
            .collect::<Vec<_>>()
    };

    ed.apply_raw(
        "setHyperlink",
        json!({"sheet": 0, "row": 5, "col": 1, "address": "http://six.example/"}),
    )
    .unwrap();
    let set = strip(saved(&ed));
    assert_eq!(
        set,
        [one.clone(), two.clone(), link("B6", "http://six.example/")]
    );
    ed.apply_raw("removeHyperlink", json!({"sheet": 0, "row": 1, "col": 1}))
        .unwrap();
    let removed = strip(saved(&ed));
    assert_eq!(removed, [two.clone(), link("B6", "http://six.example/")]);

    ed.dispatch_chrome("edit.undo", &target("A1")).unwrap();
    assert_eq!(strip(saved(&ed)), set, "undo of the removal");
    ed.dispatch_chrome("edit.undo", &target("A1")).unwrap();
    assert_eq!(
        strip(saved(&ed)),
        [one.clone(), two.clone()],
        "undo of the new link"
    );
    ed.dispatch_chrome("edit.redo", &target("A1")).unwrap();
    assert_eq!(strip(saved(&ed)), set, "redo of the new link");
    ed.dispatch_chrome("edit.redo", &target("A1")).unwrap();
    assert_eq!(strip(saved(&ed)), removed, "redo of the removal");
}

/// The edit and the move of the two-link workbook, in either order, then one save.
fn edit_and_move(edit_first: bool) {
    let bytes = linked_workbook();
    let mut ed = EditorSession::open(&bytes).unwrap();
    // The shell reads the file's tables and autofilters before any move; this file has none.
    ed.host_mut().carried = Some(Default::default());
    let edit = |ed: &mut EditorSession| {
        ed.apply_raw(
            "setHyperlink",
            json!({"sheet": 0, "row": 1, "col": 1, "address": "http://new.example/"}),
        )
        .unwrap();
    };
    let cut = |ed: &mut EditorSession| {
        ed.apply_raw(
            "moveCells",
            json!({"sheet": 0, "range": "B4", "row": 3, "col": 1, "toSheet": 1}),
        )
        .unwrap();
    };
    if edit_first {
        edit(&mut ed);
        cut(&mut ed);
    } else {
        cut(&mut ed);
        edit(&mut ed);
    }
    let saved = save_xlsx(ed.host(), &bytes).unwrap();
    let order = if edit_first {
        "edit then move"
    } else {
        "move then edit"
    };
    // The edited link is the only one left on Sheet1, with its new relationship alone; the moved one is on
    // `My Sheet` only, keeping its ScreenTip and its target.
    assert_eq!(
        saved_links(&saved, 1),
        [link("B2", "http://new.example/")],
        "{order}"
    );
    assert_eq!(
        saved_links(&saved, 2),
        [link("B4", "http://two.example/")],
        "{order}"
    );
    let rels = |n: u32| opt_part(&saved, &format!("xl/worksheets/_rels/sheet{n}.xml.rels"));
    assert_eq!(
        rels(1).matches("<Relationship ").count(),
        1,
        "{order}: {}",
        rels(1)
    );
    assert_eq!(
        rels(2).matches("<Relationship ").count(),
        1,
        "{order}: {}",
        rels(2)
    );
    assert!(
        part(&saved, "xl/worksheets/sheet2.xml").contains("tooltip=\"Two\""),
        "{order}"
    );
}

#[test]
fn a_link_edit_and_a_cut_move_to_another_sheet_in_one_session_each_leave_their_own_links() {
    // Catches: the moved link also left on the source sheet, duplicated, or dropped from the destination; the
    // edited link wrong or its old relationship left orphaned; and either of these depending on which came first.
    edit_and_move(true);
    edit_and_move(false);
}
