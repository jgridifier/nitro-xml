// SPDX-License-Identifier: MIT
use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::{CellStyle, ColumnInfo, DumpCellValue, Fill};
use nitro_xml_xlsx::styles::style_at;
use nitro_xml_xlsx::write::save_xlsx;

const FIXTURE: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");

fn target(range: &str) -> SelectionTarget {
    let r = nitro_xml_xlsx::address::parse_range(range).unwrap();
    let mut t = SelectionTarget::cell(0, r.start.row, r.start.col);
    t.range = range.to_owned();
    t
}

/// What a refused command must leave alone: the stored cells, the style table and the history.
type Fingerprint = (Vec<(u32, u32, Option<u32>)>, usize, bool, u64);

fn fingerprint(ed: &EditorSession) -> Fingerprint {
    let host = ed.host();
    let cells = host.sheets[0]
        .cells
        .iter()
        .map(|c| (c.row, c.col, c.style_id))
        .collect();
    (
        cells,
        host.workbook.styles.len(),
        host.is_dirty(),
        ed.history_stamp().to_bits(),
    )
}

#[test]
fn over_cap_format_commands_are_refused_and_edit_nothing() {
    // Catches: a format command over the 4096-cell cap silently restyling only the active cell (or
    // another range) instead of refusing, or a refused command still editing the workbook.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    let before = fingerprint(&ed);
    for range in ["A1:Z1000", "A2:A1048576", "B2:XFD1048576"] {
        let t = target(range);
        for id in [
            "home.bold",
            "home.italic",
            "home.format-percent",
            "home.align-center",
            "home.border-all",
            "home.merge-cells",
        ] {
            let err = ed.dispatch_chrome(id, &t).expect_err(id).to_string();
            assert!(
                err.contains(range) && err.contains("4096"),
                "{id} on {range} must name the range and the cap: {err}"
            );
            assert_eq!(fingerprint(&ed), before, "{id} on {range} edited something");
        }
        let raw = ed.apply_raw(
            "applyStyle",
            serde_json::json!({
                "sheet": 0, "range": range, "patch": { "font": { "bold": true } },
            }),
        );
        assert!(raw.is_err(), "raw applyStyle on {range}");
        assert_eq!(fingerprint(&ed), before);
    }
    ed.dispatch_chrome("home.bold", &target("A1:B2"))
        .expect("an in-cap range still formats");
    assert_ne!(fingerprint(&ed), before);
}

/// The style a position shows: its own cell, else its row's style, else its column's.
fn shown(host: &XlsxHost, row: u32, col: u32) -> CellStyle {
    let sheet = &host.sheets[0];
    let id = match sheet.cells.iter().find(|c| c.row == row && c.col == col) {
        Some(cell) => cell.style_id,
        None => sheet
            .row_info
            .get(&row)
            .and_then(|i| i.style_id)
            .or_else(|| {
                sheet
                    .columns
                    .iter()
                    .find(|c| col >= c.min && col <= c.max)
                    .and_then(|c| c.style_id)
            }),
    };
    style_at(&host.workbook.styles, id).clone()
}

fn value_at(host: &XlsxHost, row: u32, col: u32) -> Option<DumpCellValue> {
    host.sheets[0]
        .cells
        .iter()
        .find(|c| c.row == row && c.col == col)
        .map(|c| c.value.clone())
}

type Check = fn(&CellStyle) -> bool;

fn yellow(s: &CellStyle) -> bool {
    matches!(&s.fill, Fill::Pattern { pattern, fg_color: Some(c), .. }
        if pattern == "solid" && c.rgb.as_deref() == Some("FFFFFF00"))
}

enum How {
    Chrome(&'static str),
    Patch(serde_json::Value),
}

fn apply(ed: &mut EditorSession, how: &How, range: &str) {
    match how {
        How::Chrome(id) => {
            ed.dispatch_chrome(id, &target(range)).expect(id);
        }
        How::Patch(patch) => ed
            .apply_raw(
                "applyStyle",
                serde_json::json!({ "sheet": 0, "range": range, "patch": patch }),
            )
            .expect("applyStyle"),
    }
}

fn commands() -> Vec<(&'static str, How, Check)> {
    vec![
        ("bold", How::Chrome("home.bold"), |s| {
            s.font.bold == Some(true)
        }),
        ("italic", How::Chrome("home.italic"), |s| {
            s.font.italic == Some(true)
        }),
        ("number format", How::Chrome("home.format-percent"), |s| {
            s.num_fmt == "0%"
        }),
        ("alignment", How::Chrome("home.align-center"), |s| {
            s.alignment.as_ref().and_then(|a| a.horizontal.as_deref()) == Some("center")
        }),
        (
            "fill",
            How::Patch(serde_json::json!({ "fill": {
                "type": "pattern", "pattern": "solid", "fgColor": { "rgb": "FFFFFF00" } } })),
            yellow,
        ),
        (
            "font colour",
            How::Patch(serde_json::json!({ "font": { "color": { "rgb": "FFFF0000" } } })),
            |s| s.font.color.as_ref().and_then(|c| c.rgb.as_deref()) == Some("FFFF0000"),
        ),
    ]
}

#[test]
fn whole_column_and_row_formats_round_trip_and_undo_in_one_step() {
    // Catches: a whole-row or whole-column format writing only the stored cells (so empty cells and
    // cells typed later stay plain), losing the row/column style on save, or needing more than one Undo.
    for (name, how, has) in commands() {
        // (selection, a stored cell, an empty cell inside, a cell outside)
        let cases = [
            ("B1:B1048576", (1, 1), (49, 1), (1, 2)),
            ("B1:C1048576", (1, 2), (49, 2), (1, 3)),
            ("A3:XFD3", (2, 1), (2, 40), (3, 1)),
            ("A2:XFD3", (2, 1), (2, 40), (3, 1)),
        ];
        for (range, stored, empty, outside) in cases {
            let mut ed = EditorSession::open(FIXTURE).unwrap();
            let (sheet_before, styles_before) = (
                ed.host().sheets[0].clone(),
                ed.host().workbook.styles.clone(),
            );
            let value = value_at(ed.host(), stored.0, stored.1);
            apply(&mut ed, &how, range);
            let saved = save_xlsx(ed.host(), FIXTURE).unwrap();
            let reopened = XlsxHost::open(&saved).unwrap();
            for (label, host) in [("live", ed.host()), ("reopened", &reopened)] {
                let ctx = format!("{name} on {range} ({label})");
                assert!(has(&shown(host, stored.0, stored.1)), "{ctx}: stored cell");
                assert_eq!(
                    value_at(host, stored.0, stored.1),
                    value,
                    "{ctx}: value kept"
                );
                assert!(has(&shown(host, empty.0, empty.1)), "{ctx}: empty cell");
                assert!(!has(&shown(host, outside.0, outside.1)), "{ctx}: outside");
            }
            ed.dispatch_chrome("edit.undo", &target(range)).unwrap();
            let (now, was) = (&ed.host().sheets[0], &sheet_before);
            let styled = |s: &nitro_xml_xlsx::model::ActiveWorksheet| {
                let mut v: Vec<_> = s.cells.iter().map(|c| (c.row, c.col, c.style_id)).collect();
                v.sort();
                v
            };
            assert_eq!(styled(now), styled(was), "{name} on {range}: undo cells");
            assert_eq!(now.row_info, was.row_info, "{name} on {range}: undo rows");
            assert_eq!(now.columns, was.columns, "{name} on {range}: undo columns");
            assert_eq!(
                ed.host().workbook.styles,
                styles_before,
                "{name}: undo styles"
            );
        }
    }
}

#[test]
fn cells_typed_later_in_a_styled_line_take_its_style() {
    // Catches: a cell created in a formatted row or column (typing into an empty B50) coming up
    // plain instead of bold, and the line's style being lost once the cell is typed into.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    apply(&mut ed, &How::Chrome("home.bold"), "B1:B1048576");
    apply(&mut ed, &How::Chrome("home.italic"), "A10:XFD10");
    for (row, col) in [(49, 1), (9, 30), (9, 1)] {
        ed.apply_raw(
            "setCellInput",
            serde_json::json!({ "sheet": 0, "row": row, "col": col, "text": "x" }),
        )
        .unwrap();
    }
    let at = |row, col| shown(ed.host(), row, col);
    assert_eq!(at(49, 1).font.bold, Some(true));
    assert_eq!(at(9, 30).font.italic, Some(true));
    // Row 10 is styled and column B is styled: a new cell where they cross shows both.
    let both = at(9, 1);
    assert_eq!((both.font.bold, both.font.italic), (Some(true), Some(true)));
}

#[test]
fn a_row_format_over_a_styled_column_keeps_both_where_they_cross() {
    // Catches: formatting a row over a filled column (or the reverse) leaving the crossing cell
    // with only one of the two formats, as when Excel's row style wins over the column's.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    let fill = How::Patch(serde_json::json!({ "fill": {
        "type": "pattern", "pattern": "solid", "fgColor": { "rgb": "FFFFFF00" } } }));
    apply(&mut ed, &fill, "AA1:AA1048576");
    apply(&mut ed, &How::Chrome("home.bold"), "A5:XFD5");
    let cross = shown(ed.host(), 4, 26);
    assert!(yellow(&cross) && cross.font.bold == Some(true));
    assert!(shown(ed.host(), 4, 30).font.bold == Some(true) && !yellow(&shown(ed.host(), 4, 30)));
    assert!(yellow(&shown(ed.host(), 20, 26)) && shown(ed.host(), 20, 26).font.bold != Some(true));
    // And the other way round: a styled row, then a column across it.
    apply(&mut ed, &How::Chrome("home.italic"), "AC1:AC1048576");
    let cross = shown(ed.host(), 4, 28);
    assert!(cross.font.bold == Some(true) && cross.font.italic == Some(true));
}

#[test]
fn a_column_format_splits_the_col_ranges_it_cuts_and_saves() {
    // Catches: a column style rewriting or losing the width of the `<col min max>` range it cuts,
    // or leaving the neighbours' entries wrong after save.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    ed.host_mut().sheets[0].columns = vec![ColumnInfo {
        min: 0,
        max: 4,
        width: Some(20.0),
        custom_width: Some(true),
        hidden: None,
        style_id: None,
        outline_level: None,
        collapsed: None,
        best_fit: None,
    }];
    apply(&mut ed, &How::Chrome("home.bold"), "C1:C1048576");
    let saved = save_xlsx(ed.host(), FIXTURE).unwrap();
    let host = XlsxHost::open(&saved).unwrap();
    let spans: Vec<(u32, u32, Option<f64>, bool)> = host.sheets[0]
        .columns
        .iter()
        .map(|c| (c.min, c.max, c.width, c.style_id.is_some()))
        .collect();
    assert_eq!(
        spans,
        vec![
            (0, 1, Some(20.0), false),
            (2, 2, Some(20.0), true),
            (3, 4, Some(20.0), false)
        ]
    );
}

#[test]
fn borders_on_whole_columns_and_rows_draw_the_selection_edges() {
    // Catches: an outside border on a column range drawing top and bottom on the column style
    // (a line at every row), or left and right on every stored cell; and Borders over the whole
    // sheet guessing instead of refusing.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    // "TBLR" with a dot for each side that has no thin border.
    let edge = |s: &CellStyle| -> String {
        [
            (&s.border.top, 'T'),
            (&s.border.bottom, 'B'),
            (&s.border.left, 'L'),
            (&s.border.right, 'R'),
        ]
        .iter()
        .map(|(e, c)| match e {
            Some(e) if e.style == "thin" => *c,
            _ => '.',
        })
        .collect()
    };
    let t = target("B1:C1048576");
    ed.dispatch_chrome("home.border-outside", &t).unwrap();
    let host = ed.host();
    assert_eq!(edge(&shown(host, 49, 1)), "..L.", "B column style");
    assert_eq!(edge(&shown(host, 49, 2)), "...R", "C column style");
    assert_eq!(edge(&shown(host, 1, 1)), "..L.", "stored B2");
    assert_eq!(edge(&shown(host, 0, 1)), "T.L.", "B1 top");
    assert_eq!(edge(&shown(host, 1_048_575, 2)), ".B.R", "last row");
    let reopened = XlsxHost::open(&save_xlsx(ed.host(), FIXTURE).unwrap()).unwrap();
    assert_eq!(edge(&shown(&reopened, 1_048_575, 1)), ".BL.");
    ed.dispatch_chrome("edit.undo", &t).unwrap();
    assert_eq!(edge(&shown(ed.host(), 0, 1)), "....");
    assert!(ed.host().sheets[0].columns.is_empty());

    // Beyond the data nothing is stored: the top edge needs a cell on row 1, the bottom one on the last row.
    let empty = target("V1:W1048576");
    ed.dispatch_chrome("home.border-outside", &empty).unwrap();
    let host = ed.host();
    assert_eq!(edge(&shown(host, 49, 21)), "..L.", "V column style");
    assert_eq!(edge(&shown(host, 0, 21)), "T.L.", "V1 holds the top edge");
    assert_eq!(edge(&shown(host, 0, 22)), "T..R", "W1");
    assert_eq!(edge(&shown(host, 1_048_575, 22)), ".B.R", "W last row");
    assert_eq!(
        edge(&shown(host, 1, 21)),
        "..L.",
        "V2 shows only the column's edge"
    );
    ed.dispatch_chrome("edit.undo", &empty).unwrap();
    assert!(ed.host().sheets[0].columns.is_empty());

    let rows = target("A2:XFD3");
    ed.dispatch_chrome("home.border-outside", &rows).unwrap();
    let host = ed.host();
    assert_eq!(edge(&shown(host, 1, 40)), "T...", "row 2 style");
    assert_eq!(edge(&shown(host, 2, 40)), ".B..", "row 3 style");
    assert_eq!(edge(&shown(host, 1, 0)), "T.L.", "A2");
    assert_eq!(edge(&shown(host, 2, 16_383)), ".B.R", "XFD3");
    let sheet = target("A1:XFD1048576");
    let err = ed
        .dispatch_chrome("home.border-outside", &sheet)
        .unwrap_err();
    assert!(err.to_string().contains("whole sheet"), "{err}");
    ed.dispatch_chrome("home.border-all", &sheet).unwrap();
    assert_eq!(edge(&shown(ed.host(), 77, 77)), "TBLR");
}

#[test]
fn all_borders_on_two_whole_columns_is_one_undo_step() {
    // Catches: a Ctrl+click selection of two whole columns drawing only the first range, or
    // taking one Undo per range.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    let mut t = target("B1:B1048576");
    t.extra_ranges = vec!["D1:D1048576".to_owned()];
    ed.dispatch_chrome("home.border-all", &t).unwrap();
    for col in [1, 3] {
        let s = shown(ed.host(), 49, col);
        assert!(
            [
                &s.border.top,
                &s.border.bottom,
                &s.border.left,
                &s.border.right
            ]
            .iter()
            .all(|e| e.is_some()),
            "empty cell in column {col}"
        );
    }
    assert!(
        shown(ed.host(), 49, 2).border.left.is_none(),
        "C stays plain"
    );
    ed.dispatch_chrome("edit.undo", &t).unwrap();
    assert!(ed.host().sheets[0].columns.is_empty());
    assert!(shown(ed.host(), 49, 3).border.left.is_none());
}
