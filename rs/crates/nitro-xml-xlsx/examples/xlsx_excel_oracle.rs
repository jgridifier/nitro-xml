// SPDX-License-Identifier: MIT
//! Formula cells before and after a full recalculation (#641 M1).
//!
//! "before" holds the values the producing application stored in the file;
//! "after" holds what Nitro computes. `scripts/ci/excel_oracle.py` compares them.
//!
//!   xlsx_excel_oracle <file.xlsx>...

use std::process;

use nitro_xml_xlsx::formula::load_calc_engine;

fn quoted(text: &str) -> String {
    serde_json::to_string(text).expect("a string always serialises")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: xlsx_excel_oracle <file.xlsx>...");
        process::exit(2);
    }
    print!("{{\"results\":[");
    for (index, path) in args.iter().enumerate() {
        if index > 0 {
            print!(",");
        }
        let file = quoted(path);
        let loaded = std::fs::read(path)
            .map_err(|err| err.to_string())
            .and_then(|bytes| load_calc_engine(&bytes));
        match loaded {
            Err(err) => print!("{{\"file\":{file},\"error\":{}}}", quoted(&err)),
            Ok(mut engine) => {
                engine.prepare(None);
                let before = engine.cells_json();
                engine.recalculate_all();
                let after = engine.cells_json();
                print!("{{\"file\":{file},\"before\":{before},\"after\":{after}}}");
            }
        }
    }
    println!("]}}");
}
