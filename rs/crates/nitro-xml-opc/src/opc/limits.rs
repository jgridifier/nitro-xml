// SPDX-License-Identifier: MIT
//! Host-configurable safety limits for opening a document.
//!
//! One thread-local record (the wasm worker is single-threaded), read by the zip reader and by the
//! format crates before they allocate. The defaults are the documented ones in
//! `docs/security/hostile-files.md`; a host replaces them with [`set_from_json`] before an open.
//! Zip-level limits refuse the file with a named error (`part_too_large`, `compression_ratio`, ...
//! carrying part, limit and actual). The structural ones (conditional formats, shapes per slide)
//! open the document without the excess and say so in a structured [`LimitNote`] naming the part,
//! the limit and the count; nothing is dropped silently.

use std::cell::Cell;

use crate::zip::ZipLimits;

/// Largest number of `conditionalFormatting` blocks in one worksheet.
pub const MAX_CF_BLOCKS: usize = 50_000;
/// Largest number of drawing objects (shapes, pictures, frames, groups) in one shape tree.
pub const MAX_SHAPES_PER_TREE: usize = 50_000;
/// Dependency edges one recalculation may enumerate while ordering formulas. Ordinary evaluation
/// reads are not counted: a heavy workbook stays far below this, a hostile one (every formula
/// reading a different huge range) goes past it. A safety net, not a tuning knob.
pub const MAX_CALC_WORK: u64 = 20_000_000;
/// Largest decoded raster (width x height) the viewer converts itself (TIFF to PNG).
pub const MAX_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;

/// Every limit the host can change.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub zip: ZipLimits,
    pub max_cf_blocks: usize,
    pub max_shapes_per_tree: usize,
    pub max_image_pixels: u64,
    pub max_calc_work: u64,
}

impl Limits {
    /// The documented defaults.
    pub const fn defaults() -> Self {
        Self {
            zip: ZipLimits::documented_defaults(),
            max_cf_blocks: MAX_CF_BLOCKS,
            max_shapes_per_tree: MAX_SHAPES_PER_TREE,
            max_image_pixels: MAX_IMAGE_PIXELS,
            max_calc_work: MAX_CALC_WORK,
        }
    }
}

thread_local! {
    static CURRENT: Cell<Limits> = const { Cell::new(Limits::defaults()) };
}

/// The limits in force on this thread.
pub fn current() -> Limits {
    CURRENT.with(Cell::get)
}

/// Replace the limits on this thread.
pub fn set(limits: Limits) {
    CURRENT.with(|c| c.set(limits));
}

/// Back to the documented defaults.
pub fn reset() {
    set(Limits::defaults());
}

/// Apply a host JSON object (`{"maxParts":5000,...}`) over the defaults. Unknown keys and
/// non-numeric values are errors: a typo must not leave a limit silently at its default.
pub fn set_from_json(json: &str) -> Result<(), String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("limits: invalid JSON: {e}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "limits: expected a JSON object".to_owned())?;
    let mut next = Limits::defaults();
    for (key, v) in object {
        let n = v
            .as_u64()
            .ok_or_else(|| format!("limits: {key} must be a non-negative integer"))?;
        let as_usize = usize::try_from(n).map_err(|_| format!("limits: {key} is too large"))?;
        match key.as_str() {
            "maxInputBytes" => next.zip.max_input_bytes = n,
            "maxParts" => next.zip.max_parts = as_usize,
            "maxPartBytes" => next.zip.max_part_bytes = n,
            "maxTotalBytes" => next.zip.max_total_bytes = n,
            "maxCompressionRatio" => next.zip.max_compression_ratio = n,
            "maxCfBlocks" => next.max_cf_blocks = as_usize,
            "maxShapesPerTree" => next.max_shapes_per_tree = as_usize,
            "maxImagePixels" => next.max_image_pixels = n,
            "maxCalcWork" => next.max_calc_work = n,
            other => return Err(format!("limits: unknown limit {other}")),
        }
    }
    set(next);
    Ok(())
}

/// One structural limit that made the open (or a recalculation) do less than the file asks.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitNote {
    /// Always `limit_truncated`.
    pub code: &'static str,
    pub part: String,
    pub limit: u64,
    pub actual: u64,
    pub message: String,
}

impl LimitNote {
    pub fn new(part: impl Into<String>, limit: u64, actual: u64, message: String) -> Self {
        Self {
            code: "limit_truncated",
            part: part.into(),
            limit,
            actual,
            message,
        }
    }
}

thread_local! {
    static NOTES: std::cell::RefCell<Vec<LimitNote>> = const { std::cell::RefCell::new(Vec::new()) };
    static OMITTED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Most notes kept per open; a hostile file must not turn the notice into the memory problem.
const MAX_NOTES: usize = 100;

/// Record that a limit made a format crate load less than the file contains. The wasm boundary
/// drains these after the open into warnings, so the user is told what is missing.
pub fn note(note: LimitNote) {
    NOTES.with(|n| {
        let mut n = n.borrow_mut();
        if n.len() < MAX_NOTES {
            n.push(note);
        } else {
            OMITTED.with(|o| o.set(o.get() + 1));
        }
    });
}

/// Take (and clear) the notes recorded since the last call.
pub fn take_notes() -> Vec<LimitNote> {
    let mut notes = NOTES.with(|n| std::mem::take(&mut *n.borrow_mut()));
    let omitted = OMITTED.with(|o| o.replace(0));
    if omitted > 0 {
        notes.push(LimitNote::new(
            "(package)",
            MAX_NOTES as u64,
            MAX_NOTES as u64 + omitted,
            format!("{omitted} more limit notes were not listed"),
        ));
    }
    notes
}

#[cfg(test)]
mod note_cap_tests {
    use super::*;

    #[test]
    fn limit_notes_past_the_cap_are_counted_not_lost() {
        // Catches: limit notes beyond the cap vanishing without a trace.
        take_notes();
        for i in 0..150 {
            note(LimitNote::new(format!("p{i}"), 1, 2, "m".into()));
        }
        let notes = take_notes();
        assert_eq!(notes.len(), 101);
        assert!(notes[100].message.starts_with("50 more"));
    }
}
