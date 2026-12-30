// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/pptx/core/utils/text-body-properties-parser.ts
// and src/ui/src/pptx/render/text-body-layout.ts; changes in PROVENANCE.md.

use nitro_xml_opc::drawingml::{emu_to_pixels, parse_drawing_text_body, DrawingTextBody};
use nitro_xml_opc::small_sort::SmallSort;
use nitro_xml_opc::xml::{ns, Element};

use crate::inheritance::{attr, child_local, children_local, parse_optional_bool_attr};
use crate::unicode_script::ScriptFontSet;
use nitro_xml_opc::xml::Node;

/// `a:bodyPr` autofit mode (upstream `TextStyle.autoFitMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAutoFitMode {
    /// `a:spAutoFit` — resize the shape to fit text.
    Shrink,
    /// `a:normAutofit` — shrink text to fit the box.
    Normal,
    /// `a:noAutofit`.
    None,
}

/// Parse autofit mode from `p:txBody` / `a:bodyPr` children (upstream `parseBodyAutofit`).
pub fn parse_body_autofit(tx_body: &Element) -> Option<TextAutoFitMode> {
    let body_pr = child_local(tx_body, "bodyPr", ns::A)?;
    if child_local(body_pr, "spAutoFit", ns::A).is_some() {
        return Some(TextAutoFitMode::Shrink);
    }
    if child_local(body_pr, "normAutofit", ns::A).is_some() {
        return Some(TextAutoFitMode::Normal);
    }
    if child_local(body_pr, "noAutofit", ns::A).is_some() {
        return Some(TextAutoFitMode::None);
    }
    None
}

/// Own `a:bodyPr` autofit, else inherited placeholder `txBody` (layout ← master).
pub fn parse_body_autofit_cascade(
    own_tx_body: &Element,
    inherited_tx_body: Option<&Element>,
) -> Option<TextAutoFitMode> {
    parse_body_autofit(own_tx_body).or_else(|| inherited_tx_body.and_then(parse_body_autofit))
}

fn effective_body_pr<'a>(
    own_tx_body: &'a Element,
    inherited_tx_body: Option<&'a Element>,
) -> Option<&'a Element> {
    child_local(own_tx_body, "bodyPr", ns::A)
        .or_else(|| inherited_tx_body.and_then(|tx| child_local(tx, "bodyPr", ns::A)))
}

/// `a:normAutofit/@fontScale` when PowerPoint stored a shrink percentage (1.0 = 100%).
pub fn norm_autofit_font_scale_multiplier(
    own_tx_body: &Element,
    inherited_tx_body: Option<&Element>,
) -> Option<f64> {
    let body_pr = effective_body_pr(own_tx_body, inherited_tx_body)?;
    let norm = child_local(body_pr, "normAutofit", ns::A)?;
    let raw = attr(norm, "fontScale")?.parse::<f64>().ok()?;
    if raw <= 0.0 {
        return None;
    }
    Some(raw / 100_000.0)
}

/// How far "Shrink text on overflow" has shrunk a shape's text, as painted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormFit {
    /// `@fontScale`, 1.0 = 100%.
    pub font_scale: f64,
    /// `@lnSpcReduction`, 0.1 = 10%.
    pub line_reduction: f64,
    /// The file states the scale; `false` when it is estimated from the paragraph count.
    pub stated: bool,
}

/// Apply `normAutofit` `fontScale` (upstream `scaleFontSizeForAutoFit` on CSS px sizes).
pub fn scale_font_size_for_autofit(font_size_px: f64, font_scale: f64) -> f64 {
    if font_scale == 1.0 || !font_scale.is_finite() {
        return font_size_px;
    }
    (font_size_px * font_scale).round().max(6.0)
}

/// Estimate `normAutofit` shrink when no authored `fontScale` (whole-point rounding).
pub fn scale_norm_autofit_font_size_px(
    font_size_px: f64,
    box_height_px: f64,
    inset_top_bottom_px: f64,
    paragraph_count: usize,
) -> f64 {
    let inner = (box_height_px - inset_top_bottom_px).max(1.0);
    let lines = paragraph_count.max(1) as f64;
    let needed = lines * font_size_px * 1.2;
    if needed <= inner + 0.5 {
        return font_size_px;
    }
    let scaled_pt = (font_size_px * (72.0 / 96.0) * inner / needed).round();
    (scaled_pt * 96.0 / 72.0).max(6.0)
}

/// Default `a:bodyPr` text insets at 96 DPI (91440×45720 EMU), matching upstream constants.
pub const DEFAULT_BODY_INSET_LR_PX: f64 = 91440.0 / 9525.0;
pub const DEFAULT_BODY_INSET_TB_PX: f64 = 45720.0 / 9525.0;

/// PowerPoint single-spacing pitch as a unitless CSS multiplier (COM-measured).
pub const DEFAULT_LINE_HEIGHT: f64 = 1.2;
const PT_TO_PX: f64 = 96.0 / 72.0;

/// Vertical anchor from `a:bodyPr/@anchor`, mapped like upstream `TextStyle.vAlign`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextBodyVAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

/// Layout parsed from `p:txBody` for painting.
#[derive(Debug, Clone)]
pub struct TextBodyLayout {
    pub v_align: TextBodyVAlign,
    pub text_align: Option<TextAlignCss>,
    pub inset_top_px: f64,
    pub inset_bottom_px: f64,
    pub inset_left_px: f64,
    pub inset_right_px: f64,
    /// `a:bodyPr/@numCol` (1..16); values above 1 enable CSS multicol.
    pub column_count: u8,
    /// `a:bodyPr/@spcCol` in CSS px.
    pub column_gap_px: f64,
    /// `a:bodyPr/@anchorCtr="1"` → `align-items: center` on the text box.
    pub anchor_center: bool,
    /// `vertOverflow` / `horzOverflow` clip (upstream `resolveTextOverflowClip`).
    pub overflow_clip: bool,
    /// `a:bodyPr/@rot` in degrees (clockwise, same as CSS).
    pub body_rotation_deg: Option<f64>,
    /// `a:bodyPr/@wrap="none"` — single line, no wrap (upstream `textWrap === 'none'`).
    pub wrap_none: bool,
    /// `a:bodyPr/@vert` (Text Direction, #1423), from the shape or else its placeholder. `None` is horizontal.
    pub vert: Option<TextVert>,
}

/// Text Direction other than horizontal (`a:bodyPr/@vert`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextVert {
    /// `vert` / `eaVert`: every line turned 90° clockwise, read top to bottom.
    Rotate90,
    /// `vert270`: turned 270°, read bottom to top.
    Rotate270,
    /// `wordArtVert` / `mongolianVert` / `wordArtVertRtl`: letters stacked upright.
    Stacked,
}

impl TextVert {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "vert" | "eaVert" => Some(Self::Rotate90),
            "vert270" => Some(Self::Rotate270),
            "wordArtVert" | "mongolianVert" | "wordArtVertRtl" => Some(Self::Stacked),
            _ => None,
        }
    }
}

impl Default for TextBodyLayout {
    fn default() -> Self {
        Self {
            v_align: TextBodyVAlign::default(),
            text_align: None,
            inset_top_px: 0.0,
            inset_bottom_px: 0.0,
            inset_left_px: 0.0,
            inset_right_px: 0.0,
            column_count: 1,
            column_gap_px: 0.0,
            anchor_center: false,
            overflow_clip: false,
            body_rotation_deg: None,
            wrap_none: false,
            vert: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlignCss {
    Left,
    Center,
    Right,
    Justify,
}

impl TextAlignCss {
    pub fn as_css(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::Justify => "justify",
        }
    }
}

/// Map `a:bodyPr/@anchor` to vertical alignment (upstream `parseBodyAnchor`).
pub fn parse_body_anchor(value: &str) -> Option<TextBodyVAlign> {
    let normalized = value.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }
    match normalized.as_str() {
        "t" | "top" => Some(TextBodyVAlign::Top),
        "ctr" | "center" => Some(TextBodyVAlign::Middle),
        "b" | "bottom" => Some(TextBodyVAlign::Bottom),
        "dist" | "just" => Some(TextBodyVAlign::Middle),
        _ => None,
    }
}

/// Map `a:pPr/@algn` to CSS `text-align` (upstream `resolveCssTextAlign` input tokens).
pub fn parse_paragraph_align(value: &str) -> Option<TextAlignCss> {
    let normalized = value.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }
    match normalized.as_str() {
        "l" | "left" => Some(TextAlignCss::Left),
        "ctr" | "center" => Some(TextAlignCss::Center),
        "r" | "right" => Some(TextAlignCss::Right),
        "just" | "justlow" | "dist" | "thaidist" => Some(TextAlignCss::Justify),
        _ => None,
    }
}

#[allow(dead_code)]
pub fn parse_text_body_layout(tx_body: &Element) -> TextBodyLayout {
    parse_text_body_layout_with_levels(tx_body, None, None)
}

/// Like [`parse_text_body_layout`] but falls back to merged placeholder `algn`.
pub fn parse_text_body_layout_with_levels(
    tx_body: &Element,
    effective_levels: Option<&crate::level_style::LevelStylesMap>,
    inherited_tx_body: Option<&Element>,
) -> TextBodyLayout {
    let parsed = parse_drawing_text_body(Some(tx_body));
    let inherited_parsed = inherited_tx_body.and_then(|tx| parse_drawing_text_body(Some(tx)));
    let v_align = parsed
        .as_ref()
        .and_then(|b| b.anchor.as_deref())
        .or_else(|| inherited_parsed.as_ref().and_then(|b| b.anchor.as_deref()))
        .and_then(parse_body_anchor)
        .unwrap_or(TextBodyVAlign::Top);

    let mut inset_top = DEFAULT_BODY_INSET_TB_PX;
    let mut inset_bottom = DEFAULT_BODY_INSET_TB_PX;
    let mut inset_left = DEFAULT_BODY_INSET_LR_PX;
    let mut inset_right = DEFAULT_BODY_INSET_LR_PX;
    let insets = parsed
        .as_ref()
        .and_then(|b| b.insets_emu.as_ref())
        .or_else(|| {
            inherited_parsed
                .as_ref()
                .and_then(|b| b.insets_emu.as_ref())
        });
    if let Some(insets) = insets {
        if let Some(v) = insets.top {
            inset_top = emu_to_pixels(v);
        }
        if let Some(v) = insets.bottom {
            inset_bottom = emu_to_pixels(v);
        }
        if let Some(v) = insets.left {
            inset_left = emu_to_pixels(v);
        }
        if let Some(v) = insets.right {
            inset_right = emu_to_pixels(v);
        }
    }

    let text_align = resolve_first_paragraph_align(tx_body, parsed.as_ref()).or_else(|| {
        effective_levels.and_then(|map| {
            crate::level_style::level_style_for(map, 0).and_then(|s| s.paragraph_align)
        })
    });

    let body_pr = child_local(tx_body, "bodyPr", ns::A)
        .or_else(|| inherited_tx_body.and_then(|tx| child_local(tx, "bodyPr", ns::A)));
    let (column_count, column_gap_px, anchor_center, overflow_clip, body_rotation_deg, wrap_none) =
        parse_body_pr_layout_flags(body_pr);

    TextBodyLayout {
        v_align,
        text_align,
        inset_top_px: inset_top,
        inset_bottom_px: inset_bottom,
        inset_left_px: inset_left,
        inset_right_px: inset_right,
        column_count,
        column_gap_px,
        anchor_center,
        overflow_clip,
        body_rotation_deg,
        wrap_none,
        vert: child_local(tx_body, "bodyPr", ns::A)
            .and_then(|bp| attr(bp, "vert"))
            .or_else(|| {
                inherited_tx_body
                    .and_then(|tx| child_local(tx, "bodyPr", ns::A))
                    .and_then(|bp| attr(bp, "vert"))
            })
            .and_then(TextVert::parse),
    }
}

fn parse_body_pr_layout_flags(
    body_pr: Option<&Element>,
) -> (u8, f64, bool, bool, Option<f64>, bool) {
    let Some(bp) = body_pr else {
        return (1, 0.0, false, false, None, false);
    };
    let column_count = attr(bp, "numCol")
        .and_then(|s| s.parse::<u8>().ok())
        .map(|n| n.clamp(1, 16))
        .unwrap_or(1);
    let column_gap_px = attr(bp, "spcCol")
        .and_then(|s| s.parse::<i64>().ok())
        .map(emu_to_pixels)
        .unwrap_or(0.0);
    let anchor_center = parse_optional_bool_attr(attr(bp, "anchorCtr")) == Some(true);
    let vert = attr(bp, "vertOverflow");
    let horz = attr(bp, "horzOverflow");
    let overflow_clip = vert == Some("clip") || vert == Some("ellipsis") || horz == Some("clip");
    let body_rotation_deg = attr(bp, "rot")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| *v != 0.0)
        .map(|emu| emu / 60_000.0);
    let wrap_none = attr(bp, "wrap").map(|w| w.eq_ignore_ascii_case("none")) == Some(true);
    (
        column_count,
        column_gap_px,
        anchor_center,
        overflow_clip,
        body_rotation_deg,
        wrap_none,
    )
}

fn resolve_first_paragraph_align(
    tx_body: &Element,
    parsed: Option<&DrawingTextBody>,
) -> Option<TextAlignCss> {
    if let Some(body) = parsed {
        if let Some(p) = body.paragraphs.first() {
            if let Some(algn) = p.align.as_deref().and_then(parse_paragraph_align) {
                return Some(algn);
            }
        }
    }
    let paragraphs = children_local(tx_body, "p", ns::A);
    let first = paragraphs.first()?;
    let level = paragraph_level(first);
    let normalized_level = (level + 1).clamp(1, 9);
    let level_key = format!("lvl{normalized_level}pPr");
    let lst = child_local(tx_body, "lstStyle", ns::A);
    let candidates = [
        child_local(first, "pPr", ns::A),
        lst.and_then(|ls| child_local(ls, &level_key, ns::A)),
        lst.and_then(|ls| child_local(ls, "defPPr", ns::A)),
    ];
    for candidate in candidates.into_iter().flatten() {
        if let Some(algn) = attr(candidate, "algn").and_then(parse_paragraph_align) {
            return Some(algn);
        }
    }
    None
}

fn paragraph_level(p: &Element) -> i32 {
    let p_pr = child_local(p, "pPr", ns::A);
    let lvl = p_pr
        .and_then(|pp| attr(pp, "lvl"))
        .and_then(|s| s.parse().ok());
    lvl.unwrap_or(0)
}

/// Tab stop from `a:pPr/a:tabLst` (upstream `TabStopSpec` subset).
#[derive(Debug, Clone, PartialEq)]
pub struct TextPaintTabStop {
    pub position_px: f64,
    pub align: TextTabAlign,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextTabAlign {
    Left,
    Center,
    Right,
    Decimal,
}

/// Phonetic guide on a run (`a:ruby`), ready for `<ruby>` / `<rt>` painting.
#[derive(Debug, Clone, PartialEq)]
pub struct TextPaintRuby {
    pub annotation: String,
    pub font_size_px: Option<f64>,
    pub text_align: Option<&'static str>,
    pub lang: Option<String>,
}

/// One styled run inside a painted paragraph (upstream `ParagraphRun` subset).
#[derive(Debug, Clone, PartialEq)]
pub struct TextPaintRun {
    pub text: String,
    pub rtl: Option<bool>,
    pub underline: bool,
    pub strikethrough: bool,
    /// `a:rPr/@strike="dblStrike"`. Still sets `strikethrough` so the line is drawn.
    pub double_strike: bool,
    pub ruby: Option<TextPaintRuby>,
    /// `a:fld/@type` or inherited header/footer field tag (paint substitution).
    pub field_type: Option<String>,
    /// The run is an `a:fld` (its text is the cached value; the painter shows the live one).
    pub is_field: bool,
    pub run_font_family: Option<String>,
    pub run_font_size_px: Option<f64>,
    pub run_font_bold: Option<bool>,
    pub run_font_italic: Option<bool>,
    /// `a:rPr/@kern` only (not `a:defRPr`); matches upstream run `style.kerning`.
    pub run_font_kern_hundredths: Option<i32>,
    /// `a:rPr/@cap` (`all` / `small` / `none`).
    pub run_text_caps: Option<&'static str>,
    pub run_lang: Option<String>,
    /// `a:rPr/a:solidFill` resolved to `#RRGGBB` when opaque (paint only).
    pub run_text_color: Option<String>,
    /// Per-script typefaces when `a:ea` / `a:cs` / `a:sym` differ from `a:latin` (paint only).
    pub script_fonts: Option<ScriptFontSet>,
    /// Inline `m:oMath` rendered as MathML (upstream `runEquationMathMl`).
    pub equation_mathml: Option<String>,
    /// `a:rPr/a:hlinkClick` — paint as themed hyperlink styling.
    pub hyperlink_click: bool,
    pub hyperlink_tooltip: Option<String>,
    /// Relationship id during parse, resolved URL before paint.
    pub hyperlink_target: Option<String>,
    /// Soft line break from `a:br` (paint as `<br>`, not a text run).
    pub line_break: bool,
    /// `a:rPr/@baseline` super/subscript shift ('super' or 'sub', or None).
    pub baseline_shift: Option<&'static str>,
    /// `a:rPr/@spc` in hundredths of a point (the run's own, not inherited): letter spacing.
    pub run_spacing_hundredths: Option<i32>,
    /// `a:rPr/a:highlight/a:srgbClr` as `#RRGGBB` (the run's own): painted as the background behind the run.
    pub run_highlight: Option<String>,
}

/// Paragraph-level BiDi + alignment for painters (upstream `RenderParagraph` subset).
#[derive(Debug, Clone, PartialEq)]
pub struct TextPaintParagraph {
    pub runs: Vec<TextPaintRun>,
    pub align: Option<TextAlignCss>,
    pub rtl: Option<bool>,
    pub tab_stops: Vec<TextPaintTabStop>,
    /// `a:pPr/@defTabSz` in CSS px.
    pub default_tab_size_px: Option<f64>,
    /// Bullet glyph or formatted auto-number marker (paint only).
    pub bullet_marker: Option<String>,
    pub margin_left_px: Option<f64>,
    pub text_indent_px: Option<f64>,
    pub level_font_size_px: Option<f64>,
    pub level_font_family: Option<String>,
    pub level_font_bold: Option<bool>,
    pub level_font_italic: Option<bool>,
    pub level_font_kern_hundredths: Option<i32>,
    pub level_text_caps: Option<&'static str>,
    pub level_text_color: Option<String>,
    pub list_level: i8,
    /// CSS `line-height` (unitless multiplier or `"Npx"`).
    pub line_height_css: Option<String>,
    /// Gap above the paragraph where no paragraph above it carries it: `spcBef` of the first one when the body asks for
    /// it (`spcFirstLastPara`), and of the first `edit_tail` one.
    pub margin_top_px: Option<f64>,
    /// Gap to the next paragraph: this one's `spcAft` and the next one's `spcBef`.
    pub margin_bottom_px: Option<f64>,
    /// Exact line spacing: runs use `line-height: 0` inside the paragraph strut.
    pub run_line_height_zero: bool,
    /// `a:endParaRPr/@sz` for blank paragraphs (line box height).
    pub empty_line_font_size_px: Option<f64>,
    /// Per-paragraph `@hangingPunct` / `@eaLnBrk="0"` paint (upstream `eastAsianBreaks`).
    pub east_asian_breaks: Option<crate::east_asian_breaks::EastAsianBreakOptions>,
    /// `a:buFont` from the paragraph's list level (marker typeface).
    pub bullet_font_family: Option<String>,
    /// `a:buClr` from the paragraph or its list level (marker colour).
    pub bullet_text_color: Option<String>,
    /// The same colour while it still needs the slide's theme: [`TextPaintParagraph::bullet_text_color`] once resolved.
    pub bullet_drawing_color: Option<nitro_xml_opc::drawingml::DrawingColor>,
    /// `a:buSzPct` from the paragraph or its list level: the marker's size as a percentage of the text's.
    pub bullet_size_pct: Option<f64>,
    /// The marker an empty bulleted paragraph shows while its text is edited (it paints none otherwise).
    pub edit_marker: Option<EditMarker>,
}

/// The marker of an empty bulleted paragraph, and the indent the marker brings (hanging), painted while the text is edited.
#[derive(Debug, Clone, PartialEq)]
pub struct EditMarker {
    pub text: String,
    pub margin_left_px: Option<f64>,
    pub text_indent_px: Option<f64>,
}

/// The paragraphs a text body paints, and the empty bulleted ones after its last content that it paints only while its
/// text is edited (right after Enter in a list the new paragraph is empty, and has its marker, as in PowerPoint).
#[derive(Debug, Clone, Default)]
pub struct TextPaintBody {
    pub paragraphs: Vec<TextPaintParagraph>,
    pub edit_tail: Vec<TextPaintParagraph>,
}

/// Master/layout `txStyles` + `lstStyle` cascade for list paint (#27).
pub struct TextPaintListStyleCtx<'a> {
    pub own_tx_body: Option<&'a Element>,
    pub inherited_tx_body: Option<&'a Element>,
    pub is_body_placeholder: bool,
    pub effective_level_styles: Option<&'a crate::level_style::LevelStylesMap>,
    pub presentation_level_styles: Option<&'a crate::level_style::LevelStylesMap>,
    pub font_scheme: Option<&'a crate::theme::ThemeFontScheme>,
    pub space_first_last: bool,
    pub compat_line_spacing: bool,
    pub line_spacing_reduction: Option<f64>,
    /// Stamp on plain runs when header/footer placeholders inherit literal text.
    pub inherited_field_type: Option<String>,
    pub placeholder_type: Option<String>,
}

/// Walk `p:txBody` paragraphs for multi-`p` / per-run BiDi painting (#27).
#[allow(dead_code)]
pub fn parse_text_paint_paragraphs(tx_body: &Element) -> Vec<TextPaintParagraph> {
    parse_text_paint_paragraphs_with_list_styles(tx_body, None)
}

/// The list marker a paragraph paints (the bullet character, or its auto-number with a trailing space), shared by shape
/// text and table cells. `shows` is whether the paragraph has text to put a marker before: an empty paragraph paints
/// none and a numbered one does not take a number. `seq` counts the numbered run the paragraph is in; a paragraph that
/// is not numbered ends the run at its level.
pub(crate) fn paragraph_list_marker(
    bullet: Option<&crate::text::BulletInfo>,
    shows: bool,
    level: i32,
    seq: &mut crate::auto_number::AutoNumberSequence,
) -> Option<String> {
    use crate::auto_number::{break_auto_number_run, format_auto_number_bullet, next_auto_number};
    let auto_num_scheme = bullet.and_then(|b| {
        if !b.none && b.char.is_none() {
            b.auto_num_type.clone()
        } else {
            None
        }
    });
    let mut marker = None;
    if let Some(info) = bullet {
        if !info.none && shows {
            if let Some(ch) = &info.char {
                marker = Some(ch.clone());
            } else if let Some(scheme) = auto_num_scheme.as_ref() {
                let ord = next_auto_number(seq, level, scheme, info.auto_num_start_at);
                marker = Some(format_auto_number_bullet(scheme, ord));
            }
        }
    }
    if auto_num_scheme.is_none() {
        break_auto_number_run(seq, level);
    }
    marker
}

/// Like [`parse_text_paint_paragraphs`] but resolves bullets and indents from merged txStyles.
pub fn parse_text_paint_paragraphs_with_list_styles(
    tx_body: &Element,
    list_styles: Option<&TextPaintListStyleCtx<'_>>,
) -> Vec<TextPaintParagraph> {
    parse_text_paint_body(tx_body, list_styles).paragraphs
}

/// [`parse_text_paint_paragraphs_with_list_styles`], and the empty bulleted paragraphs after the last content that
/// are painted only while the text is edited.
pub fn parse_text_paint_body(
    tx_body: &Element,
    list_styles: Option<&TextPaintListStyleCtx<'_>>,
) -> TextPaintBody {
    use crate::auto_number::AutoNumberSequence;
    use crate::text::{
        paragraph_has_renderable_content, resolve_paragraph_bullet_info,
        resolve_paragraph_indent_layout,
    };

    let paras = children_local(tx_body, "p", ns::A);
    let para_count = paras.len();
    let mut auto_seq = AutoNumberSequence::default();
    let mut paras_result = paras
        .iter()
        .enumerate()
        .map(|(para_index, p)| {
            let para_level = paragraph_level(p) as i8;
            let p_pr = child_local(p, "pPr", ns::A);
            let mut align = p_pr
                .and_then(|pp| attr(pp, "algn"))
                .and_then(parse_paragraph_align);
            align = crate::inline_equation::block_equation_align(p, align).or(align);
            if align.is_none() {
                if let Some(ctx) = list_styles {
                    let level = para_level;
                    align = ctx
                        .effective_level_styles
                        .and_then(|map| crate::level_style::level_style_for(map, level))
                        .and_then(|s| s.paragraph_align);
                }
            }
            let rtl = p_pr.and_then(|pp| parse_optional_bool_attr(attr(pp, "rtl")));
            let tab_stops = p_pr.map(parse_tab_stops).unwrap_or_default();
            let default_tab_size_px = p_pr
                .and_then(|pp| attr(pp, "defTabSz"))
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|v| *v > 0)
                .map(emu_to_pixels);
            let para_level = paragraph_level(p) as i8;
            let east_asian_breaks = p_pr
                .and_then(|pp| {
                    crate::east_asian_breaks::resolve_east_asian_break_options(
                        parse_optional_bool_attr(attr(pp, "hangingPunct")),
                        parse_optional_bool_attr(attr(pp, "eaLnBrk")),
                        parse_optional_bool_attr(attr(pp, "latinLnBrk")),
                    )
                })
                .or_else(|| {
                    list_styles.and_then(|ctx| {
                        ctx.effective_level_styles
                            .and_then(|map| crate::level_style::level_style_for(map, para_level))
                            .and_then(|style| {
                                crate::east_asian_breaks::resolve_east_asian_break_options(
                                    style.hanging_punctuation,
                                    style.ea_line_break,
                                    style.latin_line_break,
                                )
                            })
                    })
                });
            let inherited_field = list_styles.and_then(|c| c.inherited_field_type.as_deref());
            let font_scheme = list_styles.and_then(|c| c.font_scheme);
            let runs = collect_paint_runs(p, inherited_field, font_scheme);
            let level_run_style = list_styles
                .and_then(|ctx| {
                    ctx.effective_level_styles.map(|map| {
                        crate::level_style::paragraph_level_run_style(
                            map,
                            para_level,
                            ctx.font_scheme,
                        )
                    })
                })
                .unwrap_or_default();

            // The marker's typeface, colour and size: the paragraph's own `a:pPr`, then the list style's level.
            let marker_style = crate::marker_style::resolve_marker_style([
                p_pr.map(|pp| crate::marker_style::MarkerStyle::from_ppr(pp, None))
                    .unwrap_or_default(),
                list_styles
                    .and_then(|ctx| ctx.effective_level_styles)
                    .and_then(|map| crate::level_style::level_style_for(map, para_level))
                    .map(crate::marker_style::MarkerStyle::from_level)
                    .unwrap_or_default(),
            ]);
            let bullet_font_family = marker_style.typeface.as_deref().and_then(|face| {
                crate::theme::resolve_theme_typeface(
                    face,
                    list_styles.and_then(|c| c.font_scheme),
                    crate::theme::ThemeTypefaceScript::Latin,
                )
            });
            let (bullet_text_color, bullet_drawing_color) = match marker_style.color {
                Some(crate::marker_style::MarkerColor::Css(css)) => (Some(css), None),
                Some(crate::marker_style::MarkerColor::Drawing(color)) => (None, Some(color)),
                None => (None, None),
            };

            let (bullet_marker, margin_left_px, text_indent_px, edit_marker) =
                if let Some(ctx) = list_styles {
                    // Upstream `buildParagraphs`: "Suppress bullets for paragraphs with no visible text
                    // content". An authored empty run (`<a:t/>`, what New Slide writes), a bare line break
                    // or whitespace alone paints no marker; a field or an equation counts as content.
                    let has_renderable = paragraph_has_renderable_content(p)
                        && runs.iter().any(|r| {
                            r.field_type.is_some()
                                || r.equation_mathml.is_some()
                                || (!r.line_break && !r.text.trim().is_empty())
                        });
                    let bullet = resolve_paragraph_bullet_info(
                        p,
                        ctx.own_tx_body,
                        ctx.inherited_tx_body,
                        ctx.is_body_placeholder,
                        ctx.effective_level_styles,
                        ctx.presentation_level_styles,
                    );
                    let marker = paragraph_list_marker(
                        bullet.as_ref(),
                        has_renderable,
                        paragraph_level(p),
                        &mut auto_seq,
                    );
                    let has_bullet = marker.is_some();
                    let indent = resolve_paragraph_indent_layout(
                        p,
                        ctx.own_tx_body,
                        ctx.inherited_tx_body,
                        ctx.is_body_placeholder,
                        ctx.effective_level_styles,
                        ctx.presentation_level_styles,
                        has_bullet,
                    );
                    // An empty bulleted paragraph paints no marker (above), but shows it while its text is edited.
                    let edit_marker = match bullet.as_ref() {
                        Some(info) if !has_bullet && !info.none => info.char.as_ref().map(|ch| {
                            let hanging = resolve_paragraph_indent_layout(
                                p,
                                ctx.own_tx_body,
                                ctx.inherited_tx_body,
                                ctx.is_body_placeholder,
                                ctx.effective_level_styles,
                                ctx.presentation_level_styles,
                                true,
                            );
                            EditMarker {
                                text: ch.clone(),
                                margin_left_px: hanging.margin_left_px,
                                text_indent_px: hanging.text_indent_px,
                            }
                        }),
                        _ => None,
                    };
                    (
                        marker,
                        indent.margin_left_px,
                        indent.text_indent_px,
                        edit_marker,
                    )
                } else {
                    (None, None, None, None)
                };

            let spacing = resolve_paint_paragraph_spacing(
                p_pr,
                list_styles,
                para_level,
                level_run_style.font_size_px,
                para_index,
                para_count,
            );
            let empty_line_font_size_px = child_local(p, "endParaRPr", ns::A)
                .and_then(|rpr| attr(rpr, "sz"))
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|sz| *sz > 0.0)
                .map(|sz| sz / 100.0 * 96.0 / 72.0);

            TextPaintParagraph {
                runs,
                align,
                rtl,
                tab_stops,
                default_tab_size_px,
                bullet_marker,
                margin_left_px,
                text_indent_px,
                level_font_size_px: level_run_style.font_size_px,
                level_font_family: level_run_style.font_family,
                level_font_bold: level_run_style.font_bold,
                level_font_italic: level_run_style.font_italic,
                level_font_kern_hundredths: level_run_style.font_kern_hundredths,
                level_text_caps: level_run_style.text_caps,
                level_text_color: level_run_style.text_color_hex,
                list_level: para_level,
                line_height_css: spacing.line_height_css,
                margin_top_px: Some(spacing.before_px),
                margin_bottom_px: Some(spacing.after_px),
                run_line_height_zero: spacing.run_line_height_zero,
                empty_line_font_size_px,
                east_asian_breaks,
                bullet_font_family,
                bullet_text_color,
                bullet_drawing_color,
                bullet_size_pct: marker_style.size_pct,
                edit_marker,
            }
        })
        .collect::<Vec<_>>();

    // Trim trailing empty paragraphs (ported from upstream buildParagraphs).
    // An authored blank line between two paragraphs is real vertical spacing and must survive.
    // Blank paragraphs AFTER the last content are dropped: load and edit-remap paths both
    // leave a trailing separator behind, and honouring those would grow every text body
    // (and shift anything vertically centred in height=0+anchor=ctr) for markup never drawn.
    // Upstream `hasContent`: `runs.length > 0` after `buildParagraphRuns` drops empty
    // text but keeps `a:br` as a `'\n'` run. Match that: empty `<a:t/>` alone does
    // not count; line_break runs do (poi-with_japanese Rectangle 3 p22/p27/p28).
    let has_content = |p: &TextPaintParagraph| -> bool {
        p.runs
            .iter()
            .any(|r| !r.text.is_empty() || r.line_break || r.equation_mathml.is_some())
            || p.bullet_marker.is_some()
    };

    let mut last_content_idx = None;
    for (i, p) in paras_result.iter().enumerate() {
        if has_content(p) {
            last_content_idx = Some(i);
        }
    }

    // What the trim drops after the last content, up to the last paragraph that has an edit-time marker: the
    // empty bulleted paragraph after Enter at the end of a list, painted only while the text is edited.
    let mut edit_tail = Vec::new();
    if let Some(idx) = last_content_idx {
        edit_tail = paras_result.split_off(idx + 1);
    } else if paras_result.len() != 1 {
        // Upstream `buildParagraphs`: `result.length === 1 ? result : []`. The lone empty paragraph stays, so
        // the painter sees authored paragraphs with nothing to draw and paints nothing, rather than falling
        // back to the flat text (which carries the inherited bullet glyph).
        edit_tail = std::mem::take(&mut paras_result);
    }
    match edit_tail.iter().rposition(|p| p.edit_marker.is_some()) {
        Some(last) => edit_tail.truncate(last + 1),
        None => edit_tail.clear(),
    }
    join_paragraph_gaps(&mut paras_result);
    join_paragraph_gaps(&mut edit_tail);

    TextPaintBody {
        paragraphs: paras_result,
        edit_tail,
    }
}

/// Moves each paragraph's `spcBef` into the gap of the one above it, since margins that meet would not add up.
fn join_paragraph_gaps(paragraphs: &mut [TextPaintParagraph]) {
    for i in 1..paragraphs.len() {
        let before = paragraphs[i].margin_top_px.take().unwrap_or(0.0);
        let above = &mut paragraphs[i - 1].margin_bottom_px;
        *above = Some(above.unwrap_or(0.0) + before);
    }
    for p in paragraphs {
        p.margin_top_px = p.margin_top_px.filter(|px| *px > 0.0);
        p.margin_bottom_px = p.margin_bottom_px.filter(|px| *px > 0.0);
    }
}

struct ParagraphPaintSpacing {
    line_height_css: Option<String>,
    before_px: f64,
    after_px: f64,
    run_line_height_zero: bool,
}

fn resolve_paint_paragraph_spacing(
    p_pr: Option<&Element>,
    list_styles: Option<&TextPaintListStyleCtx<'_>>,
    para_level: i8,
    para_font_size_px: Option<f64>,
    para_index: usize,
    para_count: usize,
) -> ParagraphPaintSpacing {
    let ph_type = list_styles.and_then(|c| c.placeholder_type.as_deref());
    let is_hf_ph =
        ph_type.is_some_and(|t| crate::inheritance::is_header_footer_placeholder(Some(t)));
    let cascade_line = list_styles.and_then(|c| c.effective_level_styles).is_some();
    let cascade_margin = is_hf_ph;
    let body_level = list_styles.and_then(|ctx| {
        ctx.effective_level_styles
            .and_then(|m| crate::level_style::level_style_for(m, 0))
    });
    let level_style = list_styles.and_then(|ctx| {
        ctx.effective_level_styles
            .and_then(|m| crate::level_style::level_style_for(m, para_level))
    });
    let own = p_pr.map(|p| paragraph_spacing_from_p_pr(p, para_font_size_px));
    let level = level_style.map(level_spacing_from_style);
    let body = body_level.map(level_spacing_from_style);

    let space_first_last = list_styles.is_some_and(|c| c.space_first_last);
    let compat = list_styles.is_some_and(|c| c.compat_line_spacing);
    let reduction = list_styles.and_then(|c| c.line_spacing_reduction);

    let is_first = para_index == 0;
    let is_last = para_index + 1 == para_count;

    let body_before = if cascade_margin {
        body.as_ref().and_then(|b| b.before_px)
    } else {
        None
    };
    let body_after = if cascade_margin {
        body.as_ref().and_then(|b| b.after_px)
    } else {
        None
    };
    let before = pick_spacing(
        own.as_ref().and_then(|o| o.before_px),
        level.as_ref().and_then(|l| l.before_px),
        body_before,
    );
    let after = pick_spacing(
        own.as_ref().and_then(|o| o.after_px),
        level.as_ref().and_then(|l| l.after_px),
        body_after,
    );
    let effective_before = if before > 0.0 && (!is_first || space_first_last) {
        before
    } else {
        0.0
    };
    let effective_after = if after > 0.0 && (!is_last || space_first_last) {
        after
    } else {
        0.0
    };
    let has_own_ln = own
        .as_ref()
        .is_some_and(|o| o.line_exact_pt.is_some() || o.line_mult.is_some());
    let line_exact = if has_own_ln {
        own.as_ref().and_then(|o| o.line_exact_pt)
    } else if cascade_line {
        level
            .as_ref()
            .and_then(|l| l.line_exact_pt)
            .or_else(|| body.as_ref().and_then(|b| b.line_exact_pt))
    } else {
        None
    };
    let line_mult = if has_own_ln {
        own.as_ref().and_then(|o| o.line_mult)
    } else if cascade_line {
        level
            .as_ref()
            .and_then(|l| l.line_mult)
            .or_else(|| body.as_ref().and_then(|b| b.line_mult))
    } else {
        None
    };

    let (line_height_css, run_line_height_zero) =
        if let Some(exact_pt) = line_exact.filter(|v| *v > 0.0) {
            let px = exact_pt * PT_TO_PX;
            (
                Some(format!(
                    "{}px",
                    px.to_string().trim_end_matches('0').trim_end_matches('.')
                )),
                true,
            )
        } else if let Some(mult) = line_mult.filter(|m| *m > 0.0) {
            let proportional = if compat {
                mult
            } else {
                mult * DEFAULT_LINE_HEIGHT
            };
            let adjusted = reduction
                .filter(|r| *r > 0.0 && *r < 1.0)
                .map(|r| proportional * (1.0 - r))
                .unwrap_or(proportional);
            (Some(format_spacing_multiplier(adjusted)), false)
        } else if let Some(r) = reduction.filter(|r| *r > 0.0 && *r < 1.0) {
            // No line spacing stated is 100%, which AutoFit reduces like any other.
            let single = if compat { 1.0 } else { DEFAULT_LINE_HEIGHT };
            (Some(format_spacing_multiplier(single * (1.0 - r))), false)
        } else if compat {
            // Upstream `proportionalLineHeight`: compatLnSpc + no spcPct → 1
            // (legacy metrics), not the block DEFAULT_LINE_HEIGHT 1.2.
            (Some("1".into()), false)
        } else {
            (None, false)
        };

    ParagraphPaintSpacing {
        line_height_css,
        before_px: effective_before,
        after_px: effective_after,
        run_line_height_zero,
    }
}

fn format_spacing_multiplier(v: f64) -> String {
    format!("{:.6}", v)
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

fn pick_spacing(own: Option<f64>, level: Option<f64>, body: Option<f64>) -> f64 {
    own.or(level).or(body).unwrap_or(0.0)
}

struct SpacingTriplet {
    line_mult: Option<f64>,
    line_exact_pt: Option<f64>,
    before_px: Option<f64>,
    after_px: Option<f64>,
}

fn level_spacing_from_style(
    style: &crate::level_style::PlaceholderTextLevelStyle,
) -> SpacingTriplet {
    SpacingTriplet {
        line_mult: style.line_spacing_multiplier,
        line_exact_pt: style.line_spacing_exact_pt,
        before_px: style.paragraph_spacing_before_px,
        after_px: style.paragraph_spacing_after_px,
    }
}

/// `font_size_px` is what a percentage is of when the paragraph names no size of its own.
fn paragraph_spacing_from_p_pr(p_pr: &Element, font_size_px: Option<f64>) -> SpacingTriplet {
    let basis = child_local(p_pr, "defRPr", ns::A)
        .and_then(|d| attr(d, "sz"))
        .and_then(|s| s.parse::<f64>().ok())
        .map(|sz| sz / 100.0 * PT_TO_PX)
        .or(font_size_px);
    let mut out = SpacingTriplet {
        line_mult: None,
        line_exact_pt: None,
        before_px: None,
        after_px: None,
    };
    if let Some(ln) = child_local(p_pr, "lnSpc", ns::A) {
        if let Some(spc_pts) = child_local(ln, "spcPts", ns::A) {
            let raw = attr(spc_pts, "val").and_then(|s| s.parse::<i64>().ok());
            if let Some(raw) = raw.filter(|r| *r > 0) {
                out.line_exact_pt = Some(raw as f64 / 100.0);
            }
        } else if let Some(spc_pct) = child_local(ln, "spcPct", ns::A) {
            if let Some(raw) = attr(spc_pct, "val") {
                out.line_mult = parse_ooxml_percent_local(raw).map(|m| m.clamp(0.1, 5.0));
            }
        }
    }
    if let Some(bef) = child_local(p_pr, "spcBef", ns::A) {
        out.before_px = spacing_px_from_node(bef, basis);
    }
    if let Some(aft) = child_local(p_pr, "spcAft", ns::A) {
        out.after_px = spacing_px_from_node(aft, basis);
    }
    out
}

fn parse_ooxml_percent_local(raw: &str) -> Option<f64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(stripped) = trimmed.strip_suffix('%') {
        return stripped.parse::<f64>().ok().map(|n| n / 100.0);
    }
    trimmed.parse::<f64>().ok().map(|n| n / 100_000.0)
}

fn spacing_px_from_node(node: &Element, basis_font_size_px: Option<f64>) -> Option<f64> {
    if let Some(spc_pts) = child_local(node, "spcPts", ns::A) {
        let raw = attr(spc_pts, "val").and_then(|s| s.parse::<i64>().ok())?;
        return Some(raw as f64 * PT_TO_PX / 100.0);
    }
    if let Some(spc_pct) = child_local(node, "spcPct", ns::A) {
        let fraction = parse_ooxml_percent_local(attr(spc_pct, "val")?)?;
        let basis = basis_font_size_px.filter(|b| *b > 0.0)?;
        return Some(fraction * basis * DEFAULT_LINE_HEIGHT);
    }
    None
}

fn collect_paint_runs(
    p: &Element,
    inherited_field_type: Option<&str>,
    font_scheme: Option<&crate::theme::ThemeFontScheme>,
) -> Vec<TextPaintRun> {
    let mut runs = Vec::new();
    for child in &p.children {
        if let Node::Element(el) = child {
            if crate::inline_equation::is_equation(el) {
                if let Some(mathml) = crate::inline_equation::equation_mathml(el) {
                    let r_pr = crate::inline_equation::equation_run_properties(el);
                    runs.push(TextPaintRun {
                        text: String::new(),
                        rtl: None,
                        underline: false,
                        strikethrough: false,
                        double_strike: false,
                        ruby: None,
                        field_type: None,
                        is_field: false,
                        run_font_family: None,
                        run_font_size_px: r_pr.and_then(|rp| {
                            resolve_run_paint_style(rp, font_scheme, "").font_size_px
                        }),
                        run_font_bold: None,
                        run_font_italic: None,
                        run_font_kern_hundredths: None,
                        run_text_caps: None,
                        run_lang: None,
                        run_text_color: r_pr.and_then(parse_run_solid_fill_hex),
                        script_fonts: None,
                        equation_mathml: Some(mathml),
                        hyperlink_click: false,
                        hyperlink_tooltip: None,
                        hyperlink_target: None,
                        line_break: false,
                        baseline_shift: None,
                        run_spacing_hundredths: None,
                        run_highlight: None,
                    });
                }
                continue;
            }
            if el.ns.as_deref() != Some(ns::A) {
                continue;
            }
            if el.local == "br" {
                let r_pr = child_local(el, "rPr", ns::A);
                let resolved = r_pr
                    .map(|rp| resolve_run_paint_style(rp, font_scheme, "\n"))
                    .unwrap_or(ResolvedRunPaint {
                        font_family: None,
                        font_size_px: None,
                        font_bold: None,
                        font_italic: None,
                        font_kern_hundredths: None,
                        text_caps: None,
                        script_fonts: None,
                        baseline_hundredths: None,
                    });
                runs.push(TextPaintRun {
                    text: String::new(),
                    rtl: r_pr.and_then(|rp| parse_optional_bool_attr(attr(rp, "rtl"))),
                    underline: false,
                    strikethrough: false,
                    double_strike: false,
                    ruby: None,
                    field_type: None,
                    is_field: false,
                    run_font_family: resolved.font_family,
                    run_font_size_px: resolved.font_size_px,
                    run_font_bold: resolved.font_bold,
                    run_font_italic: resolved.font_italic,
                    run_font_kern_hundredths: resolved.font_kern_hundredths,
                    run_text_caps: resolved.text_caps,
                    run_lang: r_pr.and_then(|rp| attr(rp, "lang")).map(|s| s.to_string()),
                    run_text_color: None,
                    script_fonts: resolved.script_fonts,
                    equation_mathml: None,
                    hyperlink_click: false,
                    hyperlink_tooltip: None,
                    hyperlink_target: None,
                    line_break: true,
                    baseline_shift: resolve_baseline_shift(resolved.baseline_hundredths),
                    run_spacing_hundredths: None,
                    run_highlight: None,
                });
                continue;
            }
            let text = if el.local == "r" {
                run_text_content(el)
            } else if el.local == "fld" {
                field_text_content(el)
            } else {
                None
            };
            if let Some(text) = text {
                let r_pr = child_local(el, "rPr", ns::A);
                let rtl = r_pr.and_then(|rp| parse_optional_bool_attr(attr(rp, "rtl")));
                let underline = r_pr.map(rpr_has_underline).unwrap_or(false);
                let strikethrough = r_pr.map(rpr_has_strike).unwrap_or(false);
                let double_strike = r_pr.map(rpr_has_double_strike).unwrap_or(false);
                let hyperlink_click = r_pr
                    .map(|rp| child_local(rp, "hlinkClick", ns::A).is_some())
                    .unwrap_or(false);
                let hyperlink_tooltip = r_pr.and_then(|rp| {
                    child_local(rp, "hlinkClick", ns::A)
                        .and_then(|h| attr(h, "tooltip").map(|s| s.to_string()))
                });
                let ruby = if el.local == "r" {
                    parse_run_ruby(el)
                } else {
                    None
                };
                let field_type = if el.local == "fld" {
                    attr(el, "type").map(|s| s.to_owned())
                } else if inherited_field_type.is_some() && !text.is_empty() {
                    inherited_field_type.map(|s| s.to_owned())
                } else {
                    None
                };
                let resolved = r_pr
                    .map(|rp| resolve_run_paint_style(rp, font_scheme, &text))
                    .unwrap_or(ResolvedRunPaint {
                        font_family: None,
                        font_size_px: None,
                        font_bold: None,
                        font_italic: None,
                        font_kern_hundredths: None,
                        text_caps: None,
                        script_fonts: None,
                        baseline_hundredths: None,
                    });
                let run_lang = r_pr.and_then(|rp| attr(rp, "lang")).map(|s| s.to_string());
                let run_text_color = r_pr.and_then(parse_run_solid_fill_hex);
                runs.push(TextPaintRun {
                    text,
                    rtl,
                    underline: underline || hyperlink_click,
                    strikethrough,
                    double_strike,
                    ruby,
                    field_type,
                    is_field: el.local == "fld",
                    run_font_family: resolved.font_family,
                    run_font_size_px: resolved.font_size_px,
                    run_font_bold: resolved.font_bold,
                    run_font_italic: resolved.font_italic,
                    run_font_kern_hundredths: resolved.font_kern_hundredths,
                    run_text_caps: resolved.text_caps,
                    run_lang,
                    run_text_color,
                    script_fonts: resolved.script_fonts,
                    equation_mathml: None,
                    hyperlink_click,
                    hyperlink_tooltip,
                    hyperlink_target: r_pr
                        .and_then(|rp| child_local(rp, "hlinkClick", ns::A))
                        .and_then(|h| {
                            h.attrs
                                .iter()
                                .find(|a| a.local == "id" && a.ns.as_deref() == Some(ns::R))
                        })
                        .map(|a| a.value.clone()),
                    line_break: false,
                    baseline_shift: resolve_baseline_shift(resolved.baseline_hundredths),
                    run_spacing_hundredths: r_pr
                        .and_then(|rp| attr(rp, "spc"))
                        .and_then(|s| s.trim().parse::<i32>().ok())
                        .filter(|n| *n != 0),
                    run_highlight: r_pr.and_then(parse_run_highlight_hex),
                });
            }
        }
    }
    runs
}

#[derive(Debug, Clone)]
struct ResolvedRunPaint {
    font_family: Option<String>,
    font_size_px: Option<f64>,
    font_bold: Option<bool>,
    font_italic: Option<bool>,
    font_kern_hundredths: Option<i32>,
    text_caps: Option<&'static str>,
    script_fonts: Option<ScriptFontSet>,
    /// `a:rPr/@baseline` in hundredths of a percent (positive = super, negative = sub).
    baseline_hundredths: Option<i32>,
}

fn parse_run_solid_fill_hex(rpr: &Element) -> Option<String> {
    // Hollow text / outline-only: a:noFill explicitly disables fill (upstream hollowTextFillStyle).
    if child_local(rpr, "noFill", ns::A).is_some() {
        return Some("transparent".to_string());
    }
    let solid = child_local(rpr, "solidFill", ns::A)?;
    let srgb = child_local(solid, "srgbClr", ns::A)?;
    let val = attr(srgb, "val")?.trim();
    if val.is_empty() {
        return None;
    }
    Some(format!(
        "#{}",
        val.trim_start_matches('#').to_ascii_uppercase()
    ))
}

/// `a:rPr/a:highlight/a:srgbClr` as `#RRGGBB`. A highlight in another colour kind paints nothing: the editor writes
/// only sRGB, and a theme colour is not resolved for text backgrounds.
fn parse_run_highlight_hex(rpr: &Element) -> Option<String> {
    let highlight = child_local(rpr, "highlight", ns::A)?;
    let srgb = child_local(highlight, "srgbClr", ns::A)?;
    let val = attr(srgb, "val")?.trim().trim_start_matches('#');
    (val.len() == 6 && val.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("#{}", val.to_ascii_uppercase()))
}

/// Ported from upstream `segmentStyleToCss` (text-run-style.ts).
/// Converts `a:rPr/@baseline` (hundredths of percent) to vertical-align keyword.
/// Positive baseline (>0) = superscript; negative (<0) = subscript.
fn resolve_baseline_shift(baseline_hundredths: Option<i32>) -> Option<&'static str> {
    let baseline = baseline_hundredths?;
    if baseline != 0 {
        if baseline > 0 {
            Some("super")
        } else {
            Some("sub")
        }
    } else {
        None
    }
}

fn resolve_run_paint_style(
    rpr: &Element,
    font_scheme: Option<&crate::theme::ThemeFontScheme>,
    text: &str,
) -> ResolvedRunPaint {
    let font_size_px = attr(rpr, "sz")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|sz| *sz > 0.0)
        .map(|sz| sz / 100.0 * 96.0 / 72.0);
    let font_bold = attr(rpr, "b").map(|b| matches!(b, "1" | "true" | "on"));
    let font_italic = attr(rpr, "i").map(|i| matches!(i, "1" | "true" | "on"));
    let font_kern_hundredths = attr(rpr, "kern").and_then(|k| k.parse::<i32>().ok());
    let baseline_hundredths = attr(rpr, "baseline").and_then(|b| b.parse::<i32>().ok());
    let font_family = resolve_run_font_family_for_paint(rpr, font_scheme, text);
    let script_fonts = resolve_run_script_font_set(rpr, font_scheme, font_family.as_deref());
    ResolvedRunPaint {
        font_family,
        font_size_px,
        font_bold,
        font_italic,
        font_kern_hundredths,
        text_caps: crate::level_style::parse_text_caps(attr(rpr, "cap")),
        script_fonts,
        baseline_hundredths,
    }
}

fn resolve_typeface_on_rpr(
    rpr: &Element,
    tag: &str,
    font_scheme: Option<&crate::theme::ThemeFontScheme>,
    script: crate::theme::ThemeTypefaceScript,
) -> Option<String> {
    use crate::theme::resolve_theme_typeface;
    child_local(rpr, tag, ns::A)
        .and_then(|el| attr(el, "typeface"))
        .and_then(|f| resolve_theme_typeface(f, font_scheme, script))
}

fn resolve_run_script_font_set(
    rpr: &Element,
    font_scheme: Option<&crate::theme::ThemeFontScheme>,
    latin_base: Option<&str>,
) -> Option<ScriptFontSet> {
    use crate::theme::ThemeTypefaceScript;
    use crate::unicode_script::{has_distinct_script_fonts, ScriptFontSet};
    let latin = latin_base
        .map(str::to_owned)
        .or_else(|| resolve_typeface_on_rpr(rpr, "latin", font_scheme, ThemeTypefaceScript::Latin));
    let east_asia = resolve_typeface_on_rpr(rpr, "ea", font_scheme, ThemeTypefaceScript::EastAsia);
    let complex_script =
        resolve_typeface_on_rpr(rpr, "cs", font_scheme, ThemeTypefaceScript::ComplexScript);
    let symbol = resolve_typeface_on_rpr(rpr, "sym", font_scheme, ThemeTypefaceScript::Latin);
    let set = ScriptFontSet {
        latin,
        east_asia,
        complex_script,
        symbol,
    };
    if has_distinct_script_fonts(&set) {
        Some(set)
    } else {
        None
    }
}

fn resolve_run_font_family_for_paint(
    rpr: &Element,
    font_scheme: Option<&crate::theme::ThemeFontScheme>,
    text: &str,
) -> Option<String> {
    use crate::theme::{resolve_theme_typeface, ThemeTypefaceScript};
    let pick_script = if text_has_east_asian(text) {
        ThemeTypefaceScript::EastAsia
    } else {
        ThemeTypefaceScript::Latin
    };
    let tag = if text_has_east_asian(text) {
        "ea"
    } else {
        "latin"
    };
    let face = child_local(rpr, tag, ns::A)
        .and_then(|el| attr(el, "typeface"))
        .or_else(|| {
            if tag == "ea" {
                None
            } else {
                child_local(rpr, "latin", ns::A).and_then(|el| attr(el, "typeface"))
            }
        });
    face.and_then(|f| resolve_theme_typeface(f, font_scheme, pick_script))
}

/// Paragraph strut size in px (upstream `resolveParagraphStrutFontSize`).
///
/// When a paragraph's runs are smaller than the shape body default, the `<p>`
/// element needs an explicit `font-size` so line boxes match PowerPoint.
pub fn paragraph_strut_font_size_px(
    para: &TextPaintParagraph,
    body_font_size_px: f64,
) -> Option<f64> {
    let mut smallest: Option<f64> = None;
    for run in &para.runs {
        if run.equation_mathml.is_some() {
            continue;
        }
        let sz = run
            .run_font_size_px
            .or(para.level_font_size_px)
            .filter(|s| s.is_finite() && *s > 0.0);
        if let Some(sz) = sz {
            smallest = Some(smallest.map(|m| m.min(sz)).unwrap_or(sz));
        }
    }
    let smallest = smallest?;
    if (smallest - body_font_size_px).abs() < 0.01 {
        return None;
    }
    Some(smallest)
}

/// CSS `tab-size` for the text body (upstream `computeTabSize`).
pub fn compute_body_tab_size_px(paragraphs: &[TextPaintParagraph]) -> Option<f64> {
    let mut best: Option<f64> = None;
    for para in paragraphs {
        let from_default = para.default_tab_size_px.filter(|v| *v > 0.0);
        let candidate = if para.tab_stops.is_empty() {
            from_default
        } else if para.tab_stops.len() == 1 {
            let pos = para.tab_stops[0].position_px;
            if pos > 0.0 {
                Some(pos)
            } else {
                from_default
            }
        } else {
            let mut positions: Vec<f64> = para
                .tab_stops
                .iter()
                .map(|t| t.position_px)
                .filter(|p| *p > 0.0)
                .collect();
            positions.small_sort_by(|a, b| a.partial_cmp(b).unwrap());
            if positions.len() >= 2 {
                let total = positions.windows(2).map(|w| w[1] - w[0]).sum::<f64>();
                let avg = total / (positions.len() - 1) as f64;
                if avg > 0.0 {
                    Some(avg)
                } else {
                    from_default
                }
            } else if let Some(p) = positions.first() {
                Some(*p)
            } else {
                from_default
            }
        };
        if candidate.is_some() {
            best = candidate;
        }
    }
    best
}

fn text_has_east_asian(text: &str) -> bool {
    text.chars().any(|c| {
        let u = c as u32;
        (0x4E00..=0x9FFF).contains(&u)
            || (0x3400..=0x4DBF).contains(&u)
            || (0x3040..=0x30FF).contains(&u)
            || (0xAC00..=0xD7AF).contains(&u)
    })
}

fn field_text_content(fld: &Element) -> Option<String> {
    child_local(fld, "t", ns::A)
        .map(|t| t.text_content())
        .filter(|s| !s.is_empty())
}

fn run_text_content(r: &Element) -> Option<String> {
    if let Some(ruby) = child_local(r, "ruby", ns::A) {
        if let Some(text) = ruby_base_text(ruby) {
            return Some(text);
        }
    }
    if let Some(t) = child_local(r, "t", ns::A) {
        let s = t.text_content();
        if !s.is_empty() {
            return Some(s);
        }
    }
    None
}

fn ruby_base_text(ruby: &Element) -> Option<String> {
    let base = child_local(ruby, "rubyBase", ns::A)?;
    let mut out = String::new();
    for child in &base.children {
        if let Node::Element(e) = child {
            if e.local == "r" && e.ns.as_deref() == Some(ns::A) {
                if let Some(t) = child_local(e, "t", ns::A) {
                    out.push_str(&t.text_content());
                }
            }
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn ruby_rt_text(ruby: &Element) -> Option<String> {
    let rt = child_local(ruby, "rt", ns::A)?;
    let mut out = String::new();
    for child in &rt.children {
        if let Node::Element(e) = child {
            if e.local == "r" && e.ns.as_deref() == Some(ns::A) {
                if let Some(t) = child_local(e, "t", ns::A) {
                    out.push_str(&t.text_content());
                }
            }
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn parse_run_ruby(r: &Element) -> Option<TextPaintRuby> {
    let ruby = child_local(r, "ruby", ns::A)?;
    let annotation = ruby_rt_text(ruby)?;
    let ruby_pr = child_local(ruby, "rubyPr", ns::A);
    let hps_px = ruby_pr
        .and_then(|rp| attr(rp, "hps"))
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|sz| *sz > 0.0)
        .map(|sz| sz / 100.0 * 96.0 / 72.0);
    let text_align = ruby_pr
        .and_then(|rp| attr(rp, "algn"))
        .map(ruby_pr_align_to_css);
    let lang = ruby_rt_lang(ruby);
    Some(TextPaintRuby {
        annotation,
        font_size_px: hps_px,
        text_align,
        lang,
    })
}

fn ruby_rt_lang(ruby: &Element) -> Option<String> {
    let rt = child_local(ruby, "rt", ns::A)?;
    for child in &rt.children {
        if let Node::Element(e) = child {
            if e.local == "r" && e.ns.as_deref() == Some(ns::A) {
                let r_pr = child_local(e, "rPr", ns::A);
                if let Some(lang) = r_pr.and_then(|rp| attr(rp, "lang")) {
                    return Some(lang.to_string());
                }
            }
        }
    }
    None
}

fn ruby_pr_align_to_css(algn: &str) -> &'static str {
    match algn {
        "l" => "left",
        "r" => "right",
        "dist" | "distCat" | "distLetter" => "justify",
        _ => "center",
    }
}

fn rpr_has_underline(rpr: &Element) -> bool {
    match attr(rpr, "u") {
        None | Some("none") => false,
        Some(_) => true,
    }
}

fn rpr_has_strike(rpr: &Element) -> bool {
    attr(rpr, "strike").is_some_and(|value| !value.is_empty() && value != "noStrike")
}

fn rpr_has_double_strike(rpr: &Element) -> bool {
    attr(rpr, "strike").is_some_and(|value| value.eq_ignore_ascii_case("dblStrike"))
}

fn parse_tab_stops(p_pr: &Element) -> Vec<TextPaintTabStop> {
    let Some(tab_lst) = child_local(p_pr, "tabLst", ns::A) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for tab in children_local(tab_lst, "tab", ns::A) {
        let pos = attr(tab, "pos")
            .and_then(|s| s.parse::<i64>().ok())
            .filter(|p| *p > 0)
            .map(emu_to_pixels);
        if let Some(position_px) = pos {
            let align = match attr(tab, "algn") {
                Some("ctr") => TextTabAlign::Center,
                Some("r") => TextTabAlign::Right,
                Some("dec") => TextTabAlign::Decimal,
                _ => TextTabAlign::Left,
            };
            out.push(TextPaintTabStop { position_px, align });
        }
    }
    out.small_sort_by(|a, b| {
        a.position_px
            .partial_cmp(&b.position_px)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

/// Lay out tab-separated segments (upstream `computeTabbedLayout` subset).
pub fn compute_tabbed_line_layout(
    segments: &[&str],
    tab_stops: &[TextPaintTabStop],
    mut measure: impl FnMut(&str) -> f64,
    default_tab_px: f64,
) -> Vec<(String, f64)> {
    const EPS: f64 = 0.01;
    const FALLBACK_STEP_PX: f64 = 48.0;
    let step = if default_tab_px > 0.0 {
        default_tab_px
    } else {
        FALLBACK_STEP_PX
    };
    let mut pieces: Vec<(String, f64)> = Vec::new();
    let mut cursor = 0.0;
    for (i, text) in segments.iter().enumerate() {
        if i == 0 {
            pieces.push((text.to_string(), 0.0));
            cursor = measure(text);
            continue;
        }
        let width = measure(text);
        let stop = tab_stops.iter().find(|s| s.position_px > cursor + EPS);
        let (tab_x, align) = if let Some(s) = stop {
            (s.position_px, s.align)
        } else {
            let tab_x = (cursor / step + 1.0 + EPS).floor() * step;
            (tab_x, TextTabAlign::Left)
        };
        let left = match align {
            TextTabAlign::Center => tab_x - width / 2.0,
            TextTabAlign::Right => tab_x - width,
            TextTabAlign::Decimal | TextTabAlign::Left => tab_x,
        };
        let left = left.max(cursor);
        let leader = left - cursor;
        pieces.push((text.to_string(), leader));
        cursor = left + width;
    }
    pieces
}

/// Map OOXML alignment + RTL to CSS `text-align` (upstream `resolveCssTextAlign`).
pub fn resolve_css_text_align(align: Option<TextAlignCss>, is_rtl: bool) -> Option<TextAlignCss> {
    if align.is_some() {
        return align;
    }
    if is_rtl {
        Some(TextAlignCss::Right)
    } else {
        None
    }
}

/// Resolve a painted line's height in px from block `line-height` CSS (upstream `lineHeightToPx`).
pub fn line_height_to_px(font_size_px: f64, line_height_css: Option<&str>) -> f64 {
    if font_size_px <= 0.0 || !font_size_px.is_finite() {
        return 0.0;
    }
    match line_height_css {
        Some(s) if s.ends_with("pt") => {
            let n = s.trim_end_matches("pt").parse::<f64>().unwrap_or(0.0);
            n * (96.0 / 72.0)
        }
        Some(s) => font_size_px * s.parse::<f64>().unwrap_or(DEFAULT_LINE_HEIGHT),
        None => font_size_px * DEFAULT_LINE_HEIGHT,
    }
}

/// `a:bodyPr/@vertOverflow="clip"|"ellipsis"` whole-line clip (upstream `resolveVertOverflowClipLines`).
pub fn resolve_vert_overflow_clip_lines(
    content_height_px: f64,
    padding_bottom_px: f64,
    line_height_px: f64,
) -> Option<String> {
    if line_height_px <= 0.0 || !line_height_px.is_finite() || content_height_px <= line_height_px {
        return None;
    }
    let lines = (content_height_px / line_height_px).floor();
    let hidden = content_height_px - lines * line_height_px;
    if hidden < 0.5 {
        return None;
    }
    let bottom = ((padding_bottom_px + hidden) * 100.0).round() / 100.0;
    Some(format!("inset(0 0 {}px 0)", format_clip_px(bottom)))
}

fn format_clip_px(v: f64) -> String {
    if (v - v.round()).abs() < 1e-6 {
        format!("{}", v.round() as i64)
    } else {
        format!("{}", v)
    }
}

#[cfg(test)]
mod tests {
    use nitro_xml_opc::xml::parse_xml_str;

    use super::*;

    // Catches: menu buttons with anchor="ctr" and pPr algn="ctr" painting text in the corner.
    #[test]
    fn poi_style_button_text_layout() {
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr wrap="square" lIns="91440" tIns="45720" rIns="91440" bIns="45720" anchor="ctr"/>
              <a:p><a:pPr algn="ctr"/><a:r><a:t>Menu</a:t></a:r></a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let layout = parse_text_body_layout(&doc.root);
        assert_eq!(layout.v_align, TextBodyVAlign::Middle);
        assert_eq!(layout.text_align, Some(TextAlignCss::Center));
        assert!((layout.inset_left_px - DEFAULT_BODY_INSET_LR_PX).abs() < 0.01);
    }

    // Catches: keyframes title shapes with a:spAutoFit never queue ScrollHeight resize.
    #[test]
    fn sp_autofit_body_pr_parses_as_shrink() {
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr><a:spAutoFit/></a:bodyPr>
              <a:p><a:r><a:t>Title</a:t></a:r></a:p>
            </p:txBody>"#,
        )
        .unwrap();
        assert_eq!(parse_body_autofit(&doc.root), Some(TextAutoFitMode::Shrink));
    }

    // Catches: normAutofit fontScale not rounded like upstream (53.33px×0.7 must paint 37px).
    #[test]
    fn norm_autofit_font_scale_rounds_px_product() {
        let scaled = scale_font_size_for_autofit(53.33, 0.7);
        assert!((scaled - 37.0).abs() < 0.01);
        let px_28 = 28.0 * PT_TO_PX;
        let scaled_625 = scale_font_size_for_autofit(px_28, 0.625);
        assert!((scaled_625 - 23.0).abs() < 0.01);
    }

    // Catches: ruby runs flattened to `p.text_content()` so annotation duplicates base text in paint.
    #[test]
    fn underline_words_ruby_tab_fixture_paint_runs() {
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr wrap="none"><a:noAutofit/></a:bodyPr>
              <a:p><a:r><a:rPr lang="ja-JP" sz="2400" u="words"/><a:ruby>
                <a:rubyPr algn="ctr" hps="1200"/>
                <a:rt><a:r><a:rPr lang="ja-JP" sz="1200"/><a:t>あるふぁべと</a:t></a:r></a:rt>
                <a:rubyBase><a:r><a:rPr lang="en-US" sz="2400" u="words"/><a:t>ALFA BETO</a:t></a:r></a:rubyBase>
              </a:ruby></a:r></a:p>
              <a:p><a:pPr><a:tabLst><a:tab pos="2743200" algn="l"/></a:tabLst></a:pPr>
              <a:r><a:rPr lang="en-US" sz="2400" u="words"/><a:t>GAMA DELTO	EPSI</a:t></a:r></a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let paras = parse_text_paint_paragraphs(&doc.root);
        assert_eq!(paras.len(), 2);
        assert_eq!(paras[0].runs.len(), 1);
        assert_eq!(paras[0].runs[0].text, "ALFA BETO");
        assert!(paras[0].runs[0].underline);
        assert_eq!(
            paras[0].runs[0]
                .ruby
                .as_ref()
                .map(|r| r.annotation.as_str()),
            Some("あるふぁべと")
        );
        assert_eq!(paras[1].tab_stops.len(), 1);
        assert!((paras[1].tab_stops[0].position_px - 288.0).abs() < 0.1);
        assert!(paras[1].runs[0].text.contains('\t'));
    }

    // Catches: vertOverflow clip leaving a half line visible when only overflow:hidden is used.
    #[test]
    fn vert_overflow_clip_inset_matches_upstream() {
        let clip = resolve_vert_overflow_clip_lines(100.0, 5.0, 24.0);
        assert_eq!(clip.as_deref(), Some("inset(0 0 9px 0)"));
    }

    // Catches: subtitle/body placeholders skip txStyle lnSpc so line-height stays 1.2 not 0.9×1.2.
    #[test]
    fn placeholder_subtitle_inherits_tx_style_line_spacing() {
        use crate::level_style::{LevelStylesMap, PlaceholderTextLevelStyle};
        let mut map = LevelStylesMap::new();
        map.insert(
            0,
            PlaceholderTextLevelStyle {
                line_spacing_multiplier: Some(0.9),
                ..PlaceholderTextLevelStyle::default()
            },
        );
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr/>
              <a:p><a:r><a:rPr lang="en-US"/><a:t>Subtitle line</a:t></a:r></a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let ctx = TextPaintListStyleCtx {
            own_tx_body: Some(&doc.root),
            inherited_tx_body: None,
            is_body_placeholder: false,
            effective_level_styles: Some(&map),
            presentation_level_styles: None,
            font_scheme: None,
            space_first_last: false,
            compat_line_spacing: false,
            line_spacing_reduction: None,
            inherited_field_type: None,
            placeholder_type: Some("subTitle".to_owned()),
        };
        let paras = parse_text_paint_paragraphs_with_list_styles(&doc.root, Some(&ctx));
        assert_eq!(paras[0].line_height_css.as_deref(), Some("1.08"));
    }

    // Catches: a paragraph's space-before put under it, so bullets 1 and 2 touch and the last one floats above the box's end.
    #[test]
    fn space_before_goes_above_its_paragraph() {
        let gaps = |body: &str, space_first_last: bool| -> Vec<(Option<f64>, Option<f64>)> {
            let doc = parse_xml_str(&format!(
                r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:bodyPr/>{body}</p:txBody>"#
            ))
            .unwrap();
            let ctx = TextPaintListStyleCtx {
                own_tx_body: Some(&doc.root),
                inherited_tx_body: None,
                is_body_placeholder: false,
                effective_level_styles: None,
                presentation_level_styles: None,
                font_scheme: None,
                space_first_last,
                compat_line_spacing: false,
                line_spacing_reduction: None,
                inherited_field_type: None,
                placeholder_type: None,
            };
            parse_text_paint_paragraphs_with_list_styles(&doc.root, Some(&ctx))
                .iter()
                .map(|p| (p.margin_top_px, p.margin_bottom_px))
                .collect()
        };
        let para = |before: u32, after: u32| {
            format!(
                r#"<a:p><a:pPr><a:spcBef><a:spcPts val="{before}"/></a:spcBef><a:spcAft><a:spcPts val="{after}"/></a:spcAft></a:pPr><a:r><a:t>x</a:t></a:r></a:p>"#
            )
        };
        // 3 pt = 4 px, 6 pt = 8 px, 9 pt = 12 px, 12 pt = 16 px.
        let body = para(300, 600) + &para(900, 0) + &para(1200, 300);
        assert_eq!(
            gaps(&body, false),
            [(None, Some(20.0)), (None, Some(16.0)), (None, None)]
        );
        assert_eq!(
            gaps(&body, true),
            [
                (Some(4.0), Some(20.0)),
                (None, Some(16.0)),
                (None, Some(4.0))
            ]
        );
    }

    // Catches: compatLnSpc bodies keeping DEFAULT 1.2 instead of legacy 1.0.
    #[test]
    fn compat_ln_spc_without_spc_pct_uses_line_height_one() {
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr compatLnSpc="1"/>
              <a:p><a:r><a:rPr lang="en-US"/><a:t>Title</a:t></a:r></a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let ctx = TextPaintListStyleCtx {
            own_tx_body: Some(&doc.root),
            inherited_tx_body: None,
            is_body_placeholder: false,
            effective_level_styles: None,
            presentation_level_styles: None,
            font_scheme: None,
            space_first_last: false,
            compat_line_spacing: true,
            line_spacing_reduction: None,
            inherited_field_type: None,
            placeholder_type: Some("title".to_owned()),
        };
        let paras = parse_text_paint_paragraphs_with_list_styles(&doc.root, Some(&ctx));
        assert_eq!(paras[0].line_height_css.as_deref(), Some("1"));
    }

    // Catches: slide-number/date `a:fld` runs dropped from paint paragraphs so hf chrome is blank.
    #[test]
    fn field_runs_become_paint_runs() {
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr/>
              <a:p><a:fld type="slidenum"><a:rPr lang="en-US"/><a:t>1</a:t></a:fld></a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let paras = parse_text_paint_paragraphs(&doc.root);
        assert_eq!(paras.len(), 1);
        assert_eq!(paras[0].runs.len(), 1);
        assert_eq!(paras[0].runs[0].text, "1");
    }

    // Catches: `a:br` between runs collapsed so multi-line Arial Black text paints on one line.
    #[test]
    fn a_br_soft_break_becomes_line_break_run() {
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr/><a:p>
                <a:r><a:rPr><a:latin typeface="Arial Black"/></a:rPr><a:t>line one</a:t></a:r>
                <a:br><a:rPr><a:latin typeface="Arial Black"/></a:rPr></a:br>
                <a:r><a:rPr><a:latin typeface="Arial Black"/></a:rPr><a:t>line two</a:t></a:r>
              </a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let paras = parse_text_paint_paragraphs(&doc.root);
        assert_eq!(paras[0].runs.len(), 3);
        assert!(paras[0].runs[1].line_break);
    }

    // Catches: `a:pPr/@rtl` paragraphs painted as one LTR `<p>` so Arabic/Hebrew slides miss the gate.
    #[test]
    fn bidi_fixture_paragraph_rtl_and_runs() {
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr/>
              <a:p><a:pPr algn="r" rtl="1"/><a:r><a:rPr lang="ar-SA"/><a:t>مرحبا</a:t></a:r></a:p>
              <a:p><a:pPr algn="l"/><a:r><a:rPr lang="en-US"/><a:t>Hello </a:t></a:r>
              <a:r><a:rPr lang="he-IL"/><a:t>שלום</a:t></a:r></a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let paras = parse_text_paint_paragraphs(&doc.root);
        assert_eq!(paras.len(), 2);
        assert_eq!(paras[0].rtl, Some(true));
        assert_eq!(paras[0].align, Some(TextAlignCss::Right));
        assert_eq!(paras[1].runs.len(), 2);
        assert_eq!(paras[1].rtl, None);
    }

    // Catches: a:rPr/a:noFill must not leave solid inherited fill.
    #[test]
    fn hollow_text_no_fill_overrides_inherited_color() {
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr/>
              <a:p><a:r><a:rPr lang="en-US"><a:noFill/><a:ln w="19050"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:ln></a:rPr><a:t>Hollow</a:t></a:r></a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let paras = parse_text_paint_paragraphs(&doc.root);
        assert_eq!(paras.len(), 1);
        assert_eq!(paras[0].runs.len(), 1);
        assert_eq!(
            paras[0].runs[0].run_text_color,
            Some("transparent".to_string())
        );
    }

    // Catches: trailing a:p with only empty <a:t/> (no a:br) still painted under height=0+anchor=ctr.
    #[test]
    fn trailing_empty_paragraphs_trimmed() {
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr/>
              <a:p><a:r><a:rPr lang="en-US"/><a:t>Content</a:t></a:r></a:p>
              <a:p><a:r><a:rPr lang="en-US" sz="1000"/><a:t></a:t></a:r><a:endParaRPr sz="1000"/></a:p>
              <a:p><a:r><a:rPr lang="en-US" sz="1800"/><a:t></a:t></a:r><a:endParaRPr sz="1800"/></a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let paras = parse_text_paint_paragraphs(&doc.root);
        assert_eq!(
            paras.len(),
            1,
            "Trailing empty-run paragraphs should be trimmed"
        );
        assert_eq!(paras[0].runs[0].text, "Content");
    }

    // Catches: a:br blank lines dropped by hasContent (poi-with_japanese Rectangle 3 p27/p28).
    #[test]
    fn trailing_soft_break_paragraphs_kept() {
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr/>
              <a:p><a:r><a:rPr lang="en-US"/><a:t>Content</a:t></a:r></a:p>
              <a:p><a:r><a:t></a:t></a:r><a:br><a:rPr sz="1100"/></a:br><a:endParaRPr sz="1100"/></a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let paras = parse_text_paint_paragraphs(&doc.root);
        assert_eq!(
            paras.len(),
            2,
            "Trailing a:br paragraphs must survive like TS hasContent"
        );
        assert!(paras[1].runs.iter().any(|r| r.line_break));
    }

    // Catches: interior empty paragraphs kept between content (real vertical spacing).
    #[test]
    fn interior_empty_paragraphs_preserved() {
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr/>
              <a:p><a:r><a:rPr lang="en-US"/><a:t>Line 1</a:t></a:r></a:p>
              <a:p/>
              <a:p><a:r><a:rPr lang="en-US"/><a:t>Line 2</a:t></a:r></a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let paras = parse_text_paint_paragraphs(&doc.root);
        assert_eq!(
            paras.len(),
            3,
            "Interior empty paragraphs should be preserved"
        );
        assert_eq!(paras[0].runs[0].text, "Line 1");
        assert!(paras[1].runs.is_empty());
        assert_eq!(paras[2].runs[0].text, "Line 2");
    }

    // Catches: a:rPr/@baseline=30000 not mapped to superscript (poi-with_japanese "superscript" run).
    #[test]
    fn baseline_positive_is_super() {
        assert_eq!(resolve_baseline_shift(Some(30_000)), Some("super"));
        assert_eq!(resolve_baseline_shift(Some(1)), Some("super"));
    }

    // Catches: a:rPr/@baseline=-30000 not mapped to subscript (poi-with_japanese "subscript" run).
    #[test]
    fn baseline_negative_is_sub() {
        assert_eq!(resolve_baseline_shift(Some(-30_000)), Some("sub"));
        assert_eq!(resolve_baseline_shift(Some(-1)), Some("sub"));
    }

    // Catches: missing/zero baseline spuriously applying vertical-align.
    #[test]
    fn baseline_zero_or_absent_is_none() {
        assert_eq!(resolve_baseline_shift(Some(0)), None);
        assert_eq!(resolve_baseline_shift(None), None);
    }

    // Catches: baseline attribute not flowing onto TextPaintRun (paint never sees super/sub).
    #[test]
    fn baseline_attr_parsed_onto_paint_run() {
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr/>
              <a:p>
                <a:r><a:rPr lang="en-US" sz="1100" baseline="30000"/><a:t>up</a:t></a:r>
                <a:r><a:rPr lang="en-US" sz="1100" baseline="-30000"/><a:t>down</a:t></a:r>
              </a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let paras = parse_text_paint_paragraphs(&doc.root);
        assert_eq!(paras[0].runs[0].baseline_shift, Some("super"));
        assert_eq!(paras[0].runs[1].baseline_shift, Some("sub"));
    }

    // Catches: a run's a:highlight and a:rPr/@spc never reaching the paint run, so a highlighted or spaced word paints
    // like plain text (the editor writes both, and the viewer must show them).
    #[test]
    fn highlight_and_spacing_parsed_onto_paint_run() {
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr/>
              <a:p>
                <a:r><a:rPr lang="en-US" spc="300"><a:highlight><a:srgbClr val="ffff00"/></a:highlight></a:rPr><a:t>loose</a:t></a:r>
                <a:r><a:rPr lang="en-US" spc="0"><a:highlight><a:schemeClr val="accent1"/></a:highlight></a:rPr><a:t>plain</a:t></a:r>
              </a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let paras = parse_text_paint_paragraphs(&doc.root);
        assert_eq!(paras[0].runs[0].run_spacing_hundredths, Some(300));
        assert_eq!(paras[0].runs[0].run_highlight.as_deref(), Some("#FFFF00"));
        assert_eq!(paras[0].runs[1].run_spacing_hundredths, None);
        assert_eq!(paras[0].runs[1].run_highlight, None);
    }

    fn bullet_ctx<'a>(
        doc: &'a nitro_xml_opc::xml::Document,
        levels: Option<&'a crate::level_style::LevelStylesMap>,
    ) -> TextPaintListStyleCtx<'a> {
        TextPaintListStyleCtx {
            own_tx_body: Some(&doc.root),
            inherited_tx_body: None,
            is_body_placeholder: false,
            effective_level_styles: levels,
            presentation_level_styles: None,
            font_scheme: None,
            space_first_last: false,
            compat_line_spacing: false,
            line_spacing_reduction: None,
            inherited_field_type: None,
            placeholder_type: None,
        }
    }

    // Catches: shape text painting every bullet at the text's size, in the list style's font and colour, whatever the
    // paragraph's own a:buSzPct, a:buFont and a:buClr say (only table cells honoured them), or a paragraph that sets
    // one of the three losing the other two the list style gives it.
    #[test]
    fn shape_bullet_takes_size_font_and_colour_from_the_paragraph_over_the_list_style() {
        use crate::level_style::{LevelStylesMap, PlaceholderTextLevelStyle};
        let mut levels = LevelStylesMap::new();
        levels.insert(
            0,
            PlaceholderTextLevelStyle {
                bullet_font_family: Some("Wingdings".to_owned()),
                bullet_color_hex: Some("#112233".to_owned()),
                bullet_size_pct: Some(80.0),
                ..PlaceholderTextLevelStyle::default()
            },
        );
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr/>
              <a:p><a:pPr><a:buClr><a:srgbClr val="FF0000"/></a:buClr><a:buSzPct val="150000"/><a:buFont typeface="Arial"/><a:buChar char="&#8226;"/></a:pPr><a:r><a:t>own</a:t></a:r></a:p>
              <a:p><a:pPr><a:buSzPct val="120000"/><a:buChar char="&#8226;"/></a:pPr><a:r><a:t>size only</a:t></a:r></a:p>
              <a:p><a:pPr><a:buChar char="&#8226;"/></a:pPr><a:r><a:t>list style</a:t></a:r></a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let ctx = bullet_ctx(&doc, Some(&levels));
        let paras = parse_text_paint_paragraphs_with_list_styles(&doc.root, Some(&ctx));
        let look = |p: &TextPaintParagraph| {
            (
                p.bullet_size_pct,
                p.bullet_font_family.clone(),
                p.bullet_text_color.clone(),
            )
        };
        assert_eq!(
            look(&paras[0]),
            (
                Some(150.0),
                Some("Arial".to_owned()),
                Some("#FF0000".to_owned())
            )
        );
        assert_eq!(
            look(&paras[1]),
            (
                Some(120.0),
                Some("Wingdings".to_owned()),
                Some("#112233".to_owned())
            )
        );
        assert_eq!(
            look(&paras[2]),
            (
                Some(80.0),
                Some("Wingdings".to_owned()),
                Some("#112233".to_owned())
            )
        );
    }

    // Catches: an empty bulleted paragraph (the new line right after Enter in a list) having no marker to show while the text
    // is edited, or one that paints at rest (which would grow every text body by a blank line).
    #[test]
    fn empty_bulleted_paragraphs_keep_their_marker_for_editing_only() {
        let doc = parse_xml_str(
            r#"<p:txBody xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
              <a:bodyPr/>
              <a:p><a:pPr marL="342900" indent="-342900"><a:buChar char="&#8226;"/></a:pPr><a:r><a:t>first</a:t></a:r></a:p>
              <a:p><a:pPr marL="342900" indent="-342900"><a:buChar char="&#8226;"/></a:pPr></a:p>
              <a:p><a:pPr marL="342900" indent="-342900"><a:buChar char="&#8226;"/></a:pPr><a:r><a:t>third</a:t></a:r></a:p>
              <a:p><a:pPr marL="342900" indent="-342900"><a:buChar char="&#8226;"/></a:pPr></a:p>
            </p:txBody>"#,
        )
        .unwrap();
        let ctx = bullet_ctx(&doc, None);
        let body = parse_text_paint_body(&doc.root, Some(&ctx));
        assert_eq!(
            body.paragraphs.len(),
            3,
            "the trailing empty paragraph is not painted at rest"
        );
        assert!(body.paragraphs[1].bullet_marker.is_none());
        let middle = body.paragraphs[1]
            .edit_marker
            .as_ref()
            .expect("the empty middle paragraph has an edit marker");
        assert_eq!(middle.text, "\u{2022}");
        assert_eq!(middle.text_indent_px, Some(-36.0));
        assert_eq!(body.edit_tail.len(), 1);
        assert!(body.edit_tail[0].edit_marker.is_some());
    }
}
