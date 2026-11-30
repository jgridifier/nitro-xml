// SPDX-License-Identifier: MIT
use nitro_xml_xlsx::{
    edit::XlsxHost,
    editor::{EditorSession, SelectionTarget},
};
use serde_json::json;
const INPUT: &[u8] = include_bytes!("../../../../fixtures/generated/find-replace/replace.xlsx");
#[test]
fn literal_replace_preserves_formulas_and_undo() {
    // Catches: formula destruction, replacement becoming a formula, and fragmented Replace all undo.
    let mut editor = EditorSession::open(INPUT).unwrap();
    let original = serde_json::to_value(&editor.host().sheets[0].cells).unwrap();
    assert_eq!(editor.replace_text(&json!({"query":"foo", "replacement":"=literal", "caseSensitive":true,"wholeWord":true}), true).unwrap(), 3);
    let saved = editor.save(INPUT).unwrap();
    let reopened = XlsxHost::open(&saved).unwrap();
    let cells = &reopened.sheets[0].cells;
    assert_eq!(
        cells[0].value,
        nitro_xml_xlsx::model::DumpCellValue::String("İ =literal =literal food FOO".into())
    );
    assert_eq!(cells[1].formula.as_deref(), Some("\"foo\""));
    assert!(cells[0].formula.is_none());
    editor
        .dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
        .unwrap();
    assert_eq!(
        serde_json::to_value(&editor.host().sheets[0].cells).unwrap(),
        original
    );
}
