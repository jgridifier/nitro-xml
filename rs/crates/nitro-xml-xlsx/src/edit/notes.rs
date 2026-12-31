// SPDX-License-Identifier: MIT
//! Notes: Insert Note, Edit Note, Delete Note, Show/Hide Note and Show All Notes, and the copy a paste makes of the
//! notes of the cells it copies. Every command is one undo step (the snapshot of a `notes` part scope carries the
//! sheet's notes). The notes are written from the model at save, see `write::notes`.
//!
//! A threaded comment's shadow note is written from its conversation (`super::comments`), so the note commands never edit,
//! show or hide it. Deleting it deletes the comment, and a paste copies the conversation under ids of its own. A shadow
//! note whose conversation the file does not hold is refused with a code.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use crate::address::{parse_range, MAX_COL, MAX_ROW};
use crate::model::CellRange;
use crate::notes::Note;

use super::cells::host_mut;
use super::filter::req_u32;
use super::host::XlsxHost;

/// Excel's limit for the text of a note.
pub const MAX_NOTE_CHARS: usize = 32_767;

fn refuse(code: &'static str, message: impl Into<String>) -> EditError {
    EditError::refused(code, message)
}

fn threaded(at: &Note) -> EditError {
    refuse(
        "note_threaded",
        format!(
            "{} has a comment, not a note. Change it in the Comments pane.",
            crate::address::format_address(&at.address())
        ),
    )
}

fn orphan(at: &Note) -> EditError {
    refuse(
        "note_threaded",
        format!(
            "{} has a threaded comment whose conversation is missing from the file, so it cannot be changed.",
            crate::address::format_address(&at.address())
        ),
    )
}

fn bad(message: String) -> EditError {
    // `Note` reports the one thing it refuses (a control character XML cannot hold) as `code: message`.
    refuse(
        "note_bad_character",
        message
            .strip_prefix("note_bad_character: ")
            .unwrap_or(&message)
            .to_owned(),
    )
}

fn req_text<'a>(args: &'a Value, key: &str) -> Result<&'a str, EditError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| EditError::Other {
            message: format!("`{key}` must be text."),
        })
}

/// `show`: a boolean, or `"toggle"` (the ribbon button).
fn show_arg(args: &Value) -> Result<Option<bool>, EditError> {
    match args.get("show") {
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(Value::String(s)) if s == "toggle" => Ok(None),
        _ => Err(EditError::Other {
            message: "`show` must be true, false or \"toggle\".".into(),
        }),
    }
}

fn sheet_notes(h: &mut XlsxHost, sheet: u32) -> Result<&mut Vec<Note>, EditError> {
    let ws = h
        .sheet_mut(sheet)
        .map_err(|message| EditError::Other { message })?;
    Ok(&mut ws.notes)
}

/// Insert Note on an empty cell, Edit Note on one with a note: the note holds `text` afterwards. A new note needs the
/// `author` the host names.
pub fn set_note(
    h: &mut XlsxHost,
    sheet: u32,
    row: u32,
    col: u32,
    text: &str,
    author: Option<&str>,
) -> Result<(), EditError> {
    if row > MAX_ROW || col > MAX_COL {
        return Err(refuse("note_off_sheet", "That cell is not on the sheet."));
    }
    if text.chars().count() > MAX_NOTE_CHARS {
        return Err(refuse(
            "note_too_long",
            format!("A note holds at most {MAX_NOTE_CHARS} characters."),
        ));
    }
    let notes = sheet_notes(h, sheet)?;
    match notes.iter().position(|n| n.row == row && n.col == col) {
        Some(i) => {
            if notes[i].is_threaded() {
                return Err(threaded(&notes[i]));
            }
            notes[i] = notes[i].with_text(text).map_err(bad)?;
        }
        None => {
            let author = author.ok_or_else(|| EditError::Other {
                message: "`author` is required to insert a note.".into(),
            })?;
            notes.push(Note::made(row, col, author, text).map_err(bad)?);
        }
    }
    h.dirty_sheets.insert(sheet);
    Ok(())
}

/// Delete Note / Clear Notes: every note inside `range` goes. Nothing to delete is refused, as Excel greys the
/// command out.
pub fn delete_notes(h: &mut XlsxHost, sheet: u32, range: &CellRange) -> Result<(), EditError> {
    let inside = |n: &Note| {
        (range.start.row..=range.end.row).contains(&n.row)
            && (range.start.col..=range.end.col).contains(&n.col)
    };
    let notes = sheet_notes(h, sheet)?;
    if let Some(n) = notes.iter().find(|n| inside(n) && n.is_orphan_shadow()) {
        return Err(orphan(n));
    }
    let before = notes.len();
    notes.retain(|n| !inside(n));
    if notes.len() == before {
        return Err(refuse("note_missing", "There is no note to delete here."));
    }
    h.dirty_sheets.insert(sheet);
    Ok(())
}

/// Show/Hide Note for one cell (`show` None toggles).
pub fn show_note(
    h: &mut XlsxHost,
    sheet: u32,
    row: u32,
    col: u32,
    show: Option<bool>,
) -> Result<(), EditError> {
    let notes = sheet_notes(h, sheet)?;
    let note = notes
        .iter_mut()
        .find(|n| n.row == row && n.col == col)
        .ok_or_else(|| refuse("note_missing", "There is no note on this cell."))?;
    if note.is_threaded() {
        return Err(threaded(note));
    }
    note.visible = show.unwrap_or(!note.visible);
    h.dirty_sheets.insert(sheet);
    Ok(())
}

/// Show All Notes: every note of the sheet is shown, or (`show` None, all already shown) hidden.
pub fn show_all_notes(h: &mut XlsxHost, sheet: u32, show: Option<bool>) -> Result<(), EditError> {
    let notes = sheet_notes(h, sheet)?;
    if notes.iter().all(Note::is_threaded) {
        return Err(refuse("note_missing", "There are no notes on this sheet."));
    }
    let want = show.unwrap_or_else(|| notes.iter().any(|n| !n.is_threaded() && !n.visible));
    for n in notes.iter_mut().filter(|n| !n.is_threaded()) {
        n.visible = want;
    }
    h.dirty_sheets.insert(sheet);
    Ok(())
}

/// The notes a paste of the copied cells makes on the destination, or the reason to refuse it. A block `rows` high
/// and `cols` wide copied from `(from_row, from_col)` of `from_sheet` lands on `(row, col)` of `to_sheet`.
#[allow(clippy::too_many_arguments)]
pub fn plan_paste(
    h: &XlsxHost,
    from_sheet: u32,
    (from_row, from_col): (u32, u32),
    to_sheet: u32,
    (row, col): (u32, u32),
    rows: u32,
    cols: u32,
    // The block lands with its rows as columns; `rows` and `cols` are its size there.
    turned: bool,
) -> Result<Vec<Note>, EditError> {
    if rows == 0 || cols == 0 {
        return Ok(Vec::new());
    }
    let src = h
        .sheet(from_sheet)
        .map_err(|message| EditError::Other { message })?;
    let dest = h
        .sheet(to_sheet)
        .map_err(|message| EditError::Other { message })?;
    let inside = |n: &Note, r: u32, c: u32, h: u32, w: u32| {
        n.row >= r && n.row < r + h && n.col >= c && n.col < c + w
    };
    let (from_h, from_w) = if turned { (cols, rows) } else { (rows, cols) };
    let copied = |n: &Note| inside(n, from_row, from_col, from_h, from_w);
    let hit = src
        .notes
        .iter()
        .find(|n| n.is_orphan_shadow() && copied(n))
        .or_else(|| {
            dest.notes
                .iter()
                .find(|n| n.is_orphan_shadow() && inside(n, row, col, rows, cols))
        });
    if let Some(n) = hit {
        return Err(refuse(
            "paste_note_threaded",
            format!(
                "You can't paste here: {} has a threaded comment whose conversation is missing from the file.",
                crate::address::format_address(&n.address())
            ),
        ));
    }
    Ok(src
        .notes
        .iter()
        .filter(|n| copied(n))
        .map(|n| {
            let mut copy = n.clone();
            let (down, across) = (n.row - from_row, n.col - from_col);
            let (down, across) = if turned {
                (across, down)
            } else {
                (down, across)
            };
            copy.row = row + down;
            copy.col = col + across;
            copy.shape_at = None;
            if let Some(thread) = &n.thread {
                let seed = format!("copy|{to_sheet}|{}|{}", copy.row, copy.col);
                return Note::of_thread(
                    copy.row,
                    copy.col,
                    super::comments::copy_of(h, thread, &seed),
                );
            }
            copy
        })
        .collect())
}

/// Lay the notes [`plan_paste`] made on the destination: the notes the block covers are replaced.
pub fn apply_paste(
    h: &mut XlsxHost,
    to_sheet: u32,
    (row, col): (u32, u32),
    rows: u32,
    cols: u32,
    copies: Vec<Note>,
) -> Result<(), EditError> {
    if rows == 0 || cols == 0 {
        return Ok(());
    }
    let notes = sheet_notes(h, to_sheet)?;
    let before = notes.len();
    notes.retain(|n| !(n.row >= row && n.row < row + rows && n.col >= col && n.col < col + cols));
    if notes.len() == before && copies.is_empty() {
        return Ok(());
    }
    notes.extend(copies);
    h.dirty_sheets.insert(to_sheet);
    Ok(())
}

fn range_arg(args: &Value) -> Result<CellRange, EditError> {
    let text = req_text(args, "range")?;
    parse_range(text).ok_or_else(|| EditError::Other {
        message: format!("`range` {text} is not a range."),
    })
}

pub fn register_note_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("setNote", "setNote").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let author = args.get("author").and_then(Value::as_str);
            set_note(
                h,
                sheet,
                req_u32(args, "row")?,
                req_u32(args, "col")?,
                req_text(args, "text")?,
                author,
            )?;
            Ok(ChangeSet::new(ChangeKind::Format, "setNote").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("deleteNote", "deleteNote").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            delete_notes(h, sheet, &range_arg(args)?)?;
            Ok(ChangeSet::new(ChangeKind::Format, "deleteNote").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("showNote", "showNote").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            show_note(
                h,
                sheet,
                req_u32(args, "row")?,
                req_u32(args, "col")?,
                show_arg(args)?,
            )?;
            Ok(ChangeSet::new(ChangeKind::Format, "showNote").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("showAllNotes", "showAllNotes").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            show_all_notes(h, sheet, show_arg(args)?)?;
            Ok(ChangeSet::new(ChangeKind::Format, "showAllNotes").with_sheet(sheet))
        }),
    );
}
