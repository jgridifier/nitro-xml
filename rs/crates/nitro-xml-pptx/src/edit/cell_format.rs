// SPDX-License-Identifier: MIT
//! Character and paragraph formats of one table cell (#1269).
//!
//! A cell's text is flat in the model (paragraphs joined by `\n`), so its formatting rides next to it as ranges of
//! that text: a [`CellFormat`] names `from..to` (code points) and the character format fields set there. Later
//! entries win over earlier ones. Entries read from the opened file (`opened`) say what the runs already look like,
//! so a toggle such as Bold knows whether to turn off; only the entries made by an edit are written on save, over
//! the opened `a:rPr`. A text edit moves every range with the text ([`rebase`]), and text typed in takes the format
//! of the character it follows, as PowerPoint does.
//!
//! Paragraph formats are one entry per paragraph of the cell (or none while no paragraph was formatted).

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::host::{EditableElement, PptxHost};
use super::range::{apply_patch, patch_from_args, recase, CaseMode, FontStep};
use super::shapes::{arg_id, arg_u32, arg_u32_opt, host_mut, map_err, TextSegmentSnap};
use super::table::TableCellModel;
use crate::editor::step_shape_font_px;
pub use crate::table_cell_text::{ListKind, ParaList};

/// Character format fields set on `from..to` of a cell's text, named like the `setShapeRangeStyle` arguments.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CellFormat {
    pub from: usize,
    pub to: usize,
    pub style: Map<String, Value>,
    /// Read from the opened file: it is how the runs look already, so it is never written back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub opened: bool,
}

/// What an edit set on one paragraph of a cell, and the list the opened file's paragraph showed.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CellParaFormat {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    /// `a:lnSpc/a:spcPct/@val` (100000 is single).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "lineSpacingPct"
    )]
    pub line_spacing_pct: Option<i32>,
    /// The list and level the paragraph showed when the file was opened. It is never written back: it is what a
    /// Bullets or Numbering toggle reads, and what an edit's `list` and `level` are measured against.
    #[serde(default, skip_serializing_if = "ParaList::is_plain")]
    pub opened: ParaList,
    /// The list kind an edit set, when it differs from the opened one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<ListKind>,
    /// The list level (0 to 8) an edit set, when it differs from the opened one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u8>,
    /// The whole paragraph format Format Painter painted; the choices above are later ones over it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub painted: Option<Box<super::painter::ParaFormat>>,
}

impl CellParaFormat {
    /// The list kind the paragraph shows now.
    pub fn kind(&self) -> ListKind {
        self.list.unwrap_or(self.opened.kind)
    }

    /// The list level the paragraph is at now.
    pub fn level_now(&self) -> u8 {
        self.level.unwrap_or(self.opened.level)
    }

    /// Whether an edit set something on the paragraph (what save has to write).
    pub fn is_authored(&self) -> bool {
        self.align.is_some()
            || self.line_spacing_pct.is_some()
            || self.list.is_some()
            || self.level.is_some()
            || self.painted.is_some()
    }
}

/// The deepest list level (PowerPoint has nine, `lvl` 0 to 8).
pub const MAX_LIST_LEVEL: u8 = 8;

/// What a paragraph command sets.
#[derive(Debug, Clone, PartialEq)]
pub enum ParaChange {
    Align(String),
    LineSpacingPct(i32),
    /// Bullets, numbering or no list.
    List(ListKind),
    /// Increase (`1`) or Decrease (`-1`) List Level, one step each, within 0..=8.
    LevelDelta(i32),
}

/// Point size of the text of a cell that names none (PowerPoint's own default for table text).
pub const DEFAULT_CELL_FONT_PX: f64 = 18.0 * 96.0 / 72.0;

fn is_text(c: char) -> bool {
    c != '\n'
}

/// How many code points a cell's text has.
pub fn text_len(cell: &TableCellModel) -> usize {
    cell.text.chars().count()
}

/// The formats the runs of an opened cell carry, as ranges of its text ([`crate::table::cell_model_text`]). Empty when
/// the runs do not tile the text.
pub(crate) fn opened_formats(cell: &crate::table::TableCell) -> Vec<CellFormat> {
    let text = cell.model_text.as_ref().unwrap_or(&cell.text);
    let total = text.chars().count();
    let mut out = Vec::new();
    let mut whole = Map::new();
    if cell.font_bold {
        whole.insert("bold".into(), Value::Bool(true));
        out.push(CellFormat {
            from: 0,
            to: total,
            style: whole,
            opened: true,
        });
    }
    let Some(runs) = cell.rich.runs.as_ref() else {
        return out;
    };
    let mut pos = 0usize;
    let mut per_run = Vec::new();
    for run in runs {
        if run.is_paragraph_break || run.is_line_break {
            pos += 1;
            continue;
        }
        let len = if run.is_field {
            usize::from(!run.text.is_empty())
        } else {
            run.text.chars().count()
        };
        let mut style = Map::new();
        if run.bold {
            style.insert("bold".into(), Value::Bool(true));
        } else if run.not_bold && cell.font_bold {
            style.insert("bold".into(), Value::Bool(false));
        }
        if run.italic {
            style.insert("italic".into(), Value::Bool(true));
        }
        if run.underline {
            style.insert("underline".into(), Value::Bool(true));
        }
        if run.double_strike {
            style.insert("doubleStrike".into(), Value::Bool(true));
        } else if run.strikethrough {
            style.insert("strike".into(), Value::Bool(true));
        }
        if let Some(pt) = run.font_size.filter(|p| *p > 0.0) {
            style.insert("fontSize".into(), Value::from(pt * 96.0 / 72.0));
        }
        if let Some(face) = &run.font_family {
            style.insert("typeface".into(), Value::String(face.clone()));
        }
        if run.baseline != 0 {
            if let Ok(b) = i32::try_from(run.baseline) {
                style.insert("baseline".into(), Value::from(b));
            }
        }
        if !style.is_empty() && len > 0 {
            per_run.push(CellFormat {
                from: pos,
                to: pos + len,
                style,
                opened: true,
            });
        }
        pos += len;
    }
    if pos != total {
        return Vec::new();
    }
    out.extend(per_run);
    out
}

/// The list each paragraph of an opened cell shows, so a Bullets or Numbering toggle knows whether to turn off. Empty
/// when no paragraph shows a list or a level (the common cell), or when the cell's paragraphs are not the text's.
pub(crate) fn opened_paragraph_formats(cell: &crate::table::TableCell) -> Vec<CellParaFormat> {
    let paragraphs = 1 + cell.text.chars().filter(|c| *c == '\n').count();
    if cell.rich.lists.len() != paragraphs {
        return Vec::new();
    }
    cell.rich
        .lists
        .iter()
        .map(|opened| CellParaFormat {
            opened: *opened,
            ..CellParaFormat::default()
        })
        .collect()
}

/// The formats an edit set on the first character of the cell (or on the empty cell): what the first text typed into a
/// copy of it, or into it once emptied, takes.
pub(super) fn first_style(cell: &TableCellModel) -> Vec<Map<String, Value>> {
    if cell.text.is_empty() {
        return cell.typing_style.clone();
    }
    cell.formats
        .iter()
        .filter(|f| !f.opened && f.from == 0 && f.to > 0)
        .map(|f| f.style.clone())
        .collect()
}

/// The same for what the opened file shows on that character: the look `first_style` lies over.
pub(super) fn first_opened_style(cell: &TableCellModel) -> Vec<Map<String, Value>> {
    if cell.text.is_empty() {
        return cell.opened_style.clone();
    }
    cell.formats
        .iter()
        .filter(|f| f.opened && f.from == 0 && f.to > 0)
        .map(|f| f.style.clone())
        .collect()
}

/// The size an opened empty cell holds for text typed into it (`a:endParaRPr@sz`).
pub(crate) fn opened_empty_style(cell: &crate::table::TableCell) -> Vec<Map<String, Value>> {
    let text = cell.model_text.as_ref().unwrap_or(&cell.text);
    let size = cell.rich.style.font_size.filter(|pt| *pt > 0.0);
    match size {
        Some(pt) if text.is_empty() => {
            let mut style = Map::new();
            style.insert("fontSize".into(), Value::from(pt * 96.0 / 72.0));
            vec![style]
        }
        _ => Vec::new(),
    }
}

/// The cell's formats as patches, in order, ready to lay over a run.
fn layers(cell: &TableCellModel) -> Vec<(usize, usize, Value)> {
    if cell.text.is_empty() {
        return cell
            .opened_style
            .iter()
            .chain(&cell.typing_style)
            .map(|s| (0, 1, Value::Object(s.clone())))
            .collect();
    }
    cell.formats
        .iter()
        .map(|f| (f.from, f.to, Value::Object(f.style.clone())))
        .collect()
}

fn fold(layers: &[(usize, usize, Value)], at: usize) -> TextSegmentSnap {
    let mut seg = TextSegmentSnap::default();
    for (from, to, patch) in layers {
        if *from <= at && at < *to {
            apply_patch(&mut seg, &patch_from_args(patch));
        }
    }
    seg
}

fn check_range(cell: &TableCellModel, from: usize, to: usize) -> Result<(), String> {
    let total = text_len(cell);
    if from > to || to > total {
        return Err(format!(
            "text range {from}..{to} is outside the cell's {total} code points"
        ));
    }
    Ok(())
}

/// Whether every character of text in `from..to` satisfies `has`. `false` when the range has no text.
pub fn range_all(
    cell: &TableCellModel,
    from: usize,
    to: usize,
    has: impl Fn(&TextSegmentSnap) -> bool,
) -> Result<bool, String> {
    check_range(cell, from, to)?;
    let layers = layers(cell);
    let mut any = false;
    for (i, c) in cell.text.chars().enumerate().take(to).skip(from) {
        if is_text(c) {
            any = true;
            if !has(&fold(&layers, i)) {
                return Ok(false);
            }
        }
    }
    Ok(any)
}

/// What text typed at `offset` looks like now: the character before the caret, else the one after it, else (an empty
/// cell) what it holds for the text typed into it.
pub fn style_at(cell: &TableCellModel, offset: usize) -> TextSegmentSnap {
    let chars: Vec<char> = cell.text.chars().collect();
    let layers = layers(cell);
    let before = offset
        .checked_sub(1)
        .filter(|i| chars.get(*i).copied().is_some_and(is_text));
    let after = Some(offset).filter(|i| chars.get(*i).copied().is_some_and(is_text));
    match before.or(after) {
        Some(i) => fold(&layers, i),
        // An empty cell holds the format of the text typed into it.
        None if chars.is_empty() => fold(&layers, 0),
        None => TextSegmentSnap::default(),
    }
}

/// The font (a theme reference stays one) and size in px of the text in `from..to`, one entry per character, or with only
/// a caret of the text typed there: what the ribbon's font boxes show. Text that names none is in the theme's body font at
/// `default_px`.
pub fn shown_fonts(
    cell: &TableCellModel,
    (from, to): (usize, usize),
    default_px: f64,
) -> Vec<(String, f64)> {
    let shown = |seg: &TextSegmentSnap| {
        (
            seg.typeface.clone().unwrap_or_else(|| "+mn-lt".to_owned()),
            seg.font_size.unwrap_or(default_px),
        )
    };
    let layers = layers(cell);
    let mut fonts: Vec<(String, f64)> = Vec::new();
    for (i, _) in cell
        .text
        .chars()
        .enumerate()
        .take(to)
        .skip(from)
        .filter(|(_, c)| is_text(*c))
    {
        fonts.push(shown(&fold(&layers, i)));
    }
    if fonts.is_empty() {
        fonts.push(shown(&style_at(cell, from)));
    }
    fonts
}

/// Whether text command `command` (`home.bold`, ...) reads as pressed for `from..to` of a cell's text: all of it has the
/// format, or with no text there what is typed would have it. `None` for a command that is no such toggle.
pub fn mark_pressed(
    cell: &TableCellModel,
    (from, to): (usize, usize),
    command: &str,
) -> Option<bool> {
    let has: fn(&TextSegmentSnap) -> bool = match command {
        "home.bold" => |s| s.bold,
        "home.italic" => |s| s.italic,
        "home.underline" => |s| s.underline,
        "home.strikethrough" => |s| s.strike,
        "home.superscript" => |s| s.baseline == Some(super::text::BASELINE_SUPERSCRIPT),
        "home.subscript" => |s| s.baseline == Some(super::text::BASELINE_SUBSCRIPT),
        _ => return None,
    };
    let text = |(i, c): (usize, char)| (from..to).contains(&i) && is_text(c);
    if cell.text.chars().enumerate().any(text) {
        return range_all(cell, from, to, has).ok();
    }
    Some(has(&style_at(cell, from)))
}

/// Set the character format `style` on `from..to`. `step` grows or shrinks each run's own size one Office step
/// instead (a run with no size starts from `default_px`).
pub fn style_range(
    cell: &mut TableCellModel,
    from: usize,
    to: usize,
    style: &Map<String, Value>,
    step: Option<FontStep>,
    default_px: f64,
) -> Result<(), String> {
    check_range(cell, from, to)?;
    if cell.text.is_empty() {
        // An empty cell holds the format for the text typed into it.
        let mut style = style.clone();
        if let Some(step) = step {
            let now = fold(&layers(cell), 0).font_size.unwrap_or(default_px);
            let next = step_shape_font_px(Some(now), step == FontStep::Grow);
            style.insert("fontSize".into(), Value::from(next));
        }
        cell.typing_style.push(style);
        return Ok(());
    }
    let chars: Vec<char> = cell.text.chars().collect();
    if !chars[from..to].iter().copied().any(is_text) {
        return Err(format!("the range {from}..{to} covers no text"));
    }
    let Some(step) = step else {
        cell.formats.push(CellFormat {
            from,
            to,
            style: style.clone(),
            opened: false,
        });
        return Ok(());
    };
    // Each stretch of one size steps to its own next size.
    let layers = layers(cell);
    let mut stretches: Vec<(usize, usize, Option<f64>)> = Vec::new();
    for (i, c) in chars.iter().enumerate().take(to).skip(from) {
        if !is_text(*c) {
            continue;
        }
        let size = fold(&layers, i).font_size;
        // A paragraph break between two characters of one size belongs to neither: it takes no format.
        match stretches.last_mut() {
            Some(last) if last.2 == size => last.1 = i + 1,
            _ => stretches.push((i, i + 1, size)),
        }
    }
    for (a, b, size) in stretches {
        let mut one = style.clone();
        one.insert(
            "fontSize".into(),
            Value::from(step_shape_font_px(
                Some(size.unwrap_or(default_px)),
                step == FontStep::Grow,
            )),
        );
        cell.formats.push(CellFormat {
            from: a,
            to: b,
            style: one,
            opened: false,
        });
    }
    Ok(())
}

/// Change the case of the text in `from..to` of a cell. The text keeps its length, so every format range stays where it
/// is and nothing is rebased (a rebase would read the change as typing and move the formats).
pub fn change_case(
    cell: &mut TableCellModel,
    from: usize,
    to: usize,
    mode: CaseMode,
) -> Result<(), String> {
    check_range(cell, from, to)?;
    let chars: Vec<char> = cell.text.chars().collect();
    if !chars[from..to].iter().copied().any(is_text) {
        return Err(format!("the range {from}..{to} covers no text"));
    }
    cell.text = recase(&chars, from, to, mode).into_iter().collect();
    Ok(())
}

/// How many paragraphs a cell's text has.
pub fn paragraph_count(cell: &TableCellModel) -> usize {
    1 + cell.text.chars().filter(|c| *c == '\n').count()
}

/// Set a paragraph format on paragraphs `from..=to`.
pub fn format_paragraphs(
    cell: &mut TableCellModel,
    from: u32,
    to: u32,
    change: &ParaChange,
) -> Result<(), String> {
    let count = paragraph_count(cell);
    let (lo, hi) = (from as usize, to as usize);
    if lo > hi || hi >= count {
        return Err(format!(
            "paragraphs {lo}..={hi} are outside the cell's {count} paragraph(s)"
        ));
    }
    cell.paragraph_formats
        .resize_with(count, CellParaFormat::default);
    for p in &mut cell.paragraph_formats[lo..=hi] {
        match change {
            ParaChange::Align(a) => p.align = Some(a.clone()),
            ParaChange::LineSpacingPct(pct) => p.line_spacing_pct = Some(*pct),
            // What the opened file already shows is no edit: save leaves such a paragraph as authored.
            ParaChange::List(kind) => p.list = (*kind != p.opened.kind).then_some(*kind),
            ParaChange::LevelDelta(delta) => {
                let next = step_level(p.level_now(), *delta);
                p.level = (next != p.opened.level).then_some(next);
            }
        }
    }
    Ok(())
}

/// Format Painter: paragraph `at` of the cell takes the whole paragraph format `para`.
pub(super) fn paint_paragraph(
    cell: &mut TableCellModel,
    at: u32,
    para: &super::painter::ParaFormat,
) -> Result<(), String> {
    let count = paragraph_count(cell);
    cell.paragraph_formats
        .resize_with(count, CellParaFormat::default);
    let p = cell
        .paragraph_formats
        .get_mut(at as usize)
        .ok_or_else(|| format!("the cell has no paragraph {at}"))?;
    let kind = match para.bullet.as_deref() {
        Some("bullet") => ListKind::Bullet,
        Some("numbered") => ListKind::Numbered,
        _ => ListKind::None,
    };
    let level = para.level.unwrap_or(0);
    *p = CellParaFormat {
        opened: p.opened,
        list: (kind != p.opened.kind).then_some(kind),
        level: (level != p.opened.level).then_some(level),
        painted: Some(Box::new(para.clone())),
        ..CellParaFormat::default()
    };
    Ok(())
}

/// A list level moved by `delta` steps, kept within 0..=8.
fn step_level(level: u8, delta: i32) -> u8 {
    let next = (i32::from(level) + delta).clamp(0, i32::from(MAX_LIST_LEVEL));
    u8::try_from(next).unwrap_or(MAX_LIST_LEVEL)
}

/// The list kind each of paragraphs `from..=to` of the cell shows now.
pub fn touched_kinds(cell: &TableCellModel, from: u32, to: u32) -> Result<Vec<ListKind>, String> {
    let count = paragraph_count(cell);
    let (lo, hi) = (from as usize, to as usize);
    if lo > hi || hi >= count {
        return Err(format!(
            "paragraphs {lo}..={hi} are outside the cell's {count} paragraph(s)"
        ));
    }
    Ok((lo..=hi)
        .map(|i| {
            cell.paragraph_formats
                .get(i)
                .map_or(ListKind::None, CellParaFormat::kind)
        })
        .collect())
}

/// The kind the Bullets (`Bullet`) or Numbering (`Numbered`) button sets on paragraphs `from..=to`: it is a toggle, so
/// when every one of them already shows that kind it turns the list off, otherwise it turns it on for all of them.
pub fn toggled_kind(
    cell: &TableCellModel,
    pressed: ListKind,
    from: u32,
    to: u32,
) -> Result<ListKind, String> {
    let kinds = touched_kinds(cell, from, to)?;
    Ok(if kinds.iter().all(|k| *k == pressed) {
        ListKind::None
    } else {
        pressed
    })
}

/// Whether Increase (`1`) or Decrease (`-1`) List Level would change any of paragraphs `from..=to`.
pub fn level_would_change(
    cell: &TableCellModel,
    from: u32,
    to: u32,
    delta: i32,
) -> Result<bool, String> {
    let count = paragraph_count(cell);
    let (lo, hi) = (from as usize, to as usize);
    if lo > hi || hi >= count {
        return Err(format!(
            "paragraphs {lo}..={hi} are outside the cell's {count} paragraph(s)"
        ));
    }
    Ok((lo..=hi).any(|i| {
        let now = cell
            .paragraph_formats
            .get(i)
            .map_or(0, CellParaFormat::level_now);
        step_level(now, delta) != now
    }))
}

/// The list kind and level of paragraph `index` of the cell now.
pub fn paragraph_list(cell: &TableCellModel, index: usize) -> ParaList {
    cell.paragraph_formats
        .get(index)
        .map_or(ParaList::default(), |p| ParaList {
            kind: p.kind(),
            level: p.level_now(),
        })
}

/// The cell's text becomes `new_text`: every format range moves with the text, and the paragraph formats follow the
/// paragraph breaks. Characters typed in take the format of the character they follow (the one after at the start of
/// a paragraph); a paragraph made by Enter takes the format of the one it was split from.
pub fn rebase(cell: &mut TableCellModel, new_text: &str) {
    if cell.text.is_empty() && !new_text.is_empty() {
        let to = new_text.chars().count();
        let opened = std::mem::take(&mut cell.opened_style);
        let typed = std::mem::take(&mut cell.typing_style);
        for (style, opened) in
            (opened.into_iter().map(|s| (s, true))).chain(typed.into_iter().map(|s| (s, false)))
        {
            cell.formats.push(CellFormat {
                from: 0,
                to,
                style,
                opened,
            });
        }
        if cell.paragraph_formats.is_empty() {
            return;
        }
    } else if new_text.is_empty() && !cell.text.is_empty() {
        cell.opened_style = first_opened_style(cell);
        cell.typing_style = first_style(cell);
    }
    if cell.formats.is_empty() && cell.paragraph_formats.is_empty() {
        return;
    }
    let first_typed = cell.text.is_empty();
    let old: Vec<char> = cell.text.chars().collect();
    let new: Vec<char> = new_text.chars().collect();
    let max_common = old.len().min(new.len());
    let pre = (0..max_common).take_while(|&i| old[i] == new[i]).count();
    let suf = (0..max_common - pre)
        .take_while(|&i| old[old.len() - 1 - i] == new[new.len() - 1 - i])
        .count();
    let removed_end = old.len() - suf;
    let inserted = new.len() - pre - suf;
    let inherit = if pre > 0 && old[pre - 1] != '\n' {
        Some(pre - 1)
    } else if pre < old.len() && old[pre] != '\n' {
        Some(pre)
    } else {
        pre.checked_sub(1)
    };
    let shift = |at: usize| at - removed_end + pre + inserted;
    // The formats a first typed text just took are already ranges of the new text.
    let taken = if first_typed {
        std::mem::take(&mut cell.formats)
    } else {
        Vec::new()
    };
    let mut next = Vec::with_capacity(cell.formats.len());
    for f in &cell.formats {
        let mut pieces: Vec<(usize, usize)> = Vec::new();
        if f.from < pre {
            pieces.push((f.from, f.to.min(pre)));
        }
        if inserted > 0 && inherit.is_some_and(|i| f.from <= i && i < f.to) {
            pieces.push((pre, pre + inserted));
        }
        if f.to > removed_end {
            pieces.push((shift(f.from.max(removed_end)), shift(f.to)));
        }
        // Pieces that touch are one range.
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (a, b) in pieces {
            match merged.last_mut() {
                Some(last) if last.1 == a => last.1 = b,
                _ => merged.push((a, b)),
            }
        }
        for (a, b) in merged {
            if a < b {
                next.push(CellFormat {
                    from: a,
                    to: b,
                    style: f.style.clone(),
                    opened: f.opened,
                });
            }
        }
    }
    cell.formats = if first_typed { taken } else { next };
    if !cell.paragraph_formats.is_empty() {
        let breaks = |s: &[char]| s.iter().filter(|c| **c == '\n').count();
        let split = breaks(&old[..pre]);
        let gone = breaks(&old[pre..removed_end]);
        let made = breaks(&new[pre..pre + inserted]);
        // One entry per paragraph is kept by `format_paragraphs` and by this function, so the lookups below hold.
        let old_paras = std::mem::take(&mut cell.paragraph_formats);
        let keep = old_paras.get(split).cloned().unwrap_or_default();
        let mut paras: Vec<CellParaFormat> = old_paras.iter().take(split + 1).cloned().collect();
        paras.extend(std::iter::repeat_n(keep, made));
        paras.extend(old_paras.iter().skip(split + 1 + gone).cloned());
        cell.paragraph_formats = paras;
    }
}

/// The style fields a command carries, checked: a wrong type is refused, never read as "off".
fn style_from_args(args: &Value) -> Result<Map<String, Value>, EditError> {
    let bad = |key: &str, want: &str| EditError::Other {
        message: format!("setCellRangeStyle: `{key}` must be {want}"),
    };
    let mut style = Map::new();
    for key in [
        "bold",
        "italic",
        "underline",
        "strike",
        "doubleStrike",
        "smallCaps",
        "allCaps",
        "clear",
    ] {
        if let Some(v) = args.get(key) {
            if !v.is_boolean() {
                return Err(bad(key, "true or false"));
            }
            style.insert(key.into(), v.clone());
        }
    }
    if let Some(v) = args.get("spacing") {
        if v.as_i64().and_then(|n| i32::try_from(n).ok()).is_none() {
            return Err(bad("spacing", "a whole number of hundredths of a point"));
        }
        style.insert("spacing".into(), v.clone());
    }
    // `""` is No Highlight.
    if let Some(v) = args.get("highlight") {
        if v.as_str().is_none() {
            return Err(bad("highlight", "an RRGGBB colour, or empty for none"));
        }
        style.insert("highlight".into(), v.clone());
    }
    if let Some(v) = args.get("baseline") {
        if v.as_i64().and_then(|n| i32::try_from(n).ok()).is_none() {
            return Err(bad("baseline", "a whole number"));
        }
        style.insert("baseline".into(), v.clone());
    }
    for key in ["typeface", "color"] {
        if let Some(v) = args.get(key) {
            if !v.as_str().is_some_and(|s| !s.is_empty()) {
                return Err(bad(key, "a non-empty string"));
            }
            style.insert(key.into(), v.clone());
        }
    }
    if let Some(v) = args.get("fontSize") {
        if !v.as_f64().is_some_and(|n| n.is_finite() && n > 0.0) {
            return Err(bad("fontSize", "a positive number"));
        }
        style.insert("fontSize".into(), v.clone());
    }
    Ok(style)
}

fn offset_arg(args: &Value, key: &str) -> Result<usize, EditError> {
    args.get(key)
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| EditError::Other {
            message: format!("`{key}` must be a code point offset"),
        })
}

pub(super) fn cell_of(
    el: &mut EditableElement,
    row: u32,
    col: u32,
) -> Result<&mut TableCellModel, EditError> {
    if el.type_ != "table" {
        return Err(EditError::refused(
            "table_not_table",
            "A cell format needs a table.",
        ));
    }
    let cell = el
        .table
        .as_mut()
        .and_then(|t| t.rows.get_mut(row as usize))
        .and_then(|r| r.cells.get_mut(col as usize))
        .ok_or_else(|| {
            EditError::refused(
                "table_cell_range",
                format!("The table has no cell at row {row}, column {col}."),
            )
        })?;
    Ok(cell)
}

/// The cell a format command names, for reading its state.
pub fn cell_ref(el: &EditableElement, row: u32, col: u32) -> Option<&TableCellModel> {
    el.table
        .as_ref()?
        .rows
        .get(row as usize)?
        .cells
        .get(col as usize)
}

/// The default text size of the table's cells, for stepping a size no run names.
pub fn default_font_px(el: &EditableElement) -> f64 {
    el.table
        .as_ref()
        .and_then(|t| t.default_font_px)
        .unwrap_or(DEFAULT_CELL_FONT_PX)
}

pub fn register_cell_format_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("setCellRangeStyle", "setCellRangeStyle").with_runner(|host, args| {
            let h = host_mut(host)?;
            let step = match args.get("fontStep").and_then(Value::as_str) {
                None => None,
                Some("grow") => Some(FontStep::Grow),
                Some("shrink") => Some(FontStep::Shrink),
                Some(other) => {
                    return Err(EditError::Other {
                        message: format!(
                            "setCellRangeStyle: fontStep `{other}` is not grow or shrink"
                        ),
                    })
                }
            };
            let style = style_from_args(args)?;
            if style.is_empty() && step.is_none() {
                return Err(EditError::Other {
                    message: "setCellRangeStyle: no character format named".into(),
                });
            }
            h.style_cell_range(
                arg_u32(args, "slideIndex")?,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                (arg_u32(args, "row")?, arg_u32(args, "col")?),
                (offset_arg(args, "from")?, offset_arg(args, "to")?),
                &style,
                step,
            )?;
            Ok(ChangeSet::new(ChangeKind::Format, "setCellRangeStyle"))
        }),
    );
    registry.register(
        Command::stub("setCellRangeCase", "setCellRangeCase").with_runner(|host, args| {
            let h = host_mut(host)?;
            let name =
                args.get("mode")
                    .and_then(Value::as_str)
                    .ok_or_else(|| EditError::Other {
                        message: "setCellRangeCase: `mode` must name a case".into(),
                    })?;
            let mode = CaseMode::parse(name).ok_or_else(|| EditError::Other {
                message: format!("setCellRangeCase: mode `{name}` is not a Change Case mode"),
            })?;
            h.change_cell_case(
                arg_u32(args, "slideIndex")?,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                (arg_u32(args, "row")?, arg_u32(args, "col")?),
                (offset_arg(args, "from")?, offset_arg(args, "to")?),
                mode,
            )?;
            Ok(ChangeSet::new(ChangeKind::Format, "setCellRangeCase"))
        }),
    );
    registry.register(
        Command::stub("setCellParagraphsStyle", "setCellParagraphsStyle").with_runner(
            |host, args| {
                let h = host_mut(host)?;
                let list = match args.get("listKind").map(Value::as_str) {
                    None => None,
                    Some(Some("bullet")) => Some(ListKind::Bullet),
                    Some(Some("numbered")) => Some(ListKind::Numbered),
                    Some(Some("none")) => Some(ListKind::None),
                    Some(_) => {
                        return Err(EditError::Other {
                            message: "setCellParagraphsStyle: `listKind` must be bullet, numbered or none".into(),
                        })
                    }
                };
                let delta = match args.get("levelDelta").map(Value::as_i64) {
                    None => None,
                    Some(Some(d @ (-1 | 1))) => Some(i32::try_from(d).unwrap_or(0)),
                    Some(_) => {
                        return Err(EditError::Other {
                            message: "setCellParagraphsStyle: `levelDelta` must be 1 or -1".into(),
                        })
                    }
                };
                let change = match (
                    args.get("align").and_then(Value::as_str),
                    args.get("lineSpacingPct").and_then(Value::as_i64),
                    list,
                    delta,
                ) {
                    (Some(a), None, None, None)
                        if matches!(a, "left" | "center" | "right" | "justify") =>
                    {
                        ParaChange::Align(a.to_owned())
                    }
                    (None, Some(p), None, None) if (10_000..=999_000).contains(&p) => {
                        ParaChange::LineSpacingPct(p as i32)
                    }
                    (None, None, Some(kind), None) => ParaChange::List(kind),
                    (None, None, None, Some(d)) => ParaChange::LevelDelta(d),
                    _ => {
                        return Err(EditError::Other {
                            message: "setCellParagraphsStyle: name one of `align` (left, center, right, justify), `lineSpacingPct`, `listKind` or `levelDelta`".into(),
                        })
                    }
                };
                h.format_cell_paragraphs(
                    arg_u32(args, "slideIndex")?,
                    arg_id(args),
                    arg_u32_opt(args, "elementIndex"),
                    (arg_u32(args, "row")?, arg_u32(args, "col")?),
                    (
                        arg_u32(args, "fromParagraph")?,
                        arg_u32(args, "toParagraph")?,
                    ),
                    &change,
                )?;
                Ok(ChangeSet::new(ChangeKind::Format, "setCellParagraphsStyle"))
            },
        ),
    );
}

impl PptxHost {
    /// `setCellRangeStyle`: a character format on `from..to` of one cell's text.
    #[allow(clippy::too_many_arguments)]
    pub fn style_cell_range(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        (row, col): (u32, u32),
        (from, to): (usize, usize),
        style: &Map<String, Value>,
        step: Option<FontStep>,
    ) -> Result<(), EditError> {
        {
            let slide = self.slide_mut(slide_index).map_err(map_err)?;
            let idx = Self::resolve_index(slide, element_id, element_index).map_err(map_err)?;
            let el = &mut slide.elements[idx];
            let default_px = default_font_px(el);
            let cell = cell_of(el, row, col)?;
            style_range(cell, from, to, style, step, default_px).map_err(map_err)?;
            el.table_authored = true;
        }
        self.touch(slide_index).map_err(map_err)
    }

    /// `setCellRangeCase`: Change Case on `from..to` of one cell's text.
    pub fn change_cell_case(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        (row, col): (u32, u32),
        (from, to): (usize, usize),
        mode: CaseMode,
    ) -> Result<(), EditError> {
        {
            let slide = self.slide_mut(slide_index).map_err(map_err)?;
            let idx = Self::resolve_index(slide, element_id, element_index).map_err(map_err)?;
            let el = &mut slide.elements[idx];
            let cell = cell_of(el, row, col)?;
            change_case(cell, from, to, mode).map_err(map_err)?;
            el.table_authored = true;
        }
        self.touch(slide_index).map_err(map_err)
    }

    /// `setCellParagraphsStyle`: alignment or line spacing of paragraphs `from..=to` of one cell.
    pub fn format_cell_paragraphs(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        (row, col): (u32, u32),
        (from, to): (u32, u32),
        change: &ParaChange,
    ) -> Result<(), EditError> {
        {
            let slide = self.slide_mut(slide_index).map_err(map_err)?;
            let idx = Self::resolve_index(slide, element_id, element_index).map_err(map_err)?;
            let el = &mut slide.elements[idx];
            let cell = cell_of(el, row, col)?;
            format_paragraphs(cell, from, to, change).map_err(map_err)?;
            el.table_authored = true;
        }
        self.touch(slide_index).map_err(map_err)
    }
}

#[cfg(test)]
mod tests {
    use nitro_xml_opc::opc::Package;
    use serde_json::json;

    use super::{ListKind, ParaList};
    use crate::editor::PptxEditor;

    const DECK: &[u8] = include_bytes!("../../../../../fixtures/agent-generated/pptxgenjs.pptx");

    fn open() -> (PptxEditor, String) {
        let mut ed = PptxEditor::open(DECK).expect("open");
        let id = ed.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .expect("the fixture has a table")
            .id
            .clone();
        ed.select_elements(vec![id.clone()]);
        (ed, id)
    }

    fn slide_xml(ed: &mut PptxEditor) -> String {
        let saved = ed.save().expect("save");
        let mut pkg = Package::open(&saved).expect("package");
        pkg.text("ppt/slides/slide1.xml")
            .expect("text")
            .expect("slide part")
            .to_owned()
    }

    fn set_text(ed: &mut PptxEditor, table: &str, text: &str) {
        ed.dispatch_command(
            "setSlideCellText",
            &json!({ "slideIndex": 0, "elementId": table, "row": 1, "col": 0, "text": text }),
        )
        .expect("set the cell text");
    }

    /// The `a:rPr` of the run whose text is exactly `text`.
    fn rpr_of<'a>(xml: &'a str, text: &str) -> &'a str {
        let at = xml
            .find(&format!("<a:t>{text}</a:t>"))
            .unwrap_or_else(|| panic!("no run `{text}` in {xml}"));
        let start = xml[..at].rfind("<a:r>").expect("run start");
        &xml[start..at]
    }

    #[test]
    fn catches_a_cell_format_that_is_lost_on_save_slides_with_an_edit_or_takes_several_undo_steps()
    {
        // Catches: a format on part of a cell that never reaches the saved a:rPr, that stays on the old character
        // positions once text is typed in front of it (so the wrong word is bold), or that takes more than one undo step.
        let (mut ed, table) = open();
        set_text(&mut ed, &table, "Alpha beta");
        let done = ed.session.history.done().len();
        ed.dispatch_command(
            "home.bold",
            &json!({ "cellRow": 1, "cellCol": 0, "rangeFrom": 6, "rangeTo": 10 }),
        )
        .expect("bold");
        assert_eq!(
            ed.session.history.done().len(),
            done + 1,
            "a format is not one undo step"
        );
        // A space typed before the bold word moves it along.
        set_text(&mut ed, &table, "Alpha  beta");
        let xml = slide_xml(&mut ed);
        assert!(
            rpr_of(&xml, "beta").contains(r#" b="1""#),
            "the word is not bold: {}",
            rpr_of(&xml, "beta")
        );
        assert!(
            !rpr_of(&xml, "Alpha  ").contains(r#" b="1""#),
            "the text before the word is bold"
        );
        // Toggling again with the whole word selected turns it off.
        ed.dispatch_command(
            "home.bold",
            &json!({ "cellRow": 1, "cellCol": 0, "rangeFrom": 7, "rangeTo": 11 }),
        )
        .expect("bold off");
        let xml = slide_xml(&mut ed);
        assert!(
            rpr_of(&xml, "beta").contains(r#" b="0""#),
            "Bold on bold text did not turn it off"
        );
        ed.session.undo().expect("undo");
        let xml = slide_xml(&mut ed);
        assert!(
            rpr_of(&xml, "beta").contains(r#" b="1""#),
            "one Undo did not bring the bold back"
        );
    }

    #[test]
    fn catches_cell_highlight_spacing_case_and_clear_reaching_only_the_model() {
        // Catches: Text Highlight Color, Character Spacing, Change Case or Clear All Formatting in a table cell
        // changing the model but not the saved runs, Change Case merging the cell's runs into the first one (the
        // highlighted word losing its run), or Clear All Formatting leaving the highlight on the word.
        let (mut ed, table) = open();
        set_text(&mut ed, &table, "Alpha beta");
        let cell = |extra: serde_json::Value| {
            let mut args = json!({ "cellRow": 1, "cellCol": 0, "rangeFrom": 6, "rangeTo": 10 });
            args.as_object_mut()
                .expect("object")
                .extend(extra.as_object().expect("object").clone());
            args
        };
        ed.dispatch_command("home.highlight", &cell(json!({ "color": "FFFF00" })))
            .expect("highlight");
        ed.dispatch_command("home.char-spacing", &cell(json!({ "points": 3 })))
            .expect("spacing");
        let xml = slide_xml(&mut ed);
        let rpr = rpr_of(&xml, "beta");
        assert!(
            rpr.contains(r#"<a:highlight><a:srgbClr val="FFFF00"/></a:highlight>"#)
                && rpr.contains(r#" spc="300""#),
            "{rpr}"
        );
        // Capitals over the whole cell: the highlighted word is still its own run, still highlighted.
        let whole =
            json!({ "cellRow": 1, "cellCol": 0, "rangeFrom": 0, "rangeTo": 10, "mode": "upper" });
        let done = ed.session.history.done().len();
        ed.dispatch_command("home.change-case", &whole)
            .expect("upper");
        assert_eq!(ed.session.history.done().len(), done + 1, "one undo step");
        let xml = slide_xml(&mut ed);
        assert!(
            rpr_of(&xml, "BETA").contains("<a:highlight>"),
            "the highlight left the word: {}",
            rpr_of(&xml, "BETA")
        );
        assert!(
            !rpr_of(&xml, "ALPHA ").contains("<a:highlight>"),
            "the highlight spread to the first word"
        );
        ed.dispatch_command("home.clear-format", &cell(json!({})))
            .expect("clear");
        let xml = slide_xml(&mut ed);
        let rpr = rpr_of(&xml, "BETA");
        assert!(
            !rpr.contains("<a:highlight") && !rpr.contains(" spc="),
            "Clear All Formatting left a format: {rpr}"
        );
        assert!(rpr.contains(r#"lang="en-US""#), "{rpr}");
    }

    #[test]
    fn catches_alignment_reaching_every_paragraph_of_a_cell_or_a_neighbour_cell() {
        // Catches: a paragraph command on one paragraph of a cell centring all of the cell's paragraphs (or the other
        // cells of the table), or being written to the wrong a:p.
        let (mut ed, table) = open();
        set_text(&mut ed, &table, "one\ntwo");
        let before = slide_xml(&mut ed).matches(r#"algn="ctr""#).count();
        ed.dispatch_command(
            "home.align-center",
            &json!({ "cellRow": 1, "cellCol": 0, "fromParagraph": 1, "toParagraph": 1 }),
        )
        .expect("centre");
        let xml = slide_xml(&mut ed);
        assert_eq!(
            xml.matches(r#"algn="ctr""#).count(),
            before + 1,
            "more than the one paragraph was centred"
        );
        let two = xml.find("<a:t>two</a:t>").expect("second paragraph");
        let para = &xml[xml[..two].rfind("<a:p>").expect("a:p")..two];
        assert!(
            para.contains(r#"algn="ctr""#),
            "the paragraph with the caret is not centred"
        );
    }

    /// The `a:p` of the run whose text is exactly `text`, up to that run.
    fn para_head<'a>(xml: &'a str, text: &str) -> &'a str {
        let at = xml
            .find(&format!("<a:t>{text}</a:t>"))
            .unwrap_or_else(|| panic!("no run `{text}` in {xml}"));
        &xml[xml[..at].rfind("<a:p>").expect("a:p")..at]
    }

    #[test]
    fn catches_a_cell_list_edit_bulleting_neighbours_losing_pr_attributes_or_taking_several_undo_steps(
    ) {
        // Catches: Bullets, List Level or Numbering on one paragraph of a table cell bulleting the others, dropping the
        // a:pPr alignment it did not touch, taking more than one undo step, not turning off when pressed again, or not
        // reading back as the paragraph's list after save.
        let (mut ed, table) = open();
        set_text(&mut ed, &table, "one\ntwo");
        let second = json!({ "cellRow": 1, "cellCol": 0, "fromParagraph": 1, "toParagraph": 1 });
        ed.dispatch_command("home.align-center", &second)
            .expect("centre");
        let steps = |ed: &PptxEditor| ed.session.history.done().len();
        let before = steps(&ed);
        ed.dispatch_command("home.bullets", &second)
            .expect("bullets");
        assert_eq!(steps(&ed), before + 1, "Bullets is not one undo step");
        let xml = slide_xml(&mut ed);
        let two = para_head(&xml, "two");
        for needle in [
            r#"algn="ctr""#,
            r#"marL="285750""#,
            r#"indent="-285750""#,
            r#"<a:buChar char="•"/>"#,
        ] {
            assert!(two.contains(needle), "{needle} missing from {two}");
        }
        let one = para_head(&xml, "one");
        assert!(
            !one.contains("<a:buChar") && !one.contains("<a:buAutoNum"),
            "the other paragraph was bulleted: {one}"
        );
        // Increase List Level moves the margin one level and keeps the hang.
        ed.dispatch_command("home.indent", &second).expect("indent");
        let xml = slide_xml(&mut ed);
        let two = para_head(&xml, "two");
        for needle in [
            r#"lvl="1""#,
            r#"marL="742950""#,
            r#"indent="-285750""#,
            r#"algn="ctr""#,
        ] {
            assert!(two.contains(needle), "{needle} missing from {two}");
        }
        // Pressing Bullets on a bulleted paragraph turns the list off, one step, and Undo brings it back.
        let before = steps(&ed);
        ed.dispatch_command("home.bullets", &second).expect("off");
        assert_eq!(
            steps(&ed),
            before + 1,
            "turning Bullets off is not one undo step"
        );
        let xml = slide_xml(&mut ed);
        let two = para_head(&xml, "two");
        assert!(
            two.contains("<a:buNone/>") && !two.contains("buChar"),
            "{two}"
        );
        assert!(
            two.contains(r#"marL="457200""#) && two.contains(r#"indent="0""#),
            "{two}"
        );
        ed.session.undo().expect("undo");
        let saved = ed.save().expect("save");
        // The saved paragraph reads back as a level-1 bullet, and Numbering over it converts rather than toggles off.
        let mut again = PptxEditor::open(&saved).expect("reopen");
        let id = again.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .expect("table")
            .id
            .clone();
        again.select_elements(vec![id]);
        let cell = &again.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .and_then(|e| e.table.as_ref())
            .expect("table")
            .rows[1]
            .cells[0];
        assert_eq!(
            cell.paragraph_formats[1].opened,
            ParaList {
                kind: ListKind::Bullet,
                level: 1
            },
            "the saved list does not read back"
        );
        again
            .dispatch_command("home.numbering", &second)
            .expect("numbering");
        let xml = slide_xml(&mut again);
        let two = para_head(&xml, "two");
        assert!(
            two.contains(r#"<a:buAutoNum type="arabicPeriod"/>"#) && !two.contains("buChar"),
            "{two}"
        );
        assert!(
            two.contains(r#"lvl="1""#) && two.contains(r#"marL="800100""#),
            "{two}"
        );
    }
}
