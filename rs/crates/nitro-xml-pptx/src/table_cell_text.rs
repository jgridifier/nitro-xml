// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/pptx/core/core/builders/table-cell-runs.ts,
// table-cell-paragraphs.ts, table-cell-text-style-helpers.ts (applyCellTextFormat) and
// src/ui/src/pptx/render/table-cell-paragraphs.ts; changes in PROVENANCE.md.
//! Rich table cell text: runs, paragraph layout and the cell-level text style taken from the first run.

use nitro_xml_opc::xml::{ns, Element};
use serde::{Deserialize, Serialize};

use crate::inheritance::{attr, child_local, children_local};

const PX_PER_POINT: f64 = 96.0 / 72.0;
const EMU_PER_PX: f64 = 9525.0;
pub(crate) const DEFAULT_LINE_HEIGHT: f64 = 1.2;

#[derive(Debug, Clone, Default)]
pub(crate) struct CellRun {
    pub text: String,
    pub is_line_break: bool,
    pub is_paragraph_break: bool,
    /// An `a:fld` (slide number, date): one step for the caret, whatever text it shows.
    pub is_field: bool,
    pub bold: bool,
    /// `b="0"`: not bold, also where the table's style makes the cell bold (a header row).
    pub not_bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub double_strike: bool,
    pub font_size: Option<f64>,
    pub color: Option<String>,
    pub font_family: Option<String>,
    pub baseline: i64,
    pub character_spacing: i64,
    pub language: Option<String>,
}

/// What list a paragraph shows (`a:buChar`, `a:buAutoNum`, or none), its own or the cell's list style's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ListKind {
    #[default]
    None,
    Bullet,
    Numbered,
}

/// A paragraph's list kind and its list level (`a:pPr/@lvl`, 0 to 8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParaList {
    pub kind: ListKind,
    pub level: u8,
}

impl ParaList {
    /// No list and the first level: what a paragraph with no `a:pPr` shows.
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }
}

/// The marker a list paragraph paints before its text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CellMarker {
    pub text: String,
    /// `a:buFont/@typeface` when it names a font (a theme font token does not).
    pub font_family: Option<String>,
    /// `a:buClr` resolved to a CSS colour.
    pub color: Option<String>,
    /// `a:buSzPct` as a percentage of the text size.
    pub size_pct: Option<f64>,
    /// The paragraph's first-line indent in px (negative when the marker hangs).
    pub indent_px: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct CellParagraph {
    pub align: Option<String>,
    pub rtl: Option<bool>,
    pub margin_left: Option<f64>,
    pub indent: Option<f64>,
    pub line_spacing: Option<f64>,
    pub line_spacing_exact_pt: Option<f64>,
    pub space_before: Option<f64>,
    pub space_after: Option<f64>,
    pub end_para_font_size: Option<f64>,
    /// Set when the paragraph is a bulleted or numbered one.
    pub list: Option<ParaList>,
    /// Set when the paragraph has text to put the marker before.
    pub marker: Option<CellMarker>,
}

impl CellParagraph {
    fn is_empty(&self) -> bool {
        *self == CellParagraph::default()
    }
}

/// The text-derived part of upstream `PptxTableCellStyle` (`applyCellTextFormat` + anchor).
#[derive(Debug, Clone, Default)]
pub(crate) struct CellTextStyle {
    pub align: Option<&'static str>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub font_size: Option<f64>,
    pub color: Option<String>,
    pub font_family: Option<String>,
    pub v_align: Option<&'static str>,
    /// `tcMar` as padding in px (left, top, right, bottom), net of half the authored border.
    pub padding: [Option<f64>; 4],
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CellRich {
    pub runs: Option<Vec<CellRun>>,
    pub paragraphs: Option<Vec<CellParagraph>>,
    pub style: CellTextStyle,
    /// The list each paragraph of the cell shows, one per `a:p`; empty when none shows a list or a level.
    pub lists: Vec<ParaList>,
    /// The marker each empty bulleted paragraph shows while the cell is edited, one per `a:p`; empty when there is none.
    pub edit_markers: Vec<Option<CellEditMarker>>,
}

/// The marker of an empty bulleted paragraph of a cell, and the hanging indent it brings, painted while the cell is edited.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CellEditMarker {
    pub marker: CellMarker,
    pub margin_left: Option<f64>,
    pub indent: Option<f64>,
}

fn int_attr(el: &Element, name: &str) -> Option<i64> {
    attr(el, name).and_then(|v| v.trim().parse::<i64>().ok())
}

fn typeface(r_pr: &Element) -> Option<String> {
    ["latin", "ea", "cs"].iter().find_map(|k| {
        child_local(r_pr, k, ns::A)
            .and_then(|n| attr(n, "typeface"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    })
}

fn size_pt(el: Option<&Element>) -> Option<f64> {
    el.and_then(|e| int_attr(e, "sz"))
        .filter(|s| *s > 0)
        .map(|s| s as f64 / 100.0)
}

fn flag(r_pr: &Element, name: &str) -> bool {
    matches!(attr(r_pr, name), Some("1" | "true"))
}

/// Whether the attribute is there and off, which is not the same as left out.
fn flag_off(r_pr: &Element, name: &str) -> bool {
    matches!(attr(r_pr, name), Some("0" | "false"))
}

fn apply_run_props(run: &mut CellRun, r_pr: &Element, color: &dyn Fn(&Element) -> Option<String>) {
    run.bold = flag(r_pr, "b");
    run.not_bold = flag_off(r_pr, "b");
    run.italic = flag(r_pr, "i");
    run.underline = attr(r_pr, "u").is_some_and(|u| u != "none");
    let strike = attr(r_pr, "strike");
    run.strikethrough = strike.is_some_and(|s| !s.is_empty() && s != "noStrike");
    run.double_strike = strike.is_some_and(|s| s.eq_ignore_ascii_case("dblStrike"));
    run.font_size = size_pt(Some(r_pr));
    if let Some(fill) = child_local(r_pr, "solidFill", ns::A) {
        run.color = color(fill);
    }
    run.font_family = typeface(r_pr);
    run.baseline = int_attr(r_pr, "baseline").unwrap_or(0);
    run.character_spacing = int_attr(r_pr, "spc").unwrap_or(0);
}

fn lang(r_pr: Option<&Element>) -> Option<String> {
    r_pr.and_then(|r| attr(r, "lang"))
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
}

/// Document-ordered `a:r` / `a:br` / `a:fld` children of a paragraph.
fn content_entries(p: &Element) -> Vec<&Element> {
    p.children
        .iter()
        .filter_map(|n| match n {
            nitro_xml_opc::xml::Node::Element(e)
                if matches!(e.local.as_str(), "r" | "br" | "fld")
                    && e.ns.as_deref() == Some(ns::A) =>
            {
                Some(e)
            }
            _ => None,
        })
        .collect()
}

fn run_text(node: &Element) -> String {
    child_local(node, "t", ns::A)
        .map(|t| t.text_content())
        .unwrap_or_default()
}

fn extract_runs(
    body: &Element,
    color: &dyn Fn(&Element) -> Option<String>,
) -> Option<Vec<CellRun>> {
    let paragraphs = children_local(body, "p", ns::A);
    if paragraphs.is_empty() {
        return None;
    }
    let cell_lang = child_local(body, "lstStyle", ns::A)
        .and_then(|l| child_local(l, "lvl1pPr", ns::A))
        .and_then(|l| child_local(l, "defRPr", ns::A))
        .and_then(|d| lang(Some(d)));
    let mut runs = Vec::new();
    let mut content = 0;
    for (index, p) in paragraphs.iter().enumerate() {
        if index > 0 {
            runs.push(CellRun {
                is_paragraph_break: true,
                ..Default::default()
            });
        }
        for node in content_entries(p) {
            if node.local == "br" {
                runs.push(CellRun {
                    is_line_break: true,
                    ..Default::default()
                });
                content += 1;
                continue;
            }
            let mut run = CellRun {
                text: run_text(node),
                is_field: node.local == "fld",
                ..Default::default()
            };
            let r_pr = child_local(node, "rPr", ns::A);
            if let Some(r_pr) = r_pr {
                apply_run_props(&mut run, r_pr, color);
            }
            run.language = lang(r_pr).or_else(|| cell_lang.clone());
            runs.push(run);
            content += 1;
        }
    }
    (content > 0).then_some(runs)
}

fn spacing_px(node: Option<&Element>, basis_px: Option<f64>) -> Option<f64> {
    let node = node?;
    if let Some(raw) = child_local(node, "spcPts", ns::A).and_then(|n| int_attr(n, "val")) {
        return Some(raw as f64 / 100.0 * PX_PER_POINT);
    }
    let pct = child_local(node, "spcPct", ns::A)
        .and_then(|n| int_attr(n, "val"))
        .map(|v| v as f64 / 100_000.0)?;
    basis_px.filter(|b| *b > 0.0).map(|b| pct * b * 1.2)
}

fn read_paragraph(p: &Element, default_pt: Option<f64>) -> CellParagraph {
    let mut out = CellParagraph::default();
    let first_run = child_local(p, "r", ns::A);
    let is_empty = first_run.is_none()
        && child_local(p, "fld", ns::A).is_none()
        && child_local(p, "br", ns::A).is_none();
    let end_pt = size_pt(child_local(p, "endParaRPr", ns::A));
    if is_empty {
        out.end_para_font_size = end_pt;
    }
    let Some(p_pr) = child_local(p, "pPr", ns::A) else {
        return out;
    };
    out.align = attr(p_pr, "algn").and_then(|a| match a {
        "l" => Some("left".to_string()),
        "ctr" => Some("center".to_string()),
        "r" => Some("right".to_string()),
        "just" | "justify" => Some("justify".to_string()),
        "justLow" | "dist" | "thaiDist" => Some(a.to_string()),
        _ => None,
    });
    out.rtl = match attr(p_pr, "rtl") {
        Some("1") | Some("true") => Some(true),
        Some("0") | Some("false") => Some(false),
        _ => None,
    };
    out.margin_left = int_attr(p_pr, "marL").map(|v| v as f64 / EMU_PER_PX);
    out.indent = int_attr(p_pr, "indent").map(|v| v as f64 / EMU_PER_PX);
    if let Some(ln) = child_local(p_pr, "lnSpc", ns::A) {
        let pct = child_local(ln, "spcPct", ns::A)
            .and_then(|n| int_attr(n, "val"))
            .map(|v| (v as f64 / 100_000.0).clamp(0.1, 5.0));
        let exact = child_local(ln, "spcPts", ns::A)
            .and_then(|n| int_attr(n, "val"))
            .filter(|v| *v > 0)
            .map(|v| v as f64 / 100.0);
        if pct.is_some() {
            out.line_spacing = pct;
        } else {
            out.line_spacing_exact_pt = exact;
        }
    }
    let basis_pt = first_run
        .map(|r| size_pt(child_local(r, "rPr", ns::A)))
        .unwrap_or(end_pt)
        .or(default_pt);
    let basis_px = basis_pt.map(|v| v * PX_PER_POINT);
    out.space_before = spacing_px(child_local(p_pr, "spcBef", ns::A), basis_px);
    out.space_after = spacing_px(child_local(p_pr, "spcAft", ns::A), basis_px);
    out
}

fn text_style(
    cell: &Element,
    body: Option<&Element>,
    color: &dyn Fn(&Element) -> Option<String>,
) -> CellTextStyle {
    let mut style = CellTextStyle::default();
    if let Some(tc_pr) = child_local(cell, "tcPr", ns::A) {
        // `a:tcPr@anchor`: where the text sits between the cell's top and bottom edge (`just` and `dist` have no
        // table-cell counterpart and stay at the top).
        style.v_align = match attr(tc_pr, "anchor") {
            Some("t") => Some("top"),
            Some("ctr") => Some("middle"),
            Some("b") => Some("bottom"),
            _ => None,
        };
        // cellPaddingCss: a margin is measured from the grid line, so half the border comes off.
        let border = |name: &str| {
            child_local(tc_pr, name, ns::A)
                .and_then(|n| int_attr(n, "w"))
                .filter(|w| *w > 0)
                .map(|w| w as f64 / EMU_PER_PX)
        };
        let mar = child_local(tc_pr, "tcMar", ns::A);
        // `a:tcMar` children win; direct `marL`/`marR`/`marT`/`marB` attributes are the fallback.
        let margin = |child: &str, direct: &str, line: &str| {
            let emu = mar
                .and_then(|m| child_local(m, child, ns::A))
                .and_then(|n| int_attr(n, "w"))
                .filter(|w| *w >= 0)
                .or_else(|| int_attr(tc_pr, direct).filter(|w| *w >= 0))?;
            Some((emu as f64 / EMU_PER_PX - border(line).unwrap_or(0.0) / 2.0).max(0.0))
        };
        style.padding = [
            margin("marL", "marL", "lnL"),
            margin("marT", "marT", "lnT"),
            margin("marR", "marR", "lnR"),
            margin("marB", "marB", "lnB"),
        ];
    }
    let Some(first) = body.and_then(|b| children_local(b, "p", ns::A).into_iter().next()) else {
        return style;
    };
    style.align = child_local(first, "pPr", ns::A)
        .and_then(|p| attr(p, "algn"))
        .and_then(|a| match a {
            "ctr" => Some("center"),
            "r" => Some("right"),
            "just" => Some("justify"),
            _ => None,
        });
    let r_pr = child_local(first, "r", ns::A).and_then(|r| child_local(r, "rPr", ns::A));
    match r_pr {
        None => {
            let has_content = body.is_some_and(|b| {
                children_local(b, "p", ns::A).iter().any(|p| {
                    ["r", "fld", "br"]
                        .iter()
                        .any(|t| child_local(p, t, ns::A).is_some())
                })
            });
            if !has_content {
                style.font_size = size_pt(child_local(first, "endParaRPr", ns::A));
            }
        }
        Some(r_pr) => {
            style.bold = flag(r_pr, "b");
            style.italic = flag(r_pr, "i");
            style.underline = attr(r_pr, "u").is_some_and(|u| !u.is_empty() && u != "none");
            style.font_size = attr(r_pr, "sz")
                .and_then(|s| s.parse::<i64>().ok())
                .map(|s| s as f64 / 100.0);
            if let Some(fill) = child_local(r_pr, "solidFill", ns::A) {
                style.color = color(fill);
            }
            style.font_family = typeface(r_pr);
        }
    }
    style
}

/// The cell's style is read off its first run; what the other runs do not have too stays with that run, or a bold first
/// word would make the whole cell bold.
fn shared_only(style: &mut CellTextStyle, runs: &[CellRun]) {
    let all = |has: fn(&CellRun) -> bool| {
        runs.iter()
            .filter(|r| !r.is_line_break && !r.is_paragraph_break)
            .all(has)
    };
    style.bold &= all(|r| r.bold);
    style.italic &= all(|r| r.italic);
    style.underline &= all(|r| r.underline);
    if style.color.is_some() && !all(|r| r.color.is_some()) {
        style.color = None;
    }
    if style.font_family.is_some() && !all(|r| r.font_family.is_some()) {
        style.font_family = None;
    }
}

pub(crate) fn parse_cell_rich(
    cell: &Element,
    default_pt: Option<f64>,
    color: &dyn Fn(&Element) -> Option<String>,
) -> CellRich {
    let body = child_local(cell, "txBody", ns::A);
    let runs = body.and_then(|b| extract_runs(b, color));
    let mut numbering = crate::auto_number::AutoNumberSequence::default();
    let mut read: Vec<CellParagraph> = Vec::new();
    let mut lists: Vec<ParaList> = Vec::new();
    let mut edit_markers: Vec<Option<CellEditMarker>> = Vec::new();
    if let Some(body) = body {
        for p in children_local(body, "p", ns::A) {
            let mut para = read_paragraph(p, default_pt);
            let mut edit_marker = None;
            lists.push(read_list(
                &mut para,
                &mut edit_marker,
                p,
                body,
                color,
                &mut numbering,
            ));
            edit_markers.push(edit_marker);
            read.push(para);
        }
    }
    if lists.iter().all(ParaList::is_plain) {
        lists.clear();
    }
    if edit_markers.iter().all(Option::is_none) {
        edit_markers.clear();
    }
    let paragraphs = runs
        .as_ref()
        .and_then(|_| read.iter().any(|p| !p.is_empty()).then_some(read));
    let mut style = text_style(cell, body, color);
    if let Some(runs) = &runs {
        shared_only(&mut style, runs);
    }
    CellRich {
        runs,
        paragraphs,
        style,
        lists,
        edit_markers,
    }
}

/// The kind of list a resolved bullet is.
fn bullet_kind(bullet: Option<&crate::text::BulletInfo>) -> ListKind {
    match bullet {
        Some(b) if !b.none && b.char.is_some() => ListKind::Bullet,
        Some(b) if !b.none && b.auto_num_type.is_some() => ListKind::Numbered,
        _ => ListKind::None,
    }
}

/// The list paragraph `p` shows, its own or the list style `body` (a `txBody`, or anything holding its `a:lstStyle`)
/// gives it.
pub(crate) fn paragraph_list_kind(p: &Element, body: &Element) -> ListKind {
    bullet_kind(
        crate::text::resolve_paragraph_bullet_info(p, Some(body), None, false, None, None).as_ref(),
    )
}

/// The list paragraph `p` of the cell body `body` shows. A paragraph in a list gets the marker it paints, drawn from
/// the same bullet and indent rules as shape text (`resolve_paragraph_bullet_info`, `paragraph_list_marker`,
/// `resolve_paragraph_indent_layout`) over the cell's own list style: a table has no placeholder to inherit from.
fn read_list(
    out: &mut CellParagraph,
    edit_marker: &mut Option<CellEditMarker>,
    p: &Element,
    body: &Element,
    color: &dyn Fn(&Element) -> Option<String>,
    numbering: &mut crate::auto_number::AutoNumberSequence,
) -> ParaList {
    let level = crate::text::paragraph_level(p);
    let bullet = crate::text::resolve_paragraph_bullet_info(p, Some(body), None, false, None, None);
    let kind = bullet_kind(bullet.as_ref());
    let list = ParaList {
        kind,
        level: u8::try_from(level.clamp(0, 8)).unwrap_or(0),
    };
    let has_text = children_local(p, "r", ns::A)
        .iter()
        .any(|r| child_local(r, "t", ns::A).is_some_and(|t| !t.text_content().trim().is_empty()));
    let marker =
        crate::text_layout::paragraph_list_marker(bullet.as_ref(), has_text, level, numbering);
    if kind == ListKind::None {
        return list;
    }
    out.list = Some(list);
    // A paragraph with no text paints no marker, but a bulleted one shows it while the cell is edited.
    let text = match (marker, bullet.as_ref().and_then(|b| b.char.as_ref())) {
        (Some(text), _) => text,
        (None, Some(ch)) if kind == ListKind::Bullet => {
            let layout = crate::text::resolve_paragraph_indent_layout(
                p,
                Some(body),
                None,
                false,
                None,
                None,
                true,
            );
            *edit_marker = Some(CellEditMarker {
                marker: marker_of(ch.clone(), p, body, level, layout.text_indent_px, color),
                margin_left: layout.margin_left_px,
                indent: layout.text_indent_px,
            });
            return list;
        }
        (None, _) => return list,
    };
    let layout =
        crate::text::resolve_paragraph_indent_layout(p, Some(body), None, false, None, None, true);
    out.margin_left = layout.margin_left_px;
    out.indent = layout.text_indent_px;
    out.marker = Some(marker_of(
        text,
        p,
        body,
        level,
        layout.text_indent_px,
        color,
    ));
    list
}

/// The marker `text` of paragraph `p` of the cell body `body`, with the look the paragraph's own `a:pPr` and then the
/// cell's list style (the level's, then its default) give it: a table has no placeholder to inherit from.
fn marker_of(
    text: String,
    p: &Element,
    body: &Element,
    level: i32,
    indent_px: Option<f64>,
    color: &dyn Fn(&Element) -> Option<String>,
) -> CellMarker {
    use crate::marker_style::{resolve_marker_style, MarkerColor, MarkerStyle};
    let list_style = child_local(body, "lstStyle", ns::A);
    let look = resolve_marker_style(
        [
            child_local(p, "pPr", ns::A),
            list_style
                .and_then(|l| child_local(l, &format!("lvl{}pPr", level.clamp(0, 8) + 1), ns::A)),
            list_style.and_then(|l| child_local(l, "defPPr", ns::A)),
        ]
        .into_iter()
        .flatten()
        .map(|p_pr| MarkerStyle::from_ppr(p_pr, Some(color))),
    );
    CellMarker {
        text,
        indent_px,
        // A theme font token (`+mj-lt`) is the text's own font.
        font_family: look
            .typeface
            .map(|f| f.trim().to_owned())
            .filter(|f| !f.is_empty() && !f.starts_with('+')),
        color: match look.color {
            Some(MarkerColor::Css(css)) => Some(css),
            Some(MarkerColor::Drawing(_)) | None => None,
        },
        size_pct: look.size_pct,
    }
}

/// One paragraph `<div>` of a cell (`CellParagraphBlock`).
pub(crate) struct CellBlock {
    pub css: Vec<(&'static str, String)>,
    pub runs: Vec<CellRun>,
    /// Exact line spacing: runs must not grow the line (`line-height: 0`).
    pub exact_spacing: bool,
    /// The list marker painted before the paragraph's text.
    pub marker: Option<CellMarker>,
    /// The list the paragraph is in (the caret code reads its level off the painted block).
    pub list: Option<ParaList>,
    /// The paragraph ends in a line break, so an empty line follows it.
    pub ends_in_break: bool,
}

struct Layout {
    css: Vec<(&'static str, String)>,
    run_line_height: Option<f64>,
}

fn num(v: f64) -> String {
    format!("{v}")
}

fn paragraph_layout(
    p: Option<&CellParagraph>,
    follows_cell: bool,
    next: Option<Option<&CellParagraph>>,
) -> Layout {
    let mut css: Vec<(&'static str, String)> = Vec::new();
    let rtl = p.and_then(|p| p.rtl) == Some(true);
    if !follows_cell {
        let align = match p.and_then(|p| p.align.as_deref()) {
            Some("justLow") | Some("dist") | Some("thaiDist") => Some("justify".to_string()),
            Some(a) => Some(a.to_string()),
            None if rtl => Some("right".to_string()),
            None => None,
        };
        css.push(("text-align", align.unwrap_or_else(|| "start".into())));
        if p.and_then(|p| p.align.as_deref()) == Some("dist") {
            css.push(("text-align-last", "justify".into()));
        }
    }
    if let Some(rtl) = p.and_then(|p| p.rtl) {
        css.push(("direction", if rtl { "rtl" } else { "ltr" }.into()));
        css.push(("unicode-bidi", "embed".into()));
    }
    let margin = p.and_then(|p| p.margin_left).filter(|v| *v != 0.0);
    let indent = p.and_then(|p| p.indent).filter(|v| *v != 0.0);
    if let Some(m) = margin {
        css.push(("margin-inline-start", format!("{}px", num(m))));
    }
    if let Some(i) = indent {
        if i > 0.0 || margin.is_some() {
            css.push(("text-indent", format!("{}px", num(i))));
        }
    }
    // The gap to the next paragraph: this one's `spcAft` and that one's `spcBef`.
    if let Some(next) = next {
        let after = p.and_then(|p| p.space_after).unwrap_or(0.0).max(0.0);
        let before = next.and_then(|n| n.space_before).unwrap_or(0.0).max(0.0);
        if before + after > 0.0 {
            css.push(("margin-block-end", format!("{}px", num(before + after))));
        }
    }
    let mut run_line_height = None;
    if let Some(exact) = p.and_then(|p| p.line_spacing_exact_pt).filter(|v| *v > 0.0) {
        css.push(("line-height", format!("{}px", num(exact * PX_PER_POINT))));
        run_line_height = Some(0.0);
    } else if let Some(m) = p.and_then(|p| p.line_spacing).filter(|v| *v > 0.0) {
        css.push(("line-height", num(m * DEFAULT_LINE_HEIGHT)));
    }
    Layout {
        css,
        run_line_height,
    }
}

fn paragraph_align(p: Option<&CellParagraph>) -> &str {
    p.and_then(|p| p.align.as_deref()).unwrap_or("left")
}

fn strut_font_size(runs: &[CellRun]) -> Option<f64> {
    let mut smallest: Option<f64> = None;
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        match run.font_size {
            Some(s) if s > 0.0 => smallest = Some(smallest.map_or(s, |m: f64| m.min(s))),
            _ => return None,
        }
    }
    smallest
}

/// `cellParagraphBlocks`: `None` when the cell renders as plain runs.
pub(crate) fn paragraph_blocks(rich: &CellRich, cell_text: &str) -> Option<Vec<CellBlock>> {
    let paragraphs = match rich.paragraphs.as_deref().filter(|p| !p.is_empty()) {
        Some(paragraphs) => paragraphs,
        None if has_empty_paragraph(rich) => &[],
        None => return None,
    };
    blocks_of(rich, cell_text, paragraphs, false)
}

/// Whether a cell with text also holds a paragraph without any: it is an empty line, as in PowerPoint, which plain runs
/// between paragraph breaks would not draw.
fn has_empty_paragraph(rich: &CellRich) -> bool {
    let runs = rich.runs.as_deref().unwrap_or_default();
    runs.split(|r| r.is_paragraph_break)
        .any(|paragraph| !has_content(paragraph))
        && has_content(runs)
}

fn has_content(runs: &[CellRun]) -> bool {
    runs.iter().any(|r| !r.text.is_empty() || r.is_line_break)
}

/// [`paragraph_blocks`] for the cell whose text is being edited: its empty bulleted paragraphs show their marker (and
/// carry their list kind and level, so Tab changes the level of one in a cell with no text at all).
pub(crate) fn paragraph_blocks_while_edited(
    rich: &CellRich,
    cell_text: &str,
) -> Option<Vec<CellBlock>> {
    if rich.edit_markers.is_empty() {
        return paragraph_blocks(rich, cell_text);
    }
    let mut paragraphs = rich.paragraphs.clone().unwrap_or_default();
    if paragraphs.len() < rich.edit_markers.len() {
        paragraphs.resize_with(rich.edit_markers.len(), CellParagraph::default);
    }
    for (index, edit) in rich.edit_markers.iter().enumerate() {
        let Some(edit) = edit else {
            continue;
        };
        let paragraph = &mut paragraphs[index];
        paragraph.marker = Some(edit.marker.clone());
        paragraph.margin_left = edit.margin_left;
        paragraph.indent = edit.indent;
        paragraph.list = rich
            .lists
            .get(index)
            .copied()
            .filter(|l| l.kind != ListKind::None);
    }
    blocks_of(rich, cell_text, &paragraphs, true)
}

fn blocks_of(
    rich: &CellRich,
    cell_text: &str,
    paragraphs: &[CellParagraph],
    edited: bool,
) -> Option<Vec<CellBlock>> {
    let mut groups: Vec<Vec<CellRun>> = vec![Vec::new()];
    match rich.runs.as_ref().filter(|r| !r.is_empty()) {
        Some(runs) => {
            for run in runs.iter().cloned() {
                if run.is_paragraph_break {
                    groups.push(Vec::new());
                } else if let Some(last) = groups.last_mut() {
                    last.push(run);
                }
            }
        }
        // A cell with no text at all: one empty paragraph block for each of its paragraphs.
        None if edited => groups = vec![Vec::new(); paragraphs.len()],
        None => groups[0].push(CellRun {
            text: cell_text.to_string(),
            ..Default::default()
        }),
    }
    let first = paragraphs.first();
    let follows: Vec<bool> = (0..groups.len())
        .map(|i| {
            let p = paragraphs.get(i);
            paragraph_align(p) == paragraph_align(first)
                && (p.and_then(|p| p.rtl) != Some(true) || rich.style.align.is_some())
        })
        .collect();
    let count = groups.len();
    let layouts: Vec<Layout> = (0..count)
        .map(|i| {
            paragraph_layout(
                paragraphs.get(i),
                follows[i],
                (i + 1 < count).then(|| paragraphs.get(i + 1)),
            )
        })
        .collect();
    let has = |l: &Layout, key: &str| l.css.iter().any(|(k, _)| *k == key);
    let needs = has_empty_paragraph(rich)
        || (0..count).any(|i| {
            !follows[i]
                || paragraphs.get(i).and_then(|p| p.rtl) == Some(true)
                || has(&layouts[i], "margin-inline-start")
                || has(&layouts[i], "text-indent")
                || has(&layouts[i], "margin-block-end")
                || paragraphs.get(i).is_some_and(|p| p.marker.is_some())
                || layouts[i]
                    .css
                    .iter()
                    .any(|(k, v)| *k == "line-height" && *v != num(DEFAULT_LINE_HEIGHT))
        });
    if !needs {
        return None;
    }
    Some(
        groups
            .into_iter()
            .zip(layouts)
            .enumerate()
            .map(|(index, (group, layout))| {
                let mut css = layout.css;
                let marker = paragraphs.get(index).and_then(|p| p.marker.clone());
                let list = paragraphs.get(index).and_then(|p| p.list);
                if !has_content(&group) {
                    if let Some(end) = paragraphs.get(index).and_then(|p| p.end_para_font_size) {
                        css.push(("font-size", format!("{}pt", num(end))));
                    }
                    return CellBlock {
                        css,
                        runs: vec![CellRun {
                            is_line_break: true,
                            ..Default::default()
                        }],
                        exact_spacing: false,
                        marker,
                        list,
                        ends_in_break: false,
                    };
                }
                if let Some(s) = strut_font_size(&group) {
                    css.push(("font-size", format!("{}pt", num(s))));
                }
                CellBlock {
                    css,
                    ends_in_break: group.last().is_some_and(|r| r.is_line_break),
                    runs: group,
                    exact_spacing: layout.run_line_height.is_some(),
                    marker,
                    list,
                }
            })
            .collect(),
    )
}

/// `cellRunStyle`: the CSS of one run's `<span>` (`line-height: 0` for exact paragraph spacing).
pub(crate) fn run_css(run: &CellRun, exact_spacing: bool) -> Vec<(&'static str, String)> {
    let mut css: Vec<(&'static str, String)> = Vec::new();
    if let Some(f) = &run.font_family {
        css.push(("font-family", f.clone()));
    }
    if exact_spacing {
        css.push(("line-height", "0".into()));
    }
    let shift = match run.baseline {
        0 => None,
        b if b > 0 => Some("super"),
        _ => Some("sub"),
    };
    if let Some(size) = run.font_size {
        let scale = if shift.is_some() { 0.65 } else { 1.0 };
        css.push(("font-size", format!("{}pt", num(size * scale))));
    } else if shift.is_some() {
        css.push(("font-size", "65%".into()));
    }
    if let Some(s) = shift {
        css.push(("vertical-align", s.into()));
    }
    if let Some(c) = &run.color {
        css.push(("color", c.clone()));
    }
    if run.bold {
        css.push(("font-weight", "bold".into()));
    } else if run.not_bold {
        css.push(("font-weight", "normal".into()));
    }
    if run.italic {
        css.push(("font-style", "italic".into()));
    }
    let mut deco = Vec::new();
    if run.underline {
        deco.push("underline");
    }
    if run.strikethrough {
        deco.push("line-through");
    }
    if !deco.is_empty() {
        css.push(("text-decoration", deco.join(" ")));
    }
    if run.double_strike {
        css.push(("text-decoration-style", "double".into()));
    }
    if run.character_spacing != 0 {
        css.push((
            "letter-spacing",
            format!(
                "{}px",
                num(run.character_spacing as f64 / 100.0 * PX_PER_POINT)
            ),
        ));
    }
    if run.language.as_deref().is_some_and(|l| {
        l.len() >= 2
            && l[..2].eq_ignore_ascii_case("ko")
            && (l.len() == 2 || l.as_bytes()[2] == b'-')
    }) {
        css.push(("word-break", "keep-all".into()));
    }
    css
}

#[cfg(test)]
mod tests {
    use super::*;
    use nitro_xml_opc::xml::parse_xml_str;

    fn cell(xml: &str) -> CellRich {
        let doc = parse_xml_str(xml).expect("xml");
        parse_cell_rich(&doc.root, None, &|_| None)
    }

    // Catches: table cell text flattened to one default-size string, dropping run size/bold and
    // paragraph align so a 10pt right/centre-aligned cell paints as 18pt left text.
    #[test]
    fn cell_keeps_run_size_and_paragraph_alignment_blocks() {
        let rich = cell(
            r#"<a:tc xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:txBody><a:bodyPr/>
<a:p><a:pPr algn="r"/><a:r><a:rPr sz="1000" b="1"/><a:t>A</a:t></a:r></a:p>
<a:p><a:pPr algn="ctr"/><a:r><a:rPr sz="1000"/><a:t>B</a:t></a:r></a:p></a:txBody></a:tc>"#,
        );
        assert_eq!(rich.style.font_size, Some(10.0));
        let bold: Vec<bool> = (rich.runs.iter().flatten())
            .filter(|r| !r.is_paragraph_break)
            .map(|r| r.bold)
            .collect();
        assert_eq!(bold, [true, false]);
        let blocks = paragraph_blocks(&rich, "A\nB").expect("alignment differs per paragraph");
        assert_eq!(blocks.len(), 2);
        // The first paragraph follows the cell's own alignment; the second differs and sets its own.
        assert_eq!(rich.style.align, Some("right"));
        assert!(blocks[1]
            .css
            .contains(&("text-align", "center".to_string())));
        // Negative control: uniform left-aligned single-spaced paragraphs stay plain runs.
        let plain = cell(
            r#"<a:tc xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:txBody><a:bodyPr/>
<a:p><a:r><a:rPr sz="1000"/><a:t>A</a:t></a:r></a:p></a:txBody></a:tc>"#,
        );
        assert!(paragraph_blocks(&plain, "A").is_none());
    }

    #[test]
    fn a_format_on_the_first_word_stays_on_it() {
        // Catches: a bold, underlined or coloured first word in a table cell painting the whole cell that way, and a word
        // set to not bold still painted bold in a header row.
        let rich = cell(
            r#"<a:tc xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:txBody><a:bodyPr/>
<a:p><a:r><a:rPr b="1" u="sng"/><a:t>A</a:t></a:r><a:r><a:rPr b="0"/><a:t>B</a:t></a:r></a:p></a:txBody></a:tc>"#,
        );
        assert!(!rich.style.bold && !rich.style.underline);
        let runs = rich.runs.as_ref().expect("runs");
        let weight = |i: usize| {
            let css = run_css(&runs[i], false);
            css.into_iter()
                .find(|(k, _)| *k == "font-weight")
                .map(|c| c.1)
        };
        assert_eq!(weight(0).as_deref(), Some("bold"));
        assert_eq!(weight(1).as_deref(), Some("normal"));
        // Every run bold: the cell's own style, as before.
        let same = cell(
            r#"<a:tc xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:txBody><a:bodyPr/>
<a:p><a:r><a:rPr b="1"/><a:t>A</a:t></a:r><a:br/><a:r><a:rPr b="true"/><a:t>B</a:t></a:r></a:p></a:txBody></a:tc>"#,
        );
        assert!(same.style.bold);
    }

    #[test]
    fn catches_a_table_cell_list_painting_no_marker_or_losing_its_numbers_and_level() {
        // Catches: a:buChar / a:buAutoNum paragraphs in a table cell painting no marker (so an authored list reads as
        // plain text), numbered paragraphs not counting 1, 2 (or counting the bulleted one), or the hang and level lost.
        let rich = cell(
            r#"<a:tc xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:txBody><a:bodyPr/><a:lstStyle/>
<a:p><a:pPr marL="342900" indent="-342900"><a:buFont typeface="+mj-lt"/><a:buAutoNum type="arabicPeriod"/></a:pPr><a:r><a:t>A</a:t></a:r></a:p>
<a:p><a:pPr marL="342900" indent="-342900"><a:buAutoNum type="arabicPeriod"/></a:pPr><a:r><a:t>B</a:t></a:r></a:p>
<a:p><a:pPr marL="742950" lvl="1" indent="-285750"><a:buFont typeface="Arial"/><a:buChar char="&#8226;"/></a:pPr><a:r><a:t>C</a:t></a:r></a:p>
<a:p><a:r><a:t>D</a:t></a:r></a:p></a:txBody></a:tc>"#,
        );
        let blocks = paragraph_blocks(&rich, "A\nB\nC\nD").expect("a list needs paragraph blocks");
        let markers: Vec<Option<&str>> = blocks
            .iter()
            .map(|b| b.marker.as_ref().map(|m| m.text.as_str()))
            .collect();
        assert_eq!(markers, [Some("1. "), Some("2. "), Some("\u{2022}"), None]);
        let hang = blocks[0].marker.as_ref().expect("marker").indent_px;
        assert_eq!(hang, Some(-36.0), "the marker does not hang in the indent");
        // A theme font token is the text's own font; a named one is the marker's.
        assert_eq!(blocks[0].marker.as_ref().expect("marker").font_family, None);
        assert_eq!(
            blocks[2]
                .marker
                .as_ref()
                .expect("marker")
                .font_family
                .as_deref(),
            Some("Arial")
        );
        assert!(blocks[2]
            .css
            .contains(&("margin-inline-start", "78px".to_string())));
        assert_eq!(
            blocks[2].list,
            Some(ParaList {
                kind: ListKind::Bullet,
                level: 1
            })
        );
        assert_eq!(blocks[3].list, None);
    }

    #[test]
    fn catches_double_strike_painting_a_table_cell_as_one_line() {
        // Catches: a table cell a:rPr/@strike="dblStrike" painting as one line.
        let rich = cell(
            r#"<a:tc xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:txBody><a:bodyPr/>
<a:p><a:r><a:rPr strike="dblStrike"/><a:t>A</a:t></a:r></a:p></a:txBody></a:tc>"#,
        );
        let run = rich
            .runs
            .as_ref()
            .and_then(|runs| runs.first())
            .expect("run");
        assert!(run.double_strike);
        let css = run_css(run, false);
        assert!(css
            .iter()
            .any(|(k, v)| *k == "text-decoration" && v.contains("line-through")));
        assert!(css
            .iter()
            .any(|(k, v)| *k == "text-decoration-style" && v == "double"));
    }

    // Catches: a cell whose only paragraph is empty and bulleted painting no marker and no list kind while it is edited
    // (so Tab moved to the next cell instead of changing the level), or painting a marker at rest.
    #[test]
    fn an_empty_bulleted_cell_shows_its_marker_and_list_only_while_edited() {
        let rich = cell(
            r#"<a:tc xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:txBody><a:bodyPr/>
<a:p><a:pPr marL="342900" indent="-342900"><a:buClr><a:srgbClr val="00FF00"/></a:buClr><a:buSzPct val="80000"/><a:buChar char="&#8226;"/></a:pPr></a:p></a:txBody></a:tc>"#,
        );
        assert!(
            paragraph_blocks(&rich, "").is_none(),
            "at rest the empty cell is painted as before"
        );
        let blocks = paragraph_blocks_while_edited(&rich, "")
            .expect("edited, the empty bulleted paragraph is a block");
        assert_eq!(blocks.len(), 1);
        let marker = blocks[0].marker.as_ref().expect("marker");
        assert_eq!(marker.text, "\u{2022}");
        assert_eq!(marker.size_pct, Some(80.0));
        assert_eq!(
            blocks[0].list,
            Some(ParaList {
                kind: ListKind::Bullet,
                level: 0
            })
        );
    }
}
