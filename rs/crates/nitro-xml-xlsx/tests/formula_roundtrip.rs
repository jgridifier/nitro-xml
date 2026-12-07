// SPDX-License-Identifier: MIT
//! Workbooks that use newer functions save and reopen with the same formulas and cached values,
//! with Excel's `_xlfn.` / `_xlws.` storage prefixes and dynamic-array metadata.
use nitro_xml_opc::zip::ZipPackage;
use nitro_xml_xlsx::edit::cells::write_input;
use nitro_xml_xlsx::edit::XlsxHost;
use nitro_xml_xlsx::editor::SessionCalculator;
use nitro_xml_xlsx::model::DumpCellValue;
use nitro_xml_xlsx::write::save_xlsx;

const FIXTURE: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");

fn cell(host: &XlsxHost, row: u32, col: u32) -> (Option<String>, DumpCellValue) {
    host.sheets[0]
        .cells
        .iter()
        .find(|c| c.row == row && c.col == col)
        .map(|c| (c.formula.clone(), c.value.clone()))
        .unwrap_or((None, DumpCellValue::Null))
}

fn sheet_xml(bytes: &[u8]) -> String {
    let mut zip = ZipPackage::open(bytes).expect("zip");
    let part = zip
        .read("xl/worksheets/sheet1.xml")
        .expect("read")
        .expect("sheet part");
    String::from_utf8(part).expect("utf8")
}

#[test]
fn new_functions_round_trip_with_prefixes_and_spill() {
    // Catches: post-2007 functions (TEXTSPLIT, XLOOKUP, Z.TEST, FILTER/SORT) saved without `_xlfn.`
    // / `_xlws.` prefixes so Excel shows #NAME?, and spilled dynamic arrays losing their cached values.
    let mut host = XlsxHost::open(FIXTURE).expect("open");
    let inputs: &[(u32, u32, &str)] = &[
        (120, 0, "5"),
        (121, 0, "3"),
        (122, 0, "5"),
        (123, 0, "8"),
        (120, 2, "=XLOOKUP(3,A121:A124,A121:A124)"),
        (121, 2, "=Z.TEST(A121:A124,4)"),
        (122, 2, "=TEXTJOIN(\"-\",TRUE,A121:A124)"),
        (123, 2, "=IFNA(MATCH(8,A121:A124,0),0)"),
        (124, 2, "=BESSELJ(1.9,2)"),
        (120, 4, "=SORT(UNIQUE(A121:A124))"),
        (120, 6, "=TEXTSPLIT(\"a,b\",\",\")"),
    ];
    for (row, col, text) in inputs {
        write_input(&mut host, 0, *row, *col, text).expect("write");
    }
    let mut calc = SessionCalculator::from_host(&host);
    calc.full(&mut host);
    let before: Vec<_> = inputs
        .iter()
        .map(|(row, col, _)| cell(&host, *row, *col))
        .collect();
    assert_eq!(cell(&host, 120, 2).1, DumpCellValue::Number(3.0));
    assert_eq!(
        cell(&host, 122, 2).1,
        DumpCellValue::String("5-3-5-8".into())
    );
    assert_eq!(cell(&host, 123, 2).1, DumpCellValue::Number(4.0));
    // SORT(UNIQUE) spills 3, 5, 8 down column E.
    assert_eq!(cell(&host, 121, 4).1, DumpCellValue::Number(5.0));
    assert_eq!(cell(&host, 122, 4).1, DumpCellValue::Number(8.0));

    let saved = save_xlsx(&host, FIXTURE).expect("save");
    let xml = sheet_xml(&saved);
    for needle in [
        "_xlfn.XLOOKUP(",
        "_xlfn.Z.TEST(",
        "_xlfn.TEXTJOIN(",
        "_xlfn.IFNA(",
        "_xlfn._xlws.SORT(_xlfn.UNIQUE(",
        "_xlfn.TEXTSPLIT(",
        "cm=\"1\"",
        "ref=\"E121:E123\"",
        "ref=\"G121:H121\"",
    ] {
        assert!(xml.contains(needle), "missing {needle} in {xml}");
    }
    assert!(!xml.contains("_xlfn._xlfn"), "doubled prefix");
    assert!(!xml.contains("MATCH(8,A121:A124,0)</f><v>#"), "{xml}");

    let reopened = XlsxHost::open(&saved).expect("reopen");
    for ((row, col, _), want) in inputs.iter().zip(before) {
        let got = cell(&reopened, *row, *col);
        assert_eq!(got, want, "cell r{row} c{col}");
    }
    assert_eq!(cell(&reopened, 122, 4).1, DumpCellValue::Number(8.0));
}

#[test]
fn spill_blocked_by_a_value_is_spill_error() {
    // Catches: a dynamic-array result overwriting a neighbouring value instead of showing #SPILL!.
    let mut host = XlsxHost::open(FIXTURE).expect("open");
    write_input(&mut host, 0, 230, 3, "block").expect("write");
    write_input(&mut host, 0, 230, 1, "=SEQUENCE(3,3)").expect("write");
    let mut calc = SessionCalculator::from_host(&host);
    calc.full(&mut host);
    assert_eq!(
        cell(&host, 230, 1).1,
        DumpCellValue::Error("#SPILL!".into())
    );
    assert_eq!(cell(&host, 230, 3).1, DumpCellValue::String("block".into()));
    write_input(&mut host, 0, 230, 3, "").expect("clear");
    calc.full(&mut host);
    assert_eq!(cell(&host, 232, 3).1, DumpCellValue::Number(9.0));
}
