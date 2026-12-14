// SPDX-License-Identifier: MIT
//! A shape's `text` summary reads the same before an edit, after it and after save and reopen (#1382): list markers
//! spelled out and `\n` for a line break, as the loader gives it.
use nitro_xml_pptx::edit::find::{replace_text, TextQuery};
use nitro_xml_pptx::edit::host::PptxHost;
use nitro_xml_pptx::edit::shapes::{stored_text_of, summary_text_of};
use nitro_xml_pptx::write::save_pptx;

const LISTS: &[u8] = include_bytes!("../../../../fixtures/real/pptx/poi-60810.pptx");
const PLAIN: &[u8] = include_bytes!("../../../../fixtures/generated/pptx/slides_10.pptx");

fn texts(host: &PptxHost) -> Vec<Option<String>> {
    host.slides
        .iter()
        .flat_map(|s| s.elements.iter().map(|e| e.text.clone()))
        .collect()
}

#[test]
fn replacing_a_word_in_bulleted_and_numbered_lists_keeps_the_summary_until_reopen() {
    // Catches: an edit rebuilding `text` without its list markers ("• one" before, "one" after, "• one" after reopen).
    let mut host = PptxHost::open(LISTS).expect("open");
    let before = texts(&host);
    let q = TextQuery {
        query: "talent".into(),
        match_case: false,
        whole_word: true,
    };
    let n = replace_text(&mut host, &q, "skill", None).expect("replace");
    assert!(n >= 2, "only {n} replaced");
    let edited = texts(&host);
    let changed: Vec<usize> = (0..edited.len())
        .filter(|&i| edited[i] != before[i])
        .collect();
    assert!(!changed.is_empty());
    assert!(
        changed.iter().any(|&i| edited[i]
            .as_deref()
            .is_some_and(|t| t.contains("\u{2022} ") || t.contains("1. "))),
        "no edited shape is a list"
    );
    let saved = save_pptx(&host, LISTS).expect("save");
    let reopened = texts(&PptxHost::open(&saved).expect("reopen"));
    for i in changed {
        assert!(edited[i].as_deref().unwrap_or("").contains("skill"));
        assert_eq!(
            edited[i], reopened[i],
            "shape {i}: the summary after the edit is not the one the saved file opens with"
        );
    }
}

#[test]
fn a_paragraph_break_turned_into_a_line_break_is_still_saved() {
    // Catches: a line break typed over a paragraph break not reaching the file, now that the summary reads both as "\n".
    let mut host = PptxHost::open(PLAIN).expect("open");
    host.set_shape_text(0, None, Some(0), "one\ntwo")
        .expect("paragraphs");
    let saved = save_pptx(&host, PLAIN).expect("save");
    let mut host = PptxHost::open(&saved).expect("reopen");
    assert_eq!(host.slides[0].elements[0].text.as_deref(), Some("one\ntwo"));
    host.set_shape_text(0, None, Some(0), "one\u{b}two")
        .expect("line break");
    assert_eq!(
        host.slides[0].elements[0].text.as_deref(),
        Some("one\ntwo"),
        "the summary writes an a:br as \\n"
    );
    let again =
        PptxHost::open(&save_pptx(&host, &saved).expect("save again")).expect("reopen again");
    assert_eq!(
        stored_text_of(&again.slides[0].elements[0].text_segments),
        "one\u{b}two"
    );
}

#[test]
fn summary_matches_the_loader_on_list_decks() {
    // Catches: the rebuilt summary drifting from the loader's (marker spelling, numbering, inherited levels).
    // Negative control: a shape whose text did not change keeps the loader's summary exactly.
    for bytes in [LISTS, PLAIN] {
        let host = PptxHost::open(bytes).expect("open");
        for el in host.slides.iter().flat_map(|s| s.elements.iter()) {
            let (Some(text), false) = (&el.text, el.text_segments.is_empty()) else {
                continue;
            };
            assert_eq!(
                &summary_text_of(&el.text_segments, &el.level_bullet_info),
                text,
                "{}",
                el.id
            );
        }
    }
}
