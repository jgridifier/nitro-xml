// SPDX-License-Identifier: MIT
//! Data Validation editor: set, overlap-split, clear, then save and reopen; refusals leave the sheet alone.
//! The workbook is built in the test so every carried rule is visible beside its test.
mod common;

use common::{part, workbook};
use nitro_xml_opc::edit::EditError;
use nitro_xml_xlsx::edit::dv::get_json;
use nitro_xml_xlsx::edit::XlsxHost;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use serde_json::{json, Value};

const CARRIED: &str = "<dataValidations count=\"1\"><dataValidation type=\"list\" allowBlank=\"1\" showInputMessage=\"1\" showErrorMessage=\"1\" sqref=\"B1:B10\"><formula1>\"Open,Closed\"</formula1></dataValidation></dataValidations>";

fn sqrefs(host: &XlsxHost) -> Vec<(String, String)> {
    host.sheet(0)
        .expect("sheet")
        .data_validations
        .iter()
        .map(|r| {
            (
                r.validation_type.clone(),
                r.ranges
                    .iter()
                    .map(nitro_xml_xlsx::format_range)
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        })
        .collect()
}

fn at(host: &XlsxHost, cell: (u32, u32)) -> Value {
    get_json(host, 0, cell.0, cell.1).expect("get")["rule"].clone()
}

fn refused(r: Result<(), EditError>) -> String {
    match r {
        Err(EditError::Refused { message, .. }) => message,
        Err(EditError::Rollback { cause, .. }) => cause,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn set(s: &mut EditorSession, sqref: &str, spec: Value) -> Result<(), EditError> {
    s.apply_raw(
        "setDataValidation",
        json!({"sheet":0,"sqref":sqref,"spec":spec}),
    )
    .map(|_| ())
}

#[test]
fn set_split_and_clear_save_and_reopen_with_one_undo_step_each() {
    // Catches: a rule that covers a cell another rule also covers (Excel repairs such a file), an edit the
    // saved markup does not carry, an inverted in-cell-dropdown flag, and an undo that needs more than one step.
    let bytes = workbook(CARRIED);
    let mut s = EditorSession::open(&bytes).expect("open");
    assert_eq!(sqrefs(s.host()), [("list".into(), "B1:B10".into())]);

    // A whole-number rule over the middle of the carried list splits it in two.
    set(
        &mut s,
        "B4:B5",
        json!({"type":"whole","operator":"between","formula1":"1","formula2":"10","errorStyle":"warning","errorTitle":"Range","error":"1 to 10 please","promptTitle":"Count","prompt":"A whole number"}),
    )
    .unwrap();
    assert_eq!(
        sqrefs(s.host()),
        [
            ("list".into(), "B1:B3 B6:B10".into()),
            ("whole".into(), "B4:B5".into())
        ]
    );
    // A list over a range, with the arrow hidden.
    set(
        &mut s,
        "C1",
        json!({"type":"list","formula1":"$B$1:$B$3","inCellDropdown":false,"allowBlank":false}),
    )
    .unwrap();
    let c1 = at(s.host(), (0, 2));
    assert_eq!(c1["inCellDropdown"], json!(false));
    assert_eq!(c1["allowBlank"], json!(false));
    assert_eq!(at(s.host(), (3, 1))["errorStyle"], json!("warning"));

    let saved = s.save(&bytes).expect("save");
    let sheet = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<dataValidations count=\"3\">"), "{sheet}");
    assert!(
        sheet.contains("sqref=\"C1\"><formula1>$B$1:$B$3</formula1>")
            && sheet.contains("showDropDown=\"1\""),
        "the arrow is hidden with showDropDown=1: {sheet}"
    );
    assert!(sheet.contains("errorStyle=\"warning\""), "{sheet}");
    assert_eq!(
        sheet.matches("<dataValidations").count(),
        1,
        "the carried block must not be written twice: {sheet}"
    );
    let reopened = XlsxHost::open(&saved).expect("reopen");
    assert_eq!(sqrefs(&reopened), sqrefs(s.host()));
    assert_eq!(at(&reopened, (0, 2))["inCellDropdown"], json!(false));

    // Clearing the middle of the whole-number rule and the carried list's tail.
    s.apply_raw("clearDataValidation", json!({"sheet":0,"sqref":"B5:B8"}))
        .unwrap();
    assert_eq!(
        sqrefs(s.host()),
        [
            ("list".into(), "B1:B3 B9:B10".into()),
            ("whole".into(), "B4".into()),
            ("list".into(), "C1".into())
        ]
    );
    for _ in 0..3 {
        s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
            .expect("undo");
    }
    assert_eq!(sqrefs(s.host()), [("list".into(), "B1:B10".into())]);
    let again = s.save(&bytes).expect("save after undo");
    assert_eq!(
        part(&again, "xl/worksheets/sheet1.xml"),
        part(&bytes, "xl/worksheets/sheet1.xml"),
        "undo to the start must save the sheet untouched"
    );
}

#[test]
fn refused_rules_change_nothing() {
    // Catches: a bad range, a bad formula, an over-long typed list or a minimum above the maximum reaching the
    // sheet, and a validation Excel keeps in an extension being rewritten out from under it.
    let ext = "<extLst><ext uri=\"{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\" xmlns:xm=\"http://schemas.microsoft.com/office/excel/2006/main\"><x14:dataValidations count=\"1\"><x14:dataValidation type=\"list\" allowBlank=\"1\"><x14:formula1><xm:f>Other!$A$1:$A$3</xm:f></x14:formula1><xm:sqref>D1:D5</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst>";
    let bytes =
        workbook(&format!("{CARRIED}{ext}").replace("<dataValidations", "<dataValidations"));
    let mut s = EditorSession::open(&bytes).expect("open");
    let before = sqrefs(s.host());
    let long = format!("\"{}\"", "ab,".repeat(90));
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "A1:Q",
            json!({"type":"custom","formula1":"A1>0"}),
            "not a valid range",
        ),
        ("", json!({"type":"custom","formula1":"A1>0"}), "empty"),
        (
            "A1",
            json!({"type":"custom","formula1":"A1>("}),
            "not a valid formula",
        ),
        ("A1", json!({"type":"list","formula1":long}), "255"),
        ("A1", json!({"type":"list","formula1":"\" , \""}), "empty"),
        (
            "A1",
            json!({"type":"whole","operator":"between","formula1":"9","formula2":"3"}),
            "minimum",
        ),
        (
            "A1",
            json!({"type":"whole","operator":"between","formula1":"1"}),
            "formula2",
        ),
        (
            "A1",
            json!({"type":"whole","operator":"equal","formula1":"1","formula2":"2"}),
            "one value",
        ),
        (
            "A1",
            json!({"type":"whole","formula1":"1.5","formula2":"4"}),
            "whole number",
        ),
        (
            "A1",
            json!({"type":"decimal","operator":"sideways","formula1":"1"}),
            "operator",
        ),
        ("A1", json!({"type":"mystery","formula1":"1"}), "type"),
        (
            "A1",
            json!({"type":"custom","formula1":"1","errorStyle":"loud"}),
            "errorStyle",
        ),
        (
            "A1",
            json!({"type":"custom","formula1":"1","colour":"red"}),
            "colour",
        ),
        (
            "A1",
            json!({"type":"custom","formula1":"1","inCellDropdown":true}),
            "list rule only",
        ),
        (
            "A1",
            json!({"type":"custom","formula1":"1","errorTitle":"x".repeat(33)}),
            "errorTitle",
        ),
        (
            "A1",
            json!({"type":"custom","formula1":"1","allowBlank":"yes"}),
            "allowBlank",
        ),
    ];
    for (sqref, spec, want) in cases {
        let msg = refused(set(&mut s, sqref, spec.clone()));
        assert!(
            msg.contains(want),
            "{spec} on {sqref:?}: wanted {want:?} in {msg:?}"
        );
    }
    assert!(s
        .apply_raw("setDataValidation", json!({"sheet":0,"sqref":"A1"}))
        .is_err());
    assert_eq!(
        sqrefs(s.host()),
        before,
        "a refusal must not change the sheet"
    );
    let saved = s.save(&bytes).expect("save");
    assert_eq!(
        part(&saved, "xl/worksheets/sheet1.xml"),
        part(&bytes, "xl/worksheets/sheet1.xml"),
        "refusals leave the saved sheet untouched"
    );
}

#[test]
fn a_list_on_another_sheet_kept_in_the_extension_can_be_edited() {
    // Catches: a drop-down list whose items are on another sheet, which Excel 2007 files keep in an extension, refusing
    // every change ("it cannot be edited here"), or saved in both places once changed.
    let ext = "<extLst><ext uri=\"{CCE6A557-97BC-4b89-ADB6-D9C93CAAB3DF}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\" xmlns:xm=\"http://schemas.microsoft.com/office/excel/2006/main\"><x14:dataValidations count=\"1\"><x14:dataValidation type=\"list\" allowBlank=\"1\"><x14:formula1><xm:f>Other!$A$1:$A$3</xm:f></x14:formula1><xm:sqref>D1:D5</xm:sqref></x14:dataValidation></x14:dataValidations></ext></extLst>";
    let bytes = workbook(&format!("{CARRIED}{ext}"));
    let mut s = EditorSession::open(&bytes).expect("open");
    set(&mut s, "D2", json!({"type":"custom","formula1":"1"})).expect("edit");
    let saved = s.save(&bytes).expect("save");
    let xml = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(!xml.contains("x14:dataValidation"), "{xml}");
    assert!(
        xml.contains("sqref=\"D1 D3:D5\"><formula1>Other!$A$1:$A$3</formula1>"),
        "{xml}"
    );
}

#[test]
fn any_value_keeps_its_input_message_and_without_one_is_no_rule() {
    // Catches: an any-value cell whose help text (input message) is dropped on save, a type="none" written out (Excel
    // omits the attribute), and an any-value rule with no messages left behind as an empty rule.
    let bytes = workbook(CARRIED);
    let mut s = EditorSession::open(&bytes).expect("open");
    set(
        &mut s,
        "A1:A3",
        json!({"type":"any","promptTitle":"Count","prompt":"Type how many.","showInputMessage":true}),
    )
    .unwrap();
    let rule = at(s.host(), (1, 0));
    assert_eq!(rule["type"], json!("any"));
    assert_eq!(rule["prompt"], json!("Type how many."));
    // Nothing is enforced: no value is refused.
    assert!(matches!(
        nitro_xml_xlsx::validation::validate(s.host(), 0, 0, 0, "anything"),
        nitro_xml_xlsx::validation::Verdict::Valid
    ));
    let saved = s.save(&bytes).expect("save");
    let sheet = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(
        sheet.contains("promptTitle=\"Count\" prompt=\"Type how many.\" sqref=\"A1:A3\""),
        "{sheet}"
    );
    assert!(
        !sheet.contains("type=\"none\""),
        "Excel writes no type for an any-value rule: {sheet}"
    );
    let reopened = XlsxHost::open(&saved).expect("reopen");
    assert_eq!(at(&reopened, (1, 0))["prompt"], json!("Type how many."));
    assert_eq!(at(&reopened, (1, 0))["type"], json!("any"));

    // No message, no rule.
    set(&mut s, "A1:A3", json!({"type":"any"})).unwrap();
    assert_eq!(sqrefs(s.host()), [("list".into(), "B1:B10".into())]);
    assert!(refused(set(&mut s, "A1", json!({"type":"any","formula1":"1"}))).contains("no values"));
}
