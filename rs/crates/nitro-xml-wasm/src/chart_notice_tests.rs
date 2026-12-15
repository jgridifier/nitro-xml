// SPDX-License-Identifier: MIT
//! A combo chart opens in every host with a notice naming what the painter leaves out.
#![cfg(test)]

use std::io::{Cursor, Read, Write};

use crate::handle::Handle;

fn fixture(path: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../../../{path}", env!("CARGO_MANIFEST_DIR"))).expect("fixture")
}

fn read_part(bytes: &[u8], part: &str) -> Vec<u8> {
    let mut ar = zip::ZipArchive::new(Cursor::new(bytes.to_vec())).expect("zip");
    let mut e = ar.by_name(part).expect("part");
    let mut b = Vec::new();
    e.read_to_end(&mut b).expect("read");
    b
}

/// The package with `part` replaced by `replacement`.
fn swap_part(bytes: &[u8], part: &str, replacement: &[u8]) -> Vec<u8> {
    let mut ar = zip::ZipArchive::new(Cursor::new(bytes.to_vec())).expect("zip");
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for i in 0..ar.len() {
        let mut e = ar.by_index(i).expect("entry");
        let name = e.name().expect("name").into_owned();
        let mut b = Vec::new();
        e.read_to_end(&mut b).expect("read");
        out.start_file(&name, opts).expect("start");
        out.write_all(if name == part { replacement } else { &b })
            .expect("write");
    }
    out.finish().expect("finish").into_inner()
}

/// Open `bytes` and return the unsupported-content notices about plot groups left out.
fn chart_notices(bytes: Vec<u8>, name: &str) -> Vec<String> {
    chart_notices_containing(bytes, name, "only the first plot group")
}

/// Open `bytes` and return the unsupported-content notices whose message contains `needle`.
fn chart_notices_containing(bytes: Vec<u8>, name: &str, needle: &str) -> Vec<String> {
    let mut h = Handle::new(bytes);
    h.open_document(name).expect("open");
    // Stand in for the loader's text measuring so the docx layout can finish and paint its pages.
    for _ in 0..200 {
        h.prepare_frame();
        if !h.measures.is_empty() {
            let (fonts, _, _) = h.measures.take_requests();
            h.measures
                .set_results(&vec![10.0; fonts.len()])
                .expect("widths");
        }
    }
    h.shell
        .diagnostics
        .unsupported
        .iter()
        .filter(|i| i.message.contains(needle))
        .map(|i| format!("{}|{}", i.part.as_deref().unwrap_or(""), i.message))
        .collect()
}

const COMBO_SRC: &str = "fixtures/real/pptx/python-pptx-cht-series.pptx";

fn combo_chart() -> Vec<u8> {
    read_part(&fixture(COMBO_SRC), "ppt/charts/chart2.xml")
}

#[test]
fn pptx_combo_chart_names_the_dropped_line_group() {
    // Catches: the line half of a bar+line combo vanishing from the pptx slide with no notice.
    for (path, combo_part) in [
        (COMBO_SRC, "ppt/charts/chart2.xml"),
        (
            "fixtures/upstream/pptx/098b900e8f10_chart-gallery.pptx",
            "ppt/charts/chart15.xml",
        ),
    ] {
        let bytes = fixture(path);
        // The combo sits on a later slide; put it on slide 1, the one painted at open.
        let combo = read_part(&bytes, combo_part);
        let on_first = swap_part(&bytes, "ppt/charts/chart1.xml", &combo);
        let notices = chart_notices(on_first, "x.pptx");
        assert_eq!(notices.len(), 1, "{path}: {notices:?}");
        assert!(
            notices[0].starts_with("ppt/charts/chart1.xml|Chart ppt/charts/chart1.xml: ")
                && notices[0].contains("lineChart"),
            "{path}: {notices:?}"
        );
    }
}

#[test]
fn pptx_single_group_chart_has_no_notice() {
    // Catches: a notice raised for charts whose every group is drawn.
    let notices = chart_notices(fixture(COMBO_SRC), "x.pptx");
    assert!(notices.is_empty(), "{notices:?}");
}

#[test]
fn xlsx_combo_chart_names_the_dropped_line_group() {
    // Catches: the line half of a bar+line combo vanishing from the sheet with no notice.
    let src = "fixtures/real/xlsx/poi-DataTableCities.xlsx";
    let bytes = fixture(src);
    let single = chart_notices(bytes.clone(), "x.xlsx");
    assert!(
        single.is_empty(),
        "scatter has both axes on its one group: {single:?}"
    );
    let combo = swap_part(&bytes, "xl/charts/chart1.xml", &combo_chart());
    let notices = chart_notices(combo, "x.xlsx");
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].starts_with("xl/charts/chart1.xml|") && notices[0].contains("lineChart"),
        "{notices:?}"
    );
}

#[test]
fn docx_combo_chart_names_the_dropped_line_group() {
    // Catches: the line half of a bar+line combo vanishing from Print Layout with no notice.
    let src = "fixtures/real/docx/poi-61745.docx";
    let bytes = fixture(src);
    let single = chart_notices(bytes.clone(), "x.docx");
    assert!(single.is_empty(), "{single:?}");
    let once = swap_part(&bytes, "word/charts/chart1.xml", &combo_chart());
    let combo = swap_part(&once, "word/charts/chart2.xml", &combo_chart());
    let notices = chart_notices(combo, "x.docx");
    assert!(!notices.is_empty(), "no notice for the combo chart");
    assert!(
        notices.iter().all(|n| n.contains("lineChart")),
        "{notices:?}"
    );
}

#[test]
fn pptx_trendline_chart_names_the_trendline_and_plain_chart_has_none() {
    // Catches: a trendline the parser drops from the slide chart without a notice, or an
    // unmodelled-element notice raised for a chart that has no unmodelled element.
    let bytes = fixture("fixtures/upstream/pptx/098b900e8f10_chart-gallery.pptx");
    let trend = read_part(&bytes, "ppt/charts/chart2.xml");
    let on_first = swap_part(&bytes, "ppt/charts/chart1.xml", &trend);
    let notices = chart_notices_containing(on_first, "x.pptx", "is not drawn.");
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(
        notices[0],
        "ppt/charts/chart1.xml|Chart ppt/charts/chart1.xml: trendline is not drawn."
    );
    let plain = chart_notices_containing(fixture(COMBO_SRC), "x.pptx", "is not drawn.");
    assert!(plain.is_empty(), "{plain:?}");
}

#[test]
fn xlsx_trendline_chart_names_the_trendline_and_plain_chart_has_none() {
    // Catches: a trendline dropped from a sheet chart without a notice, or a notice raised
    // for a sheet chart that has no unmodelled element.
    let gallery = fixture("fixtures/upstream/pptx/098b900e8f10_chart-gallery.pptx");
    let trend = read_part(&gallery, "ppt/charts/chart2.xml");
    let bytes = fixture("fixtures/real/xlsx/poi-DataTableCities.xlsx");
    let plain = chart_notices_containing(bytes.clone(), "x.xlsx", "is not drawn.");
    assert!(plain.is_empty(), "{plain:?}");
    let with_trend = swap_part(&bytes, "xl/charts/chart1.xml", &trend);
    let notices = chart_notices_containing(with_trend, "x.xlsx", "is not drawn.");
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(
        notices[0],
        "xl/charts/chart1.xml|Chart xl/charts/chart1.xml: trendline is not drawn."
    );
}

/// The openpyxl workbook opened on its "Table" sheet (the one that carries the three charts).
pub(crate) fn openpyxl_on_table_sheet() -> Vec<u8> {
    let bytes = fixture("fixtures/upstream/xlsx/2f38830758e8_openpyxl-features.xlsx");
    let book = String::from_utf8(read_part(&bytes, "xl/workbook.xml")).expect("utf8");
    let book = book.replace("activeTab=\"0\"", "activeTab=\"1\"");
    swap_part(&bytes, "xl/workbook.xml", book.as_bytes())
}

#[test]
fn xlsx_chart_without_cache_names_a_reference_it_cannot_read() {
    // Catches: a cache-less chart reference to a missing sheet leaving an empty plot with no notice,
    // or a resolvable reference raising one.
    let bytes = openpyxl_on_table_sheet();
    let ok = chart_notices_containing(bytes.clone(), "x.xlsx", "reference");
    assert!(ok.is_empty(), "{ok:?}");
    let chart = String::from_utf8(read_part(&bytes, "xl/charts/chart1.xml")).expect("utf8");
    let broken = swap_part(
        &bytes,
        "xl/charts/chart1.xml",
        chart
            .replace("'Table'!$B$2:$B$4", "Gone!$B$2:$B$4")
            .as_bytes(),
    );
    let notices = chart_notices_containing(broken, "x.xlsx", "reference");
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].starts_with("xl/charts/chart1.xml|Chart xl/charts/chart1.xml: values reference Gone!$B$2:$B$4 is not drawn: there is no sheet named"),
        "{notices:?}"
    );
}

thread_local! {
    static LOADED: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn failing_loader(
    _: &[u8],
    _: &nitro_xml_xlsx::model::WorkbookSlice,
    index: usize,
) -> Result<nitro_xml_xlsx::model::ActiveWorksheet, String> {
    LOADED.with(|l| l.borrow_mut().push(index));
    Err(format!("sheet part {index} is unreadable"))
}

/// The openpyxl workbook as a non-lazy viewer state on its "Table" sheet; "Features" is not loaded.
fn table_state(bytes: &[u8]) -> crate::xlsx::XlsxState {
    let (mut state, _) = crate::xlsx::XlsxState::open(bytes.to_vec().into()).expect("open");
    state.drop_lazy_view();
    state.active = 1;
    for i in 0..2 {
        if state.sheets[i].is_none() {
            state.sheets[i] =
                Some(nitro_xml_xlsx::parse_worksheet_at(bytes, &state.workbook, i).expect("sheet"));
        }
    }
    state.sheets[0] = None;
    state
}

#[test]
fn xlsx_chart_data_load_failure_is_an_error_and_unrelated_sheets_stay_unparsed() {
    // Catches: a failed load of a chart's referenced sheet being dropped (blanking the grid, or no
    // notice), and a chart pulling in sheets its references do not name.
    let bytes = fixture("fixtures/upstream/xlsx/2f38830758e8_openpyxl-features.xlsx");
    LOADED.with(|l| l.borrow_mut().clear());
    // Every chart reads "Table", already loaded: "Features" is never asked for.
    let mut state = table_state(&bytes);
    state
        .ensure_chart_cells_with(&bytes, failing_loader)
        .expect("nothing to load");
    assert!(LOADED.with(|l| l.borrow().is_empty()));
    assert!(state.sheets[0].is_none());
    // One chart now reads "Features": it is asked for, and the failure comes back with its text.
    let chart = String::from_utf8(read_part(&bytes, "xl/charts/chart1.xml")).expect("utf8");
    let moved = swap_part(
        &bytes,
        "xl/charts/chart1.xml",
        chart
            .replace("'Table'!$B$2:$B$4", "Features!$B$2:$B$4")
            .as_bytes(),
    );
    let mut state = table_state(&moved);
    let err = state
        .ensure_chart_cells_with(&moved, failing_loader)
        .expect_err("load fails");
    assert_eq!(LOADED.with(|l| l.borrow().clone()), vec![0]);
    assert!(err.contains("sheet part 0 is unreadable"), "{err}");
}
