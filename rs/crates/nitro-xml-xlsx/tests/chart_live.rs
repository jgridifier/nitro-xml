// SPDX-License-Identifier: MIT
//! Charts follow the cells they reference once the workbook is edited, and save writes a matching cache.
use nitro_xml_opc::opc::Package;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use serde_json::json;

fn fixture(rel: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../../fixtures/{rel}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap_or_else(|e| panic!("fixture {rel}: {e}"))
}

/// Excel's own file: "Sales by region" on sheet `Second` (1), cached, data on the same sheet (B2:B5, C2:C5).
const EXCEL: &str = "upstream/xlsx/2ad922a2a025_excel-features.xlsx";
/// openpyxl's: three charts on sheet `Table` (1) with no cache.
const OPENPYXL: &str = "upstream/xlsx/2f38830758e8_openpyxl-features.xlsx";
/// A scatter chart on sheet `Formula` (0) over `Table` (1), cached with number format `0.00"°"`.
const CROSS: &str = "real/xlsx/poi-DataTableCities.xlsx";

fn set(s: &mut EditorSession, sheet: u32, row: u32, col: u32, text: &str) {
    s.apply_raw(
        "setCellInput",
        json!({ "sheet": sheet, "row": row, "col": col, "text": text }),
    )
    .expect("edit");
}

fn undo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .expect("undo");
}

/// The SVG of every chart drawn on `sheet`, as the viewer paints it from the session's cells.
fn svgs(s: &EditorSession, sheet: usize) -> Vec<String> {
    let host = s.host();
    let mut workbook = host.workbook.clone();
    workbook.charts_follow_cells = host.cells_edited();
    let all: Vec<Option<_>> = host.sheets.iter().cloned().map(Some).collect();
    let mut strings: Vec<String> = Vec::new();
    let mut intern = |t: &str| -> u32 {
        strings.push(t.to_owned());
        strings.len() as u32
    };
    let viewport = nitro_xml_xlsx::GridPaintViewport {
        scroll_x: 0,
        scroll_y: 0,
        width: 1400,
        height: 900,
        frozen_rows: 0,
        frozen_cols: 0,
        zoom_pct: None,
        gridlines: None,
        headings: None,
        hide_pivots: false,
    };
    nitro_xml_xlsx::render::paint_grid_frame_vec(
        &mut intern,
        &workbook,
        &all[sheet].clone().expect("sheet"),
        sheet,
        &all,
        &viewport,
    );
    strings.retain(|t| t.starts_with("<svg"));
    strings
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut p = Package::open(bytes).expect("open");
    String::from_utf8(p.read(name).expect("read").expect("part")).expect("utf8")
}

#[test]
fn an_edited_cell_redraws_its_chart_and_undo_brings_the_old_one_back() {
    // Catches: a chart that keeps its cached values after a referenced cell is typed, and one that does
    // not return to them on undo.
    let mut s = EditorSession::open(&fixture(EXCEL)).expect("open");
    let before = svgs(&s, 1);
    assert_eq!(before.len(), 1);
    set(&mut s, 1, 1, 1, "900");
    let edited = svgs(&s, 1);
    assert_ne!(edited, before, "B2 feeds the chart");
    undo(&mut s);
    assert_eq!(svgs(&s, 1), before);
    // An edit that no series reads leaves the drawn chart as it was.
    set(&mut s, 1, 8, 8, "unrelated");
    assert_eq!(svgs(&s, 1), before, "I9 feeds no chart");
}

#[test]
fn a_chart_on_another_sheet_follows_the_edited_source_sheet() {
    // Catches: a cross-sheet chart staying on its cache after the sheet it reads is edited.
    let mut s = EditorSession::open(&fixture(CROSS)).expect("open");
    let before = svgs(&s, 0);
    assert_eq!(before.len(), 1);
    // Table!E3 is the first x value of the first series.
    set(&mut s, 1, 2, 4, "-170");
    assert_ne!(svgs(&s, 0), before);
    undo(&mut s);
    assert_eq!(svgs(&s, 0), before);
}

#[test]
fn save_writes_the_cells_as_the_cache_and_leaves_the_rest_of_the_part_alone() {
    // Catches: a saved chart whose cache still holds the old values, a blank cell saved as a point, a lost
    // ptCount, and the rest of the chart part being rewritten.
    let bytes = fixture(EXCEL);
    let mut s = EditorSession::open(&bytes).expect("open");
    set(&mut s, 1, 2, 1, "130.5"); // B3
    set(&mut s, 1, 3, 2, ""); // C4 cleared
    let saved = s.save(&bytes).expect("save");
    let after = part(&saved, "xl/charts/chart1.xml");
    let before = part(&bytes, "xl/charts/chart1.xml");
    let vals = "<c:f>Second!$B$2:$B$5</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val=\"4\"/><c:pt idx=\"0\"><c:v>100</c:v></c:pt><c:pt idx=\"1\"><c:v>130.5</c:v></c:pt><c:pt idx=\"2\"><c:v>150</c:v></c:pt><c:pt idx=\"3\"><c:v>175</c:v></c:pt></c:numCache>";
    let costs = "<c:f>Second!$C$2:$C$5</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val=\"4\"/><c:pt idx=\"0\"><c:v>60</c:v></c:pt><c:pt idx=\"1\"><c:v>70</c:v></c:pt><c:pt idx=\"3\"><c:v>90</c:v></c:pt></c:numCache>";
    assert!(after.contains(vals), "{after}");
    assert!(after.contains(costs), "{after}");
    // Every other byte is as it was: swapping the two caches back gives the original part.
    let restored = after
        .replace(vals, "<c:f>Second!$B$2:$B$5</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val=\"4\"/><c:pt idx=\"0\"><c:v>100</c:v></c:pt><c:pt idx=\"1\"><c:v>125</c:v></c:pt><c:pt idx=\"2\"><c:v>150</c:v></c:pt><c:pt idx=\"3\"><c:v>175</c:v></c:pt></c:numCache>")
        .replace(costs, "<c:f>Second!$C$2:$C$5</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val=\"4\"/><c:pt idx=\"0\"><c:v>60</c:v></c:pt><c:pt idx=\"1\"><c:v>70</c:v></c:pt><c:pt idx=\"2\"><c:v>80</c:v></c:pt><c:pt idx=\"3\"><c:v>90</c:v></c:pt></c:numCache>");
    assert_eq!(restored, before);
}

#[test]
fn save_keeps_the_number_format_of_the_cells_in_the_cache() {
    // Catches: the cache's formatCode dropped or replaced by General when the source cells have a format.
    let bytes = fixture(CROSS);
    let mut s = EditorSession::open(&bytes).expect("open");
    set(&mut s, 1, 2, 4, "-170"); // Table!E3, the first x value
    let saved = s.save(&bytes).expect("save");
    let after = part(&saved, "xl/charts/chart1.xml");
    assert!(
        after.contains("<c:f>Table!$E$3:$E$14</c:f><c:numCache><c:formatCode>0.00\"°\"</c:formatCode><c:ptCount val=\"12\"/><c:pt idx=\"0\"><c:v>-170</c:v></c:pt>"),
        "{after}"
    );
}

#[test]
fn a_chart_whose_cache_already_matches_is_saved_byte_for_byte() {
    // Catches: a save that rewrites every chart part (and its formatting) after an edit that no series reads.
    let bytes = fixture(EXCEL);
    let mut s = EditorSession::open(&bytes).expect("open");
    set(&mut s, 0, 0, 0, "edited");
    let saved = s.save(&bytes).expect("save");
    assert_eq!(
        part(&saved, "xl/charts/chart1.xml"),
        part(&bytes, "xl/charts/chart1.xml")
    );
    // And an untouched workbook is saved as the original bytes.
    let clean = EditorSession::open(&bytes).expect("open");
    assert_eq!(clean.save(&bytes).expect("save"), bytes);
}

#[test]
fn a_chart_without_a_cache_gets_one_once_a_value_is_edited_and_stays_bare_before() {
    // Catches: openpyxl's cache-less chart staying bare in a saved file after edits, and text categories
    // saved as a numCache.
    let bytes = fixture(OPENPYXL);
    let mut s = EditorSession::open(&bytes).expect("open");
    assert!(!part(&s.save(&bytes).expect("save"), "xl/charts/chart1.xml").contains("Cache"));
    set(&mut s, 1, 1, 1, "11"); // Table!B2
    let saved = s.save(&bytes).expect("save");
    let chart = part(&saved, "xl/charts/chart1.xml");
    assert!(
        chart.contains("<f>'Table'!$B$2:$B$4</f><numCache><formatCode>General</formatCode><ptCount val=\"3\"/><pt idx=\"0\"><v>11</v></pt><pt idx=\"1\"><v>7</v></pt><pt idx=\"2\"><v>4</v></pt></numCache>"),
        "{chart}"
    );
    // The categories are text cells under a numRef: Excel saves those as a strRef.
    assert!(
        chart.contains("<cat><strRef><f>'Table'!$A$2:$A$4</f><strCache><ptCount val=\"3\"/><pt idx=\"0\"><v>North</v></pt>"),
        "{chart}"
    );
    assert!(chart.contains("</strCache></strRef></cat>"), "{chart}");
}

/// Excel's: a bar chart on `County Ranking` (0) whose title is the strRef `'County Ranking'!$B$7`, cached.
const TITLED: &str = "real/xlsx/poi-dataValidationTableRange.xlsx";
const OLD_TITLE: &str = "Ranking of Washington Counties on Days per Patient (ALOS) in 2015";

#[test]
fn a_title_reference_follows_its_edited_cell_and_save_writes_its_cache() {
    // Catches: a chart title that keeps its cached text after the cell it names is typed, and a saved
    // title cache left stale (or the rest of the part rewritten).
    let bytes = fixture(TITLED);
    let mut s = EditorSession::open(&bytes).expect("open");
    assert!(svgs(&s, 0)[0].contains(OLD_TITLE));
    set(&mut s, 0, 6, 1, "Renamed &amp; new");
    let drawn = &svgs(&s, 0)[0];
    assert!(drawn.contains("Renamed &amp;amp; new") && !drawn.contains(OLD_TITLE));
    let saved = s.save(&bytes).expect("save");
    let after = part(&saved, "xl/charts/chart1.xml");
    let before = part(&bytes, "xl/charts/chart1.xml");
    let old = format!("<c:v>{OLD_TITLE}</c:v>");
    assert!(before.contains(&old));
    assert_eq!(
        after,
        before.replace(&old, "<c:v>Renamed &amp;amp; new</c:v>")
    );
}

#[test]
fn a_title_cache_that_matches_its_cell_is_saved_byte_for_byte() {
    // Catches: a title cache rewritten (formatting lost) after an edit that leaves its cell alone.
    let bytes = fixture(TITLED);
    let mut s = EditorSession::open(&bytes).expect("open");
    set(&mut s, 0, 0, 0, "edited");
    let saved = s.save(&bytes).expect("save");
    assert_eq!(
        part(&saved, "xl/charts/chart1.xml"),
        part(&bytes, "xl/charts/chart1.xml")
    );
}
