// SPDX-License-Identifier: MIT
//! Types for the browser measurement and post-apply layout read-back paths.
//!
//! Measurement runs on the main thread via the loader's batched `measureText`
//! (`packages/nitro-xml/loader/measure.js`). Post-apply node-layout queries
//! (span rect, scrollHeight, computed style, naturalWidth) are answered in one
//! batch on the next frame (`packages/nitro-xml/loader/layout-readback.js`).
//! Never one wasm call per string or per element.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// FNV-1a — fixed, no entropy; paint measure cache keys are `(font_id, text_id)`
/// pairs and SipHash showed up on the xlsx S first-paint profile (#30 / hotpaths).
#[derive(Clone)]
struct FnvHasher(u64);

impl Default for FnvHasher {
    fn default() -> Self {
        Self(0xcbf29ce484222325)
    }
}

impl Hasher for FnvHasher {
    fn write(&mut self, bytes: &[u8]) {
        const FNV_PRIME: u64 = 0x100000001b3;
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(FNV_PRIME);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

type FnvMap<K, V> = HashMap<K, V, BuildHasherDefault<FnvHasher>>;
type FnvSet<K> = HashSet<K, BuildHasherDefault<FnvHasher>>;

/// Batched text-measurement requests (fonts/measurement follow upstream).
///
/// Requests are **taken** when the frame leaves wasm (same pattern as
/// [`LayoutReadBatch`]). The loader applies `measureText` for each taken
/// request and calls [`MeasureBatch::set_results`]. Resolved widths are cached
/// by `(font_id, text_id)` for the next paint pass (#154).
#[derive(Debug, Default)]
pub struct MeasureBatch {
    pub font_id: Vec<u32>,
    pub size_px: Vec<f32>,
    pub text_id: Vec<u32>,
    pub widths: Vec<f64>,
    /// Last resolved widths keyed by `(font_id, text_id)` for the next paint pass.
    cache: FnvMap<(u32, u32), f64>,
    /// Keys already queued in this frame (dedupe before the host round-trip).
    pending: FnvSet<(u32, u32)>,
    /// Requests taken and awaiting a reply (0 when idle).
    awaiting: usize,
    /// Id of the latest take; the loader echoes it so an older batch's late reply is dropped.
    generation: u32,
    /// Replies dropped for echoing an older generation (the host lost a race; not an error).
    stale_replies: u32,
    /// Font/text ids for the in-flight take (cache keys on [`Self::set_results`]).
    inflight_font: Vec<u32>,
    inflight_text: Vec<u32>,
}

/// Length mismatch between pending requests and loader widths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasureError {
    pub expected: usize,
    pub got: usize,
}

impl std::fmt::Display for MeasureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "expected {} widths, got {}", self.expected, self.got)
    }
}

impl std::error::Error for MeasureError {}

impl MeasureBatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.font_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.font_id.is_empty()
    }

    pub fn awaiting(&self) -> usize {
        self.awaiting
    }

    /// Always queue (docx [`BatchedMeasurer`] pairs pushes 1:1 with absorb indices).
    pub fn push(&mut self, font_id: u32, size_px: f32, text_id: u32) {
        let _ = self.pending.insert((font_id, text_id));
        self.font_id.push(font_id);
        self.size_px.push(size_px);
        self.text_id.push(text_id);
    }

    /// Queue only if this font+string is not cached and not already pending this frame.
    /// Used by xlsx [`CanvasTextMeasure`] to cut duplicate first-frame probes.
    pub fn push_unique(&mut self, font_id: u32, size_px: f32, text_id: u32) -> bool {
        let key = (font_id, text_id);
        if self.cache.contains_key(&key) || !self.pending.insert(key) {
            return false;
        }
        self.font_id.push(font_id);
        self.size_px.push(size_px);
        self.text_id.push(text_id);
        true
    }

    /// Drop queued (not yet taken) requests. Does not touch awaiting widths.
    pub fn clear_pending(&mut self) {
        self.font_id.clear();
        self.size_px.clear();
        self.text_id.clear();
        self.pending.clear();
    }

    /// Move pending requests out for the loader; record how many replies are due.
    pub fn take_requests(&mut self) -> (Vec<u32>, Vec<f32>, Vec<u32>) {
        let font_id = std::mem::take(&mut self.font_id);
        let size_px = std::mem::take(&mut self.size_px);
        let text_id = std::mem::take(&mut self.text_id);
        self.pending.clear();
        self.generation = self.generation.wrapping_add(1);
        self.awaiting = font_id.len();
        self.inflight_font = font_id.clone();
        self.inflight_text = text_id.clone();
        (font_id, size_px, text_id)
    }

    /// Id of the latest [`Self::take_requests`]; the reply must echo it.
    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// Replies dropped so far for echoing an older generation.
    pub fn stale_replies(&self) -> u32 {
        self.stale_replies
    }

    /// Record a reply dropped for echoing an older generation.
    pub fn note_stale_reply(&mut self) {
        self.stale_replies = self.stale_replies.saturating_add(1);
    }

    /// Like [`Self::set_results`], but a reply from an older take is dropped.
    pub fn set_results_gen(&mut self, generation: u32, widths: &[f64]) -> Result<(), MeasureError> {
        if generation != self.generation {
            self.stale_replies = self.stale_replies.saturating_add(1);
            return Ok(());
        }
        self.set_results(widths)
    }

    pub fn set_results(&mut self, widths: &[f64]) -> Result<(), MeasureError> {
        // Stale / overlapping-tick replies after the batch is idle: ignore.
        if self.awaiting == 0 {
            return Ok(());
        }
        if widths.len() != self.awaiting {
            return Err(MeasureError {
                expected: self.awaiting,
                got: widths.len(),
            });
        }
        for ((&font_id, &text_id), &width) in self
            .inflight_font
            .iter()
            .zip(&self.inflight_text)
            .zip(widths)
        {
            self.cache.insert((font_id, text_id), width);
        }
        self.widths.clear();
        self.widths.extend_from_slice(widths);
        self.awaiting = 0;
        self.inflight_font.clear();
        self.inflight_text.clear();
        Ok(())
    }

    pub fn cached_width(&self, font_id: u32, text_id: u32) -> Option<f64> {
        self.cache.get(&(font_id, text_id)).copied()
    }

    /// Seed the width cache (pptx letter-spacing paint tests; #30).
    pub fn insert_cached_width(&mut self, font_id: u32, text_id: u32, width: f64) {
        self.cache.insert((font_id, text_id), width);
    }
}

/// Contour representation: Vec of rings, each ring is Vec of (x, y) points in em units.
pub type GlyphContours = Vec<Vec<(f64, f64)>>;

/// Batched glyph-outline requests for WordArt envelope warping.
///
/// Requests are **taken** when the frame leaves wasm. The loader computes
/// glyph outlines via canvas rasterization and contour tracing (`loader/glyph-outline.js`),
/// then calls [`OutlineBatch::set_results`]. Contours are cached by `(font_id, char_id)`.
#[derive(Debug, Default)]
pub struct OutlineBatch {
    /// String-table id of the canvas font string (e.g. "bold 48px Arial").
    pub font_id: Vec<u32>,
    /// String-table id of the character (e.g. "A").
    pub char_id: Vec<u32>,
    /// Font size in pixels for tracing.
    pub size_px: Vec<f32>,
    /// Cached contours per request (outer Vec is per-request, inner is per-contour).
    pub contours: Vec<Option<GlyphContours>>,
    /// Last resolved contours keyed by `(font_id, char_id)` for the next paint pass.
    pub cache: std::collections::HashMap<(u32, u32), GlyphContours>,
    /// Requests taken and awaiting a reply (0 when idle).
    awaiting: usize,
    /// Id of the latest take; the loader echoes it so an older batch's late reply is dropped.
    generation: u32,
    /// Replies dropped for echoing an older generation (the host lost a race; not an error).
    stale_replies: u32,
    /// Font/char ids for the in-flight take (cache keys on [`Self::set_results`]).
    inflight_font: Vec<u32>,
    inflight_char: Vec<u32>,
}

impl OutlineBatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.font_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.font_id.is_empty()
    }

    pub fn awaiting(&self) -> usize {
        self.awaiting
    }

    /// Queue an outline probe for the given canvas font and character.
    pub fn push(&mut self, font_id: u32, char_id: u32, size_px: f32) {
        self.font_id.push(font_id);
        self.char_id.push(char_id);
        self.size_px.push(size_px);
    }

    /// Drop queued (not yet taken) requests. Does not touch awaiting outlines.
    pub fn clear_pending(&mut self) {
        self.font_id.clear();
        self.char_id.clear();
        self.size_px.clear();
    }

    /// Move pending requests out for the loader; record how many replies are due.
    pub fn take_requests(&mut self) -> (Vec<u32>, Vec<u32>, Vec<f32>) {
        let font_id = std::mem::take(&mut self.font_id);
        let char_id = std::mem::take(&mut self.char_id);
        let size_px = std::mem::take(&mut self.size_px);
        self.generation = self.generation.wrapping_add(1);
        self.awaiting = font_id.len();
        self.inflight_font = font_id.clone();
        self.inflight_char = char_id.clone();
        (font_id, char_id, size_px)
    }

    /// Store results from the loader. Each result is either `null` (no outline) or a [`GlyphContours`].
    /// Id of the latest [`Self::take_requests`]; the reply must echo it.
    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// Replies dropped so far for echoing an older generation.
    pub fn stale_replies(&self) -> u32 {
        self.stale_replies
    }

    /// Record a reply dropped for echoing an older generation.
    pub fn note_stale_reply(&mut self) {
        self.stale_replies = self.stale_replies.saturating_add(1);
    }

    /// Like [`Self::set_results`], but a reply from an older take is dropped.
    pub fn set_results_gen(
        &mut self,
        generation: u32,
        results: Vec<Option<GlyphContours>>,
    ) -> Result<(), String> {
        if generation != self.generation {
            self.stale_replies = self.stale_replies.saturating_add(1);
            return Ok(());
        }
        self.set_results(results)
    }

    pub fn set_results(&mut self, results: Vec<Option<GlyphContours>>) -> Result<(), String> {
        if self.awaiting == 0 {
            return Ok(());
        }
        if results.len() != self.awaiting {
            return Err(format!(
                "expected {} outlines, got {}",
                self.awaiting,
                results.len()
            ));
        }
        for ((&font_id, &char_id), result) in self
            .inflight_font
            .iter()
            .zip(&self.inflight_char)
            .zip(&results)
        {
            if let Some(contours) = result {
                self.cache.insert((font_id, char_id), contours.clone());
            }
        }
        self.contours = results;
        self.awaiting = 0;
        self.inflight_font.clear();
        self.inflight_char.clear();
        Ok(())
    }

    /// Get cached contours for a (font_id, char_id) pair, if available.
    pub fn cached_contours(&self, font_id: u32, char_id: u32) -> Option<GlyphContours> {
        self.cache.get(&(font_id, char_id)).cloned()
    }
}

/// Post-apply layout read-back kinds (loader README / `docs/boundary.md`).
///
/// Requests are keyed by command-buffer node id. The loader answers the whole
/// batch on the next frame after `applyCommandBuffer` — never one call per
/// element. Used by docx span probes, pptx autofit, and P5 `naturalWidth`.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutReadKind {
    /// `getBoundingClientRect` → x, y, w, h (docx `canvas-measurer.ts` span).
    SpanRect = 1,
    /// `element.scrollHeight` → height (pptx autofit content height).
    ScrollHeight = 2,
    /// `parseFloat(getComputedStyle(el)[prop])` → value (`font-size` / `line-height`).
    ComputedStyle = 3,
    /// `HTMLImageElement.naturalWidth/Height` → w, h (P5 `image-native-size.ts`).
    NaturalWidth = 4,
    /// A pptx shape's frame grown to the text painted in it (its lines, and its glyphs sideways), relative to the
    /// shape's top-left in unscaled px → left, top, right, bottom.
    ContentRect = 5,
}

impl LayoutReadKind {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::SpanRect),
            2 => Some(Self::ScrollHeight),
            3 => Some(Self::ComputedStyle),
            4 => Some(Self::NaturalWidth),
            5 => Some(Self::ContentRect),
            _ => None,
        }
    }
}

/// Number of `f64` lanes written per layout read-back request.
pub const LAYOUT_RESULT_LANES: usize = 4;

/// Length mismatch between awaiting layout requests and loader values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutReadError {
    pub expected: usize,
    pub got: usize,
}

impl std::fmt::Display for LayoutReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "expected {} layout values, got {}",
            self.expected, self.got
        )
    }
}

impl std::error::Error for LayoutReadError {}

/// Batched post-apply DOM layout queries (node-id keyed).
///
/// Requests are **taken** when the frame leaves wasm (so the next layout pass can
/// queue a fresh batch). The loader answers on the following frame with a flat
/// `f64` SoA of length `taken * LAYOUT_RESULT_LANES`.
#[derive(Debug, Default)]
pub struct LayoutReadBatch {
    pub node_id: Vec<u32>,
    pub kind: Vec<u8>,
    /// String-table id of the CSS property name; used only by [`LayoutReadKind::ComputedStyle`].
    pub prop_id: Vec<u32>,
    pub values: Vec<f64>,
    /// Requests taken and awaiting a reply (0 when idle).
    awaiting: usize,
    /// Id of the latest take; the loader echoes it so an older batch's late reply is dropped.
    generation: u32,
    /// Replies dropped for echoing an older generation (the host lost a race; not an error).
    stale_replies: u32,
}

impl LayoutReadBatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.node_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.node_id.is_empty()
    }

    pub fn awaiting(&self) -> usize {
        self.awaiting
    }

    pub fn push(&mut self, node_id: u32, kind: LayoutReadKind, prop_id: u32) {
        self.node_id.push(node_id);
        self.kind.push(kind as u8);
        self.prop_id.push(prop_id);
    }

    /// Drop queued (not yet taken) requests. Does not touch awaiting values.
    pub fn clear_pending(&mut self) {
        self.node_id.clear();
        self.kind.clear();
        self.prop_id.clear();
    }

    /// Move pending requests out for the loader; record how many replies are due.
    pub fn take_requests(&mut self) -> (Vec<u32>, Vec<u8>, Vec<u32>) {
        let node_id = std::mem::take(&mut self.node_id);
        let kind = std::mem::take(&mut self.kind);
        let prop_id = std::mem::take(&mut self.prop_id);
        self.generation = self.generation.wrapping_add(1);
        self.awaiting = node_id.len();
        (node_id, kind, prop_id)
    }

    /// Id of the latest [`Self::take_requests`]; the reply must echo it.
    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// Replies dropped so far for echoing an older generation.
    pub fn stale_replies(&self) -> u32 {
        self.stale_replies
    }

    /// Record a reply dropped for echoing an older generation.
    pub fn note_stale_reply(&mut self) {
        self.stale_replies = self.stale_replies.saturating_add(1);
    }

    /// Like [`Self::set_results`], but a reply from an older take is dropped.
    pub fn set_results_gen(
        &mut self,
        generation: u32,
        values: &[f64],
    ) -> Result<(), LayoutReadError> {
        if generation != self.generation {
            self.stale_replies = self.stale_replies.saturating_add(1);
            return Ok(());
        }
        self.set_results(values)
    }

    pub fn set_results(&mut self, values: &[f64]) -> Result<(), LayoutReadError> {
        // A reply for a batch nobody awaits any more (answered already, or a late reply that overlapped
        // another tick) is stale: ignore it, as the measure and outline batches do.
        if self.awaiting == 0 {
            return Ok(());
        }
        let expected = self.awaiting * LAYOUT_RESULT_LANES;
        if values.len() != expected {
            return Err(LayoutReadError {
                expected,
                got: values.len(),
            });
        }
        self.values.clear();
        self.values.extend_from_slice(values);
        self.awaiting = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measure_results_reject_length_mismatch() {
        // Catches: a short measure reply must error, not silently truncate layout widths.
        let mut m = MeasureBatch::new();
        m.push(1, 11.0, 2);
        m.push(1, 11.0, 3);
        let (fonts, sizes, texts) = m.take_requests();
        assert_eq!(fonts.len(), 2);
        assert_eq!(sizes.len(), 2);
        assert_eq!(texts.len(), 2);
        assert_eq!(m.len(), 0);
        assert_eq!(m.awaiting(), 2);
        assert!(m.set_results(&[1.0]).is_err());
        assert!(m.set_results(&[1.0, 2.0]).is_ok());
        assert_eq!(m.widths, vec![1.0, 2.0]);
        assert_eq!(m.awaiting(), 0);
        assert_eq!(m.cached_width(1, 2), Some(1.0));
        assert_eq!(m.cached_width(1, 3), Some(2.0));
    }

    #[test]
    fn measure_push_unique_dedupes_same_font_text_in_one_frame() {
        // Catches: xlsx first-frame measure probes for the same font+string must
        // not inflate the host round-trip (docx still uses non-deduping push).
        let mut m = MeasureBatch::new();
        assert!(m.push_unique(1, 11.0, 2));
        assert!(!m.push_unique(1, 11.0, 2));
        assert!(!m.push_unique(1, 12.0, 2));
        assert!(m.push_unique(1, 11.0, 3));
        let (fonts, _, texts) = m.take_requests();
        assert_eq!(fonts.len(), 2);
        assert_eq!(texts, vec![2, 3]);
        assert!(m.set_results(&[10.0, 20.0]).is_ok());
        assert!(!m.push_unique(1, 11.0, 2));
        assert!(m.is_empty());
        // Non-unique push still appends (docx absorb pairing).
        m.push(1, 11.0, 2);
        assert_eq!(m.len(), 1);
    }

    #[test]
    fn measure_take_isolates_reply_from_next_frame_queue() {
        // Catches: overlapping ticks appending new measure reqs before set_results
        // must not change the awaiting count for the in-flight reply (#27 pptx).
        let mut m = MeasureBatch::new();
        m.push(1, 12.0, 10);
        m.push(1, 12.0, 11);
        m.push(1, 12.0, 12);
        m.push(1, 12.0, 13);
        let _taken = m.take_requests();
        assert_eq!(m.awaiting(), 4);
        // Next frame queues a different count while the first reply is in flight.
        m.push(1, 14.0, 20);
        m.push(1, 14.0, 21);
        assert_eq!(m.len(), 2);
        assert_eq!(m.awaiting(), 4);
        assert!(m.set_results(&[1.0, 2.0, 3.0, 4.0]).is_ok());
        assert_eq!(m.awaiting(), 0);
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn measure_ignores_stale_results_when_idle() {
        // Catches: late measure-results after awaiting==0 must not error
        // (expected 0, got N) on overlapping DPR2 ticks (#27 pptx).
        let mut m = MeasureBatch::new();
        m.push(1, 12.0, 10);
        let _ = m.take_requests();
        assert!(m.set_results(&[3.5]).is_ok());
        assert_eq!(m.awaiting(), 0);
        assert!(m.set_results(&[1.0, 2.0, 3.0]).is_ok());
        assert_eq!(m.awaiting(), 0);
        assert_eq!(m.widths, vec![3.5]);
    }

    #[test]
    fn layout_read_ignores_stale_results_when_idle() {
        // Catches: a layout reply landing after its batch was answered (overlapping ticks) failed with
        // "expected 0 layout values, got 28", rejecting the Presenter View next-slide render at random.
        let mut b = LayoutReadBatch::new();
        b.push(7, LayoutReadKind::ScrollHeight, 0);
        let _ = b.take_requests();
        let ok = [10.0, 0.0, 0.0, 0.0];
        assert!(b.set_results(&ok).is_ok());
        assert!(b.set_results(&[1.0; 28]).is_ok());
        assert_eq!(b.awaiting(), 0);
        assert_eq!(b.values, ok);
    }

    #[test]
    fn layout_read_drops_same_length_reply_from_older_generation() {
        // Catches: a late layout reply from an earlier take, same length as the newer awaiting batch,
        // was applied to the newer batch (values for the wrong nodes).
        let mut b = LayoutReadBatch::new();
        b.push(1, LayoutReadKind::ScrollHeight, 0);
        let _ = b.take_requests();
        let old = b.generation();
        b.push(2, LayoutReadKind::ScrollHeight, 0);
        let _ = b.take_requests();
        let new = b.generation();
        assert_ne!(old, new);
        assert!(b.set_results_gen(old, &[111.0, 0.0, 0.0, 0.0]).is_ok());
        assert_eq!(b.awaiting(), 1);
        assert_eq!(b.stale_replies(), 1);
        assert!(b.values.is_empty());
        assert!(b.set_results_gen(new, &[222.0, 0.0, 0.0, 0.0]).is_ok());
        assert_eq!(b.awaiting(), 0);
        assert_eq!(b.values, [222.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn measure_drops_same_length_reply_from_older_generation() {
        // Catches: a late measure reply from an earlier take, same length as the newer waiting batch,
        // was applied to the newer batch (widths for the wrong strings).
        let mut m = MeasureBatch::new();
        m.push(1, 11.0, 2);
        let _ = m.take_requests();
        let old = m.generation();
        m.push(1, 11.0, 3);
        let _ = m.take_requests();
        let new = m.generation();
        assert_ne!(old, new);
        assert!(m.set_results_gen(old, &[111.0]).is_ok());
        assert_eq!(m.awaiting(), 1);
        assert_eq!(m.stale_replies(), 1);
        assert!(m.set_results_gen(new, &[222.0]).is_ok());
        assert_eq!(m.awaiting(), 0);
        assert_eq!(m.stale_replies(), 1);
        assert_eq!(m.cached_width(1, 3), Some(222.0));
        assert_eq!(m.cached_width(1, 2), None);
    }

    #[test]
    fn outline_drops_same_length_reply_from_older_generation() {
        // Catches: a late outline reply from an earlier take, same length as the newer waiting batch,
        // was applied to the newer batch (contours for the wrong glyphs).
        let mut b = OutlineBatch::new();
        b.push(1, 65, 12.0);
        let _ = b.take_requests();
        let old = b.generation();
        b.push(1, 66, 12.0);
        let _ = b.take_requests();
        let new = b.generation();
        assert_ne!(old, new);
        let ring = vec![vec![(1.0, 1.0)]];
        assert!(b.set_results_gen(old, vec![Some(ring.clone())]).is_ok());
        assert_eq!(b.awaiting(), 1);
        assert_eq!(b.stale_replies(), 1);
        assert!(b.set_results_gen(new, vec![Some(ring)]).is_ok());
        assert_eq!(b.awaiting(), 0);
        assert!(b.cache.contains_key(&(1, 66)));
        assert!(!b.cache.contains_key(&(1, 65)));
    }

    #[test]
    fn layout_read_results_reject_length_mismatch() {
        // Catches: a short post-apply layout reply must error (4 lanes per request).
        let mut b = LayoutReadBatch::new();
        b.push(7, LayoutReadKind::ScrollHeight, 0);
        b.push(8, LayoutReadKind::NaturalWidth, 0);
        let (nodes, kinds, props) = b.take_requests();
        assert_eq!(nodes.len(), 2);
        assert_eq!(kinds.len(), 2);
        assert_eq!(props.len(), 2);
        assert_eq!(b.len(), 0);
        assert_eq!(b.awaiting(), 2);
        assert!(b.set_results(&[1.0]).is_err());
        let ok = [10.0, 0.0, 0.0, 0.0, 64.0, 48.0, 0.0, 0.0];
        assert!(b.set_results(&ok).is_ok());
        assert_eq!(b.values, ok);
        assert_eq!(b.awaiting(), 0);
    }
}
