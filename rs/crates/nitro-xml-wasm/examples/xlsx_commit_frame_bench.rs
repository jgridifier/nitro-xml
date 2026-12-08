// SPDX-License-Identifier: MIT
//! What a cell commit costs the worker, step by step, the way the loader drives it: `applyEdit`,
//! then `prepareFrame` and `takeFrameCommands` (the frame that repaints the grid).
//!
//!   xlsx_commit_frame_bench <workbook.xlsx> [commits=20] [col=4]

use std::env;
use std::time::{Duration, Instant};

use nitro_xml_wasm::Handle;

fn main() {
    let args: Vec<String> = env::args().collect();
    let bytes = std::fs::read(&args[1]).expect("read workbook");
    let commits: u32 = args.get(2).map_or(20, |s| s.parse().expect("commits"));
    let col: u32 = args.get(3).map_or(4, |s| s.parse().expect("col"));
    let mut h = Handle::new(bytes);
    h.open_document("bench.xlsx").expect("open");
    h.load_editor_chrome();
    h.set_read_only(false);
    h.prepare_frame();
    drop(h.take_frame_commands());
    let warmed = Instant::now();
    while h.warm_calc(8.0).expect("warmCalc") >= 0 {}
    println!("warm_ms={:.0}", warmed.elapsed().as_secs_f64() * 1e3);
    let mut edit = Vec::new();
    let mut frame = Vec::new();
    for i in 0..commits {
        let spec = format!(
            r#"{{"command":"setCellInput","sheet":0,"row":{},"col":{col},"text":"{}"}}"#,
            1 + (i * 37) % 40,
            5000 + i
        );
        let t = Instant::now();
        h.apply_edit(&spec).expect("applyEdit");
        edit.push(t.elapsed());
        let t = Instant::now();
        h.prepare_frame();
        let bytes = h.take_frame_commands();
        frame.push((t.elapsed(), bytes.len()));
    }
    let med = |mut v: Vec<Duration>| {
        v.sort();
        v[v.len() / 2].as_secs_f64() * 1e3
    };
    println!(
        "applyEdit_median_ms={:.2} prepareFrame_median_ms={:.2} frame_bytes={}",
        med(edit),
        med(frame.iter().map(|f| f.0).collect()),
        frame[0].1
    );
}
