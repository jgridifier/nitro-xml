// SPDX-License-Identifier: MIT
//! A bench-size workbook (100k formulas, a quarter of them SUMIFS over a 400-row range, a quarter a
//! running SUM) must recalculate completely under the default limits. The calculation safety net counts
//! dependency edges, not evaluation work, so heavy-but-honest files never trip it.
use std::io::{Cursor, Read, Write};

const X: &str = "fixtures/generated/xlsx/cells_1k.xlsx";
const SS: &str = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"";

fn workbook(rows: u32) -> Vec<u8> {
    let path = format!("{}/../../../{X}", env!("CARGO_MANIFEST_DIR"));
    let mut ar = zip::ZipArchive::new(Cursor::new(std::fs::read(path).unwrap())).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut body = String::new();
    for i in 1..=rows {
        body += &format!(
            "<row r=\"{i}\"><c r=\"A{i}\"><v>{i}</v></c><c r=\"B{i}\"><f>A{i}*2</f></c>\
             <c r=\"C{i}\"><f>SUMIFS($A$1:$A$400,$A$1:$A$400,\"&gt;\"&amp;{})</f></c>\
             <c r=\"D{i}\"><f>B{i}+1</f></c><c r=\"E{i}\"><f>SUM(A{i}:A{})</f></c></row>",
            i % 400,
            i + 3
        );
    }
    let sheet =
        format!("<?xml version=\"1.0\"?><worksheet {SS}><sheetData>{body}</sheetData></worksheet>");
    for i in 0..ar.len() {
        let mut e = ar.by_index(i).unwrap();
        let name = e.name().unwrap().into_owned();
        let mut b = Vec::new();
        e.read_to_end(&mut b).unwrap();
        out.start_file(name.clone(), opts).unwrap();
        if name == "xl/worksheets/sheet1.xml" {
            out.write_all(sheet.as_bytes()).unwrap();
        } else {
            out.write_all(&b).unwrap();
        }
    }
    out.finish().unwrap().into_inner()
}

#[test]
fn bench_size_workbook_recalculates_fully_under_default_limits() {
    // Catches: a calculation budget that stops legitimate 100k-formula workbooks mid-recalculation.
    let bytes = workbook(25_000);
    nitro_xml::opc::opc::limits::reset();
    nitro_xml::opc::opc::limits::take_notes();
    let mut engine = nitro_xml::xlsx::formula::load_calc_engine(&bytes).expect("engine");
    engine.recalculate_all();
    assert!(
        nitro_xml::opc::opc::limits::take_notes().is_empty(),
        "default limits must not stop this recalculation"
    );
    assert!(engine.circular_cells().is_empty());
    let cells = engine.export_calculated();
    assert_eq!(cells.len(), 100_000);
    let d_last = cells
        .iter()
        .find(|c| c.row == 24_999 && c.col == 3)
        .expect("D25000");
    assert!(
        format!("{:?}", d_last.value).contains("50001"),
        "{:?}",
        d_last.value
    );
}
