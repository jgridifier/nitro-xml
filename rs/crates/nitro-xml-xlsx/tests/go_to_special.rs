// SPDX-License-Identifier: MIT
//! Go To Special: what each kind of cell selects, within which scope, and as how many rectangles (#1126).
mod common;

use nitro_xml_xlsx::address::{format_range, parse_range};
use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::go_to_special::{go_to_special, Special, ValueKinds, MAX_AREAS};
use nitro_xml_xlsx::model::{
    ActiveWorksheet, CellAddress, ColumnInfo, DumpCell, DumpCellValue, DumpTypeTag, RowInfo,
};

fn at(a1: &str) -> CellAddress {
    parse_range(a1).unwrap().start
}

fn num(a1: &str) -> DumpCell {
    let a = at(a1);
    DumpCell::plain(a.row, a.col, DumpCellValue::Number(1.0))
}

fn text(a1: &str) -> DumpCell {
    let a = at(a1);
    DumpCell::plain(a.row, a.col, DumpCellValue::String("x".into()))
}

fn formula(a1: &str, value: DumpCellValue) -> DumpCell {
    let a = at(a1);
    let mut c = DumpCell::plain(a.row, a.col, value);
    c.formula = Some("1+1".to_owned());
    c
}

/// A styled cell holding nothing.
fn empty(a1: &str) -> DumpCell {
    let a = at(a1);
    DumpCell::plain(a.row, a.col, DumpCellValue::Null)
}

fn sheet_of(cells: Vec<DumpCell>) -> ActiveWorksheet {
    let host = XlsxHost::open(&common::workbook("")).unwrap();
    let mut sheet = host.sheets[0].clone();
    sheet.cells = cells;
    sheet.row_info.clear();
    sheet.columns.clear();
    sheet
}

fn run(sheet: &ActiveWorksheet, selection: &str, what: Special) -> Vec<String> {
    let sel: Vec<_> = selection
        .split(',')
        .map(|r| parse_range(r).unwrap())
        .collect();
    go_to_special(sheet, &sel, sel[0].start, what)
        .map(|v| v.iter().map(format_range).collect())
        .unwrap_or_else(|e| vec![format!("{}: {}", e.code, e.message)])
}

#[test]
fn constants_and_formulas_filter_by_type_of_value_and_formula_results_count() {
    // Catches: a formula that returns an error or text being picked as a constant of that type, or the type
    // checkboxes being ignored.
    let sheet = sheet_of(vec![
        num("A1"),
        text("A2"),
        DumpCell::plain(2, 0, DumpCellValue::Bool(true)),
        {
            let mut e = DumpCell::plain(3, 0, DumpCellValue::Error("#N/A".into()));
            e.type_tag = Some(DumpTypeTag::Error);
            e
        },
        formula("B1", DumpCellValue::Number(2.0)),
        formula("B2", DumpCellValue::Error("#DIV/0!".into())),
        formula("B3", DumpCellValue::String("s".into())),
    ]);
    let only = |n, t, l, e| ValueKinds {
        numbers: n,
        text: t,
        logicals: l,
        errors: e,
    };
    assert_eq!(
        run(&sheet, "A1", Special::Constants(ValueKinds::ALL)),
        ["A1:A4"]
    );
    assert_eq!(
        run(
            &sheet,
            "A1",
            Special::Constants(only(true, false, false, false))
        ),
        ["A1"]
    );
    assert_eq!(
        run(
            &sheet,
            "A1",
            Special::Constants(only(false, false, true, true))
        ),
        ["A3:A4"]
    );
    assert_eq!(
        run(&sheet, "A1", Special::Formulas(ValueKinds::ALL)),
        ["B1:B3"]
    );
    assert_eq!(
        run(
            &sheet,
            "A1",
            Special::Formulas(only(false, false, false, true))
        ),
        ["B2"]
    );
    assert_eq!(
        run(
            &sheet,
            "A1",
            Special::Formulas(only(false, true, false, false))
        ),
        ["B3"]
    );
}

#[test]
fn a_selection_of_many_cells_is_the_scope_and_one_cell_means_the_used_range() {
    // Catches: searching the whole sheet when a range is selected, or only the selected cell when one is.
    let sheet = sheet_of(vec![num("A1"), num("C1"), num("E5")]);
    let k = Special::Constants(ValueKinds::ALL);
    assert_eq!(run(&sheet, "A1:C3", k), ["A1", "C1"]);
    assert_eq!(run(&sheet, "B2", k), ["A1", "C1", "E5"]);
    assert_eq!(run(&sheet, "A1,E5:E6", k), ["A1", "E5"]);
}

#[test]
fn blanks_are_the_used_range_minus_what_is_filled_in_the_fewest_rectangles() {
    // Catches: a styled empty cell counting as filled, blanks running past the used range into a million
    // rows, or blank cells coming back one by one instead of as rectangles.
    let sheet = sheet_of(vec![num("A1"), num("C3"), empty("B2"), text("D1")]);
    assert_eq!(
        run(&sheet, "A1", Special::Blanks),
        ["B1:C1", "A2:D2", "A3:B3", "D3"]
    );
    assert_eq!(run(&sheet, "A:A", Special::Blanks), ["A2:A3"]);
    assert_eq!(run(&sheet, "B1:C1", Special::Blanks), ["B1:C1"]);
}

#[test]
fn matched_cells_that_touch_become_rectangles_and_the_first_is_row_major() {
    // Catches: a rectangle that only joins horizontally or only vertically, a gap row bridged, and an active
    // cell that is not the first match in reading order.
    let sheet = sheet_of(vec![
        num("D1"),
        num("B2"),
        num("C2"),
        num("B3"),
        num("C3"),
        num("B5"),
    ]);
    let got = run(&sheet, "A1", Special::Constants(ValueKinds::ALL));
    assert_eq!(got, ["D1", "B2:C3", "B5"]);
}

#[test]
fn current_region_stops_at_blank_rows_and_columns_but_follows_diagonals() {
    // Catches: a region leaking across a blank row, or missing a cell that only touches at a corner.
    let sheet = sheet_of(vec![
        num("B2"),
        num("C2"),
        num("B3"),
        num("D4"),
        num("B6"),
        num("F2"),
    ]);
    assert_eq!(run(&sheet, "B2", Special::CurrentRegion), ["B2:D4"]);
    assert_eq!(run(&sheet, "B6", Special::CurrentRegion), ["B6"]);
    assert_eq!(run(&sheet, "A1", Special::CurrentRegion), ["A1:D4"]);
    assert_eq!(run(&sheet, "F2", Special::CurrentRegion), ["F2"]);
}

#[test]
fn last_cell_is_the_corner_of_the_used_range_not_of_the_data() {
    // Catches: Last cell ignoring a formatted-but-empty cell that Ctrl+End reaches.
    let sheet = sheet_of(vec![num("A1"), num("C2"), empty("B9")]);
    assert_eq!(run(&sheet, "A1", Special::LastCell), ["C9"]);
}

#[test]
fn nothing_found_is_reported_and_visible_cells_skip_hidden_rows_and_columns() {
    // Catches: an empty match selecting something anyway, and hidden rows or columns being selected.
    let mut sheet = sheet_of(vec![num("A1"), num("B2")]);
    assert_eq!(
        run(&sheet, "A1", Special::Formulas(ValueKinds::ALL)),
        ["no_cells: No cells were found."]
    );
    sheet.row_info.insert(
        1,
        RowInfo {
            hidden: Some(true),
            ..RowInfo::default()
        },
    );
    sheet.columns.push(ColumnInfo {
        min: 2,
        max: 2,
        width: None,
        custom_width: None,
        hidden: Some(true),
        style_id: None,
        outline_level: None,
        collapsed: None,
        best_fit: None,
    });
    assert_eq!(
        run(&sheet, "A1:D3", Special::VisibleCells),
        ["A1:B1", "D1", "A3:B3", "D3"]
    );
}

#[test]
fn more_areas_than_a_selection_can_carry_is_refused_not_truncated() {
    // Catches: a result cut at the limit that selects part of what was asked for without saying so.
    let cells = |n: u32| {
        (0..n)
            .map(|i| DumpCell::plain(i * 2, 0, DumpCellValue::Number(1.0)))
            .collect::<Vec<_>>()
    };
    let k = Special::Constants(ValueKinds::ALL);
    let ok = sheet_of(cells(MAX_AREAS as u32));
    assert_eq!(run(&ok, "A1", k).len(), MAX_AREAS);
    let over = sheet_of(cells(MAX_AREAS as u32 + 1));
    assert!(run(&over, "A1", k)[0].starts_with("too_many_areas: "));
    let gaps = sheet_of(cells(MAX_AREAS as u32 + 2));
    assert!(run(&gaps, "A1", Special::Blanks)[0].starts_with("too_many_areas: "));
}
