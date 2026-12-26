// SPDX-License-Identifier: MIT
//! Which shapes an edit calls to measure again: the ones whose height (`a:spAutoFit`) or text size (`a:normAutofit`)
//! follows their text.

use crate::slide::DumpElement;
use crate::text_layout::{NormFit, TextAutoFitMode, TextPaintParagraph};

/// A shape's text and what decides how it fits, as painted before or after an edit.
pub struct FitText {
    pub id: String,
    pub text: String,
    mode: Option<TextAutoFitMode>,
    /// What else changes the fit; not kept for an `a:spAutoFit` box, which answers to its text alone.
    look: Option<FitLook>,
}

struct FitLook {
    /// Shapes on the slide: ids are positions, so another number of them makes an id speak for another shape.
    shapes: usize,
    size: (f64, f64),
    scale: Option<NormFit>,
    paragraphs: Option<Vec<TextPaintParagraph>>,
}

impl FitText {
    /// `None` for a shape that holds no text or has no height. `shapes` is how many the slide has.
    pub fn of(el: &DumpElement, shapes: usize) -> Option<Self> {
        let mode = el.auto_fit_mode;
        if el.height <= 0.0 {
            return None;
        }
        Some(Self {
            id: el.id.clone(),
            text: el.text.clone()?,
            mode,
            look: (mode != Some(TextAutoFitMode::Shrink)).then(|| FitLook {
                shapes,
                size: (el.width, el.height),
                scale: el.norm_fit,
                paragraphs: el.text_paint_paragraphs.clone(),
            }),
        })
    }

    /// Whether the edit that turned `self` into `now` calls for a new measurement. `text_edited`: it was a text edit. A
    /// text box keeps the height the user gave it until its text changes.
    pub fn wants_refit(&self, now: &Self, text_edited: bool) -> bool {
        match (now.mode, &self.look, &now.look) {
            (Some(TextAutoFitMode::Shrink), _, _) => {
                text_edited && self.mode == now.mode && self.text != now.text
            }
            (Some(TextAutoFitMode::Normal), Some(before), Some(after)) => {
                before.shapes == after.shapes
                    && (self.mode != now.mode
                        || self.text != now.text
                        || before.size != after.size
                        || (before.scale == after.scale && before.paragraphs != after.paragraphs))
            }
            // "Resize shape to fit text" turned into "Shrink text on overflow".
            (Some(TextAutoFitMode::Normal), None, _) => self.text == now.text,
            _ => false,
        }
    }
}
