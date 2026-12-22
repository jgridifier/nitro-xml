// SPDX-License-Identifier: MIT
//! Tables follow the sheet: inserted and deleted rows and columns, entries under and beside a table, formulas that fill
//! a column, and header cells that rename one.
use nitro_xml_xlsx::address::{format_range, parse_range};
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::DumpCellValue;
use nitro_xml_xlsx::table::Table;
use serde_json::{json, Value};

/// A4:O16 is the table Comps: Price in C, Shares in D, Market cap in E (`Price * Shares`); its medians are under it.
const COMPS: &[u8] = include_bytes!("../../../../fixtures/product-test/xlsx/comps.xlsx");
const BLANK: &[u8] = include_bytes!("../../../../fixtures/generated/xlsx/cells_1k.xlsx");

fn table(s: &EditorSession, sheet: usize) -> &Table {
    s.host().sheets[sheet]
        .tables
        .iter()
        .find(|t| !t.removed)
        .expect("a table")
}

fn range(s: &EditorSession, sheet: usize) -> String {
    format_range(&table(s, sheet).range)
}

/// A cell as `=formula` or its value, `""` when empty.
fn cell(s: &EditorSession, sheet: usize, at: &str) -> String {
    let a = parse_range(at).expect("address").start;
    s.host().sheets[sheet]
        .cells
        .iter()
        .find(|c| c.row == a.row && c.col == a.col)
        .map(|c| match (&c.formula, &c.value) {
            (Some(f), _) => format!("={f}"),
            (None, v) => shown(v),
        })
        .unwrap_or_default()
}

fn shown(v: &DumpCellValue) -> String {
    match v {
        DumpCellValue::Null => String::new(),
        DumpCellValue::Number(n) => n.to_string(),
        DumpCellValue::NumberRaw(n) => n.to_string(),
        DumpCellValue::String(s) => s.to_string(),
        other => format!("{other:?}"),
    }
}

fn value(s: &EditorSession, sheet: usize, at: &str) -> String {
    let a = parse_range(at).expect("address").start;
    s.host().sheets[sheet]
        .cells
        .iter()
        .find(|c| c.row == a.row && c.col == a.col)
        .map(|c| shown(&c.value))
        .unwrap_or_default()
}

/// Type `text` in a cell and press Enter.
fn enter(s: &mut EditorSession, sheet: u32, at: &str, text: &str) {
    let a = parse_range(at).expect("address").start;
    let target = SelectionTarget::cell(sheet, a.row, a.col);
    s.begin_edit(&target, Some(text.to_owned())).expect("edit");
    s.commit_edit().expect("commit");
}

fn run(s: &mut EditorSession, id: &str, args: Value) {
    s.apply_raw(id, args)
        .unwrap_or_else(|e| panic!("{id}: {e}"));
}

fn undo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .expect("undo");
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = nitro_xml_opc::zip::ZipPackage::open(bytes).expect("zip");
    String::from_utf8(
        zip.read(name)
            .expect("read")
            .unwrap_or_else(|| panic!("no {name}")),
    )
    .expect("utf-8")
}

/// The first sheet cleared but for a table at B2:D4 (Item, Price, Qty) of two rows.
fn small() -> EditorSession {
    let mut s = EditorSession::open(BLANK).expect("open");
    run(&mut s, "addSheet", json!({ "name": "T" }));
    let sheet = s.host().sheets.len() as u32 - 1;
    for (at, text) in [
        ("B2", "Item"),
        ("C2", "Price"),
        ("D2", "Qty"),
        ("B3", "Bolt"),
        ("C3", "2"),
        ("D3", "10"),
        ("B4", "Nut"),
        ("C4", "3"),
        ("D4", "20"),
    ] {
        let a = parse_range(at).expect("address").start;
        run(
            &mut s,
            "setCellInput",
            json!({ "sheet": sheet, "row": a.row, "col": a.col, "text": text }),
        );
    }
    run(
        &mut s,
        "createTable",
        json!({ "sheet": sheet, "range": "B2:D4", "headers": true }),
    );
    s
}

fn last_sheet(s: &EditorSession) -> usize {
    s.host().sheets.len() - 1
}

#[test]
fn catches_a_table_left_behind_by_inserted_or_deleted_rows() {
    // Catches: inserting a row above a table moving its cells and not the table, so the table's header was a blank row and
    // Excel called the saved file damaged; a row inserted inside left out of the table's last row.
    let mut s = EditorSession::open(COMPS).expect("open");
    let cap = value(&s, 0, "E5");
    run(
        &mut s,
        "insertRows",
        json!({ "sheet": 0, "at": 1, "count": 2 }),
    );
    assert_eq!(range(&s, 0), "A6:O18");
    assert_eq!(cell(&s, 0, "A6"), "Company");
    assert_eq!(value(&s, 0, "E7"), cap);
    // Inside: the table grows and the new row holds the column formulas.
    run(
        &mut s,
        "insertRows",
        json!({ "sheet": 0, "at": 9, "count": 1 }),
    );
    assert_eq!(range(&s, 0), "A6:O19");
    assert_eq!(cell(&s, 0, "A10"), "");
    assert_eq!(cell(&s, 0, "E10"), cell(&s, 0, "E9"));
    enter(&mut s, 0, "C10", "10");
    enter(&mut s, 0, "D10", "7");
    assert_eq!(value(&s, 0, "E10"), "70");
    let saved = s.save(COMPS).expect("save");
    let xml = part(&saved, "xl/tables/table1.xml");
    assert!(xml.contains(r#" ref="A6:O19""#), "{xml}");
    assert!(xml.contains(r#"<autoFilter ref="A6:O19""#), "{xml}");
    let again = EditorSession::open(&saved).expect("reopen");
    assert_eq!(range(&again, 0), "A6:O19");
    assert_eq!(value(&again, 0, "E10"), "70");
    // Deleting takes rows out again, and undo brings the table back as it was.
    run(
        &mut s,
        "deleteRows",
        json!({ "sheet": 0, "at": 0, "count": 3 }),
    );
    assert_eq!(range(&s, 0), "A3:O16");
    undo(&mut s);
    assert_eq!(range(&s, 0), "A6:O19");
}

#[test]
fn catches_a_table_without_a_header_or_rows_after_a_delete() {
    // Catches: deleting the header row or the last data row leaving a table no file may hold.
    let mut s = small();
    let sheet = last_sheet(&s);
    let refused = |s: &mut EditorSession, at: u32, count: u32| {
        s.apply_raw(
            "deleteRows",
            json!({ "sheet": sheet, "at": at, "count": count }),
        )
        .expect_err("refused")
        .to_string()
    };
    assert!(refused(&mut s, 1, 1).contains("needs its header row"));
    // What stands under the table would become its only row.
    enter(&mut s, sheet as u32, "C6", "Note");
    assert!(refused(&mut s, 2, 3).contains("at least one row"));
    assert_eq!(range(&s, sheet), "B2:D4");
    // With nothing there an empty row stays, as in Excel.
    run(
        &mut s,
        "deleteRows",
        json!({ "sheet": sheet, "at": 2, "count": 2 }),
    );
    assert_eq!(range(&s, sheet), "B2:D3");
    assert_eq!(cell(&s, sheet, "B3"), "");
    undo(&mut s);
    assert_eq!(cell(&s, sheet, "B3"), "Bolt");
    // The whole table goes with its rows.
    run(
        &mut s,
        "deleteRows",
        json!({ "sheet": sheet, "at": 1, "count": 3 }),
    );
    assert!(s.host().sheets[sheet].tables.iter().all(|t| t.removed));
}

#[test]
fn catches_inserted_and_deleted_columns_misnaming_a_tables_columns() {
    // Catches: a column inserted in a table with no name (or the names after it one off), and what the file says about
    // the other columns lost.
    let mut s = EditorSession::open(COMPS).expect("open");
    run(
        &mut s,
        "insertColumns",
        json!({ "sheet": 0, "at": 3, "count": 1 }),
    );
    assert_eq!(range(&s, 0), "A4:P16");
    assert_eq!(cell(&s, 0, "D4"), "Column1");
    assert_eq!(
        table(&s, 0).columns[2..5],
        ["Price", "Column1", "Shares"].map(String::from)
    );
    let cap = value(&s, 0, "F5");
    enter(&mut s, 0, "C5", "100");
    assert_ne!(value(&s, 0, "F5"), cap, "market cap follows the price");
    let saved = s.save(COMPS).expect("save");
    let xml = part(&saved, "xl/tables/table1.xml");
    assert!(xml.contains(r#"<tableColumns count="16">"#), "{xml}");
    assert!(
        xml.contains(r#"<tableColumn id="4" name="Shares""#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<tableColumn id="16" name="Column1""#),
        "{xml}"
    );
    run(
        &mut s,
        "deleteColumns",
        json!({ "sheet": 0, "at": 3, "count": 1 }),
    );
    assert_eq!(range(&s, 0), "A4:O16");
    assert_eq!(table(&s, 0).columns[3], "Shares");
}

#[test]
fn catches_an_entry_under_a_table_not_joining_it() {
    // Catches: a row typed right under a table left outside it: no banding, no formulas, not in the totals.
    let mut s = small();
    let sheet = last_sheet(&s);
    let at = sheet as u32;
    enter(&mut s, at, "F2", "=SUM(Table1[Qty])");
    enter(&mut s, at, "E3", "=[@Price]*[@Qty]");
    // Beside the table: a new column, named, and filled with the formula, spelled as a file holds it.
    assert_eq!(range(&s, sheet), "B2:E4");
    assert_eq!(cell(&s, sheet, "E2"), "Column1");
    let spelled = "=Table1[[#This Row],[Price]]*Table1[[#This Row],[Qty]]";
    assert_eq!(cell(&s, sheet, "E3"), spelled);
    assert_eq!(cell(&s, sheet, "E4"), spelled);
    enter(&mut s, at, "E2", "Total");
    assert_eq!(table(&s, sheet).columns[3], "Total");
    enter(&mut s, at, "B5", "Washer");
    assert_eq!(range(&s, sheet), "B2:E5");
    assert_eq!(value(&s, sheet, "E5"), "0");
    enter(&mut s, at, "C5", "4");
    enter(&mut s, at, "D5", "5");
    assert_eq!(value(&s, sheet, "E5"), "20");
    assert_eq!(value(&s, sheet, "F2"), "35", "the sum takes the new row in");
    let saved = s.save(BLANK).expect("save");
    let again = EditorSession::open(&saved).expect("reopen");
    assert_eq!(range(&again, sheet), "B2:E5");
    assert_eq!(value(&again, sheet, "F2"), "35");
}

#[test]
fn catches_a_column_formula_not_filling_or_growth_not_undone_on_its_own() {
    // Catches: a formula typed beside a table filling nothing (or over what is there), and one Undo taking the entry back
    // along with the growth.
    let mut s = small();
    let sheet = last_sheet(&s);
    let at = sheet as u32;
    enter(&mut s, at, "E3", "=C3*D3");
    assert_eq!(range(&s, sheet), "B2:E4");
    assert_eq!(cell(&s, sheet, "E4"), "=C4*D4");
    assert_eq!(value(&s, sheet, "E4"), "60");
    undo(&mut s);
    assert_eq!(cell(&s, sheet, "E4"), "", "the fill goes first");
    assert_eq!(range(&s, sheet), "B2:E4");
    undo(&mut s);
    assert_eq!(range(&s, sheet), "B2:D4");
    assert_eq!(cell(&s, sheet, "E2"), "");
    assert_eq!(cell(&s, sheet, "E3"), "=C3*D3", "the entry stays");
    // Something else in the row or column: the table stays as it is.
    enter(&mut s, at, "D5", "note");
    assert_eq!(range(&s, sheet), "B2:D5");
    undo(&mut s);
    undo(&mut s);
    enter(&mut s, at, "C6", "x");
    enter(&mut s, at, "C5", "y");
    assert_eq!(range(&s, sheet), "B2:D5", "only the next row counts");
}

#[test]
fn catches_a_renamed_header_leaving_formulas_behind() {
    // Catches: a header typed over in the grid leaving the table's own column name (Excel calls the file damaged) and
    // turning every formula that names the column into an error.
    let mut s = EditorSession::open(COMPS).expect("open");
    let (cap, median) = (value(&s, 0, "E5"), value(&s, 0, "M19"));
    enter(&mut s, 0, "C4", "Share price");
    assert_eq!(table(&s, 0).columns[2], "Share price");
    assert!(
        cell(&s, 0, "E5").contains("[Share price]"),
        "{}",
        cell(&s, 0, "E5")
    );
    assert_eq!(value(&s, 0, "E5"), cap);
    assert_eq!(value(&s, 0, "M19"), median);
    // A header a table cannot have: cleared, or a repeat.
    enter(&mut s, 0, "D4", "Share price");
    assert_eq!(cell(&s, 0, "D4"), "Share price2");
    let saved = s.save(COMPS).expect("save");
    let xml = part(&saved, "xl/tables/table1.xml");
    assert!(xml.contains(r#"name="Share price""#), "{xml}");
    assert!(xml.contains(r#"name="Share price2""#), "{xml}");
    let again = EditorSession::open(&saved).expect("reopen");
    assert_eq!(value(&again, 0, "E5"), cap);
    undo(&mut s);
    undo(&mut s);
    assert_eq!(table(&s, 0).columns[2], "Price");
    assert!(cell(&s, 0, "E5").contains("[Price]"));
    assert_eq!(value(&s, 0, "E5"), cap);
}
