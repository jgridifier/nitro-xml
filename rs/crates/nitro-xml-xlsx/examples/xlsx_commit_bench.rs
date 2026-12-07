// SPDX-License-Identifier: MIT
//! Commit latency of the live xlsx editor path: the first cell commit (builds the calc engine) and
//! later ones (incremental recalculation), on any workbook with formulas.
//!
//!   xlsx_commit_bench <workbook.xlsx> [commits=20] [sheet=0] [col=4] [warm=1]
//!
//! Each commit types a number into a cell in column `col` (default E, which the generated
//! workbooks' formulas read), spread over the first 1000 rows. With `warm=1` the calculation
//! engine is built in 10 ms slices after open, as the browser's idle ticks do, before the commits.

use std::env;
use std::fs;
use std::time::{Duration, Instant};

use nitro_xml_xlsx::editor::{EditorSession, WarmProgress};

fn main() {
    let args: Vec<String> = env::args().collect();
    let bytes = fs::read(&args[1]).expect("read workbook");
    let commits: u32 = args.get(2).map_or(20, |s| s.parse().expect("commits"));
    let sheet: u32 = args.get(3).map_or(0, |s| s.parse().expect("sheet"));
    let col: u32 = args.get(4).map_or(4, |s| s.parse().expect("col"));
    let warm = args.get(5).is_none_or(|s| s == "1");
    let opened = Instant::now();
    let mut session = EditorSession::open(&bytes).expect("open");
    println!("open_ms={:.1}", opened.elapsed().as_secs_f64() * 1e3);
    if warm {
        let started = Instant::now();
        let mut slices = 0u32;
        let mut longest = Duration::ZERO;
        loop {
            let slice = Instant::now();
            let progress = session.warm_calc(Duration::from_millis(10));
            if slice.elapsed() > Duration::from_millis(14) {
                println!("slow slice {:?} at {progress:?}", slice.elapsed());
            }
            longest = longest.max(slice.elapsed());
            slices += 1;
            if progress == WarmProgress::Ready {
                break;
            }
        }
        println!(
            "warm_ms={:.1} slices={slices} longest_slice_ms={:.1}",
            started.elapsed().as_secs_f64() * 1e3,
            longest.as_secs_f64() * 1e3
        );
    }
    let mut times = Vec::new();
    for i in 0..commits {
        let row = 1 + (i * 37) % 1000;
        let t = Instant::now();
        session
            .apply_raw(
                "setCellInput",
                serde_json::json!({"sheet": sheet, "row": row, "col": col, "text": format!("{}", 5000 + i)}),
            )
            .expect("commit");
        times.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let first = times[0];
    let mut rest = times[1..].to_vec();
    rest.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    println!(
        "first_ms={first:.1} later_median_ms={:.2} later_p95_ms={:.2}",
        rest[rest.len() / 2],
        rest[rest.len() * 95 / 100]
    );
}
