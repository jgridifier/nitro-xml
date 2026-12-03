// SPDX-License-Identifier: MIT
//! Review tab commands for the docx editor (#628): view mode (All / Simple / No Markup /
//! Original), Accept / Reject at the caret or for the whole document, and Previous / Next change.
//! Accept and Reject go through the core revision commands, so each is one undo step and writes
//! the same XML as Word.

use nitro_xml_docx::edit::revisions;
use nitro_xml_docx::ReviewDisplayMode;
use serde_json::{json, Value};

use crate::docx::DocxState;
use crate::office_edit::OfficeEffect;

/// One tracked change located in the host blocks.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChangeSite {
    pub id: String,
    /// Index into the top-level host blocks, `None` inside a table cell.
    pub block: Option<usize>,
    pub paragraph_id: String,
    /// Byte offset of the change's first run within the paragraph text.
    pub start: usize,
    pub end: usize,
}

fn is_change(rev: &Value) -> bool {
    rev.get("kind").and_then(|k| k.as_str()).is_some()
}

fn push_sites(p: &Value, block: Option<usize>, out: &mut Vec<ChangeSite>) {
    let pid = p
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_owned();
    let mut off = 0usize;
    for run in p
        .get("runs")
        .and_then(|r| r.as_array())
        .into_iter()
        .flatten()
    {
        let len = run.get("text").and_then(|t| t.as_str()).map_or(0, str::len);
        let rev = run
            .get("revision")
            .filter(|r| is_change(r))
            .or_else(|| run.get("formatRevision").filter(|r| is_change(r)));
        if let Some(rev) = rev {
            out.push(ChangeSite {
                id: rev
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("0")
                    .to_owned(),
                block,
                paragraph_id: pid.clone(),
                start: off,
                end: off + len,
            });
        }
        off += len;
    }
}

/// Every run-level tracked change in document order (consecutive runs of one change merge).
pub(crate) fn change_sites(blocks: &[Value]) -> Vec<ChangeSite> {
    let mut raw = Vec::new();
    for (bi, block) in blocks.iter().enumerate() {
        match block.get("type").and_then(|t| t.as_str()) {
            Some("paragraph") => push_sites(block, Some(bi), &mut raw),
            Some("table") => {
                for row in block
                    .get("rows")
                    .and_then(|r| r.as_array())
                    .into_iter()
                    .flatten()
                {
                    for cell in row.as_array().into_iter().flatten() {
                        for p in cell
                            .get("paragraphs")
                            .and_then(|p| p.as_array())
                            .into_iter()
                            .flatten()
                        {
                            push_sites(p, None, &mut raw);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut out: Vec<ChangeSite> = Vec::new();
    for s in raw {
        match out.last_mut() {
            Some(last)
                if last.id == s.id
                    && last.paragraph_id == s.paragraph_id
                    && last.end == s.start =>
            {
                last.end = s.end;
            }
            _ => out.push(s),
        }
    }
    out
}

impl DocxState {
    /// `review.*` chrome commands. `None` when `id` is not a review command.
    pub(crate) fn dispatch_review(&mut self, id: &str) -> Option<Result<OfficeEffect, String>> {
        let mode = match id {
            "review.view-all" => Some(ReviewDisplayMode::All),
            "review.view-simple" => Some(ReviewDisplayMode::Simple),
            "review.view-final" => Some(ReviewDisplayMode::Final),
            "review.view-original" => Some(ReviewDisplayMode::Original),
            _ => None,
        };
        if let Some(mode) = mode {
            self.session.review_mode = mode;
            self.session.review_markup = true;
            return Some(Ok(OfficeEffect::Applied));
        }
        Some(match id {
            "review.accept-all" => self.resolve_all("acceptAllRevisions", true),
            "review.reject-all" => self.resolve_all("rejectAllRevisions", false),
            "review.accept" => self.resolve_at_caret("acceptRevision"),
            "review.reject" => self.resolve_at_caret("rejectRevision"),
            "review.next" => self.step_change(true),
            "review.prev" => self.step_change(false),
            _ => return None,
        })
    }

    fn run_core(&mut self, command: &str, args: Value) -> Result<OfficeEffect, String> {
        let edit = self.edit.as_mut().ok_or("no edit session")?;
        edit.dispatch_command(command, &args)
            .map_err(|e| e.to_string())?;
        Ok(OfficeEffect::Applied)
    }

    fn sites(&self) -> Vec<ChangeSite> {
        self.edit
            .as_ref()
            .map(|e| change_sites(&e.session.host.blocks))
            .unwrap_or_default()
    }

    /// Index of the change under the caret, or the first one after it.
    fn current_change(&mut self, sites: &[ChangeSite]) -> Option<usize> {
        let (bi, off, _) = self.caret_paragraph()?;
        let pid = self
            .edit
            .as_ref()?
            .session
            .host
            .blocks
            .get(bi)?
            .get("id")?
            .as_str()?
            .to_owned();
        let on = sites
            .iter()
            .position(|s| s.paragraph_id == pid && s.start <= off && off < s.end.max(s.start + 1))
            .or_else(|| {
                sites
                    .iter()
                    .rposition(|s| s.paragraph_id == pid && s.end == off && s.end > s.start)
            });
        if on.is_some() {
            return on;
        }
        // Not on a change: the next one in document order (Word accepts the next change).
        let at = sites.iter().rposition(|s| {
            s.block.is_some_and(|b| b <= bi) && !(s.paragraph_id == pid && s.start >= off)
        });
        let after = at.map_or(0, |i| i + 1);
        (after < sites.len()).then_some(after)
    }

    /// Refuse a resolution that could not be saved faithfully, before the model changes.
    fn check_resolvable(&mut self, ids: &[String], accept: bool) -> Result<(), String> {
        let edit = self.edit.as_mut().ok_or("no edit session")?;
        match revisions::resolution_blocker(&mut edit.session.host, ids, accept) {
            Some(why) => Err(why),
            None => Ok(()),
        }
    }

    fn resolve_all(&mut self, command: &str, accept: bool) -> Result<OfficeEffect, String> {
        let ids = {
            let edit = self.edit.as_ref().ok_or("no edit session")?;
            revisions::all_revision_ids(&edit.session.host.blocks)
        };
        if ids.is_empty() {
            return Err("no tracked changes".into());
        }
        let mut with_all = ids;
        with_all.push(nitro_xml_docx::write::revisions::ALL_REVISIONS.to_owned());
        self.check_resolvable(&with_all, accept)?;
        self.run_core(command, Value::Null)
    }

    fn resolve_at_caret(&mut self, command: &str) -> Result<OfficeEffect, String> {
        let sites = self.sites();
        let i = self
            .current_change(&sites)
            .ok_or("no tracked change to resolve")?;
        let id = sites[i].id.clone();
        let ids = {
            let edit = self.edit.as_ref().ok_or("no edit session")?;
            revisions::linked_revision_ids(&edit.session.host.blocks, &id)
        };
        self.check_resolvable(&ids, command == "acceptRevision")?;
        self.run_core(command, json!({ "id": id }))
    }

    fn step_change(&mut self, forward: bool) -> Result<OfficeEffect, String> {
        let sites: Vec<ChangeSite> = self
            .sites()
            .into_iter()
            .filter(|s| s.block.is_some())
            .collect();
        if sites.is_empty() {
            return Err("no tracked changes".into());
        }
        let (bi, off, _) = self.caret_paragraph().ok_or("no caret")?;
        let pos = |s: &ChangeSite| (s.block.unwrap_or(0), s.start);
        let target = if forward {
            sites
                .iter()
                .find(|s| pos(s) > (bi, off))
                .unwrap_or(&sites[0])
        } else {
            sites
                .iter()
                .rev()
                .find(|s| pos(s) < (bi, off))
                .unwrap_or(&sites[sites.len() - 1])
        };
        self.set_caret(target.block.unwrap_or(0), target.start);
        Ok(OfficeEffect::Applied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn delins() -> (DocxState, Vec<u8>) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/real/docx/poi-delins.docx");
        let bytes = std::fs::read(path).expect("poi-delins fixture");
        let mut state = DocxState::open(&bytes).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        (state, bytes)
    }

    fn count(state: &DocxState) -> usize {
        state.sites().len()
    }

    #[test]
    fn catches_accept_all_leaving_revisions_or_costing_more_than_one_undo_step() {
        // Catches: Accept All not clearing every w:ins/w:del, or splitting into several undo steps.
        let (mut state, _) = delins();
        assert!(count(&state) > 0, "fixture should carry tracked changes");
        let before = state.edit.as_ref().unwrap().session.history.done().len();
        state
            .dispatch_chrome("review.accept-all")
            .expect("accept all");
        assert_eq!(count(&state), 0);
        assert_eq!(
            state.edit.as_ref().unwrap().session.history.done().len(),
            before + 1
        );
        state.dispatch_chrome("edit.undo").expect("undo");
        assert!(count(&state) > 0, "one undo restores every change");
    }

    #[test]
    fn catches_accept_at_caret_resolving_the_wrong_or_every_change() {
        // Catches: Accept resolving all changes (or none) instead of the one at the caret.
        let (mut state, _) = delins();
        let sites = state.sites();
        let first = sites
            .iter()
            .find(|s| s.block.is_some())
            .expect("body change")
            .clone();
        let distinct = sites
            .iter()
            .map(|s| s.id.clone())
            .collect::<std::collections::BTreeSet<_>>();
        state.set_caret(first.block.unwrap(), first.start);
        state
            .dispatch_chrome("review.reject")
            .expect("reject at caret");
        let left = state
            .sites()
            .iter()
            .map(|s| s.id.clone())
            .collect::<std::collections::BTreeSet<_>>();
        assert!(
            !left.contains(&first.id),
            "the change under the caret is gone"
        );
        assert_eq!(
            left.len() + 1,
            distinct.len(),
            "exactly one change resolved"
        );
    }

    #[test]
    fn catches_review_mode_reverting_to_all_after_the_view_refresh() {
        // Catches: refresh_view reopening the package and dropping the chosen Review view.
        let (mut state, bytes) = delins();
        state.dispatch_chrome("review.view-original").expect("mode");
        state.refresh_view(&bytes).expect("refresh");
        assert_eq!(
            state.session.review_mode,
            nitro_xml_docx::ReviewDisplayMode::Original
        );
    }

    #[test]
    fn catches_resolved_changes_failing_to_save_or_leaving_markup_in_the_file() {
        // Catches: Accept/Reject on a paragraph with w:ins/w:del hitting "unsupported inline content" at save, or the saved XML keeping resolved markup.
        let (mut state, bytes) = delins();
        let before = state.sites().len();
        state
            .dispatch_chrome("review.accept-all")
            .expect("accept all");
        let saved = state.save_bytes(&bytes).expect("save after accept all");
        let xml = nitro_xml_docx::read_package(&saved)
            .unwrap()
            .model
            .source_document_xml
            .unwrap_or_default();
        assert!(
            !xml.contains("<w:ins ") && !xml.contains("<w:del "),
            "resolved markup left in the saved file"
        );
        let reopened = DocxState::open(&saved).expect("reopen");
        assert!(change_sites(&reopened.session.model.blocks).is_empty());
        assert!(before > 0);

        let (mut state, bytes) = delins();
        let first = state
            .sites()
            .into_iter()
            .find(|s| s.block.is_some())
            .unwrap();
        state.set_caret(first.block.unwrap(), first.start);
        state.dispatch_chrome("review.reject").expect("reject one");
        let saved = state.save_bytes(&bytes).expect("save after reject");
        let reopened = DocxState::open(&saved).expect("reopen");
        assert_eq!(
            change_sites(&reopened.session.model.blocks).len() + 1,
            before,
            "exactly one change resolved in the saved file"
        );
    }

    #[test]
    fn catches_markup_refresh_before_editing_breaking_later_resolution() {
        // Catches: the frame's initial review-view refresh (viewer, no edit session) leaving the state unable to resolve changes afterwards.
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/real/docx/poi-delins.docx");
        let bytes = std::fs::read(path).unwrap();
        let mut state = DocxState::open(&bytes).unwrap();
        state.session.review_markup = true;
        state.refresh_view(&bytes).expect("refresh");
        state.ensure_edit(&bytes).expect("edit");
        state
            .dispatch_chrome("review.accept-all")
            .expect("accept all");
        assert!(state.sites().is_empty());
    }
}
