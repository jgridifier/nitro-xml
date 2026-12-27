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
    // Catches: a move off the sheet, onto itself, cutting a merge or onto an array going through.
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

/// Every sheet's rules, validations and links, as `name: …` lines.
fn rules_of(host: &crate::edit::XlsxHost) -> Vec<String> {
    let mut out = Vec::new();
    for (i, sheet) in host.sheets.iter().enumerate() {
        for cf in cf_summary(host, i as u32) {
            out.push(format!("{} cf {cf}", sheet.name));
        }
        for v in &sheet.data_validations {
            out.push(format!(
                "{} dv {} {}",
                sheet.name,
                crate::cf::author::sqref_of(&v.ranges),
                v.formula1.as_deref().unwrap_or("-")
            ));
        }
        for link in link_summary(host, i as u32) {
            out.push(format!("{} link {link}", sheet.name));
        }
    }
    out
}

/// The rules on screen are the rules in the saved file. Returns them.
fn saved_as_shown(s: &EditorSession, bytes: &[u8]) -> Vec<String> {
    let shown = rules_of(s.host());
    let (_, reopened) = reopen(s, bytes);
    assert_eq!(rules_of(&reopened), shown);
    shown
}

fn edit(s: &mut EditorSession, id: &str, args: Value) {
    s.apply_raw(id, args)
        .unwrap_or_else(|e| panic!("{id}: {e}"));
}

#[test]
fn catches_deleting_either_sheet_of_a_move_losing_or_bringing_back_its_rules() {
    // Catches: #1257, deleting the sheet cells were cut from refused, or losing the rules that went with the cells;
    // deleting the sheet they went to giving the source its old area back in the saved file.
    let (bytes, mut s) = markup_session();
    mv_to(&mut s, 0, 1, "B4:B6", "D2").expect("move");
    mv_to(&mut s, 0, 1, "E5:E6", "F1").expect("move");
    mv_to(&mut s, 0, 1, "A1:A3", "H1").expect("move");
    edit(&mut s, "deleteSheet", json!({ "index": 0 }));
    let after = [
        "Other cf D2:D4|expr:#REF!>5@1",
        "Other cf F1:F2|greaterThan:100@3",
        "Other link H2 https://example.com/a",
    ];
    assert_eq!(saved_as_shown(&s, &bytes), after);
    history(&mut s, "edit.undo");
    assert_eq!(cf_summary(s.host(), 0)[0], "B2:B3 B7:B10|expr:C2>5@1");
    assert_eq!(cf_summary(s.host(), 1)[0], "D2:D4|expr:Sheet1!C4>5@1");
    saved_as_shown(&s, &bytes);
    history(&mut s, "edit.redo");
    assert_eq!(saved_as_shown(&s, &bytes), after);

    let (bytes, mut s) = markup_session();
    mv_to(&mut s, 0, 1, "B4:B6", "D2").expect("move");
    mv_to(&mut s, 0, 1, "G4:G6", "G2").expect("move");
    edit(&mut s, "deleteSheet", json!({ "index": 1 }));
    let shown = saved_as_shown(&s, &bytes);
    assert_eq!(shown[0], "Sheet1 cf B2:B3 B7:B10|expr:C2>5@1");
    assert_eq!(shown[2], "Sheet1 dv G2:G3 $A$1:$A$3");
    // A sheet added in its place is another sheet: undoing both brings back the one that was deleted.
    edit(&mut s, "addSheet", json!({ "name": "New" }));
    assert_eq!(rules_of(s.host()), shown);
    history(&mut s, "edit.undo");
    history(&mut s, "edit.undo");
    assert_eq!(cf_summary(s.host(), 1), ["D2:D4|expr:Sheet1!C4>5@1"]);
    saved_as_shown(&s, &bytes);
}

#[test]
fn catches_inserted_rows_leaving_the_rules_on_screen_behind_or_editing_them_after() {
    // Catches: Insert or Delete Rows moving a conditional format only in the saved file (on screen it kept colouring
    // the old rows until a reopen), its formula or a validation's staying on the old cells, and a rule added after the
    // insert being saved moved once more.
    let (bytes, mut s) = markup_session();
    edit(
        &mut s,
        "insertRows",
        json!({ "sheet": 0, "at": 0, "count": 2 }),
    );
    let moved = [
        "Sheet1 cf B4:B12|expr:C4>5@1",
        "Sheet1 cf E1:E1048576|greaterThan:100@2",
        "Sheet1 dv G4:G8 $A$3:$A$5",
        "Sheet1 link A4 https://example.com/a",
        "Sheet1 link D4 https://example.com/d",
    ];
    assert_eq!(saved_as_shown(&s, &bytes), moved);
    edit(
        &mut s,
        "addConditionalFormat",
        json!({ "sheet": 0, "range": "H4:H8", "preset": "above-average" }),
    );
    let shown = saved_as_shown(&s, &bytes);
    assert!(shown[2].starts_with("Sheet1 cf H4:H8|"), "{shown:?}");
    // The first row of the area goes: the formula is read again at the row that is first now.
    edit(
        &mut s,
        "deleteRows",
        json!({ "sheet": 0, "at": 3, "count": 1 }),
    );
    let shown = saved_as_shown(&s, &bytes);
    assert_eq!(shown[0], "Sheet1 cf B4:B11|expr:C4>5@1");
    assert!(shown[2].starts_with("Sheet1 cf H4:H7|"), "{shown:?}");
    edit(
        &mut s,
        "insertColumns",
        json!({ "sheet": 0, "at": 2, "count": 1 }),
    );
    assert_eq!(
        saved_as_shown(&s, &bytes)[0],
        "Sheet1 cf B4:B11|expr:D4>5@1"
    );
    for _ in 0..3 {
        history(&mut s, "edit.undo");
    }
    assert_eq!(saved_as_shown(&s, &bytes), moved);
    history(&mut s, "edit.undo");
    assert_eq!(rules_of(s.host())[0], "Sheet1 cf B2:B10|expr:C2>5@1");
}

#[test]
fn catches_rules_naming_a_renamed_or_deleted_sheet_by_its_old_name() {
    // Catches: renaming a sheet leaving the conditional formats and drop-down lists that read it on the old name (the
    // list goes empty, and Excel repairs the saved file), and deleting one leaving them on a sheet that is gone.
    let (bytes, mut s) = markup_session();
    mv_to(&mut s, 0, 1, "B4:B6", "D2").expect("move");
    mv_to(&mut s, 0, 1, "G4:G6", "G2").expect("move");
    edit(
        &mut s,
        "renameSheet",
        json!({ "index": 0, "name": "My Data" }),
    );
    assert_eq!(
        saved_as_shown(&s, &bytes)[5..],
        [
            "Other cf D2:D4|expr:'My Data'!C4>5@1",
            "Other dv G2:G4 'My Data'!$A$1:$A$3"
        ]
    );
    // The names come from the file this time.
    let saved = s.save(&bytes).expect("save");
    let mut s = EditorSession::open(&saved).expect("open");
    s.host_mut().carried = Some(Default::default());
    edit(&mut s, "renameSheet", json!({ "index": 0, "name": "Data" }));
    assert_eq!(
        saved_as_shown(&s, &saved)[5..],
        [
            "Other cf D2:D4|expr:Data!C4>5@1",
            "Other dv G2:G4 Data!$A$1:$A$3"
        ]
    );
    edit(&mut s, "deleteSheet", json!({ "index": 0 }));
    let gone = ["Other cf D2:D4|expr:#REF!>5@1", "Other dv G2:G4 #REF!"];
    assert_eq!(saved_as_shown(&s, &saved), gone);
    // A new sheet does not take the place of the deleted one, whatever its name, and undo brings that one back whole.
    edit(&mut s, "addSheet", json!({ "name": "Data" }));
    assert_eq!(saved_as_shown(&s, &saved), gone);
    history(&mut s, "edit.undo");
    history(&mut s, "edit.undo");
    assert_eq!(rules_of(s.host())[0], "Data cf B2:B3 B7:B10|expr:C2>5@1");
    saved_as_shown(&s, &saved);
}

#[test]
fn catches_a_duplicated_sheet_saved_without_its_rules_and_links() {
    // Catches: Duplicate Sheet showing the conditional formats, validations and links of the original on the copy and
    // saving the copy without them.
    let (bytes, mut s) = markup_session();
    edit(
        &mut s,
        "addConditionalFormat",
        json!({ "sheet": 0, "range": "H4:H8", "preset": "above-average" }),
    );
    edit(&mut s, "duplicateSheet", json!({ "index": 0 }));
    edit(
        &mut s,
        "insertRows",
        json!({ "sheet": 1, "at": 0, "count": 1 }),
    );
    let shown = saved_as_shown(&s, &bytes);
    let copy: Vec<&String> = shown
        .iter()
        .filter(|r| r.starts_with("Sheet1 (2)"))
        .collect();
    assert_eq!(copy.len(), 6, "{shown:?}");
    assert_eq!(copy[0], "Sheet1 (2) cf B3:B11|expr:C3>5@1");
    assert_eq!(copy[3], "Sheet1 (2) dv G3:G7 $A$2:$A$4");
    edit(&mut s, "deleteSheet", json!({ "index": 0 }));
    saved_as_shown(&s, &bytes);
}

#[test]
fn catches_rules_locked_after_a_move_or_a_move_refused_after_editing_them() {
    // Catches: #1203, Manage Rules refusing to change a sheet cells were moved onto until it is saved and reopened, and
    // a cut-paste refused (or saving other rules than it shows) once the sheet's rules were edited in the session.
    let (bytes, mut s) = markup_session();
    mv_to(&mut s, 0, 1, "B4:B6", "D2").expect("move");
    let id = crate::cf::manage::list_json(s.host(), 1, None).expect("rules")["rules"][0]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    edit(
        &mut s,
        "setCfRuleRange",
        json!({ "sheet": 1, "id": id, "sqref": "D2:D9" }),
    );
    edit(
        &mut s,
        "addConditionalFormat",
        json!({ "sheet": 1, "range": "A1:A5", "preset": "above-average" }),
    );
    let shown = saved_as_shown(&s, &bytes);
    assert_eq!(shown[5], "Other cf D2:D9|expr:Sheet1!C4>5@1");
    // Moves carry the edited rules on, on another sheet and on their own.
    mv_to(&mut s, 1, 0, "A1:A2", "J1").expect("back");
    mv_to(&mut s, 1, 1, "A3:A5", "K1").expect("on its own sheet");
    edit(&mut s, "renameSheet", json!({ "index": 1, "name": "Two" }));
    edit(
        &mut s,
        "insertCells",
        json!({ "sheet": 1, "range": "D1", "shift": "down" }),
    );
    let shown = saved_as_shown(&s, &bytes);
    assert_eq!(shown[6], "Two cf D3:D10|expr:Sheet1!C4>5@1", "{shown:?}");
    for _ in 0..7 {
        history(&mut s, "edit.undo");
    }
    let (_, fresh) = markup_session();
    assert_eq!(rules_of(s.host()), rules_of(fresh.host()));
}

/// [`markup_fixture`] with an extension list: a data bar over B2:B10 in its x14 half, an x14 icon-set rule over
/// C2:C10 that reads `Other`, and a drop-down list over H2:H6 whose items are on `Other`.
fn ext_session() -> (Vec<u8>, EditorSession) {
    let (bytes, mut s) = markup_session();
    put(&mut s, 1, "A1", "1");
    let bytes = s.save(&bytes).expect("save");
    let xml = part(&bytes, "xl/worksheets/sheet1.xml");
    let bar = "<conditionalFormatting sqref=\"B2:B10\"><cfRule type=\"dataBar\" priority=\"3\"><dataBar><cfvo type=\"min\"/><cfvo type=\"max\"/><color rgb=\"FF638EC6\"/></dataBar><extLst><ext xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\" uri=\"{B025F937-C7B1-47D3-B67F-A62EFF666E3E}\"><x14:id>{11111111-2222-4333-8444-555555555555}</x14:id></ext></extLst></cfRule></conditionalFormatting>";
    let ext = "<extLst><ext uri=\"{78C0D931-6437-407d-A8EE-F0AAD7539E65}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\"><x14:conditionalFormattings><x14:conditionalFormatting xmlns:xm=\"http://schemas.microsoft.com/office/excel/2006/main\"><x14:cfRule type=\"dataBar\" id=\"{11111111-2222-4333-8444-555555555555}\"><x14:dataBar gradient=\"0\"><x14:cfvo type=\"autoMin\"/><x14:cfvo type=\"autoMax\"/></x14:dataBar></x14:cfRule><xm:sqref>B2:B10</xm:sqref></x14:conditionalFormatting><x14:conditionalFormatting xmlns:xm=\"http://schemas.microsoft.com/office/excel/2006/main\"><x14:cfRule type=\"expression\" priority=\"4\" id=\"{21111111-2222-4333-8444-555555555555}\"><xm:f>C2&gt;Other!$A$1</xm:f></x14:cfRule><xm:sqref>C2:C10</xm:sqref></x14:conditionalFormatting></x14:conditionalFormattings></ext><ext uri=\"{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\"><x14:dataValidations xmlns:xm=\"http://schemas.microsoft.com/office/excel/2006/main\" count=\"1\"><x14:dataValidation type=\"list\" allowBlank=\"1\"><x14:formula1><xm:f>Other!$A$1:$A$3</xm:f></x14:formula1><xm:sqref>H2:H6</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst></worksheet>";
    let at = xml.find("<dataValidations").expect("validations");
    let patched = format!("{}{bar}{}", &xml[..at], &xml[at..]);
    let patched = patched.replacen("</worksheet>", ext, 1);
    let mut writer = nitro_xml_opc::write::PackageWriter::open(&bytes).expect("writer");
    writer.replace("xl/worksheets/sheet1.xml", patched.into_bytes());
    let bytes = writer.finish().expect("finish");
    let mut s = EditorSession::open(&bytes).expect("open");
    s.host_mut().carried = Some(Default::default());
    (bytes, s)
}

#[test]
fn catches_rules_of_the_extension_list_refusing_a_move_or_staying_behind() {
    // Catches: #1203, a cut, insert, rename or duplicate refused because a rule Excel keeps in the extension list (a
    // solid data bar, a rule or drop-down list that reads another sheet) covers the cells, or that rule left over the
    // old cells or on the old sheet name in the saved file.
    let (bytes, mut s) = ext_session();
    mv_to(&mut s, 0, 1, "B2:H4", "B2").expect("move");
    let (saved, _) = reopen(&s, &bytes);
    let from = part(&saved, "xl/worksheets/sheet1.xml");
    let to = part(&saved, "xl/worksheets/sheet2.xml");
    assert_eq!(
        from.matches("<xm:sqref>B5:B10</xm:sqref>").count(),
        1,
        "{from}"
    );
    assert!(from.contains("<xm:f>C5&gt;Other!$A$1</xm:f>"), "{from}");
    assert!(!from.contains("x14:dataValidation"), "{from}");
    assert!(
        from.contains("sqref=\"H5:H6\"><formula1>Other!$A$1:$A$3</formula1>"),
        "{from}"
    );
    assert!(to.contains("<xm:sqref>B2:B4</xm:sqref>"), "{to}");
    assert!(to.contains("<xm:f>C2&gt;Other!$A$1</xm:f>"), "{to}");
    assert!(
        to.contains("sqref=\"H2:H4\"><formula1>Other!$A$1:$A$3</formula1>"),
        "{to}"
    );
    assert_eq!(
        to.matches("{11111111-2222-4333-8444-555555555555}").count(),
        2,
        "{to}"
    );
    saved_as_shown(&s, &bytes);

    // Rows, a rename and a duplicate reach them too; deleting all their cells leaves no rule without an area.
    let (bytes, mut s) = ext_session();
    edit(
        &mut s,
        "insertRows",
        json!({ "sheet": 0, "at": 0, "count": 1 }),
    );
    edit(&mut s, "renameSheet", json!({ "index": 1, "name": "Two" }));
    edit(&mut s, "duplicateSheet", json!({ "index": 0 }));
    let (saved, _) = reopen(&s, &bytes);
    let names = ["xl/worksheets/sheet1.xml", "xl/worksheets/sheet3.xml"];
    for name in names {
        let xml = part(&saved, name);
        assert!(xml.contains("<xm:sqref>B3:B11</xm:sqref>"), "{name} {xml}");
        assert!(xml.contains("<xm:f>C3&gt;Two!$A$1</xm:f>"), "{name} {xml}");
        assert!(
            xml.contains("sqref=\"H3:H7\"><formula1>Two!$A$1:$A$3</formula1>"),
            "{name} {xml}"
        );
    }
    let (bytes, mut s) = ext_session();
    edit(
        &mut s,
        "deleteRows",
        json!({ "sheet": 0, "at": 0, "count": 12 }),
    );
    let (saved, _) = reopen(&s, &bytes);
    let xml = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(!xml.contains("x14:conditionalFormatting"), "{xml}");
    assert!(!xml.contains("x14:dataValidation"), "{xml}");
}

#[test]
fn catches_a_copy_onto_a_sheet_twice_giving_two_data_bars_one_id() {
    // Catches: pasting solid data bars onto another sheet twice saving two x14 rules under one id, which Excel repairs.
    let (bytes, mut s) = ext_session();
    for at in ["B2", "B20"] {
        let clip = crate::edit::paste_cells::capture_clip(
            s.host(),
            0,
            &parse_range("B2:B4").expect("range"),
            1000,
        )
        .expect("copy")
        .expect("a block");
        let a = parse_range(at).expect("address").start;
        edit(
            &mut s,
            "pasteCells",
            json!({ "sheet": 1, "row": a.row, "col": a.col, "mode": "all", "clip": clip }),
        );
    }
    let (saved, _) = reopen(&s, &bytes);
    let xml = part(&saved, "xl/worksheets/sheet2.xml");
    let mut ids: Vec<&str> = xml
        .split("type=\"dataBar\" id=\"")
        .skip(1)
        .map(|t| &t[..38])
        .collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 2, "{xml}");
    for id in ids {
        assert_eq!(xml.matches(id).count(), 2, "{id} {xml}");
    }
}

#[test]
fn catches_a_chart_made_here_refusing_a_cut_of_its_cells_or_losing_them() {
    // Catches: #1203, a cut-paste to another sheet refused because a chart made this session reads the cells, or the
    // chart left on the emptied cells, not following a later row insert there, or not reading #REF! once that sheet
    // is deleted.
    let mut s = session();
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx"),
    )
    .expect("fixture");
    for (at, v) in [
        ("A1", "Q"),
        ("B1", "Sales"),
        ("A2", "one"),
        ("B2", "4"),
        ("A3", "two"),
        ("B3", "9"),
    ] {
        put(&mut s, 0, at, v);
    }
    edit(
        &mut s,
        "insertChart",
        json!({ "sheet": 0, "range": "A1:B3", "kind": "column" }),
    );
    mv_to(&mut s, 0, 1, "B1:B3", "D1").expect("move the values");
    edit(
        &mut s,
        "insertRows",
        json!({ "sheet": 1, "at": 0, "count": 1 }),
    );
    let xml = |s: &EditorSession| {
        let saved = s.save(&bytes).expect("save");
        let mut package = nitro_xml_opc::opc::Package::open(&saved).expect("package");
        let name = package
            .part_names()
            .find(|p| p.starts_with("xl/charts/chart"))
            .expect("chart part")
            .to_owned();
        package.text(&name).expect("read").expect("part").to_owned()
    };
    let chart = xml(&s);
    assert!(chart.contains("<c:f>Sheet1!$A$2:$A$3</c:f>"), "{chart}");
    assert!(chart.contains("<c:f>Other!$D$2</c:f>"), "{chart}");
    assert!(
        chart.contains("<c:f>Other!$D$3:$D$4</c:f>") && chart.contains("<c:v>9</c:v>"),
        "{chart}"
    );
    history(&mut s, "edit.undo");
    history(&mut s, "edit.undo");
    assert!(xml(&s).contains("<c:f>Sheet1!$B$2:$B$3</c:f>"));
    history(&mut s, "edit.redo");
    edit(&mut s, "deleteSheet", json!({ "index": 1 }));
    let chart = xml(&s);
    assert!(chart.contains("<c:f>#REF!</c:f>"), "{chart}");
    // Moving the whole range takes both ends along, and back again.
    history(&mut s, "edit.undo");
    mv_to(&mut s, 0, 1, "A1:A3", "C1").expect("move the labels");
    mv_to(&mut s, 1, 0, "C1:D3", "F5").expect("and everything back");
    let chart = xml(&s);
    assert!(
        chart.contains("<c:f>Sheet1!$F$6:$F$7</c:f>")
            && chart.contains("<c:f>Sheet1!$G$6:$G$7</c:f>"),
        "{chart}"
    );
}

#[test]
fn catches_a_link_to_its_own_sheet_refusing_the_move_or_jumping_to_the_other_one() {
    // Catches: #1203, a cut refused because a link in it jumps to a place on its own sheet, or the link jumping to the
    // other sheet's cell once moved.
    let (bytes, mut s) = markup_session();
    s.host_mut().sheets[0].hyperlinks[0].location = Some("B9".into());
    s.host_mut().sheets[0].hyperlinks[0].target = None;
    let id = s.host().sheets[0].sheet_id;
    s.host_mut().link_authored.insert(id);
    mv_to(&mut s, 0, 1, "A1:A3", "C1").expect("move");
    let (_, reopened) = reopen(&s, &bytes);
    assert_eq!(
        reopened.sheets[1].hyperlinks[0].location.as_deref(),
        Some("Sheet1!B9")
    );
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

#[test]
fn catches_ignore_error_staying_on_the_old_cells_when_rows_move() {
    // Catches: a cell told to be left alone getting its green triangle back when a row goes in above it, while the cell
    // now in its place loses its own, on screen and in the saved file; and undo leaving the wrong one alone (#1262).
    use crate::error_check::{is_ignored, Rule};
    let rule = Rule::NumberStoredAsText;
    let (bytes, mut s) = markup_session();
    for at in ["B2", "B3", "B5"] {
        put(&mut s, 0, at, "'12");
    }
    s.ignore_errors(0, rule, &[(4, 1)]).expect("ignore");
    let ignored = |s: &EditorSession| -> Vec<u32> {
        let list = &s.host().sheets[0].ignored_errors;
        (0..12).filter(|r| is_ignored(list, rule, *r, 1)).collect()
    };
    s.apply_raw("insertRows", json!({ "sheet": 0, "at": 1, "count": 2 }))
        .expect("insert");
    assert_eq!(ignored(&s), [6], "with its row");
    let (_, saved) = reopen(&s, &bytes);
    assert_eq!(
        saved.sheets[0].ignored_errors,
        s.host().sheets[0].ignored_errors
    );
    mv(&mut s, "B7", "B9").expect("cut and paste");
    assert_eq!(ignored(&s), [8], "with its cell");
    history(&mut s, "edit.undo");
    assert_eq!(ignored(&s), [6]);
    history(&mut s, "edit.undo");
    assert_eq!(ignored(&s), [4]);
    history(&mut s, "edit.redo");
    assert_eq!(ignored(&s), [6]);
    s.apply_raw("deleteRows", json!({ "sheet": 0, "at": 6, "count": 1 }))
        .expect("delete");
    assert!(ignored(&s).is_empty());
    history(&mut s, "edit.undo");
    assert_eq!(ignored(&s), [6]);
}
