// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/layout/keep-rules.ts; changes listed in PROVENANCE.md.

use super::input::{LayoutParagraph, SpacingRule};
use super::units::twips_to_px;

pub fn adjust_for_widow_orphan(
    total_lines: usize,
    fitting_lines: usize,
    widow_control: bool,
) -> usize {
    if !widow_control {
        return fitting_lines;
    }
    if fitting_lines == 0 || fitting_lines >= total_lines {
        return fitting_lines;
    }
    let remaining = total_lines - fitting_lines;
    if fitting_lines == 1 {
        return 0;
    }
    if remaining == 1 {
        return fitting_lines - 1;
    }
    fitting_lines
}

pub fn suppresses_spacing(
    previous: Option<&ParagraphSpacingCtx>,
    current: &ParagraphSpacingCtx,
) -> bool {
    // Upstream: no previous, or previous has no styleId → never suppress (None ≠ None).
    let previous = match previous {
        Some(p) => p,
        None => return false,
    };
    let Some(prev_style) = previous.style_id.as_deref() else {
        return false;
    };
    if Some(prev_style) != current.style_id.as_deref() {
        return false;
    }
    previous.contextual_spacing || current.contextual_spacing
}

/// The space a paragraph adds to (or, negative, takes back from) what the one before it left under itself. Each drops its
/// own side with `w:contextualSpacing` when both have the same style, and Word then leaves the larger of the two.
pub fn space_between(previous: &LayoutParagraph, current: &LayoutParagraph) -> f64 {
    let px = |twips: Option<i64>| twips_to_px(twips.unwrap_or(0));
    let after_px = px(previous.spacing_after_twips);
    let before_px = px(current.spacing_before_twips);
    let style = |p: &LayoutParagraph| p.style_id.clone().filter(|id| id != "Normal");
    let same_style = style(previous) == style(current);
    let own = |p: &LayoutParagraph, px: f64| {
        if same_style && p.contextual_spacing == Some(true) {
            0.0
        } else {
            px
        }
    };
    let (after, before) = (own(previous, after_px), own(current, before_px));
    let gap = match current.spacing_rule {
        SpacingRule::Larger => after.max(before),
        SpacingRule::Added | SpacingRule::Reference => after + before,
    };
    gap - after_px
}

pub struct ParagraphSpacingCtx {
    pub style_id: Option<String>,
    pub contextual_spacing: bool,
}

pub fn widow_control_enabled(value: Option<bool>) -> bool {
    value != Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_none_style_id_does_not_suppress_contextual_spacing() {
        // Catches: treating missing styleId as equal (None == None) collapsed
        // spacingBefore between unstyled contextualSpacing paragraphs (poi-bug65649).
        let prev = ParagraphSpacingCtx {
            style_id: None,
            contextual_spacing: true,
        };
        let cur = ParagraphSpacingCtx {
            style_id: None,
            contextual_spacing: true,
        };
        assert!(!suppresses_spacing(Some(&prev), &cur));
        let prev2 = ParagraphSpacingCtx {
            style_id: Some("Normal".into()),
            contextual_spacing: true,
        };
        let cur2 = ParagraphSpacingCtx {
            style_id: Some("Normal".into()),
            contextual_spacing: true,
        };
        assert!(suppresses_spacing(Some(&prev2), &cur2));
    }

    #[test]
    fn catches_space_drawn_on_the_wrong_side_of_a_paragraph() {
        // Catches: the space before a heading drawn under it, added to the space after the paragraph above instead of the
        // larger of the two, and gaps between list items whose style says none between its own (w:contextualSpacing).
        const NOTES: &[u8] = include_bytes!("../../../../../demo/samples/notes.docx");
        let mut model = crate::body::read_package(NOTES).expect("open").model;
        let gaps = |model: &crate::body::DocumentModel| -> Vec<i64> {
            let options = super::super::LayoutReviewOptions::default();
            let measurer = super::super::create_fake_measurer();
            let result = super::super::layout_document_model(model, &measurer, options);
            let blocks = &result.pages[0].columns[0].blocks;
            let at = |i: usize, key: &str| blocks[i][key].as_f64().unwrap_or(0.0);
            (1..7)
                .map(|i| (at(i, "yPx") - at(i - 1, "yPx") - at(i - 1, "heightPx")).round() as i64)
                .collect()
        };
        // Title (300 twips after), two paragraphs (200 after), Heading 1 (480 before, none after), three bullets.
        assert_eq!(gaps(&model), [20, 13, 32, 0, 0, 0]);
        model.paragraph_spacing = SpacingRule::Added;
        assert_eq!(gaps(&model), [20, 13, 45, 0, 0, 0]);
    }
}
