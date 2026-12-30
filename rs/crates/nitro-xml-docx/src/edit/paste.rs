// SPDX-License-Identifier: MIT
//! Plain-text paste as one engine command: replace the selection with text whose line breaks
//! become paragraph breaks (Word's "Keep Text Only"). One command is one undo step, so the loader
//! sends the whole clipboard text once instead of one key per character.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use super::clip::{dress, place_tables, RichText};
use super::host::{CellPath, DocxHost};
use super::text::{
    delete_text, insert_break_run, insert_text, join_paragraph, split_paragraph_runs,
};

/// Refusal codes of the paste command (`code: message` in the error text).
pub const PASTE_REFUSAL_CODES: &[&str] = &["paste_bad_argument", "paste_bad_range"];

/// Largest paste the command accepts, in bytes of UTF-8.
pub const PASTE_MAX_BYTES: usize = 8 << 20;

/// Word's clipboard marks inside pasted text: a vertical tab is a manual line break and a form
/// feed is a page break. They stay in [`PastedText::lines`] as these characters.
pub const LINE_BREAK: char = '\u{B}';
pub const PAGE_BREAK: char = '\u{C}';

/// Pasted text split into paragraph lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PastedText {
    /// One entry per paragraph; may hold [`LINE_BREAK`] and [`PAGE_BREAK`].
    pub lines: Vec<String>,
    /// Control characters XML cannot carry that were removed (Word drops them too). Reported to
    /// the caller as `removedControlChars`; the loader raises a `warning` event when it is not 0.
    pub removed: usize,
}

impl PastedText {
    /// Bytes of paragraph text the last line adds (page breaks hold no text).
    pub fn tail_len(&self) -> usize {
        self.lines.last().map_or(0, |l| {
            l.chars()
                .filter(|c| *c != PAGE_BREAK)
                .map(char::len_utf8)
                .sum()
        })
    }
}

/// Pasted text as paragraph lines: CRLF and CR become line breaks, tabs stay, a vertical tab
/// becomes a manual line break and a form feed a page break (Word's conventions). Other control
/// characters are removed and counted. Refuses an empty or oversized paste.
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
            let keep = matches!(*c, '\n' | '\t' | LINE_BREAK | PAGE_BREAK) || !c.is_control();
            removed += usize::from(!keep);
            keep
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

/// Insert one pasted line at `(bi, off)`, returning the offset after it. Text goes in first, then
/// page breaks are placed back to front at their text offsets so each lands after the text before it.
fn insert_line(host: &mut DocxHost, bi: usize, off: usize, line: &str) -> Result<usize, EditError> {
    let mut text = String::new();
    let mut breaks = Vec::new();
    for c in line.chars() {
        match c {
            PAGE_BREAK => breaks.push(text.len()),
            LINE_BREAK => text.push('\n'),
            c => text.push(c),
        }
    }
    if !text.is_empty() {
        insert_text(host, bi, off, &text)?;
    }
    for at in breaks.into_iter().rev() {
        insert_break_run(host, bi, off + at, "page")?;
    }
    Ok(off + text.len())
}

fn bad_range(msg: &str) -> EditError {
    EditError::refused("paste_bad_range", msg)
}

fn para_len(host: &DocxHost, bi: usize) -> Result<usize, EditError> {
    let block = host.paragraph(bi).map_err(|e| bad_range(&e))?;
    Ok(block
        .get("runs")
        .and_then(|r| r.as_array())
        .map(|rs| {
            rs.iter()
                .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
                .map(str::len)
                .sum()
        })
        .unwrap_or(0))
}

/// The paragraph `n` places after `bi` in the same story (top level, or the same table cell).
fn paragraph_after(host: &DocxHost, bi: usize, n: usize) -> Result<usize, EditError> {
    match host.cell_path(bi) {
        Some(p) => host
            .cell_index(CellPath {
                para: p.para + n,
                ..p
            })
            .ok_or_else(|| bad_range("the table cell lost a paragraph")),
        None => Ok(bi + n),
    }
}

pub(super) fn same_story(host: &DocxHost, a: usize, b: usize) -> bool {
    match (host.cell_path(a), host.cell_path(b)) {
        (None, None) => true,
        (Some(x), Some(y)) => (x.block, x.row, x.col) == (y.block, y.row, y.col),
        _ => false,
    }
}

fn check_point(host: &DocxHost, (bi, off): (usize, usize)) -> Result<(), EditError> {
    let block = host.paragraph(bi).map_err(|e| bad_range(&e))?;
    let len = para_len(host, bi)?;
    let text: String = block
        .get("runs")
        .and_then(|r| r.as_array())
        .map(|rs| {
            rs.iter()
                .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
                .collect()
        })
        .unwrap_or_default();
    if off > len || !text.is_char_boundary(off) {
        return Err(bad_range("offset is outside the paragraph"));
    }
    Ok(())
}

/// Delete `from..to` (document order, one story), joining the paragraphs it spans. Tracked, the
/// text is struck and the paragraph marks are marked deleted instead.
fn delete_range(
    host: &mut DocxHost,
    (b1, o1): (usize, usize),
    (b2, o2): (usize, usize),
) -> Result<(), EditError> {
    if b1 == b2 {
        return delete_text(host, b1, o1, o2);
    }
    if o2 > 0 {
        delete_text(host, b2, 0, o2)?;
    }
    let mut bi = paragraph_after(host, b1, 0)?;
    let mut spans = Vec::new();
    while bi != b2 {
        spans.push(bi);
        bi = paragraph_after(host, bi, 1)?;
    }
    for &i in spans.iter().skip(1) {
        let len = para_len(host, i)?;
        if len > 0 {
            delete_text(host, i, 0, len)?;
        }
    }
    let len1 = para_len(host, b1)?;
    if o1 < len1 {
        delete_text(host, b1, o1, len1)?;
    }
    for &i in spans.iter().rev() {
        join_paragraph(host, i)?;
    }
    Ok(())
}

/// Replace `from..to` (or insert at `from` when `to` is `None`) with `text`.
///
/// The text goes in first and the old range, now after it, is deleted, so the offsets of the
/// range are computed from the shape of the paste and no edit disturbs another's positions.
/// Tracked, the pasted text is one insertion by the author and the old range is struck after it.
///
/// With `rich` (a fitted [`RichText`], which has its own text, and the text column's width) the text keeps its look. A paragraph whose end is pasted takes the
/// source's paragraph format, except the one the caret splits; the last one keeps the format it has, unless a whole
/// paragraph went into an empty one.
pub fn paste_text(
    host: &mut DocxHost,
    from: (usize, usize),
    to: Option<(usize, usize)>,
    text: &str,
    rich: Option<(&RichText, i64)>,
) -> Result<(), EditError> {
    let lines = match rich {
        Some((rich, _)) => rich.text()?.lines,
        None => paste_lines(text)?.lines,
    };
    let (from, to) = match to {
        Some(t) if t < from => (t, Some(from)),
        Some(t) if t == from => (from, None),
        other => (from, other),
    };
    check_point(host, from)?;
    if let Some(t) = to {
        check_point(host, t)?;
        if !same_story(host, from.0, t.0) {
            return Err(bad_range(
                "the selection crosses a table cell edge, which paste cannot replace",
            ));
        }
    }
    let n = lines.len() - 1;
    // Tracked, Word shows the struck selection first and the insertion after it: the text goes in
    // at the end of the selection, which the deletion (before it in the document) cannot move.
    let tracked_range = host.tracking.is_some() && to.is_some();
    let (mut bi, mut off) = match to {
        Some(t) if tracked_range => t,
        _ => from,
    };
    let fills = to.is_none() && off == 0 && para_len(host, bi)? == 0;
    let splits = off > 0;
    let mut at = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        at.push((bi, off));
        off = insert_line(host, bi, off, line)?;
        if i < n {
            split_paragraph_runs(host, bi, off)?;
            bi = paragraph_after(host, bi, 1)?;
            off = 0;
        }
    }
    if let Some((rich, _)) = rich {
        dress(host, rich, &at, |i| match i {
            i if i == n => fills && rich.lines.get(i).is_some_and(|l| l.whole),
            0 => !splits,
            _ => true,
        })?;
    }
    let tables = |host: &mut DocxHost| match rich {
        Some((rich, width)) => place_tables(host, rich, &at, width),
        None => Ok(()),
    };
    let Some((tb, to_off)) = to else {
        return tables(host);
    };
    if tracked_range {
        delete_range(host, from, (tb, to_off))?;
        return tables(host);
    }
    // Where the old selection end moved to: the tail of the first paragraph now sits in the last
    // pasted paragraph, so an end in the first paragraph shifts by the paste's shape.
    let end_off = if tb == from.0 {
        to_off - from.1 + off
    } else {
        to_off
    };
    let end_block = paragraph_after(host, tb, n)?;
    delete_range(host, (bi, off), (end_block, end_off))?;
    tables(host)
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

pub fn register_paste_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("pasteText", "pasteText").with_runner(|host, args| {
            let h = host
                .downcast_mut::<DocxHost>()
                .ok_or_else(|| EditError::Other {
                    message: "expected DocxHost".into(),
                })?;
            let bad = |m: &str| EditError::refused("paste_bad_argument", m);
            let need = |key: &str| {
                usize_arg(args, key)?.ok_or_else(|| {
                    EditError::refused("paste_bad_argument", format!("missing {key}"))
                })
            };
            let from = (need("blockIndex")?, need("offset")?);
            let to = match (
                usize_arg(args, "endBlockIndex")?,
                usize_arg(args, "endOffset")?,
            ) {
                (Some(b), Some(o)) => Some((b, o)),
                (None, None) => None,
                _ => {
                    return Err(EditError::refused(
                        "paste_bad_argument",
                        "endBlockIndex and endOffset go together",
                    ))
                }
            };
            let start = to.map_or(from, |to| to.min(from));
            if let Some(rich) = args.get("rich").filter(|r| !r.is_null()) {
                let rich = RichText::parse(rich)
                    .ok_or_else(|| bad("rich is not text with a look"))?
                    .fit(h, start);
                let width = args.get("width").and_then(Value::as_i64).unwrap_or(9360);
                paste_text(h, from, to, "", Some((&rich, width)))?;
            } else {
                let text = args.get("text").and_then(|t| t.as_str());
                let text = text.ok_or_else(|| bad("text must be a string"))?;
                paste_text(h, from, to, text, None)?;
            }
            let mut cs = ChangeSet::new(ChangeKind::Other, format!("pasteText {}", from.0));
            cs.dirty_parts = vec!["word/document.xml".into()];
            Ok(cs)
        }),
    );
}
