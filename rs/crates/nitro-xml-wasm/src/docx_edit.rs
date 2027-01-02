// SPDX-License-Identifier: MIT
//! Wasm glue for the docx editor session: open, chrome commands, headless edits, save.

use nitro_xml_docx::edit::host::{cell_paragraph, find_cell_paragraph, CellPath, DocxHost};
use nitro_xml_docx::edit::{delete_range::delete_range, paragraph_list};
use nitro_xml_docx::{is_run_hidden_for_review, save_docx, DocxEditor};
use serde_json::Value;

use crate::docx::DocxState;
use crate::office_edit::{command_ribbon, esc, is_text_key, OfficeEffect, RibbonItem};
use crate::word_nav::VisibleText;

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

/// An edit error as text. A refusal keeps its leading `code: ` (`table_merge_ambiguous: ...`) so
/// the wasm layer can hand the code to the loader instead of a generic `edit_failed`.
pub(crate) fn edit_err(e: nitro_xml::opc::edit::EditError) -> String {
    match e {
        nitro_xml::opc::edit::EditError::Rollback {
            cause,
            code: Some(_),
            ..
        } => cause,
        e => e.to_string(),
    }
}

pub(crate) fn paragraph_text(block: &Value) -> String {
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

/// A view position: `(block id, rendered chars before it, rendered chars in the block)`.
type ViewPos<'a> = (&'a str, usize, usize);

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
        let mut host = host;
        host.guard_redlines = true;
        // A file saved with Track Changes on opens with it on (#1073).
        if host.base_track_revisions {
            host.tracking = Some(nitro_xml_docx::edit::host::Tracking {
                author: if self.review_author.is_empty() {
                    "Author".to_owned()
                } else {
                    self.review_author.clone()
                },
                date: crate::docx_review::now_iso(),
            });
        }
        let mut edit = DocxEditor::from_host(host);
        edit.set_read_only(false);
        self.edit = Some(edit);
        self.session.retain_layout_input();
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
        if let Some(r) = self.marks_command(id) {
            return r;
        }
        if id == "home.select-all" {
            // The page selects, over its painted lines, before a command comes here (lazy/docx-caret.js).
            return Err(
                "select_all_unavailable: Select All needs the page of an open document".into(),
            );
        }
        if let Some(r) = self.story_command(id) {
            return r;
        }
        self.typing = None;
        self.stamp_track_date();
        if let Some(r) = self.dispatch_review(id) {
            return r;
        }
        if let Some(r) = self.ribbon_command(id) {
            return r;
        }
        if let Some(arg) = id.strip_prefix("insert.equation=") {
            return self.equation_command("insertEquation", arg);
        }
        if let Some(arg) = id.strip_prefix("equation.edit=") {
            return self.equation_command("editEquation", arg);
        }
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
        if matches!(id, "edit.undo" | "edit.redo") {
            self.story_stepped = self.story.is_some() && self.story_step(id == "edit.redo");
            return self.step_history(id);
        }
        edit.dispatch_command(id, &Value::Null).map_err(edit_err)?;
        Ok(OfficeEffect::Applied)
    }

    /// Undo or redo. A caret whose paragraph the step takes away (the last line of a paste) goes to where the step
    /// began, as in Word: the nearest paragraph above that stays, right behind the text both versions share.
    fn step_history(&mut self, id: &str) -> Result<OfficeEffect, String> {
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        let id_of = |b: &Value| b.get("id").and_then(Value::as_str).map(str::to_owned);
        let caret = edit.print.caret.clone();
        let above: Vec<(String, String)> = edit
            .session
            .host
            .blocks
            .iter()
            .take(caret.block_index.saturating_add(1))
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("paragraph"))
            .filter_map(|b| Some((id_of(b)?, paragraph_text(b))))
            .collect();
        edit.dispatch_command(id, &Value::Null).map_err(edit_err)?;
        if above.last().is_none_or(|(id, _)| *id != caret.block_id) {
            return Ok(OfficeEffect::Applied); // in a table cell, or not placed yet
        }
        let blocks = &edit.session.host.blocks;
        let kept: std::collections::HashMap<&str, usize> = blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| Some((b.get("id")?.as_str()?, i)))
            .collect();
        if kept.contains_key(caret.block_id.as_str()) {
            return Ok(OfficeEffect::Applied);
        }
        let place = above.iter().rev().find_map(|(id, was)| {
            let at = *kept.get(id.as_str())?;
            let shared = was
                .chars()
                .zip(paragraph_text(&blocks[at]).chars())
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a.len_utf8())
                .sum::<usize>();
            Some((at, shared))
        });
        if let Some((at, shared)) = place {
            edit.set_caret_block(at, shared);
        }
        Ok(OfficeEffect::Applied)
    }

    /// Insert > Equation (#1441): `insert.equation=` puts an equation at the caret, `equation.edit=` changes the one
    /// beside it. The argument is linear text, or JSON `{linear}` / `{builtin}`.
    fn equation_command(&mut self, command: &str, arg: &str) -> Result<OfficeEffect, String> {
        let (bi, off, _) = self
            .caret_paragraph()
            .ok_or_else(|| "equation_not_selected: no caret".to_string())?;
        let mut spec = match serde_json::from_str::<Value>(arg) {
            Ok(Value::Object(o)) => Value::Object(o),
            _ => serde_json::json!({ "linear": arg }),
        };
        spec["command"] = serde_json::json!(command);
        spec["blockIndex"] = serde_json::json!(bi);
        spec["offset"] = serde_json::json!(off);
        self.apply_edit_spec(&spec.to_string())
    }

    /// The equation beside the caret (`{linear, display}`, or `null`) and the gallery's equations, for the Equation
    /// dialog.
    pub fn equation_json(&mut self) -> Value {
        if let Some(story) = self.story_mut() {
            return story.equation_json();
        }
        let selected = self.caret_paragraph().and_then(|(bi, off, _)| {
            let host = &self.edit.as_ref()?.session.host;
            nitro_xml_docx::edit::equation::equation_at(host, bi, off)
        });
        let builtin: Vec<Value> = nitro_xml_render::math::BUILT_IN
            .iter()
            .map(|(name, linear)| serde_json::json!({ "name": name, "linear": linear }))
            .collect();
        serde_json::json!({
            "schema": 1,
            "selected": selected.map(|(_, linear, display)| serde_json::json!({ "linear": linear, "display": display })),
            "builtin": builtin,
        })
    }

    /// The paragraph where a deleted table was (the one after it, else before it).
    pub(crate) fn beside_table(&self, block: usize) -> Option<(usize, usize)> {
        let n = self.edit.as_ref()?.session.host.blocks.len();
        (block < n && self.is_paragraph(block))
            .then_some((block, 0))
            .or_else(|| {
                let p = block.checked_sub(1)?;
                self.is_paragraph(p).then(|| (p, self.paragraph_len(p)))
            })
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
        if spec.contains("insert.picture") {
            if let Some(story) = self.story_mut() {
                return story.apply_raw_edit(spec);
            }
        }
        self.typing = None;
        if let Some(done) = self.insert_spec(spec) {
            return done;
        }
        self.apply_edit_spec(spec)
    }

    /// [`Self::apply_raw_edit`] and the view refresh after it, as one step. When the edited
    /// document cannot be written (a paragraph holding content the writer does not model, such
    /// as a hyperlink), the edit is taken back whole and refused, so later edits on the handle
    /// work as on a fresh one (#1343).
    pub fn apply_raw_edit_and_refresh(
        &mut self,
        spec: &str,
        original: &[u8],
    ) -> Result<OfficeEffect, String> {
        let before = self.history_position();
        let effect = self.apply_raw_edit(spec)?;
        if matches!(effect, OfficeEffect::Save) {
            return Ok(effect);
        }
        if let Err(err) = self.refresh_view(original) {
            if self.history_position() != before {
                self.take_back_last_step();
                // The view was never replaced by the failed refresh; this only re-syncs it.
                let _ = self.refresh_view(original);
            }
            return Err(err);
        }
        Ok(effect)
    }

    fn history_position(&self) -> Option<u64> {
        self.edit.as_ref().map(|e| e.session.history.position())
    }

    /// Undo the newest step and forget it, so Redo cannot bring the refused edit back.
    pub(crate) fn take_back_last_step(&mut self) {
        if let Some(edit) = self.edit.as_mut() {
            if edit.session.undo().is_ok_and(|label| label.is_some()) {
                edit.session.history.drop_last_undone();
            }
        }
    }

    fn apply_edit_spec(&mut self, spec: &str) -> Result<OfficeEffect, String> {
        self.stamp_track_date();
        let (command, args) = crate::edit_spec::parse_edit_spec(spec)?;
        let command = canonical_command(&command).to_owned();
        if command == "file.save" {
            return Ok(OfficeEffect::Save);
        }
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.dispatch_command(&command, &args).map_err(edit_err)?;
        Ok(OfficeEffect::Applied)
    }

    /// Keys at the caret: typing, Enter, Backspace/Delete (joining paragraphs at the edges) and
    /// Left/Right. Up/Down/Home/End need line geometry, so the loader resolves those from the DOM.
    pub(crate) fn type_plain_key(
        &mut self,
        key: &str,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
    ) -> Result<KeyOutcome, String> {
        if let Some(story) = self.story_mut() {
            return story.type_plain_key(key, ctrl, meta, alt, shift);
        }
        self.stamp_track_date();
        let printable = is_text_key(key) && key != "Backspace" && key != "Delete";
        // Word: Ctrl+Left/Right move by word, Ctrl+Up/Down by paragraph (the handle maps Option on
        // macOS to Ctrl). Shift only extends the selection, which the loader tracks.
        let word_nav = ctrl
            && !meta
            && !alt
            && matches!(key, "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown");
        let known = printable
            || matches!(
                key,
                "Backspace" | "Delete" | "Enter" | "ArrowLeft" | "ArrowRight" | "Tab"
            );
        if !word_nav && (ctrl || meta || alt || !known) {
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
        if key == "Tab" && !(in_list && (shift || off == 0)) {
            let cell = self
                .edit
                .as_ref()
                .and_then(|e| e.session.host.cell_path(bi));
            if let Some(path) = cell {
                return self.tab_in_table(path, shift);
            }
        }
        let (kind, spec, caret): (&str, Option<serde_json::Value>, (usize, usize)) = match key {
            _ if word_nav => ("", None, self.word_nav_target(bi, off, key)),
            "ArrowLeft" => {
                let to = if off > 0 {
                    (bi, prev_boundary(&text, off))
                } else {
                    self.arrow_across(bi, false).unwrap_or((bi, 0))
                };
                ("", None, to)
            }
            "ArrowRight" => {
                let to = if off < text.len() {
                    (bi, next_boundary(&text, off))
                } else {
                    self.arrow_across(bi, true).unwrap_or((bi, text.len()))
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
            // Headers are lined up with tabs. In the text the key goes to the next control.
            "Tab" if !shift && !self.id_prefix.is_empty() => (
                "ins",
                Some(serde_json::json!({
                    "command": "insertText", "blockIndex": bi, "offset": off, "text": "\t",
                })),
                (bi, off + 1),
            ),
            "Tab" => return Ok(KeyOutcome::Ignored),
            // Word: a new line of the same paragraph, with no number of its own in a list.
            "Enter" if shift => (
                "ins",
                Some(serde_json::json!({
                    "command": "insertText", "blockIndex": bi, "offset": off, "text": "\n",
                })),
                (bi, off + 1),
            ),
            // Enter on an empty list item ends the list (one level up when nested).
            "Enter" if in_list && text.is_empty() => (
                "",
                Some(serde_json::json!({ "command": "exitListItem", "blockIndex": bi })),
                (bi, 0),
            ),
            "Enter" => (
                "ins",
                Some(serde_json::json!({
                    "command": "splitParagraph", "blockIndex": bi, "offset": off, "enter": true,
                })),
                (bi + 1, 0),
            ),
            // Backspace at the start of a list item removes the bullet before joining.
            "Backspace" if in_list && off == 0 => (
                "",
                Some(serde_json::json!({ "command": "removeList", "blockIndex": bi })),
                (bi, 0),
            ),
            // Tracked: Backspace over text that is already struck just steps over it.
            "Backspace"
                if off > 0 && self.tracking_on() && self.struck_span(bi, off, true).is_some() =>
            {
                let (start, _) = self.struck_span(bi, off, true).unwrap_or((off, off));
                ("", None, (bi, start))
            }
            "Delete"
                if off < text.len()
                    && self.tracking_on()
                    && self.struck_span(bi, off, false).is_some() =>
            {
                let (_, end) = self.struck_span(bi, off, false).unwrap_or((off, off));
                ("", None, (bi, end))
            }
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
                // Tracked: the text stays (struck through), so the caret steps over it.
                (
                    bi,
                    if self.tracking_on() {
                        next_boundary(&text, off)
                    } else {
                        off
                    },
                ),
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
        let held = self
            .edit
            .as_mut()
            .filter(|_| kind == "ins")
            .map(|e| e.take_held())
            .unwrap_or_default();
        self.apply_edit_spec(&spec.to_string())?;
        if let Some(edit) = self
            .edit
            .as_mut()
            .filter(|_| !held.is_empty() && key != "Enter")
        {
            // A format chosen with nothing selected goes on the text typed there, in the same undo step.
            edit.session
                .batch("typing", |host: &mut DocxHost| {
                    nitro_xml_docx::edit::home::format_typed(host, bi, off, off + key.len(), &held)
                })
                .map_err(edit_err)?;
            edit.session.history.merge_last_into_previous();
        }
        if continues {
            if let Some(edit) = self.edit.as_mut() {
                edit.session.history.merge_last_into_previous();
            }
        }
        self.set_caret(caret.0, caret.1);
        if key == "Enter" {
            if let Some(edit) = self.edit.as_mut() {
                edit.hold_formats(held);
            }
        }
        self.typing = (!kind.is_empty()).then(|| Typing {
            kind,
            block_id: self.block_id(caret.0),
            offset: caret.1,
            done_len: self.done_len().unwrap_or(0),
        });
        Ok(KeyOutcome::Edited)
    }

    /// The last thing that happened was typing that ended at `off` in paragraph `bi`.
    pub(crate) fn just_typed(&self, bi: usize, off: usize) -> bool {
        self.typing.as_ref().is_some_and(|t| {
            t.kind == "ins"
                && t.offset == off
                && t.block_id == self.block_id(bi)
                && Some(t.done_len) == self.done_len()
        })
    }

    fn done_len(&self) -> Option<usize> {
        self.edit.as_ref().map(|e| e.session.history.done().len())
    }

    fn block_id(&self, bi: usize) -> String {
        self.edit
            .as_ref()
            .and_then(|e| e.session.host.block_at(bi))
            .and_then(|b| b.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned()
    }

    fn is_paragraph(&self, bi: usize) -> bool {
        self.edit
            .as_ref()
            .and_then(|e| e.session.host.block_at(bi))
            .and_then(|b| b.get("type"))
            .and_then(|t| t.as_str())
            == Some("paragraph")
    }

    /// The paragraph before `bi` in the same story: the one above a top-level paragraph, the
    /// previous paragraph of the same table cell. Never crosses a cell edge (Word's Backspace at
    /// the start of a cell does nothing).
    fn paragraph_before(&self, bi: usize) -> Option<usize> {
        let host = &self.edit.as_ref()?.session.host;
        if let Some(path) = host.cell_path(bi) {
            let prev = path.para.checked_sub(1)?;
            return host.cell_index(CellPath { para: prev, ..path });
        }
        (bi > 0 && self.is_paragraph(bi - 1)).then(|| bi - 1)
    }

    fn paragraph_after(&self, bi: usize) -> Option<usize> {
        let host = &self.edit.as_ref()?.session.host;
        if let Some(path) = host.cell_path(bi) {
            return host.cell_index(CellPath {
                para: path.para + 1,
                ..path
            });
        }
        self.is_paragraph(bi + 1).then_some(bi + 1)
    }

    /// The paragraph's text without what the review display hides, for the word walk.
    fn visible_paragraph(&self, bi: usize) -> Option<VisibleText> {
        let block = self.edit.as_ref()?.session.host.block_at(bi)?;
        let mode = self.session.review_mode;
        let runs = block.get("runs")?.as_array()?;
        Some(VisibleText::new(runs.iter().filter_map(|run| {
            let text = run.get("text").and_then(|t| t.as_str())?;
            Some((text, is_run_hidden_for_review(run, mode)))
        })))
    }

    /// Where Ctrl+Left / Right (word) and Ctrl+Up / Down (paragraph) take the caret from `off` in
    /// paragraph `bi`, crossing paragraph and table cell edges as Word does.
    fn word_nav_target(&self, bi: usize, off: usize, key: &str) -> (usize, usize) {
        let len = self.paragraph_len(bi);
        let start_of = |p: usize| (p, 0);
        match key {
            "ArrowRight" => {
                let within = self
                    .visible_paragraph(bi)
                    .and_then(|v| v.right(off))
                    .filter(|&to| to > off);
                match within {
                    Some(to) => (bi, to),
                    None if off < len => (bi, len),
                    None => self
                        .arrow_across(bi, true)
                        .map_or((bi, len), |(p, _)| start_of(p)),
                }
            }
            "ArrowLeft" => {
                let within = self.visible_paragraph(bi).and_then(|v| v.left(off));
                match within {
                    Some(to) => (bi, to),
                    None if off > 0 => (bi, 0),
                    None => self.arrow_across(bi, false).map_or((bi, 0), |(p, _)| {
                        let last = self.visible_paragraph(p).map_or(0, |v| v.last_start());
                        (p, last)
                    }),
                }
            }
            "ArrowUp" if off > 0 => start_of(bi),
            "ArrowUp" => self
                .arrow_across(bi, false)
                .map_or(start_of(bi), |(p, _)| start_of(p)),
            _ => self
                .arrow_across(bi, true)
                .map_or((bi, len), |(p, _)| start_of(p)),
        }
    }

    /// The cell after (`forward`) or before this one in reading order (row by row), if any.
    fn neighbor_cell(&self, path: CellPath, forward: bool) -> Option<CellPath> {
        let rows = self
            .edit
            .as_ref()?
            .session
            .host
            .blocks
            .get(path.block)?
            .get("rows")?
            .as_array()?;
        let width = |r: usize| rows.get(r).and_then(|c| c.as_array()).map_or(0, Vec::len);
        let (row, col) = if forward {
            if path.col + 1 < width(path.row) {
                (path.row, path.col + 1)
            } else if path.row + 1 < rows.len() && width(path.row + 1) > 0 {
                (path.row + 1, 0)
            } else {
                return None;
            }
        } else if path.col > 0 {
            (path.row, path.col - 1)
        } else if path.row > 0 && width(path.row - 1) > 0 {
            (path.row - 1, width(path.row - 1) - 1)
        } else {
            return None;
        };
        Some(CellPath {
            block: path.block,
            row,
            col,
            para: 0,
        })
    }

    /// Virtual indices of the first and last paragraph of the cell at `path`.
    fn cell_ends(&self, path: CellPath) -> Option<(usize, usize)> {
        let host = &self.edit.as_ref()?.session.host;
        let n = host
            .blocks
            .get(path.block)?
            .get("rows")?
            .get(path.row)?
            .get(path.col)?
            .get("paragraphs")?
            .as_array()?
            .len();
        let first = host.cell_index(CellPath { para: 0, ..path })?;
        let last = host.cell_index(CellPath {
            para: n.checked_sub(1)?,
            ..path
        })?;
        Some((first, last))
    }

    /// Where Left (`forward == false`) / Right goes from the edge of paragraph `bi`: across a cell
    /// edge into the neighbouring cell, out of the table at its ends, and into a table from the
    /// paragraph next to it. `None` when there is nowhere to go.
    fn arrow_across(&self, bi: usize, forward: bool) -> Option<(usize, usize)> {
        let host = &self.edit.as_ref()?.session.host;
        let start_of = |i: usize| (i, 0);
        let end_of = |i: usize| (i, self.paragraph_len(i));
        let next = if forward {
            self.paragraph_after(bi)
        } else {
            self.paragraph_before(bi)
        };
        if let Some(n) = next {
            return Some(if forward { start_of(n) } else { end_of(n) });
        }
        // The table (block) the caret leaves, or the one beside a top-level paragraph.
        let (table, from_cell) = match host.cell_path(bi) {
            Some(p) => (p.block, Some(p)),
            None => (if forward { bi + 1 } else { bi.checked_sub(1)? }, None),
        };
        let is_table = |i: usize| {
            host.blocks
                .get(i)
                .and_then(|b| b.get("type"))
                .and_then(|t| t.as_str())
                == Some("table")
        };
        match from_cell {
            Some(p) => {
                if let Some(cell) = self.neighbor_cell(p, forward) {
                    let (first, last) = self.cell_ends(cell)?;
                    return Some(if forward {
                        start_of(first)
                    } else {
                        end_of(last)
                    });
                }
                // Out of the table into the paragraph beside it.
                let beside = if forward {
                    table + 1
                } else {
                    table.checked_sub(1)?
                };
                self.is_paragraph(beside).then(|| {
                    if forward {
                        start_of(beside)
                    } else {
                        end_of(beside)
                    }
                })
            }
            None if is_table(table) => {
                let rows = host.blocks[table].get("rows")?.as_array()?;
                let (row, col) = if forward {
                    (0, 0)
                } else {
                    let r = rows.len().checked_sub(1)?;
                    (r, rows[r].as_array()?.len().checked_sub(1)?)
                };
                let (first, last) = self.cell_ends(CellPath {
                    block: table,
                    row,
                    col,
                    para: 0,
                })?;
                Some(if forward {
                    start_of(first)
                } else {
                    end_of(last)
                })
            }
            None => None,
        }
    }

    /// Word's Tab / Shift+Tab in a table: the next / previous cell with its content selected; Tab
    /// in the last cell adds a row. Shift+Tab in the first cell stays put.
    fn tab_in_table(&mut self, path: CellPath, shift: bool) -> Result<KeyOutcome, String> {
        self.typing = None;
        let target = match self.neighbor_cell(path, !shift) {
            Some(t) => t,
            None if shift => return Ok(KeyOutcome::Moved),
            None => {
                let spec = serde_json::json!({
                    "command": "tableInsertRow",
                    "blockIndex": path.block,
                    "row": path.row,
                    "below": true,
                });
                self.apply_edit_spec(&spec.to_string())?;
                let cell = CellPath {
                    row: path.row + 1,
                    col: 0,
                    para: 0,
                    ..path
                };
                self.select_cell(cell)?;
                return Ok(KeyOutcome::Edited);
            }
        };
        self.select_cell(target)?;
        Ok(KeyOutcome::Moved)
    }

    /// Select all of a cell's content: the caret goes to its end, `key_anchor` to its start.
    fn select_cell(&mut self, cell: CellPath) -> Result<(), String> {
        let (first, last) = self
            .cell_ends(cell)
            .ok_or_else(|| "table_cell_not_found: no such table cell".to_string())?;
        let end = self.paragraph_len(last);
        let first_len = self.paragraph_len(first);
        let collapsed = first == last && first_len == 0;
        self.set_caret(last, end);
        self.key_anchor = if collapsed {
            None
        } else {
            let id = self.view_block_id(first);
            let chars = self
                .edit
                .as_ref()
                .and_then(|e| e.session.host.block_at(first))
                .map(|b| paragraph_text(b).chars().count())
                .ok_or_else(|| {
                    "table_cell_not_found: selection start paragraph is gone".to_string()
                })?;
            Some(serde_json::json!([id, 0, chars]))
        };
        Ok(())
    }

    fn paragraph_len(&self, bi: usize) -> usize {
        self.edit
            .as_ref()
            .and_then(|e| e.session.host.block_at(bi))
            .map(paragraph_text)
            .map(|t| t.len())
            .unwrap_or(0)
    }

    /// The caret's paragraph (block index, clamped byte offset, plain text). Re-finds the block by
    /// id after undo/redo or structure edits, and falls back to the first paragraph.
    pub(crate) fn caret_paragraph(&mut self) -> Option<(usize, usize, String)> {
        let edit = self.edit.as_mut()?;
        let host = &edit.session.host;
        let c = &edit.print.caret;
        let by_id = (!c.block_id.is_empty())
            .then(|| {
                host.blocks
                    .iter()
                    .position(|b| b.get("id").and_then(|v| v.as_str()) == Some(c.block_id.as_str()))
                    .or_else(|| {
                        host.find_cell_paragraph(&c.block_id)
                            .and_then(|p| host.cell_index(p))
                    })
            })
            .flatten();
        let is_para = |i: usize| {
            host.block_at(i)
                .and_then(|b| b.get("type"))
                .and_then(|t| t.as_str())
                == Some("paragraph")
        };
        let bi = by_id
            .filter(|&i| is_para(i))
            .or_else(|| is_para(c.block_index).then_some(c.block_index))
            .or_else(|| (0..host.blocks.len()).find(|&i| is_para(i)))?;
        let text = paragraph_text(host.block_at(bi)?);
        let mut off = c.offset.min(text.len());
        while !text.is_char_boundary(off) {
            off -= 1;
        }
        Some((bi, off, text))
    }

    pub(crate) fn set_caret(&mut self, bi: usize, off: usize) {
        if let Some(edit) = self.edit.as_mut() {
            edit.set_caret_block(bi, off);
        }
    }

    /// View block id for host block `bi`. `refresh_view` re-opens the saved bytes,
    /// which re-numbers blocks (`p7` instead of `p6-s1`), so view lookups use
    /// `session.model.blocks` when it matches `host.blocks` in length.
    pub(crate) fn view_block_id(&self, bi: usize) -> String {
        format!("{}{}", self.id_prefix, self.own_block_id(bi))
    }

    fn own_block_id(&self, bi: usize) -> String {
        let edit_len = self.edit.as_ref().map(|e| e.session.host.blocks.len());
        if edit_len == Some(self.session.model.blocks.len()) {
            if let Some(path) = self
                .edit
                .as_ref()
                .and_then(|e| e.session.host.cell_path(bi))
            {
                // The view is re-read from the saved bytes, so it numbers cell paragraphs afresh.
                if let Some(id) = cell_paragraph(&self.session.model.blocks, path)
                    .and_then(|b| b.get("id"))
                    .and_then(|v| v.as_str())
                {
                    return id.to_owned();
                }
            } else if let Some(id) = self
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
        let bid = bid.strip_prefix(&self.id_prefix)?;
        let edit = self.edit.as_ref()?;
        let host = &edit.session.host;
        let is_para = |b: &Value| b.get("type").and_then(|t| t.as_str()) == Some("paragraph");
        if self.session.model.blocks.len() == host.blocks.len() {
            if let Some(bi) = self
                .session
                .model
                .blocks
                .iter()
                .position(|b| b.get("id").and_then(|v| v.as_str()) == Some(bid) && is_para(b))
            {
                if host.blocks.get(bi).is_some_and(is_para) {
                    return Some(bi);
                }
            }
            // A cell paragraph: the view and the host agree on where it sits in the table.
            if let Some(path) = find_cell_paragraph(&self.session.model.blocks, bid) {
                if cell_paragraph(&host.blocks, path).is_some() {
                    return host.cell_index(path);
                }
            }
        }
        host.blocks
            .iter()
            .position(|b| b.get("id").and_then(|v| v.as_str()) == Some(bid) && is_para(b))
            .or_else(|| {
                host.find_cell_paragraph(bid)
                    .and_then(|p| host.cell_index(p))
            })
    }

    /// `[block id, chars before the caret, chars in the paragraph]` for the loader's caret overlay.
    pub fn caret_json(&mut self) -> Option<serde_json::Value> {
        if let Some(story) = self.story_mut() {
            return story.caret_json();
        }
        let (bi, off, text) = self.caret_paragraph()?;
        Some(serde_json::json!([
            self.view_block_id(bi),
            text[..off].chars().count(),
            text.chars().count()
        ]))
    }

    /// Where the selection a key made starts (see [`Self::key_anchor`]); taken once.
    pub(crate) fn take_key_anchor(&mut self) -> Option<serde_json::Value> {
        match self.story_mut() {
            Some(story) => story.take_key_anchor(),
            None => self.key_anchor.take(),
        }
    }

    /// Code-point length of each run in the caret's paragraph (`getSelection()` run mapping).
    pub fn caret_runs_json(&mut self) -> Option<Vec<usize>> {
        if let Some(story) = self.story_mut() {
            return story.caret_runs_json();
        }
        let (bi, _, _) = self.caret_paragraph()?;
        let edit = self.edit.as_ref()?;
        let block = edit.session.host.block_at(bi)?;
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
        if self.in_story(block_id) {
            let story = self.story_mut();
            return story
                .is_some_and(|s| s.set_caret_from_view(block_id, shown_before, shown_total));
        }
        // A place in the document's own text.
        self.close_story();
        let Some(bi) = self.block_index_from_view(block_id) else {
            return false;
        };
        let Some(edit) = self.edit.as_ref() else {
            return false;
        };
        let Some(block) = edit.session.host.block_at(bi) else {
            return false;
        };
        let text = paragraph_text(block);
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
    pub(crate) fn view_to_block(
        &self,
        bid: &str,
        shown: usize,
        total: usize,
    ) -> Option<(usize, usize)> {
        let bi = self.block_index_from_view(bid)?;
        let edit = self.edit.as_ref()?;
        let text = paragraph_text(edit.session.host.block_at(bi)?);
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
        if let Some(story) = self.story_mut() {
            return story.delete_range(start, end);
        }
        self.stamp_track_date();
        let (bi1, off1) = self.view_to_block(start.0, start.1, start.2)?;
        let (bi2, off2) = self.view_to_block(end.0, end.1, end.2)?;
        if (bi1, off1) == (bi2, off2) {
            return self.caret_json(); // collapsed: nothing to delete
        }
        self.typing = None;
        let edit = self.edit.as_mut()?;
        let pictures = |b: &Value| {
            let runs = b.get("runs").and_then(Value::as_array);
            runs.is_some_and(|r| r.iter().any(|r| r.get("image").is_some()))
        };
        if bi1 == bi2 && !edit.session.host.block_at(bi1).is_some_and(pictures) {
            // Text of one paragraph: a step that keeps that paragraph alone.
            let (from, to) = (off1.min(off2), off1.max(off2));
            let spec = serde_json::json!({
                "command": "deleteText", "blockIndex": bi1, "start": from, "end": to,
            });
            self.apply_edit_spec(&spec.to_string()).ok()?;
            self.set_caret(bi1, from);
            return self.caret_json();
        }
        // One batch, so the whole deletion is one undo step.
        let ((block, offset), _) = edit
            .session
            .batch("deleteRange", |host: &mut DocxHost| {
                delete_range(host, (bi1, off1), (bi2, off2))
            })
            .ok()?;
        self.set_caret(block, offset);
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
        if let Some(story) = self.story_mut() {
            return story.delete_range_and_type(start, end, key);
        }
        let len_before = self
            .edit
            .as_ref()
            .map(|e| e.session.history.done().len())
            .unwrap_or(0);
        self.delete_range(start, end)?;
        let outcome = self.type_plain_key(key, false, false, false, false).ok()?;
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
        // A quote typed over a selection curls as part of replacing it: one Ctrl+Z brings the selection back.
        if self.autocorrect_typed(key).ok()? {
            if let Some(edit) = self.edit.as_mut() {
                edit.session.history.merge_last_into_previous();
            }
        }
        self.caret_json()
    }

    /// Replace the range with `text` as one undo step (spelling suggestion, #685).
    pub fn replace_range_text(
        &mut self,
        start: (&str, usize, usize),
        end: (&str, usize, usize),
        text: &str,
    ) -> Option<serde_json::Value> {
        if let Some(story) = self.story_mut() {
            return story.replace_range_text(start, end, text);
        }
        let len_before = self.edit.as_ref()?.session.history.done().len();
        self.delete_range(start, end)?;
        let (bi, off, _) = self.caret_paragraph()?;
        let spec = serde_json::json!({
            "command": "insertText", "blockIndex": bi, "offset": off, "text": text,
        });
        self.apply_edit_spec(&spec.to_string()).ok()?;
        self.set_caret(bi, off + text.len());
        let len_after = self.edit.as_ref()?.session.history.done().len();
        if len_after == len_before + 2 {
            self.edit
                .as_mut()?
                .session
                .history
                .merge_last_into_previous();
        }
        self.caret_json()
    }

    /// The text of the selection `a..b` (view positions) with its look, for the clipboard: `docx-copy`. `None` when
    /// it has no text or crosses a table cell edge.
    pub fn copy_rich(&self, a: ViewPos, b: ViewPos) -> Option<serde_json::Value> {
        if let Some(story) = self.story_ref() {
            return story.copy_rich(a, b);
        }
        let (a, b) = (
            self.view_to_block(a.0, a.1, a.2)?,
            self.view_to_block(b.0, b.1, b.2)?,
        );
        let host = &self.edit.as_ref()?.session.host;
        nitro_xml_docx::edit::clip::capture(host, a, b)
    }

    /// Paste text at the caret, or over the selection `start..end` (view positions), as ONE
    /// `pasteText` command: line breaks become paragraph breaks, one undo step. The caller runs
    /// `refresh_view` once afterwards. Returns the caret JSON after the pasted text.
    pub fn paste_text(
        &mut self,
        sel: Option<(ViewPos, ViewPos)>,
        text: &str,
        rich: Option<&serde_json::Value>,
    ) -> Result<(Option<serde_json::Value>, usize), String> {
        if let Some(story) = self.story_mut() {
            return story.paste_text(sel, text, rich);
        }
        self.stamp_track_date();
        self.typing = None;
        // The look comes with its own text (`docx-copy`, or another program's HTML).
        let own = rich.and_then(nitro_xml_docx::edit::clip::RichText::parse);
        let rich = rich.filter(|_| own.is_some());
        let (from, to) = match sel {
            Some((a, b)) => {
                let a = self.view_to_block(a.0, a.1, a.2).ok_or_else(|| {
                    "paste_bad_range: selection start is not in the document".to_string()
                })?;
                let b = self.view_to_block(b.0, b.1, b.2).ok_or_else(|| {
                    "paste_bad_range: selection end is not in the document".to_string()
                })?;
                let (from, to) = if a <= b { (a, b) } else { (b, a) };
                (from, (from != to).then_some(to))
            }
            None => {
                let (bi, off, _) = self.caret_paragraph().ok_or("no paragraph")?;
                ((bi, off), None)
            }
        };
        let host = &self.edit.as_ref().ok_or("no edit session")?.session.host;
        let own = own.map(|r| r.fit(host, from));
        let pasted = match &own {
            Some(own) => own.text(),
            None => nitro_xml_docx::edit::paste::paste_lines(text),
        }
        .map_err(edit_err)?;
        let mut args = serde_json::json!({
            "blockIndex": from.0, "offset": from.1, "text": text, "rich": rich, "width": self.column_width(),
        });
        if let (Some(to), Some(obj)) = (to, args.as_object_mut()) {
            obj.insert("endBlockIndex".into(), to.0.into());
            obj.insert("endOffset".into(), to.1.into());
        }
        // Tracked over a selection the text lands after the struck range (see `paste_text` in the
        // docx crate), and the caret is found from the end: nothing after the insertion moves.
        let tracked_range = to.is_some() && self.tracking_on();
        let land = match to {
            Some(t) if tracked_range => t,
            _ => from,
        };
        let host = &self.edit.as_ref().ok_or("no edit session")?.session.host;
        let land_cell = host.cell_path(land.0);
        let from_end = host
            .blocks
            .len()
            .saturating_sub(to.map_or(land.0, |t| t.0) + 1);
        let tail = self.paragraph_len(land.0).saturating_sub(land.1);
        let edit = self.edit.as_mut().ok_or("no edit session")?;
        edit.dispatch_command("pasteText", &args)
            .map_err(edit_err)?;
        let n = pasted.lines.len() - 1;
        let host = &self.edit.as_ref().ok_or("no edit session")?.session.host;
        let caret = match land_cell {
            Some(p) => host
                .cell_index(CellPath {
                    para: p.para + n,
                    ..p
                })
                .ok_or("the table cell lost a paragraph")?,
            // The tables of the paste stand before it, and add blocks too.
            None if tracked_range || own.is_some_and(|o| !o.tables.is_empty()) => {
                host.blocks.len().saturating_sub(from_end + 1)
            }
            None => land.0 + n,
        };
        let last = pasted.tail_len();
        let off = if tracked_range {
            self.paragraph_len(caret).saturating_sub(tail)
        } else if n == 0 {
            from.1 + last
        } else {
            last
        };
        self.set_caret(caret, off);
        Ok((self.caret_json(), pasted.removed))
    }

    /// Re-layout the painted document from the bytes a save would produce. Rebuilds only the
    /// paragraphs an edit changed when that is provably the same view (see `docx_refresh`);
    /// otherwise saves the package and opens it again.
    pub fn refresh_view(&mut self, original: &[u8]) -> Result<(), String> {
        self.refresh_view_reporting(original).map(|_| ())
    }

    /// [`Self::refresh_view`], saying whether the incremental path did it.
    pub(crate) fn refresh_view_reporting(&mut self, original: &[u8]) -> Result<bool, String> {
        if self.story.is_some() {
            return self.refresh_story(original);
        }
        self.refresh_document(original)
    }

    /// The view of the document's own text.
    pub(crate) fn refresh_document(&mut self, original: &[u8]) -> Result<bool, String> {
        let result = match self.refresh_view_incremental() {
            Ok(true) => Ok(true),
            Ok(false) => self.refresh_view_full(original).map(|()| false),
            Err(e) => Err(e),
        };
        if result.is_err() {
            // The view no longer shows the host, and the edits since are not all recorded as hints: only
            // a full rebuild can bring it back, so the incremental path must not trust the old record.
            self.view_sync = None;
        }
        result
    }

    /// The view from the bytes a save would produce: the reference the incremental path matches.
    pub(crate) fn refresh_view_full(&mut self, original: &[u8]) -> Result<(), String> {
        let bytes = self.save_bytes(original)?;
        // process_frame calls flush_pending_body with handle.bytes (the original pre-edit
        // bytes), which would overwrite the edited view session.  Complete the body now
        // using the edited bytes so the deferred load never fires with wrong bytes.
        // flush_pending_body is a no-op when body_truncated is already false.
        let mut next = Self::open(&bytes)?;
        next.flush_pending_body(&bytes)?;
        next.session.set_marks(self.session.marks());
        if self.adopt_edited_paragraphs(&mut next)? {
            return Ok(());
        }
        next.session.set_active_story(self.session.active_story());
        let active = self.active;
        let zoom = self.zoom;
        let review_mode = self.session.review_mode;
        let review_markup = self.session.review_markup;
        let review_comments = self.session.review_comments;
        let edit = self.edit.take();
        let typing = self.typing.take();
        let clip = self.text_clip.clone();
        let author = self.review_author.clone();
        let sync = self.view_sync.take();
        let floor = self.painted_pages();
        // Widths depend on font and text, not on the document: the next layout starts warm.
        let cache = self.session.take_measure_cache();
        next.session.set_measure_cache(cache);
        next.session.review_mode = review_mode;
        next.session.review_markup = review_markup;
        next.session.review_comments = review_comments;
        next.session.retain_layout_input();
        next.edit = edit;
        next.typing = typing;
        next.text_clip = clip;
        next.picked = self.picked.take();
        next.toc_pending = self.toc_pending;
        next.review_author = author;
        next.autocorrect = self.autocorrect.take();
        // A header's text is a document of its own that must stay known as one.
        next.id_prefix = std::mem::take(&mut self.id_prefix);
        next.shown_fields = self.shown_fields.take();
        next.session.now = self.session.now;
        next.zoom = zoom;
        let n = next.page_count();
        if n > 0 {
            next.active = active.min(n - 1);
        }
        next.view_sync = sync;
        next.painted_floor = floor;
        next.capture_view_sync();
        *self = next;
        Ok(())
    }

    pub fn ribbon_html(&self) -> String {
        let Some(edit) = &self.edit else {
            return String::new();
        };
        // The controls show the text the caret is in: the header's while one is open.
        let text = self.story_ref().unwrap_or(self);
        let shown = text.edit.as_ref().unwrap_or(edit);
        let pressed = shown.pressed_commands();
        let item = |id, label, enabled| RibbonItem { id, label, enabled };
        let mut items = vec![
            item("file.save", "Save", true),
            item("edit.undo", "Undo", edit.session.can_undo()),
            item("edit.redo", "Redo", edit.session.can_redo()),
        ];
        items.extend(crate::docx_ribbon::items().map(|(id, label)| item(id, label, true)));
        let strip = command_ribbon("Document", &items, &pressed);
        // The caret paragraph's style rides the same chrome refresh as the toggles above; the
        // loader's Styles gallery reads it to mark the current tile (#928). Hidden: no UI.
        // The Font box shows the caret run's font from here (`data-pfont`, as PowerPoint and Excel do).
        let (font, pt) = shown.caret_font();
        format!(
            "{strip}<span hidden data-pstyle=\"{}\" data-pfont=\"{}\" data-psize=\"{}\"></span>{}",
            esc(&shown.caret_style_id()),
            esc(&font),
            pt,
            self.ribbon_state()
        )
    }
}

/// Chrome and shortcut ids (`home.bold`) share the xlsx table. The docx editor
/// registers the short form (`bold`).
fn canonical_command(id: &str) -> &str {
    match id {
        "home.cut" => "cut",
        "home.copy" => "copy",
        "home.paste" | "home.paste-text" => "paste",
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

    /// First table block and the text of each of its cells (first paragraph).
    fn table_cells(state: &DocxState) -> (usize, Vec<Vec<String>>) {
        let blocks = &state.edit.as_ref().expect("edit").session.host.blocks;
        let ti = blocks
            .iter()
            .position(|b| b["type"] == "table")
            .expect("fixture has a table");
        let rows = blocks[ti]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                r.as_array()
                    .unwrap()
                    .iter()
                    .map(|c| paragraph_text(&c["paragraphs"][0]))
                    .collect()
            })
            .collect();
        (ti, rows)
    }

    fn cell_pid(state: &DocxState, row: usize, col: usize) -> String {
        let (ti, _) = table_cells(state);
        state.edit.as_ref().unwrap().session.host.blocks[ti]["rows"][row][col]["paragraphs"][0]
            ["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn undoing_a_paste_puts_the_caret_back_where_it_went_in() {
        // Catches: undoing a paste of several lines leaving the caret in the document's first paragraph, a page away.
        let mut state = doc_state();
        let texts = para_texts(&state);
        let at = (1..texts.len())
            .find(|&i| state.is_paragraph(i) && texts[i].len() > 4 && texts[i].is_ascii())
            .expect("a paragraph below the first");
        state.set_caret(at, 3);
        let lines: Vec<String> = (0..50).map(|i| format!("#{i}")).collect();
        state
            .paste_text(None, &lines.join("\n"), None)
            .expect("paste");
        assert_eq!(state.caret_paragraph().map(|(b, _, _)| b), Some(at + 49));
        state.dispatch_chrome("edit.undo").expect("undo");
        let (block, offset, text) = state.caret_paragraph().expect("caret");
        assert_eq!((block, offset), (at, 3), "{text}");
    }

    #[test]
    fn catches_undo_of_an_unreadable_snapshot_reaching_js_as_success() {
        // Catches: a failed restore being swallowed, so the loader's undo resolves as success
        // and the history moves while the document is unchanged.
        use nitro_xml::opc::edit::{
            ChangeKind, ChangeSet, HistoryEntry, HistoryStep, HostSnapshot,
        };
        let mut state = doc_state();
        state
            .edit
            .as_mut()
            .unwrap()
            .session
            .history
            .push(HistoryStep {
                label: "edit".into(),
                structural: false,
                entries: vec![HistoryEntry {
                    before: HostSnapshot::bytes(Vec::new()),
                    after: HostSnapshot::bytes(Vec::new()),
                }],
                change: ChangeSet::new(ChangeKind::Cells, "edit"),
            });
        let err = state
            .dispatch_chrome("edit.undo")
            .expect_err("undo refused");
        assert!(
            err.contains("restore_failed") || err.contains("unreadable"),
            "{err}"
        );
        assert_eq!(done_len(&state), 1);
    }

    #[test]
    fn catches_cell_click_leaving_the_caret_in_the_previous_paragraph() {
        // Catches: #522, a pointer hit on a table-cell paragraph found no block (only top-level
        // paragraphs were searched), so the caret stayed put and typing went into the old paragraph.
        let mut state = doc_state();
        let (_, before) = table_cells(&state);
        let pid = cell_pid(&state, 0, 1);
        let n = before[0][1].chars().count();
        assert!(
            state.set_caret_from_view(&pid, n, n),
            "hit on a cell paragraph must place the caret"
        );
        let k = state.caret_json().expect("caret");
        assert_eq!(
            k[0],
            pid.as_str(),
            "caret is reported in the cell paragraph"
        );
        type_keys(&mut state, &["Z", "Z"]);
        let (_, after) = table_cells(&state);
        assert_eq!(after[0][1], format!("{}ZZ", before[0][1]));
        assert_eq!(after[0][0], before[0][0]);
        assert_eq!(
            para_texts(&state)[0],
            "Page 1 seed=4",
            "typing must not leak into body text"
        );
        assert_eq!(
            done_len(&state),
            1,
            "typing in a cell coalesces into one undo step"
        );
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(table_cells(&state).1, before);
    }

    fn key(state: &mut DocxState, k: &str, shift: bool) -> KeyOutcome {
        state.type_key(k, false, false, false, shift).expect("key")
    }

    fn caret_bid(state: &mut DocxState) -> String {
        state.caret_json().expect("caret")[0]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn catches_tab_not_walking_cells_selecting_content_or_adding_a_row_at_the_end() {
        // Catches: Tab in a table cell doing nothing (or moving the browser focus), Shift+Tab not
        // coming back, the entered cell's content not selected, and Tab in the last cell not
        // adding a row as one undo step.
        let mut state = doc_state();
        let (ti, rows) = table_cells(&state);
        let (nrows, ncols) = (rows.len(), rows[0].len());
        let n = rows[0][0].chars().count();
        let first = cell_pid(&state, 0, 0);
        assert!(state.set_caret_from_view(&first, n, n));
        assert_eq!(key(&mut state, "Tab", false), KeyOutcome::Moved);
        assert_eq!(caret_bid(&mut state), cell_pid(&state, 0, 1));
        assert!(
            state.key_anchor.take().is_some() == !rows[0][1].is_empty(),
            "Tab selects the content of the cell it enters"
        );
        assert_eq!(key(&mut state, "Tab", true), KeyOutcome::Moved);
        assert_eq!(caret_bid(&mut state), cell_pid(&state, 0, 0));
        // Shift+Tab in the first cell stays put (and is still handled, so focus is not stolen).
        assert_eq!(key(&mut state, "Tab", true), KeyOutcome::Moved);
        assert_eq!(caret_bid(&mut state), cell_pid(&state, 0, 0));
        // Tab in the very last cell adds a row; one undo step removes it again.
        let end = cell_pid(&state, nrows - 1, ncols - 1);
        let e = rows[nrows - 1][ncols - 1].chars().count();
        assert!(state.set_caret_from_view(&end, e, e));
        let steps = done_len(&state);
        assert_eq!(key(&mut state, "Tab", false), KeyOutcome::Edited);
        assert_eq!(table_cells(&state).1.len(), nrows + 1);
        assert_eq!(done_len(&state), steps + 1);
        assert_eq!(caret_bid(&mut state), cell_pid(&state, nrows, 0));
        type_keys(&mut state, &["Q"]);
        assert_eq!(table_cells(&state).1[nrows][0], "Q");
        state.dispatch_chrome("edit.undo").expect("undo typing");
        // The last cell of the row wraps to the next row.
        let last = cell_pid(&state, 0, ncols - 1);
        let m = rows[0][ncols - 1].chars().count();
        assert!(state.set_caret_from_view(&last, m, m));
        assert_eq!(key(&mut state, "Tab", false), KeyOutcome::Moved);
        assert_eq!(caret_bid(&mut state), cell_pid(&state, 1, 0));
        state.dispatch_chrome("edit.undo").expect("undo row");
        assert_eq!(table_cells(&state), (ti, rows));
    }

    #[test]
    fn catches_arrow_keys_stopping_at_a_cell_edge() {
        // Catches: Left / Right stopping at the edge of a table cell instead of crossing into the
        // neighbouring cell, or not entering and leaving the table next to it.
        let mut state = doc_state();
        let (ti, rows) = table_cells(&state);
        let n = rows[0][0].chars().count();
        let first = cell_pid(&state, 0, 0);
        assert!(state.set_caret_from_view(&first, n, n));
        assert_eq!(key(&mut state, "ArrowRight", false), KeyOutcome::Moved);
        assert_eq!(caret_bid(&mut state), cell_pid(&state, 0, 1));
        assert_eq!(
            state.caret_json().unwrap()[1],
            0,
            "enters the next cell at its start"
        );
        assert_eq!(key(&mut state, "ArrowLeft", false), KeyOutcome::Moved);
        assert_eq!(caret_bid(&mut state), cell_pid(&state, 0, 0));
        assert_eq!(
            state.caret_json().unwrap()[1],
            n,
            "comes back at the end of the cell"
        );
        // Start of the table: Left goes to the end of the paragraph before it.
        state.set_caret_from_view(&first, 0, n);
        key(&mut state, "ArrowLeft", false);
        let before = state.edit.as_ref().unwrap().session.host.blocks[ti - 1]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(caret_bid(&mut state), before);
        // ... and Right from there goes back into the first cell.
        key(&mut state, "ArrowRight", false);
        assert_eq!(caret_bid(&mut state), first);
    }

    #[test]
    fn catches_ctrl_arrows_not_crossing_paragraph_and_cell_edges_by_word() {
        // Catches: Ctrl+Right / Left stopping dead at a paragraph or table cell edge, a stop
        // inside "=" / "4" glued together, and Ctrl+Up / Down not landing on paragraph starts.
        let mut state = doc_state();
        let ctrl = |state: &mut DocxState, k: &str| {
            state.type_key(k, true, false, false, false).expect("key")
        };
        // "Page 1 seed=4" with the caret before "seed": `=`, `4`, the end, then the next paragraph.
        let mut offsets = vec![];
        for _ in 0..4 {
            assert_eq!(ctrl(&mut state, "ArrowRight"), KeyOutcome::Moved);
            let k = state.caret_json().unwrap();
            offsets.push((k[0].as_str().unwrap().to_owned(), k[1].as_u64().unwrap()));
        }
        let (first, _) = offsets[0].clone();
        assert_eq!(
            offsets.iter().map(|(_, o)| *o).collect::<Vec<_>>()[..3],
            [11, 12, 13]
        );
        assert_ne!(
            offsets[3].0, first,
            "the next stop is in the next paragraph"
        );
        assert_eq!(offsets[3].1, 0);
        // Ctrl+Left from the start of a paragraph goes to the previous paragraph's last word start.
        assert_eq!(ctrl(&mut state, "ArrowLeft"), KeyOutcome::Moved);
        let k = state.caret_json().unwrap();
        assert_eq!(
            (k[0].as_str().unwrap(), k[1].as_u64().unwrap()),
            (first.as_str(), 12)
        );
        // Ctrl+Up goes to this paragraph's start, then the previous one's; Ctrl+Down comes back.
        ctrl(&mut state, "ArrowUp");
        assert_eq!(state.caret_json().unwrap()[1], 0);
        ctrl(&mut state, "ArrowDown");
        assert_ne!(caret_bid(&mut state), first);
        // Across a table: the end of a cell goes to the start of the next cell.
        let (_, rows) = table_cells(&state);
        let n = rows[0][0].len();
        let c0 = cell_pid(&state, 0, 0);
        assert!(state.set_caret_from_view(
            &c0,
            rows[0][0].chars().count(),
            rows[0][0].chars().count()
        ));
        ctrl(&mut state, "ArrowRight");
        assert_eq!(caret_bid(&mut state), cell_pid(&state, 0, 1));
        assert_eq!(state.caret_json().unwrap()[1], 0);
        ctrl(&mut state, "ArrowLeft");
        assert_eq!(caret_bid(&mut state), c0);
        assert!(state.caret_json().unwrap()[1].as_u64().unwrap() <= n as u64);
    }

    #[test]
    fn catches_table_layout_commands_moving_the_caret_or_taking_several_undo_steps() {
        // Catches: Insert Row / Column leaving the caret in the old cell (typing then went into the
        // old row instead of the new one), a command that is more than one undo step, or one that
        // works with the caret outside a table instead of refusing with a code.
        let mut state = doc_state();
        let (ti, before) = table_cells(&state);
        let pid = cell_pid(&state, 0, 0);
        let n = before[0][0].chars().count();
        assert!(state.set_caret_from_view(&pid, n, n));
        state
            .dispatch_chrome("tablelayout.row-above")
            .expect("row above");
        assert_eq!(table_cells(&state).1.len(), before.len() + 1);
        assert_eq!(
            caret_bid(&mut state),
            cell_pid(&state, 0, 0),
            "the caret is in the new row"
        );
        assert_eq!(table_cells(&state).1[0][0], "", "the new row is empty");
        state
            .dispatch_chrome("tablelayout.col-right")
            .expect("column right");
        assert_eq!(table_cells(&state).1[0].len(), before[0].len() + 1);
        assert_eq!(
            caret_bid(&mut state),
            cell_pid(&state, 0, 1),
            "the caret is in the new column"
        );
        state
            .dispatch_chrome("tablelayout.row-below")
            .expect("row below");
        assert_eq!(
            caret_bid(&mut state),
            cell_pid(&state, 1, 1),
            "the caret is in the new row"
        );
        state.dispatch_chrome("edit.undo").expect("undo row below");
        state
            .dispatch_chrome("tablelayout.delete-row")
            .expect("delete row");
        assert_eq!(table_cells(&state).1.len(), before.len());
        assert_eq!(done_len(&state), 3, "one undo step per command");
        for _ in 0..3 {
            state.dispatch_chrome("edit.undo").expect("undo");
        }
        assert_eq!(table_cells(&state), (ti, before));
        state.set_caret(0, 0);
        let err = state.dispatch_chrome("tablelayout.row-below").unwrap_err();
        assert!(err.starts_with("table_cell_not_found: "), "{err}");
        assert_eq!(done_len(&state), 0, "a refused command leaves no history");
    }

    #[test]
    fn catches_ctrl_b_on_a_selected_word_formatting_the_whole_paragraph() {
        // Catches: a docx bold/italic toggle applied to the whole run instead of just the
        // selected characters, and taking more than one undo step (#523).
        let mut state = doc_state();
        let bid = state.edit.as_ref().unwrap().session.host.blocks[0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let n = para_texts(&state)[0].chars().count();
        // "Page 1 seed=4": select "seed" (chars 7..11).
        let (a, b) = ((bid.as_str(), 7, n), (bid.as_str(), 11, n));
        assert!(matches!(
            state.format_selection("home.bold", a, b),
            Some(Ok(_))
        ));
        let runs = state.edit.as_ref().unwrap().session.host.blocks[0]["runs"].clone();
        let bold: Vec<(&str, bool)> = runs
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["text"].as_str().unwrap(),
                    r["bold"].as_bool().unwrap_or(false),
                )
            })
            .collect();
        assert_eq!(bold, [("Page 1 ", false), ("seed", true), ("=4", false)]);
        assert_eq!(done_len(&state), 1);
        // Toggling again on the all-bold selection turns it off.
        assert!(matches!(
            state.format_selection("home.bold", a, b),
            Some(Ok(_))
        ));
        let runs = state.edit.as_ref().unwrap().session.host.blocks[0]["runs"].clone();
        assert!(runs
            .as_array()
            .unwrap()
            .iter()
            .all(|r| !r["bold"].as_bool().unwrap_or(false)));
        state.dispatch_chrome("edit.undo").expect("undo");
        let runs = state.edit.as_ref().unwrap().session.host.blocks[0]["runs"].clone();
        assert!(runs
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["bold"].as_bool() == Some(true)));
    }

    #[test]
    fn a_font_picked_by_name_goes_on_the_selection_and_saves() {
        // Catches: Word's Font command ignoring the name it was given (it only switched between
        // Georgia and Calibri), so a font picked from the box or the list never reached the text.
        let (bytes, mut state) = paged_state();
        let bid = state.edit.as_ref().unwrap().session.host.blocks[0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let n = para_texts(&state)[0].chars().count();
        assert!(n > 4, "the first paragraph has text");
        let (a, b) = ((bid.as_str(), 0, n), (bid.as_str(), 4, n));
        assert!(matches!(
            state.format_selection("home.font-name=Courier New", a, b),
            Some(Ok(_))
        ));
        assert_eq!(done_len(&state), 1, "one undo step");
        let runs = state.edit.as_ref().unwrap().session.host.blocks[0]["runs"].clone();
        let runs = runs.as_array().unwrap();
        assert_eq!(runs[0]["fontFamily"], "Courier New", "{runs:?}");
        assert_eq!(runs[0]["text"].as_str().unwrap().chars().count(), 4);
        assert!(
            runs[1..].iter().all(|r| r["fontFamily"] != "Courier New"),
            "only the selection changes: {runs:?}"
        );
        // The word the caret is in (no selection) takes a name too, and the Font box reports it.
        state.set_caret(0, 2);
        state
            .dispatch_chrome("home.font-name=Segoe UI")
            .expect("named font on the caret's word");
        let html = state.ribbon_html();
        assert!(html.contains("data-pfont=\"Segoe UI\""), "{html}");
        let saved = state.save_bytes(&bytes).expect("save");
        let mut pkg = nitro_xml::opc::opc::Package::open(&saved).expect("reopen");
        let xml = pkg.text("word/document.xml").unwrap().unwrap().to_owned();
        assert!(
            xml.contains("w:ascii=\"Segoe UI\""),
            "the name is saved: {xml}"
        );
        // An empty name is refused and changes nothing.
        let before = done_len(&state);
        assert!(state.dispatch_chrome("home.font-name=  ").is_err());
        assert!(matches!(
            state.format_selection("home.font-name=", a, b),
            Some(Err(_))
        ));
        assert_eq!(done_len(&state), before);
    }

    #[test]
    fn a_font_size_goes_on_the_selection_and_the_box_shows_it() {
        // Catches: Word's Font Size command setting 18 pt whatever was asked for (#544).
        let (bytes, mut state) = paged_state();
        let bid = state.edit.as_ref().unwrap().session.host.blocks[0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let n = para_texts(&state)[0].chars().count();
        let (a, b) = ((bid.as_str(), 0, n), (bid.as_str(), 4, n));
        assert!(matches!(
            state.format_selection("home.font-size=10.5", a, b),
            Some(Ok(_))
        ));
        assert_eq!(done_len(&state), 1, "one undo step");
        let runs = state.edit.as_ref().unwrap().session.host.blocks[0]["runs"].clone();
        assert_eq!(runs[0]["fontSize"], 10.5);
        assert_ne!(runs[1]["fontSize"], 10.5);
        assert!(state.ribbon_html().contains("data-psize=\"10.5\""));
        // A selection from the middle: the box shows its size, not that of the run it was cut from.
        let c = (bid.as_str(), 6, n);
        assert!(matches!(
            state.format_selection("home.font-size=40", b, c),
            Some(Ok(_))
        ));
        assert!(state.ribbon_html().contains("data-psize=\"40\""));
        assert!(matches!(
            state.format_selection("home.grow-font", a, b),
            Some(Ok(_))
        ));
        assert!(state.ribbon_html().contains("data-psize=\"11\""));
        state.set_caret(0, 2);
        state
            .dispatch_chrome("home.font-size=30")
            .expect("the caret's word");
        assert!(state.ribbon_html().contains("data-psize=\"30\""));
        let saved = state.save_bytes(&bytes).expect("save");
        let mut pkg = nitro_xml::opc::opc::Package::open(&saved).expect("reopen");
        let xml = pkg.text("word/document.xml").unwrap().unwrap().to_owned();
        assert!(xml.contains("<w:sz w:val=\"60\"/>"), "{xml}");
        let before = done_len(&state);
        for bad in ["", "abc", "NaN", "0", "-3", "1639", "inf"] {
            let cmd = format!("home.font-size={bad}");
            assert!(state.dispatch_chrome(&cmd).is_err(), "{bad}");
            assert!(
                matches!(state.format_selection(&cmd, a, b), Some(Err(_))),
                "{bad}"
            );
        }
        assert_eq!(done_len(&state), before);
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
    fn shift_enter_breaks_the_line_and_keeps_the_paragraph() {
        // Catches: Shift+Enter starting a new paragraph (and a new number in a list) as Enter does.
        let mut state = doc_state();
        let before = para_texts(&state);
        state
            .type_key("Enter", false, false, false, true)
            .expect("shift+enter");
        type_keys(&mut state, &["a"]);
        let now = para_texts(&state);
        assert_eq!(now.len(), before.len());
        assert_eq!(now[0], "Page 1 \naseed=4");
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(para_texts(&state), before);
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

    #[test]
    fn ribbon_reports_the_caret_paragraph_style_for_the_gallery_highlight() {
        // Catches: the Styles gallery highlighting the first paragraph's style (or nothing) instead of
        // the caret's, so the highlight stays stuck while the caret moves to another paragraph.
        let (_bytes, mut state) = paged_state();
        let style_attr = |state: &DocxState| -> String {
            let html = state.ribbon_html();
            let start = html.find("data-pstyle=\"").expect("data-pstyle") + "data-pstyle=\"".len();
            html[start..].split('"').next().unwrap().to_owned()
        };
        assert_eq!(style_attr(&state), "Normal");
        state
            .dispatch_chrome("home.style-apply=Heading1")
            .expect("apply Heading 1");
        assert_eq!(style_attr(&state), "Heading1");
        state.set_caret(1, 0);
        assert_eq!(style_attr(&state), "Normal");
    }

    #[test]
    fn catches_style_apply_changing_only_the_caret_paragraph_of_a_multi_paragraph_selection() {
        // Catches: #928 — picking a style with several paragraphs selected restyled only the caret's
        // paragraph (Word restyles every paragraph the selection touches), or took more than one undo step.
        let (bytes, mut state) = paged_state();
        let host = &state.edit.as_ref().unwrap().session.host;
        let paras: Vec<usize> = (0..host.blocks.len())
            .filter(|&i| host.blocks[i]["type"] == "paragraph")
            .take(3)
            .collect();
        assert_eq!(paras.len(), 3, "paged.docx has three paragraphs");
        let id = |i: usize| host.blocks[i]["id"].as_str().unwrap().to_owned();
        let len = |i: usize| paragraph_text(&host.blocks[i]).chars().count();
        let (first, third) = (paras[0], paras[2]);
        let (id0, n0, id2, n2) = (id(first), len(first), id(third), len(third));
        let style = |state: &DocxState, i: usize| {
            state.edit.as_ref().unwrap().session.host.blocks[i]["style"]
                .as_str()
                .unwrap_or("")
                .to_owned()
        };
        // Selection from inside the first paragraph into the third.
        let (a, b) = ((id0.as_str(), n0.min(2), n0), (id2.as_str(), 1, n2));
        let refused = state.format_selection("home.style-apply=NoSuchStyle", a, b);
        assert!(
            matches!(&refused, Some(Err(e)) if e.contains("NoSuchStyle")),
            "a style the document does not have"
        );
        assert_eq!(done_len(&state), 0);

        assert!(matches!(
            state.format_selection("home.style-apply=Quote", a, b),
            Some(Ok(_))
        ));
        for &i in &paras {
            assert_eq!(style(&state, i), "Quote", "paragraph {i}");
        }
        assert_eq!(done_len(&state), 1, "one undo step");
        // A fixed button takes the same path.
        assert!(matches!(
            state.format_selection("home.style-heading-2", b, a),
            Some(Ok(_))
        ));
        for &i in &paras {
            assert_eq!(style(&state, i), "Heading2", "paragraph {i}");
        }
        // Not a Home command: left to the caret path.
        assert!(state.format_selection("insert.page-break", a, b).is_none());

        let saved = state.save_bytes(&bytes).expect("save");
        let mut reopened = DocxState::open(&saved).expect("reopen");
        reopened.ensure_edit(&saved).expect("ensure_edit");
        for &i in &paras {
            assert_eq!(style(&reopened, i), "Heading2", "saved paragraph {i}");
        }
        state.dispatch_chrome("edit.undo").expect("undo");
        state.dispatch_chrome("edit.undo").expect("undo");
        for &i in &paras {
            assert_ne!(style(&state, i), "Quote", "undone paragraph {i}");
        }
    }

    #[test]
    fn bold_with_nothing_selected_waits_for_the_typed_text_or_takes_the_word() {
        // Catches: Ctrl+B with only a caret making the whole paragraph bold (Word bolds the word the caret is in, and at
        // a word's edge the text typed next), or the typed text needing two presses of Undo.
        let mut state = doc_state();
        let text = para_texts(&state)[0].clone();
        assert!(text.len() > 4, "{text}");
        let bold = |state: &DocxState| -> String {
            let runs = state.edit.as_ref().unwrap().session.host.blocks[0]["runs"].clone();
            let runs = runs.as_array().unwrap().iter();
            runs.filter(|r| r["bold"] == true)
                .map(|r| r["text"].as_str().unwrap().to_owned())
                .collect()
        };
        state.set_caret(0, text.len());
        state.dispatch_chrome("home.bold").expect("held");
        assert_eq!(done_len(&state), 0, "nothing changed yet");
        assert!(state
            .edit
            .as_ref()
            .unwrap()
            .pressed_commands()
            .contains(&"home.bold"));
        type_keys(&mut state, &["n", "e", "w"]);
        assert_eq!(bold(&state), "new");
        assert_eq!(done_len(&state), 1, "typing is one undo step");
        state.dispatch_chrome("home.bold").expect("released");
        type_keys(&mut state, &[" ", "o"]);
        assert_eq!(bold(&state), "new", "pressed again, the next text is plain");
        // Moving away lets go of a format that was only held.
        state.dispatch_chrome("home.italic").expect("held");
        state.set_caret(0, 0);
        assert!(!state
            .edit
            .as_ref()
            .unwrap()
            .pressed_commands()
            .contains(&"home.italic"));
        let word = text.split(' ').next().unwrap();
        state.set_caret(0, 1);
        state.dispatch_chrome("home.bold").expect("the word");
        assert_eq!(bold(&state), format!("{word}new"));
    }

    fn paged_state() -> (Vec<u8>, DocxState) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/paged.docx");
        let bytes = std::fs::read(&path).expect("paged.docx sample");
        let mut state = DocxState::open(&bytes).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        state.set_caret(0, 0);
        (bytes, state)
    }

    #[test]
    fn catches_word_equation_editor_not_reaching_the_engine() {
        // Catches: Word's Insert > Equation not putting a real Office equation at the caret (inline in a line of text),
        // the dialog not seeing the equation beside the caret, Edit inserting a second one instead of changing it, a
        // gallery name not found, and undo leaving it.
        let (bytes, mut state) = paged_state();
        let runs = |s: &DocxState| s.edit.as_ref().unwrap().session.host.blocks[0]["runs"].clone();
        let count = |s: &DocxState| {
            runs(s)
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r.get("equation").is_some())
                .count()
        };
        assert!(state.equation_json()["selected"].is_null());
        assert!(state.dispatch_chrome("insert.equation= ").is_err());
        state
            .dispatch_chrome(r#"insert.equation={"builtin":"Pythagorean Theorem"}"#)
            .expect("insert");
        assert_eq!(count(&state), 1);
        let eq = state.equation_json();
        assert_eq!(
            eq["selected"]["linear"].as_str(),
            Some("a^2+b^2=c^2"),
            "{eq}"
        );
        assert_eq!(eq["selected"]["display"].as_bool(), Some(false));
        assert_eq!(eq["builtin"].as_array().map(Vec::len), Some(9));
        state.dispatch_chrome("equation.edit=E=mc^2").expect("edit");
        assert_eq!(count(&state), 1);
        assert_eq!(
            state.equation_json()["selected"]["linear"].as_str(),
            Some("E=mc^2")
        );
        let saved = state.save_bytes(&bytes).expect("save");
        let xml = nitro_xml::opc::opc::Package::open(&saved)
            .unwrap()
            .text("word/document.xml")
            .unwrap()
            .unwrap()
            .to_owned();
        assert!(
            xml.contains("<m:oMath>") && xml.contains("<m:sSup>"),
            "{xml}"
        );
        assert!(xml.contains("Cambria Math"), "{xml}");
        state.dispatch_chrome("edit.undo").expect("undo edit");
        state.dispatch_chrome("edit.undo").expect("undo insert");
        assert_eq!(count(&state), 0);
    }

    #[test]
    fn quick_styles_follow_ui_priority_and_skip_hidden_styles() {
        // Catches: the Styles gallery listing semi-hidden or non-quick styles, or sorting by
        // name instead of w:uiPriority (Heading 4-9 and Caption/TOC Heading are semiHidden).
        let (bytes, mut state) = paged_state();
        let ids_of = |state: &DocxState| -> Vec<String> {
            state
                .quick_styles_json(&bytes)
                .expect("quick styles")
                .expect("catalog")
                .iter()
                .map(|s| s["id"].as_str().unwrap().to_owned())
                .collect()
        };
        let ids = ids_of(&state);
        assert_eq!(
            ids,
            [
                "Normal",
                "NoSpacing",
                "Heading1",
                "Heading2",
                "Heading3",
                "Title",
                "Subtitle",
                "Quote",
                "IntenseQuote",
                "ListParagraph",
            ]
        );
        // Heading 4 (semiHidden, unhideWhenUsed) appears once Heading 3 is in use, and Heading 5 stays hidden.
        state
            .dispatch_chrome("home.style-apply=Heading3")
            .expect("apply Heading 3");
        let ids = ids_of(&state);
        assert!(ids.contains(&"Heading4".to_owned()), "{ids:?}");
        assert!(!ids.contains(&"Heading5".to_owned()), "{ids:?}");
    }

    #[test]
    fn style_apply_sets_pstyle_through_save_and_undo_and_refuses_unknown_ids() {
        // Catches: style-apply writing w:pStyle only in memory (lost on save/reopen), leaving
        // undo unable to restore the paragraph, or accepting a styleId the document does not define.
        let (bytes, mut state) = paged_state();
        let err = match state.dispatch_chrome("home.style-apply=NoSuchStyle") {
            Err(e) => e,
            Ok(_) => panic!("unknown styleId was applied"),
        };
        assert!(err.contains("NoSuchStyle"), "{err}");
        assert_eq!(done_len(&state), 0);

        state
            .dispatch_chrome("home.style-apply=Quote")
            .expect("apply Quote");
        let saved = state.save_bytes(&bytes).expect("save");
        let mut reopened = DocxState::open(&saved).expect("reopen");
        reopened.ensure_edit(&saved).expect("ensure_edit");
        assert_eq!(
            reopened.edit.as_ref().unwrap().session.host.blocks[0]["style"],
            "Quote"
        );

        state.dispatch_chrome("edit.undo").expect("undo");
        let undone = state.save_bytes(&bytes).expect("save undone");
        let mut again = DocxState::open(&undone).expect("reopen undone");
        again.ensure_edit(&undone).expect("ensure_edit");
        assert_ne!(
            again.edit.as_ref().unwrap().session.host.blocks[0]["style"],
            "Quote"
        );
    }

    fn fixture_bytes() -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/docx/pages_10.docx");
        std::fs::read(path).expect("pages_10.docx fixture")
    }

    fn zip_document_xml(bytes: &[u8]) -> String {
        let mut zip = nitro_xml::opc::zip::ZipPackage::open(bytes).expect("zip");
        let xml = zip.read("word/document.xml").expect("read").expect("part");
        String::from_utf8(xml).expect("utf8")
    }

    fn block_id_at(state: &DocxState, i: usize) -> String {
        state.edit.as_ref().unwrap().session.host.blocks[i]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn catches_paste_not_being_one_undo_step_or_dropping_paragraph_properties() {
        // Catches: a multi-line paste taking several undo steps, losing the paragraph's alignment on
        // the new paragraphs, keeping CR/CRLF as text, or dropping a tab; undo not restoring the
        // exact saved bytes.
        let bytes = fixture_bytes();
        let mut state = doc_state();
        state.edit.as_mut().unwrap().session.host.blocks[0]["align"] = serde_json::json!("center");
        let saved_before = state.save_bytes(&bytes).unwrap();
        let before = para_texts(&state);
        state.paste_text(None, "a\tb\r\nc\rd\n", None).unwrap();
        let after = para_texts(&state);
        assert_eq!(&after[..4], ["Page 1 a\tb", "c", "d", "seed=4"]);
        assert_eq!(after.len(), before.len() + 3);
        let blocks = &state.edit.as_ref().unwrap().session.host.blocks;
        assert!((0..4).all(|i| blocks[i]["align"] == "center"));
        assert_eq!(done_len(&state), 1);
        assert_eq!(
            caret_bid(&mut state),
            block_id_at(&state, 3),
            "caret lands in the paragraph holding the rest of the old text"
        );
        assert_eq!(state.caret_json().unwrap()[1], 0);
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(para_texts(&state), before);
        assert_eq!(state.save_bytes(&bytes).unwrap(), saved_before);
    }

    #[test]
    fn deleting_a_selection_takes_the_tables_and_pictures_in_it() {
        // Catches: Ctrl+A, Delete doing nothing in a document with a table, pictures left behind, more than one undo step,
        // cells that cannot be emptied, and Track Changes striking only the first of the selected paragraphs.
        const NOTES: &[u8] = include_bytes!("../../../../demo/samples/notes.docx");
        let files: [&[u8]; 4] = [
            NOTES,
            include_bytes!("../../../../fixtures/real/docx/python-docx-having-images.docx"),
            include_bytes!("../../../../fixtures/real/docx/python-docx-blk-paras-and-tables.docx"),
            include_bytes!("../../../../fixtures/product-test/docx/services_agreement.docx"),
        ];
        type End = (String, usize);
        // A paragraph as the page names it, and its length.
        let end = |s: &DocxState, bi: usize| -> End {
            let host = &s.edit.as_ref().unwrap().session.host;
            let chars = paragraph_text(host.block_at(bi).unwrap()).chars().count();
            (s.view_block_id(bi), chars)
        };
        let open = |bytes: &[u8]| {
            let mut s = DocxState::open(bytes).expect("open");
            s.ensure_edit(bytes).expect("edit");
            s
        };
        let delete = |s: &mut DocxState, bytes: &[u8], from: End, to: End| {
            let caret = s.delete_range((&from.0, 0, from.1), (&to.0, to.1, to.1));
            assert!(caret.is_some(), "nothing deleted");
            s.refresh_view(bytes).expect("refresh");
            DocxState::open(&s.save_bytes(bytes).expect("save")).expect("again")
        };
        for (n, bytes) in files.into_iter().enumerate() {
            let mut s = open(bytes);
            let count = s.edit.as_ref().unwrap().session.host.blocks.len();
            let is_table = |at: usize| s.session.model.blocks[at]["type"] == "table";
            let cells = (count..).take_while(|i| {
                let host = &s.edit.as_ref().unwrap().session.host;
                host.cell_path(*i).is_some()
            });
            let first = if is_table(0) { count } else { 0 };
            let last = cells.last().filter(|_| is_table(count - 1));
            let (from, to) = (end(&s, first), end(&s, last.unwrap_or(count - 1)));
            let again = delete(&mut s, bytes, from, to);
            let left = &again.session.model.blocks;
            assert_eq!(left.len(), 1, "file {n}");
            assert_eq!(paragraph_text(&left[0]), "", "file {n}");
            assert!(!left[0].to_string().contains("image"), "file {n}");
            let history = s.edit.as_mut().unwrap();
            history.session.undo().expect("undo");
            assert!(!history.session.can_undo(), "file {n}: one step");
            assert_eq!(history.session.host.blocks.len(), count, "file {n}");
        }
        // Two cells beside each other: they are emptied and the table stays.
        let mut s = open(NOTES);
        let (table, _) = table_cells(&s);
        let cell = |s: &DocxState, row, col| {
            let path = CellPath {
                block: table,
                row,
                col,
                para: 0,
            };
            let host = &s.edit.as_ref().unwrap().session.host;
            host.cell_index(path).expect("cell")
        };
        let (from, to) = (cell(&s, 1, 1), cell(&s, 2, 2));
        let (from, to) = (end(&s, from), end(&s, to));
        let again = delete(&mut s, NOTES, from, to);
        let rows = &again.session.model.blocks[table]["rows"];
        for (r, c, empty) in [(1, 1, true), (2, 2, true), (1, 0, false), (3, 1, false)] {
            let text = paragraph_text(&rows[r][c]["paragraphs"][0]);
            assert_eq!(text.is_empty(), empty, "row {r}, cell {c}: {text}");
        }
        // Tracked: all of it is struck and nothing is gone.
        let mut s = open(NOTES);
        s.dispatch_chrome("review.track-on").expect("track");
        let count = s.edit.as_ref().unwrap().session.host.blocks.len();
        let (from, to) = (end(&s, 0), end(&s, count - 1));
        let again = delete(&mut s, NOTES, from, to);
        let blocks = &again.session.model.blocks;
        assert_eq!(blocks.len(), count);
        for block in blocks {
            let runs = block["runs"].as_array().into_iter().flatten();
            let kept = runs.filter(|r| r["text"] != "" && r["revision"]["kind"] != "delete");
            assert_eq!(kept.count(), 0, "{block}");
        }
    }

    #[test]
    fn cells_copied_from_a_table_paste_as_a_table() {
        // Catches: a selection across table cells copying as plain text, a table inside the selection lost, and a pasted
        // table without the borders, shading, widths or merged cells of the one it was copied from.
        let bytes = include_bytes!("../../../../demo/samples/notes.docx").as_slice();
        let mut state = DocxState::open(bytes).expect("open");
        state.ensure_edit(bytes).expect("edit");
        let table_at = |s: &DocxState, from: usize| {
            let blocks = &s.session.model.blocks;
            let is_table = |i: &usize| blocks[*i]["type"] == "table";
            (from..blocks.len()).find(is_table).expect("a table")
        };
        // What the page shows of a table, without its names.
        fn bare(v: &Value) -> Value {
            match v {
                Value::Object(o) => o
                    .iter()
                    .filter(|(k, _)| !["id", "paraId"].contains(&k.as_str()))
                    .map(|(k, v)| (k.clone(), bare(v)))
                    .collect::<serde_json::Map<_, _>>()
                    .into(),
                Value::Array(a) => a.iter().map(bare).collect(),
                other => other.clone(),
            }
        }
        let at = table_at(&state, 0);
        let paragraph = |s: &DocxState, r: usize, c: usize| {
            let p = &s.session.model.blocks[at]["rows"][r][c]["paragraphs"][0];
            let runs = p["runs"].as_array().unwrap().iter();
            let text: String = runs.filter_map(|r| r["text"].as_str()).collect();
            (p["id"].as_str().unwrap().to_owned(), text.chars().count())
        };
        let rows = state.session.model.blocks[at]["rows"].clone();
        let (last_row, last_col) = (
            rows.as_array().unwrap().len() - 1,
            rows[0].as_array().unwrap().len() - 1,
        );
        assert!(last_row >= 2 && last_col >= 1);
        // The first two cells of the second row become one.
        let (a, b) = (paragraph(&state, 1, 0), paragraph(&state, 1, 1));
        let merged = state.format_selection("tablelayout.merge", (&a.0, 0, a.1), (&b.0, b.1, b.1));
        assert!(merged.expect("merge").is_ok());
        state.refresh_view(bytes).expect("refresh");
        let (a, b) = (
            paragraph(&state, 0, 0),
            paragraph(&state, last_row, last_col),
        );
        let rich = state
            .copy_rich((&a.0, 0, a.1), (&b.0, b.1, b.1))
            .expect("rich");
        assert_eq!(rich["lines"].as_array().map(Vec::len), Some(1));
        let last = state.session.model.blocks.len() - 1;
        state.set_caret(last, 0);
        state.paste_text(None, "", Some(&rich)).expect("paste");
        state.refresh_view(bytes).expect("refresh");
        let (from, to) = (&state.session.model.blocks[at], table_at(&state, at + 1));
        let to = &state.session.model.blocks[to];
        assert_eq!(bare(&from["rows"]), bare(&to["rows"]));
        for key in [
            "style",
            "borders",
            "grid",
            "look",
            "rowProperties",
            "widthTwips",
        ] {
            assert_eq!(from[key], to[key], "{key}");
        }
        state.dispatch_chrome("edit.undo").expect("undo");
        state.refresh_view(bytes).expect("refresh");
        // One column of two rows; and text before the table brings whole rows with it.
        let (a, b) = (paragraph(&state, 0, 1), paragraph(&state, 2, 1));
        let column = state
            .copy_rich((&a.0, 0, a.1), (&b.0, b.1, b.1))
            .expect("rich");
        let cells = |rich: &Value, n: usize| {
            let rows = rich["lines"][n]["table"]["rows"].as_array().cloned();
            rows.map(|r| {
                r.iter()
                    .map(|r| r.as_array().map_or(0, Vec::len))
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(cells(&column, 0), Some(vec![1, 1, 1]));
        let before = state.session.model.blocks[at - 1]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let both = state
            .copy_rich((&before, 0, 9), (&a.0, a.1, a.1))
            .expect("rich");
        assert!(both["lines"][0]["runs"].is_array());
        assert_eq!(cells(&both, 1), Some(vec![last_col + 1]));
    }

    #[test]
    fn copy_and_paste_keep_the_look_in_the_saved_file_as_one_undo_step() {
        // Catches: Ctrl+C and Ctrl+V in a document losing bold (the clipboard carried plain text), the look counted as a
        // second undo step, or an undo that leaves the saved file changed.
        let bytes = fixture_bytes();
        let mut state = doc_state();
        let saved = state.save_bytes(&bytes).unwrap();
        let (id0, id1) = (block_id_at(&state, 0), block_id_at(&state, 1));
        let t0 = para_texts(&state)[0].chars().count();
        state
            .format_selection("home.bold", (&id0, 0, t0), (&id0, 4, t0))
            .unwrap()
            .unwrap();
        let rich = state.copy_rich((&id0, 0, t0), (&id0, 6, t0)).expect("rich");
        assert_eq!(rich["lines"][0]["runs"][0]["text"], "Page");
        let t1 = para_texts(&state)[1].chars().count();
        let steps = done_len(&state);
        state
            .paste_text(Some(((&id1, t1, t1), (&id1, t1, t1))), "", Some(&rich))
            .unwrap();
        assert_eq!(done_len(&state), steps + 1);
        let runs = state.edit.as_ref().unwrap().session.host.blocks[1]["runs"].clone();
        let bold: Vec<_> = runs
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["bold"] == true)
            .collect();
        assert_eq!(
            (bold.len(), &bold[0]["text"]),
            (1, &serde_json::json!("Page"))
        );
        state.dispatch_chrome("edit.undo").expect("undo");
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(state.save_bytes(&bytes).unwrap(), saved);
    }

    #[test]
    fn a_pasted_table_is_saved_and_the_caret_lands_after_it() {
        // Catches: cells copied in Excel missing from the saved file, the caret left inside or before the new table so that
        // the next key goes to the wrong place, or more than one undo step for the paste.
        let bytes = fixture_bytes();
        let mut state = doc_state();
        let saved = state.save_bytes(&bytes).unwrap();
        let id0 = block_id_at(&state, 0);
        let before = para_texts(&state);
        let t0 = before[0].chars().count();
        let had = state.edit.as_ref().unwrap().session.host.blocks.len();
        let cell =
            |t: &str| serde_json::json!([{ "runs": [{ "text": t, "look": { "bold": true } }] }]);
        let rich = serde_json::json!({ "lines": [{ "table": { "rows": [[cell("Q1"), cell("Q2")], [cell("1"), cell("2")]] } }] });
        state
            .paste_text(Some(((&id0, 4, t0), (&id0, 4, t0))), "Q1\tQ2", Some(&rich))
            .unwrap();
        assert_eq!(done_len(&state), 1);
        let blocks = state.edit.as_ref().unwrap().session.host.blocks.clone();
        assert_eq!(
            (&blocks[1]["type"], blocks.len()),
            (&serde_json::json!("table"), had + 2)
        );
        assert_eq!(caret_bid(&mut state), block_id_at(&state, 2));
        assert_eq!(state.caret_json().unwrap()[1], 0);
        state.refresh_view(&bytes).unwrap();
        let again = state.save_bytes(&bytes).unwrap();
        let mut pkg = nitro_xml::opc::opc::Package::open(&again).expect("reopen");
        let xml = pkg.text("word/document.xml").unwrap().unwrap().to_owned();
        assert!(xml.contains("<w:tbl>") && xml.contains("Q2"), "{xml}");
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(state.save_bytes(&bytes).unwrap(), saved);
    }

    #[test]
    fn catches_paste_over_a_cross_paragraph_selection_keeping_the_old_text() {
        // Catches: pasting over a selection that spans paragraphs leaving part of the selected
        // text or joining the wrong paragraphs, or recording more than one undo step.
        let bytes = fixture_bytes();
        let mut state = doc_state();
        let before = para_texts(&state);
        let saved_before = state.save_bytes(&bytes).unwrap();
        let (id0, id2) = (block_id_at(&state, 0), block_id_at(&state, 2));
        let t0 = before[0].chars().count();
        let t2 = before[2].chars().count();
        // From after "Page 1 " in paragraph 0 to 2 chars into paragraph 2.
        let sel = Some(((id0.as_str(), 7, t0), (id2.as_str(), 2, t2)));
        state.paste_text(sel, "X\nY", None).unwrap();
        let after = para_texts(&state);
        let tail: String = before[2].chars().skip(2).collect();
        assert_eq!(after[0], "Page 1 X");
        assert_eq!(after[1], format!("Y{tail}"));
        assert_eq!(after.len(), before.len() - 1);
        assert_eq!(done_len(&state), 1);
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(state.save_bytes(&bytes).unwrap(), saved_before);
    }

    #[test]
    fn catches_an_edit_saved_as_the_untouched_package_or_a_view_change_saved_as_an_edit() {
        // Catches: a real edit (property, comment, tracked change and its accept) saved as the
        // original bytes because only view state looked dirty, and view-only state (zoom, active
        // page, review display mode) or an undo back to clean being written as an edit.
        let bytes = fixture_bytes();
        let mut state = doc_state();
        let clean = state.save_bytes(&bytes).unwrap();
        state.set_zoom(150.0);
        state.set_active_page(1).unwrap();
        state.dispatch_chrome("review.view-simple").unwrap();
        state.dispatch_chrome("review.comments-off").unwrap();
        assert_eq!(state.save_bytes(&bytes).unwrap(), clean, "view state only");

        let reopen = |saved: &[u8]| {
            let mut r = DocxState::open(saved).unwrap();
            r.ensure_edit(saved).unwrap();
            r
        };
        let id0 = block_id_at(&state, 0);
        let n = para_texts(&state)[0].chars().count();
        // Property change.
        let word = ((id0.as_str(), 7, n), (id0.as_str(), 11, n));
        assert!(matches!(
            state.format_selection("home.bold", word.0, word.1),
            Some(Ok(_))
        ));
        let saved = state.save_bytes(&bytes).unwrap();
        assert_ne!(saved, clean);
        let runs = reopen(&saved).edit.as_ref().unwrap().session.host.blocks[0]["runs"].clone();
        assert!(runs
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["bold"].as_bool() == Some(true)));
        state.dispatch_chrome("edit.undo").unwrap();
        assert_eq!(
            state.save_bytes(&bytes).unwrap(),
            clean,
            "undo back to clean"
        );
        // Comment.
        let arg = serde_json::json!({"op":"add","author":"Ada","text":"note",
            "range":{"start":{"paragraph":id0,"offset":0},"end":{"paragraph":id0,"offset":4}}});
        state.comment_op(&arg.to_string()).unwrap();
        let saved = state.save_bytes(&bytes).unwrap();
        let threads = reopen(&saved).comments_json()["comments"].clone();
        assert_eq!(threads.as_array().unwrap().len(), 1, "{threads}");
        state.dispatch_chrome("edit.undo").unwrap();
        assert_eq!(state.save_bytes(&bytes).unwrap(), clean, "comment undone");
        // Tracked insertion, then its acceptance.
        state.dispatch_chrome("review.author=Ada").unwrap();
        state.dispatch_chrome("review.track-on").unwrap();
        state.paste_text(None, "zzq", None).unwrap();
        let saved = state.save_bytes(&bytes).unwrap();
        assert!(
            zip_document_xml(&saved).contains("<w:ins "),
            "tracked insertion"
        );
        // The reopened package carries the revision; accepting it rewrites the document.
        let mut reopened = reopen(&saved);
        reopened.dispatch_chrome("review.accept-all").unwrap();
        let accepted = reopened.save_bytes(&saved).unwrap();
        let xml = zip_document_xml(&accepted);
        assert!(
            xml.contains("zzq") && !xml.contains("<w:ins "),
            "accepted insertion is plain text"
        );
    }

    #[test]
    fn catches_tracked_paste_not_being_one_insertion_with_the_selection_struck() {
        // Catches: a tracked paste writing plain text with no w:ins, losing the struck selection,
        // or splitting the insertion into one revision per line.
        let bytes = fixture_bytes();
        let mut state = doc_state();
        state.dispatch_chrome("review.author=Ada").unwrap();
        state.dispatch_chrome("review.track-on").unwrap();
        // The toggle itself is saved (w:trackRevisions); one undo only removes the paste.
        let saved_before = state.save_bytes(&bytes).unwrap();
        let id0 = block_id_at(&state, 0);
        let t0 = para_texts(&state)[0].chars().count();
        // Select "seed" in "Page 1 seed=4".
        let sel = Some(((id0.as_str(), 7, t0), (id0.as_str(), 11, t0)));
        state.paste_text(sel, "one\ntwo", None).unwrap();
        assert_eq!(done_len(&state), 1);
        let saved = state.save_bytes(&bytes).unwrap();
        let reopened = DocxState::open(&saved).unwrap();
        let blocks = &reopened.session.model.blocks;
        let kinds = |i: usize| -> Vec<(String, String)> {
            blocks[i]["runs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| {
                    (
                        r["revision"]["kind"].as_str().unwrap_or("").to_owned(),
                        r["text"].as_str().unwrap_or("").to_owned(),
                    )
                })
                .collect()
        };
        assert!(
            kinds(0).contains(&("insert".into(), "one".into())),
            "{:?}",
            kinds(0)
        );
        assert!(
            kinds(1).iter().any(|(k, t)| k == "insert" && t == "two"),
            "{:?}",
            kinds(1)
        );
        let all: Vec<_> = (0..2).flat_map(kinds).collect();
        assert!(all.contains(&("delete".into(), "seed".into())), "{all:?}");
        // Word: the struck selection first, the insertion after it, the caret after the insertion.
        let k0 = kinds(0);
        let del = k0.iter().position(|e| e.0 == "delete" && e.1 == "seed");
        let ins = k0.iter().position(|e| e.0 == "insert" && e.1 == "one");
        assert!(del < ins, "deleted text comes before the insertion: {k0:?}");
        assert_eq!(caret_bid(&mut state), block_id_at(&state, 1));
        assert_eq!(
            state.caret_json().unwrap()[1],
            3,
            "caret ends the insertion"
        );
        state.dispatch_chrome("edit.undo").unwrap();
        assert_eq!(
            state.save_bytes(&bytes).unwrap(),
            saved_before,
            "one undo removes the tracked paste"
        );
    }

    #[test]
    fn catches_paste_accepting_invalid_arguments() {
        // Catches: an empty, control-only or half-specified paste changing the document or
        // recording history instead of being refused with its code.
        let mut state = doc_state();
        for text in ["", "\u{0}\u{1b}"] {
            let err = state.paste_text(None, text, None).unwrap_err();
            assert!(err.starts_with("paste_bad_argument: "), "{err}");
        }
        let edit = state.edit.as_mut().unwrap();
        let half =
            serde_json::json!({ "blockIndex": 0, "offset": 0, "text": "x", "endBlockIndex": 1 });
        let err = edit.dispatch_command("pasteText", &half).unwrap_err();
        assert!(err.to_string().contains("paste_bad_argument"), "{err}");
        let past_end = serde_json::json!({ "blockIndex": 0, "offset": 999, "text": "x" });
        let err = edit.dispatch_command("pasteText", &past_end).unwrap_err();
        assert!(err.to_string().contains("paste_bad_range"), "{err}");
        assert_eq!(done_len(&state), 0, "a refused paste leaves no history");
    }

    #[test]
    fn catches_tracked_paste_over_paragraphs_ordering_or_caret() {
        // Catches: a tracked paste over a multi-paragraph selection putting the insertion before
        // the struck text, or leaving the caret inside the struck range instead of after the paste.
        let bytes = fixture_bytes();
        let mut state = doc_state();
        state.dispatch_chrome("review.track-on").unwrap();
        let before = para_texts(&state);
        let (id0, id1) = (block_id_at(&state, 0), block_id_at(&state, 1));
        let (t0, t1) = (before[0].chars().count(), before[1].chars().count());
        let sel = Some(((id0.as_str(), 7, t0), (id1.as_str(), 3, t1)));
        state.paste_text(sel, "NEW", None).unwrap();
        assert_eq!(done_len(&state), 1);
        let reopened = DocxState::open(&state.save_bytes(&bytes).unwrap()).unwrap();
        let runs: Vec<(String, String)> = reopened.session.model.blocks[0]["runs"]
            .as_array()
            .unwrap()
            .iter()
            .chain(reopened.session.model.blocks[1]["runs"].as_array().unwrap())
            .map(|r| {
                (
                    r["revision"]["kind"].as_str().unwrap_or("").to_owned(),
                    r["text"].as_str().unwrap_or("").to_owned(),
                )
            })
            .collect();
        let ins = runs.iter().position(|r| r.1 == "NEW").expect("NEW pasted");
        assert!(
            runs[..ins].iter().any(|r| r.0 == "delete"),
            "struck text precedes the insertion: {runs:?}"
        );
        assert!(runs[ins..]
            .iter()
            .all(|r| r.0 != "delete" || r.1.is_empty()));
        let k = state.caret_json().unwrap();
        let tail: String = before[1].chars().skip(3).collect();
        let at = para_texts(&state)
            .iter()
            .position(|t| t.ends_with(&format!("NEW{tail}")))
            .expect("paragraph holding the paste");
        assert_eq!(k[0], block_id_at(&state, at));
        let shown = para_texts(&state)[at].chars().count();
        assert_eq!(k[1], shown - tail.chars().count(), "caret right after NEW");
    }

    #[test]
    fn catches_paste_control_chars_dropped_silently_or_written_as_invalid_xml() {
        // Catches: VT/FF/NUL in pasted text being lost without a trace or reaching document.xml
        // (a NUL or VT in w:t makes Word refuse the file); Word maps VT to a line break and FF to
        // a page break.
        let bytes = fixture_bytes();
        let mut state = doc_state();
        let (_, removed) = state.paste_text(None, "a\u{B}b\u{C}c\0d", None).unwrap();
        assert_eq!(removed, 1, "only the NUL is removed and counted");
        let runs = state.edit.as_ref().unwrap().session.host.blocks[0]["runs"].clone();
        let flat: Vec<(String, String)> = runs
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["text"].as_str().unwrap().to_owned(),
                    r["break"].as_str().unwrap_or("").to_owned(),
                )
            })
            .collect();
        let text: String = flat.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(text, "Page 1 a\nbcdseed=4");
        let at = flat
            .iter()
            .position(|r| r.1 == "page")
            .expect("page break run");
        let before: String = flat[..at].iter().map(|r| r.0.as_str()).collect();
        assert_eq!(before, "Page 1 a\nb", "the page break sits between b and c");
        assert_eq!(
            state.caret_json().unwrap()[1],
            12,
            "caret after the pasted text"
        );
        let saved = state.save_bytes(&bytes).unwrap();
        let xml = zip_document_xml(&saved);
        assert!(
            xml.contains("<w:br w:type=\"page\"/>") && xml.contains("<w:br/>"),
            "{xml}"
        );
        assert!(!xml.contains('\u{B}') && !xml.contains('\0'));
    }
}

#[cfg(test)]
mod comment_save_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_comment_keeps_the_other_paragraphs_as_they_were() {
        // Catches: addComment or deleteComment on a just-opened document changing the runs before
        // the writer's snapshot of the original model, so the save rebuilt every paragraph from
        // scratch and refused any paragraph holding a hyperlink ("a link that is not in the file").
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/agent-generated/python-docx.docx");
        let bytes = std::fs::read(&path).expect("python-docx.docx fixture");
        for second in [None, Some(r#"{"command":"deleteComment","id":"0"}"#)] {
            let mut state = DocxState::open(&bytes).expect("open");
            state.ensure_edit(&bytes).expect("ensure_edit");
            let add = r#"{"command":"addComment","blockIndex":1,"author":"A","text":"Tighten this","id":"0"}"#;
            state
                .apply_raw_edit_and_refresh(add, &bytes)
                .expect("a comment on p1 saves though p2 holds a link");
            if let Some(del) = second {
                state
                    .apply_raw_edit_and_refresh(del, &bytes)
                    .expect("deleting it saves too");
            }
            let saved = state.save_bytes(&bytes).expect("save");
            let mut pkg = nitro_xml::opc::opc::Package::open(&saved).expect("reopen");
            let xml = pkg.text("word/document.xml").unwrap().unwrap().to_owned();
            assert!(
                xml.contains(r#"<w:hyperlink r:id="rId9">"#),
                "p2's link is the file's own: {xml}"
            );
            assert_eq!(xml.contains("commentRangeStart"), second.is_none(), "{xml}");
        }
    }
}

#[cfg(test)]
mod refused_edit_tests {
    use super::*;
    use std::path::Path;

    /// The fixture with paragraph 2's hyperlink swapped for a smart tag, which the writer still
    /// cannot rewrite.
    fn fixture_with_smart_tag() -> Vec<u8> {
        use std::io::{Cursor, Read, Write};
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/agent-generated/python-docx.docx");
        let bytes = std::fs::read(&path).expect("python-docx.docx fixture");
        let mut ar = zip::ZipArchive::new(Cursor::new(bytes)).expect("zip");
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for i in 0..ar.len() {
            let mut e = ar.by_index(i).expect("entry");
            let name = e.name().expect("name").into_owned();
            let mut b = Vec::new();
            e.read_to_end(&mut b).expect("read");
            if name == "word/document.xml" {
                let xml = String::from_utf8(b).expect("utf8");
                let swapped = xml
                    .replace(
                        r#"<w:hyperlink r:id="rId9">"#,
                        r#"<w:smartTag w:uri="urn:schemas-microsoft-com:office:smarttags" w:element="place">"#,
                    )
                    .replace("</w:hyperlink>", "</w:smartTag>");
                assert_ne!(xml, swapped, "the fixture's hyperlink was found");
                b = swapped.into_bytes();
            }
            out.start_file(&name, opts).expect("start");
            out.write_all(&b).expect("write");
        }
        out.finish().expect("finish").into_inner()
    }

    #[test]
    fn a_refused_paragraph_edit_does_not_poison_later_edits() {
        // Catches: one refused setParagraphText (a paragraph holding a smart tag) leaving its change in the model, so every later edit on the handle failed naming that paragraph (#1343).
        let bytes = fixture_with_smart_tag();
        let mut state = DocxState::open(&bytes).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let p2 = r#"{"command":"setParagraphText","blockIndex":2,"text":"X"}"#;
        let p3 = r#"{"command":"setParagraphText","blockIndex":3,"text":"X"}"#;
        let refused = state.apply_raw_edit_and_refresh(p2, &bytes);
        assert!(
            refused.is_err(),
            "p2 holds a smart tag and cannot be rewritten"
        );
        let edit = state.edit.as_ref().expect("edit");
        assert!(
            !edit.session.can_undo() && !edit.session.can_redo(),
            "nothing left in history"
        );
        state
            .apply_raw_edit_and_refresh(p3, &bytes)
            .expect("p3 is plain and saves");
        state
            .save_bytes(&bytes)
            .expect("the saved file keeps p2 as it was");
    }
}
