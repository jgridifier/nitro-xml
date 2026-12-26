// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/pptx/render/shape-autofit-resize.ts; changes in PROVENANCE.md.

//! `a:normAutofit` shapes go the same way, with a text scale in place of a height (see [`super::norm_fit`]).
//!
//! Upstream resizes an `a:spAutoFit` shape only when an inline text edit commits
//! (`resolveInlineEditAutoFitHeight`); `renderSlideStage` paints the authored `a:ext/@cy`.
//! So a shape is measured only after a text edit asked for it ([`SpAutofitSlideState::request_refit`]):
//! the painter queues one `ScrollHeight` read (the loader measures a `height: auto` clone, as
//! `measureAutoFitContentHeightPx` does), and the decision lands in `resolved` for the host to
//! write into the model.

use std::collections::{BTreeMap, BTreeSet};

use nitro_xml_render::measure::{LayoutReadBatch, LAYOUT_RESULT_LANES};

use super::context::{PaintContext, StringIntern};
use super::norm_fit::FitMemo;
use crate::slide::DumpElement;
use crate::text_layout::{NormFit, TextAutoFitMode};
use nitro_xml_render::measure::LayoutReadKind;

/// Matches upstream `MIN_ELEMENT_SIZE` / `AUTOFIT_MIN_SHAPE_HEIGHT_PX`.
pub const AUTOFIT_MIN_SHAPE_HEIGHT_PX: f64 = 12.0;

const RESIZE_EPSILON_PX: f64 = 1.0;

/// Pure decision from measured content height (upstream `computeAutoFitShapeHeightPx`).
pub fn compute_auto_fit_shape_height_px(
    auto_fit_mode: Option<TextAutoFitMode>,
    measured_content_height_px: f64,
    current_height_px: f64,
) -> Option<f64> {
    if auto_fit_mode != Some(TextAutoFitMode::Shrink) {
        return None;
    }
    if measured_content_height_px <= 0.0 || measured_content_height_px.is_nan() {
        return None;
    }
    let next = measured_content_height_px
        .max(AUTOFIT_MIN_SHAPE_HEIGHT_PX)
        .round();
    if (next - current_height_px).abs() < RESIZE_EPSILON_PX {
        return None;
    }
    Some(next)
}

/// A shape whose text is measured, and what the height is held against.
#[derive(Debug, Clone)]
pub(crate) struct FitRead {
    id: String,
    height: f64,
    /// For `a:normAutofit`: the painted scale, and the top and bottom insets together.
    norm: Option<(NormFit, f64)>,
}

/// What a measurement changes about a shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Refit {
    /// `a:spAutoFit`: the shape's new height, px.
    Height(f64),
    /// `a:normAutofit`: `(@fontScale, @lnSpcReduction)`.
    Scale(u32, u32),
}

#[derive(Debug, Clone)]
pub(crate) struct LayoutReadRecord {
    pub autofit: Option<FitRead>,
    /// The shape whose painted text box this read asks for ([`LayoutReadKind::ContentRect`]).
    pub text_extent: Option<String>,
}

/// Where the text of a shape is painted, by shape id: the box around its paragraphs as `[left, top, right, bottom]`
/// relative to the shape's top-left, in slide pixels. It leaves the shape's frame when the text overflows it.
pub type TextExtents = BTreeMap<String, [f64; 4]>;

/// Per-slide `a:spAutoFit` refit state (layout read-back on the next frame).
#[derive(Debug, Default)]
pub struct SpAutofitSlideState {
    /// Elements whose text just changed and still await a measurement.
    refit: BTreeSet<String>,
    /// `(element id, change)` decided from a measurement, not yet written to the model.
    resolved: Vec<(String, Refit)>,
    /// What is known about the fit of each `a:normAutofit` shape edited so far.
    norm: BTreeMap<String, FitMemo>,
    last_read_records: Vec<LayoutReadRecord>,
    /// Painted text boxes of the text shapes, from the last read-back.
    text_extents: TextExtents,
}

impl SpAutofitSlideState {
    /// Keep the painted text boxes the loader measured for the last frame. A reply that does not match the frame's
    /// reads (another frame's) is ignored. The reads stay queued: [`Self::apply_layout_results`] still takes them.
    pub fn absorb_text_extents(&mut self, values: &[f64]) {
        if values.is_empty() || values.len() != self.last_read_records.len() * LAYOUT_RESULT_LANES {
            return;
        }
        self.text_extents.clear();
        for (i, rec) in self.last_read_records.iter().enumerate() {
            let Some(id) = rec.text_extent.as_ref() else {
                continue;
            };
            let lane = &values[i * LAYOUT_RESULT_LANES..(i + 1) * LAYOUT_RESULT_LANES];
            if lane.iter().all(|v| v.is_finite()) && lane[2] > lane[0] && lane[3] > lane[1] {
                self.text_extents
                    .insert(id.clone(), [lane[0], lane[1], lane[2], lane[3]]);
            }
        }
    }

    pub fn text_extents(&self) -> &TextExtents {
        &self.text_extents
    }

    pub fn request_refit(&mut self, element_id: &str) {
        self.refit.insert(element_id.to_owned());
        if let Some(memo) = self.norm.get_mut(element_id) {
            memo.restart();
        }
    }

    /// Measure again after a [`Refit::Scale`] was applied: the step is confirmed or corrected.
    pub fn continue_refit(&mut self, element_id: &str) {
        self.refit.insert(element_id.to_owned());
    }

    pub fn wants_refit(&self, element_id: &str) -> bool {
        self.refit.contains(element_id)
    }

    pub(crate) fn finish_frame(&mut self, records: Vec<LayoutReadRecord>) {
        // A request whose shape was not queued for measurement in this paint (deleted, undone
        // away, hidden from the painters, not spAutoFit any more) can never be answered: cancel it.
        self.refit.retain(|id| {
            records
                .iter()
                .any(|r| r.autofit.as_ref().is_some_and(|fit| fit.id == *id))
        });
        self.last_read_records = records;
    }

    pub fn apply_layout_results(&mut self, batch: &mut LayoutReadBatch) {
        if self.last_read_records.is_empty() || batch.values.is_empty() {
            return;
        }
        let expected = self.last_read_records.len() * LAYOUT_RESULT_LANES;
        if batch.values.len() != expected {
            return;
        }
        for (i, rec) in self.last_read_records.iter().enumerate() {
            let Some(FitRead { id, height, norm }) = rec.autofit.as_ref() else {
                continue;
            };
            let measured = batch.values[i * LAYOUT_RESULT_LANES];
            if !self.refit.remove(id) {
                continue;
            }
            let change = match norm {
                Some((painted, insets)) => self
                    .norm
                    .entry(id.clone())
                    .or_default()
                    .next(painted, measured, *height, *insets)
                    .map(|(font, line)| Refit::Scale(font, line)),
                None => compute_auto_fit_shape_height_px(
                    Some(TextAutoFitMode::Shrink),
                    measured,
                    *height,
                )
                .map(Refit::Height),
            };
            if let Some(change) = change {
                self.resolved.push((id.clone(), change));
            }
        }
        self.last_read_records.clear();
        batch.values.clear();
    }
}

#[derive(Debug, Default)]
pub struct SpAutofitPaintState {
    by_slide: std::collections::HashMap<usize, SpAutofitSlideState>,
}

impl SpAutofitPaintState {
    /// Shapes on `slide_index` still awaiting a measurement.
    pub fn pending_refits(&self, slide_index: usize) -> usize {
        self.by_slide
            .get(&slide_index)
            .map_or(0, |state| state.refit.len())
    }

    /// Slides other than `active` that still hold a request, in slide order. Only a paint of
    /// that slide can answer them.
    pub fn pending_other_slides(&self, active: usize) -> Vec<usize> {
        let mut out: Vec<usize> = self
            .by_slide
            .iter()
            .filter(|(slide, state)| **slide != active && !state.refit.is_empty())
            .map(|(slide, _)| *slide)
            .collect();
        out.sort_unstable();
        out
    }

    /// Changes decided since the last call: `(slide index, element id, change)`.
    pub fn take_resolved(&mut self) -> Vec<(usize, String, Refit)> {
        let mut out = Vec::new();
        for (slide, state) in &mut self.by_slide {
            for (id, h) in std::mem::take(&mut state.resolved) {
                out.push((*slide, id, h));
            }
        }
        out
    }

    pub fn slide_mut(&mut self, slide_index: usize) -> &mut SpAutofitSlideState {
        self.by_slide.entry(slide_index).or_default()
    }

    /// Painted text boxes of the overflowing shapes of `slide_index` (empty before its first read-back).
    pub fn text_extents(&self, slide_index: usize) -> Option<&TextExtents> {
        self.by_slide.get(&slide_index).map(|s| &s.text_extents)
    }
}

/// Queue the `ScrollHeight` read for a shape whose text was just edited (no-op otherwise).
pub fn queue_autofit_scroll_height<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    el: &DumpElement,
    text_block_node_id: u32,
    current_height_px: f64,
) {
    // Authored height 0 keeps overflowing, as upstream paints it.
    if current_height_px <= 0.0 || !ctx.sp_autofit.wants_refit(&el.id) {
        return;
    }
    let layout = el.text_body_layout.as_ref();
    let norm = match el.auto_fit_mode {
        Some(TextAutoFitMode::Shrink) => None,
        // Turned lines run along the height: its measure says nothing about how many there are. WordArt has its own size.
        Some(TextAutoFitMode::Normal)
            if el.text_warp_preset.is_none() && layout.is_none_or(|l| l.vert.is_none()) =>
        {
            let Some(painted) = el.norm_fit else {
                return;
            };
            Some((
                painted,
                layout.map_or(0.0, |l| l.inset_top_px + l.inset_bottom_px),
            ))
        }
        _ => return,
    };
    ctx.push_layout_read(
        text_block_node_id,
        LayoutReadKind::ScrollHeight,
        0,
        Some(FitRead {
            id: el.id.clone(),
            height: current_height_px,
            norm,
        }),
    );
}

/// Queue the read of where the text of `el` is painted (element node `node_id`), so a click on text that runs past
/// the frame lands on `el`. Not for a shape whose text is clipped at the frame (nothing is painted past it) or
/// that is turned or flipped (its box is not in slide axes).
pub fn queue_text_extent_read<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    el: &DumpElement,
    node_id: u32,
) {
    let clipped = el
        .text_body_layout
        .as_ref()
        .is_some_and(|l| l.overflow_clip);
    if !is_turned(el) && !clipped {
        ctx.push_text_extent_read(node_id, &el.id);
    }
}

/// A rotated or flipped element: its frame and painted text are not in slide axes.
pub(super) fn is_turned(el: &DumpElement) -> bool {
    el.rotation.is_some_and(|r| r.abs() > 0.01) || el.flip_horizontal || el.flip_vertical
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: normAutofit / noAutofit spuriously resize the shape box instead of only spAutoFit.
    #[test]
    fn compute_height_only_for_shrink_mode() {
        assert_eq!(
            compute_auto_fit_shape_height_px(Some(TextAutoFitMode::Normal), 400.0, 100.0),
            None
        );
        assert_eq!(
            compute_auto_fit_shape_height_px(Some(TextAutoFitMode::None), 400.0, 100.0),
            None
        );
        assert_eq!(compute_auto_fit_shape_height_px(None, 400.0, 100.0), None);
    }

    // Catches: spAutoFit title bands stay short when measured text is taller than a:ext/@cy.
    #[test]
    fn compute_height_grows_to_measured_content() {
        assert_eq!(
            compute_auto_fit_shape_height_px(Some(TextAutoFitMode::Shrink), 250.0, 100.0),
            Some(250.0)
        );
        assert_eq!(
            compute_auto_fit_shape_height_px(Some(TextAutoFitMode::Shrink), 40.0, 200.0),
            Some(40.0)
        );
    }
}
