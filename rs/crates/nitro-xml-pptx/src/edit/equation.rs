// SPDX-License-Identifier: MIT
//! Insert > Equation (#1441): a text box whose text body is one equation.
//!
//! The model keeps the equation as the linear text Office's equation editor takes; the save builds it into Office Math
//! (`a14:m` in the Choice of an `mc:AlternateContent`, the linear text in its Fallback for apps without equations), and
//! the paint draws it built up. The shape's text is the same linear text, so typing in it, Find, and an agent's
//! `set_shape_text` all change the equation.

use serde::{Deserialize, Serialize};

use nitro_xml_opc::edit::{ChangeKind, Command, CommandRegistry, EditError};
use serde_json::Value;

use super::host::{EditableElement, PptxHost};

/// The equation a shape is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EquationSnap {
    /// As typed: `x=(-b±√(b^2-4ac))/2a`.
    pub linear: String,
    /// On its own line (`m:oMathPara`), as Insert > Equation makes it.
    #[serde(default = "yes")]
    pub display: bool,
    /// Changed since open: the save writes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dirty: bool,
}

fn yes() -> bool {
    true
}

/// The equations Insert > Equation offers, as PowerPoint's gallery names them, in linear text.
pub const BUILT_IN: &[(&str, &str)] = &[
    ("Area of Circle", "A=πr^2"),
    ("Binomial Theorem", "(x+a)^n=∑_(k=0)^n▒(n¦k) x^k a^(n-k)"),
    ("Expansion of a Sum", "(1+x)^n=1+nx/1!+(n(n-1) x^2)/2!+⋯"),
    (
        "Fourier Series",
        "f(x)=a_0+∑_(n=1)^∞▒(a_n cos⁡〖nπx/L〗+b_n sin⁡〖nπx/L〗)",
    ),
    ("Pythagorean Theorem", "a^2+b^2=c^2"),
    ("Quadratic Formula", "x=(-b±√(b^2-4ac))/2a"),
    ("Taylor Expansion", "e^x=1+x/1!+x^2/2!+x^3/3!+⋯,  -∞<x<∞"),
    (
        "Trig Identity 1",
        "sin⁡α±sin⁡β=2 sin⁡〖1/2(α±β)〗 cos⁡〖1/2(α∓β)〗",
    ),
    (
        "Trig Identity 2",
        "cos⁡α+cos⁡β=2 cos⁡〖1/2(α+β)〗 cos⁡〖1/2(α-β)〗",
    ),
];

/// A loaded equation shape shows its linear text as its text, unchanged, so the save keeps its XML until it is edited.
pub(crate) fn show_as_linear(el: &mut EditableElement) {
    let Some(q) = el.equation.as_ref() else {
        return;
    };
    let segments = vec![super::shapes::TextSegmentSnap {
        text: q.linear.clone(),
        ..super::shapes::TextSegmentSnap::default()
    }];
    el.text = Some(q.linear.clone());
    el.orig_text = Some(q.linear.clone());
    el.orig_stored_text = Some(super::shapes::stored_text_of(&segments));
    el.text_segments = segments;
}

/// The size an equation's box starts at, in px, for `font_px` text: wide enough for its characters, tall enough for a
/// stacked fraction. The paint draws the equation whatever the box; this is where the handles go.
pub fn box_size(linear: &str, font_px: f64) -> (f64, f64) {
    let expr = nitro_xml_render::math::parse_linear(linear);
    let chars = count_chars(&expr);
    let rows = rows(&expr);
    let width = (chars as f64 * font_px * 0.62 + font_px).clamp(font_px * 2.0, 1600.0);
    let height = (rows as f64 * font_px * 1.25 + font_px * 0.6).max(font_px * 1.8);
    (width.round(), height.round())
}

fn count_chars(expr: &[nitro_xml_render::math::Node]) -> usize {
    use nitro_xml_render::math::Node;
    expr.iter()
        .map(|n| match n {
            Node::Text { text, .. } => text.chars().count(),
            Node::Frac { num, den, .. } => count_chars(num).max(count_chars(den)),
            Node::Script { base, sub, sup } => {
                count_chars(base)
                    + (sub
                        .as_deref()
                        .map_or(0, count_chars)
                        .max(sup.as_deref().map_or(0, count_chars))
                        + 1)
                        * 2
                        / 3
            }
            Node::Rad { deg, body } => {
                count_chars(body) + 1 + deg.as_deref().map_or(0, count_chars) / 2
            }
            Node::Nary { body, sub, sup, .. } => {
                count_chars(body)
                    + 1
                    + sub
                        .as_deref()
                        .map_or(0, count_chars)
                        .max(sup.as_deref().map_or(0, count_chars))
                        / 2
            }
            Node::Delim { items, .. } => {
                items.iter().map(|i| count_chars(i)).sum::<usize>() + 1 + items.len()
            }
            Node::Matrix { rows } => {
                let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                (0..cols)
                    .map(|c| {
                        rows.iter()
                            .filter_map(|r| r.get(c))
                            .map(|e| count_chars(e))
                            .max()
                            .unwrap_or(0)
                            + 1
                    })
                    .sum()
            }
            Node::EqArray { rows } => rows.iter().map(|r| count_chars(r)).max().unwrap_or(0),
            Node::Accent { body, .. }
            | Node::Bar { body, .. }
            | Node::BorderBox { body }
            | Node::GroupChr { body, .. } => count_chars(body),
            Node::Func { name, body } => count_chars(name) + count_chars(body) + 1,
            Node::Limit { base, lim, .. } => count_chars(base).max(count_chars(lim) * 2 / 3),
        })
        .sum()
}

/// Text lines the equation is tall: one, plus one for each fraction or limit stacked in it.
fn rows(expr: &[nitro_xml_render::math::Node]) -> usize {
    use nitro_xml_render::math::Node;
    expr.iter()
        .map(|n| match n {
            Node::Frac { num, den, .. } => rows(num) + rows(den),
            Node::Script { base, sub, sup } => {
                rows(base).max(1) + usize::from(sub.is_some() || sup.is_some()) / 2
            }
            Node::Nary {
                body,
                sub,
                sup,
                under_over,
                ..
            } => {
                rows(body).max(1)
                    + if *under_over {
                        usize::from(sub.is_some()) + usize::from(sup.is_some())
                    } else {
                        0
                    }
            }
            Node::Matrix { rows: r } => r.len().max(1),
            Node::EqArray { rows: r } => r.len().max(1),
            Node::Delim { items, .. } => items.iter().map(|i| rows(i)).max().unwrap_or(1),
            Node::Rad { body, .. }
            | Node::Accent { body, .. }
            | Node::Bar { body, .. }
            | Node::BorderBox { body } => rows(body),
            Node::GroupChr { body, .. } => rows(body) + 1,
            Node::Func { body, name } => rows(body).max(rows(name)),
            Node::Limit { base, .. } => rows(base) + 1,
            Node::Text { .. } => 1,
        })
        .max()
        .unwrap_or(1)
}

impl PptxHost {
    /// Insert > Equation: a new text box on slide `slide_index` holding `linear` as an equation on its own line, its
    /// box sized to the equation around (`cx`, `cy`) in px.
    pub fn insert_equation(
        &mut self,
        slide_index: u32,
        id: &str,
        linear: &str,
        center: (f64, f64),
    ) -> Result<(), String> {
        let (w, h) = box_size(linear, 24.0);
        self.add_text_box(
            slide_index,
            id,
            center.0 - w / 2.0,
            center.1 - h / 2.0,
            w,
            h,
        )?;
        self.set_shape_text(slide_index, Some(id), None, linear)?;
        let slide = self.slide_mut(slide_index)?;
        let el = slide
            .elements
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| format!("element {id} missing"))?;
        el.equation = Some(EquationSnap {
            linear: linear.to_owned(),
            display: true,
            dirty: true,
        });
        self.touch(slide_index)
    }

    /// The equation shape `id` is, if it is one.
    pub fn equation_of(&self, slide_index: u32, id: &str) -> Option<&EquationSnap> {
        self.slide(slide_index)
            .ok()?
            .elements
            .iter()
            .find(|e| e.id == id)?
            .equation
            .as_ref()
    }

    /// Change equation shape `id` to `linear`, its box widened or narrowed to fit, left edge kept.
    pub fn set_equation(&mut self, slide_index: u32, id: &str, linear: &str) -> Result<(), String> {
        self.set_shape_text(slide_index, Some(id), None, linear)?;
        let slide = self.slide_mut(slide_index)?;
        let el = slide
            .elements
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| format!("element {id} missing"))?;
        let (w, h) = box_size(linear, 24.0);
        let (x, cy, rot) = (el.x, el.y + el.height / 2.0, el.rotation);
        el.set_box(x, cy - h / 2.0, w, h, rot);
        el.geometry_dirty = true;
        self.touch(slide_index)
    }
}

/// The equation an Insert or an edit asks for: a gallery equation by its `builtin` name, else `linear` (or `value`)
/// text. Refused with `equation_builtin`, `equation_empty` or `equation_too_long` (over 4000 characters).
pub fn requested_linear(id: &str, args: &Value) -> Result<String, EditError> {
    let text = |key: &str| args.get(key).and_then(Value::as_str);
    let linear = match text("builtin") {
        Some(name) => BUILT_IN
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name.trim()))
            .map(|(_, l)| (*l).to_owned())
            .ok_or_else(|| {
                EditError::refused(
                    "equation_builtin",
                    format!(
                        "{id}: `builtin` is one of {}",
                        BUILT_IN
                            .iter()
                            .map(|(n, _)| *n)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                )
            })?,
        None => text("linear")
            .or_else(|| text("value"))
            .unwrap_or("")
            .trim()
            .to_owned(),
    };
    if linear.is_empty() {
        return Err(EditError::refused(
            "equation_empty",
            format!("{id}: give the equation as `linear` text, such as x=(-b±√(b^2-4ac))/2a"),
        ));
    }
    if linear.chars().count() > MAX_LINEAR_CHARS {
        return Err(EditError::refused(
            "equation_too_long",
            format!("{id}: an equation is at most {MAX_LINEAR_CHARS} characters"),
        ));
    }
    Ok(linear)
}

/// The longest linear text an equation takes.
pub const MAX_LINEAR_CHARS: usize = 4000;

/// The agent ops: `addEquation` (a new equation centred at `x`, `y` px, the slide's centre when left out) and
/// `setEquation` (change the equation shape `elementId` or `elementIndex` is).
pub(super) fn register(registry: &mut CommandRegistry) {
    use super::shapes::{arg_f64_opt, arg_id, arg_u32, arg_u32_opt, change, host_mut, map_err};
    registry.register(
        Command::stub("addEquation", "addEquation").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let linear = requested_linear("addEquation", args)?;
            let (w, hgt) = h.slide_px;
            let center = (
                arg_f64_opt(args, "x").unwrap_or(w / 2.0),
                arg_f64_opt(args, "y").unwrap_or(hgt / 2.0),
            );
            let id = match args.get("id").and_then(Value::as_str) {
                Some(id) => id.to_owned(),
                None => {
                    let elements = &h.slide(slide).map_err(map_err)?.elements;
                    super::host::unused_element_id(elements, &format!("equation-{slide}"))
                }
            };
            if super::host::element_id_in_use(&h.slide(slide).map_err(map_err)?.elements, &id) {
                return Err(EditError::refused(
                    "id_in_use",
                    format!("addEquation: id \"{id}\" is already on slide {slide}"),
                ));
            }
            h.insert_equation(slide, &id, &linear, center)
                .map_err(map_err)?;
            Ok(change(h, slide, ChangeKind::Structure, "addEquation"))
        }),
    );
    registry.register(
        Command::stub("setEquation", "setEquation").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let linear = requested_linear("setEquation", args)?;
            let target = {
                let s = h.slide(slide).map_err(map_err)?;
                let idx =
                    PptxHost::resolve_index(s, arg_id(args), arg_u32_opt(args, "elementIndex"))
                        .map_err(map_err)?;
                s.elements[idx].id.clone()
            };
            if h.equation_of(slide, &target).is_none() {
                return Err(EditError::refused(
                    "equation_not_selected",
                    format!("setEquation: shape {target} is not an equation"),
                ));
            }
            h.set_equation(slide, &target, &linear).map_err(map_err)?;
            Ok(change(h, slide, ChangeKind::Structure, "setEquation"))
        }),
    );
}
