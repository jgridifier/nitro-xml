// SPDX-License-Identifier: MIT
//! Smart guides while a shape is dragged (#619): snap offsets and the guides to draw.
//!
//! Boxes are axis-aligned bounds `(left, top, right, bottom)` in slide pixels. The moving box
//! snaps on each axis to the nearest sibling edge or centre (or the slide centre) within
//! `threshold`, or to a position that makes its gaps equal to its neighbours'. Its left and right edges (and top and
//! bottom) also snap to the slide's own edges, as PowerPoint's smart guides do.

use crate::render::Guide;

pub type Rect = (f64, f64, f64, f64);

/// What a drag should do with its raw offset.
#[derive(Debug, Default, PartialEq)]
pub struct Snap {
    pub dx: f64,
    pub dy: f64,
    pub guides: Vec<Guide>,
}

/// One axis of a box: along-axis span plus the cross-axis span.
#[derive(Clone, Copy)]
struct Span {
    lo: f64,
    hi: f64,
    clo: f64,
    chi: f64,
}

impl Span {
    fn mid(&self) -> f64 {
        (self.lo + self.hi) / 2.0
    }
    fn overlaps(&self, o: &Span) -> bool {
        self.clo < o.chi && o.clo < self.chi
    }
}

fn spans(r: Rect, horizontal: bool) -> Span {
    if horizontal {
        Span {
            lo: r.0,
            hi: r.2,
            clo: r.1,
            chi: r.3,
        }
    } else {
        Span {
            lo: r.1,
            hi: r.3,
            clo: r.0,
            chi: r.2,
        }
    }
}

/// Nearest `others` entry entirely before (`before`) or after `of` on the axis and sharing
/// its cross range, as an index into `others`.
fn neighbour(others: &[Span], of: &Span, before: bool, skip: Option<usize>) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (i, o) in others.iter().enumerate() {
        if Some(i) == skip || !of.overlaps(o) {
            continue;
        }
        let ok = if before { o.hi <= of.lo } else { o.lo >= of.hi };
        if !ok {
            continue;
        }
        let closer = best.is_none_or(|b| {
            if before {
                o.hi > others[b].hi
            } else {
                o.lo < others[b].lo
            }
        });
        if closer {
            best = Some(i);
        }
    }
    best
}

/// Gap-equalising positions of `m.lo`: between two neighbours, or continuing a row's rhythm.
fn gap_targets(m: &Span, others: &[Span]) -> Vec<f64> {
    let w = m.hi - m.lo;
    let l = neighbour(others, m, true, None);
    let r = neighbour(others, m, false, None);
    let mut out = Vec::new();
    if let (Some(l), Some(r)) = (l, r) {
        let room = others[r].lo - others[l].hi - w;
        if room >= 0.0 {
            out.push(others[l].hi + room / 2.0);
        }
    }
    if let Some(l) = l {
        if let Some(ll) = neighbour(others, &others[l], true, Some(l)) {
            out.push(others[l].hi + (others[l].lo - others[ll].hi));
        }
    }
    if let Some(r) = r {
        if let Some(rr) = neighbour(others, &others[r], false, Some(r)) {
            out.push(others[r].lo - (others[rr].lo - others[r].hi) - w);
        }
    }
    out
}

/// Offset along one axis that lines `m` up with something, if anything is within `threshold`. `extent` is the slide's
/// size along the axis: the box's low edge snaps to 0 and its high edge to `extent`.
fn snap_axis(m: &Span, others: &[Span], centre: f64, extent: f64, threshold: f64) -> f64 {
    let mut best = (threshold + 1.0, 0.0);
    let mut consider = |d: f64| {
        if d.abs() <= threshold && d.abs() < best.0 {
            best = (d.abs(), d);
        }
    };
    consider(0.0 - m.lo);
    consider(extent - m.hi);
    for t in others
        .iter()
        .flat_map(|o| [o.lo, o.mid(), o.hi])
        .chain(std::iter::once(centre))
    {
        for v in [m.lo, m.mid(), m.hi] {
            consider(t - v);
        }
    }
    for t in gap_targets(m, others) {
        consider(t - m.lo);
    }
    if best.0 > threshold {
        0.0
    } else {
        best.1
    }
}

const EPS: f64 = 0.5;

fn line(horizontal: bool, along: f64, c1: f64, c2: f64, gap: bool) -> Guide {
    // `along` is the position on the axis; the guide runs across it.
    if horizontal {
        Guide {
            gap,
            x1: along,
            y1: c1,
            x2: along,
            y2: c2,
        }
    } else {
        Guide {
            gap,
            x1: c1,
            y1: along,
            x2: c2,
            y2: along,
        }
    }
}

/// The alignment line to draw on one axis once `m` has snapped. Every sibling edge or centre that
/// lines up with `m` is a candidate; candidates on the same line merge into one that spans exactly the
/// aligned objects (the moving box and the siblings on it), never the whole slide. Only the nearest
/// line is kept (the one `m` was snapped to, the longest when two are equally near) so a drag shows
/// one line per axis, as PowerPoint's smart guides do.
fn align_line(
    m: &Span,
    others: &[Span],
    centre: f64,
    extent: f64,
    horizontal: bool,
) -> Option<Guide> {
    // (position, residual of the closest edge/centre of `m`, cross-axis span)
    let mut cands: Vec<(f64, f64, f64, f64)> = Vec::new();
    // `from`: the parts of `m` that can line up with `t`.
    let mut add_from = |t: f64, c1: f64, c2: f64, from: &[f64]| {
        let r = from
            .iter()
            .map(|v| (v - t).abs())
            .fold(f64::INFINITY, f64::min);
        if r >= EPS {
            return;
        }
        match cands.iter_mut().find(|c| (c.0 - t).abs() < EPS) {
            Some(c) => {
                c.1 = c.1.min(r);
                c.2 = c.2.min(c1);
                c.3 = c.3.max(c2);
            }
            None => cands.push((t, r, c1, c2)),
        }
    };
    let parts = [m.lo, m.mid(), m.hi];
    for o in others {
        for t in [o.lo, o.mid(), o.hi] {
            add_from(t, m.clo.min(o.clo), m.chi.max(o.chi), &parts);
        }
    }
    add_from(centre, m.clo, m.chi, &parts);
    // The slide's edges: only the box's own matching edge lines up with them.
    add_from(0.0, m.clo, m.chi, &[m.lo]);
    add_from(extent, m.clo, m.chi, &[m.hi]);
    let best = cands.into_iter().min_by(|a, b| {
        a.1.total_cmp(&b.1)
            .then((b.3 - b.2).total_cmp(&(a.3 - a.2)))
    })?;
    Some(line(horizontal, best.0, best.2, best.3, false))
}

/// Guides for `m` once snapped: the nearest alignment line and the equal-gap markers.
fn guides_axis(
    m: &Span,
    others: &[Span],
    centre: f64,
    extent: f64,
    horizontal: bool,
    out: &mut Vec<Guide>,
) {
    out.extend(align_line(m, others, centre, extent, horizontal));
    let gap_marker = |a: &Span, b: &Span| {
        // `a` ends where `b` begins; the marker runs through the middle of their shared rows.
        let c = (a.clo.max(b.clo) + a.chi.min(b.chi)) / 2.0;
        if horizontal {
            Guide {
                gap: true,
                x1: a.hi,
                y1: c,
                x2: b.lo,
                y2: c,
            }
        } else {
            Guide {
                gap: true,
                x1: c,
                y1: a.hi,
                x2: c,
                y2: b.lo,
            }
        }
    };
    let l = neighbour(others, m, true, None);
    let r = neighbour(others, m, false, None);
    if let (Some(l), Some(r)) = (l, r) {
        if ((m.lo - others[l].hi) - (others[r].lo - m.hi)).abs() < EPS {
            out.push(gap_marker(&others[l], m));
            out.push(gap_marker(m, &others[r]));
        }
    }
    if let Some(l) = l {
        if let Some(ll) = neighbour(others, &others[l], true, Some(l)) {
            if ((m.lo - others[l].hi) - (others[l].lo - others[ll].hi)).abs() < EPS {
                out.push(gap_marker(&others[ll], &others[l]));
                out.push(gap_marker(&others[l], m));
            }
        }
    }
    if let Some(r) = r {
        if let Some(rr) = neighbour(others, &others[r], false, Some(r)) {
            if ((others[r].lo - m.hi) - (others[rr].lo - others[r].hi)).abs() < EPS {
                out.push(gap_marker(m, &others[r]));
                out.push(gap_marker(&others[r], &others[rr]));
            }
        }
    }
}

/// Snap the dragged box `moving` (already at its raw position). `slide` is the slide size.
pub fn snap_move(moving: Rect, others: &[Rect], slide: (f64, f64), threshold: f64) -> Snap {
    let ox: Vec<Span> = others.iter().map(|r| spans(*r, true)).collect();
    let oy: Vec<Span> = others.iter().map(|r| spans(*r, false)).collect();
    let dx = snap_axis(&spans(moving, true), &ox, slide.0 / 2.0, slide.0, threshold);
    let dy = snap_axis(
        &spans(moving, false),
        &oy,
        slide.1 / 2.0,
        slide.1,
        threshold,
    );
    let m = (moving.0 + dx, moving.1 + dy, moving.2 + dx, moving.3 + dy);
    let mut guides = Vec::new();
    guides_axis(
        &spans(m, true),
        &ox,
        slide.0 / 2.0,
        slide.0,
        true,
        &mut guides,
    );
    guides_axis(
        &spans(m, false),
        &oy,
        slide.1 / 2.0,
        slide.1,
        false,
        &mut guides,
    );
    Snap { dx, dy, guides }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLIDE: (f64, f64) = (960.0, 540.0);

    #[test]
    fn catches_snap_ignoring_the_threshold() {
        // Catches: a shape snapping to a far-away edge, so it fights the pointer (#619).
        let s = snap_move(
            (100.0, 200.0, 180.0, 260.0),
            &[(300.0, 10.0, 380.0, 60.0)],
            SLIDE,
            5.0,
        );
        assert_eq!((s.dx, s.dy), (0.0, 0.0));
        assert!(s.guides.is_empty());
    }

    #[test]
    fn catches_top_edge_not_snapping_to_sibling() {
        // Catches: the dragged card's top not lining up with a sibling's top within 5 px (#619).
        let s = snap_move(
            (100.0, 103.0, 180.0, 163.0),
            &[(300.0, 100.0, 380.0, 160.0)],
            SLIDE,
            5.0,
        );
        assert_eq!((s.dx, s.dy), (0.0, -3.0));
        assert!(s
            .guides
            .iter()
            .any(|g| !g.gap && g.y1 == 100.0 && g.y2 == 100.0));
    }

    #[test]
    fn catches_equal_gap_not_found_between_neighbours() {
        // Catches: no snap or marker when the dragged box sits midway between two siblings (#619).
        let others = [(0.0, 0.0, 100.0, 50.0), (300.0, 0.0, 400.0, 50.0)];
        let s = snap_move((173.0, 0.0, 233.0, 50.0), &others, SLIDE, 5.0);
        assert_eq!(s.dx, -3.0);
        assert_eq!(s.guides.iter().filter(|g| g.gap).count(), 2);
    }

    #[test]
    fn catches_slide_centre_guide_missing() {
        // Catches: the slide centre not acting as a snap target (#619).
        let s = snap_move((450.0, 100.0, 520.0, 150.0), &[], SLIDE, 5.0);
        assert_eq!(s.dx, -5.0);
        assert_eq!(s.guides.len(), 1);
    }

    #[test]
    fn catches_slide_edges_not_acting_as_snap_targets() {
        // Catches: a dragged shape sliding past the slide's left, right, top or bottom edge without snapping to it
        // (only siblings and the slide centre were targets), or snapping without drawing the guide on that edge.
        let w = SLIDE.0;
        let h = SLIDE.1;
        let left = snap_move((3.0, 200.0, 83.0, 260.0), &[], SLIDE, 5.0);
        assert_eq!((left.dx, left.dy), (-3.0, 0.0));
        assert!(left.guides.iter().any(|g| g.x1 == 0.0 && g.x2 == 0.0));
        let right = snap_move((w - 83.0 - 4.0, 200.0, w - 4.0, 260.0), &[], SLIDE, 5.0);
        assert_eq!(right.dx, 4.0);
        assert!(right.guides.iter().any(|g| g.x1 == w && g.x2 == w));
        let top = snap_move((100.0, 2.0, 180.0, 62.0), &[], SLIDE, 5.0);
        assert_eq!((top.dx, top.dy), (0.0, -2.0));
        assert!(top.guides.iter().any(|g| g.y1 == 0.0 && g.y2 == 0.0));
        let bottom = snap_move((100.0, h - 62.0 + 3.0, 180.0, h + 3.0), &[], SLIDE, 5.0);
        assert_eq!(bottom.dy, -3.0);
        assert!(bottom.guides.iter().any(|g| g.y1 == h && g.y2 == h));
        // Far from every edge nothing snaps.
        let far = snap_move((100.0, 200.0, 180.0, 260.0), &[], SLIDE, 5.0);
        assert_eq!((far.dx, far.dy), (0.0, 0.0));
        assert!(far.guides.is_empty());
    }

    #[test]
    fn catches_guides_spanning_the_slide_or_stacking_per_axis() {
        // Catches: a drag that lines up with two siblings drawing every matching line (or one running
        // the full slide) instead of the nearest line cropped to the aligned objects.
        let others = [(300.0, 100.0, 380.0, 160.0), (500.0, 100.0, 540.0, 130.0)];
        let s = snap_move((100.0, 102.0, 180.0, 162.0), &others, SLIDE, 5.0);
        let g: Vec<_> = s.guides.iter().filter(|g| !g.gap).collect();
        assert_eq!(g.len(), 1, "{g:?}");
        assert_eq!((g[0].y1, g[0].y2), (100.0, 100.0));
        assert_eq!((g[0].x1, g[0].x2), (100.0, 540.0));
    }
}
