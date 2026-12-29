// SPDX-License-Identifier: MIT
//! Reads that answer questions about the workbook (Find, hyperlink lookup, and the chart-cell load) must see the
//! workbook as edited once an edit session exists, never the file as opened (#1264).
#![cfg(test)]

use std::io::{Cursor, Write};

use nitro_xml_xlsx::SearchOptions;
use serde_json::Value;

use crate::handle::Handle;

const NS: &str = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const PKG_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

/// A1 `seed`, B1 `link` with an external hyperlink on B1.
fn workbook() -> Vec<u8> {
    let ct = "application/vnd.openxmlformats-officedocument.spreadsheetml";
    let parts: Vec<(&str, String)> = vec![
        ("[Content_Types].xml", format!("{XML}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"{ct}.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"{ct}.worksheet+xml\"/></Types>")),
        ("_rels/.rels", format!("{XML}<Relationships xmlns=\"{PKG_REL}\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>")),
        ("xl/workbook.xml", format!("{XML}<workbook {NS} xmlns:r=\"{REL}\"><sheets><sheet name=\"S\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>")),
        ("xl/_rels/workbook.xml.rels", format!("{XML}<Relationships xmlns=\"{PKG_REL}\"><Relationship Id=\"rId1\" Type=\"{REL}/worksheet\" Target=\"worksheets/sheet1.xml\"/></Relationships>")),
        ("xl/worksheets/_rels/sheet1.xml.rels", format!("{XML}<Relationships xmlns=\"{PKG_REL}\"><Relationship Id=\"rId1\" Type=\"{REL}/hyperlink\" Target=\"https://example.com/as-opened\" TargetMode=\"External\"/></Relationships>")),
        ("xl/worksheets/sheet1.xml", format!("{XML}<worksheet {NS} xmlns:r=\"{REL}\"><sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>seed</t></is></c><c r=\"B1\" t=\"inlineStr\"><is><t>link</t></is></c></row></sheetData><hyperlinks><hyperlink ref=\"B1\" r:id=\"rId1\"/></hyperlinks></worksheet>")),
    ];
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    for (name, body) in parts {
        out.start_file(name, opts).expect("start");
        out.write_all(body.as_bytes()).expect("write");
    }
    out.finish().expect("finish").into_inner()
}

fn editable() -> Handle {
    let mut h = Handle::new(workbook());
    h.open_document("find.xlsx").expect("open");
    h.load_editor_chrome();
    h.set_read_only(false);
    h
}

fn edit(h: &mut Handle, spec: &str) {
    h.apply_edit(spec).expect("edit");
}

fn hits(h: &mut Handle, query: &str) -> Vec<(u64, u64)> {
    let bytes = h.bytes.clone();
    let v = h
        .xlsx
        .as_mut()
        .expect("xlsx")
        .search(&bytes, query, SearchOptions::default())
        .expect("search");
    v.as_array()
        .expect("list")
        .iter()
        .map(|m| {
            (
                m["row"].as_u64().expect("row"),
                m["col"].as_u64().expect("col"),
            )
        })
        .collect()
}

fn link_at(h: &mut Handle, row: u32, col: u32) -> Option<Value> {
    let bytes = h.bytes.clone();
    h.xlsx
        .as_mut()
        .expect("xlsx")
        .hyperlink_at(&bytes, 0, row, col)
        .expect("lookup")
}

#[test]
fn search_sees_filled_typed_and_deleted_cells() {
    // Catches: Find reading the file as opened after an edit session exists, so it misses text filled down or
    // typed in the session and still finds text the user deleted.
    // No search before the first edit: a search on the lazy first view would materialise (and drop) it.
    let mut h = editable();
    edit(
        &mut h,
        r#"{"command":"fillRange","sheet":0,"range":"A1","direction":"down","mode":"copy","count":2}"#,
    );
    assert_eq!(
        hits(&mut h, "seed"),
        vec![(0, 0), (1, 0), (2, 0)],
        "filled copies"
    );
    edit(
        &mut h,
        r#"{"command":"setCellInput","sheet":0,"row":6,"col":3,"text":"typedzz"}"#,
    );
    assert_eq!(hits(&mut h, "typedzz"), vec![(6, 3)], "typed text");
    edit(
        &mut h,
        r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":""}"#,
    );
    assert_eq!(hits(&mut h, "seed"), vec![(1, 0), (2, 0)], "deleted A1");
}

#[test]
fn hyperlink_lookup_follows_a_link_moved_by_an_edit() {
    // Catches: the hyperlink lookup reading the as-opened sheet, so after Insert Row the link is still found on
    // its old cell and missing on the cell it moved to.
    // No lookup before the edit: one on the lazy first view would materialise (and drop) it.
    let mut h = editable();
    edit(
        &mut h,
        r#"{"command":"insertRows","sheet":0,"at":0,"count":1}"#,
    );
    assert!(
        link_at(&mut h, 0, 1).is_none(),
        "B1 no longer holds the link"
    );
    let moved = link_at(&mut h, 1, 1).expect("link on B2");
    assert_eq!(moved["target"], "https://example.com/as-opened");
}

#[test]
fn chart_cell_load_does_not_reparse_the_file_over_the_edits() {
    // Catches: opening a sheet with a cache-less chart after a structure edit re-parsing the file as opened
    // (`materialise_full`) over the viewer's synced copy, so every sheet shows its cells as opened.
    let bytes = std::fs::read(format!(
        "{}/../../../fixtures/upstream/xlsx/2f38830758e8_openpyxl-features.xlsx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture");
    let mut h = Handle::new(bytes.clone());
    h.open_document("x.xlsx").expect("open");
    h.load_editor_chrome();
    h.set_read_only(false);
    // The file protects this sheet (without a password).
    edit(
        &mut h,
        r#"{"command":"protectSheet","sheet":0,"protect":false}"#,
    );
    edit(
        &mut h,
        r#"{"command":"setCellInput","sheet":0,"row":40,"col":8,"text":"edited-after-open"}"#,
    );
    edit(
        &mut h,
        r#"{"command":"insertRows","sheet":0,"at":60,"count":1}"#,
    );
    let x = h.xlsx.as_mut().expect("xlsx");
    // A structure edit keeps the grid in the host (it used to copy every cell into the viewer).
    assert!(
        x.lazy_is_some_for_test() && x.grid_in_host,
        "precondition: the lazy view is alive and the painter reads the edit host"
    );
    // The user goes to the sheet that carries the charts.
    x.active = 1;
    x.ensure_chart_cells_with(&bytes, nitro_xml_xlsx::parse_worksheet_at)
        .expect("chart cells");
    let sheet = x.sheet_ref(0).expect("sheet");
    assert!(
        sheet.cells.iter().any(|c| c.row == 40 && c.col == 8),
        "the typed cell is gone from the viewer's copy"
    );
}

#[test]
fn hyperlink_lookup_on_a_missing_sheet_is_an_error() {
    // Catches: a session lookup for a sheet the host lacks quietly answering from the file as opened.
    let mut h = editable();
    edit(
        &mut h,
        r#"{"command":"setCellInput","sheet":0,"row":3,"col":3,"text":"x"}"#,
    );
    let bytes = h.bytes.clone();
    let err = h
        .xlsx
        .as_mut()
        .expect("xlsx")
        .hyperlink_at(&bytes, 4, 0, 0)
        .expect_err("no sheet 4");
    assert!(err.contains("out of range"), "{err}");
}

/// The strings one paint of the active sheet draws; empty when nothing was painted at all.
fn painted(h: &mut Handle) -> Vec<String> {
    let bytes = h.bytes.clone();
    let mut strings = crate::transport::StringTable::new();
    let mut commands = nitro_xml_render::CommandBuffer::new();
    let mut measures = nitro_xml_render::MeasureBatch::default();
    let x = h.xlsx.as_mut().expect("xlsx");
    x.paint(&bytes, &mut strings, &mut commands, &mut measures);
    (0..strings.len())
        .filter_map(|i| strings.resolve(i).map(str::to_owned))
        .collect()
}

#[test]
fn a_chart_on_a_duplicated_sheet_redraws_when_its_cells_are_typed() {
    // Catches: the chart of the copy staying on the values of the file, because the copy's name ("Second (2)") has
    // parentheses, while the cells and totals around it change.
    let bytes =
        include_bytes!("../../../../fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx");
    let mut h = Handle::new(bytes.to_vec());
    h.open_document("features.xlsx").expect("open");
    h.load_editor_chrome();
    h.set_read_only(false);
    // A value ten times the others gives the value axis other labels.
    let tall = |h: &mut Handle| {
        painted(h)
            .iter()
            .any(|s| s.contains("<svg") && s.contains(">2,000<"))
    };
    h.shell_action("cmd", r#"sheet.do:{"op":"duplicateSheet","index":1}"#)
        .expect("duplicate");
    h.xlsx.as_mut().expect("xlsx").active = 2;
    assert!(!tall(&mut h));
    edit(
        &mut h,
        r#"{"command":"setCellInput","sheet":2,"row":1,"col":2,"text":"1900"}"#,
    );
    assert!(tall(&mut h), "the copy's chart follows the copy's cells");
    h.xlsx.as_mut().expect("xlsx").active = 1;
    assert!(!tall(&mut h), "the original's chart is left alone");
}

#[test]
fn a_sheet_added_in_the_session_paints_its_own_cells() {
    // Catches: a sheet added after an edit painting nothing (it was looked up in the file as opened), so the tab
    // changed while the grid still showed the previous sheet and typed text never appeared.
    let mut h = editable();
    edit(
        &mut h,
        r#"{"command":"setCellInput","sheet":0,"row":3,"col":0,"text":"typed-first"}"#,
    );
    assert!(painted(&mut h).iter().any(|s| s == "seed"));
    h.shell_action("cmd", r#"sheet.do:{"op":"addSheet","at":0}"#)
        .expect("add sheet");
    edit(
        &mut h,
        r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"on-new-sheet"}"#,
    );
    let drawn = painted(&mut h);
    assert!(drawn.iter().any(|s| s == "on-new-sheet"), "{drawn:?}");
    assert!(!drawn.iter().any(|s| s == "seed"), "{drawn:?}");
}

#[test]
fn grouping_and_the_data_tools_change_the_sheet_on_screen() {
    // Catches: a group, a removed duplicate or a split column changed in the editor but still painted as before, the
    // outline buttons asked for a sheet that never answers, and a dialog's count read from the file as opened.
    let mut h = editable();
    let rows = r#"{"command":"setCellBlock","sheet":0,"row":0,"col":0,"rows":[["t-one"],["t-two"],["T-ONE"],["t,split"]]}"#;
    edit(&mut h, rows);
    let ask = |h: &mut Handle, arg: &str| -> serde_json::Value {
        let raw = h.shell_action("host-data-tool", arg).expect("data tool");
        serde_json::from_str(&raw).expect("json")
    };
    let info = ask(
        &mut h,
        r#"{"tool":"duplicates","range":"A1:A4","header":false}"#,
    );
    assert_eq!(info["removed"], 1, "{info}");
    edit(
        &mut h,
        r#"{"command":"removeDuplicates","sheet":0,"row":0,"col":0,"range":"A1:A4","header":false}"#,
    );
    let drawn = painted(&mut h);
    assert!(!drawn.iter().any(|s| s == "T-ONE"), "{drawn:?}");
    edit(
        &mut h,
        r#"{"command":"textToColumns","sheet":0,"range":"A3","delimiters":[","]}"#,
    );
    let drawn = painted(&mut h);
    assert!(drawn.iter().any(|s| s == "split"), "{drawn:?}");

    edit(
        &mut h,
        r#"{"command":"setOutline","sheet":0,"axis":"row","action":"group","from":1,"to":1}"#,
    );
    edit(
        &mut h,
        r#"{"command":"setOutline","sheet":0,"axis":"row","action":"collapse","from":1,"to":1}"#,
    );
    let drawn = painted(&mut h);
    assert!(!drawn.iter().any(|s| s == "t-two"), "{drawn:?}");
    let raw = h.shell_action("host-outline", "").expect("outline");
    let outline: serde_json::Value = serde_json::from_str(&raw).expect("json");
    assert_eq!(outline["rows"][0]["collapsed"], true, "{outline}");
    assert_eq!(outline["rows"][0]["summary"], 2);
    h.shell_action("cmd", "data.clear-outline").expect("clear");
    let drawn = painted(&mut h);
    assert!(drawn.iter().any(|s| s == "t-two"), "{drawn:?}");
}

#[test]
fn a_protected_sheet_says_so_to_the_page_and_refuses_with_a_message() {
    // Catches: Protect Sheet that the button cannot see, a refused key or command that ends as an error or as silence
    // instead of the message box's text, and an unprotect that takes any password.
    let mut h = editable();
    let ask = |h: &mut Handle, arg: &str| -> serde_json::Value {
        let raw = h.shell_action("host-protection", arg).expect("ask");
        serde_json::from_str(&raw).expect("json")
    };
    assert_eq!(ask(&mut h, "{}")["state"], "");
    let salt: Vec<u8> = (0..16).collect();
    let made = ask(
        &mut h,
        &serde_json::json!({ "password": "pw", "salt": salt }).to_string(),
    );
    let spec = serde_json::json!({ "command": "protectSheet", "sheet": 0, "hash": made["hash"] });
    edit(&mut h, &spec.to_string());
    assert_eq!(ask(&mut h, "{}")["state"], "2");

    let key = h
        .editor_key("7", false, false, false, false, false)
        .expect("a refused key is an answer");
    assert!(key.contains("sheet_protected"), "{key}");
    for id in [
        "home.bold",
        "home.clear-contents",
        "cells.insert-rows",
        "home.merge-center",
    ] {
        let answer = h.shell_action("cmd", id).expect(id);
        assert!(answer.contains("on a protected sheet"), "{id}: {answer}");
    }

    let right = ask(&mut h, r#"{"check":"pw"}"#);
    let off = serde_json::json!({ "command": "protectSheet", "sheet": 0, "protect": false, "hash": right["hash"] });
    edit(&mut h, &off.to_string());
    assert_eq!(ask(&mut h, "{}")["state"], "");
}

#[test]
fn sparklines_are_drawn_follow_the_tab_and_go_with_undo() {
    // Catches: sparklines that are in the model but never painted, a Sparkline tab whose buttons change nothing, and an
    // undone one still on screen.
    let mut h = editable();
    edit(
        &mut h,
        r#"{"command":"setCellBlock","sheet":0,"row":0,"col":1,"rows":[["1","4","-2"]]}"#,
    );
    edit(
        &mut h,
        r#"{"command":"insertSparklines","sheet":0,"kind":"line","data":"B1:D1","location":"A1"}"#,
    );
    let marks = |h: &mut Handle| -> (usize, usize) {
        let drawn = painted(h);
        let svg = |tag: &str| drawn.iter().filter(|s| s.contains(tag)).count();
        (svg("stroke-linejoin"), svg("<rect"))
    };
    assert_eq!(marks(&mut h), (1, 0));
    h.shell_action("cmd", "sparkline.kind=column")
        .expect("kind");
    assert_eq!(marks(&mut h), (0, 1));
    h.shell_action("cmd", "sparkline.high").expect("high");
    let drawn = painted(&mut h);
    assert!(
        drawn.iter().any(|s| s.contains("\"high\":true")),
        "the tab reads the state off the grid"
    );
    h.shell_action("cmd", "edit.undo").expect("undo");
    h.shell_action("cmd", "edit.undo").expect("undo");
    assert_eq!(marks(&mut h), (1, 0));
    h.shell_action("cmd", "sparkline.clear").expect("clear");
    assert_eq!(marks(&mut h), (0, 0));
}

#[test]
fn a_pivot_table_opens_on_its_sheet_and_tells_the_pane_what_it_holds() {
    // Catches: a new report made on a sheet nobody sees, a pane that is not told of a change or of its undo, fold boxes and
    // field buttons that are not drawn, and a refusal that reaches the page without its code.
    let mut h = editable();
    edit(
        &mut h,
        r#"{"command":"setCellBlock","sheet":0,"row":0,"col":0,"rows":[["Region","Rep","Sales"],["East","Ann","10"],["West","Bo","20"],["West","Cy","30"]]}"#,
    );
    edit(
        &mut h,
        r#"{"command":"createPivotTable","sheet":0,"row":1,"col":1}"#,
    );
    let drawn = painted(&mut h);
    let has = |drawn: &[String], what: &str| drawn.iter().any(|s| s.contains(what));
    assert!(has(&drawn, "pivot-empty"), "the empty report has its box");
    assert!(
        has(&drawn, "\"name\":\"PivotTable1\""),
        "the pane hears of it"
    );
    let pane = |h: &mut Handle, what: &str| -> serde_json::Value {
        let said = h.data_tool_op(what).expect("answer");
        serde_json::from_str(&said).expect("json")
    };
    assert_eq!(pane(&mut h, r#"{"tool":"pivot"}"#)["source"], "S!A1:C4");
    edit(
        &mut h,
        r#"{"command":"setPivotTable","sheet":0,"pivot":"PivotTable1","rows":["Region","Rep"],"values":["Sales"]}"#,
    );
    let drawn = painted(&mut h);
    assert!(has(&drawn, "pivot-drill-3-0") && has(&drawn, "pivot-field-button-2-0"));
    assert!(has(&drawn, "Sum of Sales"));
    let items = pane(&mut h, r#"{"tool":"pivot-items","field":"Rep"}"#);
    assert_eq!(items["items"][1]["text"], "Bo");
    let cell = pane(&mut h, r#"{"tool":"pivot-cell","row":3,"col":0}"#);
    assert_eq!(
        (&cell["item"], &cell["collapsed"]),
        (&"s:East".into(), &false.into())
    );
    h.shell_action("cmd", "edit.undo").expect("undo");
    let info = pane(&mut h, r#"{"tool":"pivot"}"#);
    assert_eq!(info["rows"], serde_json::json!([]));
    assert!(has(&painted(&mut h), "pivot-empty"));
}

#[test]
fn a_frame_says_where_it_is_scrolled_and_how_far_the_sheet_goes() {
    // Catches: scrollbars sized for the painter's margin instead of the used cells, that count the frozen rows twice, stay
    // at the old place after a scroll, or step by a fixed size instead of to the next row.
    let mut h = editable();
    edit(
        &mut h,
        r#"{"command":"setCellBlock","sheet":0,"row":99,"col":2,"rows":[["1"]]}"#,
    );
    let state = |h: &mut Handle, dx: i32, dy: i32| -> Vec<i32> {
        let x = h.xlsx.as_mut().expect("xlsx");
        x.scroll_x += dx;
        x.scroll_y += dy;
        painted(h)
            .iter()
            .map(|s| {
                s.split(' ')
                    .filter_map(|n| n.parse().ok())
                    .collect::<Vec<i32>>()
            })
            .find(|v| v.len() == 12)
            .expect("data-scroll")
    };
    let at_start = state(&mut h, 0, 0);
    assert_eq!(at_start[..4], [0, 0, 192, 2000]);
    assert_eq!(at_start[6..], [0, 0, 64, 0, 20, 0]);
    let moved = state(&mut h, 100, 50);
    assert_eq!(moved[..4], [100, 50, 192, 2000]);
    assert_eq!(moved[6..], [1, 2, 28, 36, 10, 10]);
    let whole = state(&mut h, 28, 10);
    assert_eq!(whole[6..], [2, 3, 64, 64, 20, 20]);
    let x = h.xlsx.as_mut().expect("xlsx");
    (x.scroll_x, x.scroll_y) = (0, 0);
    h.shell_action("cmd", "view.freeze-top-row")
        .expect("freeze");
    let frozen = state(&mut h, 0, 0);
    assert_eq!(frozen[2..4], [192, 1980]);
    assert_eq!(frozen[5], at_start[5] + 20);
    assert_eq!(frozen[7], 1);
}

#[test]
fn trace_arrows_go_a_level_further_and_leave_with_their_formula() {
    // Catches: a second press that draws the first level again, an arrow to another sheet drawn into this one's cells, and an
    // arrow that stays after its formula was changed or moved.
    let mut h = editable();
    edit(
        &mut h,
        r#"{"command":"setCellBlock","sheet":0,"row":0,"col":0,"rows":[["1","2","3"],["=SUM(A1:C1)","=A2/0",""],["=B2+A1","",""]]}"#,
    );
    let ask = |h: &mut Handle, op: &str, arg: &str| -> Value {
        serde_json::from_str(&h.shell_action(op, arg).expect(op)).expect("json")
    };
    let arrows = |h: &mut Handle| -> (usize, usize) {
        let drawn = painted(h);
        let body = drawn.iter().find(|s| s.contains("<line")).cloned();
        let body = body.unwrap_or_default();
        (
            body.matches("<line").count(),
            body.matches("d13438\" stroke-width").count(),
        )
    };
    h.shell_action("select", "A3").expect("select");
    let added = |v: Value| v["added"].as_u64().expect("added");
    assert_eq!(added(ask(&mut h, "host-trace", "precedents")), 2);
    // B2 holds #DIV/0!, so its arrow is red.
    assert_eq!(arrows(&mut h), (2, 1));
    assert_eq!(added(ask(&mut h, "host-trace", "precedents")), 1);
    assert_eq!(added(ask(&mut h, "host-trace", "precedents")), 1);
    assert_eq!(added(ask(&mut h, "host-trace", "precedents")), 0);
    assert_eq!(arrows(&mut h).0, 4);
    edit(
        &mut h,
        r#"{"command":"setCellBlock","sheet":0,"row":2,"col":0,"rows":[["=A1"]]}"#,
    );
    assert_eq!(arrows(&mut h).0, 2);
    ask(&mut h, "host-trace", "remove");
    assert_eq!(arrows(&mut h).0, 0);

    h.shell_action("select", "B2").expect("select");
    let start = ask(&mut h, "host-evaluate", "start");
    assert_eq!(
        (start["cell"].as_str(), start["part"].as_str()),
        (Some("S!B2"), Some("A2"))
    );
    ask(&mut h, "host-evaluate", "step");
    let end = ask(&mut h, "host-evaluate", "step");
    assert_eq!(
        (
            end["after"].as_str(),
            end["before"].as_str(),
            end["done"].as_bool()
        ),
        (Some(""), Some("#DIV/0!"), Some(true))
    );
}

#[test]
fn comments_are_listed_without_an_edit_session_and_follow_every_edit() {
    // Catches: a read-only viewer that opens an edit session to list comments, a new comment without a date, and a list or
    // a cell's box that still shows the conversation as it was before an edit, a reply or an undo.
    let bytes =
        include_bytes!("../../../../fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx");
    let mut h = Handle::new(bytes.to_vec());
    h.open_document("c.xlsx").expect("open");
    let list = |h: &mut Handle| -> Value {
        serde_json::from_str(&h.shell_action("xlsx-comments", "").expect("list")).expect("json")
    };
    let first = list(&mut h);
    assert_eq!(first["comments"][0]["cell"], "A3");
    assert_eq!(
        first["comments"][0]["replies"][0]["author"],
        "Fixture Person"
    );
    assert!(
        h.xlsx.as_ref().expect("xlsx").edit.is_none(),
        "reading opened an edit session"
    );

    h.load_editor_chrome();
    h.set_read_only(false);
    h.apply_edit(
        r#"{"command":"addComment","sheet":0,"row":4,"col":1,"text":"New one","author":"Ann"}"#,
    )
    .expect("add");
    let now = list(&mut h);
    let made = &now["comments"][1];
    assert_eq!(
        (&made["cell"], &made["author"]),
        (&"B5".into(), &"Ann".into())
    );
    assert!(made["created"].as_str().expect("date").ends_with('Z'));
    let id = made["id"].as_str().expect("id").to_owned();
    h.apply_edit(&format!(
        r#"{{"command":"replyToComment","parentId":"{id}","text":"Answered","author":"Bo"}}"#
    ))
    .expect("reply");
    let boxes = h.shell_action("xlsx-notes", "").expect("notes");
    assert!(boxes.contains("Ann: New one\\nBo: Answered"), "{boxes}");
    h.apply_edit(r#"{"command":"edit.undo"}"#).expect("undo");
    assert_eq!(
        list(&mut h)["comments"][1]["replies"],
        Value::Array(Vec::new())
    );
}

#[test]
fn flash_fill_says_when_there_is_no_pattern() {
    // Catches: Flash Fill doing nothing and saying nothing when no pattern fits, because the refusal lost its code on the way.
    let mut h =
        Handle::new(include_bytes!("../../../../fixtures/generated/xlsx/cells_1k.xlsx").to_vec());
    h.open_document("fill.xlsx").expect("open");
    h.load_editor_chrome();
    h.set_read_only(false);
    let x = h.xlsx.as_mut().expect("xlsx");
    (x.viewport_w, x.viewport_h) = (1200, 800);
    edit(&mut h, r#"{"command":"addSheet","name":"Tools"}"#);
    let sheet = h.xlsx.as_ref().unwrap().active;
    let rows = [
        ["Name", "City", "", "Ann,007"],
        ["Bolt", "Oslo", "", "Bo,012"],
        ["bolt", "Oslo", "", ""],
        ["Nut", "Rome", "", ""],
        ["Bolt", "Rome", "", ""],
        ["Screw", "Oslo", "", ""],
    ];
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate().filter(|(_, t)| !t.is_empty()) {
            edit(&mut h, &serde_json::json!({ "command": "setCellInput", "sheet": sheet, "row": r, "col": c, "text": text }).to_string());
        }
    }
    let ui = |r: String| -> Value { serde_json::from_str(&r).expect("json") };
    let key = |h: &mut Handle, k: &str| {
        h.editor_key(k, false, false, false, false, false).expect(k);
    };
    let kind = |h: &mut Handle, text: &str| {
        text.chars().for_each(|c| key(h, &c.to_string()));
        key(h, "Enter");
    };
    h.shell_action("select", "C2").expect("select");
    kind(&mut h, "Oslo: Bolt");
    h.shell_action("cmd", "data.flash-fill").expect("fill");
    h.shell_action("cmd", "edit.undo").expect("undo");
    kind(&mut h, "something else");
    let r = ui(h.shell_action("cmd", "data.flash-fill").expect("fill"));
    assert_eq!(r["pe"]["code"], "flash_fill_no_pattern", "{}", r["pe"]);
    let said = r["pe"]["message"].as_str().expect("a sentence");
    assert!(said.starts_with("No pattern was found"), "{said}");
}

#[test]
fn the_visual_checks_switch_draws_pivot_tables_as_plain_cells() {
    // Catches: another operation taking the name `xlsx-pivots`, so the visual gate compared Excel's PivotTable and table
    // styles with an oracle that draws neither (10% of the picture differed).
    let bytes = include_bytes!("../../../../fixtures/real/xlsx/poi-ExcelPivotTableSample.xlsx");
    let mut h = Handle::new(bytes.to_vec());
    h.open_document("x.xlsx").expect("open");
    let marks = |h: &mut Handle| painted(h).iter().any(|s| s.contains("xg-pv"));
    let list = h.shell_action("xlsx-pivot-list", "").expect("list");
    assert!(list.contains("PivotTable1"), "{list}");
    assert!(marks(&mut h));
    h.shell_action("xlsx-pivots", "hide").expect("hide");
    assert!(!marks(&mut h));
}

#[test]
fn catches_a_command_that_opens_another_sheet_leaving_the_old_selection() {
    // Catches: after a PivotTable goes on a sheet of its own, or an undo goes back to another sheet, the selection the page
    // reads staying on the cell of the sheet left behind while the formula bar shows the new one.
    let mut h = editable();
    let told = |h: &mut Handle| -> (String, String) {
        let said = h.shell_action("ui", "").expect("ui");
        let v: serde_json::Value = serde_json::from_str(&said).expect("json");
        let text = |k: &str| v["ui"][k].as_str().unwrap_or_default().to_owned();
        (text("selection"), text("active"))
    };
    edit(
        &mut h,
        r#"{"command":"setCellBlock","sheet":0,"row":0,"col":0,"rows":[["Region","Sales"],["East","10"],["West","20"]]}"#,
    );
    h.shell_action("select", "B3").expect("select");
    edit(
        &mut h,
        r#"{"command":"createPivotTable","sheet":0,"row":2,"col":1}"#,
    );
    assert_eq!(told(&mut h), ("A3".to_owned(), "A3".to_owned()));
    let sheet = h.xlsx.as_ref().expect("xlsx").active;
    edit(
        &mut h,
        &format!(
            r#"{{"command":"setPivotTable","sheet":{sheet},"pivot":"PivotTable1","rows":["Region"],"values":["Sales"]}}"#
        ),
    );
    // The rows behind a number go on a new sheet that has no selection of its own.
    h.shell_action("select", "B5").expect("select");
    edit(
        &mut h,
        &format!(r#"{{"command":"showPivotDetails","sheet":{sheet},"row":4,"col":1}}"#),
    );
    assert_eq!(told(&mut h), ("A1".to_owned(), "A1".to_owned()));
    h.shell_action("cmd", "edit.undo").expect("undo the list");
    assert_eq!(told(&mut h), ("B5".to_owned(), "B5".to_owned()));
    h.shell_action("cmd", "edit.undo").expect("undo the fields");
    h.shell_action("cmd", "edit.undo").expect("undo");
    assert_eq!(told(&mut h), ("B3".to_owned(), "B3".to_owned()));
}

#[test]
fn catches_a_late_web_font_not_telling_the_page_to_paint_the_rows_it_changes() {
    // Catches: #1316, the table of a web font that loaded after a row was AutoFit reaching the engine but not the rows
    // on screen, or the page not being told to paint them again; and a paint asked for when no row changes.
    let mut h = editable();
    let table = |px: f64| {
        let adv = vec![px.to_string(); 95].join(",");
        format!(r#"{{"sizes":[{{"px":16,"regular":[{adv}],"bold":[{adv}]}}]}}"#)
    };
    let sent = |h: &mut Handle, px: f64| {
        h.shell_action("host-font-advances", &table(px))
            .expect("advances")
    };
    assert_eq!(sent(&mut h, 5.0), "{}");
    edit(
        &mut h,
        r#"{"command":"setCellInput","sheet":0,"row":2,"col":0,"text":"alpha beta gamma delta epsilon zeta"}"#,
    );
    edit(
        &mut h,
        r#"{"command":"formatCells","sheet":0,"range":"A3","patch":{"alignment":{"wrapText":true}}}"#,
    );
    edit(
        &mut h,
        r#"{"command":"autoFitRowHeight","sheet":0,"rows":[2]}"#,
    );
    let height = |h: &Handle| {
        let sheet = h.xlsx.as_ref().expect("xlsx").sheet_ref(0).expect("sheet");
        nitro_xml_xlsx::view::metrics::create_grid_metrics(sheet, Default::default()).row_height(2)
    };
    let before = height(&h);
    assert_eq!(sent(&mut h, 11.0), r#"{"refit":true}"#);
    assert!(height(&h) > before, "{} {before}", height(&h));
    assert_eq!(sent(&mut h, 11.0), "{}");
}
