// SPDX-License-Identifier: MIT
//! The SVG of every chart of a deck, as the viewer draws it: compare two builds, or read a chart's geometry.
//!
//! ```text
//! pptx_chart_svgs <out-dir> <deck.pptx>...
//! ```
//!
//! Writes `<deck>-s<slide>-<n>.svg` (1-based) per chart.
use nitro_xml_pptx::render::{
    paint_slide_frame, SlidePaintViewport, SpAutofitPaintState, StringIntern,
};
use nitro_xml_pptx::Presentation;
use nitro_xml_render::measure::{MeasureBatch, OutlineBatch};
use nitro_xml_render::{CommandBuffer, LayoutReadBatch};

#[derive(Default)]
struct Charts(Vec<String>);

impl StringIntern for Charts {
    fn intern(&mut self, s: &str) -> u32 {
        self.0.push(s.to_owned());
        self.0.len() as u32
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = std::path::PathBuf::from(args.next().expect("out dir"));
    std::fs::create_dir_all(&out).expect("create the out dir");
    for file in args {
        let bytes = std::fs::read(&file).expect("read the deck");
        let mut deck = match Presentation::open(&bytes) {
            Ok(deck) => deck,
            Err(e) => {
                eprintln!("{file}: {e}");
                continue;
            }
        };
        let stem = std::path::Path::new(&file)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        for slide in 0..deck.slide_count() {
            let mut strings = Charts::default();
            let painted = paint_slide_frame(
                &mut CommandBuffer::new(),
                &mut strings,
                &mut MeasureBatch::default(),
                &mut OutlineBatch::default(),
                &mut LayoutReadBatch::default(),
                &mut deck,
                &mut SpAutofitPaintState::default(),
                &SlidePaintViewport {
                    slide_index: slide,
                    viewport_w: 1280,
                    viewport_h: 720,
                    ..SlidePaintViewport::default()
                },
            );
            if let Err(e) = painted {
                eprintln!("{file} slide {}: {e}", slide + 1);
            }
            let charts = strings.0.iter().filter(|s| {
                s.contains("pptxv-chart-svg")
                    || (s.starts_with("<svg") && s.contains("role=\"img\""))
            });
            for (n, svg) in charts.enumerate() {
                let name = format!("{stem}-s{}-{}.svg", slide + 1, n + 1);
                std::fs::write(out.join(name), svg).expect("write the chart");
            }
        }
    }
}
