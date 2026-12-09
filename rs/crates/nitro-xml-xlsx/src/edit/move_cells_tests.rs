// SPDX-License-Identifier: MIT
use super::*;
use crate::editor::{EditorSession, SelectionTarget};
use crate::model::{DumpCellValue, HyperlinkInfo};

/// Sheet 0 of cells_1k emptied, plus a second sheet named `Other`.
fn session() -> EditorSession {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
    let mut s = EditorSession::open(&std::fs::read(path).expect("fixture")).expect("open");
    let host = s.host_mut();
    host.carried = Some(Default::default());
    let sheet = host.sheet_mut(0).expect("sheet");
    sheet.replace_cells(Vec::new());
    sheet.conditional_formats.clear();
    sheet.data_validations.clear();
    sheet.hyperlinks.clear();
    sheet.comment_addresses.clear();
    sheet.drawings.clear();
    sheet.merges.clear();
    s.apply_raw("addSheet", json!({ "name": "Other" }))
        .expect("add sheet");
    s
}

fn put(s: &mut EditorSession, sheet: u32, at: &str, text: &str) {
    let a = parse_range(at).expect("address").start;
    s.apply_raw(
        "setCellInput",
        json!({ "sheet": sheet, "row": a.row, "col": a.col, "text": text }),
    )
    .expect("write");
}

fn mv_to(
    s: &mut EditorSession,
    from: u32,
    to: u32,
    range: &str,
    at: &str,
) -> Result<(), EditError> {
    let a = parse_range(at).expect("address").start;
    s.apply_raw(
        "moveCells",
        json!({ "sheet": from, "toSheet": to, "range": range, "row": a.row, "col": a.col }),
    )
}

fn mv(s: &mut EditorSession, range: &str, at: &str) -> Result<(), EditError> {
    mv_to(s, 0, 0, range, at)
}

fn input(s: &EditorSession, sheet: u32, at: &str) -> String {
    let a = parse_range(at).expect("address").start;
    s.input_text(sheet, a.row, a.col)
}

fn number(s: &EditorSession, sheet: u32, at: &str) -> Option<f64> {
    let a = parse_range(at).expect("address").start;
    let cell = s
        .host()
        .sheet(sheet)
        .ok()?
        .cells
        .iter()
        .find(|c| c.row == a.row && c.col == a.col)?;
    match cell.value {
        DumpCellValue::Number(n) => Some(n),
        _ => None,
    }
}

fn history(s: &mut EditorSession, id: &str) {
    s.dispatch_chrome(id, &SelectionTarget::cell(0, 0, 0))
        .expect("history step");
}

fn code(r: Result<(), EditError>) -> String {
    r.expect_err("must refuse").to_string()
}

fn spec(rect: MoveRect) -> MoveSpec {
    MoveSpec {
        sheet: "Sheet1".into(),
        to_sheet: "Other".into(),
        rect,
    }
}

#[test]
fn catches_cut_paste_leaving_formulas_on_the_old_cells_or_shifting_outside_refs() {
    // Catches: #1190, a cut-paste that kept `=A3*10` after moving A3:B3, and an outside formula, a range partly in
    // the block or a relative reference outside the block following the move like a copy would.
    let mut s = session();
    put(&mut s, 0, "A1", "1");
    put(&mut s, 0, "A2", "2");
    put(&mut s, 0, "A3", "3");
    put(&mut s, 0, "B1", "=A3+A1");
    put(&mut s, 0, "C1", "=SUM(A1:A2)");
    put(&mut s, 0, "C2", "=SUM(A1:A3)");
    mv(&mut s, "A1:B2", "E5").expect("move");
    assert_eq!(input(&s, 0, "F5"), "=A3+E5");
    assert_eq!(input(&s, 0, "C1"), "=SUM(E5:E6)");
    assert_eq!(input(&s, 0, "C2"), "=SUM(A1:A3)");
    assert_eq!(input(&s, 0, "A1"), "");
    assert_eq!(number(&s, 0, "F5"), Some(4.0));
}

#[test]
fn catches_overwritten_refs_surviving_and_undo_not_restoring_both_sides() {
    // Catches: a reference to an overwritten destination cell reading the moved value instead of #REF!, and an undo
    // that left the formulas rewritten.
    let mut s = session();
    put(&mut s, 0, "A1", "1");
    put(&mut s, 0, "D9", "7");
    put(&mut s, 0, "B1", "=D9+A1");
    mv(&mut s, "A1", "D9").expect("move");
    assert_eq!(input(&s, 0, "B1"), "=#REF!+D9");
    history(&mut s, "edit.undo");
    assert_eq!(input(&s, 0, "B1"), "=D9+A1");
    assert_eq!(input(&s, 0, "D9"), "7");
    history(&mut s, "edit.redo");
    assert_eq!(input(&s, 0, "B1"), "=#REF!+D9");
}

#[test]
fn catches_cross_sheet_move_keeping_refs_to_the_old_sheet() {
    // Catches: a cut-paste to another sheet leaving `=A1` on the old sheet (reading the emptied cell), a moved formula
    // that lost which sheet its unqualified references meant, and a destination-sheet reference to an overwritten
    // cell surviving.
    let mut s = session();
    put(&mut s, 0, "A1", "3");
    put(&mut s, 0, "A2", "=A1*10");
    put(&mut s, 0, "A5", "5");
    put(&mut s, 0, "B1", "=A1+A5");
    put(&mut s, 1, "D9", "7");
    put(&mut s, 1, "E1", "=D9+1");
    put(&mut s, 1, "E2", "=Sheet1!A1+1");
    mv_to(&mut s, 0, 1, "A1:A2", "D9").expect("move");
    assert_eq!(input(&s, 1, "D9"), "3");
    assert_eq!(input(&s, 1, "D10"), "=D9*10");
    assert_eq!(input(&s, 0, "B1"), "=Other!D9+A5");
    assert_eq!(input(&s, 1, "E1"), "=#REF!+1");
    assert_eq!(input(&s, 1, "E2"), "=D9+1");
    assert_eq!(number(&s, 0, "B1"), Some(8.0));

    // The other way: the moved formula reads a cell that stayed behind.
    let mut s = session();
    put(&mut s, 0, "A5", "5");
    put(&mut s, 0, "B1", "=A5*2");
    put(&mut s, 1, "C1", "=Sheet1!B1");
    mv_to(&mut s, 0, 1, "B1", "A1").expect("move");
    assert_eq!(input(&s, 1, "A1"), "=Sheet1!A5*2");
    assert_eq!(input(&s, 1, "C1"), "=A1");
    assert_eq!(number(&s, 1, "A1"), Some(10.0));
    history(&mut s, "edit.undo");
    assert_eq!(input(&s, 0, "B1"), "=A5*2");
    assert_eq!(input(&s, 1, "C1"), "=Sheet1!B1");
}

#[test]
fn catches_hyperlink_left_behind_and_comment_orphaned_by_a_move() {
    // Catches: a hyperlink staying on the emptied cell, a link on an overwritten destination surviving, and a comment
    // silently left on the old cell (the comments part is copied on save, so it must be refused, not half moved).
    let mut s = session();
    put(&mut s, 0, "A1", "x");
    let link = |at: &str| HyperlinkInfo {
        range: parse_range(at).expect("range"),
        tooltip: None,
        target: Some("https://example.com/".into()),
        location: None,
    };
    let host = s.host_mut();
    host.sheet_mut(0).unwrap().hyperlinks = vec![link("A1"), link("D1")];
    mv(&mut s, "A1", "D1").expect("move");
    let links = &s.host().sheet(0).unwrap().hyperlinks;
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].range, parse_range("D1").unwrap());

    let moves = [MoveRect {
        r0: 0,
        c0: 0,
        r1: 0,
        c1: 0,
        dr: 0,
        dc: 3,
        from: 0,
        to: 0,
    }];
    let xml = "<hyperlinks><hyperlink ref=\"A1\" r:id=\"rId1\"/><hyperlink ref=\"D1\" r:id=\"rId2\"/><hyperlink ref=\"F1\" r:id=\"rId3\"/></hyperlinks>";
    assert_eq!(
        rewrite_hyperlink_refs(xml, &moves),
        "<hyperlinks><hyperlink ref=\"D1\" r:id=\"rId1\"/><hyperlink ref=\"F1\" r:id=\"rId3\"/></hyperlinks>"
    );

    let mut s = session();
    put(&mut s, 0, "A1", "x");
    s.host_mut()
        .sheet_mut(0)
        .unwrap()
        .comment_addresses
        .push(CellAddress { row: 0, col: 0 });
    assert!(code(mv(&mut s, "A1", "C3")).contains("move_cells_comment"));
}

#[test]
fn catches_table_body_moves_refused_or_header_cuts_allowed() {
    // Catches: a move inside a table's data body refused like before, a move that cuts the header row or covers the
    // whole table going through and breaking the table.
    let mut s = session();
    let id = s.host().sheet(0).unwrap().sheet_id;
    s.host_mut().carried = Some(
        [(
            id,
            vec![Carried {
                what: "table \"T\"".into(),
                range: parse_range("A1:C6").unwrap(),
                header_rows: 1,
                totals_rows: 1,
            }],
        )]
        .into(),
    );
    put(&mut s, 0, "A3", "1");
    mv(&mut s, "A3", "B4").expect("within the body");
    mv(&mut s, "B4", "H20").expect("out of the body");
    mv(&mut s, "H20", "C3").expect("into the body");
    assert!(code(mv(&mut s, "A1:B1", "A10")).contains("move_cells_table_header"));
    assert!(code(mv(&mut s, "A3", "A6")).contains("move_cells_table_header"));
    assert!(code(mv(&mut s, "A2:A3", "A1")).contains("move_cells_table_header"));
    assert!(code(mv(&mut s, "A1:C6", "E1")).contains("move_cells_table_whole"));
    assert!(code(mv(&mut s, "A1:D8", "F1")).contains("move_cells_table_whole"));
}

#[test]
fn catches_chart_series_left_on_the_old_cells() {
    // Catches: a chart reading the moved cells still plotting the emptied range, in a chart made this session and in a
    // chart carried from the source file (its XML is rewritten with the formula rule).
    let mut s = session();
    for (at, v) in [("A1", "a"), ("A2", "b"), ("B1", "1"), ("B2", "2")] {
        put(&mut s, 0, at, v);
    }
    s.apply_raw(
        "insertChart",
        json!({ "sheet": 0, "range": "A1:B2", "kind": "column" }),
    )
    .expect("chart");
    let before = s.host().charts[0].series[0].values.clone();
    mv(&mut s, "A1:B2", "D5").expect("move");
    let after = &s.host().charts[0].series[0].values;
    assert_ne!(&before, after);
    assert!(matches!(after, ChartRef::At(r) if r.start.row >= 4 && r.start.col >= 3));

    let rect = MoveRect {
        r0: 0,
        c0: 0,
        r1: 2,
        c1: 0,
        dr: 4,
        dc: 1,
        from: 0,
        to: 0,
    };
    let spec = MoveSpec {
        sheet: "Sheet1".into(),
        to_sheet: "Sheet1".into(),
        rect,
    };
    let xml = "<c:chart><c:f>Sheet1!$A$1:$A$3</c:f><c:f>Sheet1!$B$1:$B$3</c:f></c:chart>";
    let out = super::super::chart_refs::rewrite_chart_xml(xml, &|f| move_formula(f, "", &spec))
        .expect("rewrite")
        .expect("changed");
    assert_eq!(
        out,
        "<c:chart><c:f>Sheet1!$B$5:$B$7</c:f><c:f>Sheet1!$B$1:$B$3</c:f></c:chart>"
    );
}

#[test]
fn catches_unsafe_moves_going_through() {
    // Catches: a move off the sheet, onto itself, cutting a merge or onto an array going through, and a cross-sheet
    // move over a hyperlink going through (its link would stay behind).
    let mut s = session();
    put(&mut s, 0, "A1", "1");
    assert!(code(mv(&mut s, "A1", "A1")).contains("move_cells_same_place"));
    assert!(code(mv_to(&mut s, 0, 0, "A1:A2", "A1048576")).contains("move_cells_off_sheet"));
    assert!(code(s.apply_raw(
        "moveCells",
        json!({ "sheet": 0, "toSheet": 9, "range": "A1", "row": 3, "col": 3 })
    ))
    .contains("sheet"));
    s.host_mut()
        .sheet_mut(0)
        .unwrap()
        .merges
        .push(parse_range("A1:A2").unwrap());
    assert!(code(mv(&mut s, "A1", "C3")).contains("move_cells_merge"));
    s.host_mut().sheet_mut(0).unwrap().merges.clear();
    s.host_mut().sheet_mut(0).unwrap().hyperlinks = vec![HyperlinkInfo {
        range: parse_range("A1").unwrap(),
        tooltip: None,
        target: Some("https://example.com/".into()),
        location: None,
    }];
    assert!(code(mv_to(&mut s, 0, 1, "A1", "C3")).contains("move_cells_hyperlink"));
    assert_eq!(input(&s, 0, "A1"), "1");
}

#[test]
fn catches_carried_sqref_and_formula_not_following_a_move() {
    // Catches: a carried conditional-format area or formula of the source part keeping the old cells on save.
    let rect = MoveRect {
        r0: 0,
        c0: 0,
        r1: 1,
        c1: 0,
        dr: 4,
        dc: 4,
        from: 0,
        to: 0,
    };
    let m = spec(MoveRect { to: 0, ..rect });
    let m = MoveSpec {
        to_sheet: "Sheet1".into(),
        ..m
    };
    assert_eq!(move_formula("SUM(A1:A2)+A3", "Sheet1", &m), "SUM(E5:E6)+A3");
    assert_eq!(move_formula("A1", "Sheet2", &m), "A1");
    assert_eq!(move_formula("Sheet1!A1", "Sheet2", &m), "Sheet1!E5");
    let areas = move_range(&parse_range("A1:B2").unwrap(), &rect);
    assert_eq!(
        areas,
        vec![parse_range("B1:B2").unwrap(), parse_range("E5:E6").unwrap()]
    );
}

#[test]
fn catches_session_tables_ignored_by_the_move_rules() {
    // Catches: a table made this session (Ctrl+T) treated as plain cells, so a cut-paste could cut its header row or
    // cover it whole, or a move inside its data body being refused.
    let mut s = session();
    for (at, v) in [
        ("A1", "Name"),
        ("B1", "Qty"),
        ("A2", "x"),
        ("B2", "1"),
        ("A3", "y"),
        ("B3", "2"),
        ("A4", "z"),
        ("B4", "3"),
    ] {
        put(&mut s, 0, at, v);
    }
    s.apply_raw(
        "createTable",
        json!({ "sheet": 0, "range": "A1:B4", "headers": true }),
    )
    .expect("table");
    mv(&mut s, "B2", "B4").expect("within the data body");
    assert_eq!(input(&s, 0, "B4"), "1");
    mv(&mut s, "B3", "F9").expect("out of the body");
    assert!(code(mv(&mut s, "A1", "F1")).contains("move_cells_table_header"));
    assert!(code(mv(&mut s, "F9", "B1")).contains("move_cells_table_header"));
    assert!(code(mv(&mut s, "A1:B4", "E1")).contains("move_cells_table_whole"));
}
