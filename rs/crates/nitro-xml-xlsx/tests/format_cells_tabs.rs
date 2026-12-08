// SPDX-License-Identifier: MIT
//! Format Cells, Alignment / Font / Fill tabs: OK is one `formatCells` command that reaches styles.xml the way
//! Excel writes it, reopens, and undoes in one step.
mod common;

use common::{part, workbook};
use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::editor::{number_dialog, EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::{CellStyle, Fill};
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

fn style(host: &XlsxHost, row: u32) -> CellStyle {
    let id = host.sheets[0]
        .cells
        .iter()
        .find(|c| c.row == row && c.col == 0)
        .and_then(|c| c.style_id);
    style_at(&host.workbook.styles, id).clone()
}

#[test]
fn every_property_applies_saves_reopens_and_undoes() {
    // Catches: a Format Cells property (rotation, shrink to fit, indent, accounting underline, super/subscript,
    // strikethrough, pattern fill, merge) that paints in the session but is dropped from styles.xml or the sheet,
    // or that Undo leaves behind.
    type Case = (&'static str, Value, fn(&CellStyle) -> bool);
    let cases: Vec<Case> = vec![
        (
            "rotation",
            json!({"alignment": {"textRotation": 135}}),
            |s| s.alignment.as_ref().and_then(|a| a.text_rotation) == Some(135.0),
        ),
        (
            "stacked",
            json!({"alignment": {"textRotation": 255}}),
            |s| s.alignment.as_ref().and_then(|a| a.text_rotation) == Some(255.0),
        ),
        ("shrink", json!({"alignment": {"shrinkToFit": true}}), |s| {
            s.alignment.as_ref().and_then(|a| a.shrink_to_fit) == Some(true)
        }),
        (
            "indent",
            json!({"alignment": {"horizontal": "distributed", "indent": 3, "vertical": "justify"}}),
            |s| {
                let Some(a) = s.alignment.as_ref() else {
                    return false;
                };
                (a.horizontal.as_deref(), a.indent, a.vertical.as_deref())
                    == (Some("distributed"), Some(3.0), Some("justify"))
            },
        ),
        (
            "across",
            json!({"alignment": {"horizontal": "centerContinuous", "wrapText": true}}),
            |s| {
                let Some(a) = s.alignment.as_ref() else {
                    return false;
                };
                a.horizontal.as_deref() == Some("centerContinuous") && a.wrap_text == Some(true)
            },
        ),
        (
            "font",
            json!({"font": {"strike": true, "underline": "doubleAccounting", "vertAlign": "subscript", "name": "Arial", "size": 14, "bold": true, "color": {"rgb": "FFFF0000"}}}),
            |s| {
                let f = &s.font;
                f.strike == Some(true)
                    && f.underline.as_deref() == Some("doubleAccounting")
                    && f.vert_align.as_deref() == Some("subscript")
                    && f.name.as_deref() == Some("Arial")
                    && f.size == Some(14.0)
                    && f.bold == Some(true)
                    && f.color.as_ref().and_then(|c| c.rgb.as_deref()) == Some("FFFF0000")
            },
        ),
        (
            "pattern",
            json!({"fill": {"type": "pattern", "pattern": "lightGrid", "fgColor": {"rgb": "FF0070C0"}, "bgColor": {"rgb": "FFFFFF00"}}}),
            |s| match &s.fill {
                Fill::Pattern {
                    pattern,
                    fg_color,
                    bg_color,
                } => {
                    pattern == "lightGrid"
                        && fg_color.as_ref().and_then(|c| c.rgb.as_deref()) == Some("FF0070C0")
                        && bg_color.as_ref().and_then(|c| c.rgb.as_deref()) == Some("FFFFFF00")
                }
                Fill::Gradient { .. } => false,
            },
        ),
    ];
    for (name, spec, check) in cases {
        let bytes = workbook("");
        let mut ed = EditorSession::open(&bytes).unwrap();
        apply(&mut ed, "A1:A2", spec).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            check(&style(ed.host(), 0)) && check(&style(ed.host(), 1)),
            "{name}: applied"
        );
        let saved = save_xlsx(ed.host(), &bytes).unwrap();
        let reopened = XlsxHost::open(&saved).unwrap();
        assert!(
            check(&style(&reopened, 0)) && check(&style(&reopened, 1)),
            "{name}: reopened"
        );
        ed.dispatch_chrome("edit.undo", &target("A1")).unwrap();
        let (a, b) = (style(ed.host(), 0), style(ed.host(), 1));
        assert!(
            !check(&a) && !check(&b),
            "{name}: one Undo restores both cells"
        );
        assert_eq!(
            a,
            style(&XlsxHost::open(&bytes).unwrap(), 0),
            "{name}: undone to the original style"
        );
    }
}

#[test]
fn merge_is_part_of_the_same_undo_step() {
    // Catches: OK running the merge and the format as two commands, so one Ctrl+Z leaves cells merged or formatted.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    apply(
        &mut ed,
        "A1:B2",
        json!({"alignment": {"wrapText": true}, "merge": true, "confirm": true}),
    )
    .unwrap();
    assert_eq!(ed.host().sheets[0].merges.len(), 1);
    let saved = save_xlsx(ed.host(), &bytes).unwrap();
    assert!(part(&saved, "xl/worksheets/sheet1.xml").contains("<mergeCell ref=\"A1:B2\""));
    ed.dispatch_chrome("edit.undo", &target("A1")).unwrap();
    assert!(ed.host().sheets[0].merges.is_empty());
    assert!(style(ed.host(), 0).alignment.is_none());
    // Unchecking Merge cells splits it again.
    apply(&mut ed, "A1:B2", json!({"merge": true, "confirm": true})).unwrap();
    apply(&mut ed, "A1:B2", json!({"merge": false})).unwrap();
    assert!(ed.host().sheets[0].merges.is_empty());
}

#[test]
fn styles_are_pooled_on_save() {
    // Catches: each OK adding its own xf, font and fill to styles.xml, so a sheet formatted range by range saves
    // hundreds of identical entries (Excel opens the file but it bloats, and style limits come near).
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    let spec = json!({
        "font": {"strike": true, "name": "Arial"},
        "fill": {"type": "pattern", "pattern": "lightGrid", "fgColor": {"rgb": "FF0070C0"}},
        "alignment": {"textRotation": 45, "wrapText": true},
    });
    for range in ["A1:A2", "A3", "B1:B4", "A5"] {
        apply(&mut ed, range, spec.clone()).unwrap();
    }
    // The same properties set on cells that had other formats first: still one xf per distinct style.
    apply(&mut ed, "A10", json!({"font": {"bold": true}})).unwrap();
    apply(&mut ed, "A10", spec.clone()).unwrap();
    apply(&mut ed, "A11", json!({"font": {"bold": true}})).unwrap();
    apply(&mut ed, "A11", spec).unwrap();
    let saved = save_xlsx(ed.host(), &bytes).unwrap();
    let styles = part(&saved, "xl/styles.xml");
    let count = |tag: &str| {
        let at = styles
            .find(&format!("<{tag} count=\""))
            .unwrap_or_else(|| panic!("{tag}: {styles}"));
        let rest = &styles[at + tag.len() + 9..];
        rest[..rest.find('"').unwrap()].parse::<usize>().unwrap()
    };
    // Default, struck/Arial/lightGrid, bold alone (the step on the way to A10 and A11) and bold + the rest.
    assert_eq!(count("cellXfs"), 4, "{styles}");
    assert_eq!(count("fonts"), 4, "{styles}");
    assert_eq!(count("fills"), 3, "{styles}");
    let xfs = styles
        .split("<cellXfs")
        .nth(1)
        .unwrap()
        .split("</cellXfs>")
        .next()
        .unwrap();
    let mut seen = std::collections::HashSet::new();
    for xf in xfs.split("<xf ").skip(1) {
        assert!(seen.insert(xf), "duplicate xf {xf}");
    }
}

#[test]
fn values_excel_cannot_store_are_refused_and_change_nothing() {
    // Catches: a bad host value stored anyway (rotation 181, a made-up alignment, a pattern Excel does not have,
    // wrap and shrink together) and writing a styles.xml Excel reports as damaged, or silently read as a default.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    let before = ed.host().workbook.styles.len();
    for bad in [
        json!({"alignment": {"textRotation": 181}}),
        json!({"alignment": {"textRotation": 45.5}}),
        json!({"alignment": {"horizontal": "centre"}}),
        json!({"alignment": {"vertical": "middle"}}),
        json!({"alignment": {"indent": -1}}),
        json!({"alignment": {"wrapText": true, "shrinkToFit": true}}),
        json!({"alignment": {"wrapText": "yes"}}),
        json!({"alignment": {"rotation": 10}}),
        json!({"font": {"underline": "wavy"}}),
        json!({"font": {"size": 0}}),
        json!({"font": {"size": 500}}),
        json!({"font": {"vertAlign": "up"}}),
        json!({"font": {"color": {"rgb": "red"}}}),
        json!({"fill": {"type": "pattern", "pattern": "dots"}}),
        json!({"fill": {"type": "pattern"}}),
        json!({"fill": {"type": "pattern", "pattern": "solid", "fgColor": {"theme": 99}}}),
        json!({"merge": "yes"}),
        // A good field next to a bad one: neither applies.
        json!({"font": {"bold": true}, "alignment": {"textRotation": 200}}),
    ] {
        let err = apply(&mut ed, "A1:A2", bad.clone()).expect_err(&bad.to_string());
        assert!(!err.is_empty(), "{bad}");
        assert_eq!(
            ed.host().workbook.styles.len(),
            before,
            "{bad}: no style interned"
        );
        assert_eq!(style(ed.host(), 0).font.bold, None, "{bad}");
    }
    assert!(ed.host().sheets[0].merges.is_empty());
}

#[test]
fn a_mixed_selection_reports_mixed_and_only_changed_fields_apply() {
    // Catches: the dialog showing the active cell's value for a mixed selection (and OK then overwriting the other
    // cells), instead of Excel's indeterminate state with untouched fields left alone.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    apply(
        &mut ed,
        "A1",
        json!({"font": {"bold": true}, "alignment": {"wrapText": true}}),
    )
    .unwrap();
    apply(&mut ed, "A2", json!({"alignment": {"wrapText": true}, "fill": {"type": "pattern", "pattern": "solid", "fgColor": {"rgb": "FF00B050"}}})).unwrap();
    let state = number_dialog(ed.host(), &target("A1:A2"), "").unwrap()["state"].clone();
    assert_eq!(state["bold"], json!({"mixed": true}));
    assert_eq!(state["wrapText"], json!({"v": true}));
    assert_eq!(state["fill"], json!({"mixed": true}));
    assert_eq!(state["italic"], json!({"v": false}));
    let one = number_dialog(ed.host(), &target("A2"), "").unwrap()["state"].clone();
    assert_eq!(one["fill"]["v"]["background"], json!("00B050"));
    // Only the changed field applies: the fill each cell had is kept.
    apply(&mut ed, "A1:A2", json!({"font": {"italic": true}})).unwrap();
    assert_eq!(style(ed.host(), 0).font.bold, Some(true));
    assert_eq!(style(ed.host(), 1).font.bold, None);
    assert!(
        matches!(style(ed.host(), 1).fill, Fill::Pattern { ref pattern, .. } if pattern == "solid")
    );
    assert_eq!(style(ed.host(), 1).font.italic, Some(true));
}

#[test]
fn unchecking_a_property_clears_it() {
    // Catches: a null in the patch (an unchecked Strikethrough, Wrap text or Bold in the dialog) being dropped before
    // the merge, so the property can be turned on but never off.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    apply(&mut ed, "A1", json!({"font": {"strike": true, "bold": true}, "alignment": {"wrapText": true, "textRotation": 45}})).unwrap();
    apply(
        &mut ed,
        "A1",
        json!({"font": {"strike": null}, "alignment": {"wrapText": null, "textRotation": null}}),
    )
    .unwrap();
    let s = style(ed.host(), 0);
    assert_eq!(s.font.strike, None);
    assert_eq!(s.font.bold, Some(true), "untouched stays");
    assert!(s.alignment.is_none(), "{:?}", s.alignment);
}

#[test]
fn a_whole_column_is_formatted_through_its_column_style_and_undoes_in_one_step() {
    // Catches: Format Cells on a whole column writing a million cells or only the stored ones (new cells typed later
    // would look unformatted), or its Undo leaving the column style behind.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    apply(
        &mut ed,
        "B:B",
        json!({"font": {"strike": true}, "alignment": {"wrapText": true}}),
    )
    .unwrap();
    let saved = save_xlsx(ed.host(), &bytes).unwrap();
    let sheet = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(
        sheet.contains("<col min=\"2\" max=\"2\"") && sheet.contains("style=\""),
        "{sheet}"
    );
    assert!(sheet.len() < 20_000, "no million cells: {}", sheet.len());
    ed.dispatch_chrome("edit.undo", &target("A1")).unwrap();
    let after = part(
        &save_xlsx(ed.host(), &bytes).unwrap(),
        "xl/worksheets/sheet1.xml",
    );
    assert!(!after.contains("<col min=\"2\" max=\"2\""), "{after}");
}

#[test]
fn a_column_over_a_styled_row_undoes_the_cells_it_created() {
    // Catches: Format Cells on a whole column creating cells where it crosses a styled row, and Undo restoring only
    // the stored cells (the crossing cell and the column style stay).
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    apply(&mut ed, "30:30", json!({"font": {"strike": true}})).unwrap();
    let one = part(
        &save_xlsx(ed.host(), &bytes).unwrap(),
        "xl/worksheets/sheet1.xml",
    );
    apply(&mut ed, "D:D", json!({"alignment": {"wrapText": true}})).unwrap();
    ed.dispatch_chrome("edit.undo", &target("A1")).unwrap();
    let back = part(
        &save_xlsx(ed.host(), &bytes).unwrap(),
        "xl/worksheets/sheet1.xml",
    );
    assert_eq!(one, back);
}

#[test]
fn a_malformed_format_apply_payload_is_refused_by_name_and_changes_nothing() {
    // Catches: a `format.apply:` payload that is not valid JSON (or not an object) read as an empty spec, so the
    // host's mistake is dropped silently instead of being refused.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    let before = format!("{:?}", ed.host().sheets[0].cells);
    for payload in ["{not json", "[1,2]", "\"merge\"", ""] {
        let err = ed
            .dispatch_chrome(&format!("format.apply:{payload}"), &target("A1:B2"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("format.apply"), "{payload}: {err}");
    }
    assert_eq!(format!("{:?}", ed.host().sheets[0].cells), before);
}
