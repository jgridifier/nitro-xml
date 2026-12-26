// SPDX-License-Identifier: MIT
//! What the live grid paints for spilled text at a freeze line and for the cell being edited.
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::render::{
    paint_grid_frame_with_hints, EditOverlay, EditorPaintHints, GridPaintViewport,
};

fn session() -> EditorSession {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../fixtures/generated/xlsx/cells_1k.xlsx"
    ))
    .unwrap();
    EditorSession::open(&bytes).unwrap()
}

/// Every string the frame interned: class names, texts, styles and ids.
fn painted(session: &EditorSession, frozen_cols: u32, edit: Option<EditOverlay>) -> Vec<String> {
    let host = session.host();
    let sheets: Vec<Option<_>> = host.sheets.iter().cloned().map(Some).collect();
    let viewport = GridPaintViewport {
        scroll_x: 0,
        scroll_y: 0,
        width: 900,
        height: 600,
        frozen_rows: 0,
        frozen_cols,
        zoom_pct: None,
        gridlines: None,
        headings: None,
        hide_pivots: false,
    };
    let mut strings = Vec::new();
    let mut intern = |s: &str| {
        strings.push(s.to_owned());
        (strings.len() - 1) as u32
    };
    let hints = EditorPaintHints {
        edit,
        ..EditorPaintHints::default()
    };
    let _ = paint_grid_frame_with_hints(
        &mut intern,
        &host.workbook,
        host.sheet(0).unwrap(),
        0,
        &sheets,
        &viewport,
        &hints,
    );
    strings
}

#[test]
fn a_title_runs_on_past_the_freeze_line() {
    // Catches: #1476, text spilling from a frozen column cut off at the freeze line. Text that stays on its own side
    // of the line, or a sheet with no frozen column, needs no second piece.
    let mut s = session();
    let ids = |frozen: u32, s: &EditorSession| {
        painted(s, frozen, None)
            .into_iter()
            .filter(|t| t.starts_with("spill-"))
            .collect::<Vec<_>>()
    };
    s.apply_raw(
        "setCellBlock",
        serde_json::json!({"sheet": 0, "row": 0, "col": 0, "rows": [[
            "Project Atlas - Integrated 3-Statement Model ($ in millions)", "", "", "", "", "", "", "", "", ""]]}),
    )
    .unwrap();
    assert_eq!(ids(1, &s), ["spill-A1"]);
    assert!(ids(0, &s).is_empty(), "no frozen column");
}

#[test]
fn the_cell_editor_looks_like_its_cell() {
    // Catches: the in-cell editor drawn in a fixed small font on white, so the text jumped and changed on F2 and on Enter.
    let mut s = session();
    let target = SelectionTarget::cell(0, 1, 1);
    s.dispatch_chrome("home.bold", &target).unwrap();
    s.dispatch_chrome("home.fill-color:FFFF00", &target)
        .unwrap();
    let edit = EditOverlay {
        row: 1,
        col: 1,
        text: "abc".into(),
        caret: 3,
        anchor: 3,
        suggestions: Vec::new(),
        suggestion: 0,
        tooltip: None,
        tokens: Vec::new(),
    };
    let strings = painted(&s, 0, Some(edit));
    assert!(strings
        .iter()
        .any(|t| t.starts_with("bold ") && t.contains("Calibri")));
    assert!(!strings
        .iter()
        .any(|t| t == "13px Calibri,Carlito,sans-serif"));
}
