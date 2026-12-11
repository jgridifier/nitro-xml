// SPDX-License-Identifier: MIT
//! Pointer-driven move, resize and rotate of the selected pptx shapes, plus arrow-key nudge,
//! Shift+Arrow resize and Alt+Left/Right rotate.
//!
//! The drag lives in the engine so it stays ordered with the pointer events that start and end
//! it. While it runs, the painter draws the dragged shapes and the selection chrome at
//! `PptxState::live` (the shapes through a CSS preview transform, see `render::stage`); release
//! queues one `patchShapeGeometry` per moved shape, which `process_frame` applies through the
//! normal edit path (undoable, saved with the deck). A press on empty slide or desk starts a
//! marquee instead: selection state lives here, so the rubber band and the final selection do too.

use nitro_xml_pptx::editor::{align::aabb, guides::snap_move};
use nitro_xml_pptx::render::{
    constrain_to_45_degrees, handle_centers, line_box_from_end_points, line_end_points,
    rotate_about, Guide, SelectionBox, RESIZE_HANDLES,
};
use serde_json::json;

use crate::events::{MOD_ALT, MOD_CTRL, MOD_META, MOD_SHIFT};
use crate::pptx::PptxState;

/// Screen pixels of pointer travel before a press on a shape becomes a drag.
const DRAG_START_PX: f64 = 3.0;
/// Screen pixels around a handle centre that grab it.
const HANDLE_HIT_PX: f64 = 8.0;
/// Smallest width / height a resize can reach, in slide pixels.
const MIN_SIZE: f64 = 8.0;
/// Screen pixels within which a dragged shape snaps to a smart guide.
const SNAP_PX: f64 = 5.0;
/// Arrow nudge in slide pixels; Ctrl nudges by one.
/// Shift+Arrow resizes by the same step.
const NUDGE: f64 = 8.0;
/// Alt+Left / Alt+Right turn a shape by this many degrees per press.
const ROTATE_STEP: f64 = 15.0;
const SNAP_DEG: f64 = 15.0;

#[derive(Clone, Copy)]
enum Kind {
    Move,
    Resize(&'static str),
    /// One end (`start` or `end`) of a straight line moves; the other stays where it is.
    LineEnd(&'static str),
    Rotate,
    /// Rubber-band selection from a press on empty slide or desk.
    Marquee,
}

pub(crate) struct Drag {
    kind: Kind,
    /// Press point in screen pixels.
    start: (f64, f64),
    orig: Vec<SelectionBox>,
    active: bool,
    /// Pointer angle about the shape centre at press, for rotate.
    angle0: f64,
    /// Plain press on a shape inside a multi-selection: a release without a drag collapses the
    /// selection to this shape (PowerPoint), while a drag keeps moving the whole selection.
    collapse_to: Option<String>,
    /// Marquee: selection kept under the band (non-empty only with Shift / Ctrl).
    base: Vec<String>,
    /// Marquee: latest pointer position in screen pixels.
    cur: (f64, f64),
}

impl Drag {
    fn press(kind: Kind, x: f32, y: f32, orig: Vec<SelectionBox>) -> Self {
        let start = (f64::from(x), f64::from(y));
        Self {
            kind,
            start,
            orig,
            active: false,
            angle0: 0.0,
            collapse_to: None,
            base: Vec::new(),
            cur: start,
        }
    }
}

fn deg_at(b: &SelectionBox, px: f64, py: f64) -> f64 {
    (py - (b.y + b.height / 2.0))
        .atan2(px - (b.x + b.width / 2.0))
        .to_degrees()
}

impl PptxState {
    fn box_of(&mut self, id: &str) -> Option<SelectionBox> {
        let active = self.active;
        let slide = self.pres.slide(active).ok()?;
        let el = slide.elements.iter().find(|e| e.id == id)?;
        Some(SelectionBox::of(el))
    }

    /// Snap offset and guides for moving `orig` by `(dx, dy)` against the other top-level shapes.
    fn smart_snap(
        &mut self,
        orig: &[SelectionBox],
        dx: f64,
        dy: f64,
        threshold: f64,
    ) -> (f64, f64, Vec<Guide>) {
        let slide_size = self.pres.canvas_size();
        let active = self.active;
        let Ok(slide) = self.pres.slide(active) else {
            return (0.0, 0.0, Vec::new());
        };
        let others: Vec<_> = slide
            .elements
            .iter()
            .filter(|e| !orig.iter().any(|o| o.id == e.id))
            .map(|e| aabb(e.x, e.y, e.width, e.height, e.rotation.unwrap_or(0.0)))
            .collect();
        let moving = orig
            .iter()
            .map(|o| aabb(o.x + dx, o.y + dy, o.width, o.height, o.rotation))
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
        let Some(moving) = moving else {
            return (0.0, 0.0, Vec::new());
        };
        let snap = snap_move(moving, &others, slide_size, threshold);
        (snap.dx, snap.dy, snap.guides)
    }

    /// The marquee rectangle in slide pixels `(x, y, width, height)`, kept within the slide and its
    /// desk margin so the overlay never grows the scroll area.
    pub(crate) fn marquee_box(&self) -> Option<(f64, f64, f64, f64)> {
        let d = self
            .drag
            .as_ref()
            .filter(|d| d.active && matches!(d.kind, Kind::Marquee))?;
        let scale = self.effective_scale();
        let (cw, ch) = self.pres.canvas_size();
        let pad = self.margin() / scale;
        let at = |p: (f64, f64)| {
            (
                (p.0 / scale).clamp(-pad, cw + pad),
                (p.1 / scale).clamp(-pad, ch + pad),
            )
        };
        let (a, b) = (at(d.start), at(d.cur));
        Some((
            a.0.min(b.0),
            a.1.min(b.1),
            (a.0 - b.0).abs(),
            (a.1 - b.1).abs(),
        ))
    }

    /// Top-level shapes whose bounds lie entirely inside the marquee.
    fn marquee_hits(&mut self) -> Vec<String> {
        let Some((x, y, w, h)) = self.marquee_box() else {
            return Vec::new();
        };
        let active = self.active;
        let Ok(slide) = self.pres.slide(active) else {
            return Vec::new();
        };
        slide
            .elements
            .iter()
            .filter(|e| {
                let (x0, y0, x1, y1) = aabb(e.x, e.y, e.width, e.height, e.rotation.unwrap_or(0.0));
                x0 >= x && y0 >= y && x1 <= x + w && y1 <= y + h
            })
            .map(|e| e.id.clone())
            .collect()
    }

    pub(crate) fn take_pending_edits(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_edits)
    }

    pub(crate) fn cancel_drag(&mut self) -> bool {
        self.live.clear();
        self.guides.clear();
        self.drag.take().is_some()
    }

    pub(crate) fn pointer_down(&mut self, x: f32, y: f32, mods: u8) -> bool {
        self.cancel_drag();
        let scale = self.effective_scale();
        if scale <= f64::EPSILON {
            return false;
        }
        let (sx, sy) = (f64::from(x) / scale, f64::from(y) / scale);
        if self.interactive && self.selected_ids.len() == 1 {
            let id = self.selected_ids[0].clone();
            if let Some(b) = self.box_of(&id) {
                for (name, cx, cy) in handle_centers(&b, scale) {
                    if (sx - cx).hypot(sy - cy) * scale <= HANDLE_HIT_PX {
                        let kind = match name {
                            "rot" => Kind::Rotate,
                            "start" | "end" => Kind::LineEnd(name),
                            _ => Kind::Resize(name),
                        };
                        self.drag = Some(Drag {
                            angle0: deg_at(&b, sx, sy),
                            ..Drag::press(kind, x, y, vec![b])
                        });
                        return false;
                    }
                }
            }
        }
        let toggle = mods & (MOD_SHIFT | MOD_CTRL | MOD_META) != 0;
        match self.hit_id(x, y) {
            Some(id) => {
                let held = self.selected_ids.contains(&id);
                // Shift+click in the selected table extends the range of cells (the page script picks it up); it does not
                // toggle the table out of the selection as it would a shape.
                let extends_cells =
                    held && mods & MOD_SHIFT != 0
                        && mods & (MOD_CTRL | MOD_META) == 0
                        && self.pres.slide(self.active).is_ok_and(|s| {
                            s.elements.iter().any(|e| e.id == id && e.type_ == "table")
                        });
                if toggle && !extends_cells {
                    if held {
                        self.selected_ids.retain(|s| s != &id);
                    } else {
                        self.selected_ids.push(id.clone());
                    }
                } else if !held {
                    self.selected_ids = vec![id.clone()];
                }
                let collapse_to =
                    (!toggle && held && self.selected_ids.len() > 1).then(|| id.clone());
                if collapse_to.is_some() && !self.interactive {
                    self.selected_ids = vec![id.clone()];
                } else if self.interactive && self.selected_ids.contains(&id) {
                    let ids = self.selected_ids.clone();
                    let orig: Vec<SelectionBox> =
                        ids.iter().filter_map(|i| self.box_of(i)).collect();
                    self.drag = Some(Drag {
                        collapse_to,
                        ..Drag::press(Kind::Move, x, y, orig)
                    });
                }
            }
            None => {
                if !toggle {
                    self.selected_ids.clear();
                    // The editor's selection follows, or Delete / Cut would act on the shape left behind.
                    if let Some(edit) = self.edit.as_mut() {
                        edit.selection.clear();
                    }
                }
                if self.interactive {
                    self.drag = Some(Drag {
                        base: self.selected_ids.clone(),
                        ..Drag::press(Kind::Marquee, x, y, Vec::new())
                    });
                }
            }
        }
        true
    }

    pub(crate) fn pointer_move(&mut self, x: f32, y: f32, buttons: u16, mods: u8) -> bool {
        let Some(mut d) = self.drag.take() else {
            return false;
        };
        if buttons & 1 == 0 {
            // The release happened outside the surface.
            self.live.clear();
            self.guides.clear();
            return false;
        }
        let scale = self.effective_scale();
        let (mx, my) = (f64::from(x), f64::from(y));
        let (dx, dy) = (mx - d.start.0, my - d.start.1);
        if !d.active {
            if dx.hypot(dy) < DRAG_START_PX {
                self.drag = Some(d);
                return false;
            }
            d.active = true;
        }
        let shift = mods & MOD_SHIFT != 0;
        let (px, py) = (mx / scale, my / scale);
        self.guides.clear();
        d.cur = (mx, my);
        self.live = match d.kind {
            Kind::Marquee => Vec::new(),
            Kind::Move => {
                let (mut ddx, mut ddy) = (dx / scale, dy / scale);
                if shift {
                    if ddx.abs() >= ddy.abs() {
                        ddy = 0.0;
                    } else {
                        ddx = 0.0;
                    }
                }
                if mods & MOD_ALT == 0 {
                    let (sx, sy, guides) = self.smart_snap(&d.orig, ddx, ddy, SNAP_PX / scale);
                    // Shift locks an axis; snapping must not break the lock.
                    if !shift || ddx != 0.0 {
                        ddx += sx;
                    }
                    if !shift || ddy != 0.0 {
                        ddy += sy;
                    }
                    self.guides = guides;
                }
                d.orig
                    .iter()
                    .map(|o| SelectionBox {
                        x: o.x + ddx,
                        y: o.y + ddy,
                        ..o.clone()
                    })
                    .collect()
            }
            Kind::Rotate => {
                let o = &d.orig[0];
                let mut rot = o.rotation + deg_at(o, px, py) - d.angle0;
                if shift {
                    rot = (rot / SNAP_DEG).round() * SNAP_DEG;
                }
                vec![SelectionBox {
                    rotation: rot.rem_euclid(360.0),
                    ..o.clone()
                }]
            }
            Kind::Resize(name) => vec![resized(&d.orig[0], name, px, py, shift)],
            Kind::LineEnd(name) => vec![dragged_line_end(&d.orig[0], name, (px, py), shift)],
        };
        self.drag = Some(d);
        true
    }

    /// `primary` is the left button: only its release collapses a multi-selection to the clicked shape, so a
    /// right-click (and the context menu's synthetic select) keeps the selection.
    pub(crate) fn pointer_up(&mut self, primary: bool) -> bool {
        let Some(d) = self.drag.take() else {
            return false;
        };
        let live = std::mem::take(&mut self.live);
        self.guides.clear();
        if !d.active {
            if let Some(id) = d.collapse_to.filter(|_| primary) {
                self.selected_ids = vec![id];
                return true;
            }
            return false;
        }
        if matches!(d.kind, Kind::Marquee) {
            self.drag = Some(d);
            let inside = self.marquee_hits();
            let Some(d) = self.drag.take() else {
                return false;
            };
            let mut ids = d.base;
            let fresh: Vec<String> = inside.into_iter().filter(|i| !ids.contains(i)).collect();
            ids.extend(fresh);
            self.selected_ids = ids;
            return true;
        }
        for (o, l) in d.orig.iter().zip(live.iter()) {
            if let Some(spec) = geometry_spec(self.active, o, l, d.kind) {
                self.pending_edits.push(spec);
            }
        }
        true
    }

    /// Arrow keys nudge the selected shapes. `None` when nothing is selected.
    pub(crate) fn nudge(&mut self, key: &str, ctrl: bool) -> Option<Vec<String>> {
        self.nudge_by(key, ctrl, 1)
    }

    /// The edits that put each selected shape `presses` nudges from where the view has it.
    pub(crate) fn nudge_by(
        &mut self,
        key: &str,
        ctrl: bool,
        presses: usize,
    ) -> Option<Vec<String>> {
        let step = if ctrl { 1.0 } else { NUDGE } * presses as f64;
        let (dx, dy) = match key {
            "ArrowLeft" => (-step, 0.0),
            "ArrowRight" => (step, 0.0),
            "ArrowUp" => (0.0, -step),
            "ArrowDown" => (0.0, step),
            _ => return None,
        };
        let ids = self.selected_ids.clone();
        let slide = self.active;
        let specs: Vec<String> = ids
            .iter()
            .filter_map(|id| self.box_of(id))
            .filter_map(|o| {
                let l = SelectionBox {
                    x: o.x + dx,
                    y: o.y + dy,
                    ..o.clone()
                };
                geometry_spec(slide, &o, &l, Kind::Move)
            })
            .collect();
        (!specs.is_empty()).then_some(specs)
    }

    /// Shift+Arrow resizes the selected shapes: Right / Down grow, Left / Up shrink, by the nudge step per press
    /// (Ctrl: one pixel). The top-left corner stays where it is on the slide, also for a rotated shape. A shape
    /// never shrinks below `MIN_SIZE` (one already smaller keeps its size). `None` when nothing changes.
    pub(crate) fn resize_by(
        &mut self,
        key: &str,
        ctrl: bool,
        presses: usize,
    ) -> Option<Vec<String>> {
        let step = if ctrl { 1.0 } else { NUDGE } * presses as f64;
        let (dw, dh) = match key {
            "ArrowLeft" => (-step, 0.0),
            "ArrowRight" => (step, 0.0),
            "ArrowUp" => (0.0, -step),
            "ArrowDown" => (0.0, step),
            _ => return None,
        };
        let ids = self.selected_ids.clone();
        let slide = self.active;
        let grown = |old: f64, delta: f64| {
            if delta == 0.0 {
                old
            } else {
                (old + delta).max(MIN_SIZE.min(old))
            }
        };
        let specs: Vec<String> = ids
            .iter()
            .filter_map(|id| self.box_of(id))
            .filter_map(|o| {
                let (w, h) = (grown(o.width, dw), grown(o.height, dh));
                let l = if o.rotation == 0.0 {
                    SelectionBox {
                        width: w,
                        height: h,
                        ..o.clone()
                    }
                } else {
                    let (cx, cy) = (o.x + o.width / 2.0, o.y + o.height / 2.0);
                    let (ax, ay) = rotate_about(o.x, o.y, cx, cy, o.rotation);
                    let (px, py) = rotate_about(ax + w, ay + h, ax, ay, o.rotation);
                    resized(&o, "se", px, py, false)
                };
                geometry_spec(slide, &o, &l, Kind::Resize("se"))
            })
            .collect();
        (!specs.is_empty()).then_some(specs)
    }

    /// Alt+Left / Alt+Right turn the selected shapes 15 degrees counter-clockwise / clockwise per press.
    pub(crate) fn rotate_by(&mut self, key: &str, presses: usize) -> Option<Vec<String>> {
        let turn = match key {
            "ArrowLeft" => -ROTATE_STEP,
            "ArrowRight" => ROTATE_STEP,
            _ => return None,
        } * presses as f64;
        let ids = self.selected_ids.clone();
        let slide = self.active;
        let specs: Vec<String> = ids
            .iter()
            .filter_map(|id| self.box_of(id))
            .filter_map(|o| {
                let l = SelectionBox {
                    rotation: (o.rotation + turn).rem_euclid(360.0),
                    ..o.clone()
                };
                geometry_spec(slide, &o, &l, Kind::Rotate)
            })
            .collect();
        (!specs.is_empty()).then_some(specs)
    }
}

/// The line `o` with its `start` or `end` dragged to slide point `to`; the other end stays put. With
/// `constrain` the dragged end snaps to a 45-degree ray out of the fixed end (Shift, as in PowerPoint).
fn dragged_line_end(o: &SelectionBox, name: &str, to: (f64, f64), constrain: bool) -> SelectionBox {
    let (start, end) = line_end_points(o);
    let moves_start = name == "start";
    let fixed = if moves_start { end } else { start };
    let moved = if constrain {
        constrain_to_45_degrees(fixed, to)
    } else {
        to
    };
    if moves_start {
        line_box_from_end_points(&o.id, moved, fixed)
    } else {
        line_box_from_end_points(&o.id, fixed, moved)
    }
}

/// New box for dragging resize handle `name` to slide point `(px, py)`. The opposite edge
/// (or corner) stays where it is on the slide, also when the shape is rotated.
fn resized(o: &SelectionBox, name: &str, px: f64, py: f64, keep_aspect: bool) -> SelectionBox {
    let Some(&(_, fx, fy, _)) = RESIZE_HANDLES.iter().find(|h| h.0 == name) else {
        return o.clone();
    };
    let (sx, sy) = (fx * 2.0 - 1.0, fy * 2.0 - 1.0);
    let (cx, cy) = (o.x + o.width / 2.0, o.y + o.height / 2.0);
    let (ax, ay) = rotate_about(
        o.x + (0.5 - sx * 0.5) * o.width,
        o.y + (0.5 - sy * 0.5) * o.height,
        cx,
        cy,
        o.rotation,
    );
    let (lx, ly) = rotate_about(px, py, ax, ay, -o.rotation);
    let (lx, ly) = (lx - ax, ly - ay);
    let mut w = if sx != 0.0 {
        (sx * lx).max(MIN_SIZE)
    } else {
        o.width
    };
    let mut h = if sy != 0.0 {
        (sy * ly).max(MIN_SIZE)
    } else {
        o.height
    };
    if keep_aspect && sx != 0.0 && sy != 0.0 {
        let f = (w / o.width).max(h / o.height);
        w = o.width * f;
        h = o.height * f;
    }
    let (ncx, ncy) = rotate_about(ax + sx * w / 2.0, ay + sy * h / 2.0, ax, ay, o.rotation);
    SelectionBox {
        id: o.id.clone(),
        x: ncx - w / 2.0,
        y: ncy - h / 2.0,
        width: w,
        height: h,
        rotation: o.rotation,
        flip_horizontal: o.flip_horizontal,
        flip_vertical: o.flip_vertical,
        end_point_handles: o.end_point_handles,
    }
}

fn geometry_spec(slide: usize, o: &SelectionBox, l: &SelectionBox, kind: Kind) -> Option<String> {
    let mut spec = json!({
        "command": "patchShapeGeometry",
        "slideIndex": slide,
        "elementId": o.id,
    });
    let m = spec.as_object_mut()?;
    match kind {
        Kind::Move => {
            m.insert("x".into(), l.x.into());
            m.insert("y".into(), l.y.into());
        }
        Kind::Resize(_) => {
            m.insert("x".into(), l.x.into());
            m.insert("y".into(), l.y.into());
            m.insert("width".into(), l.width.into());
            m.insert("height".into(), l.height.into());
        }
        Kind::Rotate => {
            m.insert("rotation".into(), l.rotation.into());
        }
        Kind::LineEnd(_) => {
            // The frame turns upright and the flips say which corner each end sits on: one edit, one undo step.
            m.insert("x".into(), l.x.into());
            m.insert("y".into(), l.y.into());
            m.insert("width".into(), l.width.into());
            m.insert("height".into(), l.height.into());
            m.insert("rotation".into(), l.rotation.into());
            m.insert("flipH".into(), l.flip_horizontal.into());
            m.insert("flipV".into(), l.flip_vertical.into());
        }
        Kind::Marquee => return None,
    }
    (o != l).then(|| spec.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_rotated_resize_moving_the_opposite_corner() {
        // Catches: dragging a handle on a rotated shape shifting the anchored opposite edge,
        // so the shape slides across the slide while it is being resized.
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
        let (cx, cy) = (o.x + 100.0, o.y + 40.0);
        let corner = |b: &SelectionBox, fx: f64, fy: f64| {
            rotate_about(
                b.x + fx * b.width,
                b.y + fy * b.height,
                b.x + b.width / 2.0,
                b.y + b.height / 2.0,
                b.rotation,
            )
        };
        let (tx, ty) = rotate_about(cx + 160.0, cy + 90.0, cx, cy, 30.0);
        let n = resized(&o, "se", tx, ty, false);
        let (a0, a1) = (corner(&o, 0.0, 0.0), corner(&n, 0.0, 0.0));
        assert!((a0.0 - a1.0).abs() < 1e-6 && (a0.1 - a1.1).abs() < 1e-6);
        let (b1x, b1y) = corner(&n, 1.0, 1.0);
        assert!((b1x - tx).abs() < 1e-6 && (b1y - ty).abs() < 1e-6);
    }

    #[test]
    fn catches_line_end_drag_leaving_the_frame_or_flips_stale_or_taking_two_undo_steps() {
        // Catches: dragging a line's end handle past its other end saving the new frame without the flips (the
        // line comes back on the old diagonal), keeping a stale rotation, or needing more than one Ctrl+Z.
        let bytes = include_bytes!("../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut h = crate::handle::Handle::new(bytes.to_vec());
        h.open_document("slides.pptx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        let spec = r#"{"command":"insert.shape","shapeType":"line","x":100,"y":100,"width":200,"height":120}"#;
        h.pptx
            .as_mut()
            .unwrap()
            .apply_raw_edit(spec)
            .expect("insert line");
        let line_box = |h: &crate::handle::Handle| {
            let edit = h.pptx.as_ref().unwrap().edit.as_ref().unwrap();
            let el = edit.session.host.slides[0]
                .elements
                .iter()
                .find(|e| e.shape_type.as_deref() == Some("line"))
                .expect("line");
            (
                el.id.clone(),
                el.x,
                el.y,
                el.width,
                el.height,
                el.rotation,
                el.flip_horizontal,
                el.flip_vertical,
            )
        };
        let (id, ..) = line_box(&h);
        let before = h.save_document().expect("save before");
        let depth = undo_depth(&h);
        // The drag names the line as the painted deck does, which differs from the session's id for a shape
        // added this session: the commit must find it anyway.
        h.refresh_office_view().expect("repaint");
        let painted = {
            let pptx = h.pptx.as_mut().unwrap();
            let slide = pptx.pres.slide(0).expect("slide");
            let el = slide
                .elements
                .iter()
                .find(|e| e.shape_type.as_deref() == Some("line"))
                .expect("painted line");
            SelectionBox::of(el)
        };
        assert_ne!(
            painted.id, id,
            "the painted and session ids agree: nothing to translate"
        );
        assert!(
            painted.end_point_handles,
            "a painted line has no end handles"
        );
        let start = SelectionBox {
            x: 100.0,
            y: 100.0,
            width: 200.0,
            height: 120.0,
            ..painted
        };
        // The end (bottom-right) goes past the start, to the up-left: the frame is rebuilt and both flips set.
        let live = dragged_line_end(&start, "end", (40.0, 60.0), false);
        let spec = geometry_spec(0, &start, &live, Kind::LineEnd("end")).expect("moved");
        h.pptx.as_mut().unwrap().pending_edits = vec![spec];
        crate::pptx::process_frame(&mut h);
        assert!(h.geometry_error.is_none(), "commit failed");
        assert_eq!(
            line_box(&h),
            (id.clone(), 40.0, 60.0, 60.0, 40.0, 0.0, true, true)
        );
        assert_eq!(undo_depth(&h), depth + 1, "not one history step");
        let after = h.save_document().expect("save after");
        assert_ne!(after, before);
        h.shell_action("cmd", "edit.undo").expect("undo");
        assert_eq!(h.save_document().expect("undone"), before, "undo");
        assert_eq!(
            line_box(&h),
            (id.clone(), 100.0, 100.0, 200.0, 120.0, 0.0, false, false)
        );
        h.shell_action("cmd", "edit.redo").expect("redo");
        assert_eq!(h.save_document().expect("redone"), after, "redo");
    }

    #[test]
    fn catches_arrow_insert_and_arrowhead_menu_pick_losing_heads_on_save_or_needing_two_undos() {
        // Catches: the gallery's Arrow dragged onto the slide saving without its tail head; a Shape Outline > Arrows pick
        // (the id grammar the ribbon sends) not reaching the engine, taking two Ctrl+Z, or not round-tripping through a
        // save and reopen; and an undo that leaves the pick's heads in the saved file.
        // The refusal of a bad value is tested in the pptx crate: it builds a JS error, which a native test cannot.
        let bytes = include_bytes!("../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut h = crate::handle::Handle::new(bytes.to_vec());
        h.open_document("slides.pptx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        let spec = r#"{"command":"insert.shape","shapeType":"straightConnector1","x":100,"y":100,"width":200,"height":120,"flipH":true,"tailEnd":{"type":"triangle","w":"med","len":"med"}}"#;
        h.pptx
            .as_mut()
            .unwrap()
            .apply_raw_edit(spec)
            .expect("insert arrow");
        let ends = |bytes: &[u8]| {
            let mut pres = nitro_xml_pptx::Presentation::open(bytes).expect("reopen");
            let slide = pres.slide(0).expect("slide");
            let el = slide
                .elements
                .iter()
                .find(|e| e.shape_type.as_deref() == Some("straightConnector1"))
                .expect("the arrow");
            (
                el.connector_start_arrow.clone(),
                el.connector_end_arrow.clone(),
                el.flip_horizontal,
            )
        };
        let inserted = h.save_document().expect("save inserted");
        assert_eq!(ends(&inserted), (None, Some("triangle".into()), true));
        let depth = undo_depth(&h);
        h.shell_action(
            "cmd",
            "home.shape-outline=arrows:head.type=oval+tail.type=none",
        )
        .expect("arrows");
        assert_eq!(undo_depth(&h), depth + 1, "not one history step");
        let picked = h.save_document().expect("save picked");
        assert_eq!(ends(&picked), (Some("oval".into()), None, true));
        h.shell_action("cmd", "edit.undo").expect("undo");
        assert_eq!(h.save_document().expect("undone"), inserted, "undo");
    }

    /// Two shapes on slide 0, both selected, and their current boxes.
    fn two_selected() -> (crate::handle::Handle, Vec<(String, f64, f64)>) {
        let bytes = include_bytes!("../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut h = crate::handle::Handle::new(bytes.to_vec());
        h.open_document("slides.pptx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        h.shell_action("cmd", "insert.shape").expect("second shape");
        let boxes: Vec<(String, f64, f64)> = {
            let edit = h.pptx.as_ref().unwrap().edit.as_ref().unwrap();
            edit.session.host.slides[0]
                .elements
                .iter()
                .take(2)
                .map(|el| (el.id.clone(), el.x, el.y))
                .collect()
        };
        assert_eq!(boxes.len(), 2);
        h.pptx.as_mut().unwrap().selected_ids = boxes.iter().map(|b| b.0.clone()).collect();
        (h, boxes)
    }

    fn undo_depth(h: &crate::handle::Handle) -> usize {
        let edit = h.pptx.as_ref().unwrap().edit.as_ref().unwrap();
        edit.session.history.done().len()
    }

    #[test]
    fn catches_multi_shape_gesture_taking_one_undo_step_per_shape() {
        // Catches: a drag, resize, rotate or arrow nudge over several selected shapes committing
        // one history step per shape, so one Ctrl+Z moves a single shape back and leaves the
        // pair out of step (and Ctrl+Y needs as many presses).
        for kind in ["move", "resize", "rotate"] {
            let (mut h, boxes) = two_selected();
            let before = h.save_document().expect("save before");
            let depth = undo_depth(&h);
            let specs: Vec<String> = boxes
                .iter()
                .map(|(id, x, y)| {
                    let mut spec = json!({
                        "command": "patchShapeGeometry",
                        "slideIndex": 0,
                        "elementId": id,
                    });
                    let m = spec.as_object_mut().unwrap();
                    match kind {
                        "move" => {
                            m.insert("x".into(), (x + 40.0).into());
                            m.insert("y".into(), (y + 24.0).into());
                        }
                        "resize" => {
                            m.insert("width".into(), 210.0.into());
                            m.insert("height".into(), 90.0.into());
                        }
                        _ => {
                            m.insert("rotation".into(), 30.0.into());
                        }
                    }
                    spec.to_string()
                })
                .collect();
            h.pptx.as_mut().unwrap().pending_edits = specs;
            crate::pptx::process_frame(&mut h);
            assert!(h.geometry_error.is_none(), "{kind}: commit failed");
            assert_eq!(undo_depth(&h), depth + 1, "{kind}: not one history step");
            let after = h.save_document().expect("save after");
            assert_ne!(after, before, "{kind}: nothing changed");
            h.shell_action("cmd", "edit.undo").expect("undo");
            assert_eq!(h.save_document().expect("undone"), before, "{kind}: undo");
            h.shell_action("cmd", "edit.redo").expect("redo");
            assert_eq!(h.save_document().expect("redone"), after, "{kind}: redo");
        }

        let (mut h, _) = two_selected();
        let before = h.save_document().expect("save before nudge");
        let depth = undo_depth(&h);
        assert!(h
            .pptx
            .as_mut()
            .unwrap()
            .type_key("ArrowRight", false, false, false, false)
            .expect("nudge"));
        assert_eq!(undo_depth(&h), depth + 1, "nudge: not one history step");
        let after = h.save_document().expect("save after nudge");
        h.shell_action("cmd", "edit.undo").expect("undo nudge");
        assert_eq!(h.save_document().expect("undone"), before, "nudge: undo");
        h.shell_action("cmd", "edit.redo").expect("redo nudge");
        assert_eq!(h.save_document().expect("redone"), after, "nudge: redo");
    }
}
