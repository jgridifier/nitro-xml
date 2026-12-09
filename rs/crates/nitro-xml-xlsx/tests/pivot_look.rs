// SPDX-License-Identifier: MIT
//! How a PivotTable's cells are painted: the style underlay, bold totals, compact-form indent and
//! the empty-caption fallback, through the same cell view the grid paints from.
use nitro_xml_xlsx::sheet_access::CellIndex;
use nitro_xml_xlsx::view::cell_view::{cell_view, CellViewOptions};
use nitro_xml_xlsx::view::types::CellView;
use nitro_xml_xlsx::{load_workbook, parse_address, parse_all_worksheets};

struct Book {
    workbook: nitro_xml_xlsx::model::WorkbookSlice,
    sheet: nitro_xml_xlsx::model::ActiveWorksheet,
    index: CellIndex,
}

fn open(file: &str, sheet: usize) -> Book {
    let bytes = std::fs::read(format!(
        "{}/../../../fixtures/real/xlsx/{file}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let workbook = load_workbook(&bytes).unwrap();
    let sheet = parse_all_worksheets(&bytes, &workbook)
        .unwrap()
        .remove(sheet)
        .unwrap();
    let index = CellIndex::build(&sheet);
    Book {
        workbook,
        sheet,
        index,
    }
}

fn view(b: &Book, a1: &str, hide_pivots: bool) -> CellView {
    let a = parse_address(a1).unwrap();
    cell_view(
        &b.workbook,
        &b.sheet,
        &b.index,
        a.row,
        a.col,
        CellViewOptions {
            hide_pivots,
            ..CellViewOptions::default()
        },
    )
}

#[test]
fn header_fill_and_bold_totals_are_painted_and_data_stays_plain() {
    // Catches: a pivot shown as plain cells (no header fill, no bold grand total) or the look
    // leaking onto data cells and onto cells beside the pivot.
    let b = open("poi-ExcelPivotTableSample.xlsx", 1); // Tabelle2: A3:D7, column field, grand totals
    for header in ["A3", "B3", "D3", "A4", "C4"] {
        let v = view(&b, header, false);
        assert!(
            v.fill.is_some() && v.font.bold,
            "{header} is a bold filled header cell"
        );
    }
    assert!(
        view(&b, "A4", false).borders.bottom.is_some(),
        "rule under the header band"
    );
    assert!(
        view(&b, "A3", false).borders.bottom.is_none(),
        "no rule between the two header rows"
    );
    let total_row = view(&b, "B7", false);
    assert!(
        total_row.font.bold && total_row.borders.top.is_some(),
        "grand total row"
    );
    assert!(view(&b, "D5", false).font.bold, "grand total column");
    for plain in ["B5", "C6", "A5", "F5", "A9"] {
        let v = view(&b, plain, false);
        assert!(!v.font.bold && v.fill.is_none(), "{plain} stays plain");
    }
    // The oracle path and the host's pivots="hide" option paint the same sheet without any of it.
    assert!(view(&b, "A3", true).fill.is_none() && !view(&b, "B7", true).font.bold);
}

#[test]
fn compact_row_labels_indent_by_level_and_parents_get_a_button() {
    // Catches: the two levels of a compact pivot (years under a category) painted flush left,
    // and a parent row (not its leaves) missing the minus button room.
    let b = open("poi-WithChartSheet.xlsx", 3); // Sheet4: A3:C21, categories with 3 years each
    let parent = view(&b, "A5", false);
    let leaf = view(&b, "A6", false);
    assert!(leaf.indent_px > 0.0, "a level-1 label is indented");
    assert!(
        parent.indent_px > 0.0,
        "a parent label leaves room for its button"
    );
    assert!(parent.font.bold, "a parent row is a subheading");
    assert!(!leaf.font.bold);
    assert!(view(&b, "A21", false).font.bold, "grand total row");
}

#[test]
fn an_empty_header_cell_shows_the_caption() {
    // Catches: a compact pivot whose header cell the writer left empty showing nothing, where
    // Excel shows "Row Labels".
    let mut b = open("poi-ExcelPivotTableSample.xlsx", 1);
    let a = parse_address("A4").unwrap();
    b.sheet
        .cells
        .retain(|c| !(c.row == a.row && c.col == a.col));
    b.index = CellIndex::build(&b.sheet);
    assert_eq!(view(&b, "A4", false).text, "Row Labels");
    assert_eq!(view(&b, "A4", true).text, "");
}
