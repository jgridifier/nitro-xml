// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/pptx/editor/render/bullet-toggle.ts
// and src/ui/src/pptx/render/text-advanced.ts (autoFitModePatch); changes listed in PROVENANCE.md.

//! Slide text edits: run style, paragraph align, bullets and autofit (#85).

use nitro_xml_opc::drawingml::{parse_drawing_text_body, DrawingColor, DrawingColorKind};
use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry};
use nitro_xml_opc::xml::{ns, Element, Node};

use crate::auto_number::{
    break_auto_number_run, format_auto_number_bullet, next_auto_number, AutoNumberSequence,
};
use crate::inheritance::{attr, child_local, children_local};
use crate::level_style::parse_level_bullet_from_ppr;

use super::host::{EditableElement, PptxHost};
use super::shapes::{
    arg_bool_opt, arg_f64_opt, arg_id, arg_str, arg_u32, arg_u32_opt, host_mut, map_err,
    BulletInfoSnap, ParaExt, RunExt, TextSegmentSnap, TextStyleSnap, XmlSnap,
};

/// The deepest list level a paragraph can have (`a:pPr/@lvl` is 0 to 8).
pub const MAX_LEVEL: u8 = 8;
const DEFAULT_BULLET_CHAR: &str = "•";
const DEFAULT_AUTONUM_TYPE: &str = "arabicPeriod";

/// Authored text body used to seed the editor model (runs, bullets, autofit).
#[derive(Debug, Clone, Default)]
pub struct EditorText {
    pub segments: Vec<TextSegmentSnap>,
    pub bold: bool,
    pub italic: bool,
    pub font_size: Option<f64>,
    pub color: Option<String>,
    pub auto_fit: Option<bool>,
    pub auto_fit_mode: Option<String>,
    pub fit_scale: Option<(u32, u32)>,
    /// The shape's own `a:bodyPr` settings (#1423).
    pub body: super::shapes::TextBodyProps,
}

/// Parse `p:txBody` into editor segments. Inherited theme sizes stay unset so a
/// shape with no authored `a:rPr` matches the pre-#85 single-segment snapshot.
pub fn parse_editor_text(tx: &Element) -> EditorText {
    let (auto_fit, auto_fit_mode) = read_autofit(tx);
    let parsed = parse_drawing_text_body(Some(tx));
    let paragraphs = children_local(tx, "p", ns::A);
    let mut out = EditorText {
        auto_fit,
        auto_fit_mode,
        fit_scale: read_fit_scale(tx),
        body: read_body_props(tx),
        ..EditorText::default()
    };
    let mut seeded = false;
    // Ordinal of each `a:fld` among the text body's fields, in document order.
    let mut next_field = 0u32;
    for (pi, p) in paragraphs.iter().enumerate() {
        if pi > 0 {
            out.segments.push(TextSegmentSnap {
                text: "\n".to_owned(),
                is_paragraph_break: true,
                ..TextSegmentSnap::default()
            });
        }
        let p_pr = child_local(p, "pPr", ns::A);
        let bullet = bullet_from_ppr(p_pr);
        let align = p_pr.and_then(|pp| attr(pp, "algn")).and_then(ooxml_align);
        let indent_left_emu = paragraph_indent_emu(p_pr);
        let line_spacing_pct = paragraph_line_spacing(p_pr);
        let para_space = paragraph_space(p_pr);
        let para_ext = para_ext_from_ppr(p_pr);
        let level = p_pr
            .and_then(|pp| attr(pp, "lvl"))
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|n| *n <= MAX_LEVEL);
        let drawing_para = parsed.as_ref().and_then(|b| b.paragraphs.get(pi));
        let runs = drawing_para.map(|p| p.runs.as_slice()).unwrap_or(&[]);
        let xml_runs = paragraph_content_runs(p);
        if runs.is_empty() {
            // An empty paragraph keeps the format of the text to come on its end mark.
            let to_come = child_local(p, "endParaRPr", ns::A)
                .map(end_segment)
                .unwrap_or_default();
            out.segments.push(TextSegmentSnap {
                bullet_info: bullet,
                align,
                indent_left_emu,
                line_spacing_pct,
                para_space,
                para_ext,
                level,
                ..to_come
            });
            continue;
        }
        for (ri, run) in runs.iter().enumerate() {
            let xml_is_br = xml_runs
                .get(ri)
                .is_some_and(|el| el.local == "br" && el.ns.as_deref() == Some(ns::A));
            let is_break = run.text == "\n" && run.typeface.is_none() && run.size_pt.is_none();
            // `a:br` may carry `a:rPr` (typeface on the break); still a soft line break.
            let line_break = xml_is_br || is_break;
            let xml_is_field = xml_runs
                .get(ri)
                .is_some_and(|el| el.local == "fld" && el.ns.as_deref() == Some(ns::A));
            // A field without cached text paints nothing (the painter drops it), so it is no atom.
            let field = xml_is_field.then(|| {
                next_field += 1;
                next_field - 1
            });
            let mut seg = TextSegmentSnap {
                text: run.text.clone(),
                bold: run.bold.unwrap_or(false),
                italic: run.italic.unwrap_or(false),
                not_bold: run.bold == Some(false),
                not_italic: run.italic == Some(false),
                underline: run.underline.unwrap_or(false),
                strike: xml_runs.get(ri).is_some_and(|el| run_has_strike(el)),
                double_strike: xml_runs.get(ri).is_some_and(|el| run_double_strike(el)),
                small_caps: xml_runs.get(ri).is_some_and(|el| run_small_caps(el)),
                all_caps: xml_runs.get(ri).is_some_and(|el| run_all_caps(el)),
                font_size: run.size_pt.map(pt_to_px),
                color: run.color.as_ref().and_then(css_srgb),
                baseline: xml_runs.get(ri).and_then(|el| run_baseline(el)),
                spacing: xml_runs.get(ri).and_then(|el| run_spacing(el)),
                highlight: xml_runs.get(ri).and_then(|el| run_highlight(el)),
                file_link: xml_runs.get(ri).and_then(|el| run_link_id(el)),
                typeface: run.typeface.clone(),
                is_line_break: line_break,
                field: field.filter(|_| !run.text.is_empty()),
                ..TextSegmentSnap::default()
            };
            seg.ext = run_ext(xml_runs.get(ri).copied());
            seg.ext.fill_base = seg.ext.fill.as_ref().and(seg.color.clone());
            if ri == 0 {
                seg.level = level;
            }
            if ri == 0 && !line_break {
                seg.bullet_info = bullet.clone();
                seg.align = align.clone();
                seg.indent_left_emu = indent_left_emu;
                seg.line_spacing_pct = line_spacing_pct;
                seg.para_space = para_space;
                seg.para_ext = para_ext.clone();
                if !seeded {
                    out.bold = seg.bold;
                    out.italic = seg.italic;
                    out.font_size = seg.font_size;
                    out.color = seg.color.clone();
                    seeded = true;
                }
            }
            out.segments.push(seg);
        }
    }
    out
}

/// The `a:rPr` of text typed at the paragraph end `end` (an `a:endParaRPr`): all of it but a link, which ends with
/// the text it was on.
pub(crate) fn run_props_at_end(end: &Element) -> Element {
    let mut rpr = end.clone();
    rpr.local = "rPr".to_owned();
    rpr.children.retain(|n| {
        !matches!(n, Node::Element(e) if e.ns.as_deref() == Some(ns::A)
            && matches!(e.local.as_str(), "hlinkClick" | "hlinkMouseOver"))
    });
    rpr
}

/// What text typed at the paragraph end `end` (an `a:endParaRPr`) looks like, as a run of the editor model.
pub(super) fn end_segment(end: &Element) -> TextSegmentSnap {
    let a = |local: &str, children: Vec<Node>| Element {
        ns: Some(ns::A.into()),
        local: local.to_owned(),
        attrs: Vec::new(),
        children,
    };
    let rpr = run_props_at_end(end);
    let text = a("t", vec![Node::Text("x".into())]);
    let run = a("r", vec![Node::Element(rpr), Node::Element(text)]);
    let body = a(
        "txBody",
        vec![Node::Element(a("p", vec![Node::Element(run)]))],
    );
    let segment = parse_editor_text(&body).segments.into_iter().next();
    TextSegmentSnap {
        text: String::new(),
        ..segment.unwrap_or_default()
    }
}

fn paragraph_content_runs(paragraph: &Element) -> Vec<&Element> {
    paragraph
        .children
        .iter()
        .filter_map(|node| match node {
            Node::Element(el)
                if el.ns.as_deref() == Some(ns::A)
                    && matches!(el.local.as_str(), "r" | "fld" | "br") =>
            {
                Some(el)
            }
            _ => None,
        })
        .collect()
}

fn run_strike_value(run: &Element) -> Option<&str> {
    child_local(run, "rPr", ns::A).and_then(|rpr| attr(rpr, "strike"))
}

fn run_has_strike(run: &Element) -> bool {
    run_strike_value(run).is_some_and(|value| {
        !value.is_empty()
            && !value.eq_ignore_ascii_case("noStrike")
            && !value.eq_ignore_ascii_case("dblStrike")
    })
}

fn run_double_strike(run: &Element) -> bool {
    run_strike_value(run).is_some_and(|value| value.eq_ignore_ascii_case("dblStrike"))
}

fn run_small_caps(run: &Element) -> bool {
    child_local(run, "rPr", ns::A)
        .and_then(|rpr| attr(rpr, "cap"))
        .is_some_and(|value| value.eq_ignore_ascii_case("small"))
}

fn run_all_caps(run: &Element) -> bool {
    child_local(run, "rPr", ns::A)
        .and_then(|rpr| attr(rpr, "cap"))
        .is_some_and(|value| value.eq_ignore_ascii_case("all"))
}

fn run_baseline(run: &Element) -> Option<i32> {
    let n = child_local(run, "rPr", ns::A)
        .and_then(|rpr| attr(rpr, "baseline"))?
        .parse::<i32>()
        .ok()?;
    if n == 0 {
        None
    } else {
        Some(n)
    }
}

/// `a:rPr/@spc` in hundredths of a point. A zero is kept: it is an explicit normal spacing over an inherited one.
fn run_spacing(run: &Element) -> Option<i32> {
    child_local(run, "rPr", ns::A)
        .and_then(|rpr| attr(rpr, "spc"))?
        .parse::<i32>()
        .ok()
}

/// `a:rPr/a:highlight/a:srgbClr/@val` as `RRGGBB`. Other colour kinds read as none: the editor writes only `srgbClr`.
fn run_highlight(run: &Element) -> Option<String> {
    let rpr = child_local(run, "rPr", ns::A)?;
    let hl = child_local(rpr, "highlight", ns::A)?;
    let clr = child_local(hl, "srgbClr", ns::A)?;
    let val = attr(clr, "val")?;
    (val.len() == 6 && val.bytes().all(|b| b.is_ascii_hexdigit())).then(|| val.to_ascii_uppercase())
}

/// `a:rPr/a:hlinkClick/@r:id`: the relationship the run links through (resolved to its address by the package).
fn run_link_id(run: &Element) -> Option<String> {
    let rpr = child_local(run, "rPr", ns::A)?;
    let link = child_local(rpr, "hlinkClick", ns::A)?;
    link.attrs
        .iter()
        .find(|a| a.local == "id" && a.ns.as_deref() == Some(ns::R))
        .map(|a| a.value.clone())
        .filter(|s| !s.is_empty())
}

fn paragraph_indent_emu(p_pr: Option<&Element>) -> Option<i64> {
    p_pr.and_then(|pp| attr(pp, "marL"))
        .and_then(|v| v.parse().ok())
        .filter(|n| *n != 0)
}

/// The character properties of a run that have no field of their own (see [`RunExt`]), as authored.
fn run_ext(run: Option<&Element>) -> RunExt {
    let Some(rpr) = run.and_then(|r| child_local(r, "rPr", ns::A)) else {
        return RunExt::default();
    };
    let snap = |name: &str| child_local(rpr, name, ns::A).and_then(XmlSnap::from_element);
    let colour_of = |fill: Option<&Element>| {
        fill?.children.iter().find_map(|n| match n {
            Node::Element(c) => XmlSnap::from_element(c),
            Node::Text(_) => None,
        })
    };
    RunExt {
        kern: attr(rpr, "kern").and_then(|v| v.parse().ok()),
        underline_style: attr(rpr, "u")
            .filter(|u| !u.eq_ignore_ascii_case("none"))
            .map(str::to_owned),
        underline_line: snap("uLn"),
        underline_color: colour_of(
            child_local(rpr, "uFill", ns::A).and_then(|f| child_local(f, "solidFill", ns::A)),
        ),
        // A plain `srgbClr` is the model's own `color`; anything else is carried whole.
        fill: colour_of(child_local(rpr, "solidFill", ns::A))
            .filter(|c| c.name != "srgbClr" || !c.children.is_empty()),
        fill_base: None,
        effects: snap("effectLst"),
        outline: snap("ln"),
    }
}

/// The paragraph properties of an `a:pPr` that have no field of their own (see [`ParaExt`]), as authored.
fn para_ext_from_ppr(p_pr: Option<&Element>) -> ParaExt {
    let Some(p_pr) = p_pr else {
        return ParaExt::default();
    };
    let one_of = |names: &[&str]| {
        names
            .iter()
            .find_map(|n| child_local(p_pr, n, ns::A))
            .and_then(XmlSnap::from_element)
    };
    ParaExt {
        painted: false,
        space_before: one_of(&["spcBef"]),
        space_after: one_of(&["spcAft"]),
        bullet_color: one_of(&["buClr", "buClrTx"]),
        bullet_size: one_of(&["buSzPct", "buSzPts", "buSzTx"]),
        bullet_font: one_of(&["buFont", "buFontTx"]),
        bullet_picture: child_local(p_pr, "buBlip", ns::A).and_then(XmlSnap::from_element_of_slide),
    }
}

/// Give the list marker of paragraph `paragraph` the character, or numbering scheme and start, of another list
/// (Format Painter). Sizes and colours are cleared: the painted [`ParaExt`] says what they are.
pub(crate) fn set_marker_look(
    el: &mut EditableElement,
    paragraph: usize,
    bullet_char: Option<&str>,
    auto_num: Option<(&str, u32)>,
) {
    let Some(range) = paragraph_ranges(&el.text_segments).get(paragraph).cloned() else {
        return;
    };
    let Some(seg) = el.text_segments[range]
        .iter_mut()
        .find(|s| s.is_list_marker)
    else {
        return;
    };
    let mut info = seg.bullet_info.clone().unwrap_or_default();
    if let Some(c) = bullet_char {
        info.char = Some(c.to_owned());
        info.auto_num_type = None;
        info.auto_num_start_at = None;
        info.paragraph_index = None;
    }
    if let Some((scheme, start_at)) = auto_num {
        info.char = None;
        info.auto_num_type = Some(scheme.to_owned());
        info.auto_num_start_at = Some(start_at);
        info.paragraph_index.get_or_insert(0);
    }
    info.size_pct = None;
    info.color = None;
    seg.text = marker_text(&info);
    seg.bullet_info = Some(info);
}

/// Take paragraph `paragraph`'s own list marker away, so it shows what it inherits.
pub(crate) fn drop_own_bullet(el: &mut EditableElement, paragraph: usize) {
    let Some(range) = paragraph_ranges(&el.text_segments).get(paragraph).cloned() else {
        return;
    };
    for i in range.rev() {
        if el.text_segments[i].is_list_marker {
            el.text_segments.remove(i);
        } else {
            el.text_segments[i].bullet_info = None;
        }
    }
}

/// `a:spcBef` / `a:spcAft` / `a:lnSpc` in points and `@indent` of a paragraph (#1426).
fn paragraph_space(p_pr: Option<&Element>) -> crate::edit::shapes::ParaSpace {
    let Some(p_pr) = p_pr else {
        return Default::default();
    };
    let pts = |name: &str| {
        child_local(p_pr, name, ns::A)
            .and_then(|e| child_local(e, "spcPts", ns::A))
            .and_then(|e| attr(e, "val"))
            .and_then(|v| v.parse().ok())
    };
    crate::edit::shapes::ParaSpace {
        before: pts("spcBef"),
        after: pts("spcAft"),
        line_exact: pts("lnSpc"),
        first_line: attr(p_pr, "indent").and_then(|v| v.parse().ok()),
    }
}

fn paragraph_line_spacing(p_pr: Option<&Element>) -> Option<i32> {
    let p_pr = p_pr?;
    let ln = child_local(p_pr, "lnSpc", ns::A)?;
    let pct = child_local(ln, "spcPct", ns::A)?;
    attr(pct, "val").and_then(|v| v.parse().ok())
}

fn pt_to_px(pt: f64) -> f64 {
    // Match `points * (96 / 72)` so 20pt is 26.666666666666664, not 26.666666666666668.
    pt * (96.0 / 72.0)
}

fn css_srgb(color: &DrawingColor) -> Option<String> {
    if color.kind != DrawingColorKind::Srgb {
        return None;
    }
    let hex = color.value.trim();
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some(format!("#{hex}"))
}

fn ooxml_align(raw: &str) -> Option<String> {
    let mapped = match raw {
        "l" | "left" => "left",
        "ctr" | "center" => "center",
        "r" | "right" => "right",
        "just" | "justify" => "justify",
        "justLow" => "justLow",
        "dist" => "dist",
        "thaiDist" => "thaiDist",
        _ => return None,
    };
    Some(mapped.to_owned())
}

/// The `a:bodyPr` attributes the editor changes, as the shape states them (#1423).
pub(crate) fn read_body_props(tx: &Element) -> super::shapes::TextBodyProps {
    let Some(body) = child_local(tx, "bodyPr", ns::A) else {
        return super::shapes::TextBodyProps::default();
    };
    let emu = |name: &str| attr(body, name).and_then(|v| v.trim().parse::<i64>().ok());
    super::shapes::TextBodyProps {
        anchor: attr(body, "anchor").map(str::to_owned),
        vert: attr(body, "vert").map(str::to_owned),
        wrap: attr(body, "wrap").map(|w| w != "none"),
        inset_left: emu("lIns"),
        inset_top: emu("tIns"),
        inset_right: emu("rIns"),
        inset_bottom: emu("bIns"),
        columns: attr(body, "numCol").and_then(|v| v.trim().parse::<u32>().ok()),
        column_gap: emu("spcCol"),
    }
}

/// `a:normAutofit`'s font scale and line spacing reduction, when it states a scale.
fn read_fit_scale(tx: &Element) -> Option<(u32, u32)> {
    let norm = child_local(child_local(tx, "bodyPr", ns::A)?, "normAutofit", ns::A)?;
    let pct = |name| attr(norm, name).and_then(|v| v.trim().parse::<u32>().ok());
    Some((pct("fontScale")?, pct("lnSpcReduction").unwrap_or(0)))
}

fn read_autofit(tx: &Element) -> (Option<bool>, Option<String>) {
    let Some(body) = child_local(tx, "bodyPr", ns::A) else {
        return (None, None);
    };
    if child_local(body, "noAutofit", ns::A).is_some() {
        return (Some(false), Some("none".to_owned()));
    }
    if child_local(body, "normAutofit", ns::A).is_some() {
        return (Some(true), Some("normal".to_owned()));
    }
    if child_local(body, "spAutoFit", ns::A).is_some() {
        return (Some(true), Some("shrink".to_owned()));
    }
    (None, None)
}

pub(crate) fn bullet_from_ppr(p_pr: Option<&Element>) -> Option<BulletInfoSnap> {
    let p_pr = p_pr?;
    let parsed = parse_level_bullet_from_ppr(p_pr);
    if parsed.bullet_none {
        return Some(BulletInfoSnap {
            none: true,
            ..BulletInfoSnap::default()
        });
    }
    if let Some(ch) = parsed.bullet_char {
        return Some(BulletInfoSnap {
            char: Some(ch),
            ..BulletInfoSnap::default()
        });
    }
    if let Some(kind) = parsed.bullet_auto_num_type {
        return Some(BulletInfoSnap {
            auto_num_type: Some(kind),
            auto_num_start_at: Some(parsed.bullet_auto_num_start_at),
            paragraph_index: Some(0),
            ..BulletInfoSnap::default()
        });
    }
    None
}

pub(crate) fn has_text_properties(el: &EditableElement) -> bool {
    matches!(el.type_.as_str(), "text" | "shape" | "connector")
}

struct Paragraph {
    segments: Vec<TextSegmentSnap>,
    terminator: Option<TextSegmentSnap>,
}

fn is_paragraph_separator(seg: &TextSegmentSnap) -> bool {
    seg.is_paragraph_break || (seg.text == "\n" && !seg.is_line_break)
}

fn split_paragraphs(segments: &[TextSegmentSnap]) -> Vec<Paragraph> {
    let mut paragraphs = vec![Paragraph {
        segments: Vec::new(),
        terminator: None,
    }];
    for seg in segments {
        if is_paragraph_separator(seg) {
            paragraphs.last_mut().expect("para").terminator = Some(seg.clone());
            paragraphs.push(Paragraph {
                segments: Vec::new(),
                terminator: None,
            });
        } else {
            paragraphs
                .last_mut()
                .expect("para")
                .segments
                .push(seg.clone());
        }
    }
    paragraphs
}

fn marker_text(info: &BulletInfoSnap) -> String {
    if let Some(kind) = &info.auto_num_type {
        let n = (info.auto_num_start_at.unwrap_or(1) + info.paragraph_index.unwrap_or(0)).max(1);
        // `format_auto_number_bullet` appends a space; the TS marker is the bare token (`"1."`).
        let with_space = format_auto_number_bullet(kind, n);
        return with_space.trim_end().to_owned();
    }
    format!("{} ", info.char.as_deref().unwrap_or(DEFAULT_BULLET_CHAR))
}

fn is_bullet_marker(seg: &TextSegmentSnap) -> bool {
    let Some(info) = &seg.bullet_info else {
        return false;
    };
    if info.none || seg.is_line_break {
        return false;
    }
    if info.char.is_none() && info.auto_num_type.is_none() {
        return false;
    }
    if info.auto_num_type.is_some() {
        if info.paragraph_index.is_none() {
            return false;
        }
        let marker = marker_text(info);
        return seg.text == marker || seg.text == format!("{marker} ");
    }
    seg.text == marker_text(info)
}

fn bullet_info_for_kind(kind: &str, ordinal: u32) -> BulletInfoSnap {
    match kind {
        "none" => BulletInfoSnap {
            none: true,
            ..BulletInfoSnap::default()
        },
        "numbered" => BulletInfoSnap {
            auto_num_type: Some(DEFAULT_AUTONUM_TYPE.to_owned()),
            auto_num_start_at: Some(1),
            paragraph_index: Some(ordinal),
            ..BulletInfoSnap::default()
        },
        _ => BulletInfoSnap {
            char: Some(DEFAULT_BULLET_CHAR.to_owned()),
            ..BulletInfoSnap::default()
        },
    }
}

fn info_for_paragraph(
    previous: Option<&BulletInfoSnap>,
    kind: &str,
    ordinal: Option<u32>,
) -> BulletInfoSnap {
    if kind == "none" {
        let mut info = previous.cloned().unwrap_or_default();
        info.none = true;
        return info;
    }
    let same_kind = previous.is_some_and(|prev| {
        if kind == "numbered" {
            prev.auto_num_type.is_some()
        } else {
            prev.char.is_some() && prev.auto_num_type.is_none()
        }
    });
    let mut info = if same_kind {
        previous.cloned().unwrap_or_default()
    } else {
        bullet_info_for_kind(kind, ordinal.unwrap_or(0))
    };
    info.none = false;
    if kind == "numbered" {
        if let Some(ordinal) = ordinal {
            info.paragraph_index = Some(ordinal);
        }
    }
    info
}

fn paragraph_bullet_kind(paragraph: &[TextSegmentSnap]) -> &'static str {
    let Some(first) = paragraph.first() else {
        return "none";
    };
    let Some(info) = &first.bullet_info else {
        return "none";
    };
    if info.none {
        return "none";
    }
    if info.auto_num_type.is_some() && info.paragraph_index.is_some() {
        return "numbered";
    }
    if info.char.is_some() || info.auto_num_type.is_some() {
        if info.auto_num_type.is_some() && info.paragraph_index.is_none() {
            return "none";
        }
        return "bullet";
    }
    "none"
}

/// What each paragraph of `el` shows as its list marker: the paragraph's own bullet when it has one, else the marker
/// the list style or master gives its current level (looked up now, so added, deleted and pasted paragraphs count), else
/// none.
pub fn paragraph_bullet_kinds(el: &EditableElement) -> Vec<&'static str> {
    split_paragraphs(&el.text_segments)
        .iter()
        .map(|p| {
            if p.segments.first().is_some_and(|s| s.bullet_info.is_some()) {
                return paragraph_bullet_kind(&p.segments);
            }
            let level = p
                .segments
                .iter()
                .find(|s| !s.is_list_marker)
                .map_or(0, |s| usize::from(s.level.unwrap_or(0)));
            match el.level_bullets.get(level).map(String::as_str) {
                Some("bullet") => "bullet",
                Some("numbered") => "numbered",
                _ => "none",
            }
        })
        .collect()
}

/// What the paragraphs `from..=to` show as their list marker, for a range counted from the shape's own flat text (the
/// number of `\n` before each end of the selection, which cannot pass the last paragraph). Unlike
/// [`touched_bullet_kinds`], which validates a range a host sent, this has no error case.
pub fn paragraph_kinds_between(el: &EditableElement, from: u32, to: u32) -> Vec<&'static str> {
    let kinds = paragraph_bullet_kinds(el);
    debug_assert!(
        from <= to && (to as usize) < kinds.len(),
        "paragraphs {from}..={to} counted from the shape's own text are inside its {} paragraph(s)",
        kinds.len()
    );
    kinds
        .into_iter()
        .skip(from as usize)
        .take((to.saturating_sub(from) + 1) as usize)
        .collect()
}

/// What paragraphs `from..=to` show as their list marker (every paragraph when none is named). A range the text does
/// not have is refused, never clamped.
pub fn touched_bullet_kinds(
    el: &EditableElement,
    from: Option<u32>,
    to: Option<u32>,
) -> Result<Vec<&'static str>, String> {
    let kinds = paragraph_bullet_kinds(el);
    match (from, to) {
        (None, None) => Ok(kinds),
        (Some(from), Some(to)) if from <= to && (to as usize) < kinds.len() => {
            Ok(kinds[from as usize..=to as usize].to_vec())
        }
        (Some(from), Some(to)) => Err(format!(
            "paragraphs {from}..={to} are outside the shape's {} paragraph(s)",
            kinds.len()
        )),
        _ => Err("fromParagraph and toParagraph go together".into()),
    }
}

/// The kind the Bullets (`bullet`) or Numbering (`numbered`) button sets on paragraphs `from..=to` (all when none is
/// named): the button is a toggle, so when every one of them already shows that kind (its own or inherited) it turns
/// the list off, otherwise it turns it on for all of them.
pub fn toggled_bullet_kind(
    el: &EditableElement,
    pressed: &'static str,
    from: Option<u32>,
    to: Option<u32>,
) -> Result<&'static str, String> {
    let kinds = touched_bullet_kinds(el, from, to)?;
    Ok(
        if !kinds.is_empty() && kinds.iter().all(|k| *k == pressed) {
            "none"
        } else {
            pressed
        },
    )
}

fn toggle_paragraph(
    paragraph: &[TextSegmentSnap],
    kind: &str,
    ordinal: Option<u32>,
) -> Vec<TextSegmentSnap> {
    let Some(source) = paragraph.first() else {
        return Vec::new();
    };
    let content: Vec<TextSegmentSnap> = if is_bullet_marker(source) {
        paragraph[1..].to_vec()
    } else {
        paragraph.to_vec()
    };
    let first = content
        .first()
        .cloned()
        .unwrap_or_else(|| source.copy_run_style());
    let align = source.align.clone().or_else(|| first.align.clone());
    let info = info_for_paragraph(source.bullet_info.as_ref(), kind, ordinal);
    let mut body = first;
    body.align = align.clone();
    body.bullet_info = None;
    let rest: Vec<TextSegmentSnap> = content
        .iter()
        .skip(1)
        .map(|seg| {
            let mut run = seg.clone();
            run.bullet_info = None;
            run
        })
        .collect();
    if kind == "none" {
        body.bullet_info = Some(info);
        let mut out = vec![body];
        out.extend(rest);
        hold_paragraph_properties(&mut out, paragraph);
        return out;
    }
    let marker_style = if is_bullet_marker(source)
        && paragraph_bullet_kind(std::slice::from_ref(source)) == kind
    {
        source.copy_run_style()
    } else {
        body.copy_run_style()
    };
    let marker = TextSegmentSnap {
        text: marker_text(&info),
        bold: marker_style.bold,
        italic: marker_style.italic,
        not_bold: marker_style.not_bold,
        not_italic: marker_style.not_italic,
        underline: marker_style.underline,
        strike: marker_style.strike,
        double_strike: marker_style.double_strike,
        small_caps: marker_style.small_caps,
        all_caps: marker_style.all_caps,
        font_size: marker_style.font_size,
        color: marker_style.color,
        ext: marker_style.ext,
        align,
        bullet_info: Some(info),
        is_list_marker: true,
        ..TextSegmentSnap::default()
    };
    let mut out = vec![marker, body];
    out.extend(rest);
    hold_paragraph_properties(&mut out, paragraph);
    out
}

/// Put the `a:pPr` values the old paragraph held on the segment that holds them in the rebuilt one, and nowhere else:
/// the level is read off the first segment, the rest off the first that is not a soft line break. A list marker put in
/// front, or taken away, is a new holder. (`align` and the bullet are set where the paragraph is rebuilt.)
fn hold_paragraph_properties(out: &mut [TextSegmentSnap], old: &[TextSegmentSnap]) {
    let level = old.first().and_then(|s| s.level);
    let held = old
        .iter()
        .find(|s| !s.is_line_break)
        .cloned()
        .unwrap_or_default();
    let at = out.iter().position(|s| !s.is_line_break).unwrap_or(0);
    for (i, seg) in out.iter_mut().enumerate() {
        let own = if i == at {
            held.clone()
        } else {
            TextSegmentSnap::default()
        };
        seg.level = if i == 0 { level } else { None };
        seg.indent_left_emu = own.indent_left_emu;
        seg.line_spacing_pct = own.line_spacing_pct;
        seg.para_space = own.para_space;
        seg.para_ext = own.para_ext;
    }
}

/// `setElementBullets`. An element without text properties is left unchanged.
pub fn set_element_bullets(
    el: &mut EditableElement,
    kind: &str,
    start: Option<u32>,
    end: Option<u32>,
) -> Result<(), String> {
    if !matches!(kind, "bullet" | "numbered" | "none") {
        return Err(format!("setShapeBullets kind {kind}"));
    }
    if !has_text_properties(el) {
        return Ok(());
    }
    if let (Some(start), Some(end)) = (start, end) {
        if end < start {
            return Ok(());
        }
    }
    let range = match (start, end) {
        (Some(s), Some(e)) => Some((s, e)),
        (None, None) => None,
        _ => return Err("setShapeBullets needs both startParagraph and endParagraph".into()),
    };
    let paragraphs = split_paragraphs(&el.text_segments);
    if let Some((start, _)) = range {
        if start as usize >= paragraphs.len() {
            return Ok(());
        }
    }
    apply_list_kind(el, &paragraphs, Some(kind), range);
    hang_list_text(el, kind, range);
    Ok(())
}

/// How far PowerPoint's Bullets and Numbering hang a text box's text off its marker, in EMU.
const BULLET_HANG: i64 = 285_750;
const NUMBER_HANG: i64 = 342_900;
/// What one list level adds to the left margin.
const LEVEL_INDENT: i64 = 457_200;

/// A placeholder's paragraphs take their indent from the layout's list levels.
fn indents_from_layout(el: &EditableElement) -> bool {
    el.placeholder.is_some() || el.loaded_ph.is_some()
}

/// Which paragraphs of a text box hang off a marker by an indent of their own, one entry per paragraph.
pub(crate) fn hanging_paragraphs(el: &EditableElement) -> Vec<bool> {
    let own = !indents_from_layout(el);
    content_runs(&el.text_segments)
        .iter()
        .map(|para| {
            let carrier = paragraph_carrier(&el.text_segments, para);
            own && carrier.is_some_and(|i| {
                let seg = &el.text_segments[i];
                seg.indent_left_emu.is_some_and(|l| l > 0)
                    && seg.para_space.first_line.is_some_and(|f| f < 0)
            })
        })
        .collect()
}

/// A text box's own paragraphs have no indent to hang a list from (a placeholder's come from its layout), so the marker
/// would touch the text: give the paragraphs PowerPoint's hanging indent with the list, and take that same indent away
/// with it. An indent somebody chose is left alone.
fn hang_list_text(el: &mut EditableElement, kind: &str, range: Option<(u32, u32)>) {
    if indents_from_layout(el) {
        return;
    }
    let paras = content_runs(&el.text_segments);
    for (n, para) in paras.iter().enumerate() {
        if range.is_some_and(|(from, to)| !(from as usize..=to as usize).contains(&n)) {
            continue;
        }
        let Some(i) = paragraph_carrier(&el.text_segments, para) else {
            continue;
        };
        let level = para
            .first()
            .and_then(|&f| el.text_segments[f].level)
            .unwrap_or(0);
        let margin = LEVEL_INDENT * i64::from(level);
        let seg = &mut el.text_segments[i];
        let (left, first) = (
            seg.indent_left_emu.unwrap_or(0),
            seg.para_space.first_line.unwrap_or(0),
        );
        let ours = [BULLET_HANG, NUMBER_HANG]
            .iter()
            .any(|h| first == -h && left == margin + h);
        let none = first == 0 && (left == 0 || left == margin);
        match kind {
            "none" if ours => {
                seg.indent_left_emu = Some(margin);
                seg.para_space.first_line = Some(0);
            }
            "bullet" | "numbered" if ours || none => {
                let hang = if kind == "bullet" {
                    BULLET_HANG
                } else {
                    NUMBER_HANG
                };
                seg.indent_left_emu = Some(margin + hang);
                seg.para_space.first_line = Some(-hang);
            }
            _ => {}
        }
    }
}

/// A list style from the Bullets / Numbering galleries (#1425): a bullet character, or an auto-number scheme with the
/// number it starts at.
#[derive(Debug, Clone, PartialEq)]
pub enum ListStyle {
    Bullet(String),
    Numbered { scheme: String, start_at: u32 },
}

/// The numbering schemes the gallery offers (`a:buAutoNum/@type`): 1. 1) (1) I. i. A. a. A) a) (a) i).
pub const LIST_NUMBER_SCHEMES: &[&str] = &[
    "arabicPeriod",
    "arabicParenR",
    "arabicParenBoth",
    "romanUcPeriod",
    "romanLcPeriod",
    "alphaUcPeriod",
    "alphaLcPeriod",
    "alphaUcParenR",
    "alphaLcParenR",
    "alphaLcParenBoth",
    "romanLcParenR",
];

/// Highest Start at PowerPoint's Bullets and Numbering dialog takes.
pub const MAX_LIST_START_AT: u32 = 9999;

impl ListStyle {
    /// Refuse a style no gallery offers, before anything is changed.
    pub fn check(&self) -> Result<(), String> {
        match self {
            Self::Bullet(c) if c.chars().count() == 1 && !c.chars().all(char::is_whitespace) => {
                Ok(())
            }
            Self::Bullet(c) => Err(format!("a bullet is one character, not {c:?}")),
            Self::Numbered { scheme, start_at } => {
                if !LIST_NUMBER_SCHEMES.contains(&scheme.as_str()) {
                    return Err(format!(
                        "numbering {scheme:?} is not one of {}",
                        LIST_NUMBER_SCHEMES.join(", ")
                    ));
                }
                if !(1..=MAX_LIST_START_AT).contains(start_at) {
                    return Err(format!(
                        "Start at is 1 to {MAX_LIST_START_AT}, not {start_at}"
                    ));
                }
                Ok(())
            }
        }
    }
}

/// The Bullets / Numbering gallery (#1425): paragraphs `start..=end` (all when none is named) become list items with
/// `style`'s marker. Unlike the buttons this is never a toggle; other paragraphs keep theirs, and numbers are counted
/// again for the whole shape.
pub fn set_element_list_style(
    el: &mut EditableElement,
    style: &ListStyle,
    start: Option<u32>,
    end: Option<u32>,
) -> Result<(), String> {
    style.check()?;
    let kind = match style {
        ListStyle::Bullet(_) => "bullet",
        ListStyle::Numbered { .. } => "numbered",
    };
    set_element_bullets(el, kind, start, end)?;
    if !has_text_properties(el) {
        return Ok(());
    }
    let paragraphs = split_paragraphs(&el.text_segments);
    let mut next = Vec::with_capacity(el.text_segments.len());
    for (index, paragraph) in paragraphs.iter().enumerate() {
        let selected = match (start, end) {
            (Some(s), Some(e)) => index >= s as usize && index <= e as usize,
            _ => true,
        };
        let mut segments = paragraph.segments.clone();
        if selected && segments.first().is_some_and(is_bullet_marker) {
            let mut info = segments[0].bullet_info.clone().unwrap_or_default();
            match style {
                ListStyle::Bullet(c) => {
                    info.char = Some(c.clone());
                    info.auto_num_type = None;
                    info.auto_num_start_at = None;
                    info.paragraph_index = None;
                }
                ListStyle::Numbered { scheme, start_at } => {
                    info.char = None;
                    info.auto_num_type = Some(scheme.clone());
                    info.auto_num_start_at = Some(*start_at);
                    info.paragraph_index.get_or_insert(0);
                }
            }
            info.none = false;
            segments[0].text = marker_text(&info);
            segments[0].bullet_info = Some(info);
        }
        next.extend(segments);
        if let Some(term) = &paragraph.terminator {
            next.push(term.clone());
        }
    }
    el.text_segments = next;
    renumber_list_markers(el);
    Ok(())
}

/// Smallest and largest Size (% of text) PowerPoint's Bullets and Numbering dialog takes.
pub const LIST_SIZE_PCT: std::ops::RangeInclusive<u32> = 25..=400;

/// The Bullets and Numbering dialog's Size (% of text) and Color for the list markers of paragraphs `start..=end` (all
/// when none is named). `None` leaves that part as it is. Paragraphs with no marker are skipped.
pub fn set_element_list_look(
    el: &mut EditableElement,
    size_pct: Option<u32>,
    color: Option<&str>,
    start: Option<u32>,
    end: Option<u32>,
) -> Result<(), String> {
    if let Some(pct) = size_pct {
        if !LIST_SIZE_PCT.contains(&pct) {
            return Err(format!(
                "Size is {} to {} percent of the text, not {pct}",
                LIST_SIZE_PCT.start(),
                LIST_SIZE_PCT.end()
            ));
        }
    }
    if (size_pct.is_none() && color.is_none()) || !has_text_properties(el) {
        return Ok(());
    }
    let paragraphs = split_paragraphs(&el.text_segments);
    let mut next = Vec::with_capacity(el.text_segments.len());
    for (index, paragraph) in paragraphs.iter().enumerate() {
        let selected = match (start, end) {
            (Some(s), Some(e)) => index >= s as usize && index <= e as usize,
            _ => true,
        };
        let mut segments = paragraph.segments.clone();
        if selected && segments.first().is_some_and(is_bullet_marker) {
            if let Some(info) = segments[0].bullet_info.as_mut() {
                if !info.none {
                    if size_pct.is_some() {
                        info.size_pct = size_pct;
                    }
                    if let Some(c) = color {
                        info.color = Some(c.to_owned());
                    }
                }
            }
        }
        next.extend(segments);
        if let Some(term) = &paragraph.terminator {
            next.push(term.clone());
        }
    }
    el.text_segments = next;
    Ok(())
}

/// Give every numbered paragraph the marker its place in the run of numbered paragraphs calls for (after a paragraph
/// was added or removed): the marker is derived from the paragraph's position, never copied text.
pub fn renumber_list_markers(el: &mut EditableElement) {
    let paragraphs = split_paragraphs(&el.text_segments);
    apply_list_kind(el, &paragraphs, None, None);
}

/// Rebuild the paragraphs' list markers: `kind` is set on the paragraphs in `range` (all when `None`), and with no
/// `kind` nothing is toggled and only the auto-numbers are recomputed.
fn apply_list_kind(
    el: &mut EditableElement,
    paragraphs: &[Paragraph],
    kind: Option<&str>,
    range: Option<(u32, u32)>,
) {
    let mut sequence = AutoNumberSequence::default();
    let mut next = Vec::new();
    for (index, paragraph) in paragraphs.iter().enumerate() {
        let selected = kind.is_some()
            && range.is_none_or(|(start, end)| index >= start as usize && index <= end as usize);
        let mut segments = paragraph.segments.clone();
        if let (true, Some(kind)) = (selected, kind) {
            if segments.is_empty() {
                segments.push(TextSegmentSnap::default());
            }
            segments = toggle_paragraph(&segments, kind, None);
        }
        let first = segments.first().or(paragraph.terminator.as_ref());
        let info = first.and_then(|s| s.bullet_info.clone());
        if info.as_ref().is_some_and(|i| i.auto_num_type.is_some())
            && paragraph_bullet_kind(&segments) == "numbered"
        {
            let start_at = info.as_ref().and_then(|i| i.auto_num_start_at).unwrap_or(1);
            let kind_name = info
                .as_ref()
                .and_then(|i| i.auto_num_type.clone())
                .unwrap_or_else(|| DEFAULT_AUTONUM_TYPE.to_owned());
            let ordinal = next_auto_number(&mut sequence, 0, &kind_name, start_at) - start_at;
            let current = info.as_ref().and_then(|i| i.paragraph_index);
            if current != Some(ordinal) {
                segments = toggle_paragraph(&segments, "numbered", Some(ordinal));
            }
        } else {
            break_auto_number_run(&mut sequence, 0);
        }
        next.extend(segments);
        if let Some(term) = &paragraph.terminator {
            next.push(term.clone());
        }
    }
    el.text_segments = next;
}

fn content_runs(segments: &[TextSegmentSnap]) -> Vec<Vec<usize>> {
    let mut paras: Vec<Vec<usize>> = vec![Vec::new()];
    for (i, seg) in segments.iter().enumerate() {
        if is_paragraph_separator(seg) {
            paras.push(Vec::new());
        } else {
            paras.last_mut().expect("para").push(i);
        }
    }
    paras
}

/// Optional run properties for `setShapeRunStyle`. Unset fields stay as they are.
pub struct RunStylePatch<'a> {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub font_size: Option<f64>,
    pub color: Option<&'a str>,
}

pub fn set_run_style(
    el: &mut EditableElement,
    paragraph_index: u32,
    run_index: u32,
    patch: &RunStylePatch<'_>,
) -> Result<(), String> {
    if !has_text_properties(el) {
        return Err("setShapeRunStyle: element has no text".into());
    }
    if el.text_segments.is_empty() {
        el.text_segments.push(TextSegmentSnap::default());
    }
    let paras = content_runs(&el.text_segments);
    let para = paras
        .get(paragraph_index as usize)
        .ok_or_else(|| format!("setShapeRunStyle paragraph {paragraph_index} missing"))?;
    let seg_index = *para
        .get(run_index as usize)
        .ok_or_else(|| format!("setShapeRunStyle run {run_index} missing"))?;
    {
        let seg = &mut el.text_segments[seg_index];
        if let Some(bold) = patch.bold {
            seg.bold = bold;
            seg.not_bold = !bold;
        }
        if let Some(italic) = patch.italic {
            seg.italic = italic;
            seg.not_italic = !italic;
        }
        if let Some(underline) = patch.underline {
            seg.underline = underline;
            // The button draws a single line: a style the run had before does not come back with it.
            seg.ext.underline_style = None;
        }
        if let Some(strike) = patch.strike {
            seg.strike = strike;
        }
        if let Some(font_size) = patch.font_size {
            seg.font_size = Some(font_size);
        }
        if let Some(color) = patch.color {
            seg.color = Some(color.to_owned());
        }
    }
    if let Some(underline) = patch.underline {
        el.text_style
            .get_or_insert_with(TextStyleSnap::default)
            .underline = Some(underline);
    }
    if let Some(strike) = patch.strike {
        el.text_style
            .get_or_insert_with(TextStyleSnap::default)
            .strike = Some(strike);
    }
    // `reconcileDecorationFlags`: the body flag is true only when every content run is on.
    if let Some(bold) = patch.bold {
        reconcile_body_flag(el, true, seg_index, bold);
    }
    if let Some(italic) = patch.italic {
        reconcile_body_flag(el, false, seg_index, italic);
    }
    Ok(())
}

pub(crate) fn is_content_segment(seg: &TextSegmentSnap) -> bool {
    !seg.is_paragraph_break && seg.text != "\n" && !seg.text.is_empty() && !is_bullet_marker(seg)
}

/// Body decoration follows the runs. A flag we just cleared stays off; other
/// runs that were only inheriting a previously-on body flag are written on.
fn reconcile_body_flag(el: &mut EditableElement, bold: bool, touched: usize, written: bool) {
    let body = el
        .text_style
        .as_ref()
        .map(|s| if bold { s.bold } else { s.italic })
        .unwrap_or(false);
    let content: Vec<usize> = el
        .text_segments
        .iter()
        .enumerate()
        .filter(|(_, seg)| is_content_segment(seg))
        .map(|(i, _)| i)
        .collect();
    if content.is_empty() {
        return;
    }
    let all_on = content.iter().all(|&i| {
        let seg = &el.text_segments[i];
        if bold {
            seg.bold
        } else {
            seg.italic
        }
    });
    let style = el.text_style.get_or_insert_with(TextStyleSnap::default);
    if all_on {
        if bold {
            style.bold = true;
        } else {
            style.italic = true;
        }
        return;
    }
    if !body {
        return;
    }
    if bold {
        style.bold = false;
    } else {
        style.italic = false;
    }
    for i in content {
        if i == touched && !written {
            continue;
        }
        let seg = &mut el.text_segments[i];
        let on = if bold { seg.bold } else { seg.italic };
        if !on {
            if bold {
                seg.bold = true;
                seg.not_bold = false;
            } else {
                seg.italic = true;
                seg.not_italic = false;
            }
        }
    }
}

pub fn set_paragraph_align(
    el: &mut EditableElement,
    paragraph_index: u32,
    align: &str,
) -> Result<(), String> {
    if !matches!(
        align,
        "left" | "center" | "right" | "justify" | "justLow" | "dist" | "thaiDist"
    ) {
        return Err(format!("setShapeParagraphAlign align {align}"));
    }
    if !has_text_properties(el) {
        return Err("setShapeParagraphAlign: element has no text".into());
    }
    if el.text_segments.is_empty() {
        el.text_segments.push(TextSegmentSnap::default());
    }
    let paras = content_runs(&el.text_segments);
    let para = paras
        .get(paragraph_index as usize)
        .ok_or_else(|| format!("setShapeParagraphAlign paragraph {paragraph_index} missing"))?;
    let seg_index = *para
        .first()
        .ok_or_else(|| format!("setShapeParagraphAlign paragraph {paragraph_index} missing"))?;
    el.text_segments[seg_index].align = Some(align.to_owned());
    Ok(())
}

/// One text box setting of `a:bodyPr` (#1423).
#[derive(Debug, Clone, PartialEq)]
pub enum TextBodyChange {
    /// Align Text: `t`, `ctr` or `b`.
    Anchor(String),
    /// Text Direction: `horz`, `vert`, `vert270` or `wordArtVert` (and the East Asian `eaVert`, `mongolianVert`,
    /// `wordArtVertRtl`).
    Direction(String),
    /// Wrap text in shape.
    Wrap(bool),
    /// Internal margins in EMU (left, top, right, bottom); `None` keeps that side.
    Margins([Option<i64>; 4]),
    /// Columns (Home > Paragraph > Columns): how many (1 to 16) and the gap between them in EMU (`None` keeps it).
    Columns(u32, Option<i64>),
    /// AutoFit as `setShapeAutofit` names it: `none` (Do not Autofit), `normal` (Shrink text on overflow) or `shrink`
    /// (Resize shape to fit text).
    AutoFit(String),
}

/// The largest gap between text columns accepted, 4 inches.
pub const MAX_COLUMN_GAP_EMU: i64 = 4 * 914_400;

/// The largest internal margin accepted, 4 inches (PowerPoint caps each margin far below a slide's size).
pub const MAX_TEXT_MARGIN_EMU: i64 = 4 * 914_400;

impl TextBodyChange {
    pub(crate) fn check(&self) -> Result<(), String> {
        match self {
            Self::Anchor(a) if !matches!(a.as_str(), "t" | "ctr" | "b") => {
                Err(format!("align text must be top, middle or bottom, not {a}"))
            }
            Self::Direction(v)
                if !matches!(
                    v.as_str(),
                    "horz"
                        | "vert"
                        | "vert270"
                        | "wordArtVert"
                        | "eaVert"
                        | "mongolianVert"
                        | "wordArtVertRtl"
                ) =>
            {
                Err(format!(
                    "text direction must be horizontal, rotate-90, rotate-270 or stacked, not {v}"
                ))
            }
            Self::Margins(m)
                if m.iter()
                    .flatten()
                    .any(|v| !(0..=MAX_TEXT_MARGIN_EMU).contains(v)) =>
            {
                Err("text margins must be between 0 and 4 inches".to_owned())
            }
            Self::Columns(n, _) if !(1..=16).contains(n) => {
                Err(format!("columns must be 1 to 16, not {n}"))
            }
            Self::Columns(_, Some(gap)) if !(0..=MAX_COLUMN_GAP_EMU).contains(gap) => {
                Err("the space between columns must be between 0 and 4 inches".to_owned())
            }
            Self::AutoFit(mode) if !matches!(mode.as_str(), "none" | "normal" | "shrink") => Err(
                format!("autofit must be none, shrink-text or resize-shape, not {mode}"),
            ),
            _ => Ok(()),
        }
    }

    fn apply(&self, el: &mut EditableElement) -> Result<(), String> {
        match self {
            Self::Anchor(a) => el.body.anchor = Some(a.clone()),
            Self::Direction(v) => el.body.vert = Some(v.clone()),
            Self::Wrap(on) => el.body.wrap = Some(*on),
            Self::Margins([l, t, r, b]) => {
                let body = &mut el.body;
                for (side, value) in [
                    (&mut body.inset_left, l),
                    (&mut body.inset_top, t),
                    (&mut body.inset_right, r),
                    (&mut body.inset_bottom, b),
                ] {
                    if let Some(v) = value {
                        *side = Some(*v);
                    }
                }
            }
            Self::Columns(n, gap) => {
                // One column states nothing, as PowerPoint writes it; the gap stays for the next time columns go back on.
                el.body.columns = (*n > 1).then_some(*n);
                if let Some(gap) = gap {
                    el.body.column_gap = (*gap > 0).then_some(*gap);
                }
            }
            Self::AutoFit(mode) => set_autofit(el, mode, None)?,
        }
        Ok(())
    }
}

/// `autoFitModePatch`: `autoFit` is true for every mode except `none`.
/// `fit_scale` is how far `normal` shrinks the text (see [`TextStyleSnap::fit_scale`]).
pub fn set_autofit(
    el: &mut EditableElement,
    mode: &str,
    fit_scale: Option<(u32, u32)>,
) -> Result<(), String> {
    if !matches!(mode, "none" | "normal" | "shrink") {
        return Err(format!("setShapeAutofit mode {mode}"));
    }
    let style = el.text_style.get_or_insert_with(TextStyleSnap::default);
    style.auto_fit_mode = Some(mode.to_owned());
    style.auto_fit = Some(mode != "none");
    style.fit_scale = fit_scale.filter(|_| mode == "normal");
    Ok(())
}

fn change(kind: ChangeKind, label: &str) -> ChangeSet {
    ChangeSet::new(kind, label)
}

pub fn register_text_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("setShapeRunStyle", "setShapeRunStyle").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let paragraph = arg_u32(args, "paragraphIndex")?;
            let run = arg_u32(args, "runIndex")?;
            let color = args
                .get("color")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            h.set_run_style(
                slide,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                paragraph,
                run,
                &RunStylePatch {
                    bold: arg_bool_opt(args, "bold"),
                    italic: arg_bool_opt(args, "italic"),
                    underline: arg_bool_opt(args, "underline"),
                    strike: arg_bool_opt(args, "strike"),
                    font_size: arg_f64_opt(args, "fontSize"),
                    color: color.as_deref(),
                },
            )
            .map_err(map_err)?;
            Ok(change(ChangeKind::Format, "setShapeRunStyle"))
        }),
    );
    registry.register(
        Command::stub("setShapeParagraphAlign", "setShapeParagraphAlign").with_runner(
            |host, args| {
                let h = host_mut(host)?;
                let slide = arg_u32(args, "slideIndex")?;
                let paragraph = arg_u32(args, "paragraphIndex")?;
                let align = arg_str(args, "align")?.to_owned();
                h.set_paragraph_align(
                    slide,
                    arg_id(args),
                    arg_u32_opt(args, "elementIndex"),
                    paragraph,
                    &align,
                )
                .map_err(map_err)?;
                Ok(change(ChangeKind::Format, "setShapeParagraphAlign"))
            },
        ),
    );
    registry.register(
        Command::stub("setShapeBullets", "setShapeBullets").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let kind = arg_str(args, "kind")?.to_owned();
            h.set_bullets(
                slide,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                &kind,
                arg_u32_opt(args, "startParagraph"),
                arg_u32_opt(args, "endParagraph"),
            )
            .map_err(map_err)?;
            Ok(change(ChangeKind::Format, "setShapeBullets"))
        }),
    );
    registry.register(
        Command::stub("setShapeParagraphIndent", "setShapeParagraphIndent").with_runner(
            |host, args| {
                let h = host_mut(host)?;
                let slide = arg_u32(args, "slideIndex")?;
                let delta = args.get("delta").and_then(|v| v.as_i64()).ok_or_else(|| {
                    nitro_xml_opc::edit::EditError::Other {
                        message: "setShapeParagraphIndent missing delta".into(),
                    }
                })?;
                h.adjust_indent(
                    slide,
                    arg_id(args),
                    arg_u32_opt(args, "elementIndex"),
                    delta,
                )
                .map_err(map_err)?;
                Ok(change(ChangeKind::Format, "setShapeParagraphIndent"))
            },
        ),
    );
    registry.register(
        Command::stub("setShapeParagraphLevel", "setShapeParagraphLevel").with_runner(
            |host, args| {
                let h = host_mut(host)?;
                let slide = arg_u32(args, "slideIndex")?;
                let delta = args
                    .get("delta")
                    .and_then(|v| v.as_i64())
                    .filter(|d| *d == 1 || *d == -1)
                    .ok_or_else(|| nitro_xml_opc::edit::EditError::Other {
                        message: "setShapeParagraphLevel needs `delta` of 1 or -1".into(),
                    })?;
                h.adjust_level(
                    slide,
                    arg_id(args),
                    arg_u32_opt(args, "elementIndex"),
                    arg_u32_opt(args, "fromParagraph"),
                    arg_u32_opt(args, "toParagraph"),
                    delta as i32,
                )
                .map_err(map_err)?;
                Ok(change(ChangeKind::Format, "setShapeParagraphLevel"))
            },
        ),
    );
    registry.register(
        Command::stub("setShapeLineSpacing", "setShapeLineSpacing").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            // With `spacingPct` the value is set (on `paragraphIndex`, or `fromParagraph..=toParagraph`, else every paragraph); without it the
            // embedded toolbar's button cycles the first paragraph.
            match args.get("spacingPct") {
                None => h
                    .cycle_line_spacing(slide, arg_id(args), arg_u32_opt(args, "elementIndex"))
                    .map_err(map_err)?,
                Some(v) => {
                    let pct = v
                        .as_i64()
                        .and_then(|n| i32::try_from(n).ok())
                        .filter(|n| *n > 0)
                        .ok_or_else(|| {
                            map_err(
                                "setShapeLineSpacing spacingPct must be a positive whole number"
                                    .to_owned(),
                            )
                        })?;
                    let number = |key: &str| match args.get(key) {
                        None | Some(serde_json::Value::Null) => Ok(None),
                        Some(p) => p
                            .as_u64()
                            .and_then(|n| u32::try_from(n).ok())
                            .map(Some)
                            .ok_or_else(|| {
                                map_err(format!(
                                    "setShapeLineSpacing {key} must be a paragraph number"
                                ))
                            }),
                    };
                    // One paragraph (`paragraphIndex`) or the paragraphs `fromParagraph..=toParagraph`.
                    let (from, to) = match number("paragraphIndex")? {
                        Some(p) => (Some(p), Some(p)),
                        None => (number("fromParagraph")?, number("toParagraph")?),
                    };
                    h.set_line_spacing(
                        slide,
                        arg_id(args),
                        arg_u32_opt(args, "elementIndex"),
                        pct,
                        from,
                        to,
                    )
                    .map_err(map_err)?;
                }
            }
            Ok(change(ChangeKind::Format, "setShapeLineSpacing"))
        }),
    );
    registry.register(
        Command::stub("setShapeAutofit", "setShapeAutofit").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let mode = arg_str(args, "mode")?.to_owned();
            h.set_autofit(
                slide,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                &mode,
                arg_u32_opt(args, "fontScale")
                    .map(|scale| (scale, arg_u32_opt(args, "lnSpcReduction").unwrap_or(0))),
            )
            .map_err(map_err)?;
            Ok(change(ChangeKind::Format, "setShapeAutofit"))
        }),
    );
}

/// Half-inch paragraph indent (`a:pPr/@marL`). 914400 EMU = 1 inch.
pub const INDENT_STEP_EMU: i64 = 457_200;

/// `a:rPr/@baseline` hundredths of a percent. DrawingML superscript is +30%, subscript −25%.
pub const BASELINE_SUPERSCRIPT: i32 = 30_000;
pub const BASELINE_SUBSCRIPT: i32 = -25_000;

/// `a:lnSpc/a:spcPct/@val` for 100%, 150% and 200%.
pub const LINE_SINGLE_PCT: i32 = 100_000;
pub const LINE_ONE_HALF_PCT: i32 = 150_000;
pub const LINE_DOUBLE_PCT: i32 = 200_000;

fn first_paragraph_segment(el: &EditableElement) -> Result<usize, String> {
    if !has_text_properties(el) {
        return Err("element has no text".into());
    }
    if el.text_segments.is_empty() {
        return Err("element has no text segments".into());
    }
    let paras = content_runs(&el.text_segments);
    paras
        .first()
        .and_then(|p| p.first().copied())
        .ok_or_else(|| "paragraph 0 missing".into())
}

/// Add `delta` EMUs to the first paragraph's `marL`. Returns whether the value changed.
pub fn adjust_paragraph_indent(el: &mut EditableElement, delta: i64) -> Result<bool, String> {
    if el.text_segments.is_empty() && has_text_properties(el) {
        el.text_segments.push(TextSegmentSnap::default());
    }
    let idx = first_paragraph_segment(el)?;
    let current = el.text_segments[idx].indent_left_emu.unwrap_or(0);
    let next = if delta < 0 {
        current.saturating_sub(delta.unsigned_abs() as i64).max(0)
    } else {
        current.saturating_add(delta)
    };
    if next == current {
        return Ok(false);
    }
    el.text_segments[idx].indent_left_emu = if next == 0 { Some(0) } else { Some(next) };
    Ok(true)
}

fn is_para_separator(seg: &TextSegmentSnap) -> bool {
    seg.is_paragraph_break || (seg.text == "\n" && !seg.is_line_break)
}

/// Where each paragraph's segments start and end (`start..end`, the separator excluded), in paragraph order.
pub(crate) fn paragraph_ranges(segs: &[TextSegmentSnap]) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, seg) in segs.iter().enumerate() {
        if is_para_separator(seg) {
            out.push(start..i);
            start = i + 1;
        }
    }
    out.push(start..segs.len());
    out
}

/// How many paragraphs the shape's text has.
pub fn paragraph_count(el: &EditableElement) -> usize {
    paragraph_ranges(&el.text_segments).len()
}

/// The list level of paragraph `para` (0 when it names none).
pub fn paragraph_level(el: &EditableElement, para: usize) -> u8 {
    paragraph_ranges(&el.text_segments)
        .get(para)
        .and_then(|r| el.text_segments[r.clone()].first())
        .and_then(|s| s.level)
        .unwrap_or(0)
}

/// The paragraphs `from..=to` (all of them when none is named) and the level each would take after `delta` steps
/// (clamped to 0..=8), only for those whose level changes.
pub fn plan_level_change(
    el: &EditableElement,
    from: Option<u32>,
    to: Option<u32>,
    delta: i32,
) -> Result<Vec<(usize, u8)>, String> {
    let count = paragraph_count(el);
    let (from, to) = match (from, to) {
        (Some(f), Some(t)) => (f as usize, t as usize),
        (None, None) => (0, count - 1),
        _ => return Err("fromParagraph and toParagraph go together".into()),
    };
    if from > to || to >= count {
        return Err(format!(
            "paragraphs {from}..={to} are outside the shape's {count} paragraph(s)"
        ));
    }
    if !has_text_properties(el) {
        return Err("element has no text".into());
    }
    Ok((from..=to)
        .filter_map(|p| {
            let cur = paragraph_level(el, p);
            let next = (i32::from(cur) + delta).clamp(0, i32::from(MAX_LEVEL)) as u8;
            (next != cur).then_some((p, next))
        })
        .collect())
}

/// Give paragraph `para` list level `level`. Its own indent no longer applies: the level's list style sets it.
pub fn set_paragraph_level(el: &mut EditableElement, para: usize, level: u8) -> Result<(), String> {
    let ranges = paragraph_ranges(&el.text_segments);
    let range = ranges
        .get(para)
        .ok_or_else(|| format!("paragraph {para} does not exist"))?
        .clone();
    if range.is_empty() {
        // An empty paragraph has no segment to carry the level yet.
        el.text_segments
            .insert(range.start, TextSegmentSnap::default());
    }
    let own = !indents_from_layout(el);
    let seg = &mut el.text_segments[range.start];
    let by = i64::from(level) - i64::from(seg.level.unwrap_or(0));
    seg.level = Some(level);
    // A margin with a hanging indent of its own moves with the level, as in PowerPoint: dropped, the marker would hang
    // out of the text box. Any other margin gives way to the level's.
    let hangs = own && seg.para_space.first_line.is_some_and(|f| f < 0);
    seg.indent_left_emu = seg
        .indent_left_emu
        .filter(|_| hangs)
        .map(|left| (left + by * LEVEL_INDENT).max(0));
    Ok(())
}

pub fn current_indent_emu(el: &EditableElement) -> i64 {
    first_paragraph_segment(el)
        .ok()
        .and_then(|idx| el.text_segments[idx].indent_left_emu)
        .unwrap_or(0)
}

/// Cycle line spacing 1.5 → double → single so a click always changes `a:lnSpc`.
pub fn cycle_paragraph_spacing(el: &mut EditableElement) -> Result<(), String> {
    if el.text_segments.is_empty() && has_text_properties(el) {
        el.text_segments.push(TextSegmentSnap::default());
    }
    let idx = first_paragraph_segment(el)?;
    let next = match el.text_segments[idx].line_spacing_pct {
        Some(LINE_ONE_HALF_PCT) => LINE_DOUBLE_PCT,
        Some(LINE_DOUBLE_PCT) => LINE_SINGLE_PCT,
        _ => LINE_ONE_HALF_PCT,
    };
    el.text_segments[idx].line_spacing_pct = Some(next);
    Ok(())
}

/// The segment that carries a paragraph's `a:pPr` values: its first one that is not a soft line break.
fn paragraph_carrier(segments: &[TextSegmentSnap], para: &[usize]) -> Option<usize> {
    para.iter().copied().find(|&i| !segments[i].is_line_break)
}

/// Each paragraph's spacing and first-line indent (#1426) as the model holds it, one entry per paragraph.
pub fn paragraph_spaces(segments: &[TextSegmentSnap]) -> Vec<crate::edit::shapes::ParaSpace> {
    content_runs(segments)
        .iter()
        .map(|para| {
            paragraph_carrier(segments, para)
                .map(|i| segments[i].para_space)
                .unwrap_or_default()
        })
        .collect()
}

/// What the Paragraph dialog opens with (#1426): each setting the paragraphs agree on and author themselves; `None`
/// where they differ or inherit (the box stays blank and the setting is left as it is). Points, except
/// `line_multiple`, a multiple of single spacing.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ParagraphShown {
    pub before_pt: Option<f64>,
    pub after_pt: Option<f64>,
    pub line_exact_pt: Option<f64>,
    pub line_multiple: Option<f64>,
    pub indent_pt: Option<f64>,
    pub first_line_pt: Option<f64>,
}

impl ParagraphShown {
    /// Keep only what `other` agrees on (for several selected shapes).
    pub fn agree(self, other: Self) -> Self {
        let same = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(a), Some(b)) if (a - b).abs() < 1e-9 => Some(a),
            _ => None,
        };
        Self {
            before_pt: same(self.before_pt, other.before_pt),
            after_pt: same(self.after_pt, other.after_pt),
            line_exact_pt: same(self.line_exact_pt, other.line_exact_pt),
            line_multiple: same(self.line_multiple, other.line_multiple),
            indent_pt: same(self.indent_pt, other.indent_pt),
            first_line_pt: same(self.first_line_pt, other.first_line_pt),
        }
    }
}

/// The Paragraph dialog's starting values for `el`: paragraphs `from..=to` when `paragraphs` is given (the ones the
/// caret or selection touches), else every paragraph. `None` when the range is not in the text.
pub fn shared_paragraph(
    el: &EditableElement,
    paragraphs: Option<(u32, u32)>,
) -> Option<ParagraphShown> {
    let segments = &el.text_segments;
    let runs = content_runs(segments);
    let (lo, hi) = match paragraphs {
        Some((from, to)) => (from as usize, to as usize),
        None => (0, runs.len().checked_sub(1)?),
    };
    let carriers: Vec<Option<&TextSegmentSnap>> = runs
        .get(lo..=hi)?
        .iter()
        .map(|para| paragraph_carrier(segments, para).map(|i| &segments[i]))
        .collect();
    let agreed = |f: &dyn Fn(&TextSegmentSnap) -> Option<f64>| {
        let first = f(carriers.first()?.as_ref()?)?;
        carriers
            .iter()
            .all(|c| c.and_then(f).is_some_and(|v| (v - first).abs() < 1e-9))
            .then_some(first)
    };
    let pt = |v: i32| f64::from(v) / 100.0;
    let emu_pt = |v: i64| v as f64 / 12_700.0;
    Some(ParagraphShown {
        before_pt: agreed(&|s| s.para_space.before.map(pt)),
        after_pt: agreed(&|s| s.para_space.after.map(pt)),
        line_exact_pt: agreed(&|s| s.para_space.line_exact.map(pt)),
        line_multiple: agreed(&|s| {
            s.line_spacing_pct
                .map(|v| f64::from(v) / f64::from(LINE_SINGLE_PCT))
        }),
        indent_pt: agreed(&|s| s.indent_left_emu.map(emu_pt)),
        first_line_pt: agreed(&|s| s.para_space.first_line.map(emu_pt)),
    })
}

/// The Paragraph dialog (#1426): what to change; `None` leaves that setting as it is.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ParagraphChange {
    /// Spacing before and after, in points.
    pub before_pt: Option<f64>,
    pub after_pt: Option<f64>,
    /// Exactly this line spacing, in points.
    pub line_exact_pt: Option<f64>,
    /// A multiple of single spacing (1.0 to 9.99).
    pub line_multiple: Option<f64>,
    /// Indentation before text (`marL`), in points.
    pub indent_pt: Option<f64>,
    /// First line (`indent`), in points: positive indents it, negative hangs it.
    pub first_line_pt: Option<f64>,
}

/// Highest spacing PowerPoint's Paragraph dialog takes, in points.
pub const MAX_PARAGRAPH_SPACING_PT: f64 = 1584.0;

impl ParagraphChange {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Refuse a value PowerPoint's dialog would not take, before anything changes.
    pub fn check(&self) -> Result<(), String> {
        if self.is_empty() {
            return Err("nothing to change: give spaceBefore, spaceAfter, lineExact, lineMultiple, indentBefore or firstLine".into());
        }
        if self.line_exact_pt.is_some() && self.line_multiple.is_some() {
            return Err("line spacing is either exact points or a multiple, not both".into());
        }
        let within = |v: Option<f64>, lo: f64, hi: f64, what: &str| match v {
            Some(v) if !(v.is_finite() && (lo..=hi).contains(&v)) => {
                Err(format!("{what} is {lo} to {hi}, not {v}"))
            }
            _ => Ok(()),
        };
        within(
            self.before_pt,
            0.0,
            MAX_PARAGRAPH_SPACING_PT,
            "spacing before (pt)",
        )?;
        within(
            self.after_pt,
            0.0,
            MAX_PARAGRAPH_SPACING_PT,
            "spacing after (pt)",
        )?;
        within(
            self.line_exact_pt,
            0.0,
            MAX_PARAGRAPH_SPACING_PT,
            "exact line spacing (pt)",
        )?;
        within(self.line_multiple, 0.0, 9.99, "line spacing multiple")?;
        within(self.indent_pt, 0.0, 4032.0, "indentation before text (pt)")?;
        within(
            self.first_line_pt,
            -4032.0,
            4032.0,
            "first line indent (pt)",
        )?;
        if let (Some(indent), Some(first)) = (self.indent_pt, self.first_line_pt) {
            if indent + first < 0.0 {
                return Err(format!(
                    "a hanging indent of {} pt needs at least that much indentation before text, not {indent} pt",
                    -first
                ));
            }
        }
        Ok(())
    }
}

/// Apply `change` to paragraphs `from..=to` (every paragraph when none is named).
pub fn set_paragraph_settings(
    el: &mut EditableElement,
    change: &ParagraphChange,
    from: Option<u32>,
    to: Option<u32>,
) -> Result<(), String> {
    change.check()?;
    if !has_text_properties(el) {
        return Err("element has no text".into());
    }
    if el.text_segments.is_empty() {
        el.text_segments.push(TextSegmentSnap::default());
    }
    let count = content_runs(&el.text_segments).len();
    let (lo, hi) = match (from, to) {
        (None, None) => (0, count - 1),
        (Some(from), Some(to)) => (from as usize, to as usize),
        _ => return Err("fromParagraph and toParagraph go together".into()),
    };
    if lo > hi || hi >= count {
        return Err(format!(
            "paragraphs {lo}..={hi} are outside the text's {count} paragraph(s)"
        ));
    }
    let hundredths = |pt: f64| (pt * 100.0).round() as i32;
    let emu = |pt: f64| (pt * 12_700.0).round() as i64;
    for index in (lo..=hi).rev() {
        let paras = content_runs(&el.text_segments);
        let i = match paragraph_carrier(&el.text_segments, &paras[index]) {
            Some(i) => i,
            None => {
                let at = paras[index]
                    .first()
                    .copied()
                    .unwrap_or_else(|| paragraph_start(&el.text_segments, index));
                el.text_segments.insert(at, TextSegmentSnap::default());
                at
            }
        };
        let seg = &mut el.text_segments[i];
        if let Some(pt) = change.before_pt {
            seg.para_space.before = Some(hundredths(pt));
        }
        if let Some(pt) = change.after_pt {
            seg.para_space.after = Some(hundredths(pt));
        }
        if let Some(pt) = change.line_exact_pt {
            seg.para_space.line_exact = Some(hundredths(pt));
            seg.line_spacing_pct = None;
        }
        if let Some(m) = change.line_multiple {
            seg.line_spacing_pct = Some((m * f64::from(LINE_SINGLE_PCT)).round() as i32);
            seg.para_space.line_exact = None;
        }
        if let Some(pt) = change.indent_pt {
            // `Some(0)` clears a direct indent (see `indent_left_emu`).
            seg.indent_left_emu = Some(emu(pt));
        }
        if let Some(pt) = change.first_line_pt {
            seg.para_space.first_line = Some(emu(pt));
        }
    }
    Ok(())
}

/// Each paragraph's `a:lnSpc/a:spcPct/@val` as the model holds it, one entry per paragraph.
pub fn paragraph_line_spacings(segments: &[TextSegmentSnap]) -> Vec<Option<i32>> {
    content_runs(segments)
        .iter()
        .map(|para| paragraph_carrier(segments, para).and_then(|i| segments[i].line_spacing_pct))
        .collect()
}

/// The line spacing the text agrees on, as a multiple of single spacing: paragraphs `from..=to` when `paragraphs` is
/// given (the ones the caret or selection touches), else every paragraph. `None` when a paragraph has no authored value
/// (it inherits), they differ, or the range is not in the text.
pub fn shared_line_spacing(el: &EditableElement, paragraphs: Option<(u32, u32)>) -> Option<f64> {
    let all = paragraph_line_spacings(&el.text_segments);
    let mine: Vec<Option<i32>> = match paragraphs {
        Some((from, to)) => all.get(from as usize..=to as usize)?.to_vec(),
        None => all,
    };
    let first = (*mine.first()?)?;
    mine.iter()
        .all(|v| *v == Some(first))
        .then(|| f64::from(first) / f64::from(LINE_SINGLE_PCT))
}

/// Set `a:lnSpc/a:spcPct` (`pct`, 100000 = single) on paragraphs `from..=to`, or on every paragraph when none is named.
/// Refuses a range the text does not have.
pub fn set_paragraph_spacing(
    el: &mut EditableElement,
    pct: i32,
    from: Option<u32>,
    to: Option<u32>,
) -> Result<(), String> {
    if !has_text_properties(el) {
        return Err("element has no text".into());
    }
    if el.text_segments.is_empty() {
        el.text_segments.push(TextSegmentSnap::default());
    }
    let count = content_runs(&el.text_segments).len();
    let (lo, hi) = match (from, to) {
        (None, None) => (0, count - 1),
        (Some(from), Some(to)) => (from as usize, to as usize),
        _ => return Err("fromParagraph and toParagraph go together".into()),
    };
    if lo > hi || hi >= count {
        return Err(format!(
            "paragraphs {lo}..={hi} are outside the text's {count} paragraph(s)"
        ));
    }
    // Back to front, so a carrier inserted for a paragraph without one leaves the earlier ones where they are.
    for index in (lo..=hi).rev() {
        let paras = content_runs(&el.text_segments);
        match paragraph_carrier(&el.text_segments, &paras[index]) {
            Some(i) => {
                el.text_segments[i].line_spacing_pct = Some(pct);
                el.text_segments[i].para_space.line_exact = None;
            }
            None => {
                // A paragraph with no segment to hold the value (only soft line breaks, or none): add an empty one
                // at its start, which is right after the previous paragraph's break.
                let at = paras[index]
                    .first()
                    .copied()
                    .unwrap_or_else(|| paragraph_start(&el.text_segments, index));
                el.text_segments.insert(
                    at,
                    TextSegmentSnap {
                        line_spacing_pct: Some(pct),
                        ..TextSegmentSnap::default()
                    },
                );
            }
        }
    }
    Ok(())
}

/// Index in `segments` where paragraph `index` starts: after the `index`-th paragraph break.
fn paragraph_start(segments: &[TextSegmentSnap], index: usize) -> usize {
    if index == 0 {
        return 0;
    }
    segments
        .iter()
        .enumerate()
        .filter(|(_, s)| is_paragraph_separator(s))
        .nth(index - 1)
        .map_or(segments.len(), |(i, _)| i + 1)
}

impl PptxHost {
    /// The Paragraph dialog (#1426) on paragraphs `from..=to` of each shape in `ids` (every paragraph when none is
    /// named). Refused whole, before anything changes, when a shape is missing or has no text.
    pub fn set_paragraph_settings(
        &mut self,
        slide_index: u32,
        ids: &[String],
        change: &ParagraphChange,
        from: Option<u32>,
        to: Option<u32>,
    ) -> Result<(), String> {
        change.check()?;
        {
            let slide = self.slide_mut(slide_index)?;
            for id in ids {
                let idx = Self::resolve_index(slide, Some(id), None)?;
                set_paragraph_settings(&mut slide.elements[idx], change, from, to)?;
            }
        }
        self.touch(slide_index)
    }

    /// `setShapeLineSpacing` with a value: set it on paragraphs `from..=to`, or on all of them.
    pub fn set_line_spacing(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        pct: i32,
        from: Option<u32>,
        to: Option<u32>,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            set_paragraph_spacing(&mut slide.elements[idx], pct, from, to)?;
        }
        self.touch(slide_index)
    }

    pub fn set_run_style(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        paragraph_index: u32,
        run_index: u32,
        patch: &RunStylePatch<'_>,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            set_run_style(&mut slide.elements[idx], paragraph_index, run_index, patch)?;
        }
        self.touch(slide_index)
    }

    pub fn set_paragraph_align(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        paragraph_index: u32,
        align: &str,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            set_paragraph_align(&mut slide.elements[idx], paragraph_index, align)?;
        }
        self.touch(slide_index)
    }

    pub fn set_bullets(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        kind: &str,
        start: Option<u32>,
        end: Option<u32>,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            set_element_bullets(&mut slide.elements[idx], kind, start, end)?;
        }
        self.touch(slide_index)
    }

    /// The Bullets / Numbering galleries (#1425) on paragraphs `start..=end` of a shape (all when none is named).
    pub fn set_list_style(
        &mut self,
        slide_index: u32,
        element_id: &str,
        style: &ListStyle,
        start: Option<u32>,
        end: Option<u32>,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, Some(element_id), None)?;
            set_element_list_style(&mut slide.elements[idx], style, start, end)?;
        }
        self.touch(slide_index)
    }

    /// The Bullets and Numbering dialog's Size and Color (see [`set_element_list_look`]).
    pub fn set_list_look(
        &mut self,
        slide_index: u32,
        element_id: &str,
        size_pct: Option<u32>,
        color: Option<&str>,
        start: Option<u32>,
        end: Option<u32>,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, Some(element_id), None)?;
            set_element_list_look(&mut slide.elements[idx], size_pct, color, start, end)?;
        }
        self.touch(slide_index)
    }

    /// Demote (`delta` 1) or promote (-1) the paragraphs `from..=to` of a shape (all of them when none is named).
    /// Returns whether any paragraph's level changed; one that is already at 0 or 8 stays.
    pub fn adjust_level(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        from: Option<u32>,
        to: Option<u32>,
        delta: i32,
    ) -> Result<bool, String> {
        let changed = {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            let el = &mut slide.elements[idx];
            let plan = plan_level_change(el, from, to, delta)?;
            for (para, level) in &plan {
                set_paragraph_level(el, *para, *level)?;
            }
            !plan.is_empty()
        };
        if changed {
            self.touch(slide_index)?;
        }
        Ok(changed)
    }

    pub fn adjust_indent(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        delta: i64,
    ) -> Result<bool, String> {
        let changed = {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            adjust_paragraph_indent(&mut slide.elements[idx], delta)?
        };
        if changed {
            self.touch(slide_index)?;
        }
        Ok(changed)
    }

    pub fn cycle_line_spacing(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            cycle_paragraph_spacing(&mut slide.elements[idx])?;
        }
        self.touch(slide_index)
    }

    /// Apply one text box setting (#1423) to every shape in `ids` on the slide: Align Text, Text Direction, Wrap text
    /// in shape, the margins or AutoFit. Refuses before changing anything when a shape is missing or cannot hold text.
    pub fn set_text_body(
        &mut self,
        slide_index: u32,
        ids: &[String],
        change: &TextBodyChange,
    ) -> Result<(), String> {
        change.check()?;
        {
            let slide = self.slide_mut(slide_index)?;
            let mut at = Vec::with_capacity(ids.len());
            for id in ids {
                let idx = slide
                    .elements
                    .iter()
                    .position(|el| el.id == *id)
                    .ok_or_else(|| format!("element {id} missing"))?;
                if !slide.elements[idx].text_body {
                    return Err(format!(
                        "{}: shape {id} cannot hold text",
                        crate::edit::host::TEXT_BODY_MISSING
                    ));
                }
                at.push(idx);
            }
            for idx in at {
                change.apply(&mut slide.elements[idx])?;
            }
        }
        self.touch(slide_index)
    }

    pub fn set_autofit(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        mode: &str,
        fit_scale: Option<(u32, u32)>,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            set_autofit(&mut slide.elements[idx], mode, fit_scale)?;
        }
        self.touch(slide_index)
    }
}
