// SPDX-License-Identifier: MIT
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
