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
    sheet.notes.clear();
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
    // Catches: a hyperlink staying on the emptied cell, a link on an overwritten destination surviving, and a threaded
    // comment silently left on the old cell (its conversation lives in a part this editor does not move: refuse).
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
        .notes
        .push(crate::notes::Note {
        row: 0,
        col: 0,
        author: "tc={25AB8A16-5B76-4506-8058-D0056FBA0EEA}".into(),
        xml: "<comment ref=\"A1\" authorId=\"0\"><text><t>[Threaded comment]</t></text></comment>"
            .into(),
        visible: false,
        shape_at: None,
        thread: None,
    });
    assert!(code(mv(&mut s, "A1", "C3")).contains("move_cells_note_threaded"));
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
    // move of a link that jumps to a cell of its own sheet going through (it would jump to the other sheet's cell).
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
    // A link to a cell of its own sheet would point at the other sheet's cell once moved.
    s.host_mut().sheet_mut(0).unwrap().hyperlinks = vec![HyperlinkInfo {
        range: parse_range("A1").unwrap(),
        tooltip: None,
        target: None,
        location: Some("B2".into()),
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

const REL_HYPERLINK: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";

/// cells_1k with, in its sheet part: an expression CF over B2:B10 (`C2>5`), a CF over the whole of column E, a list
/// validation over G2:G6 (`$A$1:$A$3`), and links on A2 and D2 with a relationship each.
fn markup_fixture() -> Vec<u8> {
    let original = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx"),
    )
    .expect("fixture");
    let mut package = nitro_xml_opc::opc::Package::open(&original).expect("package");
    let xml = package
        .text("xl/worksheets/sheet1.xml")
        .expect("read")
        .expect("sheet part")
        .to_owned();
    let from = xml.find("<conditionalFormatting").expect("source CF");
    let to = xml.find("</conditionalFormatting>").expect("source CF end")
        + "</conditionalFormatting>".len();
    let extra = "<conditionalFormatting sqref=\"B2:B10\"><cfRule type=\"expression\" priority=\"1\"><formula>C2&gt;5</formula></cfRule></conditionalFormatting><conditionalFormatting sqref=\"E1:E1048576\"><cfRule type=\"cellIs\" operator=\"greaterThan\" priority=\"2\"><formula>100</formula></cfRule></conditionalFormatting><dataValidations count=\"1\"><dataValidation type=\"list\" sqref=\"G2:G6\"><formula1>$A$1:$A$3</formula1></dataValidation></dataValidations><hyperlinks><hyperlink ref=\"A2\" r:id=\"rIdLa\"/><hyperlink ref=\"D2\" r:id=\"rIdLd\" display=\"d\"/></hyperlinks>";
    let patched = format!("{}{extra}{}", &xml[..from], &xml[to..]);
    let rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rIdLa\" Type=\"{REL_HYPERLINK}\" Target=\"https://example.com/a\" TargetMode=\"External\"/><Relationship Id=\"rIdLd\" Type=\"{REL_HYPERLINK}\" Target=\"https://example.com/d\" TargetMode=\"External\"/></Relationships>"
    );
    let mut writer = nitro_xml_opc::write::PackageWriter::open(&original).expect("writer");
    writer.replace("xl/worksheets/sheet1.xml", patched.into_bytes());
    writer.add_text("xl/worksheets/_rels/sheet1.xml.rels", rels, None);
    writer.finish().expect("finish")
}

/// The fixture opened for editing, with a second sheet `Other` (a new sheet: it has no part in the file).
fn markup_session() -> (Vec<u8>, EditorSession) {
    let bytes = markup_fixture();
    let mut s = EditorSession::open(&bytes).expect("open");
    s.host_mut().carried = Some(Default::default());
    s.apply_raw("addSheet", json!({ "name": "Other" }))
        .expect("add sheet");
    (bytes, s)
}

fn part(bytes: &[u8], name: &str) -> String {
    nitro_xml_opc::opc::Package::open(bytes)
        .expect("package")
        .text(name)
        .expect("read")
        .unwrap_or_else(|| panic!("no part {name}"))
        .to_owned()
}

fn has_part(bytes: &[u8], name: &str) -> bool {
    nitro_xml_opc::opc::Package::open(bytes)
        .expect("package")
        .text(name)
        .expect("read")
        .is_some()
}

fn reopen(s: &EditorSession, original: &[u8]) -> (Vec<u8>, crate::edit::XlsxHost) {
    let saved = s.save(original).expect("save");
    let host = crate::edit::XlsxHost::open(&saved).expect("reopen");
    (saved, host)
}

/// Each conditional-format block as `area|rules`, in order.
fn cf_summary(host: &crate::edit::XlsxHost, sheet: u32) -> Vec<String> {
    host.sheet(sheet)
        .expect("sheet")
        .conditional_formats
        .iter()
        .map(|b| {
            let area = b
                .ranges
                .iter()
                .map(crate::address::format_range)
                .collect::<Vec<_>>()
                .join(" ");
            let rules = b
                .rules
                .iter()
                .map(|r| match r {
                    crate::model::ConditionalRule::Expression {
                        formula, priority, ..
                    } => format!("expr:{formula}@{priority}"),
                    crate::model::ConditionalRule::CellIs {
                        operator,
                        formulas,
                        priority,
                        ..
                    } => format!("{operator}:{}@{priority}", formulas.join(",")),
                    other => format!("{other:?}"),
                })
                .collect::<Vec<_>>()
                .join(";");
            format!("{area}|{rules}")
        })
        .collect()
}

fn link_summary(host: &crate::edit::XlsxHost, sheet: u32) -> Vec<String> {
    host.sheet(sheet)
        .expect("sheet")
        .hyperlinks
        .iter()
        .map(|h| {
            format!(
                "{} {}",
                crate::address::format_range(&h.range),
                h.target.as_deref().unwrap_or("-")
            )
        })
        .collect()
}

#[test]
fn catches_cross_sheet_move_leaving_the_hyperlink_or_its_relationship_behind() {
    // Catches: #1203, a cut-paste to another sheet refused (or, once allowed, leaving the link on the emptied cell,
    // saving the moved link without a relationship on its new sheet so it opens as a dead link, or keeping the
    // relationship of a link that left).
    let (bytes, mut s) = markup_session();
    mv_to(&mut s, 0, 1, "A1:A3", "B5").expect("move");
    assert_eq!(link_summary(s.host(), 0), ["D2 https://example.com/d"]);
    assert_eq!(link_summary(s.host(), 1), ["B6 https://example.com/a"]);

    let (saved, reopened) = reopen(&s, &bytes);
    assert_eq!(link_summary(&reopened, 0), ["D2 https://example.com/d"]);
    assert_eq!(link_summary(&reopened, 1), ["B6 https://example.com/a"]);
    let moved_rels = part(&saved, "xl/worksheets/_rels/sheet2.xml.rels");
    assert!(moved_rels.contains("https://example.com/a"), "{moved_rels}");
    assert!(
        moved_rels.contains("TargetMode=\"External\""),
        "{moved_rels}"
    );
    let source_rels = part(&saved, "xl/worksheets/_rels/sheet1.xml.rels");
    assert!(!source_rels.contains("example.com/a"), "{source_rels}");
    assert!(
        source_rels.contains("rIdLd"),
        "kept link keeps its id: {source_rels}"
    );
    let source = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(
        source.contains("<hyperlink ref=\"D2\" r:id=\"rIdLd\" display=\"d\"/>"),
        "{source}"
    );
    assert!(!source.contains("ref=\"A2\""), "{source}");
}

#[test]
fn catches_cross_sheet_move_dropping_the_cf_of_the_cells_or_keeping_the_old_area_whole() {
    // Catches: #1203, a cut-paste to another sheet that leaves the source rule over the cells that moved, drops the
    // rule from the moved cells, or copies its formula unchanged (it then reads the cell beside D2, not beside B4).
    let (bytes, mut s) = markup_session();
    mv_to(&mut s, 0, 1, "B4:B6", "D2").expect("move");
    assert_eq!(cf_summary(s.host(), 0)[0], "B2:B3 B7:B10|expr:C2>5@1");
    assert_eq!(cf_summary(s.host(), 1), ["D2:D4|expr:Sheet1!C4>5@1"]);

    let (saved, reopened) = reopen(&s, &bytes);
    assert_eq!(cf_summary(&reopened, 0), cf_summary(s.host(), 0));
    assert_eq!(cf_summary(&reopened, 1), cf_summary(s.host(), 1));
    let source = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(source.contains("sqref=\"B2:B3 B7:B10\""), "{source}");
    let landed = part(&saved, "xl/worksheets/sheet2.xml");
    assert!(landed.contains("sqref=\"D2:D4\""), "{landed}");
    assert!(
        landed.contains("<formula>Sheet1!C4&gt;5</formula>"),
        "{landed}"
    );

    // The cells that stayed keep reading their own neighbours when the top of the area is what moved.
    let (_, mut s) = markup_session();
    mv_to(&mut s, 0, 1, "B2:B3", "D2").expect("move");
    assert_eq!(cf_summary(s.host(), 0)[0], "B4:B10|expr:C4>5@1");
    assert_eq!(cf_summary(s.host(), 1), ["D2:D3|expr:Sheet1!C2>5@1"]);
}

#[test]
fn catches_deleting_the_source_sheet_silently_dropping_the_rules_a_move_carried_off_it() {
    // Catches: #1257, Delete Sheet on the sheet cells were cut from dropping the record of the move, so the rules that
    // moved with the cells vanished from the destination on save and nothing said so. The delete is refused with a
    // code, changes nothing, and works once the file is saved and reopened (the rules then stand on their own).
    let (bytes, mut s) = markup_session();
    mv_to(&mut s, 0, 1, "B4:B6", "D2").expect("move");
    let before = s.save(&bytes).expect("save");
    let err = s
        .apply_raw("deleteSheet", json!({ "index": 0 }))
        .expect_err("the source sheet is still needed to save the moved rules");
    assert!(err.to_string().contains("delete_sheet_cf_moved"), "{err}");
    assert_eq!(s.save(&bytes).expect("save"), before);
    assert_eq!(cf_summary(s.host(), 1), ["D2:D4|expr:Sheet1!C4>5@1"]);

    let mut reopened = EditorSession::open(&before).expect("reopen");
    reopened.host_mut().carried = Some(Default::default());
    reopened
        .apply_raw("deleteSheet", json!({ "index": 0 }))
        .expect("after a save the rules are in the file");
    let (_, host) = reopen(&reopened, &before);
    assert_eq!(cf_summary(&host, 0), ["D2:D4|expr:Sheet1!C4>5@1"]);
}

#[test]
fn catches_whole_column_rule_lost_or_refused_by_a_cross_sheet_move() {
    // Catches: #1203, a rule over a whole column refusing a cut of a few of its cells, or the source losing the rule
    // over the rest of the column.
    let (bytes, mut s) = markup_session();
    mv_to(&mut s, 0, 1, "E5:E6", "A1").expect("move");
    assert_eq!(
        cf_summary(s.host(), 0)[1],
        "E1:E4 E7:E1048576|greaterThan:100@2"
    );
    assert_eq!(cf_summary(s.host(), 1), ["A1:A2|greaterThan:100@2"]);
    let (_, reopened) = reopen(&s, &bytes);
    assert_eq!(cf_summary(&reopened, 0), cf_summary(s.host(), 0));
    assert_eq!(cf_summary(&reopened, 1), cf_summary(s.host(), 1));

    // Cutting the whole column leaves the source with no rule for it.
    let (_, mut s) = markup_session();
    mv_to(&mut s, 0, 1, "E1:E1048576", "C1").expect("move");
    assert_eq!(cf_summary(s.host(), 0), ["B2:B10|expr:C2>5@1"]);
    assert_eq!(cf_summary(s.host(), 1), ["C1:C1048576|greaterThan:100@2"]);
}

#[test]
fn catches_validation_staying_on_the_source_or_pointing_at_the_wrong_sheet_after_a_move() {
    // Catches: #1203, a validation that stays over the cells that moved, or whose list `$A$1:$A$3` (the source
    // sheet's cells) reads the destination sheet's A1:A3 once it moves.
    let (bytes, mut s) = markup_session();
    mv_to(&mut s, 0, 1, "G3:G4", "A1").expect("move");
    let areas = |h: &crate::edit::XlsxHost, i: u32| -> Vec<String> {
        h.sheet(i)
            .expect("sheet")
            .data_validations
            .iter()
            .map(|v| {
                let at = v
                    .ranges
                    .iter()
                    .map(crate::address::format_range)
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("{at} {}", v.formula1.as_deref().unwrap_or("-"))
            })
            .collect()
    };
    assert_eq!(areas(s.host(), 0), ["G2 G5:G6 $A$1:$A$3"]);
    assert_eq!(areas(s.host(), 1), ["A1:A2 Sheet1!$A$1:$A$3"]);
    let (saved, reopened) = reopen(&s, &bytes);
    assert_eq!(areas(&reopened, 0), areas(s.host(), 0));
    assert_eq!(areas(&reopened, 1), areas(s.host(), 1));
    let source = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(source.contains("sqref=\"G2 G5:G6\""), "{source}");
}

#[test]
fn catches_cross_sheet_paste_leaving_the_rules_and_links_it_covered() {
    // Catches: #1203, a paste onto cells that already carry a rule or a link from an earlier move leaving them
    // there (two rules over one cell, or a link on a cell the paste overwrote), and the saved rules or links
    // disagreeing with the model after such a chain.
    let (bytes, mut s) = markup_session();
    mv_to(&mut s, 0, 1, "B4:B6", "D2").expect("seed the rule");
    mv_to(&mut s, 0, 1, "B8:B9", "D3").expect("overwrite part of it");
    assert_eq!(
        cf_summary(s.host(), 1),
        ["D2|expr:Sheet1!C4>5@1", "D3:D4|expr:Sheet1!C8>5@2"]
    );
    let (_, reopened) = reopen(&s, &bytes);
    assert_eq!(cf_summary(&reopened, 1), cf_summary(s.host(), 1));

    mv_to(&mut s, 0, 1, "A1:A3", "B2").expect("seed the link");
    assert_eq!(link_summary(s.host(), 1), ["B3 https://example.com/a"]);
    mv_to(&mut s, 0, 1, "D1:D3", "B2").expect("replace the link");
    assert_eq!(link_summary(s.host(), 1), ["B3 https://example.com/d"]);
    assert!(link_summary(s.host(), 0).is_empty());
    let (saved, reopened) = reopen(&s, &bytes);
    assert_eq!(link_summary(&reopened, 1), ["B3 https://example.com/d"]);
    assert!(link_summary(&reopened, 0).is_empty());
    let rels = part(&saved, "xl/worksheets/_rels/sheet2.xml.rels");
    assert!(
        rels.contains("example.com/d") && !rels.contains("example.com/a"),
        "{rels}"
    );
    assert!(
        !part(&saved, "xl/worksheets/_rels/sheet1.xml.rels").contains("example.com"),
        "the source keeps no relationship for links that left"
    );

    // Moving the block back onto the area it came from trims the source's own rule.
    let (_, mut s) = markup_session();
    mv_to(&mut s, 0, 1, "B4:B6", "D2").expect("out");
    mv_to(&mut s, 1, 0, "D2:D4", "B2").expect("back over the top of the area");
    assert_eq!(cf_summary(s.host(), 0)[0], "B7:B10|expr:C7>5@1");
    assert_eq!(cf_summary(s.host(), 1), Vec::<String>::new());
}

#[test]
fn catches_undo_of_a_cross_sheet_move_leaving_rules_links_or_relationships_behind() {
    // Catches: #1203, undoing a cut-paste to another sheet that restores the cells but leaves the rule, validation
    // or link on the destination (or the area split on the source), or a saved file whose relationships differ from
    // the one saved before the move.
    let (bytes, mut s) = markup_session();
    let before = |s: &EditorSession| {
        let h = s.host();
        (
            cf_summary(h, 0),
            cf_summary(h, 1),
            link_summary(h, 0),
            link_summary(h, 1),
            h.sheet(0).unwrap().data_validations.clone(),
            h.sheet(1).unwrap().data_validations.clone(),
        )
    };
    let untouched = before(&s);
    let saved_before = s.save(&bytes).expect("save");
    mv_to(&mut s, 0, 1, "A1:G6", "A1").expect("move everything");
    assert_ne!(before(&s), untouched);
    assert_eq!(link_summary(s.host(), 1).len(), 2);
    history(&mut s, "edit.undo");
    assert_eq!(before(&s), untouched);
    assert!(s.host().axis_shifts.is_empty());
    let saved_after = s.save(&bytes).expect("save");
    for name in [
        "xl/worksheets/sheet1.xml",
        "xl/worksheets/_rels/sheet1.xml.rels",
    ] {
        assert_eq!(
            part(&saved_after, name),
            part(&saved_before, name),
            "{name}"
        );
    }
    assert!(
        !has_part(&saved_after, "xl/worksheets/_rels/sheet2.xml.rels")
            || !part(&saved_after, "xl/worksheets/_rels/sheet2.xml.rels").contains("example.com")
    );
    history(&mut s, "edit.redo");
    assert_eq!(link_summary(s.host(), 1).len(), 2);
}
