// SPDX-License-Identifier: MIT
//! A chart sheet (`xl/chartsheets/sheetN.xml`) shows its chart, refuses cell edits, and is saved
//! untouched.
use nitro_xml_opc::opc::Package;
use nitro_xml_xlsx::editor::EditorSession;
use nitro_xml_xlsx::model::DrawingObject;
use nitro_xml_xlsx::{load_workbook, parse_all_worksheets};
use serde_json::json;

fn fixture() -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../../fixtures/real/xlsx/poi-WithChartSheet.xlsx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("fixture")
}

fn chart_sheet_index(wb: &nitro_xml_xlsx::model::WorkbookSlice) -> usize {
    wb.sheets
        .iter()
        .position(|s| s.name == "Chart2")
        .expect("Chart2 is the chart sheet")
}

#[test]
fn chart_sheet_paints_its_chart_and_no_grid() {
    // Catches: a chart sheet becoming an empty stub grid, so its chart is never drawn (#889).
    let bytes = fixture();
    let wb = load_workbook(&bytes).expect("load");
    let at = chart_sheet_index(&wb);
    let sheets = parse_all_worksheets(&bytes, &wb).expect("sheets");
    let sheet = sheets[at].as_ref().expect("sheet");
    assert!(
        matches!(sheet.drawings.first(), Some(DrawingObject::Chart { .. })),
        "the chart sheet carries the chart its drawing points at"
    );
    let mut strings: Vec<String> = Vec::new();
    let mut intern = |s: &str| -> u32 {
        strings.push(s.to_owned());
        strings.len() as u32
    };
    let viewport = nitro_xml_xlsx::GridPaintViewport {
        scroll_x: 0,
        scroll_y: 0,
        width: 900,
        height: 600,
        frozen_rows: 0,
        frozen_cols: 0,
        zoom_pct: None,
        gridlines: None,
        headings: None,
        hide_pivots: false,
    };
    let cmds = nitro_xml_xlsx::render::paint_grid_frame_vec(
        &mut intern,
        &wb,
        sheet,
        at,
        &sheets,
        &viewport,
    );
    assert!(!cmds.is_empty());
    assert!(
        strings.iter().any(|s| s.starts_with("<svg")),
        "the frame holds the chart's SVG"
    );
    assert!(
        !strings.iter().any(|s| s.contains("xg-hd")),
        "a chart sheet paints no row or column headers"
    );
}

#[test]
fn chart_sheet_refuses_cell_edits_and_saves_its_parts_verbatim() {
    // Catches: a cell edit landing on a chart sheet's invisible grid, and a save rewriting its parts.
    let bytes = fixture();
    let wb = load_workbook(&bytes).expect("load");
    let at = chart_sheet_index(&wb) as u32;
    let mut s = EditorSession::open(&bytes).expect("open");
    let err = s
        .apply_raw(
            "setCellInput",
            json!({ "sheet": at, "row": 0, "col": 0, "text": "x" }),
        )
        .expect_err("a chart sheet has no cells");
    assert!(err.to_string().contains("chart_sheet_no_cells"), "{err}");
    // Edit a real worksheet, so the save rewrites parts, and the chart sheet's must still match.
    s.apply_raw(
        "setCellInput",
        json!({ "sheet": 0, "row": 0, "col": 0, "text": "edited" }),
    )
    .expect("worksheet edit");
    let saved = s.save(&bytes).expect("save");
    let mut before = Package::open(&bytes).expect("orig");
    let mut after = Package::open(&saved).expect("saved");
    for part in [
        "xl/chartsheets/sheet1.xml",
        "xl/chartsheets/_rels/sheet1.xml.rels",
        "xl/drawings/drawing1.xml",
        "xl/charts/chart1.xml",
    ] {
        assert_eq!(
            before.read(part).expect("read").expect("in original"),
            after.read(part).expect("read").expect("in saved"),
            "{part} is carried byte for byte"
        );
    }
}
