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

// ---- Notes, formats, validation, differences, links and arrays (#1060) ----

use nitro_xml_xlsx::editor::link_graph;
use nitro_xml_xlsx::go_to_special::{go_to_special_linked, Depth, Links, Match};
use nitro_xml_xlsx::model::CellRange;

fn run_at(sheet: &ActiveWorksheet, selection: &str, active: &str, what: Special) -> Vec<String> {
    let sel: Vec<_> = selection
        .split(',')
        .map(|r| parse_range(r).unwrap())
        .collect();
    go_to_special(sheet, &sel, at(active), what)
        .map(|v| v.iter().map(format_range).collect())
        .unwrap_or_else(|e| vec![format!("{}: {}", e.code, e.message)])
}

fn range(a1: &str) -> CellRange {
    parse_range(a1).unwrap()
}

fn with_tail(tail: &str) -> ActiveWorksheet {
    XlsxHost::open(&common::workbook(tail)).unwrap().sheets[0].clone()
}

fn dup_rule(sqref: &str, priority: u32) -> String {
    format!(
        "<conditionalFormatting sqref=\"{sqref}\"><cfRule type=\"duplicateValues\" dxfId=\"0\" priority=\"{priority}\"/></conditionalFormatting>"
    )
}

#[test]
fn notes_on_blank_cells_far_below_the_data_are_found_from_a_single_cell_but_not_outside_a_selection(
) {
    // Catches: a single-cell search clipped to the used range, which hides notes on empty cells below the data.
    let mut sheet = sheet_of(vec![num("A1")]);
    sheet.notes = ["A1", "A2", "C40"]
        .iter()
        .map(|a| {
            let at = at(a);
            nitro_xml_xlsx::notes::Note::made(at.row, at.col, "Author", "x").expect("note")
        })
        .collect();
    assert_eq!(run(&sheet, "A1", Special::Notes), ["A1:A2", "C40"]);
    assert_eq!(run(&sheet, "A1:B2", Special::Notes), ["A1:A2"]);
    assert!(run(&sheet, "E1:F2", Special::Notes)[0].starts_with("no_cells: "));
}

#[test]
fn same_conditional_format_means_the_same_rule_even_in_another_block_with_another_priority() {
    // Catches: Same comparing priorities or block identity, so a rule copied elsewhere is not "the same".
    let tail = format!(
        "{}{}<conditionalFormatting sqref=\"A9:A10\"><cfRule type=\"duplicateValues\" dxfId=\"0\" priority=\"3\"><formula>1</formula></cfRule></conditionalFormatting>",
        dup_rule("A1:A3", 1),
        dup_rule("B5:B6", 2)
    );
    let sheet = with_tail(&tail);
    let all = Special::ConditionalFormats(Match::All);
    let same = Special::ConditionalFormats(Match::Same);
    assert_eq!(run(&sheet, "A1", all), ["A1:A3", "B5:B6", "A9:A10"]);
    assert_eq!(run_at(&sheet, "A1", "A2", same)[..2], ["A1:A3", "B5:B6"]);
    // A cell with no format has nothing to be the same as.
    assert!(run_at(&sheet, "A1:A20", "A5", same)[0].starts_with("no_cells: "));
    // Within a selection only the selected part of a match is taken.
    assert_eq!(run_at(&sheet, "A2:B5", "A2", same), ["A2:A3", "B5"]);
}

#[test]
fn overlapping_formats_make_a_cell_differ_from_one_with_only_the_shared_rule() {
    // Catches: Same matching every cell that merely shares one of the active cell's rules.
    let tail = format!(
        "{}<conditionalFormatting sqref=\"A2:A3\"><cfRule type=\"uniqueValues\" dxfId=\"0\" priority=\"2\"/></conditionalFormatting>",
        dup_rule("A1:A4", 1)
    );
    let sheet = with_tail(&tail);
    assert_eq!(
        run_at(
            &sheet,
            "A1:A4",
            "A1",
            Special::ConditionalFormats(Match::Same)
        ),
        ["A1", "A4"]
    );
}

#[test]
fn same_data_validation_compares_the_rule_not_where_it_applies() {
    // Catches: Same selecting every validated cell, or only the block the active cell is in.
    let tail = "<dataValidations count=\"3\"><dataValidation type=\"list\" sqref=\"B1:B2\"><formula1>\"a,b\"</formula1></dataValidation><dataValidation type=\"list\" sqref=\"B8:B9 D1\"><formula1>\"a,b\"</formula1></dataValidation><dataValidation type=\"whole\" operator=\"between\" sqref=\"C1:C3\"><formula1>1</formula1><formula2>9</formula2></dataValidation></dataValidations>";
    let sheet = with_tail(tail);
    let all = Special::DataValidation(Match::All);
    let same = Special::DataValidation(Match::Same);
    assert_eq!(run(&sheet, "A1", all), ["B1:B2", "C1:C3", "D1", "B8:B9"]);
    assert_eq!(run_at(&sheet, "A1", "B2", same), ["B1:B2", "D1", "B8:B9"]);
    assert!(run_at(&sheet, "A1:E9", "A1", same)[0].starts_with("no_cells: "));
}

#[test]
fn row_and_column_differences_compare_formulas_as_relative_formulas_not_by_value() {
    // Catches: comparing formula cells by value (equal values hiding a different formula) or by text (a copied
    // formula looking different from its neighbour).
    let f = |a1: &str, text: &str, v: f64| {
        let mut c = formula(a1, DumpCellValue::Number(v));
        c.formula = Some(text.to_owned());
        c
    };
    let sheet = sheet_of(vec![
        num("A1"),
        num("B1"),
        DumpCell::plain(0, 2, DumpCellValue::Number(9.0)),
        f("A2", "A1+1", 2.0),
        f("B2", "B1+1", 2.0),
        f("C2", "$A$1+1", 2.0),
        num("A3"),
        text("B3"),
    ]);
    // Active B1: each row against column B.
    assert_eq!(
        run_at(&sheet, "A1:C3", "B1", Special::RowDifferences),
        ["C1:C3", "A3"]
    );
    // Active A1: each column against row 1; a formula is never a constant, a blank differs from a number.
    assert_eq!(
        run_at(&sheet, "A1:C3", "A1", Special::ColumnDifferences),
        ["A2:C2", "B3:C3"]
    );
}

#[test]
fn a_single_cell_differs_over_the_used_range_and_a_selection_only_over_itself() {
    // Catches: the scope rule being skipped for differences, so one selected cell compares nothing.
    let sheet = sheet_of(vec![num("A1"), num("A2"), text("B2"), num("D4")]);
    assert_eq!(
        run_at(&sheet, "A1", "A1", Special::RowDifferences),
        ["B1:D2", "D4"]
    );
    assert_eq!(
        run_at(&sheet, "A1:B2", "A1", Special::RowDifferences),
        ["B1:B2"]
    );
}

fn graph_host() -> XlsxHost {
    let mut host = XlsxHost::open(&common::workbook_with_names("")).unwrap();
    let f = |a1: &str, text: &str| {
        let mut c = DumpCell::plain(at(a1).row, at(a1).col, DumpCellValue::Number(0.0));
        c.formula = Some(text.to_owned());
        c
    };
    host.sheets[0].cells = vec![
        num("A1"),
        num("A2"),
        f("D1", "A1+A2"),
        f("E1", "D1*2"),
        f("F1", "E1+1"),
        num("H1"),
    ];
    host.sheets[1].cells = vec![f("A1", "Sheet1!A1+1")];
    host
}

fn linked(host: &XlsxHost, sheet: u32, selection: &str, what: Special) -> Vec<String> {
    let graph = link_graph(host);
    let links = Links {
        engine: &graph,
        sheet,
    };
    let sel = vec![range(selection)];
    go_to_special_linked(
        &host.sheets[sheet as usize],
        &sel,
        sel[0].start,
        what,
        Some(&links),
    )
    .map(|v| v.iter().map(format_range).collect())
    .unwrap_or_else(|e| vec![format!("{}: {}", e.code, e.message)])
}

#[test]
fn precedents_and_dependents_stop_at_one_level_or_run_the_whole_chain() {
    // Catches: Direct following the chain, All levels stopping early, or a selected single cell widening to the
    // used range.
    let host = graph_host();
    let p = |d| Special::Precedents(d);
    let d = |d| Special::Dependents(d);
    assert_eq!(linked(&host, 0, "E1", p(Depth::Direct)), ["D1"]);
    assert_eq!(linked(&host, 0, "E1", p(Depth::AllLevels)), ["A1:A2", "D1"]);
    assert_eq!(linked(&host, 0, "A1", d(Depth::Direct)), ["D1"]);
    assert_eq!(linked(&host, 0, "A1", d(Depth::AllLevels)), ["D1:F1"]);
    // Many cells: the formulas among them.
    assert_eq!(
        linked(&host, 0, "D1:F1", p(Depth::Direct)),
        ["A1:A2", "D1:E1"]
    );
}

#[test]
fn links_are_refused_when_there_are_none_or_only_on_another_sheet() {
    // Catches: selecting cells of another sheet by their coordinates, or an empty result selecting the selection.
    let host = graph_host();
    let none = |s: &str| s.starts_with("no_cells: ");
    // A constant has no precedents; nothing reads H1.
    assert!(none(
        &linked(&host, 0, "H1", Special::Precedents(Depth::Direct))[0]
    ));
    assert!(none(
        &linked(&host, 0, "H1", Special::Dependents(Depth::AllLevels))[0]
    ));
    // Sheet 2's A1 reads Sheet1!A1 and Sheet1!A1 is read by Sheet 2: neither is on the sheet searched.
    assert!(none(
        &linked(&host, 1, "A1", Special::Precedents(Depth::Direct))[0]
    ));
    assert_eq!(
        linked(&host, 0, "A1", Special::Dependents(Depth::Direct)),
        ["D1"]
    );
    // Without the graph, Precedents is refused, not answered with nothing.
    let sel = [range("E1")];
    let e = go_to_special(
        &host.sheets[0],
        &sel,
        at("E1"),
        Special::Precedents(Depth::Direct),
    )
    .unwrap_err();
    assert_eq!(e.code, "unsupported");
}

#[test]
fn current_array_is_the_array_holding_the_active_cell_wherever_the_selection_is() {
    // Catches: reporting the anchor cell only, or an array when the active cell is outside every array.
    let mut anchor = formula("B2", DumpCellValue::Number(1.0));
    anchor.set_array_range(Some(range("B2:C4")));
    let mut spilled = DumpCell::plain(0, 5, DumpCellValue::Number(1.0));
    spilled.set_spill_anchor(Some(at("F1")));
    let mut spill_anchor = formula("F1", DumpCellValue::Number(1.0));
    spill_anchor.set_dynamic_array(Some(true));
    let mut tail = DumpCell::plain(2, 5, DumpCellValue::Number(3.0));
    tail.set_spill_anchor(Some(at("F1")));
    let mut mid = DumpCell::plain(1, 5, DumpCellValue::Number(2.0));
    mid.set_spill_anchor(Some(at("F1")));
    let sheet = sheet_of(vec![anchor, spill_anchor, mid, tail, num("A1")]);
    assert_eq!(run_at(&sheet, "C3", "C3", Special::CurrentArray), ["B2:C4"]);
    assert_eq!(run_at(&sheet, "F2", "F2", Special::CurrentArray), ["F1:F3"]);
    assert!(run_at(&sheet, "A1", "A1", Special::CurrentArray)[0].starts_with("no_cells: "));
}
