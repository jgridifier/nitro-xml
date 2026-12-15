// SPDX-License-Identifier: MIT
//! The fill handle, double-click extent and Home > Fill > Series... against a real session: one undo step per
//! fill, per-column independence, the stop value, and the host input that must be refused rather than defaulted.
use nitro_xml_xlsx::edit::double_click_extent;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::parse_range;
use serde_json::{json, Value};

fn open() -> EditorSession {
    let bytes = std::fs::read(format!(
        "{}/../../../fixtures/generated/xlsx/cells_1k.xlsx",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    EditorSession::open(&bytes).unwrap()
}

// A far corner of the sheet, clear of the fixture's own cells.
const R0: u32 = 100;
const C0: u32 = 30;

fn set(s: &mut EditorSession, row: u32, col: u32, text: &str) {
    s.apply_raw(
        "setCellInput",
        json!({"sheet":0,"row":R0 + row,"col":C0 + col,"text":text}),
    )
    .unwrap();
}

fn at(s: &EditorSession, row: u32, col: u32) -> String {
    s.input_text(0, R0 + row, C0 + col)
}

fn col_of(s: &EditorSession, col: u32, rows: std::ops::Range<u32>) -> Vec<String> {
    rows.map(|r| at(s, r, col)).collect()
}

fn a1(row: u32, col: u32) -> String {
    nitro_xml_xlsx::format_address(&nitro_xml_xlsx::model::CellAddress {
        row: R0 + row,
        col: C0 + col,
    })
}

fn sel_of(a1: &str) -> nitro_xml_xlsx::model::CellRange {
    parse_range(a1).unwrap()
}

fn range(r0: u32, c0: u32, r1: u32, c1: u32) -> String {
    format!("{}:{}", a1(r0, c0), a1(r1, c1))
}

fn fill(s: &mut EditorSession, range: &str, dir: &str, count: u32, mode: &str) {
    s.apply_raw(
        "fillRange",
        json!({"sheet":0,"range":range,"direction":dir,"count":count,"mode":mode}),
    )
    .unwrap();
}

fn undo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .unwrap();
}

fn series(
    range: &str,
    axis: &str,
    kind: &str,
    unit: Option<&str>,
    step: f64,
    stop: Value,
) -> Value {
    let mut args = json!({"sheet":0,"range":range,"axis":axis,"type":kind,"step":step,"stop":stop});
    if let Some(u) = unit {
        args["dateUnit"] = json!(u);
    }
    args
}

#[test]
fn catches_a_multi_column_fill_sharing_one_pattern_across_columns() {
    // Catches: a multi-column fill taking one column's step for all, or taking more than one undo step.
    let mut s = open();
    for (c, (a, b)) in [("Mon", "Tue"), ("1", "3"), ("Item 1", "Item 1")]
        .into_iter()
        .enumerate()
    {
        set(&mut s, 0, c as u32, a);
        set(&mut s, 1, c as u32, b);
    }
    fill(&mut s, &range(0, 0, 1, 2), "down", 2, "series");
    assert_eq!(col_of(&s, 0, 2..4), ["Wed", "Thu"]);
    assert_eq!(col_of(&s, 1, 2..4), ["5", "7"]);
    // Equal seeds have step 0: copied, each column on its own.
    assert_eq!(col_of(&s, 2, 2..4), ["Item 1", "Item 1"]);
    undo(&mut s);
    assert_eq!(col_of(&s, 0, 2..4), ["", ""]);
    assert_eq!(col_of(&s, 1, 0..2), ["1", "3"]);
}

#[test]
fn catches_an_upward_or_leftward_fill_running_forwards() {
    // Catches: an upward or leftward fill continuing the series forwards (Mon, Tue up giving Wed, Thu).
    let mut s = open();
    set(&mut s, 5, 0, "Mon");
    set(&mut s, 6, 0, "Tue");
    fill(&mut s, &range(5, 0, 6, 0), "up", 2, "series");
    assert_eq!(col_of(&s, 0, 3..5), ["Sat", "Sun"]);
    set(&mut s, 10, 5, "10");
    set(&mut s, 10, 6, "20");
    fill(&mut s, &range(10, 5, 10, 6), "left", 2, "series");
    assert_eq!(at(&s, 10, 4), "0");
    assert_eq!(at(&s, 10, 3), "-10");
}

#[test]
fn catches_auto_fill_options_modes_mixing_values_and_formats() {
    // Catches: Fill Without Formatting writing formats, or Fill Formatting Only writing values.
    let mut s = open();
    set(&mut s, 0, 0, "1");
    set(&mut s, 1, 0, "2");
    s.apply_raw(
        "applyStyle",
        json!({"sheet":0,"range":range(0, 0, 1, 0),"patch":{"font":{"bold":true}}}),
    )
    .unwrap();
    let bold = |s: &EditorSession, r: u32| {
        let ws = s.host().sheet(0).unwrap();
        ws.cells
            .iter()
            .find(|c| c.row == R0 + r && c.col == C0)
            .and_then(|c| c.style_id)
            .is_some()
    };
    fill(&mut s, &range(0, 0, 1, 0), "down", 2, "noformats");
    assert_eq!((at(&s, 2, 0), at(&s, 3, 0)), ("3".into(), "4".into()));
    assert!(!bold(&s, 2), "Fill Without Formatting leaves the format");
    undo(&mut s);
    fill(&mut s, &range(0, 0, 1, 0), "down", 2, "formats");
    assert_eq!((at(&s, 2, 0), at(&s, 3, 0)), ("".into(), "".into()));
    assert!(
        bold(&s, 2) && bold(&s, 3),
        "Fill Formatting Only copies the format alone"
    );
    undo(&mut s);
    fill(&mut s, &range(0, 0, 1, 0), "down", 2, "copy");
    assert_eq!((at(&s, 2, 0), at(&s, 3, 0)), ("1".into(), "2".into()));
}

#[test]
fn catches_redoing_a_fill_in_another_mode_taking_a_second_undo_step() {
    // Catches: the Auto Fill Options re-do (undo, then fill in the chosen mode) leaving two steps on the undo stack.
    let mut s = open();
    set(&mut s, 0, 0, "Mon");
    set(&mut s, 1, 0, "Tue");
    fill(&mut s, &range(0, 0, 1, 0), "down", 2, "series");
    // Auto Fill Options: undo the drag, then fill again in the chosen mode.
    undo(&mut s);
    fill(&mut s, &range(0, 0, 1, 0), "down", 2, "copy");
    assert_eq!(col_of(&s, 0, 2..4), ["Mon", "Tue"]);
    undo(&mut s);
    assert_eq!(col_of(&s, 0, 0..4), ["Mon", "Tue", "", ""]);
}

#[test]
fn catches_double_click_extent_stopping_at_a_gap_or_looking_the_wrong_way() {
    // Catches: a double-click fill running past a gap in the neighbour column, or preferring the right column to the left.
    let mut s = open();
    for r in 0..5 {
        set(&mut s, r, 0, &format!("k{r}"));
    }
    // A gap at row 5, then more data: the run ends before it.
    set(&mut s, 6, 0, "late");
    set(&mut s, 0, 1, "1");
    let sel = parse_range(&a1(0, 1)).unwrap();
    let e = double_click_extent(s.host(), 0, &sel).unwrap();
    assert_eq!(e.count, 4, "left column's run is rows 0..=4");
    // Nothing to the left: the right-hand column decides.
    set(&mut s, 0, 7, "x");
    set(&mut s, 1, 7, "y");
    let sel = parse_range(&a1(0, 6)).unwrap();
    assert_eq!(double_click_extent(s.host(), 0, &sel).unwrap().count, 1);
    // Data on both sides: the left one wins.
    set(&mut s, 0, 2, "z");
    set(&mut s, 1, 2, "z");
    let both = double_click_extent(s.host(), 0, &parse_range(&a1(0, 1)).unwrap()).unwrap();
    assert_eq!(both.count, 4);
    assert_eq!(both.range, sel_of(&a1(0, 1)));
    // Neither side has data on the selection's last row, or the data ends there: refused, nothing changed.
    let lone = parse_range(&a1(20, 1)).unwrap();
    assert_eq!(
        double_click_extent(s.host(), 0, &lone).unwrap_err().kind(),
        "fill_no_adjacent_data"
    );
    let end = parse_range(&a1(4, 1)).unwrap();
    assert_eq!(
        double_click_extent(s.host(), 0, &end).unwrap_err().kind(),
        "fill_nothing"
    );
}

#[test]
fn catches_series_dialog_options_ignoring_step_stop_or_unit() {
    // Catches: the Series dialog ignoring its step, stop value or date unit (weekday counting weekends, month drifting).
    let mut s = open();
    set(&mut s, 0, 0, "2");
    set(&mut s, 0, 1, "1/31/2024");
    set(&mut s, 0, 2, "1/5/2024");
    // Linear down a column with a step, inside the selection.
    s.apply_raw(
        "fillSeries",
        series(
            &range(0, 0, 3, 0),
            "columns",
            "linear",
            None,
            3.0,
            Value::Null,
        ),
    )
    .unwrap();
    assert_eq!(col_of(&s, 0, 0..4), ["2", "5", "8", "11"]);
    undo(&mut s);
    assert_eq!(col_of(&s, 0, 0..4), ["2", "", "", ""]);
    // Growth with a stop value on a single seed runs along the row until the next term would pass it.
    set(&mut s, 8, 0, "2");
    s.apply_raw(
        "fillSeries",
        series(&range(8, 0, 8, 0), "rows", "growth", None, 2.0, json!("20")),
    )
    .unwrap();
    assert_eq!(
        (1..5).map(|c| at(&s, 8, c)).collect::<Vec<_>>(),
        ["4", "8", "16", ""]
    );
    undo(&mut s);
    // Date: months from a month-end clamp each term to its month; weekdays skip the weekend.
    s.apply_raw(
        "fillSeries",
        series(
            &range(0, 1, 3, 1),
            "columns",
            "date",
            Some("month"),
            1.0,
            Value::Null,
        ),
    )
    .unwrap();
    assert_eq!(
        col_of(&s, 1, 0..4),
        ["1/31/2024", "2/29/2024", "3/31/2024", "4/30/2024"]
    );
    s.apply_raw(
        "fillSeries",
        series(
            &range(0, 2, 0, 2),
            "columns",
            "date",
            Some("weekday"),
            1.0,
            json!("1/10/2024"),
        ),
    )
    .unwrap();
    assert_eq!(
        col_of(&s, 2, 0..6),
        ["1/5/2024", "1/8/2024", "1/9/2024", "1/10/2024", "", ""]
    );
}

#[test]
fn catches_malformed_fill_input_being_defaulted_instead_of_refused() {
    // Catches: a fill command with a missing or bad argument filling anyway (a default direction, count or mode).
    let mut s = open();
    set(&mut s, 0, 0, "1");
    set(&mut s, 0, 1, "text");
    let r = range(0, 0, 0, 0);
    let before = s.history_stamp();
    let refused: Vec<(&str, Value, &str)> = vec![
        (
            "fillRange",
            json!({"sheet":0,"range":r,"direction":"down","count":1}),
            "fill_bad_argument",
        ),
        (
            "fillRange",
            json!({"sheet":0,"range":r,"direction":"sideways","count":1,"mode":"series"}),
            "fill_bad_argument",
        ),
        (
            "fillRange",
            json!({"sheet":0,"range":r,"direction":"down","count":0,"mode":"series"}),
            "fill_bad_argument",
        ),
        (
            "fillRange",
            json!({"sheet":0,"range":r,"direction":"down","mode":"series"}),
            "fill_bad_argument",
        ),
        (
            "fillRange",
            json!({"sheet":0,"range":r,"direction":"down","count":100000,"mode":"series"}),
            "fill_too_large",
        ),
        (
            "fillRange",
            json!({"sheet":0,"range":"A1","direction":"up","count":1,"mode":"series"}),
            "fill_off_sheet",
        ),
        (
            "fillSeries",
            series(&r, "rows", "linear", None, 1.0, Value::Null),
            "fill_series_nothing",
        ),
        (
            "fillSeries",
            series(&range(0, 1, 0, 2), "rows", "linear", None, 1.0, Value::Null),
            "fill_series_seed",
        ),
        (
            "fillSeries",
            series(&r, "rows", "linear", None, 0.0, json!("5")),
            "fill_series_stop",
        ),
        (
            "fillSeries",
            series(&r, "rows", "linear", None, 1.0, json!("0")),
            "fill_series_nothing",
        ),
        (
            "fillSeries",
            series(&r, "rows", "date", None, 1.0, Value::Null),
            "fill_bad_argument",
        ),
        (
            "fillSeries",
            series(&r, "rows", "linear", Some("day"), 1.0, Value::Null),
            "fill_bad_argument",
        ),
        (
            "fillSeries",
            series(&r, "diagonal", "linear", None, 1.0, json!("9")),
            "fill_bad_argument",
        ),
    ];
    for (command, args, code) in refused {
        let err = s.apply_raw(command, args.clone()).unwrap_err();
        assert!(err.to_string().contains(code), "{command} {args}: {err}");
    }
    assert_eq!(
        s.history_stamp(),
        before,
        "a refused fill takes no undo step"
    );
}
