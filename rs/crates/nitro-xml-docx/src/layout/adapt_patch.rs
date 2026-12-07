// SPDX-License-Identifier: MIT
//! Adapt one edited paragraph to its layout block, so an edit does not re-adapt the whole document.
//!
//! The whole-document adaptation depends on a paragraph's neighbours only through list labels (kept
//! in [`AdaptContext`]), drop caps, paragraph border grouping, footnote numbering and the section
//! end markers it treats specially. [`adapt_paragraph_patch`] declines (with a reason a caller can
//! count) for every paragraph those could touch, and for the rest returns the block the
//! whole-document adaptation would have produced.

use std::collections::HashSet;

use serde_json::Value;

use crate::body::DocumentModel;
use crate::review_formatting_display::ReviewDisplayMode;

use super::adapter::{adapt_block, AdaptContext, ADAPT_NOW};
use super::input::{block_to_layout_json, LayoutBlock};
use super::review_display::LayoutReviewOptions;

/// Why a paragraph could not be adapted on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatchDecline {
    NotAParagraph,
    NoSlot,
    SectionEndMarker,
    DropCap,
    Notes,
    Borders,
    Floats,
    ReviewMarkup,
}

impl PatchDecline {
    pub fn label(self) -> &'static str {
        match self {
            PatchDecline::NotAParagraph => "block_not_a_paragraph",
            PatchDecline::NoSlot => "block_has_no_layout_slot",
            PatchDecline::SectionEndMarker => "section_end_marker",
            PatchDecline::DropCap => "drop_cap",
            PatchDecline::Notes => "footnote_or_endnote",
            PatchDecline::Borders => "paragraph_borders",
            PatchDecline::Floats => "anchored_float",
            PatchDecline::ReviewMarkup => "review_markup_in_paragraph",
        }
    }
}

/// A paragraph adapted on its own.
pub struct ParagraphPatch {
    /// `(section, index in the section's blocks)` the block replaces.
    pub slot: (usize, usize),
    pub block: Value,
    /// Approximation notes the adaptation reported.
    pub notes: Vec<String>,
}

fn has_non_empty(block: &Value, key: &str) -> bool {
    match block.get(key) {
        None | Some(Value::Null) => false,
        Some(Value::Array(items)) => !items.is_empty(),
        Some(_) => true,
    }
}

/// The layout block for `model.blocks[index]`, and where it goes. `old` is the layout block it
/// replaces: it must not be one the grouping passes could have changed either.
pub fn adapt_paragraph_patch(
    model: &DocumentModel,
    context: &AdaptContext,
    index: usize,
    options: &LayoutReviewOptions,
    old: &Value,
) -> Result<ParagraphPatch, PatchDecline> {
    let block = model.blocks.get(index).ok_or(PatchDecline::NotAParagraph)?;
    if block.get("type").and_then(Value::as_str) != Some("paragraph") {
        return Err(PatchDecline::NotAParagraph);
    }
    let slot = context
        .slots
        .get(index)
        .copied()
        .flatten()
        .ok_or(PatchDecline::NoSlot)?;
    let id = block.get("id").and_then(Value::as_str).unwrap_or("");
    if context.end_markers.contains(id) {
        return Err(PatchDecline::SectionEndMarker);
    }
    let drop_cap = |i: usize| {
        model
            .blocks
            .get(i)
            .is_some_and(|b| b.get("dropCap").is_some())
    };
    if drop_cap(index) || index.checked_sub(1).is_some_and(drop_cap) || drop_cap(index + 1) {
        return Err(PatchDecline::DropCap);
    }
    let note_reference = block
        .get("runs")
        .and_then(Value::as_array)
        .is_some_and(|runs| runs.iter().any(|r| r.get("noteReference").is_some()));
    if note_reference || has_non_empty(old, "footnotes") {
        return Err(PatchDecline::Notes);
    }
    if has_non_empty(old, "borders") {
        return Err(PatchDecline::Borders);
    }
    if has_non_empty(old, "floats") {
        return Err(PatchDecline::Floats);
    }
    let review_mode = options
        .review_display_mode
        .unwrap_or(ReviewDisplayMode::All);
    // Redline styling and comment tints are applied run by run before adaptation; a paragraph with
    // no such run is adapted as it is, whatever the document holds elsewhere.
    let runs = block.get("runs").and_then(Value::as_array);
    let any_run = |key: &str| runs.is_some_and(|runs| runs.iter().any(|r| r.get(key).is_some()));
    if (options.markup && review_mode == ReviewDisplayMode::All && any_run("revision"))
        || (options.comments
            && matches!(
                review_mode,
                ReviewDisplayMode::All | ReviewDisplayMode::Simple
            )
            && any_run("commentIds"))
    {
        return Err(PatchDecline::ReviewMarkup);
    }
    let mut notes: Vec<String> = Vec::new();
    let mut noted: HashSet<String> = HashSet::new();
    let mut report = |message: String| {
        if noted.insert(message.clone()) {
            notes.push(message);
        }
    };
    // Without note references the label is never asked for.
    let note_label = |_kind: &str, _id: &str| String::new();
    let adapted = adapt_block(
        block,
        model,
        &model.paragraph_styles,
        model.theme.as_ref(),
        &context.labels,
        &note_label,
        review_mode,
        &mut report,
        ADAPT_NOW,
    );
    let LayoutBlock::Paragraph(paragraph) = &adapted else {
        return Err(PatchDecline::NotAParagraph);
    };
    if paragraph.footnotes.is_some() {
        return Err(PatchDecline::Notes);
    }
    if paragraph.borders.is_some() {
        return Err(PatchDecline::Borders);
    }
    if paragraph.floats.as_ref().is_some_and(|f| !f.is_empty()) {
        return Err(PatchDecline::Floats);
    }
    Ok(ParagraphPatch {
        slot,
        block: block_to_layout_json(&adapted),
        notes,
    })
}
