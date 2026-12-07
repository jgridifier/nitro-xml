// SPDX-License-Identifier: MIT
//! Manage Rules: list, edit, reorder, re-range and delete conditional-format rules, then save and
//! reopen. The workbook is built in the test so every carried rule is visible beside its test.
mod common;

use common::{part, workbook};
use nitro_xml_opc::edit::EditError;
use nitro_xml_xlsx::cf::manage::list_json;
use nitro_xml_xlsx::edit::XlsxHost;
use nitro_xml_xlsx::editor::{EditorSession, SelectionTarget};
use serde_json::{json, Value};

/// Three carried blocks, as Excel writes them: a cell-value rule with its own format, a block that
/// holds two rules (a formula rule and a data bar), and a text rule.
const RULES: &str = concat!(
    "<conditionalFormatting sqref=\"A1:A10\" xr:uid=\"{1}\"><cfRule type=\"cellIs\" dxfId=\"0\" priority=\"1\" operator=\"greaterThan\"><formula>5</formula></cfRule></conditionalFormatting>",
    "<conditionalFormatting sqref=\"A11:A20\"><cfRule type=\"expression\" dxfId=\"0\" priority=\"2\" stopIfTrue=\"1\"><formula>MOD(A11,2)=0</formula></cfRule>",
    "<cfRule type=\"dataBar\" priority=\"3\"><dataBar><cfvo type=\"min\"/><cfvo type=\"max\"/><color rgb=\"FF638EC6\"/></dataBar></cfRule></conditionalFormatting>",
    "<conditionalFormatting sqref=\"B1:B20\"><cfRule type=\"containsText\" dxfId=\"0\" priority=\"4\" operator=\"containsText\" text=\"Open\"><formula>NOT(ISERROR(SEARCH(\"Open\",B1)))</formula></cfRule></conditionalFormatting>"
);

fn session(rules: &str) -> (EditorSession, Vec<u8>) {
    let bytes = workbook(rules);
    (EditorSession::open(&bytes).expect("open"), bytes)
}

fn rules(host: &XlsxHost) -> Vec<Value> {
    list_json(host, 0, None).expect("list")["rules"]
        .as_array()
        .expect("rules")
        .clone()
}

fn summaries(host: &XlsxHost) -> Vec<String> {
    rules(host)
        .iter()
        .map(|r| {
            format!(
                "{} @{} p{} stop={}",
                r["summary"], r["sqref"], r["priority"], r["stopIfTrue"]
            )
        })
        .collect()
}

fn id_of(host: &XlsxHost, summary_part: &str) -> String {
    rules(host)
        .iter()
        .find(|r| r["summary"].as_str().unwrap().contains(summary_part))
        .unwrap_or_else(|| panic!("no rule {summary_part}"))["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn refused(r: Result<(), EditError>) -> String {
    match r {
        Err(EditError::Refused { message, .. }) => message,
        // The session reports a refused command as a rolled-back step carrying `code: message`.
        Err(EditError::Rollback { cause, .. }) => cause,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn undo(s: &mut EditorSession) {
    s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .expect("undo");
}

#[test]
fn edit_reorder_re_range_and_delete_survive_save_and_reopen() {
    // Catches: a manager edit that changes the painted model but not the saved markup (or the other
    // way round), a Move that does not swap priorities, and an edit that touches rules it did not name.
    let (mut s, bytes) = session(RULES);
    let before = summaries(s.host());
    assert_eq!(before.len(), 4);
    assert!(before[0].contains("Cell Value > 5"), "{before:?}");

    // Edit rule 1: new operands, keep its own blue format, stop if true.
    let first = id_of(s.host(), "> 5");
    s.apply_raw(
        "updateCfRule",
        json!({"sheet":0,"id":first,"rule":{"kind":"between","values":["2","8"],"style":"keep","stopIfTrue":true}}),
    )
    .unwrap();
    // The bar moves up past the formula rule, then the text rule is deleted, then the formula rule is re-ranged.
    let bar = id_of(s.host(), "Data Bar");
    s.apply_raw("moveCfRule", json!({"sheet":0,"id":bar,"direction":"up"}))
        .unwrap();
    let text = id_of(s.host(), "contains");
    s.apply_raw("deleteCfRule", json!({"sheet":0,"id":text}))
        .unwrap();
    let formula = id_of(s.host(), "Formula");
    s.apply_raw(
        "setCfRuleRange",
        json!({"sheet":0,"id":formula,"sqref":"A11:A15"}),
    )
    .unwrap();

    let want = summaries(s.host());
    assert_eq!(
        want,
        [
            "\"Cell Value between 2 and 8\" @\"A1:A10\" p1 stop=true",
            "\"Data Bar\" @\"A11:A20\" p2 stop=false",
            "\"Formula: =MOD(A11,2)=0\" @\"A11:A15\" p3 stop=true",
        ]
    );

    let saved = s.save(&bytes).expect("save");
    let sheet = part(&saved, "xl/worksheets/sheet1.xml");
    assert!(
        !sheet.contains("containsText"),
        "deleted rule must not be saved: {sheet}"
    );
    assert!(sheet.contains("sqref=\"A11:A15\""), "{sheet}");
    assert!(
        sheet.contains("xr:uid=\"{1}\"><cfRule type=\"cellIs\" dxfId=\"0\" priority=\"1\" stopIfTrue=\"1\" operator=\"between\"><formula>2</formula><formula>8</formula>"),
        "{sheet}"
    );
    let reopened = XlsxHost::open(&saved).expect("reopen");
    assert_eq!(
        summaries(&reopened),
        want,
        "saved file must read back as the edited rules"
    );
    // The edited cellIs kept the file's own format: no new dxf was needed for it.
    assert!(part(&saved, "xl/styles.xml").contains("<dxfs count=\"1\">"));

    // Every manager action was one undo step.
    for _ in 0..4 {
        undo(&mut s);
    }
    assert_eq!(summaries(s.host()), before);
    let again = s.save(&bytes).expect("save after undo");
    assert_eq!(
        part(&again, "xl/worksheets/sheet1.xml"),
        part(&bytes, "xl/worksheets/sheet1.xml"),
        "undo to the start must save the file untouched"
    );
}

#[test]
fn a_block_with_two_rules_keeps_the_other_rule_where_it_was() {
    // Catches: re-ranging one rule of a shared block moving its neighbour too (the block's sqref is shared).
    let (mut s, bytes) = session(RULES);
    let bar = id_of(s.host(), "Data Bar");
    s.apply_raw(
        "setCfRuleRange",
        json!({"sheet":0,"id":bar,"sqref":"C1:C5"}),
    )
    .unwrap();
    let list = summaries(s.host());
    assert!(
        list.iter()
            .any(|l| l.contains("Data Bar") && l.contains("C1:C5")),
        "{list:?}"
    );
    assert!(
        list.iter()
            .any(|l| l.contains("Formula") && l.contains("A11:A20")),
        "{list:?}"
    );
    let saved = s.save(&bytes).expect("save");
    let reopened = XlsxHost::open(&saved).expect("reopen");
    assert_eq!(summaries(&reopened), list);
}

#[test]
fn a_new_format_is_written_as_a_dxf_the_rule_points_at() {
    // Catches: a rule edited to a built-in format saved without its dxf (or pointing at the carried one).
    let (mut s, bytes) = session(RULES);
    let id = id_of(s.host(), "> 5");
    s.apply_raw(
        "updateCfRule",
        json!({"sheet":0,"id":id,"rule":{"kind":"lessThan","values":["3"],"style":"yellow"}}),
    )
    .unwrap();
    let saved = s.save(&bytes).expect("save");
    assert!(part(&saved, "xl/styles.xml").contains("<dxfs count=\"2\">"));
    assert!(part(&saved, "xl/worksheets/sheet1.xml")
        .contains("dxfId=\"1\" priority=\"1\" operator=\"lessThan\""));
    let reopened = XlsxHost::open(&saved).expect("reopen");
    let list = rules(&reopened);
    assert_eq!(list[0]["preview"]["fill"], json!("#FFEB9C"));
}

#[test]
fn refusals_name_what_is_wrong_and_change_nothing() {
    // Catches: a bad range, formula, id or direction being defaulted or half-applied instead of refused.
    let (mut s, _) = session(RULES);
    let before = summaries(s.host());
    let id = id_of(s.host(), "> 5");
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "setCfRuleRange",
            json!({"sheet":0,"id":id,"sqref":"A1:Z"}),
            "not a valid range",
        ),
        (
            "setCfRuleRange",
            json!({"sheet":0,"id":id,"sqref":""}),
            "empty",
        ),
        (
            "updateCfRule",
            json!({"sheet":0,"id":id,"rule":{"kind":"expression","values":["=SUM(("],"style":"keep"}}),
            "not a valid formula",
        ),
        (
            "updateCfRule",
            json!({"sheet":0,"id":id,"rule":{"kind":"between","values":["1"],"style":"keep"}}),
            "needs 2",
        ),
        (
            "updateCfRule",
            json!({"sheet":0,"id":id,"rule":{"stopIfTrue":"yes"}}),
            "true or false",
        ),
        (
            "updateCfRule",
            json!({"sheet":0,"id":id,"rule":{"preset":"no-such"}}),
            "unknown",
        ),
        (
            "updateCfRule",
            json!({"sheet":0,"id":"abc","rule":{"stopIfTrue":true}}),
            "`id`",
        ),
        (
            "updateCfRule",
            json!({"sheet":0,"id":"99.0","rule":{"stopIfTrue":true}}),
            "no longer exists",
        ),
        ("deleteCfRule", json!({"sheet":0}), "`id` is required"),
        ("deleteCfRule", json!({"id":id}), "`sheet` is required"),
        (
            "moveCfRule",
            json!({"sheet":0,"id":id,"direction":"sideways"}),
            "\"up\" or \"down\"",
        ),
        (
            "moveCfRule",
            json!({"sheet":0,"id":id,"direction":"up"}),
            "highest priority",
        ),
    ];
    for (cmd, args, want) in cases {
        let msg = refused(s.apply_raw(cmd, args.clone()));
        assert!(msg.contains(want), "{cmd} {args}: {msg}");
    }
    // A formula rule is relative to its first cell: moving the range's start would change what it tests.
    let formula = id_of(s.host(), "Formula");
    let msg = refused(s.apply_raw(
        "setCfRuleRange",
        json!({"sheet":0,"id":formula,"sqref":"A12:A20"}),
    ));
    assert!(msg.contains("first cell"), "{msg}");
    assert_eq!(summaries(s.host()), before);
    assert!(
        s.host().dirty_sheets.is_empty(),
        "a refused edit must not dirty the sheet"
    );
}

#[test]
fn a_data_bar_with_extension_data_is_listed_but_not_rewritten() {
    // Catches: editing or deleting a data bar whose x14 extension (its real settings) would be left dangling in the file.
    let ext = concat!(
        "<conditionalFormatting sqref=\"A1:A5\"><cfRule type=\"dataBar\" priority=\"1\"><dataBar><cfvo type=\"min\"/><cfvo type=\"max\"/><color rgb=\"FF638EC6\"/></dataBar>",
        "<extLst><ext uri=\"{B025F937-C7B1-47D3-B67F-A62EFF666E3E}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\"><x14:id>{AAAAAAAA-0000-0000-0000-000000000001}</x14:id></ext></extLst></cfRule></conditionalFormatting>"
    );
    let (mut s, _) = session(ext);
    let list = rules(s.host());
    assert_eq!(list[0]["locked"], json!(true));
    assert_eq!(list[0]["editable"], json!(false));
    let id = list[0]["id"].as_str().unwrap().to_owned();
    for (cmd, args) in [
        ("deleteCfRule", json!({"sheet":0,"id":id})),
        (
            "updateCfRule",
            json!({"sheet":0,"id":id,"rule":{"stopIfTrue":true}}),
        ),
        ("setCfRuleRange", json!({"sheet":0,"id":id,"sqref":"A1:A9"})),
    ] {
        let msg = refused(s.apply_raw(cmd, args));
        assert!(msg.contains("Excel 2010"), "{msg}");
    }
}

#[test]
fn list_filters_to_the_selection_and_orders_by_priority() {
    // Catches: "Current Selection" listing rules that do not touch the selection, and a list not in priority order.
    let (s, _) = session(RULES);
    let sel = list_json(s.host(), 0, Some("B3")).unwrap();
    let only: Vec<&str> = sel["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["type"].as_str().unwrap())
        .collect();
    assert_eq!(only, ["containsText"]);
    let all: Vec<i64> = rules(s.host())
        .iter()
        .map(|r| r["priority"].as_i64().unwrap())
        .collect();
    assert_eq!(all, [1, 2, 3, 4]);
    assert!(
        list_json(s.host(), 0, Some("A1:Q")).is_err(),
        "a bad range is refused, not ignored"
    );
    assert!(list_json(s.host(), 7, None).is_err());
}

#[test]
fn rules_authored_this_session_can_be_managed_too() {
    // Catches: a rule added by the New Rule dialog getting an id the manager cannot resolve after save.
    let (mut s, bytes) = session(RULES);
    s.apply_raw(
        "addConditionalFormat",
        json!({"sheet":0,"range":"C1:C9","rule":{"kind":"greaterThan","values":["4"],"style":"green","stopIfTrue":false}}),
    )
    .unwrap();
    let id = id_of(s.host(), "> 4");
    s.apply_raw("moveCfRule", json!({"sheet":0,"id":id,"direction":"up"}))
        .unwrap();
    s.apply_raw(
        "updateCfRule",
        json!({"sheet":0,"id":id,"rule":{"kind":"greaterThan","values":["6"],"style":"keep"}}),
    )
    .unwrap();
    let want = summaries(s.host());
    let saved = s.save(&bytes).expect("save");
    assert_eq!(summaries(&XlsxHost::open(&saved).expect("reopen")), want);
}

#[test]
fn a_whole_manager_session_is_one_undo_step_and_a_bad_change_changes_nothing() {
    // Catches: a Manage Rules Apply that takes one undo step per change (Ctrl+Z leaves a half-applied list), and a batch
    // whose later change is refused but whose earlier changes stay applied.
    let (mut s, bytes) = session(RULES);
    let before = summaries(s.host());
    let changes = json!([
        {"op":"update","at":0,"rule":{"kind":"between","values":["2","8"],"style":"keep","stopIfTrue":true}},
        {"op":"setRange","at":1,"sqref":"A11:A15"},
        {"op":"delete","at":3},
        {"op":"add","range":"C1:C5","preset":"above-average","stopIfTrue":true},
        {"op":"move","at":3,"direction":"up"},
        {"op":"move","at":2,"direction":"up"},
        {"op":"move","at":1,"direction":"up"}
    ]);
    let err = s
        .apply_raw(
            "applyCfChanges",
            json!({"sheet":0,"changes":changes.as_array().unwrap().iter().take(6).chain([&json!({"op":"update","at":99,"rule":{"stopIfTrue":true}})]).collect::<Vec<_>>()}),
        )
        .map(|_| ());
    let msg = refused(err);
    assert!(
        msg.contains("Change 7 of 7") && msg.contains("position 99"),
        "{msg}"
    );
    assert_eq!(
        summaries(s.host()),
        before,
        "a refused batch must change nothing"
    );
    assert_eq!(
        part(&s.save(&bytes).unwrap(), "xl/worksheets/sheet1.xml"),
        part(&bytes, "xl/worksheets/sheet1.xml")
    );

    s.apply_raw("applyCfChanges", json!({"sheet":0,"changes":changes}))
        .unwrap();
    let after = summaries(s.host());
    assert_eq!(after.len(), 4, "{after:?}");
    assert!(after[0].contains("C1:C5"), "{after:?}");
    assert!(after[0].ends_with("stop=true"), "{after:?}");
    assert!(after.iter().any(|r| r.contains("A11:A15")), "{after:?}");

    undo(&mut s);
    assert_eq!(
        summaries(s.host()),
        before,
        "one Ctrl+Z reverts the whole session"
    );
    assert_eq!(
        part(&s.save(&bytes).unwrap(), "xl/worksheets/sheet1.xml"),
        part(&bytes, "xl/worksheets/sheet1.xml"),
        "undo restores the original markup"
    );
}
