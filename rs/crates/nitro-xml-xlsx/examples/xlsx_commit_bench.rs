// SPDX-License-Identifier: MIT
//! Commit latency of the live xlsx editor path: the first cell commit (builds the calc engine) and
//! later ones (incremental recalculation), on any workbook with formulas.
//!
//!   xlsx_commit_bench <workbook.xlsx> [commits=20] [sheet=0] [col=4] [warm=1]
//!
//! Each commit types a number into a cell in column `col` (default E, which the generated
//! workbooks' formulas read), spread over the first 1000 rows. With `warm=1` the calculation
//! engine is built in 10 ms slices after open, as the browser's idle ticks do, before the commits.

use std::alloc::{GlobalAlloc, Layout, System};
use std::env;
use std::fs;
use std::time::{Duration, Instant};

use nitro_xml_xlsx::editor::{EditorSession, WarmProgress};

/// Live heap bytes, so the memory the engine holds can be read off between phases.
struct Counting;
static LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static PEAK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now =
            LIVE.fetch_add(layout.size(), std::sync::atomic::Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(now, std::sync::atomic::Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), std::sync::atomic::Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        let now = LIVE.fetch_add(new, std::sync::atomic::Ordering::Relaxed) + new;
        PEAK.fetch_max(now, std::sync::atomic::Ordering::Relaxed);
        LIVE.fetch_sub(layout.size(), std::sync::atomic::Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new) }
    }
}
#[global_allocator]
static ALLOC: Counting = Counting;
fn live_mib() -> f64 {
    LIVE.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1048576.0
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let bytes = fs::read(&args[1]).expect("read workbook");
    let commits: u32 = args.get(2).map_or(20, |s| s.parse().expect("commits"));
    let sheet: u32 = args.get(3).map_or(0, |s| s.parse().expect("sheet"));
    let col: u32 = args.get(4).map_or(4, |s| s.parse().expect("col"));
    let warm = args.get(5).is_none_or(|s| s != "0");
    // warm=2: three commits are made after the first slices, while the engine is still building.
    let early = args.get(5).is_some_and(|s| s == "2");
    let opened = Instant::now();
    let mut session = EditorSession::open(&bytes).expect("open");
    println!("open_ms={:.1}", opened.elapsed().as_secs_f64() * 1e3);
    drop(bytes);
    println!("heap_after_open_mib={:.1}", live_mib());
    if warm {
        let started = Instant::now();
        let mut slices = 0u32;
        let mut last_pct = 255u8;
        let mut longest = Duration::ZERO;
        if early {
            for _ in 0..3 {
                session.warm_calc(Duration::from_millis(10));
            }
            for i in 0..3u32 {
                let t = Instant::now();
                session
                    .apply_raw(
                        "setCellInput",
                        serde_json::json!({"sheet": sheet, "row": 10 + i, "col": col, "text": format!("{}", 7000 + i)}),
                    )
                    .expect("early commit");
                println!("early_commit_ms={:.1}", t.elapsed().as_secs_f64() * 1e3);
            }
        }
        loop {
            let slice = Instant::now();
            let progress = session.warm_calc(Duration::from_millis(10));
            if slice.elapsed() > Duration::from_millis(25) {
                println!("slow slice {:?} at {progress:?}", slice.elapsed());
            }
            longest = longest.max(slice.elapsed());
            if let WarmProgress::Working(pct) = progress {
                if [20, 40, 59, 61, 80, 95].contains(&pct) && pct != last_pct {
                    println!("heap_at_{pct}pct_mib={:.1}", live_mib());
                }
                last_pct = pct;
            }
            slices += 1;
            if !matches!(progress, WarmProgress::Working(_)) {
                println!(
                    "build ended with {progress:?} after {:.0} ms",
                    started.elapsed().as_secs_f64() * 1e3
                );
                break;
            }
        }
        println!(
            "warm_ms={:.1} slices={slices} longest_slice_ms={:.1}",
            started.elapsed().as_secs_f64() * 1e3,
            longest.as_secs_f64() * 1e3
        );
    }
    println!("heap_after_warm_mib={:.1}", live_mib());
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
    println!(
        "heap_after_commits_mib={:.1} peak_mib={:.1}",
        live_mib(),
        PEAK.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1048576.0
    );
    let first = times[0];
    let mut rest = times[1..].to_vec();
    rest.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    println!(
        "first_ms={first:.1} later_median_ms={:.2} later_p95_ms={:.2}",
        rest[rest.len() / 2],
        rest[rest.len() * 95 / 100]
    );
}
