// SPDX-License-Identifier: MIT
//! Data > Remove Duplicates, Text to Columns, Goal Seek and Data Table (#1466): what they change, one undo step each,
//! and the saved file.
mod common;

use common::part;
use nitro_xml_xlsx::address::parse_address;
use nitro_xml_xlsx::edit::data_tools::{duplicates_json, split_json};
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use serde_json::{json, Value};

const FIXTURE: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");

/// A new sheet holding `rows` from A1.
fn sheet_with(rows: &[&[&str]]) -> (EditorSession, u32) {
    let mut s = EditorSession::open(FIXTURE).expect("open");
    s.apply_raw("addSheet", json!({"name": "Tools"}))
        .expect("sheet");
    let sheet = s.host().sheets.len() as u32 - 1;
    s.apply_raw(
        "setCellBlock",
        json!({"sheet": sheet, "row": 0, "col": 0, "rows": rows}),
    )
    .expect("seed");
    (s, sheet)
}

fn text(s: &EditorSession, sheet: u32, at: &str) -> String {
    let at = parse_address(at).expect("address");
    s.input_text(sheet, at.row, at.col)
}

/// The rows of a block as typed text, blanks as "".
fn block(s: &EditorSession, sheet: u32, rows: u32, cols: u32) -> Vec<Vec<String>> {
    (0..rows)
        .map(|r| (0..cols).map(|c| s.input_text(sheet, r, c)).collect())
        .collect()
}

fn step(s: &mut EditorSession, id: &str) {
    s.dispatch_chrome(id, &SelectionTarget::cell(0, 0, 0))
        .expect(id);
}

fn num(s: &EditorSession, sheet: u32, at: &str) -> f64 {
    let at = parse_address(at).expect("address");
    let ws = &s.host().sheets[sheet as usize];
    let cell = &ws.cells[ws.find_cell_pos(at.row, at.col).expect("cell")];
    match cell.value.to_json() {
        Value::Number(n) => n.as_f64().expect("number"),
        Value::String(raw) => raw
            .trim_start_matches("__NUM__:")
            .parse()
            .expect("number text"),
        other => panic!("{other}"),
    }
}

#[test]
fn catches_remove_duplicates_taking_the_wrong_rows() {
    // Catches: the header counted as data, letter case or a hidden difference in type telling equal rows apart, rows
    // below not closing up, the neighbour column moving with them, a formula still pointing at its old row, or an
    // undo that brings back only the values.
    let (mut s, sheet) = sheet_with(&[
        &["Name", "Qty", "Double", "", "Keep"],
        &["Bolt", "1", "=B2*2", "", "k1"],
        &["Nut", "2", "=B3*2", "", "k2"],
        &["bolt", "1", "=B4*2", "", "k3"],
        &["Screw", "3", "=B5*2", "", "k4"],
        &["Nut", "5", "=B6*2", "", "k5"],
    ]);
    let before = block(&s, sheet, 6, 5);
    let ask = json!({"sheet": sheet, "row": 1, "col": 0});
    let info = duplicates_json(s.host(), sheet, &ask).expect("info");
    assert_eq!(info["range"], "A1:C6");
    assert_eq!(info["header"], true);
    assert_eq!((&info["removed"], &info["unique"]), (&json!(1), &json!(4)));
    // By name only, "Nut 5" goes too.
    let by_name = json!({"sheet": sheet, "row": 1, "col": 0, "columns": [0], "header": true});
    let info = duplicates_json(s.host(), sheet, &by_name).expect("info");
    assert_eq!(
        info["message"],
        "2 duplicate values found and removed; 3 unique values remain."
    );
    s.apply_raw("removeDuplicates", by_name).expect("run");
    assert_eq!(
        block(&s, sheet, 6, 5),
        [
            ["Name", "Qty", "Double", "", "Keep"],
            ["Bolt", "1", "=B2*2", "", "k1"],
            ["Nut", "2", "=B3*2", "", "k2"],
            ["Screw", "3", "=B4*2", "", "k3"],
            ["", "", "", "", "k4"],
            ["", "", "", "", "k5"],
        ]
    );
    assert_eq!(num(&s, sheet, "C4"), 6.0, "the moved formula recalculates");
    step(&mut s, "edit.undo");
    assert_eq!(block(&s, sheet, 6, 5), before);
    assert_eq!(num(&s, sheet, "C5"), 6.0);
    step(&mut s, "edit.redo");
    assert_eq!(text(&s, sheet, "A4"), "Screw");
}

#[test]
fn catches_a_table_keeping_blank_rows_after_remove_duplicates() {
    // Catches: a table left at its old size, with blank rows inside it, in the editor or in the saved table part
    // (also for a table read from the file, whose part is kept and only patched).
    let (mut s, sheet) = sheet_with(&[
        &["Name", "Qty"],
        &["Bolt", "1"],
        &["Bolt", "1"],
        &["Nut", "2"],
    ]);
    s.apply_raw("createTable", json!({"sheet": sheet, "range": "A1:B4"}))
        .expect("table");
    let saved = s.save_settled(FIXTURE).expect("save");
    let mut s = EditorSession::open(&saved).expect("reopen");
    let end = |s: &EditorSession| s.host().sheets[sheet as usize].tables[0].range.end.row;
    s.apply_raw(
        "removeDuplicates",
        json!({"sheet": sheet, "row": 2, "col": 1}),
    )
    .expect("run");
    assert_eq!(end(&s), 2);
    step(&mut s, "edit.undo");
    assert_eq!(end(&s), 3, "undo gives the table its row back");
    step(&mut s, "edit.redo");
    let again = s.save_settled(&saved).expect("save");
    let table = s.host().sheets[sheet as usize].tables[0]
        .part_name
        .clone()
        .expect("part");
    let xml = part(&again, &table);
    assert_eq!(xml.matches("ref=\"A1:B3\"").count(), 2, "{xml}");
    let s = EditorSession::open(&again).expect("reopen");
    assert_eq!(end(&s), 2);
    assert_eq!(
        block(&s, sheet, 4, 2),
        [["Name", "Qty"], ["Bolt", "1"], ["Nut", "2"], ["", ""]]
    );
}

#[test]
fn catches_text_to_columns_splitting_wrong() {
    // Catches: a delimiter inside quotes splitting, repeated spaces making blank columns, a skipped column still
    // written, leading zeros lost in a Text column, day-first dates read month-first, or data to the right being
    // replaced without the dialog being told.
    let (mut s, sheet) = sheet_with(&[
        &["\"Smith, Ann\",00123,31/12/2025,x,10", "", "old"],
        &["", "", ""],
        &["Lee,00045,01/02/2026,y,20", "", ""],
    ]);
    let args = json!({
        "sheet": sheet, "range": "A1:A3", "delimiters": [","],
        "formats": ["general", "text", "dmy", "skip", "general"],
    });
    let preview = split_json(s.host(), sheet, &args).expect("preview");
    assert_eq!(preview["columns"], 5);
    assert_eq!(preview["area"], "A1:D3");
    assert_eq!(preview["replaces"], true, "C1 holds data");
    assert_eq!(preview["sample"][0]["fields"][0], "Smith, Ann");
    s.apply_raw("textToColumns", args).expect("split");
    assert_eq!(
        block(&s, sheet, 3, 4),
        [
            ["Smith, Ann", "00123", "12/31/2025", "10"],
            ["", "", "", ""],
            ["Lee", "00045", "2/1/2026", "20"],
        ]
    );
    step(&mut s, "edit.undo");
    assert_eq!(text(&s, sheet, "A3"), "Lee,00045,01/02/2026,y,20");
    assert_eq!(text(&s, sheet, "C1"), "old");
    step(&mut s, "edit.redo");
    // Opening a Text cell and pressing Enter keeps it as it is (it stored an apostrophe in front).
    let b1 = SelectionTarget::cell(sheet, 0, 1);
    s.begin_edit(&b1, None).expect("edit");
    s.commit_edit().expect("commit");
    assert_eq!(text(&s, sheet, "B1"), "00123");
    let ws = &s.host().sheets[sheet as usize];
    assert_eq!(
        ws.cells[ws.find_cell_pos(0, 1).expect("B1")]
            .value
            .to_json(),
        "00123"
    );

    let (mut s, sheet) = sheet_with(&[&["Ann   Smith"], &["Bo Lee"]]);
    s.apply_raw(
        "textToColumns",
        json!({"sheet": sheet, "range": "A1:A2", "delimiters": [" "], "consecutive": true, "destination": "$C$1"}),
    )
    .expect("split");
    assert_eq!(
        block(&s, sheet, 2, 4),
        [
            ["Ann   Smith", "", "Ann", "Smith"],
            ["Bo Lee", "", "Bo", "Lee"]
        ]
    );
    s.apply_raw(
        "textToColumns",
        json!({"sheet": sheet, "range": "C1:C2", "breaks": [2]}),
    )
    .expect("fixed width");
    assert_eq!(block(&s, sheet, 2, 4)[0][2..], ["An", "n"]);
    let two = s.apply_raw(
        "textToColumns",
        json!({"sheet": sheet, "range": "A1:B2", "delimiters": [" "]}),
    );
    assert!(two.is_err(), "one column at a time");
}

#[test]
fn catches_goal_seek_changing_the_sheet_or_missing_the_answer() {
    // Catches: Goal Seek unable to follow a chain of formulas, leaving its trial value behind in the workbook, or
    // accepting a cell without a formula as the goal.
    let (mut s, sheet) = sheet_with(&[
        &["Price", "10"],
        &["Units", "100"],
        &["Revenue", "=B1*B2"],
        &["Costs", "=400+B3*0.25"],
        &["Profit", "=B3-B4"],
    ]);
    let at = |a: &str| parse_address(a).expect("address");
    let found = s
        .goal_seek(sheet, at("B5"), 1100.0, at("B1"))
        .expect("seek");
    assert!(found.reached);
    assert!((found.input - 20.0).abs() < 1e-9, "{found:?}");
    assert_eq!(
        num(&s, sheet, "B5"),
        350.0,
        "the sheet still shows the old profit"
    );
    assert_eq!(text(&s, sheet, "B1"), "10");
    // The engine holds nothing of the search either: an unrelated edit recalculates from the old price.
    s.apply_raw(
        "setCellInput",
        json!({"sheet": sheet, "row": 1, "col": 1, "text": "200"}),
    )
    .expect("units");
    assert_eq!(num(&s, sheet, "B5"), 1100.0);
    assert!(s.goal_seek(sheet, at("B1"), 5.0, at("B2")).is_err());
    assert!(s.goal_seek(sheet, at("B5"), 5.0, at("B3")).is_err());
}

#[test]
fn catches_a_new_data_table_not_calculating_or_not_saved() {
    // Catches: What-If > Data Table leaving the grid blank, saving plain values in place of the table, letting one
    // result be typed over, or no way to delete the table again.
    let (mut s, sheet) = sheet_with(&[
        &["Price", "10", "", "=B1*B2", "100", "200"],
        &["Units", "3", "", "5", "", ""],
        &["", "", "", "7", "", ""],
    ]);
    let bad = json!({"sheet": sheet, "range": "D1:F3", "rowInput": "E2"});
    assert!(
        s.apply_raw("createDataTable", bad).is_err(),
        "an input inside the table"
    );
    s.apply_raw(
        "createDataTable",
        json!({"sheet": sheet, "range": "D1:F3", "rowInput": "$B$2", "colInput": "B1"}),
    )
    .expect("table");
    let grid = |s: &EditorSession| ["E2", "F2", "E3", "F3"].map(|a| num(s, sheet, a));
    assert_eq!(grid(&s), [500.0, 1000.0, 700.0, 1400.0]);
    assert_eq!(text(&s, sheet, "B1"), "10");
    let typed = s.apply_raw(
        "setCellInput",
        json!({"sheet": sheet, "row": 1, "col": 4, "text": "1"}),
    );
    assert!(typed
        .expect_err("refused")
        .to_string()
        .contains("part of a data table"));
    let saved = s.save_settled(FIXTURE).expect("save");
    let index = saved_sheet(&saved, "Tools");
    assert!(
        part(&saved, &index).contains(
            "<f t=\"dataTable\" ref=\"E2:F3\" dt2D=\"1\" dtr=\"1\" r1=\"B2\" r2=\"B1\"/>"
        ),
        "saved as a data table"
    );
    step(&mut s, "edit.undo");
    assert!(s.host().sheets[sheet as usize].data_tables.is_empty());
    assert_eq!(text(&s, sheet, "E2"), "");
    step(&mut s, "edit.redo");
    assert_eq!(grid(&s), [500.0, 1000.0, 700.0, 1400.0]);
    s.apply_raw(
        "setCellBlock",
        json!({"sheet": sheet, "row": 1, "col": 4, "rows": [["", ""], ["", ""]]}),
    )
    .expect("deleting every result deletes the table");
    assert!(s.host().sheets[sheet as usize].data_tables.is_empty());
    assert_eq!(text(&s, sheet, "F3"), "");
    step(&mut s, "edit.undo");
    assert_eq!(grid(&s), [500.0, 1000.0, 700.0, 1400.0]);
}

/// The part of the sheet called `name`.
fn saved_sheet(bytes: &[u8], name: &str) -> String {
    let s = EditorSession::open(bytes).expect("reopen");
    let i = s
        .host()
        .sheets
        .iter()
        .position(|w| w.name == name)
        .expect("sheet");
    s.host().workbook.sheets[i].part_name.clone().expect("part")
}

#[test]
fn flash_fill_follows_the_example_below_a_heading_in_one_undo_step() {
    // Catches: a heading read as an example (no pattern then), filled cells above the example or outside the list, a value the
    // person typed replaced, codes that lose their leading zeros, and more than one undo step.
    let (mut s, sheet) = sheet_with(&[
        &["Name", "Code", "First", ""],
        &["Ann Lee", "'A-007", "Ann", "'007"],
        &["Bo Ek", "'B-012", "", ""],
        &["Cy Dahl", "'C-100", "Cyrus", ""],
        &["Di Ito", "'D-040", "", ""],
        &["", "", "", ""],
        &["Other", "list", "", ""],
    ]);
    let refused = s
        .dispatch_chrome("data.flash-fill", &SelectionTarget::cell(sheet, 2, 2))
        .expect_err("Cyrus fits no pattern");
    let refused = refused.to_string();
    assert!(refused.contains("flash_fill_no_pattern"), "{refused}");
    s.apply_raw(
        "setCellBlock",
        json!({"sheet": sheet, "row": 3, "col": 2, "rows": [[""]]}),
    )
    .expect("clear");
    s.dispatch_chrome("data.flash-fill", &SelectionTarget::cell(sheet, 2, 2))
        .expect("names");
    s.dispatch_chrome("data.flash-fill", &SelectionTarget::cell(sheet, 2, 3))
        .expect("codes");
    let col = |s: &EditorSession, c: usize| -> Vec<String> {
        block(s, sheet, 7, 4)
            .into_iter()
            .map(|r| r[c].clone())
            .collect()
    };
    assert_eq!(col(&s, 2), ["First", "Ann", "Bo", "Cy", "Di", "", ""]);
    assert_eq!(col(&s, 3), ["", "'007", "'012", "'100", "'040", "", ""]);
    step(&mut s, "edit.undo");
    assert_eq!(col(&s, 3), ["", "'007", "", "", "", "", ""]);
    assert_eq!(col(&s, 2)[2], "Bo");
    step(&mut s, "edit.undo");
    assert_eq!(col(&s, 2), ["First", "Ann", "", "", "", "", ""]);
}

#[test]
fn flash_fill_keeps_up_with_a_long_list() {
    // Catches: a search repeated for every row, which would freeze the sheet for seconds.
    let rows: Vec<Vec<String>> = (0..20_000)
        .map(|i| {
            let first = if i == 0 {
                "User0.Test0".into()
            } else {
                String::new()
            };
            vec![format!("Test{i}, User{i}"), first]
        })
        .collect();
    let rows: Vec<Vec<&str>> = rows
        .iter()
        .map(|r| r.iter().map(String::as_str).collect())
        .collect();
    let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
    let (mut s, sheet) = sheet_with(&rows);
    let start = std::time::Instant::now();
    s.dispatch_chrome("data.flash-fill", &SelectionTarget::cell(sheet, 1, 1))
        .expect("fill");
    let took = start.elapsed();
    println!("flash fill of 20k rows: {took:?}");
    assert_eq!(text(&s, sheet, "B20000"), "User19999.Test19999");
    assert!(took.as_secs() < 20, "{took:?} in a debug build");
}

/// The formula at `at` as Evaluate Formula shows it, press by press; the part worked out next is in brackets.
fn evaluated(s: &EditorSession, sheet: u32, at: &str) -> Vec<String> {
    let mut e = nitro_xml_xlsx::editor::evaluation(s.host(), sheet, parse_address(at).expect("at"))
        .expect("a formula");
    let mut out = Vec::new();
    for _ in 0..30 {
        let now = e.shown();
        if now.done {
            out.push(format!("{}{}", now.before, now.after));
            return out;
        }
        out.push(format!("{}[{}]{}", now.before, now.part, now.after));
        e.step();
    }
    panic!("never done: {out:?}");
}

#[test]
fn evaluate_formula_works_from_the_inside_out() {
    // Catches: a range replaced by one cell, parentheses lost (2*(3+4) read as 2*3+4), the branch IF does not take worked out
    // first, an empty cell shown as 0 where the formula asks whether it is "", and a result other than the cell's.
    let (mut s, sheet) = sheet_with(&[
        &["2", "3", "4", "", "=A1*(B1+C1)"],
        &["10", "20", "30", "", "=IF(A1>5,SUM(A2:C2),ROUND(A2/B1,2))"],
        &["x", "", "", "", "=IF(B3=\"\",A3&\"!\",1/0)"],
        &["", "", "", "", "=SUMPRODUCT((A2:C2>10)*A2:C2)+ROW(A4)"],
        &["", "", "", "", "=IFERROR(VLOOKUP(A1,A2:C2,2,FALSE),-A1%)"],
    ]);
    assert_eq!(
        evaluated(&s, sheet, "E1"),
        [
            "[A1]*(B1+C1)",
            "2*([B1]+C1)",
            "2*(3+[C1])",
            "2*([3+4])",
            "[2*7]",
            "14"
        ]
    );
    assert_eq!(
        evaluated(&s, sheet, "E2"),
        [
            "IF([A1]>5,SUM(A2:C2),ROUND(A2/B1,2))",
            "IF([2>5],SUM(A2:C2),ROUND(A2/B1,2))",
            "IF(FALSE,SUM(A2:C2),ROUND([A2]/B1,2))",
            "IF(FALSE,SUM(A2:C2),ROUND(10/[B1],2))",
            "IF(FALSE,SUM(A2:C2),ROUND([10/3],2))",
            "IF(FALSE,SUM(A2:C2),[ROUND(3.33333333333333,2)])",
            "[IF(FALSE,SUM(A2:C2),3.33)]",
            "3.33",
        ]
    );
    assert_eq!(
        evaluated(&s, sheet, "E3"),
        [
            "IF([B3]=\"\",A3&\"!\",1/0)",
            "IF([B3=\"\"],A3&\"!\",1/0)",
            "IF(TRUE,[A3]&\"!\",1/0)",
            "IF(TRUE,[\"x\"&\"!\"],1/0)",
            "[IF(TRUE,\"x!\",1/0)]",
            "\"x!\"",
        ]
    );
    assert_eq!(
        evaluated(&s, sheet, "E4"),
        [
            "[SUMPRODUCT((A2:C2>10)*A2:C2)]+ROW(A4)",
            "50+[ROW(A4)]",
            "[50+4]",
            "54"
        ]
    );
    assert_eq!(
        evaluated(&s, sheet, "E5").last().map(String::as_str),
        Some("-0.02")
    );
    assert!(
        nitro_xml_xlsx::editor::evaluation(s.host(), sheet, parse_address("A1").expect("at"))
            .is_none()
    );
    // Looking changes nothing.
    assert_eq!(num(&s, sheet, "E1"), 14.0);
    step(&mut s, "edit.undo");
}
