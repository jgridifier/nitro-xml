// SPDX-License-Identifier: MIT
//! What each kind of edit costs in recalculation on a large formula workbook.
//!
//!   xlsx_edit_recalc_bench [rows=25000] [repeats=5] [only=<text in the edit's name>]
//!
//! Builds a sheet of `rows` rows: a number in A and four formulas per row (B = A*2, C = a SUMIFS over
//! A1:A400, D = B+1, E = a running SUM), so 100,000 formulas at the default size. After the calculation
//! engine is built, times one of each edit (median of `repeats`): a typed number, bold on a few cells,
//! bold on a whole column, a column width, zoom, a 5,000-cell paste, an inserted row, a sort, a filter, and undo
//! of each.

use std::env;
use std::time::{Duration, Instant};

use nitro_xml_opc::write::PackageWriter;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget, WarmProgress};
use serde_json::{json, Value};

const BASE: &[u8] = include_bytes!("../../../../fixtures/generated/xlsx/cells_1k.xlsx");
const SS: &str = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"";

fn workbook(rows: u32) -> Vec<u8> {
    let mut body = String::new();
    for i in 1..=rows {
        let b = f64::from(i) * 2.0;
        body += &format!(
            "<row r=\"{i}\"><c r=\"A{i}\"><v>{i}</v></c><c r=\"B{i}\"><f>A{i}*2</f><v>{b}</v></c>\
             <c r=\"C{i}\"><f>SUMIFS($A$1:$A$400,$A$1:$A$400,\"&gt;\"&amp;{})</f><v>0</v></c>\
             <c r=\"D{i}\"><f>B{i}+1</f><v>{}</v></c><c r=\"E{i}\"><f>SUM(A{i}:A{})</f><v>0</v></c></row>",
            i % 400,
            b + 1.0,
            i + 3
        );
    }
    let sheet =
        format!("<?xml version=\"1.0\"?><worksheet {SS}><sheetData>{body}</sheetData></worksheet>");
    let mut writer = PackageWriter::open(BASE).expect("package");
    writer.replace("/xl/worksheets/sheet1.xml", sheet.into_bytes());
    writer.finish().expect("write")
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    v[v.len() / 2]
}

fn undo(session: &mut EditorSession) -> f64 {
    let t = Instant::now();
    session
        .dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .expect("undo");
    ms(t.elapsed())
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let rows: u32 = args.get(1).map_or(25_000, |s| s.parse().expect("rows"));
    let repeats: usize = args.get(2).map_or(5, |s| s.parse().expect("repeats"));
    // Only the edits whose name contains this text.
    let only = args.get(3).cloned().unwrap_or_default();
    let bytes = workbook(rows);
    // NITRO_BENCH_WRITE=<path> saves the generated workbook for the viewer-side benches.
    if let Ok(path) = env::var("NITRO_BENCH_WRITE") {
        std::fs::write(&path, &bytes).expect("write workbook");
        println!("wrote {path}");
        return;
    }
    let mut session = EditorSession::open(&bytes).expect("open");
    let t = Instant::now();
    while matches!(
        session.warm_calc(Duration::from_millis(50)),
        WarmProgress::Working(_)
    ) {}
    println!(
        "rows={rows} formulas={} warm_ms={:.0}",
        rows * 4,
        ms(t.elapsed())
    );
    // The first edit pays for anything the build left; keep it out of the table.
    session
        .apply_raw(
            "setCellInput",
            json!({"sheet": 0, "row": 999, "col": 0, "text": "1"}),
        )
        .expect("first edit");

    let block: Vec<Value> = (0..5000).map(|i| json!([format!("{i}")])).collect();
    let edits: Vec<(&str, &str, Value)> = vec![
        (
            "type a number (A1000)",
            "setCellInput",
            json!({"sheet": 0, "row": 999, "col": 0, "text": "7"}),
        ),
        (
            "type a number read by every SUMIFS (A10)",
            "setCellInput",
            json!({"sheet": 0, "row": 9, "col": 0, "text": "7"}),
        ),
        (
            "bold B5:B10",
            "applyStyle",
            json!({"sheet": 0, "range": "B5:B10", "patch": {"font": {"bold": true}}}),
        ),
        (
            "italic on B1:B4000",
            "applyStyle",
            json!({"sheet": 0, "range": "B1:B4000", "patch": {"font": {"italic": true}}}),
        ),
        (
            "bold column B",
            "applyStyle",
            json!({"sheet": 0, "range": "B:B", "patch": {"font": {"bold": true}}}),
        ),
        (
            "column B width",
            "setColumnWidth",
            json!({"sheet": 0, "cols": [1], "width": 20}),
        ),
        (
            "zoom 120%",
            "setSheetView",
            json!({"sheet": 0, "zoom": 120}),
        ),
        (
            "paste 5,000 numbers into F",
            "setCellBlock",
            json!({"sheet": 0, "row": 0, "col": 5, "rows": block}),
        ),
        (
            "insert a row at 100",
            "insertRows",
            json!({"sheet": 0, "at": 99, "count": 1}),
        ),
        (
            "delete a row at 100",
            "deleteRows",
            json!({"sheet": 0, "at": 99, "count": 1}),
        ),
        (
            "insert a column at C",
            "insertColumns",
            json!({"sheet": 0, "at": 2, "count": 1}),
        ),
        (
            "hide rows 200 to 210",
            "setHidden",
            json!({"sheet": 0, "axis": "row", "indices": (199..210).collect::<Vec<u32>>(), "hidden": true}),
        ),
        (
            "sort A20001:A25000 Z to A",
            "sortRange",
            json!({"sheet": 0, "row": 20000, "col": 0, "range": "A20001:A25000", "header": false, "ascending": false}),
        ),
        (
            "filter A1:E25000 by the value in A20001",
            "filterByCellValue",
            json!({"sheet": 0, "row": 20000, "col": 0, "range": "A1:E25000"}),
        ),
        (
            "hide column B",
            "setHidden",
            json!({"sheet": 0, "axis": "col", "indices": [1], "hidden": true}),
        ),
    ];
    println!("{:<44} {:>10} {:>10}", "edit", "apply_ms", "undo_ms");
    for (name, id, args) in edits {
        if !name.contains(only.as_str()) {
            continue;
        }
        let mut applied = Vec::new();
        let mut undone = Vec::new();
        for _ in 0..repeats {
            let t = Instant::now();
            session.apply_raw(id, args.clone()).expect(name);
            applied.push(ms(t.elapsed()));
            undone.push(undo(&mut session));
        }
        println!(
            "{name:<44} {:>10.2} {:>10.2}",
            median(applied),
            median(undone)
        );
    }
}
