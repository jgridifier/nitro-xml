// SPDX-License-Identifier: MIT
//! Empty-placeholder prompts are an editor overlay: painted for an editable deck in Normal view, never in
//! the static render, Slide Show, a viewer or the saved file.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::edit::host::PptxHost;
use nitro_xml_pptx::{paint_slide_frame, save_pptx, Presentation, SlidePaintViewport};
use nitro_xml_render::measure::{MeasureBatch, OutlineBatch};
use nitro_xml_render::{CommandBuffer, LayoutReadBatch};

const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

struct Rec(Vec<String>);

impl nitro_xml_pptx::render::StringIntern for Rec {
    fn intern(&mut self, s: &str) -> u32 {
        if let Some(i) = self.0.iter().position(|e| e == s) {
            return i as u32;
        }
        self.0.push(s.to_owned());
        (self.0.len() - 1) as u32
    }
}

/// The deck plus a New Slide (empty Title and Content placeholders), as saved bytes.
fn with_new_slide() -> (Vec<u8>, usize) {
    let mut host = PptxHost::open(DECK).expect("open");
    let at = host.add_slide(None).expect("add") as usize;
    (save_pptx(&host, DECK).expect("save"), at)
}

/// Everything the slide paints, as one string, with the viewport's prompt switch set as given.
fn painted(
    bytes: &[u8],
    slide: usize,
    prompts: bool,
    selected: &[&str],
    text_edit: bool,
) -> Vec<String> {
    let mut pres = Presentation::open(bytes).expect("open");
    let mut intern = Rec(Vec::new());
    paint_slide_frame(
        &mut CommandBuffer::new(),
        &mut intern,
        &mut MeasureBatch::default(),
        &mut OutlineBatch::default(),
        &mut LayoutReadBatch::default(),
        &mut pres,
        &mut Default::default(),
        &SlidePaintViewport {
            slide_index: slide,
            scale: 1.0,
            prompts,
            text_edit,
            handles: prompts,
            selected_ids: selected.iter().map(|s| (*s).to_owned()).collect(),
            ..SlidePaintViewport::default()
        },
    )
    .expect("paint");
    intern.0
}

/// The painter lays text out one word per span, so a prompt is seen as its words in order.
fn has_words(strings: &[String], words: &[&str]) -> bool {
    let mut it = strings.iter();
    words.iter().all(|w| it.any(|s| s == w))
}

fn has(strings: &[String], value: &str) -> bool {
    strings.iter().any(|s| s == value)
}

#[test]
fn prompts_paint_only_in_the_edit_overlay_and_never_reach_the_saved_file() {
    // Catches: a prompt leaking into the static render, Slide Show or viewer (prompts off), or into the saved package.
    let (bytes, at) = with_new_slide();
    let on = painted(&bytes, at, true, &[], false);
    assert!(has_words(&on, &["Click", "to", "add", "title"]), "{on:?}");
    // Words are interned once, so the body prompt shows only as its last word.
    assert!(has(&on, "text"), "{on:?}");
    assert!(has(&on, "pptx-ph-box"));
    let off = painted(&bytes, at, false, &[], false);
    assert!(!has(&off, "Click") && !has(&off, "pptx-ph-box") && !has(&off, "pptx-overlay"));
    let mut pkg = Package::open(&bytes).expect("package");
    let names: Vec<String> = pkg.part_names().map(str::to_owned).collect();
    for name in names {
        if let Ok(Some(text)) = pkg.text(&name) {
            assert!(!text.contains("Click to add"), "{name} holds prompt text");
        }
    }
}

#[test]
fn the_prompt_of_the_shape_being_edited_is_hidden() {
    // Catches: the prompt staying visible under the caret of the empty placeholder being typed into, or
    // hiding while the shape is only selected (PowerPoint shows it until the first keystroke).
    let (bytes, at) = with_new_slide();
    let title = format!("ppt/slides/slide{}.xml-shape-0", at + 1);
    let editing = painted(&bytes, at, true, &[&title], true);
    assert!(has(&editing, "editing"), "{editing:?}");
    let selected = painted(&bytes, at, true, &[&title], false);
    assert!(!has(&selected, "editing"), "{selected:?}");
}

#[test]
fn an_empty_paragraph_paints_no_bullet() {
    // Catches: a bulleted empty paragraph (New Slide's empty run) painting a stray bullet; upstream buildParagraphs
    // suppresses bullets for paragraphs with no visible text.
    let (bytes, at) = with_new_slide();
    let off = painted(&bytes, at, false, &[], false);
    assert!(!has(&off, "data-pptx-bullet-marker"), "{off:?}");
    assert!(
        !off.iter().any(|s| s.contains('\u{2022}')),
        "the flat-text fallback paints the inherited bullet glyph"
    );
}
