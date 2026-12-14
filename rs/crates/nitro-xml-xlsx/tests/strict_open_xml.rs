// SPDX-License-Identifier: MIT
//! Strict Open XML workbooks (Excel's "Strict Open XML Spreadsheet" Save As type) read like
//! their Transitional twins once the package is converted at open (#882).

use nitro_xml_opc::opc::strict::{is_strict, strict_to_transitional};
use nitro_xml_xlsx::{dump_xlsx_view_ir_string, load_workbook, parse_all_worksheets};

fn fixture(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/exotic/xlsx")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn view_ir(bytes: &[u8]) -> String {
    let wb = load_workbook(bytes).expect("load_workbook");
    let sheets = parse_all_worksheets(bytes, &wb).expect("worksheets");
    dump_xlsx_view_ir_string(&wb, &sheets)
}

#[test]
fn a_strict_workbook_reads_exactly_like_its_transitional_twin() {
    // Catches: a Strict workbook opening as "XLSX workbook has no sheets" (purl.oclc.org names unread), or reading with defaulted theme colours ("75%" percentages unread).
    let strict = fixture("poi-SampleSS.strict.xlsx");
    assert!(is_strict(&strict));
    assert!(
        load_workbook(&strict).map_or(true, |wb| wb.sheets.is_empty()),
        "read as is, a Strict workbook has no sheets"
    );
    let converted = strict_to_transitional(&strict)
        .expect("convert")
        .expect("Strict package is rewritten");
    assert!(!is_strict(&converted));
    assert_eq!(view_ir(&converted), view_ir(&fixture("poi-SampleSS.xlsx")));
}

#[test]
fn a_transitional_workbook_is_left_untouched() {
    // Catches: the Strict pass rewriting (and so re-zipping) every ordinary Transitional file at open.
    assert!(strict_to_transitional(&fixture("poi-SampleSS.xlsx"))
        .expect("read")
        .is_none());
}

#[test]
fn a_strict_workbook_shows_its_sheets_and_cells() {
    // Catches: Strict sheets opening empty because worksheet parts were found but their spreadsheetml elements were not.
    let converted = strict_to_transitional(&fixture("poi-SimpleStrict.xlsx"))
        .expect("convert")
        .expect("Strict package is rewritten");
    let wb = load_workbook(&converted).expect("load_workbook");
    assert_eq!(wb.sheets.len(), 2);
    let ir = view_ir(&converted);
    assert!(
        ir.contains("\"text\":\"1\""),
        "numbers in sheet 1: {}",
        &ir[..ir.len().min(400)]
    );
}
