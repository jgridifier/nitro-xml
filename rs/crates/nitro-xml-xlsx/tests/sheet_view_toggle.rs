// SPDX-License-Identifier: MIT
//! View > Show (Gridlines, Headings) through the editor session, saved and reopened.
use nitro_xml_opc::opc::Package;
use nitro_xml_xlsx::editor::{ChromeEffect, EditorSession, SelectionTarget};
use nitro_xml_xlsx::{load_workbook_meta, parse_worksheet_at};

const PAGE_BREAK: &[u8] = include_bytes!("../../../../fixtures/real/xlsx/poi-49156.xlsx");
const PLAIN: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");

fn sheet_view_tag(saved: &[u8], index: usize) -> String {
    let meta = load_workbook_meta(saved).unwrap();
    let part = meta.sheets[index].part_name.clone().unwrap();
    let mut pkg = Package::open(saved).unwrap();
    let xml = pkg.text(&part).unwrap().unwrap();
    let Some(at) = xml.find("<sheetView ") else {
        return String::new();
    };
    xml[at..at + xml[at..].find('>').unwrap()].to_owned()
}

fn toggle(s: &mut EditorSession, id: &str) {
    let r = s
        .dispatch_chrome(id, &SelectionTarget::cell(0, 0, 0))
        .unwrap();
    assert!(matches!(r, ChromeEffect::Applied { .. }), "{id}: {r:?}");
}

#[test]
fn gridlines_toggle_keeps_the_rest_of_the_sheet_view() {
    // Catches: the rewritten <sheetView> dropping view="pageBreakPreview" (and other attributes the
    // model does not carry) when only Gridlines was toggled, or saving the old flag.
    let mut s = EditorSession::open(PAGE_BREAK).unwrap();
    assert!(
        !s.host().sheets[0].view.show_grid_lines,
        "fixture hides gridlines"
    );
    toggle(&mut s, "view.gridlines");
    assert!(s.host().sheets[0].view.show_grid_lines);
    let saved = s.save(PAGE_BREAK).unwrap();
    let tag = sheet_view_tag(&saved, 0);
    assert!(!tag.contains("showGridLines"), "{tag}");
    assert!(tag.contains("view=\"pageBreakPreview\""), "{tag}");
    assert!(tag.contains("zoomScale=\"75\""), "{tag}");
    assert!(tag.contains("tabSelected=\"1\""), "{tag}");

    // Back off again: the attribute returns, everything else is unchanged.
    toggle(&mut s, "view.gridlines");
    let saved = s.save(PAGE_BREAK).unwrap();
    let tag = sheet_view_tag(&saved, 0);
    assert!(tag.contains("showGridLines=\"0\""), "{tag}");
    assert!(tag.contains("view=\"pageBreakPreview\""), "{tag}");
}

#[test]
fn headings_and_gridlines_persist_per_sheet_and_undo() {
    // Catches: a View toggle leaking to other sheets, not reaching the saved sheetView attributes,
    // or surviving Undo (which would leave the document dirty with nothing to undo).
    let mut s = EditorSession::open(PLAIN).unwrap();
    toggle(&mut s, "view.gridlines");
    toggle(&mut s, "view.headings");
    assert!(!s.host().sheets[0].view.show_grid_lines);
    assert!(!s.host().sheets[0].view.show_headers);
    assert!(
        s.host().sheets[1].view.show_grid_lines,
        "other sheets untouched"
    );
    assert_eq!(s.host().dirty_sheets.len(), 1);

    let saved = s.save(PLAIN).unwrap();
    let tag = sheet_view_tag(&saved, 0);
    assert!(tag.contains("showGridLines=\"0\""), "{tag}");
    assert!(tag.contains("showRowColHeaders=\"0\""), "{tag}");
    let meta = load_workbook_meta(&saved).unwrap();
    let ws = parse_worksheet_at(&saved, &meta, 0).unwrap();
    assert!(!ws.view.show_grid_lines && !ws.view.show_headers);
    let other = parse_worksheet_at(&saved, &meta, 1).unwrap();
    assert!(other.view.show_grid_lines && other.view.show_headers);

    toggle(&mut s, "edit.undo");
    assert!(!s.host().sheets[0].view.show_grid_lines);
    assert!(s.host().sheets[0].view.show_headers);
    toggle(&mut s, "edit.undo");
    assert!(s.host().sheets[0].view.show_grid_lines);
    assert!(
        s.host().dirty_sheets.is_empty(),
        "undo clears the dirty sheet"
    );
    toggle(&mut s, "edit.redo");
    assert!(!s.host().sheets[0].view.show_grid_lines);
}

#[test]
fn formulas_gridline_colour_and_zoom_are_saved_and_reopen() {
    // Catches: Show Formulas / gridline colour / zoom edits that repaint but never reach the saved
    // sheetView (showFormulas, defaultGridColor+colorId, zoomScale), or an automatic colour left behind.
    let mut s = EditorSession::open(PLAIN).unwrap();
    toggle(&mut s, "view.formulas");
    toggle(&mut s, "view.gridcolor:10");
    s.apply_raw("setSheetView", serde_json::json!({"sheet": 0, "zoom": 150}))
        .unwrap();
    let saved = s.save(PLAIN).unwrap();
    let tag = sheet_view_tag(&saved, 0);
    assert!(tag.contains("showFormulas=\"1\""), "{tag}");
    assert!(
        tag.contains("defaultGridColor=\"0\" colorId=\"10\""),
        "{tag}"
    );
    assert!(tag.contains("zoomScale=\"150\""), "{tag}");
    let meta = load_workbook_meta(&saved).unwrap();
    let ws = parse_worksheet_at(&saved, &meta, 0).unwrap();
    assert_eq!(ws.view.show_formulas, Some(true));
    assert_eq!(ws.view.grid_color_id, Some(10));
    assert_eq!(ws.view.zoom, 150.0);
    let other = sheet_view_tag(&saved, 1);
    assert!(
        !other.contains("colorId") && !other.contains("showFormulas"),
        "{other}"
    );

    toggle(&mut s, "view.gridcolor:auto");
    toggle(&mut s, "view.formulas");
    let tag = sheet_view_tag(&s.save(PLAIN).unwrap(), 0);
    assert!(
        !tag.contains("colorId") && !tag.contains("defaultGridColor"),
        "{tag}"
    );
    assert!(!tag.contains("showFormulas"), "{tag}");
    // Undo walks the same steps back one at a time.
    toggle(&mut s, "edit.undo");
    assert_eq!(s.host().sheets[0].view.show_formulas, Some(true));
    toggle(&mut s, "edit.undo");
    assert_eq!(s.host().sheets[0].view.grid_color_id, Some(10));
    assert!(s
        .apply_raw(
            "setSheetView",
            serde_json::json!({"sheet": 0, "gridColorId": 999})
        )
        .is_err());
}
