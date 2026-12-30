// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/pptx/render/chart-pie-labels.ts,
// chart-pie-label-helpers.ts (`leaderLine`), chart-label-measure.ts (box sizing; see
// chart_vm_labels.rs), and src/core/chart/pie-best-fit.ts, pie-label-collision.ts;
// changes listed in PROVENANCE.md.
//! Pie / doughnut data-label placement (`buildPieDataLabels`): inside labels on the slice
//! centroid, `outEnd` labels beyond the rim with a connector, and `bestFit` labels inside the
//! slice near the rim when their box fits, else just outside with colliding ones nudged apart.
//! What a label says and how it is styled comes from [`super::labels::DataLabels`].

use super::labels::{DataLabels, Placed};
use super::PX_PER_PT;
use nitro_xml_opc::small_sort::SmallSort;

/// `LEADER_LENGTH`: distance (px) an outside label sits beyond the slice rim.
const LEADER_LENGTH: f64 = 14.0;
/// `BEST_FIT_RIM_INSET`: the farthest corner of an inside box sits this far inside the rim.
const BEST_FIT_RIM_INSET: f64 = 4.0 * PX_PER_PT;
/// `BEST_FIT_EDGE_TOLERANCE`: how far a box may overhang a slice edge and still count as inside.
const BEST_FIT_EDGE_TOLERANCE: f64 = 1.5 * PX_PER_PT;
/// `BEST_FIT_OUTSIDE_GAP`: the gap between the rim and an outside label's box.
const BEST_FIT_OUTSIDE_GAP: f64 = 2.0 * PX_PER_PT;
/// `LABEL_COLLISION_GAP`: minimum vertical gap (px) kept between two nudged labels.
const LABEL_COLLISION_GAP: f64 = 2.0;

const INSIDE_FILL: &str = "#ffffff";
const OUTSIDE_FILL: &str = "#334155";

/// A `PieSliceGeometry`: edge angles (radians, SVG convention) and the centroid label anchor.
pub(super) struct Slice {
    pub start: f64,
    pub end: f64,
    pub label_x: f64,
    pub label_y: f64,
}

impl Slice {
    fn mid(&self) -> f64 {
        (self.start + self.end) / 2.0
    }
}

pub(super) struct Geometry {
    pub cx: f64,
    pub cy: f64,
    pub outer_r: f64,
    /// The pie's own viewBox size.
    pub svg: (f64, f64),
}

/// A connector from the rim point at the slice's mid-angle to a moved label.
pub(super) struct Leader {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

pub(super) struct Built {
    pub labels: Vec<Placed>,
    pub leaders: Vec<Leader>,
}

/// `isOutsidePosition`: whether a `c:dLblPos` renders outside the rim (a doughnut's `bestFit` too).
pub(super) fn is_outside(position: Option<&str>) -> bool {
    matches!(position, Some("outEnd" | "bestFit"))
}

/// Farthest distance from the origin of a `w x h` box centred at (`x`, `y`).
fn far_corner(x: f64, y: f64, w: f64, h: f64) -> f64 {
    (x.abs() + w / 2.0).hypot(y.abs() + h / 2.0)
}

/// The distance along (`ux`, `uy`) at which the box's farthest corner reaches `limit`, or `None`
/// when even a centred box pokes out.
fn inside_distance(ux: f64, uy: f64, w: f64, h: f64, limit: f64) -> Option<f64> {
    if far_corner(0.0, 0.0, w, h) > limit {
        return None;
    }
    let (mut lo, mut hi) = (0.0, limit);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if far_corner(mid * ux, mid * uy, w, h) > limit {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Some(lo)
}

/// How far the box (centre `x`, `y`, relative to the pie centre) crosses either slice edge.
fn edge_overhang(x: f64, y: f64, w: f64, h: f64, start: f64, end: f64) -> f64 {
    let mut worst = f64::NEG_INFINITY;
    for (dx, dy) in [
        (-w / 2.0, -h / 2.0),
        (w / 2.0, -h / 2.0),
        (-w / 2.0, h / 2.0),
        (w / 2.0, h / 2.0),
    ] {
        let (px, py) = (x + dx, y + dy);
        // Signed distance from each edge line, positive on the slice's side.
        let from_start = start.cos() * py - start.sin() * px;
        let from_end = end.sin() * px - end.cos() * py;
        worst = worst.max(-from_start).max(-from_end);
    }
    worst
}

/// `placeBestFitLabel`: where a `w x h` label box's centre goes for a slice at `bestFit`, and
/// whether that is inside the slice.
fn place_best_fit(g: &Geometry, s: &Slice, w: f64, h: f64) -> ((f64, f64), bool) {
    let mid = s.mid();
    let (ux, uy) = (mid.cos(), mid.sin());
    if let Some(distance) = inside_distance(ux, uy, w, h, g.outer_r - BEST_FIT_RIM_INSET) {
        let (x, y) = (distance * ux, distance * uy);
        let reflex = s.end - s.start >= std::f64::consts::PI;
        if reflex || edge_overhang(x, y, w, h, s.start, s.end) <= BEST_FIT_EDGE_TOLERANCE {
            return ((g.cx + x, g.cy + y), true);
        }
    }
    // Outside: the box's extent towards the centre starts just beyond the rim.
    let extent = ux.abs() * w / 2.0 + uy.abs() * h / 2.0;
    let outside = g.outer_r + BEST_FIT_OUTSIDE_GAP + extent;
    ((g.cx + outside * ux, g.cy + outside * uy), false)
}

/// One outside label box (`OutsideLabelBox`): centre and size, keyed by the point index.
struct OutsideBox {
    id: usize,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// Distance from the disc centre to the nearest point of a box centred at (`x`, `y`).
fn box_distance_to_centre(b: &OutsideBox, x: f64, y: f64, g: &Geometry) -> f64 {
    let nx = (x - b.w / 2.0).max(g.cx.min(x + b.w / 2.0));
    let ny = (y - b.h / 2.0).max(g.cy.min(y + b.h / 2.0));
    (nx - g.cx).hypot(ny - g.cy)
}

/// `clearOfDisc`: a vertical nudge near 6 and 12 o'clock drives a label into the pie, so push it
/// outward horizontally until its box clears the disc again.
fn clear_of_disc(b: &OutsideBox, y: f64, g: &Geometry) -> f64 {
    if box_distance_to_centre(b, b.x, y, g) >= g.outer_r {
        return 0.0;
    }
    let sign = if b.x >= g.cx { 1.0 } else { -1.0 };
    let mut dx = 0.0;
    while dx < g.outer_r * 2.0 && box_distance_to_centre(b, b.x + sign * dx, y, g) < g.outer_r {
        dx += 1.0;
    }
    sign * dx
}

/// `sweepSide`: the resolved centre y per box of one side, in sorted order.
fn sweep_side(boxes: &[&OutsideBox], min_y: f64, max_y: f64) -> Vec<(usize, f64)> {
    let mut sorted: Vec<&OutsideBox> = boxes.to_vec();
    sorted.small_sort_by(|a, b| a.y.total_cmp(&b.y).then(a.id.cmp(&b.id)));
    let mut ys: Vec<f64> = sorted.iter().map(|b| b.y).collect();
    for i in 1..sorted.len() {
        let (prev, b) = (sorted[i - 1], sorted[i]);
        // `overlapsX`
        if (prev.x - b.x).abs() < (prev.w + b.w) / 2.0 {
            ys[i] = ys[i].max(ys[i - 1] + (prev.h + b.h) / 2.0 + LABEL_COLLISION_GAP);
        }
    }
    // Past the bottom bound: shift the tail back up, keeping the gaps.
    for i in (0..sorted.len()).rev() {
        let b = sorted[i];
        let limit = if i == sorted.len() - 1 {
            max_y - b.h / 2.0
        } else {
            ys[i + 1] - (b.h + sorted[i + 1].h) / 2.0 - LABEL_COLLISION_GAP
        };
        if ys[i] > limit {
            ys[i] = limit.max(min_y + b.h / 2.0);
        }
    }
    sorted.iter().map(|b| b.id).zip(ys).collect()
}

/// `nudgeOutsideLabels`: per-point `(dx, dy)` that separate overlapping outside labels.
fn nudge_outside(
    boxes: &[OutsideBox],
    g: &Geometry,
    min_y: f64,
    max_y: f64,
) -> Vec<(usize, f64, f64)> {
    let mut resolved: Vec<(usize, f64)> = Vec::new();
    let right: Vec<&OutsideBox> = boxes.iter().filter(|b| b.x >= g.cx).collect();
    let left: Vec<&OutsideBox> = boxes.iter().filter(|b| b.x < g.cx).collect();
    for side in [right, left] {
        resolved.extend(sweep_side(&side, min_y, max_y));
    }
    boxes
        .iter()
        .map(|b| {
            let y = resolved
                .iter()
                .find(|(id, _)| *id == b.id)
                .map_or(b.y, |(_, y)| *y);
            let dx = if y == b.y {
                0.0
            } else {
                clear_of_disc(b, y, g)
            };
            (b.id, dx, y - b.y)
        })
        .collect()
}

/// `buildPieDataLabels`. `show_leader_lines` is the group's `c:showLeaderLines` (outside labels
/// get a connector unless it is `Some(false)`).
pub(super) fn build(
    labels: &DataLabels,
    slices: &[Slice],
    values: &[f64],
    g: &Geometry,
    doughnut: bool,
    show_leader_lines: Option<bool>,
) -> Built {
    struct Pending {
        i: usize,
        label: Placed,
        auto: (f64, f64),
        w: f64,
        h: f64,
    }
    let mut out = Built {
        labels: Vec::new(),
        leaders: Vec::new(),
    };
    let leader_to = |s: &Slice, to: (f64, f64)| Leader {
        x1: g.cx + g.outer_r * s.mid().cos(),
        y1: g.cy + g.outer_r * s.mid().sin(),
        x2: to.0,
        y2: to.1,
    };
    let mut pending: Vec<Pending> = Vec::new();
    // `placeBestFit`: PowerPoint draws a leader line only to a label that left its spot.
    let place_best_fit_at =
        |out: &mut Built, i: usize, label: Placed, auto: (f64, f64), nudged: (f64, f64)| {
            let moved = labels.pie_drag(i, nudged, g.svg);
            if show_leader_lines != Some(false) && moved != auto {
                out.leaders.push(leader_to(&slices[i], moved));
            }
            out.labels.push(label.at(moved));
        };

    for (i, slice) in slices.iter().enumerate() {
        let Some(&val) = values.get(i) else {
            continue;
        };
        let Some((text, color)) = labels.pie_text(i, val) else {
            continue;
        };
        let position = labels.pie_position(i);
        if position == Some("bestFit") && !doughnut {
            let label =
                labels.pie_place(i, text, color, OUTSIDE_FILL, None, ((0.0, 0.0), "middle"));
            let (w, h) = label.box_size();
            let (auto, inside) = place_best_fit(g, slice, w, h);
            if !inside {
                // Outside labels may collide: placed after the loop, once nudged apart.
                pending.push(Pending {
                    i,
                    label,
                    auto,
                    w,
                    h,
                });
                continue;
            }
            place_best_fit_at(&mut out, i, label, auto, auto);
            continue;
        }
        if !is_outside(position) {
            let at = labels.pie_drag(i, (slice.label_x, slice.label_y), g.svg);
            out.labels.push(labels.pie_place(
                i,
                text,
                color,
                INSIDE_FILL,
                Some(true),
                (at, "middle"),
            ));
            continue;
        }
        let (cos, sin) = (slice.mid().cos(), slice.mid().sin());
        let auto = (
            g.cx + (g.outer_r + LEADER_LENGTH) * cos,
            g.cy + (g.outer_r + LEADER_LENGTH) * sin,
        );
        let (lx, ly) = labels.pie_drag(i, auto, g.svg);
        out.labels.push(labels.pie_place(
            i,
            text,
            color,
            OUTSIDE_FILL,
            None,
            (
                (lx + if cos >= 0.0 { 2.0 } else { -2.0 }, ly),
                if cos >= 0.0 { "start" } else { "end" },
            ),
        ));
        // Leader lines default ON for offset labels, and point at the MOVED label position.
        if show_leader_lines != Some(false) {
            out.leaders.push(leader_to(slice, (lx, ly)));
        }
    }

    // Outside bestFit labels: nudge colliding ones apart (a moved label gets a leader line).
    let boxes: Vec<OutsideBox> = pending
        .iter()
        .map(|p| OutsideBox {
            id: p.i,
            x: p.auto.0,
            y: p.auto.1,
            w: p.w,
            h: p.h,
        })
        .collect();
    let nudges = nudge_outside(&boxes, g, 0.0, g.svg.1);
    for p in pending {
        let (dx, dy) = nudges
            .iter()
            .find(|(id, ..)| *id == p.i)
            .map_or((0.0, 0.0), |(_, dx, dy)| (*dx, *dy));
        place_best_fit_at(
            &mut out,
            p.i,
            p.label,
            p.auto,
            (p.auto.0 + dx, p.auto.1 + dy),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geom() -> Geometry {
        Geometry {
            cx: 100.0,
            cy: 100.0,
            outer_r: 80.0,
            svg: (200.0, 200.0),
        }
    }

    fn slice(start: f64, end: f64) -> Slice {
        Slice {
            start,
            end,
            label_x: 0.0,
            label_y: 0.0,
        }
    }

    #[test]
    fn best_fit_keeps_a_label_that_fits_inside_near_the_rim() {
        // Catches: a bestFit label that fits its slice being sent outside, or left at the centroid.
        let pi = std::f64::consts::PI;
        let (at, inside) = place_best_fit(&geom(), &slice(-0.3 * pi, 0.3 * pi), 24.0, 16.0);
        assert!(inside);
        assert!(at.0 > 100.0 + 80.0 * 0.7 && at.0 < 180.0, "{at:?}");
    }

    #[test]
    fn best_fit_sends_a_label_wider_than_a_thin_slice_outside_the_rim() {
        // Catches: an oversized label on a thin slice being forced inside across the slice edges.
        let (at, inside) = place_best_fit(&geom(), &slice(-0.02, 0.02), 40.0, 20.0);
        assert!(!inside);
        assert!(at.0 > 100.0 + 80.0 + BEST_FIT_OUTSIDE_GAP, "{at:?}");
    }

    #[test]
    fn colliding_outside_labels_are_pushed_apart_by_their_height_plus_the_gap() {
        // Catches: stacked thin-slice labels overprinting each other.
        let boxes: Vec<OutsideBox> = (0..3)
            .map(|id| OutsideBox {
                id,
                x: 200.0,
                y: 100.0,
                w: 20.0,
                h: 14.0,
            })
            .collect();
        let nudges = nudge_outside(&boxes, &geom(), 0.0, 200.0);
        let ys: Vec<f64> = nudges.iter().map(|(_, _, dy)| 100.0 + dy).collect();
        assert!(ys[1] - ys[0] >= 14.0 + LABEL_COLLISION_GAP - 1e-9, "{ys:?}");
        assert!(ys[2] - ys[1] >= 14.0 + LABEL_COLLISION_GAP - 1e-9, "{ys:?}");
    }
}
