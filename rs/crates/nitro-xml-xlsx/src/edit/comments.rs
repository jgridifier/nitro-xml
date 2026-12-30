// SPDX-License-Identifier: MIT
//! Threaded comments: New Comment, Reply, Edit, Resolve or Reopen, and Delete. A conversation hangs on the shadow note of
//! its cell ([`crate::threads`]), so every command is one undo step of that sheet's notes, and the shadow note's text is
//! written again after each change. The parts are written from the model at save, see `write::notes`.

use nitro_xml_opc::edit::{
    guid_from, ChangeKind, ChangeSet, Command, CommandRegistry, EditError, EditScope,
};
use nitro_xml_opc::small_sort::SmallSort;
use serde_json::Value;

use crate::address::{MAX_COL, MAX_ROW};
use crate::notes::{check_text, Note};
use crate::threads::{Thread, ThreadMessage};

use super::cells::host_mut;
use super::filter::req_u32;
use super::host::XlsxHost;
use super::notes::MAX_NOTE_CHARS;

pub const COMMANDS: &[&str] = &[
    "addComment",
    "replyToComment",
    "editComment",
    "resolveComment",
    "deleteComment",
];

fn refuse(code: &'static str, message: impl Into<String>) -> EditError {
    EditError::refused(code, message)
}

fn missing(id: &str) -> EditError {
    refuse("comment_not_found", format!("There is no comment {id}."))
}

fn id_taken(h: &XlsxHost, id: &str) -> bool {
    h.sheets
        .iter()
        .flat_map(|s| &s.notes)
        .filter_map(|n| n.thread.as_ref())
        .flat_map(|t| &t.messages)
        .any(|m| m.id.eq_ignore_ascii_case(id))
}

/// The sheet and note that hold comment or reply `id`, and its place in the conversation.
fn find(h: &XlsxHost, id: &str) -> Option<(usize, usize, usize)> {
    h.sheets.iter().enumerate().find_map(|(s, sheet)| {
        sheet.notes.iter().enumerate().find_map(|(n, note)| {
            let at = note
                .thread
                .as_ref()?
                .messages
                .iter()
                .position(|m| m.id.eq_ignore_ascii_case(id))?;
            Some((s, n, at))
        })
    })
}

fn text_arg(args: &Value) -> Result<String, EditError> {
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .map(|t| t.replace("\r\n", "\n").replace('\r', "\n"))
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| refuse("comment_text", "A comment needs text."))?;
    if text.chars().count() > MAX_NOTE_CHARS {
        return Err(refuse(
            "comment_too_long",
            format!("A comment holds at most {MAX_NOTE_CHARS} characters."),
        ));
    }
    check_text(&text).map_err(|_| {
        refuse(
            "comment_bad_character",
            "A comment cannot hold control characters.",
        )
    })?;
    Ok(text)
}

fn id_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, EditError> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| EditError::Other {
            message: format!("`{key}` must be a comment id."),
        })
}

/// A message by the author the host names, with an id no other comment of the workbook has. An author who already
/// wrote in this workbook keeps their entry in its person list.
fn message(
    h: &XlsxHost,
    args: &Value,
    text: String,
    seed: &str,
) -> Result<ThreadMessage, EditError> {
    let author = args
        .get("author")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .unwrap_or("Author");
    check_text(author).map_err(|_| {
        refuse(
            "comment_bad_character",
            "An author's name cannot hold control characters.",
        )
    })?;
    // `dT` is UTC without a zone.
    let when = args
        .get("created")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim_end_matches('Z')
        .to_owned();
    let person = h
        .sheets
        .iter()
        .flat_map(|s| &s.notes)
        .filter_map(|n| n.thread.as_ref())
        .flat_map(|t| &t.messages)
        .find(|m| m.author == author && !m.person.is_empty())
        .map_or_else(
            || guid_from(&format!("person|{author}"), |_| false),
            |m| m.person.clone(),
        );
    Ok(ThreadMessage {
        id: guid_from(&format!("{seed}|{when}|{author}|{text}"), |id| {
            id_taken(h, id)
        }),
        person,
        author: author.to_owned(),
        when,
        text,
        xml: None,
    })
}

/// New Comment on a cell with neither a comment nor a note.
fn add(h: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let (sheet, row, col) = (
        req_u32(args, "sheet")?,
        req_u32(args, "row")?,
        req_u32(args, "col")?,
    );
    if row > MAX_ROW || col > MAX_COL {
        return Err(refuse("note_off_sheet", "That cell is not on the sheet."));
    }
    let text = text_arg(args)?;
    let ws = h
        .sheet(sheet)
        .map_err(|message| EditError::Other { message })?;
    if let Some(n) = ws.notes.iter().find(|n| n.row == row && n.col == col) {
        let at = crate::address::format_address(&n.address());
        return Err(if n.is_threaded() {
            refuse(
                "comment_exists",
                format!("{at} already has a comment. Reply to it instead."),
            )
        } else {
            refuse(
                "comment_note_here",
                format!(
                    "{at} has a note. A cell holds a note or a comment: delete the note first."
                ),
            )
        });
    }
    let first = message(h, args, text, &format!("{sheet}|{row}|{col}"))?;
    let note = Note::of_thread(
        row,
        col,
        Thread {
            messages: vec![first],
            done: false,
        },
    );
    h.sheet_mut(sheet)
        .map_err(|message| EditError::Other { message })?
        .notes
        .push(note);
    h.dirty_sheets.insert(sheet);
    Ok(sheet)
}

/// Change the conversation `(sheet, note)` and write its shadow note again.
fn change(
    h: &mut XlsxHost,
    (sheet, note): (usize, usize),
    f: impl FnOnce(&mut Thread),
) -> Result<u32, EditError> {
    let n = &mut h.sheets[sheet].notes[note];
    if let Some(thread) = n.thread.as_mut() {
        f(thread);
        n.xml = thread.shadow_xml();
    }
    h.dirty_sheets.insert(sheet as u32);
    Ok(sheet as u32)
}

fn reply(h: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let parent = id_arg(args, "parentId")?;
    let text = text_arg(args)?;
    let (s, n, _) = find(h, parent).ok_or_else(|| missing(parent))?;
    let made = message(h, args, text, parent)?;
    // A reply reopens a resolved conversation, as Excel does.
    change(h, (s, n), |t| {
        t.done = false;
        t.messages.push(made);
    })
}

fn edit(h: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let id = id_arg(args, "id")?;
    let text = text_arg(args)?;
    let (s, n, at) = find(h, id).ok_or_else(|| missing(id))?;
    change(h, (s, n), |t| {
        let m = &mut t.messages[at];
        if m.text != text {
            m.text = text;
            m.xml = None;
        }
    })
}

fn resolve(h: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let id = id_arg(args, "id")?;
    let done = args
        .get("resolved")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let (s, n, _) = find(h, id).ok_or_else(|| missing(id))?;
    change(h, (s, n), |t| t.done = done)
}

/// Deleting the comment removes the conversation; deleting a reply removes the reply.
fn delete(h: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let id = id_arg(args, "id")?;
    let (s, n, at) = find(h, id).ok_or_else(|| missing(id))?;
    if at > 0 {
        return change(h, (s, n), |t| {
            t.messages.remove(at);
        });
    }
    h.sheets[s].notes.remove(n);
    h.dirty_sheets.insert(s as u32);
    Ok(s as u32)
}

/// The undo scope: the notes of the sheet that holds the comment.
pub fn op_scope(
    h: &XlsxHost,
    id: &str,
    args: &Value,
) -> Result<(ChangeKind, Vec<EditScope>), EditError> {
    let sheet = if id == "addComment" {
        req_u32(args, "sheet")?
    } else {
        let at = id_arg(
            args,
            if id == "replyToComment" {
                "parentId"
            } else {
                "id"
            },
        )?;
        find(h, at).ok_or_else(|| missing(at))?.0 as u32
    };
    Ok((
        ChangeKind::Format,
        vec![EditScope::Parts {
            sheet,
            parts: vec![super::host::NOTES_PART.to_owned()],
        }],
    ))
}

/// The conversation of a copied cell: the same messages under ids of their own.
pub(super) fn copy_of(h: &XlsxHost, thread: &Thread, seed: &str) -> Thread {
    let mut out = thread.clone();
    let mut used: Vec<String> = Vec::new();
    for m in &mut out.messages {
        m.id = guid_from(&format!("{seed}|{}", m.id), |id| {
            id_taken(h, id) || used.iter().any(|u| u == id)
        });
        used.push(m.id.clone());
    }
    out
}

/// The conversations of one sheet, row by row.
fn sheet_json(sheet: usize, name: &str, notes: &[Note], out: &mut Vec<Value>) {
    let created = |m: &ThreadMessage| {
        if m.when.is_empty() || m.when.ends_with('Z') {
            m.when.clone()
        } else {
            format!("{}Z", m.when)
        }
    };
    let mut here: Vec<&Note> = notes.iter().filter(|n| n.thread.is_some()).collect();
    here.small_sort_by_key(|n| (n.row, n.col));
    for n in here {
        let Some(t) = &n.thread else { continue };
        let Some(first) = t.messages.first() else {
            continue;
        };
        out.push(serde_json::json!({
            "sheet": sheet,
            "sheetName": name,
            "row": n.row,
            "col": n.col,
            "cell": crate::address::format_address(&n.address()),
            "id": first.id,
            "author": first.author,
            "created": created(first),
            "text": first.text,
            "resolved": t.done,
            "replies": t.messages[1..].iter().map(|m| serde_json::json!({
                "id": m.id, "author": m.author, "created": created(m), "text": m.text,
            })).collect::<Vec<_>>(),
        }));
    }
}

/// Every conversation of the workbook in sheet order, then row by row:
/// `[{sheet, sheetName, row, col, cell, id, author, created, text, resolved, replies: [{id, author, created, text}]}]`.
pub fn list_json(h: &XlsxHost) -> Value {
    let mut out = Vec::new();
    for (i, ws) in h.sheets.iter().enumerate() {
        sheet_json(i, &ws.name, &ws.notes, &mut out);
    }
    Value::Array(out)
}

/// [`list_json`] for a file no edit session is open on: only the comment parts are read, never a sheet's cells.
pub fn read_json(bytes: &[u8], sheets: &[crate::model::SheetStub]) -> Result<Value, String> {
    let mut pkg = nitro_xml_opc::opc::Package::open(bytes).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (i, stub) in sheets.iter().enumerate() {
        let Some(part) = stub.part_name.as_deref() else {
            continue;
        };
        sheet_json(
            i,
            &stub.name,
            &crate::notes::load_notes(&mut pkg, part),
            &mut out,
        );
    }
    Ok(Value::Array(out))
}

pub fn register_comment_commands(registry: &mut CommandRegistry) {
    type Run = fn(&mut XlsxHost, &Value) -> Result<u32, EditError>;
    let all: [(&'static str, Run); 5] = [
        ("addComment", add),
        ("replyToComment", reply),
        ("editComment", edit),
        ("resolveComment", resolve),
        ("deleteComment", delete),
    ];
    for (id, run) in all {
        registry.register(Command::stub(id, id).with_runner(move |host, args| {
            let sheet = run(host_mut(host)?, args)?;
            Ok(ChangeSet::new(ChangeKind::Format, id).with_sheet(sheet))
        }));
    }
}
