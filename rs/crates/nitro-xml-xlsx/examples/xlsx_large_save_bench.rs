// SPDX-License-Identifier: MIT
//! Save after an edit on a very large workbook: time, and how far memory grows while saving.
//!
//!   xlsx_large_save_bench <file.xlsx> [out.xlsx]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use nitro_xml_xlsx::editor::EditorSession;

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        PEAK.fetch_max(LIVE.fetch_add(l.size(), Relaxed) + l.size(), Relaxed);
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        // Worst case of a growing block: the old and the new copy live together.
        PEAK.fetch_max(LIVE.load(Relaxed) + n, Relaxed);
        LIVE.fetch_add(n, Relaxed);
        LIVE.fetch_sub(l.size(), Relaxed);
        System.realloc(p, l, n)
    }
}

#[global_allocator]
static A: Counting = Counting;

fn mib(n: usize) -> usize {
    n >> 20
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let bytes = std::fs::read(&args[1]).expect("read");
    let t = Instant::now();
    let mut session = EditorSession::open(&bytes).expect("open");
    println!(
        "open {:.0} ms, live {} MiB, peak {} MiB",
        t.elapsed().as_secs_f64() * 1e3,
        mib(LIVE.load(Relaxed)),
        mib(PEAK.load(Relaxed))
    );
    for i in 0..12u32 {
        session
            .apply_raw(
                "setCellInput",
                serde_json::json!({"sheet": 0, "row": 40 + i, "col": 4, "text": format!("{i}")}),
            )
            .expect("edit");
    }
    let mut out = Vec::new();
    for _ in 0..3 {
        drop(std::mem::take(&mut out));
        let before = LIVE.load(Relaxed);
        PEAK.store(before, Relaxed);
        let t = Instant::now();
        out = session.save_settled(&bytes).expect("save");
        println!(
            "save {:.0} ms, {} bytes, live before {} MiB, grew by {} MiB",
            t.elapsed().as_secs_f64() * 1e3,
            out.len(),
            mib(before),
            mib(PEAK.load(Relaxed) - before)
        );
    }
    if let Some(path) = args.get(2) {
        std::fs::write(path, &out).expect("write");
    }
}
