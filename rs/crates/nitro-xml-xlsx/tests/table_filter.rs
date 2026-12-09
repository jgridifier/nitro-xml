// SPDX-License-Identifier: MIT
//! A table's own filter and sort (header buttons): kept in the table part, limited to the table's rows,
//! one undo step each, and saved and reopened with the hidden rows.
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::write::PackageWriter;
use nitro_xml_xlsx::editor::{ChromeEffect, EditorSession, SelectionTarget};
use serde_json::json;

const FIXTURE: &[u8] =
    include_bytes!("../../../../fixtures/generated/xlsx/structure_first_edit.xlsx");

fn undo(s: &mut EditorSession) {
    let target = SelectionTarget::cell(0, 0, 0);
    assert!(matches!(
        s.dispatch_chrome("edit.undo", &target).unwrap(),
        ChromeEffect::Applied { .. }
    ));
}

fn redo(s: &mut EditorSession) {
    let target = SelectionTarget::cell(0, 0, 0);
    assert!(matches!(
        s.dispatch_chrome("edit.redo", &target).unwrap(),
        ChromeEffect::Applied { .. }
    ));
}

/// A Data sheet with Table1 over A1:C5 (header and four rows), a neighbour in D2:D5 that touches the
/// table (so the sheet's current region reaches it) and a lone "Other" row below a gap.
fn table_session() -> (EditorSession, u32) {
    let mut s = EditorSession::open(FIXTURE).unwrap();
    s.apply_raw("addSheet", json!({"name": "Data"})).unwrap();
    let sheet = s.host().sheets.len() as u32 - 1;
    let rows = [
        ["Name", "Qty", "Price", ""],
        ["Bolt", "30", "1.5", "n1"],
        ["Nut", "9", "0.25", "n2"],
        ["Washer", "40", "0.1", "n3"],
        ["Screw", "12", "0.75", "n4"],
    ];
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate().filter(|(_, t)| !t.is_empty()) {
            s.apply_raw(
                "setCellInput",
                json!({"sheet": sheet, "row": r, "col": c, "text": text}),
            )
            .unwrap();
        }
    }
    for (c, text) in ["Other", "99"].iter().enumerate() {
        s.apply_raw(
            "setCellInput",
            json!({"sheet": sheet, "row": 7, "col": c, "text": text}),
        )
        .unwrap();
    }
    s.apply_raw("createTable", json!({"sheet": sheet, "range": "A1:C5"}))
        .unwrap();
    (s, sheet)
}

fn text(bytes: &[u8], part: &str) -> Option<String> {
    Package::open(bytes)
        .unwrap()
        .text(part)
        .unwrap()
        .map(str::to_owned)
}

/// `bytes` with the text of `part` replaced, as a file another application wrote it would look.
fn with_part(bytes: &[u8], part: &str, xml: &str) -> Vec<u8> {
    let mut writer = PackageWriter::open(bytes).unwrap();
    writer.replace(part, xml.as_bytes().to_vec());
    writer.finish_rebuild().unwrap()
}

fn hidden_rows(s: &EditorSession, sheet: u32) -> Vec<u32> {
    s.host().sheets[sheet as usize]
        .row_info
        .iter()
        .filter(|(_, i)| i.hidden == Some(true))
        .map(|(r, _)| *r)
        .collect()
}

fn column(s: &EditorSession, sheet: u32, col: u32) -> Vec<String> {
    let mut cells: Vec<_> = s.host().sheets[sheet as usize]
        .cells
        .iter()
        .filter(|c| c.col == col && c.row <= 5)
        .map(|c| (c.row, format!("{:?}", c.value)))
        .collect();
    cells.sort();
    cells
        .into_iter()
        .map(|(_, v)| {
            v.trim_start_matches("String(\"")
                .trim_end_matches("\")")
                .to_owned()
        })
        .collect()
}

#[test]
fn a_tables_filter_is_written_in_the_table_part_not_the_sheet_and_survives_reopen() {
    // Catches: a table filter saved as the sheet's own `<autoFilter>` (a second filter Excel repairs away, and the
    // table forgetting its criteria), hidden rows lost on reopen, or an edit of an existing table part rewriting
    // anything but its autoFilter and style.
    let (mut s, sheet) = table_session();
    s.apply_raw(
        "applyTableFilter",
        json!({"sheet": sheet, "table": 1, "colId": 0, "blank": false, "values": ["Nut", "Screw"]}),
    )
    .unwrap();
    assert_eq!(hidden_rows(&s, sheet), [1, 3], "Bolt and Washer are hidden");
    assert!(
        s.host().sheets[sheet as usize].auto_filter.is_none(),
        "the sheet has no filter of its own"
    );
    let first = s.save(FIXTURE).unwrap();
    let part = text(&first, "xl/tables/table1.xml").expect("table part");
    assert!(
        part.contains("<autoFilter ref=\"A1:C5\"><filterColumn colId=\"0\"><filters><filter val=\"Nut\"/><filter val=\"Screw\"/></filters></filterColumn></autoFilter>"),
        "{part}"
    );
    let sheet_xml = text(&first, &format!("xl/worksheets/sheet{}.xml", sheet + 1)).unwrap();
    assert!(!sheet_xml.contains("<autoFilter"), "{sheet_xml}");

    // Reopened: the criteria and the hidden rows come back, and the table keeps no sheet filter.
    let mut again = EditorSession::open(&first).unwrap();
    assert_eq!(hidden_rows(&again, sheet), [1, 3]);
    let table = &again.host().sheets[sheet as usize].tables[0];
    assert_eq!(table.filter_columns.len(), 1);
    assert_eq!(
        table.filter_columns[0].filters.as_ref().unwrap().values,
        ["Nut", "Screw"]
    );

    // Clearing the filter in a table part that came from the file rewrites only its autoFilter.
    again
        .apply_raw(
            "applyTableFilter",
            json!({"sheet": sheet, "table": 1, "colId": 0, "clear": true}),
        )
        .unwrap();
    assert!(hidden_rows(&again, sheet).is_empty());
    let second = again.save(&first).unwrap();
    let cleared = text(&second, "xl/tables/table1.xml").unwrap();
    assert!(
        !cleared.contains("filterColumn") && cleared.contains("<autoFilter ref=\"A1:C5\"/>"),
        "{cleared}"
    );
    let tail = |p: &str| p[p.find("<tableColumns").unwrap()..].to_owned();
    assert_eq!(
        tail(&cleared),
        tail(&part),
        "the rest of the part is as it was"
    );

    // Another style from the gallery is written into the part the file came with.
    again
        .apply_raw(
            "setTableStyle",
            json!({"sheet": sheet, "row": 1, "col": 1, "style": "TableStyleDark2"}),
        )
        .unwrap();
    let restyled = text(&again.save(&second).unwrap(), "xl/tables/table1.xml").unwrap();
    assert!(restyled.contains("name=\"TableStyleDark2\""), "{restyled}");
    assert!(!restyled.contains("TableStyleMedium2"), "{restyled}");
}

#[test]
fn a_missing_table_style_goes_after_the_columns_not_into_a_column_extension() {
    // Catches: `tableStyleInfo` inserted before the first `<extLst` of the part, which is the extension list of a
    // `tableColumn` when the file has x14 column extensions, so Excel rejects the part.
    let (s, sheet) = table_session();
    let saved = s.save(FIXTURE).unwrap();
    let part = text(&saved, "xl/tables/table1.xml").unwrap();
    let style_at = part.find("<tableStyleInfo").unwrap();
    let ext = "<extLst><ext uri=\"{X}\" xmlns:x14=\"urn:x14\"><x14:colExt/></ext></extLst>";
    let source_xml = format!(
        "{}{}",
        part[..style_at].replace(
            "<tableColumn id=\"1\" name=\"Name\"/>",
            &format!("<tableColumn id=\"1\" name=\"Name\">{ext}</tableColumn>")
        ),
        "</table>"
    );
    let source = with_part(&saved, "xl/tables/table1.xml", &source_xml);
    let mut again = EditorSession::open(&source).unwrap();
    again
        .apply_raw(
            "setTableStyle",
            json!({"sheet": sheet, "row": 1, "col": 1, "style": "TableStyleLight9"}),
        )
        .unwrap();
    let out = text(&again.save(&source).unwrap(), "xl/tables/table1.xml").unwrap();
    let columns_end = out.find("</tableColumns>").unwrap() + "</tableColumns>".len();
    assert!(
        out[columns_end..].starts_with("<tableStyleInfo name=\"TableStyleLight9\""),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            "<tableColumn id=\"1\" name=\"Name\">{ext}</tableColumn>"
        )),
        "the column's extension list is as it was: {out}"
    );
    assert_eq!(out.matches("<tableStyleInfo").count(), 1, "{out}");
}

#[test]
fn a_table_level_sort_state_does_not_outlive_a_new_sort() {
    // Catches: a part whose sort sits beside its `<autoFilter>` (CT_Table allows that) keeping the old sibling
    // `<sortState>` after the table is sorted again, so the file holds two contradicting sorts.
    let (s, sheet) = table_session();
    let saved = s.save(FIXTURE).unwrap();
    let part = text(&saved, "xl/tables/table1.xml").unwrap();
    let sibling =
        "<autoFilter ref=\"A1:C5\"/><sortState ref=\"A2:C5\"><sortCondition ref=\"B2:B5\"/></sortState>";
    assert!(part.contains("<autoFilter ref=\"A1:C5\"/>"), "{part}");
    let source = with_part(
        &saved,
        "xl/tables/table1.xml",
        &part.replace("<autoFilter ref=\"A1:C5\"/>", sibling),
    );
    let mut again = EditorSession::open(&source).unwrap();
    again
        .apply_raw(
            "sortTable",
            json!({"sheet": sheet, "table": 1, "colId": 0, "ascending": true}),
        )
        .unwrap();
    let out = text(&again.save(&source).unwrap(), "xl/tables/table1.xml").unwrap();
    assert_eq!(out.matches("<sortState").count(), 1, "{out}");
    let filter = &out[out.find("<autoFilter").unwrap()..out.find("</autoFilter>").unwrap()];
    assert!(
        filter.contains("<sortState ref=\"A2:C5\"><sortCondition ref=\"A2:A5\"/></sortState>"),
        "the new sort is inside the autoFilter: {out}"
    );
}

#[test]
fn sorting_a_tables_column_moves_only_that_tables_rows() {
    // Catches: a table sort that reaches the cells touching the table (the sheet's current region, here column D),
    // or the row below it, and Undo needing more than one step.
    let (mut s, sheet) = table_session();
    s.apply_raw(
        "sortTable",
        json!({"sheet": sheet, "table": 1, "colId": 1, "ascending": false}),
    )
    .unwrap();
    assert_eq!(
        column(&s, sheet, 0),
        ["Name", "Washer", "Bolt", "Screw", "Nut"],
        "rows follow Qty, largest first, under the header"
    );
    assert_eq!(
        column(&s, sheet, 3),
        ["n1", "n2", "n3", "n4"],
        "D touches the table but is not part of it"
    );
    let other = s.host().sheets[sheet as usize]
        .cells
        .iter()
        .find(|c| c.row == 7 && c.col == 0)
        .map(|c| format!("{:?}", c.value))
        .unwrap();
    assert!(other.contains("Other"), "{other}");
    let saved = s.save(FIXTURE).unwrap();
    let part = text(&saved, "xl/tables/table1.xml").unwrap();
    assert!(
        part.contains(
            "<sortState ref=\"A2:C5\"><sortCondition descending=\"1\" ref=\"B2:B5\"/></sortState>"
        ),
        "{part}"
    );
    undo(&mut s);
    assert_eq!(
        column(&s, sheet, 0),
        ["Name", "Bolt", "Nut", "Washer", "Screw"]
    );
}

#[test]
fn a_table_filter_hides_the_right_rows_and_is_one_undo_step() {
    // Catches: a checklist or condition hiding rows outside the table or the wrong ones (Nut kept, Bolt hidden),
    // clearing leaving rows hidden, and Undo or Redo needing more than one step.
    let (mut s, sheet) = table_session();
    // A condition on Qty: greater than 10 keeps Bolt, Washer and Screw.
    s.apply_raw(
        "applyTableFilter",
        json!({"sheet": sheet, "table": 1, "colId": 1,
               "custom": {"and": true, "items": [{"operator": "greaterThan", "val": "10"}]}}),
    )
    .unwrap();
    assert_eq!(hidden_rows(&s, sheet), [2], "only Nut (9) is hidden");
    // A second column narrows the first: Price 0.1 only.
    s.apply_raw(
        "applyTableFilter",
        json!({"sheet": sheet, "table": 1, "colId": 2, "blank": false, "values": ["0.1"]}),
    )
    .unwrap();
    assert_eq!(hidden_rows(&s, sheet), [1, 2, 4]);
    assert!(
        !hidden_rows(&s, sheet).contains(&7),
        "the row of data below the table stays visible"
    );
    undo(&mut s);
    assert_eq!(
        hidden_rows(&s, sheet),
        [2],
        "one undo takes back the Price filter only"
    );
    undo(&mut s);
    assert!(hidden_rows(&s, sheet).is_empty());
    assert!(s.host().sheets[sheet as usize].tables[0]
        .filter_columns
        .is_empty());
    redo(&mut s);
    assert_eq!(hidden_rows(&s, sheet), [2]);
    // Picking every value is no filter at all.
    s.apply_raw(
        "applyTableFilter",
        json!({"sheet": sheet, "table": 1, "colId": 1, "blank": false, "values": ["30", "9", "40", "12"]}),
    )
    .unwrap();
    assert!(hidden_rows(&s, sheet).is_empty());
}
