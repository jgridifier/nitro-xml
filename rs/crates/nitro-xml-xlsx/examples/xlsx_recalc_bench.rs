// SPDX-License-Identifier: MIT
//! Full-recalculation timing on a generated 100k-formula workbook.
//!
//!   xlsx_recalc_bench [formulas]        (default 100000)
//!
//! One data column of 1,000 numbers and keys feeds four formula families, 25k each (at the
//! default size): per-row arithmetic, `VLOOKUP` exact, `SUMIFS` over the 1,000 data rows, and
//! `IFERROR(TEXT(...))`. Prints prepare and recalc wall time per family and for the mix.

use std::time::Instant;

use nitro_xml_xlsx::formula::{load_calc_engine, CalcBookSeed, CalcCellSeed, CalcSheetSeed};
use nitro_xml_xlsx::model::DumpCellValue;

const FIXTURE: &[u8] = include_bytes!("../../../../fixtures/generated/xlsx/cells_1k.xlsx");
const DATA_ROWS: u32 = 1000;

fn seed(families: &[&str], formulas: usize) -> CalcBookSeed {
    let mut cells = Vec::new();
    for r in 0..DATA_ROWS {
        cells.push(CalcCellSeed {
            row: r,
            col: 0,
            value: DumpCellValue::Number(f64::from(r) + 1.0),
            formula: None,
            spill_anchor: None,
            legacy: false,
            array_range: None,
        });
        cells.push(CalcCellSeed {
            row: r,
            col: 1,
            value: DumpCellValue::Number(f64::from(r % 7)),
            formula: None,
            spill_anchor: None,
            legacy: false,
            array_range: None,
        });
    }
    let per = formulas / families.len();
    for (f, family) in families.iter().enumerate() {
        for i in 0..per {
            let row = i as u32;
            let r = row + 1;
            let text = match *family {
                "arith" => format!("=A{}*2+B{}", row % DATA_ROWS + 1, row % DATA_ROWS + 1),
                "vlookup" => format!(
                    "=VLOOKUP({},$A$1:$B${DATA_ROWS},2,FALSE)",
                    r % DATA_ROWS + 1
                ),
                "sumifs" => format!("=SUMIFS($A$1:$A${DATA_ROWS},$B$1:$B${DATA_ROWS},{})", r % 7),
                _ => format!("=IFERROR(TEXT(A{}/3,\"0.00\"),\"-\")", row % DATA_ROWS + 1),
            };
            cells.push(CalcCellSeed {
                row,
                col: 3 + f as u32,
                value: DumpCellValue::Null,
                formula: Some(text),
                spill_anchor: None,
                legacy: false,
                array_range: None,
            });
        }
    }
    CalcBookSeed {
        sheet_names: vec!["Sheet1".to_owned()],
        date1904: false,
        iterate: None,
        defined: Vec::new(),
        sheets: vec![CalcSheetSeed {
            merges: Vec::new(),
            cells,
            hidden_rows: Vec::new(),
            filtered_rows: Vec::new(),
            tables: Vec::new(),
            data_tables: Vec::new(),
        }],
    }
}

fn run(label: &str, families: &[&str], formulas: usize) {
    let mut engine = load_calc_engine(FIXTURE).expect("fixture loads");
    engine.replace_book(seed(families, formulas));
    let t = Instant::now();
    engine.prepare(None);
    let prepare = t.elapsed();
    let t = Instant::now();
    engine.recalculate_all();
    let first = t.elapsed();
    engine.invalidate();
    let t = Instant::now();
    engine.recalculate_all();
    let again = t.elapsed();
    println!(
        "{label:<10} formulas={formulas:<7} prepare={:>8.1?} recalc={:>8.1?} rebuild+recalc={:>8.1?}",
        prepare, first, again
    );
}

fn main() {
    let formulas: usize = match std::env::args().nth(1) {
        None => 100_000,
        Some(arg) => arg.parse().unwrap_or_else(|err| {
            eprintln!("formulas: {err}");
            std::process::exit(2);
        }),
    };
    if let Some(only) = std::env::args().nth(2) {
        run(&only, &[only.as_str()], formulas);
        return;
    }
    for family in ["arith", "vlookup", "sumifs", "text"] {
        run(family, &[family], formulas / 4);
    }
    run("mix", &["arith", "vlookup", "sumifs", "text"], formulas);
}
