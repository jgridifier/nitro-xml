// SPDX-License-Identifier: MIT
//! Delete over a selection that spans paragraphs, tables or cells.
//!
//! As in Word: a table the selection covers goes with the text around it, a selection of cells empties them and keeps
//! the table, and what is left of the first and the last paragraph is one paragraph. With Track Changes on nothing goes:
//! it is all struck.

use std::collections::BTreeSet;

use serde_json::Value;

use super::clip::cells_in;
use super::host::{CellPath, DocxHost};
use super::text::{delete_text, join_paragraph};
use super::EditError;

/// A paragraph (cell paragraphs count on after the blocks, see [`DocxHost::cell_path`]) and a byte offset in its text.
pub type Position = (usize, usize);

/// Delete from `a` to `b`, in either order. The answer is where the caret goes. A selection that starts or ends
/// part of the way down a table is refused.
pub fn delete_range(host: &mut DocxHost, a: Position, b: Position) -> Result<Position, EditError> {
    let order = |p: &Position| match host.cell_path(p.0) {
        Some(c) => (c.block, 1, c.row, c.col, c.para, p.1),
        None => (p.0, 0, 0, 0, 0, p.1),
    };
    let (from, to) = if order(&a) <= order(&b) {
        (a, b)
    } else {
        (b, a)
    };
    host.ensure_base_blocks();
    if from.0 == to.0 {
        clear(host, from.0, from.1, to.1)?;
        return Ok(from);
    }
    match (host.cell_path(from.0), host.cell_path(to.0)) {
        (None, None) => delete_blocks(host, from, to),
        (Some(x), Some(y)) if x.block == y.block => delete_cells(host, (from, x), (to, y)),
        (x, y) => {
            // A table the selection starts in the first row of, or ends in the last row of, is covered.
            if x.is_some_and(|c| c.row > 0) {
                return Err(part_of_table());
            }
            let rows = |block: usize| host.blocks[block]["rows"].as_array().map_or(0, Vec::len);
            if y.is_some_and(|c| c.row + 1 < rows(c.block)) {
                return Err(part_of_table());
            }
            let first = x.map_or(from, |c| (c.block, 0));
            let last = y.map_or(to, |c| (c.block, usize::MAX));
            delete_blocks(host, first, last)
        }
    }
}

/// The text and the pictures of paragraph `at` from `start` to `end`.
fn clear(host: &mut DocxHost, at: usize, start: usize, end: usize) -> Result<(), EditError> {
    let len = text_len(host, at);
    // A picture has no length. One at an end of the selection goes when that is an end of the paragraph too; in a
    // paragraph with no text, when the selection goes on after it or the document ends there.
    let to_the_end = end > len || at + 1 == host.blocks.len();
    let end = end.min(len);
    let covered = |at: usize| {
        (start < at && at < end)
            || (start < end && ((at == 0 && start == 0) || (at == len && end == len)))
            || (len == 0 && to_the_end)
    };
    if host.tracking.is_none() {
        let paragraph = host.paragraph_mut(at).map_err(other)?;
        if let Some(runs) = paragraph.get_mut("runs").and_then(Value::as_array_mut) {
            let (mut pos, before) = (0, runs.len());
            runs.retain(|run| {
                let here = pos;
                pos += run["text"].as_str().map_or(0, str::len);
                !(is_object(run) && covered(here))
            });
            if runs.len() < before {
                host.mark_touched(at);
            }
        }
    }
    if start < end {
        delete_text(host, at, start, end)?;
    }
    Ok(())
}

/// Delete from one block to another; an offset in a table stands for all of it.
fn delete_blocks(host: &mut DocxHost, from: Position, to: Position) -> Result<Position, EditError> {
    let tracked = host.tracking.is_some();
    let is_table = |host: &DocxHost, at: usize| host.blocks[at]["type"] == "table";
    // From the end, so that what is still to do keeps its place.
    let mut end = to.0;
    for at in (from.0..=to.0).rev() {
        if is_table(host, at) {
            if tracked {
                for p in cell_paragraphs(host, at) {
                    clear(host, p, 0, usize::MAX)?;
                }
            } else {
                remove(host, at);
                end = end.saturating_sub(1);
            }
        } else if at == from.0 {
            clear(host, at, from.1, usize::MAX)?;
        } else if at == to.0 {
            clear(host, at, 0, to.1)?;
        } else if tracked {
            clear(host, at, 0, usize::MAX)?;
        } else {
            remove(host, at);
            end = end.saturating_sub(1);
        }
    }
    if host
        .blocks
        .get(from.0)
        .is_none_or(|b| b["type"] != "paragraph")
    {
        if tracked {
            return Ok((cell_paragraphs(host, from.0)[0], 0));
        }
        // The table was the first thing selected and nothing follows it: the document keeps a paragraph.
        let empty = serde_json::json!({ "type": "paragraph", "id": format!("p-after-{}", from.0), "runs": [] });
        host.blocks.insert(from.0, empty);
        host.mark_touched(from.0);
        return Ok((from.0, 0));
    }
    for at in (from.0..end).rev() {
        if !is_table(host, at) && !is_table(host, at + 1) {
            join_paragraph(host, at)?;
        }
    }
    Ok(from)
}

/// Delete in one table: between two paragraphs of a cell, or all that the cells from one to the other hold.
fn delete_cells(
    host: &mut DocxHost,
    (from, x): (Position, CellPath),
    (to, y): (Position, CellPath),
) -> Result<Position, EditError> {
    let same = (x.row, x.col) == (y.row, y.col);
    let cells = if same {
        vec![(from, to)]
    } else {
        let mut all = Vec::new();
        for (row, col, count) in cells_in(host, [x, y]) {
            let path = CellPath {
                block: x.block,
                row,
                col,
                para: 0,
            };
            if let (Some(p), true) = (host.cell_index(path), count > 0) {
                all.push(((p, 0), (p + count - 1, usize::MAX)));
            }
        }
        all
    };
    // From the end: a join takes a paragraph away.
    for ((first, start), (last, end)) in cells.iter().rev().copied() {
        for at in first..=last {
            let start = if at == first { start } else { 0 };
            let end = if at == last { end } else { usize::MAX };
            clear(host, at, start, end)?;
        }
        let path = host.cell_path(last);
        let ends_cell = path.is_some_and(|p| {
            let next = CellPath {
                para: p.para + 1,
                ..p
            };
            host.cell_index(next).is_none()
        });
        if host.tracking.is_none() && ends_cell {
            for at in (first..last).rev() {
                join_paragraph(host, at)?;
            }
        }
    }
    cells.first().map(|c| c.0).ok_or_else(part_of_table)
}

/// The paragraphs in the cells of table `block`.
fn cell_paragraphs(host: &DocxHost, block: usize) -> Vec<usize> {
    (host.blocks.len()..)
        .map_while(|i| Some((i, host.cell_path(i)?)))
        .filter(|(_, path)| path.block == block)
        .map(|(i, _)| i)
        .collect()
}

fn remove(host: &mut DocxHost, at: usize) {
    host.blocks.remove(at);
    let shift = |i: &usize| (*i != at).then_some(if *i > at { i - 1 } else { *i });
    host.touched = host
        .touched
        .iter()
        .filter_map(shift)
        .collect::<BTreeSet<_>>();
}

fn text_len(host: &DocxHost, at: usize) -> usize {
    host.block_at(at)
        .and_then(|b| b.get("runs")?.as_array())
        .into_iter()
        .flatten()
        .filter_map(|r| r.get("text")?.as_str())
        .map(str::len)
        .sum()
}

fn is_object(run: &Value) -> bool {
    ["image", "equation", "break", "noteReference"]
        .iter()
        .any(|k| run.get(k).is_some())
}

fn part_of_table() -> EditError {
    EditError::refused(
        "table_partly_selected",
        "the selection starts or ends part of the way down a table",
    )
}

fn other(message: String) -> EditError {
    EditError::Other { message }
}
