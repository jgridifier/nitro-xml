// SPDX-License-Identifier: MIT
//! Paragraph text insert/replace, split and join on the docx edit host (#78).
//!
//! Script op `setParagraphText` matches `parity/edit/apply.mjs`. Split/join feed
//! the #61 rich surface host path (no ProseMirror). Table cell text is #79.

use std::any::Any;

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use super::host::{make_run, CellPath, DocxHost};
use super::restore_format::{DIRECT_RUN_PROPERTY_KEYS, PARAGRAPH_FORMAT_KEYS};
use crate::styles::next_paragraph_style;

pub(super) fn host_mut(host: &mut dyn Any) -> Result<&mut DocxHost, EditError> {
    host.downcast_mut::<DocxHost>()
        .ok_or_else(|| EditError::Other {
            message: "expected DocxHost".into(),
        })
}

pub(super) fn block_index(args: &Value) -> Result<usize, EditError> {
    args.get("blockIndex")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .ok_or_else(|| EditError::Other {
            message: "missing blockIndex".into(),
        })
}

/// Replace a paragraph's runs with a single styled run (TS `setParagraphText`).
pub fn set_paragraph_text(
    host: &mut DocxHost,
    block_index: usize,
    text: &str,
    attrs: &serde_json::Map<String, Value>,
) -> Result<(), EditError> {
    let block = host
        .paragraph_mut(block_index)
        .map_err(|e| EditError::Other { message: e })?;
    let run = make_run(text, attrs);
    if let Some(obj) = block.as_object_mut() {
        obj.insert("runs".into(), json!([run]));
    }
    host.mark_touched(block_index);
    Ok(())
}

/// Split a top-level paragraph at a UTF-8 byte offset into two blocks.
pub fn split_paragraph(
    host: &mut DocxHost,
    block_index: usize,
    offset: usize,
) -> Result<(), EditError> {
    if host.tracking.is_some() {
        return Err(EditError::Other {
            message: "Splitting or joining paragraphs is not tracked yet: turn Track Changes off for this edit".into(),
        });
    }
    host.ensure_base_blocks();
    let block = host
        .paragraph(block_index)
        .map_err(|e| EditError::Other { message: e })?;
    let text: String = block
        .get("runs")
        .and_then(|r| r.as_array())
        .map(|rs| {
            rs.iter()
                .map(|r| r.get("text").and_then(|t| t.as_str()).unwrap_or(""))
                .collect()
        })
        .unwrap_or_default();
    let offset = offset.min(text.len());
    if !text.is_char_boundary(offset) {
        return Err(EditError::Other {
            message: "split offset not on char boundary".into(),
        });
    }
    let (left, right) = text.split_at(offset);
    let id = block
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("p")
        .to_owned();
    let align = block.get("align").cloned();
    let style = block.get("style").cloned();
    let numbering = block.get("numbering").cloned();
    let para_id = block.get("paraId").cloned();

    let mut left_para = json!({
        "type": "paragraph",
        "id": id,
        "runs": [{ "text": left }],
    });
    let mut right_para = json!({
        "type": "paragraph",
        "id": format!("{id}-split"),
        "runs": [{ "text": right }],
    });
    for (para, extra) in [(&mut left_para, align.clone()), (&mut right_para, align)] {
        if let (Some(obj), Some(a)) = (para.as_object_mut(), extra) {
            obj.insert("align".into(), a);
        }
    }
    if let (Some(obj), Some(s)) = (left_para.as_object_mut(), style.clone()) {
        obj.insert("style".into(), s);
    }
    if let (Some(obj), Some(s)) = (right_para.as_object_mut(), style) {
        obj.insert("style".into(), s);
    }
    if let (Some(obj), Some(n)) = (left_para.as_object_mut(), numbering.clone()) {
        obj.insert("numbering".into(), n);
    }
    if let (Some(obj), Some(n)) = (right_para.as_object_mut(), numbering) {
        obj.insert("numbering".into(), n);
    }

    // The stable id stays with the text: on the left half, or on the right one when the split is
    // at the start (Enter before the first character). The other half gets a fresh id on settle.
    if let Some(id) = para_id {
        let keeper = if offset == 0 {
            &mut right_para
        } else {
            &mut left_para
        };
        keeper["paraId"] = id;
    }
    host.blocks[block_index] = left_para;
    host.blocks.insert(block_index + 1, right_para);
    host.mark_touched(block_index);
    host.mark_touched(block_index + 1);
    Ok(())
}

/// Join paragraph `block_index + 1` into `block_index` (top-level paragraphs only).
pub fn join_paragraph(host: &mut DocxHost, block_index: usize) -> Result<(), EditError> {
    if let Some(path) = host.cell_path(block_index) {
        return join_in_cell(host, path);
    }
    ensure_rewritable(host, block_index)?;
    if host.tracking.is_some() {
        host.ensure_base_blocks();
        let author = host
            .tracking
            .as_ref()
            .map(|t| t.author.clone())
            .unwrap_or_default();
        let mark = host
            .blocks
            .get(block_index)
            .and_then(|b| b.get("markRevision"))
            .filter(|m| !m.is_null())
            .cloned();
        let kind = mark
            .as_ref()
            .and_then(|m| m.get("kind"))
            .and_then(|k| k.as_str());
        let who = mark
            .as_ref()
            .and_then(|m| m.get("author"))
            .and_then(|a| a.as_str());
        let two_paras = host.blocks.get(block_index + 1).is_some()
            && [block_index, block_index + 1]
                .iter()
                .all(|i| host.blocks[*i].get("type").and_then(|t| t.as_str()) == Some("paragraph"));
        if !two_paras {
            return Err(EditError::Other {
                message: "join requires adjacent paragraphs".into(),
            });
        }
        match (kind, who) {
            // Joining over a mark you inserted yourself undoes your own Enter outright.
            (Some("insert"), Some(w))
                if w == author
                    && host.blocks[block_index + 1]
                        .get("markRevision")
                        .is_none_or(|m| m.is_null()) =>
            {
                host.blocks[block_index]
                    .as_object_mut()
                    .map(|o| o.remove("markRevision"));
            }
            (None, _) => {
                let rev = revision_json(host, "delete");
                host.blocks[block_index]["markRevision"] = rev;
                host.mark_touched(block_index);
                return Ok(());
            }
            (Some("delete"), _) => return Ok(()),
            _ => {
                return Err(EditError::Other {
                    message: "The paragraph mark was inserted by another reviewer: accept or reject that change first".into(),
                })
            }
        }
    }
    host.ensure_base_blocks();
    if block_index + 1 >= host.blocks.len() {
        return Err(EditError::Other {
            message: "no next paragraph to join".into(),
        });
    }
    let left_ty = host.blocks[block_index]
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("");
    let right_ty = host.blocks[block_index + 1]
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("");
    if left_ty != "paragraph" || right_ty != "paragraph" {
        return Err(EditError::Other {
            message: "join requires adjacent paragraphs".into(),
        });
    }
    let right = host.blocks.remove(block_index + 1);
    let right_runs = right
        .get("runs")
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default();
    let left = &mut host.blocks[block_index];
    if let Some(obj) = left.as_object_mut() {
        let runs = obj
            .entry("runs")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(|| EditError::Other {
                message: "runs not array".into(),
            })?;
        runs.extend(right_runs);
    }
    host.mark_touched(block_index);
    Ok(())
}

/// Join the next paragraph of the same table cell into this one (Backspace / Delete there).
fn join_in_cell(host: &mut DocxHost, path: CellPath) -> Result<(), EditError> {
    if host.tracking.is_some() {
        return Err(EditError::Other {
            message: "Splitting or joining paragraphs is not tracked yet: turn Track Changes off for this edit".into(),
        });
    }
    host.ensure_base_blocks();
    let next = CellPath {
        para: path.para + 1,
        ..path
    };
    if host.cell_index(next).is_none() {
        return Err(EditError::Other {
            message: "join requires adjacent paragraphs".into(),
        });
    }
    refuse_unless_last_in_cell(host, next, "join")?;
    let bi = host.cell_index(path).ok_or_else(|| {
        EditError::refused(
            "table_cell_not_found",
            "the paragraph's table cell no longer exists",
        )
    })?;
    let paras = cell_paragraphs_mut(host, path)?;
    let right = paras.remove(next.para);
    let right_runs = right
        .get("runs")
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default();
    if let Some(runs) = paras[path.para]
        .get_mut("runs")
        .and_then(|r| r.as_array_mut())
    {
        runs.extend(right_runs);
    }
    host.mark_touched(bi);
    Ok(())
}

fn run_text(run: &Value) -> Option<&str> {
    run.get("text").and_then(|t| t.as_str())
}

fn runs_mut(block: &mut Value) -> Result<&mut Vec<Value>, EditError> {
    block
        .as_object_mut()
        .and_then(|o| o.get_mut("runs"))
        .and_then(|r| r.as_array_mut())
        .ok_or_else(|| EditError::Other {
            message: "paragraph has no runs".into(),
        })
}

/// Insert `text` at a UTF-8 byte `offset` of the paragraph plain text, extending the run that
/// holds the character before the caret so run formatting is kept (Word behaviour).
/// Refuse an edit to a redlined (or tracked) paragraph the writer could not save, before
/// anything changes.
pub(super) fn ensure_rewritable(host: &mut DocxHost, block_index: usize) -> Result<(), EditError> {
    let redlined = host
        .block_at(block_index)
        .and_then(|b| b.get("runs"))
        .and_then(|r| r.as_array())
        .is_some_and(|runs| runs.iter().any(|r| r.get("revision").is_some()));
    if !(host.tracking.is_some() || (redlined && host.guard_redlines)) {
        return Ok(());
    }
    host.ensure_base_blocks();
    if crate::write::paragraph_rewritable(host, block_index) {
        Ok(())
    } else {
        Err(EditError::Other {
            message: "This paragraph contains fields or other content that cannot be edited here without losing it. Accept or reject its tracked changes first.".into(),
        })
    }
}

pub fn insert_text(
    host: &mut DocxHost,
    block_index: usize,
    offset: usize,
    text: &str,
) -> Result<(), EditError> {
    ensure_rewritable(host, block_index)?;
    if host.tracking.is_some() {
        return insert_text_tracked(host, block_index, offset, text);
    }
    let block = host
        .paragraph_mut(block_index)
        .map_err(|e| EditError::Other { message: e })?;
    if block.get("runs").and_then(|r| r.as_array()).is_none() {
        if let Some(obj) = block.as_object_mut() {
            obj.insert("runs".into(), json!([]));
        }
    }
    let runs = runs_mut(block)?;
    let mut start = 0usize;
    let mut target: Option<(usize, usize)> = None;
    for (i, run) in runs.iter().enumerate() {
        let Some(t) = run_text(run) else { continue };
        if target.is_none() {
            target = Some((i, 0));
        }
        if offset > start && offset <= start + t.len() {
            target = Some((i, offset - start));
            break;
        }
        if offset <= start {
            break;
        }
        // Past this run: remember its end as the fallback (caret beyond the text).
        target = Some((i, t.len()));
        start += t.len();
    }
    // A picture, break, field or note reference is a run of its own: typed text goes into a new
    // run beside it (with its formatting), never into it, or the paragraph can no longer be saved.
    if let Some((i, at)) = target.filter(|(i, _)| is_atom_run(&runs[*i])) {
        let place = atom_insert_place(runs, i, at);
        let mut fresh = runs[i].clone();
        if let Some(obj) = fresh.as_object_mut() {
            for k in RUN_ONLY_KEYS {
                obj.remove(*k);
            }
        }
        fresh["text"] = json!(text);
        runs.insert(place, fresh);
        host.mark_touched(block_index);
        return Ok(());
    }
    match target {
        Some((i, at)) => {
            let t = run_text(&runs[i]).unwrap_or("");
            if !t.is_char_boundary(at) {
                return Err(EditError::Other {
                    message: "insert offset not on char boundary".into(),
                });
            }
            let mut next = String::with_capacity(t.len() + text.len());
            next.push_str(&t[..at]);
            next.push_str(text);
            next.push_str(&t[at..]);
            runs[i]["text"] = json!(next);
        }
        None => runs.push(json!({ "text": text })),
    }
    host.mark_touched(block_index);
    Ok(())
}

/// Insert a zero-width break run (`kind`: "page") at a byte `offset`, after the text before it and
/// with that text's formatting. Tracked, it is an insertion by the author.
pub fn insert_break_run(
    host: &mut DocxHost,
    block_index: usize,
    offset: usize,
    kind: &str,
) -> Result<(), EditError> {
    insert_atom_run(host, block_index, offset, "break", json!(kind)).map(|_| ())
}

/// Insert a run holding only `key: value` (a break, an equation) at a byte `offset`, after the text before it and
/// with that text's formatting. Tracked, it is an insertion by the author. Returns the new run's index.
pub(crate) fn insert_atom_run(
    host: &mut DocxHost,
    block_index: usize,
    offset: usize,
    key: &str,
    value: Value,
) -> Result<usize, EditError> {
    ensure_rewritable(host, block_index)?;
    let rev = host
        .tracking
        .is_some()
        .then(|| revision_json(host, "insert"));
    let block = host
        .paragraph_mut(block_index)
        .map_err(|e| EditError::Other { message: e })?;
    if block.get("runs").and_then(|r| r.as_array()).is_none() {
        if let Some(obj) = block.as_object_mut() {
            obj.insert("runs".into(), json!([]));
        }
    }
    let runs = runs_mut(block)?;
    let mut pos = 0usize;
    let mut hit: Option<(usize, usize)> = None;
    for (i, run) in runs.iter().enumerate() {
        let Some(t) = run_text(run) else { continue };
        if offset > pos && offset <= pos + t.len() {
            hit = Some((i, offset - pos));
            break;
        }
        if offset <= pos {
            hit = Some((i, 0));
            break;
        }
        hit = Some((i, t.len()));
        pos += t.len();
    }
    let mut brk = match hit {
        None => json!({}),
        Some((i, at)) => {
            let len = run_text(&runs[i]).map_or(0, str::len);
            if at > 0 && at < len {
                split_run(runs, i, at)?;
            }
            let mut fresh = runs[i].clone();
            if let Some(obj) = fresh.as_object_mut() {
                for k in RUN_ONLY_KEYS {
                    obj.remove(*k);
                }
            }
            let place = if at == 0 { i } else { i + 1 };
            fresh["text"] = json!("");
            fresh[key] = value;
            if let Some(rev) = rev {
                fresh["revision"] = rev;
            }
            runs.insert(place, fresh);
            host.mark_touched(block_index);
            return Ok(place);
        }
    };
    brk["text"] = json!("");
    brk[key] = value;
    if let Some(rev) = rev {
        brk["revision"] = rev;
    }
    runs.push(brk);
    let place = runs.len() - 1;
    host.mark_touched(block_index);
    Ok(place)
}

/// A run that holds something other than text (a picture, a break, a field character, a note
/// reference, an equation): text never goes inside it.
pub(crate) fn is_atom_run(run: &Value) -> bool {
    [
        "image",
        "break",
        "fieldChar",
        "fieldCode",
        "noteReference",
        "equation",
    ]
    .iter()
    .any(|k| run.get(*k).is_some_and(|v| !v.is_null()))
}

/// Where typed text goes beside the atom run `i` the caret is at (`at` bytes into its text): before
/// it at its start, after it otherwise. A paragraph that holds no text at all (a picture on its own
/// line) takes the text after its atoms, as Word does when you click beside a picture and type a
/// caption.
fn atom_insert_place(runs: &[Value], i: usize, at: usize) -> usize {
    let no_text = runs.iter().all(|r| run_text(r).is_none_or(str::is_empty));
    if no_text {
        let mut place = i;
        while place < runs.len() && is_atom_run(&runs[place]) {
            place += 1;
        }
        return place;
    }
    if at == 0 {
        i
    } else {
        i + 1
    }
}

/// Keys of a run that belong to that run alone and must not follow into a new run beside it.
const RUN_ONLY_KEYS: &[&str] = &[
    "revision",
    "formatRevision",
    "commentIds",
    "image",
    "break",
    "field",
    "fieldChar",
    "fieldCode",
    "noteReference",
    "equation",
];

/// Delete the byte range `start..end` of the paragraph plain text across runs. Runs that become
/// empty are dropped (one empty run is kept so the paragraph keeps its formatting).
pub fn delete_text(
    host: &mut DocxHost,
    block_index: usize,
    start: usize,
    end: usize,
) -> Result<(), EditError> {
    ensure_rewritable(host, block_index)?;
    if host.tracking.is_some() {
        return delete_text_tracked(host, block_index, start, end);
    }
    let block = host
        .paragraph_mut(block_index)
        .map_err(|e| EditError::Other { message: e })?;
    let runs = runs_mut(block)?;
    let mut pos = 0usize;
    let mut emptied: Vec<usize> = Vec::new();
    for (i, run) in runs.iter_mut().enumerate() {
        let Some(t) = run_text(run) else { continue };
        let (rs, re) = (pos, pos + t.len());
        pos = re;
        let (a, b) = (start.max(rs), end.min(re));
        if a >= b {
            continue;
        }
        let (la, lb) = (a - rs, b - rs);
        if !t.is_char_boundary(la) || !t.is_char_boundary(lb) {
            return Err(EditError::Other {
                message: "delete range not on char boundary".into(),
            });
        }
        let next = format!("{}{}", &t[..la], &t[lb..]);
        if next.is_empty() {
            emptied.push(i);
        }
        run["text"] = json!(next);
    }
    let text_runs = runs.iter().filter(|r| run_text(r).is_some()).count();
    if emptied.len() >= text_runs {
        emptied.remove(0);
    }
    for i in emptied.into_iter().rev() {
        runs.remove(i);
    }
    host.mark_touched(block_index);
    Ok(())
}

fn revision_json(host: &DocxHost, kind: &str) -> Value {
    let t = host.tracking.as_ref().expect("tracking on");
    json!({ "kind": kind, "author": t.author, "date": t.date, "id": host.next_revision_id() })
}

fn tracked_by(run: &Value, kind: &str, author: &str) -> bool {
    run.get("revision").is_some_and(|r| {
        r.get("kind").and_then(|k| k.as_str()) == Some(kind)
            && r.get("author").and_then(|a| a.as_str()) == Some(author)
    })
}

/// Split the text run `i` at byte `at` into two runs with the same formatting.
fn split_run(runs: &mut Vec<Value>, i: usize, at: usize) -> Result<(), EditError> {
    let t = run_text(&runs[i]).unwrap_or("").to_owned();
    if !t.is_char_boundary(at) {
        return Err(EditError::Other {
            message: "offset not on char boundary".into(),
        });
    }
    let mut right = runs[i].clone();
    runs[i]["text"] = json!(t[..at]);
    right["text"] = json!(t[at..]);
    runs.insert(i + 1, right);
    Ok(())
}

/// The run holding byte `offset` for tracked typing (the run before the caret wins at a boundary).
fn tracked_hit(runs: &[Value], offset: usize) -> Option<(usize, usize)> {
    let mut pos = 0usize;
    let mut hit: Option<(usize, usize)> = None;
    for (i, run) in runs.iter().enumerate() {
        let Some(t) = run_text(run) else { continue };
        if offset > pos && offset <= pos + t.len() {
            return Some((i, offset - pos));
        }
        if offset <= pos {
            return Some((i, 0));
        }
        hit = Some((i, t.len()));
        pos += t.len();
    }
    hit
}

/// Tracked typing: new text becomes its own `insert` run (extending the author's own insertion
/// when the caret is inside one), keeping the surrounding formatting.
fn insert_text_tracked(
    host: &mut DocxHost,
    block_index: usize,
    offset: usize,
    text: &str,
) -> Result<(), EditError> {
    let author = host
        .tracking
        .as_ref()
        .map(|t| t.author.clone())
        .unwrap_or_default();
    // Typing on inside the author's own insertion needs no new revision: its id is a scan of
    // every run in the document, so it is made only when needed (a long document's tracked
    // keystrokes went from ~60 ms to ~2 ms).
    let extends_own = {
        let block = host
            .paragraph_mut(block_index)
            .map_err(|e| EditError::Other { message: e })?;
        let runs = block.get("runs").and_then(|r| r.as_array());
        let hit = runs.and_then(|runs| tracked_hit(runs, offset));
        matches!((runs, hit), (Some(runs), Some((i, _))) if tracked_by(&runs[i], "insert", &author))
    };
    let rev = if extends_own {
        Value::Null
    } else {
        revision_json(host, "insert")
    };
    let block = host
        .paragraph_mut(block_index)
        .map_err(|e| EditError::Other { message: e })?;
    if block.get("runs").and_then(|r| r.as_array()).is_none() {
        if let Some(obj) = block.as_object_mut() {
            obj.insert("runs".into(), json!([]));
        }
    }
    let runs = runs_mut(block)?;
    let Some((i, at)) = tracked_hit(runs, offset) else {
        let mut run = json!({ "text": text });
        run["revision"] = rev;
        runs.push(run);
        host.mark_touched(block_index);
        return Ok(());
    };
    if tracked_by(&runs[i], "insert", &author) {
        let t = run_text(&runs[i]).unwrap_or("").to_owned();
        if !t.is_char_boundary(at) {
            return Err(EditError::Other {
                message: "insert offset not on char boundary".into(),
            });
        }
        runs[i]["text"] = json!(format!("{}{}{}", &t[..at], text, &t[at..]));
    } else {
        let len = run_text(&runs[i]).map_or(0, str::len);
        if at > 0 && at < len {
            split_run(runs, i, at)?;
        }
        let place = if is_atom_run(&runs[i]) {
            atom_insert_place(runs, i, at)
        } else if at == 0 {
            i
        } else {
            i + 1
        };
        // Formatting follows the character before the caret (or the run itself at the start).
        let mut fresh = runs[i].clone();
        if let Some(obj) = fresh.as_object_mut() {
            for k in [
                "revision",
                "formatRevision",
                "commentIds",
                "image",
                "break",
                "field",
                "fieldChar",
                "fieldCode",
                "noteReference",
                "equation",
            ] {
                obj.remove(k);
            }
        }
        fresh["text"] = json!(text);
        fresh["revision"] = rev;
        runs.insert(place, fresh);
    }
    host.mark_touched(block_index);
    Ok(())
}

/// Tracked delete: text stays in the paragraph, marked `delete` (Word strikes it through). The
/// author's own tracked insertions are removed outright, as Word does.
fn delete_text_tracked(
    host: &mut DocxHost,
    block_index: usize,
    start: usize,
    end: usize,
) -> Result<(), EditError> {
    let author = host
        .tracking
        .as_ref()
        .map(|t| t.author.clone())
        .unwrap_or_default();
    let base_rev = revision_json(host, "delete");
    let base_id: u64 = base_rev["id"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(9001);
    let block = host
        .paragraph_mut(block_index)
        .map_err(|e| EditError::Other { message: e })?;
    let runs = runs_mut(block)?;
    // Refuse before touching anything: striking through another reviewer's insertion needs a
    // delete nested inside their insert, which the model cannot hold yet.
    let mut at = 0usize;
    for run in runs.iter() {
        let Some(t) = run_text(run) else { continue };
        let (rs, re) = (at, at + t.len());
        at = re;
        if start.max(rs) >= end.min(re) {
            continue;
        }
        let rev = run.get("revision");
        let kind = rev.and_then(|r| r.get("kind")).and_then(|k| k.as_str());
        let who = rev.and_then(|r| r.get("author")).and_then(|a| a.as_str());
        if matches!(kind, Some("insert") | Some("moveTo")) && who != Some(author.as_str()) {
            return Err(EditError::Other {
                message: format!(
                    "Cannot delete text inserted by {} while tracking changes: accept or reject that change first",
                    who.filter(|w| !w.is_empty()).unwrap_or("another reviewer")
                ),
            });
        }
    }
    let mut pos = 0usize;
    let mut i = 0usize;
    let mut n = 0u64;
    while i < runs.len() {
        let Some(t) = run_text(&runs[i]).map(str::to_owned) else {
            i += 1;
            continue;
        };
        let (rs, re) = (pos, pos + t.len());
        pos = re;
        let (a, b) = (start.max(rs), end.min(re));
        if a >= b {
            i += 1;
            continue;
        }
        // Isolate the covered piece as run `i`.
        if b < re {
            split_run(runs, i, b - rs)?;
        }
        let mut piece = i;
        if a > rs {
            split_run(runs, i, a - rs)?;
            piece = i + 1;
        }
        if tracked_by(&runs[piece], "insert", &author) {
            runs.remove(piece);
            i = piece;
        } else {
            if runs[piece].get("revision").is_none() {
                let mut rev = base_rev.clone();
                rev["id"] = json!((base_id + n).to_string());
                n += 1;
                runs[piece]["revision"] = rev;
            }
            i = piece + 1;
        }
        // `pos` is in original text offsets: the rest of a split run re-enters at `b`.
        pos = b;
    }
    host.mark_touched(block_index);
    Ok(())
}

/// Cell paragraphs are rewritten by position, so Enter / Backspace only add or remove the last
/// paragraph of a cell; anywhere else would shift the properties of the ones after it.
fn refuse_unless_last_in_cell(
    host: &DocxHost,
    path: CellPath,
    what: &str,
) -> Result<(), EditError> {
    let count = host
        .blocks
        .get(path.block)
        .and_then(|t| t.get("rows"))
        .and_then(|r| r.get(path.row))
        .and_then(|r| r.get(path.col))
        .and_then(|c| c.get("paragraphs"))
        .and_then(|p| p.as_array())
        .map_or(0, Vec::len);
    if path.para + 1 == count {
        Ok(())
    } else {
        Err(EditError::refused(
            "table_cell_paragraph_unsupported",
            format!("Cannot {what} a paragraph that is not the last one in its table cell"),
        ))
    }
}

fn cell_paragraphs_mut(host: &mut DocxHost, path: CellPath) -> Result<&mut Vec<Value>, EditError> {
    host.blocks
        .get_mut(path.block)
        .and_then(|t| t.get_mut("rows"))
        .and_then(|r| r.get_mut(path.row))
        .and_then(|r| r.get_mut(path.col))
        .and_then(|c| c.get_mut("paragraphs"))
        .and_then(|p| p.as_array_mut())
        .ok_or_else(|| EditError::Other {
            message: "table cell has no paragraphs".into(),
        })
}

fn unique_block_id(host: &DocxHost, base: &str) -> String {
    let taken = |id: &str| {
        host.blocks
            .iter()
            .any(|b| b.get("id").and_then(|v| v.as_str()) == Some(id))
            || host.find_cell_paragraph(id).is_some()
    };
    let mut n = 1usize;
    loop {
        let id = format!("{base}-s{n}");
        if !taken(&id) {
            return id;
        }
        n += 1;
    }
}

/// Enter: [`split_paragraph_runs`], and at the end of a paragraph whose style names a next one (`w:next`, as
/// headings name Normal) the new paragraph starts in that style, without the formatting set on the old one.
/// Inside the paragraph both halves keep the style, as in Word.
pub fn enter_paragraph(
    host: &mut DocxHost,
    block_index: usize,
    offset: usize,
) -> Result<(), EditError> {
    let style = host
        .paragraph(block_index)
        .ok()
        .and_then(|block| block.get("style")?.as_str());
    let next = next_paragraph_style(host.paragraph_styles.as_ref(), style).map(str::to_owned);
    split_paragraph_runs(host, block_index, offset)?;
    let Some(next) = next else {
        return Ok(());
    };
    let new_index = match host.cell_path(block_index) {
        Some(path) => host.cell_index(CellPath {
            para: path.para + 1,
            ..path
        }),
        None => Some(block_index + 1),
    };
    let paragraph = new_index
        .ok_or_else(|| "the new paragraph is missing".to_owned())
        .and_then(|i| host.paragraph_mut(i))
        .map_err(|message| EditError::Other { message })?;
    let blank = |run: &Value| run_text(run).is_some_and(str::is_empty);
    let runs = paragraph.get("runs").and_then(Value::as_array);
    if !runs.is_some_and(|runs| runs.iter().all(blank)) {
        return Ok(());
    }
    let Some(paragraph) = paragraph.as_object_mut() else {
        return Ok(());
    };
    // The direction is the language's, not the heading's.
    for key in PARAGRAPH_FORMAT_KEYS.iter().filter(|k| **k != "direction") {
        paragraph.remove(*key);
    }
    paragraph.insert("style".into(), json!(next));
    for run in paragraph
        .get_mut("runs")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object_mut)
    {
        let language = ["rtl", "language", "eastAsiaLanguage", "bidiLanguage"];
        for key in DIRECT_RUN_PROPERTY_KEYS {
            if !language.contains(key) {
                run.remove(*key);
            }
        }
    }
    Ok(())
}

/// Split a top-level paragraph at a byte offset, keeping run formatting and paragraph
/// properties on both halves (Enter).
pub fn split_paragraph_runs(
    host: &mut DocxHost,
    block_index: usize,
    offset: usize,
) -> Result<(), EditError> {
    ensure_rewritable(host, block_index)?;
    let tracked_mark = if host.tracking.is_some() {
        Some(revision_json(host, "insert"))
    } else {
        None
    };
    host.ensure_base_blocks();
    let block = host
        .paragraph(block_index)
        .map_err(|e| EditError::Other { message: e })?
        .clone();
    let runs = block
        .get("runs")
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default();
    let mut left: Vec<Value> = Vec::new();
    let mut right: Vec<Value> = Vec::new();
    let mut pos = 0usize;
    for run in runs {
        let Some(t) = run_text(&run).map(str::to_owned) else {
            if pos >= offset {
                right.push(run);
            } else {
                left.push(run);
            }
            continue;
        };
        let (rs, re) = (pos, pos + t.len());
        pos = re;
        if re <= offset {
            left.push(run);
        } else if rs >= offset {
            right.push(run);
        } else {
            let at = offset - rs;
            if !t.is_char_boundary(at) {
                return Err(EditError::Other {
                    message: "split offset not on char boundary".into(),
                });
            }
            let mut l = run.clone();
            l["text"] = json!(&t[..at]);
            let mut r = run;
            r["text"] = json!(&t[at..]);
            left.push(l);
            right.push(r);
        }
    }
    // An empty half still carries the neighbouring run's formatting.
    let template = left.last().or(right.first()).cloned();
    for half in [&mut left, &mut right] {
        if half.is_empty() {
            let mut run = template.clone().unwrap_or_else(|| json!({}));
            run["text"] = json!("");
            half.push(run);
        }
    }
    let id = block
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("p")
        .to_owned();
    let cell_path = host.cell_path(block_index);
    if let Some(path) = cell_path {
        refuse_unless_last_in_cell(host, path, "split")?;
    }
    let new_id = unique_block_id(host, &id);
    let mut right_para = block;
    right_para["id"] = json!(new_id);
    right_para["runs"] = json!(right);
    // The stable id stays with the text (#698): with the left half, or with the right one when
    // the split is at the start. The half without one gets a fresh id on settle.
    let id_moves_right = offset == 0;
    if !id_moves_right {
        if let Some(o) = right_para.as_object_mut() {
            o.remove("paraId");
        }
    }
    let drop_left_id = |p: &mut Value| {
        if id_moves_right {
            if let Some(o) = p.as_object_mut() {
                o.remove("paraId");
            }
        }
    };
    if let Some(path) = cell_path {
        let paras = cell_paragraphs_mut(host, path)?;
        drop_left_id(&mut paras[path.para]);
        paras[path.para]["runs"] = json!(left);
        if let Some(mark) = tracked_mark {
            paras[path.para]["markRevision"] = mark;
        }
        paras.insert(path.para + 1, right_para);
        host.mark_touched(block_index);
        return Ok(());
    }
    drop_left_id(&mut host.blocks[block_index]);
    host.blocks[block_index]["runs"] = json!(left);
    if let Some(mark) = tracked_mark {
        // The new paragraph mark ends the left half; the right half keeps the original mark.
        host.blocks[block_index]["markRevision"] = mark;
    }
    host.blocks.insert(block_index + 1, right_para);
    host.mark_touched(block_index);
    host.mark_touched(block_index + 1);
    Ok(())
}

pub fn register_text_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("setParagraphText", "setParagraphText").with_runner(|host, args| {
            let h = host_mut(host)?;
            let bi = block_index(args)?;
            let text =
                args.get("text")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| EditError::Other {
                        message: "setParagraphText missing text".into(),
                    })?;
            let attrs = args.as_object().cloned().unwrap_or_default();
            set_paragraph_text(h, bi, text, &attrs)?;
            let mut cs = ChangeSet::new(ChangeKind::Other, format!("setParagraphText {bi}"));
            cs.dirty_parts = vec!["word/document.xml".into()];
            Ok(cs)
        }),
    );
    registry.register(
        Command::stub("insertText", "insertText").with_runner(|host, args| {
            let h = host_mut(host)?;
            let bi = block_index(args)?;
            let offset = usize_arg(args, "offset")?;
            let text =
                args.get("text")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| EditError::Other {
                        message: "insertText missing text".into(),
                    })?;
            insert_text(h, bi, offset, text)?;
            Ok(text_change(format!("insertText {bi}")))
        }),
    );
    registry.register(
        Command::stub("deleteText", "deleteText").with_runner(|host, args| {
            let h = host_mut(host)?;
            let bi = block_index(args)?;
            delete_text(h, bi, usize_arg(args, "start")?, usize_arg(args, "end")?)?;
            Ok(text_change(format!("deleteText {bi}")))
        }),
    );
    registry.register(
        Command::stub("splitParagraph", "splitParagraph").with_runner(|host, args| {
            let h = host_mut(host)?;
            let bi = block_index(args)?;
            let offset = usize_arg(args, "offset")?;
            // `enter`: the Enter key, which follows the style's `w:next` at the paragraph's end (#726).
            if args.get("enter").and_then(Value::as_bool) == Some(true) {
                enter_paragraph(h, bi, offset)?;
            } else {
                split_paragraph_runs(h, bi, offset)?;
            }
            Ok(text_change(format!("splitParagraph {bi}")))
        }),
    );
    registry.register(
        Command::stub("joinParagraphs", "joinParagraphs").with_runner(|host, args| {
            let h = host_mut(host)?;
            let bi = block_index(args)?;
            join_paragraph(h, bi)?;
            Ok(text_change(format!("joinParagraphs {bi}")))
        }),
    );
}

pub(super) fn usize_arg(args: &Value, key: &str) -> Result<usize, EditError> {
    args.get(key)
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .ok_or_else(|| EditError::Other {
            message: format!("missing {key}"),
        })
}

pub(super) fn text_change(label: String) -> ChangeSet {
    let mut cs = ChangeSet::new(ChangeKind::Other, label);
    cs.dirty_parts = vec!["word/document.xml".into()];
    cs
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn host_with_styles(blocks: Vec<Value>) -> DocxHost {
        let mut host = DocxHost::stub(blocks);
        host.paragraph_styles = Some(json!({ "styles": {
            "Normal": { "id": "Normal", "isDefault": true, "formatting": {} },
            "Heading1": { "id": "Heading1", "nextStyle": "Normal", "formatting": {} },
            "Quote": { "id": "Quote", "formatting": {} },
            "Broken": { "id": "Broken", "nextStyle": "Gone", "formatting": {} }
        }}));
        host
    }

    #[test]
    fn enter_at_the_end_of_a_heading_starts_its_next_style() {
        // Catches: Enter after a heading giving another heading, with the heading's own colour and alignment (#726).
        let heading = |style: &str| {
            json!({ "type": "paragraph", "id": "p1", "style": style, "align": "center", "direction": "rtl",
                "runs": [{ "text": "What we " }, { "text": "shipped", "color": "C00000", "rtl": true }] })
        };
        let mut host = host_with_styles(vec![heading("Heading1")]);
        enter_paragraph(&mut host, 0, 15).unwrap();
        assert_eq!(host.blocks[0]["style"], "Heading1");
        let new = &host.blocks[1];
        assert_eq!(new["style"], "Normal");
        assert!(new.get("align").is_none(), "{new}");
        assert_eq!(new["direction"], "rtl");
        assert_eq!(new["runs"], json!([{ "text": "", "rtl": true }]));
        // In the middle, and at the start, both halves stay headings.
        for at in [0, 4] {
            let mut host = host_with_styles(vec![heading("Heading1")]);
            enter_paragraph(&mut host, 0, at).unwrap();
            assert_eq!(host.blocks[1]["style"], "Heading1");
            assert_eq!(host.blocks[1]["align"], "center");
        }
        // No next style, or one the file does not define: the paragraph's own style goes on.
        for style in ["Quote", "Broken"] {
            let mut host = host_with_styles(vec![heading(style)]);
            enter_paragraph(&mut host, 0, 15).unwrap();
            assert_eq!(host.blocks[1]["style"], style);
            assert_eq!(host.blocks[1]["align"], "center");
        }
    }

    #[test]
    fn catches_set_paragraph_text_on_table_block_is_rejected() {
        // Catches: setParagraphText silently mutating a table as if it were a paragraph (#78 negative).
        let mut host = DocxHost::stub(vec![json!({ "type": "table", "rows": [] })]);
        let err = set_paragraph_text(&mut host, 0, "x", &Default::default()).unwrap_err();
        assert!(err.to_string().contains("not a paragraph"));
    }

    fn para(runs: Value) -> Value {
        json!({ "type": "paragraph", "id": "p", "runs": runs })
    }

    fn texts(host: &DocxHost, i: usize) -> Vec<String> {
        host.blocks[i]["runs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["text"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn catches_typing_flattening_mixed_format_runs() {
        // Catches: typing into a bold+plain paragraph rewriting it as one run (lost run formatting).
        let mut host = DocxHost::stub(vec![para(json!([
            { "text": "Bold", "bold": true },
            { "text": " plain" }
        ]))]);
        insert_text(&mut host, 0, 4, "!").unwrap();
        assert_eq!(texts(&host, 0), vec!["Bold!", " plain"]);
        assert_eq!(host.blocks[0]["runs"][0]["bold"], json!(true));
        insert_text(&mut host, 0, 0, ">").unwrap();
        assert_eq!(texts(&host, 0)[0], ">Bold!");
    }

    #[test]
    fn catches_typing_beside_a_picture_going_into_the_picture_run() {
        // Catches: text typed next to a picture (a caption on the picture's own line) put inside the
        // picture's run, which the saver cannot write: every later refresh and Save failed.
        let picture = json!({ "image": { "relId": "rId9" }, "text": "", "italic": true });
        let mut host = DocxHost::stub(vec![para(json!([picture.clone()]))]);
        insert_text(&mut host, 0, 0, "Figure 1").unwrap();
        let runs = host.blocks[0]["runs"].as_array().unwrap().clone();
        assert_eq!(runs.len(), 2);
        assert!(runs[0].get("image").is_some() && runs[0]["text"] == "");
        assert_eq!(runs[1]["text"], "Figure 1");
        assert!(runs[1].get("image").is_none());
        assert_eq!(
            runs[1]["italic"],
            json!(true),
            "the new run keeps the formatting beside it"
        );
        // With text around it, the caret before the picture types before it.
        let mut host = DocxHost::stub(vec![para(json!([picture, { "text": "after" }]))]);
        insert_text(&mut host, 0, 0, "x").unwrap();
        assert_eq!(texts(&host, 0), vec!["x", "", "after"]);
    }

    #[test]
    fn catches_delete_across_runs_leaving_empty_runs_or_wrong_text() {
        // Catches: Backspace/Delete over a run boundary removing the wrong span or leaving empty runs.
        let mut host = DocxHost::stub(vec![para(json!([
            { "text": "ab", "bold": true },
            { "text": "cd" },
            { "text": "ef", "italic": true }
        ]))]);
        delete_text(&mut host, 0, 1, 5).unwrap();
        assert_eq!(texts(&host, 0), vec!["a", "f"]);
        delete_text(&mut host, 0, 0, 2).unwrap();
        assert_eq!(
            texts(&host, 0).len(),
            1,
            "keeps one run so the paragraph keeps its format"
        );
    }

    #[test]
    fn catches_enter_dropping_run_formatting_or_reusing_block_ids() {
        // Catches: Enter flattening both halves and giving every split the same "-split" id.
        let mut host = DocxHost::stub(vec![para(json!([
            { "text": "ab", "bold": true },
            { "text": "cd" }
        ]))]);
        split_paragraph_runs(&mut host, 0, 1).unwrap();
        split_paragraph_runs(&mut host, 1, 0).unwrap();
        assert_eq!(texts(&host, 0), vec!["a"]);
        assert_eq!(texts(&host, 1), vec![""]);
        assert_eq!(texts(&host, 2), vec!["b", "cd"]);
        assert_eq!(host.blocks[2]["runs"][0]["bold"], json!(true));
        let ids: std::collections::HashSet<_> = host
            .blocks
            .iter()
            .map(|b| b["id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(ids.len(), 3);
    }
}
