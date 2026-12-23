// SPDX-License-Identifier: MIT
//! Format as Table: existing tables painted and carried untouched, Create Table and Convert to
//! Range through the editor session (one undo step each), saved and reopened.
use nitro_xml_opc::opc::Package;
use nitro_xml_xlsx::editor::{ChromeEffect, EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::{ActiveWorksheet, WorkbookSlice};
use nitro_xml_xlsx::sheet_access::CellIndex;
use nitro_xml_xlsx::view::cell_view::{cell_view, CellViewOptions};
use nitro_xml_xlsx::view::types::CellView;
use nitro_xml_xlsx::{load_workbook, parse_address, parse_all_worksheets};
use serde_json::json;

const FIXTURE: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");
const CITIES: &[u8] = include_bytes!("../../../../fixtures/real/xlsx/poi-DataTableCities.xlsx");
const PIVOT: &[u8] =
    include_bytes!("../../../../fixtures/real/xlsx/poi-ExcelPivotTableSample.xlsx");

fn undo(s: &mut EditorSession) {
    let target = SelectionTarget::cell(0, 0, 0);
    assert!(matches!(
        s.dispatch_chrome("edit.undo", &target).unwrap(),
        ChromeEffect::Applied { .. }
    ));
}

fn redo(s: &mut EditorSession) {
    let target = SelectionTarget::cell(0, 0, 0);
    assert!(matches!(
        s.dispatch_chrome("edit.redo", &target).unwrap(),
        ChromeEffect::Applied { .. }
    ));
}

/// A session with a Data sheet holding a header row and three data rows in A1:C4.
fn data_session() -> (EditorSession, u32) {
    let mut s = EditorSession::open(FIXTURE).unwrap();
    s.apply_raw("addSheet", json!({"name": "Data"})).unwrap();
    let sheet = s.host().sheets.len() as u32 - 1;
    let rows = [
        ["Name", "Qty", "Price"],
        ["Bolt", "3", "1.5"],
        ["Nut", "9", "0.25"],
        ["Washer", "40", "0.1"],
    ];
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            s.apply_raw(
                "setCellInput",
                json!({"sheet": sheet, "row": r, "col": c, "text": text}),
            )
            .unwrap();
        }
    }
    (s, sheet)
}

fn tables_of(s: &EditorSession, sheet: u32) -> Vec<(String, String)> {
    s.host().sheets[sheet as usize]
        .tables
        .iter()
        .filter(|t| !t.removed)
        .map(|t| {
            (
                t.display_name.clone(),
                nitro_xml_xlsx::format_range(&t.range),
            )
        })
        .collect()
}

fn text(bytes: &[u8], part: &str) -> Option<String> {
    let mut pkg = Package::open(bytes).unwrap();
    pkg.text(part).unwrap().map(str::to_owned)
}

fn raw(bytes: &[u8], part: &str) -> Option<Vec<u8>> {
    let mut pkg = Package::open(bytes).unwrap();
    pkg.read(part).unwrap()
}

struct Book {
    workbook: WorkbookSlice,
    sheets: Vec<ActiveWorksheet>,
}

fn open_book(bytes: &[u8]) -> Book {
    let workbook = load_workbook(bytes).unwrap();
    let sheets = parse_all_worksheets(bytes, &workbook)
        .unwrap()
        .into_iter()
        .map(|s| s.unwrap())
        .collect();
    Book { workbook, sheets }
}

fn view(b: &Book, sheet: usize, a1: &str, hide: bool) -> CellView {
    let index = CellIndex::build(&b.sheets[sheet]);
    let a = parse_address(a1).unwrap();
    cell_view(
        &b.workbook,
        &b.sheets[sheet],
        &index,
        a.row,
        a.col,
        CellViewOptions {
            hide_pivots: hide,
            ..CellViewOptions::default()
        },
    )
}

#[test]
fn an_existing_tables_style_header_and_totals_row_are_painted() {
    // Catches: a workbook's table showing as plain cells (no header fill, no bold totals row), or
    // the table look leaking outside the table / into the oracle's view-IR dump.
    let b = open_book(CITIES);
    let sheet = b
        .sheets
        .iter()
        .position(|s| !s.tables.is_empty())
        .expect("a sheet with tables");
    assert_eq!(b.sheets[sheet].tables.len(), 2);
    // BigCity is C2:F15 with a totals row, Medium2, no stripes.
    let header = view(&b, sheet, "D2", false);
    assert!(header.fill.is_some() && header.font.bold, "header band");
    let total = view(&b, sheet, "D15", false);
    assert!(total.font.bold, "totals row is bold");
    assert!(view(&b, sheet, "A1", false).fill.is_none());
    assert!(
        !view(&b, sheet, "H2", false).font.bold,
        "outside the tables"
    );
    // The oracle path shows the sheet without any table look.
    let plain = view(&b, sheet, "D2", true);
    assert!(plain.fill.is_none() && !plain.font.bold);
}

#[test]
fn untouched_tables_keep_their_parts_when_other_cells_are_edited() {
    // Catches: a save after an unrelated edit rewriting or dropping a workbook's table parts,
    // relationships or content types (they must stay byte for byte).
    let b = open_book(CITIES);
    let sheet = b.sheets.iter().position(|s| !s.tables.is_empty()).unwrap() as u32;
    let mut s = EditorSession::open(CITIES).unwrap();
    s.apply_raw(
        "setCellInput",
        json!({"sheet": sheet, "row": 40, "col": 0, "text": "note"}),
    )
    .unwrap();
    let saved = s.save(CITIES).unwrap();
    for part in [
        "xl/tables/table1.xml",
        "xl/tables/table2.xml",
        "xl/worksheets/_rels/sheet2.xml.rels",
    ] {
        assert_eq!(raw(&saved, part), raw(CITIES, part), "{part} changed");
    }
    let sheet_xml = text(&saved, "xl/worksheets/sheet2.xml").unwrap();
    assert!(
        sheet_xml.contains("<tableParts count=\"2\">"),
        "{sheet_xml}"
    );
    assert_eq!(
        text(&saved, "[Content_Types].xml")
            .unwrap()
            .matches("spreadsheetml.table+xml")
            .count(),
        2
    );
}

#[test]
fn create_table_saves_a_valid_part_and_is_one_undo_step() {
    // Catches: Create Table writing a table part without its relationship, content type or
    // tablePart (Excel repairs the file), a second table reusing a name, or the command taking
    // more than one undo step.
    let (mut s, sheet) = data_session();
    let before = s.host().sheets[sheet as usize].cells.len();
    s.apply_raw(
        "createTable",
        json!({"sheet": sheet, "range": "A1:C4", "style": "TableStyleLight9"}),
    )
    .unwrap();
    assert_eq!(tables_of(&s, sheet), [("Table1".into(), "A1:C4".into())]);
    // The header row was detected: nothing was inserted.
    assert_eq!(s.host().sheets[sheet as usize].cells.len(), before);
    // A second, separate range gets the next name.
    s.apply_raw(
        "setCellInput",
        json!({"sheet": sheet, "row": 0, "col": 5, "text": "Total"}),
    )
    .unwrap();
    s.apply_raw(
        "setCellInput",
        json!({"sheet": sheet, "row": 1, "col": 5, "text": "7"}),
    )
    .unwrap();
    s.apply_raw(
        "createTable",
        json!({"sheet": sheet, "range": "F1:F2", "headers": true}),
    )
    .unwrap();
    assert_eq!(
        tables_of(&s, sheet),
        [
            ("Table1".into(), "A1:C4".into()),
            ("Table2".into(), "F1:F2".into())
        ]
    );
    let saved = s.save(FIXTURE).unwrap();
    let t1 = text(&saved, "xl/tables/table1.xml").expect("table part");
    assert!(t1.contains("ref=\"A1:C4\""), "{t1}");
    assert!(t1.contains("<autoFilter ref=\"A1:C4\"/>"), "{t1}");
    assert!(t1.contains("TableStyleLight9"), "{t1}");
    assert!(t1.contains("name=\"Qty\""), "{t1}");
    let t2 = text(&saved, "xl/tables/table2.xml").expect("second table part");
    assert!(
        t2.contains("name=\"Table2\"") && t2.contains("id=\"2\""),
        "{t2}"
    );
    let types = text(&saved, "[Content_Types].xml").unwrap();
    assert_eq!(
        types.matches("spreadsheetml.table+xml").count(),
        2,
        "{types}"
    );
    // Reopened, the tables are read back with their style.
    let reopened = open_book(&saved);
    let tables = &reopened.sheets[sheet as usize].tables;
    assert_eq!(tables.len(), 2);
    assert_eq!(tables[0].style_name.as_deref(), Some("TableStyleLight9"));
    assert!(tables[0].auto_filter && tables[0].header_row);

    // One undo step each: two undos remove both tables, two redos bring them back.
    undo(&mut s);
    assert_eq!(tables_of(&s, sheet), [("Table1".into(), "A1:C4".into())]);
    redo(&mut s);
    assert_eq!(tables_of(&s, sheet).len(), 2);
    undo(&mut s);
    undo(&mut s);
    undo(&mut s);
    assert_eq!(
        tables_of(&s, sheet),
        [("Table1".into(), "A1:C4".into())],
        "the two typed cells undo without touching Table1"
    );
    undo(&mut s);
    assert!(
        tables_of(&s, sheet).is_empty(),
        "the next undo is Create Table"
    );
}

#[test]
fn create_without_headers_inserts_column_headers_and_undo_restores_the_cells() {
    // Catches: a headerless table overwriting its first data row with Column1..N instead of
    // inserting a header row, and Undo leaving the shifted cells behind.
    let (mut s, sheet) = data_session();
    let snapshot = |s: &EditorSession| -> Vec<(u32, u32, String)> {
        let mut v: Vec<_> = s.host().sheets[sheet as usize]
            .cells
            .iter()
            .map(|c| {
                // A restored snapshot keeps numbers as their raw text, so compare by number.
                let d = format!("{:?}", c.value);
                let n = d
                    .strip_prefix("NumberRaw")
                    .or_else(|| d.strip_prefix("Number"));
                let key = match n {
                    Some(rest) => {
                        let digits: String = rest
                            .chars()
                            .filter(|ch| ch.is_ascii_digit() || *ch == '.' || *ch == '-')
                            .collect();
                        format!("n{}", digits.parse::<f64>().unwrap())
                    }
                    None => d,
                };
                (c.row, c.col, key)
            })
            .collect();
        v.sort();
        v
    };
    let before = snapshot(&s);
    s.host_mut().load_carried(FIXTURE).unwrap();
    s.apply_raw(
        "createTable",
        json!({"sheet": sheet, "range": "A2:C4", "headers": false}),
    )
    .unwrap();
    assert_eq!(tables_of(&s, sheet), [("Table1".into(), "A2:C5".into())]);
    let cells = &s.host().sheets[sheet as usize].cells;
    let at = |r: u32, c: u32| {
        cells
            .iter()
            .find(|x| x.row == r && x.col == c)
            .map(|x| format!("{:?}", x.value))
    };
    assert!(at(1, 0).unwrap().contains("Column1"));
    assert!(
        at(2, 0).unwrap().contains("Bolt"),
        "data moved down one row"
    );
    assert!(at(4, 2).unwrap().contains("0.1"));
    undo(&mut s);
    assert!(tables_of(&s, sheet).is_empty());
    assert_eq!(snapshot(&s), before);
    redo(&mut s);
    assert_eq!(tables_of(&s, sheet).len(), 1);
}

#[test]
fn create_table_refuses_what_excel_refuses() {
    // Catches: a table made over another table, a merged cell, a PivotTable or the sheet's own
    // filter (the file Excel would repair), or from a lone empty cell.
    let (mut s, sheet) = data_session();
    let refused = |s: &mut EditorSession, sheet: u32, range: &str| -> String {
        let err = s
            .apply_raw("createTable", json!({"sheet": sheet, "range": range}))
            .expect_err(range);
        err.to_string()
    };
    assert!(refused(&mut s, sheet, "H20").contains("table_no_data"));
    s.apply_raw("createTable", json!({"sheet": sheet, "range": "A1:C4"}))
        .unwrap();
    assert!(refused(&mut s, sheet, "B2:E5").contains("table_overlap"));
    // Merged cells.
    s.apply_raw(
        "setCellInput",
        json!({"sheet": sheet, "row": 8, "col": 0, "text": "x"}),
    )
    .unwrap();
    s.apply_raw(
        "mergeCells",
        json!({"sheet": sheet, "range": "A9:B9", "confirm": true}),
    )
    .unwrap();
    assert!(refused(&mut s, sheet, "A9:B10").contains("table_merged"));
    // The sheet's own filter.
    s.apply_raw(
        "setCellInput",
        json!({"sheet": sheet, "row": 14, "col": 0, "text": "h"}),
    )
    .unwrap();
    s.apply_raw(
        "setCellInput",
        json!({"sheet": sheet, "row": 15, "col": 0, "text": "1"}),
    )
    .unwrap();
    s.apply_raw(
        "toggleAutoFilter",
        json!({"sheet": sheet, "row": 14, "col": 0, "range": "A15:A16"}),
    )
    .unwrap();
    assert!(refused(&mut s, sheet, "A15:A16").contains("table_filter"));

    // A PivotTable.
    let mut p = EditorSession::open(PIVOT).unwrap();
    let pivot_sheet = p
        .host()
        .sheets
        .iter()
        .position(|sh| !sh.pivot_tables.is_empty())
        .unwrap() as u32;
    let extent = p.host().sheets[pivot_sheet as usize].pivot_tables[0].extent();
    let range = nitro_xml_xlsx::format_range(&extent);
    let msg = refused(&mut p, pivot_sheet, &range);
    assert!(msg.contains("PivotTable"), "{msg}");
}

#[test]
fn convert_to_range_keeps_the_look_as_cell_formatting_and_drops_the_part() {
    // Catches: Convert to Range stripping the formatting (cells go plain), leaving the table part
    // or its relationship behind, or taking more than one undo step.
    // Create a table, save, and reopen so the part comes from the source file.
    let (mut s0, sheet) = data_session();
    s0.apply_raw(
        "createTable",
        json!({"sheet": sheet, "range": "A1:C4", "style": "TableStyleMedium2"}),
    )
    .unwrap();
    let first = s0.save(FIXTURE).unwrap();
    let mut s = EditorSession::open(&first).unwrap();
    assert_eq!(tables_of(&s, sheet).len(), 1);
    s.apply_raw(
        "convertTableToRange",
        json!({"sheet": sheet, "row": 1, "col": 1}),
    )
    .unwrap();
    assert!(tables_of(&s, sheet).is_empty());
    let saved = s.save(&first).unwrap();
    assert!(
        text(&saved, "xl/tables/table1.xml").is_none(),
        "part dropped"
    );
    let types = text(&saved, "[Content_Types].xml").unwrap();
    assert!(!types.contains("/xl/tables/table1.xml"), "{types}");
    let sheet_xml = text(&saved, &format!("xl/worksheets/sheet{}.xml", sheet + 1)).unwrap();
    assert!(!sheet_xml.contains("tableParts"), "{sheet_xml}");
    // The converted range still looks like the table: header fill and bold, with no table left.
    let b = open_book(&saved);
    assert!(b.sheets[sheet as usize].tables.is_empty());
    let header = view(&b, sheet as usize, "A1", false);
    assert!(
        header.fill.is_some() && header.font.bold,
        "header look kept"
    );
    undo(&mut s);
    assert_eq!(tables_of(&s, sheet).len(), 1);
    let saved = s.save(&first).unwrap();
    assert!(
        text(&saved, "xl/tables/table1.xml").is_some(),
        "undo keeps the part"
    );
}

#[test]
fn convert_writes_structured_references_as_cells() {
    // Catches: Convert to Range refused as soon as a formula names the table, or leaving formulas that name it as
    // #REF! because the structured references were not rewritten.
    let (mut s, sheet) = data_session();
    s.apply_raw("createTable", json!({"sheet": sheet, "range": "A1:C4"}))
        .unwrap();
    for (row, col, input) in [
        (0, 6, "=SUM(Table1[Qty])"),
        (1, 6, "=Table1[[#Headers],[Qty]]"),
        (2, 6, "=ROWS(Table1[#All])"),
        (3, 6, "=ROWS(Table1)"),
    ] {
        s.apply_raw(
            "setCellInput",
            json!({"sheet": sheet, "row": row, "col": col, "text": input}),
        )
        .unwrap();
    }
    let read = |s: &EditorSession, row: u32| {
        s.host().sheets[sheet as usize]
            .cells
            .iter()
            .find(|c| c.row == row && c.col == 6)
            .map(|c| (c.formula.clone().unwrap_or_default(), c.value.clone()))
            .unwrap()
    };
    let before: Vec<_> = (0..4).map(|row| read(&s, row).1).collect();
    s.apply_raw(
        "convertTableToRange",
        json!({"sheet": sheet, "row": 1, "col": 1}),
    )
    .unwrap();
    assert!(tables_of(&s, sheet).is_empty());
    let after: Vec<_> = (0..4).map(|row| read(&s, row).1).collect();
    assert_eq!(before, after, "every value stays");
    let sum = read(&s, 0).0;
    assert!(sum.starts_with("SUM($") && !sum.contains("Table1"), "{sum}");
    assert_eq!(read(&s, 2).0, "ROWS($A$1:$C$4)");
    assert_eq!(read(&s, 3).0, "ROWS($A$2:$C$4)");
    undo(&mut s);
    assert_eq!(read(&s, 0).0, "SUM(Table1[Qty])");
}
