// SPDX-License-Identifier: MIT
//! Word's Home tab over a selection: every command acts on the characters or the paragraphs between two positions, in
//! the body and in table cells, whichever end the selection was dragged from.
//!
//! [`Command::parse`] reads a ribbon id (`home.line-spacing`, argument `1.15`); [`Command::apply`] changes the host. The
//! caller wraps it in one undo step.

use std::collections::HashSet;

use nitro_xml_opc::drawingml::{hsl_to_rgb, rgb_to_hsl};
use nitro_xml_opc::edit::EditError;
use serde_json::{json, Map, Value};

use super::format::{
    self, resolved_run, run_font_pt, step_office_font_pt, CHAR_SPACING_LIMIT_TWIPS,
    CHAR_SPACING_STEP_TWIPS, INDENT_STEP_TWIPS, LINE_SINGLE, PARAGRAPH_BORDER_SPACE,
    PARAGRAPH_BORDER_SZ, TEXT_SCALE_MAX_PERCENT, TEXT_SCALE_MIN_PERCENT, TEXT_SCALE_STEP_PERCENT,
};
use super::host::{CellPath, DocxHost};
use super::multilevel::{clear_multilevel, set_multilevel, Multilevel};
use super::numbering::{paragraph_list, paragraph_list_kind, remove_list, set_list, ListStyle};
use super::range_format::{split_out_runs, text_of};
use super::restore_format::{DIRECT_RUN_PROPERTY_KEYS, PARAGRAPH_FORMAT_KEYS};
use super::text::{delete_text, insert_text};

/// A paragraph index ([`DocxHost::cell_path`]) and a byte offset in its text.
pub type Pos = (usize, usize);

/// What a selection covers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Span {
    /// `(paragraph, start, end)` of the selected text of each paragraph, empty ones left out.
    pub slices: Vec<(usize, usize, usize)>,
    /// Every paragraph the selection touches.
    pub paragraphs: Vec<usize>,
    /// Whether whole paragraphs are selected: more than one, or all the text of one.
    pub whole: bool,
}

fn paragraph_text(p: &Value) -> String {
    let runs = p.get("runs").and_then(Value::as_array);
    runs.into_iter().flatten().filter_map(text_of).collect()
}

impl Span {
    /// The text between two positions given in either order. A paragraph the selection only reaches the start of is not
    /// part of it (Word).
    pub fn between(host: &DocxHost, a: Pos, b: Pos) -> Self {
        let place = |p: Pos| match host.cell_path(p.0) {
            Some(c) => (c.block, 1, c.row, c.col, c.para, p.1),
            None => (p.0, 0, 0, 0, 0, p.1),
        };
        let (from, to) = if place(a) <= place(b) { (a, b) } else { (b, a) };
        let (top, end) = (place(from).0, place(to).0);
        let mut all = Vec::new();
        for block in top..=end.min(host.blocks.len().saturating_sub(1)) {
            let is_table = host.blocks[block].get("type").and_then(Value::as_str) == Some("table");
            if !is_table {
                all.push(block);
                continue;
            }
            let first = host.cell_index(CellPath {
                block,
                row: 0,
                col: 0,
                para: 0,
            });
            if let Some(first) = first {
                let count: usize = super::host::table_cells(&host.blocks[block])
                    .iter()
                    .map(|c| c.2)
                    .sum();
                all.extend(first..first + count);
            }
        }
        let at = |p: Pos| all.iter().position(|&i| i == p.0);
        let (Some(i), Some(j)) = (at(from), at(to)) else {
            return Self::default();
        };
        let mut span = Self::default();
        for &p in &all[i..=j] {
            let Ok(block) = host.paragraph(p) else {
                continue;
            };
            let len = paragraph_text(block).len();
            let start = if p == from.0 { from.1.min(len) } else { 0 };
            let stop = if p == to.0 { to.1.min(len) } else { len };
            if p == to.0 && p != from.0 && to.1 == 0 && len > 0 {
                continue;
            }
            span.paragraphs.push(p);
            if start < stop {
                span.slices.push((p, start, stop));
            }
            span.whole |= start == 0 && stop == len;
        }
        span.whole |= span.paragraphs.len() > 1;
        span
    }

    /// One whole paragraph.
    pub fn paragraph(host: &DocxHost, p: usize) -> Self {
        let len = host.paragraph(p).map_or(0, |b| paragraph_text(b).len());
        Self {
            slices: if len > 0 {
                vec![(p, 0, len)]
            } else {
                Vec::new()
            },
            paragraphs: vec![p],
            whole: true,
        }
    }

    /// Without the paragraphs the writer cannot rewrite, so that one of them does not refuse the rest of a long
    /// selection. When it is all there is, it stays and the writer says why.
    fn writable(mut self, host: &DocxHost) -> Self {
        if self.paragraphs.len() < 2 {
            return self;
        }
        let refused = crate::write::unrewritable_ids(host);
        let ok = |p: usize| {
            let id = host
                .blocks
                .get(p)
                .and_then(|b| b.get("id"))
                .and_then(Value::as_str);
            !id.is_some_and(|id| refused.contains(id))
        };
        let refused: HashSet<usize> = self
            .paragraphs
            .iter()
            .copied()
            .filter(|&p| !ok(p))
            .collect();
        if !refused.is_empty() && refused.len() < self.paragraphs.len() {
            self.paragraphs.retain(|p| !refused.contains(p));
            self.slices.retain(|s| !refused.contains(&s.0));
        }
        self
    }
}

/// A colour a picker sent: the hex the page shows, and the theme colour it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Color {
    pub hex: String,
    pub theme: Option<Value>,
}

/// The theme's ten palette colours, Background 1 to Accent 6, as `RRGGBB`; `None` without a full theme.
pub fn theme_palette(theme: Option<&Value>) -> Option<Vec<String>> {
    PALETTE
        .iter()
        .map(|(_, token)| theme_hex(theme?, token))
        .collect()
}

/// The picker's name for each palette column, and Word's (`ST_ThemeColor`).
const PALETTE: [(&str, &str); 10] = [
    ("bg1", "background1"),
    ("tx1", "text1"),
    ("bg2", "background2"),
    ("tx2", "text2"),
    ("accent1", "accent1"),
    ("accent2", "accent2"),
    ("accent3", "accent3"),
    ("accent4", "accent4"),
    ("accent5", "accent5"),
    ("accent6", "accent6"),
];

fn theme_hex(theme: &Value, token: &str) -> Option<String> {
    let hex = crate::theme_color::resolve_theme_color_reference(&json!({ "token": token }), theme)?;
    let hex = hex.trim_start_matches('#').to_ascii_uppercase();
    (hex.len() == 6).then_some(hex)
}

fn channels(hex: &str) -> Option<[f64; 3]> {
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let part = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok().map(f64::from);
    Some([part(0)?, part(2)?, part(4)?])
}

impl Color {
    /// `RRGGBB`, `#RRGGBB`, or `scheme:<slot>[:<lumMod>[:<lumOff>]]` in thousandths of a percent.
    pub fn parse(arg: &str, theme: Option<&Value>) -> Result<Self, String> {
        let bad = || format!("color_invalid: \"{arg}\" is not a colour; use RRGGBB");
        let Some(scheme) = arg.strip_prefix("scheme:") else {
            let hex = arg.trim().trim_start_matches('#').to_ascii_uppercase();
            channels(&hex).ok_or_else(bad)?;
            return Ok(Self { hex, theme: None });
        };
        let mut parts = scheme.split(':');
        let slot = parts.next().unwrap_or("");
        let (_, token) = PALETTE.iter().find(|(s, _)| *s == slot).ok_or_else(bad)?;
        let base = theme
            .and_then(|t| theme_hex(t, token))
            .ok_or_else(|| "color_no_theme: the document has no theme colours".to_string())?;
        let mut fraction = || -> Result<Option<f64>, String> {
            match parts.next() {
                None => Ok(None),
                Some(n) => n
                    .parse::<f64>()
                    .ok()
                    .filter(|n| (0.0..=100_000.0).contains(n))
                    .map(|n| Some(n / 100_000.0))
                    .ok_or_else(bad),
            }
        };
        let (scale, offset) = (fraction()?, fraction()?);
        let mut reference = json!({ "token": token });
        let Some(scale) = scale else {
            return Ok(Self {
                hex: base,
                theme: Some(reference),
            });
        };
        // Lighter is a tint (the part of the colour that is left), darker a shade.
        let key = if offset.is_some_and(|o| o > 0.0) {
            "tint"
        } else {
            "shade"
        };
        reference[key] = json!((scale * 255.0).round() / 255.0);
        let [r, g, b] = channels(&base).ok_or_else(bad)?;
        let hsl = rgb_to_hsl(r, g, b);
        let l = (hsl.l * scale + offset.unwrap_or(0.0)).clamp(0.0, 1.0);
        let (r, g, b) = hsl_to_rgb(hsl.h, hsl.s, l, f64::round, true);
        Ok(Self {
            hex: format!("{:02X}{:02X}{:02X}", r as u8, g as u8, b as u8),
            theme: Some(reference),
        })
    }
}

/// Word's fifteen highlighter colours: `w:highlight` holds a name, the picker sends a hex.
const HIGHLIGHTS: &[(&str, &str)] = &[
    ("FFFF00", "yellow"),
    ("00FF00", "green"),
    ("00FFFF", "cyan"),
    ("FF00FF", "magenta"),
    ("0000FF", "blue"),
    ("FF0000", "red"),
    ("000080", "darkBlue"),
    ("008080", "darkCyan"),
    ("008000", "darkGreen"),
    ("800080", "darkMagenta"),
    ("800000", "darkRed"),
    ("808000", "darkYellow"),
    ("808080", "darkGray"),
    ("C0C0C0", "lightGray"),
    ("000000", "black"),
];

fn highlight_name(arg: &str) -> Result<&'static str, String> {
    let hex = arg.trim().trim_start_matches('#');
    HIGHLIGHTS
        .iter()
        .find(|(h, name)| h.eq_ignore_ascii_case(hex) || *name == arg)
        .map(|(_, name)| *name)
        .ok_or_else(|| {
            format!("highlight_invalid: \"{arg}\" is not one of Word's fifteen highlight colours")
        })
}

/// The list in Home > Change Case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Sentence,
    Lower,
    Upper,
    EachWord,
    Toggle,
}

/// What Home > Format Painter picked up.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Painted {
    /// The run's look with its styles worked in.
    run: Map<String, Value>,
    /// The paragraph's own properties, when the pick was a whole paragraph or a bare caret.
    paragraph: Option<Map<String, Value>>,
}

impl Painted {
    /// Whether it carries a paragraph's format too.
    pub fn is_paragraph(&self) -> bool {
        self.paragraph.is_some()
    }
}

/// Which lines a Borders entry sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lines {
    None,
    Side(&'static str),
    Outside,
    Inside,
    All,
}

/// A Home command, read from its ribbon id.
#[derive(Debug, Clone)]
pub enum Command {
    /// Bold, italic and the like: off when all the text has it, else on.
    Toggle(&'static str),
    /// Subscript or superscript, the same way.
    Script(&'static str),
    DoubleUnderline,
    UnderlineStyle(String),
    /// Run properties; `null` takes one away.
    Run(Map<String, Value>),
    /// Highlight and Font Color with no value: on, or off when all the text has it.
    RunOrOff(&'static str, Value),
    FontStep(bool),
    SpacingStep(i64),
    ScaleStep(i64),
    ClearFormat,
    AutoColor,
    ChangeCase(Case),
    Paint(Painted),
    Align(&'static str),
    /// Bullets or numbers on, off when every paragraph has that kind already.
    ToggleList(bool),
    List(ListStyle),
    Multilevel(Option<Multilevel>),
    NoList,
    /// Increase / Decrease Indent (`true`: the left side), in twips. A list item moves a level.
    Indent(bool, i64),
    /// Paragraph properties; `null` takes one away.
    Paragraph(Map<String, Value>),
    /// A button that turns one paragraph property on and off (`home.space-before`): what the first paragraph becomes, all do.
    Same(
        fn(&mut DocxHost, usize) -> Result<(), EditError>,
        &'static [&'static str],
    ),
    Borders(Lines),
    Style(String),
}

const SPACING: &[&str] = &["lineSpacingTwips", "lineSpacingRule"];
const FIRST_LINE: &[&str] = &["firstLineTwips", "hangingTwips"];

fn obj(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(o) => o,
        _ => Map::new(),
    }
}

fn number(what: &str, raw: &str, low: f64, high: f64) -> Result<f64, String> {
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|n| (low..=high).contains(n))
        .ok_or_else(|| {
            format!(
                "{what}_invalid: \"{}\" is not from {low} to {high}",
                raw.trim()
            )
        })
}

/// Points to twips.
fn twips(pt: f64) -> i64 {
    (pt * 20.0).round() as i64
}

impl Command {
    /// The command behind `name` (`home.bold`) with its argument; `None` for an id that is not one of these.
    pub fn parse(
        name: &str,
        arg: Option<&str>,
        theme: Option<&Value>,
    ) -> Option<Result<Self, String>> {
        let id = match name {
            "bold" | "italic" | "underline" => name,
            "strike" => "strikethrough",
            _ => name.strip_prefix("home.")?,
        };
        Some(Ok(match (id, arg) {
            ("bold", None) => Self::Toggle("bold"),
            ("italic", None) => Self::Toggle("italic"),
            ("underline", None) => Self::Toggle("underline"),
            ("strikethrough", None) => Self::Toggle("strike"),
            ("double-strike", None) => Self::Toggle("doubleStrike"),
            ("caps", None) => Self::Toggle("caps"),
            ("small-caps", None) => Self::Toggle("smallCaps"),
            ("hidden", None) => Self::Toggle("vanish"),
            ("subscript", None) => Self::Script("subscript"),
            ("superscript", None) => Self::Script("superscript"),
            ("double-underline", None) => Self::DoubleUnderline,
            ("underline", Some(style)) => match style {
                "none" => Self::Run(obj(json!({ "underline": false, "underlineStyle": null }))),
                "single" | "words" | "double" | "thick" | "dotted" | "dash" | "dotdash"
                | "dotdotdash" | "wave" => Self::UnderlineStyle(style.to_owned()),
                _ => {
                    return Some(Err(format!(
                        "underline_invalid: \"{style}\" is not an underline"
                    )))
                }
            },
            ("font-name", Some(face)) => {
                let face = face.trim();
                if face.is_empty() {
                    return Some(Err(
                        "font_name_empty: name a font, for example home.font-name=Arial".into(),
                    ));
                }
                if face.chars().count() > 64 || face.chars().any(char::is_control) {
                    return Some(Err(format!(
                        "font_name_invalid: \"{face}\" is not a font name"
                    )));
                }
                Self::Run(obj(json!({ "fontFamily": face, "fontTheme": null })))
            }
            ("font-size", Some(size)) => match number("font_size", size, 1.0, 1638.0) {
                Ok(pt) => Self::Run(obj(json!({ "fontSize": (pt * 2.0).round() / 2.0 }))),
                Err(_) => {
                    return Some(Err(format!(
                        "font_size_invalid: \"{}\" is not a size from 1 to 1638",
                        size.trim()
                    )))
                }
            },
            ("grow-font", None) => Self::FontStep(true),
            ("shrink-font", None) => Self::FontStep(false),
            ("expand-spacing", None) => Self::SpacingStep(CHAR_SPACING_STEP_TWIPS),
            ("condense-spacing", None) => Self::SpacingStep(-CHAR_SPACING_STEP_TWIPS),
            ("scale-up", None) => Self::ScaleStep(TEXT_SCALE_STEP_PERCENT),
            ("scale-down", None) => Self::ScaleStep(-TEXT_SCALE_STEP_PERCENT),
            ("char-spacing", Some(pt)) => match number("char_spacing", pt, -1584.0, 1584.0) {
                Ok(pt) => Self::Run(obj(json!({ "characterSpacingTwips": twips(pt) }))),
                Err(e) => return Some(Err(e)),
            },
            ("highlight", None) => Self::RunOrOff("highlight", json!("yellow")),
            ("highlight", Some("none")) => Self::Run(obj(json!({ "highlight": null }))),
            ("highlight", Some(color)) => match highlight_name(color) {
                Ok(name) => Self::Run(obj(json!({ "highlight": name }))),
                Err(e) => return Some(Err(e)),
            },
            ("font-color", None) => {
                Self::Run(obj(json!({ "color": "#C00000", "colorTheme": null })))
            }
            ("font-color", Some("auto" | "none")) => Self::AutoColor,
            ("font-color", Some(color)) => match Color::parse(color, theme) {
                Ok(c) => Self::Run(obj(
                    json!({ "color": format!("#{}", c.hex), "colorTheme": c.theme }),
                )),
                Err(e) => return Some(Err(e)),
            },
            ("clear-format", None) => Self::ClearFormat,
            ("change-case", Some(mode)) => Self::ChangeCase(match mode {
                "sentence" => Case::Sentence,
                "lower" => Case::Lower,
                "upper" => Case::Upper,
                "each-word" => Case::EachWord,
                "toggle" => Case::Toggle,
                _ => {
                    return Some(Err(format!(
                        "change_case_invalid: \"{mode}\" is not a case"
                    )))
                }
            }),
            ("align-left", None) => Self::Align("left"),
            ("align-center", None) => Self::Align("center"),
            ("align-right", None) => Self::Align("right"),
            ("align-justify", None) => Self::Align("justify"),
            ("bullets", None) => Self::ToggleList(true),
            ("numbering", None) => Self::ToggleList(false),
            ("bullets" | "numbering", Some("none")) => Self::NoList,
            ("bullets" | "numbering", Some(style)) => match ListStyle::named(style) {
                Some(style) => Self::List(style),
                None => {
                    return Some(Err(format!(
                        "list_invalid: \"{style}\" is not in the gallery"
                    )))
                }
            },
            ("multilevel", Some("none")) => Self::Multilevel(None),
            ("multilevel", Some(list)) => match Multilevel::parse(list) {
                Ok(list) => Self::Multilevel(Some(list)),
                Err(e) => return Some(Err(e)),
            },
            ("indent", None) => Self::Indent(true, INDENT_STEP_TWIPS),
            ("outdent", None) => Self::Indent(true, -INDENT_STEP_TWIPS),
            ("indent-right", None) => Self::Indent(false, INDENT_STEP_TWIPS),
            ("outdent-right", None) => Self::Indent(false, -INDENT_STEP_TWIPS),
            ("line-spacing", None) => Self::Same(format::cycle_line_spacing, SPACING),
            ("line-spacing-single", None) => lines(1.0),
            ("line-spacing-1-5", None) => lines(1.5),
            ("line-spacing-double", None) => lines(2.0),
            ("line-spacing", Some(n)) => match number("line_spacing", n, 0.06, 132.0) {
                Ok(n) => lines(n),
                Err(e) => return Some(Err(e)),
            },
            ("space-before", None) => Self::Same(
                |h, p| format::toggle_paragraph_space(h, p, "spacingBeforeTwips"),
                &["spacingBeforeTwips"],
            ),
            ("space-after", None) => Self::Same(
                |h, p| format::toggle_paragraph_space(h, p, "spacingAfterTwips"),
                &["spacingAfterTwips"],
            ),
            ("hanging-indent", None) => Self::Same(format::toggle_hanging_indent, FIRST_LINE),
            ("first-line", None) => Self::Same(format::toggle_first_line_indent, FIRST_LINE),
            ("page-break-before", None) => {
                Self::Same(format::toggle_page_break_before, &["pageBreakBefore"])
            }
            ("shading", None) => Self::Same(format::toggle_paragraph_shading, &["shadingFill"]),
            ("shading", Some("none")) => Self::Paragraph(obj(json!({ "shadingFill": "" }))),
            ("shading", Some(color)) => match Color::parse(color, theme) {
                Ok(c) => Self::Paragraph(obj(json!({ "shadingFill": format!("#{}", c.hex) }))),
                Err(e) => return Some(Err(e)),
            },
            ("border-double", None) => {
                Self::Same(format::toggle_paragraph_double_border, &["borders"])
            }
            ("border-dash", None) => {
                Self::Same(format::toggle_paragraph_dashed_border, &["borders"])
            }
            ("border-dot", None) => {
                Self::Same(format::toggle_paragraph_dotted_border, &["borders"])
            }
            ("border-bottom", None) => Self::Borders(Lines::Side("bottom")),
            ("border-top", None) => Self::Borders(Lines::Side("top")),
            ("border-left", None) => Self::Borders(Lines::Side("left")),
            ("border-right", None) => Self::Borders(Lines::Side("right")),
            ("borders", Some(which)) => Self::Borders(match which {
                "none" => Lines::None,
                "bottom" => Lines::Side("bottom"),
                "top" => Lines::Side("top"),
                "left" => Lines::Side("left"),
                "right" => Lines::Side("right"),
                "outside" => Lines::Outside,
                "inside" => Lines::Inside,
                "all" => Lines::All,
                _ => return Some(Err(format!("borders_invalid: \"{which}\" is not a border"))),
            }),
            ("paragraph", Some(spec)) => match paragraph_spec(spec) {
                Ok(patch) => Self::Paragraph(patch),
                Err(e) => return Some(Err(e)),
            },
            ("style-normal", None) => Self::Style("Normal".into()),
            ("style-title", None) => Self::Style("Title".into()),
            ("style-heading-1", None) => Self::Style("Heading1".into()),
            ("style-heading-2", None) => Self::Style("Heading2".into()),
            ("style-heading-3", None) => Self::Style("Heading3".into()),
            ("style-apply", Some(id)) => Self::Style(id.to_owned()),
            _ => return None,
        }))
    }

    /// Whether it changes characters (it needs text, or a caret to hold it for) rather than paragraphs.
    pub fn is_character(&self) -> bool {
        matches!(
            self,
            Self::Toggle(_)
                | Self::Script(_)
                | Self::DoubleUnderline
                | Self::UnderlineStyle(_)
                | Self::Run(_)
                | Self::RunOrOff(..)
                | Self::FontStep(_)
                | Self::SpacingStep(_)
                | Self::ScaleStep(_)
                | Self::AutoColor
        )
    }

    /// The undo step's name.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Toggle("bold") => "bold",
            Self::Toggle("italic") => "italic",
            Self::Toggle("underline") | Self::DoubleUnderline | Self::UnderlineStyle(_) => {
                "underline"
            }
            Self::Toggle("strike" | "doubleStrike") => "strikethrough",
            Self::Toggle("caps" | "smallCaps") => "caps",
            Self::Script(kind) => kind,
            Self::RunOrOff(key, _) => key,
            Self::ChangeCase(_) => "change case",
            Self::ClearFormat => "clear formatting",
            Self::Paint(_) => "format painter",
            Self::Align(_) => "align",
            Self::ToggleList(_) | Self::List(_) | Self::NoList | Self::Multilevel(_) => "list",
            Self::Indent(..) => "indent",
            Self::Borders(_) => "borders",
            Self::Style(_) => "style",
            Self::Paragraph(_) | Self::Same(..) => "paragraph",
            Self::Toggle(_) | Self::Run(_) | Self::AutoColor => "font",
            Self::FontStep(_) => "font size",
            Self::SpacingStep(_) | Self::ScaleStep(_) => "character spacing",
        }
    }

    /// Run it over `span`.
    pub fn apply(&self, host: &mut DocxHost, span: Span) -> Result<(), EditError> {
        host.ensure_base_blocks();
        let span = span.writable(host);
        if self.is_character() {
            return self.apply_to_text(host, &span.slices);
        }
        let all = &span.paragraphs;
        match self {
            Self::ClearFormat => clear(host, &span),
            Self::ChangeCase(case) => change_case(host, &span.slices, *case),
            Self::Paint(from) => paint(host, &span, from),
            Self::Align(to) => {
                for &p in all {
                    format::set_paragraph_align(host, p, to)?;
                }
                Ok(())
            }
            Self::ToggleList(bullet) => {
                if all
                    .iter()
                    .all(|&p| paragraph_list_kind(host, p) == Some(*bullet))
                {
                    return all.iter().try_for_each(|&p| remove_list(host, p));
                }
                let style = if *bullet {
                    "filled-round"
                } else {
                    "arabicPeriod"
                };
                let style = ListStyle::named(style).ok_or_else(|| error("no list style"))?;
                set_list(host, all, &style)
            }
            Self::List(style) => set_list(host, all, style),
            Self::Multilevel(Some(list)) => set_multilevel(host, all, list),
            Self::Multilevel(None) => clear_multilevel(host, all),
            Self::NoList => all.iter().try_for_each(|&p| {
                if paragraph_list(host, p).is_some() {
                    remove_list(host, p)?;
                }
                Ok(())
            }),
            Self::Indent(left, step) => {
                for &p in all {
                    // A list item goes a level down or up.
                    if *left && paragraph_list(host, p).is_some() {
                        super::numbering::change_list_level(host, p, step.signum())?;
                    } else if *left {
                        format::adjust_left_indent(host, p, *step)?;
                    } else {
                        format::adjust_right_indent(host, p, *step)?;
                    }
                }
                Ok(())
            }
            Self::Paragraph(patch) => {
                for &p in all {
                    patch_paragraph(host, p, patch)?;
                }
                Ok(())
            }
            Self::Same(change, keys) => {
                let Some((&first, rest)) = all.split_first() else {
                    return Ok(());
                };
                change(host, first)?;
                let now = host.paragraph(first).map_err(|e| error(&e))?;
                let patch: Map<String, Value> = keys
                    .iter()
                    .map(|k| ((*k).to_owned(), now.get(*k).cloned().unwrap_or(Value::Null)))
                    .collect();
                rest.iter()
                    .try_for_each(|&p| patch_paragraph(host, p, &patch))
            }
            Self::Borders(lines) => borders(host, all, *lines),
            Self::Style(id) => {
                for &p in all {
                    let now = host.paragraph(p).map_err(|e| error(&e))?;
                    if now.get("style").and_then(Value::as_str) != Some(id) {
                        format::set_paragraph_style(host, p, id)?;
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// The run properties this sets on text that looks like `run` (resolved). `off`: every run it goes to has it on.
    fn run_patch(&self, run: &Value, off: bool) -> Map<String, Value> {
        let twips_of = |key: &str| run.get(key).and_then(Value::as_f64);
        match self {
            Self::Toggle(key) => {
                let mut patch = Map::new();
                patch.insert((*key).into(), json!(!off));
                match *key {
                    "underline" => {
                        patch.insert("underlineStyle".into(), Value::Null);
                    }
                    // One kind of line, one kind of capitals: the painter draws the other over it.
                    "strike" | "doubleStrike" | "caps" | "smallCaps" if !off => {
                        let other = match *key {
                            "strike" => "doubleStrike",
                            "doubleStrike" => "strike",
                            "caps" => "smallCaps",
                            _ => "caps",
                        };
                        if is_on(run, other) {
                            patch.insert(other.into(), json!(false));
                        }
                    }
                    _ => {}
                }
                patch
            }
            Self::Script(kind) => {
                obj(json!({ "verticalAlign": if off { Value::Null } else { json!(kind) } }))
            }
            Self::DoubleUnderline if off => {
                obj(json!({ "underline": false, "underlineStyle": null }))
            }
            Self::DoubleUnderline => obj(json!({ "underline": true, "underlineStyle": "double" })),
            Self::UnderlineStyle(style) => obj(json!({
                "underline": true,
                "underlineStyle": if style == "single" { Value::Null } else { json!(style) },
            })),
            Self::Run(patch) => patch.clone(),
            Self::RunOrOff(key, on) => {
                let mut patch = Map::new();
                patch.insert((*key).into(), if off { Value::Null } else { on.clone() });
                patch
            }
            Self::FontStep(grow) => {
                obj(json!({ "fontSize": step_office_font_pt(run_font_pt(run), *grow) }))
            }
            Self::SpacingStep(step) => {
                let now = twips_of("characterSpacingTwips").unwrap_or(0.0) as i64;
                let limit = CHAR_SPACING_LIMIT_TWIPS;
                obj(json!({ "characterSpacingTwips": (now + step).clamp(-limit, limit) }))
            }
            Self::ScaleStep(step) => {
                let now = twips_of("textScalePercent").unwrap_or(100.0) as i64;
                let (low, high) = (TEXT_SCALE_MIN_PERCENT, TEXT_SCALE_MAX_PERCENT);
                obj(json!({ "textScalePercent": (now + step).clamp(low, high) }))
            }
            // Automatic is black on the page; text whose style has no colour just loses its own.
            Self::AutoColor => obj(json!({ "color": "#000000", "colorTheme": null })),
            _ => Map::new(),
        }
    }

    /// Whether text that looks like `run` has what this toggles.
    fn has(&self, run: &Value) -> bool {
        match self {
            Self::Toggle(key) => is_on(run, key),
            Self::Script(kind) => run.get("verticalAlign").and_then(Value::as_str) == Some(kind),
            Self::DoubleUnderline => {
                is_on(run, "underline")
                    && run.get("underlineStyle").and_then(Value::as_str) == Some("double")
            }
            Self::RunOrOff(key, _) => run
                .get(*key)
                .and_then(Value::as_str)
                .is_some_and(|v| !v.is_empty() && v != "none"),
            _ => false,
        }
    }

    fn apply_to_text(
        &self,
        host: &mut DocxHost,
        slices: &[(usize, usize, usize)],
    ) -> Result<(), EditError> {
        let mut hit = Vec::new();
        for &(p, a, b) in slices {
            for r in split_out_runs(host, p, a, b)? {
                hit.push((p, r));
            }
        }
        let looks: Vec<Value> = hit.iter().map(|&(p, r)| resolved_run(host, p, r)).collect();
        let off = !looks.is_empty() && looks.iter().all(|run| self.has(run));
        for (&(p, r), look) in hit.iter().zip(&looks) {
            patch_run(host, p, r, &self.run_patch(look, off))?;
            // Back to plain (automatic colour, normal spacing, full width): written only where a style says otherwise.
            for (key, plain) in [
                ("color", json!("#000000")),
                ("characterSpacingTwips", json!(0)),
                ("textScalePercent", json!(100)),
            ] {
                if key == "color" && !matches!(self, Self::AutoColor) {
                    continue;
                }
                let run = run_mut(host, p, r)?;
                if run.get(key) != Some(&plain) {
                    continue;
                }
                run.remove(key);
                let look = resolved_run(host, p, r);
                let styled = look.get(key).is_some_and(|v| *v != plain);
                if styled || (key == "color" && look.get("colorTheme").is_some()) {
                    run_mut(host, p, r)?.insert(key.into(), plain);
                }
            }
        }
        Ok(())
    }

    /// What this command holds for the next typed text, on top of what is `held` already, when the caret stands in text
    /// that looks like `run`.
    pub fn hold(&self, run: &Value, held: &Map<String, Value>) -> Map<String, Value> {
        let mut now = run.clone();
        if let Some(now) = now.as_object_mut() {
            merge_patch(now, held);
        }
        let mut next = held.clone();
        for (key, value) in self.run_patch(&now, self.has(&now)) {
            next.insert(key, value);
        }
        next
    }
}

/// Set `patch` on `target`; a `null` takes the key away.
pub fn merge_patch(target: &mut Map<String, Value>, patch: &Map<String, Value>) {
    for (key, value) in patch {
        if value.is_null() {
            target.remove(key);
        } else {
            target.insert(key.clone(), value.clone());
        }
    }
}

fn is_on(run: &Value, key: &str) -> bool {
    run.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub(super) fn error(message: &str) -> EditError {
    EditError::Other {
        message: message.to_owned(),
    }
}

fn lines(n: f64) -> Command {
    Command::Paragraph(obj(json!({
        "lineSpacingTwips": (n * LINE_SINGLE as f64).round() as i64,
        "lineSpacingRule": "auto",
    })))
}

/// `before:6;after:0;multiple:1.15;exact:14;atleast:12;indent:36;right:0;first:-18`, in points but `multiple`.
fn paragraph_spec(spec: &str) -> Result<Map<String, Value>, String> {
    let mut patch = Map::new();
    for part in spec.split(';').filter(|p| !p.trim().is_empty()) {
        let (key, raw) = part
            .split_once(':')
            .ok_or_else(|| format!("paragraph_invalid: \"{part}\" is not <setting>:<value>"))?;
        let mut line = |value: i64, rule: &str| {
            patch.insert("lineSpacingTwips".into(), json!(value));
            patch.insert("lineSpacingRule".into(), json!(rule));
        };
        match key.trim() {
            "multiple" => {
                let n = number("line_spacing", raw, 0.06, 132.0)?;
                line((n * LINE_SINGLE as f64).round() as i64, "auto");
            }
            "exact" => line(twips(number("line_spacing", raw, 0.7, 1584.0)?), "exact"),
            "atleast" => line(twips(number("line_spacing", raw, 0.0, 1584.0)?), "atLeast"),
            "before" | "after" => {
                let n = twips(number("spacing", raw, 0.0, 1584.0)?);
                let name = if key.trim() == "before" {
                    "spacingBeforeTwips"
                } else {
                    "spacingAfterTwips"
                };
                patch.insert(name.into(), json!(n));
            }
            "indent" | "right" => {
                let n = twips(number("indent", raw, -1584.0, 1584.0)?);
                let (name, other) = if key.trim() == "indent" {
                    ("indentLeftTwips", "indentStartTwips")
                } else {
                    ("indentRightTwips", "indentEndTwips")
                };
                patch.insert(name.into(), json!(n));
                patch.insert(other.into(), Value::Null);
            }
            "first" => {
                let n = twips(number("indent", raw, -1584.0, 1584.0)?);
                let (on, off) = if n < 0 {
                    ("hangingTwips", "firstLineTwips")
                } else {
                    ("firstLineTwips", "hangingTwips")
                };
                patch.insert(on.into(), json!(n.abs()));
                patch.insert(off.into(), Value::Null);
            }
            other => return Err(format!("paragraph_invalid: \"{other}\" is not a setting")),
        }
    }
    if patch.is_empty() {
        return Err("paragraph_invalid: nothing to set".into());
    }
    Ok(patch)
}

pub(super) fn patch_paragraph(
    host: &mut DocxHost,
    p: usize,
    patch: &Map<String, Value>,
) -> Result<(), EditError> {
    let block = host.paragraph_mut(p).map_err(|e| error(&e))?;
    let block = block
        .as_object_mut()
        .ok_or_else(|| error("a paragraph is not an object"))?;
    merge_patch(block, patch);
    host.mark_touched(p);
    Ok(())
}

fn run_mut(host: &mut DocxHost, p: usize, r: usize) -> Result<&mut Map<String, Value>, EditError> {
    host.paragraph_mut(p)
        .map_err(|e| error(&e))?
        .get_mut("runs")
        .and_then(|runs| runs.get_mut(r))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| error("a run is missing"))
}

fn patch_run(
    host: &mut DocxHost,
    p: usize,
    r: usize,
    patch: &Map<String, Value>,
) -> Result<(), EditError> {
    merge_patch(run_mut(host, p, r)?, patch);
    host.mark_touched(p);
    Ok(())
}

/// Put `patch` on the text `from..to` of paragraph `p` (text typed with a format held for it).
pub fn format_typed(
    host: &mut DocxHost,
    p: usize,
    from: usize,
    to: usize,
    patch: &Map<String, Value>,
) -> Result<(), EditError> {
    for r in split_out_runs(host, p, from, to)? {
        patch_run(host, p, r, patch)?;
    }
    Ok(())
}

/// Keys of a run that say what language or direction it is in: not a format Clear All Formatting clears.
fn is_look(key: &str) -> bool {
    !matches!(
        key,
        "language" | "eastAsiaLanguage" | "bidiLanguage" | "rtl" | "highlight"
    )
}

fn clear(host: &mut DocxHost, span: &Span) -> Result<(), EditError> {
    let plain: Map<String, Value> = DIRECT_RUN_PROPERTY_KEYS
        .iter()
        .filter(|k| is_look(k))
        .map(|k| ((*k).to_owned(), Value::Null))
        .collect();
    for &(p, a, b) in &span.slices {
        for r in split_out_runs(host, p, a, b)? {
            patch_run(host, p, r, &plain)?;
        }
    }
    if !span.whole {
        return Ok(());
    }
    let plain: Map<String, Value> = PARAGRAPH_FORMAT_KEYS
        .iter()
        .filter(|k| **k != "direction")
        .map(|k| ((*k).to_owned(), Value::Null))
        .collect();
    for &p in &span.paragraphs {
        patch_paragraph(host, p, &plain)?;
    }
    Ok(())
}

/// `c` in the other case when that is one character of the same length, else `c`: no offset in the paragraph moves.
fn recase_char(c: char, upper: bool) -> char {
    let one = if upper {
        let mut it = c.to_uppercase();
        it.next().filter(|_| it.next().is_none())
    } else {
        let mut it = c.to_lowercase();
        it.next().filter(|_| it.next().is_none())
    };
    one.filter(|o| o.len_utf8() == c.len_utf8()).unwrap_or(c)
}

/// `text` with the bytes `from..to` recased; what comes before counts for where a sentence or a word starts.
fn recase(text: &str, from: usize, to: usize, case: Case) -> String {
    let mut sentence = true;
    let mut ended = false;
    let mut word = true;
    text.char_indices()
        .map(|(i, c)| {
            if c.is_alphabetic() {
                let (s, w) = (sentence, word);
                (sentence, ended, word) = (false, false, false);
                if !(from..to).contains(&i) {
                    return c;
                }
                return match case {
                    Case::Lower => recase_char(c, false),
                    Case::Upper => recase_char(c, true),
                    Case::Sentence => recase_char(c, s),
                    Case::EachWord => recase_char(c, w),
                    Case::Toggle => recase_char(c, !c.is_uppercase()),
                };
            }
            if c.is_whitespace() {
                sentence |= ended;
                word = true;
            } else if matches!(c, '.' | '?' | '!') {
                (ended, word) = (true, true);
            } else {
                ended = false;
                // A digit or an apostrophe is inside its word ("don't"); other marks start a new one.
                word = !c.is_alphanumeric() && !matches!(c, '\'' | '\u{2019}');
            }
            c
        })
        .collect()
}

fn change_case(
    host: &mut DocxHost,
    slices: &[(usize, usize, usize)],
    case: Case,
) -> Result<(), EditError> {
    for &(p, a, b) in slices {
        let text = paragraph_text(host.paragraph(p).map_err(|e| error(&e))?);
        let next = recase(&text, a, b, case);
        if next == text {
            continue;
        }
        if host.tracking.is_some() {
            // Tracked, the new words go in and the old ones are struck, word by word from the end.
            for (from, to) in changed_words(&text, &next).into_iter().rev() {
                insert_text(host, p, to, &next[from..to])?;
                delete_text(host, p, from, to)?;
            }
            continue;
        }
        let runs = split_out_runs(host, p, a, b)?;
        let block = host.paragraph(p).map_err(|e| error(&e))?;
        let mut starts = Vec::new();
        let mut at = 0;
        for run in block
            .get("runs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            starts.push(at);
            at += text_of(run).map_or(0, str::len);
        }
        for r in runs {
            let run = run_mut(host, p, r)?;
            let len = run.get("text").and_then(Value::as_str).map_or(0, str::len);
            run.insert("text".into(), json!(next[starts[r]..starts[r] + len]));
        }
    }
    Ok(())
}

/// The words (runs of non-space) that differ between two texts of the same byte length.
fn changed_words(was: &str, now: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in was.char_indices().chain(std::iter::once((was.len(), ' '))) {
        if !c.is_whitespace() {
            start.get_or_insert(i);
        } else if let Some(s) = start.take() {
            if was[s..i] != now[s..i] {
                out.push((s, i));
            }
        }
    }
    out
}

/// The look of run `r` of paragraph `p`, with its styles worked in.
pub(super) fn look_of(host: &DocxHost, p: usize, r: usize) -> Map<String, Value> {
    let mut run = obj(resolved_run(host, p, r));
    run.retain(|k, _| is_look(k) || k == "highlight");
    run
}

/// Every property of paragraph `p` itself; `null` for one it does not set.
pub(super) fn paragraph_look(host: &DocxHost, p: usize) -> Map<String, Value> {
    let block = host.paragraph(p).ok().and_then(Value::as_object);
    PARAGRAPH_FORMAT_KEYS
        .iter()
        .map(|k| {
            let value = block.and_then(|b| b.get(*k)).cloned();
            ((*k).to_owned(), value.unwrap_or(Value::Null))
        })
        .collect()
}

/// What the Format Painter picks up at a selection (`at`: a run of its first paragraph).
pub fn pick_up(host: &DocxHost, span: &Span, at: usize) -> Painted {
    let Some(&p) = span.paragraphs.first() else {
        return Painted::default();
    };
    Painted {
        run: look_of(host, p, at),
        paragraph: span.whole.then(|| paragraph_look(host, p)),
    }
}

fn paint(host: &mut DocxHost, span: &Span, from: &Painted) -> Result<(), EditError> {
    if let Some(paragraph) = from.paragraph.as_ref().filter(|_| span.whole) {
        for &p in &span.paragraphs {
            patch_paragraph(host, p, paragraph)?;
        }
    }
    for &(p, a, b) in &span.slices {
        dress_text(host, p, a, b, &from.run)?;
    }
    Ok(())
}

/// Make the text `from..to` of paragraph `p` look like `look` (a [`look_of`]), whatever its style says.
pub(super) fn dress_text(
    host: &mut DocxHost,
    p: usize,
    from: usize,
    to: usize,
    look: &Map<String, Value>,
) -> Result<(), EditError> {
    let plain: Map<String, Value> = DIRECT_RUN_PROPERTY_KEYS
        .iter()
        .filter(|k| is_look(k) || **k == "highlight")
        .map(|k| ((*k).to_owned(), Value::Null))
        .collect();
    for r in split_out_runs(host, p, from, to)? {
        patch_run(host, p, r, &plain)?;
        // Only what the text's own style does not already show.
        let base = resolved_run(host, p, r);
        let mut patch = Map::new();
        for key in DIRECT_RUN_PROPERTY_KEYS {
            let (want, has) = (look.get(*key), base.get(*key));
            if want == has {
                continue;
            }
            let value = match (want, has) {
                (Some(v), _) => v.clone(),
                (None, Some(Value::Bool(true))) => json!(false),
                (None, _) if *key == "color" => json!("#000000"),
                (None, _) => Value::Null,
            };
            patch.insert((*key).to_owned(), value);
        }
        patch_run(host, p, r, &patch)?;
    }
    Ok(())
}

fn border(style: &str) -> Value {
    json!({
        "style": style,
        "sizeEighthPoints": PARAGRAPH_BORDER_SZ,
        "spacePoints": PARAGRAPH_BORDER_SPACE,
        "color": "000000",
    })
}

fn visible(side: Option<&Value>) -> bool {
    let style = side.and_then(|s| s.get("style")).and_then(Value::as_str);
    !matches!(style, None | Some("" | "nil" | "none"))
}

const BOX: [&str; 4] = ["top", "left", "bottom", "right"];

fn borders(host: &mut DocxHost, all: &[usize], lines: Lines) -> Result<(), EditError> {
    let effective = |host: &DocxHost, p: usize| -> (Map<String, Value>, Map<String, Value>) {
        let styled = paragraph_value(host, p, "borders", true).map_or_else(Map::new, obj);
        let shown = paragraph_value(host, p, "borders", false).map_or_else(Map::new, obj);
        (styled, shown)
    };
    let sides: Vec<&str> = match lines {
        Lines::None => vec!["top", "left", "bottom", "right", "between"],
        Lines::Side(side) => vec![side],
        Lines::Outside => BOX.to_vec(),
        Lines::Inside => vec!["between"],
        Lines::All => vec!["top", "left", "bottom", "right", "between"],
    };
    let on = lines != Lines::None
        && !all.iter().all(|&p| {
            let (_, shown) = effective(host, p);
            sides.iter().all(|s| visible(shown.get(*s)))
        });
    for &p in all {
        let (styled, mut next) = effective(host, p);
        for side in &sides {
            if on {
                if !visible(next.get(*side)) {
                    next.insert((*side).to_owned(), border("single"));
                }
            } else if visible(styled.get(*side)) {
                // A style's line needs an explicit "none" to go.
                next.insert((*side).to_owned(), json!({ "style": "nil" }));
            } else {
                next.remove(*side);
            }
        }
        let value = if next.is_empty() || next == styled {
            Value::Null
        } else {
            Value::Object(next)
        };
        patch_paragraph(host, p, &obj(json!({ "borders": value })))?;
    }
    Ok(())
}

/// A paragraph property as the page shows it: the paragraph's own, else its style's, else the document default.
/// `styled` leaves the paragraph's own out.
pub fn paragraph_value(host: &DocxHost, p: usize, key: &str, styled: bool) -> Option<Value> {
    let block = host.paragraph(p).ok()?;
    if !styled {
        if let Some(v) = block.get(key).filter(|v| !v.is_null()) {
            return Some(v.clone());
        }
    }
    let catalog = host.paragraph_styles.as_ref()?;
    let styles = catalog.get("styles").and_then(Value::as_object)?;
    let named = block
        .get("style")
        .and_then(Value::as_str)
        .filter(|s| styles.contains_key(*s));
    let default = || {
        styles
            .iter()
            .find(|(_, s)| s.get("isDefault").and_then(Value::as_bool) == Some(true))
            .map(|(id, _)| id.as_str())
    };
    let mut current = named.or_else(default);
    let mut left = styles.len();
    while let (Some(style), true) = (current.and_then(|id| styles.get(id)), left > 0) {
        if let Some(v) = style.get("formatting").and_then(|f| f.get(key)) {
            return Some(v.clone());
        }
        current = style.get("basedOn").and_then(Value::as_str);
        left -= 1;
    }
    catalog.get("docDefaults")?.get(key).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(blocks: Value) -> DocxHost {
        DocxHost::stub(blocks.as_array().cloned().unwrap_or_default())
    }

    fn para(id: &str, text: &str) -> Value {
        json!({ "type": "paragraph", "id": id, "runs": [{ "text": text }] })
    }

    fn run(host: &mut DocxHost, id: &str, from: Pos, to: Pos) {
        let theme = json!({ "colors": {
            "lt1": "FFFFFF", "dk1": "000000", "lt2": "E7E6E6", "dk2": "44546A", "accent1": "4472C4",
            "accent2": "ED7D31", "accent3": "A5A5A5", "accent4": "FFC000", "accent5": "5B9BD5", "accent6": "70AD47"
        }});
        let (name, arg) = match id.split_once('=') {
            Some((n, a)) => (n, Some(a)),
            None => (id, None),
        };
        let span = Span::between(host, from, to);
        Command::parse(name, arg, Some(&theme))
            .expect("a Home command")
            .expect("valid")
            .apply(host, span)
            .expect("applies");
    }

    fn table() -> Value {
        json!({ "type": "table", "id": "t", "rows": [[
            { "paragraphs": [para("c0", "one")] }, { "paragraphs": [para("c1", "two")] }
        ]] })
    }

    #[test]
    fn a_paragraph_command_covers_the_selection_through_a_table_and_backwards() {
        // Catches: Center on several selected paragraphs moving only the one with the caret, or a selection that ends in
        // a table cell (or was dragged upwards) being refused.
        let mut h = doc(json!([
            para("a", "first"),
            para("b", "second"),
            table(),
            para("d", "last")
        ]));
        // From the second cell (paragraph 4 + 1) back up to the first paragraph.
        run(&mut h, "home.align-center", (5, 2), (0, 1));
        let align = |h: &DocxHost, i: usize| h.block_at(i).unwrap().get("align").cloned();
        for i in [0, 1, 4, 5] {
            assert_eq!(align(&h, i), Some(json!("center")), "paragraph {i}");
        }
        assert_eq!(align(&h, 3), None, "the paragraph after the table");
    }

    #[test]
    fn a_selection_that_stops_at_the_next_paragraphs_start_leaves_it_alone() {
        // Catches: selecting one line down to the start of the next also centring the next.
        let mut h = doc(json!([para("a", "first"), para("b", "second")]));
        run(&mut h, "home.align-right", (0, 0), (1, 0));
        assert_eq!(h.blocks[0]["align"], "right");
        assert!(h.blocks[1].get("align").is_none());
    }

    #[test]
    fn a_toggle_reads_the_style_and_turns_off_only_when_all_the_text_has_it() {
        // Catches: Bold on a heading whose style is bold adding a second bold (nothing changes on the page), and Bold on
        // half-bold text taking the bold off.
        let mut h = doc(json!([
            { "type": "paragraph", "id": "a", "style": "H", "runs": [{ "text": "Head" }] },
            para("b", "body")
        ]));
        h.paragraph_styles = Some(json!({ "styles": { "H": { "id": "H" } } }));
        h.character_styles = Some(json!({ "styles": { "H": { "formatting": { "bold": true } } } }));
        run(&mut h, "home.bold", (0, 0), (0, 4));
        assert_eq!(h.blocks[0]["runs"][0]["bold"], false);
        run(&mut h, "home.bold", (0, 0), (1, 4));
        assert_eq!(h.blocks[0]["runs"][0]["bold"], true);
        assert_eq!(h.blocks[1]["runs"][0]["bold"], true);
        run(&mut h, "home.bold", (0, 0), (1, 4));
        assert_eq!(h.blocks[1]["runs"][0]["bold"], false);
    }

    #[test]
    fn colours_come_from_the_picker_with_their_theme_reference() {
        // Catches: every colour becoming red or yellow, or a theme colour losing the theme it follows.
        let mut h = doc(json!([para("a", "hello world")]));
        run(
            &mut h,
            "home.font-color=scheme:accent1:75000",
            (0, 0),
            (0, 5),
        );
        let r = &h.blocks[0]["runs"][0];
        assert_eq!(r["color"], "#2F5597", "Word's Blue, Accent 1, Darker 25%");
        assert_eq!(r["colorTheme"]["token"], "accent1");
        run(&mut h, "home.highlight=00FF00", (0, 6), (0, 11));
        assert_eq!(h.blocks[0]["runs"][2]["highlight"], "green");
        run(&mut h, "home.shading=FFC000", (0, 0), (0, 1));
        assert_eq!(h.blocks[0]["shadingFill"], "#FFC000");
        run(&mut h, "home.font-color=auto", (0, 0), (0, 5));
        assert!(h.blocks[0]["runs"][0].get("color").is_none());
        assert!(Command::parse("home.highlight", Some("123456"), None)
            .unwrap()
            .is_err());
    }

    #[test]
    fn numbers_start_again_away_from_a_list_and_go_on_beside_one() {
        // Catches: Numbering on a paragraph further down going on from an earlier list's last number.
        let mut h = doc(json!([
            para("a", "x"),
            para("b", "y"),
            para("c", "text"),
            para("d", "z")
        ]));
        run(&mut h, "home.numbering", (0, 0), (0, 1));
        run(&mut h, "home.numbering", (1, 0), (1, 1));
        run(&mut h, "home.numbering", (3, 0), (3, 1));
        let num = |i: usize| h.blocks[i]["numbering"]["numId"].clone();
        assert_eq!(num(0), num(1));
        assert_ne!(num(0), num(3));
        assert!(h.blocks[2].get("numbering").is_none());
        let first = &h.numbering_catalog.as_ref().unwrap()["abstractNums"]["1"]["levels"]["0"];
        assert_eq!(first["indentLeftTwips"], 720, "Word indents a new list");
    }

    #[test]
    fn a_mixed_selection_becomes_one_list_and_a_second_press_ends_it() {
        // Catches: Bullets over a list item and a plain paragraph swapping them instead of making both bullets.
        let mut h = doc(json!([para("a", "x"), para("b", "y")]));
        run(&mut h, "home.bullets", (0, 0), (0, 1));
        run(&mut h, "home.bullets", (0, 0), (1, 1));
        assert!(h.blocks.iter().all(|b| b.get("numbering").is_some()));
        run(&mut h, "home.bullets=check", (0, 0), (1, 1));
        assert_eq!(super::super::numbering::paragraph_list_name(&h, 1), "check");
        run(&mut h, "home.bullets", (0, 0), (1, 1));
        assert!(h.blocks.iter().all(|b| b.get("numbering").is_none()));
    }

    #[test]
    fn change_case_keeps_the_runs() {
        // Catches: Change Case merging formatted runs, or capitalising a word in the middle of a sentence.
        let mut h = doc(json!([{ "type": "paragraph", "id": "a", "runs": [
            { "text": "the QUICK " }, { "text": "brown. fox", "bold": true }
        ] }]));
        run(&mut h, "home.change-case=sentence", (0, 0), (0, 20));
        let text = |h: &DocxHost| -> Vec<String> {
            let runs = h.blocks[0]["runs"].as_array().unwrap();
            runs.iter()
                .map(|r| r["text"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(text(&h), ["The quick ", "brown. Fox"]);
        assert_eq!(h.blocks[0]["runs"][1]["bold"], true);
        run(&mut h, "home.change-case=each-word", (0, 4), (0, 9));
        assert_eq!(text(&h).concat(), "The Quick brown. Fox");
    }

    #[test]
    fn clear_formatting_and_the_painter_work_on_the_style_too() {
        // Catches: Clear All Formatting leaving a heading a heading, and Format Painter from a heading's words losing the
        // look that came from its style.
        let mut h = doc(json!([
            { "type": "paragraph", "id": "a", "style": "H", "align": "center", "runs": [{ "text": "Head", "color": "#FF0000" }] },
            para("b", "body text")
        ]));
        h.paragraph_styles = Some(json!({ "styles": { "H": { "id": "H" } } }));
        h.character_styles = Some(
            json!({ "styles": { "H": { "formatting": { "bold": true, "fontSize": 20.0 } } } }),
        );
        let from = pick_up(&h, &Span::between(&h, (0, 0), (0, 2)), 0);
        let to = Span::between(&h, (1, 0), (1, 4));
        Command::Paint(from).apply(&mut h, to).unwrap();
        let r = &h.blocks[1]["runs"][0];
        assert_eq!(
            (&r["text"], &r["bold"], &r["fontSize"], &r["color"]),
            (
                &json!("body"),
                &json!(true),
                &json!(20.0),
                &json!("#FF0000")
            )
        );
        assert!(
            h.blocks[1].get("style").is_none(),
            "a few words bring no paragraph format"
        );
        run(&mut h, "home.clear-format", (0, 0), (0, 4));
        assert_eq!(
            h.blocks[0],
            json!({ "type": "paragraph", "id": "a", "runs": [{ "text": "Head" }] })
        );
    }

    #[test]
    fn the_paragraph_dialog_and_borders_reach_every_paragraph() {
        // Catches: spacing or a box set on the caret paragraph only, and No Border leaving a style's line.
        let mut h = doc(
            json!([para("a", "x"), { "type": "paragraph", "id": "b", "style": "S", "runs": [{ "text": "y" }] }]),
        );
        h.paragraph_styles = Some(
            json!({ "styles": { "S": { "id": "S", "formatting": { "borders": { "bottom": { "style": "single" } } } } } }),
        );
        run(
            &mut h,
            "home.paragraph=before:6;multiple:1.15;first:-18",
            (0, 0),
            (1, 1),
        );
        for b in &h.blocks {
            assert_eq!(
                (
                    &b["spacingBeforeTwips"],
                    &b["lineSpacingTwips"],
                    &b["hangingTwips"]
                ),
                (&json!(120), &json!(276), &json!(360))
            );
        }
        run(&mut h, "home.borders=all", (0, 0), (1, 1));
        assert!(h
            .blocks
            .iter()
            .all(|b| b["borders"]["top"]["style"] == "single"
                && b["borders"]["between"]["style"] == "single"));
        run(&mut h, "home.borders=none", (0, 0), (1, 1));
        assert!(h.blocks[0].get("borders").is_none());
        assert_eq!(
            h.blocks[1]["borders"],
            json!({ "bottom": { "style": "nil" } })
        );
    }

    #[test]
    fn a_held_format_stacks_and_releases() {
        // Catches: Bold then Italic with nothing selected holding only the last, or pressing Bold twice still holding it.
        let plain = json!({});
        let bold = Command::Toggle("bold").hold(&plain, &Map::new());
        let both = Command::Toggle("italic").hold(&plain, &bold);
        assert_eq!(
            (&both["bold"], &both["italic"]),
            (&json!(true), &json!(true))
        );
        assert_eq!(Command::Toggle("bold").hold(&plain, &both)["bold"], false);
    }
}
