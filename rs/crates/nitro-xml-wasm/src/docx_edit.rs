// SPDX-License-Identifier: MIT
//! Wasm glue for the docx editor session: open, chrome commands, headless edits, save.

use nitro_xml_docx::edit::host::DocxHost;
use nitro_xml_docx::edit::link::{self, link_at, link_span, set_link};
use nitro_xml_docx::edit::{
    join_paragraph, paragraph_list,
    text::{delete_text, insert_text},
};
use nitro_xml_docx::{save_docx, DocxEditor};
use serde_json::Value;

use crate::docx::DocxState;
use crate::office_edit::{command_ribbon, is_text_key, OfficeEffect, RibbonItem};

/// What a key did at the caret: nothing, moved it (no relayout), or changed the document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyOutcome {
    Ignored,
    Moved,
    Edited,
}

/// The last coalescible edit, so consecutive typing / deleting folds into one undo step.
pub struct Typing {
    kind: &'static str,
    block_id: String,
    offset: usize,
    done_len: usize,
}

fn paragraph_text(block: &Value) -> String {
    block
        .get("runs")
        .and_then(|r| r.as_array())
        .map(|rs| {
            rs.iter()
                .map(|r| r.get("text").and_then(|t| t.as_str()).unwrap_or(""))
                .collect()
        })
        .unwrap_or_default()
}

fn prev_boundary(text: &str, mut off: usize) -> usize {
    off = off.saturating_sub(1);
    while off > 0 && !text.is_char_boundary(off) {
        off -= 1;
    }
    off
}

fn next_boundary(text: &str, mut off: usize) -> usize {
    off += 1;
    while off < text.len() && !text.is_char_boundary(off) {
        off += 1;
    }
    off.min(text.len())
}

impl DocxState {
    pub fn ensure_edit(&mut self, bytes: &[u8]) -> Result<(), String> {
        if self.edit.is_some() {
            return Ok(());
        }
        let host = if self.viewer_model_complete() {
            let cached_xml = self.session.model.source_document_xml.take();
            DocxHost::from_document_model_with_xml(&self.session.model, cached_xml, bytes)?
        } else {
            DocxHost::open(bytes)?
        };
        let mut edit = DocxEditor::from_host(host);
        edit.set_read_only(false);
        self.edit = Some(edit);
        Ok(())
    }

    pub fn save_bytes(&self, original: &[u8]) -> Result<Vec<u8>, String> {
        match &self.edit {
            // Keep the open-package bytes as the writer baseline so undo restores them.
            Some(edit) => save_docx(&edit.session.host, original),
            None => Ok(original.to_vec()),
        }
    }

    pub fn dispatch_chrome(&mut self, id: &str) -> Result<OfficeEffect, String> {
        self.typing = None;
        let id = canonical_command(id);
        if id == "file.save" {
            return Ok(OfficeEffect::Save);
        }
        if matches!(id, "cut" | "copy" | "paste") {
            return self.clipboard_command(id);
        }
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.dispatch_command(id, &Value::Null)
            .map_err(|e| e.to_string())?;
        Ok(OfficeEffect::Applied)
    }

    /// Copy, cut, or paste the caret paragraph's plain text. Copy does not touch the package.
    /// Cut and paste are one history step each, so edit.undo restores the paragraph.
    fn clipboard_command(&mut self, id: &str) -> Result<OfficeEffect, String> {
        let (bi, off, text) = self
            .caret_paragraph()
            .ok_or_else(|| "no paragraph".to_string())?;
        match id {
            "copy" => {
                self.text_clip = text.clone();
                Ok(OfficeEffect::Clipboard {
                    text,
                    changed: false,
                })
            }
            "cut" => {
                self.text_clip = text.clone();
                if text.is_empty() {
                    return Ok(OfficeEffect::Clipboard {
                        text,
                        changed: false,
                    });
                }
                let spec = serde_json::json!({
                    "command": "deleteText",
                    "blockIndex": bi,
                    "start": 0,
                    "end": text.len(),
                });
                self.apply_edit_spec(&spec.to_string())?;
                self.set_caret(bi, 0);
                Ok(OfficeEffect::Clipboard {
                    text: self.text_clip.clone(),
                    changed: true,
                })
            }
            "paste" => {
                let clip = self.text_clip.clone();
                if clip.is_empty() {
                    return Ok(OfficeEffect::Clipboard {
                        text: String::new(),
                        changed: false,
                    });
                }
                let spec = serde_json::json!({
                    "command": "insertText",
                    "blockIndex": bi,
                    "offset": off,
                    "text": clip,
                });
                self.apply_edit_spec(&spec.to_string())?;
                self.set_caret(bi, off + self.text_clip.len());
                Ok(OfficeEffect::Applied)
            }
            _ => Err(format!("unknown clipboard command {id}")),
        }
    }

    pub fn apply_raw_edit(&mut self, spec: &str) -> Result<OfficeEffect, String> {
        self.typing = None;
        self.apply_edit_spec(spec)
    }

    fn apply_edit_spec(&mut self, spec: &str) -> Result<OfficeEffect, String> {
        let v: Value = serde_json::from_str(spec).map_err(|e| e.to_string())?;
        let command = v
            .get("command")
            .and_then(|c| c.as_str())
            .ok_or_else(|| "missing command".to_string())?
            .to_owned();
        let command = canonical_command(&command).to_owned();
        if command == "file.save" {
            return Ok(OfficeEffect::Save);
        }
        let mut args = v;
        if let Some(obj) = args.as_object_mut() {
            obj.remove("command");
        }
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.dispatch_command(&command, &args)
            .map_err(|e| e.to_string())?;
        Ok(OfficeEffect::Applied)
    }

    /// Keys at the caret: typing, Enter, Backspace/Delete (joining paragraphs at the edges) and
    /// Left/Right. Up/Down/Home/End need line geometry, so the loader resolves those from the DOM.
    pub fn type_key(
        &mut self,
        key: &str,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
    ) -> Result<KeyOutcome, String> {
        let printable = is_text_key(key) && key != "Backspace" && key != "Delete";
        let known = printable
            || matches!(
                key,
                "Backspace" | "Delete" | "Enter" | "ArrowLeft" | "ArrowRight" | "Tab"
            );
        if ctrl || meta || alt || !known {
            return Ok(KeyOutcome::Ignored);
        }
        let Some((bi, off, text)) = self.caret_paragraph() else {
            return Ok(KeyOutcome::Ignored);
        };
        let in_list = self
            .edit
            .as_ref()
            .is_some_and(|e| paragraph_list(&e.session.host, bi).is_some());
        let prev_para = |s: &Self| s.paragraph_before(bi);
        let next_para = |s: &Self| s.paragraph_after(bi);
        let (kind, spec, caret): (&str, Option<serde_json::Value>, (usize, usize)) = match key {
            "ArrowLeft" => {
                let to = if off > 0 {
                    (bi, prev_boundary(&text, off))
                } else if let Some(p) = prev_para(self) {
                    (p, self.paragraph_len(p))
                } else {
                    (bi, 0)
                };
                ("", None, to)
            }
            "ArrowRight" => {
                let to = if off < text.len() {
                    (bi, next_boundary(&text, off))
                } else if let Some(n) = next_para(self) {
                    (n, 0)
                } else {
                    (bi, text.len())
                };
                ("", None, to)
            }
            // Word: Tab at the start of a list item demotes it, Shift+Tab promotes it anywhere in
            // the item; elsewhere Tab is not an editor key.
            "Tab" if in_list && (shift || off == 0) => (
                "",
                Some(serde_json::json!({
                    "command": "changeListLevel", "blockIndex": bi,
                    "delta": if shift { -1 } else { 1 },
                })),
                (bi, off),
            ),
            "Tab" => return Ok(KeyOutcome::Ignored),
            // Enter on an empty list item ends the list (one level up when nested).
            "Enter" if in_list && text.is_empty() => (
                "",
                Some(serde_json::json!({ "command": "exitListItem", "blockIndex": bi })),
                (bi, 0),
            ),
            "Enter" => (
                "ins",
                Some(serde_json::json!({
                    "command": "splitParagraph", "blockIndex": bi, "offset": off,
                })),
                (bi + 1, 0),
            ),
            // Backspace at the start of a list item removes the bullet before joining.
            "Backspace" if in_list && off == 0 => (
                "",
                Some(serde_json::json!({ "command": "removeList", "blockIndex": bi })),
                (bi, 0),
            ),
            "Backspace" if off > 0 => {
                let start = prev_boundary(&text, off);
                (
                    "del",
                    Some(serde_json::json!({
                        "command": "deleteText", "blockIndex": bi, "start": start, "end": off,
                    })),
                    (bi, start),
                )
            }
            "Backspace" => match prev_para(self) {
                Some(p) => (
                    "",
                    Some(serde_json::json!({ "command": "joinParagraphs", "blockIndex": p })),
                    (p, self.paragraph_len(p)),
                ),
                None => return Ok(KeyOutcome::Moved),
            },
            "Delete" if off < text.len() => (
                "del",
                Some(serde_json::json!({
                    "command": "deleteText", "blockIndex": bi,
                    "start": off, "end": next_boundary(&text, off),
                })),
                (bi, off),
            ),
            "Delete" => match next_para(self) {
                Some(_) => (
                    "",
                    Some(serde_json::json!({ "command": "joinParagraphs", "blockIndex": bi })),
                    (bi, off),
                ),
                None => return Ok(KeyOutcome::Moved),
            },
            _ => (
                "ins",
                Some(serde_json::json!({
                    "command": "insertText", "blockIndex": bi, "offset": off, "text": key,
                })),
                (bi, off + key.len()),
            ),
        };
        let Some(spec) = spec else {
            self.typing = None;
            self.set_caret(caret.0, caret.1);
            return Ok(KeyOutcome::Moved);
        };
        let block_id = self.block_id(bi);
        let continues = !kind.is_empty()
            && self.typing.as_ref().is_some_and(|t| {
                t.kind == kind
                    && t.block_id == block_id
                    && t.offset == off
                    && Some(t.done_len) == self.done_len()
            });
        self.apply_edit_spec(&spec.to_string())?;
        if continues {
            if let Some(edit) = self.edit.as_mut() {
                edit.session.history.merge_last_into_previous();
            }
        }
        self.set_caret(caret.0, caret.1);
        self.typing = (!kind.is_empty()).then(|| Typing {
            kind,
            block_id: self.block_id(caret.0),
            offset: caret.1,
            done_len: self.done_len().unwrap_or(0),
        });
        Ok(KeyOutcome::Edited)
    }

    fn done_len(&self) -> Option<usize> {
        self.edit.as_ref().map(|e| e.session.history.done().len())
    }

    fn block_id(&self, bi: usize) -> String {
        self.edit
            .as_ref()
            .and_then(|e| e.session.host.blocks.get(bi))
            .and_then(|b| b.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned()
    }

    fn is_paragraph(&self, bi: usize) -> bool {
        self.edit
            .as_ref()
            .and_then(|e| e.session.host.blocks.get(bi))
            .and_then(|b| b.get("type"))
            .and_then(|t| t.as_str())
            == Some("paragraph")
    }

    fn paragraph_before(&self, bi: usize) -> Option<usize> {
        (bi > 0 && self.is_paragraph(bi - 1)).then(|| bi - 1)
    }

    fn paragraph_after(&self, bi: usize) -> Option<usize> {
        self.is_paragraph(bi + 1).then_some(bi + 1)
    }

    fn paragraph_len(&self, bi: usize) -> usize {
        self.edit
            .as_ref()
            .and_then(|e| e.session.host.blocks.get(bi))
            .map(paragraph_text)
            .map(|t| t.len())
            .unwrap_or(0)
    }

    /// The caret's paragraph (block index, clamped byte offset, plain text). Re-finds the block by
    /// id after undo/redo or structure edits, and falls back to the first paragraph.
    fn caret_paragraph(&mut self) -> Option<(usize, usize, String)> {
        let edit = self.edit.as_mut()?;
        let blocks = &edit.session.host.blocks;
        let c = &edit.print.caret;
        let by_id = (!c.block_id.is_empty())
            .then(|| {
                blocks
                    .iter()
                    .position(|b| b.get("id").and_then(|v| v.as_str()) == Some(c.block_id.as_str()))
            })
            .flatten();
        let is_para = |i: usize| {
            blocks
                .get(i)
                .and_then(|b| b.get("type"))
                .and_then(|t| t.as_str())
                == Some("paragraph")
        };
        let bi = by_id
            .filter(|&i| is_para(i))
            .or_else(|| is_para(c.block_index).then_some(c.block_index))
            .or_else(|| (0..blocks.len()).find(|&i| is_para(i)))?;
        let text = paragraph_text(&blocks[bi]);
        let mut off = c.offset.min(text.len());
        while !text.is_char_boundary(off) {
            off -= 1;
        }
        Some((bi, off, text))
    }

    fn set_caret(&mut self, bi: usize, off: usize) {
        if let Some(edit) = self.edit.as_mut() {
            edit.set_caret_block(bi, off);
        }
    }

    /// View block id for host block `bi`. `refresh_view` re-opens the saved bytes,
    /// which re-numbers blocks (`p7` instead of `p6-s1`), so view lookups use
    /// `session.model.blocks` when it matches `host.blocks` in length.
    fn view_block_id(&self, bi: usize) -> String {
        let edit_len = self.edit.as_ref().map(|e| e.session.host.blocks.len());
        if edit_len == Some(self.session.model.blocks.len()) {
            if let Some(id) = self
                .session
                .model
                .blocks
                .get(bi)
                .and_then(|b| b.get("id"))
                .and_then(|v| v.as_str())
            {
                return id.to_owned();
            }
        }
        self.block_id(bi)
    }

    pub(crate) fn block_index_from_view(&self, bid: &str) -> Option<usize> {
        let edit = self.edit.as_ref()?;
        let is_para = |b: &Value| b.get("type").and_then(|t| t.as_str()) == Some("paragraph");
        if self.session.model.blocks.len() == edit.session.host.blocks.len() {
            if let Some(bi) = self
                .session
                .model
                .blocks
                .iter()
                .position(|b| b.get("id").and_then(|v| v.as_str()) == Some(bid) && is_para(b))
            {
                if edit.session.host.blocks.get(bi).is_some_and(is_para) {
                    return Some(bi);
                }
            }
        }
        edit.session
            .host
            .blocks
            .iter()
            .position(|b| b.get("id").and_then(|v| v.as_str()) == Some(bid) && is_para(b))
    }

    /// `[block id, chars before the caret, chars in the paragraph]` for the loader's caret overlay.
    pub fn caret_json(&mut self) -> Option<serde_json::Value> {
        let (bi, off, text) = self.caret_paragraph()?;
        Some(serde_json::json!([
            self.view_block_id(bi),
            text[..off].chars().count(),
            text.chars().count()
        ]))
    }

    /// Code-point length of each run in the caret's paragraph (`getSelection()` run mapping).
    pub fn caret_runs_json(&mut self) -> Option<Vec<usize>> {
        let (bi, _, _) = self.caret_paragraph()?;
        let edit = self.edit.as_ref()?;
        let block = edit.session.host.blocks.get(bi)?;
        Some(crate::docx::paragraph_run_lens(block))
    }

    /// Place the caret from a pointer hit: `shown_before` rendered chars precede the click inside
    /// the block `block_id`, whose rendered text has `shown_total` chars. Rendered text can carry
    /// a list label ahead of the model text, which the length difference accounts for.
    pub fn set_caret_from_view(
        &mut self,
        block_id: &str,
        shown_before: usize,
        shown_total: usize,
    ) -> bool {
        let Some(bi) = self.block_index_from_view(block_id) else {
            return false;
        };
        let Some(edit) = self.edit.as_ref() else {
            return false;
        };
        let text = paragraph_text(&edit.session.host.blocks[bi]);
        let n = text.chars().count();
        let chars = shown_before
            .saturating_sub(shown_total.saturating_sub(n))
            .min(n);
        let off = text
            .char_indices()
            .nth(chars)
            .map(|(i, _)| i)
            .unwrap_or(text.len());
        self.typing = None;
        self.set_caret(bi, off);
        true
    }

    /// Convert a view position `(block_id, shown_before, shown_total)` to `(block_index, byte_offset)`.
    fn view_to_block(&self, bid: &str, shown: usize, total: usize) -> Option<(usize, usize)> {
        let bi = self.block_index_from_view(bid)?;
        let edit = self.edit.as_ref()?;
        let text = paragraph_text(&edit.session.host.blocks[bi]);
        let n = text.chars().count();
        let chars = shown.saturating_sub(total.saturating_sub(n)).min(n);
        let off = text
            .char_indices()
            .nth(chars)
            .map(|(i, _)| i)
            .unwrap_or(text.len());
        Some((bi, off))
    }

    /// Delete the range between two view positions as a single undo step (#561).
    /// Each position is `(block_id, shown_before, shown_total)`. Returns the new caret JSON.
    pub fn delete_range(
        &mut self,
        start: (&str, usize, usize),
        end: (&str, usize, usize),
    ) -> Option<serde_json::Value> {
        let (bi1, off1) = self.view_to_block(start.0, start.1, start.2)?;
        let (bi2, off2) = self.view_to_block(end.0, end.1, end.2)?;
        // Normalise direction: from < to
        let (bi_from, off_from, bi_to, off_to) = if bi1 < bi2 || (bi1 == bi2 && off1 <= off2) {
            (bi1, off1, bi2, off2)
        } else {
            (bi2, off2, bi1, off1)
        };
        if bi_from == bi_to && off_from == off_to {
            return self.caret_json(); // collapsed — nothing to delete
        }
        self.typing = None;
        if bi_from == bi_to {
            // Single paragraph: one deleteText step.
            let spec = serde_json::json!({
                "command": "deleteText",
                "blockIndex": bi_from,
                "start": off_from,
                "end": off_to,
            });
            self.apply_edit_spec(&spec.to_string()).ok()?;
        } else {
            // Multi-paragraph: use a batch so the whole deletion is one undo step.
            let edit = self.edit.as_mut()?;
            edit.session
                .batch("deleteRange", |host: &mut DocxHost| {
                    // 1. Delete prefix of last paragraph [0, off_to).
                    let len_to = paragraph_text(&host.blocks[bi_to]).len();
                    let off_to_c = off_to.min(len_to);
                    if off_to_c > 0 {
                        delete_text(host, bi_to, 0, off_to_c)?;
                    }
                    // 2. Delete suffix of first paragraph [off_from, len).
                    let len_from = paragraph_text(&host.blocks[bi_from]).len();
                    let off_from_c = off_from.min(len_from);
                    if off_from_c < len_from {
                        delete_text(host, bi_from, off_from_c, len_from)?;
                    }
                    // 3. For every block between bi_from+1 and bi_to (inclusive):
                    //    clear its text, then join it into bi_from.
                    for _ in bi_from..bi_to {
                        let next = bi_from + 1;
                        let len_next = paragraph_text(&host.blocks[next]).len();
                        if len_next > 0 {
                            delete_text(host, next, 0, len_next)?;
                        }
                        join_paragraph(host, bi_from)?;
                    }
                    Ok(())
                })
                .ok()?;
            edit.set_caret_block(bi_from, off_from);
            return self.caret_json();
        }
        self.set_caret(bi_from, off_from);
        self.caret_json()
    }

    /// Delete the selected range and insert `key`, atomically as a single undo step (#561).
    /// Returns the new caret JSON, or None on failure.
    pub fn delete_range_and_type(
        &mut self,
        start: (&str, usize, usize),
        end: (&str, usize, usize),
        key: &str,
    ) -> Option<serde_json::Value> {
        let len_before = self
            .edit
            .as_ref()
            .map(|e| e.session.history.done().len())
            .unwrap_or(0);
        self.delete_range(start, end)?;
        let outcome = self.type_key(key, false, false, false, false).ok()?;
        if !matches!(outcome, KeyOutcome::Edited) {
            return self.caret_json();
        }
        let len_after = self
            .edit
            .as_ref()
            .map(|e| e.session.history.done().len())
            .unwrap_or(0);
        // Merge the type entry with the delete entry into one undo step.
        if len_after == len_before + 2 {
            if let Some(edit) = self.edit.as_mut() {
                edit.session.history.merge_last_into_previous();
            }
        }
        self.caret_json()
    }

    /// Resolve a link target spec to `(block, start, end)` byte offsets (`start == end` = caret).
    /// Specs: `caret`, `sel:bid1:s1:t1:bid2:s2:t2`, `run:bid:runIndex`.
    fn link_target(&mut self, spec: &str) -> Result<(usize, usize, usize), String> {
        if let Some(rest) = spec.strip_prefix("run:") {
            let (bid, run) = rest.rsplit_once(':').ok_or("bad run spec")?;
            let run: usize = run.parse().map_err(|_| "bad run index")?;
            let edit = self.edit.as_ref().ok_or("no edit session")?;
            let bi = edit
                .session
                .host
                .blocks
                .iter()
                .position(|b| b.get("id").and_then(|v| v.as_str()) == Some(bid))
                .ok_or("block not found")?;
            let runs = edit.session.host.blocks[bi]
                .get("runs")
                .and_then(|r| r.as_array())
                .ok_or("block has no runs")?;
            let at: usize = runs
                .iter()
                .take(run)
                .map(|r| r.get("text").and_then(|t| t.as_str()).map_or(0, str::len))
                .sum();
            return Ok((bi, at, at));
        }
        if let Some(rest) = spec.strip_prefix("sel:") {
            let p: Vec<&str> = rest.splitn(6, ':').collect();
            if p.len() < 6 {
                return Err("bad selection".into());
            }
            let n = |i: usize| {
                p[i].parse::<usize>()
                    .map_err(|_| "bad selection".to_string())
            };
            let (bi1, off1) = self
                .view_to_block(p[0], n(1)?, n(2)?)
                .ok_or("selection start not found")?;
            let (bi2, off2) = self
                .view_to_block(p[3], n(4)?, n(5)?)
                .ok_or("selection end not found")?;
            if bi1 != bi2 {
                return Err("Select text within one paragraph to make a link".into());
            }
            return Ok((bi1, off1.min(off2), off1.max(off2)));
        }
        let (bi, off, _) = self.caret_paragraph().ok_or("no caret")?;
        Ok((bi, off, off))
    }

    /// What the Insert link box needs: selected text, the link there (if any), and headings.
    pub fn link_info(&mut self, spec: &str) -> Result<Value, String> {
        let (bi, start, end) = self.link_target(spec)?;
        let edit = self.edit.as_ref().ok_or("no edit session")?;
        let host = &edit.session.host;
        let text = paragraph_text(host.blocks.get(bi).ok_or("block not found")?);
        let existing = link_at(host, bi, start);
        let selected = if start == end {
            String::new()
        } else {
            text.get(start..end).unwrap_or("").to_owned()
        };
        let headings: Vec<Value> = host
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let style = b.get("style").and_then(|s| s.as_str())?;
                let level = style
                    .strip_prefix("Heading")
                    .or_else(|| style.strip_prefix("heading"))
                    .and_then(|n| n.trim().parse::<u32>().ok())
                    .or_else(|| (style == "Title").then_some(0))?;
                let t = paragraph_text(b);
                (!t.trim().is_empty()).then(|| {
                    serde_json::json!({
                        "block": i, "text": t, "level": level,
                        "bookmarks": b.get("bookmarks").cloned().unwrap_or(Value::Null),
                    })
                })
            })
            .collect();
        Ok(serde_json::json!({
            "block": bi, "start": start, "end": end,
            "text": selected, "link": existing, "headings": headings,
        }))
    }

    /// Insert or edit a link as one undo step. `payload`: `href` or `headingBlock`, `text`, `tooltip`.
    pub fn link_set(&mut self, spec: &str, payload: &Value) -> Result<(), String> {
        let (bi, start, end) = self.link_target(spec)?;
        let want_text = payload
            .get("text")
            .and_then(|t| t.as_str())
            .map(str::to_owned);
        let mut args = serde_json::Map::new();
        for key in ["href", "headingBlock", "tooltip"] {
            if let Some(v) = payload.get(key) {
                args.insert(key.into(), v.clone());
            }
        }
        let args = Value::Object(args);
        self.typing = None;
        let edit = self.edit.as_mut().ok_or("no edit session")?;
        let (new_end, _) = edit
            .session
            .batch("setLink", |h: &mut DocxHost| {
                let existing = link_span(h, bi, start).ok();
                let (mut s, mut e) = (start, end);
                if s == e {
                    if let Some((ls, le)) = existing {
                        (s, e) = (ls, le);
                    }
                }
                let current = paragraph_text(&h.blocks[bi]);
                let current_sel = current.get(s..e).unwrap_or("").to_owned();
                if let Some(t) = want_text.as_deref().filter(|t| !t.is_empty()) {
                    if t != current_sel {
                        if s < e {
                            delete_text(h, bi, s, e)?;
                        }
                        insert_text(h, bi, s, t)?;
                        e = s + t.len();
                    }
                }
                if s == e {
                    return Err(nitro_xml::opc::edit::EditError::Other {
                        message: "Enter the text to display".into(),
                    });
                }
                let link_value = link::link_from_args(h, &args)?;
                set_link(h, bi, s, e, Some(link_value))?;
                Ok(e)
            })
            .map_err(|e| e.to_string())?;
        edit.set_caret_block(bi, new_end);
        Ok(())
    }

    /// Remove the link under the caret / selection / run as one undo step.
    pub fn link_remove(&mut self, spec: &str) -> Result<(), String> {
        let (bi, start, end) = self.link_target(spec)?;
        self.typing = None;
        let edit = self.edit.as_mut().ok_or("no edit session")?;
        edit.session
            .batch("removeLink", |h: &mut DocxHost| {
                set_link(h, bi, start, end, None)
            })
            .map_err(|e| e.to_string())?;
        edit.set_caret_block(bi, end.max(start));
        Ok(())
    }

    /// Re-layout the painted document from the bytes a save would produce.
    pub fn refresh_view(&mut self, original: &[u8]) -> Result<(), String> {
        let bytes = self.save_bytes(original)?;
        let active = self.active;
        let zoom = self.zoom;
        let edit = self.edit.take();
        let typing = self.typing.take();
        let clip = self.text_clip.clone();
        let opened = Self::open(&bytes);
        let mut next = match opened {
            Ok(state) => state,
            Err(e) => {
                self.edit = edit;
                self.typing = typing;
                return Err(e);
            }
        };
        // process_frame calls flush_pending_body with handle.bytes (the original pre-edit
        // bytes), which would overwrite the edited view session.  Complete the body now
        // using the edited bytes so the deferred load never fires with wrong bytes.
        // flush_pending_body is a no-op when body_truncated is already false.
        let _ = next.flush_pending_body(&bytes);
        next.edit = edit;
        next.typing = typing;
        next.text_clip = clip;
        next.zoom = zoom;
        let n = next.page_count();
        if n > 0 {
            next.active = active.min(n - 1);
        }
        *self = next;
        Ok(())
    }

    pub fn ribbon_html(&self) -> String {
        let Some(edit) = &self.edit else {
            return String::new();
        };
        command_ribbon(
            "Document",
            &[
                RibbonItem {
                    id: "file.save",
                    label: "Save",
                    enabled: true,
                },
                RibbonItem {
                    id: "edit.undo",
                    label: "Undo",
                    enabled: edit.session.can_undo(),
                },
                RibbonItem {
                    id: "edit.redo",
                    label: "Redo",
                    enabled: edit.session.can_redo(),
                },
                RibbonItem {
                    id: "home.cut",
                    label: "Cut",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.copy",
                    label: "Copy",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.paste",
                    label: "Paste",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.bold",
                    label: "Bold",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.italic",
                    label: "Italic",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.underline",
                    label: "Underline",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.double-underline",
                    label: "Double Underline",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.caps",
                    label: "All Caps",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.small-caps",
                    label: "Small Caps",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.double-strike",
                    label: "Double Strikethrough",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.hidden",
                    label: "Hidden",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.expand-spacing",
                    label: "Expand",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.condense-spacing",
                    label: "Condense",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.scale-up",
                    label: "Scale Up",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.scale-down",
                    label: "Scale Down",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.strikethrough",
                    label: "Strikethrough",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.highlight",
                    label: "Highlight",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.subscript",
                    label: "Subscript",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.superscript",
                    label: "Superscript",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.font-name",
                    label: "Font",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.indent",
                    label: "Increase Indent",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.outdent",
                    label: "Decrease Indent",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.indent-right",
                    label: "Increase Right Indent",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.outdent-right",
                    label: "Decrease Right Indent",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.line-spacing",
                    label: "Line Spacing",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.shading",
                    label: "Shade",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.border-bottom",
                    label: "Bottom Border",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.border-top",
                    label: "Top Border",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.border-left",
                    label: "Left Border",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.border-right",
                    label: "Right Border",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.border-double",
                    label: "Double Border",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.border-dash",
                    label: "Dashed Border",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.border-dot",
                    label: "Dotted Border",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.landscape",
                    label: "Landscape",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.narrow-margins",
                    label: "Narrow Margins",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.moderate-margins",
                    label: "Moderate Margins",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.wide-margins",
                    label: "Wide Margins",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.page-a4",
                    label: "A4",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.page-legal",
                    label: "Legal",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.page-break-before",
                    label: "Page Break Before",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.space-before",
                    label: "Space Before",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.space-after",
                    label: "Space After",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.hanging-indent",
                    label: "Hanging",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.first-line",
                    label: "First Line",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.bullets",
                    label: "Bullets",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.align-left",
                    label: "Align Left",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.align-center",
                    label: "Center",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.align-right",
                    label: "Align Right",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.align-justify",
                    label: "Justify",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.numbering",
                    label: "Numbering",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.style-normal",
                    label: "Normal",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.style-title",
                    label: "Title",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.style-heading-1",
                    label: "Heading 1",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.style-heading-2",
                    label: "Heading 2",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.style-heading-3",
                    label: "Heading 3",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.font-size",
                    label: "Font Size",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.grow-font",
                    label: "Grow Font",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.shrink-font",
                    label: "Shrink Font",
                    enabled: true,
                },
                RibbonItem {
                    id: "home.font-color",
                    label: "Font Color",
                    enabled: true,
                },
                RibbonItem {
                    id: "table.insert-row",
                    label: "Insert Row",
                    enabled: true,
                },
                RibbonItem {
                    id: "table.delete-row",
                    label: "Delete Row",
                    enabled: true,
                },
                RibbonItem {
                    id: "table.insert-column",
                    label: "Insert Column",
                    enabled: true,
                },
                RibbonItem {
                    id: "table.delete-column",
                    label: "Delete Column",
                    enabled: true,
                },
                RibbonItem {
                    id: "table.cell-text",
                    label: "Cell Text",
                    enabled: true,
                },
                RibbonItem {
                    id: "insert.table",
                    label: "Table",
                    enabled: true,
                },
                RibbonItem {
                    id: "insert.picture",
                    label: "Picture",
                    enabled: true,
                },
                RibbonItem {
                    id: "insert.page-break",
                    label: "Page Break",
                    enabled: true,
                },
                RibbonItem {
                    id: "insert.link",
                    label: "Link",
                    enabled: true,
                },
                RibbonItem {
                    id: "table.delete",
                    label: "Delete Table",
                    enabled: true,
                },
            ],
        )
    }
}

/// Chrome and shortcut ids (`home.bold`) share the xlsx table. The docx editor
/// registers the short form (`bold`).
fn canonical_command(id: &str) -> &str {
    match id {
        "home.cut" => "cut",
        "home.copy" => "copy",
        "home.paste" => "paste",
        "home.bold" => "bold",
        "home.italic" => "italic",
        "home.underline" => "underline",
        "home.double-underline" => "double-underline",
        "home.caps" => "caps",
        "home.small-caps" => "small-caps",
        "home.double-strike" => "double-strike",
        "home.hidden" => "hidden",
        "home.expand-spacing" => "expand-spacing",
        "home.condense-spacing" => "condense-spacing",
        "home.scale-up" => "scale-up",
        "home.scale-down" => "scale-down",
        "home.strikethrough" => "strike",
        "home.highlight" => "highlight",
        "home.indent" => "indent",
        "home.outdent" => "outdent",
        "home.indent-right" => "indent-right",
        "home.outdent-right" => "outdent-right",
        "home.line-spacing" => "line-spacing",
        "home.line-spacing-single" => "line-spacing-single",
        "home.line-spacing-1-5" => "line-spacing-1-5",
        "home.line-spacing-double" => "line-spacing-double",
        "home.shading" => "shading",
        "home.border-bottom" => "border-bottom",
        "home.border-top" => "border-top",
        "home.border-left" => "border-left",
        "home.border-right" => "border-right",
        "home.border-double" => "border-double",
        "home.border-dash" => "border-dash",
        "home.border-dot" => "border-dot",
        "home.landscape" => "landscape",
        "home.narrow-margins" => "narrow-margins",
        "home.moderate-margins" => "moderate-margins",
        "home.wide-margins" => "wide-margins",
        "home.page-a4" => "page-a4",
        "home.page-legal" => "page-legal",
        "home.page-break-before" => "page-break-before",
        "home.space-before" => "space-before",
        "home.space-after" => "space-after",
        "home.hanging-indent" => "hanging-indent",
        "home.first-line" => "first-line",
        "home.subscript" => "subscript",
        "home.superscript" => "superscript",
        "home.font-name" => "font-name",
        "home.bullets" => "bullets",
        "home.align-left" => "align-left",
        "home.align-center" => "align-center",
        "home.align-right" => "align-right",
        "home.align-justify" => "align-justify",
        "home.numbering" => "numbering",
        "home.style-normal" => "style-normal",
        "home.style-title" => "style-title",
        "home.style-heading-1" => "style-heading-1",
        "home.style-heading-2" => "style-heading-2",
        "home.style-heading-3" => "style-heading-3",
        "insert.page-break" => "insert.page-break",
        "home.font-size" => "font-size",
        "home.grow-font" => "grow-font",
        "home.shrink-font" => "shrink-font",
        "home.font-color" => "font-color",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn doc_state() -> DocxState {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/docx/pages_10.docx");
        let bytes = std::fs::read(&path).expect("pages_10.docx fixture");
        let mut state = DocxState::open(&bytes).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        // Caret mid-paragraph: the first paragraph is "Page 1 seed=4".
        state.set_caret(0, 7);
        state
    }

    fn type_keys(state: &mut DocxState, keys: &[&str]) {
        for k in keys {
            assert_eq!(
                state
                    .type_key(k, false, false, false, false)
                    .expect("type_key"),
                KeyOutcome::Edited,
                "key {k} should edit"
            );
        }
    }

    fn done_len(state: &DocxState) -> usize {
        state
            .edit
            .as_ref()
            .expect("edit")
            .session
            .history
            .done()
            .len()
    }

    fn para_texts(state: &DocxState) -> Vec<String> {
        state
            .edit
            .as_ref()
            .expect("edit")
            .session
            .host
            .blocks
            .iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("paragraph"))
            .map(paragraph_text)
            .collect()
    }

    fn can_undo(state: &DocxState) -> bool {
        state.edit.as_ref().expect("edit").session.can_undo()
    }

    #[test]
    fn catches_paste_across_enter_splitting_undo_into_three_steps() {
        // Catches: pasting `hello\nworld` into a docx recording 3 undo steps (insert
        // "hello", splitParagraph, insert "world") instead of one, so one Ctrl+Z
        // removes only "world" (#714).
        let mut state = doc_state();
        let before = para_texts(&state);
        type_keys(
            &mut state,
            &["h", "e", "l", "l", "o", "Enter", "w", "o", "r", "l", "d"],
        );
        assert_eq!(done_len(&state), 1);
        let after = para_texts(&state);
        assert_eq!(after[0], "Page 1 hello");
        assert_eq!(after[1], "worldseed=4");
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(para_texts(&state), before);
        assert!(!can_undo(&state));
    }

    #[test]
    fn catches_paste_with_two_breaks_splitting_undo() {
        // Catches: pasting `a\nb\nc` (two paragraph breaks) recording 5 undo steps
        // instead of one, so one Ctrl+Z removes only "c" (#714).
        let mut state = doc_state();
        let before = para_texts(&state);
        type_keys(&mut state, &["a", "Enter", "b", "Enter", "c"]);
        assert_eq!(done_len(&state), 1);
        let pasted = para_texts(&state);
        assert_eq!(&pasted[..3], ["Page 1 a", "b", "cseed=4"]);
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(para_texts(&state), before);
        assert!(!can_undo(&state));
        state.dispatch_chrome("edit.redo").expect("redo");
        assert_eq!(&para_texts(&state)[..3], ["Page 1 a", "b", "cseed=4"]);
        assert_eq!(done_len(&state), 1);
    }

    #[test]
    fn catches_lone_enter_undoing_as_more_than_one_step() {
        // Catches: a single Enter keypress recording anything other than one undo
        // step, and Enter at a paragraph boundary splitting the typing run (#714).
        let mut state = doc_state();
        let before = para_texts(&state);
        type_keys(&mut state, &["Enter"]);
        assert_eq!(done_len(&state), 1);
        assert_eq!(para_texts(&state)[0], "Page 1 ");
        assert_eq!(para_texts(&state)[1], "seed=4");
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(para_texts(&state), before);
        assert!(!can_undo(&state));

        // Enter at the start of the paragraph: still one step, undo restores.
        state.set_caret(0, 0);
        type_keys(&mut state, &["Enter"]);
        assert_eq!(done_len(&state), 1);
        assert_eq!(para_texts(&state)[0], "");
        assert_eq!(para_texts(&state)[1], "Page 1 seed=4");
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(para_texts(&state), before);
        assert!(!can_undo(&state));
    }
}
