// SPDX-License-Identifier: MIT
//! Align and Distribute for the Arrange group (#619): pure planning over shape boxes.
//!
//! Every box is measured by the axis-aligned bounds of the (possibly rotated) shape, the way
//! PowerPoint does. A plan is a per-shape offset in slide pixels; the caller applies all of them
//! inside one undo step.

use crate::render::rotate_about;
use nitro_xml_opc::small_sort::SmallSort;

/// What an Align / Distribute command does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignOp {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
    DistributeH,
    DistributeV,
}

impl AlignOp {
    pub fn from_command(id: &str) -> Option<Self> {
        Some(match id {
            "arrange.align-left" => Self::Left,
            "arrange.align-center" => Self::Center,
            "arrange.align-right" => Self::Right,
            "arrange.align-top" => Self::Top,
            "arrange.align-middle" => Self::Middle,
            "arrange.align-bottom" => Self::Bottom,
            "arrange.distribute-horizontal" => Self::DistributeH,
            "arrange.distribute-vertical" => Self::DistributeV,
            _ => return None,
        })
    }
}

/// Axis-aligned bounds `(left, top, right, bottom)` of a shape box rotated `deg` about its centre.
pub fn aabb(x: f64, y: f64, w: f64, h: f64, deg: f64) -> (f64, f64, f64, f64) {
    if deg.rem_euclid(360.0) == 0.0 {
        return (x, y, x + w, y + h);
    }
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let mut b = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (px, py) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)] {
        let (rx, ry) = rotate_about(px, py, cx, cy, deg);
        b = (b.0.min(rx), b.1.min(ry), b.2.max(rx), b.3.max(ry));
    }
    b
}

/// Bounds of one shape on the slide, keyed by element id.
pub type Bounds = (String, (f64, f64, f64, f64));

/// Offsets `(id, dx, dy)` that carry out `op`. With `to_slide` the reference is the slide
/// rectangle `(0, 0, w, h)`; otherwise the union of the selection, except that a single
/// shape always aligns to the slide (PowerPoint's rule). Distribute needs three shapes
/// between the selection's extremes, or two across the slide.
pub fn plan(
    op: AlignOp,
    boxes: &[Bounds],
    to_slide: bool,
    slide: Option<(f64, f64)>,
) -> Result<Vec<(String, f64, f64)>, String> {
    if boxes.is_empty() {
        return Err("align needs a selected shape".into());
    }
    let to_slide = to_slide || boxes.len() == 1;
    let frame = if to_slide {
        let (w, h) = slide.ok_or("slide size unknown")?;
        (0.0, 0.0, w, h)
    } else {
        boxes
            .iter()
            .fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |a, (_, b)| {
                (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
            })
    };
    let mut out = Vec::with_capacity(boxes.len());
    match op {
        AlignOp::Left
        | AlignOp::Center
        | AlignOp::Right
        | AlignOp::Top
        | AlignOp::Middle
        | AlignOp::Bottom => {
            for (id, b) in boxes {
                let (dx, dy) = match op {
                    AlignOp::Left => (frame.0 - b.0, 0.0),
                    AlignOp::Center => ((frame.0 + frame.2 - b.0 - b.2) / 2.0, 0.0),
                    AlignOp::Right => (frame.2 - b.2, 0.0),
                    AlignOp::Top => (0.0, frame.1 - b.1),
                    AlignOp::Middle => (0.0, (frame.1 + frame.3 - b.1 - b.3) / 2.0),
                    _ => (0.0, frame.3 - b.3),
                };
                out.push((id.clone(), dx, dy));
            }
        }
        AlignOp::DistributeH | AlignOp::DistributeV => {
            let horizontal = op == AlignOp::DistributeH;
            let need = if to_slide { 2 } else { 3 };
            if boxes.len() < need {
                return Err(format!("distribute needs at least {need} shapes"));
            }
            let span = |b: &(f64, f64, f64, f64)| if horizontal { (b.0, b.2) } else { (b.1, b.3) };
            let (start, end) = if horizontal {
                (frame.0, frame.2)
            } else {
                (frame.1, frame.3)
            };
            let total: f64 = boxes.iter().map(|(_, b)| span(b).1 - span(b).0).sum();
            let gap = (end - start - total) / (boxes.len() - 1) as f64;
            let mut order: Vec<&Bounds> = boxes.iter().collect();
            order.small_sort_by(|a, b| span(&a.1).0.total_cmp(&span(&b.1).0));
            let mut cursor = start;
            for (id, b) in order {
                let (s, e) = span(b);
                let d = cursor - s;
                out.push(if horizontal {
                    (id.clone(), d, 0.0)
                } else {
                    (id.clone(), 0.0, d)
                });
                cursor += e - s + gap;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(id: &str, x: f64, y: f64, w: f64, h: f64) -> Bounds {
        (id.into(), (x, y, x + w, y + h))
    }

    #[test]
    fn catches_distribute_moving_the_outer_shapes_or_unequal_gaps() {
        // Catches: Distribute shifting the two extreme shapes, or leaving unequal gaps.
        let boxes = [
            b("a", 0.0, 0.0, 10.0, 10.0),
            b("b", 20.0, 0.0, 30.0, 10.0),
            b("c", 90.0, 0.0, 10.0, 10.0),
        ];
        let p = plan(AlignOp::DistributeH, &boxes, false, None).unwrap();
        let moved: Vec<f64> = p.iter().map(|(_, dx, _)| *dx).collect();
        assert_eq!(moved, vec![0.0, 15.0, 0.0]);
    }

    #[test]
    fn catches_single_shape_aligning_to_itself() {
        // Catches: a lone selected shape aligning to its own bounds (a no-op) instead of the slide.
        let p = plan(
            AlignOp::Center,
            &[b("a", 0.0, 0.0, 100.0, 50.0)],
            false,
            Some((400.0, 300.0)),
        )
        .unwrap();
        assert_eq!(p, vec![("a".into(), 150.0, 0.0)]);
    }

    #[test]
    fn catches_rotated_shape_aligned_by_unrotated_box() {
        // Catches: a rotated shape's visible edge ending past the target because its unrotated box was used.
        let r = aabb(0.0, 0.0, 100.0, 20.0, 90.0);
        assert!((r.0 - 40.0).abs() < 1e-9 && (r.2 - 60.0).abs() < 1e-9);
    }
}
