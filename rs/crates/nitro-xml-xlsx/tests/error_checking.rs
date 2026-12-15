// SPDX-License-Identifier: MIT
//! Error checking over a real edit session: Convert to Number as one undo step, and Ignore Error through a save.
mod common;

use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::error_check::{is_ignored, Rule};
use nitro_xml_xlsx::model::DumpCellValue;
use nitro_xml_xlsx::write::save_xlsx;

/// A1, A2 and A4 hold a number as text, A3 holds a word.
const ROWS: &str = concat!(
    r#"<row r="1"><c r="A1" t="inlineStr"><is><t>5</t></is></c><c r="B1"><v>1</v></c></row>"#,
    r#"<row r="2"><c r="A2" t="inlineStr"><is><t>6</t></is></c><c r="B2"><v>2</v></c></row>"#,
    r#"<row r="3"><c r="A3" t="inlineStr"><is><t>x</t></is></c><c r="B3"><v>3</v></c></row>"#,
    r#"<row r="4"><c r="A4" t="inlineStr"><is><t>8</t></is></c><c r="B4"><v>4</v></c></row>"#,
);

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

fn value(host: &XlsxHost, row: u32, col: u32) -> DumpCellValue {
    host.sheets[0]
        .cells
        .iter()
        .find(|c| c.row == row && c.col == col)
        .map(|c| c.value.clone())
        .unwrap()
}

fn is_text(v: &DumpCellValue) -> bool {
    matches!(v, DumpCellValue::String(_))
}

#[test]
fn convert_to_number_is_all_or_nothing_and_one_undo_step() {
    // Catches: Convert to Number leaving the selection half converted when one cell is not a number, converting a word,
    // or taking one Ctrl+Z per cell.
    let mut ed = EditorSession::open(&common::workbook_with_rows(ROWS, "")).unwrap();
    let t = target("A1:A4");
    let flagged: Vec<(u32, u32)> = ed
        .error_findings(&t)
        .unwrap()
        .iter()
        .map(|(r, c, _)| (*r, *c))
        .collect();
    assert_eq!(flagged, vec![(0, 0), (1, 0), (3, 0)]);

    let refused = ed.convert_to_number(&[(0, 0, 0), (0, 2, 0)]);
    assert!(refused.is_err(), "the word in A3 is not a number");
    assert!(
        is_text(&value(ed.host(), 0, 0)),
        "A1 changed although the command was refused"
    );

    ed.convert_to_number(&[(0, 0, 0), (0, 1, 0), (0, 3, 0)])
        .unwrap();
    assert_eq!(value(ed.host(), 0, 0), DumpCellValue::Number(5.0));
    assert_eq!(value(ed.host(), 1, 0), DumpCellValue::Number(6.0));
    assert_eq!(value(ed.host(), 3, 0), DumpCellValue::Number(8.0));
    assert!(is_text(&value(ed.host(), 2, 0)));

    ed.dispatch_chrome("edit.undo", &t).unwrap();
    for row in [0, 1, 3] {
        assert!(
            is_text(&value(ed.host(), row, 0)),
            "one undo left row {} converted",
            row + 1
        );
    }
}

#[test]
fn ignore_error_is_saved_and_an_untouched_ignored_errors_is_carried_unchanged() {
    // Catches: Ignore Error not reaching the saved file, an <ignoredErrors> the file already had being rewritten or
    // dropped when only a cell was edited, and the old ranges or the other checks of a range being lost when a new one
    // is added.
    let carried = r#"<ignoredErrors><ignoredError sqref="A4 B7:B9" numberStoredAsText="1" unlockedFormula="1"/></ignoredErrors>"#;
    let book = common::workbook_with_rows(ROWS, carried);

    let mut untouched = EditorSession::open(&book).unwrap();
    untouched
        .apply_raw(
            "setCellInput",
            serde_json::json!({ "sheet": 0, "row": 0, "col": 1, "text": "9" }),
        )
        .unwrap();
    let saved = save_xlsx(untouched.host(), &book).unwrap();
    assert!(
        common::part(&saved, "xl/worksheets/sheet1.xml").contains(carried),
        "an edit elsewhere rewrote the file's <ignoredErrors>"
    );

    let mut ed = EditorSession::open(&book).unwrap();
    let t = target("A1:A4");
    let flagged: Vec<(u32, u32)> = ed
        .error_findings(&t)
        .unwrap()
        .iter()
        .map(|(r, c, _)| (*r, *c))
        .collect();
    assert_eq!(flagged, vec![(0, 0), (1, 0)], "A4 is ignored by the file");
    ed.ignore_errors(0, Rule::NumberStoredAsText, &[(0, 0)])
        .unwrap();
    let bytes = save_xlsx(ed.host(), &book).unwrap();
    let xml = common::part(&bytes, "xl/worksheets/sheet1.xml");
    assert!(xml.contains("unlockedFormula=\"1\""), "{xml}");

    let reopened = XlsxHost::open(&bytes).unwrap();
    let list = &reopened.sheets[0].ignored_errors;
    for (row, col) in [(0, 0), (3, 0), (7, 1)] {
        assert!(
            is_ignored(list, Rule::NumberStoredAsText, row, col),
            "({row}, {col}) is flagged again after the reopen"
        );
    }
    assert!(is_ignored(list, Rule::UnlockedFormula, 8, 1));
    assert!(
        !is_ignored(list, Rule::NumberStoredAsText, 1, 0),
        "A2 was not ignored"
    );
}
