// SPDX-License-Identifier: MIT
//! Plain-text paste as one engine command: replace the selection with text whose line breaks
//! become paragraph breaks (Word's "Keep Text Only"). One command is one undo step, so the loader
//! sends the whole clipboard text once instead of one key per character.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use super::host::{CellPath, DocxHost};
use super::text::{delete_text, insert_text, join_paragraph, split_paragraph_runs};

/// Refusal codes of the paste command (`code: message` in the error text).
pub const PASTE_REFUSAL_CODES: &[&str] = &["paste_bad_argument", "paste_bad_range"];

/// Largest paste the command accepts, in bytes of UTF-8.
pub const PASTE_MAX_BYTES: usize = 8 << 20;

/// Pasted text as paragraph lines: CRLF and CR become line breaks, tabs stay, and control
/// characters XML cannot carry are dropped. Refuses an empty or oversized paste.
pub fn paste_lines(text: &str) -> Result<Vec<String>, EditError> {
    if text.len() > PASTE_MAX_BYTES {
        return Err(EditError::refused(
            "paste_bad_argument",
            format!("text is larger than {PASTE_MAX_BYTES} bytes"),
        ));
    }
    let clean: String = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect();
    if clean.is_empty() {
        return Err(EditError::refused("paste_bad_argument", "nothing to paste"));
    }
    Ok(clean.split('\n').map(str::to_owned).collect())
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

fn same_story(host: &DocxHost, a: usize, b: usize) -> bool {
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
pub fn paste_text(
    host: &mut DocxHost,
    from: (usize, usize),
    to: Option<(usize, usize)>,
    text: &str,
) -> Result<(), EditError> {
    let lines = paste_lines(text)?;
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
    let (mut bi, mut off) = from;
    for (i, line) in lines.iter().enumerate() {
        if !line.is_empty() {
            insert_text(host, bi, off, line)?;
            off += line.len();
        }
        if i < n {
            split_paragraph_runs(host, bi, off)?;
            bi = paragraph_after(host, bi, 1)?;
            off = 0;
        }
    }
    let Some((tb, to_off)) = to else {
        return Ok(());
    };
    // Where the old selection end moved to: the tail of the first paragraph now sits in the last
    // pasted paragraph, so an end in the first paragraph shifts by the paste's shape.
    let end_off = if tb == from.0 {
        to_off - from.1 + off
    } else {
        to_off
    };
    let end_block = paragraph_after(host, tb, n)?;
    delete_range(host, (bi, off), (end_block, end_off))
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
            let text = args
                .get("text")
                .and_then(|t| t.as_str())
                .ok_or_else(|| EditError::refused("paste_bad_argument", "text must be a string"))?;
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
            paste_text(h, from, to, text)?;
            let mut cs = ChangeSet::new(ChangeKind::Other, format!("pasteText {}", from.0));
            cs.dirty_parts = vec!["word/document.xml".into()];
            Ok(cs)
        }),
    );
}
