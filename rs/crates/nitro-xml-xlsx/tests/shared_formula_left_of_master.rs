// SPDX-License-Identifier: MIT
//! A shared formula whose cell sits left of its master cell (Apache POI's 51710.xlsx).

mod common;

use nitro_xml_xlsx::edit::host::XlsxHost;

#[test]
fn a_shared_formula_left_of_its_master_translates_back_by_the_offset() {
    // Catches: `col - master.col` on u32 overflowing (a panic in debug builds) when the shared
    // cell sits left of its master, instead of moving the references left by the offset.
    let rows = "<row r=\"1\"><c r=\"D1\"><f t=\"shared\" ref=\"B1:D2\" si=\"0\">C1+D1</f><v>0</v></c></row>\
                <row r=\"2\"><c r=\"B2\"><f t=\"shared\" si=\"0\"/><v>0</v></c></row>";
    let host = XlsxHost::open(&common::workbook_with_rows(rows, "")).unwrap();
    let formula = |row, col| {
        host.sheets[0]
            .cells
            .iter()
            .find(|c| c.row == row && c.col == col)
            .and_then(|c| c.formula.clone())
    };
    // Negative control: the master keeps its own text.
    assert_eq!(formula(0, 3).as_deref(), Some("C1+D1"));
    assert_eq!(formula(1, 1).as_deref(), Some("A2+B2"));
}
