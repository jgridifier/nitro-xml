// SPDX-License-Identifier: MIT
//! Top-level shape hit testing, copy text, and the selection outline (#43).

use super::context::{PaintContext, StringIntern};
use super::dom::{create_child, position_box, set_attr, set_style};
use crate::presentation::Slide;
use crate::slide::DumpElement;

pub fn hit_top_level(slide: &Slide, x: f64, y: f64) -> Option<String> {
    let mut found = None;
    for el in &slide.elements {
        if x >= el.x && y >= el.y && x <= el.x + el.width && y <= el.y + el.height {
            found = Some(el.id.clone());
        }
    }
    found
}

pub fn top_level_ids(slide: &Slide) -> Vec<String> {
    slide.elements.iter().map(|el| el.id.clone()).collect()
}

pub fn contains_id(slide: &Slide, id: &str) -> bool {
    slide.elements.iter().any(|el| el.id == id)
}

/// Selected elements' text in paint order, joined with newlines.
pub fn copy_text(slide: &Slide, ids: &[String]) -> String {
    let mut parts = Vec::new();
    for el in &slide.elements {
        if ids.iter().any(|id| id == &el.id) {
            let text = element_text(el);
            if !text.is_empty() {
                parts.push(text);
            }
        }
    }
    parts.join("\n")
}

/// Code-point length of each run in each paragraph of element `id` (#561).
pub fn shape_paragraph_run_lens(slide: &Slide, id: &str) -> Vec<Vec<usize>> {
    let Some(el) = slide.elements.iter().find(|el| el.id == id) else {
        return Vec::new();
    };
    if let Some(paras) = &el.text_paint_paragraphs {
        return paras
            .iter()
            .map(|p| {
                p.runs
                    .iter()
                    .map(|r| {
                        if r.line_break {
                            0
                        } else if r.is_field {
                            // One code point in the flat text, whatever the cached or painted text.
                            1
                        } else {
                            r.text.chars().count()
                        }
                    })
                    .collect()
            })
            .collect();
    }
    if let Some(editor) = &el.editor_text {
        let mut out = vec![Vec::new()];
        for seg in &editor.segments {
            if seg.is_paragraph_break {
                out.push(Vec::new());
            } else {
                let len = if seg.is_line_break {
                    0
                } else if seg.field.is_some() {
                    1
                } else {
                    seg.text.chars().count()
                };
                if let Some(last) = out.last_mut() {
                    last.push(len);
                }
            }
        }
        return out;
    }
    el.text
        .as_deref()
        .unwrap_or("")
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                Vec::new()
            } else {
                vec![line.chars().count()]
            }
        })
        .collect()
}

fn element_text(el: &DumpElement) -> String {
    if let Some(text) = el.text.as_deref() {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    let mut parts = Vec::new();
    if let Some(children) = &el.children {
        for child in children {
            let text = element_text(child);
            if !text.is_empty() {
                parts.push(text);
            }
        }
    }
    parts.join("\n")
}

/// Selection box in slide pixels (`rotation` in degrees, clockwise).
#[derive(Debug, Clone, PartialEq)]
pub struct SelectionBox {
    pub id: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub rotation: f64,
}

impl SelectionBox {
    /// The painted geometry of top-level element `el`.
    pub fn of(el: &DumpElement) -> Self {
        Self {
            id: el.id.clone(),
            x: el.x,
            y: el.y,
            width: el.width,
            height: el.height,
            rotation: el.rotation.unwrap_or(0.0),
        }
    }
}

/// A smart guide drawn while a shape is dragged (slide pixels).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Guide {
    /// An equal-gap marker (line with end ticks) rather than an alignment line.
    pub gap: bool,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

/// Screen-pixel size of a resize handle, of the circular-arrow rotate grip, and the distance from the
/// top edge to the grip's centre. The grab area is wider than the dot: see `HANDLE_HIT_PX` in the host.
pub const HANDLE_PX: f64 = 8.0;
pub const ROTATE_PX: f64 = 16.0;
pub const ROTATE_STEM_PX: f64 = 20.0;
/// A shape smaller than this on screen (either side) keeps only its corner handles and the rotate grip.
pub const SMALL_SHAPE_PX: f64 = 12.0;

/// Resize handles: name, fraction across the box, fraction down the box, CSS cursor.
pub const RESIZE_HANDLES: [(&str, f64, f64, &str); 8] = [
    ("nw", 0.0, 0.0, "nwse-resize"),
    ("n", 0.5, 0.0, "ns-resize"),
    ("ne", 1.0, 0.0, "nesw-resize"),
    ("e", 1.0, 0.5, "ew-resize"),
    ("se", 1.0, 1.0, "nwse-resize"),
    ("s", 0.5, 1.0, "ns-resize"),
    ("sw", 0.0, 1.0, "nesw-resize"),
    ("w", 0.0, 0.5, "ew-resize"),
];

/// Rotate a slide point about `(cx, cy)` by `deg` degrees clockwise (y grows down).
pub fn rotate_about(px: f64, py: f64, cx: f64, cy: f64, deg: f64) -> (f64, f64) {
    let (s, c) = deg.to_radians().sin_cos();
    let (dx, dy) = (px - cx, py - cy);
    (cx + dx * c - dy * s, cy + dx * s + dy * c)
}

/// Slide-space centres of the visible resize handles and the rotate handle (`"rot"`).
pub fn handle_centers(b: &SelectionBox, scale: f64) -> Vec<(&'static str, f64, f64)> {
    let (cx, cy) = (b.x + b.width / 2.0, b.y + b.height / 2.0);
    let mut out = Vec::with_capacity(9);
    let small = b.width.min(b.height) * scale < SMALL_SHAPE_PX;
    for (name, fx, fy, _) in RESIZE_HANDLES {
        // Side handles of a tiny shape would sit on top of its corners: neither drawn nor grabbable.
        if small && (fx == 0.5 || fy == 0.5) {
            continue;
        }
        let (x, y) = rotate_about(b.x + fx * b.width, b.y + fy * b.height, cx, cy, b.rotation);
        out.push((name, x, y));
    }
    let stem = ROTATE_STEM_PX / scale.max(f64::EPSILON);
    let (x, y) = rotate_about(cx, b.y - stem, cx, cy, b.rotation);
    out.push(("rot", x, y));
    out
}

/// Overlay colours are chrome tokens set by the theme; the fallbacks are the light theme's.
const SELECT_COLOR: &str = "var(--nx-canvas-select,#0f6cbd)";
const HANDLE_FILL: &str = "var(--nx-canvas-handle-fill,#fff)";
const HANDLE_BORDER: &str = "var(--nx-canvas-handle-border,#8a8a8a)";

/// How the selection outline is drawn.
#[derive(Debug, Clone, Copy, Default)]
pub struct Chrome {
    /// Draw resize / rotate handles (editable decks only).
    pub handles: bool,
    /// The selected shape's text is being edited (dashed outline).
    pub text_edit: bool,
    /// Mark empty placeholders with their prompt (editor overlay only).
    pub prompts: bool,
}

/// Outline every selected top-level shape. With `handles` and a single selection the box also
/// carries eight resize handles and a rotate handle (`data-handle`), sized in screen pixels.
/// `text_edit` (one shape selected, its text being edited) draws the outline dashed with
/// `data-mode=edit`, PowerPoint's text-edit border; otherwise it is solid with `data-mode=select`.
/// A multi-selection shows handles on every shape (the press-through ones do not take the pointer).
/// `live` overrides a shape's geometry while it is being dragged. Everything is a child of the
/// overlay `layer`, a sibling of the slide, so the slide's `overflow: hidden` never clips it.
pub fn paint<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    layer: u32,
    slide: &Slide,
    selected: &[String],
    live: &[SelectionBox],
    handles: bool,
    text_edit: bool,
) {
    if selected.is_empty() {
        return;
    }
    let scale = ctx.scale.max(f64::EPSILON);
    let px = |n: f64| format!("{:.3}px", n / scale);
    for el in &slide.elements {
        if !selected.iter().any(|id| id == &el.id) {
            continue;
        }
        let b = live
            .iter()
            .find(|l| l.id == el.id)
            .cloned()
            .unwrap_or_else(|| SelectionBox::of(el));
        let id = create_child(ctx, layer, "div");
        position_box(ctx, id, b.x, b.y, b.width, b.height);
        set_attr(ctx, id, "class", "pptx-sel");
        // The shape this outline marks: the loader moves both ahead of the engine's repaint (nudge preview).
        set_attr(ctx, id, "data-for", &el.id);
        // One screen pixel in the select colour, no halo. The border width and `--px` follow the zoom so the
        // line stays one device pixel; the colours are tokens (`--nx-canvas-*`) with light-theme fallbacks.
        set_style(ctx, id, "--px", &px(1.0));
        let editing = text_edit && selected.len() == 1;
        set_attr(
            ctx,
            id,
            "data-mode",
            if editing { "edit" } else { "select" },
        );
        let stroke = if editing { "dashed" } else { "solid" };
        set_style(
            ctx,
            id,
            "border",
            &format!("{} {stroke} {SELECT_COLOR}", px(1.0)),
        );
        set_style(ctx, id, "background", "transparent");
        set_style(ctx, id, "pointer-events", "none");
        set_style(ctx, id, "z-index", "20");
        if b.rotation.abs() > f64::EPSILON {
            set_style(ctx, id, "transform", &format!("rotate({}deg)", b.rotation));
        }
        if !handles {
            continue;
        }
        // Only a lone selection resizes and rotates from its handles; with several, they just mark each shape.
        let live_handles = selected.len() == 1;
        // Children are placed from the padding box, which sits one border inside the outline.
        let inset = 1.0 / scale;
        let dot = move |ctx: &mut PaintContext<'_, I>,
                        name: &str,
                        cx: f64,
                        cy: f64,
                        size: f64,
                        cursor: &str| {
            let hs = size / scale;
            let h = create_child(ctx, id, "div");
            set_attr(ctx, h, "data-handle", name);
            set_attr(ctx, h, "class", "pptx-handle");
            set_style(ctx, h, "position", "absolute");
            set_style(ctx, h, "box-sizing", "border-box");
            set_style(ctx, h, "left", &format!("{:.3}px", cx - inset - hs / 2.0));
            set_style(ctx, h, "top", &format!("{:.3}px", cy - inset - hs / 2.0));
            set_style(ctx, h, "width", &format!("{hs:.3}px"));
            set_style(ctx, h, "height", &format!("{hs:.3}px"));
            set_style(ctx, h, "background", HANDLE_FILL);
            set_style(
                ctx,
                h,
                "border",
                &format!("{} solid {HANDLE_BORDER}", px(1.0)),
            );
            set_style(ctx, h, "border-radius", "50%");
            set_style(
                ctx,
                h,
                "box-shadow",
                &format!("0 {} {} rgba(0,0,0,.28)", px(0.5), px(1.5)),
            );
            set_style(ctx, h, "cursor", cursor);
            set_style(
                ctx,
                h,
                "pointer-events",
                if live_handles { "auto" } else { "none" },
            );
        };
        let visible = handle_centers(&b, scale);
        for (name, fx, fy, cursor) in RESIZE_HANDLES {
            if visible.iter().any(|(n, _, _)| *n == name) {
                dot(ctx, name, fx * b.width, fy * b.height, HANDLE_PX, cursor);
            }
        }
        let stem = ROTATE_STEM_PX / scale;
        dot(ctx, "rot", b.width / 2.0, -stem, ROTATE_PX, "grab");
    }
}

/// Rubber-band rectangle (slide pixels) of a marquee drag, 1 screen pixel wide with a light fill.
pub fn paint_marquee<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    layer: u32,
    (x, y, w, h): (f64, f64, f64, f64),
) {
    let scale = ctx.scale.max(f64::EPSILON);
    let id = create_child(ctx, layer, "div");
    set_attr(ctx, id, "class", "pptx-marquee");
    set_style(ctx, id, "position", "absolute");
    set_style(ctx, id, "box-sizing", "border-box");
    set_style(ctx, id, "left", &format!("{x:.3}px"));
    set_style(ctx, id, "top", &format!("{y:.3}px"));
    set_style(ctx, id, "width", &format!("{w:.3}px"));
    set_style(ctx, id, "height", &format!("{h:.3}px"));
    set_style(
        ctx,
        id,
        "border",
        &format!("{:.3}px solid {SELECT_COLOR}", 1.0 / scale),
    );
    set_style(
        ctx,
        id,
        "background",
        &format!("color-mix(in srgb,{SELECT_COLOR} 12%,transparent)"),
    );
    set_style(ctx, id, "pointer-events", "none");
}

/// CSS matrix (slide pixels, origin top-left) that carries a shape painted at `o` onto the geometry
/// `l` of a drag in progress: translate for a move, scale about the fixed edge for a resize, turn
/// about the centre for a rotate. `None` when the geometry did not change.
pub fn preview_transform(o: &SelectionBox, l: &SelectionBox) -> Option<String> {
    // Shapes are painted at whole slide pixels (`position_box`), so the preview maps those boxes: the
    // commit then lands on the very pixels the preview ended on.
    let snap = |b: &SelectionBox| (b.x.round(), b.y.round(), b.width.round(), b.height.round());
    let ((ox, oy, ow, oh), (lx, ly, lw, lh)) = (snap(o), snap(l));
    if (ox, oy, ow, oh, o.rotation) == (lx, ly, lw, lh, l.rotation) {
        return None;
    }
    // A zero-width line or connector cannot be scaled; it keeps its size until the commit.
    let ratio = |new: f64, old: f64| if old > 1e-9 { new / old } else { 1.0 };
    let (sx, sy) = (ratio(lw, ow), ratio(lh, oh));
    let (s0, c0) = (-o.rotation).to_radians().sin_cos();
    let (s1, c1) = l.rotation.to_radians().sin_cos();
    // A = R(new) * S * R(-old); a point p maps to c_new + A (p - c_old).
    let (m00, m01) = (sx * c0, -sx * s0);
    let (m10, m11) = (sy * s0, sy * c0);
    let (a, c) = (c1 * m00 - s1 * m10, c1 * m01 - s1 * m11);
    let (b, d) = (s1 * m00 + c1 * m10, s1 * m01 + c1 * m11);
    let (cox, coy) = (ox + ow / 2.0, oy + oh / 2.0);
    let (cnx, cny) = (lx + lw / 2.0, ly + lh / 2.0);
    let (e, f) = (cnx - (a * cox + c * coy), cny - (b * cox + d * coy));
    Some(format!("matrix({a:.6},{b:.6},{c:.6},{d:.6},{e:.3},{f:.3})"))
}

const GUIDE_COLOR: &str = "var(--nx-canvas-guide,#d13438)";
/// Length of an equal-gap marker's end ticks, in screen pixels.
const GAP_TICK_PX: f64 = 8.0;

/// Dashed alignment lines and equal-gap markers for the drag in progress. They sit above the
/// shapes, ignore the pointer, and stay one screen pixel wide at any zoom.
pub fn paint_guides<I: StringIntern>(ctx: &mut PaintContext<'_, I>, layer: u32, guides: &[Guide]) {
    let scale = ctx.scale.max(f64::EPSILON);
    let line = 1.0 / scale;
    for g in guides {
        let (x, y) = (g.x1.min(g.x2), g.y1.min(g.y2));
        let (w, h) = ((g.x2 - g.x1).abs(), (g.y2 - g.y1).abs());
        let vertical = w < h;
        let id = create_child(ctx, layer, "div");
        let (bx, by, bw, bh) = if vertical {
            (x - line / 2.0, y, line, h)
        } else {
            (x, y - line / 2.0, w, line)
        };
        position_box(ctx, id, bx, by, bw, bh);
        set_attr(
            ctx,
            id,
            "class",
            if g.gap { "pptx-gap" } else { "pptx-guide" },
        );
        set_style(ctx, id, "pointer-events", "none");
        set_style(ctx, id, "z-index", "21");
        if !g.gap {
            let side = if vertical {
                "border-left"
            } else {
                "border-top"
            };
            set_style(ctx, id, "box-sizing", "border-box");
            set_style(ctx, id, side, &format!("{line:.3}px dashed {GUIDE_COLOR}"));
            continue;
        }
        set_style(ctx, id, "background", GUIDE_COLOR);
        let tick = GAP_TICK_PX / scale;
        for end in [0.0, if vertical { h } else { w }] {
            let t = create_child(ctx, id, "div");
            set_style(ctx, t, "position", "absolute");
            set_style(ctx, t, "background", GUIDE_COLOR);
            let (l, tp, tw, th) = if vertical {
                (line / 2.0 - tick / 2.0, end - line / 2.0, tick, line)
            } else {
                (end - line / 2.0, line / 2.0 - tick / 2.0, line, tick)
            };
            set_style(ctx, t, "left", &format!("{l:.3}px"));
            set_style(ctx, t, "top", &format!("{tp:.3}px"));
            set_style(ctx, t, "width", &format!("{tw:.3}px"));
            set_style(ctx, t, "height", &format!("{th:.3}px"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_side_handles_grabbable_on_a_tiny_shape() {
        // Catches: invisible side handles of a 5 px bar still winning the pointer over its corners.
        let b = SelectionBox {
            id: "a".into(),
            x: 10.0,
            y: 10.0,
            width: 140.0,
            height: 5.0,
            rotation: 0.0,
        };
        let names: Vec<_> = handle_centers(&b, 1.0).iter().map(|h| h.0).collect();
        assert_eq!(names, ["nw", "ne", "se", "sw", "rot"]);
        assert_eq!(
            handle_centers(&b, 4.0).len(),
            9,
            "zoomed in, the bar is big enough"
        );
    }

    #[test]
    fn catches_resize_preview_that_moves_the_anchor_corner_of_a_rotated_shape() {
        // Catches: the preview matrix of a rotated shape that is resized scaling about the wrong
        // origin, so the shape slides while dragging and jumps back when the commit lands.
        let o = SelectionBox {
            id: "a".into(),
            x: 100.0,
            y: 50.0,
            width: 200.0,
            height: 80.0,
            rotation: 30.0,
        };
        // The nw corner stays put on the slide; the box grows to 300 x 120 from there.
        let corner = |b: &SelectionBox, fx: f64, fy: f64| {
            rotate_about(
                b.x + fx * b.width,
                b.y + fy * b.height,
                b.x + b.width / 2.0,
                b.y + b.height / 2.0,
                b.rotation,
            )
        };
        let (ax, ay) = corner(&o, 0.0, 0.0);
        let (ncx, ncy) = rotate_about(ax + 150.0, ay + 60.0, ax, ay, 30.0);
        let l = SelectionBox {
            x: ncx - 150.0,
            y: ncy - 60.0,
            width: 300.0,
            height: 120.0,
            ..o.clone()
        };
        let m = preview_transform(&o, &l).expect("geometry changed");
        let v: Vec<f64> = m
            .trim_start_matches("matrix(")
            .trim_end_matches(')')
            .split(',')
            .map(|n| n.parse().unwrap())
            .collect();
        let apply = |(x, y): (f64, f64)| (v[0] * x + v[2] * y + v[4], v[1] * x + v[3] * y + v[5]);
        for (fx, fy) in [(0.0, 0.0), (1.0, 1.0), (1.0, 0.0)] {
            let (px, py) = apply(corner(&o, fx, fy));
            let (qx, qy) = corner(&l, fx, fy);
            // Whole-pixel rounding of the painted boxes and the 3-decimal matrix bound the error.
            assert!((px - qx).abs() < 2.0 && (py - qy).abs() < 2.0, "{fx},{fy}");
        }
    }
}
