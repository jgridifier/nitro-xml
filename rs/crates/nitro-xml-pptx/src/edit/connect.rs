// SPDX-License-Identifier: MIT
//! Lines and connectors that stay attached to shapes: the points they attach to, which shape each end holds on to
//! (`a:stCxn` / `a:endCxn`), and moving an attached end along when its shape moves, turns or changes size.

use std::collections::HashMap;

use nitro_xml_opc::drawingml::{resolve_xfrm_emu, EMU_PER_PIXEL};
use serde::{Deserialize, Serialize};

use super::host::{EditableElement, EditableSlide};
use crate::render::{is_open_line_preset, is_straight_line_preset, rotate_about};
use crate::slide::DumpElement;

/// A line end asked to attach takes a connection point this close to it, in slide pixels.
const REACH: f64 = 10.0;
/// Two places closer than this are the same one: above EMU rounding, below any move a user can make.
const SAME: f64 = 0.01;

/// What one end of a line is attached to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Glue {
    /// Element id of the shape.
    pub to: String,
    /// The shape's connection point, as the file counts them (`@idx`).
    pub site: u32,
    /// Where that is on the shape, as a share of its width and height. Measured from the line itself for one read from
    /// a file, so a shape whose points this module does not know takes its lines along too.
    pub u: f64,
    pub v: f64,
    /// Where the end was on the slide after the last edit: tells a moved shape from a line dragged away.
    pub at: (f64, f64),
}

/// An attachment as the file states it: the target and the point (`@id` or an element id, and `@idx`).
pub type GlueRef = Option<(String, u32)>;

/// The box of a shape in slide pixels, flipped and then turned (degrees clockwise) about its middle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub rotation: f64,
    pub flip_h: bool,
    pub flip_v: bool,
}

impl Frame {
    /// The slide point `(x, y)` pixels from the top-left corner of the shape as it was before it was flipped or turned.
    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        let x = if self.flip_h { self.width - x } else { x };
        let y = if self.flip_v { self.height - y } else { y };
        let (cx, cy) = (self.x + self.width / 2.0, self.y + self.height / 2.0);
        rotate_about(self.x + x, self.y + y, cx, cy, self.rotation)
    }

    /// The slide point at the share `(u, v)` of the width and height.
    pub fn at(&self, u: f64, v: f64) -> (f64, f64) {
        self.point(u * self.width, v * self.height)
    }

    /// The `(u, v)` of a slide point. `None` for a box with no area.
    fn share(&self, p: (f64, f64)) -> Option<(f64, f64)> {
        if self.width <= 0.0 || self.height <= 0.0 {
            return None;
        }
        let (cx, cy) = (self.x + self.width / 2.0, self.y + self.height / 2.0);
        let (x, y) = rotate_about(p.0, p.1, cx, cy, -self.rotation);
        let (u, v) = ((x - self.x) / self.width, (y - self.y) / self.height);
        let side = |flip: bool, n: f64| if flip { 1.0 - n } else { n };
        Some((side(self.flip_h, u), side(self.flip_v, v)))
    }

    /// The start and end of a line in this box.
    pub fn ends(&self) -> [(f64, f64); 2] {
        [self.at(0.0, 0.0), self.at(1.0, 1.0)]
    }

    /// The box of a line from `start` to `end`, turned by `rotation` (an elbow connector keeps its quarter turn).
    pub fn of_line([start, end]: [(f64, f64); 2], rotation: f64) -> Self {
        let (cx, cy) = ((start.0 + end.0) / 2.0, (start.1 + end.1) / 2.0);
        let s = rotate_about(start.0, start.1, cx, cy, -rotation);
        let e = rotate_about(end.0, end.1, cx, cy, -rotation);
        Self {
            x: s.0.min(e.0),
            y: s.1.min(e.1),
            width: (e.0 - s.0).abs(),
            height: (e.1 - s.1).abs(),
            rotation,
            flip_h: e.0 < s.0,
            flip_v: e.1 < s.1,
        }
    }

    /// This box, given inside a group, on the slide: turned and mirrored with the group.
    fn out_of(&self, group: &Frame) -> Self {
        let (cx, cy) = group.point(self.x + self.width / 2.0, self.y + self.height / 2.0);
        let mirrored = group.flip_h != group.flip_v;
        Self {
            x: cx - self.width / 2.0,
            y: cy - self.height / 2.0,
            rotation: group.rotation
                + if mirrored {
                    -self.rotation
                } else {
                    self.rotation
                },
            flip_h: self.flip_h != group.flip_h,
            flip_v: self.flip_v != group.flip_v,
            ..*self
        }
    }

    /// Whether `p` is on the box or within `reach` of it.
    fn near(&self, p: (f64, f64), reach: f64) -> bool {
        let (cx, cy) = (self.x + self.width / 2.0, self.y + self.height / 2.0);
        let (x, y) = rotate_about(p.0, p.1, cx, cy, -self.rotation);
        (x - cx).abs() <= self.width / 2.0 + reach && (y - cy).abs() <= self.height / 2.0 + reach
    }
}

fn apart(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// The box of `el` in the space it sits in (the slide, or its group), to the EMU: `x` and the rest are whole pixels for
/// a shape read from a file.
pub(crate) fn frame_of(el: &EditableElement) -> Frame {
    let emu = EMU_PER_PIXEL as f64;
    let px = |v: f64, stored: Option<i64>| resolve_xfrm_emu(v, stored, emu) as f64 / emu;
    Frame {
        x: px(el.x, el.x_emu),
        y: px(el.y, el.y_emu),
        width: px(el.width, el.width_emu),
        height: px(el.height, el.height_emu),
        rotation: el.rotation,
        flip_h: el.flip_horizontal,
        flip_v: el.flip_vertical,
    }
}

/// The box of the shape `id` on the slide, also when it is in a group.
fn frame_in(elements: &[EditableElement], id: &str) -> Option<Frame> {
    elements.iter().find_map(|el| {
        if el.id == id {
            return Some(frame_of(el));
        }
        frame_in(&el.children, id).map(|inner| inner.out_of(&frame_of(el)))
    })
}

/// The connection points of a preset in the order PowerPoint numbers them, as shares of the box: top, left, bottom and
/// right of most shapes.
fn sites(preset: Option<&str>, width: f64, height: f64) -> Vec<(f64, f64)> {
    // Where the corners of an ellipse's points are: cos 45 degrees from the middle.
    const NEAR: f64 = 0.146_446_609_406_726_24;
    const FAR: f64 = 1.0 - NEAR;
    match preset.unwrap_or("rect") {
        "ellipse" | "flowChartConnector" => vec![
            (0.5, 0.0),
            (NEAR, NEAR),
            (0.0, 0.5),
            (NEAR, FAR),
            (0.5, 1.0),
            (FAR, FAR),
            (1.0, 0.5),
            (FAR, NEAR),
        ],
        "triangle" => vec![
            (0.5, 0.0),
            (0.25, 0.5),
            (0.0, 1.0),
            (0.5, 1.0),
            (1.0, 1.0),
            (0.75, 0.5),
        ],
        "rtTriangle" => vec![
            (0.0, 0.0),
            (0.0, 0.5),
            (0.0, 1.0),
            (0.5, 1.0),
            (1.0, 1.0),
            (0.5, 0.5),
        ],
        "hexagon" if width > 0.0 => {
            let inset = 0.25 * width.min(height) / width;
            vec![
                (1.0, 0.5),
                (1.0 - inset, 1.0),
                (inset, 1.0),
                (0.0, 0.5),
                (inset, 0.0),
                (1.0 - inset, 0.0),
            ]
        }
        _ => vec![(0.5, 0.0), (0.0, 0.5), (0.5, 1.0), (1.0, 0.5)],
    }
}

/// A shape a line can attach to: its box and its connection points on the slide, in `@idx` order.
pub struct Target {
    pub frame: Frame,
    pub points: Vec<(f64, f64)>,
}

fn target(type_: &str, preset: Option<&str>, frame: Frame) -> Option<Target> {
    if matches!(type_, "connector" | "group") || is_open_line_preset(preset) {
        return None;
    }
    let points = sites(preset, frame.width, frame.height)
        .into_iter()
        .map(|(u, v)| frame.at(u, v))
        .collect();
    Some(Target { frame, points })
}

/// The shapes of a painted slide (`Slide::own_elements`) that a line can attach to, back to front.
pub fn targets<'a>(elements: impl Iterator<Item = &'a DumpElement>) -> Vec<Target> {
    elements
        .filter(|el| !el.hidden)
        .filter_map(|el| {
            let frame = Frame {
                x: el.x,
                y: el.y,
                width: el.width,
                height: el.height,
                rotation: el.rotation.unwrap_or(0.0),
                flip_h: el.flip_horizontal,
                flip_v: el.flip_vertical,
            };
            target(&el.type_, el.shape_type.as_deref(), frame)
        })
        .collect()
}

/// Slide px.
type Point = (f64, f64);

/// The front-most shape the pointer is on or near, whose points show while a line end is dragged, and the one of its
/// points within `reach` of the pointer, which the end jumps to.
pub fn aim(targets: &[Target], at: Point, reach: f64) -> (&[Point], Option<Point>) {
    let Some(over) = targets.iter().rev().find(|t| t.frame.near(at, reach)) else {
        return (&[], None);
    };
    let nearest = over
        .points
        .iter()
        .copied()
        .min_by(|a, b| apart(*a, at).total_cmp(&apart(*b, at)))
        .filter(|p| apart(*p, at) <= reach);
    (&over.points, nearest)
}

/// Attach the line `elements[index]` at its `start`, its `end` or both (any other word), each to the nearest connection
/// point within reach, and put the end on it. An end with none near stays as it is.
pub(crate) fn attach(elements: &mut [EditableElement], index: usize, which: &str) {
    let line = &elements[index];
    // A line that is a `p:sp` in the file has nowhere to save an attachment.
    let from_file = line.source_sp_index.is_some()
        || line.xml_share_of.is_some()
        || line.clone_origin.is_some();
    let can = line.type_ == "connector"
        || (!from_file && is_straight_line_preset(line.shape_type.as_deref()));
    if !can {
        return;
    }
    let (rotation, mut ends) = (line.rotation, frame_of(line).ends());
    let mut glue = line.glue.clone();
    for k in 0..2 {
        if which == ["end", "start"][k] {
            continue;
        }
        let mut best: Option<(f64, Glue)> = None;
        for el in elements.iter().filter(|el| !el.hidden) {
            let frame = frame_of(el);
            let Some(t) = target(&el.type_, el.shape_type.as_deref(), frame) else {
                continue;
            };
            for (i, &at) in t.points.iter().enumerate() {
                let away = apart(at, ends[k]);
                // The shape in front wins a tie.
                if away > REACH || best.as_ref().is_some_and(|(b, _)| *b < away) {
                    continue;
                }
                let (u, v) = sites(el.shape_type.as_deref(), frame.width, frame.height)[i];
                let (to, site) = (el.id.clone(), i as u32);
                best = Some((away, Glue { to, site, u, v, at }));
            }
        }
        // Both ends on one point would leave a line of no length.
        if let Some((_, g)) = best.filter(|(_, g)| apart(g.at, ends[1 - k]) > SAME) {
            ends[k] = g.at;
            glue[k] = Some(g);
        }
    }
    let line = &mut elements[index];
    if line.glue != glue {
        line.glue = glue;
        place(line, ends, rotation);
    }
}

/// Put the line `el` between `ends`. A straight line's box stands upright; an elbow or a curve keeps its turn.
fn place(el: &mut EditableElement, ends: [(f64, f64); 2], rotation: f64) {
    let rotation = if is_straight_line_preset(el.shape_type.as_deref()) {
        0.0
    } else {
        rotation
    };
    let f = Frame::of_line(ends, rotation);
    el.set_box(f.x, f.y, f.width, f.height, rotation);
    el.flip_horizontal = f.flip_h;
    el.flip_vertical = f.flip_v;
}

/// Take over the attachments a slide part states. `refs` has the connectors by index with the shape ids the file names;
/// `ids` says which element each of those is. One that can't be followed is left to the file.
pub(crate) fn read_glue(
    elements: &mut [EditableElement],
    refs: &[(usize, [GlueRef; 2])],
    ids: &HashMap<&str, &str>,
) {
    for (index, refs) in refs {
        let ends = frame_of(&elements[*index]).ends();
        for (k, r) in refs.iter().enumerate() {
            let found = r.as_ref().and_then(|(spid, site)| {
                let to = (*ids.get(spid.as_str())?).to_owned();
                let (u, v) = frame_in(elements, &to)?.share(ends[k])?;
                let (site, at) = (*site, ends[k]);
                Some(Glue { to, site, u, v, at })
            });
            elements[*index].file_glue[k] = found.as_ref().map(|g| (g.to.clone(), g.site));
            elements[*index].glue[k] = found;
        }
    }
}

/// After an edit: every attached end goes where its shape went, a line that was itself dragged away lets go, and one
/// whose shape is gone does too. Returns whether anything changed.
pub(crate) fn follow(slide: &mut EditableSlide) -> bool {
    let mut changed = relink_copies(slide);
    for i in 0..slide.elements.len() {
        let el = &slide.elements[i];
        if el.glue.iter().all(Option::is_none) {
            continue;
        }
        let (rotation, mut ends) = (el.rotation, frame_of(el).ends());
        let mut glue = el.glue.clone();
        let (mut shape_moved, mut off) = (false, [false; 2]);
        for (k, slot) in glue.iter_mut().enumerate() {
            let Some(g) = slot else { continue };
            let Some(frame) = frame_in(&slide.elements, &g.to) else {
                *slot = None;
                continue;
            };
            let now = frame.at(g.u, g.v);
            shape_moved |= apart(now, g.at) > SAME;
            off[k] = apart(now, ends[k]) > SAME;
            g.at = now;
        }
        for (k, slot) in glue.iter_mut().enumerate() {
            match slot {
                Some(g) if off[k] && shape_moved => ends[k] = g.at,
                // No shape moved, so the line did.
                Some(_) if off[k] => *slot = None,
                _ => {}
            }
        }
        let el = &mut slide.elements[i];
        if shape_moved && (off[0] || off[1]) {
            place(el, ends, rotation);
        }
        if el.glue != glue {
            el.glue = glue;
            changed = true;
        }
    }
    changed
}

/// The copies an edit made hold on to the copies of their shapes, not to the originals. A line copied without its shape
/// lets go.
fn relink_copies(slide: &mut EditableSlide) -> bool {
    fn collect(elements: &mut [EditableElement], out: &mut HashMap<String, String>) {
        for el in elements {
            if let Some(from) = el.copied_from.take() {
                // Marked as a copy for the second pass.
                out.insert(from, el.id.clone());
            }
            collect(&mut el.children, out);
        }
    }
    fn relink(
        elements: &mut [EditableElement],
        copies: &HashMap<String, String>,
        part: Option<&str>,
    ) {
        for el in elements {
            relink(&mut el.children, copies, part);
            if !copies.values().any(|id| *id == el.id) {
                continue;
            }
            for k in 0..2 {
                let Some(g) = el.glue[k].as_mut() else {
                    continue;
                };
                if let Some(copy) = copies.get(&g.to) {
                    g.to = copy.clone();
                    continue;
                }
                el.glue[k] = None;
                // On its own slide the copy's XML keeps naming the originals; on another those ids are other shapes, so
                // the save takes them out.
                let origin = el.clone_origin.as_ref().map(|o| o.part.as_str());
                if origin.is_none() || origin == part {
                    el.file_glue[k] = None;
                }
            }
        }
    }
    let mut copies = HashMap::new();
    collect(&mut slide.elements, &mut copies);
    if copies.is_empty() {
        return false;
    }
    let part = slide.origin_part().map(str::to_owned);
    relink(&mut slide.elements, &copies, part.as_deref());
    true
}

/// Where the lines attached to the shapes in `moved` (element id and box of a drag in progress) go with them: each
/// line's element id and box. A line that is dragged itself is left out.
pub fn preview(slide: &EditableSlide, moved: &[(String, Frame)]) -> Vec<(String, Frame)> {
    let goes = |id: &str| moved.iter().find(|(m, _)| m == id).map(|(_, f)| f);
    let mut out = Vec::new();
    for el in &slide.elements {
        if goes(&el.id).is_some() {
            continue;
        }
        let mut ends = frame_of(el).ends();
        let mut any = false;
        for (k, slot) in el.glue.iter().enumerate() {
            if let Some((g, frame)) = slot.as_ref().and_then(|g| Some((g, goes(&g.to)?))) {
                ends[k] = frame.at(g.u, g.v);
                any = true;
            }
        }
        if any {
            let straight = is_straight_line_preset(el.shape_type.as_deref());
            let rotation = if straight { 0.0 } else { el.rotation };
            out.push((el.id.clone(), Frame::of_line(ends, rotation)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: Frame = Frame {
        x: 100.0,
        y: 50.0,
        width: 200.0,
        height: 100.0,
        rotation: 0.0,
        flip_h: false,
        flip_v: false,
    };

    fn close(a: (f64, f64), b: (f64, f64)) -> bool {
        apart(a, b) < 1e-6
    }

    #[test]
    fn catches_connection_points_out_of_powerpoints_order_or_off_a_turned_shape() {
        // Catches: points numbered clockwise instead of PowerPoint's top, left, bottom, right, so the line jumps to
        // another side when the saved deck is edited there; and points that stay behind when the shape is turned.
        let at = |f: &Frame| target("shape", Some("rect"), *f).unwrap().points;
        assert_eq!(
            at(&BOX),
            [
                (200.0, 50.0),
                (100.0, 100.0),
                (200.0, 150.0),
                (300.0, 100.0)
            ]
        );
        let turned = Frame {
            rotation: 90.0,
            ..BOX
        };
        // The top of a shape turned a quarter clockwise faces right.
        assert!(close(at(&turned)[0], (250.0, 100.0)));
        let flipped = Frame {
            flip_h: true,
            ..BOX
        };
        assert!(close(at(&flipped)[1], (300.0, 100.0)));
        assert_eq!(sites(Some("ellipse"), 10.0, 10.0).len(), 8);
        assert!(target("connector", Some("line"), BOX).is_none());
        assert!(target("shape", Some("line"), BOX).is_none());
    }

    #[test]
    fn catches_a_line_losing_its_direction_or_an_elbow_its_turn() {
        // Catches: a line whose shape was dragged past its other end coming out mirrored, and an elbow connector with a
        // quarter turn drawn from the wrong corners once it follows its shape.
        for rotation in [0.0, 90.0, 270.0] {
            for ends in [
                [(10.0, 20.0), (110.0, 60.0)],
                [(110.0, 20.0), (10.0, 60.0)],
                [(110.0, 60.0), (10.0, 20.0)],
                [(10.0, 20.0), (10.0, 60.0)],
            ] {
                let back = Frame::of_line(ends, rotation).ends();
                assert!(close(back[0], ends[0]) && close(back[1], ends[1]));
            }
        }
    }

    #[test]
    fn catches_a_place_on_a_turned_flipped_or_grouped_shape_not_coming_back() {
        // Catches: an end read from a file jumping when its shape first moves, because the place measured on a turned or
        // flipped shape is not the place drawn from it; and a shape in a group placed by its offset in the group.
        let f = Frame {
            rotation: 30.0,
            flip_h: true,
            ..BOX
        };
        let p = (130.0, 140.0);
        let (u, v) = f.share(p).unwrap();
        assert!(close(f.at(u, v), p));
        let inner = Frame {
            x: 10.0,
            y: 20.0,
            width: 40.0,
            height: 20.0,
            ..BOX
        };
        assert!(close(inner.out_of(&BOX).at(0.0, 0.0), (110.0, 70.0)));
        let group = Frame {
            flip_h: true,
            ..BOX
        };
        assert!(close(inner.out_of(&group).at(0.0, 0.0), (290.0, 70.0)));
    }

    #[test]
    fn catches_the_points_of_a_shape_behind_taking_the_line() {
        // Catches: a big panel behind two boxes showing its own points instead of the box under the pointer, an end
        // jumping to a point far from the pointer, and points showing with the pointer nowhere near a shape.
        let small = Frame {
            x: 150.0,
            y: 80.0,
            width: 40.0,
            height: 40.0,
            ..BOX
        };
        let all = [
            target("shape", None, BOX).unwrap(),
            target("text", None, small).unwrap(),
        ];
        let (points, hit) = aim(&all, (172.0, 78.0), 10.0);
        assert_eq!((points.len(), hit), (4, Some((170.0, 80.0))));
        let (points, hit) = aim(&all, (170.0, 100.0), 5.0);
        assert_eq!((points.len(), hit), (4, None));
        assert_eq!(aim(&all, (600.0, 400.0), 10.0).0.len(), 0);
    }
}
