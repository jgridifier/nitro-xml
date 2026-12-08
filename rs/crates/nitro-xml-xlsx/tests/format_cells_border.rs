// SPDX-License-Identifier: MIT
//! Format Cells, Border and Protection tabs: OK is one `formatCells` command that reaches styles.xml the way
//! Excel writes it, reopens, and undoes in one step.
mod common;

use common::{part, workbook};
use nitro_xml_xlsx::edit::border_spec::LINE_STYLES;
use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::editor::{number_dialog, EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::{Border, CellStyle};
use nitro_xml_xlsx::styles::style_at;
use nitro_xml_xlsx::write::save_xlsx;
use serde_json::{json, Value};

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

fn apply(ed: &mut EditorSession, range: &str, spec: Value) -> Result<(), String> {
    ed.dispatch_chrome(&format!("format.apply:{spec}"), &target(range))
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn style(host: &XlsxHost, row: u32, col: u32) -> CellStyle {
    let id = host.sheets[0]
        .cells
        .iter()
        .find(|c| c.row == row && c.col == col)
        .and_then(|c| c.style_id);
    style_at(&host.workbook.styles, id).clone()
}

fn border(host: &XlsxHost, row: u32, col: u32) -> Border {
    style(host, row, col).border
}

fn edge_style(e: &Option<nitro_xml_xlsx::model::BorderEdge>) -> Option<&str> {
    e.as_ref().map(|e| e.style.as_str())
}

fn thick() -> Value {
    json!({"style": "thick", "color": {"rgb": "FFFF0000"}})
}

fn count(styles: &str, tag: &str) -> usize {
    let at = styles
        .find(&format!("<{tag} count=\""))
        .unwrap_or_else(|| panic!("{tag}: {styles}"));
    let rest = &styles[at + tag.len() + 9..];
    rest[..rest.find('"').unwrap()].parse().unwrap()
}

#[test]
fn every_line_style_and_every_edge_saves_and_reopens() {
    // Catches: a line style or an edge that paints in the session but is dropped or renamed on its way to
    // styles.xml (the inside edges and diagonals are separate code from the perimeter).
    let edges = [
        "top",
        "bottom",
        "left",
        "right",
        "insideHorizontal",
        "insideVertical",
        "diagonalUp",
        "diagonalDown",
    ];
    for line in LINE_STYLES {
        for edge in edges {
            let bytes = workbook("");
            let mut ed = EditorSession::open(&bytes).unwrap();
            let mut spec = serde_json::Map::new();
            spec.insert(edge.into(), json!({"style": line}));
            apply(&mut ed, "A1:B2", json!({ "border": spec }))
                .unwrap_or_else(|e| panic!("{line} {edge}: {e}"));
            let saved = save_xlsx(ed.host(), &bytes).unwrap();
            let reopened = XlsxHost::open(&saved).unwrap();
            let seen = |row, col| border(&reopened, row, col);
            let (a1, b2) = (seen(0, 0), seen(1, 1));
            let ok = match edge {
                "top" => edge_style(&a1.top) == Some(line) && a1.bottom.is_none(),
                "bottom" => edge_style(&b2.bottom) == Some(line) && a1.bottom.is_none(),
                "left" => edge_style(&a1.left) == Some(line) && a1.right.is_none(),
                "right" => edge_style(&b2.right) == Some(line) && a1.right.is_none(),
                "insideHorizontal" => {
                    edge_style(&a1.bottom) == Some(line) && edge_style(&b2.top) == Some(line)
                }
                "insideVertical" => {
                    edge_style(&a1.right) == Some(line) && edge_style(&b2.left) == Some(line)
                }
                "diagonalUp" => {
                    edge_style(&a1.diagonal) == Some(line)
                        && a1.diagonal_up == Some(true)
                        && a1.diagonal_down.is_none()
                }
                _ => {
                    edge_style(&a1.diagonal) == Some(line)
                        && a1.diagonal_down == Some(true)
                        && a1.diagonal_up.is_none()
                }
            };
            assert!(ok, "{line} {edge}: {a1:?} {b2:?}");
        }
    }
}

#[test]
fn outline_and_inside_map_to_the_perimeter_and_the_shared_edges_of_a_3x3_range() {
    // Catches: Outline drawing every cell's four sides (an inner grid), or Inside drawing the perimeter too.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    apply(
        &mut ed,
        "A1:C3",
        json!({"border": {"top": thick(), "bottom": thick(), "left": thick(), "right": thick()}}),
    )
    .unwrap();
    for row in 0..3 {
        for col in 0..3 {
            let b = border(ed.host(), row, col);
            assert_eq!(b.top.is_some(), row == 0, "top {row},{col}");
            assert_eq!(b.bottom.is_some(), row == 2, "bottom {row},{col}");
            assert_eq!(b.left.is_some(), col == 0, "left {row},{col}");
            assert_eq!(b.right.is_some(), col == 2, "right {row},{col}");
        }
    }
    // Inside on top of the outline: the centre cell is boxed, the perimeter keeps only its outline.
    apply(
        &mut ed,
        "A1:C3",
        json!({"border": {"insideHorizontal": {"style": "thin"}, "insideVertical": {"style": "thin"}}}),
    )
    .unwrap();
    for row in 0..3 {
        for col in 0..3 {
            let b = border(ed.host(), row, col);
            assert_eq!(
                edge_style(&b.top),
                Some(if row == 0 { "thick" } else { "thin" }),
                "top {row},{col}"
            );
            assert_eq!(
                edge_style(&b.bottom),
                Some(if row == 2 { "thick" } else { "thin" }),
                "bottom {row},{col}"
            );
            assert_eq!(
                edge_style(&b.left),
                Some(if col == 0 { "thick" } else { "thin" }),
                "left {row},{col}"
            );
            assert_eq!(
                edge_style(&b.right),
                Some(if col == 2 { "thick" } else { "thin" }),
                "right {row},{col}"
            );
        }
    }
    // Clearing the outline leaves the inside lines.
    apply(
        &mut ed,
        "A1:C3",
        json!({"border": {"top": null, "bottom": null, "left": null, "right": null}}),
    )
    .unwrap();
    let corner = border(ed.host(), 0, 0);
    assert!(corner.top.is_none() && corner.left.is_none());
    assert_eq!(edge_style(&corner.right), Some("thin"));
    // Only cells inside the range change.
    assert!(border(ed.host(), 3, 0).top.is_none());
}

#[test]
fn colour_is_written_and_a_diagonal_pair_shares_one_line() {
    // Catches: the picked colour lost on the way to the border (always black), and the two diagonals written as
    // two lines when the file keeps one `<diagonal>` with both direction flags.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    let line = json!({"style": "thick", "color": {"rgb": "FFFF0000"}});
    apply(
        &mut ed,
        "A1",
        json!({"border": {"top": line, "diagonalUp": line, "diagonalDown": line}}),
    )
    .unwrap();
    let saved = save_xlsx(ed.host(), &bytes).unwrap();
    let styles = part(&saved, "xl/styles.xml");
    assert!(
        styles.contains("<border diagonalUp=\"1\" diagonalDown=\"1\"><left/><right/><top style=\"thick\"><color rgb=\"FFFF0000\"/></top><bottom/><diagonal style=\"thick\"><color rgb=\"FFFF0000\"/></diagonal></border>"),
        "{styles}"
    );
    // Turning one direction off keeps the other.
    apply(&mut ed, "A1", json!({"border": {"diagonalUp": null}})).unwrap();
    let b = border(ed.host(), 0, 0);
    assert_eq!((b.diagonal_up, b.diagonal_down), (None, Some(true)));
    assert!(b.diagonal.is_some());
    // And the last one takes the line with it.
    apply(&mut ed, "A1", json!({"border": {"diagonalDown": null}})).unwrap();
    let b = border(ed.host(), 0, 0);
    assert!(b.diagonal.is_none() && b.diagonal_down.is_none());
    // Automatic and theme colours.
    apply(&mut ed, "A2", json!({"border": {"left": {"style": "thin", "color": {"auto": true}}, "right": {"style": "thin", "color": {"theme": 4, "tint": 0.4}}}})).unwrap();
    let b = border(ed.host(), 1, 0);
    assert_eq!(b.left.unwrap().color.unwrap().auto, Some(true));
    assert_eq!(b.right.unwrap().color.unwrap().theme, Some(4.0));
}

#[test]
fn applying_the_same_border_twice_adds_no_entries() {
    // Catches: each OK appending its own border and xf to styles.xml, so a sheet formatted range by range bloats
    // with identical entries.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    let spec =
        json!({"border": {"top": thick(), "bottom": thick(), "left": thick(), "right": thick()}});
    for range in ["A1:A3", "B1", "A1:A3", "D4", "B1"] {
        apply(&mut ed, range, spec.clone()).unwrap();
    }
    let saved = save_xlsx(ed.host(), &bytes).unwrap();
    let styles = part(&saved, "xl/styles.xml");
    // Default; the column's top, middle and bottom cells; a boxed single cell. No more, however often it is applied.
    assert_eq!(count(&styles, "borders"), 5, "{styles}");
    assert_eq!(count(&styles, "cellXfs"), 5, "{styles}");
    let borders = styles
        .split("<borders")
        .nth(1)
        .unwrap()
        .split("</borders>")
        .next()
        .unwrap();
    let mut seen = std::collections::HashSet::new();
    for b in borders.split("<border").skip(1) {
        assert!(seen.insert(b), "duplicate border {b}");
    }
}

#[test]
fn protection_is_written_omitted_at_defaults_and_mixed_cells_stay() {
    // Catches: a default Locked / not Hidden written as `<protection locked="1" hidden="0"/>` (every cell then gets
    // its own xf), Hidden or Locked lost on save, and an untouched indeterminate checkbox overwriting cells.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    apply(&mut ed, "A1:A2", json!({"protection": {"locked": false}})).unwrap();
    apply(&mut ed, "A2", json!({"protection": {"hidden": true}})).unwrap();
    let saved = save_xlsx(ed.host(), &bytes).unwrap();
    let styles = part(&saved, "xl/styles.xml");
    assert!(
        styles.contains("applyProtection=\"1\"><protection locked=\"0\"/></xf>"),
        "{styles}"
    );
    assert!(
        styles.contains("<protection locked=\"0\" hidden=\"1\"/>"),
        "{styles}"
    );
    let reopened = XlsxHost::open(&saved).unwrap();
    assert_eq!(
        style(&reopened, 1, 0).protection.unwrap().hidden,
        Some(true)
    );
    // The dialog sees Locked unchecked on both, Hidden mixed.
    let state = number_dialog(ed.host(), &target("A1:A2"), "").unwrap()["state"].clone();
    assert_eq!(state["locked"], json!({"v": false}));
    assert_eq!(state["hidden"], json!({"mixed": true}));
    let other = number_dialog(ed.host(), &target("A3"), "").unwrap()["state"].clone();
    assert_eq!(
        other["locked"],
        json!({"v": true}),
        "cells are locked by default"
    );
    // Only Locked was touched: each cell keeps its own Hidden.
    apply(&mut ed, "A1:A2", json!({"protection": {"locked": true}})).unwrap();
    assert!(
        style(ed.host(), 0, 0).protection.is_none(),
        "all defaults: no protection at all"
    );
    assert_eq!(
        style(ed.host(), 1, 0).protection.unwrap().hidden,
        Some(true)
    );
    let styles = part(&save_xlsx(ed.host(), &bytes).unwrap(), "xl/styles.xml");
    assert!(!styles.contains("locked=\"1\""), "{styles}");
    assert!(!styles.contains("hidden=\"0\""), "{styles}");
}

#[test]
fn a_mixed_selection_shows_an_edge_set_only_when_every_cell_has_it() {
    // Catches: the dialog showing the active cell's border for a selection whose other cells differ, so OK then
    // toggles the edge off (or on) for cells the person never saw.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    apply(&mut ed, "A1:B1", json!({"border": {"top": thick()}})).unwrap();
    apply(
        &mut ed,
        "A2",
        json!({"border": {"bottom": {"style": "thin"}}}),
    )
    .unwrap();
    let state = |range: &str| {
        number_dialog(ed.host(), &target(range), "").unwrap()["state"]["border"].clone()
    };
    let both = state("A1:B1");
    assert_eq!(
        both["top"]["v"],
        json!({"style": "thick", "color": "FF0000"})
    );
    assert_eq!(both["bottom"], json!({"v": null}));
    assert_eq!(both["insideVertical"], json!({"v": null}));
    assert_eq!(
        (both["rows"].clone(), both["cols"].clone()),
        (json!(1), json!(2))
    );
    let mixed = state("A1:B2");
    assert_eq!(
        mixed["top"]["v"]["style"],
        json!("thick"),
        "A1 and B1 both have it"
    );
    assert_eq!(
        mixed["bottom"],
        json!({"mixed": true}),
        "only A2 has a bottom line"
    );
    assert_eq!(state("A2")["bottom"]["v"]["style"], json!("thin"));
    // A line shared by two rows counts from both sides: A2's bottom is not A1's.
    assert_eq!(state("A1:A3")["insideHorizontal"], json!({"mixed": true}));
}

#[test]
fn bad_border_and_protection_arguments_are_refused_with_codes_and_change_nothing() {
    // Catches: an unknown style or edge, a non-boolean flag or an inside edge on a single cell read as a default
    // (a thin line, no edge, false) or stored, instead of refused by name.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    let before = ed.host().workbook.styles.len();
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "A1:B2",
            json!({"border": {"top": {"style": "wavy"}}}),
            "border_unknown_style",
        ),
        (
            "A1:B2",
            json!({"border": {"top": {"style": "none"}}}),
            "border_unknown_style",
        ),
        (
            "A1:B2",
            json!({"border": {"top": {}}}),
            "border_unknown_style",
        ),
        (
            "A1:B2",
            json!({"border": {"middle": {"style": "thin"}}}),
            "border_unknown_edge",
        ),
        (
            "A1:B2",
            json!({"border": {"top": "thin"}}),
            "border_bad_edge",
        ),
        (
            "A1:B2",
            json!({"border": {"top": {"style": "thin", "width": 2}}}),
            "border_bad_edge",
        ),
        ("A1:B2", json!({"border": []}), "border_bad_edge"),
        (
            "A1:B2",
            json!({"border": {"top": {"style": "thin", "color": {"rgb": "red"}}}}),
            "border_bad_color",
        ),
        (
            "A1:B2",
            json!({"border": {"top": {"style": "thin", "color": "red"}}}),
            "border_bad_color",
        ),
        (
            "A1:B2",
            json!({"border": {"diagonalUp": {"style": "thin"}, "diagonalDown": {"style": "thick"}}}),
            "border_diagonal_conflict",
        ),
        (
            "A1",
            json!({"border": {"insideHorizontal": {"style": "thin"}}}),
            "border_no_inside_edge",
        ),
        (
            "A1:A3",
            json!({"border": {"insideVertical": {"style": "thin"}}}),
            "border_no_inside_edge",
        ),
        (
            "1:1048576",
            json!({"border": {"top": {"style": "thin"}}}),
            "borders_whole_sheet",
        ),
        (
            "A1",
            json!({"protection": {"locked": "no"}}),
            "protection_bad_flag",
        ),
        (
            "A1",
            json!({"protection": {"hidden": 1}}),
            "protection_bad_flag",
        ),
        (
            "A1",
            json!({"protection": {"formulaHidden": true}}),
            "protection_unknown_field",
        ),
        // A good property next to a bad one: neither applies.
        (
            "A1",
            json!({"font": {"bold": true}, "border": {"top": {"style": "wavy"}}}),
            "border_unknown_style",
        ),
    ];
    for (range, spec, code) in cases {
        let err = apply(&mut ed, range, spec.clone()).expect_err(&spec.to_string());
        assert!(
            err.contains(code) || err.contains(&code.replace('_', " ")),
            "{spec}: {err}"
        );
        assert_eq!(
            ed.host().workbook.styles.len(),
            before,
            "{spec}: no style interned"
        );
        assert_eq!(style(ed.host(), 0, 0).font.bold, None, "{spec}");
    }
}

#[test]
fn a_whole_column_border_goes_through_the_column_style_and_one_undo_restores_the_bytes() {
    // Catches: Border on a whole column writing a million cells, losing the outline edges that live on the first
    // and last row, or Undo leaving any of it behind (OK, the border and the protection are one step).
    let bytes = workbook("");
    let original = save_xlsx(&XlsxHost::open(&bytes).unwrap(), &bytes).unwrap();
    let mut ed = EditorSession::open(&bytes).unwrap();
    apply(
        &mut ed,
        "B:B",
        json!({"border": {"left": thick(), "right": thick(), "top": thick(), "bottom": thick()}, "protection": {"locked": false}}),
    )
    .unwrap();
    let saved = save_xlsx(ed.host(), &bytes).unwrap();
    let sheet = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(
        sheet.contains("<col min=\"2\" max=\"2\"") && sheet.len() < 20_000,
        "{}",
        sheet.len()
    );
    let reopened = XlsxHost::open(&saved).unwrap();
    assert!(
        border(&reopened, 0, 1).top.is_some(),
        "row 1 carries the top edge"
    );
    assert!(border(&reopened, 4, 1).top.is_none());
    ed.dispatch_chrome("edit.undo", &target("A1")).unwrap();
    assert_eq!(save_xlsx(ed.host(), &bytes).unwrap(), original);
    // A block: the same.
    apply(
        &mut ed,
        "A1:C3",
        json!({"border": {"top": thick()}, "protection": {"hidden": true}, "font": {"bold": true}}),
    )
    .unwrap();
    ed.dispatch_chrome("edit.undo", &target("A1")).unwrap();
    assert_eq!(save_xlsx(ed.host(), &bytes).unwrap(), original);
}
