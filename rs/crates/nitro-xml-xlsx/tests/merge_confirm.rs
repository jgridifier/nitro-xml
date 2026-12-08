// SPDX-License-Identifier: MIT
//! Merging keeps only the upper-left value, so a merge that would discard values is refused until it is confirmed.
mod common;

use common::workbook;
use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::model::DumpCellValue;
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

/// Every cell's value and the merges, as one comparable string.
fn state(host: &XlsxHost) -> String {
    let mut cells: Vec<String> = host.sheets[0]
        .cells
        .iter()
        .map(|c| match &c.value {
            // The same number, whether still raw text from the file or parsed by an edit's restore.
            DumpCellValue::NumberRaw(raw) => format!("{},{}=Number({raw})", c.row, c.col),
            DumpCellValue::Number(n) => format!("{},{}=Number({n})", c.row, c.col),
            v => format!("{},{}={v:?}", c.row, c.col),
        })
        .collect();
    cells.sort();
    format!("{cells:?} {:?}", host.sheets[0].merges)
}

fn merge(
    ed: &mut EditorSession,
    range: &str,
    mode: &str,
    confirm: Option<bool>,
) -> Result<(), String> {
    let mut args = json!({"sheet": 0, "range": range, "mode": mode});
    if let Some(c) = confirm {
        args["confirm"] = Value::Bool(c);
    }
    ed.apply_raw("mergeCells", args).map_err(|e| e.to_string())
}

fn undo(ed: &mut EditorSession) {
    ed.dispatch_chrome("edit.undo", &target("A1")).unwrap();
}

fn type_into(ed: &mut EditorSession, row: u32, col: u32, text: &str) {
    ed.apply_raw(
        "setCellInput",
        json!({"sheet": 0, "row": row, "col": col, "text": text}),
    )
    .unwrap();
}

#[test]
fn a_merge_that_would_discard_values_is_refused_until_confirmed_and_one_undo_restores_them() {
    // Catches: Merge Cells (or Format Cells' Merge cells) silently clearing every value but the top-left one, an
    // unconfirmed refusal that still changes cells, and a confirmed merge needing more than one undo.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    let before = state(ed.host());
    for mode in ["merge", "merge-center", "merge-across"] {
        let err = merge(&mut ed, "A1:B2", mode, None).unwrap_err();
        assert!(err.contains("merge_discards_values"), "{mode}: {err}");
        assert_eq!(
            state(ed.host()),
            before,
            "{mode}: a refused merge changed the sheet"
        );
    }
    // Excel's own answer is explicit: `confirm: false` is no confirmation.
    assert!(merge(&mut ed, "A1:B2", "merge", Some(false)).is_err());
    for chrome in ["home.merge-center", "home.merge-across", "home.merge-cells"] {
        let err = ed.dispatch_chrome(chrome, &target("A1:B2")).unwrap_err();
        assert!(
            err.to_string().contains("merge_discards_values"),
            "{chrome}: {err}"
        );
    }
    let err = ed
        .dispatch_chrome(
            r#"format.apply:{"alignment":{"wrapText":true},"merge":true}"#,
            &target("A1:B2"),
        )
        .unwrap_err();
    assert!(err.to_string().contains("merge_discards_values"), "{err}");
    assert_eq!(
        state(ed.host()),
        before,
        "a refused Format Cells OK changed the sheet"
    );

    merge(&mut ed, "A1:B2", "merge", Some(true)).unwrap();
    assert_eq!(ed.host().sheets[0].merges.len(), 1);
    undo(&mut ed);
    assert_eq!(
        state(ed.host()),
        before,
        "one undo must restore the discarded values"
    );

    ed.dispatch_chrome("home.merge-center:confirm", &target("A1:B2"))
        .unwrap();
    assert_eq!(ed.host().sheets[0].merges.len(), 1);
    undo(&mut ed);
    assert_eq!(state(ed.host()), before);
}

#[test]
fn an_empty_or_top_left_only_range_merges_without_confirm() {
    // Catches: the warning shown (or the merge refused) when nothing would be lost, which Excel merges silently.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    merge(&mut ed, "D1:E2", "merge", None).unwrap();
    type_into(&mut ed, 4, 3, "only me");
    merge(&mut ed, "D5:E6", "merge-center", None).unwrap();
    // A single cell is never a loss, whatever it holds.
    merge(&mut ed, "A1:A1", "merge", None).unwrap();
    assert_eq!(ed.host().sheets[0].merges.len(), 2);
}

#[test]
fn merge_across_judges_each_row_and_refuses_the_whole_range_at_once() {
    // Catches: Merge Across judging the whole block instead of each row (a value in a row's first cell is kept, so
    // it is no loss), and a refusal that merges the rows before the one that would lose data.
    let bytes = workbook("");
    let mut ed = EditorSession::open(&bytes).unwrap();
    // Left column filled, right column empty: every row keeps its first cell, nothing is lost.
    type_into(&mut ed, 0, 5, "a");
    type_into(&mut ed, 1, 5, "b");
    merge(&mut ed, "F1:G2", "merge-across", None).unwrap();
    assert_eq!(ed.host().sheets[0].merges.len(), 2);
    undo(&mut ed);
    // The second row loses G2, so the first row must not merge either.
    type_into(&mut ed, 1, 6, "lost");
    let before = state(ed.host());
    let err = merge(&mut ed, "F1:G2", "merge-across", None).unwrap_err();
    assert!(err.contains("merge_discards_values"), "{err}");
    assert_eq!(state(ed.host()), before);
    merge(&mut ed, "F1:G2", "merge-across", Some(true)).unwrap();
    assert_eq!(ed.host().sheets[0].merges.len(), 2);
}
