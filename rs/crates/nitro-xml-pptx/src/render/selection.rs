// SPDX-License-Identifier: MIT
//! Top-level shape hit testing, copy text, and the selection outline (#43).

use super::connector_geometry::is_straight_line_preset;
use super::context::{PaintContext, StringIntern};
use super::dom::{create_child, position_box, set_attr, set_style};
use super::shape_autofit_resize::{is_turned, TextExtents};
use crate::presentation::Slide;
use crate::slide::DumpElement;

/// Topmost element under the slide point `(x, y)`. A straight line is hit within `line_tolerance` (slide
/// pixels, on top of half its stroke width) of its stroke, not anywhere in its frame: a diagonal line's
/// frame is mostly empty slide. A text shape is also hit where its text is painted past its frame
/// (`extents`, as PowerPoint lets overflowing text be clicked and edited where it is drawn); a shape in
/// front of that text still wins, as the last element under the point does.
pub fn hit_top_level(
    slide: &Slide,
    x: f64,
    y: f64,
    line_tolerance: f64,
    extents: &TextExtents,
) -> Option<String> {
    hit_elements(&slide.elements, x, y, line_tolerance, extents)
}

fn hit_elements(
    elements: &[DumpElement],
    x: f64,
    y: f64,
    line_tolerance: f64,
    extents: &TextExtents,
) -> Option<String> {
    let mut found = None;
    // A shape hidden in the Selection Pane can't be clicked on the slide, as in PowerPoint.
    for el in elements.iter().filter(|el| !el.hidden) {
        if element_contains(el, x, y, line_tolerance) || text_overhang_contains(el, x, y, extents) {
            found = Some(el.id.clone());
        }
    }
    found
}

/// Whether the slide point `(x, y)` is on `el`'s painted text (its measured extent, which leaves the frame when the
/// text overflows it). A turned or flipped shape has none: its extent is not in slide axes.
fn text_overhang_contains(el: &DumpElement, x: f64, y: f64, extents: &TextExtents) -> bool {
    let Some([left, top, right, bottom]) = extents.get(&el.id).filter(|_| !is_turned(el)) else {
        return false;
    };
    x >= el.x + left && x <= el.x + right && y >= el.y + top && y <= el.y + bottom
}

/// Whether the slide point `(x, y)` is on `el`: a straight line's stroke band, any other element's frame.
fn element_contains(el: &DumpElement, x: f64, y: f64, line_tolerance: f64) -> bool {
    if is_line_element(el) {
        let (start, end) = line_end_points(&SelectionBox::of(el));
        let reach = el.stroke_width_px.unwrap_or(0.0).max(0.0) / 2.0 + line_tolerance;
        return distance_to_segment((x, y), start, end) <= reach;
    }
    x >= el.x && y >= el.y && x <= el.x + el.width && y <= el.y + el.height
}

/// A top-level straight line (`line` or `straightConnector1`, as a `p:sp` or a `p:cxnSp`).
fn is_line_element(el: &DumpElement) -> bool {
    matches!(el.type_.as_str(), "shape" | "connector")
        && is_straight_line_preset(el.shape_type.as_deref())
}

/// Distance from point `p` to the segment `a`-`b` (a point when the ends coincide).
pub fn distance_to_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (abx, aby) = (b.0 - a.0, b.1 - a.1);
    let len_sq = abx * abx + aby * aby;
    let along = if len_sq <= f64::EPSILON {
        0.0
    } else {
        (((p.0 - a.0) * abx + (p.1 - a.1) * aby) / len_sq).clamp(0.0, 1.0)
    };
    (p.0 - (a.0 + along * abx)).hypot(p.1 - (a.1 + along * aby))
}

/// Slide-space `(start, end)` of a line frame. The start is the corner the head end sits on: the
/// top-left, or the opposite corner on each flipped axis, then the frame turns about its centre.
pub fn line_end_points(b: &SelectionBox) -> ((f64, f64), (f64, f64)) {
    let (cx, cy) = (b.x + b.width / 2.0, b.y + b.height / 2.0);
    let corner = |at_far_x: bool, at_far_y: bool| {
        rotate_about(
            if at_far_x { b.x + b.width } else { b.x },
            if at_far_y { b.y + b.height } else { b.y },
            cx,
            cy,
            b.rotation,
        )
    };
    (
        corner(b.flip_horizontal, b.flip_vertical),
        corner(!b.flip_horizontal, !b.flip_vertical),
    )
}

/// The frame of the line `start`-`end` (slide pixels): axis-aligned, as PowerPoint leaves a line once an end
/// moves, with the flips that put the head end on `start`.
pub fn line_box_from_end_points(id: &str, start: (f64, f64), end: (f64, f64)) -> SelectionBox {
    SelectionBox {
        id: id.to_owned(),
        x: start.0.min(end.0),
        y: start.1.min(end.1),
        width: (end.0 - start.0).abs(),
        height: (end.1 - start.1).abs(),
        rotation: 0.0,
        flip_horizontal: end.0 < start.0,
        flip_vertical: end.1 < start.1,
        end_point_handles: true,
    }
}

/// `target` pulled onto the nearest of the eight 45-degree rays out of `fixed`, at the same distance
/// (Shift while dragging a line end, as in PowerPoint).
pub fn constrain_to_45_degrees(fixed: (f64, f64), target: (f64, f64)) -> (f64, f64) {
    let (dx, dy) = (target.0 - fixed.0, target.1 - fixed.1);
    let step = std::f64::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / step).round() * step;
    let len = dx.hypot(dy);
    // cos(90 deg) is not exactly zero: round the ray's components so a vertical line is exactly vertical.
    let component = |v: f64| (v * 1e9).round() / 1e9;
    (
        fixed.0 + component(len * angle.cos()),
        fixed.1 + component(len * angle.sin()),
    )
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
    /// `a:xfrm/@flipH` / `@flipV`: which frame corner a line starts at.
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    /// A straight line: selected by its two end points, not by a box frame with eight handles and a rotate grip.
    pub end_point_handles: bool,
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
            flip_horizontal: el.flip_horizontal,
            flip_vertical: el.flip_vertical,
            end_point_handles: is_line_element(el),
        }
    }
}

/// A smart guide drawn while a shape is dragged (slide pixels). One of no length is a connection point, drawn as a dot
/// while a line end is dragged near its shape.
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
    if b.end_point_handles {
        let (start, end) = line_end_points(b);
        return vec![("start", start.0, start.1), ("end", end.0, end.1)];
    }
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
/// A multi-selection shows handles on every shape; dragging any of them resizes or rotates all the selected shapes.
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
        // A line shows its two end handles and no box; the transparent border keeps the handles' offsets.
        let outline = if b.end_point_handles {
            "transparent"
        } else {
            SELECT_COLOR
        };
        set_style(
            ctx,
            id,
            "border",
            &format!("{} {stroke} {outline}", px(1.0)),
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
            set_style(ctx, h, "pointer-events", "auto");
        };
        if b.end_point_handles {
            // The ends sit on the frame's corners before it turns: the head end on the top-left, or the
            // opposite corner on each flipped axis.
            let far = |flipped: bool, side: f64| if flipped { side } else { 0.0 };
            let (sx, sy) = (
                far(b.flip_horizontal, b.width),
                far(b.flip_vertical, b.height),
            );
            dot(ctx, "start", sx, sy, HANDLE_PX, "crosshair");
            dot(
                ctx,
                "end",
                b.width - sx,
                b.height - sy,
                HANDLE_PX,
                "crosshair",
            );
            continue;
        }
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
        if w == 0.0 && h == 0.0 {
            let size = HANDLE_PX / scale;
            position_box(ctx, id, x, y, 0.0, 0.0);
            set_attr(ctx, id, "class", "pptx-site");
            for (prop, val) in [
                ("width", format!("{size:.3}px")),
                ("height", format!("{size:.3}px")),
                ("margin", format!("{:.3}px", -size / 2.0)),
                ("border-radius", "50%".to_owned()),
                ("background", SELECT_COLOR.to_owned()),
                ("pointer-events", "none".to_owned()),
                ("z-index", "21".to_owned()),
            ] {
                set_style(ctx, id, prop, &val);
            }
            continue;
        }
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
            flip_horizontal: false,
            flip_vertical: false,
            end_point_handles: false,
        };
        let names: Vec<_> = handle_centers(&b, 1.0).iter().map(|h| h.0).collect();
        assert_eq!(names, ["nw", "ne", "se", "sw", "rot"]);
        assert_eq!(
            handle_centers(&b, 4.0).len(),
            9,
            "zoomed in, the bar is big enough"
        );
    }

    /// The first element of a fixture deck, made into a line with the given frame.
    fn line_el(
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        flip_h: bool,
        flip_v: bool,
        rot: f64,
    ) -> DumpElement {
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut pres = crate::Presentation::open(bytes.as_slice()).expect("open");
        let mut el = pres.slide(0).expect("slide").elements[0].clone();
        el.type_ = "shape".to_owned();
        el.shape_type = Some("line".to_owned());
        (el.x, el.y, el.width, el.height) = (x, y, w, h);
        el.flip_horizontal = flip_h;
        el.flip_vertical = flip_v;
        el.rotation = Some(rot);
        el.stroke_width_px = Some(2.0);
        el
    }

    #[test]
    fn catches_line_hit_anywhere_in_its_frame_instead_of_on_its_stroke() {
        // Catches: a diagonal line selected by clicking empty slide inside its frame box (the frame is mostly
        // empty), and a hairline that cannot be clicked because only the exact stroke pixels hit.
        let el = line_el(100.0, 100.0, 200.0, 120.0, false, false, 0.0);
        let tol = 4.0;
        // On the stroke, just off it within the tolerance band, and the frame's other corners.
        assert!(element_contains(&el, 200.0, 160.0, tol));
        assert!(element_contains(&el, 200.0, 163.0, tol));
        assert!(
            !element_contains(&el, 290.0, 110.0, tol),
            "top-right of the frame"
        );
        assert!(
            !element_contains(&el, 110.0, 210.0, tol),
            "bottom-left of the frame"
        );
        // A flipped line runs the other diagonal.
        let flipped = line_el(100.0, 100.0, 200.0, 120.0, true, false, 0.0);
        assert!(element_contains(&flipped, 290.0, 106.0, tol));
        assert!(!element_contains(&flipped, 110.0, 110.0, tol));
        // A horizontal line has no frame height at all.
        let flat = line_el(100.0, 100.0, 200.0, 0.0, false, false, 0.0);
        assert!(element_contains(&flat, 150.0, 102.0, tol));
        assert!(!element_contains(&flat, 150.0, 110.0, tol));
        // A turned frame turns the stroke with it: 200 x 0 about (200, 100) by 90 degrees is vertical.
        let turned = line_el(100.0, 100.0, 200.0, 0.0, false, false, 90.0);
        assert!(element_contains(&turned, 201.0, 150.0, tol));
        assert!(!element_contains(&turned, 150.0, 100.0, tol));
    }

    /// A plain element with the given id and frame, from a fixture deck.
    fn framed(id: &str, x: f64, y: f64, w: f64, h: f64) -> DumpElement {
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut pres = crate::Presentation::open(bytes.as_slice()).expect("open");
        let mut el = pres.slide(0).expect("slide").elements[0].clone();
        el.id = id.to_owned();
        el.shape_type = None;
        (el.x, el.y, el.width, el.height) = (x, y, w, h);
        (el.rotation, el.flip_horizontal, el.flip_vertical) = (None, false, false);
        el
    }

    #[test]
    fn catches_overflowing_text_hit_through_the_card_behind_it() {
        // Catches: a click on text drawn below its box's bottom edge landing on the card behind the box (the frame was
        // the whole hit area), while a shape in front of the overflow, or a point beside the text, must not be taken by
        // the text box.
        let slide = [
            framed("card", 0.0, 0.0, 300.0, 300.0),
            framed("box", 20.0, 100.0, 200.0, 100.0),
            framed("cover", 0.0, 260.0, 300.0, 40.0),
        ];
        // The box's text runs 80 px past its bottom edge (frame bottom 200, text bottom 280) and 5 px past its right.
        let mut extents = TextExtents::new();
        extents.insert("box".to_owned(), [0.0, 0.0, 205.0, 180.0]);
        let hit = |x, y, extents: &TextExtents| hit_elements(&slide, x, y, 4.0, extents);
        assert_eq!(
            hit(60.0, 230.0, &extents).as_deref(),
            Some("box"),
            "an overflowing line"
        );
        assert_eq!(
            hit(60.0, 230.0, &TextExtents::new()).as_deref(),
            Some("card"),
            "no read-back yet: the frame"
        );
        assert_eq!(
            hit(60.0, 270.0, &extents).as_deref(),
            Some("cover"),
            "the cover is in front of the text"
        );
        assert_eq!(
            hit(230.0, 230.0, &extents).as_deref(),
            Some("card"),
            "beside the text"
        );
        assert_eq!(
            hit(60.0, 150.0, &extents).as_deref(),
            Some("box"),
            "inside the frame"
        );
        // A turned box has no extent in slide axes.
        let mut turned = slide.clone();
        turned[1].rotation = Some(30.0);
        assert_eq!(
            hit_elements(&turned, 60.0, 230.0, 4.0, &extents).as_deref(),
            Some("card")
        );
    }

    #[test]
    fn catches_shift_drag_leaving_a_line_off_the_45_degree_rays() {
        // Catches: Shift while dragging a line end not snapping to 0/45/90 degrees (a near-horizontal drag
        // staying crooked), or changing the line's length when it snaps.
        let fixed = (100.0, 100.0);
        let near_flat = constrain_to_45_degrees(fixed, (300.0, 112.0));
        assert!(
            (near_flat.1 - 100.0).abs() < 1e-9,
            "horizontal: {near_flat:?}"
        );
        assert!(
            (near_flat.0 - 100.0 - 200.36).abs() < 0.01,
            "length kept: {near_flat:?}"
        );
        let near_diagonal = constrain_to_45_degrees(fixed, (190.0, 210.0));
        assert!(
            ((near_diagonal.0 - 100.0) - (near_diagonal.1 - 100.0)).abs() < 1e-6,
            "diagonal: {near_diagonal:?}"
        );
        let vertical = constrain_to_45_degrees(fixed, (97.0, 40.0));
        assert!(
            (vertical.0 - 100.0).abs() < 1e-9 && vertical.1 < 100.0,
            "{vertical:?}"
        );
    }

    #[test]
    fn catches_flipped_or_turned_line_putting_its_end_handles_on_the_wrong_corners() {
        // Catches: end handles at the frame's top-left and bottom-right whatever the flips and rotation, so a
        // flipH line shows its handles on the diagonal it does not paint on.
        let b = |fh, fv, rot| SelectionBox::of(&line_el(100.0, 100.0, 200.0, 120.0, fh, fv, rot));
        let ends = |b: &SelectionBox| {
            let (s, e) = line_end_points(b);
            ((s.0.round(), s.1.round()), (e.0.round(), e.1.round()))
        };
        assert_eq!(
            ends(&b(false, false, 0.0)),
            ((100.0, 100.0), (300.0, 220.0))
        );
        assert_eq!(ends(&b(true, false, 0.0)), ((300.0, 100.0), (100.0, 220.0)));
        assert_eq!(ends(&b(false, true, 0.0)), ((100.0, 220.0), (300.0, 100.0)));
        assert_eq!(
            ends(&b(false, false, 180.0)),
            ((300.0, 220.0), (100.0, 100.0))
        );
        // Dragging an end rebuilds the frame upright from the two ends and flips it back to match.
        let (s, e) = line_end_points(&b(true, false, 0.0));
        let rebuilt = line_box_from_end_points("x", s, e);
        assert_eq!(
            (rebuilt.x, rebuilt.y, rebuilt.width, rebuilt.height),
            (100.0, 100.0, 200.0, 120.0)
        );
        assert!(rebuilt.flip_horizontal && !rebuilt.flip_vertical);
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
            flip_horizontal: false,
            flip_vertical: false,
            end_point_handles: false,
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
