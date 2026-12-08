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

#[test]
fn undo_of_a_chart_sheet_delete_brings_its_chart_back() {
    // Catches: undo rebuilding a deleted chart sheet with empty drawings, so it paints "chart (not shown)" (#1118).
    use nitro_xml_xlsx::editor::SelectionTarget;
    let bytes = fixture();
    let wb = load_workbook(&bytes).expect("load");
    let at = chart_sheet_index(&wb);
    let mut s = EditorSession::open(&bytes).expect("open");
    let before = s.host().sheets[at].clone();
    assert!(
        matches!(before.drawings.first(), Some(DrawingObject::Chart { .. })),
        "the open session holds the chart"
    );
    let mut want = Package::open(&bytes).expect("orig");
    let parts = [
        "xl/chartsheets/sheet1.xml",
        "xl/chartsheets/_rels/sheet1.xml.rels",
        "xl/drawings/drawing1.xml",
        "xl/charts/chart1.xml",
    ];
    let undo = |s: &mut EditorSession| {
        s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
            .expect("undo");
    };
    let redo = |s: &mut EditorSession| {
        s.dispatch_chrome("edit.redo", &SelectionTarget::cell(0, 0, 0))
            .expect("redo");
    };
    s.apply_raw("deleteSheet", json!({ "index": at }))
        .expect("delete");
    undo(&mut s);
    assert_eq!(s.host().sheets[at].drawings, before.drawings, "undo");
    redo(&mut s);
    assert!(
        s.host().sheets.iter().all(|x| x.name != "Chart2"),
        "redo deletes again"
    );
    undo(&mut s);
    assert_eq!(s.host().sheets[at].drawings, before.drawings, "redo+undo");
    let saved = s.save(&bytes).expect("save");
    let mut after = Package::open(&saved).expect("pkg");
    for p in parts {
        assert_eq!(
            want.read(p).expect("read").expect("want"),
            after.read(p).expect("read").expect("got"),
            "{p} is carried byte for byte"
        );
    }
}
