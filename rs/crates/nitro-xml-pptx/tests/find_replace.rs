// SPDX-License-Identifier: MIT
use nitro_xml_pptx::{edit::host::PptxHost, editor::PptxEditor};
use serde_json::json;
const INPUT: &[u8] = include_bytes!("../../../../fixtures/generated/find-replace/replace.pptx");
#[test]
fn styled_replace_save_and_undo() {
    // Catches: a match spanning bold/italic runs flattening untouched text, or Replace all making multiple undo steps.
    let mut editor = PptxEditor::open(INPUT).unwrap();
    let original = serde_json::to_value(&editor.session.host.slides).unwrap();
    assert_eq!(
        editor
            .replace_text(
                &json!({"query":"foo","replacement":"X","wholeWord":true,"caseSensitive":true}),
                true
            )
            .unwrap(),
        2
    );
    let saved = nitro_xml_pptx::write::save_pptx(&editor.session.host, INPUT).unwrap();
    let reopened = PptxHost::open(&saved).unwrap();
    let shape = &reopened.slides[0].elements[0];
    assert_eq!(shape.text.as_deref(), Some("X X food FOO"));
    assert!(shape.text_segments[0].bold);
    assert!(shape.text_segments[1].italic);
    editor.dispatch_command("edit.undo", &json!({})).unwrap();
    assert_eq!(
        serde_json::to_value(&editor.session.host.slides).unwrap(),
        original
    );
}
