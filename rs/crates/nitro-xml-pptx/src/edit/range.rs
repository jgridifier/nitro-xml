// SPDX-License-Identifier: MIT
//! Formatting a range of one shape's text: character formatting on the characters a selection covers, and paragraph
//! alignment on the paragraphs it touches.
//!
//! Offsets are code points of the shape's flat text, the unit the caret uses: paragraphs are joined by one `\n`, a
//! line break (`a:br`) and a field (`a:fld`) are one code point each.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use super::host::{EditableElement, PptxHost, TextStylePatch};
use super::shapes::{
    arg_bool_opt, arg_f64_opt, arg_id, arg_str, arg_u32, arg_u32_opt, host_mut, map_err, LevelText,
    TextSegmentSnap,
};
use crate::editor::step_shape_font_px;

/// Which way Grow Font / Shrink Font steps each run's size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontStep {
    Grow,
    Shrink,
}

pub(super) fn is_separator(seg: &TextSegmentSnap) -> bool {
    seg.is_paragraph_break || (seg.text == "\n" && !seg.is_line_break)
}

/// Whether the segment is run text a character format applies to (not a break, a separator or a field).
pub(super) fn is_styled_text(seg: &TextSegmentSnap) -> bool {
    !is_separator(seg)
        && !seg.is_list_marker
        && !seg.is_line_break
        && seg.field.is_none()
        && !seg.text.is_empty()
}

/// The segment an empty paragraph has: no text, only the format of the text to come.
pub(crate) fn is_text_to_come(seg: &TextSegmentSnap) -> bool {
    seg.text.is_empty()
        && !is_separator(seg)
        && !seg.is_list_marker
        && !seg.is_line_break
        && seg.field.is_none()
}

/// Code points the segment takes in the flat text. A list marker takes none: the caret never counts it (it is drawn,
/// not typed), so the offsets a selection carries skip it.
pub(super) fn width(seg: &TextSegmentSnap) -> usize {
    if seg.is_list_marker {
        0
    } else if is_separator(seg) || seg.is_line_break || seg.field.is_some() {
        1
    } else {
        seg.text.chars().count()
    }
}

/// The address Insert > Link starts from (#558): with `range` (text being edited), the link on the run the
/// caret is in, or the one link every selected run shares; else the shape's own link. An edit made this session
/// wins over the file's; `None` when there is no link.
pub fn current_link(el: &EditableElement, range: Option<(usize, usize)>) -> Option<String> {
    let live = |edited: &Option<String>, file: &Option<String>| match edited {
        Some(url) => Some(url.clone()).filter(|u| !u.is_empty()),
        None => file.clone(),
    };
    let Some((from, to)) = range else {
        return live(&el.shape_link, &el.orig_shape_link);
    };
    let mut seen: Vec<Option<String>> = Vec::new();
    let mut pos = 0;
    for seg in &el.text_segments {
        let width = width(seg);
        let (start, end) = (pos, pos + width);
        pos = end;
        if !is_styled_text(seg) {
            continue;
        }
        // A caret reads the run before it (the one typing would extend), or the first one at the start.
        let hit = if from == to {
            (start < from && from <= end) || (from == 0 && start == 0)
        } else {
            start < to && end > from
        };
        if hit {
            seen.push(live(&seg.link, &seg.file_link));
            if from == to {
                break;
            }
        }
    }
    let first = seen.first()?.clone();
    seen.iter().all(|l| *l == first).then_some(first).flatten()
}

/// How many code points the shape's flat text has.
pub fn text_len(el: &EditableElement) -> usize {
    el.text_segments.iter().map(width).sum()
}

/// Whether every run of text in the shape satisfies `has`; `None` when the shape has no run text. Nothing here can
/// fail: the whole text is always a valid range.
pub fn every_run(el: &EditableElement, has: impl Fn(&TextSegmentSnap) -> bool) -> Option<bool> {
    let mut runs = el
        .text_segments
        .iter()
        .filter(|s| is_styled_text(s))
        .peekable();
    runs.peek()?;
    Some(runs.all(has))
}

fn check_range(el: &EditableElement, from: usize, to: usize) -> Result<(), String> {
    let total = text_len(el);
    if from > to || to > total {
        return Err(format!(
            "text range {from}..{to} is outside the shape's {total} code points"
        ));
    }
    Ok(())
}

/// Whether every run the range `from..to` covers satisfies `has` (what a toggle such as Bold reads: all on turns off,
/// anything else turns on). `false` when the range covers no run text.
pub fn range_all(
    el: &EditableElement,
    from: usize,
    to: usize,
    has: impl Fn(&TextSegmentSnap) -> bool,
) -> Result<bool, String> {
    check_range(el, from, to)?;
    let mut pos = 0;
    let mut any = false;
    for seg in &el.text_segments {
        let (start, end) = (pos, pos + width(seg));
        pos = end;
        if is_styled_text(seg) && start < to && end > from {
            any = true;
            if !has(seg) {
                return Ok(false);
            }
        }
    }
    Ok(any)
}

/// Record on every segment which run of the opened package it came from, so a run split in two still finds its
/// `a:rPr` (and the runs after it do not slide onto their neighbour's) when the shape is written.
fn stamp_run_sources(el: &mut EditableElement) {
    let paragraphs = 1 + el.text_segments.iter().filter(|s| is_separator(s)).count();
    let mapped = el.para_src.len() == paragraphs;
    let (mut para, mut run) = (0usize, 0usize);
    for seg in &mut el.text_segments {
        if is_separator(seg) {
            para += 1;
            run = 0;
            continue;
        }
        if seg.is_list_marker {
            continue;
        }
        let origin = if mapped { el.para_src[para] } else { para };
        seg.src.get_or_insert((origin, run));
        run += 1;
    }
}

/// Split the runs at both edges of `from..to` and return the indices of the segments that are exactly the range's
/// run text. A run cut in two keeps its formatting on both sides, and only the first piece keeps the paragraph's
/// properties.
pub fn isolate_range(
    el: &mut EditableElement,
    from: usize,
    to: usize,
) -> Result<Vec<usize>, String> {
    check_range(el, from, to)?;
    let mut pos = 0;
    let mut splits = false;
    for seg in &el.text_segments {
        let (start, end) = (pos, pos + width(seg));
        pos = end;
        if is_styled_text(seg) && ((start < from && from < end) || (start < to && to < end)) {
            splits = true;
        }
    }
    if splits {
        stamp_run_sources(el);
    }
    let mut out: Vec<TextSegmentSnap> = Vec::with_capacity(el.text_segments.len() + 2);
    let mut hit = Vec::new();
    let mut pos = 0;
    for seg in std::mem::take(&mut el.text_segments) {
        let (start, end) = (pos, pos + width(&seg));
        pos = end;
        if !is_styled_text(&seg) || end <= from || start >= to {
            out.push(seg);
            continue;
        }
        let chars: Vec<char> = seg.text.chars().collect();
        let cut_a = from.saturating_sub(start);
        let cut_b = to.min(end) - start;
        let mut first = true;
        for (lo, hi, inside) in [
            (0, cut_a, false),
            (cut_a, cut_b, true),
            (cut_b, chars.len(), false),
        ] {
            if lo >= hi {
                continue;
            }
            let mut piece = seg.clone();
            piece.text = chars[lo..hi].iter().collect();
            if !first {
                piece.align = None;
                piece.bullet_info = None;
                piece.indent_left_emu = None;
                piece.level = None;
                piece.line_spacing_pct = None;
                piece.para_space = Default::default();
                piece.para_ext = Default::default();
            }
            first = false;
            if inside {
                hit.push(out.len());
            }
            out.push(piece);
        }
    }
    el.text_segments = out;
    Ok(hit)
}

/// Set the fields `patch` names on one run.
pub(super) fn apply_patch(seg: &mut TextSegmentSnap, patch: &TextStylePatch<'_>) {
    if patch.clear {
        // Back to the style the run inherits; the writer drops the file's direct formatting of the run (`lang`,
        // `dirty` and `err` stay).
        seg.bold = false;
        seg.italic = false;
        seg.not_bold = false;
        seg.not_italic = false;
        seg.underline = false;
        seg.strike = false;
        seg.double_strike = false;
        seg.small_caps = false;
        seg.all_caps = false;
        seg.font_size = None;
        seg.color = None;
        seg.baseline = None;
        seg.typeface = None;
        seg.ext = Default::default();
        seg.spacing = None;
        seg.highlight = None;
        seg.format_cleared = true;
    }
    if let Some(v) = patch.spacing {
        seg.spacing = Some(v);
    }
    if let Some(v) = patch.highlight {
        seg.highlight = (!v.is_empty()).then(|| v.to_owned());
    }
    if let Some(v) = patch.link {
        seg.link = Some(v.to_owned());
    }
    if let Some(v) = patch.bold {
        seg.bold = v;
        seg.not_bold = !v;
    }
    if let Some(v) = patch.italic {
        seg.italic = v;
        seg.not_italic = !v;
    }
    if let Some(v) = patch.underline {
        seg.underline = v;
        // The button draws a single line: a style the run had before does not come back with it.
        seg.ext.underline_style = None;
    }
    if let Some(v) = patch.strike {
        seg.strike = v;
    }
    if let Some(v) = patch.double_strike {
        seg.double_strike = v;
    }
    if let Some(v) = patch.small_caps {
        seg.small_caps = v;
    }
    if let Some(v) = patch.all_caps {
        seg.all_caps = v;
    }
    if let Some(v) = patch.baseline {
        seg.baseline = (v != 0).then_some(v);
    }
    if let Some(v) = patch.typeface {
        seg.typeface = Some(v.to_owned());
    }
    if let Some(v) = patch.color {
        seg.color = Some(v.to_owned());
    }
    if let Some(v) = patch.font_size {
        seg.font_size = Some(v);
    }
}

/// The character format fields `setShapeRangeStyle` takes, read from its arguments.
pub(super) fn patch_from_args(args: &Value) -> TextStylePatch<'_> {
    TextStylePatch {
        bold: arg_bool_opt(args, "bold"),
        italic: arg_bool_opt(args, "italic"),
        font_size: arg_f64_opt(args, "fontSize"),
        color: args.get("color").and_then(Value::as_str),
        underline: arg_bool_opt(args, "underline"),
        strike: arg_bool_opt(args, "strike"),
        double_strike: arg_bool_opt(args, "doubleStrike"),
        small_caps: arg_bool_opt(args, "smallCaps"),
        all_caps: arg_bool_opt(args, "allCaps"),
        baseline: args
            .get("baseline")
            .and_then(Value::as_i64)
            .and_then(|n| i32::try_from(n).ok()),
        typeface: args.get("typeface").and_then(Value::as_str),
        spacing: args
            .get("spacing")
            .and_then(Value::as_i64)
            .and_then(|n| i32::try_from(n).ok()),
        highlight: args.get("highlight").and_then(Value::as_str),
        link: args.get("link").and_then(Value::as_str),
        clear: arg_bool_opt(args, "clear").unwrap_or(false),
    }
}

/// The character format a caret with no selection (and no word under it) carries to the next text typed at that
/// caret, as PowerPoint does for Ctrl+B at a word boundary or in an empty paragraph. It is no edit and no undo step: it
/// is dropped when the caret moves, and applied, in the same undo step as the typing, when text is typed.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingRunFormat {
    pub shape_id: String,
    /// Code points into the shape's flat text: where the next typed text goes.
    pub offset: usize,
    /// `setShapeRangeStyle` arguments (`bold`, `italic`, `fontSize`, ...) the typed text takes.
    pub style: serde_json::Map<String, Value>,
}

impl PendingRunFormat {
    /// Whether the toggle `command` (`home.bold`, ...) reads as pressed by this format, `None` when it leaves the
    /// button to the shape's own state.
    pub fn pressed(&self, command: &str) -> Option<bool> {
        let flag = |key: &str| self.style.get(key).and_then(Value::as_bool);
        let baseline = |want: i32| {
            self.style
                .get("baseline")
                .and_then(Value::as_i64)
                .map(|b| b == i64::from(want))
        };
        match command {
            "home.bold" => flag("bold"),
            "home.italic" => flag("italic"),
            "home.underline" => flag("underline"),
            "home.strikethrough" => flag("strike"),
            "home.double-strike" => flag("doubleStrike"),
            "home.small-caps" => flag("smallCaps"),
            "home.caps" => flag("allCaps"),
            "home.superscript" => baseline(super::text::BASELINE_SUPERSCRIPT),
            "home.subscript" => baseline(super::text::BASELINE_SUBSCRIPT),
            _ => None,
        }
    }
}

/// The format text typed at `offset` takes when nothing is pending: the run the caret follows, else the run that
/// starts at the caret, else (an empty paragraph) the format the paragraph holds or the shape's own text style. A copy:
/// it is only read.
pub fn style_at(el: &EditableElement, offset: usize) -> TextSegmentSnap {
    let mut pos = 0;
    let mut following: Option<&TextSegmentSnap> = None;
    for seg in &el.text_segments {
        let (start, end) = (pos, pos + width(seg));
        pos = end;
        if !is_styled_text(seg) {
            // The text to come in an empty paragraph, when the paragraph says how it looks.
            if is_text_to_come(seg)
                && start == offset
                && seg.copy_run_style() != TextSegmentSnap::default()
            {
                return seg.clone();
            }
            continue;
        }
        if start < offset && offset <= end {
            return seg.clone();
        }
        if start == offset && following.is_none() {
            following = Some(seg);
        }
    }
    if let Some(seg) = following {
        return seg.clone();
    }
    let own = el.text_style.as_ref();
    TextSegmentSnap {
        bold: own.is_some_and(|s| s.bold),
        italic: own.is_some_and(|s| s.italic),
        not_bold: own.is_some_and(|s| s.not_bold),
        not_italic: own.is_some_and(|s| s.not_italic),
        underline: own.and_then(|s| s.underline).unwrap_or(false),
        strike: own.and_then(|s| s.strike).unwrap_or(false),
        double_strike: own.and_then(|s| s.double_strike).unwrap_or(false),
        small_caps: own.and_then(|s| s.small_caps).unwrap_or(false),
        all_caps: own.and_then(|s| s.all_caps).unwrap_or(false),
        baseline: own.and_then(|s| s.baseline),
        typeface: own.and_then(|s| s.typeface.clone()),
        spacing: own.and_then(|s| s.spacing),
        highlight: own.and_then(|s| s.highlight.clone()),
        font_size: own.and_then(|s| s.font_size),
        color: own.and_then(|s| s.color.clone()),
        ext: own.map(|s| s.ext.clone()).unwrap_or_default(),
        ..TextSegmentSnap::default()
    }
}

/// The character spacing, in hundredths of a point, every run in `range` shares (a run with none reads as 0, Normal).
/// A caret (`from == to`) reads the run it follows; no range reads the whole shape. `None` when the shape has no run
/// text, the range is not in the text, or the runs differ.
pub fn shared_spacing(el: &EditableElement, range: Option<(usize, usize)>) -> Option<i32> {
    let spacing = |seg: &TextSegmentSnap| seg.spacing.unwrap_or(0);
    let mut seen: Vec<i32> = Vec::new();
    match range {
        Some((from, to)) if from == to => {
            if from > text_len(el) {
                return None;
            }
            seen.push(spacing(&style_at(el, from)));
        }
        Some((from, to)) => {
            let mut pos = 0;
            for seg in &el.text_segments {
                let (start, end) = (pos, pos + width(seg));
                pos = end;
                if is_styled_text(seg) && start < to && end > from {
                    seen.push(spacing(seg));
                }
            }
        }
        None => seen.extend(
            el.text_segments
                .iter()
                .filter(|s| is_styled_text(s))
                .map(spacing),
        ),
    }
    let first = *seen.first()?;
    seen.iter().all(|v| *v == first).then_some(first)
}

/// `seg` as it reads once the pending format is applied to it.
pub fn with_pending_style(mut seg: TextSegmentSnap, style: &Value) -> TextSegmentSnap {
    apply_patch(&mut seg, &patch_from_args(style));
    seg
}

/// What each segment inherits from its paragraph's list level; `None` for a shape whose levels are not known yet.
pub fn inherited_text(el: &EditableElement) -> Vec<Option<&LevelText>> {
    let mut out = Vec::with_capacity(el.text_segments.len());
    for range in super::text::paragraph_ranges(&el.text_segments) {
        let level = el.text_segments[range.clone()]
            .first()
            .and_then(|s| s.level)
            .unwrap_or(0);
        out.resize(range.end, el.level_text.get(usize::from(level)));
        if range.end < el.text_segments.len() {
            // The paragraph break itself.
            out.push(el.level_text.get(usize::from(level)));
        }
    }
    out
}

/// The shape with bold and italic on every run that shows them, its own or its list level's (a title bold in the
/// master). The toggles and their buttons go by what the text shows; the shape itself when its styles add neither.
pub fn with_shown_marks(el: &EditableElement) -> std::borrow::Cow<'_, EditableElement> {
    use std::borrow::Cow;
    if !el.level_text.iter().any(|l| l.bold || l.italic) {
        return Cow::Borrowed(el);
    }
    let levels: Vec<(bool, bool)> = inherited_text(el)
        .into_iter()
        .map(|l| l.map_or((false, false), |l| (l.bold, l.italic)))
        .collect();
    let mut out = el.clone();
    for (seg, (bold, italic)) in out.text_segments.iter_mut().zip(levels) {
        seg.bold |= bold && !seg.not_bold;
        seg.italic |= italic && !seg.not_italic;
    }
    if let Some(level) = el.level_text.first() {
        let style = out.text_style.get_or_insert_with(Default::default);
        style.bold |= level.bold && !style.not_bold;
        style.italic |= level.italic && !style.not_italic;
    }
    Cow::Owned(out)
}

/// What the text at `offset` inherits from its paragraph's list level.
pub fn inherited_text_at(el: &EditableElement, offset: usize) -> Option<&LevelText> {
    let levels = inherited_text(el);
    let mut pos = 0;
    for (seg, level) in el.text_segments.iter().zip(&levels) {
        pos += width(seg);
        if pos >= offset && !(is_separator(seg) && pos == offset) {
            return *level;
        }
    }
    levels.last().copied().flatten().or(el.level_text.first())
}

/// The size in px a step over the whole shape starts from when it has no run text: the shape's own, else what typed
/// text would inherit.
pub fn whole_shape_px(el: &EditableElement) -> Option<f64> {
    el.text_style
        .as_ref()
        .and_then(|s| s.font_size)
        .or_else(|| inherited_text_at(el, 0).map(|l| l.font_size_px))
}

/// The font (as named: a theme reference stays one) and size in px of every run the shape's text shows, or of those
/// `range` covers (a caret reads the run it follows): the run's own, else the shape's, else its list level's.
/// Empty for a shape with no run text.
pub fn shown_fonts(
    el: &EditableElement,
    range: Option<(usize, usize)>,
) -> Vec<(Option<String>, Option<f64>)> {
    let own = el.text_style.as_ref();
    let shown = |seg: &TextSegmentSnap, level: Option<&LevelText>| {
        (
            seg.typeface
                .clone()
                .or_else(|| own.and_then(|s| s.typeface.clone()))
                .or_else(|| level.map(|l| l.typeface.clone())),
            seg.font_size
                .or_else(|| own.and_then(|s| s.font_size))
                .or(level.map(|l| l.font_size_px)),
        )
    };
    if let Some((from, _)) = range.filter(|(from, to)| from == to) {
        return vec![shown(&style_at(el, from), inherited_text_at(el, from))];
    }
    let levels = inherited_text(el);
    let mut pos = 0;
    let mut out = Vec::new();
    for (seg, level) in el.text_segments.iter().zip(levels) {
        let (start, end) = (pos, pos + width(seg));
        pos = end;
        let touched = range.is_none_or(|(from, to)| start < to && end > from);
        if is_styled_text(seg) && touched {
            out.push(shown(seg, level));
        }
    }
    out
}

/// Apply a character format to the run text of `from..to`. `step` moves each run's own size one Office step; a run
/// with no authored size starts from the shape's (`fallback_px`), else from the size its list level gives it.
pub fn style_range(
    el: &mut EditableElement,
    from: usize,
    to: usize,
    patch: &TextStylePatch<'_>,
    step: Option<FontStep>,
) -> Result<(), String> {
    if !super::text::has_text_properties(el) {
        return Err("setShapeRangeStyle: element has no text".into());
    }
    let fallback_px = el.text_style.as_ref().and_then(|s| s.font_size);
    let hit = isolate_range(el, from, to)?;
    if hit.is_empty() {
        return Err(format!(
            "setShapeRangeStyle: the range {from}..{to} covers no text"
        ));
    }
    let level_px: Vec<Option<f64>> = if step.is_some() {
        inherited_text(el)
            .iter()
            .map(|l| l.map(|l| l.font_size_px))
            .collect()
    } else {
        Vec::new()
    };
    for i in hit {
        let seg = &mut el.text_segments[i];
        apply_patch(seg, patch);
        if let Some(step) = step {
            seg.font_size = Some(step_shape_font_px(
                seg.font_size
                    .or(fallback_px)
                    .or_else(|| level_px.get(i).copied().flatten()),
                step == FontStep::Grow,
            ));
        }
    }
    Ok(())
}

/// How Change Case rewrites letters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseMode {
    /// First letter of each sentence in capitals, every other letter in lower case.
    Sentence,
    Lower,
    Upper,
    /// First letter of each word in capitals; the rest is left as it is.
    EachWord,
    /// Upper case becomes lower case and the other way round.
    Toggle,
}

impl CaseMode {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "sentence" => Self::Sentence,
            "lower" => Self::Lower,
            "upper" => Self::Upper,
            "each-word" => Self::EachWord,
            "toggle" => Self::Toggle,
            _ => return None,
        })
    }
}

/// `c` in the other case when that is one code point, else `c`: the text keeps its length, so no caret offset, run
/// boundary or format range moves (`ß` stays `ß` in upper case rather than becoming `SS`).
fn recase_char(c: char, upper: bool) -> char {
    let mut mapped: Vec<char> = if upper {
        c.to_uppercase().collect()
    } else {
        c.to_lowercase().collect()
    };
    if mapped.len() == 1 {
        mapped.remove(0)
    } else {
        c
    }
}

/// `chars` with `from..to` recased. Context outside the range counts (whether a letter starts a sentence or a word),
/// so a word selected in the middle of a sentence is not capitalised by Sentence case.
pub fn recase(chars: &[char], from: usize, to: usize, mode: CaseMode) -> Vec<char> {
    let mut out = chars.to_vec();
    let mut sentence_start = true;
    let mut after_terminator = false;
    let mut word_start = true;
    for (i, &c) in chars.iter().enumerate() {
        let inside = i >= from && i < to;
        if c.is_alphabetic() {
            if inside {
                out[i] = match mode {
                    CaseMode::Lower => recase_char(c, false),
                    CaseMode::Upper => recase_char(c, true),
                    CaseMode::Sentence => recase_char(c, sentence_start),
                    CaseMode::EachWord if word_start => recase_char(c, true),
                    CaseMode::EachWord => c,
                    CaseMode::Toggle if c.is_uppercase() => recase_char(c, false),
                    CaseMode::Toggle => recase_char(c, true),
                };
            }
            sentence_start = false;
            after_terminator = false;
            word_start = false;
        } else if c == '\n' || c == '\u{b}' {
            sentence_start = true;
            after_terminator = false;
            word_start = true;
        } else if c.is_whitespace() {
            if after_terminator {
                sentence_start = true;
            }
            word_start = true;
        } else if matches!(c, '.' | '?' | '!') {
            after_terminator = true;
            word_start = true;
        } else if c.is_alphanumeric() {
            // A digit inside a word keeps it one word.
            after_terminator = false;
            word_start = false;
        } else {
            after_terminator = false;
            // An apostrophe joins its word ("don't"); other punctuation starts a new one ("well-known").
            word_start = !matches!(c, '\'' | '\u{2019}');
        }
    }
    out
}

/// Change the case of the text in `from..to`, keeping every run boundary and run format.
pub fn change_case(
    el: &mut EditableElement,
    from: usize,
    to: usize,
    mode: CaseMode,
) -> Result<(), String> {
    if !super::text::has_text_properties(el) {
        return Err("setShapeRangeCase: element has no text".into());
    }
    check_range(el, from, to)?;
    // The flat text one code point per position, as the offsets count it.
    let flat: Vec<char> = el
        .text_segments
        .iter()
        .filter(|s| !s.is_list_marker)
        .flat_map(|s| {
            if is_separator(s) {
                vec!['\n']
            } else if s.is_line_break {
                vec![super::shapes::LINE_BREAK_CHAR]
            } else if s.field.is_some() {
                vec![super::shapes::FIELD_CHAR]
            } else {
                s.text.chars().collect()
            }
        })
        .collect();
    let recased = recase(&flat, from, to, mode);
    if recased == flat {
        return Ok(());
    }
    let hit = isolate_range(el, from, to)?;
    let mut pos = 0;
    let mut starts = Vec::with_capacity(el.text_segments.len());
    for seg in &el.text_segments {
        starts.push(pos);
        pos += width(seg);
    }
    for i in hit {
        let seg = &mut el.text_segments[i];
        let n = seg.text.chars().count();
        seg.text = recased[starts[i]..starts[i] + n].iter().collect();
    }
    el.text = Some(super::shapes::summary_text_of(
        &el.text_segments,
        &el.level_bullet_info,
    ));
    Ok(())
}

/// Align the paragraphs `from..=to` (all of them when none is named).
pub fn align_paragraphs(
    el: &mut EditableElement,
    from: Option<u32>,
    to: Option<u32>,
    align: &str,
) -> Result<(), String> {
    if !matches!(
        align,
        "left" | "center" | "right" | "justify" | "justLow" | "dist" | "thaiDist"
    ) {
        return Err(format!("setShapeParagraphAlign align {align}"));
    }
    if !super::text::has_text_properties(el) {
        return Err("setShapeParagraphAlign: element has no text".into());
    }
    if el.text_segments.is_empty() {
        el.text_segments.push(TextSegmentSnap::default());
    }
    // Each paragraph's first segment carries its properties; an empty paragraph gets a placeholder segment for it.
    for range in super::text::paragraph_ranges(&el.text_segments)
        .into_iter()
        .rev()
    {
        if range.is_empty() {
            el.text_segments
                .insert(range.start, TextSegmentSnap::default());
        }
    }
    let firsts: Vec<usize> = super::text::paragraph_ranges(&el.text_segments)
        .into_iter()
        .map(|r| r.start)
        .collect();
    let (lo, hi) = match (from, to) {
        (Some(f), Some(t)) => (f as usize, t as usize),
        (None, None) => (0, firsts.len() - 1),
        _ => return Err("fromParagraph and toParagraph go together".into()),
    };
    if lo > hi || hi >= firsts.len() {
        return Err(format!(
            "paragraphs {lo}..={hi} are outside the shape's {} paragraph(s)",
            firsts.len()
        ));
    }
    for &i in &firsts[lo..=hi] {
        el.text_segments[i].align = Some(align.to_owned());
    }
    Ok(())
}

fn range_args(args: &Value) -> Result<(usize, usize), EditError> {
    let get = |key: &str| {
        args.get(key)
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| EditError::Other {
                message: format!("setShapeRangeStyle: `{key}` must be a code point offset"),
            })
    };
    Ok((get("from")?, get("to")?))
}

fn cs(label: &str) -> ChangeSet {
    ChangeSet::new(ChangeKind::Format, label)
}

pub fn register_range_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("setShapeRangeStyle", "setShapeRangeStyle").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let (from, to) = range_args(args)?;
            let step = match args.get("fontStep").and_then(Value::as_str) {
                None => None,
                Some("grow") => Some(FontStep::Grow),
                Some("shrink") => Some(FontStep::Shrink),
                Some(other) => {
                    return Err(EditError::Other {
                        message: format!(
                            "setShapeRangeStyle: fontStep `{other}` is not grow or shrink"
                        ),
                    })
                }
            };
            let patch = patch_from_args(args);
            h.style_range(
                slide,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                from,
                to,
                &patch,
                step,
            )
            .map_err(map_err)?;
            Ok(cs("setShapeRangeStyle"))
        }),
    );
    registry.register(
        Command::stub("setShapeRangeCase", "setShapeRangeCase").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let (from, to) = range_args(args)?;
            let name = arg_str(args, "mode")?;
            let mode = CaseMode::parse(name).ok_or_else(|| EditError::Other {
                message: format!("setShapeRangeCase: mode `{name}` is not a Change Case mode"),
            })?;
            {
                let slide_ref = h.slide_mut(slide).map_err(map_err)?;
                let idx = PptxHost::resolve_index(
                    slide_ref,
                    arg_id(args),
                    arg_u32_opt(args, "elementIndex"),
                )
                .map_err(map_err)?;
                change_case(&mut slide_ref.elements[idx], from, to, mode).map_err(map_err)?;
            }
            h.touch(slide).map_err(map_err)?;
            Ok(cs("setShapeRangeCase"))
        }),
    );
    // The paragraph form of `setShapeParagraphAlign`: `fromParagraph` / `toParagraph`, or every paragraph.
    registry.register(
        Command::stub("setShapeParagraphsAlign", "setShapeParagraphsAlign").with_runner(
            |host, args| {
                let h = host_mut(host)?;
                let slide = arg_u32(args, "slideIndex")?;
                let align = arg_str(args, "align")?.to_owned();
                h.align_paragraphs(
                    slide,
                    arg_id(args),
                    arg_u32_opt(args, "elementIndex"),
                    arg_u32_opt(args, "fromParagraph"),
                    arg_u32_opt(args, "toParagraph"),
                    &align,
                )
                .map_err(map_err)?;
                Ok(cs("setShapeParagraphsAlign"))
            },
        ),
    );
}

impl PptxHost {
    #[allow(clippy::too_many_arguments)]
    pub fn style_range(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        from: usize,
        to: usize,
        patch: &TextStylePatch<'_>,
        step: Option<FontStep>,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            style_range(&mut slide.elements[idx], from, to, patch, step)?;
        }
        self.touch(slide_index)
    }

    pub fn align_paragraphs(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        from: Option<u32>,
        to: Option<u32>,
        align: &str,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            align_paragraphs(&mut slide.elements[idx], from, to, align)?;
        }
        self.touch(slide_index)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::editor::PptxEditor;

    const DECK: &[u8] = include_bytes!("../../../../../fixtures/real/pptx/poi-60810.pptx");

    /// poi-60810 slide 1: the body has twelve paragraphs, "Purpose: " first, three of them at list level 1.
    fn open_body(bytes: &[u8]) -> (PptxEditor, String) {
        let mut ed = PptxEditor::open(bytes).expect("open");
        let id = ed.session.host.slides[0]
            .elements
            .iter()
            .find(|e| {
                e.text_segments
                    .first()
                    .is_some_and(|s| s.text.starts_with("Purpose"))
            })
            .expect("body")
            .id
            .clone();
        ed.select_elements(vec![id.clone()]);
        (ed, id)
    }

    fn body<'a>(ed: &'a PptxEditor, id: &str) -> &'a EditableElement {
        ed.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.id == id)
            .expect("shape")
    }

    fn pt(px: f64) -> f64 {
        (px * 72.0 / 96.0 * 100.0).round() / 100.0
    }

    /// `(text, size in points)` of every run with text.
    fn sizes(el: &EditableElement) -> Vec<(String, Option<f64>)> {
        el.text_segments
            .iter()
            .filter(|s| is_styled_text(s))
            .map(|s| (s.text.clone(), s.font_size.map(pt)))
            .collect()
    }

    /// The first segment of each paragraph, which carries its properties.
    fn firsts(el: &EditableElement) -> Vec<&TextSegmentSnap> {
        super::super::text::paragraph_ranges(&el.text_segments)
            .into_iter()
            .map(|r| &el.text_segments[r.start])
            .collect()
    }

    fn reopened(ed: &mut PptxEditor) -> (PptxEditor, String) {
        let saved = ed.save().expect("save");
        open_body(&saved)
    }

    #[test]
    fn catches_grow_and_shrink_font_on_a_selection_stepping_the_whole_shape() {
        // Catches: Increase / Decrease Font Size with some text selected stepping the whole shape (the old shape-level
        // step), and with nothing selected stepping only the first run, so the runs the user did not select change or
        // the ones they did not skip stay behind.
        let (mut ed, id) = open_body(DECK);
        let before = sizes(body(&ed, &id));
        assert_eq!(before[0], ("Purpose: ".to_owned(), Some(16.0)));
        // "Purpose" selected: only that word steps, 16 -> 18.
        ed.dispatch_command("home.grow-font", &json!({ "rangeFrom": 0, "rangeTo": 7 }))
            .expect("grow");
        let grown = sizes(body(&ed, &id));
        assert_eq!(grown[0], ("Purpose".to_owned(), Some(18.0)));
        assert_eq!(grown[1], (": ".to_owned(), Some(16.0)));
        assert_eq!(
            grown[2..],
            before[1..],
            "runs outside the selection are untouched"
        );
        // It survives a save: the split run is two runs in the file.
        let (again, id2) = reopened(&mut ed);
        assert_eq!(sizes(body(&again, &id2))[..2], grown[..2]);
        // A step down from 18 lands on 16 again.
        ed.dispatch_command("home.shrink-font", &json!({ "rangeFrom": 0, "rangeTo": 7 }))
            .expect("shrink");
        assert_eq!(sizes(body(&ed, &id))[0], ("Purpose".to_owned(), Some(16.0)));
        // The shape selected, no text selection: every run steps by its own size (16 -> 18, 14 -> 16, 12 -> 14).
        let split = sizes(body(&ed, &id));
        ed.dispatch_command("home.grow-font", &Value::Null)
            .expect("grow all");
        let all = sizes(body(&ed, &id));
        let stepped: Vec<Option<f64>> = all.iter().map(|(_, s)| *s).collect();
        assert_eq!(all.len(), split.len(), "no run was split or lost");
        for ((text, was), now) in split.iter().zip(&stepped) {
            let want = match was {
                Some(16.0) => Some(18.0),
                Some(14.0) => Some(16.0),
                Some(12.0) => Some(14.0),
                other => panic!("run {text:?} has unexpected size {other:?}"),
            };
            assert_eq!(*now, want, "run {text:?}");
        }
    }

    #[test]
    fn catches_a_format_on_part_of_a_run_lost_on_save_or_not_toggling_off() {
        // Catches: Bold on some characters of a run changing only the model (the split run saved as one run, so the
        // reopened file has no bold word), and a second Bold on the same word turning it on again instead of off.
        let (mut ed, id) = open_body(DECK);
        let range = json!({ "rangeFrom": 0, "rangeTo": 7 });
        ed.dispatch_command("home.bold", &range).expect("bold");
        let (again, id2) = reopened(&mut ed);
        let runs: Vec<(String, bool)> = body(&again, &id2)
            .text_segments
            .iter()
            .filter(|s| is_styled_text(s))
            .take(2)
            .map(|s| (s.text.clone(), s.bold))
            .collect();
        assert_eq!(
            runs,
            vec![("Purpose".to_owned(), true), (": ".to_owned(), false)]
        );
        ed.dispatch_command("home.bold", &range).expect("unbold");
        assert!(body(&ed, &id).text_segments.iter().all(|s| !s.bold));
    }

    #[test]
    fn catches_a_character_format_on_a_selected_shape_reaching_only_one_run() {
        // Catches: Bold (or any character format) with the shape selected and no text range changing only the run the
        // shape's text style is read from, so the other runs stay plain; the toggle not turning off only when every
        // run has it; the file not carrying every run's format.
        let (mut ed, id) = open_body(DECK);
        let bolds = |ed: &PptxEditor, id: &str| -> Vec<bool> {
            body(ed, id)
                .text_segments
                .iter()
                .filter(|s| is_styled_text(s))
                .map(|s| s.bold)
                .collect()
        };
        // Mixed runs: only "Purpose" is bold.
        ed.dispatch_command("home.bold", &json!({ "rangeFrom": 0, "rangeTo": 7 }))
            .expect("bold a word");
        let mixed = bolds(&ed, &id);
        assert!(mixed.iter().any(|b| *b) && mixed.iter().any(|b| !*b));
        // Not every run has it: Bold turns it on for all of them.
        ed.dispatch_command("home.bold", &Value::Null)
            .expect("bold all");
        assert!(bolds(&ed, &id).iter().all(|b| *b), "every run is bold");
        let (again, id2) = reopened(&mut ed);
        assert!(bolds(&again, &id2).iter().all(|b| *b), "saved: every run");
        // Every run has it: Bold turns it off for all of them.
        ed.dispatch_command("home.bold", &Value::Null)
            .expect("unbold all");
        assert!(bolds(&ed, &id).iter().all(|b| !*b), "every run is plain");
        // One undo step takes the shape-wide format back.
        ed.dispatch_command("edit.undo", &Value::Null)
            .expect("undo");
        assert!(bolds(&ed, &id).iter().all(|b| *b), "undo restores all bold");
    }

    #[test]
    fn catches_paragraph_commands_reaching_only_the_first_paragraph_of_a_selection() {
        // Catches: Center and Increase List Level acting on paragraph 1 (the old `paragraphIndex: 0`) or on a single
        // paragraph when the selection spans several, and Center rewriting the first paragraph's pPr from a later one.
        let (mut ed, id) = open_body(DECK);
        let span = json!({ "fromParagraph": 5, "toParagraph": 7 });
        ed.dispatch_command("home.align-center", &span)
            .expect("center");
        ed.dispatch_command("home.indent", &span).expect("indent");
        let (again, id2) = reopened(&mut ed);
        let paras = firsts(body(&again, &id2));
        assert_eq!(paras.len(), 12);
        let aligned: Vec<bool> = paras
            .iter()
            .map(|s| s.align.as_deref() == Some("center"))
            .collect();
        assert_eq!(
            aligned,
            (0..12).map(|i| (5..=7).contains(&i)).collect::<Vec<_>>()
        );
        let levels: Vec<u8> = paras.iter().map(|s| s.level.unwrap_or(0)).collect();
        assert_eq!(levels, vec![0, 0, 0, 0, 0, 2, 2, 2, 0, 0, 0, 0]);
        // The shape selected with no paragraph named: all of its paragraphs.
        ed.dispatch_command("home.align-right", &Value::Null)
            .expect("right");
        assert!(firsts(body(&ed, &id))
            .iter()
            .all(|s| s.align.as_deref() == Some("right")));
    }

    /// Each `a:p` of the saved body placeholder (slide 1), as saved.
    fn saved_paragraphs(saved: &[u8]) -> Vec<String> {
        let mut pkg = nitro_xml_opc::opc::Package::open(saved).expect("package");
        let xml = pkg
            .text("ppt/slides/slide1.xml")
            .expect("read")
            .expect("slide")
            .to_owned();
        let sp = xml
            .split("<p:sp>")
            .find(|s| s.contains("Content Placeholder"))
            .expect("body");
        sp.split("<a:p>").skip(1).map(str::to_owned).collect()
    }

    /// The paragraph indexes whose saved XML differs between two saves.
    fn changed_between(before: &[u8], after: &[u8]) -> Vec<usize> {
        let (a, b) = (saved_paragraphs(before), saved_paragraphs(after));
        assert_eq!(a.len(), b.len(), "paragraph count");
        (0..a.len()).filter(|i| a[*i] != b[*i]).collect()
    }

    fn list_kinds(saved: &[u8]) -> Vec<&'static str> {
        saved_paragraphs(saved)
            .iter()
            .map(|p| {
                if p.contains("<a:buAutoNum") {
                    "num"
                } else if p.contains("<a:buChar") {
                    "bullet"
                } else if p.contains("<a:buNone") {
                    "none"
                } else {
                    ""
                }
            })
            .collect()
    }

    fn spacings(saved: &[u8]) -> Vec<Option<u32>> {
        saved_paragraphs(saved)
            .iter()
            .map(|p| {
                let key = "<a:lnSpc><a:spcPct val=\"";
                let at = p.find(key)? + key.len();
                p[at..at + p[at..].find('"')?].parse().ok()
            })
            .collect()
    }

    #[test]
    fn catches_bullets_numbering_and_line_spacing_ignoring_the_paragraphs_the_caret_or_selection_touches(
    ) {
        // Catches: Bullets, Numbering and Line Spacing acting on every paragraph of the shape (the old behaviour) when a
        // caret or a three-paragraph selection touches fewer, or on only the first paragraph of the selection; the
        // toggle turning on again when every touched paragraph already has the list; numbers left stale after a
        // paragraph left the list; paragraphs the command did not touch changing a byte in the saved file; a
        // selection of paragraphs the text does not have being clamped instead of refused.
        let (mut ed, id) = open_body(DECK);
        // A slide that was edited is written out again (attribute order and all), so the paragraphs the commands do not
        // touch are compared with the slide as saved after a no-op edit: hiding and showing it.
        for _ in 0..2 {
            ed.dispatch_command("home.hide-slide", &Value::Null)
                .expect("hide or show");
        }
        let start = ed.save().expect("save");
        let three = json!({ "fromParagraph": 5, "toParagraph": 7 });

        // The caret in one paragraph: only that one.
        ed.dispatch_command(
            "home.numbering",
            &json!({ "fromParagraph": 6, "toParagraph": 6 }),
        )
        .expect("numbering at the caret");
        let one = ed.save().expect("save");
        assert_eq!(changed_between(&start, &one), vec![6]);
        assert_eq!(list_kinds(&one)[6], "num");

        // A three-paragraph selection: all three, and only them (the numbered one becomes a bullet).
        ed.dispatch_command("home.bullets", &three)
            .expect("bullets");
        let bullets = ed.save().expect("save");
        assert_eq!(changed_between(&start, &bullets), vec![5, 6, 7]);
        assert_eq!(&list_kinds(&bullets)[5..8], ["bullet", "bullet", "bullet"]);
        // Every touched paragraph has them: the same button turns them off, for those paragraphs only.
        ed.dispatch_command("home.bullets", &three)
            .expect("bullets off");
        let off = ed.save().expect("save");
        assert_eq!(&list_kinds(&off)[5..8], ["none", "none", "none"]);
        assert_eq!(changed_between(&start, &off), vec![5, 6, 7]);

        // Numbers follow the list: 1. 2. 3., and when the first leaves it the others move up.
        ed.dispatch_command("home.numbering", &three)
            .expect("numbering");
        let numbered = |ed: &PptxEditor| -> Vec<u32> {
            firsts(body(ed, &id))
                .iter()
                .filter_map(|s| s.bullet_info.as_ref())
                .filter(|b| b.auto_num_type.is_some() && !b.none)
                .filter_map(|b| b.paragraph_index)
                .collect()
        };
        assert_eq!(numbered(&ed), vec![0, 1, 2]);
        ed.dispatch_command(
            "home.numbering",
            &json!({ "fromParagraph": 5, "toParagraph": 5 }),
        )
        .expect("first leaves the list");
        assert_eq!(numbered(&ed), vec![0, 1], "the later numbers moved up");
        let renumbered = ed.save().expect("save");
        assert_eq!(&list_kinds(&renumbered)[5..8], ["none", "num", "num"]);
        assert!(
            !saved_paragraphs(&renumbered)
                .iter()
                .any(|p| p.contains("<a:t>1.")),
            "no number is saved as text"
        );

        // Line Spacing: the touched paragraphs, and one undo step.
        let before_spacing = ed.save().expect("save");
        ed.dispatch_command(
            "home.line-spacing",
            &json!({ "spacing": 1.5, "fromParagraph": 5, "toParagraph": 7 }),
        )
        .expect("spacing");
        let spaced = ed.save().expect("save");
        assert_eq!(changed_between(&before_spacing, &spaced), vec![5, 6, 7]);
        let want: Vec<Option<u32>> = (0..12)
            .map(|i| (5..=7).contains(&i).then_some(150_000))
            .collect();
        assert_eq!(spacings(&spaced), want);
        ed.dispatch_command("edit.undo", &Value::Null)
            .expect("undo spacing");
        assert_eq!(ed.save().expect("save"), before_spacing, "one undo step");

        // The shape selected, no paragraph named: all of them, and the toggle reads them all (mixed: on).
        ed.dispatch_command("home.numbering", &Value::Null)
            .expect("whole shape");
        assert!(list_kinds(&ed.save().expect("save"))
            .iter()
            .all(|k| *k == "num"));
        ed.dispatch_command("home.numbering", &Value::Null)
            .expect("whole shape off");
        assert!(list_kinds(&ed.save().expect("save"))
            .iter()
            .all(|k| *k == "none"));
        ed.dispatch_command("home.line-spacing", &json!({ "spacing": 2.0 }))
            .expect("all");
        assert!(spacings(&ed.save().expect("save"))
            .iter()
            .all(|s| *s == Some(200_000)));

        // A range the text does not have, or half a range, is refused and changes nothing.
        let held = ed.save().expect("save");
        for (cmd, args) in [
            (
                "home.bullets",
                json!({ "fromParagraph": 4, "toParagraph": 40 }),
            ),
            (
                "home.numbering",
                json!({ "fromParagraph": 7, "toParagraph": 5 }),
            ),
            (
                "home.line-spacing",
                json!({ "spacing": 1.5, "fromParagraph": 3 }),
            ),
            (
                "home.line-spacing",
                json!({ "spacing": 1.5, "fromParagraph": 11, "toParagraph": 12 }),
            ),
        ] {
            ed.dispatch_command(cmd, &args)
                .expect_err(&format!("{cmd} {args}"));
        }
        assert_eq!(ed.save().expect("save"), held);

        // The saved file reads back as the model has it.
        let (again, id2) = reopened(&mut ed);
        assert_eq!(
            firsts(body(&again, &id2))
                .iter()
                .map(|s| s.line_spacing_pct)
                .collect::<Vec<_>>(),
            vec![Some(200_000); 12]
        );
    }

    fn slide_xml(ed: &mut PptxEditor) -> String {
        let saved = ed.save().expect("save");
        let mut pkg = nitro_xml_opc::opc::Package::open(&saved).expect("package");
        pkg.text("ppt/slides/slide1.xml")
            .expect("text")
            .expect("slide part")
            .to_owned()
    }

    /// The `a:rPr` of the run whose text is exactly `text`.
    fn rpr_of<'a>(xml: &'a str, text: &str) -> &'a str {
        let at = xml
            .find(&format!("<a:t>{text}</a:t>"))
            .unwrap_or_else(|| panic!("no run `{text}` in {xml}"));
        let start = xml[..at].rfind("<a:r>").expect("run start");
        &xml[start..at]
    }

    fn runs_of(el: &EditableElement) -> Vec<(String, bool)> {
        el.text_segments
            .iter()
            .filter(|s| is_styled_text(s))
            .take(2)
            .map(|s| (s.text.clone(), s.bold))
            .collect()
    }

    #[test]
    fn catches_highlight_and_spacing_lost_between_the_command_and_the_saved_run() {
        // Catches: Text Highlight Color not writing a:rPr/a:highlight/a:srgbClr (or writing it after a:latin, out of
        // schema order), No Highlight leaving it behind, Character Spacing writing points instead of hundredths into
        // a:rPr/@spc, a spacing finer than a hundredth or a theme-colour highlight being accepted, or either format
        // taking more than one undo step.
        let (mut ed, id) = open_body(DECK);
        let done = ed.session.history.done().len();
        let range = |extra: Value| {
            let mut args = json!({ "rangeFrom": 0, "rangeTo": 7 });
            args.as_object_mut()
                .expect("object")
                .extend(extra.as_object().expect("object").clone());
            args
        };
        ed.dispatch_command("home.highlight", &range(json!({ "color": "FFFF00" })))
            .expect("highlight");
        ed.dispatch_command("home.char-spacing", &range(json!({ "points": -1.5 })))
            .expect("spacing");
        assert_eq!(ed.session.history.done().len(), done + 2, "one step each");
        let xml = slide_xml(&mut ed);
        let rpr = rpr_of(&xml, "Purpose");
        assert!(rpr.contains(r#" spc="-150""#), "{rpr}");
        assert!(
            rpr.contains(r#"</a:highlight><a:latin"#)
                && rpr.contains(r#"<a:highlight><a:srgbClr val="FFFF00"/></a:highlight>"#),
            "{rpr}"
        );
        let (again, id2) = reopened(&mut ed);
        let el = body(&again, &id2);
        assert_eq!(el.text_segments[0].highlight.as_deref(), Some("FFFF00"));
        assert_eq!(el.text_segments[0].spacing, Some(-150));
        assert_eq!(el.text_segments[1].highlight, None, "the rest is untouched");
        // Normal is written, not dropped: it overrides an inherited spacing.
        ed.dispatch_command("home.char-spacing", &range(json!({ "points": 0 })))
            .expect("normal");
        assert!(rpr_of(&slide_xml(&mut ed), "Purpose").contains(r#" spc="0""#));
        ed.dispatch_command("home.highlight", &range(json!({ "none": true })))
            .expect("no highlight");
        let xml = slide_xml(&mut ed);
        assert!(!xml.contains("<a:highlight"), "No Highlight left it behind");
        for bad in [
            json!({ "points": 1.234 }),
            json!({ "points": "wide" }),
            json!({ "points": 5000 }),
        ] {
            assert!(
                ed.dispatch_command("home.char-spacing", &range(bad.clone()))
                    .is_err(),
                "{bad}"
            );
        }
        for bad in [
            json!({ "scheme": "accent1" }),
            json!({ "color": "FFF" }),
            json!({ "color": "FFFF00", "none": true }),
        ] {
            assert!(
                ed.dispatch_command("home.highlight", &range(bad.clone()))
                    .is_err(),
                "{bad}"
            );
        }
        assert!(body(&ed, &id).text_segments[0].highlight.is_none());
    }

    #[test]
    fn catches_change_case_losing_run_boundaries_or_formats() {
        // Catches: Change Case rewriting the shape text as one run (so a bold word loses its bold and the run
        // boundary moves), changing the text length (so the saved runs and the caret offsets drift), reading a
        // selection mid-sentence as a sentence start, or taking more than one undo step.
        let (mut ed, id) = open_body(DECK);
        ed.dispatch_command("home.bold", &json!({ "rangeFrom": 0, "rangeTo": 7 }))
            .expect("bold");
        let run = |ed: &PptxEditor| runs_of(body(ed, &id));
        let done = ed.session.history.done().len();
        // The range straddles the boundary between "Purpose" (bold) and ": " (plain).
        for (mode, want) in [
            ("upper", "PURPOSE"),
            ("lower", "purpose"),
            ("each-word", "Purpose"),
            ("toggle", "pURPOSE"),
            ("sentence", "Purpose"),
        ] {
            ed.dispatch_command(
                "home.change-case",
                &json!({ "mode": mode, "rangeFrom": 0, "rangeTo": 9 }),
            )
            .expect(mode);
            assert_eq!(
                run(&ed),
                vec![(want.to_owned(), true), (": ".to_owned(), false)],
                "{mode}"
            );
        }
        assert_eq!(ed.session.history.done().len(), done + 5, "one step each");
        ed.dispatch_command(
            "home.change-case",
            &json!({ "mode": "upper", "rangeFrom": 0, "rangeTo": 9 }),
        )
        .expect("upper");
        let saved = ed.save().expect("save");
        let again = PptxEditor::open(&saved).expect("reopen");
        assert_eq!(
            runs_of(body(&again, &id)),
            vec![("PURPOSE".to_owned(), true), (": ".to_owned(), false)]
        );
        ed.session.undo().expect("undo");
        assert_eq!(run(&ed)[0].0, "Purpose");
        // A word selected inside a sentence is not a sentence start: Sentence case lowers it.
        let flat: Vec<char> = "Say HELLO. NOW it works".chars().collect();
        let out: String = recase(&flat, 4, 9, CaseMode::Sentence)
            .into_iter()
            .collect();
        assert_eq!(out, "Say hello. NOW it works");
        let out: String = recase(&flat, 0, flat.len(), CaseMode::Sentence)
            .into_iter()
            .collect();
        assert_eq!(out, "Say hello. Now it works");
        // A letter that grows when recased keeps its length.
        let flat: Vec<char> = "stra\u{df}e".chars().collect();
        let out: String = recase(&flat, 0, 6, CaseMode::Upper).into_iter().collect();
        assert_eq!(out, "STRA\u{df}E");
    }

    #[test]
    fn catches_clear_formatting_dropping_lang_or_leaving_direct_formats() {
        // Catches: Clear All Formatting leaving a direct size, face, bold, colour, spacing or highlight on the run, or
        // stripping the language and spell-check tags (lang, dirty) with them, or touching the runs outside the range.
        let (mut ed, _) = open_body(DECK);
        let range = json!({ "rangeFrom": 0, "rangeTo": 7 });
        for (cmd, extra) in [
            ("home.bold", json!({})),
            ("home.font-color", json!({ "color": "C00000" })),
            ("home.highlight", json!({ "color": "00FF00" })),
            ("home.char-spacing", json!({ "points": 3 })),
        ] {
            let mut args = range.clone();
            args.as_object_mut()
                .expect("object")
                .extend(extra.as_object().expect("object").clone());
            ed.dispatch_command(cmd, &args).expect(cmd);
        }
        let xml = slide_xml(&mut ed);
        let before = rpr_of(&xml, "Purpose");
        assert!(before.contains(r#" b="1""#) && before.contains(r#" spc="300""#));
        let done = ed.session.history.done().len();
        ed.dispatch_command("home.clear-format", &range)
            .expect("clear");
        assert_eq!(ed.session.history.done().len(), done + 1, "one step");
        let xml = slide_xml(&mut ed);
        let after = rpr_of(&xml, "Purpose");
        assert!(
            after.contains(r#"lang="en-US""#) && after.contains(r#"dirty="0""#),
            "lang and dirty are kept: {after}"
        );
        for gone in [
            " sz=",
            " b=",
            " spc=",
            "<a:highlight",
            "<a:solidFill",
            "<a:latin",
        ] {
            assert!(!after.contains(gone), "{gone} left on the run: {after}");
        }
        let rest = rpr_of(&xml, ": ");
        assert!(
            rest.contains(r#" sz="1600""#) && rest.contains("<a:latin"),
            "the text outside the range kept its formats: {rest}"
        );
        // The whole shape (no range): every run goes back to what it inherits.
        ed.dispatch_command("home.clear-format", &Value::Null)
            .expect("clear all");
        let xml = slide_xml(&mut ed);
        let all = rpr_of(
            &xml,
            "To provide an overview of the Talent Review process for HRBPs",
        );
        assert!(!all.contains(" sz=") && !all.contains("<a:latin"), "{all}");
        assert!(all.contains(r#"lang="en-US""#), "{all}");
    }

    #[test]
    fn catches_text_formats_on_several_shapes_taking_one_undo_step_each() {
        // Catches: a text format, Change Case or Clear All Formatting on several selected shapes being one undo step
        // per shape (Undo then reverts only the last shape), or reaching only the first shape, or the shapes' own text
        // going to the format of the primary shape.
        let (mut ed, body_id) = open_body(DECK);
        let title_id = ed.session.host.slides[0]
            .elements
            .iter()
            .find(|e| {
                e.text_segments
                    .first()
                    .is_some_and(|s| s.text.starts_with("Today"))
            })
            .expect("title")
            .id
            .clone();
        ed.select_elements(vec![title_id.clone(), body_id.clone()]);
        let done = ed.session.history.done().len();
        ed.dispatch_command("home.highlight", &json!({ "color": "FFFF00" }))
            .expect("highlight both");
        ed.dispatch_command("home.change-case", &json!({ "mode": "upper" }))
            .expect("upper both");
        assert_eq!(ed.session.history.done().len(), done + 2, "one step each");
        for id in [&title_id, &body_id] {
            let el = body(&ed, id);
            assert!(
                el.text_segments
                    .iter()
                    .filter(|s| is_styled_text(s))
                    .all(|s| s.highlight.as_deref() == Some("FFFF00")
                        && s.text == s.text.to_uppercase()),
                "{id}: every run highlighted and in capitals"
            );
        }
        ed.session.undo().expect("undo case");
        assert_eq!(
            body(&ed, &title_id).text_segments[0].text,
            "Today\u{2019}s session"
        );
        assert_eq!(body(&ed, &body_id).text_segments[0].text, "Purpose: ");
        ed.session.undo().expect("undo highlight");
        for id in [&title_id, &body_id] {
            assert!(
                body(&ed, id)
                    .text_segments
                    .iter()
                    .all(|s| s.highlight.is_none()),
                "{id}: one undo took the highlight off both shapes"
            );
        }
    }

    #[test]
    fn catches_partial_run_format_in_a_bulleted_paragraph_failing_the_save() {
        // Catches: Bold or Grow Font on part of a run in a paragraph whose list marker segment is in the model failing
        // the save with "runs were written for N text segments" (the marker is a segment but never a run), or the
        // bullet / the other runs' formatting being lost.
        let (mut ed, id) = open_body(DECK);
        ed.session
            .host
            .set_bullets(0, Some(&id), None, "bullet", Some(0), Some(0))
            .expect("bullets");
        let el = body(&ed, &id);
        assert!(
            el.text_segments.iter().any(|s| s.is_list_marker),
            "a list marker segment"
        );
        let before = el
            .text_segments
            .iter()
            .filter(|s| is_styled_text(s))
            .count();
        // The marker is drawn, not typed, so it has no offsets: "Purp" is 0..4 of the flat text.
        let range = json!({ "rangeFrom": 0, "rangeTo": 4 });
        ed.dispatch_command("home.bold", &range).expect("bold");
        ed.dispatch_command("home.grow-font", &range).expect("grow");
        let saved = ed.save().expect("save with a bulleted partial format");
        let again = PptxEditor::open(&saved).expect("reopen");
        let el = again.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.text_segments.iter().any(|s| s.text == "Purp"))
            .expect("body");
        let first =
            &el.text_segments[super::super::text::paragraph_ranges(&el.text_segments)[0].start];
        assert!(first.bullet_info.is_some(), "the bullet survived the save");
        let runs: Vec<&TextSegmentSnap> = el
            .text_segments
            .iter()
            .filter(|s| is_styled_text(s))
            .collect();
        let purp = runs.iter().find(|s| s.text == "Purp").expect("Purp run");
        assert!(purp.bold);
        assert_eq!(purp.font_size.map(pt), Some(18.0));
        let rest = runs
            .iter()
            .find(|s| s.text == "ose: ")
            .expect("rest of the run");
        assert!(!rest.bold);
        assert_eq!(rest.font_size.map(pt), Some(16.0));
        assert_eq!(runs.len(), before + 1, "one run split into two, none lost");
    }
}
