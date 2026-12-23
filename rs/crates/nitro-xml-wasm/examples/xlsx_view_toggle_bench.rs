// SPDX-License-Identifier: MIT
//! What a view setting costs the worker on a large workbook, the way the loader drives it: the ribbon
//! command (`shellAction("cmd", id)`, which also paints the frame) and its undo. A view setting changes
//! no value, so neither should recalculate or copy the grid.
//!
//!   xlsx_view_toggle_bench <workbook.xlsx> [repeats=5]
//!
//! Make a large workbook with `NITRO_BENCH_WRITE=/tmp/big.xlsx xlsx_edit_recalc_bench 25000`.

use std::env;
use std::time::{Duration, Instant};

use nitro_xml_wasm::Handle;

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn median(mut v: Vec<Duration>) -> f64 {
    v.sort();
    ms(v[v.len() / 2])
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let bytes = std::fs::read(&args[1]).expect("read workbook");
    let repeats: usize = args.get(2).map_or(5, |s| s.parse().expect("repeats"));
    let mut h = Handle::new(bytes);
    let t = Instant::now();
    h.open_document("bench.xlsx").expect("open");
    h.load_editor_chrome();
    h.set_read_only(false);
    h.prepare_frame();
    drop(h.take_frame_commands());
    println!("open_ms={:.0}", ms(t.elapsed()));
    // The first command opens the edit session; keep it out of the table.
    let t = Instant::now();
    h.shell_action("cmd", "view.gridlines")
        .expect("first command");
    h.shell_action("cmd", "view.gridlines")
        .expect("first command");
    println!("first_command_ms={:.0}", ms(t.elapsed()));
    let t = Instant::now();
    while h.warm_calc(8.0).expect("warmCalc") >= 0 {}
    println!("warm_ms={:.0}", ms(t.elapsed()));

    println!("{:<34} {:>10} {:>10}", "command", "apply_ms", "undo_ms");
    for id in [
        "view.gridlines",
        "view.headings",
        "view.formulas",
        "view.freeze-panes",
        "page.gridlines-print",
    ] {
        let mut apply = Vec::new();
        let mut undo = Vec::new();
        for _ in 0..repeats {
            let t = Instant::now();
            h.shell_action("cmd", id).expect(id);
            apply.push(t.elapsed());
            let t = Instant::now();
            h.shell_action("cmd", "edit.undo").expect("undo");
            undo.push(t.elapsed());
        }
        println!("{id:<34} {:>10.2} {:>10.2}", median(apply), median(undo));
    }
    // Zoom and moving the selection are view only and never an undo step.
    for (name, run) in [
        (
            "zoom in, then out",
            Box::new(|h: &mut Handle| {
                h.shell_action("zoom-in", "").expect("zoom in");
                h.shell_action("zoom-out", "").expect("zoom out");
            }) as Box<dyn Fn(&mut Handle)>,
        ),
        (
            "arrow down",
            Box::new(|h: &mut Handle| {
                h.editor_key("ArrowDown", false, false, false, false, false)
                    .expect("arrow");
                h.prepare_frame();
                drop(h.take_frame_commands());
            }),
        ),
    ] {
        let mut times = Vec::new();
        for _ in 0..repeats {
            let t = Instant::now();
            run(&mut h);
            times.push(t.elapsed());
        }
        println!("{name:<34} {:>10.2} {:>10}", median(times), "-");
    }
}
