// SPDX-License-Identifier: MIT
//! Data > Outline > Subtotal (#1466): the total rows, the groups, what follows them, and undo.
mod common;

use common::part;
use nitro_xml_xlsx::edit::outline::outline_json;
use nitro_xml_xlsx::edit::subtotal::subtotal_json;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use serde_json::{json, Value};

const FIXTURE: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");

fn sheet_with(rows: &[Vec<String>]) -> (EditorSession, u32) {
    let mut s = EditorSession::open(FIXTURE).expect("open");
    s.apply_raw("addSheet", json!({"name": "Sales"}))
        .expect("sheet");
    let sheet = s.host().sheets.len() as u32 - 1;
    let args = json!({"sheet": sheet, "row": 0, "col": 0, "rows": rows});
    s.apply_raw("setCellBlock", args).expect("seed");
    (s, sheet)
}

fn sales() -> (EditorSession, u32) {
    let rows = [
        ["Region", "Rep", "Units", "Sales"],
        ["East", "Ann", "1", "10"],
        ["east", "Ann", "2", "20"],
        ["East", "Bo", "3", "30"],
        ["West", "Cy", "4", "40"],
        ["", "", "", ""],
        ["Check", "", "", "=SUM(D2:D5)"],
        ["Last", "", "", "=D5*2"],
    ];
    sheet_with(&rows.map(|r| r.map(str::to_owned).to_vec()))
}

fn block(s: &EditorSession, sheet: u32, rows: u32) -> Vec<Vec<String>> {
    (0..rows)
        .map(|r| (0..4).map(|c| s.input_text(sheet, r, c)).collect())
        .collect()
}

fn num(s: &EditorSession, sheet: u32, row: u32, col: u32) -> f64 {
    let ws = &s.host().sheets[sheet as usize];
    let cell = &ws.cells[ws.find_cell_pos(row, col).expect("cell")];
    match cell.value.to_json() {
        Value::Number(n) => n.as_f64().expect("number"),
        Value::String(raw) => {
            let digits = raw.trim_start_matches("__NUM__:");
            digits.parse().expect("number text")
        }
        other => panic!("{other}"),
    }
}

fn levels(s: &EditorSession, sheet: u32) -> Value {
    let ws = &s.host().sheets[sheet as usize];
    let groups = outline_json(ws)["rows"].clone();
    let short = |g: &Value| json!([g["level"], g["from"], g["to"], g["summary"]]);
    groups.as_array().expect("rows").iter().map(short).collect()
}

fn undo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .expect("undo");
}

#[test]
fn catches_subtotals_in_the_wrong_rows_or_formulas_left_behind() {
    // Catches: letter case splitting a group, a total row in the wrong place or over the wrong cells, the grand total
    // counting the subtotals twice, no groups to close, formulas under the data still reading their old rows, and an
    // undo that takes more than one step or leaves rows behind.
    let (mut s, sheet) = sales();
    let before = block(&s, sheet, 12);
    let at = json!({"sheet": sheet, "row": 1, "col": 0});
    let info = subtotal_json(s.host(), sheet, &at).expect("info");
    assert_eq!(info["range"], "A1:D5");
    assert_eq!(info["function"], "sum");
    assert_eq!(info["has"], false);
    assert_eq!(info["columns"][3]["header"], "Sales");

    let run = json!({"sheet": sheet, "row": 1, "col": 0, "groupBy": 0, "function": "sum", "columns": [2, 3]});
    s.apply_raw("subtotal", run.clone()).expect("subtotal");
    let after = block(&s, sheet, 12);
    assert_eq!(
        after[4],
        ["East Total", "", "=SUBTOTAL(9,C2:C4)", "=SUBTOTAL(9,D2:D4)"]
    );
    assert_eq!(after[5][1], "Cy");
    assert_eq!(
        after[6],
        ["West Total", "", "=SUBTOTAL(9,C6:C6)", "=SUBTOTAL(9,D6:D6)"]
    );
    assert_eq!(
        after[7],
        [
            "Grand Total",
            "",
            "=SUBTOTAL(9,C2:C6)",
            "=SUBTOTAL(9,D2:D6)"
        ]
    );
    assert_eq!(after[9][0], "Check");
    assert_eq!(after[9][3], "=SUM(D2:D6)", "follows its cells");
    assert_eq!(after[10][3], "=D6*2");
    assert_eq!((num(&s, sheet, 4, 3), num(&s, sheet, 7, 3)), (60.0, 100.0));
    assert_eq!(
        levels(&s, sheet),
        json!([[1, 1, 6, 7], [2, 1, 3, 4], [2, 5, 5, 6]])
    );

    // Run again: the old totals make way for the new ones.
    let mut avg = run.clone();
    avg["function"] = json!("average");
    s.apply_raw("subtotal", avg).expect("replace");
    let again = block(&s, sheet, 12);
    assert_eq!(again[4][0], "East Average");
    assert_eq!(
        again[7],
        [
            "Grand Average",
            "",
            "=SUBTOTAL(1,C2:C6)",
            "=SUBTOTAL(1,D2:D6)"
        ]
    );
    assert_eq!(again[9][0], "Check");
    assert_eq!(num(&s, sheet, 7, 3), 25.0);

    let saved = s.save(FIXTURE).expect("save");
    let xml = part(&saved, &format!("xl/worksheets/sheet{}.xml", sheet + 1));
    assert!(xml.contains("outlineLevel=\"2\""), "{xml}");

    s.apply_raw(
        "subtotal",
        json!({"sheet": sheet, "row": 1, "col": 0, "remove": true}),
    )
    .expect("remove");
    assert_eq!(block(&s, sheet, 12), before);
    assert_eq!(levels(&s, sheet), json!([]));
    for _ in 0..3 {
        undo(&mut s);
    }
    assert_eq!(block(&s, sheet, 12), before);
    assert_eq!(levels(&s, sheet), json!([]));
}

#[test]
fn catches_a_second_column_not_nesting_inside_the_first() {
    // Catches: "Replace current subtotals" off dropping the first totals, counting them as data, adding a second grand
    // total, or not going a level deeper; and the refusals that must change nothing.
    let (mut s, sheet) = sales();
    let ask = |by: u32, cols: Value, replace: bool| json!({"sheet": sheet, "row": 1, "col": 0, "groupBy": by, "function": "sum", "columns": cols, "replace": replace});
    let before = block(&s, sheet, 12);
    let own = s.apply_raw("subtotal", ask(3, json!([3]), true));
    assert!(own.is_err());
    let none = s.apply_raw("subtotal", ask(0, json!([]), true));
    assert!(none.is_err());
    assert_eq!(block(&s, sheet, 12), before);

    s.apply_raw("subtotal", ask(0, json!([3]), true))
        .expect("region");
    s.apply_raw("subtotal", ask(1, json!([3]), false))
        .expect("rep");
    let names: Vec<String> = (1..11)
        .map(|r| format!("{}{}", s.input_text(sheet, r, 0), s.input_text(sheet, r, 1)))
        .collect();
    assert_eq!(
        names,
        [
            "EastAnn",
            "eastAnn",
            "Ann Total",
            "EastBo",
            "Bo Total",
            "East Total",
            "WestCy",
            "Cy Total",
            "West Total",
            "Grand Total"
        ]
    );
    assert_eq!(num(&s, sheet, 10, 3), 100.0);
    assert_eq!(num(&s, sheet, 6, 3), 60.0);
    let deep = levels(&s, sheet);
    assert_eq!(deep[2], json!([3, 1, 2, 3]), "{deep}");
}

#[test]
fn subtotals_of_a_long_list_do_not_take_seconds() {
    // Catches: every formula of the workbook rewritten once per group, which made 500 groups take minutes.
    let mut rows = vec![vec!["Desk".to_owned(), "PnL".into(), "Twice".into()]];
    for r in 0..5_000u32 {
        rows.push(vec![
            format!("Desk {}", r / 10),
            r.to_string(),
            format!("=B{}*2", r + 2),
        ]);
    }
    let (mut s, sheet) = sheet_with(&rows);
    let start = std::time::Instant::now();
    let run = json!({"sheet": sheet, "row": 1, "col": 0, "groupBy": 0, "function": "sum", "columns": [1, 2]});
    s.apply_raw("subtotal", run).expect("subtotal");
    let took = start.elapsed();
    println!("500 groups over 5,000 rows: {took:?}");
    assert_eq!(s.input_text(sheet, 5501, 0), "Grand Total");
    assert_eq!(num(&s, sheet, 5501, 1), 12_497_500.0);
    assert!(took.as_secs() < 20, "{took:?}");
}

#[test]
fn a_list_of_words_keeps_its_first_row_as_labels() {
    // Catches: "Column A, Column B" in the dialog, and the labels counted as data, for a plain list of words under words.
    let rows = [
        ["Name", "City"],
        ["Bolt", "Oslo"],
        ["Bolt", "Rome"],
        ["Nut", "Rome"],
    ];
    let (mut s, sheet) = sheet_with(&rows.map(|r| r.map(str::to_owned).to_vec()));
    let at = json!({"sheet": sheet, "row": 1, "col": 0});
    let info = subtotal_json(s.host(), sheet, &at).expect("info");
    assert_eq!(info["columns"][0]["header"], "Name", "{info}");
    let run = json!({"sheet": sheet, "row": 1, "col": 0, "groupBy": 0, "function": "count", "columns": [1]});
    s.apply_raw("subtotal", run).expect("subtotal");
    assert_eq!(s.input_text(sheet, 0, 0), "Name");
    assert_eq!(s.input_text(sheet, 3, 0), "Bolt Count");
}
