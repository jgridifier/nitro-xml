// SPDX-License-Identifier: MIT
use nitro_xml_xlsx::edit::borders::apply_border_preset;
use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::{Border, BorderEdge};
use nitro_xml_xlsx::styles::style_at;
use nitro_xml_xlsx::write::save_xlsx;

const FIXTURE: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");

fn target(range: &str) -> SelectionTarget {
    let r = nitro_xml_xlsx::address::parse_range(range).unwrap();
    SelectionTarget {
        sheet: 0,
        row: r.start.row,
        col: r.start.col,
        range: range.to_owned(),
        top_left: (0, 0),
        extra_ranges: Vec::new(),
    }
}

fn border_at(host: &XlsxHost, row: u32, col: u32) -> Border {
    let id = host.sheets[0]
        .cells
        .iter()
        .find(|c| c.row == row && c.col == col)
        .and_then(|c| c.style_id);
    style_at(&host.workbook.styles, id).border.clone()
}

fn style_of(e: &Option<BorderEdge>) -> Option<&str> {
    e.as_ref().map(|e| e.style.as_str())
}

fn sides(b: &Border) -> [Option<&str>; 4] {
    [
        style_of(&b.top),
        style_of(&b.bottom),
        style_of(&b.left),
        style_of(&b.right),
    ]
}

#[test]
fn outside_borders_only_touch_the_perimeter_and_round_trip() {
    // Catches: Outside Borders drawn on every cell (or only the first), or lost when styles.xml is rewritten.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    let t = target("H20:J22");
    ed.dispatch_chrome("home.border-outside", &t).unwrap();
    let bytes = save_xlsx(ed.host(), FIXTURE).unwrap();
    let host = XlsxHost::open(&bytes).unwrap();
    let thin = Some("thin");
    assert_eq!(sides(&border_at(&host, 19, 7)), [thin, None, thin, None]);
    assert_eq!(sides(&border_at(&host, 20, 8)), [None, None, None, None]);
    assert_eq!(sides(&border_at(&host, 21, 9)), [None, thin, None, thin]);
}

#[test]
fn all_none_and_colour_apply_in_one_undo_step_each() {
    // Catches: a preset splitting into per-cell undo steps, No Border leaving a diagonal, a colour
    // that is forgotten, or Undo not restoring the old border.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    let t = target("H20:I21");
    ed.dispatch_chrome("home.border-color:FF0000", &t).unwrap();
    ed.dispatch_chrome("home.border-all", &t).unwrap();
    let edge = border_at(ed.host(), 20, 8).bottom.unwrap();
    assert_eq!(edge.style, "thin");
    assert_eq!(edge.color.unwrap().rgb.as_deref(), Some("FFFF0000"));
    assert_eq!(sides(&border_at(ed.host(), 19, 7)), [Some("thin"); 4]);
    ed.dispatch_chrome("home.border-none", &t).unwrap();
    assert_eq!(sides(&border_at(ed.host(), 19, 7)), [None; 4]);
    ed.dispatch_chrome("edit.undo", &t).unwrap();
    assert_eq!(sides(&border_at(ed.host(), 19, 7)), [Some("thin"); 4]);
    ed.dispatch_chrome("edit.undo", &t).unwrap();
    assert_eq!(sides(&border_at(ed.host(), 19, 7)), [None; 4]);
}

#[test]
fn thick_outside_and_bottom_double_use_their_styles() {
    // Catches: Thick Outside saved as thin and Bottom Double as a single line.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    ed.dispatch_chrome("home.border-thick-outside", &target("H20:I21"))
        .unwrap();
    ed.dispatch_chrome("home.border-bottom-double", &target("L20:M20"))
        .unwrap();
    let host = XlsxHost::open(&save_xlsx(ed.host(), FIXTURE).unwrap()).unwrap();
    let thick = Some("thick");
    assert_eq!(sides(&border_at(&host, 19, 7)), [thick, None, thick, None]);
    assert_eq!(sides(&border_at(&host, 20, 8)), [None, thick, None, thick]);
    assert_eq!(
        sides(&border_at(&host, 19, 11)),
        [None, Some("double"), None, None]
    );
    assert_eq!(
        sides(&border_at(&host, 19, 12)),
        [None, Some("double"), None, None]
    );
}

#[test]
fn borders_button_repeats_the_last_preset() {
    // Catches: the Borders face button doing nothing (or always Bottom) instead of repeating the last pick.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    let t = target("H20:I21");
    ed.dispatch_chrome("home.borders", &t).unwrap();
    assert_eq!(
        sides(&border_at(ed.host(), 20, 8)),
        [None, Some("thin"), None, None]
    );
    ed.dispatch_chrome("home.border-outside", &t).unwrap();
    let t2 = target("L20:M21");
    ed.dispatch_chrome("home.borders", &t2).unwrap();
    assert_eq!(
        sides(&border_at(ed.host(), 19, 11)),
        [Some("thin"), None, Some("thin"), None]
    );
}

fn cell_sides(ed: &EditorSession, row: u32, col: u32) -> [Option<String>; 4] {
    let b = border_at(ed.host(), row, col);
    let f = |e: &Option<BorderEdge>| e.as_ref().map(|e| e.style.clone());
    [f(&b.top), f(&b.bottom), f(&b.left), f(&b.right)]
}

/// One cell as four characters, top bottom left right: `.` none, `1` thin, `2` thick, `d` double.
fn code(ed: &EditorSession, row: u32, col: u32) -> String {
    cell_sides(ed, row, col)
        .iter()
        .map(|s| match s.as_deref() {
            None => '.',
            Some("thin") => '1',
            Some("thick") => '2',
            Some("double") => 'd',
            Some(other) => panic!("unexpected style {other}"),
        })
        .collect()
}

/// The edge pattern of every cell of B2:D4, row-major.
fn grid(ed: &EditorSession) -> Vec<String> {
    (1..=3)
        .flat_map(|r| (1..=3).map(move |c| (r, c)))
        .map(|(r, c)| code(ed, r, c))
        .collect()
}

#[test]
fn every_preset_draws_its_edge_pattern_over_3x3() {
    // Catches: a preset drawing on the wrong cells of a range (inner edges for Outside, both edges for Bottom).
    let cases: [(&str, [&str; 9]); 10] = [
        ("all", ["1111"; 9]),
        (
            "outside",
            [
                "1.1.", "1...", "1..1", "..1.", "....", "...1", ".11.", ".1..", ".1.1",
            ],
        ),
        (
            "thick-outside",
            [
                "2.2.", "2...", "2..2", "..2.", "....", "...2", ".22.", ".2..", ".2.2",
            ],
        ),
        (
            "bottom",
            [
                "....", "....", "....", "....", "....", "....", ".1..", ".1..", ".1..",
            ],
        ),
        (
            "top",
            [
                "1...", "1...", "1...", "....", "....", "....", "....", "....", "....",
            ],
        ),
        (
            "left",
            [
                "..1.", "....", "....", "..1.", "....", "....", "..1.", "....", "....",
            ],
        ),
        (
            "right",
            [
                "....", "....", "...1", "....", "....", "...1", "....", "....", "...1",
            ],
        ),
        (
            "bottom-double",
            [
                "....", "....", "....", "....", "....", "....", ".d..", ".d..", ".d..",
            ],
        ),
        (
            "thick-bottom",
            [
                "....", "....", "....", "....", "....", "....", ".2..", ".2..", ".2..",
            ],
        ),
        (
            "top-bottom",
            [
                "1...", "1...", "1...", "....", "....", "....", ".1..", ".1..", ".1..",
            ],
        ),
    ];
    for (preset, want) in cases {
        let mut ed = EditorSession::open(FIXTURE).unwrap();
        ed.dispatch_chrome(&format!("home.border-{preset}"), &target("B2:D4"))
            .unwrap();
        assert_eq!(grid(&ed), want, "preset {preset}");
    }
}

#[test]
fn outside_on_a_single_cell_draws_all_four_sides() {
    // Catches: a one-cell Outside treating the cell as only top-left (or only an interior cell) and drawing nothing.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    ed.dispatch_chrome("home.border-outside", &target("C3"))
        .unwrap();
    assert_eq!(code(&ed, 2, 2), "1111");
}

#[test]
fn shared_edges_get_one_style_on_both_cells_and_no_border_clears_neighbours() {
    // Catches: a doubled or stale line on a shared edge: Outside leaving the neighbour's old thick edge,
    // or No Border clearing the range but not the line the cell across it still draws.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    ed.dispatch_chrome("home.border-thick-outside", &target("B2:D4"))
        .unwrap();
    let thick = Some("thick".to_owned());
    // Across the bottom edge: B5's top mirrors B4's bottom.
    assert_eq!(cell_sides(&ed, 4, 1)[0], thick);
    assert_eq!(cell_sides(&ed, 1, 0)[3], thick);
    ed.dispatch_chrome("home.border-outside", &target("B5:D6"))
        .unwrap();
    assert_eq!(
        cell_sides(&ed, 3, 1)[1],
        Some("thin".to_owned()),
        "B4 bottom follows B5 top"
    );
    ed.dispatch_chrome("home.border-none", &target("B2:D4"))
        .unwrap();
    assert_eq!(grid(&ed), vec!["...."; 9]);
    assert_eq!(
        cell_sides(&ed, 4, 1)[0],
        None,
        "B5 top cleared with B4 bottom"
    );
    assert_eq!(
        cell_sides(&ed, 1, 0)[3],
        None,
        "A2 right cleared with B2 left"
    );
}

#[test]
fn line_color_applies_to_later_borders_only_and_multi_range_is_one_undo_step() {
    // Catches: Line Color recolouring borders already drawn, a multi-range apply only reaching the first range,
    // or a multi-range apply taking one undo step per range.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    ed.dispatch_chrome("home.border-bottom", &target("B2:C2"))
        .unwrap();
    ed.dispatch_chrome("home.border-color:FF0000", &target("B2:C2"))
        .unwrap();
    let mut multi = target("B5:C5");
    multi.extra_ranges = vec!["F5:G5".to_owned()];
    ed.dispatch_chrome("home.border-bottom", &multi).unwrap();
    let rgb = |ed: &EditorSession, row, col| {
        border_at(ed.host(), row, col)
            .bottom
            .and_then(|e| e.color)
            .and_then(|c| c.rgb)
    };
    assert_eq!(
        rgb(&ed, 1, 1),
        None,
        "the earlier border keeps its automatic colour"
    );
    assert_eq!(rgb(&ed, 4, 1).as_deref(), Some("FFFF0000"));
    assert_eq!(
        rgb(&ed, 4, 6).as_deref(),
        Some("FFFF0000"),
        "second range drawn"
    );
    ed.dispatch_chrome("edit.undo", &multi).unwrap();
    assert_eq!(rgb(&ed, 4, 1), None);
    assert_eq!(rgb(&ed, 4, 6), None, "one undo reverts both ranges");
    assert_eq!(
        border_at(ed.host(), 1, 1)
            .bottom
            .map(|e| e.style)
            .as_deref(),
        Some("thin")
    );
    ed.dispatch_chrome("edit.redo", &multi).unwrap();
    assert_eq!(
        rgb(&ed, 4, 6).as_deref(),
        Some("FFFF0000"),
        "redo reapplies both"
    );
}

#[test]
fn save_writes_one_border_record_per_distinct_edge_pattern() {
    // Catches: a border record written once per cell (or per apply) instead of reused, or a cellXfs
    // entry not pointing at it.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    let before = border_records(&save_xlsx(ed.host(), FIXTURE).unwrap()).len();
    ed.dispatch_chrome("home.border-thick-outside", &target("B2:D4"))
        .unwrap();
    ed.dispatch_chrome("home.border-thick-outside", &target("H2:J4"))
        .unwrap();
    let bytes = save_xlsx(ed.host(), FIXTURE).unwrap();
    let records = border_records(&bytes);
    // Distinct patterns over a 3x3 outline: 4 corners, 4 sides, plus the centre (no border: already pooled),
    // and the neighbours across the perimeter: 4 single-edge records. Both ranges share all of them.
    let added: Vec<&String> = records.iter().skip(before).collect();
    let mut unique = added.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(
        added.len(),
        unique.len(),
        "duplicate <border> records: {added:?}"
    );
    let host = XlsxHost::open(&bytes).unwrap();
    assert_eq!(border_at(&host, 1, 1), border_at(&host, 1, 7));
    assert_eq!(
        border_at(&host, 1, 1).top.map(|e| e.style).as_deref(),
        Some("thick")
    );
}

/// The `<border>` records of a saved workbook's styles part.
fn border_records(bytes: &[u8]) -> Vec<String> {
    let mut package = nitro_xml_opc::opc::Package::open(bytes).unwrap();
    let styles = package.text("xl/styles.xml").unwrap().unwrap().to_owned();
    let body = styles
        .split("<borders")
        .nth(1)
        .and_then(|s| s.split("</borders>").next())
        .unwrap_or_default();
    body.split("<border")
        .skip(1)
        .filter(|s| !s.starts_with('s'))
        .map(str::to_owned)
        .collect()
}

#[test]
fn bad_border_specs_are_refused() {
    // Catches: a bad preset, colour or empty range list being silently ignored instead of an EditError.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    let range = nitro_xml_xlsx::address::parse_range("B2:C3").unwrap();
    let host = ed.host_mut();
    let run = |host: &mut XlsxHost, ranges: &[_], preset, color| {
        apply_border_preset(host, 0, ranges, preset, color)
    };
    assert!(run(host, std::slice::from_ref(&range), "wavy", None).is_err());
    assert!(run(host, std::slice::from_ref(&range), "all", Some("red")).is_err());
    assert!(run(host, &[], "all", None).is_err());
    assert_eq!(code(&ed, 1, 1), "....", "a refused apply draws nothing");
}
