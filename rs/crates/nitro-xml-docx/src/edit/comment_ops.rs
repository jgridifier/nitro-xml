// SPDX-License-Identifier: MIT
//! Comment edits behind the comments pane and the host API: add on a range, reply, edit text,
//! resolve and reopen, delete. Each is one registry command, so each is one undo step.
//!
//! The model keeps the thread in `host.comments` and the anchored range as `commentIds` on the
//! body runs; the writer turns both into `word/comments.xml`, the range markers and the
//! `commentsExtended.xml` thread links on save.

use std::any::Any;

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Map, Value};

use super::comments::{attach_comment_id, remove_comment_anchor};
use super::host::DocxHost;
use super::range_format::{split_at, text_of};
use crate::comment_model::root_of;
use crate::layout::review_markup::paragraph_refs;

/// Codes the comment commands refuse with (the loader maps them to `NitroError` codes).
pub const COMMENT_REFUSAL_CODES: &[&str] = &[
    "comment_not_found",
    "comment_bad_argument",
    "comment_bad_range",
    "comment_forbidden",
];

fn refuse(code: &str, msg: impl std::fmt::Display) -> EditError {
    EditError::Other {
        message: format!("{code}: {msg}"),
    }
}

fn host_mut(host: &mut dyn Any) -> Result<&mut DocxHost, EditError> {
    host.downcast_mut::<DocxHost>()
        .ok_or_else(|| EditError::Other {
            message: "expected DocxHost".into(),
        })
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("")
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, EditError> {
    args.get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| refuse("comment_bad_argument", format!("{key} is required")))
}

fn nonblank<'a>(args: &'a Value, key: &str) -> Result<&'a str, EditError> {
    let v = arg_str(args, key)?;
    if v.trim().is_empty() {
        return Err(refuse("comment_bad_argument", format!("{key} is empty")));
    }
    Ok(v)
}

fn comments_mut(host: &mut DocxHost) -> &mut Vec<Value> {
    host.comments.get_or_insert_with(Vec::new)
}

/// Mutable paragraph with `id` (top level or inside a table cell).
fn paragraph_by_id<'a>(blocks: &'a mut [Value], id: &str) -> Option<&'a mut Value> {
    for block in blocks.iter_mut() {
        match block.get("type").and_then(|t| t.as_str()) {
            Some("paragraph") => {
                if s(block, "id") == id {
                    return Some(block);
                }
            }
            Some("table") => {
                let Some(rows) = block.get_mut("rows").and_then(|r| r.as_array_mut()) else {
                    continue;
                };
                for row in rows {
                    let Some(cells) = row.as_array_mut() else {
                        continue;
                    };
                    for cell in cells {
                        let Some(ps) = cell.get_mut("paragraphs").and_then(|p| p.as_array_mut())
                        else {
                            continue;
                        };
                        for p in ps {
                            if s(p, "id") == id {
                                return Some(p);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn paragraph_plain(p: &Value) -> String {
    p.get("runs")
        .and_then(|r| r.as_array())
        .into_iter()
        .flatten()
        .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
        .collect()
}

/// Document-order paragraph ids (body and table cells).
fn paragraph_ids(blocks: &[Value]) -> Vec<String> {
    paragraph_refs(blocks)
        .into_iter()
        .map(|p| s(p, "id").to_owned())
        .collect()
}

fn touch(host: &mut DocxHost, paragraph_id: &str) {
    let top = host.blocks.iter().position(|b| s(b, "id") == paragraph_id);
    let idx = top.or_else(|| {
        host.find_cell_paragraph(paragraph_id)
            .and_then(|p| host.cell_index(p))
    });
    if let Some(i) = idx {
        host.mark_touched(i);
    }
}

/// Next unused comment id: above every id in the comment list and on the runs.
pub fn next_numeric_id(host: &DocxHost) -> String {
    let mut max: Option<u64> = None;
    let mut note = |id: &str| {
        if let Ok(n) = id.parse::<u64>() {
            max = Some(max.map_or(n, |m| m.max(n)));
        }
    };
    for c in host.comments.iter().flatten() {
        note(s(c, "id"));
    }
    for p in paragraph_refs(&host.blocks) {
        for run in p
            .get("runs")
            .and_then(|r| r.as_array())
            .into_iter()
            .flatten()
        {
            for id in run
                .get("commentIds")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str())
            {
                note(id);
            }
        }
    }
    max.map_or(0, |m| m + 1).to_string()
}

fn all_para_ids(host: &DocxHost) -> Vec<String> {
    host.comments
        .iter()
        .flatten()
        .map(|c| s(c, "paraId").to_owned())
        .filter(|p| !p.is_empty())
        .collect()
}

/// A fresh `w14:paraId` (8 hex digits below 0x80000000), from the comment's own content.
fn new_para_id(host: &DocxHost, seed: &str) -> String {
    let used = all_para_ids(host);
    let mut h: u32 = 0x811c_9dc5;
    for b in seed.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    loop {
        let v = (h & 0x7fff_ffff).max(1);
        let id = format!("{v:08X}");
        if !used.contains(&id) {
            return id;
        }
        h = h.wrapping_add(0x9e37_79b9);
    }
}

/// Byte range of the word around `at`, or `None` in whitespace / an empty paragraph.
fn word_at(text: &str, at: usize) -> Option<(usize, usize)> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '\'' || c == '-';
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let before = text[..at].chars().next_back().filter(|c| is_word(*c));
    let after = text[at..].chars().next().filter(|c| is_word(*c));
    if before.is_none() && after.is_none() {
        return None;
    }
    let start = text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(at, |(i, _)| i);
    let end = text[at..]
        .char_indices()
        .find(|(_, c)| !is_word(*c))
        .map_or(text.len(), |(i, _)| at + i);
    Some((start, end))
}

/// A range in paragraph ids and byte offsets.
#[derive(Debug, Clone)]
pub struct RangeSpec {
    pub start: (String, usize),
    pub end: (String, usize),
}

fn mark_range_runs(
    host: &mut DocxHost,
    para: &str,
    from: usize,
    to: usize,
    id: &str,
) -> Result<bool, EditError> {
    let p = paragraph_by_id(&mut host.blocks, para)
        .ok_or_else(|| refuse("comment_bad_range", format!("paragraph {para} not found")))?;
    let runs = p
        .get_mut("runs")
        .and_then(|r| r.as_array_mut())
        .ok_or_else(|| refuse("comment_bad_range", "paragraph has no runs"))?;
    split_at(runs, from)?;
    split_at(runs, to)?;
    let mut pos = 0usize;
    let mut any = false;
    for run in runs.iter_mut() {
        let Some(t) = text_of(run) else { continue };
        let (rs, re) = (pos, pos + t.len());
        pos = re;
        if re > rs && rs >= from && re <= to {
            attach_comment_id(run, id);
            any = true;
        }
    }
    Ok(any)
}

pub struct NewComment<'a> {
    pub author: &'a str,
    pub initials: Option<&'a str>,
    pub date: Option<&'a str>,
    pub text: &'a str,
    pub id: Option<&'a str>,
}

/// Add a comment on `range`. A collapsed range takes the word around the caret. Returns the id.
pub fn add_comment_range(
    host: &mut DocxHost,
    range: &RangeSpec,
    c: &NewComment<'_>,
) -> Result<String, EditError> {
    if c.author.trim().is_empty() {
        return Err(refuse("comment_bad_argument", "author is empty"));
    }
    if c.text.trim().is_empty() {
        return Err(refuse("comment_bad_argument", "text is empty"));
    }
    let order = paragraph_ids(&host.blocks);
    let pos_of = |id: &str| order.iter().position(|p| p == id);
    let (Some(a), Some(b)) = (pos_of(&range.start.0), pos_of(&range.end.0)) else {
        return Err(refuse("comment_bad_range", "paragraph not found"));
    };
    let (mut s_pos, mut e_pos) = if (a, range.start.1) <= (b, range.end.1) {
        (
            (range.start.0.clone(), range.start.1),
            (range.end.0.clone(), range.end.1),
        )
    } else {
        (
            (range.end.0.clone(), range.end.1),
            (range.start.0.clone(), range.start.1),
        )
    };
    if s_pos == e_pos {
        let p = paragraph_by_id(&mut host.blocks, &s_pos.0)
            .ok_or_else(|| refuse("comment_bad_range", "paragraph not found"))?;
        let (ws, we) = word_at(&paragraph_plain(p), s_pos.1)
            .ok_or_else(|| refuse("comment_bad_range", "select some text to comment on"))?;
        s_pos.1 = ws;
        e_pos.1 = we;
    }
    let (first, last) = (
        pos_of(&s_pos.0).expect("checked"),
        pos_of(&e_pos.0).expect("checked"),
    );
    host.ensure_base_blocks();
    let id = match c.id {
        Some(id) if !id.is_empty() => id.to_owned(),
        _ => next_numeric_id(host),
    };
    if host.comments.iter().flatten().any(|x| s(x, "id") == id) {
        return Err(refuse(
            "comment_bad_argument",
            format!("comment id {id} is in use"),
        ));
    }
    let mut any = false;
    let mut touched = Vec::new();
    for (i, pid) in order.iter().enumerate().take(last + 1).skip(first) {
        let len = {
            let p = paragraph_by_id(&mut host.blocks, pid).expect("listed");
            paragraph_plain(p).len()
        };
        let from = if i == first { s_pos.1.min(len) } else { 0 };
        let to = if i == last { e_pos.1.min(len) } else { len };
        if from < to {
            any |= mark_range_runs(host, pid, from, to, &id)?;
            touched.push(pid.clone());
        }
    }
    if !any {
        return Err(refuse("comment_bad_range", "the range holds no text"));
    }
    for pid in &touched {
        touch(host, pid);
    }
    let para_id = new_para_id(
        host,
        &format!("{id}|{}|{}|{}", c.author, c.date.unwrap_or(""), c.text),
    );
    let mut o = Map::new();
    o.insert("id".into(), json!(id));
    o.insert("author".into(), json!(c.author));
    if let Some(i) = c.initials.filter(|i| !i.is_empty()) {
        o.insert("initials".into(), json!(i));
    }
    if let Some(d) = c.date.filter(|d| !d.is_empty()) {
        o.insert("date".into(), json!(d));
    }
    o.insert("text".into(), json!(c.text));
    o.insert("resolved".into(), json!(false));
    o.insert("paraId".into(), json!(para_id));
    comments_mut(host).push(Value::Object(o));
    host.comments_touched = true;
    Ok(id)
}

fn require<'a>(host: &'a DocxHost, id: &str) -> Result<&'a Value, EditError> {
    host.comments
        .iter()
        .flatten()
        .find(|c| s(c, "id") == id)
        .ok_or_else(|| refuse("comment_not_found", format!("no comment {id}")))
}

/// Reply to the thread holding `parent_id`. Returns the reply id.
pub fn reply_comment(
    host: &mut DocxHost,
    parent_id: &str,
    c: &NewComment<'_>,
) -> Result<String, EditError> {
    if c.author.trim().is_empty() {
        return Err(refuse("comment_bad_argument", "author is empty"));
    }
    if c.text.trim().is_empty() {
        return Err(refuse("comment_bad_argument", "text is empty"));
    }
    require(host, parent_id)?;
    let list = host.comments.clone().unwrap_or_default();
    let root = root_of(&list, parent_id).to_owned();
    let resolved = require(host, &root)?
        .get("resolved")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    host.ensure_base_blocks();
    let id = match c.id {
        Some(id) if !id.is_empty() => id.to_owned(),
        _ => next_numeric_id(host),
    };
    if list.iter().any(|x| s(x, "id") == id) {
        return Err(refuse(
            "comment_bad_argument",
            format!("comment id {id} is in use"),
        ));
    }
    // The reply shares its parent's range, as Word writes it.
    let mut paras: Vec<String> = Vec::new();
    for p in paragraph_refs(&host.blocks) {
        let carries = p
            .get("runs")
            .and_then(|r| r.as_array())
            .into_iter()
            .flatten()
            .any(|r| has_id(r, &root));
        if carries {
            paras.push(s(p, "id").to_owned());
        }
    }
    for pid in &paras {
        let p = paragraph_by_id(&mut host.blocks, pid).expect("listed");
        if let Some(runs) = p.get_mut("runs").and_then(|r| r.as_array_mut()) {
            for run in runs.iter_mut().filter(|r| has_id(r, &root)) {
                attach_comment_id(run, &id);
            }
        }
    }
    for pid in &paras {
        touch(host, pid);
    }
    let para_id = new_para_id(
        host,
        &format!("{id}|{}|{}|{}", c.author, c.date.unwrap_or(""), c.text),
    );
    let mut o = Map::new();
    o.insert("id".into(), json!(id));
    o.insert("author".into(), json!(c.author));
    if let Some(i) = c.initials.filter(|i| !i.is_empty()) {
        o.insert("initials".into(), json!(i));
    }
    if let Some(d) = c.date.filter(|d| !d.is_empty()) {
        o.insert("date".into(), json!(d));
    }
    o.insert("text".into(), json!(c.text));
    o.insert("resolved".into(), json!(resolved));
    o.insert("parentId".into(), json!(root));
    o.insert("paraId".into(), json!(para_id));
    // Keep a thread together: the reply goes after the thread's last comment.
    let list = comments_mut(host);
    let at = list
        .iter()
        .rposition(|x| s(x, "id") == root || root_of_list(list, s(x, "id")) == root)
        .map_or(list.len(), |i| i + 1);
    list.insert(at, Value::Object(o));
    host.comments_touched = true;
    Ok(id)
}

fn root_of_list<'a>(list: &'a [Value], id: &'a str) -> &'a str {
    root_of(list, id)
}

fn has_id(run: &Value, id: &str) -> bool {
    run.get("commentIds")
        .and_then(|v| v.as_array())
        .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(id)))
}

/// Change a comment's text. Only its author may.
pub fn edit_comment(
    host: &mut DocxHost,
    id: &str,
    author: &str,
    text: &str,
) -> Result<(), EditError> {
    if text.trim().is_empty() {
        return Err(refuse("comment_bad_argument", "text is empty"));
    }
    let owner = s(require(host, id)?, "author").to_owned();
    if owner.trim() != author.trim() {
        return Err(refuse(
            "comment_forbidden",
            format!("comment {id} belongs to {owner}"),
        ));
    }
    host.ensure_base_blocks();
    for c in comments_mut(host).iter_mut() {
        if s(c, "id") == id {
            c["text"] = json!(text);
        }
    }
    host.comments_touched = true;
    Ok(())
}

/// Resolve or reopen the thread holding `id` (Word marks every comment of the thread done).
pub fn resolve_thread(host: &mut DocxHost, id: &str, done: bool) -> Result<(), EditError> {
    require(host, id)?;
    let list = host.comments.clone().unwrap_or_default();
    let root = root_of(&list, id).to_owned();
    host.ensure_base_blocks();
    for c in comments_mut(host).iter_mut() {
        let cid = s(c, "id").to_owned();
        if cid == root || root_of(&list, &cid) == root {
            c["resolved"] = json!(done);
        }
    }
    host.comments_touched = true;
    Ok(())
}

/// Delete a comment, its replies and their anchors. Returns the ids removed.
pub fn delete_comment_thread(host: &mut DocxHost, id: &str) -> Result<Vec<String>, EditError> {
    require(host, id)?;
    let list = host.comments.clone().unwrap_or_default();
    let mut gone = vec![id.to_owned()];
    // Replies of replies too, whatever the file's order.
    loop {
        let before = gone.len();
        for c in &list {
            let cid = s(c, "id");
            if !gone.iter().any(|g| g == cid)
                && c.get("parentId")
                    .and_then(|v| v.as_str())
                    .is_some_and(|p| gone.iter().any(|g| g == p))
            {
                gone.push(cid.to_owned());
            }
        }
        if gone.len() == before {
            break;
        }
    }
    host.ensure_base_blocks();
    let mut hit: Vec<String> = Vec::new();
    for p in paragraph_refs(&host.blocks) {
        let carries = p
            .get("runs")
            .and_then(|r| r.as_array())
            .into_iter()
            .flatten()
            .any(|r| gone.iter().any(|g| has_id(r, g)));
        if carries {
            hit.push(s(p, "id").to_owned());
        }
    }
    for pid in &hit {
        let p = paragraph_by_id(&mut host.blocks, pid).expect("listed");
        if let Some(runs) = p.get_mut("runs").and_then(|r| r.as_array_mut()) {
            for run in runs.iter_mut() {
                for g in &gone {
                    remove_comment_anchor(run, g);
                }
            }
        }
    }
    for pid in &hit {
        touch(host, pid);
    }
    comments_mut(host).retain(|c| !gone.iter().any(|g| g == s(c, "id")));
    host.comments_touched = true;
    Ok(gone)
}

fn position(v: &Value, key: &str) -> Result<(String, usize), EditError> {
    let p = v
        .get(key)
        .ok_or_else(|| refuse("comment_bad_range", format!("range.{key} is required")))?;
    let para = p.get("paragraph").and_then(|x| x.as_str()).ok_or_else(|| {
        refuse(
            "comment_bad_range",
            format!("range.{key}.paragraph is required"),
        )
    })?;
    let off = p.get("offset").and_then(|x| x.as_u64()).ok_or_else(|| {
        refuse(
            "comment_bad_range",
            format!("range.{key}.offset is required"),
        )
    })?;
    Ok((para.to_owned(), off as usize))
}

/// Characters (code points) to bytes in the named paragraph, so hosts speak in characters.
fn to_bytes(host: &DocxHost, para: &str, chars: usize) -> Result<usize, EditError> {
    let p = paragraph_refs(&host.blocks)
        .into_iter()
        .find(|p| s(p, "id") == para)
        .ok_or_else(|| refuse("comment_bad_range", format!("paragraph {para} not found")))?;
    let text = paragraph_plain(p);
    if chars > text.chars().count() {
        return Err(refuse(
            "comment_bad_range",
            format!("offset {chars} is past the end of paragraph {para}"),
        ));
    }
    Ok(text
        .char_indices()
        .nth(chars)
        .map_or(text.len(), |(i, _)| i))
}

fn change(label: &str, parts: &[&str]) -> ChangeSet {
    let mut cs = ChangeSet::new(ChangeKind::Other, label);
    cs.dirty_parts = parts.iter().map(|p| (*p).to_owned()).collect();
    cs
}

const PARTS: &[&str] = &["word/document.xml", "word/comments.xml"];

pub fn register_comment_op_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("commentAddRange", "commentAddRange").with_runner(|host, args| {
            let h = host_mut(host)?;
            let (sp, sc) = position(args.get("range").unwrap_or(&Value::Null), "start")?;
            let (ep, ec) = position(args.get("range").unwrap_or(&Value::Null), "end")?;
            let range = RangeSpec {
                start: (sp.clone(), to_bytes(h, &sp, sc)?),
                end: (ep.clone(), to_bytes(h, &ep, ec)?),
            };
            let c = NewComment {
                author: arg_str(args, "author")?,
                initials: args.get("initials").and_then(|v| v.as_str()),
                date: args.get("date").and_then(|v| v.as_str()),
                text: nonblank(args, "text")?,
                id: args.get("id").and_then(|v| v.as_str()),
            };
            add_comment_range(h, &range, &c)?;
            Ok(change("commentAddRange", PARTS))
        }),
    );
    registry.register(
        Command::stub("commentReply", "commentReply").with_runner(|host, args| {
            let h = host_mut(host)?;
            let c = NewComment {
                author: arg_str(args, "author")?,
                initials: args.get("initials").and_then(|v| v.as_str()),
                date: args.get("date").and_then(|v| v.as_str()),
                text: nonblank(args, "text")?,
                id: args.get("id").and_then(|v| v.as_str()),
            };
            reply_comment(h, arg_str(args, "parentId")?, &c)?;
            Ok(change("commentReply", PARTS))
        }),
    );
    registry.register(
        Command::stub("commentEdit", "commentEdit").with_runner(|host, args| {
            let h = host_mut(host)?;
            edit_comment(
                h,
                arg_str(args, "id")?,
                arg_str(args, "author")?,
                arg_str(args, "text")?,
            )?;
            Ok(change("commentEdit", &["word/comments.xml"]))
        }),
    );
    registry.register(
        Command::stub("commentResolve", "commentResolve").with_runner(|host, args| {
            let h = host_mut(host)?;
            let done = args.get("done").and_then(|v| v.as_bool()).unwrap_or(true);
            resolve_thread(h, arg_str(args, "id")?, done)?;
            Ok(change(
                "commentResolve",
                &["word/comments.xml", "word/commentsExtended.xml"],
            ))
        }),
    );
    registry.register(
        Command::stub("commentDelete", "commentDelete").with_runner(|host, args| {
            let h = host_mut(host)?;
            delete_comment_thread(h, arg_str(args, "id")?)?;
            Ok(change("commentDelete", PARTS))
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> DocxHost {
        DocxHost::stub(vec![
            json!({"type":"paragraph","id":"p1","runs":[{"text":"Hello brave new world"}]}),
            json!({"type":"paragraph","id":"p2","runs":[{"text":"Second paragraph"}]}),
        ])
    }

    fn new<'a>(text: &'a str) -> NewComment<'a> {
        NewComment {
            author: "Ann",
            initials: Some("A"),
            date: Some("2026-01-01T00:00:00Z"),
            text,
            id: None,
        }
    }

    fn range(a: (&str, usize), b: (&str, usize)) -> RangeSpec {
        RangeSpec {
            start: (a.0.into(), a.1),
            end: (b.0.into(), b.1),
        }
    }

    #[test]
    fn catches_comment_range_splitting_runs_wrongly_or_spanning_paragraphs_badly() {
        // Catches: a comment on "brave new" tagging the whole run, or a two-paragraph range
        // leaving the middle of the first paragraph or the end of the second uncovered.
        let mut h = host();
        let id = add_comment_range(&mut h, &range(("p1", 6), ("p2", 6)), &new("hi")).unwrap();
        let tagged: Vec<(String, bool)> = paragraph_refs(&h.blocks)
            .into_iter()
            .flat_map(|p| p["runs"].as_array().unwrap().iter())
            .map(|r| (r["text"].as_str().unwrap().to_owned(), has_id(r, &id)))
            .collect();
        assert_eq!(
            tagged,
            vec![
                ("Hello ".into(), false),
                ("brave new world".into(), true),
                ("Second".into(), true),
                (" paragraph".into(), false),
            ]
        );
    }

    #[test]
    fn catches_caret_comment_taking_no_word_or_the_wrong_one() {
        // Catches: Ctrl+Alt+M with only a caret adding nothing, or commenting the whole paragraph.
        let mut h = host();
        let id = add_comment_range(&mut h, &range(("p1", 8), ("p1", 8)), &new("hi")).unwrap();
        let hit: Vec<&str> = h.blocks[0]["runs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| has_id(r, &id))
            .map(|r| r["text"].as_str().unwrap())
            .collect();
        assert_eq!(hit, vec!["brave"]);
        // A caret in an empty or all-space spot has no word to take.
        let mut empty = DocxHost::stub(vec![
            json!({"type":"paragraph","id":"e","runs":[{"text":"  "}]}),
        ]);
        let e = add_comment_range(&mut empty, &range(("e", 1), ("e", 1)), &new("x")).unwrap_err();
        assert!(e.to_string().starts_with("comment_bad_range"));
    }

    #[test]
    fn catches_reply_not_sharing_the_range_and_delete_leaving_the_chain() {
        // Catches: a reply anchored nowhere (Word then shows it detached), and deleting a
        // parent that leaves its replies or any anchor behind.
        let mut h = host();
        let root = add_comment_range(&mut h, &range(("p1", 0), ("p1", 5)), &new("one")).unwrap();
        let r1 = reply_comment(&mut h, &root, &new("two")).unwrap();
        let r2 = reply_comment(&mut h, &r1, &new("three")).unwrap();
        let list = h.comments.clone().unwrap();
        assert_eq!(
            s(&list[2], "parentId"),
            root,
            "a reply to a reply joins the thread"
        );
        assert!(h.blocks[0]["runs"][0]["commentIds"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == r2.as_str()));
        resolve_thread(&mut h, &r2, true).unwrap();
        assert!(h
            .comments
            .as_ref()
            .unwrap()
            .iter()
            .all(|c| c["resolved"] == true));
        let gone = delete_comment_thread(&mut h, &root).unwrap();
        assert_eq!(gone.len(), 3);
        assert!(h.comments.as_ref().unwrap().is_empty());
        assert!(h.blocks[0]["runs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r.get("commentIds").is_none()));
    }

    #[test]
    fn catches_editing_someone_elses_comment() {
        // Catches: any reviewer rewriting another author's comment text.
        let mut h = host();
        let id = add_comment_range(&mut h, &range(("p1", 0), ("p1", 5)), &new("mine")).unwrap();
        let e = edit_comment(&mut h, &id, "Bo", "hijack").unwrap_err();
        assert!(e.to_string().starts_with("comment_forbidden"));
        edit_comment(&mut h, &id, "Ann", "better").unwrap();
        assert_eq!(h.comments.as_ref().unwrap()[0]["text"], "better");
    }
}
