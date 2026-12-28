// SPDX-License-Identifier: MIT
//! Format Painter for shapes and text (#589, #1285).
//!
//! [`capture`] snapshots what a shape or a stretch of text looks like; `paintShapeFormat` writes the snapshot onto
//! the targets in one undo step.
//!
//! * A **shape** copies its fill, outline (colour, width, dash, arrowheads), effects (`a:effectLst`) and, when it has
//!   text, the first run's character format and the first paragraph's paragraph format.
//! * **Text** copies the character format of the run at the caret or the start of the selection (font, size, bold,
//!   italic, underline and its style and colour, strike, baseline, caps, colour with its theme modifiers, highlight,
//!   character spacing, kerning, text effects). When the selection covers a whole paragraph it also copies that
//!   paragraph's alignment, indents, spacing, list (character, font, colour, size) and level.
//! * **Painting** onto a shape, a whole paragraph or a table cell's whole text replaces the character format of every
//!   run in it, and the paragraph format of every paragraph it covers: what the source paragraph does not state itself
//!   is cleared, so the target inherits it. Painting onto part of a paragraph (a word, a
//!   selection) replaces the character format of those characters only. `lang`, spelling flags and hyperlinks stay
//!   on the target: they are the text's, not its look.
//! * **A table cell** copies its fill, edges and margins too, unless only part of its text is selected; they go onto the
//!   whole of the painted cell. A shape or text outside a table takes the text formats of such a copy.
//!
//! Fill and outline kinds the editor cannot write (gradient, picture, translucent colours) are
//! [`FillFormat::Keep`] and an absent outline colour: the target keeps its own, by design, not by omission.
//! Malformed input is refused with a stable `painter_*` code and changes nothing.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use nitro_xml_opc::xml::{ns, Element};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::inheritance::child_local;
use crate::slide::DumpElement;

use super::cell_format::{
    cell_of, default_font_px, style_range, text_len as cell_text_len, ListKind, ParaChange,
};
use super::host::{EditableElement, PptxHost};
use super::line_end::{LineEnd, END_TYPES};
use super::range::{isolate_range, text_len, width};
use super::shapes::{
    host_mut, BulletInfoSnap, EffectsSnap, ParaExt, ParaSpace, RunExt, TextSegmentSnap, XmlSnap,
};
use super::table::{CellLook, CELL_LOOK_PARTS};
use super::text::{
    drop_own_bullet, has_text_properties, is_content_segment, paragraph_ranges,
    renumber_list_markers, set_element_bullets, set_marker_look, set_paragraph_level, MAX_LEVEL,
};

/// Stable codes a refused copy or paint carries (`code: message`).
pub const PAINTER_REFUSAL_CODES: &[&str] = &[
    "painter_bad_argument",
    "painter_nothing_copied",
    "painter_no_selection",
    "painter_no_text",
    "painter_unsupported_target",
];

/// Paragraph alignments `a:pPr/@algn` takes, as the model names them.
const ALIGNS: &[&str] = &[
    "left", "center", "right", "justify", "justLow", "dist", "thaiDist",
];
/// Colour elements (`EG_ColorChoice`).
const COLOURS: &[&str] = &[
    "scrgbClr",
    "srgbClr",
    "hslClr",
    "sysClr",
    "schemeClr",
    "prstClr",
];
/// `a:rPr/@u` values (`ST_TextUnderlineType`) other than `none`.
const UNDERLINES: &[&str] = &[
    "words",
    "sng",
    "dbl",
    "heavy",
    "dotted",
    "dottedHeavy",
    "dash",
    "dashHeavy",
    "dashLong",
    "dashLongHeavy",
    "dotDash",
    "dotDashHeavy",
    "dotDotDash",
    "dotDotDashHeavy",
    "wavy",
    "wavyHeavy",
    "wavyDbl",
];
/// The ones a table cell's paragraph takes.
const CELL_ALIGNS: &[&str] = &["left", "center", "right", "justify"];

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

// One clip is held per viewer, so the size of a variant costs nothing worth an indirection.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum LineFormat {
    /// The source has no outline of its own (it takes the theme's): the target keeps its outline.
    Keep,
    Set {
        /// `#RRGGBB`; `None` when the source's colour is not one the editor can write: the target keeps its colour.
        color: Option<String>,
        width: Option<f64>,
        dash: Option<String>,
        /// Arrowhead at the line's start and end. A source without one paints `none`.
        head: LineEnd,
        tail: LineEnd,
    },
}

/// Character format of one run.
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
    /// `a:rPr/@spc`, hundredths of a point.
    pub spacing: Option<i32>,
    /// `a:rPr/a:highlight`, `#RRGGBB`.
    pub highlight: Option<String>,
    /// Kerning, underline style and colour, theme colour with modifiers, text effects.
    pub ext: RunExt,
}

/// Paragraph format of one paragraph. A field the source does not author is `None`: it is the list style's, which the
/// target's own style already supplies.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ParaFormat {
    /// `left`, `center`, `right`, `justify`, ...
    pub align: Option<String>,
    /// `a:pPr/@marL` in EMUs.
    pub indent_left_emu: Option<i64>,
    /// `a:lnSpc/a:spcPct`, 100000 is single.
    pub line_spacing_pct: Option<i32>,
    /// List level 0..=8.
    pub level: Option<u8>,
    /// `none`, `bullet` or `numbered`.
    pub bullet: Option<String>,
    /// The fields below say all the source paragraph states, so what is `None` is cleared on the target. A table
    /// cell's copy cannot read them all and leaves this off.
    pub complete: bool,
    /// `a:spcBef` / `a:spcAft`, in points or percent.
    pub space_before: Option<XmlSnap>,
    pub space_after: Option<XmlSnap>,
    /// `a:lnSpc/a:spcPts`, hundredths of a point.
    pub line_exact: Option<i32>,
    /// `a:pPr/@indent` in EMUs.
    pub first_line: Option<i64>,
    /// `a:buChar/@char`.
    pub bullet_char: Option<String>,
    /// `a:buAutoNum` scheme and start.
    pub bullet_number: Option<(String, u32)>,
    pub bullet_color: Option<XmlSnap>,
    pub bullet_size: Option<XmlSnap>,
    pub bullet_font: Option<XmlSnap>,
    /// `a:buBlip`: a picture as the bullet, and the slide part whose relationship it names. On another slide the target
    /// takes a plain bullet instead.
    pub bullet_picture: Option<XmlSnap>,
    pub picture_slide: Option<String>,
}

// One clip is held per viewer, so the size of a variant costs nothing worth an indirection.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum FormatClip {
    /// A shape: fill and outline, plus its text format when it has some.
    Shape {
        fill: FillFormat,
        line: LineFormat,
        run: Option<RunFormat>,
        para: Option<ParaFormat>,
        effects: EffectsSnap,
    },
    /// Text: the character format at the caret or selection, and the paragraph format when a whole paragraph was copied.
    Text {
        run: RunFormat,
        para: Option<ParaFormat>,
        /// Copied from a table cell: its fill, edges and margins.
        cell: Option<CellLook>,
    },
}

/// What a copy reads: the shape, or the text at the caret or selection (code points of the shape's flat text).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureScope {
    Shape,
    /// `None`: the first run (no caret known).
    Text(Option<(usize, usize)>),
}

/// Where a paint goes inside its one target shape: a stretch of its text, and for a table the cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PaintTarget {
    /// `(from, to)` code points of the shape's (or cell's) flat text.
    pub range: Option<(usize, usize)>,
    /// The range is the word under a collapsed caret: it is never a whole paragraph.
    pub word: bool,
    /// `(row, column)` of the table cell the text range is in.
    pub cell: Option<(u32, u32)>,
    /// `(first row, first column, last row, last column)` of the table cells picked as a range, each painted whole. A table
    /// painted with neither this nor a cell has all of its cells painted.
    pub cells: Option<(u32, u32, u32, u32)>,
}

/// `#RRGGBB` from `#rrggbb` / `rrggbb`; anything else (`rgba(...)`, names) is `None`.
fn hex6(color: &str) -> Option<String> {
    let c = color.trim().trim_start_matches('#');
    (c.len() == 6 && c.chars().all(|ch| ch.is_ascii_hexdigit()))
        .then(|| format!("#{}", c.to_ascii_uppercase()))
}

fn run_of_segment(s: &TextSegmentSnap) -> RunFormat {
    let color = s.color.as_deref().and_then(hex6);
    let mut ext = s.ext.for_color(s.color.as_deref());
    ext.fill_base = ext.fill.as_ref().and(color.clone());
    RunFormat {
        bold: s.bold,
        italic: s.italic,
        underline: s.underline,
        strike: s.strike,
        double_strike: s.double_strike,
        small_caps: s.small_caps,
        all_caps: s.all_caps,
        baseline: s.baseline.unwrap_or(0),
        font_size: s.font_size,
        color,
        typeface: s.typeface.clone(),
        spacing: s.spacing,
        highlight: s.highlight.as_deref().and_then(hex6),
        ext,
    }
}

/// The shape's own text style fills in what the run does not state, for the shape's first run only (the style the
/// viewer resolved is that run's).
fn run_format_with_shape_style(el: &DumpElement, seg: &TextSegmentSnap, first: bool) -> RunFormat {
    let mut run = run_of_segment(seg);
    if first {
        run.bold |= el.font_bold && !seg.not_bold;
        run.italic |= el.font_italic && !seg.not_italic;
        run.font_size = run.font_size.or(el.font_size_px);
        // A theme colour has no `color` of its own: the viewer's resolved one must not replace it.
        if run.ext.fill.is_none() {
            run.color = run
                .color
                .or_else(|| el.text_color.as_deref().and_then(hex6));
        }
        run.typeface = run.typeface.or_else(|| el.font_family.clone());
    }
    run
}

/// Where each paragraph's text sits in the flat text: `[start, end)` code points, the separator excluded.
fn paragraph_spans(segments: &[TextSegmentSnap]) -> Vec<(usize, usize)> {
    let mut pos = 0;
    paragraph_ranges(segments)
        .into_iter()
        .map(|r| {
            let len: usize = segments[r].iter().map(width).sum();
            let span = (pos, pos + len);
            pos += len + 1;
            span
        })
        .collect()
}

fn bullet_kind(info: &BulletInfoSnap) -> Option<&'static str> {
    if info.none {
        Some("none")
    } else if info.auto_num_type.is_some() {
        Some("numbered")
    } else if info.char.is_some() {
        Some("bullet")
    } else {
        None
    }
}

fn para_of_segments(segments: &[TextSegmentSnap], paragraph: usize) -> Option<ParaFormat> {
    let range = paragraph_ranges(segments).get(paragraph)?.clone();
    let own = &segments[range];
    let carrier = own.iter().find(|s| !s.is_line_break)?;
    let info = carrier.bullet_info.as_ref();
    let spacing = |name: &str, points: Option<i32>, held: &Option<XmlSnap>| {
        points
            .map(|v| space_points(name, v))
            .or_else(|| held.clone())
    };
    let ext = &carrier.para_ext;
    Some(ParaFormat {
        align: carrier.align.clone(),
        indent_left_emu: carrier.indent_left_emu,
        line_spacing_pct: carrier.line_spacing_pct,
        level: own.first().and_then(|s| s.level),
        bullet: info.and_then(bullet_kind).map(str::to_owned),
        complete: true,
        space_before: spacing("spcBef", carrier.para_space.before, &ext.space_before),
        space_after: spacing("spcAft", carrier.para_space.after, &ext.space_after),
        line_exact: carrier.para_space.line_exact,
        first_line: carrier.para_space.first_line,
        bullet_char: info.filter(|i| !i.none).and_then(|i| i.char.clone()),
        bullet_number: info.filter(|i| !i.none).and_then(|i| {
            i.auto_num_type
                .clone()
                .map(|t| (t, i.auto_num_start_at.unwrap_or(1)))
        }),
        bullet_color: ext.bullet_color.clone(),
        bullet_size: ext.bullet_size.clone(),
        bullet_font: ext.bullet_font.clone(),
        bullet_picture: ext.bullet_picture.clone(),
        picture_slide: None,
    })
}

/// `<a:spcBef><a:spcPts val/></a:spcBef>` (or `spcAft`).
fn space_points(name: &str, hundredths: i32) -> XmlSnap {
    XmlSnap {
        name: name.to_owned(),
        attrs: Vec::new(),
        children: vec![XmlSnap {
            name: "spcPts".to_owned(),
            attrs: vec![("val".to_owned(), hundredths.to_string())],
            children: Vec::new(),
        }],
    }
}

/// The points of a `a:spcBef` / `a:spcAft` given in points; `None` for one given in percent.
fn points_of(space: &XmlSnap) -> Option<i32> {
    let pts = space.children.iter().find(|c| c.name == "spcPts")?;
    let (_, val) = pts.attrs.iter().find(|(k, _)| k == "val")?;
    val.parse().ok()
}

/// The paragraph a copied range covers entirely, if any: the paragraph format is copied with it.
fn whole_paragraph_at(segments: &[TextSegmentSnap], (from, to): (usize, usize)) -> Option<usize> {
    if from >= to {
        return None;
    }
    paragraph_spans(segments)
        .into_iter()
        .position(|(start, end)| from <= start && end <= to && start < end)
}

/// The run a caret follows (else the one starting at it); for a selection the run its first character is in.
fn run_at(
    segments: &[TextSegmentSnap],
    (from, to): (usize, usize),
) -> Option<(usize, &TextSegmentSnap)> {
    let mut pos = 0;
    let mut following = None;
    for (i, seg) in segments.iter().enumerate() {
        let (start, end) = (pos, pos + width(seg));
        pos = end;
        if !is_content_segment(seg) || seg.field.is_some() || seg.is_line_break {
            continue;
        }
        if from == to {
            if start < from && from <= end {
                return Some((i, seg));
            }
            if start == from && following.is_none() {
                following = Some((i, seg));
            }
        } else if start <= from && from < end {
            return Some((i, seg));
        }
    }
    following
}

fn no_text() -> EditError {
    refuse(
        "painter_no_text",
        "There is no text here to copy formatting from.",
    )
}

/// Snapshot the formatting of a shape on the slide (what the viewer drew), or of the text at `scope`.
pub fn capture(el: &DumpElement, scope: CaptureScope) -> Result<FormatClip, EditError> {
    let segments: &[TextSegmentSnap] = el
        .editor_text
        .as_ref()
        .map_or(&[], |t| t.segments.as_slice());
    let first_content = segments.iter().position(is_content_segment);
    let has_text =
        first_content.is_some() || el.text.as_deref().is_some_and(|t| !t.trim().is_empty());
    let shape_run = || {
        first_content
            .map(|i| run_format_with_shape_style(el, &segments[i], true))
            .or_else(|| {
                has_text.then(|| run_format_with_shape_style(el, &TextSegmentSnap::default(), true))
            })
    };
    match scope {
        CaptureScope::Text(range) => {
            let (run, para) = match range {
                None => (shape_run(), None),
                Some(range) => match run_at(segments, range) {
                    Some((i, seg)) => (
                        Some(run_format_with_shape_style(
                            el,
                            seg,
                            Some(i) == first_content,
                        )),
                        whole_paragraph_at(segments, range)
                            .and_then(|p| para_of_segments(segments, p)),
                    ),
                    None => (None, None),
                },
            };
            run.map(|run| FormatClip::Text {
                run,
                para,
                cell: None,
            })
            .ok_or_else(no_text)
        }
        CaptureScope::Shape => {
            let fill = match el.fill_mode.as_deref() {
                Some("none") => FillFormat::None,
                Some("solid") => el
                    .fill_color
                    .as_deref()
                    .and_then(hex6)
                    .map_or(FillFormat::Keep, FillFormat::Solid),
                _ => FillFormat::Keep,
            };
            let has_line = el.stroke_color.is_some()
                || el.stroke_width_px.is_some()
                || el.stroke_dash.is_some()
                || el.connector_start_arrow.is_some()
                || el.connector_end_arrow.is_some();
            let end = |ty: &Option<String>| LineEnd {
                type_: Some(ty.clone().unwrap_or_else(|| "none".to_owned())),
                w: None,
                len: None,
            };
            let line = if has_line {
                LineFormat::Set {
                    color: el.stroke_color.as_deref().and_then(hex6),
                    width: el.stroke_width_px,
                    dash: el.stroke_dash.clone(),
                    head: end(&el.connector_start_arrow),
                    tail: end(&el.connector_end_arrow),
                }
            } else {
                LineFormat::Keep
            };
            let para = if segments.is_empty() {
                None
            } else {
                para_of_segments(segments, 0)
            };
            Ok(FormatClip::Shape {
                fill,
                line,
                run: shape_run(),
                para,
                effects: el.sp_effects.clone(),
            })
        }
    }
}

/// Snapshot the text at `range` of one table cell (code points of the cell's own text) and, unless only part of the text
/// is selected, its fill, edges and margins. `tc` is the cell's `a:tc` as the slide has it now.
pub fn capture_cell(tc: &Element, range: Option<(usize, usize)>) -> Result<FormatClip, EditError> {
    let text = child_local(tc, "txBody", ns::A).map(super::text::parse_editor_text);
    let segments = text.map_or_else(Vec::new, |t| t.segments);
    let total: usize = segments.iter().map(width).sum();
    let (from, to) = range.unwrap_or((0, total));
    if from > to || to > total {
        return Err(bad(format!(
            "text range {from}..{to} is outside the cell's {total} code points"
        )));
    }
    let cell = (from == to || (from, to) == (0, total)).then(|| CellLook::of_cell(tc));
    // An empty cell has no run: what text typed into it would look like is its paragraph end's.
    let end = child_local(tc, "txBody", ns::A)
        .and_then(|b| child_local(b, "p", ns::A))
        .and_then(|p| child_local(p, "endParaRPr", ns::A));
    let run = match run_at(&segments, (from, to)) {
        Some((_, seg)) => run_of_segment(seg),
        None if segments.iter().all(|s| s.text.is_empty()) => {
            run_of_segment(&end.map_or_else(TextSegmentSnap::default, super::text::end_segment))
        }
        None => return Err(no_text()),
    };
    // A cell copied with only a caret in it copies the paragraph the caret is in as well: the whole cell is the source.
    let paragraph = if from == to {
        paragraph_spans(&segments)
            .iter()
            .position(|(start, end)| *start <= from && from <= *end)
    } else {
        whole_paragraph_at(&segments, (from, to))
    };
    Ok(FormatClip::Text {
        run,
        para: paragraph.and_then(|p| para_of_segments(&segments, p)),
        cell,
    })
}

fn cell_spans(text: &str) -> Vec<(usize, usize)> {
    let mut pos = 0;
    text.split('\n')
        .map(|p| {
            let len = p.chars().count();
            let span = (pos, pos + len);
            pos += len + 1;
            span
        })
        .collect()
}

fn run_json(run: &RunFormat) -> Value {
    json!({
        "bold": run.bold, "italic": run.italic, "underline": run.underline,
        "strike": run.strike, "doubleStrike": run.double_strike,
        "smallCaps": run.small_caps, "allCaps": run.all_caps, "baseline": run.baseline,
        "fontSize": run.font_size, "color": run.color, "typeface": run.typeface,
        "spacing": run.spacing, "highlight": run.highlight, "ext": run.ext,
    })
}

fn para_json(para: &Option<ParaFormat>) -> Value {
    match para {
        None => Value::Null,
        Some(p) => json!({
            "align": p.align, "indentLeftEmu": p.indent_left_emu,
            "lineSpacingPct": p.line_spacing_pct, "level": p.level, "bullet": p.bullet,
            "complete": p.complete, "spaceBefore": p.space_before, "spaceAfter": p.space_after,
            "lineExact": p.line_exact, "firstLine": p.first_line, "bulletChar": p.bullet_char,
            "bulletNumber": p.bullet_number, "bulletColor": p.bullet_color,
            "bulletSize": p.bullet_size, "bulletFont": p.bullet_font,
            "bulletPicture": p.bullet_picture, "pictureSlide": p.picture_slide,
        }),
    }
}

fn end_json(end: &LineEnd) -> Value {
    let mut out = Map::new();
    for (key, value) in [("type", &end.type_), ("w", &end.w), ("len", &end.len)] {
        if let Some(value) = value {
            out.insert(key.to_owned(), Value::String(value.clone()));
        }
    }
    Value::Object(out)
}

impl FormatClip {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Text { run, para, cell } => json!({
                "kind": "text", "run": run_json(run), "para": para_json(para), "cell": cell,
            }),
            Self::Shape {
                fill,
                line,
                run,
                para,
                effects,
            } => json!({
                "kind": "shape",
                "effects": effects,
                "fill": match fill {
                    FillFormat::Keep => json!({ "mode": "keep" }),
                    FillFormat::None => json!({ "mode": "none" }),
                    FillFormat::Solid(c) => json!({ "mode": "solid", "color": c }),
                },
                "line": match line {
                    LineFormat::Keep => json!({ "mode": "keep" }),
                    LineFormat::Set { color, width, dash, head, tail } => json!({
                        "mode": "set", "color": color, "width": width, "dash": dash,
                        "head": end_json(head), "tail": end_json(tail),
                    }),
                },
                "run": run.as_ref().map(run_json),
                "para": para_json(para),
            }),
        }
    }

    pub fn from_json(v: &Value) -> Result<Self, EditError> {
        match str_field(v, "kind")? {
            "text" => Ok(Self::Text {
                run: run_from(field(v, "run")?)?,
                para: para_from(field(v, "para")?)?,
                cell: cell_from(v)?,
            }),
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
                        color: match field(line, "color")? {
                            Value::Null => None,
                            _ => Some(color_field(line, "color")?),
                        },
                        width: opt_f64(line, "width")?,
                        dash: opt_str(line, "dash")?,
                        head: end_from(field(line, "head")?, "head")?,
                        tail: end_from(field(line, "tail")?, "tail")?,
                    },
                    other => return Err(bad(format!("clip.line.mode `{other}` is unknown"))),
                };
                let run = match field(v, "run")? {
                    Value::Null => None,
                    r => Some(run_from(r)?),
                };
                Ok(Self::Shape {
                    fill,
                    line,
                    run,
                    para: para_from(field(v, "para")?)?,
                    effects: effects_from(v)?,
                })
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

fn opt_i32(v: &Value, key: &str) -> Result<Option<i32>, EditError> {
    match field(v, key)? {
        Value::Null => Ok(None),
        n => n
            .as_i64()
            .and_then(|x| i32::try_from(x).ok())
            .map(Some)
            .ok_or_else(|| bad(format!("`{key}` must be a whole number or null"))),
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

fn opt_color(v: &Value, key: &str) -> Result<Option<String>, EditError> {
    match field(v, key)? {
        Value::Null => Ok(None),
        _ => Ok(Some(color_field(v, key)?)),
    }
}

fn run_from(v: &Value) -> Result<RunFormat, EditError> {
    let baseline = field(v, "baseline")?
        .as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .ok_or_else(|| bad("`baseline` must be an integer"))?;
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
        color: opt_color(v, "color")?,
        typeface: opt_str(v, "typeface")?,
        spacing: opt_i32(v, "spacing")?,
        highlight: opt_color(v, "highlight")?,
        ext: run_ext_from(v)?,
    })
}

fn cell_from(v: &Value) -> Result<Option<CellLook>, EditError> {
    let Some(value) = v.get("cell").filter(|c| !c.is_null()) else {
        return Ok(None);
    };
    let look: CellLook = serde_json::from_value(value.clone())
        .map_err(|e| bad(format!("`cell` is not a cell's look: {e}")))?;
    for part in &look.parts {
        check_xml("cell", part, CELL_LOOK_PARTS)?;
    }
    if look
        .margins
        .iter()
        .any(|(name, _)| !matches!(name.as_str(), "marL" | "marR" | "marT" | "marB"))
    {
        return Err(bad("`cell.margins` names a margin a cell does not have"));
    }
    Ok(Some(look))
}

fn effects_from(v: &Value) -> Result<EffectsSnap, EditError> {
    let Some(value) = v.get("effects") else {
        return Ok(EffectsSnap::Unsupported);
    };
    let effects: EffectsSnap = serde_json::from_value(value.clone())
        .map_err(|e| bad(format!("`effects` is not an effect list: {e}")))?;
    match &effects {
        EffectsSnap::Set(list) => check_xml("effects", list, &["effectLst"])?,
        EffectsSnap::Theme(reference) => check_xml("effects", reference, &["effectRef"])?,
        EffectsSnap::Absent | EffectsSnap::Unsupported => {}
    }
    Ok(effects)
}

/// A clip from a host may only write the elements its slot takes.
fn check_xml(what: &str, xml: &XmlSnap, names: &[&str]) -> Result<(), EditError> {
    if names.contains(&xml.name.as_str()) && xml.has_plain_names() {
        Ok(())
    } else {
        Err(bad(format!("`{what}` cannot be `{}`", xml.name)))
    }
}

fn opt_xml(v: &Value, key: &str, names: &[&str]) -> Result<Option<XmlSnap>, EditError> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => {
            let xml: XmlSnap = serde_json::from_value(x.clone())
                .map_err(|e| bad(format!("`{key}` is not an element: {e}")))?;
            check_xml(key, &xml, names)?;
            Ok(Some(xml))
        }
    }
}

fn run_ext_from(v: &Value) -> Result<RunExt, EditError> {
    let ext: RunExt = match v.get("ext") {
        None => return Ok(RunExt::default()),
        Some(x) => serde_json::from_value(x.clone())
            .map_err(|e| bad(format!("`ext` is malformed: {e}")))?,
    };
    if ext.kern.is_some_and(|k| !(0..=400_000).contains(&k)) {
        return Err(bad("`ext.kern` must be 0 to 400000"));
    }
    if ext
        .underline_style
        .as_deref()
        .is_some_and(|u| !UNDERLINES.contains(&u))
    {
        return Err(bad("`ext.underline_style` is not an underline style"));
    }
    for (what, xml, names) in [
        ("ext.underline_line", &ext.underline_line, &["uLn"][..]),
        ("ext.underline_color", &ext.underline_color, COLOURS),
        ("ext.fill", &ext.fill, COLOURS),
        ("ext.effects", &ext.effects, &["effectLst"][..]),
        ("ext.outline", &ext.outline, &["ln"][..]),
    ] {
        if let Some(xml) = xml {
            check_xml(what, xml, names)?;
        }
    }
    Ok(ext)
}

fn para_from(v: &Value) -> Result<Option<ParaFormat>, EditError> {
    if v.is_null() {
        return Ok(None);
    }
    let align = opt_str(v, "align")?;
    if let Some(a) = &align {
        if ALIGNS.iter().all(|k| k != a) {
            return Err(bad(format!("`align` `{a}` is not a paragraph alignment")));
        }
    }
    let bullet = opt_str(v, "bullet")?;
    if let Some(b) = &bullet {
        if !matches!(b.as_str(), "none" | "bullet" | "numbered") {
            return Err(bad(format!(
                "`bullet` `{b}` is not none, bullet or numbered"
            )));
        }
    }
    let level = match field(v, "level")? {
        Value::Null => None,
        n => Some(
            n.as_u64()
                .and_then(|x| u8::try_from(x).ok())
                .filter(|x| *x <= MAX_LEVEL)
                .ok_or_else(|| bad("`level` must be 0 to 8 or null"))?,
        ),
    };
    let indent_left_emu = match field(v, "indentLeftEmu")? {
        Value::Null => None,
        n => Some(
            n.as_i64()
                .filter(|x| (0..=i64::from(i32::MAX)).contains(x))
                .ok_or_else(|| bad("`indentLeftEmu` must be a whole number of EMUs or null"))?,
        ),
    };
    let line_spacing_pct = opt_i32(v, "lineSpacingPct")?;
    if line_spacing_pct.is_some_and(|p| p <= 0) {
        return Err(bad("`lineSpacingPct` must be positive or null"));
    }
    let complete = match v.get("complete") {
        None => false,
        Some(c) => c
            .as_bool()
            .ok_or_else(|| bad("`complete` must be a boolean"))?,
    };
    let whole = |key: &str| match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(n) => n
            .as_i64()
            .map(Some)
            .ok_or_else(|| bad(format!("`{key}` must be a whole number or null"))),
    };
    let line_exact = whole("lineExact")?
        .map(|n| i32::try_from(n).map_err(|e| bad(format!("`lineExact`: {e}"))))
        .transpose()?;
    let bullet_char = match v.get("bulletChar") {
        None | Some(Value::Null) => None,
        Some(c) => Some(
            c.as_str()
                .filter(|c| c.chars().count() == 1)
                .ok_or_else(|| bad("`bulletChar` must be one character or null"))?
                .to_owned(),
        ),
    };
    let bullet_number: Option<(String, u32)> = match v.get("bulletNumber") {
        None => None,
        Some(n) => serde_json::from_value(n.clone()).map_err(|e| {
            bad(format!(
                "`bulletNumber` must be [scheme, start] or null: {e}"
            ))
        })?,
    };
    if bullet_number.as_ref().is_some_and(|(scheme, start)| {
        scheme.is_empty()
            || !scheme.chars().all(|c| c.is_ascii_alphanumeric())
            || !(1..=32_767).contains(start)
    }) {
        return Err(bad("`bulletNumber` is not a numbering scheme and start"));
    }
    Ok(Some(ParaFormat {
        align,
        indent_left_emu,
        line_spacing_pct,
        level,
        bullet,
        complete,
        space_before: opt_xml(v, "spaceBefore", &["spcBef"])?,
        space_after: opt_xml(v, "spaceAfter", &["spcAft"])?,
        line_exact,
        first_line: whole("firstLine")?,
        bullet_char,
        bullet_number,
        bullet_color: opt_xml(v, "bulletColor", &["buClr", "buClrTx"])?,
        bullet_size: opt_xml(v, "bulletSize", &["buSzPct", "buSzPts", "buSzTx"])?,
        bullet_font: opt_xml(v, "bulletFont", &["buFont", "buFontTx"])?,
        bullet_picture: opt_xml(v, "bulletPicture", &["buBlip"])?,
        picture_slide: match v.get("pictureSlide") {
            None => None,
            Some(_) => opt_str(v, "pictureSlide")?,
        },
    }))
}

fn end_from(v: &Value, what: &str) -> Result<LineEnd, EditError> {
    let end = LineEnd::parse(&format!("clip.line.{what}"), v).map_err(|e| bad(e.to_string()))?;
    if end
        .type_
        .as_deref()
        .is_some_and(|t| !END_TYPES.contains(&t))
    {
        return Err(bad(format!("clip.line.{what}.type is not an arrowhead")));
    }
    Ok(end)
}

/// A shape (or text box) takes fill and outline; a connector takes its outline.
fn takes_fill(el: &EditableElement) -> bool {
    matches!(el.type_.as_str(), "shape" | "text")
}

fn takes_line(el: &EditableElement) -> bool {
    matches!(el.type_.as_str(), "shape" | "text" | "connector")
}

fn check_target(
    el: &EditableElement,
    clip: &FormatClip,
    target: &PaintTarget,
) -> Result<(), EditError> {
    let table = el.type_ == "table";
    let in_text = target.range.is_some() || target.cell.is_some() || table;
    let unsupported = || {
        refuse(
            "painter_unsupported_target",
            format!(
                "Format Painter paints shapes, text boxes and table cells, not a {}.",
                el.type_
            ),
        )
    };
    if target.cell.is_some() || target.cells.is_some() {
        if !table {
            return Err(unsupported());
        }
    } else if table {
        // Every cell of it is painted.
    } else if in_text || matches!(clip, FormatClip::Text { .. }) {
        if !has_text_properties(el) {
            return Err(unsupported());
        }
    } else if !takes_line(el) {
        return Err(unsupported());
    }
    let has_run = match clip {
        FormatClip::Text { .. } => true,
        FormatClip::Shape { run, .. } => run.is_some(),
    };
    if in_text && !has_run {
        return Err(refuse(
            "painter_no_text",
            "The copied shape has no text formatting to paint onto text.",
        ));
    }
    // Text copied from a text range paints text: a shape with none is no target.
    if matches!(clip, FormatClip::Text { .. }) && !table && text_len(el) == 0 {
        return Err(refuse(
            "painter_no_text",
            "That shape has no text to paint the formatting onto.",
        ));
    }
    Ok(())
}

/// Replace a run's whole character format with `run`. The run keeps its `lang`, spelling flags and hyperlink.
fn apply_run(seg: &mut TextSegmentSnap, run: &RunFormat) {
    seg.bold = run.bold;
    seg.italic = run.italic;
    seg.not_bold = !run.bold;
    seg.not_italic = !run.italic;
    seg.underline = run.underline;
    seg.strike = run.strike;
    seg.double_strike = run.double_strike;
    seg.small_caps = run.small_caps;
    seg.all_caps = run.all_caps;
    seg.baseline = (run.baseline != 0).then_some(run.baseline);
    seg.font_size = run.font_size;
    seg.color = run.color.clone();
    seg.typeface = run.typeface.clone();
    seg.spacing = run.spacing;
    seg.highlight = run
        .highlight
        .as_deref()
        .map(|h| h.trim_start_matches('#').to_owned());
    seg.ext = run.ext.clone();
    // The writer drops the run's other direct formatting and writes the format above in its place, as painting over a
    // run does.
    seg.format_cleared = true;
}

/// Which paragraphs of the text a paint covers: all of them for the shape, else those whose text lies inside the
/// range (never any for a word under a caret).
fn covered_paragraphs(
    spans: &[(usize, usize)],
    range: Option<(usize, usize)>,
    word: bool,
) -> Vec<usize> {
    spans
        .iter()
        .enumerate()
        .filter(|(_, (start, end))| match range {
            None => true,
            Some((from, to)) => !word && from < to && from <= *start && *end <= to,
        })
        .map(|(i, _)| i)
        .collect()
}

fn paint_paragraphs(
    el: &mut EditableElement,
    para: &ParaFormat,
    target: &PaintTarget,
) -> Result<(), EditError> {
    // A shape with no text at all (no run, no empty paragraph) has no paragraph to format.
    if el.text_segments.is_empty() {
        return Ok(());
    }
    let spans = paragraph_spans(&el.text_segments);
    let covered = covered_paragraphs(&spans, target.range, target.word);
    let (Some(&first), Some(&last)) = (covered.first(), covered.last()) else {
        return Ok(());
    };
    // The list first: it rebuilds the paragraphs' segments, and the rest is written on their first segment.
    if let Some(kind) = &para.bullet {
        let (from, to) = (
            u32::try_from(first).map_err(|e| bad(e.to_string()))?,
            u32::try_from(last).map_err(|e| bad(e.to_string()))?,
        );
        set_element_bullets(el, kind, Some(from), Some(to)).map_err(bad)?;
        for &p in &covered {
            let number = para
                .bullet_number
                .as_ref()
                .map(|(scheme, start)| (scheme.as_str(), *start));
            set_marker_look(el, p, para.bullet_char.as_deref(), number);
        }
        renumber_list_markers(el);
    } else if para.complete {
        for &p in &covered {
            drop_own_bullet(el, p);
        }
    }
    for p in covered {
        let range = paragraph_ranges(&el.text_segments)
            .get(p)
            .ok_or_else(|| bad(format!("paragraph {p} is gone")))?
            .clone();
        if range.is_empty() {
            el.text_segments
                .insert(range.start, TextSegmentSnap::default());
        }
        let at = range.start;
        // The level sets the indent (from the list style), so it goes before an indent of its own.
        let level_now = el.text_segments[at].level.unwrap_or(0);
        match para.level {
            Some(level) => set_paragraph_level(el, p, level).map_err(bad)?,
            None if level_now != 0 => set_paragraph_level(el, p, 0).map_err(bad)?,
            None => {}
        }
        if para.complete {
            // The writer reads them off the paragraph's first segment that is not a soft line break.
            let range = paragraph_ranges(&el.text_segments)
                .get(p)
                .ok_or_else(|| bad(format!("paragraph {p} is gone")))?
                .clone();
            let holder = el.text_segments[range]
                .iter()
                .position(|s| !s.is_line_break)
                .map_or(at, |i| at + i);
            set_paragraph_look(&mut el.text_segments[holder], para);
            continue;
        }
        let seg = &mut el.text_segments[at];
        if let Some(align) = &para.align {
            seg.align = Some(align.clone());
        }
        if let Some(pct) = para.line_spacing_pct {
            seg.line_spacing_pct = Some(pct);
        }
        if para.level.is_none() {
            // No indent in the source: the target loses its own.
            seg.indent_left_emu = Some(para.indent_left_emu.unwrap_or(0));
        }
    }
    Ok(())
}

/// Make the paragraph `seg` starts read exactly as `para` states.
fn set_paragraph_look(seg: &mut TextSegmentSnap, para: &ParaFormat) {
    seg.align = para.align.clone();
    seg.line_spacing_pct = para.line_spacing_pct;
    seg.indent_left_emu = Some(para.indent_left_emu.unwrap_or(0));
    seg.para_space = ParaSpace {
        before: para.space_before.as_ref().and_then(points_of),
        after: para.space_after.as_ref().and_then(points_of),
        line_exact: para.line_exact,
        first_line: para.first_line,
    };
    seg.para_ext = ParaExt {
        painted: true,
        space_before: para.space_before.clone(),
        space_after: para.space_after.clone(),
        bullet_color: para.bullet_color.clone(),
        bullet_size: para.bullet_size.clone(),
        bullet_font: para.bullet_font.clone(),
        bullet_picture: para.bullet_picture.clone(),
    };
}

/// Paint text formatting onto one shape. Returns whether any character took the character format.
fn paint_text(
    el: &mut EditableElement,
    run: Option<&RunFormat>,
    para: Option<&ParaFormat>,
    target: &PaintTarget,
) -> Result<bool, EditError> {
    let total = text_len(el);
    let (from, to) = target.range.unwrap_or((0, total));
    if from > to || to > total {
        return Err(bad(format!(
            "text range {from}..{to} is outside the shape's {total} code points"
        )));
    }
    let mut painted = false;
    if let Some(run) = run {
        let hit = isolate_range(el, from, to).map_err(bad)?;
        painted = !hit.is_empty();
        if target.range.is_some() && !painted {
            return Err(refuse(
                "painter_no_text",
                format!("The selection {from}..{to} covers no text to paint."),
            ));
        }
        for i in hit {
            apply_run(&mut el.text_segments[i], run);
        }
    }
    if let Some(para) = para {
        paint_paragraphs(el, para, target)?;
    }
    Ok(painted)
}

/// The character format of a clip as the arguments the table cell commands take.
fn cell_style(run: &RunFormat) -> Map<String, Value> {
    let mut style = Map::new();
    // Everything the cell's run says now goes: the clip's format replaces it.
    style.insert("clear".into(), Value::Bool(true));
    if !run.ext.is_empty() {
        style.insert("ext".into(), json!(run.ext));
    }
    style.insert("bold".into(), Value::Bool(run.bold));
    style.insert("italic".into(), Value::Bool(run.italic));
    style.insert("underline".into(), Value::Bool(run.underline));
    style.insert("strike".into(), Value::Bool(run.strike));
    style.insert("doubleStrike".into(), Value::Bool(run.double_strike));
    style.insert("smallCaps".into(), Value::Bool(run.small_caps));
    style.insert("allCaps".into(), Value::Bool(run.all_caps));
    if run.baseline != 0 {
        style.insert("baseline".into(), Value::from(run.baseline));
    }
    if let Some(px) = run.font_size.filter(|p| *p > 0.0) {
        style.insert("fontSize".into(), Value::from(px));
    }
    if let Some(c) = &run.color {
        style.insert("color".into(), Value::String(c.clone()));
    }
    if let Some(face) = run.typeface.as_deref().filter(|f| !f.is_empty()) {
        style.insert("typeface".into(), Value::String(face.to_owned()));
    }
    if let Some(spc) = run.spacing {
        style.insert("spacing".into(), Value::from(spc));
    }
    if let Some(h) = &run.highlight {
        style.insert(
            "highlight".into(),
            Value::String(h.trim_start_matches('#').to_owned()),
        );
    }
    style
}

fn paint_cell(
    el: &mut EditableElement,
    (row, col): (u32, u32),
    run: Option<&RunFormat>,
    para: Option<&ParaFormat>,
    look: Option<&CellLook>,
    target: &PaintTarget,
) -> Result<(), EditError> {
    let default_px = default_font_px(el);
    if let Some(look) = look {
        // A click in the cell, or its whole text: the cell is the target. A selection inside it is text only.
        let total = cell_text_len(cell_of(el, row, col)?);
        let whole = target.word
            || target
                .range
                .is_none_or(|(from, to)| from == to || (from, to) == (0, total));
        if let (true, Some(table)) = (whole, el.table.as_mut()) {
            super::table::paint_cell_look(table, (row as usize, col as usize), look)?;
        }
    }
    let cell = cell_of(el, row, col)?;
    let total = cell_text_len(cell);
    let (from, to) = target.range.unwrap_or((0, total));
    if from > to || to > total {
        return Err(bad(format!(
            "text range {from}..{to} is outside the cell's {total} code points"
        )));
    }
    let text_hit = from < to || total == 0;
    if let Some(run) = run.filter(|_| text_hit) {
        style_range(cell, from, to, &cell_style(run), None, default_px)
            .map_err(|m| refuse("painter_no_text", m))?;
    }
    if let Some(para) = para {
        let spans = cell_spans(&cell.text);
        for p in covered_paragraphs(&spans, target.range, target.word) {
            let p = u32::try_from(p).map_err(|e| bad(e.to_string()))?;
            if para.complete {
                super::cell_format::paint_paragraph(cell, p, para).map_err(bad)?;
                continue;
            }
            let mut changes = Vec::new();
            if let Some(a) = para.align.as_deref().filter(|a| CELL_ALIGNS.contains(a)) {
                changes.push(ParaChange::Align(a.to_owned()));
            }
            if let Some(pct) = para
                .line_spacing_pct
                .filter(|p| (10_000..=999_000).contains(p))
            {
                changes.push(ParaChange::LineSpacingPct(pct));
            }
            match para.bullet.as_deref() {
                Some("bullet") => changes.push(ParaChange::List(ListKind::Bullet)),
                Some("numbered") => changes.push(ParaChange::List(ListKind::Numbered)),
                Some("none") => changes.push(ParaChange::List(ListKind::None)),
                _ => {}
            }
            for change in changes {
                super::cell_format::format_paragraphs(cell, p, p, &change).map_err(bad)?;
            }
        }
    }
    el.table_authored = true;
    Ok(())
}

/// `(row, column)` of the cells of a table inside `range` (all of them for none), without those a merge covers.
fn picked_cells(el: &EditableElement, range: Option<(u32, u32, u32, u32)>) -> Vec<(u32, u32)> {
    let (r0, c0, r1, c1) = range.unwrap_or((0, 0, u32::MAX, u32::MAX));
    let rows = el.table.iter().flat_map(|t| t.rows.iter());
    (0u32..)
        .zip(rows)
        .filter(|(r, _)| (r0..=r1).contains(r))
        .flat_map(|(r, row)| {
            (0u32..)
                .zip(row.cells.iter())
                .filter(|(c, cell)| (c0..=c1).contains(c) && !cell.is_covered())
                .map(move |(c, _)| (r, c))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Write `clip` onto one element. Checked by [`check_target`] first.
fn paint_element(
    el: &mut EditableElement,
    clip: &FormatClip,
    target: &PaintTarget,
) -> Result<(), EditError> {
    let (run, para) = match clip {
        FormatClip::Text { run, para, .. } => (Some(run), para.as_ref()),
        FormatClip::Shape { run, para, .. } => (run.as_ref(), para.as_ref()),
    };
    let look = match clip {
        FormatClip::Text { cell, .. } => cell.as_ref(),
        FormatClip::Shape { .. } => None,
    };
    if let Some(cell) = target.cell {
        return paint_cell(el, cell, run, para, look, target);
    }
    if el.type_ == "table" {
        for cell in picked_cells(el, target.cells) {
            paint_cell(el, cell, run, para, look, target)?;
        }
        return Ok(());
    }
    if let FormatClip::Shape {
        fill,
        line,
        effects,
        ..
    } = clip
    {
        if target.range.is_none() {
            if *effects != EffectsSnap::Unsupported && takes_line(el) {
                el.effects = Some(effects.clone());
                el.shadow = None;
            }
            if takes_fill(el) {
                match fill {
                    FillFormat::Keep => {}
                    FillFormat::None => el.patch_fill(Some(None), Some("none")),
                    FillFormat::Solid(c) => el.patch_fill(Some(Some(c.clone())), Some("solid")),
                }
            }
            if let LineFormat::Set {
                color,
                width,
                dash,
                head,
                tail,
            } = line
            {
                // A source without a dash paints a solid outline.
                el.patch_line(color.clone().map(Some), *width, Some(dash.clone()));
                el.head_end = Some(head.clone());
                el.tail_end = Some(tail.clone());
            }
        }
    }
    // An earlier WordArt outline or shadow of this session is the whole text's: it must not be written back over what is
    // painted. The runs that keep it hold it themselves from here on.
    if run.is_some() {
        if target.range.is_some() {
            let (outline, shadow) = crate::write::slide_xml::text_effect_elements(el);
            let outline = outline.as_ref().and_then(XmlSnap::from_element);
            let shadow = shadow.as_ref().and_then(XmlSnap::from_element);
            for seg in &mut el.text_segments {
                if is_content_segment(seg) {
                    seg.ext.outline = outline.clone().or(seg.ext.outline.take());
                    seg.ext.effects = shadow.clone().or(seg.ext.effects.take());
                }
            }
        }
        el.text_outline = None;
        el.text_shadow = None;
    }
    if has_text_properties(el) && (run.is_some() || para.is_some()) {
        paint_text(el, run, para, target)?;
    }
    Ok(())
}

impl PptxHost {
    /// Paint `clip` onto each of `element_ids` on one slide. Nothing changes unless every target can take it.
    /// A `target` with a text range or a cell paints into that one shape's text.
    pub fn paint_format(
        &mut self,
        slide_index: u32,
        element_ids: &[String],
        clip: &FormatClip,
        target: &PaintTarget,
    ) -> Result<(), EditError> {
        if (target.range.is_some() || target.cell.is_some() || target.cells.is_some())
            && element_ids.len() != 1
        {
            return Err(bad(
                "formatting is painted onto a stretch of text in one shape at a time",
            ));
        }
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
            check_target(&slide.elements[at], clip, target)?;
            targets.push(at);
        }
        let clip = &on_slide(clip, &slide.path);
        for at in targets {
            paint_element(&mut slide.elements[at], clip, target)?;
        }
        self.touch(slide_index)
            .map_err(|e| bad(format!("paint formatting: {e}")))
    }
}

/// The clip as a slide can take it: a picture bullet is a picture of the slide it was copied on, so on another slide the
/// paragraph takes a plain bullet.
fn on_slide(clip: &FormatClip, path: &str) -> FormatClip {
    let mut clip = clip.clone();
    let (FormatClip::Shape { para, .. } | FormatClip::Text { para, .. }) = &mut clip;
    if let Some(para) = para.as_mut() {
        if para.bullet_picture.is_some() && para.picture_slide.as_deref() != Some(path) {
            para.bullet_picture = None;
            para.bullet = Some("bullet".to_owned());
            para.bullet_char = Some("\u{2022}".to_owned());
        }
    }
    clip
}

impl FormatClip {
    /// Say which slide part the clip was copied on, for what only that slide can hold.
    pub fn copied_on(mut self, path: &str) -> Self {
        let (Self::Shape { para, .. } | Self::Text { para, .. }) = &mut self;
        if let Some(para) = para.as_mut().filter(|p| p.bullet_picture.is_some()) {
            para.picture_slide = Some(path.to_owned());
        }
        self
    }
}

fn target_from_args(args: &Value) -> Result<PaintTarget, EditError> {
    let mut target = PaintTarget::default();
    match args.get("range") {
        None | Some(Value::Null) => {}
        Some(r) => {
            let at = |key: &str| {
                field(r, key)?
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| bad(format!("`range.{key}` must be a code point offset")))
            };
            target.range = Some((at("from")?, at("to")?));
            target.word = bool_field(r, "word")?;
        }
    }
    match args.get("cell") {
        None | Some(Value::Null) => {}
        Some(c) => {
            let at = |key: &str| {
                field(c, key)?
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| bad(format!("`cell.{key}` must be a row or column number")))
            };
            target.cell = Some((at("row")?, at("col")?));
        }
    }
    match args.get("cells") {
        None | Some(Value::Null) => {}
        Some(v) => {
            target.cells = Some(
                serde_json::from_value(v.clone())
                    .map_err(|e| bad(format!("`cells` is not a range of cells: {e}")))?,
            );
        }
    }
    Ok(target)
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
            let target = target_from_args(args)?;
            h.paint_format(slide, &ids, &clip, &target)?;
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
    use crate::edit::text::{
        paragraph_level, paragraph_line_spacings, paragraph_spaces, parse_editor_text,
        set_paragraph_settings, EditorText, ParagraphChange,
    };
    use crate::editor::PptxEditor;
    use crate::presentation::Presentation;
    use nitro_xml_opc::opc::Package;
    use nitro_xml_opc::xml::Node;
    use std::path::Path;

    fn deck() -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    const TABLE_DECK: &[u8] =
        include_bytes!("../../../../../fixtures/agent-generated/pptxgenjs.pptx");

    fn slide_of(paragraphs: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:cSld><p:spTree>
<p:sp><p:nvSpPr><p:cNvPr id="2" name="T"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/>{paragraphs}</p:txBody></p:sp>
</p:spTree></p:cSld></p:sld>"#
        )
    }

    /// The editor model of the one shape of `slide_of(..)`.
    fn model(xml: &str) -> EditableElement {
        let nodes = crate::write::slide_xml::source_nodes(xml).expect("parse");
        let tx = nodes[0]
            .children
            .iter()
            .find_map(|n| match n {
                Node::Element(e) if e.local == "txBody" => Some(e),
                _ => None,
            })
            .expect("txBody");
        let mut el = EditableElement::blank("t", "shape");
        el.source_sp_index = Some(0);
        el.text_segments = parse_editor_text(tx).segments;
        el
    }

    /// The viewer's element for the same shape, as a copy reads it (no inherited look mixed in).
    fn dump(xml: &str) -> DumpElement {
        let pres_bytes = deck();
        let mut pres = Presentation::open(&pres_bytes).expect("open");
        let mut d = pres.slide(0).expect("slide").elements[0].clone();
        d.editor_text = Some(EditorText {
            segments: model(xml).text_segments,
            ..EditorText::default()
        });
        d.font_bold = false;
        d.font_italic = false;
        d.font_size_px = None;
        d.text_color = None;
        d.font_family = None;
        d
    }

    fn written(xml: &str, el: EditableElement) -> String {
        let slide = EditableSlide {
            id: "ppt/slides/slide1.xml".into(),
            path: "ppt/slides/slide1.xml".into(),
            notes: None,
            elements: vec![el],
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
        };
        let mut next_id = 100i64;
        crate::write::slide_xml::rewrite_slide_with_pics(
            xml,
            &slide,
            &mut next_id,
            &Default::default(),
        )
        .expect("rewrite")
    }

    fn paragraphs_of(xml: &str) -> Vec<&str> {
        xml.split("<a:p>").skip(1).collect()
    }

    fn whole() -> PaintTarget {
        PaintTarget::default()
    }

    fn selection(from: usize, to: usize) -> PaintTarget {
        PaintTarget {
            range: Some((from, to)),
            ..PaintTarget::default()
        }
    }

    #[test]
    fn a_paint_carries_highlight_and_spacing_and_leaves_the_targets_language_and_hyperlink() {
        // Catches: Format Painter dropping the Text Highlight Color and Character Spacing it was documented not to
        // copy (#1294), copying the source's `lang` over the target's, or losing the target's hyperlink under the
        // painted run (and the target's own italic and face surviving under the painted ones).
        let source = slide_of(
            r#"<a:p><a:r><a:rPr lang="de-DE" sz="2000" b="1" spc="-150"><a:highlight><a:srgbClr val="FFFF00"/></a:highlight><a:latin typeface="Georgia"/></a:rPr><a:t>Alpha</a:t></a:r></a:p>"#,
        );
        let clip = capture(&dump(&source), CaptureScope::Text(Some((1, 3)))).expect("capture");
        let FormatClip::Text { run, para, .. } = &clip else {
            panic!("text copies as text");
        };
        assert_eq!(run.spacing, Some(-150));
        assert_eq!(run.highlight.as_deref(), Some("#FFFF00"));
        assert!(
            para.is_none(),
            "part of a paragraph copies no paragraph format"
        );

        let target = slide_of(
            r#"<a:p><a:r><a:rPr lang="en-US" i="1"><a:latin typeface="Courier New"/><a:hlinkClick r:id="rId9"/></a:rPr><a:t>One </a:t></a:r><a:r><a:rPr lang="fr-FR" sz="3000"/><a:t>two</a:t></a:r></a:p>"#,
        );
        let mut el = model(&target);
        paint_element(&mut el, &clip, &whole()).expect("paint");
        let out = written(&target, el);
        assert_eq!(out.matches(r#"spc="-150""#).count(), 2, "{out}");
        assert_eq!(
            out.matches(r#"<a:highlight><a:srgbClr val="FFFF00"/></a:highlight>"#)
                .count(),
            2,
            "{out}"
        );
        assert!(
            out.contains(r#"lang="en-US""#) && out.contains(r#"lang="fr-FR""#),
            "the targets keep their languages: {out}"
        );
        assert!(
            !out.contains("de-DE"),
            "the source's language is not copied: {out}"
        );
        assert!(
            out.contains("hlinkClick"),
            "the target's hyperlink stays: {out}"
        );
        assert!(
            !out.contains(r#"i="1""#) && !out.contains("Courier") && !out.contains("sz=\"3000\""),
            "the target's old run properties are replaced: {out}"
        );
    }

    #[test]
    fn paragraph_format_paints_onto_a_whole_paragraph_but_never_onto_part_of_one() {
        // Catches: alignment, indent and line spacing painted onto a word or a partial selection (PowerPoint paints
        // only characters there), the same properties lost when the whole paragraph is painted, a copy of part of a
        // paragraph carrying the paragraph format, and the next paragraph being restyled too.
        let source = slide_of(
            r#"<a:p><a:pPr marL="457200" algn="ctr"><a:lnSpc><a:spcPct val="150000"/></a:lnSpc></a:pPr><a:r><a:rPr sz="2000"/><a:t>Source line</a:t></a:r></a:p>"#,
        );
        let d = dump(&source);
        let FormatClip::Text { para, .. } =
            capture(&d, CaptureScope::Text(Some((0, 6)))).expect("part")
        else {
            panic!("text");
        };
        assert!(
            para.is_none(),
            "six of eleven characters is not a paragraph"
        );
        let clip = capture(&d, CaptureScope::Text(Some((0, 11)))).expect("whole paragraph");
        let FormatClip::Text {
            para: Some(para), ..
        } = &clip
        else {
            panic!("a whole paragraph copies its paragraph format: {clip:?}");
        };
        assert_eq!(para.align.as_deref(), Some("center"));
        assert_eq!(para.indent_left_emu, Some(457_200));
        assert_eq!(para.line_spacing_pct, Some(150_000));

        let target = slide_of(
            r#"<a:p><a:r><a:rPr lang="en-US"/><a:t>Hello world</a:t></a:r></a:p><a:p><a:r><a:rPr/><a:t>Second</a:t></a:r></a:p>"#,
        );
        let mut word = model(&target);
        paint_element(&mut word, &clip, &selection(0, 5)).expect("paint a word");
        let out = written(&target, word);
        let paras = paragraphs_of(&out);
        assert!(
            paras[0].contains(r#"sz="2000""#),
            "the word took the character format: {out}"
        );
        assert!(
            !out.contains("algn=") && !out.contains("marL=") && !out.contains("lnSpc"),
            "a partial selection took paragraph format: {out}"
        );

        let mut all = model(&target);
        paint_element(&mut all, &clip, &selection(0, 11)).expect("paint the paragraph");
        let out = written(&target, all);
        let paras = paragraphs_of(&out);
        assert!(
            paras[0].contains(r#"algn="ctr""#)
                && paras[0].contains(r#"marL="457200""#)
                && paras[0].contains(r#"<a:lnSpc><a:spcPct val="150000"/></a:lnSpc>"#),
            "the whole paragraph took the paragraph format: {out}"
        );
        assert!(
            !paras[1].contains("algn=") && !paras[1].contains("marL="),
            "the next paragraph is not painted: {out}"
        );
    }

    fn open_deck() -> (PptxEditor, Vec<u8>) {
        let bytes = deck();
        let ed = PptxEditor::open(&bytes).expect("open");
        (ed, bytes)
    }

    fn slide_part(saved: &[u8]) -> String {
        Package::open(saved)
            .expect("package")
            .text("ppt/slides/slide1.xml")
            .expect("text")
            .expect("slide part")
            .to_owned()
    }

    #[test]
    fn a_shape_to_shape_paint_carries_dash_and_arrowheads_and_each_paint_is_one_undo_step() {
        // Catches: the source's dash and arrowheads (#1249) not reaching the target outline, a source with no arrow
        // leaving the target's arrow on, and a paint that needs more than one Undo (or leaves the shape half painted).
        let (mut ed, _) = open_deck();
        let target = ed.session.host.slides[0].elements[2].id.clone();
        assert_eq!(ed.session.host.slides[0].elements[2].type_, "shape");
        let before = ed.save().expect("save");
        let clip = FormatClip::Shape {
            fill: FillFormat::Keep,
            line: LineFormat::Set {
                color: Some("#FF0000".into()),
                width: Some(3.0),
                dash: Some("dash".into()),
                head: LineEnd {
                    type_: Some("none".into()),
                    w: None,
                    len: None,
                },
                tail: LineEnd {
                    type_: Some("triangle".into()),
                    w: None,
                    len: None,
                },
            },
            run: None,
            para: None,
            effects: EffectsSnap::Unsupported,
        };
        ed.select_elements(vec![target.clone()]);
        ed.dispatch_command(
            "paintShapeFormat",
            &json!({ "slideIndex": 0, "elementIds": [target], "clip": clip.to_json() }),
        )
        .expect("paint");
        let xml = slide_part(&ed.save().expect("save"));
        let sp = xml
            .split("<p:sp>")
            .find(|s| s.contains(r#"name="Rectangle 3""#))
            .expect("the rectangle");
        assert!(
            sp.contains(r#"<a:prstDash val="dash"/>"#)
                && sp.contains(r#"<a:tailEnd type="triangle""#)
                && sp.contains(r#"<a:headEnd type="none""#)
                && sp.contains(r#"val="FF0000""#),
            "{sp}"
        );
        ed.session.undo().expect("undo");
        assert_eq!(
            ed.save().expect("save"),
            before,
            "one Undo takes it all back"
        );

        // A word paint splits the run it is in: that is still one step.
        let subtitle = ed.session.host.slides[0].elements[1].id.clone();
        let word = FormatClip::Text {
            run: RunFormat {
                bold: true,
                italic: false,
                underline: false,
                strike: false,
                double_strike: false,
                small_caps: false,
                all_caps: false,
                baseline: 0,
                font_size: Some(40.0),
                color: None,
                typeface: None,
                spacing: None,
                highlight: None,
                ext: RunExt::default(),
            },
            para: None,
            cell: None,
        };
        ed.select_elements(vec![subtitle.clone()]);
        ed.dispatch_command(
            "paintShapeFormat",
            &json!({
                "slideIndex": 0, "elementIds": [subtitle], "clip": word.to_json(),
                "range": { "from": 0, "to": 4, "word": true },
            }),
        )
        .expect("paint a word");
        assert_ne!(ed.save().expect("save"), before, "the word was painted");
        ed.session.undo().expect("undo");
        assert_eq!(
            ed.save().expect("save"),
            before,
            "one Undo takes the word back"
        );
    }

    #[test]
    fn a_table_cell_takes_a_paint_through_the_cell_format_path_in_one_undo_step() {
        // Catches: a text-range paint on a table silently writing nowhere (the cell's text is not the table's own),
        // a character format painted onto the cell's neighbours, and the paint needing more than one Undo.
        let mut ed = PptxEditor::open(TABLE_DECK).expect("open");
        let table = ed.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .expect("table")
            .id
            .clone();
        ed.select_elements(vec![table.clone()]);
        let before = ed.save().expect("save");
        let clip = FormatClip::Text {
            run: RunFormat {
                bold: true,
                italic: false,
                underline: false,
                strike: false,
                double_strike: false,
                small_caps: false,
                all_caps: false,
                baseline: 0,
                font_size: None,
                color: None,
                typeface: None,
                spacing: Some(200),
                highlight: Some("#00FF00".into()),
                ext: RunExt::default(),
            },
            para: None,
            cell: None,
        };
        ed.dispatch_command(
            "paintShapeFormat",
            &json!({
                "slideIndex": 0, "elementIds": [table], "clip": clip.to_json(),
                "cell": { "row": 1, "col": 0 },
            }),
        )
        .expect("paint the cell");
        let xml = slide_part(&ed.save().expect("save"));
        assert!(
            xml.contains(r#"spc="200""#)
                && xml.contains(r#"<a:highlight><a:srgbClr val="00FF00"/>"#),
            "the cell took spacing and highlight: {xml}"
        );
        assert_eq!(
            xml.matches(r#"spc="200""#).count(),
            ed.session.host.slides[0]
                .elements
                .iter()
                .find(|e| e.type_ == "table")
                .and_then(|t| super::super::cell_format::cell_ref(t, 1, 0))
                .map_or(0, |c| c.text.split('\n').count()),
            "only the painted cell's runs: {xml}"
        );
        ed.session.undo().expect("undo");
        assert_eq!(
            ed.save().expect("save"),
            before,
            "one Undo takes it all back"
        );
    }

    /// Copy the first paragraph of `source` whole and paint it onto the first paragraph of `target`; the saved XML.
    fn painted(source: &str, target: &str) -> String {
        let source = slide_of(source);
        let len = paragraph_spans(&model(&source).text_segments)[0].1;
        let clip = capture(&dump(&source), CaptureScope::Text(Some((0, len)))).expect("capture");
        let clip = FormatClip::from_json(&clip.to_json()).expect("the clip survives the command");
        let target = slide_of(target);
        let mut el = model(&target);
        let len = paragraph_spans(&el.text_segments)[0].1;
        paint_element(&mut el, &clip, &selection(0, len)).expect("paint");
        let out = written(&target, el);
        assert_schema_order(&out);
        out
    }

    /// CT_TextParagraphProperties and CT_TextCharacterProperties are sequences: PowerPoint rejects another order.
    fn assert_schema_order(xml: &str) {
        const PPR: &[&[&str]] = &[
            &["lnSpc"],
            &["spcBef"],
            &["spcAft"],
            &["buClrTx", "buClr"],
            &["buSzTx", "buSzPct", "buSzPts"],
            &["buFontTx", "buFont"],
            &["buNone", "buAutoNum", "buChar", "buBlip"],
            &["tabLst"],
            &["defRPr"],
        ];
        const RPR: &[&[&str]] = &[
            &["ln"],
            &["noFill", "solidFill", "gradFill"],
            &["effectLst"],
            &["highlight"],
            &["uLnTx", "uLn"],
            &["uFillTx", "uFill"],
            &["latin"],
            &["ea"],
            &["cs"],
            &["sym"],
            &["hlinkClick"],
        ];
        let nodes = crate::write::slide_xml::source_nodes(xml).expect("parse");
        let mut stack: Vec<&nitro_xml_opc::xml::Element> = nodes
            .iter()
            .flat_map(|n| &n.children)
            .filter_map(|n| match n {
                Node::Element(e) => Some(e),
                Node::Text(_) => None,
            })
            .collect();
        while let Some(el) = stack.pop() {
            let order = match el.local.as_str() {
                "pPr" => Some(PPR),
                "rPr" => Some(RPR),
                _ => None,
            };
            let mut last = 0;
            for child in &el.children {
                let Node::Element(c) = child else { continue };
                if let Some(order) = order {
                    let rank = order
                        .iter()
                        .position(|names| names.contains(&c.local.as_str()))
                        .unwrap_or_else(|| panic!("unexpected {} in {}: {xml}", c.local, el.local));
                    assert!(
                        rank >= last,
                        "{} out of order in {}: {xml}",
                        c.local,
                        el.local
                    );
                    last = rank;
                }
                stack.push(c);
            }
        }
    }

    const PLAIN: &str = r#"<a:p><a:r><a:rPr/><a:t>Target text</a:t></a:r></a:p>"#;

    #[test]
    fn a_paragraph_paint_carries_space_before_and_after() {
        // Catches: Format Painter leaving the target's space before and after (points or percent) as they were.
        let out = painted(
            r#"<a:p><a:pPr><a:spcBef><a:spcPts val="1200"/></a:spcBef><a:spcAft><a:spcPct val="50000"/></a:spcAft></a:pPr><a:r><a:rPr/><a:t>Source</a:t></a:r></a:p>"#,
            r#"<a:p><a:pPr><a:spcBef><a:spcPct val="20000"/></a:spcBef><a:spcAft><a:spcPts val="600"/></a:spcAft></a:pPr><a:r><a:rPr/><a:t>Target text</a:t></a:r></a:p>"#,
        );
        assert!(
            out.contains(r#"<a:spcBef><a:spcPts val="1200"/></a:spcBef><a:spcAft><a:spcPct val="50000"/></a:spcAft>"#),
            "{out}"
        );
    }

    #[test]
    fn a_paragraph_paint_carries_the_hanging_indent() {
        // Catches: the margin painted without its hanging indent, so a list's text no longer lines up.
        let out = painted(
            r#"<a:p><a:pPr marL="342900" indent="-342900"/><a:r><a:rPr/><a:t>Source</a:t></a:r></a:p>"#,
            PLAIN,
        );
        assert!(
            out.contains(r#"marL="342900""#) && out.contains(r#"indent="-342900""#),
            "{out}"
        );
    }

    #[test]
    fn a_paragraph_paint_carries_the_bullet_character_font_colour_and_size() {
        // Catches: only the list kind copied, so the target shows a default black dot for the source's marker.
        let out = painted(
            r#"<a:p><a:pPr><a:buClr><a:schemeClr val="accent2"><a:lumMod val="75000"/></a:schemeClr></a:buClr><a:buSzPct val="80000"/><a:buFont typeface="Wingdings"/><a:buChar char="§"/></a:pPr><a:r><a:rPr/><a:t>Source</a:t></a:r></a:p>"#,
            r#"<a:p><a:pPr><a:buFont typeface="Arial"/><a:buChar char="–"/></a:pPr><a:r><a:rPr/><a:t>Target text</a:t></a:r></a:p>"#,
        );
        assert!(
            out.contains(r#"<a:buClr><a:schemeClr val="accent2"><a:lumMod val="75000"/></a:schemeClr></a:buClr><a:buSzPct val="80000"/><a:buFont typeface="Wingdings"/><a:buChar char="§"/>"#),
            "{out}"
        );
        assert!(!out.contains("Arial"), "{out}");
    }

    #[test]
    fn a_paragraph_paint_clears_what_the_source_leaves_to_its_list_style() {
        // Catches: a source with no direct alignment, line spacing, spacing or bullet leaving the target's own on.
        let out = painted(
            PLAIN,
            r#"<a:p><a:pPr marL="342900" indent="-342900" algn="r"><a:lnSpc><a:spcPct val="200000"/></a:lnSpc><a:spcBef><a:spcPts val="600"/></a:spcBef><a:buFont typeface="Arial"/><a:buChar char="–"/></a:pPr><a:r><a:rPr/><a:t>Target text</a:t></a:r></a:p>"#,
        );
        for gone in [
            "algn=", "marL=", "indent=", "lnSpc", "spcBef", "buFont", "buChar",
        ] {
            assert!(!out.contains(gone), "{gone} stayed: {out}");
        }
    }

    #[test]
    fn a_paint_carries_the_underline_style_line_and_colour() {
        // Catches: a wavy or double underline painted as a single one, in the text's colour.
        let line =
            r#"<a:uLn w="25400"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:uLn>"#;
        let fill = r#"<a:uFill><a:solidFill><a:schemeClr val="accent6"/></a:solidFill></a:uFill>"#;
        let out = painted(
            &format!(
                r#"<a:p><a:r><a:rPr u="wavy">{line}{fill}</a:rPr><a:t>Source</a:t></a:r></a:p>"#
            ),
            PLAIN,
        );
        assert!(
            out.contains(r#"u="wavy""#) && out.contains(line) && out.contains(fill),
            "{out}"
        );
    }

    #[test]
    fn a_paint_carries_kerning() {
        // Catches: the writer's cleared run dropping `kern`.
        let out = painted(
            r#"<a:p><a:r><a:rPr kern="1200"/><a:t>Source</a:t></a:r></a:p>"#,
            PLAIN,
        );
        assert!(out.contains(r#"kern="1200""#), "{out}");
    }

    #[test]
    fn a_paint_carries_a_theme_colour_with_its_modifiers() {
        // Catches: a theme colour painted as nothing or as a fixed RGB, so it stops following the theme.
        for colour in [
            r#"<a:schemeClr val="accent1"><a:lumMod val="60000"/><a:lumOff val="40000"/></a:schemeClr>"#,
            r#"<a:schemeClr val="tx2"><a:tint val="50000"/><a:shade val="80000"/></a:schemeClr>"#,
            r#"<a:srgbClr val="336699"><a:lumMod val="50000"/></a:srgbClr>"#,
        ] {
            let out = painted(
                &format!(
                    r#"<a:p><a:r><a:rPr><a:solidFill>{colour}</a:solidFill></a:rPr><a:t>Source</a:t></a:r></a:p>"#
                ),
                r#"<a:p><a:r><a:rPr><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:rPr><a:t>Target text</a:t></a:r></a:p>"#,
            );
            assert!(
                out.contains(&format!("<a:solidFill>{colour}</a:solidFill>")),
                "{out}"
            );
        }
    }

    #[test]
    fn a_paint_carries_text_effects() {
        // Catches: a source run's shadow and glow dropped by the paint.
        let effects = r#"<a:effectLst><a:glow rad="63500"><a:schemeClr val="accent3"/></a:glow></a:effectLst>"#;
        let out = painted(
            &format!(r#"<a:p><a:r><a:rPr>{effects}</a:rPr><a:t>Source</a:t></a:r></a:p>"#),
            PLAIN,
        );
        assert!(out.contains(effects), "{out}");
    }

    #[test]
    fn a_colour_picked_after_a_paint_replaces_the_carried_theme_colour() {
        // Catches: the painted theme colour held beside the model's colour and written over the user's next choice.
        let source = slide_of(
            r#"<a:p><a:r><a:rPr><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></a:rPr><a:t>Source</a:t></a:r></a:p>"#,
        );
        let clip = capture(&dump(&source), CaptureScope::Text(Some((0, 6)))).expect("capture");
        let target = slide_of(PLAIN);
        let mut el = model(&target);
        paint_element(&mut el, &clip, &whole()).expect("paint");
        el.text_segments[0].color = Some("#00FF00".into());
        let out = written(&target, el);
        assert!(
            out.contains(r#"val="00FF00""#) && !out.contains("accent1"),
            "{out}"
        );
    }

    #[test]
    fn a_shape_paint_carries_effects_through_save_and_reopen_in_one_undo_step() {
        // Catches: a shape's shadow and glow not read back from the file (so never copied), written outside the shape
        // properties' order, or a source without effects leaving the target's on.
        let (mut ed, _) = open_deck();
        let target = ed.session.host.slides[0].elements[2].id.clone();
        let before = ed.save().expect("save");
        let list = XmlSnap {
            name: "effectLst".into(),
            attrs: Vec::new(),
            children: vec![XmlSnap {
                name: "softEdge".into(),
                attrs: vec![("rad".into(), "31750".into())],
                children: Vec::new(),
            }],
        };
        let shape = |effects: EffectsSnap| {
            FormatClip::Shape {
                fill: FillFormat::Keep,
                line: LineFormat::Keep,
                run: None,
                para: None,
                effects,
            }
            .to_json()
        };
        ed.select_elements(vec![target.clone()]);
        let paint = |ed: &mut PptxEditor, clip: Value| {
            ed.dispatch_command(
                "paintShapeFormat",
                &json!({ "slideIndex": 0, "elementIds": [target], "clip": clip }),
            )
            .expect("paint");
            ed.save().expect("save")
        };
        let saved = paint(&mut ed, shape(EffectsSnap::Set(list.clone())));
        let mut reopened = Presentation::open(&saved).expect("reopen");
        let found = reopened
            .slide(0)
            .expect("slide")
            .elements
            .iter()
            .any(|e| e.sp_effects == EffectsSnap::Set(list.clone()));
        assert!(found, "{}", slide_part(&saved));
        ed.session.undo().expect("undo");
        assert_eq!(ed.save().expect("save"), before, "one Undo takes it back");

        paint(&mut ed, shape(EffectsSnap::Set(list)));
        let cleared = paint(&mut ed, shape(EffectsSnap::Absent));
        assert!(!slide_part(&cleared).contains("softEdge"));
    }

    #[test]
    fn a_clip_cannot_write_elements_its_property_does_not_take() {
        // Catches: a host's clip writing arbitrary markup into the slide through a carried element.
        let source = slide_of(PLAIN);
        let clip = capture(&dump(&source), CaptureScope::Text(Some((0, 11)))).expect("capture");
        for (at, value) in [
            ("/para/spaceBefore", json!({ "name": "hlinkClick" })),
            ("/run/ext/fill", json!({ "name": "blipFill" })),
            (
                "/run/ext/effects",
                json!({ "name": "effectLst", "children": [{ "name": "a><x" }] }),
            ),
        ] {
            let mut broken = clip.to_json();
            let (parent, key) = at.rsplit_once('/').expect("path");
            broken.pointer_mut(parent).expect("parent")[key] = value;
            let err = FormatClip::from_json(&broken).expect_err(at);
            assert_eq!(err.kind(), "painter_bad_argument", "{at}");
        }
    }

    #[test]
    fn turning_bullets_on_or_off_keeps_the_paragraphs_spacing_indent_and_level() {
        // Catches: the list marker the Bullets command puts in front (or takes away) becoming the paragraph's first
        // segment without its spacing, line spacing, indents or level, so they are lost from the model and the file.
        let target = slide_of(PLAIN);
        let mut el = model(&target);
        let change = ParagraphChange {
            before_pt: Some(12.0),
            after_pt: Some(6.0),
            line_multiple: Some(1.5),
            indent_pt: Some(18.0),
            first_line_pt: Some(-18.0),
            ..ParagraphChange::default()
        };
        set_paragraph_settings(&mut el, &change, None, None).expect("spacing");
        let held = |el: &EditableElement| {
            (
                paragraph_spaces(&el.text_segments),
                paragraph_line_spacings(&el.text_segments),
                el.text_segments[0].indent_left_emu,
            )
        };
        let want = held(&el);
        set_element_bullets(&mut el, "bullet", None, None).expect("bullets on");
        assert!(el.text_segments[0].is_list_marker);
        assert_eq!(held(&el), want);
        let saved = written(&target, el.clone());
        assert!(saved.contains("<a:buChar"), "{saved}");
        assert_eq!(held(&model(&saved)), want, "{saved}");

        // Set on the bulleted paragraph, then the bullets turned off: the marker goes, what it held stays.
        set_paragraph_level(&mut el, 0, 2).expect("level");
        let after = ParagraphChange {
            before_pt: Some(24.0),
            ..ParagraphChange::default()
        };
        set_paragraph_settings(&mut el, &after, None, None).expect("spacing");
        let want = held(&el);
        set_element_bullets(&mut el, "none", None, None).expect("bullets off");
        assert!(!el.text_segments[0].is_list_marker);
        assert_eq!(held(&el), want);
        assert_eq!(paragraph_level(&el, 0), 2);
    }

    #[test]
    fn malformed_input_and_unpaintable_targets_are_refused_with_a_code() {
        // Catches: a malformed clip, a range outside the text, a text range over several shapes or a picture target
        // painted anyway (silently dropped fields, a fill written over a picture's blip).
        let good = FormatClip::Text {
            run: run_from(&json!({
                "bold": true, "italic": false, "underline": false, "strike": false,
                "doubleStrike": false, "smallCaps": false, "allCaps": false, "baseline": 0,
                "fontSize": 20.0, "color": "#112233", "typeface": null,
                "spacing": -50, "highlight": "#FFFF00",
            }))
            .expect("run"),
            para: para_from(&json!({
                "align": "center", "indentLeftEmu": 457200, "lineSpacingPct": 150000,
                "level": 1, "bullet": "bullet",
            }))
            .expect("para"),
            cell: None,
        };
        assert_eq!(
            FormatClip::from_json(&good.to_json()).expect("round trip"),
            good
        );
        for broken in [
            json!({ "kind": "text" }),
            json!({ "kind": "text", "run": { "bold": "yes" }, "para": null }),
            json!({ "kind": "shape", "fill": { "mode": "solid", "color": "blue" }, "line": { "mode": "keep" }, "run": null, "para": null }),
            json!({ "kind": "marker" }),
        ] {
            let err = FormatClip::from_json(&broken).expect_err("malformed clip");
            assert_eq!(err.kind(), "painter_bad_argument", "{broken}");
        }
        let mut with = good.to_json();
        with["para"]["align"] = json!("sideways");
        assert_eq!(
            FormatClip::from_json(&with).expect_err("bad align").kind(),
            "painter_bad_argument"
        );
        with["para"]["align"] = json!("left");
        with["para"]["level"] = json!(9);
        assert_eq!(
            FormatClip::from_json(&with).expect_err("bad level").kind(),
            "painter_bad_argument"
        );

        let mut host = PptxHost::open(&deck()).expect("open");
        let mut pic = EditableElement::blank("pic", "picture");
        pic.set_box(0.0, 0.0, 10.0, 10.0, 0.0);
        host.slide_mut(0).expect("slide").elements.push(pic);
        let before = host.dirty_parts.len();
        let none = PaintTarget::default();
        let err = host
            .paint_format(0, &["pic".to_owned()], &good, &none)
            .expect_err("a picture has no text to paint");
        assert_eq!(err.kind(), "painter_unsupported_target");
        let err = host
            .paint_format(0, &["gone".to_owned()], &good, &none)
            .expect_err("no such shape");
        assert_eq!(err.kind(), "painter_bad_argument");
        let two: Vec<String> = host.slides[0]
            .elements
            .iter()
            .take(2)
            .map(|e| e.id.clone())
            .collect();
        let err = host
            .paint_format(0, &two, &good, &selection(0, 1))
            .expect_err("a text range is in one shape");
        assert_eq!(err.kind(), "painter_bad_argument");
        let one = host.slides[0].elements[0].id.clone();
        let err = host
            .paint_format(0, &[one], &good, &selection(0, 9999))
            .expect_err("a range past the text");
        assert_eq!(err.kind(), "painter_bad_argument");
        assert_eq!(host.dirty_parts.len(), before, "a refusal dirties nothing");
    }
}
