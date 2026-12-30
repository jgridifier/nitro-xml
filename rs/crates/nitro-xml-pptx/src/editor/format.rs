// SPDX-License-Identifier: MIT
//! Shape Format > Size: Height, Width, Lock Aspect Ratio and Rotation of every selected shape, and the Format Shape
//! pane's Position.
//!
//! A typed length is read the way PowerPoint reads it (`2`, `2 in`, `3"`, `5 cm`, `72 pt`: a bare number is inches).
//! Every command here acts on all selected shapes that can be sized, as ONE undo step; a value that cannot be
//! applied to all of them is refused (`EditError`, which reaches `nitro-error`) and nothing changes.

use nitro_xml_opc::edit::{ChangeKind, EditError, EditHistory, EditScope, EditSession};
use serde_json::Value;

use crate::edit::host::{EditableElement, GeometryPatch, PptxHost};
use crate::editor::selection::SelectionState;
use crate::render::rotate_about;

/// The commands of the Shape Format tab's Size group.
pub const FORMAT_COMMANDS: &[&str] = &[
    "format.height",
    "format.width",
    "format.height-step",
    "format.width-step",
    "format.rotation",
    "format.lock-aspect",
    "format.position",
];

/// Slide pixels (CSS, 96 dpi) per inch.
pub const PX_PER_INCH: f64 = 96.0;
/// Largest height or width PowerPoint's size boxes take, in inches.
pub const MAX_SIZE_IN: f64 = 56.0;
/// How far from the slide's corner a shape can be put, in inches either way.
pub const MAX_POSITION_IN: f64 = 169.0;
const MAX_SIZE_PX: f64 = MAX_SIZE_IN * PX_PER_INCH;
/// One EMU in slide pixels: nothing smaller can be written to `a:ext`.
const MIN_SIZE_PX: f64 = 1.0 / 9525.0;
/// The spinner and the arrow keys never step a size below this (a hundredth of an inch).
const STEP_FLOOR_PX: f64 = PX_PER_INCH / 100.0;
/// Two sizes closer than this (slide pixels) read as equal in the boxes.
const SAME_PX: f64 = 1e-6;

fn size_refusal(id: &str, why: impl std::fmt::Display) -> EditError {
    EditError::refused("size_invalid", format!("{id}: {why}"))
}

/// A typed length in slide pixels. A bare number is inches; `in`, `"`, `cm`, `mm`, `pt`, `pc` and `px` are read.
/// Zero, a negative, a non-number, an unknown unit and anything over 56 in are refused.
pub fn parse_length_px(id: &str, text: &str) -> Result<f64, EditError> {
    let t = text.trim();
    if t.starts_with('-') {
        return Err(size_refusal(
            id,
            format!("`{t}` is not a size: it must be more than 0 and at most {MAX_SIZE_IN} in."),
        ));
    }
    check_size(id, length_px(id, t)?)
}

/// A typed position in slide pixels: like a size, but it can be 0 or negative (off the slide's left or top edge).
pub fn parse_position_px(id: &str, text: &str) -> Result<f64, EditError> {
    let t = text.trim();
    // Word processors and phones type a real minus sign.
    let (sign, body) = match t.strip_prefix(['-', '\u{2212}']) {
        Some(rest) => (-1.0, rest.trim_start()),
        None => (1.0, t),
    };
    let px = sign * length_px(id, body)?;
    if !px.is_finite() || px.abs() > MAX_POSITION_IN * PX_PER_INCH {
        return Err(position_refusal(
            id,
            format!("a position is at most {MAX_POSITION_IN} in from the slide's corner."),
        ));
    }
    Ok(px)
}

fn position_refusal(id: &str, why: impl std::fmt::Display) -> EditError {
    EditError::refused("position_invalid", format!("{id}: {why}"))
}

/// An unsigned number and its unit as slide pixels.
fn length_px(id: &str, t: &str) -> Result<f64, EditError> {
    let digits = t
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_digit() || *c == '.'))
        .map(|(i, _)| i);
    let (number, unit) = match digits {
        Some(i) => t.split_at(i),
        None => (t, ""),
    };
    let value: f64 = number.parse().map_err(|_| {
        size_refusal(
            id,
            format!(
                "`{t}` is not a length: type a number, optionally with a unit (in, cm, mm, pt)."
            ),
        )
    })?;
    let per_unit = match unit.trim().to_lowercase().as_str() {
        "" | "in" | "\"" | "inch" | "inches" => PX_PER_INCH,
        "cm" => PX_PER_INCH / 2.54,
        "mm" => PX_PER_INCH / 25.4,
        "pt" => PX_PER_INCH / 72.0,
        "pc" | "pi" => PX_PER_INCH / 6.0,
        "px" => 1.0,
        other => {
            return Err(size_refusal(
                id,
                format!("`{other}` is not a unit: use in, cm, mm, pt, pc or px."),
            ))
        }
    };
    Ok(value * per_unit)
}

/// `px` as a size a shape can take: more than 0 and at most 56 in.
fn check_size(id: &str, px: f64) -> Result<f64, EditError> {
    if !px.is_finite() || px < MIN_SIZE_PX {
        return Err(size_refusal(
            id,
            format!("a size must be more than 0 and at most {MAX_SIZE_IN} in."),
        ));
    }
    if px > MAX_SIZE_PX + SAME_PX {
        return Err(size_refusal(
            id,
            format!("a size cannot be more than {MAX_SIZE_IN} in."),
        ));
    }
    Ok(px)
}

/// A typed rotation in degrees, turned into 0..360. A bare number, `45°` and `45 deg` are read; -360 to 360.
pub fn parse_angle(id: &str, text: &str) -> Result<f64, EditError> {
    let refuse = |why: String| EditError::refused("rotation_invalid", format!("{id}: {why}"));
    let t = text.trim();
    let body = t
        .strip_suffix('°')
        .or_else(|| t.strip_suffix("deg"))
        .unwrap_or(t)
        .trim();
    let degrees: f64 = body
        .parse()
        .map_err(|_| refuse(format!("`{t}` is not an angle: type a number of degrees.")))?;
    if !degrees.is_finite() || !(-360.0..=360.0).contains(&degrees) {
        return Err(refuse(format!(
            "`{t}` is not an angle between -360 and 360 degrees."
        )));
    }
    Ok(degrees.rem_euclid(360.0))
}

/// Whether a shape takes the Size boxes: a table is sized by its rows and columns instead.
fn sizable(el: &EditableElement) -> bool {
    el.type_ != "table"
}

/// The slide position `(x, y)` of a frame of size `w` by `h` that keeps the slide position of the top-left corner of
/// `el`: for a turned shape that corner is the turned one, so the shape grows away from where it is held.
pub fn corner_fixed_origin(el: &EditableElement, w: f64, h: f64) -> (f64, f64) {
    if el.rotation == 0.0 {
        return (el.x, el.y);
    }
    let (cx, cy) = (el.x + el.width / 2.0, el.y + el.height / 2.0);
    let (ax, ay) = rotate_about(el.x, el.y, cx, cy, el.rotation);
    let (ncx, ncy) = rotate_about(ax + w / 2.0, ay + h / 2.0, ax, ay, el.rotation);
    (ncx - w / 2.0, ncy - h / 2.0)
}

/// What a size command asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SizeAsk {
    /// Set this height and / or width (slide pixels).
    Set {
        width: Option<f64>,
        height: Option<f64>,
    },
    /// Change by this much (slide pixels, signed).
    Step { dw: f64, dh: f64 },
}

/// The new `(width, height)` of `el` under `ask`. A shape with its aspect ratio locked scales the other side by the
/// same factor (a side that is 0, like a straight line's, stays 0).
fn sized(id: &str, el: &EditableElement, ask: SizeAsk) -> Result<(f64, f64), EditError> {
    let locked = el.aspect_locked();
    let (mut w, mut h) = (el.width, el.height);
    match ask {
        SizeAsk::Set { width, height } => {
            if let Some(nw) = width {
                w = nw;
                if height.is_none() && locked && el.width > 0.0 {
                    h = el.height * nw / el.width;
                }
            }
            if let Some(nh) = height {
                h = nh;
                if width.is_none() && locked && el.height > 0.0 {
                    w = el.width * nh / el.height;
                }
            }
        }
        SizeAsk::Step { dw, dh } => {
            if dw != 0.0 {
                w = (el.width + dw).clamp(STEP_FLOOR_PX, MAX_SIZE_PX);
                if locked && el.width > 0.0 {
                    h = el.height * w / el.width;
                }
            }
            if dh != 0.0 {
                h = (el.height + dh).clamp(STEP_FLOOR_PX, MAX_SIZE_PX);
                if locked && el.height > 0.0 {
                    w = el.width * h / el.height;
                }
            }
        }
    }
    // The proportional side can leave the range the typed one was checked against.
    if (w != el.width && (w < MIN_SIZE_PX || w > MAX_SIZE_PX + SAME_PX))
        || (h != el.height && (h < MIN_SIZE_PX || h > MAX_SIZE_PX + SAME_PX))
    {
        return Err(size_refusal(
            id,
            format!(
                "keeping the aspect ratio of {} would take it past {MAX_SIZE_IN} in (or to nothing).",
                el.id
            ),
        ));
    }
    Ok((w, h))
}

/// The selected shapes (selection order) the Size boxes act on.
fn targets(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    ids: &[String],
) -> Vec<EditableElement> {
    let Ok(s) = session.host.slide(slide) else {
        return Vec::new();
    };
    ids.iter()
        .filter_map(|id| s.elements.iter().find(|e| e.id == *id))
        .filter(|e| sizable(e))
        .cloned()
        .collect()
}

/// Whether the Size commands have a shape to act on among `ids` (what the ribbon enables them by). A selected id the
/// slide does not list cannot be judged, so it counts.
pub fn format_applies(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    ids: &[&str],
) -> bool {
    let Ok(s) = session.host.slide(slide) else {
        return false;
    };
    ids.iter()
        .any(|id| s.elements.iter().find(|e| e.id == *id).is_none_or(sizable))
}

/// What the Size group shows for the selected shapes: a box holds a value when every sizable shape agrees on it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SizeState {
    /// At least one selected shape takes the Size boxes.
    pub enabled: bool,
    pub height_in: Option<f64>,
    pub width_in: Option<f64>,
    /// Degrees, 0..360.
    pub rotation: Option<f64>,
    /// Every sizable shape has its aspect ratio locked.
    pub locked: bool,
}

pub fn size_state(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    ids: &[&str],
) -> SizeState {
    let owned: Vec<String> = ids.iter().map(|s| (*s).to_owned()).collect();
    let els = targets(session, slide, &owned);
    if els.is_empty() {
        return SizeState::default();
    }
    let same = |pick: &dyn Fn(&EditableElement) -> f64| -> Option<f64> {
        let first = pick(&els[0]);
        els.iter()
            .all(|e| (pick(e) - first).abs() < SAME_PX)
            .then_some(first)
    };
    SizeState {
        enabled: true,
        height_in: same(&|e| e.height).map(|px| px / PX_PER_INCH),
        width_in: same(&|e| e.width).map(|px| px / PX_PER_INCH),
        rotation: same(&|e| e.rotation.rem_euclid(360.0)),
        locked: els.iter().all(EditableElement::aspect_locked),
    }
}

/// The `value` argument of a command, as text.
fn value_arg<'a>(id: &str, args: &'a Value) -> Result<&'a str, EditError> {
    args.get("value")
        .and_then(Value::as_str)
        .ok_or_else(|| size_refusal(id, "needs a `value`: the typed text."))
}

/// A signed number of inches, for a spinner or arrow-key step.
fn step_arg_px(id: &str, args: &Value) -> Result<f64, EditError> {
    let text = value_arg(id, args)?.trim();
    let inches: f64 = text
        .parse()
        .map_err(|_| size_refusal(id, format!("`{text}` is not a step in inches.")))?;
    if !inches.is_finite() || inches.abs() > MAX_SIZE_IN {
        return Err(size_refusal(
            id,
            format!("`{text}` is not a step of at most {MAX_SIZE_IN} in."),
        ));
    }
    Ok(inches * PX_PER_INCH)
}

/// Run one Size command over the selection.
pub fn dispatch_format(
    id: &str,
    args: &Value,
    selection: &SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    let slide = selection.slide_index;
    if id == "format.position" {
        return dispatch_position(id, args, selection, session);
    }
    let els = targets(session, slide, &selection.element_ids);
    if els.is_empty() {
        return Err(EditError::refused(
            "no_applicable_shape",
            format!("{id}: none of the selected shapes can be sized (a table is sized by its rows and columns)."),
        ));
    }
    let mut patches: Vec<(String, GeometryPatch)> = Vec::with_capacity(els.len());
    match id {
        "format.height" | "format.width" | "format.height-step" | "format.width-step" => {
            let ask = match id {
                "format.height" => SizeAsk::Set {
                    width: None,
                    height: Some(parse_length_px(id, value_arg(id, args)?)?),
                },
                "format.width" => SizeAsk::Set {
                    width: Some(parse_length_px(id, value_arg(id, args)?)?),
                    height: None,
                },
                "format.height-step" => SizeAsk::Step {
                    dw: 0.0,
                    dh: step_arg_px(id, args)?,
                },
                _ => SizeAsk::Step {
                    dw: step_arg_px(id, args)?,
                    dh: 0.0,
                },
            };
            for el in &els {
                let (w, h) = sized(id, el, ask)?;
                if w == el.width && h == el.height {
                    continue;
                }
                let (x, y) = corner_fixed_origin(el, w, h);
                patches.push((
                    el.id.clone(),
                    GeometryPatch {
                        x: Some(x),
                        y: Some(y),
                        width: Some(w),
                        height: Some(h),
                        ..GeometryPatch::default()
                    },
                ));
            }
        }
        "format.rotation" => {
            let degrees = parse_angle(id, value_arg(id, args)?)?;
            for el in &els {
                if (el.rotation.rem_euclid(360.0) - degrees).abs() < SAME_PX {
                    continue;
                }
                patches.push((
                    el.id.clone(),
                    GeometryPatch {
                        rotation: Some(degrees),
                        ..GeometryPatch::default()
                    },
                ));
            }
        }
        "format.lock-aspect" => {
            // The button turns the lock off when every shape has it on, and on for all otherwise.
            let on = match args.get("lock") {
                None => !els.iter().all(EditableElement::aspect_locked),
                Some(v) => v.as_bool().ok_or_else(|| {
                    EditError::refused(
                        "size_invalid",
                        format!("{id}: `lock` must be true or false."),
                    )
                })?,
            };
            for el in &els {
                if el.aspect_locked() == on && el.lock_aspect.is_some() {
                    continue;
                }
                patches.push((
                    el.id.clone(),
                    GeometryPatch {
                        lock_aspect: Some(on),
                        ..GeometryPatch::default()
                    },
                ));
            }
        }
        other => {
            return Err(EditError::Other {
                message: format!("{other} is not a Size command"),
            })
        }
    }
    apply_patches(id, slide, &patches, session)
}

/// `format.position` (the Format Shape pane): `x` and / or `y` as typed, measured from the slide's top left corner or,
/// with `from: "center"`, from its centre; or `dx` / `dy`, a step in inches. Every selected shape gets the position
/// (tables too: they have one), measured to the top left corner of its unturned frame, as PowerPoint does.
fn dispatch_position(
    id: &str,
    args: &Value,
    selection: &SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    let slide = selection.slide_index;
    let centre = match args.get("from").and_then(Value::as_str) {
        None | Some("corner") => (0.0, 0.0),
        Some("center" | "centre") => Some(session.host.slide_px)
            .filter(|(w, h)| *w > 0.0 && *h > 0.0)
            .map(|(w, h)| (w / 2.0, h / 2.0))
            .ok_or_else(|| position_refusal(id, "the slide has no size to measure from."))?,
        Some(other) => {
            return Err(position_refusal(
                id,
                format!("`from` is corner or center, not {other}."),
            ))
        }
    };
    let typed = |key: &str| -> Result<Option<f64>, EditError> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(t)) => parse_position_px(id, t).map(Some),
            Some(Value::Number(n)) => parse_position_px(id, &n.to_string()).map(Some),
            Some(_) => Err(position_refusal(id, format!("`{key}` must be a length."))),
        }
    };
    let (x, y) = (typed("x")?, typed("y")?);
    let (dx, dy) = (typed("dx")?, typed("dy")?);
    if [x, y, dx, dy].iter().all(Option::is_none) {
        return Err(position_refusal(
            id,
            "give `x` or `y` (or a step, `dx` or `dy`).",
        ));
    }
    let limit = MAX_POSITION_IN * PX_PER_INCH;
    let place = |now: f64, to: Option<f64>, by: Option<f64>, origin: f64| {
        let next = to.map_or(now, |v| v + origin) + by.unwrap_or(0.0);
        next.clamp(-limit, limit)
    };
    let patches: Vec<(String, GeometryPatch)> = session
        .host
        .slide(slide)
        .map_err(|message| EditError::Other { message })?
        .elements
        .iter()
        .filter(|e| selection.element_ids.contains(&e.id))
        .filter_map(|e| {
            let (nx, ny) = (place(e.x, x, dx, centre.0), place(e.y, y, dy, centre.1));
            let moved = (nx - e.x).abs() >= SAME_PX || (ny - e.y).abs() >= SAME_PX;
            moved.then(|| {
                (
                    e.id.clone(),
                    GeometryPatch {
                        x: Some(nx),
                        y: Some(ny),
                        ..GeometryPatch::default()
                    },
                )
            })
        })
        .collect();
    apply_patches(id, slide, &patches, session)
}

/// Every patch as one undo step; none is no step.
fn apply_patches(
    id: &str,
    slide: u32,
    patches: &[(String, GeometryPatch)],
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    if patches.is_empty() {
        return Ok(());
    }
    session
        .run(
            id,
            ChangeKind::Structure,
            vec![EditScope::Workbook],
            |host| {
                for (target, patch) in patches {
                    host.patch_geometry(slide, Some(target), None, *patch)
                        .map_err(|message| EditError::Other { message })?;
                }
                Ok(())
            },
        )
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(id: &str, w: f64, h: f64, lock: Option<bool>, type_: &str) -> EditableElement {
        let mut e = EditableElement::blank(id, type_);
        e.set_box(100.0, 100.0, w, h, 0.0);
        e.lock_aspect = lock;
        e
    }

    fn px(text: &str) -> f64 {
        parse_length_px("format.height", text).expect("a valid length")
    }

    #[test]
    fn catches_typed_units_read_as_inches_or_the_wrong_scale() {
        // Catches: "5 cm" read as 5 inches (or a bare number as pixels), `3"` not read, and the pt, mm and pc scales off,
        // so a typed size lands at the wrong dimension.
        assert!((px("2") - 192.0).abs() < 1e-9);
        assert!((px("2 in") - 192.0).abs() < 1e-9);
        assert!((px("3\"") - 288.0).abs() < 1e-9);
        assert!((px(" 5 cm ") - 5.0 * 96.0 / 2.54).abs() < 1e-9);
        assert!((px("25.4mm") - 96.0).abs() < 1e-9);
        assert!((px("72 pt") - 96.0).abs() < 1e-9);
        assert!((px("6pc") - 96.0).abs() < 1e-9);
        assert!((px(".5") - 48.0).abs() < 1e-9);
        assert!((px("56 in") - 5376.0).abs() < 1e-9);
    }

    #[test]
    fn catches_invalid_size_input_applied_instead_of_refused() {
        // Catches: 0, a negative, a non-number, an unknown unit or a size over 56 in being accepted (a shape sized to
        // nothing or off the slide) instead of refused through EditError.
        for bad in [
            "0",
            "0 in",
            "-2",
            "-1 cm",
            "abc",
            "",
            "2 furlongs",
            "56.01 in",
            "57",
            "1e3",
            "2.5.1",
        ] {
            let err = parse_length_px("format.width", bad).expect_err(bad);
            assert!(
                matches!(&err, EditError::Refused { code, .. } if *code == "size_invalid"),
                "{bad}: {err:?}"
            );
        }
        for bad in ["abc", "400", "-361", "", "NaN"] {
            assert!(parse_angle("format.rotation", bad).is_err(), "{bad}");
        }
        assert_eq!(parse_angle("format.rotation", "-90").unwrap(), 270.0);
        assert_eq!(parse_angle("format.rotation", "45°").unwrap(), 45.0);
        assert_eq!(parse_angle("format.rotation", "360").unwrap(), 0.0);
    }

    #[test]
    fn catches_locked_aspect_setting_one_side_without_the_other_following() {
        // Catches: Lock Aspect Ratio ignored when Height or Width is typed (the other side stays, so the shape
        // distorts), and a picture with no stated lock not counting as locked.
        let free = el("a", 200.0, 100.0, Some(false), "shape");
        let locked = el("b", 200.0, 100.0, Some(true), "shape");
        let picture = el("c", 200.0, 100.0, None, "picture");
        let plain = el("d", 200.0, 100.0, None, "shape");
        let height = SizeAsk::Set {
            width: None,
            height: Some(300.0),
        };
        assert_eq!(
            sized("format.height", &free, height).unwrap(),
            (200.0, 300.0)
        );
        assert_eq!(
            sized("format.height", &locked, height).unwrap(),
            (600.0, 300.0)
        );
        assert_eq!(
            sized("format.height", &picture, height).unwrap(),
            (600.0, 300.0)
        );
        assert_eq!(
            sized("format.height", &plain, height).unwrap(),
            (200.0, 300.0)
        );
        let width = SizeAsk::Set {
            width: Some(400.0),
            height: None,
        };
        assert_eq!(
            sized("format.width", &locked, width).unwrap(),
            (400.0, 200.0)
        );
        // The proportional side can pass the limit even when the typed one does not.
        let tall = SizeAsk::Set {
            width: None,
            height: Some(5000.0),
        };
        assert!(sized("format.height", &locked, tall).is_err());
        // A line has no height to scale from.
        let line = el("l", 200.0, 0.0, Some(true), "shape");
        assert_eq!(sized("format.width", &line, width).unwrap(), (400.0, 0.0));
    }

    #[test]
    fn catches_a_turned_shape_resized_from_the_wrong_corner() {
        // Catches: a turned shape resized by keeping the unturned x and y, so it jumps on the slide instead of growing
        // away from its (turned) top-left corner.
        let mut e = el("r", 200.0, 100.0, None, "shape");
        e.rotation = 90.0;
        let (x, y) = corner_fixed_origin(&e, 300.0, 100.0);
        let before = rotate_about(e.x, e.y, e.x + 100.0, e.y + 50.0, 90.0);
        let after = rotate_about(x, y, x + 150.0, y + 50.0, 90.0);
        assert!((before.0 - after.0).abs() < 1e-9 && (before.1 - after.1).abs() < 1e-9);
    }
}
