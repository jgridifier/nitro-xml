// SPDX-License-Identifier: MIT
//! Find & Replace on the pptx editor: Replace All across slides is one undo step, the replaced text keeps
//! the first run's formatting, and the result survives save and reopen.
use nitro_xml_pptx::edit::find::{find_text, TextQuery};
use nitro_xml_pptx::edit::shapes::TextSegmentSnap;
use nitro_xml_pptx::editor::PptxEditor;

const FIXTURE: &[u8] = include_bytes!("../../../../fixtures/generated/pptx/slides_10.pptx");

fn seg(text: &str, bold: bool) -> TextSegmentSnap {
    TextSegmentSnap {
        text: text.into(),
        bold,
        ..TextSegmentSnap::default()
    }
}

fn query(q: &str) -> TextQuery {
    TextQuery {
        query: q.into(),
        match_case: false,
        whole_word: true,
    }
}

/// Two slides carry "Quarterly" text: slide 0 as a bold run between plain ones, slide 1 as plain text.
fn editor() -> PptxEditor {
    let mut e = PptxEditor::open(FIXTURE).unwrap();
    let host = &mut e.session.host;
    let a = &mut host.slides[0].elements[0];
    a.text_segments = vec![
        seg("The ", false),
        seg("Quarterly", true),
        seg(" review", false),
    ];
    a.text = Some("The Quarterly review".into());
    let b = &mut host.slides[1].elements[0];
    b.text_segments = vec![seg("quarterly numbers", false)];
    b.text = Some("quarterly numbers".into());
    host.dirty_parts.insert(host.slides[0].path.clone());
    host.dirty_parts.insert(host.slides[1].path.clone());
    e
}

fn text_of(e: &PptxEditor, slide: usize) -> String {
    e.session.host.slides[slide].elements[0]
        .text_segments
        .iter()
        .map(|s| s.text.as_str())
        .collect()
}

#[test]
fn replace_all_is_one_undo_step_and_keeps_the_first_runs_format() {
    // Catches: Replace All taking one undo step per slide, or flattening the bold run it replaced into plain text.
    let mut e = editor();
    let n = e.replace_text(&query("quarterly"), "Annual", None).unwrap();
    assert_eq!(n, 2);
    assert_eq!(text_of(&e, 0), "The Annual review");
    let seg = &e.session.host.slides[0].elements[0].text_segments;
    assert_eq!(
        seg.iter()
            .map(|s| (s.text.as_str(), s.bold))
            .collect::<Vec<_>>(),
        [("The ", false), ("Annual", true), (" review", false)]
    );
    assert_eq!(text_of(&e, 1), "Annual numbers");
    e.dispatch_command("edit.undo", &serde_json::Value::Null)
        .unwrap();
    assert_eq!(text_of(&e, 0), "The Quarterly review");
    assert_eq!(text_of(&e, 1), "quarterly numbers");
}

#[test]
fn replacement_survives_save_and_reopen() {
    // Catches: a replacement shown in the editor but not written to the slide part.
    let mut e = editor();
    e.replace_text(&query("quarterly"), "Annual", None).unwrap();
    let saved = e.save().unwrap();
    let again = PptxEditor::open(&saved).unwrap();
    assert!(find_text(&again.session.host, &query("annual")).len() >= 2);
    assert!(find_text(&again.session.host, &query("quarterly")).is_empty());
}

#[test]
fn replace_one_changes_only_the_chosen_match() {
    // Catches: Replace (single) replacing every match in the deck.
    let mut e = editor();
    let hits = find_text(&e.session.host, &query("quarterly"));
    let first = &hits[0];
    let at = (first.slide, first.shape_id.as_str(), first.start);
    assert_eq!(
        e.replace_text(&query("quarterly"), "Annual", Some(at))
            .unwrap(),
        1
    );
    assert_eq!(text_of(&e, 0), "The Annual review");
    assert_eq!(text_of(&e, 1), "quarterly numbers");
}
