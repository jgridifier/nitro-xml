// SPDX-License-Identifier: MIT
//! Format Painter for shapes and text (#589).
//!
//! [`capture`] snapshots what a shape looks like (fill, outline and the formatting of its first
//! run); `paintShapeFormat` writes the snapshot onto the target shapes in one undo step. A
//! shape paints its fill, outline and text; a text selection paints the run formatting only.
//! The text model has one style per shape, so the first run's formatting lands on the target's
//! whole text.
//!
//! Fill and outline kinds the editor cannot write (gradient, picture, translucent colours, no
//! outline) are [`FillFormat::Keep`] / [`LineFormat::Keep`]: the target keeps its own, by design,
//! not by omission. Malformed input is refused with a stable `painter_*` code and changes nothing.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use crate::slide::DumpElement;

use super::host::{EditableElement, PptxHost};
use super::shapes::{host_mut, TextStyleSnap};
use super::text::{has_text_properties, is_content_segment};

/// Stable codes a refused copy or paint carries (`code: message`).
pub const PAINTER_REFUSAL_CODES: &[&str] = &[
    "painter_bad_argument",
    "painter_nothing_copied",
    "painter_no_selection",
    "painter_no_text",
    "painter_unsupported_target",
];

fn refuse(code: &'static str, message: impl Into<String>) -> EditError {
    EditError::refused(code, message)
}

fn bad(message: impl Into<String>) -> EditError {
    refuse("painter_bad_argument", message)
}

#[derive(Debug, Clone, PartialEq)]
pub enum FillFormat {
    /// The source's fill is not one the editor can write: the target keeps its fill.
    Keep,
    None,
    /// `#RRGGBB`.
    Solid(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum LineFormat {
    /// The source has no outline colour the editor can write: the target keeps its outline.
    Keep,
    Set {
        /// `#RRGGBB`.
        color: String,
        width: Option<f64>,
        dash: Option<String>,
    },
}

/// Formatting of a shape's first text run.
#[derive(Debug, Clone, PartialEq)]
pub struct RunFormat {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub double_strike: bool,
    pub small_caps: bool,
    pub all_caps: bool,
    pub baseline: i32,
    /// CSS px.
    pub font_size: Option<f64>,
    /// `#RRGGBB`.
    pub color: Option<String>,
    pub typeface: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FormatClip {
    /// A shape: fill and outline, plus its text when it has some.
    Shape {
        fill: FillFormat,
        line: LineFormat,
        run: Option<RunFormat>,
    },
    /// Selected text: run formatting only.
    Text(RunFormat),
}

/// `#RRGGBB` from `#rrggbb` / `rrggbb`; anything else (`rgba(...)`, names) is `None`.
fn hex6(color: &str) -> Option<String> {
    let c = color.trim().trim_start_matches('#');
    (c.len() == 6 && c.chars().all(|ch| ch.is_ascii_hexdigit()))
        .then(|| format!("#{}", c.to_ascii_uppercase()))
}

fn run_format(el: &DumpElement) -> Option<RunFormat> {
    let first = el
        .editor_text
        .as_ref()
        .and_then(|t| t.segments.iter().find(|s| is_content_segment(s)));
    // A shape with no text (an empty paragraph) has no run to copy.
    if first.is_none() && el.text.as_deref().is_none_or(|t| t.trim().is_empty()) {
        return None;
    }
    Some(RunFormat {
        bold: first.is_some_and(|s| s.bold) || el.font_bold,
        italic: first.is_some_and(|s| s.italic) || el.font_italic,
        underline: first.is_some_and(|s| s.underline),
        strike: first.is_some_and(|s| s.strike),
        double_strike: first.is_some_and(|s| s.double_strike),
        small_caps: first.is_some_and(|s| s.small_caps),
        all_caps: first.is_some_and(|s| s.all_caps),
        baseline: first.and_then(|s| s.baseline).unwrap_or(0),
        font_size: first.and_then(|s| s.font_size).or(el.font_size_px),
        color: first
            .and_then(|s| s.color.as_deref())
            .or(el.text_color.as_deref())
            .and_then(hex6),
        typeface: first
            .and_then(|s| s.typeface.clone())
            .or_else(|| el.font_family.clone()),
    })
}

/// Snapshot the formatting of a painted shape. `text_only` copies the first run's formatting
/// (a text selection); otherwise the shape's fill, outline and run.
pub fn capture(el: &DumpElement, text_only: bool) -> Result<FormatClip, EditError> {
    let run = run_format(el);
    if text_only {
        return run.map(FormatClip::Text).ok_or_else(|| {
            refuse(
                "painter_no_text",
                "There is no text in this shape to copy formatting from.",
            )
        });
    }
    let fill = match el.fill_mode.as_deref() {
        Some("none") => FillFormat::None,
        Some("solid") => el
            .fill_color
            .as_deref()
            .and_then(hex6)
            .map_or(FillFormat::Keep, FillFormat::Solid),
        _ => FillFormat::Keep,
    };
    let line = match el.stroke_color.as_deref().and_then(hex6) {
        Some(color) => LineFormat::Set {
            color,
            width: el.stroke_width_px,
            dash: el.stroke_dash.clone(),
        },
        None => LineFormat::Keep,
    };
    Ok(FormatClip::Shape { fill, line, run })
}

fn run_json(run: &RunFormat) -> Value {
    json!({
        "bold": run.bold, "italic": run.italic, "underline": run.underline,
        "strike": run.strike, "doubleStrike": run.double_strike,
        "smallCaps": run.small_caps, "allCaps": run.all_caps, "baseline": run.baseline,
        "fontSize": run.font_size, "color": run.color, "typeface": run.typeface,
    })
}

impl FormatClip {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Text(run) => json!({ "kind": "text", "run": run_json(run) }),
            Self::Shape { fill, line, run } => json!({
                "kind": "shape",
                "fill": match fill {
                    FillFormat::Keep => json!({ "mode": "keep" }),
                    FillFormat::None => json!({ "mode": "none" }),
                    FillFormat::Solid(c) => json!({ "mode": "solid", "color": c }),
                },
                "line": match line {
                    LineFormat::Keep => json!({ "mode": "keep" }),
                    LineFormat::Set { color, width, dash } => {
                        json!({ "mode": "set", "color": color, "width": width, "dash": dash })
                    }
                },
                "run": run.as_ref().map(run_json),
            }),
        }
    }

    pub fn from_json(v: &Value) -> Result<Self, EditError> {
        match str_field(v, "kind")? {
            "text" => Ok(Self::Text(run_from(field(v, "run")?)?)),
            "shape" => {
                let fill = field(v, "fill")?;
                let fill = match str_field(fill, "mode")? {
                    "keep" => FillFormat::Keep,
                    "none" => FillFormat::None,
                    "solid" => FillFormat::Solid(color_field(fill, "color")?),
                    other => return Err(bad(format!("clip.fill.mode `{other}` is unknown"))),
                };
                let line = field(v, "line")?;
                let line = match str_field(line, "mode")? {
                    "keep" => LineFormat::Keep,
                    "set" => LineFormat::Set {
                        color: color_field(line, "color")?,
                        width: opt_f64(line, "width")?,
                        dash: opt_str(line, "dash")?,
                    },
                    other => return Err(bad(format!("clip.line.mode `{other}` is unknown"))),
                };
                let run = match field(v, "run")? {
                    Value::Null => None,
                    r => Some(run_from(r)?),
                };
                Ok(Self::Shape { fill, line, run })
            }
            other => Err(bad(format!("clip.kind `{other}` is not shape or text"))),
        }
    }
}

fn field<'a>(v: &'a Value, key: &str) -> Result<&'a Value, EditError> {
    v.get(key).ok_or_else(|| bad(format!("missing `{key}`")))
}

fn str_field<'a>(v: &'a Value, key: &str) -> Result<&'a str, EditError> {
    field(v, key)?
        .as_str()
        .ok_or_else(|| bad(format!("`{key}` must be a string")))
}

fn bool_field(v: &Value, key: &str) -> Result<bool, EditError> {
    field(v, key)?
        .as_bool()
        .ok_or_else(|| bad(format!("`{key}` must be a boolean")))
}

fn opt_f64(v: &Value, key: &str) -> Result<Option<f64>, EditError> {
    match field(v, key)? {
        Value::Null => Ok(None),
        n => match n.as_f64() {
            Some(x) if x.is_finite() && x >= 0.0 => Ok(Some(x)),
            _ => Err(bad(format!("`{key}` must be a finite number >= 0 or null"))),
        },
    }
}

fn opt_str(v: &Value, key: &str) -> Result<Option<String>, EditError> {
    match field(v, key)? {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.clone())),
        _ => Err(bad(format!("`{key}` must be a string or null"))),
    }
}

fn color_field(v: &Value, key: &str) -> Result<String, EditError> {
    let c = str_field(v, key)?;
    hex6(c).ok_or_else(|| bad(format!("`{key}` must be #RRGGBB, got `{c}`")))
}

fn run_from(v: &Value) -> Result<RunFormat, EditError> {
    let baseline = field(v, "baseline")?
        .as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .ok_or_else(|| bad("`baseline` must be an integer"))?;
    let color = match field(v, "color")? {
        Value::Null => None,
        _ => Some(color_field(v, "color")?),
    };
    Ok(RunFormat {
        bold: bool_field(v, "bold")?,
        italic: bool_field(v, "italic")?,
        underline: bool_field(v, "underline")?,
        strike: bool_field(v, "strike")?,
        double_strike: bool_field(v, "doubleStrike")?,
        small_caps: bool_field(v, "smallCaps")?,
        all_caps: bool_field(v, "allCaps")?,
        baseline,
        font_size: opt_f64(v, "fontSize")?,
        color,
        typeface: opt_str(v, "typeface")?,
    })
}

/// A shape (or text box) takes fill and outline; a connector takes its outline.
fn takes_fill(el: &EditableElement) -> bool {
    matches!(el.type_.as_str(), "shape" | "text")
}

fn takes_line(el: &EditableElement) -> bool {
    matches!(el.type_.as_str(), "shape" | "text" | "connector")
}

fn check_target(el: &EditableElement, clip: &FormatClip) -> Result<(), EditError> {
    let ok = match clip {
        FormatClip::Text(_) => has_text_properties(el),
        FormatClip::Shape { .. } => takes_line(el),
    };
    if ok {
        return Ok(());
    }
    Err(refuse(
        "painter_unsupported_target",
        format!(
            "Format Painter paints shapes and text boxes; `{}` is a {}.",
            el.id, el.type_
        ),
    ))
}

fn style_of(run: &RunFormat, auto_fit: Option<(Option<bool>, Option<String>)>) -> TextStyleSnap {
    let (auto_fit, auto_fit_mode) = auto_fit.unwrap_or((None, None));
    TextStyleSnap {
        bold: run.bold,
        italic: run.italic,
        font_size: run.font_size,
        color: run.color.clone(),
        underline: Some(run.underline),
        strike: Some(run.strike),
        double_strike: Some(run.double_strike),
        small_caps: Some(run.small_caps),
        all_caps: Some(run.all_caps),
        baseline: Some(run.baseline),
        typeface: run.typeface.clone(),
        spacing: None,
        highlight: None,
        auto_fit,
        auto_fit_mode,
    }
}

fn paint_run(el: &mut EditableElement, run: &RunFormat) {
    let auto_fit = el
        .text_style
        .as_ref()
        .map(|s| (s.auto_fit, s.auto_fit_mode.clone()));
    let style = style_of(run, auto_fit);
    for seg in &mut el.text_segments {
        if seg.is_paragraph_break || seg.is_line_break {
            continue;
        }
        seg.bold = run.bold;
        seg.italic = run.italic;
        seg.underline = run.underline;
        seg.strike = run.strike;
        seg.double_strike = run.double_strike;
        seg.small_caps = run.small_caps;
        seg.all_caps = run.all_caps;
        seg.baseline = (run.baseline != 0).then_some(run.baseline);
        seg.font_size = run.font_size;
        seg.color = run.color.clone();
        seg.typeface = run.typeface.clone();
    }
    el.text_style = Some(style);
    el.text_painted = true;
}

/// Write `clip` onto one element. Checked by [`check_target`] first.
fn paint_element(el: &mut EditableElement, clip: &FormatClip) {
    match clip {
        FormatClip::Text(run) => paint_run(el, run),
        FormatClip::Shape { fill, line, run } => {
            if takes_fill(el) {
                match fill {
                    FillFormat::Keep => {}
                    FillFormat::None => el.patch_fill(Some(None), Some("none")),
                    FillFormat::Solid(c) => el.patch_fill(Some(Some(c.clone())), Some("solid")),
                }
            }
            if let LineFormat::Set { color, width, dash } = line {
                // A source without a dash paints a solid outline.
                el.patch_line(Some(Some(color.clone())), *width, Some(dash.clone()));
            }
            if let Some(run) = run {
                if has_text_properties(el) {
                    paint_run(el, run);
                }
            }
        }
    }
}

impl PptxHost {
    /// Paint `clip` onto each of `element_ids` on one slide. Nothing changes unless every
    /// target can take it.
    pub fn paint_format(
        &mut self,
        slide_index: u32,
        element_ids: &[String],
        clip: &FormatClip,
    ) -> Result<(), EditError> {
        let slide = self
            .slide_mut(slide_index)
            .map_err(|e| bad(format!("paint formatting: {e}")))?;
        let mut targets = Vec::with_capacity(element_ids.len());
        for id in element_ids {
            let at = slide
                .elements
                .iter()
                .position(|e| &e.id == id)
                .ok_or_else(|| bad(format!("shape `{id}` is not on slide {slide_index}")))?;
            check_target(&slide.elements[at], clip)?;
            targets.push(at);
        }
        for at in targets {
            paint_element(&mut slide.elements[at], clip);
        }
        self.touch(slide_index)
            .map_err(|e| bad(format!("paint formatting: {e}")))
    }
}

pub fn register_painter_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("paintShapeFormat", "paintShapeFormat").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = field(args, "slideIndex")?
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| bad("`slideIndex` must be a non-negative integer"))?;
            let ids = field(args, "elementIds")?
                .as_array()
                .ok_or_else(|| bad("`elementIds` must be an array"))?
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| bad("`elementIds` entries must be strings"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            if ids.is_empty() {
                return Err(refuse(
                    "painter_no_selection",
                    "Select a shape to paint the formatting onto.",
                ));
            }
            let clip = FormatClip::from_json(field(args, "clip")?)?;
            h.paint_format(slide, &ids, &clip)?;
            let mut change = ChangeSet::new(ChangeKind::Format, "paintShapeFormat");
            if let Ok(s) = h.slide(slide) {
                change.dirty_parts.push(s.path.clone());
            }
            Ok(change)
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::host::EditableSlide;
    use crate::presentation::Presentation;
    use std::path::Path;

    fn deck() -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    #[test]
    fn a_shape_paints_its_first_runs_formatting_onto_every_run_of_the_target_and_survives_save() {
        // Catches: the first run's size, bold and colour reaching only the target's first run on
        // save (the rest keep their old look), a hyperlink lost under a painted run, and the
        // old run properties (italic, typeface) surviving under the painted ones.
        let bytes = deck();
        let mut pres = Presentation::open(&bytes).expect("open");
        let title = pres.slide(0).expect("slide").elements[0].clone();
        let clip = capture(&title, false).expect("capture");
        let FormatClip::Shape { fill, run, .. } = &clip else {
            panic!("a shape copies as a shape");
        };
        assert_eq!(*fill, FillFormat::None, "the title text box has no fill");
        let run = run.as_ref().expect("the title has text");
        assert!(run.bold);
        assert_eq!(run.color.as_deref(), Some("#FFFFFF"));
        assert_eq!(run.font_size, Some(88.0), "66pt in CSS px");

        let xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:spTree>
<p:sp><p:nvSpPr><p:cNvPr id="2" name="T"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:rPr lang="en-US" i="1" sz="1000"><a:latin typeface="Courier New"/></a:rPr><a:t>One </a:t></a:r><a:r><a:rPr sz="3000"><a:hlinkClick r:id="rId9"/></a:rPr><a:t>two</a:t></a:r></a:p></p:txBody></p:sp>
</p:spTree></p:cSld></p:sld>"#;
        let mut target = EditableElement::blank("t", "shape");
        target.source_sp_index = Some(0);
        paint_element(&mut target, &clip);
        assert!(target.text_painted);
        let slide = EditableSlide {
            id: "ppt/slides/slide1.xml".into(),
            path: "ppt/slides/slide1.xml".into(),
            notes: None,
            elements: vec![target],
            source_slide_id: None,
            layout_target: None,
            hidden: false,
        };
        let mut next_id = 100i64;
        let out = crate::write::slide_xml::rewrite_slide_with_pics(
            xml,
            &slide,
            &mut next_id,
            &Default::default(),
        )
        .expect("rewrite");
        assert_eq!(out.matches("sz=\"6600\"").count(), 2, "both runs: {out}");
        assert_eq!(out.matches("b=\"1\"").count(), 2, "{out}");
        assert_eq!(out.matches("FFFFFF").count(), 2, "{out}");
        assert!(
            !out.contains("i=\"1\"") && !out.contains("Courier"),
            "old run properties gone: {out}"
        );
        assert!(out.contains("hlinkClick"), "the hyperlink stays: {out}");
        assert!(
            out.contains("lang=\"en-US\""),
            "the language tag stays: {out}"
        );
    }

    #[test]
    fn malformed_input_and_unpaintable_targets_are_refused_with_a_code() {
        // Catches: a malformed clip or a picture/table target painted anyway (silently dropped
        // fields, a fill written over a picture's blip).
        let good = FormatClip::Text(
            run_from(&json!({
                "bold": true, "italic": false, "underline": false, "strike": false,
                "doubleStrike": false, "smallCaps": false, "allCaps": false, "baseline": 0,
                "fontSize": 20.0, "color": "#112233", "typeface": null,
            }))
            .expect("run"),
        );
        assert_eq!(
            FormatClip::from_json(&good.to_json()).expect("round trip"),
            good
        );
        for broken in [
            json!({ "kind": "text" }),
            json!({ "kind": "text", "run": { "bold": "yes" } }),
            json!({ "kind": "shape", "fill": { "mode": "solid", "color": "blue" }, "line": { "mode": "keep" }, "run": null }),
            json!({ "kind": "marker" }),
        ] {
            let err = FormatClip::from_json(&broken).expect_err("malformed clip");
            assert_eq!(err.kind(), "painter_bad_argument", "{broken}");
        }
        let mut host = PptxHost::open(&deck()).expect("open");
        let mut pic = EditableElement::blank("pic", "picture");
        pic.set_box(0.0, 0.0, 10.0, 10.0, 0.0);
        host.slide_mut(0).expect("slide").elements.push(pic);
        let before = host.dirty_parts.len();
        let err = host
            .paint_format(0, &["pic".to_owned()], &good)
            .expect_err("a picture has no text to paint");
        assert_eq!(err.kind(), "painter_unsupported_target");
        let err = host
            .paint_format(0, &["gone".to_owned()], &good)
            .expect_err("no such shape");
        assert_eq!(err.kind(), "painter_bad_argument");
        assert_eq!(host.dirty_parts.len(), before, "a refusal dirties nothing");
    }
}
