// SPDX-License-Identifier: MIT
//! `xlsx_csv <file.xlsx> [sheet-index|sheet-name] [out.csv]`: export one sheet to CSV (stdout
//! when no output path) and print rows/fields/bytes and peak RSS (`VmHWM`) to stderr.
use std::io::{BufWriter, Write};

use nitro_xml_xlsx::csv_export::{export_sheet_csv, SheetSelector};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let bytes = std::fs::read(&args[1]).expect("read xlsx");
    let which = args.get(2).map(String::as_str).unwrap_or("0");
    let sel = match which.parse::<usize>() {
        Ok(i) => SheetSelector::Index(i),
        Err(_) => SheetSelector::Name(which),
    };
    let mut sink: Box<dyn Write> = match args.get(3) {
        Some(p) => Box::new(BufWriter::new(std::fs::File::create(p).expect("create"))),
        None => Box::new(std::io::stdout().lock()),
    };
    let stats = export_sheet_csv(&bytes, sel, &mut sink).unwrap_or_else(|e| {
        eprintln!("{}: {e}", e.code());
        std::process::exit(1);
    });
    drop(sink);
    let hwm = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .map(str::to_owned)
        })
        .unwrap_or_default();
    eprintln!("{stats:?} {hwm}");
}
