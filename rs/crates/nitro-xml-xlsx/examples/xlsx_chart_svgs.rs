// SPDX-License-Identifier: MIT
//! The SVG of every chart of a workbook, as the viewer draws it: compare two builds, or read a chart's geometry.
//!
//! ```text
//! xlsx_chart_svgs <out-dir> <book.xlsx>...
//! ```
//!
//! Writes `<book>-sheet<i>-<n>.svg` (1-based) per chart.
use nitro_xml_xlsx::editor::EditorSession;
use nitro_xml_xlsx::GridPaintViewport;

fn main() {
    let mut args = std::env::args().skip(1);
    let out = std::path::PathBuf::from(args.next().expect("out dir"));
    std::fs::create_dir_all(&out).expect("create the out dir");
    for file in args {
        let bytes = std::fs::read(&file).expect("read the workbook");
        let session = match EditorSession::open(&bytes) {
            Ok(session) => session,
            Err(e) => {
                eprintln!("{file}: {e}");
                continue;
            }
        };
        let stem = std::path::Path::new(&file)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let host = session.host();
        let all: Vec<Option<_>> = host.sheets.iter().cloned().map(Some).collect();
        for (i, sheet) in host.sheets.iter().enumerate() {
            let mut strings: Vec<String> = Vec::new();
            let mut intern = |t: &str| -> u32 {
                strings.push(t.to_owned());
                strings.len() as u32
            };
            nitro_xml_xlsx::render::paint_grid_frame_vec(
                &mut intern,
                &host.workbook,
                sheet,
                i,
                &all,
                &GridPaintViewport {
                    scroll_x: 0,
                    scroll_y: 0,
                    width: 6000,
                    height: 6000,
                    frozen_rows: 0,
                    frozen_cols: 0,
                    zoom_pct: None,
                    gridlines: None,
                    headings: None,
                    hide_pivots: false,
                },
            );
            let charts = strings
                .iter()
                .filter(|s| s.starts_with("<svg") && s.contains("role=\"img\""));
            for (n, svg) in charts.enumerate() {
                let name = format!("{stem}-sheet{}-{}.svg", i + 1, n + 1);
                std::fs::write(out.join(name), svg).expect("write the chart");
            }
        }
    }
}
