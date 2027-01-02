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

use nitro_xml_pptx::edit::connect::{aim, preview, targets, Frame};
use nitro_xml_pptx::edit::host::EditableElement;
use nitro_xml_pptx::editor::{
    align::aabb,
    guides::{resize_guides, snap_move, snap_resize, Edge},
};
use nitro_xml_pptx::render::{
    constrain_to_45_degrees, handle_centers, line_box_from_end_points, line_end_points,
    rotate_about, Guide, SelectionBox, RESIZE_HANDLES,
};
use serde_json::json;

use crate::events::{MOD_ALT, MOD_CTRL, MOD_MAC, MOD_META, MOD_SHIFT};
use crate::pptx::PptxState;

/// Screen pixels of pointer travel before a press on a shape becomes a drag.
const DRAG_START_PX: f64 = 3.0;
/// Screen pixels around a handle centre that grab it.
const HANDLE_HIT_PX: f64 = 8.0;
/// Smallest width / height a resize can reach, in slide pixels.
const MIN_SIZE: f64 = 8.0;
/// Screen pixels within which a dragged shape snaps to a smart guide.
const SNAP_PX: f64 = 5.0;
/// Screen pixels within which a dragged line end jumps to a shape's connection point.
const SITE_PX: f64 = 10.0;
/// Arrow nudge in slide pixels; Ctrl nudges by one.
/// Shift+Arrow resizes by the same step.
const NUDGE: f64 = 8.0;
/// Alt+Left / Alt+Right turn a shape by this many degrees per press.
const ROTATE_STEP: f64 = 15.0;
const SNAP_DEG: f64 = 15.0;

/// Ctrl, and Option on a Mac: a move drag leaves a copy behind, a resize drag works from the centre.
fn copy_modifier(mods: u8) -> bool {
    mods & MOD_CTRL != 0 || (mods & MOD_MAC != 0 && mods & MOD_ALT != 0)
}

/// Alt switches smart guides and edge snapping off; on a Mac that key is Option, which is the copy key there, so
/// Command does it instead.
fn snapping_off(mods: u8) -> bool {
    if mods & MOD_MAC != 0 {
        mods & MOD_META != 0
    } else {
        mods & MOD_ALT != 0
    }
}

/// Whether `spec` is the one a finished Ctrl+drag queues (`duplicateShapesAt`, see `pptx_edit`). Anything else, a spec
/// that is not JSON included, goes the geometry route, which refuses it with its own message.
pub(crate) fn is_duplicate_spec(spec: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(spec)
        .is_ok_and(|v| v.get("command").and_then(|c| c.as_str()) == Some("duplicateShapesAt"))
}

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
    /// For each of `orig`: its aspect ratio is locked (a picture, or `noChangeAspect`), so a resize keeps proportion
    /// unless Shift is held.
    locked: Vec<bool>,
    /// Which of `orig` the handle belongs to: the shape the pointer drives, the others follow by the same change.
    grab: usize,
    active: bool,
    /// Pointer angle about the grabbed shape's centre at press, for rotate.
    angle0: f64,
    /// Plain press on a shape inside a multi-selection: a release without a drag collapses the
    /// selection to this shape (PowerPoint), while a drag keeps moving the whole selection.
    collapse_to: Option<String>,
    /// Ctrl+press on a shape that was already selected: a release without a drag takes it out of the selection (a drag
    /// must keep it, to copy or move it).
    release_toggle: Option<String>,
    /// A move drag whose Ctrl (Option on a Mac) is down: the shapes at `live` are copies, the originals stay put.
    copying: bool,
    /// The dragged line end is on a connection point: the release attaches it there.
    on_site: bool,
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
            locked: vec![false; orig.len()],
            grab: 0,
            orig,
            active: false,
            angle0: 0.0,
            collapse_to: None,
            release_toggle: None,
            copying: false,
            on_site: false,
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

    /// The box of shape `id` and whether its aspect ratio is locked: what its locks say, and a picture that says
    /// nothing is locked.
    fn box_and_lock(&mut self, id: &str) -> Option<(SelectionBox, bool)> {
        let active = self.active;
        let slide = self.pres.slide(active).ok()?;
        let el = slide.elements.iter().find(|e| e.id == id)?;
        let locked = el.lock_aspect.unwrap_or(el.type_ == "picture");
        Some((SelectionBox::of(el), locked))
    }

    /// Whether the drag in progress shows copies (a move with Ctrl, or Option on a Mac, down).
    pub(crate) fn copying(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.active && d.copying)
    }

    /// Bounds of the top-level shapes the drag does not hold: what its edges snap to.
    fn snap_targets(&mut self, held: &[SelectionBox]) -> Vec<(f64, f64, f64, f64)> {
        let active = self.active;
        let Ok(slide) = self.pres.slide(active) else {
            return Vec::new();
        };
        slide
            .elements
            .iter()
            .filter(|e| !held.iter().any(|o| o.id == e.id))
            .map(|e| aabb(e.x, e.y, e.width, e.height, e.rotation.unwrap_or(0.0)))
            .collect()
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
        let others = self.snap_targets(orig);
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

    /// The connection point the line end at `at` (slide pixels) jumps to, with the points of the shape it is over drawn.
    fn aim_line_end(&mut self, at: (f64, f64), reach: f64) -> Option<(f64, f64)> {
        let active = self.active;
        let shapes = targets(self.pres.slide(active).ok()?.own_elements());
        let (points, hit) = aim(&shapes, at, reach);
        self.guides = points
            .iter()
            .map(|&(x, y)| Guide {
                gap: false,
                x1: x,
                y1: y,
                x2: x,
                y2: y,
            })
            .collect();
        hit
    }

    /// Where the lines attached to the shapes being dragged are, for the preview: they go along.
    fn attached_lines(&mut self) -> Vec<SelectionBox> {
        let slide = self.active;
        let any = self
            .edit
            .as_ref()
            .and_then(|e| e.session.host.slides.get(slide))
            .is_some_and(|s| {
                let attached = |e: &EditableElement| e.glue.iter().any(Option::is_some);
                s.elements.iter().any(attached)
            });
        if !any {
            return Vec::new();
        }
        let boxes = self.live.clone();
        let moved: Vec<(String, Frame)> = boxes
            .iter()
            .map(|b| {
                let frame = Frame {
                    x: b.x,
                    y: b.y,
                    width: b.width,
                    height: b.height,
                    rotation: b.rotation,
                    flip_h: b.flip_horizontal,
                    flip_v: b.flip_vertical,
                };
                (self.host_shape_id(slide, &b.id), frame)
            })
            .collect();
        let lines = self
            .edit
            .as_ref()
            .map(|e| preview(&e.session.host.slides[slide], &moved))
            .unwrap_or_default();
        lines
            .into_iter()
            .map(|(id, f)| SelectionBox {
                id: self.painted_shape_id(slide, &id),
                x: f.x,
                y: f.y,
                width: f.width,
                height: f.height,
                rotation: f.rotation,
                flip_horizontal: f.flip_h,
                flip_vertical: f.flip_v,
                // Repainted at this box: a stretched preview can't turn a line.
                end_point_handles: true,
            })
            .collect()
    }

    /// How far the pointer at `at` (slide pixels) moves so that the edges handle `name` drags land on another shape's
    /// edge or centre or on the slide's edges or centre, and the guides to draw once they have. Only the grabbed shape's
    /// edges snap (the others follow by the same change), and only while it is upright: the edges of a turned shape
    /// are not on the slide's axes.
    fn snap_resize_pointer(
        &mut self,
        d: &Drag,
        name: &str,
        at: (f64, f64),
        centre: bool,
        shift: bool,
        threshold: f64,
    ) -> (f64, f64, Vec<Guide>) {
        let none = (0.0, 0.0, Vec::new());
        let turn = d.orig[d.grab].rotation.rem_euclid(360.0);
        if turn.min(360.0 - turn) > 1e-9 {
            return none;
        }
        let Some(&(_, fx, fy, _)) = RESIZE_HANDLES.iter().find(|h| h.0 == name) else {
            return none;
        };
        let edge = |f: f64| match f {
            f if f < 0.25 => Some(Edge::Low),
            f if f > 0.75 => Some(Edge::High),
            _ => None,
        };
        let (ex, ey) = (edge(fx), edge(fy));
        let slide = self.pres.canvas_size();
        let others = self.snap_targets(&d.orig);
        let rect = |b: &SelectionBox| (b.x, b.y, b.x + b.width, b.y + b.height);
        let raw = resized_all(&d.orig, &d.locked, d.grab, name, at, centre, shift);
        let (dx, dy) = snap_resize(rect(&raw[d.grab]), ex, ey, &others, slide, threshold);
        let snapped = resized_all(
            &d.orig,
            &d.locked,
            d.grab,
            name,
            (at.0 + dx, at.1 + dy),
            centre,
            shift,
        );
        let guides = resize_guides(rect(&snapped[d.grab]), ex, ey, &others, slide);
        (dx, dy, guides)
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
        // Every selected shape shows its handles; the one nearest the press takes it, and resizing or turning it does the
        // same to all the selected shapes.
        if self.interactive && !self.selected_ids.is_empty() {
            let ids = self.selected_ids.clone();
            let shapes: Vec<(SelectionBox, bool)> =
                ids.iter().filter_map(|i| self.box_and_lock(i)).collect();
            let mut nearest: Option<(f64, usize, &'static str)> = None;
            for (at, (b, _)) in shapes.iter().enumerate() {
                for (name, cx, cy) in handle_centers(b, scale) {
                    let away = (sx - cx).hypot(sy - cy) * scale;
                    if away <= HANDLE_HIT_PX && nearest.is_none_or(|(best, ..)| away < best) {
                        nearest = Some((away, at, name));
                    }
                }
            }
            if let Some((_, at, name)) = nearest {
                let kind = match name {
                    "rot" => Kind::Rotate,
                    "start" | "end" => Kind::LineEnd(name),
                    _ => Kind::Resize(name),
                };
                let angle0 = deg_at(&shapes[at].0, sx, sy);
                // A line's end moves alone; every other handle takes the whole selection.
                let (orig, locked, grab): (Vec<_>, Vec<_>, usize) =
                    if matches!(kind, Kind::LineEnd(_)) {
                        let (b, l) = shapes[at].clone();
                        (vec![b], vec![l], 0)
                    } else {
                        let (b, l): (Vec<_>, Vec<_>) = shapes.into_iter().unzip();
                        (b, l, at)
                    };
                self.drag = Some(Drag {
                    angle0,
                    locked,
                    grab,
                    ..Drag::press(kind, x, y, orig)
                });
                return false;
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
                // Ctrl+press on a selected shape may be the start of a copy drag, which needs the shape to stay selected:
                // the click that takes it out of the selection waits for the release.
                let defer_toggle = self.interactive
                    && held
                    && !extends_cells
                    && copy_modifier(mods)
                    && mods & MOD_SHIFT == 0;
                let mut release_toggle = None;
                if toggle && !extends_cells {
                    if defer_toggle {
                        release_toggle = Some(id.clone());
                    } else if held {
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
                        release_toggle,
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
                d.copying = copy_modifier(mods);
                if !snapping_off(mods) {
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
            Kind::Rotate => rotated_all(
                &d.orig,
                d.grab,
                deg_at(&d.orig[d.grab], px, py) - d.angle0,
                shift,
            ),
            Kind::Resize(name) => {
                let centre = copy_modifier(mods);
                let (mut qx, mut qy) = (px, py);
                if !snapping_off(mods) {
                    let (sx, sy, guides) = self.snap_resize_pointer(
                        &d,
                        name,
                        (px, py),
                        centre,
                        shift,
                        SNAP_PX / scale,
                    );
                    (qx, qy) = (px + sx, py + sy);
                    self.guides = guides;
                }
                resized_all(&d.orig, &d.locked, d.grab, name, (qx, qy), centre, shift)
            }
            Kind::LineEnd(name) => {
                let site = if snapping_off(mods) {
                    None
                } else {
                    self.aim_line_end((px, py), SITE_PX / scale)
                };
                d.on_site = site.is_some();
                let to = site.unwrap_or((px, py));
                vec![dragged_line_end(&d.orig[0], name, to, shift && !d.on_site)]
            }
        };
        if matches!(d.kind, Kind::Move | Kind::Resize(_) | Kind::Rotate) && !d.copying {
            let lines = self.attached_lines();
            self.live.extend(lines);
        }
        self.drag = Some(d);
        true
    }

    /// `primary` is the left button: only its release collapses a multi-selection to the clicked shape, so a
    /// right-click (and the context menu's synthetic select) keeps the selection.
    pub(crate) fn pointer_up(&mut self, primary: bool, mods: u8) -> bool {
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
            if let Some(id) = d.release_toggle.filter(|_| primary) {
                self.selected_ids.retain(|s| s != &id);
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
        // Ctrl still down at the release: the live boxes are where the copies go, and the originals stay.
        if matches!(d.kind, Kind::Move) && copy_modifier(mods) && primary {
            self.pending_edits
                .push(duplicate_spec(self.active, &d.orig, &live));
            return true;
        }
        // `live` ends with the lines attached to these shapes, which the edit takes along itself.
        for (o, l) in d.orig.iter().zip(live.iter()) {
            if let Some(mut spec) = geometry_spec(self.active, o, l, d.kind) {
                if let (Kind::LineEnd(name), true) = (d.kind, d.on_site) {
                    spec.insert_str(1, &format!("\"attach\":\"{name}\","));
                }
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

/// Which way handle `name` faces `(sx, sy)` (each -1, 0 or 1), and the width and height the pointer at slide point
/// `(px, py)` asks of `o`. The side the handle does not move keeps its size. From the centre (`centre`, Ctrl) the
/// pointer is measured from the middle of `o`, so the two sides grow together and the size is twice the distance.
fn pointer_size(
    o: &SelectionBox,
    name: &str,
    px: f64,
    py: f64,
    centre: bool,
) -> Option<(f64, f64, f64, f64)> {
    let &(_, fx, fy, _) = RESIZE_HANDLES.iter().find(|h| h.0 == name)?;
    let (sx, sy) = (fx * 2.0 - 1.0, fy * 2.0 - 1.0);
    let (ax, ay) = if centre {
        (o.x + o.width / 2.0, o.y + o.height / 2.0)
    } else {
        anchor_of(o, sx, sy)
    };
    let (lx, ly) = rotate_about(px, py, ax, ay, -o.rotation);
    let (lx, ly) = (lx - ax, ly - ay);
    let reach = if centre { 2.0 } else { 1.0 };
    let w = if sx != 0.0 {
        (sx * lx * reach).max(MIN_SIZE)
    } else {
        o.width
    };
    let h = if sy != 0.0 {
        (sy * ly * reach).max(MIN_SIZE)
    } else {
        o.height
    };
    Some((sx, sy, w, h))
}

/// The slide point of the edge (or corner) opposite a handle facing `(sx, sy)`: the one a resize leaves where it is.
fn anchor_of(o: &SelectionBox, sx: f64, sy: f64) -> (f64, f64) {
    let (cx, cy) = (o.x + o.width / 2.0, o.y + o.height / 2.0);
    rotate_about(
        o.x + (0.5 - sx * 0.5) * o.width,
        o.y + (0.5 - sy * 0.5) * o.height,
        cx,
        cy,
        o.rotation,
    )
}

/// `w` by `h` brought to the proportions of `o`: a corner takes the larger of the two factors, a side its own.
fn in_proportion(o: &SelectionBox, w: f64, h: f64, sx: f64, sy: f64) -> (f64, f64) {
    if o.width <= 0.0 || o.height <= 0.0 {
        return (w, h);
    }
    let f = if sx != 0.0 && sy != 0.0 {
        (w / o.width).max(h / o.height)
    } else if sx != 0.0 {
        w / o.width
    } else {
        h / o.height
    };
    (o.width * f, o.height * f)
}

/// New box for dragging resize handle `name` to slide point `(px, py)`. The opposite edge
/// (or corner) stays where it is on the slide, also when the shape is rotated.
fn resized(o: &SelectionBox, name: &str, px: f64, py: f64, keep_aspect: bool) -> SelectionBox {
    let Some((sx, sy, mut w, mut h)) = pointer_size(o, name, px, py, false) else {
        return o.clone();
    };
    if keep_aspect && sx != 0.0 && sy != 0.0 {
        (w, h) = in_proportion(o, w, h, sx, sy);
    }
    placed(o, sx, sy, w, h, false)
}

/// Every selected shape resized by the change the pointer makes to the grabbed one (`orig[grab]`): each grows or
/// shrinks by the same width and height, about its own anchor (its edge or corner opposite the handle). A locked
/// shape keeps its proportions, and Shift unlocks it; Shift on a shape that is not locked keeps them at a corner.
/// From the centre (`centre`, Ctrl) the opposite side moves the other way and each shape's centre stays where it is.
fn resized_all(
    orig: &[SelectionBox],
    locked: &[bool],
    grab: usize,
    name: &str,
    (px, py): (f64, f64),
    centre: bool,
    shift: bool,
) -> Vec<SelectionBox> {
    let g = &orig[grab];
    let Some((sx, sy, gw, gh)) = pointer_size(g, name, px, py, centre) else {
        return orig.to_vec();
    };
    let (dw, dh) = (gw - g.width, gh - g.height);
    let corner = sx != 0.0 && sy != 0.0;
    orig.iter()
        .zip(locked)
        .map(|(o, &lock)| {
            let mut w = if sx != 0.0 {
                (o.width + dw).max(MIN_SIZE)
            } else {
                o.width
            };
            let mut h = if sy != 0.0 {
                (o.height + dh).max(MIN_SIZE)
            } else {
                o.height
            };
            let keep = if corner {
                lock != shift
            } else {
                lock && !shift
            };
            if keep {
                (w, h) = in_proportion(o, w, h, sx, sy);
            }
            placed(o, sx, sy, w, h, centre)
        })
        .collect()
}

/// Every selected shape turned by the angle the pointer turns the grabbed one (`orig[grab]`) by, each about its own
/// centre. With Shift the grabbed shape lands on a multiple of 15 degrees and the others turn by that same amount.
fn rotated_all(orig: &[SelectionBox], grab: usize, delta: f64, shift: bool) -> Vec<SelectionBox> {
    let mut turn = delta;
    if shift {
        let landed = orig[grab].rotation + delta;
        turn = (landed / SNAP_DEG).round() * SNAP_DEG - orig[grab].rotation;
    }
    orig.iter()
        .map(|o| SelectionBox {
            rotation: (o.rotation + turn).rem_euclid(360.0),
            ..o.clone()
        })
        .collect()
}

/// `o` at size `w` by `h` with the edge (or corner) opposite a handle facing `(sx, sy)` held where it is on the slide,
/// or with its centre held (`centre`).
fn placed(o: &SelectionBox, sx: f64, sy: f64, w: f64, h: f64, centre: bool) -> SelectionBox {
    let (ncx, ncy) = if centre {
        (o.x + o.width / 2.0, o.y + o.height / 2.0)
    } else {
        let (ax, ay) = anchor_of(o, sx, sy);
        rotate_about(ax + sx * w / 2.0, ay + sy * h / 2.0, ax, ay, o.rotation)
    };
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

/// The `duplicateShapesAt` spec of a finished Ctrl+drag: each shape of `orig` copied to its box in `live`.
fn duplicate_spec(slide: usize, orig: &[SelectionBox], live: &[SelectionBox]) -> String {
    let shapes: Vec<_> = orig
        .iter()
        .zip(live)
        .map(|(o, l)| json!({ "elementId": o.id, "x": l.x, "y": l.y }))
        .collect();
    json!({
        "command": "duplicateShapesAt",
        "slideIndex": slide,
        "shapes": shapes,
    })
    .to_string()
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

    fn boxed(id: &str, x: f64, y: f64, w: f64, h: f64, rotation: f64) -> SelectionBox {
        SelectionBox {
            id: id.into(),
            x,
            y,
            width: w,
            height: h,
            rotation,
            flip_horizontal: false,
            flip_vertical: false,
            end_point_handles: false,
        }
    }

    #[test]
    fn catches_multi_shape_resize_scaling_by_ratio_or_moving_the_anchor() {
        // Catches: dragging one handle of a multi-selection resizing the others by the grabbed shape's RATIO (a small
        // shape would balloon) or about the wrong point, instead of every shape growing by the same width and height
        // about its own opposite corner.
        let a = boxed("a", 100.0, 100.0, 200.0, 100.0, 0.0);
        let b = boxed("b", 400.0, 300.0, 50.0, 40.0, 0.0);
        let c = boxed("c", 600.0, 100.0, 100.0, 60.0, 30.0);
        let orig = vec![a.clone(), b.clone(), c.clone()];
        // Pull a's south-east corner 60 right and 25 down.
        let out = resized_all(&orig, &[false; 3], 0, "se", (360.0, 225.0), false, false);
        let size = |s: &SelectionBox| (s.width, s.height);
        assert_eq!(size(&out[0]), (260.0, 125.0));
        assert_eq!(size(&out[1]), (110.0, 65.0));
        assert_eq!(size(&out[2]), (160.0, 85.0));
        // Each shape's own north-west corner stays where it was on the slide.
        for (before, after) in orig.iter().zip(&out) {
            let corner = |s: &SelectionBox| {
                rotate_about(
                    s.x,
                    s.y,
                    s.x + s.width / 2.0,
                    s.y + s.height / 2.0,
                    s.rotation,
                )
            };
            let (p, q) = (corner(before), corner(after));
            assert!(
                (p.0 - q.0).abs() < 1e-9 && (p.1 - q.1).abs() < 1e-9,
                "{}",
                before.id
            );
        }
        // A side handle changes one dimension only, and nothing shrinks below the minimum.
        let out = resized_all(&orig, &[false; 3], 0, "e", (-300.0, 150.0), false, false);
        assert_eq!(size(&out[1]), (MIN_SIZE, 40.0));
        assert_eq!(size(&out[0]), (MIN_SIZE, 100.0));
    }

    #[test]
    fn catches_multi_shape_rotate_turning_about_one_shared_centre_or_by_each_own_angle() {
        // Catches: rotating a multi-selection from one shape's handle setting every shape to that shape's angle (they
        // lose their own), or turning them about a shared centre (they swing apart) instead of each turning about its
        // own centre by the same angle; and Shift snapping the others independently.
        let orig = vec![
            boxed("a", 100.0, 100.0, 200.0, 100.0, 0.0),
            boxed("b", 400.0, 300.0, 50.0, 40.0, 40.0),
        ];
        let out = rotated_all(&orig, 0, 25.0, false);
        assert!((out[0].rotation - 25.0).abs() < 1e-9);
        assert!((out[1].rotation - 65.0).abs() < 1e-9);
        assert_eq!((out[1].x, out[1].y), (400.0, 300.0));
        let out = rotated_all(&orig, 0, 22.0, true);
        assert!((out[0].rotation - 15.0).abs() < 1e-9);
        assert!((out[1].rotation - 55.0).abs() < 1e-9);
        let out = rotated_all(&orig, 1, -50.0, false);
        assert!((out[1].rotation - 350.0).abs() < 1e-9);
        assert!((out[0].rotation - 310.0).abs() < 1e-9);
    }

    #[test]
    fn catches_locked_shape_dragged_out_of_proportion_or_shift_not_unlocking_it() {
        // Catches: a picture (locked by default) distorting on a corner drag, Shift not releasing the lock, and Shift on
        // a free shape not keeping proportion.
        let o = vec![boxed("p", 100.0, 100.0, 200.0, 100.0, 0.0)];
        // The pointer asks for 300 wide by 110 high at the south-east corner.
        let ratio = |b: &SelectionBox| b.width / b.height;
        let locked = resized_all(&o, &[true], 0, "se", (400.0, 210.0), false, false);
        assert!((ratio(&locked[0]) - 2.0).abs() < 1e-9, "{:?}", locked[0]);
        assert_eq!(locked[0].width, 300.0);
        let unlocked = resized_all(&o, &[true], 0, "se", (400.0, 210.0), false, true);
        assert_eq!((unlocked[0].width, unlocked[0].height), (300.0, 110.0));
        let free = resized_all(&o, &[false], 0, "se", (400.0, 210.0), false, false);
        assert_eq!((free[0].width, free[0].height), (300.0, 110.0));
        let free_shift = resized_all(&o, &[false], 0, "se", (400.0, 210.0), false, true);
        assert!((ratio(&free_shift[0]) - 2.0).abs() < 1e-9);
        // A locked shape also keeps proportion from a side handle; a free shape does not.
        let side = resized_all(&o, &[true], 0, "e", (400.0, 150.0), false, false);
        assert_eq!((side[0].width, side[0].height), (300.0, 150.0));
        let side_free = resized_all(&o, &[false], 0, "e", (400.0, 150.0), false, true);
        assert_eq!((side_free[0].width, side_free[0].height), (300.0, 100.0));
    }

    #[test]
    fn catches_centre_resize_moving_the_centre_or_growing_one_side_or_breaking_the_lock() {
        // Catches: Ctrl+handle resize keeping the opposite edge fixed instead of growing both sides about the centre
        // (or sizing by the distance from the centre once, not twice, so the edge trails the pointer), a rotated
        // shape's centre drifting, a locked picture distorting from the centre (Shift releasing it as before), and
        // a multi-selection growing about a shared point instead of each shape about its own centre.
        let centre_of = |b: &SelectionBox| (b.x + b.width / 2.0, b.y + b.height / 2.0);
        let a = boxed("a", 100.0, 100.0, 200.0, 100.0, 0.0);
        let solo = std::slice::from_ref(&a);
        let out = resized_all(solo, &[false], 0, "se", (260.0, 190.0), true, false);
        assert_eq!((out[0].width, out[0].height), (120.0, 80.0));
        assert_eq!(centre_of(&out[0]), (200.0, 150.0));
        // The edge the pointer drags sits under the pointer, the opposite one mirrors it.
        assert_eq!((out[0].x, out[0].y), (140.0, 110.0));
        // A side handle changes one dimension.
        let side = resized_all(solo, &[false], 0, "w", (50.0, 999.0), true, false);
        assert_eq!((side[0].width, side[0].height), (300.0, 100.0));
        assert_eq!(centre_of(&side[0]), (200.0, 150.0));
        // A turned shape keeps its centre too.
        let turned = boxed("t", 100.0, 100.0, 200.0, 100.0, 30.0);
        let (px, py) = rotate_about(200.0 + 150.0, 150.0 + 70.0, 200.0, 150.0, 30.0);
        let out = resized_all(&[turned], &[false], 0, "se", (px, py), true, false);
        assert!((out[0].width - 300.0).abs() < 1e-9 && (out[0].height - 140.0).abs() < 1e-9);
        let c = centre_of(&out[0]);
        assert!(
            (c.0 - 200.0).abs() < 1e-9 && (c.1 - 150.0).abs() < 1e-9,
            "{c:?}"
        );
        // A locked shape keeps 2:1 from the centre; Shift lets it go.
        let locked = resized_all(solo, &[true], 0, "se", (260.0, 190.0), true, false);
        assert_eq!((locked[0].width, locked[0].height), (160.0, 80.0));
        assert_eq!(centre_of(&locked[0]), (200.0, 150.0));
        let free = resized_all(solo, &[true], 0, "se", (260.0, 190.0), true, true);
        assert_eq!((free[0].width, free[0].height), (120.0, 80.0));
        // Shift on a shape that is not locked keeps its proportion at a corner (Shift+Ctrl).
        let kept = resized_all(solo, &[false], 0, "se", (260.0, 190.0), true, true);
        assert_eq!((kept[0].width, kept[0].height), (160.0, 80.0));
        // Several shapes: each grows by the grabbed one's change about its own centre.
        let b = boxed("b", 400.0, 300.0, 50.0, 40.0, 0.0);
        let pair = vec![a.clone(), b.clone()];
        let out = resized_all(&pair, &[false; 2], 0, "se", (320.0, 200.0), true, false);
        assert_eq!((out[1].width, out[1].height), (90.0, 40.0));
        assert_eq!(centre_of(&out[1]), centre_of(&b));
        assert_eq!(centre_of(&out[0]), centre_of(&a));
    }

    #[test]
    fn catches_shift_rotate_snapping_off_the_15_degree_grid_or_across_zero() {
        // Catches: Shift+rotate landing the grabbed shape between 15-degree steps, snapping the turn instead of the
        // landing angle (a shape already at 7 degrees would land on 22 and 37), or a turn across 0 coming out
        // negative or as 360 (which the saved rotation then writes as -15 or a full turn).
        let at = |rot: f64| vec![boxed("a", 100.0, 100.0, 200.0, 100.0, rot)];
        for (from, delta, lands) in [
            (7.0, 10.0, 15.0),
            (7.0, 3.0, 15.0),
            (7.0, -9.0, 0.0),
            (350.0, 8.0, 0.0),
            (3.0, -12.0, 345.0),
            (0.0, 190.0, 195.0),
        ] {
            let out = rotated_all(&at(from), 0, delta, true);
            assert!(
                (out[0].rotation - lands).abs() < 1e-9,
                "{from} + {delta} landed on {}",
                out[0].rotation
            );
        }
    }

    #[test]
    fn catches_modifier_keys_meaning_the_wrong_thing_on_a_mac() {
        // Catches: Option+drag doing nothing on a Mac (PowerPoint copies with it there), Alt copying elsewhere, Option on
        // a Mac still switching snapping off so a copy cannot be placed on a guide, and Command not switching it off.
        assert!(copy_modifier(MOD_CTRL));
        assert!(copy_modifier(MOD_MAC | MOD_ALT));
        assert!(!copy_modifier(MOD_ALT));
        assert!(!copy_modifier(MOD_MAC));
        assert!(snapping_off(MOD_ALT));
        assert!(!snapping_off(MOD_MAC | MOD_ALT));
        assert!(snapping_off(MOD_MAC | MOD_META));
        assert!(!snapping_off(MOD_META));
        assert!(!snapping_off(MOD_CTRL | MOD_SHIFT));
    }

    #[test]
    fn catches_ctrl_drag_copies_losing_offsets_or_moving_originals_or_taking_a_step_each() {
        // Catches: a Ctrl+drag over several shapes dropping the copies on one shared point (their offsets to each other
        // lost), moving the originals as well, leaving the originals selected instead of the copies, taking one
        // Ctrl+Z per copy, or an unknown shape being skipped instead of refused.
        let (mut h, boxes) = two_selected();
        let before = h.save_document().expect("save before");
        let depth = undo_depth(&h);
        let origs: Vec<SelectionBox> = boxes
            .iter()
            .map(|(id, x, y)| boxed(id, *x, *y, 100.0, 50.0, 0.0))
            .collect();
        let live: Vec<SelectionBox> = origs
            .iter()
            .map(|o| SelectionBox {
                x: o.x + 40.0,
                y: o.y + 24.0,
                ..o.clone()
            })
            .collect();
        let elements = |h: &crate::handle::Handle| -> Vec<(String, f64, f64)> {
            let edit = h.pptx.as_ref().unwrap().edit.as_ref().unwrap();
            edit.session.host.slides[0]
                .elements
                .iter()
                .map(|e| (e.id.clone(), e.x, e.y))
                .collect()
        };
        let start = elements(&h);
        h.pptx.as_mut().unwrap().pending_edits = vec![duplicate_spec(0, &origs, &live)];
        crate::pptx::process_frame(&mut h);
        assert!(h.geometry_error.is_none(), "commit failed");
        let now = elements(&h);
        assert_eq!(now.len(), start.len() + 2, "two copies");
        assert_eq!(now[..start.len()], start[..], "the originals stay");
        let copies = &now[start.len()..];
        for (copy, o) in copies.iter().zip(&origs) {
            assert_eq!((copy.1, copy.2), (o.x + 40.0, o.y + 24.0), "{}", copy.0);
        }
        let edit = h.pptx.as_ref().unwrap().edit.as_ref().unwrap();
        let ids: Vec<String> = copies.iter().map(|c| c.0.clone()).collect();
        assert_eq!(edit.selection.element_ids, ids, "the copies are selected");
        assert_eq!(undo_depth(&h), depth + 1, "not one history step");
        h.shell_action("cmd", "edit.undo").expect("undo");
        assert_eq!(h.save_document().expect("undone"), before, "undo");
        // A shape that is not on the slide is refused, with nothing copied.
        let ghost = vec![boxed("no-such-shape", 0.0, 0.0, 10.0, 10.0, 0.0)];
        let refused = h
            .pptx
            .as_mut()
            .unwrap()
            .apply_raw_edit(&duplicate_spec(0, &ghost, &ghost));
        assert!(refused.is_err(), "an unknown shape was not refused");
        assert_eq!(undo_depth(&h), depth, "a refused copy left a history step");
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
