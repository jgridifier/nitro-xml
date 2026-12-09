// SPDX-License-Identifier: MIT
//! Fill Color and Font Color choices (#1193): theme+tint, standard colours, No Fill and Automatic reach styles.xml the way
//! Excel writes them, and a bad choice is refused before anything changes.
use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::{Color, Fill};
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

fn style_id(host: &XlsxHost, row: u32, col: u32) -> Option<u32> {
    host.sheets[0]
        .cells
        .iter()
        .find(|c| c.row == row && c.col == col)
        .and_then(|c| c.style_id)
}

fn fill_fg(host: &XlsxHost, row: u32, col: u32) -> Option<Color> {
    match &style_at(&host.workbook.styles, style_id(host, row, col)).fill {
        Fill::Pattern {
            pattern, fg_color, ..
        } if pattern == "solid" => fg_color.clone(),
        _ => None,
    }
}

fn font_color(host: &XlsxHost, row: u32, col: u32) -> Option<Color> {
    style_at(&host.workbook.styles, style_id(host, row, col))
        .font
        .color
        .clone()
}

fn styles_xml(bytes: &[u8]) -> String {
    let mut package = nitro_xml_opc::opc::Package::open(bytes).unwrap();
    package.text("xl/styles.xml").unwrap().unwrap().to_owned()
}

/// The `count` of the styles part's `<fills>`.
fn fill_count(xml: &str) -> usize {
    let at = xml.find("<fills count=\"").expect("fills") + "<fills count=\"".len();
    xml[at..].split('"').next().unwrap().parse().unwrap()
}

#[test]
fn a_theme_pick_is_saved_as_theme_and_tint_and_a_standard_colour_as_rgb() {
    // Catches: a theme swatch flattened to its RGB (so it no longer follows the workbook's theme), the tint dropped,
    // or a standard colour saved without its FF alpha byte.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    let t = target("H20:I21");
    ed.dispatch_chrome("home.fill-color=theme:4:0.79998168889431442", &t)
        .unwrap();
    ed.dispatch_chrome("home.font-color=theme:1:0.249977111117893", &t)
        .unwrap();
    ed.dispatch_chrome("home.fill-color=theme:5", &target("L20"))
        .unwrap();
    ed.dispatch_chrome("home.font-color=C00000", &target("L20"))
        .unwrap();
    let saved = save_xlsx(ed.host(), FIXTURE).unwrap();
    let xml = styles_xml(&saved);
    assert!(
        // The same f64 Excel writes as 0.79998168889431442, in its shortest form.
        xml.contains("<fgColor theme=\"4\" tint=\"0.7999816888943144\"/>"),
        "{xml}"
    );
    assert!(
        xml.contains("<color theme=\"1\" tint=\"0.249977111117893\"/>"),
        "{xml}"
    );
    assert!(xml.contains("<fgColor theme=\"5\"/>"), "{xml}");
    assert!(xml.contains("<color rgb=\"FFC00000\"/>"), "{xml}");
    let host = XlsxHost::open(&saved).unwrap();
    let fg = fill_fg(&host, 20, 8).unwrap();
    assert_eq!((fg.theme, fg.tint), (Some(4.0), Some(0.7999816888943144)));
    assert_eq!(font_color(&host, 19, 7).unwrap().theme, Some(1.0));
}

#[test]
fn no_fill_and_automatic_remove_the_colour_and_the_same_pick_shares_one_style() {
    // Catches: No Fill leaving a solid white pattern, Automatic leaving the old font colour (or writing a made-up
    // one), and the same theme pick over two ranges growing styles.xml with duplicate fills.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    ed.dispatch_chrome(
        "home.fill-color=theme:4:0.39997558519241921",
        &target("H20"),
    )
    .unwrap();
    let one = fill_count(&styles_xml(&save_xlsx(ed.host(), FIXTURE).unwrap()));
    ed.dispatch_chrome(
        "home.fill-color=theme:4:0.39997558519241921",
        &target("J22"),
    )
    .unwrap();
    assert_eq!(
        fill_count(&styles_xml(&save_xlsx(ed.host(), FIXTURE).unwrap())),
        one,
        "same theme+tint is one fill"
    );
    ed.dispatch_chrome("home.fill-color=theme:4:-0.249977111117893", &target("L20"))
        .unwrap();
    assert_eq!(
        fill_count(&styles_xml(&save_xlsx(ed.host(), FIXTURE).unwrap())),
        one + 1,
        "a different tint is a different fill"
    );
    ed.dispatch_chrome("home.font-color=FF0000", &target("H20"))
        .unwrap();
    ed.dispatch_chrome("home.fill-color=none", &target("H20"))
        .unwrap();
    ed.dispatch_chrome("home.font-color=auto", &target("H20"))
        .unwrap();
    let host = XlsxHost::open(&save_xlsx(ed.host(), FIXTURE).unwrap()).unwrap();
    assert!(fill_fg(&host, 19, 7).is_none());
    assert!(font_color(&host, 19, 7).is_none());
    assert!(
        fill_fg(&host, 21, 9).is_some(),
        "the other cell keeps its fill"
    );
}

#[test]
fn a_colour_pick_is_one_undo_step_and_a_bad_one_changes_nothing() {
    // Catches: a range fill taking one undo step per cell, and a malformed choice defaulting to black or yellow
    // instead of being refused.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    let t = target("H20:J22");
    let before = save_xlsx(ed.host(), FIXTURE).unwrap();
    ed.dispatch_chrome("home.fill-color=theme:6:0.59999389629810485", &t)
        .unwrap();
    assert!(fill_fg(ed.host(), 19, 7).is_some() && fill_fg(ed.host(), 21, 9).is_some());
    ed.dispatch_chrome("edit.undo", &t).unwrap();
    assert!(fill_fg(ed.host(), 19, 7).is_none() && fill_fg(ed.host(), 21, 9).is_none());
    assert_eq!(save_xlsx(ed.host(), FIXTURE).unwrap(), before);
    for bad in [
        "home.fill-color=",
        "home.fill-color=GG0000",
        "home.fill-color=FF00",
        "home.fill-color=FFAA00AA",
        "home.fill-color=theme:12",
        "home.fill-color=theme:x",
        "home.fill-color=theme:4:2",
        "home.fill-color=theme:4:nan",
        "home.fill-color=theme:4:",
        "home.fill-color=auto",
        "home.font-color=none",
        "home.font-color=red",
    ] {
        assert!(
            ed.dispatch_chrome(bad, &t).is_err(),
            "{bad} must be refused"
        );
    }
    assert_eq!(save_xlsx(ed.host(), FIXTURE).unwrap(), before);
}

#[test]
fn catches_a_format_cells_theme_pick_saved_as_rgb_or_without_its_tint() {
    // Catches: the Format Cells dialog (Font colour, Fill background, pattern colour) sending the RGB a theme swatch
    // looks like instead of the theme index and tint, so the colour stops following the workbook's theme.
    let mut ed = EditorSession::open(FIXTURE).unwrap();
    let spec = serde_json::json!({
        "font": { "color": { "theme": 5, "tint": 0.3999755851924192 } },
        "fill": { "type": "pattern", "pattern": "solid", "fgColor": { "theme": 4, "tint": -0.249977111117893 } },
    });
    ed.dispatch_chrome(&format!("format.apply:{spec}"), &target("H20"))
        .unwrap();
    let host = XlsxHost::open(&save_xlsx(ed.host(), FIXTURE).unwrap()).unwrap();
    let font = font_color(&host, 19, 7).unwrap();
    assert_eq!(
        (font.theme, font.tint, font.rgb),
        (Some(5.0), Some(0.3999755851924192), None)
    );
    let fill = fill_fg(&host, 19, 7).unwrap();
    assert_eq!(
        (fill.theme, fill.tint, fill.rgb),
        (Some(4.0), Some(-0.249977111117893), None)
    );
}
