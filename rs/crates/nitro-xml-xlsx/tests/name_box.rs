// SPDX-License-Identifier: MIT
//! Name Box: names listed as Excel lists them, and a name defined over a selection is one undo step that
//! saves as a `definedName` and reads back (#1060).
mod common;

use common::{part, workbook_with_names};
use nitro_xml_xlsx::edit::host::XlsxHost;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use nitro_xml_xlsx::names::{list_names, range_formula};
use nitro_xml_xlsx::write::save_xlsx;
use serde_json::json;

const NAMES: &str = "<definedName name=\"Revenue\">Sheet1!$A$1:$A$20</definedName>\
<definedName name=\"Local\" localSheetId=\"1\">'My Sheet'!$B$2</definedName>\
<definedName name=\"Hidden\" hidden=\"1\">Sheet1!$A$1</definedName>\
<definedName name=\"_xlnm._FilterDatabase\" localSheetId=\"0\" hidden=\"1\">Sheet1!$A$1:$B$20</definedName>\
<definedName name=\"_xlnm.Print_Area\" localSheetId=\"0\">Sheet1!$A$1:$B$20</definedName>\
<definedName name=\"Rate\">0.2</definedName>";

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

fn sheet_names(host: &XlsxHost) -> Vec<String> {
    host.sheets.iter().map(|s| s.name.clone()).collect()
}

fn define(
    ed: &mut EditorSession,
    name: &str,
    range: &str,
) -> Result<(), nitro_xml_opc::edit::EditError> {
    let r = nitro_xml_xlsx::address::parse_range(range).unwrap();
    ed.apply_raw(
        "defineName",
        json!({"name": name, "formula": range_formula("Sheet1", &r)}),
    )
}

#[test]
fn read_names_keep_their_scope_and_hide_what_excel_hides() {
    // Catches: a name read from the file losing its sheet scope (every name then shows as workbook-wide), or the
    // hidden, built-in and constant names Excel keeps out of the Name Box showing up in it.
    let bytes = workbook_with_names(NAMES);
    let host = XlsxHost::open(&bytes).unwrap();
    let listed = list_names(&sheet_names(&host), &host.workbook.defined_names);
    let got: Vec<_> = listed
        .iter()
        .map(|n| (n.name.as_str(), n.scope, n.refers_to.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("Revenue", None, "Sheet1!$A$1:$A$20"),
            ("Local", Some(1), "'My Sheet'!$B$2"),
        ]
    );
}

#[test]
fn defining_a_name_is_one_undo_step_and_saves_as_a_defined_name() {
    // Catches: a defined name that needs several undos or survives Undo, one that is not written to workbook.xml
    // (so a reopen loses it), or whose absolute reference is lost on the way out.
    let bytes = workbook_with_names(NAMES);
    let mut ed = EditorSession::open(&bytes).unwrap();
    let before = ed.host().workbook.defined_names.len();
    define(&mut ed, "TaxRate", "B2:B9").unwrap();
    assert_eq!(ed.host().workbook.defined_names.len(), before + 1);

    let saved = save_xlsx(ed.host(), &bytes).unwrap();
    let xml = part(&saved, "xl/workbook.xml");
    assert!(
        xml.contains("<definedName name=\"TaxRate\">Sheet1!$B$2:$B$9</definedName>"),
        "{xml}"
    );
    let reopened = XlsxHost::open(&saved).unwrap();
    let listed = list_names(&sheet_names(&reopened), &reopened.workbook.defined_names);
    assert!(listed
        .iter()
        .any(|n| n.name == "TaxRate" && n.scope.is_none()));
    assert!(
        xml.contains("_xlnm._FilterDatabase"),
        "other names survive: {xml}"
    );

    ed.dispatch_chrome("edit.undo", &target("A1")).unwrap();
    assert_eq!(ed.host().workbook.defined_names.len(), before);
    ed.dispatch_chrome("edit.redo", &target("A1")).unwrap();
    assert_eq!(ed.host().workbook.defined_names.len(), before + 1);
}

#[test]
fn a_refused_definition_changes_nothing() {
    // Catches: a cell-like, spaced or already-used name written anyway (Excel then repairs or drops the file),
    // a formula that is not a reference, and a refusal that still leaves an undo step or a dirty workbook.
    let bytes = workbook_with_names(NAMES);
    let mut ed = EditorSession::open(&bytes).unwrap();
    let before = ed.host().workbook.defined_names.len();
    for (name, formula, code) in [
        ("A1", "Sheet1!$B$2", "name_invalid"),
        ("R", "Sheet1!$B$2", "name_invalid"),
        ("two words", "Sheet1!$B$2", "name_invalid"),
        ("1st", "Sheet1!$B$2", "name_invalid"),
        ("revenue", "Sheet1!$B$2", "name_exists"),
        ("Fresh", "0.2", "reference_invalid"),
        ("Fresh", "Nowhere!$B$2", "reference_invalid"),
    ] {
        let err = ed
            .apply_raw("defineName", json!({"name": name, "formula": formula}))
            .expect_err(name);
        assert!(err.to_string().contains(code), "{name}: {err}");
    }
    assert_eq!(ed.host().workbook.defined_names.len(), before);
    assert!(!ed.host().workbook_dirty);
}
