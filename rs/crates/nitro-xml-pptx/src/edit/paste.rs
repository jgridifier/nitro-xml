// SPDX-License-Identifier: MIT
//! Plain-text paste as one engine command: the text replaces the selection (or goes in at the
//! caret) of one text body, and its line breaks become paragraphs. One command is one undo step,
//! so the loader sends the whole clipboard text once instead of one key per character.
//!
//! Offsets are code points of the body's flat text, the same unit the caret uses: paragraphs are
//! joined by one `\n`, a line break (`a:br`) counts as one code point and so does a field (`a:fld`),
//! which a caret never lands inside and a paste never splits.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use super::host::{EditableElement, PptxHost, TEXT_BODY_MISSING};
use super::shapes::{host_mut, TextSegmentSnap};

/// Refusal codes of the paste command (`code: message` in the error text).
pub const PASTE_REFUSAL_CODES: &[&str] = &[
    "paste_bad_argument",
    "paste_bad_range",
    "paste_bad_target",
    TEXT_BODY_MISSING,
];

/// Largest paste the command accepts, in bytes of UTF-8.
pub const PASTE_MAX_BYTES: usize = 8 << 20;

/// A vertical tab in the clipboard text is a manual line break (`a:br`), as PowerPoint pastes it.
pub const LINE_BREAK: char = '\u{B}';

/// Pasted text split into paragraph lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastedText {
    /// One entry per paragraph; may hold [`LINE_BREAK`].
    pub lines: Vec<String>,
    /// Control characters XML cannot carry that were removed. Reported to the caller as
    /// `removedControlChars`; the loader raises a `warning` event when it is not 0.
    pub removed: usize,
}

impl PastedText {
    /// Code points the paste adds to the flat text: its characters plus one per paragraph break.
    pub fn char_count(&self) -> usize {
        self.lines.iter().map(|l| l.chars().count()).sum::<usize>() + self.lines.len() - 1
    }
}

/// Characters XML 1.0 cannot carry: C0 and C1 controls other than tab, line feed and (here) the
/// vertical tab, DEL, and the two noncharacters U+FFFE and U+FFFF.
fn droppable(c: char) -> bool {
    !matches!(c, '\n' | '\t' | LINE_BREAK)
        && (c.is_control() || matches!(c, '\u{FFFE}' | '\u{FFFF}'))
}

/// Pasted text as paragraph lines: CRLF and CR become line breaks, tabs stay, a vertical tab
/// becomes a manual line break, and every other control character (form feed included) is
/// removed and counted. Refuses an empty or oversized paste.
pub fn paste_lines(text: &str) -> Result<PastedText, EditError> {
    if text.len() > PASTE_MAX_BYTES {
        return Err(EditError::refused(
            "paste_bad_argument",
            format!("text is larger than {PASTE_MAX_BYTES} bytes"),
        ));
    }
    let mut removed = 0;
    let clean: String = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| {
            let drop = droppable(*c);
            removed += usize::from(drop);
            !drop
        })
        .collect();
    if clean.is_empty() {
        return Err(EditError::refused(
            "paste_bad_argument",
            format!("nothing to paste ({removed} control characters removed)"),
        ));
    }
    Ok(PastedText {
        lines: clean.split('\n').map(str::to_owned).collect(),
        removed,
    })
}

fn bad_range(msg: impl Into<String>) -> EditError {
    EditError::refused("paste_bad_range", msg.into())
}

fn bad_target(msg: impl Into<String>) -> EditError {
    EditError::refused("paste_bad_target", msg.into())
}

/// One paragraph of a text body: its segments and the separator segment that ends it.
#[derive(Debug, Clone)]
struct Para {
    /// The list marker the Bullets / Numbering toggle put in front of the paragraph. It is drawn, not typed: it takes
    /// no code point of the flat text, so it is kept out of `segs` and written back in front of them.
    marker: Option<TextSegmentSnap>,
    segs: Vec<TextSegmentSnap>,
    sep: Option<TextSegmentSnap>,
}

impl Para {
    fn len(&self) -> usize {
        self.segs.iter().map(seg_len).sum()
    }
}

/// Code points a segment takes in the body's flat text: a field is one, whatever text it caches.
fn seg_len(s: &TextSegmentSnap) -> usize {
    if s.field.is_some() {
        1
    } else {
        s.text.chars().count()
    }
}

fn is_separator(seg: &TextSegmentSnap) -> bool {
    seg.is_paragraph_break || (seg.text == "\n" && !seg.is_line_break)
}

/// The body's paragraphs. A segment with no recorded origin is stamped with its own position
/// (the writer's default), so a later split or move still points at the run it came from.
fn paragraphs_of(el: &EditableElement) -> Vec<Para> {
    let mut paras: Vec<Para> = Vec::new();
    let mut cur = Para {
        marker: None,
        segs: Vec::new(),
        sep: None,
    };
    if el.text_segments.is_empty() {
        let text = el.text.clone().unwrap_or_default();
        let n = text.split('\n').count();
        for (i, line) in text.split('\n').enumerate() {
            let mut seg = TextSegmentSnap::from_style(line, el.text_style.as_ref());
            seg.src = Some((i, 0));
            let sep = (i + 1 < n).then(|| TextSegmentSnap {
                text: "\n".to_owned(),
                is_paragraph_break: true,
                ..seg.copy_run_style()
            });
            paras.push(Para {
                marker: None,
                segs: vec![seg],
                sep,
            });
        }
        return paras;
    }
    let count = 1 + el.text_segments.iter().filter(|s| is_separator(s)).count();
    let mapped = el.para_src.len() == count;
    for seg in &el.text_segments {
        if is_separator(seg) {
            cur.sep = Some(seg.clone());
            paras.push(std::mem::replace(
                &mut cur,
                Para {
                    marker: None,
                    segs: Vec::new(),
                    sep: None,
                },
            ));
        } else if seg.is_list_marker {
            cur.marker = Some(seg.clone());
        } else {
            let mut seg = seg.clone();
            // A paragraph that moved still counts as the one of the file it was.
            let origin = if mapped {
                el.para_src[paras.len()]
            } else {
                paras.len()
            };
            seg.src.get_or_insert((origin, cur.segs.len()));
            cur.segs.push(seg);
        }
    }
    paras.push(cur);
    paras
}

/// `(paragraph, offset in it)` of code point `cp`, or `None` past the end of the body.
fn locate(paras: &[Para], cp: usize) -> Option<(usize, usize)> {
    let mut start = 0;
    for (i, p) in paras.iter().enumerate() {
        let len = p.len();
        if cp <= start + len {
            return Some((i, cp - start));
        }
        start += len + 1;
    }
    None
}

/// Split segments at code point `within`; a segment cut in two keeps its run on both sides.
fn split_segs(
    segs: &[TextSegmentSnap],
    within: usize,
) -> (Vec<TextSegmentSnap>, Vec<TextSegmentSnap>) {
    let (mut pre, mut post) = (Vec::new(), Vec::new());
    let mut acc = 0;
    for s in segs {
        let n = seg_len(s);
        if acc + n <= within {
            pre.push(s.clone());
        } else if acc >= within {
            post.push(s.clone());
        } else {
            let at = s
                .text
                .char_indices()
                .nth(within - acc)
                .map_or(s.text.len(), |(i, _)| i);
            let mut head = s.clone();
            head.text.truncate(at);
            let mut tail = s.clone();
            tail.text = s.text[at..].to_owned();
            // Paragraph properties ride on the first segment of a paragraph only.
            tail.align = None;
            tail.bullet_info = None;
            tail.indent_left_emu = None;
            tail.level = None;
            tail.line_spacing_pct = None;
            tail.para_space = Default::default();
            tail.para_ext = Default::default();
            pre.push(head);
            post.push(tail);
        }
        acc += n;
    }
    (pre, post)
}

fn same_run(a: &TextSegmentSnap, b: &TextSegmentSnap) -> bool {
    !a.is_line_break
        && !b.is_line_break
        && a.field.is_none()
        && b.field.is_none()
        && a.src == b.src
        && (a.bold, a.italic, a.underline, a.strike, a.double_strike)
            == (b.bold, b.italic, b.underline, b.strike, b.double_strike)
        && (a.not_bold, a.not_italic) == (b.not_bold, b.not_italic)
        && (a.small_caps, a.all_caps, a.baseline) == (b.small_caps, b.all_caps, b.baseline)
        && a.font_size == b.font_size
        && a.color == b.color
        && a.typeface == b.typeface
        && a.ext == b.ext
}

/// Paragraph-level properties the first segment of a paragraph carries.
#[derive(Clone, Default)]
struct ParaProps {
    align: Option<String>,
    bullet_info: Option<super::shapes::BulletInfoSnap>,
    indent_left_emu: Option<i64>,
    level: Option<u8>,
    line_spacing_pct: Option<i32>,
    para_space: super::shapes::ParaSpace,
    para_ext: super::shapes::ParaExt,
}

impl ParaProps {
    fn of(para: &Para) -> Self {
        para.segs.first().map_or_else(Self::default, |s| Self {
            align: s.align.clone(),
            bullet_info: s.bullet_info.clone(),
            indent_left_emu: s.indent_left_emu,
            level: s.level,
            line_spacing_pct: s.line_spacing_pct,
            para_space: s.para_space,
            para_ext: s.para_ext.clone(),
        })
    }

    fn apply(&self, seg: &mut TextSegmentSnap) {
        seg.align = self.align.clone();
        seg.bullet_info = self.bullet_info.clone();
        seg.indent_left_emu = self.indent_left_emu;
        seg.level = self.level;
        seg.line_spacing_pct = self.line_spacing_pct;
        seg.para_space = self.para_space;
        seg.para_ext = self.para_ext.clone();
    }
}

/// Replace code points `from..to` of the body with `lines`, in `paras`. The text takes the run
/// formatting of the character before the caret (the one after it at a paragraph start), and
/// every paragraph the paste starts keeps the properties of the paragraph the selection starts in.
fn splice(
    paras: &mut Vec<Para>,
    from: usize,
    to: usize,
    lines: &[String],
    fallback_style: &TextSegmentSnap,
) -> Result<(usize, usize, usize), EditError> {
    let (p1, w1) =
        locate(paras, from).ok_or_else(|| bad_range("offset is past the end of the text"))?;
    let (p2, w2) =
        locate(paras, to).ok_or_else(|| bad_range("end offset is past the end of the text"))?;
    let props = ParaProps::of(&paras[p1]);
    let (prefix, _) = split_segs(&paras[p1].segs, w1);
    let (_, suffix) = split_segs(&paras[p2].segs, w2);
    let keep = |v: Vec<TextSegmentSnap>| -> Vec<TextSegmentSnap> {
        v.into_iter()
            .filter(|s| s.is_line_break || s.field.is_some() || !s.text.is_empty())
            .collect()
    };
    let (prefix, suffix) = (keep(prefix), keep(suffix));
    let donor = prefix
        .iter()
        .rev()
        .find(|s| !s.is_line_break)
        .or_else(|| suffix.iter().find(|s| !s.is_line_break))
        .or_else(|| paras[p1].segs.iter().find(|s| !s.is_line_break))
        .unwrap_or(fallback_style)
        .copy_run_style_with_src();
    let mut region: Vec<Para> = Vec::new();
    let mut cur = prefix;
    let last = lines.len() - 1;
    for (li, line) in lines.iter().enumerate() {
        for (pi, piece) in line.split(LINE_BREAK).enumerate() {
            if pi > 0 {
                cur.push(TextSegmentSnap {
                    text: "\n".to_owned(),
                    is_line_break: true,
                    ..donor.clone()
                });
            }
            if !piece.is_empty() {
                cur.push(TextSegmentSnap {
                    text: piece.to_owned(),
                    ..donor.clone()
                });
            }
        }
        if li < last {
            region.push(Para {
                marker: None,
                segs: std::mem::take(&mut cur),
                sep: Some(TextSegmentSnap {
                    text: "\n".to_owned(),
                    is_paragraph_break: true,
                    ..donor.clone()
                }),
            });
        }
    }
    cur.extend(suffix);
    region.push(Para {
        marker: None,
        segs: cur,
        sep: paras[p2].sep.clone(),
    });
    for para in &mut region {
        // Every paragraph the paste starts keeps the list marker of the one it starts in.
        para.marker = paras[p1].marker.clone();
        if para.segs.is_empty() {
            para.segs.push(donor.clone());
        }
        let mut merged: Vec<TextSegmentSnap> = Vec::new();
        for seg in std::mem::take(&mut para.segs) {
            match merged.last_mut() {
                Some(prev) if same_run(prev, &seg) => prev.text.push_str(&seg.text),
                _ => merged.push(seg),
            }
        }
        para.segs = merged;
        props.apply(&mut para.segs[0]);
    }
    let added = region.len();
    paras.splice(p1..=p2, region);
    Ok((p1, p2, added))
}

impl TextSegmentSnap {
    /// Run formatting and origin, no text and no paragraph properties.
    fn copy_run_style_with_src(&self) -> Self {
        Self {
            src: self.src,
            ..self.copy_run_style()
        }
    }
}

impl PptxHost {
    /// Paste `text` into a shape's text body, or into one cell of a table inserted this session
    /// (`cell`), replacing code points `from..to` (or inserting at `from`). One host mutation;
    /// the caller wraps it in one undo step. Nothing is changed when it refuses.
    pub fn paste_text(
        &mut self,
        slide: u32,
        element_id: &str,
        cell: Option<(usize, usize)>,
        from: usize,
        to: Option<usize>,
        text: &str,
    ) -> Result<PastedText, EditError> {
        let pasted = paste_lines(text)?;
        let (from, to) = match to {
            Some(t) if t < from => (t, from),
            Some(t) => (from, t),
            None => (from, from),
        };
        let el = find_mut(
            &mut self.slide_mut(slide).map_err(bad_target)?.elements,
            element_id,
        )
        .ok_or_else(|| bad_target(format!("element {element_id} is not on slide {slide}")))?;
        match cell {
            Some((row, col)) => paste_into_cell(el, row, col, from, to, &pasted)?,
            None => paste_into_body(el, from, to, &pasted)?,
        }
        self.touch(slide).map_err(bad_target)?;
        Ok(pasted)
    }

    /// Alt+Shift+Up / Down: paragraphs `from..=to` of a shape change places with the one above or below.
    pub fn move_paragraphs(
        &mut self,
        slide: u32,
        element_id: &str,
        from: usize,
        to: usize,
        up: bool,
    ) -> Result<(), EditError> {
        let el = find_mut(
            &mut self.slide_mut(slide).map_err(bad_target)?.elements,
            element_id,
        )
        .ok_or_else(|| bad_target(format!("element {element_id} is not on slide {slide}")))?;
        if move_paragraphs(el, from, to, up)? {
            self.touch(slide).map_err(bad_target)?;
        }
        Ok(())
    }
}

fn find_mut<'a>(els: &'a mut [EditableElement], id: &str) -> Option<&'a mut EditableElement> {
    for el in els {
        if el.id == id {
            return Some(el);
        }
        if let Some(found) = find_mut(&mut el.children, id) {
            return Some(found);
        }
    }
    None
}

fn paste_into_body(
    el: &mut EditableElement,
    from: usize,
    to: usize,
    pasted: &PastedText,
) -> Result<(), EditError> {
    if el.type_ == "table" {
        return Err(bad_target(
            "a table takes pasted text one cell at a time (row and col)",
        ));
    }
    if !el.text_body {
        return Err(EditError::refused(
            TEXT_BODY_MISSING,
            format!("shape {} cannot hold text", el.id),
        ));
    }
    let mut paras = paragraphs_of(el);
    // The paragraph the paste starts in keeps its `a:pPr`; each one the paste adds copies it.
    let mut para_src: Vec<usize> = if el.para_src.len() == paras.len() {
        el.para_src.clone()
    } else {
        (0..paras.len()).collect()
    };
    let fallback = TextSegmentSnap::from_style("", el.text_style.as_ref());
    let (p1, p2, added) = splice(&mut paras, from, to, &pasted.lines, &fallback)?;
    let inherited = para_src[p1];
    para_src.splice(p1..=p2, std::iter::repeat_n(inherited, added));
    put_paragraphs(el, paras, para_src);
    Ok(())
}

/// Give the body these paragraphs, each keeping the `a:pPr` of the opened paragraph `para_src` names.
fn put_paragraphs(el: &mut EditableElement, paras: Vec<Para>, para_src: Vec<usize>) {
    el.text_segments = paras
        .into_iter()
        .flat_map(|p| p.marker.into_iter().chain(p.segs).chain(p.sep))
        .collect();
    el.text = Some(super::shapes::summary_text_of(
        &el.text_segments,
        &el.level_bullet_info,
    ));
    el.para_src = para_src;
    // A paragraph the paste added copied a numbered marker: its number follows from its place in the list.
    if el.text_segments.iter().any(|s| {
        s.is_list_marker
            && s.bullet_info
                .as_ref()
                .is_some_and(|b| b.auto_num_type.is_some())
    }) {
        super::text::renumber_list_markers(el);
    }
}

/// Move paragraphs `from..=to` of a text body past the one above (`up`) or below, with all their formatting. `false`
/// when there is none on that side.
fn move_paragraphs(
    el: &mut EditableElement,
    from: usize,
    to: usize,
    up: bool,
) -> Result<bool, EditError> {
    if !el.text_body {
        return Err(EditError::refused(
            TEXT_BODY_MISSING,
            format!("shape {} cannot hold text", el.id),
        ));
    }
    let mut paras = paragraphs_of(el);
    if from > to || to >= paras.len() {
        return Err(bad_range(format!(
            "paragraphs {from}..={to} are outside the shape's {}",
            paras.len()
        )));
    }
    if (up && from == 0) || (!up && to + 1 == paras.len()) {
        return Ok(false);
    }
    let mut para_src: Vec<usize> = if el.para_src.len() == paras.len() {
        el.para_src.clone()
    } else {
        (0..paras.len()).collect()
    };
    // The breaks between paragraphs stay where they are: the last paragraph has none.
    let breaks: Vec<_> = paras.iter_mut().map(|p| p.sep.take()).collect();
    if up {
        paras[from - 1..=to].rotate_left(1);
        para_src[from - 1..=to].rotate_left(1);
    } else {
        paras[from..=to + 1].rotate_right(1);
        para_src[from..=to + 1].rotate_right(1);
    }
    for (p, sep) in paras.iter_mut().zip(breaks) {
        p.sep = sep;
    }
    put_paragraphs(el, paras, para_src);
    Ok(true)
}

fn paste_into_cell(
    el: &mut EditableElement,
    row: usize,
    col: usize,
    from: usize,
    to: usize,
    pasted: &PastedText,
) -> Result<(), EditError> {
    if el.type_ != "table" {
        return Err(bad_target("only a table takes pasted text in a cell"));
    }
    let cell = el
        .table
        .as_mut()
        .and_then(|t| t.rows.get_mut(row))
        .and_then(|r| r.cells.get_mut(col))
        .ok_or_else(|| bad_range(format!("table has no cell at row {row}, column {col}")))?;
    if let Some((code, message)) = cell.edit_refusal() {
        return Err(EditError::refused(code, message));
    }
    let chars: Vec<char> = cell.text.chars().collect();
    if to > chars.len() {
        return Err(bad_range("end offset is past the end of the cell text"));
    }
    // A cell is flat text: a line break and a paragraph break are both a new line.
    let insert = pasted.lines.join("\n").replace(LINE_BREAK, "\n");
    let text: String = chars[..from]
        .iter()
        .copied()
        .chain(insert.chars())
        .chain(chars[to..].iter().copied())
        .collect();
    super::cell_format::rebase(cell, &text);
    cell.text = text;
    el.table_authored = true;
    Ok(())
}

fn usize_arg(args: &Value, key: &str) -> Result<Option<usize>, EditError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(|n| Some(n as usize)).ok_or_else(|| {
            EditError::refused(
                "paste_bad_argument",
                format!("{key} must be a non-negative integer"),
            )
        }),
    }
}

fn need_usize(args: &Value, key: &str) -> Result<usize, EditError> {
    usize_arg(args, key)?
        .ok_or_else(|| EditError::refused("paste_bad_argument", format!("missing {key}")))
}

pub fn register_paste_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("pasteText", "pasteText").with_runner(|host, args| {
            let h = host_mut(host)?;
            let text = args
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| EditError::refused("paste_bad_argument", "text must be a string"))?;
            let element_id = args
                .get("elementId")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    EditError::refused("paste_bad_argument", "elementId must be a string")
                })?;
            let slide = u32::try_from(need_usize(args, "slideIndex")?)
                .map_err(|_| EditError::refused("paste_bad_argument", "slideIndex is too large"))?;
            let cell = match (usize_arg(args, "row")?, usize_arg(args, "col")?) {
                (Some(r), Some(c)) => Some((r, c)),
                (None, None) => None,
                _ => {
                    return Err(EditError::refused(
                        "paste_bad_argument",
                        "row and col go together",
                    ))
                }
            };
            let from = need_usize(args, "offset")?;
            let to = usize_arg(args, "endOffset")?;
            h.paste_text(slide, element_id, cell, from, to, text)?;
            let mut cs = ChangeSet::new(ChangeKind::Other, format!("pasteText {element_id}"));
            if let Ok(s) = h.slide(slide) {
                cs.dirty_parts.push(s.path.clone());
            }
            Ok(cs)
        }),
    );
}
