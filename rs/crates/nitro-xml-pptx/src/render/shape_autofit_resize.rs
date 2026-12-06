// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/pptx/render/shape-autofit-resize.ts; changes in PROVENANCE.md.

//! Upstream resizes an `a:spAutoFit` shape only when an inline text edit commits
//! (`resolveInlineEditAutoFitHeight`); `renderSlideStage` paints the authored `a:ext/@cy`.
//! So a shape is measured only after a text edit asked for it ([`SpAutofitSlideState::request_refit`]):
//! the painter queues one `ScrollHeight` read (the loader measures a `height: auto` clone, as
//! `measureAutoFitContentHeightPx` does), and the decision lands in `resolved` for the host to
//! write into the model.

use std::collections::BTreeSet;

use nitro_xml_render::measure::{LayoutReadBatch, LAYOUT_RESULT_LANES};

use super::context::{PaintContext, StringIntern};
use crate::text_layout::TextAutoFitMode;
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

#[derive(Debug, Clone)]
pub(crate) struct LayoutReadRecord {
    pub autofit: Option<(String, f64, TextAutoFitMode)>,
}

/// Per-slide `a:spAutoFit` refit state (layout read-back on the next frame).
#[derive(Debug, Default)]
pub struct SpAutofitSlideState {
    /// Elements whose text just changed and still await a measurement.
    refit: BTreeSet<String>,
    /// `(element id, new height px)` decided from a measurement, not yet written to the model.
    resolved: Vec<(String, f64)>,
    last_read_records: Vec<LayoutReadRecord>,
}

impl SpAutofitSlideState {
    pub fn request_refit(&mut self, element_id: &str) {
        self.refit.insert(element_id.to_owned());
    }

    pub fn wants_refit(&self, element_id: &str) -> bool {
        self.refit.contains(element_id)
    }

    pub(crate) fn finish_frame(&mut self, records: Vec<LayoutReadRecord>) {
        // A request whose shape was not queued for measurement in this paint (deleted, undone
        // away, hidden from the painters, not spAutoFit any more) can never be answered: cancel it.
        self.refit.retain(|id| {
            records.iter().any(|r| {
                r.autofit
                    .as_ref()
                    .is_some_and(|(rec_id, _, _)| rec_id == id)
            })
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
            let Some((element_id, current_height, mode)) = rec.autofit.as_ref() else {
                continue;
            };
            let measured = batch.values[i * LAYOUT_RESULT_LANES];
            if !self.refit.remove(element_id) {
                continue;
            }
            if let Some(next) =
                compute_auto_fit_shape_height_px(Some(*mode), measured, *current_height)
            {
                self.resolved.push((element_id.clone(), next));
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

    /// Heights decided since the last call: `(slide index, element id, height px)`.
    pub fn take_resolved(&mut self) -> Vec<(usize, String, f64)> {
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
}

/// Queue the `ScrollHeight` read for a shape whose text was just edited (no-op otherwise).
pub fn queue_sp_autofit_scroll_height<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    element_id: &str,
    auto_fit_mode: Option<TextAutoFitMode>,
    text_block_node_id: u32,
    current_height_px: f64,
) {
    if auto_fit_mode != Some(TextAutoFitMode::Shrink) || !ctx.sp_autofit.wants_refit(element_id) {
        return;
    }
    // Authored height 0 keeps overflowing, as upstream paints it.
    if current_height_px <= 0.0 {
        return;
    }
    ctx.push_layout_read(
        text_block_node_id,
        LayoutReadKind::ScrollHeight,
        0,
        Some((
            element_id.to_owned(),
            current_height_px,
            TextAutoFitMode::Shrink,
        )),
    );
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
