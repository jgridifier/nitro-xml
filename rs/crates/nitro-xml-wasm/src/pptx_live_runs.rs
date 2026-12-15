// SPDX-License-Identifier: MIT
//! The live run lengths a host reads to turn a caret offset into `{ paragraph, run, offset }` (#1254).
//!
//! `getSelection()` maps the caret's flat code-point offset through each paragraph's run lengths. The painted deck's
//! lengths come from the painter's paragraphs, which drop trailing empty paragraphs, so a selection that reaches
//! a paragraph the user just made with Enter fell past the end of them. Once an edit session exists, the session's
//! own text segments are the text the caret counts, so the lengths come from them.

use crate::pptx::PptxState;

impl PptxState {
    /// Code-point length of each run of each paragraph of the shape the viewer calls `painted_id` on the active slide,
    /// as the edit session holds it now. `None` when there is no edit session or the shape holds no text segments
    /// (the caller then reads the painted deck, which has not been edited either).
    pub(crate) fn live_run_lens(&mut self, painted_id: &str) -> Option<Vec<Vec<usize>>> {
        let slide = self.active;
        self.edit.as_ref()?;
        let host_id = self.host_shape_id(slide, painted_id);
        let host_slide = self.edit.as_ref()?.session.host.slide(slide as u32).ok()?;
        let element = host_slide.elements.iter().find(|e| e.id == host_id)?;
        if element.text_segments.is_empty() {
            return None;
        }
        let mut paragraphs: Vec<Vec<usize>> = vec![Vec::new()];
        for segment in element.text_segments.iter().filter(|s| !s.is_list_marker) {
            if segment.is_paragraph_break {
                paragraphs.push(Vec::new());
                continue;
            }
            // The same widths the caret's flat text uses: a line break and a field are one code point each.
            let length = if segment.is_line_break || segment.field.is_some() {
                1
            } else {
                segment.text.chars().count()
            };
            if let Some(current) = paragraphs.last_mut() {
                current.push(length);
            }
        }
        Some(paragraphs)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use crate::pptx::PptxState;

    #[test]
    fn catches_host_selection_run_lengths_missing_paragraphs_made_by_typing() {
        // Catches: getSelection() mapping offsets through the painter's run lengths, which have no entry for the empty
        // paragraphs Enter just made, so a selection reaching one threw "out of range" after typing (#1254).
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(original.clone());
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let id = "ppt/slides/slide1.xml-shape-0";
        state.selected_ids = vec![id.to_owned()];
        state.set_text_caret(id, 9);
        for key in ["a", "Enter", "Enter"] {
            assert!(
                state
                    .type_key(key, false, false, false, false)
                    .expect("type"),
                "key {key} handled"
            );
            state.refresh_view(&original).expect("refresh_view");
        }
        let lens = state.host_shape(id)["paragraphs"].clone();
        assert_eq!(lens, serde_json::json!([[10], [0], [0]]));
    }
}
