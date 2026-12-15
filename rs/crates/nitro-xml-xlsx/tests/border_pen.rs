// SPDX-License-Identifier: MIT
//! Borders > Line Color and Line Style (#1193): the pen a pick sets is what later presets draw with.
use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::BorderEdge;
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

fn bottom_at(host: &XlsxHost, row: u32, col: u32) -> Option<BorderEdge> {
    let id = host.sheets[0]
        .cells
        .iter()
        .find(|c| c.row == row && c.col == col)
        .and_then(|c| c.style_id);
    style_at(&host.workbook.styles, id).border.bottom.clone()
}

#[test]
fn catches_theme_line_color_saved_as_rgb_or_dropping_its_tint() {
    // Catches: a theme Line Color flattened to rgb (or its tint lost) when the border is drawn and saved.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    let t = target("H20:I20");
    ed.dispatch_chrome("home.border-color=theme:4:0.39997558519241921", &t)
        .unwrap();
    ed.dispatch_chrome("home.border-bottom", &t).unwrap();
    let saved = XlsxHost::open(&save_xlsx(ed.host(), FIXTURE).unwrap()).unwrap();
    let color = bottom_at(&saved, 19, 7).unwrap().color.unwrap();
    assert_eq!(color.theme, Some(4.0));
    assert_eq!(color.tint, Some(0.3999755851924192));
    assert_eq!(color.rgb, None);
    // Automatic goes back to the automatic pen.
    ed.dispatch_chrome("home.border-color=auto", &t).unwrap();
    ed.dispatch_chrome("home.border-bottom", &target("L20"))
        .unwrap();
    let auto = bottom_at(ed.host(), 19, 11).unwrap().color.unwrap();
    assert_eq!((auto.auto, auto.theme), (Some(true), None));
}

#[test]
fn catches_line_style_ignored_or_overriding_thick_and_double_presets() {
    // Catches: Line Style not reaching the plain presets, or replacing the weight Thick / Double presets name.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    ed.dispatch_chrome("home.border-line-style=dashed", &target("H20"))
        .unwrap();
    ed.dispatch_chrome("home.border-bottom", &target("H20"))
        .unwrap();
    ed.dispatch_chrome("home.border-thick-bottom", &target("J20"))
        .unwrap();
    ed.dispatch_chrome("home.border-bottom-double", &target("L20"))
        .unwrap();
    let style = |col| bottom_at(ed.host(), 19, col).unwrap().style;
    assert_eq!(style(7), "dashed");
    assert_eq!(style(9), "thick");
    assert_eq!(style(11), "double");
}

#[test]
fn catches_a_bad_pen_changing_the_pen_it_was_refused_for() {
    // Catches: an unreadable Line Color or Line Style being accepted, or clobbering the pen already chosen.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    let t = target("H20");
    ed.dispatch_chrome("home.border-color=FF0000", &t).unwrap();
    for bad in [
        "home.border-color=",
        "home.border-color=GG0000",
        "home.border-color=theme:12",
        "home.border-color=theme:4:2",
        "home.border-line-style=none",
        "home.border-line-style=",
        "home.border-line-style=wavy",
    ] {
        assert!(
            ed.dispatch_chrome(bad, &t).is_err(),
            "{bad} must be refused"
        );
    }
    ed.dispatch_chrome("home.border-bottom", &t).unwrap();
    let edge = bottom_at(ed.host(), 19, 7).unwrap();
    assert_eq!(edge.style, "thin");
    assert_eq!(edge.color.unwrap().rgb.as_deref(), Some("FFFF0000"));
}
