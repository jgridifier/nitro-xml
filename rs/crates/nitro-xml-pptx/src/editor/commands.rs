// SPDX-License-Identifier: MIT
//! PowerPoint ribbon / shortcut command ids → edit session (#88).

use std::collections::BTreeMap;

use nitro_xml_opc::edit::{
    ChangeKind, Command, CommandRegistry, EditError, EditHistory, EditHost, EditScope, EditSession,
};
use serde_json::{json, Value};

use crate::edit::color;
use crate::edit::host::{GeometryPatch, PptxHost};
use crate::edit::layouts::layout_pick;
use crate::edit::range::PendingRunFormat;
use crate::edit::shapes::TextSegmentSnap;
use crate::editor::align::{self, AlignOp};

/// Authored solid fill for `home.shape-fill`. Distinct from the font-color red.
const SHAPE_FILL: &str = "5B2C6F";

/// Paint default when a run has no `a:rPr/@sz`: 18 pt, which is 24 CSS px.
const DEFAULT_SHAPE_FONT_PT: f64 = 18.0;

/// Longest font name Office accepts (a Windows face name, `LF_FACESIZE` 32 including the terminator).
pub const MAX_TYPEFACE_CHARS: usize = 31;
/// PowerPoint's font size range, in points (`a:rPr/@sz` is 100..=400000 hundredths).
pub const MIN_FONT_PT: f64 = 1.0;
pub const MAX_FONT_PT: f64 = 4000.0;
/// Most rows, and most columns, `insert.table` makes (the Insert Table dialog's limit in PowerPoint).
pub const MAX_TABLE_SIDE: u64 = 75;

/// The typeface `home.font-name` was asked for. `Ok(None)`: no `typeface` argument (the argument-less
/// form the embedded toolbar and host commands still send). Never trimmed into a different name, never defaulted.
fn typeface_arg(args: &Value) -> Result<Option<String>, EditError> {
    let Some(v) = args.get("typeface") else {
        return Ok(None);
    };
    let name = v.as_str().ok_or_else(|| EditError::Other {
        message: "home.font-name: typeface must be a string".into(),
    })?;
    let name = name.trim();
    if name.is_empty() {
        return Err(EditError::Other {
            message: "home.font-name: typeface is empty".into(),
        });
    }
    if name.chars().count() > MAX_TYPEFACE_CHARS {
        return Err(EditError::Other {
            message: format!(
                "home.font-name: typeface is longer than {MAX_TYPEFACE_CHARS} characters"
            ),
        });
    }
    if name.chars().any(char::is_control) {
        return Err(EditError::Other {
            message: "home.font-name: typeface has control characters".into(),
        });
    }
    Ok(Some(name.to_owned()))
}

/// The size in points `home.font-size` was asked for, as the editor's CSS px. `Ok(None)`: no `size` argument.
fn size_arg_px(args: &Value) -> Result<Option<f64>, EditError> {
    let Some(v) = args.get("size") else {
        return Ok(None);
    };
    let pt = v
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| EditError::Other {
            message: "home.font-size: size must be a finite number of points".into(),
        })?;
    if !(MIN_FONT_PT..=MAX_FONT_PT).contains(&pt) {
        return Err(EditError::Other {
            message: format!(
                "home.font-size: size must be between {MIN_FONT_PT} and {MAX_FONT_PT} points"
            ),
        });
    }
    // `a:rPr/@sz` stores hundredths of a point: a finer size would not survive a save.
    if ((pt * 100.0).round() - pt * 100.0).abs() > 1e-6 {
        return Err(EditError::Other {
            message: "home.font-size: size has more than two decimals".into(),
        });
    }
    Ok(Some(pt * (96.0 / 72.0)))
}

/// The colour choice of a character-format command's arguments: what is left once the keys that say where it applies
/// (`rangeFrom` / `rangeTo`, `caretAt`, `cellRow` / `cellCol`) are taken out. The colour parser refuses any key that is
/// not a colour argument, so a pick made on selected text would otherwise be refused for naming its range.
fn colour_choice(args: &Value) -> Value {
    match args {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| {
                    !matches!(
                        k.as_str(),
                        "rangeFrom" | "rangeTo" | "caretAt" | "cellRow" | "cellCol"
                    )
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Widest character spacing, in points either way (`a:rPr/@spc` is -400000..=400000 hundredths).
pub const MAX_SPACING_PT: f64 = 4000.0;

/// The character spacing `home.char-spacing` was asked for, in hundredths of a point (`a:rPr/@spc`): the `points`
/// argument, negative for tighter, 0 for Normal. Never rounded into a different spacing.
fn spacing_arg(args: &Value) -> Result<i32, EditError> {
    let pt = args
        .get("points")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .ok_or_else(|| EditError::Other {
            message: "home.char-spacing: `points` must be a finite number of points".into(),
        })?;
    if pt.abs() > MAX_SPACING_PT {
        return Err(EditError::Other {
            message: format!(
                "home.char-spacing: spacing must be within {MAX_SPACING_PT} points either way"
            ),
        });
    }
    // `a:rPr/@spc` stores hundredths of a point: a finer spacing would not survive a save.
    if ((pt * 100.0).round() - pt * 100.0).abs() > 1e-6 {
        return Err(EditError::Other {
            message: "home.char-spacing: spacing has more than two decimals".into(),
        });
    }
    Ok((pt * 100.0).round() as i32)
}

/// The Change Case mode `home.change-case` was asked for (the `mode` argument).
fn case_mode_arg(args: &Value) -> Result<&str, EditError> {
    let name = args
        .get("mode")
        .and_then(Value::as_str)
        .ok_or_else(|| EditError::Other {
            message: "home.change-case: `mode` must name a case".into(),
        })?;
    if crate::edit::range::CaseMode::parse(name).is_none() {
        return Err(EditError::Other {
            message: format!(
                "home.change-case: `{name}` is not sentence, lower, upper, each-word or toggle"
            ),
        });
    }
    Ok(name)
}

/// The registry op that puts a character-format `patch` on a text range: Change Case rewrites characters, the rest
/// set run properties.
fn range_op(patch: &Value) -> &'static str {
    if patch.get("mode").is_some() {
        "setShapeRangeCase"
    } else {
        "setShapeRangeStyle"
    }
}

/// The slides a multi-slide command (`home.delete-slides`, ...) acts on: the `slides` argument, a non-empty list of
/// distinct zero-based slide indexes, each below `len`. Returned ascending. Anything else is refused, never guessed at.
fn slide_list_arg(id: &str, args: &Value, len: u32) -> Result<Vec<u32>, EditError> {
    let refuse = |message: String| EditError::Other {
        message: format!("{id}: {message}"),
    };
    let list = args
        .get("slides")
        .and_then(Value::as_array)
        .ok_or_else(|| refuse("needs `slides`, a list of slide indexes".into()))?;
    if list.is_empty() {
        return Err(refuse("`slides` is empty".into()));
    }
    let mut slides = Vec::with_capacity(list.len());
    for v in list {
        let index = v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| refuse(format!("slide index {v} is not a whole number")))?;
        if index >= len {
            return Err(refuse(format!(
                "slide index {index} is out of range (the deck has {len})"
            )));
        }
        slides.push(index);
    }
    slides.sort_unstable();
    if let Some(w) = slides.windows(2).find(|w| w[0] == w[1]) {
        return Err(refuse(format!("slide index {} is listed twice", w[0])));
    }
    Ok(slides)
}

/// The spacing `home.line-spacing` was asked for, as `a:spcPct` (100000 = single). `Ok(None)`: no `spacing` argument.
/// PowerPoint's Multiple takes up to 9.99 in hundredths.
fn line_spacing_arg_pct(args: &Value) -> Result<Option<i32>, EditError> {
    let Some(v) = args.get("spacing") else {
        return Ok(None);
    };
    let multiple = v
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| EditError::Other {
            message:
                "home.line-spacing: spacing must be a finite number (1.5 is one and a half lines)"
                    .into(),
        })?;
    if !(0.1..=9.99).contains(&multiple) {
        return Err(EditError::Other {
            message: "home.line-spacing: spacing must be between 0.1 and 9.99 lines".into(),
        });
    }
    if ((multiple * 100.0).round() - multiple * 100.0).abs() > 1e-6 {
        return Err(EditError::Other {
            message: "home.line-spacing: spacing has more than two decimals".into(),
        });
    }
    Ok(Some((multiple * 100.0).round() as i32 * 1000))
}

/// The commands that set a text box's `a:bodyPr` (#1423), on every selected shape that holds text, as one undo step.
const TEXT_BODY_COMMANDS: &[&str] = &[
    "home.align-text",
    "home.text-direction",
    "format.autofit",
    "format.wrap-text",
    "format.text-margins",
    "home.columns",
];

/// One point in EMU.
const EMU_PER_POINT: f64 = 12_700.0;

/// The text box setting one of the #1423 commands asks for. Each takes `value` (what the ribbon's `id=value` sends):
/// `home.align-text` `top` / `middle` / `bottom`; `home.text-direction` `horizontal` / `rotate-90` / `rotate-270` /
/// `stacked` (or an `a:bodyPr/@vert` token); `format.autofit` `none` / `shrink-text` / `resize-shape`;
/// `format.wrap-text` `on` / `off` (no value flips the first shape's); `format.text-margins` `normal` / `narrow` /
/// `none`, or `left` / `top` / `right` / `bottom` in points (a side not named keeps its margin).
fn text_body_change(
    id: &str,
    args: &Value,
    wrapped: bool,
) -> Result<crate::edit::text::TextBodyChange, EditError> {
    use crate::edit::text::TextBodyChange as C;
    let bad = |message: String| EditError::Other {
        message: format!("{id}: {message}"),
    };
    let value = args
        .get("value")
        .and_then(Value::as_str)
        .map(|v| v.trim().to_ascii_lowercase());
    let need = || {
        value
            .clone()
            .ok_or_else(|| bad("pick a value (`value`)".to_owned()))
    };
    Ok(match id {
        "home.align-text" => C::Anchor(
            match need()?.as_str() {
                "top" | "t" => "t",
                "middle" | "center" | "ctr" => "ctr",
                "bottom" | "b" => "b",
                other => {
                    return Err(bad(format!(
                        "align text is top, middle or bottom, not {other}"
                    )))
                }
            }
            .to_owned(),
        ),
        "home.text-direction" => C::Direction(
            match need()?.as_str() {
                "horizontal" | "horz" => "horz",
                "rotate-90" | "vert" => "vert",
                "rotate-270" | "vert270" => "vert270",
                "stacked" | "wordartvert" => "wordArtVert",
                "eavert" => "eaVert",
                "mongolianvert" => "mongolianVert",
                "wordartvertrtl" => "wordArtVertRtl",
                other => {
                    return Err(bad(format!(
                    "text direction is horizontal, rotate-90, rotate-270 or stacked, not {other}"
                )))
                }
            }
            .to_owned(),
        ),
        "format.autofit" => C::AutoFit(
            match need()?.as_str() {
                "none" | "off" => "none",
                "shrink-text" | "normal" => "normal",
                "resize-shape" => "shrink",
                other => {
                    return Err(bad(format!(
                        "autofit is none, shrink-text or resize-shape, not {other}"
                    )))
                }
            }
            .to_owned(),
        ),
        "format.wrap-text" => C::Wrap(match value.as_deref() {
            None => !wrapped,
            Some("on" | "true" | "1") => true,
            Some("off" | "false" | "0") => false,
            Some(other) => return Err(bad(format!("wrap text is on or off, not {other}"))),
        }),
        "format.text-margins" => {
            const IN: i64 = 914_400;
            if let Some(preset) = value {
                let (lr, tb) = match preset.as_str() {
                    "normal" => (IN / 10, IN / 20),
                    "narrow" => (IN / 20, IN / 20),
                    "none" => (0, 0),
                    other => {
                        return Err(bad(format!(
                            "margins are normal, narrow or none, or left/top/right/bottom in points, not {other}"
                        )))
                    }
                };
                C::Margins([Some(lr), Some(tb), Some(lr), Some(tb)])
            } else {
                let side = |k: &str| -> Result<Option<i64>, EditError> {
                    match args.get(k) {
                        None | Some(Value::Null) => Ok(None),
                        Some(v) => {
                            let pt = v
                                .as_f64()
                                .filter(|n| n.is_finite())
                                .ok_or_else(|| bad(format!("{k} must be a number of points")))?;
                            Ok(Some((pt * EMU_PER_POINT).round() as i64))
                        }
                    }
                };
                let sides = [side("left")?, side("top")?, side("right")?, side("bottom")?];
                if sides.iter().all(Option::is_none) {
                    return Err(bad(
                        "name a preset (`value`) or at least one of left, top, right, bottom"
                            .to_owned(),
                    ));
                }
                C::Margins(sides)
            }
        }
        "home.columns" => {
            let count = args
                .get("count")
                .and_then(Value::as_u64)
                .or_else(|| value.as_deref().and_then(|v| v.parse::<u64>().ok()))
                .ok_or_else(|| bad("columns is a number from 1 to 16 (`value`)".to_owned()))?;
            let gap = match args.get("spacing") {
                None | Some(Value::Null) => None,
                Some(v) => {
                    let pt = v
                        .as_f64()
                        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
                        .filter(|n| n.is_finite())
                        .ok_or_else(|| bad("spacing must be a number of points".to_owned()))?;
                    Some((pt * EMU_PER_POINT).round() as i64)
                }
            };
            C::Columns(u32::try_from(count).unwrap_or(u32::MAX), gap)
        }
        _ => return Err(bad("not a text box command".to_owned())),
    })
}

/// The Align Text, Text Direction, AutoFit and Wrap settings every selected shape agrees on, for the ribbon's checks
/// (#1423): `(align, direction, autofit, wrap)` as the commands name them (`middle`, `rotate-90`, `shrink-text`, `on`).
/// A shape that states nothing counts as the defaults (top, horizontal, wrapped) unless it is a placeholder, whose
/// value comes from its layout and is left blank here. Blank for shapes that differ or no shape.
pub fn shape_text_body_state(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    ids: &[&str],
) -> [Option<&'static str>; 4] {
    let Ok(s) = session.host.slide(slide) else {
        return [None; 4];
    };
    let mut out: [Option<Option<&'static str>>; 4] = [None; 4];
    for id in ids {
        let Some(el) = s.elements.iter().find(|e| e.id == *id) else {
            return [None; 4];
        };
        if !supports(el, Needs::Text) {
            return [None; 4];
        }
        let placeholder = el.loaded_ph.is_some() || el.placeholder.is_some();
        let inherit = |v: Option<&'static str>, default: &'static str| match v {
            Some(v) => Some(v),
            None if placeholder => None,
            None => Some(default),
        };
        let align = inherit(
            el.body.anchor.as_deref().map(|a| match a {
                "ctr" => "middle",
                "b" => "bottom",
                _ => "top",
            }),
            "top",
        );
        let direction = inherit(
            el.body.vert.as_deref().map(|v| match v {
                "vert" | "eaVert" => "rotate-90",
                "vert270" => "rotate-270",
                "wordArtVert" | "wordArtVertRtl" | "mongolianVert" => "stacked",
                _ => "horizontal",
            }),
            "horizontal",
        );
        let autofit = el
            .text_style
            .as_ref()
            .and_then(|t| t.auto_fit_mode.as_deref())
            .map(|m| match m {
                "normal" => "shrink-text",
                "shrink" => "resize-shape",
                _ => "none",
            });
        let wrap = inherit(el.body.wrap.map(|on| if on { "on" } else { "off" }), "on");
        for (slot, value) in out.iter_mut().zip([align, direction, autofit, wrap]) {
            *slot = match slot {
                None => Some(value),
                Some(seen) if *seen == value => Some(value),
                Some(_) => Some(None),
            };
        }
    }
    out.map(Option::flatten)
}

/// The line spacing (in lines: 1.15 is `a:spcPct` 115000) every selected shape's text agrees on, for the Line Spacing
/// menu's check. `paragraphs` limits it to those paragraphs (`from..=to`: the ones the caret or selection touches) of
/// the (single) shape. `None` for no text, a paragraph that inherits its spacing (the inherited value is not read
/// here), paragraphs that differ or shapes that differ.
pub fn shape_line_spacing_state(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    ids: &[&str],
    paragraphs: Option<(u32, u32)>,
) -> Option<f64> {
    let s = session.host.slide(slide).ok()?;
    let mut seen: Option<f64> = None;
    for id in ids {
        let el = s.elements.iter().find(|e| e.id == *id)?;
        let value = crate::edit::text::shared_line_spacing(el, paragraphs)?;
        if seen.is_some_and(|v| (v - value).abs() > f64::EPSILON) {
            return None;
        }
        seen = Some(value);
    }
    seen
}

/// What the Paragraph dialog opens with (#1426): the settings the selected shapes' paragraphs agree on (the paragraphs
/// the caret or selection touches while text is edited). `None` for a selection with no text.
pub fn shape_paragraph_state(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    ids: &[&str],
    paragraphs: Option<(u32, u32)>,
) -> Option<crate::edit::text::ParagraphShown> {
    let s = session.host.slide(slide).ok()?;
    let mut seen: Option<crate::edit::text::ParagraphShown> = None;
    for id in ids {
        let el = s.elements.iter().find(|e| e.id == *id)?;
        let value = crate::edit::text::shared_paragraph(el, paragraphs)?;
        seen = Some(match seen {
            Some(v) => v.agree(value),
            None => value,
        });
    }
    seen
}

/// The character spacing (points; 0 is Normal) the selected shapes' text agrees on, for the Character Spacing menu's
/// check. `range` is the caret or selection inside the one shape being edited (offsets into its text). `None` for a
/// mix, for no text, and for a selection with no shape.
pub fn shape_char_spacing_state(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    ids: &[&str],
    range: Option<(usize, usize)>,
) -> Option<f64> {
    let s = session.host.slide(slide).ok()?;
    let range = range.filter(|_| ids.len() == 1);
    let mut seen: Option<i32> = None;
    for id in ids {
        let el = s.elements.iter().find(|e| e.id == *id)?;
        let value = crate::edit::range::shared_spacing(el, range)?;
        if seen.is_some_and(|v| v != value) {
            return None;
        }
        seen = Some(value);
    }
    seen.map(|v| f64::from(v) / 100.0)
}

/// The address the Insert Hyperlink dialog starts from (#558): the link the caret or selected text is in while text
/// is edited (`range`), else the selected shape's own link. One shape only; `None` when there is no link.
pub fn shape_link_state(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    ids: &[&str],
    range: Option<(usize, usize)>,
) -> Option<String> {
    let [id] = ids else {
        return None;
    };
    let s = session.host.slide(slide).ok()?;
    let el = s.elements.iter().find(|e| e.id == *id)?;
    crate::edit::range::current_link(el, range)
}

/// Indexes of the slides hidden from the show (`p:sld/@show="0"`), for the rail's dimming.
pub fn hidden_slide_indexes(session: &EditSession<PptxHost, EditHistory>) -> Vec<usize> {
    session
        .host
        .slides
        .iter()
        .enumerate()
        .filter(|(_, s)| s.hidden)
        .map(|(i, _)| i)
        .collect()
}

/// The font name and size (points) the selected shapes' text agrees on, for the ribbon's font boxes: what the text
/// shows, so a title with no size of its own reads the master's 44. `range` is the caret or selection inside the one
/// shape being edited. `None` for a box when a shape has no text and no inherited style, or the runs differ.
pub fn shape_font_state(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    ids: &[&str],
    range: Option<(usize, usize)>,
) -> (Option<String>, Option<f64>) {
    let Ok(s) = session.host.slide(slide) else {
        return (None, None);
    };
    let range = range.filter(|_| ids.len() == 1);
    let mut fonts: Vec<(Option<String>, Option<f64>)> = Vec::new();
    for id in ids {
        let Some(el) = s.elements.iter().find(|e| e.id == *id) else {
            return (None, None);
        };
        // A shape-wide edit (the style differs from the opened one) is written onto every run, so it is the value
        // shown; otherwise each run speaks for itself.
        let style = el.text_style.as_ref();
        let orig = el.orig_text_style.as_ref();
        let edited_face = style
            .filter(|t| orig.is_some_and(|o| o.typeface != t.typeface))
            .and_then(|t| t.typeface.clone());
        let edited_size = style
            .filter(|t| orig.is_some_and(|o| o.font_size != t.font_size))
            .and_then(|t| t.font_size);
        let mut shown = crate::edit::range::shown_fonts(el, range);
        // An empty placeholder or text box shows what typed text would take.
        if shown.is_empty() && el.text_body {
            shown = crate::edit::range::shown_fonts(el, Some((0, 0)));
        }
        if shown.is_empty() {
            return (None, None);
        }
        fonts.extend(
            shown
                .into_iter()
                .map(|(face, size)| (edited_face.clone().or(face), edited_size.or(size))),
        );
    }
    let face = fonts
        .first()
        .and_then(|(f, _)| f.clone())
        .filter(|f| fonts.iter().all(|(x, _)| x.as_deref() == Some(f.as_str())));
    let pt = fonts
        .first()
        .and_then(|(_, p)| *p)
        .filter(|p| {
            fonts
                .iter()
                .all(|(_, x)| x.is_some_and(|v| (v - p).abs() < 1e-6))
        })
        .map(|px| (px * 72.0 / 96.0 * 100.0).round() / 100.0);
    (face, pt)
}

/// PowerPoint's Increase / Decrease Font Size steps, in points: the sizes of its Font Size list (the ribbon's list
/// shows the same ones).
const SHAPE_FONT_SIZES_PT: &[f64] = &[
    8.0, 9.0, 10.0, 10.5, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 24.0, 28.0, 32.0, 36.0, 40.0, 44.0,
    48.0, 54.0, 60.0, 66.0, 72.0, 80.0, 88.0, 96.0,
];

/// A size within this many points of a step counts as that step (`pt * 96/72 * 72/96` is not exact in floats, and
/// a 14 pt run must step to 16, not to 14 again).
const SIZE_STEP_TOLERANCE_PT: f64 = 1e-6;

/// Next shape font size in CSS px. `current_px` is the editor's stored size (`pt * 96/72`).
pub fn step_shape_font_px(current_px: Option<f64>, grow: bool) -> f64 {
    let pt = current_px
        .filter(|n| n.is_finite() && *n > 0.0)
        .map(|px| px * 72.0 / 96.0)
        .unwrap_or(DEFAULT_SHAPE_FONT_PT);
    let next = if grow {
        SHAPE_FONT_SIZES_PT
            .iter()
            .copied()
            .find(|s| *s > pt + SIZE_STEP_TOLERANCE_PT)
            .unwrap_or_else(|| (pt + 10.0).min(409.0))
    } else {
        SHAPE_FONT_SIZES_PT
            .iter()
            .rev()
            .copied()
            .find(|s| *s < pt - SIZE_STEP_TOLERANCE_PT)
            .unwrap_or_else(|| (pt - 1.0).max(1.0))
    };
    next * (96.0 / 72.0)
}

/// Authored outline for `home.shape-outline`.
const SHAPE_OUTLINE: &str = "00B050";
const SHAPE_OUTLINE_PX: f64 = 1.5;

/// Shape Effects > Shadow, Shape Fill > Transparency and Shape Styles (#1285): planned shape by shape, one undo step.
const EFFECT_COMMANDS: &[&str] = &[
    "format.text-outline",
    "format.text-shadow",
    "format.wordart-style",
    "format.shadow",
    "format.transparency",
    "format.line-transparency",
    "format.shape-style",
    "format.gradient",
];

/// The rows of the Shape Styles gallery, top to bottom.
pub const SHAPE_STYLE_ROWS: &[&str] = &[
    "outline",
    "fill",
    "light-outline",
    "subtle",
    "moderate",
    "intense",
];

/// One Shape Styles cell: the theme colours (as `edit::color` encodes them) and the shadow it gives a shape.
struct ShapeStyle {
    fill: String,
    line: Option<String>,
    text: (&'static str, Option<u64>, Option<u64>),
    shadow: &'static str,
}

impl ShapeStyle {
    /// `<row>:<colour>`: a row of [`SHAPE_STYLE_ROWS`] and `dark` (Black, Dark 1) or `accent1` to `accent6`.
    fn parse(value: &str) -> Option<Self> {
        let (row, col) = value.split_once(':')?;
        let main: &'static str = match col {
            "dark" | "tx1" => "tx1",
            "accent1" => "accent1",
            "accent2" => "accent2",
            "accent3" => "accent3",
            "accent4" => "accent4",
            "accent5" => "accent5",
            "accent6" => "accent6",
            _ => return None,
        };
        let c = |m: Option<u64>, o: Option<u64>| color::encode_scheme(main, m, o);
        let light = color::encode_scheme("bg1", None, None);
        Some(match row {
            "outline" => Self {
                fill: light,
                line: Some(c(None, None)),
                text: ("tx1", None, None),
                shadow: "none",
            },
            "fill" => Self {
                fill: c(None, None),
                line: Some(c(Some(50_000), None)),
                text: ("bg1", None, None),
                shadow: "none",
            },
            "light-outline" => Self {
                fill: c(None, None),
                line: Some(light),
                text: ("bg1", None, None),
                shadow: "none",
            },
            "subtle" => Self {
                fill: c(Some(20_000), Some(80_000)),
                line: Some(c(None, None)),
                text: (main, Some(75_000), None),
                shadow: "none",
            },
            "moderate" => Self {
                fill: c(None, None),
                line: None,
                text: ("bg1", None, None),
                shadow: "outer-bottom",
            },
            "intense" => Self {
                fill: c(Some(75_000), None),
                line: None,
                text: ("bg1", None, None),
                shadow: "outer-bottom-right",
            },
            _ => return None,
        })
    }
}

/// The value of an effect command: `value` (the ribbon's `id=value`) or the named key.
fn effect_value(id: &str, args: &Value, key: &str) -> Result<String, EditError> {
    args.get(key)
        .or_else(|| args.get("value"))
        .and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .ok_or_else(|| {
            EditError::refused(
                "effect_value_missing",
                format!("{id} needs a {key} (or value)"),
            )
        })
}

/// Shape Effects > Shadow: a preset's name (`preset` or `value`), or the numbers of the Format Shape pane, any of
/// `blur` and `distance` (points), `angle` (degrees), `size` and `transparency` (percent), `type` (`outer` / `inner`) and
/// a colour (`color`, or `scheme` with `lumMod` / `lumOff`). A number that is not given is the preset's, or that of
/// Offset: Bottom Right.
fn shadow_arg(id: &str, args: &Value) -> Result<String, EditError> {
    use crate::edit::effects::{shadow_preset, shadow_spec, ShadowSpec};
    let bad = |m: String| EditError::refused("shadow_invalid", format!("{id}: {m}"));
    const NUMBERS: [&str; 6] = ["blur", "distance", "angle", "size", "transparency", "type"];
    const COLOUR: [&str; 4] = ["color", "scheme", "lumMod", "lumOff"];
    let custom = NUMBERS
        .iter()
        .chain(&COLOUR)
        .any(|k| args.get(k).is_some_and(|v| !v.is_null()));
    let named = args
        .get("preset")
        .or_else(|| args.get("value"))
        .is_some_and(|v| !v.is_null());
    let name = if named || !custom {
        let name = effect_value(id, args, "preset")?;
        if name != "none" && shadow_spec(&name).is_none() {
            return Err(EditError::refused(
                "shadow_unknown",
                format!("{id}: no shadow called {name}"),
            ));
        }
        name
    } else {
        "outer-bottom-right".to_owned()
    };
    if !custom || name == "none" {
        return Ok(name);
    }
    let mut spec = shadow_spec(&name)
        .or_else(|| shadow_preset("outer-bottom-right").map(ShadowSpec::from))
        .ok_or_else(|| bad("no shadow to start from".to_owned()))?;
    let number = |key: &str, from: f64, to: f64| -> Result<Option<f64>, EditError> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v
                .as_f64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
                .filter(|n| (from..=to).contains(n))
                .map(Some)
                .ok_or_else(|| bad(format!("{key} is a number from {from} to {to}, not {v}"))),
        }
    };
    if let Some(kind) = args.get("type").and_then(Value::as_str) {
        spec.outer = match kind {
            "outer" => true,
            "inner" => false,
            other => return Err(bad(format!("type is outer or inner, not {other}"))),
        };
    }
    if let Some(pt) = number("blur", 0.0, 100.0)? {
        spec.blur = (pt * EMU_PER_POINT).round() as i64;
    }
    if let Some(pt) = number("distance", 0.0, 200.0)? {
        spec.dist = (pt * EMU_PER_POINT).round() as i64;
    }
    if let Some(deg) = number("angle", 0.0, 360.0)? {
        spec.dir = (deg.rem_euclid(360.0) * 60_000.0).round() as i64 % 21_600_000;
    }
    if let Some(pct) = number("size", 1.0, 200.0)? {
        spec.size = (pct * 1000.0).round() as i64;
    }
    if let Some(pct) = number("transparency", 0.0, 100.0)? {
        spec.alpha = 100_000 - (pct * 1000.0).round() as i64;
    }
    let picked: serde_json::Map<String, Value> = COLOUR
        .iter()
        .filter_map(|k| {
            args.get(k)
                .filter(|v| !v.is_null())
                .map(|v| ((*k).to_owned(), v.clone()))
        })
        .collect();
    if let Some(color::ColorArgs {
        paint: Some(color::Paint::Color(c)),
        ..
    }) = color::parse(id, &Value::Object(picked), color::FONT_COLOR)?
    {
        spec.color = Some(c);
    }
    Ok(spec.encode())
}

/// The address Insert > Link (#558) writes: `url` (or `address` / `value`), or `""` for `remove`. Web and mail addresses
/// only (`http`, `https`, `mailto`); a bare `www.` address gets `https://`. Anything else (`javascript:`, `file:`, a slide
/// jump) is refused, so a deck never carries a link that runs code or reaches the reader's disk.
fn link_arg(id: &str, args: &Value) -> Result<String, EditError> {
    if args.get("remove").and_then(Value::as_bool) == Some(true) {
        return Ok(String::new());
    }
    let raw = ["url", "address", "value"]
        .iter()
        .find_map(|k| args.get(*k).and_then(Value::as_str))
        .or_else(|| args.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if raw.is_empty() {
        return Err(EditError::refused(
            "link_address_missing",
            format!("{id} needs an address (`url`), or `remove: true` to unlink"),
        ));
    }
    if raw.chars().any(|c| c.is_control() || c == ' ') {
        return Err(EditError::refused(
            "link_address_invalid",
            format!("{id}: an address has no spaces or control characters"),
        ));
    }
    // A slide of the deck, as `slide_link::resolve_args` left it.
    if crate::edit::slide_link::action_of(raw).is_some() {
        return Ok(raw.to_owned());
    }
    let lower = raw.to_ascii_lowercase();
    let url = if lower.starts_with("www.") {
        format!("https://{raw}")
    } else {
        raw.to_owned()
    };
    let lower = url.to_ascii_lowercase();
    let ok = ["http://", "https://"]
        .iter()
        .any(|p| lower.starts_with(p) && lower.len() > p.len())
        || (lower.starts_with("mailto:") && lower.len() > "mailto:".len());
    if !ok {
        return Err(EditError::refused(
            "link_scheme",
            format!("{id}: links go to web (http, https) or mail (mailto) addresses or to a slide, not {raw}"),
        ));
    }
    Ok(url)
}

/// A WordArt style by name, or the refusal that lists them.
fn wordart_of(
    id: &str,
    name: &str,
) -> Result<&'static crate::edit::effects::WordArtStyle, EditError> {
    crate::edit::effects::wordart_style(name).ok_or_else(|| {
        EditError::refused(
            "wordart_unknown",
            format!(
                "{id}: no WordArt style called {name} (one of {})",
                crate::edit::effects::WORDART_STYLES
                    .iter()
                    .map(|s| s.name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
    })
}

/// A WordArt style's outline as the element's `text_outline` value.
fn wordart_outline(style: &crate::edit::effects::WordArtStyle) -> String {
    style
        .outline
        .map_or_else(|| "none".to_owned(), |(c, w)| format!("{w}:{c}"))
}

/// An encoded colour as a colour command's arguments (`color`, or `scheme` with `lumMod` / `lumOff`).
fn color_args_of(encoded: &str) -> Value {
    match color::scheme_parts(encoded) {
        Some((name, lum_mod, lum_off)) => {
            let mut v = json!({ "scheme": name });
            if let Some(m) = lum_mod {
                v["lumMod"] = json!(m);
            }
            if let Some(o) = lum_off {
                v["lumOff"] = json!(o);
            }
            v
        }
        None => json!({ "color": encoded }),
    }
}

/// WordArt Styles > Text Outline: `none`, or a colour with an optional `weight` in points (default 3/4 pt), as the
/// element's `text_outline` value (`<width EMU>:<colour>`). A weight alone (the Weight submenu) keeps the outline's
/// colour, or outlines in the text colour 1 where there is none yet.
fn text_outline_of(id: &str, args: &Value, current: Option<&str>) -> Result<String, EditError> {
    let parsed = color::parse(id, args, color::SHAPE_OUTLINE)?.ok_or_else(|| {
        EditError::refused(
            "text_outline_args",
            format!("{id}: give a colour (color or scheme) or none, and optionally a weight"),
        )
    })?;
    match parsed.paint {
        Some(color::Paint::None) => Ok("none".to_owned()),
        Some(color::Paint::Color(c)) => {
            // The weight is in CSS px here (1 pt = 4/3 px); 9525 EMU = 3/4 pt.
            let emu = parsed
                .weight_px
                .map_or(9_525, |px| (px * 9_525.0).round().max(1.0) as u32);
            Ok(format!("{emu}:{c}"))
        }
        None => match parsed.weight_px {
            Some(px) => {
                let colour = current
                    .and_then(|c| c.split_once(':'))
                    .map_or("scheme:tx1", |(_, c)| c);
                Ok(format!(
                    "{}:{colour}",
                    (px * 9_525.0).round().max(1.0) as u32
                ))
            }
            None => Err(EditError::refused(
                "text_outline_args",
                format!("{id}: give a colour (color or scheme) or none"),
            )),
        },
    }
}

/// The commands that act on the selected shapes. With nothing selected they are refused (never aimed at the slide's
/// first shape), and the ribbon disables them.
pub const SELECTION_COMMANDS: &[&str] = &[
    "home.bold",
    "home.italic",
    "home.underline",
    "home.strikethrough",
    "home.double-strike",
    "home.small-caps",
    "home.caps",
    "home.align-left",
    "home.align-center",
    "home.align-right",
    "home.align-justify",
    "home.bullets",
    "home.numbering",
    "home.font-size",
    "home.grow-font",
    "home.shrink-font",
    "home.font-color",
    "home.indent",
    "home.outdent",
    "home.line-spacing",
    "home.subscript",
    "home.superscript",
    "home.font-name",
    "home.highlight",
    "home.char-spacing",
    "home.change-case",
    "home.clear-format",
    "insert.link",
    "home.shape-fill",
    "home.shape-outline",
    "home.shape-dash",
    "format.text-outline",
    "format.text-shadow",
    "format.wordart-style",
    "format.shadow",
    "format.transparency",
    "format.line-transparency",
    "format.shape-style",
    "format.gradient",
    "format.picture-fill",
    "home.duplicate",
    "home.delete",
    "home.bring-forward",
    "home.send-backward",
    "home.bring-to-front",
    "home.send-to-back",
    "home.group",
    "home.ungroup",
    "arrange.align-left",
    "arrange.align-center",
    "arrange.align-right",
    "arrange.align-top",
    "arrange.align-middle",
    "arrange.align-bottom",
    "arrange.distribute-horizontal",
    "arrange.distribute-vertical",
    "arrange.rotate-right",
    "arrange.rotate-left",
    "arrange.flip-vertical",
    "arrange.flip-horizontal",
    "format.height",
    "format.width",
    "format.height-step",
    "format.width-step",
    "format.rotation",
    "format.lock-aspect",
    "format.position",
    "home.align-text",
    "home.text-direction",
    "format.autofit",
    "format.wrap-text",
    "format.text-margins",
    "home.columns",
    "picture.change",
    "picture.crop",
    "picture.crop-aspect",
    "picture.reset",
    "format.alt-text",
    "home.paragraph",
    "animations.effect",
    "animations.add",
    "animations.options",
    "animations.start",
    "animations.duration",
    "animations.delay",
    "animations.move-earlier",
    "animations.move-later",
    "animations.remove",
    "animations.reorder",
    "equation.edit",
    "smartart.text",
    "smartart.layout",
];

/// The Bullets gallery (#1425): a style name and its character. Any other single character is taken as it is.
pub const BULLET_STYLES: &[(&str, &str)] = &[
    ("filled-round", "•"),
    ("hollow-round", "o"),
    ("filled-square", "▪"),
    ("hollow-square", "□"),
    ("star", "❖"),
    ("arrow", "➢"),
    ("check", "✓"),
    ("dash", "–"),
];

/// `home.bullets` `value` (a [`BULLET_STYLES`] name or one character) or `home.numbering` `value` (an
/// `a:buAutoNum/@type` such as `arabicParenR`, or the gallery's `1)`-style label) with `startAt`.
fn list_style_arg(
    id: &str,
    value: &str,
    args: &Value,
) -> Result<crate::edit::text::ListStyle, EditError> {
    use crate::edit::text::ListStyle;
    if id == "home.bullets" {
        let c = BULLET_STYLES
            .iter()
            .find(|(name, _)| *name == value)
            .map_or(value, |(_, c)| c);
        return Ok(ListStyle::Bullet(c.to_owned()));
    }
    let scheme = match value {
        "1." => "arabicPeriod",
        "1)" => "arabicParenR",
        "(1)" => "arabicParenBoth",
        "I." => "romanUcPeriod",
        "i." => "romanLcPeriod",
        "A." => "alphaUcPeriod",
        "a." => "alphaLcPeriod",
        "A)" => "alphaUcParenR",
        "a)" => "alphaLcParenR",
        "(a)" => "alphaLcParenBoth",
        "i)" => "romanLcParenR",
        other => other,
    };
    let start_at = match args.get("startAt") {
        None | Some(Value::Null) => 1,
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| {
                EditError::refused(
                    "list_style_invalid",
                    format!("{id} `startAt` is a whole number from 1"),
                )
            })?,
    };
    Ok(ListStyle::Numbered {
        scheme: scheme.to_owned(),
        start_at,
    })
}

/// The Bullets and Numbering dialog's `size` (percent of the text, 25 to 400) and `color` (`RRGGBB`, `auto` for the
/// text's colour, or a theme colour as `scheme` with `lumMod` / `lumOff`) next to a `home.bullets` / `home.numbering`
/// pick. Absent keys leave the markers' own.
fn list_look_args(id: &str, args: &Value) -> Result<(Option<u32>, Option<String>), EditError> {
    let bad = |m: String| EditError::refused("list_style_invalid", format!("{id}: {m}"));
    let size = match args.get("size") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| crate::edit::text::LIST_SIZE_PCT.contains(n))
                .ok_or_else(
                    || bad("`size` is a whole percent of the text from 25 to 400".into()),
                )?,
        ),
    };
    if args.get("color").and_then(Value::as_str) == Some("auto") {
        if args.get("scheme").is_some() {
            return Err(bad("give `color` or `scheme`, not both".into()));
        }
        return Ok((
            size,
            Some(crate::edit::shapes::BULLET_COLOR_AUTO.to_owned()),
        ));
    }
    let picked = match args {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| matches!(k.as_str(), "color" | "scheme" | "lumMod" | "lumOff"))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        _ => Value::Null,
    };
    let color = match color::parse(id, &picked, color::FONT_COLOR)? {
        Some(color::ColorArgs {
            paint: Some(color::Paint::Color(c)),
            ..
        }) => Some(c),
        _ => None,
    };
    Ok((size, color))
}

/// Picture Format commands (#1424): enabled only when a picture is among the selected shapes.
const PICTURE_COMMANDS: &[&str] = &[
    "picture.change",
    "picture.crop",
    "picture.crop-aspect",
    "picture.reset",
];

/// The selected pictures, in selection order; refused when none is a picture.
/// Chart data from command args: `title` (string, or null for none), `categories` (strings) and `series`
/// (`[{name, values}]`, a value null for an empty cell). Keys not given keep what the chart has.
fn apply_chart_args(
    chart: &mut crate::edit::chart::NewChart,
    args: &Value,
) -> Result<(), EditError> {
    let bad = |m: &str| EditError::refused("chart_data_invalid", m.to_owned());
    match args.get("title") {
        None => {}
        Some(Value::Null) => chart.title = None,
        Some(Value::String(t)) => chart.title = Some(t.clone()),
        Some(_) => return Err(bad("`title` must be a string or null")),
    }
    if let Some(v) = args.get("categories") {
        let list = v
            .as_array()
            .ok_or_else(|| bad("`categories` must be a list"))?;
        chart.categories = list
            .iter()
            .map(|c| match c {
                Value::String(s) => Ok(s.clone()),
                Value::Number(n) => Ok(n.to_string()),
                _ => Err(bad("each category is a string")),
            })
            .collect::<Result<_, _>>()?;
    }
    if let Some(v) = args.get("series") {
        let list = v.as_array().ok_or_else(|| bad("`series` must be a list"))?;
        chart.series = list
            .iter()
            .map(|s| {
                let name = s
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| bad("each series needs a `name`"))?;
                let values = s
                    .get("values")
                    .and_then(Value::as_array)
                    .ok_or_else(|| bad("each series needs `values`"))?
                    .iter()
                    .map(|x| match x {
                        Value::Null => Ok(None),
                        Value::Number(n) => n
                            .as_f64()
                            .filter(|f| f.is_finite())
                            .map(Some)
                            .ok_or_else(|| bad("values are numbers")),
                        _ => Err(bad("values are numbers or null")),
                    })
                    .collect::<Result<_, _>>()?;
                Ok(crate::edit::chart::ChartSeries {
                    name: name.to_owned(),
                    values,
                })
            })
            .collect::<Result<_, EditError>>()?;
    }
    Ok(())
}

/// How a Picture Format > Adjust command changes one picture's adjustments; a bad argument is refused up front.
fn picture_adjust_change(
    id: &str,
    args: &Value,
) -> Result<
    Box<dyn Fn(crate::picture_adjust::PictureAdjust) -> crate::picture_adjust::PictureAdjust>,
    EditError,
> {
    use crate::picture_adjust::WASHOUT;
    let bad = |msg: String| EditError::refused("picture_adjust_invalid", msg);
    // A number, or text holding one ("20", "20%"); `args` itself when the command is `id=<n>`.
    let number = |v: &Value| -> Option<f64> {
        match v {
            Value::Number(n) => n.as_f64(),
            Value::String(t) => t.trim().trim_end_matches('%').trim().parse::<f64>().ok(),
            _ => None,
        }
        .filter(|n| n.is_finite())
    };
    let pct = |k: &str, lo: f64, hi: f64| -> Result<Option<i32>, EditError> {
        let v = match args.get(k) {
            None | Some(Value::Null) => return Ok(None),
            Some(v) => v,
        };
        let n = number(v).ok_or_else(|| bad(format!("{id}: `{k}` must be a number of percent")))?;
        if !(lo..=hi).contains(&n) {
            return Err(bad(format!("{id}: `{k}` must be {lo}% to {hi}%")));
        }
        Ok(Some((n * 1000.0).round() as i32))
    };
    match id {
        "picture.corrections" => {
            let bright = pct("brightness", -100.0, 100.0)?;
            let contrast = pct("contrast", -100.0, 100.0)?;
            if bright.is_none() && contrast.is_none() {
                return Err(bad(format!(
                    "{id} needs `brightness` or `contrast`, in percent"
                )));
            }
            Ok(Box::new(move |mut a| {
                if let Some(b) = bright {
                    a.bright = b;
                }
                if let Some(c) = contrast {
                    a.contrast = c;
                }
                a
            }))
        }
        "picture.color" => {
            let mode = args
                .get("value")
                .or(Some(args))
                .and_then(Value::as_str)
                .map(|m| m.trim().to_ascii_lowercase())
                .unwrap_or_default();
            let mode = match mode.as_str() {
                "color" | "none" | "no-recolor" => 0,
                "grayscale" => 1,
                "washout" => 2,
                "blackwhite" | "black-and-white" => 3,
                _ => {
                    return Err(bad(format!(
                        "{id} takes `value`: color, grayscale, washout or blackwhite"
                    )))
                }
            };
            Ok(Box::new(move |mut a| {
                let was_washout = a.is_washout();
                a.grayscale = mode == 1;
                a.bilevel = (mode == 3).then_some(50_000);
                if mode == 2 {
                    (a.bright, a.contrast) = WASHOUT;
                } else if was_washout {
                    (a.bright, a.contrast) = (0, 0);
                }
                a
            }))
        }
        _ => {
            let v = args.get("value").unwrap_or(args);
            let n = number(v)
                .filter(|n| (0.0..=100.0).contains(n))
                .ok_or_else(|| bad(format!("{id} takes `value`, 0% to 100%")))?;
            let amt = 100_000 - (n * 1000.0).round() as i32;
            Ok(Box::new(move |mut a| {
                a.alpha = (amt < 100_000).then_some(amt);
                a
            }))
        }
    }
}

fn picture_targets(
    session: &EditSession<PptxHost, EditHistory>,
    selection: &SelectionState,
    id: &str,
) -> Result<Vec<String>, EditError> {
    let slide = session
        .host
        .slide(selection.slide_index)
        .map_err(|message| EditError::Other { message })?;
    let ids: Vec<String> = selection
        .element_ids
        .iter()
        .filter(|sid| {
            slide
                .elements
                .iter()
                .any(|e| e.id == **sid && e.type_ == "picture")
        })
        .cloned()
        .collect();
    if ids.is_empty() {
        return Err(EditError::refused(
            "not_a_picture",
            format!("{id}: select a picture first"),
        ));
    }
    Ok(ids)
}

/// `picture.crop` sides in percent of the whole image (`left`, `top`, `right`, `bottom`); a side not given keeps
/// its current crop. `keepBox` moves the image behind the box instead of moving the box's edges.
fn crop_arg(args: &Value, current: [f64; 4]) -> Result<[f64; 4], EditError> {
    if !["left", "top", "right", "bottom"]
        .iter()
        .any(|k| args.get(*k).is_some_and(|v| !v.is_null()))
    {
        return Err(EditError::refused(
            "crop_invalid",
            "picture.crop needs at least one of `left`, `top`, `right`, `bottom` (percent of the image)",
        ));
    }
    let mut out = current;
    for (i, key) in ["left", "top", "right", "bottom"].iter().enumerate() {
        match args.get(*key) {
            None | Some(Value::Null) => {}
            Some(v) => {
                let pct = v.as_f64().filter(|n| n.is_finite()).ok_or_else(|| {
                    EditError::refused(
                        "crop_invalid",
                        format!("picture.crop `{key}` must be a number of percent"),
                    )
                })?;
                out[i] = pct / 100.0;
            }
        }
    }
    Ok(out)
}

/// `picture.crop-aspect` `W:H` (e.g. `16:9`, `1:1`): the centred crop of the whole image at that shape.
fn aspect_crop(value: &str, frame_w: f64, frame_h: f64) -> Result<[f64; 4], EditError> {
    let bad = || {
        EditError::refused(
            "crop_invalid",
            format!("picture.crop-aspect takes a shape like 16:9 or 1:1, not {value:?}"),
        )
    };
    let (w, h) = value.split_once(':').ok_or_else(bad)?;
    let (w, h): (f64, f64) = (
        w.trim().parse().map_err(|_| bad())?,
        h.trim().parse().map_err(|_| bad())?,
    );
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return Err(bad());
    }
    let want = w / h;
    let have = frame_w / frame_h;
    Ok(if have > want {
        let side = (1.0 - want / have) / 2.0;
        [side, 0.0, side, 0.0]
    } else {
        let side = (1.0 - have / want) / 2.0;
        [0.0, side, 0.0, side]
    })
}

/// What a command asks of each shape it is applied to. A shape that cannot take it is skipped when several are
/// selected, and the command is refused when none of them can.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Needs {
    /// Text: character formats and paragraph alignment.
    Text,
    Fill,
    Outline,
    /// Arrowheads: only a line or connector has ends.
    Arrows,
    /// A frame that can turn and flip.
    Frame,
    /// Shape Effects > Shadow: a shape, text box, line or picture.
    Shadow,
    Anything,
}

impl Needs {
    /// Why command `id` was refused when no selected shape meets this need.
    fn refusal(self, id: &str) -> String {
        match self {
            Self::Text => format!("{id}: none of the selected shapes can hold text."),
            Self::Fill => format!("{id}: none of the selected shapes can take a fill."),
            Self::Outline => format!("{id}: none of the selected shapes can take an outline."),
            Self::Arrows => format!(
                "{id}: arrowheads apply to lines and connectors, and what is selected is not one."
            ),
            Self::Frame => format!("{id}: none of the selected shapes can be rotated or flipped."),
            Self::Shadow => format!("{id}: none of the selected shapes can take a shadow."),
            Self::Anything => format!("{id}: none of the selected shapes can take it."),
        }
    }
}

/// The need of command `id` with `args`, `None` for a command that is not aimed shape by shape.
fn needs_of(id: &str, args: &Value) -> Result<Option<Needs>, EditError> {
    Ok(Some(match id {
        "insert.link" => Needs::Anything,
        _ if RANGE_STYLE_COMMANDS.contains(&id) => Needs::Text,
        "home.align-left" | "home.align-center" | "home.align-right" | "home.align-justify" => {
            Needs::Text
        }
        "home.align-text"
        | "home.text-direction"
        | "format.autofit"
        | "format.wrap-text"
        | "format.text-margins"
        | "home.columns" => Needs::Text,
        "home.shape-fill"
        | "format.transparency"
        | "format.shape-style"
        | "format.gradient"
        | "format.picture-fill" => Needs::Fill,
        "format.shadow" => Needs::Shadow,
        "format.line-transparency" => Needs::Outline,
        "format.text-outline" | "format.text-shadow" | "format.wordart-style" => Needs::Text,
        "home.shape-outline" | "home.shape-dash" => {
            let accepts = if id == "home.shape-dash" {
                color::SHAPE_DASH
            } else {
                color::SHAPE_OUTLINE
            };
            let ends = color::parse(id, args, accepts)?
                .is_some_and(|c| c.head_end.is_some() || c.tail_end.is_some());
            if ends {
                Needs::Arrows
            } else {
                Needs::Outline
            }
        }
        "arrange.rotate-right"
        | "arrange.rotate-left"
        | "arrange.flip-vertical"
        | "arrange.flip-horizontal" => Needs::Frame,
        "home.bring-forward"
        | "home.send-backward"
        | "home.bring-to-front"
        | "home.send-to-back" => Needs::Anything,
        _ => return Ok(None),
    }))
}

/// Whether `el` can take what `needs` asks.
fn supports(el: &EditableElement, needs: Needs) -> bool {
    let line = crate::render::is_open_line_preset(el.shape_type.as_deref());
    match needs {
        // A line carries no text and no fill; a picture, table, chart or group has neither a text body nor a fill of
        // its own to set here.
        Needs::Text | Needs::Fill => matches!(el.type_.as_str(), "text" | "shape") && !line,
        Needs::Outline => matches!(
            el.type_.as_str(),
            "text" | "shape" | "connector" | "picture"
        ),
        Needs::Arrows => el.type_ == "connector" || line,
        Needs::Shadow => matches!(
            el.type_.as_str(),
            "text" | "shape" | "connector" | "picture"
        ),
        Needs::Frame => !matches!(
            el.type_.as_str(),
            "table" | "chart" | "smartArt" | "ole" | "contentPart"
        ),
        Needs::Anything => true,
    }
}

/// The selected shapes (selection order) that can take `needs`; refused when there are none.
fn command_targets(
    session: &EditSession<PptxHost, EditHistory>,
    selection: &SelectionState,
    id: &str,
    needs: Needs,
) -> Result<Vec<String>, EditError> {
    let slide = session
        .host
        .slide(selection.slide_index)
        .map_err(|message| EditError::Other { message })?;
    let targets: Vec<String> = selection
        .element_ids
        .iter()
        .filter(|sid| {
            slide
                .elements
                .iter()
                .find(|e| e.id == **sid)
                .is_some_and(|el| supports(el, needs))
        })
        .cloned()
        .collect();
    if targets.is_empty() {
        return Err(EditError::refused("no_applicable_shape", needs.refusal(id)));
    }
    Ok(targets)
}

/// Whether command `id` has something to act on among the selected shapes `ids` of `slide`: what the ribbon enables it
/// by. A selected table counts for text formats (they go to the cell the caret is in). `true` for a command that is
/// not aimed shape by shape, once anything is selected.
pub fn command_applies(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    ids: &[&str],
    id: &str,
) -> bool {
    if ids.is_empty() {
        return false;
    }
    if PICTURE_COMMANDS.contains(&id) {
        return session.host.slide(slide).is_ok_and(|s| {
            ids.iter().any(|sid| {
                s.elements
                    .iter()
                    .any(|e| e.id == *sid && e.type_ == "picture")
            })
        });
    }
    // The Size boxes need a shape that is not a table.
    if crate::editor::format::FORMAT_COMMANDS.contains(&id) {
        return crate::editor::format::format_applies(session, slide, ids);
    }
    // A malformed argument cannot reach here (the ribbon sends none): treat it as "no need" and let the command refuse.
    let Ok(Some(needs)) = needs_of(id, &Value::Null) else {
        return true;
    };
    let Ok(s) = session.host.slide(slide) else {
        return false;
    };
    // A selected id the slide does not list (the painted deck names a shape added this session differently) cannot be
    // judged: leave the command enabled, the command itself refuses if there is really nothing to act on.
    ids.iter().any(|sid| {
        s.elements
            .iter()
            .find(|e| e.id == *sid)
            .is_none_or(|el| supports(el, needs) || (needs == Needs::Text && el.type_ == "table"))
    })
}
use crate::edit::host::EditableElement;
use crate::edit::shapes::register_shape_commands;
use crate::edit::table::{
    register_table_commands, BorderSet, CellAnchor, CellEdge, CellFill, CellSize,
};
use crate::edit::text::register_text_commands;
use crate::editor::selection::SelectionState;

#[derive(Debug, Clone)]
pub struct CommandMeta {
    pub id: &'static str,
    pub label: &'static str,
    pub shortcut: Option<&'static str>,
    pub editing: bool,
}

macro_rules! pptx_cmd {
    ($id:expr, $label:expr, $shortcut:expr, $editing:expr) => {
        CommandMeta {
            id: $id,
            label: $label,
            shortcut: $shortcut,
            editing: $editing,
        }
    };
}

/// Stable chrome ids for the pptx editor shell (ribbon + shortcuts + API).
pub const PPTX_EDITOR_COMMANDS: &[CommandMeta] = &[
    pptx_cmd!("file.save", "Save", Some("Ctrl+S"), true),
    pptx_cmd!("edit.undo", "Undo", Some("Ctrl+Z"), true),
    pptx_cmd!("edit.redo", "Redo", Some("Ctrl+Y"), true),
    pptx_cmd!("home.bold", "Bold", Some("Ctrl+B"), true),
    pptx_cmd!("home.italic", "Italic", Some("Ctrl+I"), true),
    pptx_cmd!("home.underline", "Underline", Some("Ctrl+U"), true),
    pptx_cmd!("home.strikethrough", "Strikethrough", Some("Ctrl+5"), true),
    pptx_cmd!("home.double-strike", "Double Strikethrough", None, true),
    pptx_cmd!("home.small-caps", "Small Caps", None, true),
    pptx_cmd!("home.caps", "All Caps", None, true),
    pptx_cmd!("home.align-left", "Align Left", Some("Ctrl+L"), true),
    pptx_cmd!("home.align-center", "Center", Some("Ctrl+E"), true),
    pptx_cmd!("home.align-right", "Align Right", Some("Ctrl+R"), true),
    pptx_cmd!("home.align-justify", "Justify", Some("Ctrl+J"), true),
    pptx_cmd!("home.bullets", "Bullets", None, true),
    pptx_cmd!("home.numbering", "Numbering", None, true),
    pptx_cmd!("home.font-size", "Font Size", None, true),
    pptx_cmd!("home.grow-font", "Grow Font", Some("Ctrl+Shift+>"), true),
    pptx_cmd!(
        "home.shrink-font",
        "Shrink Font",
        Some("Ctrl+Shift+<"),
        true
    ),
    pptx_cmd!("home.font-color", "Font Color", None, true),
    pptx_cmd!("home.indent", "Increase Indent", None, true),
    pptx_cmd!("home.outdent", "Decrease Indent", None, true),
    // Alt+Shift+Up / Down: the paragraphs the caret or the selection touches go past the one above or below.
    pptx_cmd!("home.move-paragraph-up", "Move Paragraph Up", None, true),
    pptx_cmd!(
        "home.move-paragraph-down",
        "Move Paragraph Down",
        None,
        true
    ),
    pptx_cmd!("home.line-spacing", "Line Spacing", None, true),
    pptx_cmd!("home.subscript", "Subscript", None, true),
    pptx_cmd!("home.superscript", "Superscript", None, true),
    pptx_cmd!("home.font-name", "Font", None, true),
    pptx_cmd!("home.highlight", "Text Highlight Color", None, true),
    pptx_cmd!("home.char-spacing", "Character Spacing", None, true),
    pptx_cmd!("home.change-case", "Change Case", None, true),
    pptx_cmd!("home.clear-format", "Clear All Formatting", None, true),
    // Insert > Link (#558): the selected text, or with shapes selected each shape, links to a web or mail address,
    // or to a slide of the deck (`slide`: next, previous, first, last, end, or a slide number); `remove` unlinks.
    pptx_cmd!("insert.link", "Link", Some("Ctrl+K"), true),
    pptx_cmd!("home.shape-fill", "Shape Fill", None, true),
    pptx_cmd!("home.shape-outline", "Shape Outline", None, true),
    // Shape Effects > Shadow, Shape Fill > Transparency and the Shape Styles gallery (#1285): every selected shape
    // that can take them, one undo step.
    pptx_cmd!("format.shadow", "Shadow", None, true),
    pptx_cmd!("format.text-outline", "Text Outline", None, true),
    pptx_cmd!("format.text-shadow", "Text Shadow", None, true),
    pptx_cmd!("format.wordart-style", "WordArt Styles", None, true),
    pptx_cmd!("insert.wordart", "WordArt", None, true),
    // Insert > Equation (#1441): `linear` is the equation as typed in Office's linear format (`x=(-b±√(b^2-4ac))/2a`),
    // or `builtin` names one of the gallery's (`Quadratic Formula`); a text box holding it goes on the slide.
    pptx_cmd!("insert.equation", "Equation", None, true),
    // The selected equation becomes `linear`, as one undo step.
    pptx_cmd!("equation.edit", "Edit Equation", None, true),
    // Insert > SmartArt (#1442): `layout` (Basic Block List, Vertical Block List, Basic Process, Basic Cycle,
    // Organization Chart, Basic Venn) and `text`, the outline a line an item with a tab per level (or `items`).
    pptx_cmd!("insert.smartart", "SmartArt", None, true),
    // The Text Pane: the selected diagram's outline becomes `text` (or `items`).
    pptx_cmd!("smartart.text", "Text Pane", None, true),
    // SmartArt Design > Layouts: the selected diagram takes `value`'s layout, keeping its text.
    pptx_cmd!("smartart.layout", "Change Layout", None, true),
    pptx_cmd!("format.transparency", "Fill Transparency", None, true),
    pptx_cmd!("format.line-transparency", "Line Transparency", None, true),
    pptx_cmd!("format.shape-style", "Shape Styles", None, true),
    pptx_cmd!("format.gradient", "Gradient Fill", None, true),
    // Shape Fill > Picture: `data` is the image file as base64; every selected shape takes it, one undo step.
    pptx_cmd!("format.picture-fill", "Picture Fill", None, true),
    pptx_cmd!("home.shape-dash", "Dashed Outline", None, true),
    pptx_cmd!("home.layout", "Layout", None, true),
    // Home > Slides > Reset: placeholders back to the layout's place, size and character format.
    pptx_cmd!("home.reset-slide", "Reset", None, true),
    pptx_cmd!("home.duplicate", "Duplicate", Some("Ctrl+D"), true),
    pptx_cmd!("home.delete", "Delete", Some("Delete"), true),
    pptx_cmd!("home.select-all", "Select All", Some("Ctrl+A"), false),
    pptx_cmd!("home.bring-forward", "Bring Forward", None, true),
    pptx_cmd!("home.send-backward", "Send Backward", None, true),
    pptx_cmd!("home.bring-to-front", "Bring to Front", None, true),
    pptx_cmd!("home.send-to-back", "Send to Back", None, true),
    pptx_cmd!("home.group", "Group", Some("Ctrl+G"), true),
    pptx_cmd!("home.ungroup", "Ungroup", Some("Ctrl+Shift+G"), true),
    pptx_cmd!("arrange.align-left", "Align Left", None, true),
    pptx_cmd!("arrange.align-center", "Align Center", None, true),
    pptx_cmd!("arrange.align-right", "Align Right", None, true),
    pptx_cmd!("arrange.align-top", "Align Top", None, true),
    pptx_cmd!("arrange.align-middle", "Align Middle", None, true),
    pptx_cmd!("arrange.align-bottom", "Align Bottom", None, true),
    pptx_cmd!(
        "arrange.distribute-horizontal",
        "Distribute Horizontally",
        None,
        true
    ),
    pptx_cmd!(
        "arrange.distribute-vertical",
        "Distribute Vertically",
        None,
        true
    ),
    pptx_cmd!("arrange.rotate-right", "Rotate Right 90°", None, true),
    pptx_cmd!("arrange.rotate-left", "Rotate Left 90°", None, true),
    pptx_cmd!("arrange.flip-vertical", "Flip Vertical", None, true),
    pptx_cmd!("arrange.flip-horizontal", "Flip Horizontal", None, true),
    pptx_cmd!("format.height", "Shape Height", None, true),
    pptx_cmd!("format.width", "Shape Width", None, true),
    pptx_cmd!("format.height-step", "Step Shape Height", None, true),
    pptx_cmd!("format.width-step", "Step Shape Width", None, true),
    pptx_cmd!("format.rotation", "Shape Rotation", None, true),
    pptx_cmd!("format.lock-aspect", "Lock Aspect Ratio", None, true),
    pptx_cmd!("format.position", "Move Object", None, true),
    pptx_cmd!("home.align-text", "Align Text", None, true),
    pptx_cmd!("home.text-direction", "Text Direction", None, true),
    pptx_cmd!("format.autofit", "AutoFit Text", None, true),
    pptx_cmd!("format.wrap-text", "Wrap Text in Shape", None, true),
    pptx_cmd!("format.text-margins", "Text Box Margins", None, true),
    // Home > Paragraph > Columns: `value` 1 to 16, `spacing` the gap in points (More Columns…).
    pptx_cmd!("home.columns", "Columns", None, true),
    pptx_cmd!("picture.change", "Change Picture", None, true),
    pptx_cmd!("picture.crop", "Crop", None, true),
    pptx_cmd!("picture.crop-aspect", "Crop to Aspect Ratio", None, true),
    pptx_cmd!("picture.reset", "Reset Picture", None, true),
    // Picture Format > Adjust: `{brightness?, contrast?}` in percent (-100..100), `{value: color|grayscale|washout|
    // blackwhite}`, and `{value}` transparency in percent (0..100). Every selected picture, one undo step.
    pptx_cmd!("picture.corrections", "Corrections", None, true),
    pptx_cmd!("picture.color", "Color", None, true),
    pptx_cmd!("picture.transparency", "Picture Transparency", None, true),
    pptx_cmd!("format.alt-text", "Alt Text", None, true),
    pptx_cmd!("home.paragraph", "Paragraph", None, true),
    pptx_cmd!("arrange.align-to-slide", "Align to Slide", None, false),
    pptx_cmd!(
        "arrange.align-to-selection",
        "Align Selected Objects",
        None,
        false
    ),
    pptx_cmd!("insert.shape", "Shape", None, true),
    pptx_cmd!("insert.text-box", "Text Box", None, true),
    pptx_cmd!("insert.table", "Table", None, true),
    pptx_cmd!("insert.picture", "Picture", None, true),
    pptx_cmd!("insert.media", "Video or Audio", None, true),
    pptx_cmd!("insert.chart", "Chart", None, true),
    pptx_cmd!("insert.chart-column", "Column Chart", None, true),
    pptx_cmd!("insert.chart-bar", "Bar Chart", None, true),
    pptx_cmd!("insert.chart-line", "Line Chart", None, true),
    pptx_cmd!("insert.chart-pie", "Pie Chart", None, true),
    pptx_cmd!("chart.edit-data", "Edit Data", None, true),
    pptx_cmd!("chart.switch", "Switch Row/Column", None, true),
    pptx_cmd!("chart.type", "Change Chart Type", None, true),
    pptx_cmd!("chart.legend", "Legend", None, true),
    pptx_cmd!("chart.labels", "Data Labels", None, true),
    pptx_cmd!("chart.gridlines", "Chart Gridlines", None, true),
    pptx_cmd!("chart.titles", "Chart Titles", None, true),
    pptx_cmd!("insert.header-footer", "Header & Footer", None, true),
    pptx_cmd!("design.background", "Format Background", None, true),
    pptx_cmd!("design.slide-size", "Slide Size", None, true),
    pptx_cmd!("design.theme", "Themes", None, true),
    pptx_cmd!("design.colors", "Colors", None, true),
    pptx_cmd!("design.fonts", "Fonts", None, true),
    pptx_cmd!("format.change-shape", "Change Shape", None, true),
    pptx_cmd!("transitions.effect", "Transition to This Slide", None, true),
    pptx_cmd!("transitions.options", "Effect Options", None, true),
    pptx_cmd!("transitions.duration", "Transition Duration", None, true),
    pptx_cmd!("transitions.on-click", "Advance on Mouse Click", None, true),
    pptx_cmd!("transitions.after", "Advance After", None, true),
    pptx_cmd!("transitions.apply-all", "Apply To All", None, true),
    pptx_cmd!("transitions.set", "Set Transition", None, true),
    pptx_cmd!(
        "review.comment-new",
        "New Comment",
        Some("Ctrl+Alt+M"),
        true
    ),
    pptx_cmd!("review.comment-reply", "Reply to Comment", None, true),
    pptx_cmd!("review.comment-edit", "Edit Comment", None, true),
    pptx_cmd!("review.comment-resolve", "Resolve Comment", None, true),
    pptx_cmd!("review.comment-delete", "Delete Comment", None, true),
    pptx_cmd!(
        "review.comment-delete-slide",
        "Delete All Comments on Slide",
        None,
        true
    ),
    pptx_cmd!(
        "review.comment-delete-all",
        "Delete All Comments in This Presentation",
        None,
        true
    ),
    pptx_cmd!("home.section-add", "Add Section", None, true),
    pptx_cmd!("home.section-rename", "Rename Section", None, true),
    pptx_cmd!("home.shape-visibility", "Show or Hide Shape", None, true),
    pptx_cmd!("home.shape-rename", "Rename Shape", None, true),
    pptx_cmd!("home.section-remove", "Remove Section", None, true),
    pptx_cmd!("home.section-remove-all", "Remove All Sections", None, true),
    pptx_cmd!("home.section-move-up", "Move Section Up", None, true),
    pptx_cmd!("home.section-move-down", "Move Section Down", None, true),
    pptx_cmd!("animations.effect", "Animation Styles", None, true),
    pptx_cmd!("animations.add", "Add Animation", None, true),
    pptx_cmd!("animations.options", "Animation Effect Options", None, true),
    pptx_cmd!("animations.start", "Animation Start", None, true),
    pptx_cmd!("animations.duration", "Animation Duration", None, true),
    pptx_cmd!("animations.delay", "Animation Delay", None, true),
    pptx_cmd!("animations.move-earlier", "Move Earlier", None, true),
    pptx_cmd!("animations.move-later", "Move Later", None, true),
    pptx_cmd!("animations.remove", "Remove Animation", None, true),
    pptx_cmd!("animations.reorder", "Reorder Animation", None, true),
    pptx_cmd!("table.insert-row", "Insert Row", None, true),
    pptx_cmd!("table.delete-row", "Delete Row", None, true),
    pptx_cmd!("table.insert-column", "Insert Column", None, true),
    pptx_cmd!("table.delete-column", "Delete Column", None, true),
    pptx_cmd!("table.delete", "Delete Table", None, true),
    pptx_cmd!("tabledesign.header-row", "Header Row", None, true),
    pptx_cmd!("tabledesign.total-row", "Total Row", None, true),
    pptx_cmd!("tabledesign.banded-rows", "Banded Rows", None, true),
    pptx_cmd!("tabledesign.first-column", "First Column", None, true),
    pptx_cmd!("tabledesign.last-column", "Last Column", None, true),
    pptx_cmd!("tabledesign.banded-columns", "Banded Columns", None, true),
    pptx_cmd!("tabledesign.style", "Table Styles", None, true),
    pptx_cmd!("tabledesign.shading", "Shading", None, true),
    pptx_cmd!("tabledesign.borders", "Borders", None, true),
    pptx_cmd!("tablelayout.row-above", "Insert Above", None, true),
    pptx_cmd!("tablelayout.row-below", "Insert Below", None, true),
    pptx_cmd!("tablelayout.col-left", "Insert Left", None, true),
    pptx_cmd!("tablelayout.col-right", "Insert Right", None, true),
    pptx_cmd!("tablelayout.delete-row", "Delete Rows", None, true),
    pptx_cmd!("tablelayout.delete-column", "Delete Columns", None, true),
    pptx_cmd!("tablelayout.merge", "Merge Cells", None, true),
    pptx_cmd!("tablelayout.split", "Split Cells", None, true),
    pptx_cmd!("tablelayout.anchor-top", "Align Top", None, true),
    pptx_cmd!("tablelayout.anchor-middle", "Center Vertically", None, true),
    pptx_cmd!("tablelayout.anchor-bottom", "Align Bottom", None, true),
    pptx_cmd!("tablelayout.height", "Table Row Height", None, true),
    pptx_cmd!("tablelayout.width", "Table Column Width", None, true),
    pptx_cmd!("tablelayout.distribute-rows", "Distribute Rows", None, true),
    pptx_cmd!(
        "tablelayout.distribute-columns",
        "Distribute Columns",
        None,
        true
    ),
    pptx_cmd!("tablelayout.margins", "Cell Margins", None, true),
    pptx_cmd!("insert.slide", "New Slide", Some("Ctrl+M"), true),
    pptx_cmd!("insert.duplicate-slide", "Duplicate Slide", None, true),
    pptx_cmd!("insert.move-slide-up", "Move Slide Up", None, true),
    pptx_cmd!("insert.move-slide-down", "Move Slide Down", None, true),
    pptx_cmd!("insert.move-slide-to", "Move Slide To", None, true),
    pptx_cmd!("home.delete-slide", "Delete Slide", None, true),
    pptx_cmd!("home.hide-slide", "Hide Slide", None, true),
    pptx_cmd!("insert.duplicate-slides", "Duplicate Slides", None, true),
    pptx_cmd!("insert.move-slides-to", "Move Slides To", None, true),
    pptx_cmd!("home.delete-slides", "Delete Slides", None, true),
    pptx_cmd!("home.hide-slides", "Hide Slides", None, true),
    // The slide clipboard (#1422): Copy keeps the slides as they are now, Cut also removes them (one undo step), Paste
    // inserts the kept copies after the current slide (or at `at`) as one undo step, as often as asked.
    pptx_cmd!("home.copy-slide", "Copy Slide", None, false),
    pptx_cmd!("home.copy-slides", "Copy Slides", None, false),
    pptx_cmd!("home.cut-slide", "Cut Slide", None, true),
    pptx_cmd!("home.cut-slides", "Cut Slides", None, true),
    pptx_cmd!("home.paste-slides", "Paste Slides", None, true),
    // Slide Show > Set Up Slide Show (#1443): the show type, looping, timings, animations and the slides to play,
    // saved in the deck's presentation properties. Use Timings toggles the "advance by saved times" setting alone.
    pptx_cmd!("slideshow.setup", "Set Up Slide Show", None, true),
    pptx_cmd!("slideshow.use-timings", "Use Timings", None, true),
];

/// An `Option<bool>` a shared reference can set, and threads can share (the Python binding holds the surface).
#[derive(Default)]
struct Flag(std::sync::atomic::AtomicU8);

impl Flag {
    fn set(&self, on: Option<bool>) {
        let n = on.map_or(0, |on| 1 + u8::from(on));
        self.0.store(n, std::sync::atomic::Ordering::Relaxed);
    }

    fn get(&self) -> Option<bool> {
        match self.0.load(std::sync::atomic::Ordering::Relaxed) {
            0 => None,
            n => Some(n == 2),
        }
    }
}

/// Chrome + shape registry for one pptx editor session.
pub struct PptxCommandSurface {
    pub registry: CommandRegistry,
    meta: BTreeMap<String, CommandMeta>,
    pub last_command: Option<String>,
    /// Slide size in pixels, for Align to Slide.
    canvas: Option<(f64, f64)>,
    /// Align / Distribute measure against the slide (`true`) or the selection (`false`).
    align_to_slide: bool,
    /// The character format a caret with no word under it holds for the next typed text.
    pending_run_format: Option<PendingRunFormat>,
    /// Slides kept by Copy Slide / Cut Slide for Paste Slides (#1422), in deck order.
    slide_clip: Vec<crate::edit::host::EditableSlide>,
    /// The copies Ctrl+D goes on from with the same spacing.
    duplicate_run: Option<DuplicateRun>,
    /// Which way the last command's toggle went (Bold on or off), for Repeat.
    turned_on: Flag,
}

/// Whether the registry op with `args` turned a toggle on or off; `None` when it holds none.
fn turned_on(args: &Value) -> Option<bool> {
    const FLAGS: [&str; 7] = [
        "bold",
        "italic",
        "underline",
        "strike",
        "doubleStrike",
        "smallCaps",
        "allCaps",
    ];
    FLAGS
        .iter()
        .filter_map(|k| args.get(*k)?.as_bool())
        .reduce(|a, b| a | b)
        .or_else(|| Some(args.get("baseline")?.as_i64()? != 0))
        .or_else(|| {
            let kind = args.get("kind").or_else(|| args.get("listKind"))?;
            Some(kind.as_str()? != "none")
        })
}

/// `"on": true | false` of a toggle command sets it that way whatever the text has now; without it the command flips.
fn on_arg(args: &Value) -> Option<bool> {
    args.get("on").and_then(Value::as_bool)
}

/// The copies the last Duplicate made. Until something other than a move of them happens, the next Duplicate puts its
/// copies as far from these as these are from what they were copied from (PowerPoint's "smart duplicate").
struct DuplicateRun {
    slide: u32,
    /// Each copy's id, and where the shape it was copied from had its top-left.
    copies: Vec<(String, f64, f64)>,
    /// The history position the run stands at: any other step ends it.
    at: u64,
}

impl PptxCommandSurface {
    /// Which way the toggle of the last command went (`Some(true)`: Bold came on); `None` when it was no toggle.
    pub fn turned_on(&self) -> Option<bool> {
        self.turned_on.get()
    }

    /// Where the next Duplicate of `ids` puts each copy, when they are the copies of a run still going on.
    fn duplicate_places(
        &self,
        slide: u32,
        ids: &[String],
        session: &EditSession<PptxHost, EditHistory>,
    ) -> Option<Vec<(f64, f64)>> {
        let run = self.duplicate_run.as_ref().filter(|r| {
            r.slide == slide && r.at == session.history.position() && r.copies.len() == ids.len()
        })?;
        let now = top_lefts(session, slide, ids)?;
        let mut moved = false;
        let places = ids
            .iter()
            .zip(&now)
            .map(|(id, (x, y))| {
                let (_, fx, fy) = run.copies.iter().find(|c| c.0 == *id)?;
                moved |= (x - fx).abs() > 0.01 || (y - fy).abs() > 0.01;
                Some((2.0 * x - fx, 2.0 * y - fy))
            })
            .collect::<Option<Vec<_>>>()?;
        // A copy put back exactly on its source has no spacing to repeat.
        moved.then_some(places)
    }

    /// `copies` were just made of shapes whose top-lefts were `from`: the next Duplicate goes on from them.
    pub(crate) fn start_duplicate_run(
        &mut self,
        slide: u32,
        copies: &[String],
        from: Option<Vec<(f64, f64)>>,
        session: &EditSession<PptxHost, EditHistory>,
    ) {
        self.duplicate_run = from.map(|from| DuplicateRun {
            slide,
            copies: copies
                .iter()
                .zip(from)
                .map(|(id, (x, y))| (id.clone(), x, y))
                .collect(),
            at: session.history.position(),
        });
    }

    /// A step the run survives (a move of the copies, a measured height) took the history from `before` to `now`.
    pub fn keep_duplicate_run(&mut self, before: u64, now: u64) {
        if let Some(run) = self.duplicate_run.as_mut().filter(|r| r.at == before) {
            run.at = now;
        }
    }

    /// The character format held for text typed at `offset` of shape `shape_id`, if the caret is still there.
    pub fn pending_style_at(
        &self,
        shape_id: &str,
        offset: usize,
    ) -> Option<&serde_json::Map<String, Value>> {
        self.pending_run_format
            .as_ref()
            .filter(|p| p.shape_id == shape_id && p.offset == offset)
            .map(|p| &p.style)
    }

    /// The pending character format, for the ribbon's pressed buttons.
    pub fn pending_run_format(&self) -> Option<&PendingRunFormat> {
        self.pending_run_format.as_ref()
    }

    /// The caret is at `offset` of shape `shape_id` (typing moved it, or the user did): a format held for any other
    /// place is dropped. Returns whether one was dropped.
    pub fn caret_moved_to(&mut self, shape_id: &str, offset: usize) -> bool {
        let stale = self
            .pending_run_format
            .as_ref()
            .is_some_and(|p| p.shape_id != shape_id || p.offset != offset);
        if stale {
            self.pending_run_format = None;
        }
        stale
    }

    /// Text was typed in front of the held format's caret: it moves on with the caret.
    pub fn pending_follows_typing(&mut self, offset: usize) {
        if let Some(p) = &mut self.pending_run_format {
            p.offset = offset;
        }
    }

    pub fn new(read_only: bool) -> Self {
        let mut registry = CommandRegistry::new();
        register_shape_commands(&mut registry);
        crate::edit::register_notes_command(&mut registry);
        // The schema's slide-list ops (addSlide, deleteSlide, duplicateSlide, reorderSlide), so host and agent
        // `applyEdit` calls work on a live editor, not only in script replay.
        crate::edit::register_slide_commands(&mut registry);
        register_text_commands(&mut registry);
        crate::edit::register_paste_commands(&mut registry);
        crate::edit::register_range_commands(&mut registry);
        crate::edit::register_painter_commands(&mut registry);
        register_editor_commands(&mut registry);
        register_table_commands(&mut registry);
        let mut meta = BTreeMap::new();
        for m in PPTX_EDITOR_COMMANDS {
            meta.insert(m.id.to_string(), m.clone());
        }
        let mut surface = Self {
            registry,
            meta,
            last_command: None,
            canvas: None,
            align_to_slide: false,
            pending_run_format: None,
            slide_clip: Vec::new(),
            duplicate_run: None,
            turned_on: Flag::default(),
        };
        if read_only {
            surface.set_read_only(true);
        }
        surface
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        self.registry.set_read_only(read_only);
    }

    pub fn set_canvas(&mut self, width: f64, height: f64) {
        self.canvas = Some((width, height));
    }

    pub fn align_to_slide(&self) -> bool {
        self.align_to_slide
    }

    /// How many slides Copy Slide / Cut Slide kept for Paste Slides (0: Paste Slides has nothing to insert).
    pub fn slide_clip_len(&self) -> usize {
        self.slide_clip.len()
    }

    pub fn label(&self, id: &str) -> Option<&str> {
        self.meta.get(id).map(|m| m.label)
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        // Selection-gated drawing commands stay enabled in the registry; the
        // editor shell decides based on selection when dispatching.
        self.registry.is_enabled(id)
    }

    pub fn dispatch(
        &mut self,
        id: &str,
        args: &Value,
        selection: &mut SelectionState,
        session: &mut EditSession<PptxHost, EditHistory>,
    ) -> Result<(), EditError> {
        if !self.registry.is_enabled(id) {
            return Err(self.registry.unsupported_error(id));
        }
        self.last_command = Some(id.to_string());
        self.turned_on.set(None);

        // A shape command with nothing selected is refused: it never falls back to some other shape.
        if SELECTION_COMMANDS.contains(&id) && selection.element_ids.is_empty() {
            return Err(EditError::refused(
                "no_selection",
                format!("{id} needs a selected shape"),
            ));
        }

        // Shape Format > Size acts on every selected shape that can be sized, as one undo step.
        if crate::editor::format::FORMAT_COMMANDS.contains(&id) {
            return crate::editor::format::dispatch_format(id, args, selection, session);
        }

        if id == "format.picture-fill" {
            let data = match args.get("data") {
                Some(Value::String(data)) => data,
                _ => {
                    return Err(EditError::refused(
                        "picture_data_missing",
                        "format.picture-fill needs `data`: the image file as base64",
                    ))
                }
            };
            let bytes = crate::edit::picture::decode_base64(data)
                .map_err(|e| EditError::refused(e.code, e.message))?;
            crate::edit::picture::sniff(&bytes)
                .map_err(|e| EditError::refused(e.code, e.message))?;
            let targets = command_targets(session, selection, id, Needs::Fill)?;
            let slide = selection.slide_index;
            session.run(id, ChangeKind::Format, vec![EditScope::Workbook], |host| {
                host.set_picture_fill(slide, &targets, &bytes)
                    .map_err(|message| EditError::Other { message })
            })?;
            return Ok(());
        }

        // Shadow, Transparency and Shape Styles go to every selected shape that can take them, one shape or many.
        if EFFECT_COMMANDS.contains(&id) {
            if let Some(needs) = needs_of(id, args)? {
                let targets = command_targets(session, selection, id, needs)?;
                let ops = Self::plan_each(id, args, &targets, selection.slide_index, session)?;
                return self.run_ops(id, &ops, session);
            }
        }

        // A format held for the next typed text goes with any command that is neither a character nor a paragraph
        // format (undo, paste, delete, ...). Typing itself comes in as `setShapeText`, which is not a ribbon command.
        if (id.starts_with("home.") || id.starts_with("edit."))
            && !RANGE_STYLE_COMMANDS.contains(&id)
            && !PARAGRAPH_COMMANDS.contains(&id)
        {
            self.pending_run_format = None;
        }

        // A link to a slide names it by number; the session keeps it by id.
        let to_slide = if id == "insert.link" {
            crate::edit::slide_link::resolve_args(id, args, &session.host.slides)?
        } else {
            None
        };
        let args = to_slide.as_ref().unwrap_or(args);

        // Insert > Link (#558) needs text to link: a range or the selected shape, not a caret or a table cell.
        if id == "insert.link" {
            if cell_arg(id, args)?.is_some() {
                return Err(EditError::refused(
                    "link_in_cell",
                    format!(
                        "{id}: links work in text boxes and placeholders, not in table cells yet"
                    ),
                ));
            }
            if caret_at_arg(id, args)?.is_some() {
                return Err(EditError::refused(
                    "link_needs_text",
                    format!("{id}: select the text to link"),
                ));
            }
            // With shapes selected (no text range) each shape links as a whole, as PowerPoint does: a click anywhere
            // on it in the slide show follows the link.
            if text_range_arg(id, args)?.is_none() {
                let url = link_arg(id, args)?;
                let targets = command_targets(session, selection, id, Needs::Anything)?;
                let slide = selection.slide_index;
                session.run(id, ChangeKind::Format, vec![EditScope::Workbook], |host| {
                    host.set_shape_link(slide, &targets, &url)
                        .map_err(|message| EditError::Other { message })
                })?;
                return Ok(());
            }
        }

        // A table cell's text is formatted through the cell (`cellRow` / `cellCol`), not the table's own text. Cells picked
        // as a range, or the whole table, are formatted through each of them (`fromRow` .. `toCol`).
        if RANGE_STYLE_COMMANDS.contains(&id) || PARAGRAPH_COMMANDS.contains(&id) {
            if args.get("fromRow").is_some() {
                return self.dispatch_cells_format(id, args, selection, session);
            }
            if let Some(cell) = cell_arg(id, args)? {
                if matches!(id, "home.bullets" | "home.numbering")
                    && args.get("value").is_some_and(|v| !v.is_null())
                {
                    return Err(EditError::refused(
                        "list_style_in_cell",
                        format!("{id}: the bullet and numbering styles work in text boxes and placeholders, not in table cells yet; the Bullets and Numbering buttons do"),
                    ));
                }
                return self.dispatch_cell_format(id, args, cell, selection, session);
            }
        }

        // With shapes selected (not a text range in one of them) a style, alignment, z-order or turn command goes to
        // every selected shape that can take it, as one undo step; the others are skipped. Refused when none can.
        let in_text = RANGE_STYLE_COMMANDS.contains(&id)
            && ["caretAt", "rangeFrom", "rangeTo"]
                .iter()
                .any(|k| args.get(k).is_some());
        // The text box settings (#1423) go to every selected shape in their own arm below.
        if !in_text && !TEXT_BODY_COMMANDS.contains(&id) {
            if let Some(needs) = needs_of(id, args)? {
                let targets = command_targets(session, selection, id, needs)?;
                if selection.element_ids.len() > 1 {
                    return self.dispatch_each(id, args, needs, &targets, selection, session);
                }
            }
        }

        // Character formats act on the characters a text selection covers (`rangeFrom` / `rangeTo`, code points of
        // the shape's text). Grow / Shrink Font with no selection step every run of the shape.
        if RANGE_STYLE_COMMANDS.contains(&id) {
            if let Some(at) = caret_at_arg(id, args)? {
                return self.dispatch_caret_format(id, args, at, selection, session);
            }
            let named = text_range_arg(id, args)?;
            // With the shape selected (no range named) every character format applies to all the text in the shape, and
            // a toggle turns off only when every run already has it.
            let whole = if named.is_none() {
                shape_text_range(selection, session)
            } else {
                None
            };
            if let Some((from, to)) = named.or(whole) {
                return self.dispatch_range_style(id, args, from, to, selection, session);
            }
            // An empty box set one way: its style takes it (the arms below only flip).
            if on_arg(args).is_some() {
                let targets = command_targets(session, selection, id, Needs::Text)?;
                let ops = Self::plan_each(id, args, &targets, selection.slide_index, session)?;
                return self.run_ops(id, &ops, session);
            }
        }

        match id {
            // Handled by [`crate::editor::PptxEditor::dispatch_command`] via `save_pptx`.
            "file.save" => Err(EditError::Other {
                message: "file.save must go through PptxEditor::save".into(),
            }),
            "edit.undo" | "edit.redo" => {
                let before = session.host.slides.clone();
                let done = if id == "edit.undo" {
                    session.undo()?
                } else {
                    session.redo()?
                };
                if done.is_some() {
                    show_changed_slide(&before, &session.host.slides, selection);
                }
                Ok(())
            }
            "home.select-all" => {
                let slide = selection.slide_index;
                let ids: Vec<String> = session
                    .host
                    .slide(slide)
                    // A shape hidden in the Selection Pane is not selected, as in PowerPoint.
                    .map(|s| {
                        s.elements
                            .iter()
                            .filter(|e| !e.hidden)
                            .map(|e| e.id.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                selection.select(ids);
                Ok(())
            }
            "home.bold" | "home.italic" => {
                let key = if id == "home.bold" { "bold" } else { "italic" };
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: format!("{id} needs a selected shape"),
                })?;
                let slide = selection.slide_index;
                let current = session
                    .host
                    .slide(slide)
                    .ok()
                    .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
                    .and_then(|e| e.text_style.as_ref())
                    .map(|ts| if key == "bold" { ts.bold } else { ts.italic })
                    .unwrap_or(false);
                let mut patch = json!({
                    "slideIndex": slide,
                    "elementId": element_id,
                });
                patch[key] = json!(!current);
                self.run_shape_op("setShapeTextStyle", &patch, session)
            }
            "home.underline" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: "home.underline needs a selected shape".into(),
                })?;
                let slide = selection.slide_index;
                let current = session
                    .host
                    .slide(slide)
                    .ok()
                    .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
                    .and_then(|e| {
                        e.text_style
                            .as_ref()
                            .and_then(|ts| ts.underline)
                            .or_else(|| {
                                e.text_segments
                                    .iter()
                                    .find(|seg| seg.underline)
                                    .map(|_| true)
                            })
                    })
                    .unwrap_or(false);
                let patch = json!({
                    "slideIndex": slide,
                    "elementId": element_id,
                    "underline": !current,
                });
                self.run_shape_op("setShapeTextStyle", &patch, session)
            }
            "home.strikethrough" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: "home.strikethrough needs a selected shape".into(),
                })?;
                let slide = selection.slide_index;
                let (single, double) = shape_strike_flags(session, slide, element_id);
                let mut patch = json!({
                    "slideIndex": slide,
                    "elementId": element_id,
                    "strike": !single,
                });
                if !single && double {
                    patch["doubleStrike"] = json!(false);
                }
                self.run_shape_op("setShapeTextStyle", &patch, session)
            }
            "home.double-strike" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: "home.double-strike needs a selected shape".into(),
                })?;
                let slide = selection.slide_index;
                let (single, double) = shape_strike_flags(session, slide, element_id);
                let mut patch = json!({
                    "slideIndex": slide,
                    "elementId": element_id,
                    "doubleStrike": !double,
                });
                if !double && single {
                    patch["strike"] = json!(false);
                }
                self.run_shape_op("setShapeTextStyle", &patch, session)
            }
            "home.small-caps" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: "home.small-caps needs a selected shape".into(),
                })?;
                let slide = selection.slide_index;
                let (small_on, all_on) = shape_cap_flags(session, slide, element_id);
                let mut patch = json!({
                    "slideIndex": slide,
                    "elementId": element_id,
                    "smallCaps": !small_on,
                });
                if !small_on && all_on {
                    patch["allCaps"] = json!(false);
                }
                self.run_shape_op("setShapeTextStyle", &patch, session)
            }
            "home.caps" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: "home.caps needs a selected shape".into(),
                })?;
                let slide = selection.slide_index;
                let (small_on, all_on) = shape_cap_flags(session, slide, element_id);
                let mut patch = json!({
                    "slideIndex": slide,
                    "elementId": element_id,
                    "allCaps": !all_on,
                });
                if !all_on && small_on {
                    patch["smallCaps"] = json!(false);
                }
                self.run_shape_op("setShapeTextStyle", &patch, session)
            }
            "home.align-left" | "home.align-center" | "home.align-right" | "home.align-justify" => {
                let align = match id {
                    "home.align-left" => "left",
                    "home.align-center" => "center",
                    "home.align-right" => "right",
                    _ => "justify",
                };
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: format!("{id} needs a selected shape"),
                })?;
                // The paragraphs the caret or selection touches (`fromParagraph` / `toParagraph`), or every paragraph of
                // the shape when none is named (the shape is selected, not its text).
                let (from, to) = paragraph_range_args(id, args)?;
                let patch = json!({
                    "slideIndex": selection.slide_index,
                    "elementId": element_id,
                    "fromParagraph": from,
                    "toParagraph": to,
                    "align": align,
                });
                self.run_shape_op("setShapeParagraphsAlign", &patch, session)
            }
            "home.bullets" | "home.numbering" => {
                let pressed = if id == "home.bullets" {
                    "bullet"
                } else {
                    "numbered"
                };
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: format!("{id} needs a selected shape"),
                })?;
                // The paragraphs the caret or selection touches (`fromParagraph` / `toParagraph`), or every paragraph of
                // the shape when none is named (the shape is selected, not its text).
                let (from, to) = paragraph_range_args(id, args)?;
                // A pick from the gallery (#1425) sets that marker; it is not a toggle. `none` turns the list off.
                if let Some(value) = args.get("value").filter(|v| !v.is_null()) {
                    let value = value.as_str().ok_or_else(|| {
                        EditError::refused(
                            "list_style_invalid",
                            format!("{id} `value` is a style name"),
                        )
                    })?;
                    let slide = selection.slide_index;
                    let element_id = element_id.to_owned();
                    if value == "none" {
                        return session
                            .run(id, ChangeKind::Format, vec![EditScope::Workbook], |host| {
                                host.set_bullets(slide, Some(&element_id), None, "none", from, to)
                                    .map_err(|message| EditError::Other { message })
                            })
                            .map(|_| ());
                    }
                    let style = list_style_arg(id, value, args)?;
                    style.check().map_err(|m| {
                        EditError::refused("list_style_invalid", format!("{id}: {m}"))
                    })?;
                    let (size_pct, color) = list_look_args(id, args)?;
                    return session
                        .run(id, ChangeKind::Format, vec![EditScope::Workbook], |host| {
                            host.set_list_style(slide, &element_id, &style, from, to)
                                .and_then(|()| {
                                    host.set_list_look(
                                        slide,
                                        &element_id,
                                        size_pct,
                                        color.as_deref(),
                                        from,
                                        to,
                                    )
                                })
                                .map_err(|message| EditError::Other { message })
                        })
                        .map(|_| ());
                }
                // The buttons are toggles: when every touched paragraph already shows the kind (own or inherited)
                // the list goes off for them, otherwise it goes on for all of them.
                let kind = if let Some(on) = on_arg(args) {
                    if on {
                        pressed
                    } else {
                        "none"
                    }
                } else {
                    let el = session
                        .host
                        .slide(selection.slide_index)
                        .ok()
                        .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
                        .ok_or_else(|| EditError::Other {
                            message: format!("{id}: shape {element_id} is not on the slide"),
                        })?;
                    crate::edit::text::toggled_bullet_kind(el, pressed, from, to)
                        .map_err(|message| EditError::Other { message })?
                };
                let mut patch = json!({
                    "slideIndex": selection.slide_index,
                    "elementId": element_id,
                    "kind": kind,
                });
                if let (Some(from), Some(to)) = (from, to) {
                    patch["startParagraph"] = json!(from);
                    patch["endParagraph"] = json!(to);
                }
                self.run_shape_op("setShapeBullets", &patch, session)
            }
            "home.move-paragraph-up" | "home.move-paragraph-down" => {
                let (Some(from), Some(to)) = paragraph_range_args(id, args)? else {
                    return Err(EditError::refused(
                        "paragraph_needed",
                        format!("{id}: name the paragraphs (fromParagraph, toParagraph)"),
                    ));
                };
                let element_id = selection.primary_id().ok_or_else(|| {
                    EditError::refused("no_selection", format!("{id} needs a selected shape"))
                })?;
                let slide = selection.slide_index;
                let up = id == "home.move-paragraph-up";
                // At the top or the bottom there is nothing to pass, and no step to undo.
                let last = session
                    .host
                    .slide(slide)
                    .ok()
                    .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
                    .map(|el| crate::edit::text::paragraph_count(el) as u32);
                if (up && from == 0) || (!up && last == Some(to + 1)) {
                    return Ok(());
                }
                session
                    .run(id, ChangeKind::Format, vec![EditScope::Workbook], |host| {
                        host.move_paragraphs(slide, element_id, from as usize, to as usize, up)
                    })
                    .map(|_| ())
            }
            "home.grow-font" | "home.shrink-font" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: format!("{id} needs a selected shape"),
                })?;
                let current = session
                    .host
                    .slide(selection.slide_index)
                    .ok()
                    .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
                    .and_then(crate::edit::range::whole_shape_px);
                let next = step_shape_font_px(current, id == "home.grow-font");
                if current.is_some_and(|px| (px - next).abs() < f64::EPSILON) {
                    return Ok(());
                }
                let patch = json!({
                    "slideIndex": selection.slide_index,
                    "elementId": element_id,
                    "fontSize": next,
                });
                self.run_shape_op("setShapeTextStyle", &patch, session)
            }
            "home.font-size" | "home.font-color" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: format!("{id} needs a selected shape"),
                })?;
                let mut patch = json!({
                    "slideIndex": selection.slide_index,
                    "elementId": element_id,
                });
                if id == "home.font-size" {
                    // A chosen size (the ribbon's size box); the argument-less form is the embedded
                    // toolbar's button, which has no box to type in.
                    patch["fontSize"] = json!(size_arg_px(args)?.unwrap_or(32.0));
                } else {
                    // A chosen colour (the ribbon's picker); the argument-less form is the embedded toolbar's
                    // button, which has no picker, and keeps its fixed red.
                    patch["color"] = match color::parse(id, args, color::FONT_COLOR)? {
                        None => json!("C00000"),
                        Some(color::ColorArgs {
                            paint: Some(color::Paint::Color(c)),
                            ..
                        }) => json!(c),
                        Some(_) => return Err(no_color(id)),
                    };
                }
                self.run_shape_op("setShapeTextStyle", &patch, session)
            }
            "home.indent" | "home.outdent" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: format!("{id} needs a selected shape"),
                })?;
                // Increase / Decrease List Level: every paragraph the caret or selection touches (`fromParagraph`
                // / `toParagraph`), or all of the shape's paragraphs when none is named, each one level.
                let (from, to) = paragraph_range_args(id, args)?;
                let delta: i32 = if id == "home.indent" { 1 } else { -1 };
                let plan = {
                    let el = session
                        .host
                        .slide(selection.slide_index)
                        .ok()
                        .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
                        .ok_or_else(|| EditError::Other {
                            message: format!("{id}: shape {element_id} is not on the slide"),
                        })?;
                    crate::edit::text::plan_level_change(el, from, to, delta)
                        .map_err(|message| EditError::Other { message })?
                };
                // Nothing to change (Shift+Tab at level 0, Tab at level 8): no edit and no undo step.
                if plan.is_empty() {
                    return Ok(());
                }
                let patch = json!({
                    "slideIndex": selection.slide_index,
                    "elementId": element_id,
                    "fromParagraph": from,
                    "toParagraph": to,
                    "delta": delta,
                });
                self.run_shape_op("setShapeParagraphLevel", &patch, session)
            }
            "home.line-spacing" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: "home.line-spacing needs a selected shape".into(),
                })?;
                let mut patch = json!({
                    "slideIndex": selection.slide_index,
                    "elementId": element_id,
                });
                // A chosen spacing (the Line Spacing menu, `home.line-spacing=1.15`); the argument-less form is the
                // embedded toolbar's button, which cycles.
                if let Some(pct) = line_spacing_arg_pct(args)? {
                    patch["spacingPct"] = json!(pct);
                    // The paragraphs the caret or selection touches (`fromParagraph` / `toParagraph`; `paragraph` names
                    // one), or every paragraph when none is named (the shape is selected, not its text).
                    if let Some(p) = args.get("paragraph") {
                        patch["paragraphIndex"] = p.clone();
                    }
                    let (from, to) = paragraph_range_args(id, args)?;
                    if let (Some(from), Some(to)) = (from, to) {
                        patch["fromParagraph"] = json!(from);
                        patch["toParagraph"] = json!(to);
                    }
                }
                self.run_shape_op("setShapeLineSpacing", &patch, session)
            }
            "home.align-text"
            | "home.text-direction"
            | "format.autofit"
            | "format.wrap-text"
            | "format.text-margins"
            | "home.columns" => {
                let targets = command_targets(session, selection, id, Needs::Text)?;
                let slide = selection.slide_index;
                let wrapped = session
                    .host
                    .slide(slide)
                    .ok()
                    .and_then(|s| s.elements.iter().find(|e| e.id == targets[0]))
                    .map(|el| el.body.wrap.unwrap_or(true))
                    .unwrap_or(true);
                let change = text_body_change(id, args, wrapped)?;
                change.check().map_err(|message| EditError::Other {
                    message: format!("{id}: {message}"),
                })?;
                session.run(
                    id,
                    ChangeKind::Format,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        host.set_text_body(slide, &targets, &change)
                            .map_err(|message| EditError::Other { message })
                    },
                )?;
                Ok(())
            }
            "home.reset-slide" => {
                let index = selection.slide_index;
                session.run(
                    "home.reset-slide",
                    ChangeKind::Format,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        host.reset_slide(index)
                            .map_err(|message| EditError::refused("reset_no_layout", message))
                    },
                )?;
                Ok(())
            }
            "home.hide-slide" => {
                let index = selection.slide_index;
                let hidden = session
                    .host
                    .slide(index)
                    .map_err(|message| EditError::Other { message })?
                    .hidden;
                session.run(
                    "home.hide-slide",
                    ChangeKind::Format,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        host.set_slide_hidden(index, !hidden)
                            .map_err(|message| EditError::Other { message })
                    },
                )?;
                Ok(())
            }
            "home.subscript" | "home.superscript" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: format!("{id} needs a selected shape"),
                })?;
                let slide = selection.slide_index;
                let want = if id == "home.superscript" {
                    crate::edit::text::BASELINE_SUPERSCRIPT
                } else {
                    crate::edit::text::BASELINE_SUBSCRIPT
                };
                let current = session
                    .host
                    .slide(slide)
                    .ok()
                    .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
                    .and_then(|e| {
                        e.text_style
                            .as_ref()
                            .and_then(|ts| ts.baseline)
                            .or_else(|| e.text_segments.iter().find_map(|seg| seg.baseline))
                    })
                    .unwrap_or(0);
                let next = if current == want { 0 } else { want };
                let patch = json!({
                    "slideIndex": slide,
                    "elementId": element_id,
                    "baseline": next,
                });
                self.run_shape_op("setShapeTextStyle", &patch, session)
            }
            "home.font-name" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: "home.font-name needs a selected shape".into(),
                })?;
                let slide = selection.slide_index;
                let current = session
                    .host
                    .slide(slide)
                    .ok()
                    .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
                    .and_then(|e| {
                        e.text_style
                            .as_ref()
                            .and_then(|ts| ts.typeface.clone())
                            .or_else(|| e.text_segments.iter().find_map(|seg| seg.typeface.clone()))
                    })
                    .unwrap_or_default();
                let next = match typeface_arg(args)? {
                    Some(name) => name,
                    None if current == "Georgia" => "Calibri".to_owned(),
                    None => "Georgia".to_owned(),
                };
                let patch = json!({
                    "slideIndex": slide,
                    "elementId": element_id,
                    "typeface": next,
                });
                self.run_shape_op("setShapeTextStyle", &patch, session)
            }
            // Only reached for a shape with no run text (a shape with text takes the range path above). A highlight
            // or a spacing is held in the shape's text style for the text typed in later; Change Case and Clear All
            // Formatting have no text to act on.
            "home.highlight" | "home.char-spacing" | "home.change-case" | "home.clear-format" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: format!("{id} needs a selected shape"),
                })?;
                let mut patch = json!({
                    "slideIndex": selection.slide_index,
                    "elementId": element_id,
                });
                character_format_patch(id, args, &|_| Ok(false), &mut patch)?;
                if patch.get("mode").is_some() || patch.get("clear").is_some() {
                    return Ok(());
                }
                self.run_shape_op("setShapeTextStyle", &patch, session)
            }
            "home.shape-fill" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: "home.shape-fill needs a selected shape".into(),
                })?;
                let slide = selection.slide_index;
                if let Some(chosen) = color::parse(id, args, color::SHAPE_FILL)? {
                    let (mode, color) = match chosen.paint {
                        Some(color::Paint::None) => ("none", "transparent".to_owned()),
                        Some(color::Paint::Color(c)) => ("solid", c),
                        None => return Err(no_color(id)),
                    };
                    let patch = json!({
                        "slideIndex": slide,
                        "elementId": element_id,
                        "fillMode": mode,
                        "fillColor": color,
                    });
                    return self.run_shape_op("setShapeFill", &patch, session);
                }
                let already = session
                    .host
                    .slide(slide)
                    .ok()
                    .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
                    .is_some_and(|e| {
                        e.fill_mode.as_deref() == Some("solid")
                            && same_hex(e.fill_color.as_deref(), SHAPE_FILL)
                    });
                if already {
                    return Ok(());
                }
                let patch = json!({
                    "slideIndex": slide,
                    "elementId": element_id,
                    "fillMode": "solid",
                    "fillColor": SHAPE_FILL,
                });
                self.run_shape_op("setShapeFill", &patch, session)
            }
            "home.shape-outline" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: "home.shape-outline needs a selected shape".into(),
                })?;
                let slide = selection.slide_index;
                if let Some(chosen) = color::parse(id, args, color::SHAPE_OUTLINE)? {
                    let mut patch = json!({ "slideIndex": slide, "elementId": element_id });
                    match chosen.paint {
                        Some(color::Paint::None) => patch["strokeColor"] = json!(color::NO_LINE),
                        Some(color::Paint::Color(c)) => patch["strokeColor"] = json!(c),
                        None => {}
                    }
                    if let Some(px) = chosen.weight_px {
                        patch["strokeWidth"] = json!(px);
                    }
                    if let Some(dash) = chosen.dash {
                        patch["strokeDash"] = json!(dash);
                    }
                    for (key, end) in [("headEnd", chosen.head_end), ("tailEnd", chosen.tail_end)] {
                        if let Some(end) = end {
                            patch[key] =
                                serde_json::to_value(end).map_err(|e| EditError::Other {
                                    message: format!("{id}: {key}: {e}"),
                                })?;
                        }
                    }
                    return self.run_shape_op("setShapeLine", &patch, session);
                }
                let already = session
                    .host
                    .slide(slide)
                    .ok()
                    .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
                    .is_some_and(|e| {
                        same_hex(e.stroke_color.as_deref(), SHAPE_OUTLINE)
                            && e.stroke_width == Some(SHAPE_OUTLINE_PX)
                            && e.stroke_dash.as_deref().is_none_or(|d| d == "solid")
                    });
                if already {
                    return Ok(());
                }
                let patch = json!({
                    "slideIndex": slide,
                    "elementId": element_id,
                    "strokeColor": SHAPE_OUTLINE,
                    "strokeWidth": SHAPE_OUTLINE_PX,
                    "strokeDash": "solid",
                });
                self.run_shape_op("setShapeLine", &patch, session)
            }
            "home.shape-dash" => {
                let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: "home.shape-dash needs a selected shape".into(),
                })?;
                let slide = selection.slide_index;
                if let Some(chosen) = color::parse(id, args, color::SHAPE_DASH)? {
                    let dash = chosen.dash.ok_or_else(|| EditError::Other {
                        message: format!("{id}: dash is required"),
                    })?;
                    let patch = json!({
                        "slideIndex": slide,
                        "elementId": element_id,
                        "strokeDash": dash,
                    });
                    return self.run_shape_op("setShapeLine", &patch, session);
                }
                let already = session
                    .host
                    .slide(slide)
                    .ok()
                    .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
                    .is_some_and(|e| {
                        e.stroke_dash.as_deref() == Some("dash")
                            && same_hex(e.stroke_color.as_deref(), SHAPE_OUTLINE)
                            && e.stroke_width == Some(SHAPE_OUTLINE_PX)
                    });
                let patch = json!({
                    "slideIndex": slide,
                    "elementId": element_id,
                    "strokeColor": SHAPE_OUTLINE,
                    "strokeWidth": SHAPE_OUTLINE_PX,
                    "strokeDash": if already { json!("solid") } else { json!("dash") },
                });
                self.run_shape_op("setShapeLine", &patch, session)
            }
            "home.duplicate" => {
                if selection.element_ids.is_empty() {
                    return Err(EditError::Other {
                        message: "home.duplicate needs a selected shape".into(),
                    });
                }
                if !self.registry.is_enabled("duplicateShape") {
                    return Err(EditError::unsupported("home.duplicate"));
                }
                // Every selected shape is copied in one history step; the copies become the selection. Copies just
                // made and moved into place are copied on with the same spacing.
                let slide = selection.slide_index;
                let ids = selection.element_ids.clone();
                let from = top_lefts(session, slide, &ids);
                let places = self.duplicate_places(slide, &ids, session);
                let sources: Vec<(String, Option<(f64, f64)>)> = ids
                    .into_iter()
                    .enumerate()
                    .map(|(i, id)| (id, places.as_ref().map(|p| p[i])))
                    .collect();
                let (copies, _) = session.run(
                    "home.duplicate",
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    |host| duplicate_into(host, slide, &sources),
                )?;
                self.start_duplicate_run(slide, &copies, from, session);
                selection.select(copies);
                Ok(())
            }
            "home.delete" => {
                if selection.element_ids.is_empty() {
                    return Err(EditError::Other {
                        message: "home.delete needs a selected shape".into(),
                    });
                }
                if !self.registry.is_enabled("deleteShape") {
                    return Err(EditError::unsupported("home.delete"));
                }
                // Every selected shape goes in one history step.
                let slide = selection.slide_index;
                let ids = selection.element_ids.clone();
                let result = session
                    .batch("home.delete", |host| {
                        for id in &ids {
                            host.delete_shape(slide, Some(id), None)
                                .map_err(|message| EditError::Other { message })?;
                        }
                        Ok(())
                    })
                    .map(|_| ());
                if result.is_ok() {
                    selection.clear();
                }
                result
            }
            "arrange.align-to-slide" | "arrange.align-to-selection" => {
                self.align_to_slide = id == "arrange.align-to-slide";
                Ok(())
            }
            "arrange.rotate-right"
            | "arrange.rotate-left"
            | "arrange.flip-vertical"
            | "arrange.flip-horizontal" => {
                let targets = command_targets(session, selection, id, Needs::Frame)?;
                Self::rotate_flip(id, &targets, selection.slide_index, session)
            }
            _ if AlignOp::from_command(id).is_some() => {
                let op = AlignOp::from_command(id).expect("checked");
                self.align(op, id, selection, session)
            }
            "home.bring-forward" => self.reorder("bringForward", selection, session),
            "home.send-backward" => self.reorder("sendBackward", selection, session),
            "home.bring-to-front" => self.reorder("bringToFront", selection, session),
            "home.send-to-back" => self.reorder("sendToBack", selection, session),
            "home.group" => {
                if selection.element_ids.len() < 2 {
                    return Err(EditError::Other {
                        message: "home.group needs at least two selected shapes".into(),
                    });
                }
                // Every group on the slide has an id of its own, or moving one would move the first.
                let group_id = match args.get("groupId").and_then(|v| v.as_str()) {
                    Some(id) => id.to_owned(),
                    None => crate::edit::host::unused_element_id(
                        &session
                            .host
                            .slide(selection.slide_index)
                            .map_err(|message| EditError::Other { message })?
                            .elements,
                        "group-editor",
                    ),
                };
                let op_args = json!({
                    "slideIndex": selection.slide_index,
                    "elementIds": selection.element_ids,
                    "groupId": group_id,
                });
                let result = self.run_shape_op("groupShapes", &op_args, session);
                if result.is_ok() {
                    selection.select(std::iter::once(group_id));
                }
                result
            }
            "home.ungroup" => {
                let group_id = selection.primary_id().ok_or_else(|| EditError::Other {
                    message: "home.ungroup needs a selected group".into(),
                })?;
                let child_ids: Vec<String> = session
                    .host
                    .slide(selection.slide_index)
                    .ok()
                    .and_then(|slide| slide.elements.iter().find(|el| el.id == group_id))
                    .map(|group| {
                        group
                            .children
                            .iter()
                            .map(|child| child.id.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                let op_args = json!({
                    "slideIndex": selection.slide_index,
                    "groupId": group_id,
                });
                let result = self.run_shape_op("ungroupShapes", &op_args, session);
                if result.is_ok() && !child_ids.is_empty() {
                    selection.select(child_ids);
                }
                result
            }
            "insert.shape" => {
                let shape_type = args
                    .get("shapeType")
                    .and_then(|v| v.as_str())
                    .unwrap_or("rect");
                let (x, y, width, height) = placement(args, (100.0, 100.0, 200.0, 120.0));
                let id = args
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
                    .unwrap_or_else(|| unused_id(session, selection.slide_index, "shape"));
                let mut op_args = json!({
                    "slideIndex": selection.slide_index,
                    "shapeType": shape_type,
                    "x": x,
                    "y": y,
                    "width": width,
                    "height": height,
                    "id": id,
                    "officeStyle": true,
                });
                // A line drawn right to left or bottom to top: the frame plus which corner it starts at. An Arrow
                // or Double Arrow carries its arrowheads.
                for key in ["flipH", "flipV", "headEnd", "tailEnd", "attach"] {
                    if let (Some(flag), Some(map)) = (args.get(key), op_args.as_object_mut()) {
                        map.insert(key.to_owned(), flag.clone());
                    }
                }
                let result = self.run_shape_op("addShape", &op_args, session);
                if result.is_ok() {
                    selection.select(vec![id]);
                }
                result
            }
            "insert.text-box" => {
                let slide = selection.slide_index;
                let (x, y, width, height) = placement(args, (80.0, 80.0, 240.0, 80.0));
                let id = unused_id(session, slide, "text-box");
                // Pasting external text creates the box already filled, in the same undo step.
                let text = match args.get("text") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(text)) => Some(text.as_str()),
                    Some(_) => {
                        return Err(EditError::Other {
                            message: "insert.text-box `text` must be a string".into(),
                        })
                    }
                };
                session.run(
                    "insert.text-box",
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        host.add_text_box(slide, &id, x, y, width, height)
                            .map_err(|e| EditError::Other { message: e })?;
                        if let Some(text) = text {
                            host.set_shape_text(slide, Some(&id), None, text)
                                .map_err(|e| EditError::Other { message: e })?;
                        }
                        Ok(())
                    },
                )?;
                selection.select(std::iter::once(id));
                Ok(())
            }
            "insert.equation" | "equation.edit" => dispatch_equation(id, args, selection, session),
            "insert.smartart" | "smartart.text" | "smartart.layout" => {
                dispatch_smartart(id, args, selection, session)
            }
            "insert.wordart" => {
                let name = match args.get("style").or_else(|| args.get("value")) {
                    None | Some(Value::Null) => {
                        crate::edit::effects::WORDART_STYLES[0].name.to_owned()
                    }
                    Some(Value::String(n)) => n.clone(),
                    Some(other) => {
                        return Err(EditError::refused(
                            "wordart_unknown",
                            format!("{id}: `style` names a WordArt style, not {other}"),
                        ))
                    }
                };
                let style = wordart_of(id, &name)?;
                let slide = selection.slide_index;
                let (x, y, width, height) = placement(args, (120.0, 160.0, 720.0, 110.0));
                let id_new = unused_id(session, slide, "wordart");
                let text = args
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("Your text here")
                    .to_owned();
                let fill = style.fill;
                let outline = wordart_outline(style);
                let shadow = style.shadow.unwrap_or("none").to_owned();
                session.run(
                    "insert.wordart",
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        let other = |e: String| EditError::Other { message: e };
                        host.add_text_box(slide, &id_new, x, y, width, height)
                            .map_err(other)?;
                        host.set_shape_text(slide, Some(&id_new), None, &text)
                            .map_err(other)?;
                        host.set_text_style(
                            slide,
                            Some(&id_new),
                            None,
                            crate::edit::host::TextStylePatch {
                                // 54 pt, as PowerPoint inserts WordArt (the model counts CSS px).
                                font_size: Some(72.0),
                                color: Some(fill),
                                ..Default::default()
                            },
                        )
                        .map_err(other)?;
                        host.set_text_effects(
                            slide,
                            &id_new,
                            Some(outline.clone()),
                            Some(shadow.clone()),
                        )
                        .map_err(other)?;
                        // The size goes on the run too: a new box's run takes its size from the segment.
                        if let Some(el) = host
                            .slide_mut(slide)
                            .map_err(other)?
                            .elements
                            .iter_mut()
                            .find(|e| e.id == id_new)
                        {
                            for seg in &mut el.text_segments {
                                seg.font_size = Some(72.0);
                            }
                        }
                        Ok(())
                    },
                )?;
                selection.select(std::iter::once(id_new));
                Ok(())
            }
            "insert.table" => {
                let slide = selection.slide_index;
                let id = unused_id(session, slide, "table");
                // `rows` and `cols` (both or neither, 1 to MAX_TABLE_SIDE): the grid picker's and the dialog's size. Without
                // them the table is 2 x 2.
                let side = |key: &str| {
                    match args.get(key) {
                    None | Some(Value::Null) => Ok(None),
                    Some(v) => v
                        .as_u64()
                        .filter(|n| (1..=MAX_TABLE_SIDE).contains(n))
                        .map(|n| Some(n as usize))
                        .ok_or_else(|| {
                            EditError::refused(
                                "table_size_invalid",
                                format!(
                                    "insert.table `{key}` must be a whole number from 1 to {MAX_TABLE_SIDE}"
                                ),
                            )
                        }),
                }
                };
                let (rows, cols) = match (side("rows")?, side("cols")?) {
                    (None, None) => (2, 2),
                    (Some(rows), Some(cols)) => (rows, cols),
                    _ => {
                        return Err(EditError::refused(
                            "table_size_invalid",
                            "insert.table needs both `rows` and `cols`, or neither",
                        ))
                    }
                };
                session.run(
                    "insert.table",
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        host.insert_table(slide, &id, (rows, cols))
                            .map_err(|e| EditError::Other { message: e })
                    },
                )?;
                selection.select(std::iter::once(id));
                Ok(())
            }
            "insert.chart"
            | "insert.chart-column"
            | "insert.chart-bar"
            | "insert.chart-line"
            | "insert.chart-pie" => {
                // `kind` (column, bar, line, pie, doughnut, area) on insert.chart; the aliases name it. Optional
                // `title`, `categories` and `series` ([{name, values}]) replace PowerPoint's sample data.
                let kind = match id.strip_prefix("insert.chart-") {
                    Some(kind) => kind.to_owned(),
                    None => args
                        .get("kind")
                        .or_else(|| args.get("value"))
                        .and_then(Value::as_str)
                        .unwrap_or("column")
                        .to_owned(),
                };
                let mut chart = crate::edit::chart::NewChart::sample(&kind)
                    .map_err(|e| EditError::refused("chart_type_invalid", e))?;
                apply_chart_args(&mut chart, args)?;
                chart
                    .validate()
                    .map_err(|e| EditError::refused("chart_data_invalid", e))?;
                let slide = selection.slide_index;
                let new_id = unused_id(session, slide, "chart");
                session.run(
                    id,
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    |host| {
                        host.add_chart(slide, &new_id, chart.clone())
                            .map_err(|e| EditError::Other { message: e })
                    },
                )?;
                selection.select(std::iter::once(new_id));
                Ok(())
            }
            "chart.edit-data" | "chart.switch" | "chart.type" | "chart.legend" | "chart.labels"
            | "chart.gridlines" | "chart.titles" => {
                // edit-data: `categories`, `series` and optional `title`; type: `kind`; legend: none, right, top, left or
                // bottom; labels: none, value or percent; gridlines: on or off, a toggle without `value`; titles: `title`,
                // `categoryTitle`, `valueTitle` (empty takes one off). A chart from the file changes in place (#1449).
                let slide = selection.slide_index;
                let target = selection.primary_id().map(str::to_owned).filter(|sid| {
                    session.host.slide(slide).is_ok_and(|s| {
                        s.elements.iter().any(|e| {
                            e.id == *sid && (e.new_chart.is_some() || e.file_chart.is_some())
                        })
                    })
                });
                let refused = |e: String| {
                    let code = ["chart_not_editable", "chart_data_linked"]
                        .into_iter()
                        .find(|c| e.starts_with(c))
                        .unwrap_or("chart_data_invalid");
                    let text = e
                        .strip_prefix(code)
                        .and_then(|t| t.strip_prefix(": "))
                        .unwrap_or(&e)
                        .to_owned();
                    EditError::refused(code, text)
                };
                let Some(target) = target else {
                    return Err(EditError::refused(
                        "chart_not_editable",
                        format!("{id}: select a chart"),
                    ));
                };
                let mut change = nitro_xml_opc::chart::ChartChange::default();
                let mut data = None;
                match id {
                    "chart.switch" => {
                        // Switch Row/Column: each category becomes a series.
                        let xml = session.host.chart_xml(slide, &target).map_err(refused)?;
                        let kind = nitro_xml_opc::chart::describe_chart(&xml).map_err(refused)?;
                        let points = kind["kind"]
                            .as_str()
                            .is_some_and(|k| k.starts_with("scatter") || k.starts_with("bubble"));
                        let has = nitro_xml_opc::chart::chart_data(&xml).map_err(refused)?;
                        if points || has.series.is_empty() || has.categories.is_empty() {
                            return Err(EditError::refused(
                                "chart_data_invalid",
                                "This chart has no rows and columns to switch.",
                            ));
                        }
                        let value = |s: &crate::edit::chart::ChartSeries, i: usize| {
                            s.values.get(i).copied().flatten()
                        };
                        data = Some(nitro_xml_opc::chart::ChartData {
                            series: (has.categories.iter().enumerate())
                                .map(|(i, name)| crate::edit::chart::ChartSeries {
                                    name: name.clone(),
                                    values: has.series.iter().map(|s| value(s, i)).collect(),
                                })
                                .collect(),
                            categories: has.series.into_iter().map(|s| s.name).collect(),
                        });
                    }
                    "chart.edit-data" => {
                        let xml = session.host.chart_xml(slide, &target).map_err(refused)?;
                        let has = nitro_xml_opc::chart::chart_data(&xml).map_err(refused)?;
                        let mut next = crate::edit::chart::NewChart {
                            kind: "column".into(),
                            title: None,
                            categories: has.categories,
                            series: has.series,
                            look: Default::default(),
                        };
                        // A round chart inserted this session keeps the series it doesn't show.
                        if let Some(own) = session
                            .host
                            .slide(slide)
                            .ok()
                            .and_then(|s| s.elements.iter().find(|e| e.id == target))
                            .and_then(|e| e.new_chart.clone())
                        {
                            next = own;
                        }
                        apply_chart_args(&mut next, args)?;
                        if args.get("title").is_some() {
                            change.title = Some(next.title.clone().unwrap_or_default());
                        }
                        if args.get("categories").is_some() || args.get("series").is_some() {
                            data = Some(nitro_xml_opc::chart::ChartData {
                                categories: next.categories,
                                series: next.series,
                            });
                        }
                    }
                    "chart.titles" => {
                        change = nitro_xml_opc::chart::ChartChange::from_args(&json!({
                            "title": args.get("title"),
                            "categoryTitle": args.get("categoryTitle"),
                            "valueTitle": args.get("valueTitle"),
                        }))
                        .map_err(|e| EditError::refused("chart_data_invalid", e))?;
                    }
                    "chart.gridlines" => {
                        change.gridlines = Some(match args.get("value") {
                            Some(Value::Bool(on)) => *on,
                            Some(Value::String(s)) => s == "on" || s == "true",
                            _ => {
                                let xml =
                                    session.host.chart_xml(slide, &target).map_err(refused)?;
                                let now =
                                    nitro_xml_opc::chart::describe_chart(&xml).map_err(refused)?;
                                now["gridlines"] != Value::Bool(true)
                            }
                        });
                    }
                    _ => {
                        let key = match id {
                            "chart.type" => "kind",
                            "chart.legend" => "legend",
                            _ => "labels",
                        };
                        let code = if key == "kind" {
                            "chart_type_invalid"
                        } else {
                            "chart_data_invalid"
                        };
                        let value = args
                            .get(key)
                            .or_else(|| args.get("value"))
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
                                EditError::refused(code, format!("{id} needs `{key}`"))
                            })?;
                        change =
                            nitro_xml_opc::chart::ChartChange::from_args(&json!({ key: value }))
                                .map_err(|e| EditError::refused(code, e))?;
                    }
                }
                // Try it on a copy first: a refused change leaves no undo step.
                session
                    .host
                    .clone()
                    .set_chart(slide, &target, &change, data.clone())
                    .map_err(refused)?;
                session.run(id, ChangeKind::Format, vec![EditScope::Workbook], |host| {
                    host.set_chart(slide, &target, &change, data.clone())
                        .map_err(|e| EditError::Other { message: e })
                })?;
                Ok(())
            }
            "picture.change" => {
                // `data`: the new image file as base64. Goes to the first selected picture.
                let target = picture_targets(session, selection, id)?.remove(0);
                let data = match args.get("data") {
                    Some(Value::String(data)) => data,
                    _ => {
                        return Err(EditError::refused(
                            "picture_data_missing",
                            "picture.change needs `data`: the image file as base64",
                        ))
                    }
                };
                let bytes = crate::edit::picture::decode_base64(data)
                    .map_err(|e| EditError::refused(e.code, e.message))?;
                crate::edit::picture::sniff(&bytes)
                    .map_err(|e| EditError::refused(e.code, e.message))?;
                let slide = selection.slide_index;
                session.run(id, ChangeKind::Format, vec![EditScope::Workbook], |host| {
                    host.change_picture(slide, &target, &bytes)
                        .map_err(|message| EditError::Other { message })
                })?;
                Ok(())
            }
            "picture.crop" | "picture.crop-aspect" | "picture.reset" => {
                let targets = picture_targets(session, selection, id)?;
                let slide = selection.slide_index;
                let s = session
                    .host
                    .slide(slide)
                    .map_err(|message| EditError::Other { message })?;
                let keep_box = id == "picture.crop" && args["keepBox"] == true;
                let mut crops = Vec::with_capacity(targets.len());
                for t in &targets {
                    let Some(el) = s.elements.iter().find(|e| e.id == *t) else {
                        continue;
                    };
                    let crop = match id {
                        "picture.reset" => [0.0; 4],
                        "picture.crop" => crop_arg(args, el.crop.unwrap_or_default())?,
                        _ => {
                            let value =
                                args.get("value").and_then(Value::as_str).ok_or_else(|| {
                                    EditError::refused(
                                        "crop_invalid",
                                        "picture.crop-aspect needs `value`, a shape like 16:9",
                                    )
                                })?;
                            let (_, _, fw, fh) = session
                                .host
                                .picture_frame(slide, t)
                                .map_err(|message| EditError::Other { message })?;
                            aspect_crop(value, fw, fh)?
                        }
                    };
                    let [l, top, r, b] = crop;
                    if crop.iter().any(|v| *v < 0.0) || l + r > 0.99 || top + b > 0.99 {
                        return Err(EditError::refused(
                            "crop_invalid",
                            format!("{id}: each side is 0% or more and at least 1% of the image stays visible each way"),
                        ));
                    }
                    crops.push(crop);
                }
                session.run(id, ChangeKind::Format, vec![EditScope::Workbook], |host| {
                    for (t, crop) in targets.iter().zip(&crops) {
                        host.set_picture_crop(slide, t, *crop, keep_box)
                            .map_err(|message| EditError::Other { message })?;
                        // Reset Picture also drops the Corrections, Color and Transparency, as PowerPoint does.
                        if id == "picture.reset" {
                            host.set_picture_adjust(slide, t, Default::default())
                                .map_err(|message| EditError::Other { message })?;
                        }
                    }
                    Ok(())
                })?;
                Ok(())
            }
            "picture.corrections" | "picture.color" | "picture.transparency" => {
                let targets = picture_targets(session, selection, id)?;
                let slide = selection.slide_index;
                let change = picture_adjust_change(id, args)?;
                let s = session
                    .host
                    .slide(slide)
                    .map_err(|message| EditError::Other { message })?;
                let mut next = Vec::with_capacity(targets.len());
                for t in &targets {
                    let current = s
                        .elements
                        .iter()
                        .find(|e| e.id == *t)
                        .and_then(|e| e.picture_adjust)
                        .unwrap_or_default();
                    let wanted = change(current);
                    if wanted != current {
                        next.push((t.clone(), wanted));
                    }
                }
                if next.is_empty() {
                    return Ok(());
                }
                session.run(id, ChangeKind::Format, vec![EditScope::Workbook], |host| {
                    for (t, adjust) in &next {
                        host.set_picture_adjust(slide, t, *adjust)
                            .map_err(|message| EditError::Other { message })?;
                    }
                    Ok(())
                })?;
                Ok(())
            }
            "home.paragraph" => {
                // The Paragraph dialog (#1426): `spaceBefore`, `spaceAfter`, `lineExact`, `indentBefore`, `firstLine`
                // in points (negative `firstLine` hangs), `lineMultiple` a multiple of single spacing. With a text
                // range (`fromParagraph` / `toParagraph`) it acts on those paragraphs of the shape being edited,
                // else on every paragraph of every selected shape that holds text.
                let (from, to) = paragraph_range_args(id, args)?;
                let num = |k: &str| -> Result<Option<f64>, EditError> {
                    match args.get(k) {
                        None | Some(Value::Null) => Ok(None),
                        Some(v) => {
                            v.as_f64()
                                .filter(|n| n.is_finite())
                                .map(Some)
                                .ok_or_else(|| {
                                    EditError::refused(
                                        "paragraph_invalid",
                                        format!("{id} `{k}` must be a number"),
                                    )
                                })
                        }
                    }
                };
                let change = crate::edit::text::ParagraphChange {
                    before_pt: num("spaceBefore")?,
                    after_pt: num("spaceAfter")?,
                    line_exact_pt: num("lineExact")?,
                    line_multiple: num("lineMultiple")?,
                    indent_pt: num("indentBefore")?,
                    first_line_pt: num("firstLine")?,
                };
                change
                    .check()
                    .map_err(|m| EditError::refused("paragraph_invalid", format!("{id}: {m}")))?;
                let targets = if from.is_some() {
                    vec![selection.primary_id().map(str::to_owned).ok_or_else(|| {
                        EditError::refused("no_selection", format!("{id} needs a selected shape"))
                    })?]
                } else {
                    command_targets(session, selection, id, Needs::Text)?
                };
                let slide = selection.slide_index;
                // A range the text does not have is refused before the edit runs, so nothing is recorded.
                if from.is_some() {
                    let s = session
                        .host
                        .slide(slide)
                        .map_err(|message| EditError::Other { message })?;
                    for t in &targets {
                        if let Some(el) = s.elements.iter().find(|e| e.id == *t) {
                            crate::edit::text::touched_bullet_kinds(el, from, to).map_err(|m| {
                                EditError::refused("paragraph_invalid", format!("{id}: {m}"))
                            })?;
                        }
                    }
                }
                session.run(id, ChangeKind::Format, vec![EditScope::Workbook], |host| {
                    host.set_paragraph_settings(slide, &targets, &change, from, to)
                        .map_err(|message| EditError::Other { message })
                })?;
                Ok(())
            }
            "format.alt-text" => {
                // `value` (or `text`): what a screen reader says for the selected shapes; empty removes it.
                let text = args
                    .get("value")
                    .or_else(|| args.get("text"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        EditError::refused(
                            "alt_text_missing",
                            "format.alt-text needs `value`: the text",
                        )
                    })?
                    .trim()
                    .to_owned();
                let slide = selection.slide_index;
                let ids = selection.element_ids.clone();
                session.run(id, ChangeKind::Format, vec![EditScope::Workbook], |host| {
                    host.set_alt_text(slide, &ids, &text)
                        .map_err(|message| EditError::Other { message })
                })?;
                Ok(())
            }
            "insert.header-footer" => dispatch_header_footer(id, args, selection, session),
            "design.background" => dispatch_background(id, args, selection, session),
            "design.slide-size" => dispatch_slide_size(id, args, session),
            "design.colors" | "design.fonts" => dispatch_theme_variant(id, args, session),
            "design.theme" => dispatch_theme(id, args, session),
            "format.change-shape" => dispatch_change_shape(id, args, selection, session),
            "transitions.effect"
            | "transitions.options"
            | "transitions.duration"
            | "transitions.on-click"
            | "transitions.after"
            | "transitions.apply-all"
            | "transitions.set" => dispatch_transition(id, args, selection, session),
            "review.comment-new"
            | "review.comment-reply"
            | "review.comment-edit"
            | "review.comment-resolve"
            | "review.comment-delete"
            | "review.comment-delete-slide"
            | "review.comment-delete-all" => dispatch_comment(id, args, selection, session),
            "home.shape-visibility" | "home.shape-rename" => {
                dispatch_selection_pane(id, args, selection, session)
            }
            "home.section-add"
            | "home.section-rename"
            | "home.section-remove"
            | "home.section-remove-all"
            | "home.section-move-up"
            | "home.section-move-down" => dispatch_section(id, args, selection, session),
            "slideshow.setup" | "slideshow.use-timings" => dispatch_show_setup(id, args, session),
            "animations.effect"
            | "animations.add"
            | "animations.options"
            | "animations.start"
            | "animations.duration"
            | "animations.delay"
            | "animations.move-earlier"
            | "animations.move-later"
            | "animations.remove"
            | "animations.reorder" => dispatch_animation(id, args, selection, session),
            "insert.picture" => {
                // `data`: the image file as base64. `x` and `y` (both or neither): the slide pixel the
                // picture is centred on, e.g. the drop point; absent centres it on the slide.
                let refuse = |code: &'static str, message: &str| EditError::refused(code, message);
                let data = match args.get("data") {
                    Some(Value::String(data)) => data,
                    _ => {
                        return Err(refuse(
                            "picture_data_missing",
                            "insert.picture needs `data`: the image file as base64",
                        ))
                    }
                };
                let coord = |key: &str| match args.get(key) {
                    None | Some(Value::Null) => Ok(None),
                    Some(v) => v
                        .as_f64()
                        .filter(|n| n.is_finite())
                        .map(Some)
                        .ok_or_else(|| {
                            refuse(
                                "picture_position_invalid",
                                "insert.picture `x` and `y` must be numbers",
                            )
                        }),
                };
                let centre = match (coord("x")?, coord("y")?) {
                    (Some(x), Some(y)) => Some((x, y)),
                    (None, None) => None,
                    _ => {
                        return Err(refuse(
                            "picture_position_invalid",
                            "insert.picture takes `x` and `y` together",
                        ))
                    }
                };
                let bytes = crate::edit::picture::decode_base64(data)
                    .map_err(|e| EditError::refused(e.code, e.message))?;
                let slide = selection.slide_index;
                // An SVG (Insert > Icons, an SVG file): optional `fallback`, the PNG copy as base64 that PowerPoint
                // keeps beside it, and `width` / `height`, the box in pixels.
                if let Some(svg) = crate::edit::picture::svg_text(&bytes) {
                    let svg = svg.to_owned();
                    let fallback = match args.get("fallback") {
                        None | Some(Value::Null) => None,
                        Some(Value::String(f)) => Some(
                            crate::edit::picture::decode_base64(f)
                                .map_err(|e| EditError::refused(e.code, e.message))?,
                        ),
                        Some(_) => {
                            return Err(refuse(
                                "picture_fallback_invalid",
                                "insert.picture `fallback` is a PNG as base64",
                            ))
                        }
                    };
                    let side = |key: &str| match args.get(key) {
                        None | Some(Value::Null) => Ok(None),
                        Some(v) => v
                            .as_f64()
                            .filter(|n| n.is_finite() && *n > 0.0)
                            .map(Some)
                            .ok_or_else(|| {
                                refuse(
                                    "picture_size_invalid",
                                    "insert.picture `width` and `height` are pixels, more than 0",
                                )
                            }),
                    };
                    let size = (side("width")?, side("height")?);
                    crate::edit::picture::svg_size(&svg)
                        .map_err(|e| EditError::refused(e.code, e.message))?;
                    let id = unused_id(session, slide, "picture");
                    session.run(
                        "insert.picture",
                        ChangeKind::Structure,
                        vec![EditScope::Workbook],
                        |host| -> Result<(), EditError> {
                            host.add_svg_picture(
                                slide,
                                &id,
                                &svg,
                                fallback.as_deref(),
                                centre,
                                size,
                            )
                            .map_err(|e| EditError::Other { message: e })
                        },
                    )?;
                    selection.select(std::iter::once(id));
                    return Ok(());
                }
                // Refuse before the edit runs, with the reason's own code, so nothing is recorded.
                crate::edit::picture::sniff(&bytes)
                    .map_err(|e| EditError::refused(e.code, e.message))?;
                let id = unused_id(session, slide, "picture");
                session.run(
                    "insert.picture",
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        host.add_picture(slide, &id, &bytes, centre)
                            .map_err(|e| EditError::Other { message: e })?;
                        Ok(())
                    },
                )?;
                selection.select(std::iter::once(id));
                Ok(())
            }
            "insert.media" => {
                // Insert > Video / Audio (#1434). `data`: the video or sound file as base64 (MP4, M4V, MOV, MP3, M4A,
                // WAV). `poster`: optional PNG or JPEG still it shows, a video's first frame as a rule. `x` and `y`
                // (both or neither): the slide pixel it is centred on.
                let refuse = |code: &'static str, message: &str| EditError::refused(code, message);
                let b64 =
                    |key: &str, missing: &'static str| -> Result<Option<Vec<u8>>, EditError> {
                        match args.get(key) {
                            None | Some(Value::Null) => Ok(None),
                            Some(Value::String(d)) => crate::edit::picture::decode_base64(d)
                                .map(Some)
                                .map_err(|e| EditError::refused(e.code, e.message)),
                            Some(_) => Err(refuse(
                                missing,
                                "insert.media `data` and `poster` are base64 strings",
                            )),
                        }
                    };
                let media = b64("data", "media_data_missing")?.ok_or_else(|| {
                    refuse(
                        "media_data_missing",
                        "insert.media needs `data`: the video or sound file as base64",
                    )
                })?;
                let poster = b64("poster", "media_poster_invalid")?;
                crate::edit::picture::sniff_media(&media)
                    .map_err(|e| EditError::refused(e.code, e.message))?;
                if let Some(p) = poster.as_deref() {
                    crate::edit::picture::sniff(p).map_err(|e| {
                        EditError::refused(
                            "media_poster_invalid",
                            format!("insert.media `poster`: {}", e.message),
                        )
                    })?;
                }
                let coord = |key: &str| match args.get(key) {
                    None | Some(Value::Null) => Ok(None),
                    Some(v) => v
                        .as_f64()
                        .filter(|n| n.is_finite())
                        .map(Some)
                        .ok_or_else(|| {
                            refuse(
                                "media_position_invalid",
                                "insert.media `x` and `y` must be numbers",
                            )
                        }),
                };
                let centre = match (coord("x")?, coord("y")?) {
                    (Some(x), Some(y)) => Some((x, y)),
                    (None, None) => None,
                    _ => {
                        return Err(refuse(
                            "media_position_invalid",
                            "insert.media takes `x` and `y` together",
                        ))
                    }
                };
                let slide = selection.slide_index;
                let id = unused_id(session, slide, "media");
                session.run(
                    "insert.media",
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        host.add_media(slide, &id, &media, poster.as_deref(), centre)
                            .map_err(|e| EditError::Other { message: e })
                    },
                )?;
                selection.select(std::iter::once(id));
                Ok(())
            }
            "table.delete" => {
                let Some(element_id) = table_target(&session.host, selection) else {
                    return Ok(());
                };
                delete_table(id, element_id, selection, session)
            }
            "tabledesign.header-row"
            | "tabledesign.total-row"
            | "tabledesign.banded-rows"
            | "tabledesign.first-column"
            | "tabledesign.last-column"
            | "tabledesign.banded-columns"
            | "tabledesign.style" => dispatch_table_look(id, args, selection, session),
            "tablelayout.row-above"
            | "tablelayout.row-below"
            | "tablelayout.col-left"
            | "tablelayout.col-right"
            | "tablelayout.delete-row"
            | "tablelayout.delete-column" => dispatch_table_layout(id, args, selection, session),
            "tablelayout.merge"
            | "tablelayout.split"
            | "tablelayout.anchor-top"
            | "tablelayout.anchor-middle"
            | "tablelayout.anchor-bottom"
            | "tabledesign.shading"
            | "tabledesign.borders"
            | "tablelayout.height"
            | "tablelayout.width"
            | "tablelayout.distribute-rows"
            | "tablelayout.distribute-columns"
            | "tablelayout.margins" => dispatch_table_cells(id, args, selection, session),
            "table.insert-row"
            | "table.delete-row"
            | "table.insert-column"
            | "table.delete-column" => dispatch_table_structure(id, selection, session),
            "insert.move-slide-up" | "insert.move-slide-down" | "insert.move-slide-to" => {
                let len = session.host.slides.len() as u32;
                let arg = |k: &str| args.get(k).and_then(|v| v.as_u64()).map(|n| n as u32);
                let (from, to) = if id == "insert.move-slide-to" {
                    // Thumbnail drag: explicit `from` / `to` slide indexes.
                    let (Some(from), Some(to)) = (arg("from"), arg("to")) else {
                        return Err(EditError::Other {
                            message: "insert.move-slide-to needs `from` and `to`".into(),
                        });
                    };
                    if from >= len || to >= len || from == to {
                        return Ok(());
                    }
                    (from, to)
                } else {
                    let from = selection.slide_index;
                    if id == "insert.move-slide-up" {
                        if from == 0 {
                            return Ok(());
                        }
                        (from, from - 1)
                    } else {
                        if from + 1 >= len {
                            return Ok(());
                        }
                        (from, from + 1)
                    }
                };
                session.run(
                    id.to_string(),
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    move |host| -> Result<(), EditError> {
                        host.reorder_slide(from, to)
                            .map_err(|e| EditError::Other { message: e })?;
                        Ok(())
                    },
                )?;
                selection.set_slide(to);
                Ok(())
            }
            "insert.slide" => {
                let at = selection.slide_index.saturating_add(1);
                // `{"layout": <index or name>}` picks the layout; with no argument the new slide takes the layout of
                // the current slide, as PowerPoint's New Slide does. A bad pick is refused before anything changes.
                let layout = match layout_pick(id, args)? {
                    Some(pick) => Some(session.host.resolve_layout(&pick)?),
                    None => session.host.next_slide_layout(selection.slide_index),
                };
                session.run(
                    "insert.slide",
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        let added = match layout {
                            Some(layout) => host.add_slide_with_layout(Some(at), layout),
                            None => host.add_slide(Some(at)),
                        }
                        .map_err(|e| EditError::Other { message: e })?;
                        // The new slide shows the date, slide number and footer the deck shows.
                        host.follow_header_footer(added)
                            .map(|_| ())
                            .map_err(|e| EditError::Other { message: e })
                    },
                )?;
                let last = (session.host.slides.len() as u32).saturating_sub(1);
                selection.set_slide(at.min(last));
                Ok(())
            }
            "insert.duplicate-slide" => {
                let index = selection.slide_index;
                session.run(
                    "insert.duplicate-slide",
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        host.duplicate_slide(index)
                            .map(|_| ())
                            .map_err(|e| EditError::Other { message: e })
                    },
                )?;
                let last = (session.host.slides.len() as u32).saturating_sub(1);
                selection.set_slide(index.saturating_add(1).min(last));
                Ok(())
            }
            "home.delete-slide" => {
                let index = selection.slide_index;
                session.run(
                    "home.delete-slide",
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        host.delete_slide(index)
                            .map_err(|e| EditError::Other { message: e })?;
                        Ok(())
                    },
                )?;
                let last = (session.host.slides.len() as u32).saturating_sub(1);
                selection.set_slide(index.min(last));
                Ok(())
            }
            // The rail's multi-selection (`{"slides": [i, ...]}`): each command is ONE undo step for the whole set.
            "home.delete-slides" => {
                let len = session.host.slides.len() as u32;
                let slides = slide_list_arg(id, args, len)?;
                if slides.len() as u32 == len {
                    return Err(EditError::Other {
                        message: "home.delete-slides: cannot delete every slide of the deck".into(),
                    });
                }
                session.run(
                    "home.delete-slides",
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        // Highest first, so an index still names the slide it did before the ones above went.
                        for &index in slides.iter().rev() {
                            host.delete_slide(index)
                                .map_err(|e| EditError::Other { message: e })?;
                        }
                        Ok(())
                    },
                )?;
                let last = (session.host.slides.len() as u32).saturating_sub(1);
                selection.set_slide(slides[0].min(last));
                Ok(())
            }
            "home.copy-slide" | "home.copy-slides" | "home.cut-slide" | "home.cut-slides" => {
                let len = session.host.slides.len() as u32;
                let slides = if id.ends_with("-slides") {
                    slide_list_arg(id, args, len)?
                } else {
                    vec![selection.slide_index.min(len.saturating_sub(1))]
                };
                let clip = slides
                    .iter()
                    .map(|&i| session.host.clip_slide(i))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|message| EditError::Other { message })?;
                if id.starts_with("home.cut-") {
                    if slides.len() as u32 == len {
                        return Err(EditError::refused(
                            "cut_every_slide",
                            format!("{id}: a deck keeps at least one slide, so every slide cannot be cut"),
                        ));
                    }
                    session.run(
                        id,
                        ChangeKind::Structure,
                        vec![EditScope::Workbook],
                        |host| -> Result<(), EditError> {
                            // Highest first, so an index still names the slide it did before the ones above went.
                            for &index in slides.iter().rev() {
                                host.delete_slide(index)
                                    .map_err(|e| EditError::Other { message: e })?;
                            }
                            Ok(())
                        },
                    )?;
                    let last = (session.host.slides.len() as u32).saturating_sub(1);
                    selection.set_slide(slides[0].min(last));
                }
                self.slide_clip = clip;
                Ok(())
            }
            "home.paste-slides" => {
                if self.slide_clip.is_empty() {
                    return Err(EditError::refused(
                        "slide_clipboard_empty",
                        "home.paste-slides: copy or cut a slide first",
                    ));
                }
                let len = session.host.slides.len() as u32;
                let at = match args.get("at") {
                    None | Some(Value::Null) => selection.slide_index.saturating_add(1).min(len),
                    Some(v) => v
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .filter(|&n| n <= len)
                        .ok_or_else(|| EditError::Other {
                            message: format!(
                                "home.paste-slides: `at` must be a slide index from 0 to {len}"
                            ),
                        })?,
                };
                let clip = self.slide_clip.clone();
                session.run(
                    id,
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    |host| -> Result<Vec<u32>, EditError> {
                        host.paste_slides(&clip, at)
                            .map_err(|e| EditError::Other { message: e })
                    },
                )?;
                selection.set_slide(at);
                Ok(())
            }
            "insert.duplicate-slides" => {
                let len = session.host.slides.len() as u32;
                let slides = slide_list_arg(id, args, len)?;
                session.run(
                    "insert.duplicate-slides",
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        // Each copy lands right after its original; highest first keeps the lower indexes valid.
                        for &index in slides.iter().rev() {
                            host.duplicate_slide(index)
                                .map_err(|e| EditError::Other { message: e })?;
                        }
                        Ok(())
                    },
                )?;
                // The first copy: its original is `slides[0]`, and nothing below it has been duplicated.
                selection.set_slide(slides[0] + 1);
                Ok(())
            }
            "home.hide-slides" => {
                let len = session.host.slides.len() as u32;
                let slides = slide_list_arg(id, args, len)?;
                let mut all_hidden = true;
                for &index in &slides {
                    all_hidden &= session
                        .host
                        .slide(index)
                        .map_err(|message| EditError::Other { message })?
                        .hidden;
                }
                // As PowerPoint: the set is shown only when every slide in it is already hidden; otherwise all are hidden.
                let hide = !all_hidden;
                session.run(
                    "home.hide-slides",
                    ChangeKind::Format,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        for &index in &slides {
                            host.set_slide_hidden(index, hide)
                                .map_err(|message| EditError::Other { message })?;
                        }
                        Ok(())
                    },
                )?;
                Ok(())
            }
            "insert.move-slides-to" => {
                let len = session.host.slides.len() as u32;
                let slides = slide_list_arg(id, args, len)?;
                let to = args
                    .get("to")
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| EditError::Other {
                        message: "insert.move-slides-to needs `to`, a slide index".into(),
                    })?;
                if to as usize + slides.len() > len as usize {
                    return Err(EditError::Other {
                        message: format!(
                            "insert.move-slides-to: `to` {to} leaves no room for {} slides in a deck of {len}",
                            slides.len()
                        ),
                    });
                }
                session.run(
                    "insert.move-slides-to",
                    ChangeKind::Structure,
                    vec![EditScope::Workbook],
                    |host| -> Result<(), EditError> {
                        host.move_slides(&slides, to)
                            .map_err(|e| EditError::Other { message: e })
                    },
                )?;
                selection.set_slide(to);
                Ok(())
            }
            // Schema slide-list ops: the slide index stays on a slide that still exists.
            "addSlide" | "deleteSlide" | "duplicateSlide" | "reorderSlide" => {
                self.run_shape_op(id, args, session)?;
                let last = (session.host.slides.len() as u32).saturating_sub(1);
                if selection.slide_index > last {
                    selection.set_slide(last);
                }
                Ok(())
            }
            // Direct API / script op ids (addShape, deleteShape, …).
            _ => {
                let merged = merge_selection_args(id, args, selection);
                self.run_shape_op(id, &merged, session)
            }
        }
    }

    /// Registry commands (`patchShapeGeometry` for each shape of a multi-shape drag or nudge) as
    /// ONE undo step: one Ctrl+Z puts every shape back, one Ctrl+Y moves them all again.
    pub fn dispatch_batch(
        &mut self,
        label: &str,
        specs: &[(String, Value)],
        selection: &SelectionState,
        session: &mut EditSession<PptxHost, EditHistory>,
    ) -> Result<(), EditError> {
        if let Some((id, _)) = specs.iter().find(|(id, _)| !self.registry.is_enabled(id)) {
            return Err(self.registry.unsupported_error(id));
        }
        self.last_command = specs.last().map(|(id, _)| id.clone());
        let merged: Vec<(&str, Value)> = specs
            .iter()
            .map(|(id, args)| (id.as_str(), merge_selection_args(id, args, selection)))
            .collect();
        let registry = &self.registry;
        session
            .batch(label, |host| {
                for (id, args) in &merged {
                    registry.run(id, host.as_any(), args)?;
                }
                Ok(())
            })
            .map(|_| ())
    }

    /// A style, alignment, z-order or turn command over several selected shapes: it goes to each of `targets` (the
    /// ones that can take it) as ONE undo step.
    fn dispatch_each(
        &self,
        id: &str,
        args: &Value,
        needs: Needs,
        targets: &[String],
        selection: &SelectionState,
        session: &mut EditSession<PptxHost, EditHistory>,
    ) -> Result<(), EditError> {
        let slide = selection.slide_index;
        match needs {
            Needs::Frame => Self::rotate_flip(id, targets, slide, session),
            Needs::Anything => Self::reorder_many(id, targets, slide, session),
            _ => {
                let ops = Self::plan_each(id, args, targets, slide, session)?;
                self.run_ops(id, &ops, session)
            }
        }
    }

    /// The registry ops (`setShapeRangeStyle`, `setShapeFill`, ...) that put `id` on every shape of `targets`. The
    /// decision a toggle makes (Bold on or off) is taken once over all of them, so a mixed selection turns on for
    /// all, and off only when every shape already has it.
    fn plan_each(
        id: &str,
        args: &Value,
        targets: &[String],
        slide: u32,
        session: &EditSession<PptxHost, EditHistory>,
    ) -> Result<Vec<(&'static str, Value)>, EditError> {
        let on_slide = session
            .host
            .slide(slide)
            .map_err(|message| EditError::Other { message })?;
        let els: Vec<&EditableElement> = targets
            .iter()
            .filter_map(|t| on_slide.elements.iter().find(|e| e.id == *t))
            .collect();
        // A toggle goes by what the text shows, so a title the master makes bold turns regular.
        let shown: Vec<_> = els
            .iter()
            .map(|el| crate::edit::range::with_shown_marks(el))
            .collect();
        let at = |el: &EditableElement| json!({ "slideIndex": slide, "elementId": el.id });
        let mut ops: Vec<(&'static str, Value)> = Vec::new();
        if RANGE_STYLE_COMMANDS.contains(&id) {
            // A shape with run text formats the whole text; one without (an empty box) holds the format in its style.
            let has_text = |el: &EditableElement| {
                crate::edit::range::range_all(el, 0, crate::edit::range::text_len(el), |_| true)
                    .map_err(|message| EditError::Other { message })
            };
            let all = |has: &dyn Fn(&TextSegmentSnap) -> bool| -> Result<bool, EditError> {
                for el in &shown {
                    let on = if has_text(el)? {
                        let total = crate::edit::range::text_len(el);
                        crate::edit::range::range_all(el, 0, total, has)
                            .map_err(|message| EditError::Other { message })?
                    } else {
                        has(&crate::edit::range::style_at(el, 0))
                    };
                    if !on {
                        return Ok(false);
                    }
                }
                Ok(true)
            };
            let mut base = json!({});
            character_format_patch(id, args, &all, &mut base)?;
            for el in &els {
                let mut patch = base.clone();
                patch["slideIndex"] = json!(slide);
                patch["elementId"] = json!(el.id);
                if has_text(el)? {
                    patch["from"] = json!(0);
                    patch["to"] = json!(crate::edit::range::text_len(el));
                    ops.push((range_op(&patch), patch));
                } else if patch.get("mode").is_some() || patch.get("clear").is_some() {
                    // No run text to rewrite or to clear: a shape without text is skipped.
                    continue;
                } else {
                    if let Some(step) = patch.as_object_mut().and_then(|o| o.remove("fontStep")) {
                        let current = crate::edit::range::whole_shape_px(el);
                        patch["fontSize"] = json!(step_shape_font_px(current, step == "grow"));
                    }
                    ops.push(("setShapeTextStyle", patch));
                }
            }
            return Ok(ops);
        }
        match id {
            "home.align-left" | "home.align-center" | "home.align-right" | "home.align-justify" => {
                let (from, to) = paragraph_range_args(id, args)?;
                if from.is_some() || to.is_some() {
                    return Err(EditError::refused(
                        "paragraph_range_multi",
                        format!("{id}: paragraphs can only be named with one shape selected"),
                    ));
                }
                for el in &els {
                    let mut patch = at(el);
                    patch["align"] = json!(id.trim_start_matches("home.align-"));
                    ops.push(("setShapeParagraphsAlign", patch));
                }
            }
            "home.shape-fill" => {
                let fill = match color::parse(id, args, color::SHAPE_FILL)? {
                    Some(chosen) => Some(match chosen.paint {
                        Some(color::Paint::None) => ("none", "transparent".to_owned()),
                        Some(color::Paint::Color(c)) => ("solid", c),
                        None => return Err(no_color(id)),
                    }),
                    None => None,
                };
                for el in &els {
                    let mut patch = at(el);
                    match &fill {
                        Some((mode, color)) => {
                            patch["fillMode"] = json!(mode);
                            patch["fillColor"] = json!(color);
                        }
                        None => {
                            // The embedded toolbar's argument-less button: the fixed colour, nothing to do where set.
                            let already = el.fill_mode.as_deref() == Some("solid")
                                && same_hex(el.fill_color.as_deref(), SHAPE_FILL);
                            if already {
                                continue;
                            }
                            patch["fillMode"] = json!("solid");
                            patch["fillColor"] = json!(SHAPE_FILL);
                        }
                    }
                    ops.push(("setShapeFill", patch));
                }
            }
            "home.shape-outline" | "home.shape-dash" => {
                let accepts = if id == "home.shape-dash" {
                    color::SHAPE_DASH
                } else {
                    color::SHAPE_OUTLINE
                };
                let chosen = color::parse(id, args, accepts)?;
                // The fields every shape takes: what was picked, or (argument-less button) the fixed outline.
                let mut fields = serde_json::Map::new();
                match &chosen {
                    Some(chosen) if id == "home.shape-dash" => {
                        let dash = chosen.dash.clone().ok_or_else(|| EditError::Other {
                            message: format!("{id}: dash is required"),
                        })?;
                        fields.insert("strokeDash".into(), json!(dash));
                    }
                    Some(chosen) => {
                        match &chosen.paint {
                            Some(color::Paint::None) => {
                                fields.insert("strokeColor".into(), json!(color::NO_LINE));
                            }
                            Some(color::Paint::Color(c)) => {
                                fields.insert("strokeColor".into(), json!(c));
                            }
                            None => {}
                        }
                        if let Some(px) = chosen.weight_px {
                            fields.insert("strokeWidth".into(), json!(px));
                        }
                        if let Some(dash) = &chosen.dash {
                            fields.insert("strokeDash".into(), json!(dash));
                        }
                        for (key, end) in
                            [("headEnd", &chosen.head_end), ("tailEnd", &chosen.tail_end)]
                        {
                            if let Some(end) = end {
                                let value =
                                    serde_json::to_value(end).map_err(|e| EditError::Other {
                                        message: format!("{id}: {key}: {e}"),
                                    })?;
                                fields.insert(key.into(), value);
                            }
                        }
                    }
                    None => {}
                }
                for el in &els {
                    let mut patch = at(el);
                    if chosen.is_some() {
                        patch
                            .as_object_mut()
                            .map(|m| m.extend(fields.clone()))
                            .ok_or_else(|| EditError::Other {
                                message: format!("{id}: patch is not an object"),
                            })?;
                    } else if id == "home.shape-dash" {
                        // Argument-less Dashed Outline toggles the fixed dashed outline on and off.
                        let already = el.stroke_dash.as_deref() == Some("dash")
                            && same_hex(el.stroke_color.as_deref(), SHAPE_OUTLINE)
                            && el.stroke_width == Some(SHAPE_OUTLINE_PX);
                        patch["strokeColor"] = json!(SHAPE_OUTLINE);
                        patch["strokeWidth"] = json!(SHAPE_OUTLINE_PX);
                        patch["strokeDash"] = json!(if already { "solid" } else { "dash" });
                    } else {
                        let already = same_hex(el.stroke_color.as_deref(), SHAPE_OUTLINE)
                            && el.stroke_width == Some(SHAPE_OUTLINE_PX)
                            && el.stroke_dash.as_deref().is_none_or(|d| d == "solid");
                        if already {
                            continue;
                        }
                        patch["strokeColor"] = json!(SHAPE_OUTLINE);
                        patch["strokeWidth"] = json!(SHAPE_OUTLINE_PX);
                        patch["strokeDash"] = json!("solid");
                    }
                    ops.push(("setShapeLine", patch));
                }
            }
            "format.shadow" => {
                let name = shadow_arg(id, args)?;
                for el in &els {
                    let mut patch = at(el);
                    patch["shadow"] = json!(name);
                    ops.push(("setShapeEffects", patch));
                }
            }
            "format.gradient" => {
                let name = effect_value(id, args, "preset")?;
                if name != "none" && crate::edit::effects::gradient_preset(&name).is_none() {
                    return Err(EditError::refused(
                        "gradient_unknown",
                        format!(
                            "{id}: a gradient is none or light-/dark- and a direction, not {name}"
                        ),
                    ));
                }
                for el in &els {
                    let mut patch = at(el);
                    patch["fillGradient"] = json!(name);
                    ops.push(("setShapeEffects", patch));
                }
            }
            "format.transparency" | "format.line-transparency" => {
                let key = if id == "format.transparency" {
                    "fillTransparency"
                } else {
                    "lineTransparency"
                };
                let raw = effect_value(id, args, "percent")?;
                let pct = raw
                    .trim()
                    .trim_end_matches('%')
                    .parse::<f64>()
                    .ok()
                    .filter(|p| p.is_finite() && (0.0..=100.0).contains(p))
                    .ok_or_else(|| {
                        EditError::refused(
                            "transparency_out_of_range",
                            format!("{id}: transparency is 0 to 100 percent, not {raw}"),
                        )
                    })?;
                for el in &els {
                    let mut patch = at(el);
                    patch[key] = json!(pct.round() as u64);
                    ops.push(("setShapeEffects", patch));
                }
            }
            "format.text-outline" => {
                for el in &els {
                    let outline = text_outline_of(id, args, el.text_outline.as_deref())?;
                    let mut patch = at(el);
                    patch["textOutline"] = json!(outline);
                    ops.push(("setTextEffects", patch));
                }
            }
            "format.text-shadow" => {
                let name = effect_value(id, args, "preset")?;
                if name != "none" && crate::edit::effects::shadow_preset(&name).is_none() {
                    return Err(EditError::refused(
                        "shadow_unknown",
                        format!("{id}: no shadow called {name}"),
                    ));
                }
                for el in &els {
                    let mut patch = at(el);
                    patch["textShadow"] = json!(name);
                    ops.push(("setTextEffects", patch));
                }
            }
            "format.wordart-style" => {
                let name = effect_value(id, args, "style")?;
                let style = wordart_of(id, &name)?;
                for el in &els {
                    let mut patch = at(el);
                    patch["textOutline"] = json!(wordart_outline(style));
                    patch["textShadow"] = json!(style.shadow.unwrap_or("none"));
                    ops.push(("setTextEffects", patch));
                }
                ops.extend(Self::plan_each(
                    "home.font-color",
                    &color_args_of(style.fill),
                    targets,
                    slide,
                    session,
                )?);
            }
            "format.shape-style" => {
                let raw = effect_value(id, args, "style")?;
                let style = ShapeStyle::parse(&raw).ok_or_else(|| {
                    EditError::refused(
                        "shape_style_unknown",
                        format!(
                            "{id}: a style is <row>:<colour>, row one of {} and colour dark or accent1 to accent6, not {raw}",
                            SHAPE_STYLE_ROWS.join(", ")
                        ),
                    )
                })?;
                for el in &els {
                    let mut fill = at(el);
                    fill["fillMode"] = json!("solid");
                    fill["fillColor"] = json!(style.fill);
                    ops.push(("setShapeFill", fill));
                    let mut line = at(el);
                    match &style.line {
                        Some(c) => {
                            line["strokeColor"] = json!(c);
                            line["strokeWidth"] = json!(4.0 / 3.0);
                            line["strokeDash"] = json!("solid");
                        }
                        None => line["strokeColor"] = json!(color::NO_LINE),
                    }
                    ops.push(("setShapeLine", line));
                    let mut fx = at(el);
                    fx["shadow"] = json!(style.shadow);
                    fx["fillTransparency"] = json!(0);
                    ops.push(("setShapeEffects", fx));
                }
                let (name, lum_mod, lum_off) = style.text;
                let mut text = json!({ "scheme": name });
                if let Some(m) = lum_mod {
                    text["lumMod"] = json!(m);
                }
                if let Some(o) = lum_off {
                    text["lumOff"] = json!(o);
                }
                ops.extend(Self::plan_each(
                    "home.font-color",
                    &text,
                    targets,
                    slide,
                    session,
                )?);
            }
            other => {
                return Err(EditError::Other {
                    message: format!("{other} does not apply to several shapes at once"),
                })
            }
        }
        Ok(ops)
    }

    /// `ops` as ONE undo step labelled `label`; none means nothing to do and no step.
    fn run_ops(
        &self,
        label: &str,
        ops: &[(&'static str, Value)],
        session: &mut EditSession<PptxHost, EditHistory>,
    ) -> Result<(), EditError> {
        if ops.is_empty() {
            return Ok(());
        }
        if let Some((op, _)) = ops.iter().find(|(op, _)| !self.registry.is_enabled(op)) {
            return Err(self.registry.unsupported_error(op));
        }
        self.turned_on.set(turned_on(&ops[0].1));
        let registry = &self.registry;
        session
            .run(
                label,
                ChangeKind::Format,
                vec![EditScope::Workbook],
                |host| {
                    for (op, args) in ops {
                        registry.run(op, host.as_any(), args)?;
                    }
                    Ok(())
                },
            )
            .map(|_| ())
    }

    /// Z-order of several selected shapes: they keep their order among themselves (see `shapes::reorder_many`).
    fn reorder_many(
        id: &str,
        targets: &[String],
        slide: u32,
        session: &mut EditSession<PptxHost, EditHistory>,
    ) -> Result<(), EditError> {
        use crate::edit::shapes::ZOrder;
        let op = match id {
            "home.bring-forward" => ZOrder::BringForward,
            "home.send-backward" => ZOrder::SendBackward,
            "home.bring-to-front" => ZOrder::BringToFront,
            "home.send-to-back" => ZOrder::SendToBack,
            other => {
                return Err(EditError::Other {
                    message: format!("{other} is not a z-order command"),
                })
            }
        };
        session
            .run(
                id,
                ChangeKind::Structure,
                vec![EditScope::Workbook],
                |host| {
                    let on_slide = host
                        .slide_mut(slide)
                        .map_err(|message| EditError::Other { message })?;
                    let next = crate::edit::shapes::reorder_many(&on_slide.elements, targets, op);
                    let unchanged = next
                        .iter()
                        .map(|el| el.id.as_str())
                        .eq(on_slide.elements.iter().map(|el| el.id.as_str()));
                    if unchanged {
                        return Ok(());
                    }
                    on_slide.elements = next;
                    host.touch(slide)
                        .map_err(|message| EditError::Other { message })
                },
            )
            .map(|_| ())
    }

    /// Rotate Right / Left 90 degrees, Flip Vertical / Horizontal on every shape of `targets` (each about its own
    /// centre, in place), as ONE undo step. A flip also turns the rotation round (`360 - rot`), so the shape looks
    /// mirrored on screen whatever its angle.
    fn rotate_flip(
        id: &str,
        targets: &[String],
        slide: u32,
        session: &mut EditSession<PptxHost, EditHistory>,
    ) -> Result<(), EditError> {
        session
            .run(
                id,
                ChangeKind::Structure,
                vec![EditScope::Workbook],
                |host| {
                    for target in targets {
                        let (rotation, flip_h, flip_v) = {
                            let el = host
                                .slide(slide)
                                .map_err(|message| EditError::Other { message })?
                                .elements
                                .iter()
                                .find(|e| &e.id == target)
                                .ok_or_else(|| EditError::Other {
                                    message: format!("{id}: shape {target} is not on the slide"),
                                })?;
                            (el.rotation, el.flip_horizontal, el.flip_vertical)
                        };
                        let mut patch = GeometryPatch::default();
                        match id {
                            "arrange.rotate-right" => {
                                patch.rotation = Some((rotation + 90.0).rem_euclid(360.0));
                            }
                            "arrange.rotate-left" => {
                                patch.rotation = Some((rotation + 270.0).rem_euclid(360.0));
                            }
                            "arrange.flip-horizontal" => {
                                patch.rotation = Some((360.0 - rotation).rem_euclid(360.0));
                                patch.flip_horizontal = Some(!flip_h);
                            }
                            "arrange.flip-vertical" => {
                                patch.rotation = Some((360.0 - rotation).rem_euclid(360.0));
                                patch.flip_vertical = Some(!flip_v);
                            }
                            other => {
                                return Err(EditError::Other {
                                    message: format!("{other} is not a turn or flip command"),
                                })
                            }
                        }
                        host.patch_geometry(slide, Some(target), None, patch)
                            .map_err(|message| EditError::Other { message })?;
                    }
                    Ok(())
                },
            )
            .map(|_| ())
    }

    /// Align or Distribute the selection: every move lands in one undo step.
    fn align(
        &self,
        op: AlignOp,
        label: &str,
        selection: &SelectionState,
        session: &mut EditSession<PptxHost, EditHistory>,
    ) -> Result<(), EditError> {
        let slide = selection.slide_index;
        let boxes: Vec<align::Bounds> = {
            let s = session
                .host
                .slide(slide)
                .map_err(|message| EditError::Other { message })?;
            s.elements
                .iter()
                .filter(|el| selection.element_ids.contains(&el.id))
                .map(|el| {
                    (
                        el.id.clone(),
                        align::aabb(el.x, el.y, el.width, el.height, el.rotation),
                    )
                })
                .collect()
        };
        // The slide's current size: Slide Size changes it after the canvas was set, and a headless editor
        // (agent kit, MCP server, scripts) never sets a canvas.
        let slide_size = Some(session.host.slide_px)
            .filter(|(w, h)| *w > 0.0 && *h > 0.0)
            .or(self.canvas);
        let moves = align::plan(op, &boxes, self.align_to_slide, slide_size)
            .map_err(|message| EditError::Other { message })?;
        session
            .run(
                label,
                ChangeKind::Structure,
                vec![EditScope::Workbook],
                |host| {
                    for (id, dx, dy) in &moves {
                        if *dx == 0.0 && *dy == 0.0 {
                            continue;
                        }
                        let (x, y) = {
                            let s = host
                                .slide(slide)
                                .map_err(|message| EditError::Other { message })?;
                            let el = s.elements.iter().find(|e| &e.id == id).ok_or_else(|| {
                                EditError::Other {
                                    message: format!("shape {id} missing"),
                                }
                            })?;
                            (el.x + dx, el.y + dy)
                        };
                        host.patch_geometry(
                            slide,
                            Some(id),
                            None,
                            GeometryPatch {
                                x: Some(x),
                                y: Some(y),
                                ..GeometryPatch::default()
                            },
                        )
                        .map_err(|message| EditError::Other { message })?;
                    }
                    Ok(())
                },
            )
            .map(|_| ())
    }

    fn reorder(
        &self,
        op: &str,
        selection: &SelectionState,
        session: &mut EditSession<PptxHost, EditHistory>,
    ) -> Result<(), EditError> {
        let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
            message: format!("{op} needs a selected shape"),
        })?;
        let args = json!({
            "slideIndex": selection.slide_index,
            "elementId": element_id,
        });
        self.run_shape_op(op, &args, session)
    }

    fn run_shape_op(
        &self,
        id: &str,
        args: &Value,
        session: &mut EditSession<PptxHost, EditHistory>,
    ) -> Result<(), EditError> {
        if !self.registry.is_enabled(id) {
            return Err(self.registry.unsupported_error(id));
        }
        self.turned_on.set(turned_on(args));
        let kind = kind_for_op(id);
        let scopes = vec![EditScope::Workbook];
        let registry = &self.registry;
        session
            .run(id, kind, scopes, |host| {
                registry.run(id, host.as_any(), args).map(|_| ())
            })
            .map(|_| ())
    }

    /// A character format on `from..to` of the selected shape's text (`setShapeRangeStyle`). A toggle (Bold,
    /// Underline, ...) turns off when every run in the range already has it, else on, as PowerPoint does.
    fn dispatch_range_style(
        &self,
        id: &str,
        args: &Value,
        from: usize,
        to: usize,
        selection: &SelectionState,
        session: &mut EditSession<PptxHost, EditHistory>,
    ) -> Result<(), EditError> {
        let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
            message: format!("{id} needs a selected shape"),
        })?;
        let slide = selection.slide_index;
        let mut patch = json!({
            "slideIndex": slide,
            "elementId": element_id,
            "from": from,
            "to": to,
        });
        {
            let el = session
                .host
                .slide(slide)
                .ok()
                .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
                .ok_or_else(|| EditError::Other {
                    message: format!("{id}: shape {element_id} is not on the slide"),
                })?;
            let el = crate::edit::range::with_shown_marks(el);
            let all = |has: &dyn Fn(&TextSegmentSnap) -> bool| {
                crate::edit::range::range_all(&el, from, to, has)
                    .map_err(|message| EditError::Other { message })
            };
            character_format_patch(id, args, &all, &mut patch)?;
        }
        self.run_shape_op(range_op(&patch), &patch, session)
    }

    /// A character format with only a caret at `at` and no word under it: no edit happens. The format is held for the
    /// next text typed at the caret (and dropped if the caret moves), as PowerPoint does. Pressing a toggle again
    /// flips what is held, so Bold twice leaves the held format at "not bold".
    fn dispatch_caret_format(
        &mut self,
        id: &str,
        args: &Value,
        at: usize,
        selection: &SelectionState,
        session: &EditSession<PptxHost, EditHistory>,
    ) -> Result<(), EditError> {
        let element_id = selection.primary_id().ok_or_else(|| EditError::Other {
            message: format!("{id} needs a selected shape"),
        })?;
        let el = session
            .host
            .slide(selection.slide_index)
            .ok()
            .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
            .ok_or_else(|| EditError::Other {
                message: format!("{id}: shape {element_id} is not on the slide"),
            })?;
        let total = crate::edit::range::text_len(el);
        if at > total {
            return Err(EditError::Other {
                message: format!("{id}: the caret {at} is outside the shape's {total} code points"),
            });
        }
        let base = crate::edit::range::style_at(&crate::edit::range::with_shown_marks(el), at);
        let fallback_px = el
            .text_style
            .as_ref()
            .and_then(|s| s.font_size)
            .or_else(|| crate::edit::range::inherited_text_at(el, at).map(|l| l.font_size_px));
        self.hold_caret_format(id, args, element_id, at, base, fallback_px)
    }

    /// Hold the character format `id` for text typed at `at` of `key` (a shape id, or a table cell's `<table>#<row>,<col>`).
    /// `base` is what typed text looks like with nothing held; `fallback_px` the size a step starts from when no run has one.
    fn hold_caret_format(
        &mut self,
        id: &str,
        args: &Value,
        key: &str,
        at: usize,
        base: TextSegmentSnap,
        fallback_px: Option<f64>,
    ) -> Result<(), EditError> {
        // Change Case rewrites characters: with no word under the caret there is nothing to rewrite or to hold.
        if id == "home.change-case" {
            case_mode_arg(args)?;
            return Ok(());
        }
        let mut held = self
            .pending_run_format
            .take()
            .filter(|p| p.shape_id == key && p.offset == at)
            .map_or_else(serde_json::Map::new, |p| p.style);
        // What typed text would be like now: the run at the caret with what is already held on top.
        let current = crate::edit::range::with_pending_style(base, &Value::Object(held.clone()));
        let all = |has: &dyn Fn(&TextSegmentSnap) -> bool| Ok::<bool, EditError>(has(&current));
        let mut patch = json!({});
        character_format_patch(id, args, &all, &mut patch)?;
        // Held formats are explicit sizes, never a step: the size is worked out here.
        if let Some(step) = patch.as_object_mut().and_then(|o| o.remove("fontStep")) {
            let next = step_shape_font_px(current.font_size.or(fallback_px), step == "grow");
            patch["fontSize"] = json!(next);
        }
        if let Value::Object(fields) = patch {
            held.extend(fields);
        }
        self.pending_run_format = Some(PendingRunFormat {
            shape_id: key.to_owned(),
            offset: at,
            style: held,
        });
        Ok(())
    }

    /// Cell `(row, col)` of the selected table, for reading what its paragraphs show.
    fn cell_of_selected_table<'a>(
        session: &'a EditSession<PptxHost, EditHistory>,
        selection: &SelectionState,
        id: &str,
        row: u32,
        col: u32,
    ) -> Result<&'a crate::edit::table::TableCellModel, EditError> {
        let table_id = selection.primary_id().ok_or_else(|| EditError::Other {
            message: format!("{id} needs a selected table"),
        })?;
        let el = session
            .host
            .slide(selection.slide_index)
            .ok()
            .and_then(|s| s.elements.iter().find(|e| e.id == table_id))
            .ok_or_else(|| EditError::Other {
                message: format!("{id}: table {table_id} is not on the slide"),
            })?;
        crate::edit::cell_format::cell_ref(el, row, col).ok_or_else(|| {
            EditError::refused(
                "table_cell_range",
                format!("The table has no cell at row {row}, column {col}."),
            )
        })
    }

    /// A character or paragraph format on the text of one table cell (`cellRow` / `cellCol` name it; the offsets are
    /// code points of the cell's own text, paragraphs joined by `\n`). The same rules as slide text: a range formats
    /// those characters, a caret with no word under it holds the format for the next typed text, and a paragraph
    /// command acts on the paragraphs the caret or selection touches.
    fn dispatch_cell_format(
        &mut self,
        id: &str,
        args: &Value,
        (row, col): (u32, u32),
        selection: &SelectionState,
        session: &mut EditSession<PptxHost, EditHistory>,
    ) -> Result<(), EditError> {
        let table_id = selection.primary_id().ok_or_else(|| EditError::Other {
            message: format!("{id} needs a selected table"),
        })?;
        let slide = selection.slide_index;
        let key = format!("{table_id}#{row},{col}");
        if PARAGRAPH_COMMANDS.contains(&id) {
            let mut patch = json!({
                "slideIndex": slide, "elementId": table_id, "row": row, "col": col,
            });
            let (from, to) = paragraph_range_args(id, args)?;
            let (Some(from), Some(to)) = (from, to) else {
                return Err(EditError::Other {
                    message: format!(
                        "{id}: a table cell needs the paragraphs `fromParagraph` and `toParagraph`"
                    ),
                });
            };
            match id {
                "home.align-left" | "home.align-center" | "home.align-right"
                | "home.align-justify" => {
                    patch["align"] = json!(id.trim_start_matches("home.align-"));
                }
                "home.line-spacing" => {
                    let pct = line_spacing_arg_pct(args)?.ok_or_else(|| EditError::Other {
                        message: "home.line-spacing: pick a spacing for the cell's paragraphs"
                            .into(),
                    })?;
                    patch["lineSpacingPct"] = json!(pct);
                }
                "home.bullets" | "home.numbering" => {
                    // A toggle, as on a shape: when every paragraph already shows the kind the list goes off.
                    let pressed = if id == "home.bullets" {
                        crate::edit::cell_format::ListKind::Bullet
                    } else {
                        crate::edit::cell_format::ListKind::Numbered
                    };
                    let kind = match on_arg(args) {
                        Some(true) => pressed,
                        Some(false) => crate::edit::cell_format::ListKind::None,
                        None => {
                            let cell =
                                Self::cell_of_selected_table(session, selection, id, row, col)?;
                            crate::edit::cell_format::toggled_kind(cell, pressed, from, to)
                                .map_err(|message| EditError::Other { message })?
                        }
                    };
                    patch["listKind"] = json!(match kind {
                        crate::edit::cell_format::ListKind::Bullet => "bullet",
                        crate::edit::cell_format::ListKind::Numbered => "numbered",
                        crate::edit::cell_format::ListKind::None => "none",
                    });
                }
                "home.indent" | "home.outdent" => {
                    let delta: i32 = if id == "home.indent" { 1 } else { -1 };
                    let changes = {
                        let cell = Self::cell_of_selected_table(session, selection, id, row, col)?;
                        crate::edit::cell_format::level_would_change(cell, from, to, delta)
                            .map_err(|message| EditError::Other { message })?
                    };
                    // Nothing to change (Decrease at the first level, Increase at the last): no edit and no undo step.
                    if !changes {
                        return Ok(());
                    }
                    patch["levelDelta"] = json!(delta);
                }
                other => {
                    return Err(EditError::Other {
                        message: format!("{other} is not a table cell paragraph format"),
                    })
                }
            }
            patch["fromParagraph"] = json!(from);
            patch["toParagraph"] = json!(to);
            return self.run_shape_op("setCellParagraphsStyle", &patch, session);
        }
        let (cell_text_len, fallback_px, base_at_caret) = {
            let el = session
                .host
                .slide(slide)
                .ok()
                .and_then(|s| s.elements.iter().find(|e| e.id == table_id))
                .ok_or_else(|| EditError::Other {
                    message: format!("{id}: table {table_id} is not on the slide"),
                })?;
            let cell = crate::edit::cell_format::cell_ref(el, row, col).ok_or_else(|| {
                EditError::refused(
                    "table_cell_range",
                    format!("The table has no cell at row {row}, column {col}."),
                )
            })?;
            let at = caret_at_arg(id, args)?;
            (
                crate::edit::cell_format::text_len(cell),
                crate::edit::cell_format::default_font_px(el),
                at.map(|at| crate::edit::cell_format::style_at(cell, at)),
            )
        };
        if let Some(at) = caret_at_arg(id, args)? {
            if at > cell_text_len {
                return Err(EditError::Other {
                    message: format!(
                        "{id}: the caret {at} is outside the cell's {cell_text_len} code points"
                    ),
                });
            }
            let base = base_at_caret.ok_or_else(|| EditError::Other {
                message: format!("{id}: the caret in the cell has no text format to read"),
            })?;
            return self.hold_caret_format(id, args, &key, at, base, Some(fallback_px));
        }
        let Some((from, to)) = text_range_arg(id, args)? else {
            return Err(EditError::Other {
                message: format!("{id}: a table cell needs the text range or the caret to format"),
            });
        };
        let mut patch = json!({
            "slideIndex": slide, "elementId": table_id, "row": row, "col": col, "from": from, "to": to,
        });
        {
            let el = session
                .host
                .slide(slide)
                .ok()
                .and_then(|s| s.elements.iter().find(|e| e.id == table_id))
                .ok_or_else(|| EditError::Other {
                    message: format!("{id}: table {table_id} is not on the slide"),
                })?;
            let cell = crate::edit::cell_format::cell_ref(el, row, col).ok_or_else(|| {
                EditError::refused(
                    "table_cell_range",
                    format!("The table has no cell at row {row}, column {col}."),
                )
            })?;
            let all = |has: &dyn Fn(&TextSegmentSnap) -> bool| {
                crate::edit::cell_format::range_all(cell, from, to, has)
                    .map_err(|message| EditError::Other { message })
            };
            character_format_patch(id, args, &all, &mut patch)?;
        }
        let op = if patch.get("mode").is_some() {
            "setCellRangeCase"
        } else {
            "setCellRangeStyle"
        };
        self.run_shape_op(op, &patch, session)
    }
}

impl PptxCommandSurface {
    /// A character or paragraph format on all the text of several table cells (`fromRow`, `fromCol`, `toRow`, `toCol`),
    /// as one undo step. A toggle turns off when all of them already have it. An empty cell holds the format for the text
    /// typed into it; the cells a merge covers have no text and are left out.
    fn dispatch_cells_format(
        &mut self,
        id: &str,
        args: &Value,
        selection: &SelectionState,
        session: &mut EditSession<PptxHost, EditHistory>,
    ) -> Result<(), EditError> {
        use crate::edit::cell_format::{self as cf, ListKind};
        let other = |message: String| EditError::Other { message };
        if id == "insert.link" {
            return Err(EditError::refused(
                "table_cell_format",
                "Select the text to link in one cell.",
            ));
        }
        let table_id = selection
            .primary_id()
            .ok_or_else(|| other(format!("{id} needs a selected table")))?;
        let slide = selection.slide_index;
        let el = session
            .host
            .slide(slide)
            .ok()
            .and_then(|s| s.elements.iter().find(|e| e.id == table_id))
            .ok_or_else(|| other(format!("{id}: table {table_id} is not on the slide")))?;
        let model = el
            .table
            .as_ref()
            .ok_or_else(|| EditError::refused("table_not_table", format!("{id} needs a table.")))?;
        let cells: Vec<(usize, usize)> =
            named_cells(id, args, model.rows.len(), model.column_widths.len())?
                .unwrap_or_default()
                .into_iter()
                .filter(|(r, c)| {
                    let cell = model.rows.get(*r).and_then(|row| row.cells.get(*c));
                    cell.is_some_and(|cell| !cell.is_covered())
                })
                .collect();
        let cell_at = |(r, c): (usize, usize)| &model.rows[r].cells[c];
        let place = |(r, c): (usize, usize)| json!({ "slideIndex": slide, "elementId": table_id, "row": r, "col": c });
        let mut ops: Vec<(&str, Value)> = Vec::new();
        if PARAGRAPH_COMMANDS.contains(&id) {
            let last = |at| cf::paragraph_count(cell_at(at)) as u32 - 1;
            let field = match id {
                "home.line-spacing" => {
                    let pct = line_spacing_arg_pct(args)?
                        .ok_or_else(|| other(format!("{id}: pick a spacing")))?;
                    ("lineSpacingPct", json!(pct))
                }
                "home.bullets" | "home.numbering" => {
                    let pressed = if id == "home.bullets" {
                        ListKind::Bullet
                    } else {
                        ListKind::Numbered
                    };
                    let mut on = true;
                    for &at in cells.iter().filter(|at| !cell_at(**at).text.is_empty()) {
                        let kinds = cf::touched_kinds(cell_at(at), 0, last(at)).map_err(other)?;
                        on &= kinds.iter().all(|k| *k == pressed);
                    }
                    on = on_arg(args).map_or(on, |want| !want);
                    let kind = match (on, pressed) {
                        (true, _) => "none",
                        (false, ListKind::Numbered) => "numbered",
                        (false, _) => "bullet",
                    };
                    ("listKind", json!(kind))
                }
                "home.indent" => ("levelDelta", json!(1)),
                "home.outdent" => ("levelDelta", json!(-1)),
                align => ("align", json!(align.trim_start_matches("home.align-"))),
            };
            for &at in &cells {
                if let Some(delta) = field.1.as_i64().filter(|_| field.0 == "levelDelta") {
                    let delta = if delta > 0 { 1 } else { -1 };
                    if !cf::level_would_change(cell_at(at), 0, last(at), delta).map_err(other)? {
                        continue;
                    }
                }
                let mut patch = place(at);
                patch["fromParagraph"] = json!(0);
                patch["toParagraph"] = json!(last(at));
                patch[field.0] = field.1.clone();
                ops.push(("setCellParagraphsStyle", patch));
            }
        } else {
            let with_text: Vec<_> = cells
                .iter()
                .copied()
                .filter(|at| !cell_at(*at).text.trim_matches('\n').is_empty())
                .collect();
            let all = |has: &dyn Fn(&TextSegmentSnap) -> bool| {
                for &at in &with_text {
                    let cell = cell_at(at);
                    if !cf::range_all(cell, 0, cf::text_len(cell), has).map_err(other)? {
                        return Ok(false);
                    }
                }
                // Only empty cells: the format they hold for what is typed.
                Ok(!with_text.is_empty()
                    || cells.iter().all(|at| has(&cf::style_at(cell_at(*at), 0))))
            };
            let mut format = json!({});
            character_format_patch(id, args, &all, &mut format)?;
            let case = format.get("mode").is_some();
            for &at in &cells {
                let cell = cell_at(at);
                // A cell of empty paragraphs has no text to format, and no single place to hold the format.
                let skip = !with_text.contains(&at) && (case || !cell.text.is_empty());
                if skip {
                    continue;
                }
                let mut patch = place(at);
                patch["from"] = json!(0);
                patch["to"] = json!(cf::text_len(cell));
                if let (Some(patch), Some(format)) = (patch.as_object_mut(), format.as_object()) {
                    patch.extend(format.clone());
                }
                let op = if case {
                    "setCellRangeCase"
                } else {
                    "setCellRangeStyle"
                };
                ops.push((op, patch));
            }
        }
        let Some((op, first)) = ops.first() else {
            return Ok(());
        };
        self.turned_on.set(turned_on(first));
        let op = *op;
        let registry = &self.registry;
        session
            .run(op, kind_for_op(op), vec![EditScope::Workbook], |host| {
                for (op, args) in &ops {
                    registry.run(op, host.as_any(), args)?;
                }
                Ok(())
            })
            .map(|_| ())
    }
}

/// Whether every run a format is read from has a property, the property given as a test of one run.
type AllRunsHave<'a> = &'a dyn Fn(&dyn Fn(&TextSegmentSnap) -> bool) -> Result<bool, EditError>;

/// The `setShapeRangeStyle` fields a character format command sets. `all` says whether every run the format is read
/// from already has a property (what a toggle turns off by).
fn character_format_patch(
    id: &str,
    args: &Value,
    all: AllRunsHave<'_>,
    patch: &mut Value,
) -> Result<(), EditError> {
    let flips = |has: &dyn Fn(&TextSegmentSnap) -> bool| match on_arg(args) {
        Some(on) => Ok(on),
        None => all(has).map(|a| !a),
    };
    match id {
        "home.bold" => patch["bold"] = json!(flips(&|s| s.bold)?),
        "home.italic" => patch["italic"] = json!(flips(&|s| s.italic)?),
        "home.underline" => patch["underline"] = json!(flips(&|s| s.underline)?),
        "home.strikethrough" => {
            let on = flips(&|s| s.strike)?;
            patch["strike"] = json!(on);
            if on {
                patch["doubleStrike"] = json!(false);
            }
        }
        "home.double-strike" => {
            let on = flips(&|s| s.double_strike)?;
            patch["doubleStrike"] = json!(on);
            if on {
                patch["strike"] = json!(false);
            }
        }
        "home.small-caps" => {
            let on = flips(&|s| s.small_caps)?;
            patch["smallCaps"] = json!(on);
            if on {
                patch["allCaps"] = json!(false);
            }
        }
        "home.caps" => {
            let on = flips(&|s| s.all_caps)?;
            patch["allCaps"] = json!(on);
            if on {
                patch["smallCaps"] = json!(false);
            }
        }
        "home.subscript" | "home.superscript" => {
            let want = if id == "home.superscript" {
                crate::edit::text::BASELINE_SUPERSCRIPT
            } else {
                crate::edit::text::BASELINE_SUBSCRIPT
            };
            let on = flips(&|s| s.baseline == Some(want))?;
            patch["baseline"] = json!(if on { want } else { 0 });
        }
        "home.font-name" => {
            patch["typeface"] = match typeface_arg(args)? {
                Some(name) => json!(name),
                None if all(&|s| s.typeface.as_deref() == Some("Georgia"))? => {
                    json!("Calibri")
                }
                None => json!("Georgia"),
            };
        }
        "home.font-size" => {
            patch["fontSize"] = json!(size_arg_px(args)?.unwrap_or(32.0));
        }
        "home.font-color" => {
            patch["color"] = match color::parse(id, &colour_choice(args), color::FONT_COLOR)? {
                None => json!("C00000"),
                Some(color::ColorArgs {
                    paint: Some(color::Paint::Color(c)),
                    ..
                }) => json!(c),
                Some(_) => return Err(no_color(id)),
            };
        }
        "insert.link" => patch["link"] = json!(link_arg(id, args)?),
        "home.grow-font" => patch["fontStep"] = json!("grow"),
        "home.shrink-font" => patch["fontStep"] = json!("shrink"),
        "home.highlight" => {
            // `""` is No Highlight. Only an sRGB colour can highlight (the painter has no theme to resolve against).
            patch["highlight"] = match color::parse(id, &colour_choice(args), color::HIGHLIGHT)? {
                None => json!("FFFF00"),
                Some(color::ColorArgs {
                    paint: Some(color::Paint::None),
                    ..
                }) => json!(""),
                Some(color::ColorArgs {
                    paint: Some(color::Paint::Color(c)),
                    ..
                }) if color::scheme_parts(&c).is_none() => json!(c),
                Some(color::ColorArgs {
                    paint: Some(color::Paint::Color(_)),
                    ..
                }) => {
                    return Err(EditError::Other {
                        message: format!("{id}: highlight takes an RGB colour, not a theme colour"),
                    })
                }
                Some(_) => return Err(no_color(id)),
            };
        }
        "home.char-spacing" => patch["spacing"] = json!(spacing_arg(args)?),
        "home.change-case" => patch["mode"] = json!(case_mode_arg(args)?),
        "home.clear-format" => patch["clear"] = json!(true),
        other => {
            return Err(EditError::Other {
                message: format!("{other} does not take a text range"),
            })
        }
    }
    Ok(())
}

/// The paragraphs a paragraph command names (`fromParagraph` / `toParagraph`), `None` for both when it names none.
fn paragraph_range_args(id: &str, args: &Value) -> Result<(Option<u32>, Option<u32>), EditError> {
    let para = |k: &str| match args.get(k) {
        None => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| EditError::Other {
                message: format!("{id}: `{k}` must be a paragraph number"),
            }),
    };
    let (from, to) = (para("fromParagraph")?, para("toParagraph")?);
    if from.is_some() != to.is_some() {
        return Err(EditError::Other {
            message: format!("{id}: `fromParagraph` and `toParagraph` go together"),
        });
    }
    Ok((from, to))
}

/// The commands that format paragraphs, so act on the paragraphs a caret or selection touches.
const PARAGRAPH_COMMANDS: &[&str] = &[
    "home.align-left",
    "home.align-center",
    "home.align-right",
    "home.align-justify",
    "home.bullets",
    "home.numbering",
    "home.indent",
    "home.outdent",
    "home.line-spacing",
];

/// The table cell a format command names (`cellRow` and `cellCol` go together): `Ok(None)` when it names none.
fn cell_arg(id: &str, args: &Value) -> Result<Option<(u32, u32)>, EditError> {
    let get = |k: &str| match args.get(k) {
        None => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| EditError::Other {
                message: format!("{id}: `{k}` must be a row or column number"),
            }),
    };
    match (get("cellRow")?, get("cellCol")?) {
        (None, None) => Ok(None),
        (Some(row), Some(col)) => Ok(Some((row, col))),
        _ => Err(EditError::Other {
            message: format!("{id}: `cellRow` and `cellCol` go together"),
        }),
    }
}

/// Where a character format with only a caret acts (`caretAt`, a code point offset of the shape's text): `Ok(None)`
/// when the command names no caret.
fn caret_at_arg(id: &str, args: &Value) -> Result<Option<usize>, EditError> {
    match args.get("caretAt") {
        None => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| EditError::Other {
                message: format!("{id}: `caretAt` must be a text offset"),
            }),
    }
}

/// The commands that format characters, so act on a text range when one is named.
const RANGE_STYLE_COMMANDS: &[&str] = &[
    "home.bold",
    "home.italic",
    "home.underline",
    "home.strikethrough",
    "home.double-strike",
    "home.small-caps",
    "home.caps",
    "home.subscript",
    "home.superscript",
    "home.font-name",
    "home.font-size",
    "home.font-color",
    "home.grow-font",
    "home.shrink-font",
    "home.highlight",
    "home.char-spacing",
    "home.change-case",
    "home.clear-format",
    "insert.link",
];

/// The code-point range of text a command names (`rangeFrom` and `rangeTo` go together). `None` for a caret
/// (empty range) or no range at all.
fn text_range_arg(id: &str, args: &Value) -> Result<Option<(usize, usize)>, EditError> {
    let get = |k: &str| -> Result<Option<usize>, EditError> {
        match args.get(k) {
            None => Ok(None),
            Some(v) => v
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .map(Some)
                .ok_or_else(|| EditError::Other {
                    message: format!("{id}: `{k}` must be a text offset"),
                }),
        }
    };
    match (get("rangeFrom")?, get("rangeTo")?) {
        (None, None) => Ok(None),
        (Some(from), Some(to)) if from <= to => Ok((from < to).then_some((from, to))),
        _ => Err(EditError::Other {
            message: format!("{id}: `rangeFrom` and `rangeTo` go together, from not after to"),
        }),
    }
}

/// All of the selected shape's text, when it holds any run text a size step can act on.
fn shape_text_range(
    selection: &SelectionState,
    session: &EditSession<PptxHost, EditHistory>,
) -> Option<(usize, usize)> {
    let id = selection.primary_id()?;
    let el = session
        .host
        .slide(selection.slide_index)
        .ok()?
        .elements
        .iter()
        .find(|e| e.id == id)?;
    let total = crate::edit::range::text_len(el);
    crate::edit::range::range_all(el, 0, total, |_| true)
        .ok()?
        .then_some((0, total))
}

fn no_color(id: &str) -> EditError {
    EditError::Other {
        message: format!("{id}: no colour was given"),
    }
}

fn same_hex(stored: Option<&str>, want: &str) -> bool {
    stored.is_some_and(|c| c.trim().trim_start_matches('#').eq_ignore_ascii_case(want))
}

fn dispatch_table_structure(
    id: &str,
    selection: &SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    let slide = selection.slide_index;
    let planned = {
        let host = &session.host;
        let element_id = match table_target(host, selection) {
            Some(id) => id,
            None => return Ok(()),
        };
        let table = host
            .slide(slide)
            .ok()
            .and_then(|s| s.elements.iter().find(|el| el.id == element_id))
            .and_then(|el| el.table.as_ref());
        let Some(table) = table else {
            return Ok(());
        };
        let rows = table.rows.len();
        let cols = table.column_widths.len();
        let plan = match id {
            "table.insert-row" if rows > 0 => Some((rows - 1, 0usize, "below")),
            "table.delete-row" if rows > 1 => Some((rows - 1, 0, "")),
            "table.insert-column" if cols > 0 => Some((0, cols - 1, "right")),
            "table.delete-column" if cols > 1 => Some((0, cols - 1, "")),
            _ => None,
        };
        plan.map(|(row, col, position)| (element_id, row as u32, col as u32, position.to_string()))
    };
    let Some((element_id, row, col, position)) = planned else {
        return Ok(());
    };
    let op = id.to_string();
    session.run(
        op.clone(),
        ChangeKind::Structure,
        vec![EditScope::Workbook],
        move |host| -> Result<(), EditError> {
            let result = match op.as_str() {
                "table.insert-row" => {
                    host.insert_slide_row(slide, Some(&element_id), None, row, &position, false)
                }
                "table.delete-row" => host
                    .delete_slide_row(slide, Some(&element_id), None, row)
                    .map_err(|e| EditError::Other { message: e }),
                "table.insert-column" => host
                    .insert_slide_column(slide, Some(&element_id), None, col, &position)
                    .map_err(|e| EditError::Other { message: e }),
                "table.delete-column" => host
                    .delete_slide_column(slide, Some(&element_id), None, col)
                    .map_err(|e| EditError::Other { message: e }),
                _ => Ok(()),
            };
            result
        },
    )?;
    Ok(())
}

/// Remove the table `element_id` from the slide as one undo step; the selection lets go of it.
fn delete_table(
    op: &str,
    element_id: String,
    selection: &mut SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    let slide = selection.slide_index;
    let clear_id = element_id.clone();
    session.run(
        op,
        ChangeKind::Structure,
        vec![EditScope::Workbook],
        move |host| -> Result<(), EditError> {
            host.delete_shape(slide, Some(&element_id), None)
                .map_err(|e| EditError::Other { message: e })?;
            Ok(())
        },
    )?;
    if selection.primary_id() == Some(clear_id.as_str()) {
        selection.clear();
    }
    Ok(())
}

/// Table Layout's Rows & Columns and Delete commands, on the cell `cellRow` / `cellCol` (0-based) the caret is in. With
/// no cell given the whole table is selected: Insert Above and Left add at the first row and column, Insert Below and
/// Right after the last, and Delete Rows and Columns delete the table, as they do in PowerPoint when every row or column
/// is selected. Deleting the only row or column left deletes the table too (PowerPoint has no table without a row).
/// Each is one undo step, and a refusal changes nothing.
/// Insert > Header & Footer (#1428) on the current slide (`applyTo` `slide`, the default) or every slide (`all`), as
/// one undo step. `date`: `auto` (a date that updates), `fixed` (with `dateText`) or `off`; `slideNumber`: on or off;
/// `footer`: the footer text, or `false` / absent for none; `notOnTitle`: with `all`, title slides show none of them.
/// Refused with `header_footer_no_placeholder` when no targeted slide's layout has a placeholder for what is asked.
fn dispatch_header_footer(
    id: &str,
    args: &Value,
    selection: &mut SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    use crate::edit::header_footer::{HeaderFooter, HeaderFooterDate, MasterHeaderFooter};
    let refuse = |code: &'static str, message: String| EditError::refused(code, message);
    if args.get("value").is_some() || args.as_object().is_none_or(|o| o.is_empty()) {
        return Err(refuse(
            "header_footer_args",
            format!("{id}: takes date, dateText, footer, slideNumber, applyTo and notOnTitle"),
        ));
    }
    let date = match args.get("date") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some(HeaderFooterDate::Auto),
        Some(v) => match v.as_str().map(str::trim) {
            Some("off" | "none" | "") => None,
            Some("auto") => Some(HeaderFooterDate::Auto),
            Some("fixed") => {
                let text = args
                    .get("dateText")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .ok_or_else(|| {
                        refuse(
                            "header_footer_date_text",
                            format!("{id}: a fixed date needs `dateText`"),
                        )
                    })?;
                Some(HeaderFooterDate::Fixed(text.to_owned()))
            }
            _ => {
                return Err(refuse(
                    "header_footer_date",
                    format!("{id}: `date` is auto, fixed or off"),
                ))
            }
        },
    };
    let footer = match args.get("footer") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => None,
        Some(Value::String(t)) => Some(t.clone()),
        Some(_) => {
            return Err(refuse(
                "header_footer_footer",
                format!("{id}: `footer` is the footer text, or false for none"),
            ))
        }
    };
    let slide_number = args
        .get("slideNumber")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let all = match args.get("applyTo").and_then(Value::as_str) {
        None | Some("slide") => false,
        Some("all") => true,
        Some(other) => {
            return Err(refuse(
                "header_footer_apply_to",
                format!("{id}: `applyTo` is slide or all, not {other}"),
            ))
        }
    };
    let not_on_title = args
        .get("notOnTitle")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let hf = HeaderFooter {
        date,
        slide_number,
        footer,
    };
    let host = &session.host;
    // Apply to All also tells the masters, so PowerPoint's New Slide follows the deck after a save.
    let master = all.then(|| MasterHeaderFooter::of(&hf));
    let slides: Vec<u32> = if all {
        (0..host.slides.len() as u32).collect()
    } else {
        vec![selection.slide_index]
    };
    let plan: Vec<(u32, HeaderFooter)> = slides
        .into_iter()
        .map(|s| {
            let this = if all && not_on_title && host.is_title_slide(s) {
                HeaderFooter::default()
            } else {
                hf.clone()
            };
            (s, this)
        })
        .collect();
    // Something asked for must have a place on some targeted slide: its layout's placeholder, or one on the slide.
    let wanted = |h: &HeaderFooter| -> Vec<&'static str> {
        let mut out = Vec::new();
        if h.date.is_some() {
            out.push("dt");
        }
        if h.footer.is_some() {
            out.push("ftr");
        }
        if h.slide_number {
            out.push("sldNum");
        }
        out
    };
    let asked = plan.iter().any(|(_, h)| !wanted(h).is_empty());
    let fits = plan.iter().any(|(s, h)| {
        let layout = host
            .layout_index_of(*s)
            .and_then(|i| host.catalog.layouts.get(i));
        wanted(h)
            .iter()
            .any(|t| layout.is_some_and(|l| l.decorations.iter().any(|d| d.type_ == *t)))
    });
    if asked && !fits {
        return Err(refuse(
            "header_footer_no_placeholder",
            format!(
                "{id}: the slide's layout has no date, footer or slide number placeholder for this"
            ),
        ));
    }
    session.run(
        id,
        ChangeKind::Structure,
        vec![EditScope::Workbook],
        move |host| {
            for (s, h) in &plan {
                host.set_header_footer(*s, h)
                    .map_err(|message| EditError::Other { message })?;
            }
            if master.is_some() {
                host.master_hf = master;
            }
            Ok(())
        },
    )?;
    Ok(())
}

/// Transitions tab (#1431): change the current slide's transition, or copy it to every slide (`apply-all`), as one
/// undo step. Each command takes `value`:
///
/// - `transitions.effect`: an effect of [`crate::edit::transition::EFFECTS`] by its element name or PowerPoint's name
///   (`fade`, `Uncover`); a new effect starts with its own default direction and duration.
/// - `transitions.options`: a direction the effect takes (`l`, `r`, `u`, `d`, the corners for Cover and Uncover,
///   `horz`/`vert`, `in`/`out`; Split takes `horz`/`vert` as its orientation).
/// - `transitions.duration`: seconds, above 0 and below 60.
/// - `transitions.on-click`: `on`/`off` (`true`/`false`, `1`/`0`); without one it flips.
/// - `transitions.after`: seconds to advance by itself, or `off`.
///
/// `transitions.set` takes `effect`, `dir`, `orient`, `duration` (seconds), `onClick`, `after` (seconds, or null or
/// `off`) and `applyTo` (`slide` or `all`) together. Refusals: `transition_effect`, `transition_option`,
/// `transition_duration`, `transition_after`, `transition_value`.
fn dispatch_transition(
    id: &str,
    args: &Value,
    selection: &mut SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    use crate::edit::transition::{default_duration_ms, directions, SlideTransition, EFFECTS};
    let refuse = |code: &'static str, message: String| EditError::refused(code, message);
    let text = |v: &Value| match v {
        Value::String(s) => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    };
    let slide = selection.slide_index;
    let mut t = session
        .host
        .transition_state(slide)
        .map_err(|message| EditError::Other { message })?;
    let set_effect = |t: &mut SlideTransition, v: &str| -> Result<(), EditError> {
        let name = EFFECTS
            .iter()
            .find(|(e, label)| e.eq_ignore_ascii_case(v) || label.eq_ignore_ascii_case(v))
            .map(|(e, _)| *e)
            .ok_or_else(|| {
                refuse(
                    "transition_effect",
                    format!("{id}: `{v}` is not a transition the gallery offers"),
                )
            })?;
        if t.effect != name {
            t.effect = name.to_owned();
            t.dir = directions(name).map(|(_, d)| d.to_owned());
            t.orient = (name == "split").then(|| "horz".to_owned());
            t.duration_ms = default_duration_ms(name);
        }
        Ok(())
    };
    let set_option = |t: &mut SlideTransition, v: &str| -> Result<(), EditError> {
        if t.effect == "split" && matches!(v, "horz" | "vert") {
            t.orient = Some(v.to_owned());
            return Ok(());
        }
        match directions(&t.effect) {
            Some((dirs, _)) if dirs.contains(&v) => {
                t.dir = Some(v.to_owned());
                Ok(())
            }
            _ => Err(refuse(
                "transition_option",
                format!("{id}: {} has no option `{v}`", t.effect),
            )),
        }
    };
    let seconds = |v: &Value, code: &'static str, max: f64| -> Result<u32, EditError> {
        let n = match v {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().trim_end_matches('s').trim().parse::<f64>().ok(),
            _ => None,
        }
        .filter(|n| n.is_finite() && *n >= 0.0 && *n < max)
        .ok_or_else(|| refuse(code, format!("{id}: give seconds from 0 to below {max}")))?;
        Ok((n * 1000.0).round() as u32)
    };
    let flag = |v: &Value, current: bool| -> Result<bool, EditError> {
        match v {
            Value::Null => Ok(!current),
            Value::Bool(b) => Ok(*b),
            _ => match text(v).as_deref() {
                Some("on" | "true" | "1") => Ok(true),
                Some("off" | "false" | "0") => Ok(false),
                _ => Err(refuse(
                    "transition_value",
                    format!("{id}: value is on or off"),
                )),
            },
        }
    };
    let after = |v: &Value| -> Result<Option<u32>, EditError> {
        match v {
            Value::Null | Value::Bool(false) => Ok(None),
            Value::String(s) if matches!(s.trim(), "off" | "none" | "") => Ok(None),
            v => seconds(v, "transition_after", 86_400.0).map(Some),
        }
    };
    let value = args.get("value").cloned().unwrap_or(Value::Null);
    let mut all = id == "transitions.apply-all";
    match id {
        "transitions.effect" => set_effect(&mut t, &text(&value).unwrap_or_default())?,
        "transitions.options" => set_option(&mut t, &text(&value).unwrap_or_default())?,
        "transitions.duration" => {
            let ms = seconds(&value, "transition_duration", 60.0)?;
            if ms == 0 {
                return Err(refuse(
                    "transition_duration",
                    format!("{id}: the duration must be above 0"),
                ));
            }
            t.duration_ms = ms;
        }
        "transitions.on-click" => t.on_click = flag(&value, t.on_click)?,
        "transitions.after" => t.after_ms = after(&value)?,
        "transitions.set" => {
            let obj = args.as_object().cloned().unwrap_or_default();
            for key in obj.keys() {
                if !matches!(
                    key.as_str(),
                    "effect" | "dir" | "orient" | "duration" | "onClick" | "after" | "applyTo"
                ) {
                    return Err(refuse(
                        "transition_value",
                        format!("{id}: argument `{key}` is not accepted"),
                    ));
                }
            }
            if let Some(v) = obj.get("effect") {
                set_effect(&mut t, &text(v).unwrap_or_default())?;
            }
            for key in ["orient", "dir"] {
                if let Some(v) = obj.get(key).and_then(text) {
                    set_option(&mut t, &v)?;
                }
            }
            if let Some(v) = obj.get("duration") {
                let ms = seconds(v, "transition_duration", 60.0)?;
                if ms == 0 {
                    return Err(refuse(
                        "transition_duration",
                        format!("{id}: the duration must be above 0"),
                    ));
                }
                t.duration_ms = ms;
            }
            if let Some(v) = obj.get("onClick") {
                t.on_click = flag(v, t.on_click)?;
            }
            if let Some(v) = obj.get("after") {
                t.after_ms = after(v)?;
            }
            all = match obj.get("applyTo").and_then(Value::as_str) {
                None | Some("slide") => false,
                Some("all") => true,
                Some(other) => {
                    return Err(refuse(
                        "transition_value",
                        format!("{id}: `applyTo` is slide or all, not {other}"),
                    ))
                }
            };
        }
        _ => {}
    }
    let slides: Vec<u32> = if all {
        (0..session.host.slides.len() as u32).collect()
    } else {
        vec![slide]
    };
    session.run(
        id,
        ChangeKind::Structure,
        vec![EditScope::Workbook],
        move |host| {
            for s in &slides {
                host.set_transition(*s, t.clone())
                    .map_err(|message| EditError::Other { message })?;
            }
            Ok(())
        },
    )?;
    Ok(())
}

/// Change Shape (#1430): every selected shape takes the preset in `value` (or `shapeType`), keeping its text, fill,
/// outline and frame, as one undo step. Refused with `shape_not_selected` when no shape is selected, and
/// `shape_type_unknown` for a preset with no geometry or a line (a shape cannot become a line).
fn dispatch_change_shape(
    id: &str,
    args: &Value,
    selection: &mut SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    let asked = args
        .get("value")
        .or_else(|| args.get("shapeType"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let prst = crate::render::canonical_preset(asked)
        .filter(|p| !crate::render::is_open_line_preset(Some(p)))
        .ok_or_else(|| {
            EditError::refused(
                "shape_type_unknown",
                format!("{id}: `{asked}` is not a shape PowerPoint can change to"),
            )
        })?;
    let targets = command_targets(session, selection, id, Needs::Fill).map_err(|_| {
        EditError::refused("shape_not_selected", format!("{id}: select a shape first"))
    })?;
    let slide = selection.slide_index;
    session.run(
        id,
        ChangeKind::Structure,
        vec![EditScope::Workbook],
        move |host| {
            host.set_shape_types(slide, &targets, prst)
                .map_err(|message| EditError::Other { message })
        },
    )?;
    Ok(())
}

/// The longest shape name the Selection Pane takes (PowerPoint's own limit is about this).
const MAX_SHAPE_NAME_CHARS: usize = 255;

/// Selection Pane (Home > Arrange > Selection Pane), one undo step each:
///
/// - `home.shape-visibility`: `hidden` (`true` hides, `false` shows) for `ids` (shape ids on the current slide),
///   or every shape on the slide with `all: true` (Hide All / Show All); with neither, the selected shapes. A hidden
///   shape is not painted, can't be clicked and leaves the selection, as in PowerPoint.
/// - `home.shape-rename`: `name` (or `value`) for `id` (default: the selected shape).
///
/// Refused with `pane_args` for a bad argument and `pane_no_shape` for a shape that is not on the slide.
fn dispatch_selection_pane(
    id: &str,
    args: &Value,
    selection: &mut SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    let refuse = |code: &'static str, message: String| EditError::refused(code, message);
    let slide = selection.slide_index;
    let on_slide: Vec<(String, bool, Option<String>)> = session
        .host
        .slide(slide)
        .map(|s| {
            s.elements
                .iter()
                .map(|e| (e.id.clone(), e.hidden, e.name.clone()))
                .collect()
        })
        .map_err(|m| refuse("pane_no_shape", format!("{id}: {m}")))?;
    let known = |want: &str| on_slide.iter().any(|(i, ..)| i == want);
    if id == "home.shape-rename" {
        let target = match args.get("id").and_then(Value::as_str) {
            Some(t) => t.to_owned(),
            None => selection.primary_id().map(str::to_owned).ok_or_else(|| {
                refuse("pane_args", format!("{id} needs `id` or a selected shape"))
            })?,
        };
        if !known(&target) {
            return Err(refuse(
                "pane_no_shape",
                format!("{id}: shape `{target}` is not on this slide"),
            ));
        }
        let name = args
            .get("name")
            .or_else(|| args.get("value"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if name.is_empty() || name.chars().any(char::is_control) {
            return Err(refuse(
                "pane_args",
                format!("{id} needs `name`: the shape's new name, one line"),
            ));
        }
        if name.chars().count() > MAX_SHAPE_NAME_CHARS {
            return Err(refuse(
                "pane_args",
                format!("{id}: a shape name has at most {MAX_SHAPE_NAME_CHARS} characters"),
            ));
        }
        if on_slide
            .iter()
            .any(|(i, _, n)| *i == target && n.as_deref() == Some(name))
        {
            return Ok(());
        }
        let name = name.to_owned();
        session.run(
            id,
            ChangeKind::Format,
            vec![EditScope::Workbook],
            move |host| {
                host.rename_shape(slide, &target, &name)
                    .map_err(|message| EditError::Other { message })
            },
        )?;
        return Ok(());
    }
    let hidden = args
        .get("hidden")
        .and_then(Value::as_bool)
        .ok_or_else(|| refuse("pane_args", format!("{id} needs `hidden`: true or false")))?;
    let ids: Vec<String> = if args.get("all").and_then(Value::as_bool) == Some(true) {
        on_slide.iter().map(|(i, ..)| i.clone()).collect()
    } else if let Some(list) = args.get("ids") {
        let list = list
            .as_array()
            .filter(|l| !l.is_empty())
            .ok_or_else(|| refuse("pane_args", format!("{id}: `ids` is a list of shape ids")))?;
        let mut out = Vec::with_capacity(list.len());
        for v in list {
            let i = v.as_str().ok_or_else(|| {
                refuse("pane_args", format!("{id}: `ids` is a list of shape ids"))
            })?;
            if !known(i) {
                return Err(refuse(
                    "pane_no_shape",
                    format!("{id}: shape `{i}` is not on this slide"),
                ));
            }
            out.push(i.to_owned());
        }
        out
    } else if selection.has_selection() {
        selection.element_ids.clone()
    } else {
        return Err(refuse(
            "pane_args",
            format!("{id} needs `ids`, `all` or a selected shape"),
        ));
    };
    // Nothing to change: no undo step.
    let ids: Vec<String> = ids
        .into_iter()
        .filter(|i| on_slide.iter().any(|(j, h, _)| j == i && *h != hidden))
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let changed = ids.clone();
    session.run(
        id,
        ChangeKind::Format,
        vec![EditScope::Workbook],
        move |host| {
            host.set_shapes_hidden(slide, &changed, hidden)
                .map_err(|message| EditError::Other { message })
        },
    )?;
    // A hidden shape can't stay selected (PowerPoint drops it from the selection).
    if hidden {
        let keep: Vec<String> = selection
            .element_ids
            .iter()
            .filter(|i| !ids.contains(i))
            .cloned()
            .collect();
        selection.select(keep);
    }
    Ok(())
}

/// Sections (#1433): Home > Slides > Section and the slide rail's section menu, one undo step each.
///
/// - `home.section-add`: a section starting at the current slide; `name` (or `value`) names it, else `Untitled
///   Section`. With no sections yet, the slides before it go into `Default Section`.
/// - `home.section-rename`: `name` (or `value`), for `section` (an index; default: the current slide's section).
/// - `home.section-remove`: `section` (default: the current slide's); its slides join the section before it.
/// - `home.section-remove-all`.
/// - `home.section-move-up` / `home.section-move-down`: `section` and its slides swap with the neighbouring section.
///
/// Refused with `section_args` for a missing or bad name or index, and `section_none` when the deck has no sections
/// for a command that needs one.
fn dispatch_section(
    id: &str,
    args: &Value,
    selection: &mut SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    let refuse = |code: &'static str, message: String| EditError::refused(code, message);
    let slide = selection.slide_index;
    let name = args
        .get("name")
        .or_else(|| args.get("value"))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_owned());
    let host = &session.host;
    if id != "home.section-add" && host.sections.is_empty() {
        return Err(refuse(
            "section_none",
            format!("{id}: the deck has no sections"),
        ));
    }
    let section = match args.get("section") {
        None | Some(Value::Null) => host
            .slide_sections()
            .get(slide as usize)
            .copied()
            .flatten()
            .unwrap_or(0),
        Some(v) => v
            .as_u64()
            .map(|n| n as usize)
            .filter(|n| *n < host.sections.len())
            .ok_or_else(|| {
                refuse(
                    "section_args",
                    format!("{id}: section is an index below {}", host.sections.len()),
                )
            })?,
    };
    if let Some(n) = name.as_deref() {
        if n.chars().count() > crate::edit::sections::MAX_NAME_CHARS {
            return Err(refuse(
                "section_args",
                format!(
                    "{id}: a section name has at most {} characters",
                    crate::edit::sections::MAX_NAME_CHARS
                ),
            ));
        }
    }
    match id {
        "home.section-rename" => {
            let n = name.clone().filter(|n| !n.is_empty()).ok_or_else(|| {
                refuse("section_args", format!("{id} needs `name`: the new name"))
            })?;
            if host.sections[section].name == n {
                return Ok(());
            }
        }
        "home.section-move-up" if section == 0 => {
            return Err(refuse(
                "section_args",
                format!("{id}: the section is already first"),
            ));
        }
        "home.section-move-down" if section + 1 >= host.sections.len() => {
            return Err(refuse(
                "section_args",
                format!("{id}: the section is already last"),
            ));
        }
        _ => {}
    }
    let id_owned = id.to_owned();
    let keep = host.slides.get(slide as usize).map(|s| s.id.clone());
    session.run(
        id,
        ChangeKind::Structure,
        vec![EditScope::Workbook],
        move |host| {
            let r = match id_owned.as_str() {
                "home.section-add" => host.add_section(slide, name.as_deref()).map(|_| ()),
                "home.section-rename" => {
                    host.rename_section(section, name.as_deref().unwrap_or(""))
                }
                "home.section-remove" => host.remove_section(section),
                "home.section-remove-all" => host.remove_all_sections(),
                "home.section-move-up" => host.move_section(section, true),
                _ => host.move_section(section, false),
            };
            r.map_err(|message| EditError::Other { message })
        },
    )?;
    // The current slide stays the one the user was on, wherever its section moved it.
    if let Some(pos) = keep.and_then(|k| session.host.slides.iter().position(|s| s.id == k)) {
        selection.set_slide(pos as u32);
    }
    Ok(())
}

/// Slide Show > Set Up Slide Show (#1443), one undo step when something changes. Arguments of `slideshow.setup`,
/// each optional (an omitted one keeps its value):
///
/// - `kind` (or `type`): `speaker`, `browse` or `kiosk`.
/// - `loop`, `timings`, `animations`: booleans.
/// - `from` and `to`: the first and last slide to show, 1-based; `all: true` shows every slide.
///
/// `slideshow.use-timings` takes `value` (boolean; omitted toggles). Refused with `show_setup_args` for an unknown
/// kind, a value of the wrong type, or a range outside the deck.
fn dispatch_show_setup(
    id: &str,
    args: &Value,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    let refuse = |message: String| EditError::refused("show_setup_args", message);
    let host = &session.host;
    let mut next = host.current_show_setup().clone();
    let flag = |key: &str| -> Result<Option<bool>, EditError> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v
                .as_bool()
                .map(Some)
                .ok_or_else(|| refuse(format!("{id}: `{key}` is true or false"))),
        }
    };
    if id == "slideshow.use-timings" {
        next.timings = flag("value")?.unwrap_or(!next.timings);
    } else {
        if let Some(kind) = args.get("kind").or_else(|| args.get("type")) {
            let kind = kind
                .as_str()
                .filter(|k| crate::edit::show_setup::KINDS.contains(k))
                .ok_or_else(|| {
                    refuse(format!(
                        "{id}: `kind` is one of {}",
                        crate::edit::show_setup::KINDS.join(", ")
                    ))
                })?;
            next.kind = kind.to_owned();
        }
        if let Some(b) = flag("loop")? {
            next.loop_ = b;
        }
        if let Some(b) = flag("timings")? {
            next.timings = b;
        }
        if let Some(b) = flag("animations")? {
            next.animations = b;
        }
        if flag("all")? == Some(true) {
            next.range = None;
            next.custom = false;
        }
        let num = |key: &str| -> Result<Option<u32>, EditError> {
            match args.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(v) => v
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .map(Some)
                    .ok_or_else(|| refuse(format!("{id}: `{key}` is a slide number"))),
            }
        };
        let (from, to) = (num("from")?, num("to")?);
        if from.is_some() || to.is_some() {
            let count = host.slides.len() as u32;
            let (old_from, old_to) = next.range.unwrap_or((1, count));
            let from = from.unwrap_or(old_from);
            let to = to.unwrap_or(old_to);
            if from < 1 || to < from || to > count {
                return Err(refuse(format!(
                    "{id}: slides {from} to {to} are not within the deck's 1 to {count}"
                )));
            }
            next.range = Some((from, to));
            next.custom = false;
        }
    }
    if next == *host.current_show_setup() {
        return Ok(());
    }
    session.run(
        id,
        ChangeKind::Format,
        vec![EditScope::Workbook],
        move |host| {
            host.show_setup = Some(next.clone());
            Ok(())
        },
    )?;
    Ok(())
}

/// Comments (#1432): the Review tab's comment threads, one undo step per change. Arguments:
///
/// - `review.comment-new`: `text`; optional `x` and `y` (EMU from the slide's top-left) for its marker. On the current
///   slide.
/// - `review.comment-reply`: `id` of the thread (or one of its replies) and `text`.
/// - `review.comment-edit`: `id` of a thread or reply and its new `text`.
/// - `review.comment-resolve`: `id` and `done` (`true` resolves, `false` reopens; default `true`).
/// - `review.comment-delete`: `id` of a thread (its replies go too) or of one reply.
/// - `review.comment-delete-slide` / `review.comment-delete-all`: every comment on the current slide or in the deck.
///
/// New threads and replies take `author`, `initials` and `created` (ISO 8601) from the arguments; the app fills them
/// from `reviewAuthor` and the clock. Refused with `comment_text` for empty text, `comment_missing` for an id the deck
/// does not have, and `comment_none` when there is nothing to change.
fn dispatch_comment(
    id: &str,
    args: &Value,
    selection: &mut SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    use crate::edit::comments::{CommentAuthor, CommentChange};
    let refuse = |code: &'static str, message: String| EditError::refused(code, message);
    let s = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_owned);
    let text = s("text").or_else(|| s("value")).unwrap_or_default();
    let who = CommentAuthor {
        name: s("author")
            .filter(|a| !a.trim().is_empty())
            .unwrap_or_else(|| "Author".to_owned()),
        initials: s("initials").unwrap_or_default(),
        created: s("created").unwrap_or_default(),
    };
    let target = s("id").unwrap_or_default();
    let slide = match id {
        "review.comment-new" | "review.comment-delete-slide" | "review.comment-delete-all" => {
            selection.slide_index
        }
        _ => session.host.comment_slide(&target).ok_or_else(|| {
            refuse(
                "comment_missing",
                format!("{id}: no comment with id `{target}` in the presentation"),
            )
        })?,
    };
    let needs_text = matches!(
        id,
        "review.comment-new" | "review.comment-reply" | "review.comment-edit"
    );
    if needs_text && text.trim().is_empty() {
        return Err(refuse(
            "comment_text",
            format!("{id} needs `text`: the comment"),
        ));
    }
    let pos = match (
        args.get("x").and_then(Value::as_f64),
        args.get("y").and_then(Value::as_f64),
    ) {
        (Some(x), Some(y)) => Some((x.round() as i64, y.round() as i64)),
        // PowerPoint pins a new comment to the selected shape's top right corner; with nothing selected it is on
        // the slide itself.
        _ if id == "review.comment-new" => selection.primary_id().and_then(|sel| {
            let px = nitro_xml_opc::drawingml::EMU_PER_PIXEL as f64;
            let e = session
                .host
                .slide(slide)
                .ok()?
                .elements
                .iter()
                .find(|e| e.id == sel)?;
            let x = e.x_emu.unwrap_or((e.x * px).round() as i64)
                + e.width_emu.unwrap_or((e.width * px).round() as i64);
            Some((x, e.y_emu.unwrap_or((e.y * px).round() as i64)))
        }),
        _ => None,
    };
    let change = match id {
        "review.comment-new" => Some(CommentChange::New { text, pos }),
        "review.comment-reply" => Some(CommentChange::Reply { id: target, text }),
        "review.comment-edit" => Some(CommentChange::Edit { id: target, text }),
        "review.comment-resolve" => Some(CommentChange::Resolve {
            id: target,
            done: args.get("done").and_then(Value::as_bool).unwrap_or(true),
        }),
        "review.comment-delete" => Some(CommentChange::Delete { id: target }),
        "review.comment-delete-slide" => Some(CommentChange::DeleteSlide),
        _ => None,
    };
    let id_owned = id.to_owned();
    session.run(
        id,
        ChangeKind::Meta,
        vec![EditScope::Workbook],
        move |host| {
            let r = match change.clone() {
                Some(c) => host.change_comments(slide, c, &who).map(|_| ()),
                None => host.delete_all_comments(),
            };
            r.map_err(|message| {
                let code = if message.starts_with("no comment") {
                    "comment_missing"
                } else {
                    "comment_none"
                };
                EditError::refused(code, format!("{id_owned}: {message}"))
            })
        },
    )?;
    if id == "review.comment-new" || id == "review.comment-delete-slide" {
        return Ok(());
    }
    // A thread acted on from the pane is shown on its slide.
    selection.set_slide(slide);
    Ok(())
}

/// Animations tab (#1431): the selected shapes' effects in the slide's main sequence, one undo step per change.
///
/// - `animations.effect`: `value` is an effect by name or label (`fade`, `Fly In`, `Disappear`) or `none`; `class`
///   (`entr`, `emph`, `exit`, or a prefix as in `exit:fade`) picks among same-named effects, and without one an
///   entrance is tried first. Each shape
///   gets that effect in place of what it had, keeping its start and delay.
/// - `animations.add`: the same arguments; one more effect after the slide's last.
/// - `animations.options`: `value` is a direction, `bottom`, `left`, `right` or `top` (Fly and Wipe).
/// - `animations.start`: `value` is `click`, `with` or `after` (On Click, With Previous, After Previous).
/// - `animations.duration` / `animations.delay`: `value` in seconds, from 0 to below 60.
/// - `animations.move-earlier` / `animations.move-later`: one place in the play order.
/// - `animations.remove`: the selected shapes' effects.
/// - `animations.reorder`: `index` and `to` (places in the play order, from 0) move one effect (the Animation Pane's
///   drag).
///
/// With `index` (the effect's place in the slide's play order, from 0), `effect`, `options`, `start`, `duration`,
/// `delay`, `move-earlier`, `move-later` and `remove` act on that one effect, as a row of the Animation Pane does,
/// whatever is selected.
///
/// Refused with `animation_effect` for an effect the gallery does not offer, `animation_option`, `animation_start`,
/// `animation_seconds` for a bad value, `animation_none` when the selected shapes have nothing to change, and
/// `animation_index` for an `index` or `to` past the slide's effects, a move past either end, or an edit other than a
/// move or remove to an effect on part of a shape.
fn dispatch_animation(
    id: &str,
    args: &Value,
    selection: &mut SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    use crate::edit::animation::{
        change_animation_at, change_animations, find_effect, AnimationChange, DIRECTIONS, STARTS,
    };
    let refuse = |code: &'static str, message: String| EditError::refused(code, message);
    let value = args.get("value").cloned().unwrap_or(Value::Null);
    let text = match &value {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    let effect = |text: &str| -> Result<(&'static str, &'static str), EditError> {
        // `exit:fade` names the class in the value (the ribbon's form); a `class` argument does the same.
        let (class, text) = match text.split_once(':') {
            Some((c, t)) => (Some(c.trim()), t.trim()),
            None => (
                args.get("class").and_then(Value::as_str).map(str::trim),
                text,
            ),
        };
        let classes: &[&str] = match class {
            Some(c @ ("entr" | "emph" | "exit")) => &[c][..],
            Some(other) => {
                return Err(refuse(
                    "animation_effect",
                    format!("{id}: class is entr, emph or exit, not `{other}`"),
                ))
            }
            None => &["entr", "emph", "exit"],
        };
        classes
            .iter()
            .find_map(|c| find_effect(c, text))
            .map(|d| (d.0, d.1))
            .ok_or_else(|| {
                refuse(
                    "animation_effect",
                    format!("{id}: `{text}` is not an effect the gallery offers"),
                )
            })
    };
    let seconds = |code: &'static str| -> Result<u32, EditError> {
        let n = match &value {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().trim_end_matches('s').trim().parse::<f64>().ok(),
            _ => None,
        }
        .filter(|n| n.is_finite() && *n >= 0.0 && *n < 60.0)
        .ok_or_else(|| refuse(code, format!("{id}: give seconds from 0 to below 60")))?;
        Ok((n * 1000.0).round() as u32)
    };
    let change = match id {
        "animations.effect" if matches!(text.to_ascii_lowercase().as_str(), "none" | "") => {
            AnimationChange::Effect(None)
        }
        "animations.effect" => AnimationChange::Effect(Some(effect(&text)?)),
        "animations.remove" => AnimationChange::Effect(None),
        "animations.add" => {
            let (c, n) = effect(&text)?;
            AnimationChange::Add(c, n)
        }
        "animations.options" => {
            let dir = text.to_ascii_lowercase();
            if !DIRECTIONS.iter().any(|(d, _)| *d == dir) {
                return Err(refuse(
                    "animation_option",
                    format!("{id}: direction is bottom, left, right or top"),
                ));
            }
            AnimationChange::Direction(dir)
        }
        "animations.start" => {
            let start = match text.to_ascii_lowercase().as_str() {
                "click" | "onclick" | "on click" => "click",
                "with" | "withprevious" | "with previous" => "with",
                "after" | "afterprevious" | "after previous" => "after",
                _ => "",
            };
            if !STARTS.contains(&start) {
                return Err(refuse(
                    "animation_start",
                    format!("{id}: start is click, with or after"),
                ));
            }
            AnimationChange::Start(start.to_owned())
        }
        "animations.duration" => AnimationChange::DurationMs(seconds("animation_seconds")?),
        "animations.delay" => AnimationChange::DelayMs(seconds("animation_seconds")?),
        "animations.move-earlier" => AnimationChange::Move(true),
        "animations.reorder" => {
            let to = args.get("to").and_then(Value::as_u64).ok_or_else(|| {
                refuse(
                    "animation_index",
                    format!("{id}: give `index` (the effect's place, from 0) and `to`"),
                )
            })?;
            AnimationChange::MoveTo(to as usize)
        }
        _ => AnimationChange::Move(false),
    };
    // The Animation Pane (and agents) name one effect by its place in the slide's play order (`index`, from 0); the
    // ribbon acts on the selected shapes' effects.
    let index = match args.get("index") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| {
            refuse(
                "animation_index",
                format!("{id}: `index` is the effect's place in the play order, from 0"),
            )
        })? as usize),
    };
    let slide = selection.slide_index;
    let current = session
        .host
        .animations(slide)
        .map_err(|message| EditError::Other { message })?;
    let next = match index {
        Some(index) => change_animation_at(current, index, &change)
            .map_err(|message| refuse("animation_index", format!("{id}: {message}")))?,
        None if id == "animations.reorder" => {
            return Err(refuse(
                "animation_index",
                format!("{id}: give `index` (the effect's place, from 0) and `to`"),
            ))
        }
        None => {
            let targets =
                command_targets(session, selection, id, Needs::Anything).map_err(|_| {
                    EditError::refused("shape_not_selected", format!("{id}: select a shape first"))
                })?;
            change_animations(current, &targets, &change)
                .map_err(|message| refuse("animation_none", format!("{id}: {message}")))?
        }
    };
    if next.as_slice() == current {
        return Ok(());
    }
    session.run(
        id,
        ChangeKind::Structure,
        vec![EditScope::Workbook],
        move |host| {
            host.set_animations(slide, next.clone())
                .map_err(|message| EditError::Other { message })
        },
    )?;
    Ok(())
}

/// Format Background (#1429): the current slide's (or every slide's) background as one undo step.
///
/// Args: a colour as `color` (`RRGGBB`) or `scheme` with optional `lumMod` / `lumOff`, or `reset: true` to drop the
/// slide's own background so the layout's shows; `hideGraphics` (bool) hides or shows the layout's and master's
/// background graphics; `applyTo` is `slide` (default) or `all`. Refused with `background_args` when nothing is
/// given, `background_reset` when a colour and reset come together, and `background_apply_to` for another target.
fn dispatch_background(
    id: &str,
    args: &Value,
    selection: &mut SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    use crate::edit::host::SlideBackground;
    let refuse = |code: &'static str, message: String| EditError::refused(code, message);
    let obj = args.as_object().cloned().unwrap_or_default();
    for key in obj.keys() {
        if !matches!(
            key.as_str(),
            "color"
                | "scheme"
                | "lumMod"
                | "lumOff"
                | "reset"
                | "hideGraphics"
                | "applyTo"
                | "gradient"
                | "data"
        ) {
            return Err(refuse(
                "background_args",
                format!("{id}: argument `{key}` is not accepted"),
            ));
        }
    }
    let paint: serde_json::Map<String, Value> = obj
        .iter()
        .filter(|(k, _)| matches!(k.as_str(), "color" | "scheme" | "lumMod" | "lumOff"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let colour = match color::parse(id, &Value::Object(paint), color::SHAPE_FILL)? {
        Some(chosen) => match chosen.paint {
            Some(color::Paint::Color(c)) => Some(c),
            _ => None,
        },
        None => None,
    };
    let reset = obj.get("reset").and_then(Value::as_bool).unwrap_or(false);
    // Gradient fill: a Gradient variation (light-down, dark-center, ...) of the colour given, or of Accent 1.
    let gradient = match obj.get("gradient") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) if crate::edit::effects::gradient_preset(name).is_some() => {
            Some(name.clone())
        }
        Some(other) => {
            return Err(refuse(
                "gradient_unknown",
                format!(
                "{id}: `gradient` names a variation such as light-down or dark-center, not {other}"
            ),
            ))
        }
    };
    // Picture fill: the image file as base64, stretched over the slide.
    let picture = match obj.get("data") {
        None | Some(Value::Null) => None,
        Some(Value::String(data)) => {
            let bytes = crate::edit::picture::decode_base64(data)
                .map_err(|e| EditError::refused(e.code, e.message))?;
            let info = crate::edit::picture::sniff(&bytes)
                .map_err(|e| EditError::refused(e.code, e.message))?;
            Some(crate::edit::picture::PictureData {
                format: info.format,
                bytes,
                svg: None,
                media: None,
            })
        }
        Some(_) => {
            return Err(refuse(
                "picture_data_missing",
                format!("{id}: `data` is the image file as base64"),
            ))
        }
    };
    let fills =
        usize::from(reset) + usize::from(picture.is_some()) + usize::from(gradient.is_some());
    if fills > 1 || (reset && colour.is_some()) || (picture.is_some() && colour.is_some()) {
        return Err(refuse(
            "background_reset",
            format!("{id}: give one fill (a colour, a gradient, a picture) or reset"),
        ));
    }
    let background = match (colour, gradient, picture, reset) {
        (_, _, Some(image), _) => Some(SlideBackground::Picture(image)),
        (c, Some(preset), _, _) => Some(SlideBackground::Gradient {
            color: c.unwrap_or_else(|| color::encode_scheme("accent1", None, None)),
            preset,
        }),
        (Some(c), None, None, _) => Some(SlideBackground::Solid(c)),
        (None, None, None, true) => Some(SlideBackground::Inherit),
        (None, None, None, false) => None,
    };
    let hide = match obj.get("hideGraphics") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => {
            return Err(refuse(
                "background_args",
                format!("{id}: `hideGraphics` is true or false"),
            ))
        }
    };
    if background.is_none() && hide.is_none() {
        return Err(refuse(
            "background_args",
            format!("{id}: give a colour, gradient, picture, reset or hideGraphics"),
        ));
    }
    let all = match obj.get("applyTo").and_then(Value::as_str) {
        None | Some("slide") => false,
        Some("all") => true,
        Some(other) => {
            return Err(refuse(
                "background_apply_to",
                format!("{id}: `applyTo` is slide or all, not {other}"),
            ))
        }
    };
    let slides: Vec<u32> = if all {
        (0..session.host.slides.len() as u32).collect()
    } else {
        vec![selection.slide_index]
    };
    session.run(
        id,
        ChangeKind::Structure,
        vec![EditScope::Workbook],
        move |host| {
            for s in &slides {
                host.set_slide_background(*s, background.clone(), hide)
                    .map_err(|message| EditError::Other { message })?;
            }
            Ok(())
        },
    )?;
    Ok(())
}

/// Design > Slide Size (#1429). `size` names a preset (`16:9` or `widescreen`, `4:3` or `standard`, `16:10`,
/// `a4`, `letter`), or `width` and `height` give a custom size in `unit` (`in`, the default, `cm`, `pt` or `emu`).
/// `scale` is `fit` (Ensure Fit, the default) or `maximize`. The current size is a no-op with no undo step.
fn dispatch_slide_size(
    id: &str,
    args: &Value,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    use crate::edit::slide_size::{SlideScale, STANDARD, WIDESCREEN};
    let refuse = |code: &'static str, message: String| EditError::refused(code, message);
    let obj = args.as_object().cloned().unwrap_or_default();
    for key in obj.keys() {
        if !matches!(key.as_str(), "size" | "width" | "height" | "unit" | "scale") {
            return Err(refuse(
                "slide_size_args",
                format!("{id}: argument `{key}` is not accepted"),
            ));
        }
    }
    let (cx, cy) = match obj.get("size").and_then(Value::as_str) {
        Some(name) => {
            if obj.contains_key("width") || obj.contains_key("height") {
                return Err(refuse(
                    "slide_size_args",
                    format!("{id}: give a size name or a width and height, not both"),
                ));
            }
            match name.trim().to_ascii_lowercase().as_str() {
                "16:9" | "widescreen" => WIDESCREEN,
                "4:3" | "standard" => STANDARD,
                "16:10" => (10_972_800, 6_858_000),
                "a4" => (9_906_000, 6_858_000),
                "letter" => (9_144_000, 6_858_000),
                other => {
                    return Err(refuse(
                        "slide_size_name",
                        format!(
                            "{id}: `{other}` is not a slide size (16:9, 4:3, 16:10, a4 or letter)"
                        ),
                    ))
                }
            }
        }
        None => {
            let per_unit = match obj.get("unit").and_then(Value::as_str).unwrap_or("in") {
                "in" | "inch" | "inches" => 914_400.0,
                "cm" => 360_000.0,
                "pt" => 12_700.0,
                "emu" => 1.0,
                other => {
                    return Err(refuse(
                        "slide_size_unit",
                        format!("{id}: `unit` is in, cm, pt or emu, not {other}"),
                    ))
                }
            };
            let side = |key: &str| {
                obj.get(key)
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .map(|v| (v * per_unit).round() as i64)
            };
            let current = session.host.slide_size_emu();
            match (side("width"), side("height")) {
                (None, None) => {
                    return Err(refuse(
                        "slide_size_args",
                        format!("{id}: give a size name, or a width and height"),
                    ))
                }
                (w, h) => (w.unwrap_or(current.0), h.unwrap_or(current.1)),
            }
        }
    };
    let scale = match obj.get("scale").and_then(Value::as_str) {
        None => SlideScale::EnsureFit,
        Some(text) => SlideScale::parse(text).ok_or_else(|| {
            refuse(
                "slide_size_scale",
                format!("{id}: `scale` is fit or maximize, not {text}"),
            )
        })?,
    };
    if session.host.slide_size_emu() == (cx, cy) {
        return Ok(());
    }
    session.run(
        id,
        ChangeKind::Structure,
        vec![EditScope::Workbook],
        move |host| {
            host.set_slide_size(cx, cy, scale)
                .map_err(|message| EditError::Other { message })
        },
    )?;
    Ok(())
}

/// Design > Variants > Colors / Fonts (#1429): a built-in scheme by name (`scheme`), or a custom one:
/// `colors` (slot -> hex, any of the twelve) with an optional `name` for Colors, `heading` and `body`
/// faces with an optional `name` for Fonts. One undo step; choosing what is already applied is a no-op.
fn dispatch_theme_variant(
    id: &str,
    args: &Value,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    let now = session.host.theme_variant.clone().unwrap_or_default();
    let next = crate::edit::theme_variant::variant_from_args(id, args, now)?;
    if session.host.theme_variant.as_ref() == Some(&next) {
        return Ok(());
    }
    session.run(
        id,
        ChangeKind::Structure,
        vec![EditScope::Workbook],
        move |host| {
            host.theme_variant = Some(next.clone());
            Ok(())
        },
    )?;
    Ok(())
}

/// Design > Themes (#1429): `theme` (or `value`) names a built-in theme (`edit::theme_variant::BUILTIN_THEMES`); its
/// colour and font sets go into every master's theme as one undo step. The theme already applied is a no-op.
fn dispatch_theme(
    id: &str,
    args: &Value,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    let now = session.host.theme_variant.clone().unwrap_or_default();
    let next = crate::edit::theme_variant::variant_from_args(id, args, now)?;
    if session.host.theme_variant.as_ref() == Some(&next) {
        return Ok(());
    }
    session.run(
        id,
        ChangeKind::Structure,
        vec![EditScope::Workbook],
        move |host| {
            host.theme_variant = Some(next.clone());
            Ok(())
        },
    )?;
    Ok(())
}

/// The style a table takes from Clear Table (`tabledesign.style` with `clear` or `none`): No Style, No Grid.
const CLEAR_TABLE_STYLE: &str = "{2D5ABB26-0587-4C30-8999-92F81FD0307C}";

/// Table Design (#1427): a Table Style Options check (`tabledesign.header-row` .. `banded-columns`) or a table style
/// (`tabledesign.style`) on every selected table, as one undo step.
///
/// A check takes `value` `on`/`off` (or `true`/`false`, `1`/`0`); without one it flips what the first table shows.
/// `tabledesign.style` takes `value`: a built-in style's name (`Medium Style 2 - Accent 1`, any case) or GUID, the
/// style a selected table already names (a deck's own style), or `clear` / `none` for No Style, No Grid. Refused with
/// `table_not_selected` when no table is selected, and `table_style_unknown` for a style it does not know.
fn dispatch_table_look(
    id: &str,
    args: &Value,
    selection: &mut SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    let slide = selection.slide_index;
    let looks: Vec<(String, crate::edit::table::TableLook)> = session
        .host
        .slide(slide)
        .map(|s| {
            selection
                .element_ids
                .iter()
                .filter_map(|sel| {
                    s.elements
                        .iter()
                        .find(|e| e.id == *sel && e.type_ == "table")
                        .map(|e| (e.id.clone(), e.table_look.clone().unwrap_or_default()))
                })
                .collect()
        })
        .unwrap_or_default();
    let Some(first) = looks.first().map(|(_, l)| l.clone()) else {
        return Err(EditError::refused(
            "table_not_selected",
            "Click in a table cell or select a table first.",
        ));
    };
    let value = args.get("value").filter(|v| !v.is_null());
    let looks: Vec<_> = if id == "tabledesign.style" {
        let wanted = value.and_then(Value::as_str).map(str::trim).unwrap_or("");
        let style = if wanted.eq_ignore_ascii_case("clear") || wanted.eq_ignore_ascii_case("none") {
            Some(CLEAR_TABLE_STYLE.to_owned())
        } else {
            crate::table_style_builtins::builtin_table_style_id(wanted).or_else(|| {
                let guid = crate::table_style::normalize_table_style_guid(wanted);
                looks
                    .iter()
                    .filter_map(|(_, l)| l.style_id.as_deref())
                    .find(|have| crate::table_style::normalize_table_style_guid(have) == guid)
                    .map(str::to_owned)
            })
        };
        let Some(style) = style.filter(|_| !wanted.is_empty()) else {
            return Err(EditError::refused(
                "table_style_unknown",
                format!("{id}: `value` names no table style this deck knows (a built-in style's name or GUID, or clear)"),
            ));
        };
        looks
            .into_iter()
            .map(|(el, mut look)| {
                look.style_id = Some(style.clone());
                (el, look)
            })
            .collect()
    } else {
        let on = match value {
            None => !*look_flag(id, &mut first.clone()),
            Some(Value::Bool(b)) => *b,
            Some(v) => match v
                .as_str()
                .map(str::trim)
                .map(str::to_ascii_lowercase)
                .as_deref()
            {
                Some("on" | "true" | "1") => true,
                Some("off" | "false" | "0") => false,
                _ if v.as_u64() == Some(1) => true,
                _ if v.as_u64() == Some(0) => false,
                _ => {
                    return Err(EditError::refused(
                        "table_option_value",
                        format!("{id}: `value` is on or off"),
                    ))
                }
            },
        };
        looks
            .into_iter()
            .map(|(el, mut look)| {
                *look_flag(id, &mut look) = on;
                (el, look)
            })
            .collect()
    };
    session.run(
        id,
        ChangeKind::Format,
        vec![EditScope::Workbook],
        move |host| {
            host.set_table_looks(slide, &looks)
                .map_err(|message| EditError::Other { message })
        },
    )?;
    Ok(())
}

/// The Table Style Options check `id` stands for.
fn look_flag<'a>(id: &str, look: &'a mut crate::edit::table::TableLook) -> &'a mut bool {
    match id {
        "tabledesign.header-row" => &mut look.first_row,
        "tabledesign.total-row" => &mut look.last_row,
        "tabledesign.banded-rows" => &mut look.band_row,
        "tabledesign.first-column" => &mut look.first_col,
        "tabledesign.last-column" => &mut look.last_col,
        _ => &mut look.band_col,
    }
}

/// The Table Design checks for the selected table (`[header row, total row, banded rows, first column, last column,
/// banded columns]`) and the name of its style (its GUID when it is not a built-in style). `None` when no table is
/// selected.
pub fn table_look_state(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    ids: &[&str],
) -> Option<([bool; 6], String)> {
    let s = session.host.slide(slide).ok()?;
    let look = ids.iter().find_map(|sel| {
        s.elements
            .iter()
            .find(|e| e.id == *sel && e.type_ == "table")
            .map(|e| e.table_look.clone().unwrap_or_default())
    })?;
    let style = look
        .style_id
        .as_deref()
        .map(|id| {
            crate::table_style_builtins::builtin_table_style_name(id)
                .map(str::to_owned)
                .unwrap_or_else(|| id.to_owned())
        })
        .unwrap_or_default();
    Some((
        [
            look.first_row,
            look.last_row,
            look.band_row,
            look.first_col,
            look.last_col,
            look.band_col,
        ],
        style,
    ))
}

fn dispatch_table_layout(
    id: &str,
    args: &Value,
    selection: &mut SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    let slide = selection.slide_index;
    let element_id = selection
        .primary_id()
        .filter(|sel| {
            session.host.slide(slide).is_ok_and(|s| {
                s.elements
                    .iter()
                    .any(|el| el.id == *sel && el.type_ == "table")
            })
        })
        .map(str::to_owned)
        .ok_or_else(|| {
            EditError::refused(
                "table_not_selected",
                "Click in a table cell or select a table first.",
            )
        })?;
    let (rows, cols) = session
        .host
        .slide(slide)
        .ok()
        .and_then(|s| s.elements.iter().find(|el| el.id == element_id))
        .and_then(|el| el.table.as_ref())
        .map(|t| (t.rows.len(), t.column_widths.len()))
        .ok_or_else(|| EditError::refused("table_not_selected", "The table has no cells."))?;
    let index = |key: &str, count: usize| -> Result<Option<u32>, EditError> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v
                .as_u64()
                .filter(|n| (*n as usize) < count)
                .and_then(|n| u32::try_from(n).ok())
                .map(Some)
                .ok_or_else(|| {
                    EditError::refused(
                        "table_cell_range",
                        format!("{id}: `{key}` is not a row or column of this table."),
                    )
                }),
        }
    };
    let row = index("cellRow", rows)?;
    let col = index("cellCol", cols)?;
    let last_row = rows.saturating_sub(1) as u32;
    let last_col = cols.saturating_sub(1) as u32;
    let whole_table = match id {
        "tablelayout.delete-row" => row.is_none() || rows <= 1,
        "tablelayout.delete-column" => col.is_none() || cols <= 1,
        _ => false,
    };
    if whole_table {
        return delete_table(id, element_id, selection, session);
    }
    let op = id.to_owned();
    session.run(
        id,
        ChangeKind::Structure,
        vec![EditScope::Workbook],
        move |host| -> Result<(), EditError> {
            let el = Some(element_id.as_str());
            match op.as_str() {
                "tablelayout.row-above" => {
                    host.insert_slide_row_copying(slide, el, row.unwrap_or(0), "above")
                }
                "tablelayout.row-below" => {
                    host.insert_slide_row_copying(slide, el, row.unwrap_or(last_row), "below")
                }
                "tablelayout.col-left" => {
                    host.insert_slide_column_copying(slide, el, col.unwrap_or(0), "left")
                }
                "tablelayout.col-right" => {
                    host.insert_slide_column_copying(slide, el, col.unwrap_or(last_col), "right")
                }
                "tablelayout.delete-row" => host
                    .delete_slide_row(slide, el, None, row.unwrap_or(0))
                    .map_err(|e| EditError::Other { message: e }),
                _ => host
                    .delete_slide_column(slide, el, None, col.unwrap_or(0))
                    .map_err(|e| EditError::Other { message: e }),
            }
        },
    )?;
    Ok(())
}

/// The cells a Table Layout command names, 0-based: `cells` (a list of `[row, col]` pairs, which need not form a
/// rectangle), or the rectangle between `fromRow`/`fromCol` and `toRow`/`toCol`, or the one cell `cellRow`/`cellCol`
/// the caret is in. `None` when none is named. A cell outside the table is refused with `table_cell_range`.
fn named_cells(
    id: &str,
    args: &Value,
    rows: usize,
    cols: usize,
) -> Result<Option<Vec<(usize, usize)>>, EditError> {
    let bad = |what: &str| {
        EditError::refused(
            "table_cell_range",
            format!("{id}: {what} is not a row and column of this table."),
        )
    };
    let index = |key: &str, count: usize| -> Result<Option<usize>, EditError> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n < count)
                .map(Some)
                .ok_or_else(|| bad(&format!("`{key}`"))),
        }
    };
    if let Some(list) = args.get("cells") {
        let pairs = list.as_array().ok_or_else(|| bad("`cells`"))?;
        let mut out = Vec::with_capacity(pairs.len());
        for pair in pairs {
            let at = pair
                .as_array()
                .filter(|p| p.len() == 2)
                .and_then(|p| Some((p[0].as_u64()?, p[1].as_u64()?)))
                .and_then(|(r, c)| Some((usize::try_from(r).ok()?, usize::try_from(c).ok()?)))
                .filter(|(r, c)| *r < rows && *c < cols)
                .ok_or_else(|| bad("a cell of `cells`"))?;
            out.push(at);
        }
        return Ok(Some(out));
    }
    let corners = (
        index("fromRow", rows)?,
        index("fromCol", cols)?,
        index("toRow", rows)?,
        index("toCol", cols)?,
    );
    match corners {
        (Some(r0), Some(c0), Some(r1), Some(c1)) => {
            let (r0, r1) = (r0.min(r1), r0.max(r1));
            let (c0, c1) = (c0.min(c1), c0.max(c1));
            Ok(Some(
                (r0..=r1)
                    .flat_map(|r| (c0..=c1).map(move |c| (r, c)))
                    .collect(),
            ))
        }
        (None, None, None, None) => Ok(match (index("cellRow", rows)?, index("cellCol", cols)?) {
            (Some(r), Some(c)) => Some(vec![(r, c)]),
            (None, None) => None,
            _ => return Err(bad("`cellRow` without `cellCol` (or the other way round)")),
        }),
        _ => Err(bad(
            "a range without all of `fromRow`, `fromCol`, `toRow` and `toCol`",
        )),
    }
}

/// Table Layout's Merge Cells, Split Cells and the cell alignments, on the cells the command names (see
/// [`named_cells`]). Merge needs the cells of a rectangle, Split the cell (`cellRow` / `cellCol`) and the `cols` and
/// `rows` it is split into, the alignments the cells to align (the whole table when none are named). Each is one undo
/// step, and a refusal changes nothing.
fn dispatch_table_cells(
    id: &str,
    args: &Value,
    selection: &mut SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    let slide = selection.slide_index;
    let element_id = selection
        .primary_id()
        .filter(|sel| {
            session.host.slide(slide).is_ok_and(|s| {
                s.elements
                    .iter()
                    .any(|el| el.id == *sel && el.type_ == "table")
            })
        })
        .map(str::to_owned)
        .ok_or_else(|| {
            EditError::refused(
                "table_not_selected",
                "Click in a table cell or select a table first.",
            )
        })?;
    let (rows, cols, all_cells) = session
        .host
        .slide(slide)
        .ok()
        .and_then(|s| s.elements.iter().find(|el| el.id == element_id))
        .and_then(|el| el.table.as_ref())
        .map(|t| {
            let all: Vec<(usize, usize)> = t
                .rows
                .iter()
                .enumerate()
                .flat_map(|(r, row)| (0..row.cells.len()).map(move |c| (r, c)))
                .collect();
            (t.rows.len(), t.column_widths.len(), all)
        })
        .ok_or_else(|| EditError::refused("table_not_selected", "The table has no cells."))?;
    let named = named_cells(id, args, rows, cols)?;
    /// What the command does to the table, decided (and its arguments checked) before the edit opens.
    enum CellsEdit {
        Merge(Vec<(usize, usize)>),
        Split((usize, usize), (u32, u32)),
        Anchor(Vec<(usize, usize)>, CellAnchor),
        Shade(Vec<(usize, usize)>, CellFill),
        Border(Vec<(usize, usize)>, BorderSet, CellEdge),
        Size(CellSize),
        Margins(Vec<(usize, usize)>, [i64; 4]),
    }
    let (kind, edit) = match id {
        "tablelayout.merge" => {
            let cells = named.filter(|c| !c.is_empty()).ok_or_else(|| {
                EditError::refused("table_merge_single", "Select two or more cells to merge.")
            })?;
            (ChangeKind::Structure, CellsEdit::Merge(cells))
        }
        "tablelayout.split" => {
            let size = |key: &str| -> Result<u32, EditError> {
                args.get(key)
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| {
                        EditError::refused(
                            "table_split_size",
                            format!("{id}: `{key}` must be a whole number of at least 1."),
                        )
                    })
            };
            let split = (size("cols")?, size("rows")?);
            let at = match named.as_deref() {
                Some([at]) => *at,
                _ => {
                    return Err(EditError::refused(
                        "table_cell_range",
                        "Click in the merged cell to split first.",
                    ))
                }
            };
            (ChangeKind::Structure, CellsEdit::Split(at, split))
        }
        "tabledesign.shading" => {
            let fill = match color::parse(id, &colour_args(args, &[]), color::SHAPE_FILL)? {
                Some(color::ColorArgs {
                    paint: Some(color::Paint::Color(c)),
                    ..
                }) => CellFill::Solid { color: c },
                Some(color::ColorArgs {
                    paint: Some(color::Paint::None),
                    ..
                }) => CellFill::None,
                _ => return Err(no_color(id)),
            };
            let cells = named.unwrap_or(all_cells);
            (ChangeKind::Format, CellsEdit::Shade(cells, fill))
        }
        "tablelayout.height" | "tablelayout.width" => {
            let px = cell_length_arg(id, args)?;
            let cells = named.unwrap_or_else(|| all_cells.clone());
            let size = if id == "tablelayout.height" {
                CellSize::Height(distinct(cells.iter().map(|c| c.0)), px)
            } else {
                CellSize::Width(distinct(cells.iter().map(|c| c.1)), px)
            };
            (ChangeKind::Structure, CellsEdit::Size(size))
        }
        "tablelayout.distribute-rows" | "tablelayout.distribute-columns" => {
            // One row (or column) picked spreads them all, as PowerPoint does with only the caret in a cell.
            let rows_of = |cells: &[(usize, usize)]| distinct(cells.iter().map(|c| c.0));
            let cols_of = |cells: &[(usize, usize)]| distinct(cells.iter().map(|c| c.1));
            let picked = named.unwrap_or_else(|| all_cells.clone());
            let size = if id == "tablelayout.distribute-rows" {
                let rows = rows_of(&picked);
                CellSize::DistributeRows(if rows.len() > 1 {
                    rows
                } else {
                    rows_of(&all_cells)
                })
            } else {
                let cols = cols_of(&picked);
                CellSize::DistributeColumns(if cols.len() > 1 {
                    cols
                } else {
                    cols_of(&all_cells)
                })
            };
            (ChangeKind::Structure, CellsEdit::Size(size))
        }
        "tablelayout.margins" => {
            let margins = cell_margins_arg(id, args)?;
            let cells = named.unwrap_or(all_cells);
            (ChangeKind::Format, CellsEdit::Margins(cells, margins))
        }
        "tabledesign.borders" => {
            let which = args
                .get("which")
                .or_else(|| args.get("value"))
                .and_then(Value::as_str)
                .and_then(BorderSet::parse)
                .ok_or_else(|| {
                    EditError::refused(
                        "table_border_set",
                        format!(
                            "{id}: `which` must be one of none, all, outside, inside, top, bottom, left, right, \
                             inside-horizontal, inside-vertical."
                        ),
                    )
                })?;
            let picked = color::parse(id, &colour_args(args, &["which", "value"]), BORDER_LINE)?
                .unwrap_or_default();
            let color = match picked.paint {
                Some(color::Paint::Color(c)) => c,
                Some(color::Paint::None) => return Err(no_color(id)),
                None => "000000".to_owned(),
            };
            // `weight` is in points; the model keeps EMU (12,700 to the point). PowerPoint's default pen is 1 pt.
            let width = picked
                .weight_px
                .map_or(12_700, |px| (px * 9_525.0).round() as i64);
            let line = CellEdge {
                color: Some(color),
                width,
            };
            let cells = named.unwrap_or(all_cells);
            (ChangeKind::Format, CellsEdit::Border(cells, which, line))
        }
        _ => {
            let anchor = match id {
                "tablelayout.anchor-top" => CellAnchor::Top,
                "tablelayout.anchor-middle" => CellAnchor::Middle,
                _ => CellAnchor::Bottom,
            };
            let cells = named.unwrap_or(all_cells);
            (ChangeKind::Format, CellsEdit::Anchor(cells, anchor))
        }
    };
    session.run(
        id,
        kind,
        vec![EditScope::Workbook],
        move |host| -> Result<(), EditError> {
            let el = Some(element_id.as_str());
            match &edit {
                CellsEdit::Merge(cells) => host.merge_slide_cells(slide, el, cells).map(|_| ()),
                CellsEdit::Split(at, size) => {
                    host.split_slide_cell(slide, el, *at, *size).map(|_| ())
                }
                CellsEdit::Anchor(cells, anchor) => {
                    host.anchor_slide_cells(slide, el, cells, *anchor)
                }
                CellsEdit::Shade(cells, fill) => {
                    host.shade_slide_cells(slide, el, cells, fill.clone())
                }
                CellsEdit::Border(cells, set, line) => {
                    host.border_slide_cells(slide, el, cells, *set, line.clone())
                }
                CellsEdit::Size(size) => host.resize_slide_table(slide, el, size),
                CellsEdit::Margins(cells, margins) => {
                    host.margin_slide_cells(slide, el, cells, *margins)
                }
            }
        },
    )?;
    Ok(())
}

/// The distinct values of `it`, in order.
fn distinct(it: impl Iterator<Item = usize>) -> Vec<usize> {
    let mut out: Vec<usize> = it.collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Table Layout's Height / Width box: `value`, a length as the size boxes take it (a bare number is inches).
fn cell_length_arg(id: &str, args: &Value) -> Result<f64, EditError> {
    let text = match args.get("value") {
        Some(Value::String(t)) => t.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => {
            return Err(EditError::refused(
                "size_invalid",
                format!("{id}: `value` is a length such as 0.5 in or 2 cm"),
            ))
        }
    };
    crate::editor::format::parse_length_px(id, &text)
}

/// Table Layout > Cell Margins: `value` is a preset (normal, none, narrow, wide), or `left`, `right`, `top` and
/// `bottom` are lengths (inches when bare); a side not named keeps the Normal preset's.
fn cell_margins_arg(id: &str, args: &Value) -> Result<[i64; 4], EditError> {
    if let Some(name) = args.get("value").and_then(Value::as_str) {
        return crate::edit::table::margin_preset(name).ok_or_else(|| {
            EditError::refused(
                "table_margins_invalid",
                format!("{id}: `{name}` is not normal, none, narrow or wide"),
            )
        });
    }
    let mut out = crate::edit::table::margin_preset("normal").unwrap_or_default();
    let mut any = false;
    for (i, key) in ["left", "right", "top", "bottom"].iter().enumerate() {
        let text = match args.get(*key) {
            None | Some(Value::Null) => continue,
            Some(Value::String(t)) => t.clone(),
            Some(Value::Number(n)) => n.to_string(),
            Some(_) => {
                return Err(EditError::refused(
                    "table_margins_invalid",
                    format!("{id}: `{key}` is a length"),
                ))
            }
        };
        any = true;
        // Zero is a margin (None), which the size parser refuses as a size.
        let px = if text
            .trim()
            .trim_end_matches(|c: char| c.is_alphabetic() || c == '"')
            .trim()
            .parse::<f64>()
            == Ok(0.0)
        {
            0.0
        } else {
            crate::editor::format::parse_length_px(id, &text)?
        };
        out[i] = (px * 9525.0).round() as i64;
    }
    if !any {
        return Err(EditError::refused(
            "table_margins_invalid",
            format!("{id}: give a preset as `value`, or `left`, `right`, `top` and `bottom`"),
        ));
    }
    Ok(out)
}

/// Table Design > Borders' pen: a colour and a weight, no dash or arrows.
const BORDER_LINE: color::Accepts = color::Accepts {
    none: false,
    weight: true,
    dash: false,
    paint: true,
    arrows: false,
};

/// The colour arguments of a cell command: `args` without the keys that say which cells (see [`named_cells`]) and
/// without `skip`, so the colour parser does not refuse a pick for naming its cells.
fn colour_args(args: &Value, skip: &[&str]) -> Value {
    const CELL_KEYS: &[&str] = &[
        "cells",
        "fromRow",
        "fromCol",
        "toRow",
        "toCol",
        "cellRow",
        "cellCol",
        "rangeFrom",
        "rangeTo",
        "caretAt",
    ];
    match args {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| !CELL_KEYS.contains(&k.as_str()) && !skip.contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn table_target(host: &PptxHost, selection: &SelectionState) -> Option<String> {
    let slide = host.slide(selection.slide_index).ok()?;
    if let Some(id) = selection.primary_id() {
        if slide
            .elements
            .iter()
            .any(|el| el.id == id && el.type_ == "table")
        {
            return Some(id.to_owned());
        }
    }
    slide
        .elements
        .iter()
        .find(|el| el.type_ == "table")
        .map(|el| el.id.clone())
}

/// Box of an insert command: the caller's `x`/`y`/`width`/`height` (slide px), else the defaults.
/// Insert > Equation and editing one (#1441). `linear` (or `value`) is the equation in Office's linear format;
/// `builtin` names a gallery equation instead. Insert puts it in a new text box centred on the slide (or at `x`/`y`,
/// its centre) and selects it; `equation.edit` changes the one selected equation. Refused with `equation_empty`,
/// `equation_too_long` (over 4000 characters), `equation_builtin` (an unknown gallery name) or
/// `equation_not_selected` (the selection is not one equation).
fn dispatch_equation(
    id: &str,
    args: &Value,
    selection: &mut SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    let linear = crate::edit::equation::requested_linear(id, args)?;
    let slide = selection.slide_index;
    let other = |e: String| EditError::Other { message: e };
    if id == "equation.edit" {
        let target = match selection.element_ids.as_slice() {
            [one] if session.host.equation_of(slide, one).is_some() => one.clone(),
            _ => {
                return Err(EditError::refused(
                    "equation_not_selected",
                    format!("{id}: select one equation first"),
                ))
            }
        };
        return session
            .run(
                id,
                ChangeKind::Structure,
                vec![EditScope::Workbook],
                |host| host.set_equation(slide, &target, &linear).map_err(other),
            )
            .map(|_| ());
    }
    let (w, h) = session.host.slide_px;
    let center = (
        args.get("x").and_then(Value::as_f64).unwrap_or(w / 2.0),
        args.get("y").and_then(Value::as_f64).unwrap_or(h / 2.0),
    );
    let new_id = unused_id(session, slide, "equation");
    session.run(
        id,
        ChangeKind::Structure,
        vec![EditScope::Workbook],
        |host| {
            host.insert_equation(slide, &new_id, &linear, center)
                .map_err(other)
        },
    )?;
    selection.select(std::iter::once(new_id));
    Ok(())
}

/// Insert > SmartArt, the Text Pane and Change Layout (#1442). `layout` (or `value` for `smartart.layout`) names one of
/// the six layouts; `text` is the outline (a line an item, a tab per level), or `items` a list of `{text, level}`.
/// Insert without text starts from the layout's own placeholder text, centred on the slide (or at `x`, `y`, `width`,
/// `height`), and selects it. Refused with `smartart_layout`, `smartart_too_many` (over 60 items), `smartart_empty`
/// or `smartart_not_selected` (the selection is not one diagram this editor lays out).
fn dispatch_smartart(
    id: &str,
    args: &Value,
    selection: &mut SelectionState,
    session: &mut EditSession<PptxHost, EditHistory>,
) -> Result<(), EditError> {
    use crate::edit::smartart::{default_frame, requested_items, requested_layout, SmartLayout};
    let refuse = |code: &'static str, message: String| EditError::refused(code, message);
    let layout_arg = if id == "smartart.layout" {
        args.get("value").or_else(|| args.get("layout"))
    } else {
        args.get("layout")
    };
    let layout = requested_layout(id, layout_arg)?;
    let items = requested_items(id, args)?;
    let slide = selection.slide_index;
    let other = |e: String| EditError::Other { message: e };
    if id == "insert.smartart" {
        let layout = layout.unwrap_or(SmartLayout::BlockList);
        let items = items.unwrap_or_else(|| layout.starter());
        let (x, y, w, h) = placement(args, default_frame(session.host.slide_px));
        let new_id = unused_id(session, slide, "smartart");
        session.run(
            id,
            ChangeKind::Structure,
            vec![EditScope::Workbook],
            |host| {
                host.insert_smartart(slide, &new_id, layout, items.clone(), (x, y, w, h))
                    .map_err(other)
            },
        )?;
        selection.select(std::iter::once(new_id));
        return Ok(());
    }
    let target = match selection.element_ids.as_slice() {
        [one] if session.host.smartart_of(slide, one).is_some() => one.clone(),
        _ => {
            return Err(refuse(
                "smartart_not_selected",
                format!("{id}: select one SmartArt diagram in a layout this editor lays out"),
            ))
        }
    };
    if id == "smartart.layout" && layout.is_none() {
        return Err(refuse(
            "smartart_layout",
            format!("{id}: give the layout as `value`"),
        ));
    }
    if id == "smartart.text" && items.is_none() {
        return Err(refuse(
            "smartart_empty",
            format!("{id}: give the outline as `text`"),
        ));
    }
    session
        .run(
            id,
            ChangeKind::Structure,
            vec![EditScope::Workbook],
            |host| {
                host.set_smartart(slide, &target, items.clone(), layout)
                    .map_err(other)
            },
        )
        .map(|_| ())
}

fn placement(args: &Value, default: (f64, f64, f64, f64)) -> (f64, f64, f64, f64) {
    let num = |key: &str, fallback: f64| args.get(key).and_then(|v| v.as_f64()).unwrap_or(fallback);
    (
        num("x", default.0),
        num("y", default.1),
        num("width", default.2),
        num("height", default.3),
    )
}

/// `<prefix>-<slide>-<n>` with the lowest `n` no element on the slide already uses, so inserting
/// twice (or after a delete) never reuses an id.
fn unused_id(session: &EditSession<PptxHost, EditHistory>, slide: u32, prefix: &str) -> String {
    let taken = |id: &str| {
        session
            .host
            .slide(slide)
            .map(|s| crate::edit::host::element_id_in_use(&s.elements, id))
            .unwrap_or(false)
    };
    (0..)
        .map(|n| format!("{prefix}-{slide}-{n}"))
        .find(|id| !taken(id))
        .expect("unbounded range")
}

fn kind_for_op(id: &str) -> ChangeKind {
    match id {
        "setShapeFill"
        | "setShapeEffects"
        | "setTextEffects"
        | "setShapeLine"
        | "setShapeTextStyle"
        | "setShapeRangeStyle"
        | "setShapeRangeCase"
        | "setCellRangeStyle"
        | "setCellRangeCase"
        | "setCellParagraphsStyle"
        | "setShapeParagraphsAlign"
        | "setShapeParagraphIndent"
        | "setShapeParagraphLevel"
        | "setShapeLineSpacing"
        | "paintShapeFormat" => ChangeKind::Format,
        "addShape" | "addEquation" | "setEquation" | "addSmartArt" | "setSmartArt"
        | "deleteShape" | "duplicateShape" | "bringForward" | "sendBackward" | "bringToFront"
        | "sendToBack" | "groupShapes" | "ungroupShapes" | "patchShapeGeometry" | "addSlide"
        | "deleteSlide" | "duplicateSlide" | "reorderSlide" => ChangeKind::Structure,
        _ => ChangeKind::Other,
    }
}

/// The top-left of each of `ids`; `None` when one of them is not a top-level shape of the slide.
pub(crate) fn top_lefts(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    ids: &[String],
) -> Option<Vec<(f64, f64)>> {
    let slide = session.host.slide(slide).ok()?;
    ids.iter()
        .map(|id| {
            let el = slide.elements.iter().find(|e| e.id == *id)?;
            Some((el.x, el.y))
        })
        .collect()
}

/// Copy each of `sources` (shape id, and where the copy's top-left goes: `None` keeps the duplicate nudge) inside
/// the caller's undo step. Returns the new ids in the order of `sources`.
pub(crate) fn duplicate_into(
    host: &mut PptxHost,
    slide: u32,
    sources: &[(String, Option<(f64, f64)>)],
) -> Result<Vec<String>, EditError> {
    let other = |message: String| EditError::Other { message };
    let mut copies = Vec::with_capacity(sources.len());
    let group = host.new_copy_group(slide).map_err(other)?;
    for (id, at) in sources {
        let new_id = {
            let slide_ref = host.slide(slide).map_err(other)?;
            crate::edit::host::unused_element_id(&slide_ref.elements, &format!("dup-{id}"))
        };
        host.duplicate_shape_in(slide, Some(id), None, Some(&new_id), group)
            .map_err(other)?;
        // The scripted `duplicateShape` op shares the source node (the upstream quirk the differential pins); the
        // editor's copy gets its own XML node, or a saved copy would repeat the source's shape id.
        if let Some(copy) = host
            .slide_mut(slide)
            .ok()
            .and_then(|s| s.elements.iter_mut().find(|e| e.id == new_id))
        {
            copy.clone_xml = copy.xml_share_of.is_some();
        }
        if let Some((x, y)) = *at {
            host.patch_geometry(
                slide,
                Some(&new_id),
                None,
                GeometryPatch {
                    x: Some(x),
                    y: Some(y),
                    ..GeometryPatch::default()
                },
            )
            .map_err(other)?;
        }
        copies.push(new_id);
    }
    Ok(copies)
}

/// Fill slideIndex / elementId from selection when the API caller omitted them.
fn merge_selection_args(id: &str, args: &Value, selection: &SelectionState) -> Value {
    // Paste names its target itself: a missing one is refused, not filled from the selection.
    if id == "pasteText" {
        return args.clone();
    }
    let mut map = match args {
        Value::Object(m) => m.clone(),
        _ => serde_json::Map::new(),
    };
    if !map.contains_key("slideIndex") {
        map.insert("slideIndex".into(), json!(selection.slide_index));
    }
    if !map.contains_key("elementId") {
        if let Some(eid) = selection.primary_id() {
            // Ops that create shapes don't need a selection id.
            if !matches!(id, "addShape" | "addEquation" | "addSmartArt") {
                map.insert("elementId".into(), json!(eid));
            }
        }
    }
    Value::Object(map)
}

/// `(small caps on, all caps on)` for the selected shape. Style wins; else a segment flag.
fn shape_cap_flags(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    element_id: &str,
) -> (bool, bool) {
    session
        .host
        .slide(slide)
        .ok()
        .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
        .map(|e| {
            let small = e
                .text_style
                .as_ref()
                .and_then(|ts| ts.small_caps)
                .or_else(|| {
                    e.text_segments
                        .iter()
                        .find(|seg| seg.small_caps)
                        .map(|_| true)
                })
                .unwrap_or(false);
            let all = e
                .text_style
                .as_ref()
                .and_then(|ts| ts.all_caps)
                .or_else(|| {
                    e.text_segments
                        .iter()
                        .find(|seg| seg.all_caps)
                        .map(|_| true)
                })
                .unwrap_or(false);
            (small, all)
        })
        .unwrap_or((false, false))
}

/// Home toggles that read as pressed for the selected shape `id` on `slide`: the same
/// text-style values the Bold / Italic / Underline / Strikethrough commands flip.
pub fn pressed_commands(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    id: Option<&str>,
) -> Vec<&'static str> {
    pressed_commands_for(session, slide, id, None)
}

/// [`pressed_commands`] where the list buttons read the paragraphs `paragraphs` (`from..=to`, the ones the caret or
/// selection touches) instead of every paragraph of the shape.
pub fn pressed_commands_for(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    id: Option<&str>,
    paragraphs: Option<(u32, u32)>,
) -> Vec<&'static str> {
    let Some(id) = id else {
        return Vec::new();
    };
    let Some(el) = session
        .host
        .slide(slide)
        .ok()
        .and_then(|s| s.elements.iter().find(|e| e.id == id).cloned())
    else {
        return Vec::new();
    };
    let el = crate::edit::range::with_shown_marks(&el).into_owned();
    let ts = el.text_style.as_ref();
    let mut on = Vec::new();
    // With run text, a toggle reads pressed when every run has it (what the next press turns off); else the shape's style.
    if crate::edit::range::every_run(&el, |s| s.bold).unwrap_or_else(|| ts.is_some_and(|t| t.bold))
    {
        on.push("home.bold");
    }
    if crate::edit::range::every_run(&el, |s| s.italic)
        .unwrap_or_else(|| ts.is_some_and(|t| t.italic))
    {
        on.push("home.italic");
    }
    let underline = ts
        .and_then(|t| t.underline)
        .or_else(|| el.text_segments.iter().find(|s| s.underline).map(|_| true))
        .unwrap_or(false);
    if underline {
        on.push("home.underline");
    }
    if shape_strike_flags(session, slide, id).0 {
        on.push("home.strikethrough");
    }
    // Subscript / Superscript read as Bold does: every run at that baseline, else the shape's style (#610).
    for (cmd, want) in [
        ("home.superscript", crate::edit::text::BASELINE_SUPERSCRIPT),
        ("home.subscript", crate::edit::text::BASELINE_SUBSCRIPT),
    ] {
        if crate::edit::range::every_run(&el, |s| s.baseline == Some(want))
            .unwrap_or_else(|| ts.and_then(|t| t.baseline) == Some(want))
        {
            on.push(cmd);
        }
    }
    if let Some(cmd) = paragraph_align_command(&el, paragraphs) {
        on.push(cmd);
    }
    // The paragraphs are counted by the caller from this shape's own text, so they exist; the commands validate a
    // range a host sends.
    let kinds = match paragraphs {
        Some((from, to)) => crate::edit::text::paragraph_kinds_between(&el, from, to),
        None => crate::edit::text::paragraph_bullet_kinds(&el),
    };
    if !kinds.is_empty() && kinds.iter().all(|k| *k == "bullet") {
        on.push("home.bullets");
    }
    if !kinds.is_empty() && kinds.iter().all(|k| *k == "numbered") {
        on.push("home.numbering");
    }
    on
}

/// The alignment button pressed for the paragraphs `from..=to` (all when none is named): the one they all share.
/// A paragraph with no `algn` of its own takes its list level's (the layout and master placeholder, then the master text
/// styles). A placeholder whose levels are not known yet reads as no button pressed rather than a guess (#610).
fn paragraph_align_command(
    el: &crate::edit::host::EditableElement,
    paragraphs: Option<(u32, u32)>,
) -> Option<&'static str> {
    if el.text_segments.is_empty() {
        return None;
    }
    let ranges = crate::edit::text::paragraph_ranges(&el.text_segments);
    let (lo, hi) = paragraphs.map_or((0, ranges.len().checked_sub(1)?), |(f, t)| {
        (f as usize, t as usize)
    });
    let inherits = el.loaded_ph.is_some() || el.placeholder.is_some();
    let mut shared: Option<&'static str> = None;
    for range in ranges.get(lo..=hi)? {
        let first = el.text_segments.get(range.start);
        let level = usize::from(first.and_then(|seg| seg.level).unwrap_or(0));
        let align = first
            .and_then(|seg| seg.align.as_deref())
            .or_else(|| el.level_text.get(level).map(|l| l.align));
        let cmd = match align {
            Some("left") | Some("l") => "home.align-left",
            Some("center") | Some("ctr") => "home.align-center",
            Some("right") | Some("r") => "home.align-right",
            Some("justify") | Some("just") | Some("justLow") | Some("dist") | Some("thaiDist") => {
                "home.align-justify"
            }
            None if el.office_style => "home.align-center",
            None if !inherits => "home.align-left",
            _ => return None,
        };
        match shared {
            Some(prev) if prev != cmd => return None,
            _ => shared = Some(cmd),
        }
    }
    shared
}

/// [`pressed_commands_for`] over every selected shape that holds text: a button reads pressed only when it is pressed
/// for each of them, so a mixed selection shows it released (what the next press turns on for all). One selected
/// shape reads exactly as [`pressed_commands_for`] does.
pub fn pressed_commands_many(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    ids: &[&str],
    paragraphs: Option<(u32, u32)>,
) -> Vec<&'static str> {
    if let [only] = ids {
        return pressed_commands_for(session, slide, Some(only), paragraphs);
    }
    let Ok(on_slide) = session.host.slide(slide) else {
        return Vec::new();
    };
    let per_shape: Vec<Vec<&'static str>> = ids
        .iter()
        .filter(|id| {
            on_slide
                .elements
                .iter()
                .find(|e| e.id == **id)
                .is_some_and(|el| supports(el, Needs::Text))
        })
        .map(|id| pressed_commands_for(session, slide, Some(id), paragraphs))
        .collect();
    let Some((first, rest)) = per_shape.split_first() else {
        return Vec::new();
    };
    first
        .iter()
        .copied()
        .filter(|cmd| rest.iter().all(|p| p.contains(cmd)))
        .collect()
}

/// `(single strikethrough on, double strikethrough on)` for the selected shape.
fn shape_strike_flags(
    session: &EditSession<PptxHost, EditHistory>,
    slide: u32,
    element_id: &str,
) -> (bool, bool) {
    session
        .host
        .slide(slide)
        .ok()
        .and_then(|s| s.elements.iter().find(|e| e.id == element_id))
        .map(|e| {
            let single = e
                .text_style
                .as_ref()
                .and_then(|ts| ts.strike)
                .or_else(|| e.text_segments.iter().find(|seg| seg.strike).map(|_| true))
                .unwrap_or(false);
            let double = e
                .text_style
                .as_ref()
                .and_then(|ts| ts.double_strike)
                .or_else(|| {
                    e.text_segments
                        .iter()
                        .find(|seg| seg.double_strike)
                        .map(|_| true)
                })
                .unwrap_or(false);
            (single, double)
        })
        .unwrap_or((false, false))
}

pub fn register_editor_commands(registry: &mut CommandRegistry) {
    for m in PPTX_EDITOR_COMMANDS {
        let mut cmd = Command::stub(m.id, m.label);
        cmd.editing = m.editing;
        registry.register(cmd);
    }
}

/// Undo and Redo go to the slide they changed when that is not the one in view, as in PowerPoint: a slide that came
/// back, else the first one whose content changed.
fn show_changed_slide(
    before: &[crate::edit::host::EditableSlide],
    now: &[crate::edit::host::EditableSlide],
    selection: &mut SelectionState,
) {
    if let Some(back) = now
        .iter()
        .position(|s| !before.iter().any(|old| old.id == s.id))
    {
        selection.set_slide(back as u32);
        return;
    }
    if before.len() != now.len() {
        return;
    }
    // Compared as a snapshot holds them: what the painter fills in later is not a change.
    let changed = |i: usize| {
        before[i].id != now[i].id
            || serde_json::to_vec(&before[i]).ok() != serde_json::to_vec(&now[i]).ok()
    };
    let current = selection.slide_index as usize;
    if current < now.len() && changed(current) {
        return;
    }
    if let Some(i) = (0..now.len()).find(|&i| changed(i)) {
        selection.set_slide(i as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::host::{EditableElement, EditableSlide};

    fn stub_session() -> EditSession<PptxHost, EditHistory> {
        let host = PptxHost {
            slides: vec![EditableSlide {
                id: "ppt/slides/slide1.xml".into(),
                path: "ppt/slides/slide1.xml".into(),
                notes: None,
                elements: vec![
                    {
                        let mut el = EditableElement::blank("el-a", "shape");
                        el.shape_type = Some("rect".into());
                        el.set_box(10.0, 20.0, 100.0, 50.0, 0.0);
                        el
                    },
                    {
                        let mut el = EditableElement::blank("el-b", "shape");
                        el.shape_type = Some("rect".into());
                        el.set_box(40.0, 60.0, 80.0, 40.0, 0.0);
                        el
                    },
                ],
                source_slide_id: None,
                layout_target: None,
                hidden: false,
                background: None,
                hide_master_shapes: None,
                transition: None,
                transition_dirty: false,
                animations: Vec::new(),
                animations_dirty: false,
                section: None,
                comments: Vec::new(),
                comments_dirty: false,
            }],
            new_slide_template: None,
            dirty_parts: Default::default(),
            notes_dirty: Default::default(),
            structure_dirty: false,
            catalog: Default::default(),
            slide_px: (960.0, 540.0),
            opened_emu: (9_144_000, 5_143_500),
            page: None,
            theme_variant: None,
            master_hf: None,
            sections: Vec::new(),
            sections_dirty: false,
            orig_show_setup: Default::default(),
            show_setup: None,
            media_store: Default::default(),
            chart_parts: Default::default(),
            chart_linked: Default::default(),
        };
        EditSession::new(host, EditHistory::new())
    }

    #[test]
    fn catches_grow_font_jumping_from_18pt_to_a_fixed_size() {
        // Catches: Grow Font on a default 18 pt shape jumping to a fixed 24 pt (32 px) instead of 20 pt.
        assert_eq!(step_shape_font_px(Some(24.0), true), 20.0 * (96.0 / 72.0));
        assert_eq!(step_shape_font_px(None, true), 20.0 * (96.0 / 72.0));
        assert_eq!(step_shape_font_px(Some(24.0), false), 16.0 * (96.0 / 72.0));
    }

    #[test]
    fn schema_slide_ops_run_on_the_live_editor() {
        // Catches: applyEdit addSlide/deleteSlide/duplicateSlide/reorderSlide refused as "unsupported edit op" on an open deck, though edits/schema.json lists them.
        let mut surface = PptxCommandSurface::new(false);
        let mut session = stub_session();
        let mut selection = SelectionState::new(0);
        let run = |s: &mut PptxCommandSurface,
                   sel: &mut SelectionState,
                   sess: &mut EditSession<PptxHost, EditHistory>,
                   id: &str,
                   a: Value| {
            s.dispatch(id, &a, sel, sess)
                .unwrap_or_else(|e| panic!("{id}: {e}"))
        };
        run(
            &mut surface,
            &mut selection,
            &mut session,
            "duplicateSlide",
            json!({ "index": 0 }),
        );
        run(
            &mut surface,
            &mut selection,
            &mut session,
            "duplicateSlide",
            json!({ "index": 0 }),
        );
        assert_eq!(session.host.slides.len(), 3);
        session.host.slides[2].elements.clear();
        run(
            &mut surface,
            &mut selection,
            &mut session,
            "reorderSlide",
            json!({ "from": 2, "to": 0 }),
        );
        assert!(session.host.slides[0].elements.is_empty());
        selection.set_slide(2);
        run(
            &mut surface,
            &mut selection,
            &mut session,
            "deleteSlide",
            json!({ "index": 2 }),
        );
        assert_eq!(session.host.slides.len(), 2);
        assert_eq!(
            selection.slide_index, 1,
            "selection left on a slide that is gone"
        );
        session.undo().expect("undo");
        assert_eq!(session.host.slides.len(), 3);
    }

    #[test]
    fn catches_delete_shortcut_command_removes_selected_shape() {
        // Catches: home.delete not removing the selected shape via the editor surface (#88).
        let mut surface = PptxCommandSurface::new(false);
        let mut session = stub_session();
        let mut selection = SelectionState::new(0);
        selection.select(vec!["el-a".into()]);
        surface
            .dispatch("home.delete", &Value::Null, &mut selection, &mut session)
            .expect("delete");
        assert_eq!(session.host.slides[0].elements.len(), 1);
        assert_eq!(session.host.slides[0].elements[0].id, "el-b");
        assert!(!selection.has_selection());
        assert!(session.can_undo());
    }

    #[test]
    fn catches_align_taking_one_undo_step_per_shape() {
        // Catches: Align Left recording one history step per moved shape, so one Ctrl+Z only half-undoes it (#619).
        let mut surface = PptxCommandSurface::new(false);
        let mut session = stub_session();
        let mut selection = SelectionState::new(0);
        selection.select(vec!["el-a".into(), "el-b".into()]);
        surface
            .dispatch(
                "arrange.align-left",
                &Value::Null,
                &mut selection,
                &mut session,
            )
            .expect("align");
        let xs: Vec<f64> = session.host.slides[0]
            .elements
            .iter()
            .map(|e| e.x)
            .collect();
        assert_eq!(xs, vec![10.0, 10.0]);
        session.undo().expect("undo");
        let xs: Vec<f64> = session.host.slides[0]
            .elements
            .iter()
            .map(|e| e.x)
            .collect();
        assert_eq!(xs, vec![10.0, 40.0]);
        assert!(!session.can_undo());
    }

    #[test]
    fn catches_align_to_slide_ignoring_the_mode_toggle() {
        // Catches: Align to Slide still measuring against the selection (#619).
        let mut surface = PptxCommandSurface::new(false);
        surface.set_canvas(400.0, 300.0);
        let mut session = stub_session();
        // The slide's own size wins over the canvas the view set (Slide Size changes it after).
        session.host.slide_px = (400.0, 300.0);
        let mut selection = SelectionState::new(0);
        selection.select(vec!["el-a".into(), "el-b".into()]);
        for id in ["arrange.align-to-slide", "arrange.align-right"] {
            surface
                .dispatch(id, &Value::Null, &mut selection, &mut session)
                .expect(id);
        }
        let right: Vec<f64> = session.host.slides[0]
            .elements
            .iter()
            .map(|e| e.x + e.width)
            .collect();
        assert_eq!(right, vec![400.0, 400.0]);
    }

    /// `el-a`, `el-b` and `el-c` are rectangles holding "hi"; `pic` is a picture and `line` a line.
    fn styled_session() -> EditSession<PptxHost, EditHistory> {
        let mut session = stub_session();
        let slide = &mut session.host.slides[0];
        let mut c = EditableElement::blank("el-c", "shape");
        c.shape_type = Some("rect".into());
        c.set_box(200.0, 20.0, 60.0, 30.0, 0.0);
        let pic = EditableElement::blank("pic", "picture");
        let mut line = EditableElement::blank("line", "shape");
        line.shape_type = Some("line".into());
        line.set_box(0.0, 300.0, 100.0, 0.0, 0.0);
        slide.elements.extend([c, pic, line]);
        for el in &mut slide.elements {
            if el.text_body && el.id.starts_with("el-") {
                el.text_segments = vec![crate::edit::shapes::TextSegmentSnap {
                    text: "hi".into(),
                    ..Default::default()
                }];
            }
        }
        session
    }

    fn select(ids: &[&str]) -> SelectionState {
        let mut selection = SelectionState::new(0);
        selection.select(ids.iter().map(|s| s.to_string()));
        selection
    }

    fn el<'a>(session: &'a EditSession<PptxHost, EditHistory>, id: &str) -> &'a EditableElement {
        session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.id == id)
            .expect("shape")
    }

    #[test]
    fn catches_multi_selection_styling_only_the_first_shape_or_one_undo_per_shape() {
        // Catches: fill, outline, font colour, size and Bold patching only `primary_id()` of a multi-selection
        // (#1285), or taking one undo step per shape so a single Ctrl+Z only half-reverts the styling.
        let mut surface = PptxCommandSurface::new(false);
        let mut session = styled_session();
        let mut selection = select(&["el-a", "el-b", "el-c"]);
        let every = |session: &EditSession<PptxHost, EditHistory>,
                     f: &dyn Fn(&EditableElement) -> bool| {
            ["el-a", "el-b", "el-c"].iter().all(|id| f(el(session, id)))
        };
        let run = |surface: &mut PptxCommandSurface,
                   session: &mut EditSession<PptxHost, EditHistory>,
                   selection: &mut SelectionState,
                   id: &str,
                   args: Value| {
            surface.dispatch(id, &args, selection, session).expect(id);
        };
        run(
            &mut surface,
            &mut session,
            &mut selection,
            "home.shape-fill",
            json!({"color": "FF0000"}),
        );
        assert!(every(&session, &|e| e.fill_color.as_deref() == Some("FF0000")));
        run(
            &mut surface,
            &mut session,
            &mut selection,
            "home.shape-outline",
            json!({"color": "0000FF", "weight": 3.0, "dash": "dash"}),
        );
        assert!(every(&session, &|e| e.stroke_color.as_deref()
            == Some("0000FF")
            && e.stroke_dash.as_deref() == Some("dash")));
        run(
            &mut surface,
            &mut session,
            &mut selection,
            "home.font-color",
            json!({"color": "00AA00"}),
        );
        assert!(every(&session, &|e| e.text_segments[0].color.as_deref()
            == Some("00AA00")));
        run(
            &mut surface,
            &mut session,
            &mut selection,
            "home.font-size",
            json!({"size": 20.0}),
        );
        assert!(every(&session, &|e| e.text_segments[0].font_size
            == Some(20.0 * (96.0 / 72.0))));
        run(
            &mut surface,
            &mut session,
            &mut selection,
            "home.bold",
            Value::Null,
        );
        assert!(every(&session, &|e| e.text_segments[0].bold));
        // One Ctrl+Z takes Bold off every shape, the next one the size, and so on: one step per command.
        session.undo().expect("undo bold");
        assert!(every(&session, &|e| !e.text_segments[0].bold));
        assert!(every(&session, &|e| e.text_segments[0].font_size.is_some()));
        session.undo().expect("undo size");
        assert!(every(&session, &|e| e.text_segments[0].font_size.is_none()));
        session.undo().expect("undo colour");
        session.undo().expect("undo outline");
        assert!(every(&session, &|e| e.stroke_color.is_none()));
        session.undo().expect("undo fill");
        assert!(every(&session, &|e| e.fill_color.is_none()));
        assert!(!session.can_undo(), "more than one undo step per command");
    }

    #[test]
    fn catches_mixed_selection_toggle_turning_each_shape_the_other_way() {
        // Catches: Bold over a selection where only one shape is bold flipping each shape on its own (the bold one
        // off, the others on) instead of turning it on for all, as PowerPoint's button reads (pressed only when all are).
        let mut surface = PptxCommandSurface::new(false);
        let mut session = styled_session();
        session.host.slides[0].elements[0].text_segments[0].bold = true;
        let mut selection = select(&["el-a", "el-b"]);
        surface
            .dispatch("home.bold", &Value::Null, &mut selection, &mut session)
            .expect("bold");
        assert!(el(&session, "el-a").text_segments[0].bold);
        assert!(el(&session, "el-b").text_segments[0].bold);
        surface
            .dispatch("home.bold", &Value::Null, &mut selection, &mut session)
            .expect("bold off");
        assert!(!el(&session, "el-a").text_segments[0].bold);
        assert!(!el(&session, "el-b").text_segments[0].bold);
    }

    #[test]
    fn catches_command_hitting_shapes_that_cannot_take_it_or_passing_a_selection_none_can() {
        // Catches: Fill reaching a line, Font reaching a picture (skipped when others in the selection can take it),
        // and a command that no selected shape can take succeeding silently instead of being refused (#1285).
        let mut surface = PptxCommandSurface::new(false);
        let mut session = styled_session();
        let mut selection = select(&["pic", "el-a", "line"]);
        surface
            .dispatch(
                "home.shape-fill",
                &json!({"color": "FF0000"}),
                &mut selection,
                &mut session,
            )
            .expect("fill");
        assert_eq!(el(&session, "el-a").fill_color.as_deref(), Some("FF0000"));
        assert!(el(&session, "line").fill_color.is_none());
        assert!(el(&session, "pic").fill_color.is_none());
        surface
            .dispatch("home.bold", &Value::Null, &mut selection, &mut session)
            .expect("bold");
        assert!(el(&session, "el-a").text_segments[0].bold);
        assert!(el(&session, "pic").text_segments.is_empty());
        // Nothing selected can take a fill, a font, or an arrowhead on a rectangle: each is refused, no step recorded.
        let mut session = styled_session();
        for (ids, command, args) in [
            (
                vec!["pic", "line"],
                "home.shape-fill",
                json!({"color": "FF0000"}),
            ),
            (vec!["pic", "line"], "home.bold", Value::Null),
            (vec!["pic"], "home.font-size", json!({"size": 20.0})),
            (
                vec!["el-a", "el-b"],
                "home.shape-outline",
                json!({"arrows": {"tail": {"type": "triangle"}}}),
            ),
        ] {
            let mut selection = select(&ids);
            let err = surface
                .dispatch(command, &args, &mut selection, &mut session)
                .expect_err(command);
            assert!(
                err.to_string().starts_with("no_applicable_shape"),
                "{command}: {err}"
            );
        }
        assert!(
            !session.can_undo(),
            "a refused command recorded an undo step"
        );
    }

    #[test]
    fn catches_shape_commands_with_nothing_selected_acting_on_some_shape() {
        // Catches: a shape command with an empty selection being aimed at the slide's first shape, or passing without
        // an error the host can show (#1285).
        let mut surface = PptxCommandSurface::new(false);
        let mut session = styled_session();
        let before = session.host.clone();
        for command in [
            "home.bold",
            "home.font-size",
            "home.shape-fill",
            "home.shape-outline",
            "home.align-center",
            "home.bring-to-front",
            "arrange.rotate-right",
            "arrange.flip-horizontal",
        ] {
            let mut selection = SelectionState::new(0);
            let err = surface
                .dispatch(command, &Value::Null, &mut selection, &mut session)
                .expect_err(command);
            assert!(
                err.to_string().starts_with("no_selection"),
                "{command}: {err}"
            );
        }
        assert_eq!(session.host.slides[0].elements, before.slides[0].elements);
        assert!(!session.can_undo());
    }

    #[test]
    fn catches_rotate_and_flip_missing_a_shape_or_costing_several_undo_steps() {
        // Catches: Rotate Right 90 / Flip turning only the first selected shape, a flip leaving a rotated shape's angle
        // alone (so it no longer looks mirrored), or one undo step per shape (#1285).
        let mut surface = PptxCommandSurface::new(false);
        let mut session = styled_session();
        let mut selection = select(&["el-a", "el-b"]);
        let mut run = |id: &str, session: &mut EditSession<PptxHost, EditHistory>| {
            surface
                .dispatch(id, &Value::Null, &mut selection, session)
                .expect(id);
        };
        run("arrange.rotate-right", &mut session);
        assert_eq!(
            (el(&session, "el-a").rotation, el(&session, "el-b").rotation),
            (90.0, 90.0)
        );
        run("arrange.rotate-left", &mut session);
        run("arrange.rotate-left", &mut session);
        assert_eq!(
            (el(&session, "el-a").rotation, el(&session, "el-b").rotation),
            (270.0, 270.0)
        );
        run("arrange.flip-horizontal", &mut session);
        for id in ["el-a", "el-b"] {
            let e = el(&session, id);
            assert!(e.flip_horizontal && !e.flip_vertical, "{id}");
            assert_eq!(e.rotation, 90.0, "{id}: a flip mirrors the angle too");
        }
        run("arrange.flip-vertical", &mut session);
        assert!(el(&session, "el-a").flip_vertical && el(&session, "el-b").flip_vertical);
        session.undo().expect("undo flip vertical");
        assert!(!el(&session, "el-a").flip_vertical && !el(&session, "el-b").flip_vertical);
        assert!(el(&session, "el-a").flip_horizontal && el(&session, "el-b").flip_horizontal);
    }

    #[test]
    fn catches_multi_selection_z_order_losing_the_relative_order_or_taking_several_steps() {
        // Catches: Bring to Front over two selected shapes moving only the first, reversing them, or recording one
        // undo step per shape (#1285).
        let mut surface = PptxCommandSurface::new(false);
        let mut session = styled_session();
        let mut selection = select(&["el-b", "el-a"]);
        surface
            .dispatch(
                "home.bring-to-front",
                &Value::Null,
                &mut selection,
                &mut session,
            )
            .expect("front");
        let order: Vec<&str> = session.host.slides[0]
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(order, ["el-c", "pic", "line", "el-a", "el-b"]);
        session.undo().expect("undo");
        let order: Vec<&str> = session.host.slides[0]
            .elements
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(order, ["el-a", "el-b", "el-c", "pic", "line"]);
        assert!(!session.can_undo());
    }

    #[test]
    fn catches_readonly_blocks_insert_shape() {
        // Catches: insert.shape running while the pptx editor is read-only (#88).
        let mut surface = PptxCommandSurface::new(true);
        assert!(!surface.is_enabled("insert.shape"));
        let mut session = stub_session();
        let mut selection = SelectionState::new(0);
        assert!(surface
            .dispatch("insert.shape", &Value::Null, &mut selection, &mut session)
            .is_err());
    }

    #[test]
    fn catches_insert_shape_reusing_an_id_and_ignoring_the_placed_box() {
        // Catches: a second Insert > Shape reusing id "shape-editor" (two shapes, one id) and the
        // gallery's preset and click/drag box being dropped for a fixed rectangle (#602).
        let mut surface = PptxCommandSurface::new(false);
        let mut session = stub_session();
        let mut selection = SelectionState::new(0);
        let args =
            json!({"shapeType": "roundRect", "x": 30.0, "y": 40.0, "width": 90.0, "height": 60.0});
        for _ in 0..2 {
            surface
                .dispatch("insert.shape", &args, &mut selection, &mut session)
                .expect("insert shape");
        }
        surface
            .dispatch(
                "insert.text-box",
                &json!({"x": 5.0, "y": 6.0, "width": 70.0, "height": 20.0}),
                &mut selection,
                &mut session,
            )
            .expect("insert text box");
        let els = &session.host.slide(0).expect("slide").elements;
        let ids: std::collections::HashSet<_> = els.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids.len(), els.len(), "duplicate element ids: {ids:?}");
        let shape = els
            .iter()
            .find(|e| e.id == "shape-0-0")
            .expect("first shape");
        assert_eq!(shape.shape_type.as_deref(), Some("roundRect"));
        assert_eq!(
            (shape.x, shape.y, shape.width, shape.height),
            (30.0, 40.0, 90.0, 60.0)
        );
        let tb = els
            .iter()
            .find(|e| e.id == "text-box-0-0")
            .expect("text box");
        assert_eq!((tb.x, tb.y, tb.width, tb.height), (5.0, 6.0, 70.0, 20.0));
        assert_eq!(selection.primary_id(), Some("text-box-0-0"));
    }

    fn three_paragraphs(session: &mut EditSession<PptxHost, EditHistory>) {
        let seg = |t: &str| crate::edit::shapes::TextSegmentSnap {
            text: t.into(),
            ..Default::default()
        };
        let sep = crate::edit::shapes::TextSegmentSnap {
            text: "\n".into(),
            is_paragraph_break: true,
            ..Default::default()
        };
        let el = &mut session.host.slides[0].elements[0];
        el.type_ = "shape".into();
        el.text_segments = vec![seg("a"), sep.clone(), seg("b"), sep, seg("c")];
    }

    fn levels(session: &EditSession<PptxHost, EditHistory>) -> Vec<u8> {
        let el = &session.host.slides[0].elements[0];
        (0..crate::edit::text::paragraph_count(el))
            .map(|p| crate::edit::text::paragraph_level(el, p))
            .collect()
    }

    #[test]
    fn catches_list_level_changing_the_wrong_paragraphs_or_taking_extra_undo_steps() {
        // Catches: Tab with the caret in paragraph 3 changing paragraph 1 (the old first-paragraph indent), a
        // selection touching two paragraphs changing a third, a level running past 0..=8, a no-op that still
        // records an undo step, and one demotion needing more than one Ctrl+Z.
        let mut surface = PptxCommandSurface::new(false);
        let mut session = stub_session();
        three_paragraphs(&mut session);
        let mut selection = SelectionState::new(0);
        selection.select(vec!["el-a".into()]);
        let mut run = |id: &str, from: u32, to: u32, session: &mut _, selection: &mut _| {
            let args = json!({ "fromParagraph": from, "toParagraph": to });
            surface.dispatch(id, &args, selection, session).expect(id);
        };
        run("home.indent", 2, 2, &mut session, &mut selection);
        assert_eq!(levels(&session), [0, 0, 1]);
        run("home.indent", 0, 1, &mut session, &mut selection);
        assert_eq!(levels(&session), [1, 1, 1]);
        for _ in 0..12 {
            run("home.indent", 2, 2, &mut session, &mut selection);
        }
        assert_eq!(levels(&session), [1, 1, 8]);
        // The refused demotions past level 8 left no step: one Ctrl+Z takes 8 back to 7.
        session.undo().expect("undo");
        assert_eq!(levels(&session), [1, 1, 7]);
        let mut fresh = stub_session();
        three_paragraphs(&mut fresh);
        let mut sel = SelectionState::new(0);
        sel.select(vec!["el-a".into()]);
        let mut surface = PptxCommandSurface::new(false);
        let args = json!({ "fromParagraph": 1, "toParagraph": 1 });
        surface
            .dispatch("home.outdent", &args, &mut sel, &mut fresh)
            .expect("outdent at 0");
        assert!(!fresh.can_undo(), "Shift+Tab at level 0 made an undo step");
        surface
            .dispatch("home.indent", &args, &mut sel, &mut fresh)
            .expect("indent");
        assert_eq!(levels(&fresh), [0, 1, 0]);
        fresh.undo().expect("undo");
        assert_eq!(levels(&fresh), [0, 0, 0]);
        assert!(!fresh.can_undo());
    }
}
