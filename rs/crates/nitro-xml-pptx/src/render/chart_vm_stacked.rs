// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/pptx/render/chart-cartesian-bars.ts,
// chart-cartesian-percent-stacked.ts, chart-cartesian-stacked-labels.ts, chart-horizontal-bars.ts,
// chart-horizontal-bars-helpers.ts, chart-axis-range.ts (`computeStackedValueRangeForAxis`,
// `percentStackedRange`) and chart-view-model-bars.ts (`stackedBarWidth`, `clipStackedSegment`,
// `stackedSegmentExtent`, `computeStackedBarRects`); changes listed in PROVENANCE.md.
//! Stacked and percent-stacked bar / column geometry for the pptx chart view model: one bar per
//! category sized by `c:gapWidth` alone (`c:overlap` has no say, as upstream), each series on the
//! running total of the same-sign series below it, a negative value stacking below zero, and each
//! segment clipped to the value axis. percentStacked normalises every category to 100.

use std::fmt::Write as _;

use super::{esc, n, Range};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Stacked,
    Percent,
}

/// One drawn segment: where it sits along the value axis (`start`, `size` in px).
pub(super) struct Segment {
    pub series: usize,
    pub point: usize,
    /// The series' own value, which the tooltip and non-percent labels print.
    pub raw: f64,
    /// The value as plotted: `raw` for stacked, its share of the category's total (0 to 100) for
    /// percentStacked.
    pub share: f64,
    pub start: f64,
    pub size: f64,
}

/// `stackedBarWidth`: a one-bar cluster at the group's `c:gapWidth` (default 150).
pub(super) fn bar_width(slot: f64, gap: i32) -> f64 {
    nitro_xml_render::chart::clustered_bar_geometry(slot, 1, gap, 0).single_bar_width
}

/// `categoryTotals`: per-category absolute totals.
fn totals(values: &[Vec<f64>], cat_count: usize) -> Vec<f64> {
    (0..cat_count)
        .map(|ci| {
            values
                .iter()
                .map(|s| s.get(ci).copied().unwrap_or(0.0).abs())
                .sum()
        })
        .collect()
}

/// The `(lowest negative stack, highest positive stack)` over the categories, anchored at zero
/// (`computeStackedValueRange`'s sums).
pub(super) fn extent(values: &[Vec<f64>], cat_count: usize) -> (f64, f64) {
    let (mut hi, mut lo) = (0.0f64, 0.0f64);
    for ci in 0..cat_count {
        let (mut pos, mut neg) = (0.0, 0.0);
        for s in values {
            let v = s.get(ci).copied().unwrap_or(0.0);
            if v >= 0.0 {
                pos += v;
            } else {
                neg += v;
            }
        }
        hi = hi.max(pos);
        lo = lo.min(neg);
    }
    (lo, hi)
}

/// `percentStackedRange` and its `c:orientation`: 0 to 100, or, when a share is negative, down
/// to the automatic scale of the lowest negative stack (never below -100). An authored `c:min` /
/// `c:max` does not apply.
pub(super) fn percent_range(
    values: &[Vec<f64>],
    cat_count: usize,
    plot_px: f64,
    reverse: bool,
) -> Range {
    let total = totals(values, cat_count);
    let shares: Vec<Vec<f64>> = values
        .iter()
        .map(|s| {
            (0..cat_count)
                .map(|ci| {
                    if total[ci] > 0.0 {
                        s.get(ci).copied().unwrap_or(0.0) / total[ci] * 100.0
                    } else {
                        0.0
                    }
                })
                .collect()
        })
        .collect();
    let (lo, hi) = extent(&shares, cat_count);
    let auto = nitro_xml_render::chart::nice_value_axis_bounds(
        lo,
        hi,
        nitro_xml_render::chart::axis_target_intervals(plot_px),
        nitro_xml_render::chart::VALUE_AXIS_HEADROOM,
    );
    if auto.min >= 0.0 {
        return Range {
            min: 0.0,
            max: 100.0,
            span: 100.0,
            unit: None,
            reverse,
        };
    }
    let min = auto.min.max(-100.0);
    let unit = auto.major_unit;
    Range {
        min,
        max: 100.0,
        span: 100.0 - min,
        unit: (100.0 % unit == 0.0 && min % unit == 0.0).then_some(unit),
        reverse,
    }
}

/// `clipStackedSegment`: the segment from `base` to `base + value` cut to the axis range, or
/// `None` when nothing of it is inside.
fn clip(base: f64, value: f64, range: &Range) -> Option<(f64, f64)> {
    let low = base.min(base + value).max(range.min);
    let high = base.max(base + value).min(range.max);
    (high > low).then_some((low, high))
}

/// `stackedSegmentExtent`: a segment thinner than `min_size` grows away from its base.
fn segment_extent(base: f64, tip: f64, min_size: f64) -> (f64, f64) {
    let size = (tip - base).abs().max(min_size);
    (if tip < base { base - size } else { base }, size)
}

/// Every drawn segment in category-then-series order. `to_px` maps a value onto the value axis
/// (`valueToY` for columns, `valueToX` for bars); `min_size` is the thinnest segment drawn
/// (1 px for a stacked column, 0.5 px elsewhere).
pub(super) fn segments(
    values: &[Vec<f64>],
    cat_count: usize,
    mode: Mode,
    range: &Range,
    min_size: f64,
    to_px: impl Fn(f64) -> f64,
) -> Vec<Segment> {
    let total = totals(values, cat_count);
    let mut out = Vec::new();
    for (ci, &category_total) in total.iter().enumerate() {
        let (mut pos, mut neg) = (0.0, 0.0);
        // `totals[ci] || 1`.
        let cat_total = if category_total == 0.0 {
            1.0
        } else {
            category_total
        };
        for (si, s) in values.iter().enumerate() {
            let raw = s.get(ci).copied().unwrap_or(0.0);
            let share = if mode == Mode::Percent {
                raw / cat_total * 100.0
            } else {
                raw
            };
            if share == 0.0 {
                continue;
            }
            let negative = share < 0.0;
            let base = if negative { neg } else { pos };
            if negative {
                neg += share;
            } else {
                pos += share;
            }
            let Some((low, high)) = clip(base, share, range) else {
                continue;
            };
            let (from, to) = if negative { (high, low) } else { (low, high) };
            let (start, size) = segment_extent(to_px(from), to_px(to), min_size);
            out.push(Segment {
                series: si,
                point: ci,
                raw,
                share,
                start,
                size,
            });
        }
    }
    out
}

/// A segment's `<rect>` as the DOM projector writes it; `rx` is 1 except on a percentStacked
/// column, whose rects carry none (projected as 0).
pub(super) fn push_rect(
    o: &mut String,
    (x, y, w, h): (f64, f64, f64, f64),
    fill: &str,
    rx: u8,
    (si, ci): (usize, usize),
    tip: &str,
) {
    let _ = write!(
        o,
        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\" rx=\"{rx}\" opacity=\"1\" data-chart-part=\"dataPoint\" data-chart-series=\"{si}\" data-chart-point=\"{ci}\"><title>{}</title></rect>",
        n(x),
        n(y),
        n(w),
        n(h),
        fill,
        esc(tip)
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(min: f64, max: f64) -> Range {
        Range {
            min,
            max,
            span: max - min,
            unit: None,
            reverse: false,
        }
    }

    #[test]
    fn negatives_stack_below_zero_and_clip_to_the_axis() {
        // Catches: a negative value stacking on top of the positive ones (or on the full running
        // sum) instead of below zero, and a segment past an authored axis max not being cut.
        let v = vec![vec![4.0, 4.0], vec![-3.0, 5.0], vec![-2.0, 5.0]];
        let r = range(-10.0, 10.0);
        let segs = segments(&v, 2, Mode::Stacked, &r, 1.0, |x| 100.0 - x * 10.0);
        let at = |s: usize, c: usize| {
            segs.iter()
                .find(|g| g.series == s && g.point == c)
                .map(|g| (g.start, g.size))
        };
        assert_eq!(at(0, 0), Some((60.0, 40.0)));
        // -3 from 0 to -3 (y 100..130), then -2 from -3 to -5 (y 130..150).
        assert_eq!(at(1, 0), Some((100.0, 30.0)));
        assert_eq!(at(2, 0), Some((130.0, 20.0)));
        // 4 + 5 = 9 fits, 9 + 5 = 14 is cut at the axis max of 10 (y 0).
        assert_eq!(at(1, 1), Some((10.0, 50.0)));
        assert_eq!(at(2, 1), Some((0.0, 10.0)));
    }

    #[test]
    fn percent_shares_use_absolute_totals_and_widen_for_negatives() {
        // Catches: a negative share being normalised by the signed sum (so 100% overflows), and
        // an all-positive percent axis not being pinned to 0 to 100.
        let pos = vec![vec![1.0], vec![3.0]];
        let r = percent_range(&pos, 1, 300.0, false);
        assert_eq!((r.min, r.max, r.unit), (0.0, 100.0, None));
        let mixed = vec![vec![1.0], vec![-3.0]];
        let r = percent_range(&mixed, 1, 300.0, false);
        assert!(r.min < 0.0 && r.min >= -100.0 && r.max == 100.0);
        let segs = segments(&mixed, 1, Mode::Percent, &r, 0.5, |x| -x);
        assert_eq!(segs[0].share, 25.0);
        assert_eq!(segs[1].share, -75.0);
    }
}
