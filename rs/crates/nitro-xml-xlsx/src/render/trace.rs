// SPDX-License-Identifier: MIT
//! Draws the Trace Precedents / Dependents arrows over the cells of each pane.

use std::fmt::Write;

use nitro_xml_render::command_buffer::CommandBuffer;

use super::grid::{OVERLAY_CORNER_ID, OVERLAY_ID, OVERLAY_LEFT_ID, OVERLAY_TOP_ID};
use super::paint_encode::{intern_px, set_attr_v, set_style_v};
use super::GridPaintViewport;
use crate::intern::StringIntern;
use crate::model::{CellAddress, CellRange};
use crate::trace::Arrow;
use crate::view::metrics::GridMetrics;

const TRACE_BASE: u32 = 73_000;
/// Ends far off screen are brought this close to it, along the line, so that the numbers stay small.
const REACH: f64 = 4_000.0;

type Point = (f64, f64);

/// `p` moved towards `other` until it is within reach of the pane. The line keeps its place.
fn near(p: Point, other: Point, w: f64, h: f64) -> Point {
    let mut t: f64 = 0.0;
    for (v, o, limit) in [(p.0, other.0, w), (p.1, other.1, h)] {
        let bound = v.clamp(-REACH, limit + REACH);
        if bound != v && (o - v).abs() > f64::EPSILON {
            t = t.max(((bound - v) / (o - v)).clamp(0.0, 1.0));
        }
    }
    (p.0 + (other.0 - p.0) * t, p.1 + (other.1 - p.1) * t)
}

/// The drawing of a pane whose top left corner is at `origin` in sheet pixels and which is `w` by `h`.
pub(super) fn markup(
    arrows: &[Arrow],
    metrics: &GridMetrics,
    origin: (i32, i32),
    (w, h): (i32, i32),
) -> String {
    let (w, h) = (f64::from(w), f64::from(h));
    let at = |x: i32, y: i32| (f64::from(x - origin.0), f64::from(y - origin.1));
    let cell = |c: CellAddress| -> (Point, Point) {
        let p = at(metrics.col_left(c.col), metrics.row_top(c.row));
        (
            p,
            (
                p.0 + f64::from(metrics.col_width(c.col)),
                p.1 + f64::from(metrics.row_height(c.row)),
            ),
        )
    };
    let middle = |(a, b): (Point, Point)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let mut out = String::new();
    for arrow in arrows {
        let color = match (arrow.error, &arrow.from, &arrow.to) {
            (true, ..) => "#d13438",
            (_, Some(_), Some(_)) => "#2b579a",
            _ => "#242424",
        };
        let start = arrow.from.as_ref().map(|r: &CellRange| {
            let ((x0, y0), first) = cell(r.start);
            if r.start != r.end {
                let (_, (x1, y1)) = cell(r.end);
                // A whole column is boxed to just past the pane.
                let (x1, y1) = (x1.min(w + 10.0), y1.min(h + 10.0));
                if x1 > x0 && y1 > y0 && x1 > -10.0 && y1 > -10.0 {
                    let (bx, by) = (x0.max(-10.0), y0.max(-10.0));
                    let _ = write!(
                        out,
                        r#"<rect x="{bx}" y="{by}" width="{}" height="{}" fill="none" stroke="{color}"/>"#,
                        x1 - bx,
                        y1 - by
                    );
                }
            }
            middle(((x0, y0), first))
        });
        let end = arrow.to.map(|c| middle(cell(c)));
        // The other sheet stands up and to the left of the cell; to the right where there is no room.
        let beside = |p: Point| {
            (
                if p.0 > 60.0 { p.0 - 46.0 } else { p.0 + 46.0 },
                p.1 + if p.1 > 40.0 { -26.0 } else { 26.0 },
            )
        };
        let (a, b) = match (start, end) {
            (Some(a), Some(b)) => (a, b),
            (Some(a), None) => (a, beside(a)),
            (None, Some(b)) => (beside(b), b),
            (None, None) => continue,
        };
        if start.is_none() || end.is_none() {
            let (x, y) = if start.is_none() { a } else { b };
            let _ = write!(
                out,
                r##"<path d="M{} {}h14v10h-14zM{} {}h14M{} {}v10" fill="#fff" stroke="{color}"/>"##,
                x - 7.0,
                y - 5.0,
                x - 7.0,
                y - 1.5,
                x - 2.0,
                y - 5.0
            );
        }
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1.0 {
            continue;
        }
        let (ux, uy) = (dx / len, dy / len);
        let (p, q) = (near(a, b, w, h), near(b, a, w, h));
        let dash = if start.is_some() && end.is_some() {
            ""
        } else {
            r#" stroke-dasharray="4 3""#
        };
        let _ = write!(
            out,
            r#"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{color}" stroke-width="1.25"{dash}/>"#,
            p.0, p.1, q.0, q.1
        );
        if start.is_some() {
            let _ = write!(
                out,
                r#"<circle cx="{:.1}" cy="{:.1}" r="2.5" fill="{color}"/>"#,
                a.0, a.1
            );
        }
        let (bx, by) = (b.0 - ux * 9.0, b.1 - uy * 9.0);
        let _ = write!(
            out,
            r#"<path d="M{:.1} {:.1}L{:.1} {:.1}L{:.1} {:.1}z" fill="{color}"/>"#,
            b.0,
            b.1,
            bx - uy * 3.5,
            by + ux * 3.5,
            bx + uy * 3.5,
            by - ux * 3.5
        );
    }
    out
}

pub(super) fn paint<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    metrics: &GridMetrics,
    viewport: &GridPaintViewport,
    arrows: &[Arrow],
) {
    if arrows.is_empty() {
        return;
    }
    let (fw, fh) = (
        metrics.col_left(viewport.frozen_cols),
        metrics.row_top(viewport.frozen_rows),
    );
    let (sx, sy) = (fw + viewport.scroll_x.max(0), fh + viewport.scroll_y.max(0));
    let (w, h) = ((viewport.width - fw).max(1), (viewport.height - fh).max(1));
    let (cols, rows) = (viewport.frozen_cols > 0, viewport.frozen_rows > 0);
    for (i, (parent, on, origin, size)) in [
        (OVERLAY_ID, true, (sx, sy), (w, h)),
        (OVERLAY_TOP_ID, rows, (sx, 0), (w, fh)),
        (OVERLAY_LEFT_ID, cols, (0, sy), (fw, h)),
        (OVERLAY_CORNER_ID, cols && rows, (0, 0), (fw, fh)),
    ]
    .into_iter()
    .enumerate()
    {
        if !on {
            continue;
        }
        let id = TRACE_BASE + i as u32;
        let (svg, class, aria, width, height) = (
            intern.intern("svg"),
            intern.intern("class"),
            intern.intern("aria-hidden"),
            intern.intern("width"),
            intern.intern("height"),
        );
        buf.create_element(id, svg, parent);
        set_attr_v(buf, intern, id, class, "xg-trace");
        set_attr_v(buf, intern, id, aria, "true");
        set_attr_v(buf, intern, id, width, &size.0.to_string());
        set_attr_v(buf, intern, id, height, &size.1.to_string());
        for (key, value) in [
            ("position", "absolute"),
            ("pointerEvents", "none"),
            ("zIndex", "4"),
            ("overflow", "hidden"),
        ] {
            let key = intern.intern(key);
            set_style_v(buf, intern, id, key, value);
        }
        for (key, px) in [("left", origin.0), ("top", origin.1)] {
            let key = intern.intern(key);
            buf.set_style(id, key, intern_px(intern, px));
        }
        let body = markup(arrows, metrics, origin, size);
        buf.set_inner_markup(id, intern.intern(&body));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_to_a_far_cell_keeps_its_direction() {
        // Catches: coordinates in the millions, which browsers draw in the wrong place or not at all.
        let (a, b) = ((10.0, 20.0), (10.0, 2_000_020.0));
        assert_eq!(near(b, a, 800.0, 600.0), (10.0, 4_600.0));
        assert_eq!(near(a, b, 800.0, 600.0), a);
        let far = near((100_000.0, 50_000.0), (0.0, 0.0), 800.0, 600.0);
        assert!((far.0 / far.1 - 2.0).abs() < 1e-9 && far.0 <= 4_800.1 && far.1 <= 4_600.1);
    }
}
