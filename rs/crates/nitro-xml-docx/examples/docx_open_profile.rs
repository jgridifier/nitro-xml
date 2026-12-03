// SPDX-License-Identifier: MIT
//! Phase timings for opening a docx the way the viewer does (#623 M1 profile).
//!
//! `docx_open_profile <file.docx>`
//!
//! Drives `PrintSession` exactly like the WASM `process_frame` loop (one `tick_measure` per
//! frame), answering canvas probes with a deterministic synthetic width so the numbers are
//! Rust-side only (no browser round trip). Prints, for the first-view open and the full-body
//! open: open ms, ms to first paintable page, ms to complete, measure rounds and probes.
//! Also times the open phases (zip, inflate, DOM parse, streaming inflate). Pass `--no-full-layout`
//! to skip driving layout of the full body (it is quadratic today and never ends on XL).

use std::env;
use std::fs;
use std::process;
use std::time::Instant;

use nitro_xml_docx::{PrintSession, PrintStringIntern, FIRST_VIEW_BLOCK_CAP};
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::xml::parse_xml_str;
use nitro_xml_render::MeasureBatch;

#[derive(Default)]
struct Strings(Vec<String>);

impl PrintStringIntern for Strings {
    fn intern(&mut self, s: &str) -> u32 {
        if let Some(i) = self.0.iter().position(|x| x == s) {
            return i as u32;
        }
        self.0.push(s.to_owned());
        (self.0.len() - 1) as u32
    }
}

struct Run {
    open_ms: f64,
    first_page_ms: f64,
    complete_ms: f64,
    rounds: usize,
    probes: usize,
    pages: usize,
    frames: usize,
}

fn drive(mut session: PrintSession, open_ms: f64) -> Run {
    let mut strings = Strings::default();
    let mut measures = MeasureBatch::new();
    let start = Instant::now();
    let (mut rounds, mut probes, mut frames) = (0, 0, 0);
    let mut first_page_ms = f64::NAN;
    while !session.layout_complete() {
        frames += 1;
        session.tick_measure(&mut measures, &mut strings);
        if first_page_ms.is_nan() && session.layout_ready {
            first_page_ms = start.elapsed().as_secs_f64() * 1e3;
        }
        if !measures.is_empty() {
            let (fonts, sizes, texts) = measures.take_requests();
            rounds += 1;
            probes += fonts.len();
            let widths: Vec<f64> = sizes
                .iter()
                .zip(&texts)
                .map(|(&size, &t)| {
                    if size == -1.0 {
                        18.0
                    } else if size == -2.0 {
                        14.0
                    } else {
                        strings.0[t as usize].chars().count() as f64 * size as f64 * 0.5
                    }
                })
                .collect();
            measures.set_results(&widths).expect("widths");
        }
        assert!(frames < 1_000_000, "layout did not finish");
    }
    Run {
        open_ms,
        first_page_ms,
        complete_ms: start.elapsed().as_secs_f64() * 1e3,
        rounds,
        probes,
        pages: session.result.pages.len(),
        frames,
    }
}

fn report(label: &str, r: &Run) {
    println!(
        "{label:<11} open={:>8.1}ms first_page={:>8.1}ms complete={:>8.1}ms rounds={} probes={} frames={} pages={}",
        r.open_ms, r.first_page_ms, r.complete_ms, r.rounds, r.probes, r.frames, r.pages
    );
}

fn main() {
    let path = env::args().nth(1).unwrap_or_else(|| {
        eprintln!("usage: docx_open_profile <file.docx>");
        process::exit(1);
    });
    let bytes = fs::read(&path).unwrap_or_else(|e| {
        eprintln!("read {path}: {e}");
        process::exit(1);
    });
    phases(&bytes);
    let t = Instant::now();
    let first =
        PrintSession::open_first_view(&bytes, 1, Some(FIRST_VIEW_BLOCK_CAP)).expect("first");
    let first_open = t.elapsed().as_secs_f64() * 1e3;
    println!(
        "{path}: {} bytes, first view blocks={}",
        bytes.len(),
        first.blocks_parsed
    );
    report("first-view", &drive(first, first_open));
    let t = Instant::now();
    let full = PrintSession::open(&bytes).expect("full");
    let full_open = t.elapsed().as_secs_f64() * 1e3;
    println!(
        "full body blocks={} open={full_open:.1}ms",
        full.blocks_parsed
    );
    if env::args().any(|a| a == "--no-full-layout") {
        return;
    }
    report("full", &drive(full, full_open));
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// Time the O(document) steps `open_first_view` pays before it looks at a single block.
fn phases(bytes: &[u8]) {
    let t = Instant::now();
    let mut pkg = Package::open(bytes).expect("zip");
    println!("phase zip_open        {:>8.1} ms", ms(t));
    let t = Instant::now();
    let mut streamed = 0usize;
    pkg.stream_part("word/document.xml", |c| {
        streamed += c.len();
        true
    })
    .expect("stream")
    .expect("document.xml");
    println!(
        "phase inflate_stream  {:>8.1} ms ({streamed} bytes, discarded)",
        ms(t)
    );
    let t = Instant::now();
    let mut head = 0usize;
    pkg.stream_part("word/document.xml", |c| {
        head += c.len();
        head < 256 * 1024
    })
    .expect("stream")
    .expect("document.xml");
    println!(
        "phase inflate_head    {:>8.1} ms (first {head} bytes, stopped early)",
        ms(t)
    );
    let t = Instant::now();
    let xml = pkg
        .take_text("word/document.xml")
        .expect("text")
        .expect("document.xml");
    println!(
        "phase take_text       {:>8.1} ms ({} bytes)",
        ms(t),
        xml.len()
    );
    let t = Instant::now();
    let doc = parse_xml_str(&xml).expect("xml");
    println!("phase parse_xml_str   {:>8.1} ms", ms(t));
    drop(doc);
}
