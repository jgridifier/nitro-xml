// SPDX-License-Identifier: MIT
//! Word comments for the pane and the host API: the thread list (works read-only) and the five
//! edits (add on the selection or a range, reply, edit text, resolve, delete). Each edit is one
//! core command, so each is one undo step and writes the same parts Word does on save.

use nitro_xml_docx::comment_model::list_threads;
use nitro_xml_docx::edit::comment_ops::next_numeric_id;
use nitro_xml_docx::edit::host::DocxHost;
use serde_json::{json, Value};

use crate::docx::DocxState;

fn bad(msg: impl std::fmt::Display) -> String {
    format!("comment_bad_argument: {msg}")
}

fn bad_range(msg: impl std::fmt::Display) -> String {
    format!("comment_bad_range: {msg}")
}

/// Up to three upper-case initials of an author name ("Ada Lovelace" -> "AL").
fn initials(author: &str) -> String {
    author
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(3)
        .flat_map(char::to_uppercase)
        .collect()
}

fn para_id_of(host: &DocxHost, bi: usize) -> Result<String, String> {
    host.block_at(bi)
        .and_then(|b| b.get("id"))
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .ok_or_else(|| bad_range(format!("paragraph {bi} not found")))
}

fn chars_of(host: &DocxHost, bi: usize, bytes: usize) -> usize {
    let text: String = host
        .block_at(bi)
        .and_then(|b| b.get("runs"))
        .and_then(|r| r.as_array())
        .map(|rs| {
            rs.iter()
                .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
                .collect()
        })
        .unwrap_or_default();
    let mut b = bytes.min(text.len());
    while !text.is_char_boundary(b) {
        b -= 1;
    }
    text[..b].chars().count()
}

/// A host range position: `{ paragraph: <id> | <top-level block index>, offset: <characters> }`.
fn host_position(host: &DocxHost, v: &Value, key: &str) -> Result<Value, String> {
    let p = v
        .get(key)
        .ok_or_else(|| bad_range(format!("range.{key} is required")))?;
    let paragraph = match p.get("paragraph") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => {
            let i = n
                .as_u64()
                .ok_or_else(|| bad_range("paragraph must be a block index or id"))?
                as usize;
            para_id_of(host, i)?
        }
        _ => return Err(bad_range(format!("range.{key}.paragraph is required"))),
    };
    let offset = p
        .get("offset")
        .and_then(|o| o.as_u64())
        .ok_or_else(|| bad_range(format!("range.{key}.offset is required")))?;
    Ok(json!({ "paragraph": paragraph, "offset": offset }))
}

impl DocxState {
    /// The comment threads in document order (`{ schema, comments }`); works without an edit
    /// session, so a read-only viewer lists them too.
    pub(crate) fn comments_json(&self) -> Value {
        let (blocks, comments): (&[Value], &[Value]) = match &self.edit {
            Some(e) => (
                &e.session.host.blocks,
                e.session.host.comments.as_deref().unwrap_or(&[]),
            ),
            None => (
                &self.session.model.blocks,
                self.session.model.comments.as_deref().unwrap_or(&[]),
            ),
        };
        json!({ "schema": 1, "comments": list_threads(blocks, comments) })
    }

    /// `bid:shown:total` (the caret's view position) to a `{ paragraph, offset }` range position.
    fn view_position(&self, part: &[&str]) -> Result<Value, String> {
        let nums: Vec<usize> = part[1..3].iter().filter_map(|p| p.parse().ok()).collect();
        if nums.len() != 2 {
            return Err(bad_range("malformed selection"));
        }
        let (bi, off) = self
            .view_to_block(part[0], nums[0], nums[1])
            .ok_or_else(|| bad_range("the selection is not in a paragraph"))?;
        let host = &self
            .edit
            .as_ref()
            .ok_or_else(|| "no edit session".to_string())?
            .session
            .host;
        Ok(json!({
            "paragraph": para_id_of(host, bi)?,
            "offset": chars_of(host, bi, off),
        }))
    }

    fn resolve_range(&self, v: &Value) -> Result<Value, String> {
        let host = &self
            .edit
            .as_ref()
            .ok_or_else(|| "no edit session".to_string())?
            .session
            .host;
        if let Some(r) = v.get("range") {
            return Ok(json!({
                "start": host_position(host, r, "start")?,
                "end": host_position(host, r, "end")?,
            }));
        }
        let at = ["selection", "caret"].map(|k| v.get(k).and_then(|s| s.as_str()));
        if at.iter().flatten().any(|id| self.in_story(id)) {
            return Err(
                "comment_bad_range: a header or footer takes no comments, as in Word".into(),
            );
        }
        if let Some(sel) = v.get("selection").and_then(|s| s.as_str()) {
            let parts: Vec<&str> = sel.split(':').collect();
            if parts.len() == 6 {
                return Ok(json!({
                    "start": self.view_position(&parts[0..3])?,
                    "end": self.view_position(&parts[3..6])?,
                }));
            }
        }
        // Only a caret: the word around it, as Word does.
        if let Some(c) = v.get("caret").and_then(|s| s.as_str()) {
            let parts: Vec<&str> = c.split(':').collect();
            if parts.len() == 3 {
                let p = self.view_position(&parts)?;
                return Ok(json!({ "start": p, "end": p }));
            }
        }
        Err(bad_range("give a range, a selection or a caret"))
    }

    /// Run one comment edit. `arg` is JSON `{ op, author, ... }`; returns `{ id }` for add/reply.
    pub(crate) fn comment_op(&mut self, arg: &str) -> Result<Value, String> {
        let v: Value = serde_json::from_str(arg).map_err(bad)?;
        let op = v
            .get("op")
            .and_then(|o| o.as_str())
            .ok_or_else(|| bad("op is required"))?;
        let author = v
            .get("author")
            .and_then(|a| a.as_str())
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .ok_or_else(|| bad("author is required (set reviewAuthor)"))?
            .to_owned();
        let text = v.get("text").and_then(|t| t.as_str()).unwrap_or("");
        let field = |key: &str| {
            v.get(key)
                .and_then(|x| x.as_str())
                .ok_or_else(|| bad(format!("{key} is required")))
        };
        self.typing = None;
        let date = crate::docx_review::now_iso();
        let (command, mut args, id) = match op {
            "add" => {
                let range = self.resolve_range(&v)?;
                let host = &self.edit.as_ref().ok_or("no edit session")?.session.host;
                let id = next_numeric_id(host);
                (
                    "commentAddRange",
                    json!({ "range": range, "text": text, "id": id }),
                    Some(id),
                )
            }
            "reply" => {
                let host = &self.edit.as_ref().ok_or("no edit session")?.session.host;
                let id = next_numeric_id(host);
                (
                    "commentReply",
                    json!({ "parentId": field("id")?, "text": text, "id": id }),
                    Some(id),
                )
            }
            "edit" => (
                "commentEdit",
                json!({ "id": field("id")?, "text": text }),
                None,
            ),
            "resolve" => (
                "commentResolve",
                json!({
                    "id": field("id")?,
                    "done": v.get("done").and_then(|d| d.as_bool()).unwrap_or(true),
                }),
                None,
            ),
            "delete" => ("commentDelete", json!({ "id": field("id")? }), None),
            other => return Err(bad(format!("unknown op {other}"))),
        };
        if let Some(o) = args.as_object_mut() {
            o.insert("author".into(), json!(author));
            o.insert("initials".into(), json!(initials(&author)));
            o.insert("date".into(), json!(date));
        }
        let edit = self.edit.as_mut().ok_or("no edit session")?;
        edit.dispatch_command(command, &args).map_err(|e| match e {
            nitro_xml::opc::edit::EditError::Rollback { cause, .. } => cause,
            e => e.to_string(),
        })?;
        Ok(json!({ "id": id }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(rel: &str) -> (DocxState, Vec<u8>) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures")
            .join(rel);
        let bytes = std::fs::read(path).expect("fixture");
        let mut state = DocxState::open(&bytes).expect("open");
        state.ensure_edit(&bytes).expect("edit");
        (state, bytes)
    }

    fn steps(s: &DocxState) -> usize {
        s.edit.as_ref().unwrap().session.history.done().len()
    }

    #[test]
    fn catches_a_comment_edit_costing_several_undo_steps_or_undo_leaving_the_thread() {
        // Catches: add / reply / resolve / delete each taking more than one undo step, or Ctrl+Z
        // leaving an orphaned comment, reply or anchor behind.
        let (mut s, _) = open("generated/docx/pages_10.docx");
        let first = s.edit.as_ref().unwrap().session.host.blocks[0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let op = |s: &mut DocxState, v: Value| s.comment_op(&v.to_string()).expect("comment op");
        let base = steps(&s);
        let id = op(
            &mut s,
            json!({"op":"add","author":"Ada Lovelace","text":"hi",
            "range":{"start":{"paragraph":first,"offset":0},"end":{"paragraph":first,"offset":4}}}),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let reply = op(
            &mut s,
            json!({"op":"reply","author":"Bo","id":id,"text":"yes"}),
        )["id"]
            .as_str()
            .unwrap()
            .to_owned();
        op(
            &mut s,
            json!({"op":"resolve","author":"Bo","id":id,"done":true}),
        );
        assert_eq!(steps(&s), base + 3);
        let threads = |s: &DocxState| s.comments_json()["comments"].as_array().unwrap().clone();
        assert_eq!(threads(&s)[0]["replies"][0]["id"], reply.as_str());
        assert_eq!(threads(&s)[0]["resolved"], true);
        op(
            &mut s,
            json!({"op":"delete","author":"Ada Lovelace","id":id}),
        );
        assert_eq!(steps(&s), base + 4);
        assert!(threads(&s).is_empty());
        for _ in 0..4 {
            s.dispatch_chrome("edit.undo").expect("undo");
        }
        assert!(threads(&s).is_empty() && steps(&s) == base);
        s.dispatch_chrome("edit.redo").expect("redo");
        assert_eq!(threads(&s).len(), 1);
    }

    #[test]
    fn catches_refusals_without_a_code_or_an_author_less_edit_going_through() {
        // Catches: the host API swallowing a bad id / empty text / missing author instead of
        // rejecting with a comment_* code.
        let (mut s, _) = open("generated/docx/pages_10.docx");
        let err = |s: &mut DocxState, v: Value| s.comment_op(&v.to_string()).unwrap_err();
        assert!(
            err(&mut s, json!({"op":"resolve","author":"A","id":"nope"}))
                .starts_with("comment_not_found")
        );
        assert!(err(&mut s, json!({"op":"add","text":"x","caret":"p0:0:0"}))
            .starts_with("comment_bad_argument"));
        assert!(err(
            &mut s,
            json!({"op":"reply","author":"A","id":"0","text":" "})
        )
        .starts_with("comment_"));
    }
}
