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

/// Longest `text` excerpt a revision row carries (code points).
const EXCERPT_CHARS: usize = 200;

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

/// ISO 8601 UTC without milliseconds, as Word writes `w:date`.
pub(crate) fn now_iso() -> String {
    #[cfg(target_arch = "wasm32")]
    {
        let s: String = js_sys::Date::new_0().to_iso_string().into();
        format!("{}Z", &s[..19.min(s.len())])
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        "2026-01-01T00:00:00Z".to_owned()
    }
}

impl DocxState {
    /// Tracked changes for the Reviewing Pane and `getRevisions()`: one row per change, in document
    /// order, with author, date, kind, an excerpt of the affected text, the block to jump to, the
    /// reviewer colour and the change's code-point span (`start`..`end` of `chars`) inside its paragraph.
    /// Paragraph-mark revisions (`paragraphMark: true`, text `\u{b6}`) and paragraph formatting
    /// changes (`paragraphChange`) are listed so Accept / Reject by id reaches every revision
    /// Accept All does.
    pub(crate) fn review_changes_json(&self) -> Value {
        let blocks: &[Value] = match &self.edit {
            Some(e) => &e.session.host.blocks,
            None => &self.session.model.blocks,
        };
        let row = |rev: &Value, text: &str, bid: &str, pid: &str, start: usize, end: usize| {
            let author = rev.get("author").and_then(|v| v.as_str()).unwrap_or("");
            json!({
                "id": rev.get("id").and_then(|v| v.as_str()).unwrap_or("0"),
                "kind": rev.get("kind"),
                "author": author,
                "date": rev.get("date"),
                "text": text,
                "bid": bid,
                "pid": pid,
                "start": start,
                "end": end,
                "paragraphMark": false,
                "color": nitro_xml_docx::review_markup::author_color(author),
            })
        };
        let mut rows: Vec<Value> = Vec::new();
        for block in blocks {
            let one = std::slice::from_ref(block);
            let bid = block.get("id").and_then(|v| v.as_str()).unwrap_or("");
            for p in nitro_xml_docx::review_markup::paragraph_refs(one) {
                let pid = p.get("id").and_then(|v| v.as_str()).unwrap_or(bid);
                let first = rows.len();
                let runs: &[Value] = p
                    .get("runs")
                    .and_then(|r| r.as_array())
                    .map_or(&[], |a| a.as_slice());
                if let Some(rev) = p.get("formatRevision").filter(|r| is_change(r)) {
                    let all: String = runs
                        .iter()
                        .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
                        .collect();
                    rows.push(row(rev, &all, bid, pid, 0, all.chars().count()));
                }
                let mut off = 0usize;
                for run in runs {
                    let text = run.get("text").and_then(|t| t.as_str()).unwrap_or("");
                    let len = text.chars().count();
                    for rev in [run.get("revision"), run.get("formatRevision")]
                        .into_iter()
                        .flatten()
                        .filter(|r| is_change(r))
                    {
                        let id = rev.get("id").and_then(|v| v.as_str()).unwrap_or("0");
                        if let Some(last) = rows.last_mut() {
                            if last["id"] == id && last["pid"] == pid && last["end"] == off {
                                let t = format!("{}{}", last["text"].as_str().unwrap_or(""), text);
                                last["text"] = json!(t);
                                last["end"] = json!(off + len);
                                continue;
                            }
                        }
                        rows.push(row(rev, text, bid, pid, off, off + len));
                    }
                    off += len;
                }
                if let Some(rev) = p.get("markRevision").filter(|r| is_change(r)) {
                    let mut r = row(rev, "\u{b6}", bid, pid, off, off);
                    r["paragraphMark"] = json!(true);
                    rows.push(r);
                }
                // The painted line also counts its list number; the length tells the two apart.
                for r in &mut rows[first..] {
                    r["chars"] = json!(off);
                }
            }
        }
        for r in &mut rows {
            let t = r["text"].as_str().unwrap_or("");
            if t.chars().count() > EXCERPT_CHARS {
                let cut: String = t.chars().take(EXCERPT_CHARS).collect();
                r["text"] = json!(format!("{cut}\u{2026}"));
            }
        }
        json!(rows)
    }

    pub(crate) fn tracking_on(&self) -> bool {
        self.edit
            .as_ref()
            .is_some_and(|e| e.session.host.tracking.is_some())
    }

    /// Track Changes as the user sees it: the edit session's mode, else the file's own
    /// `w:trackRevisions` (#1073).
    pub(crate) fn tracking_setting(&self) -> bool {
        match &self.edit {
            Some(e) => e.session.host.tracking.is_some(),
            None => self.session.model.track_changes == Some(true),
        }
    }

    /// Re-stamp the tracked-edit date before an edit (the core has no clock).
    pub(crate) fn stamp_track_date(&mut self) {
        if let Some(t) = self
            .edit
            .as_mut()
            .and_then(|e| e.session.host.tracking.as_mut())
        {
            t.date = now_iso();
        }
    }

    fn set_tracking(&mut self, on: bool) -> Result<OfficeEffect, String> {
        let author = if self.review_author.is_empty() {
            "Author".to_owned()
        } else {
            self.review_author.clone()
        };
        let edit = self.edit.as_mut().ok_or("no edit session")?;
        edit.session.host.track_revisions = Some(on);
        edit.session.host.mark_view_unknown();
        edit.session.host.tracking = on.then(|| nitro_xml_docx::edit::host::Tracking {
            author,
            date: now_iso(),
        });
        // Word marks the document modified on this toggle; it is not an undo step.
        edit.session.history.note_persisted_change();
        Ok(OfficeEffect::Applied)
    }
    /// `home.marks`: show the formatting marks or hide them. It is a way to look at the document, not an edit, so a viewer
    /// has it too. `None` when `id` is another command.
    pub(crate) fn marks_command(&mut self, id: &str) -> Option<Result<OfficeEffect, String>> {
        let on = match id.strip_prefix("home.marks")? {
            "" => !self.session.marks(),
            "=on" => true,
            "=off" => false,
            _ => {
                return Some(Err(
                    "marks_invalid: home.marks takes on, off or nothing".into()
                ))
            }
        };
        self.session.set_marks(on);
        if let Some(story) = self.story_mut() {
            story.session.set_marks(on);
        }
        Some(Ok(OfficeEffect::Applied))
    }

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
            let comments = self.session.review_comments;
            self.session.set_review_options(mode, true, comments);
            return Some(Ok(OfficeEffect::Applied));
        }
        if let Some(name) = id.strip_prefix("review.author=") {
            self.review_author = name.to_owned();
            if let Some(t) = self
                .edit
                .as_mut()
                .and_then(|e| e.session.host.tracking.as_mut())
            {
                t.author = name.to_owned();
            }
            return Some(Ok(OfficeEffect::Applied));
        }
        match id {
            "review.comments-on" | "review.comments-off" => {
                let (mode, markup) = (self.session.review_mode, self.session.review_markup);
                self.session
                    .set_review_options(mode, markup, id == "review.comments-on");
                return Some(Ok(OfficeEffect::Applied));
            }
            _ => {}
        }
        let track = match id {
            "review.track-on" => Some(true),
            "review.track-off" => Some(false),
            "review.track-toggle" => Some(!self.tracking_on()),
            _ => None,
        };
        if let Some(on) = track {
            return Some(self.set_tracking(on));
        }
        Some(match id {
            "review.accept-all" => self.resolve_all("acceptAllRevisions", true),
            "review.reject-all" => self.resolve_all("rejectAllRevisions", false),
            "review.accept" => self.resolve_at_caret("acceptRevision"),
            "review.reject" => self.resolve_at_caret("rejectRevision"),
            _ if id.starts_with("review.accept-id=") => {
                self.resolve_id("acceptRevision", &id["review.accept-id=".len()..])
            }
            _ if id.starts_with("review.reject-id=") => {
                self.resolve_id("rejectRevision", &id["review.reject-id=".len()..])
            }
            "review.next" => self.step_change(true),
            "review.prev" => self.step_change(false),
            _ => return None,
        })
    }

    /// The struck (tracked-deleted) text span the caret sits against: `back` looks at the text
    /// before `off` (Backspace), otherwise at the text after it (Delete).
    pub(crate) fn struck_span(&self, bi: usize, off: usize, back: bool) -> Option<(usize, usize)> {
        let block = self.edit.as_ref()?.session.host.block_at(bi)?;
        let mut pos = 0usize;
        for run in block.get("runs")?.as_array()? {
            let Some(t) = run.get("text").and_then(|t| t.as_str()) else {
                continue;
            };
            let (rs, re) = (pos, pos + t.len());
            pos = re;
            let gone = matches!(
                run.get("revision")
                    .and_then(|r| r.get("kind"))
                    .and_then(|k| k.as_str()),
                Some("delete") | Some("moveFrom")
            );
            let hit = if back {
                rs < off && off <= re
            } else {
                rs <= off && off < re
            };
            if gone && hit {
                return Some((rs, re));
            }
        }
        None
    }

    /// Validate a host `acceptRevision` / `rejectRevision` / `acceptAll` / `rejectAll` before it runs
    /// and name the chrome command that performs it. Errors are `(NitroError code, message)`:
    /// `revision_not_found`, `no_revisions`, `revision_unresolvable` (a paragraph-mark revision that
    /// cannot be saved faithfully, e.g. at a table boundary).
    pub(crate) fn review_precheck(
        &mut self,
        accept: bool,
        id: Option<&str>,
    ) -> Result<String, (&'static str, String)> {
        let edit = self
            .edit
            .as_mut()
            .ok_or(("open_failed", "no edit session".to_owned()))?;
        let (ids, cmd) = match id {
            Some(id) => {
                let ids = revisions::linked_revision_ids(&edit.session.host.blocks, id);
                if !revisions::has_revision(&edit.session.host.blocks, id) {
                    return Err((
                        "revision_not_found",
                        format!("No revision with id {id} was found."),
                    ));
                }
                let verb = if accept { "accept" } else { "reject" };
                (ids, format!("review.{verb}-id={id}"))
            }
            None => {
                let mut ids = revisions::all_revision_ids(&edit.session.host.blocks);
                if ids.is_empty() {
                    return Err((
                        "no_revisions",
                        "The document has no tracked changes.".into(),
                    ));
                }
                ids.push(nitro_xml_docx::write::revisions::ALL_REVISIONS.to_owned());
                let verb = if accept { "accept" } else { "reject" };
                (ids, format!("review.{verb}-all"))
            }
        };
        match revisions::resolution_blocker(&mut edit.session.host, &ids, accept) {
            Some(why) => Err(("revision_unresolvable", why)),
            None => Ok(cmd),
        }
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
        self.resolve_id(command, &id)
    }

    /// Accept or reject one change by revision id (Reviewing Pane item).
    fn resolve_id(&mut self, command: &str, id: &str) -> Result<OfficeEffect, String> {
        let id = id.to_owned();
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

#[cfg(test)]
mod tracked_tests {
    use super::*;
    use std::path::Path;

    fn flat_doc() -> (DocxState, Vec<u8>) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/docx/pages_10.docx");
        let bytes = std::fs::read(path).expect("pages_10.docx");
        let mut state = DocxState::open(&bytes).expect("open");
        state.ensure_edit(&bytes).expect("edit");
        (state, bytes)
    }

    fn settings_of(bytes: &[u8]) -> Option<String> {
        let mut pkg = nitro_xml::opc::opc::Package::open(bytes).unwrap();
        pkg.text("word/settings.xml").unwrap().map(str::to_owned)
    }

    #[test]
    fn catches_track_changes_toggle_not_surviving_save_and_reopen() {
        // Catches: Track Changes on/off living only in the session, so a saved file reopens with the wrong mode or has its other settings rewritten.
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/real/docx/poi-delins.docx");
        let bytes = std::fs::read(path).unwrap();
        let on_xml = settings_of(&bytes).unwrap();
        assert!(on_xml.contains("<w:proofState w:spelling=\"clean\" w:grammar=\"clean\"/><w:trackRevisions/><w:defaultTabStop"));
        let mut state = DocxState::open(&bytes).unwrap();
        assert!(
            state.tracking_setting(),
            "file with w:trackRevisions opens tracked"
        );
        state.ensure_edit(&bytes).unwrap();
        assert!(state.tracking_on());
        // Untouched, and toggled to the value it already had: the package is byte-identical.
        assert_eq!(state.save_bytes(&bytes).unwrap(), bytes);
        state.dispatch_chrome("review.track-on").unwrap();
        assert_eq!(state.save_bytes(&bytes).unwrap(), bytes);
        // Off removes exactly the element.
        state.dispatch_chrome("review.track-off").unwrap();
        let off = state.save_bytes(&bytes).unwrap();
        assert_eq!(
            settings_of(&off).unwrap(),
            on_xml.replacen("<w:trackRevisions/>", "", 1)
        );
        assert!(!DocxState::open(&off).unwrap().tracking_setting());
        // On again restores the schema position, so the original settings come back byte for byte.
        let mut again = DocxState::open(&off).unwrap();
        again.ensure_edit(&off).unwrap();
        assert!(!again.tracking_on());
        again.dispatch_chrome("review.track-on").unwrap();
        let back = again.save_bytes(&off).unwrap();
        assert_eq!(settings_of(&back).unwrap(), on_xml);
        assert!(DocxState::open(&back).unwrap().tracking_setting());
    }

    #[test]
    fn catches_missing_settings_part_losing_the_track_changes_toggle() {
        // Catches: a package with no word/settings.xml silently dropping Track Changes on save instead of creating the part.
        let (_, bytes) = flat_doc();
        let mut w = nitro_xml::opc::write::PackageWriter::open(&bytes).unwrap();
        w.remove("word/settings.xml");
        let bare = w.finish_rebuild().unwrap();
        assert!(settings_of(&bare).is_none());
        let mut state = DocxState::open(&bare).unwrap();
        state.ensure_edit(&bare).unwrap();
        state.dispatch_chrome("review.track-on").unwrap();
        let saved = state.save_bytes(&bare).unwrap();
        assert!(settings_of(&saved).unwrap().contains("<w:trackRevisions/>"));
        assert!(DocxState::open(&saved).unwrap().tracking_setting());
    }

    #[test]
    fn catches_tracked_typing_and_delete_not_writing_ins_del_that_reopen_as_changes() {
        // Catches: Track Changes typing/deleting rewriting the text silently instead of writing w:ins / w:del that Word shows as redlines.
        let (mut state, bytes) = flat_doc();
        state.dispatch_chrome("review.author=Ada").unwrap();
        state.dispatch_chrome("review.track-on").unwrap();
        state.set_caret(0, 4);
        for k in ["X", "Y"] {
            state.type_key(k, false, false, false, false).unwrap();
        }
        state
            .type_key("Backspace", false, false, false, false)
            .unwrap();
        state
            .type_key("Delete", false, false, false, false)
            .unwrap();
        let sites = state.sites();
        assert!(sites.len() >= 2, "an insertion and a deletion: {sites:?}");
        let saved = state.save_bytes(&bytes).expect("tracked edits must save");
        let reopened = DocxState::open(&saved).expect("reopen");
        let revs = change_sites(&reopened.session.model.blocks);
        assert!(!revs.is_empty(), "saved file carries w:ins / w:del");
        let p0 = &reopened.session.model.blocks[0];
        let kinds: Vec<_> = p0["runs"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["revision"]["kind"].as_str().map(str::to_owned))
            .collect();
        assert!(
            kinds.contains(&"insert".to_string()) && kinds.contains(&"delete".to_string()),
            "{kinds:?}"
        );
        assert_eq!(
            p0["runs"][1]["revision"]["author"]
                .as_str()
                .or(p0["runs"][0]["revision"]["author"].as_str()),
            Some("Ada")
        );
    }

    #[test]
    fn catches_tracked_edit_taking_more_than_one_undo_step_per_keystroke_group() {
        // Catches: undoing a tracked typing burst leaving part of the insertion behind.
        let (mut state, _) = flat_doc();
        state.dispatch_chrome("review.track-on").unwrap();
        state.set_caret(0, 4);
        for k in ["a", "b", "c"] {
            state.type_key(k, false, false, false, false).unwrap();
        }
        state.dispatch_chrome("edit.undo").unwrap();
        assert!(
            state.sites().is_empty(),
            "one undo removes the whole typed burst"
        );
    }

    fn fixture(rel: &str) -> (DocxState, Vec<u8>) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures")
            .join(rel);
        let bytes = std::fs::read(path).expect("fixture");
        let mut state = DocxState::open(&bytes).expect("open");
        state.ensure_edit(&bytes).expect("edit");
        (state, bytes)
    }

    /// (text, kind, author) of every run of a block.
    fn runs_of(state: &DocxState, bi: usize) -> Vec<(String, String, String)> {
        let b = &state.edit.as_ref().unwrap().session.host.blocks[bi];
        b["runs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["text"].as_str().unwrap_or("").to_owned(),
                    r["revision"]["kind"].as_str().unwrap_or("").to_owned(),
                    r["revision"]["author"].as_str().unwrap_or("").to_owned(),
                )
            })
            .collect()
    }

    fn reopened_runs(saved: &[u8], bi: usize) -> Vec<(String, String, String)> {
        let mut st = DocxState::open(saved).expect("reopen");
        st.ensure_edit(saved).expect("edit");
        runs_of(&st, bi)
    }

    #[test]
    fn catches_edit_inside_another_authors_insertion_losing_or_merging_their_wrapper() {
        // Catches: typing inside a reviewer's w:ins failing to save, or rewriting their insertion under the wrong author.
        let (mut state, bytes) = fixture("generated/docx/review_two_reviewers.docx");
        let before = runs_of(&state, 0);
        assert!(before
            .iter()
            .any(|r| r.1 == "insert" && r.2 == "Alice Reviewer"));
        state.dispatch_chrome("review.author=Carol").unwrap();
        state.dispatch_chrome("review.track-on").unwrap();
        // "The report was late" is 19 bytes; Alice's insertion "on time" starts there.
        state.set_caret(0, 22);
        state.type_key("Z", false, false, false, false).unwrap();
        let saved = state
            .save_bytes(&bytes)
            .expect("edit inside w:ins must save");
        let after = reopened_runs(&saved, 0);
        let text: String = after.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(text, "The report was lateon Ztime and complete.");
        assert!(
            after
                .iter()
                .any(|r| r.0 == "Z" && r.1 == "insert" && r.2 == "Carol"),
            "{after:?}"
        );
        let alice: String = after
            .iter()
            .filter(|r| r.2 == "Alice Reviewer" && r.1 == "insert")
            .map(|r| r.0.as_str())
            .collect();
        assert_eq!(
            alice, "on time",
            "Alice's insertion split around Carol's, text intact"
        );
        assert!(after
            .iter()
            .any(|r| r.0 == "late" && r.1 == "delete" && r.2 == "Alice Reviewer"));
    }

    #[test]
    fn catches_untracked_edit_inside_insertion_dropping_the_wrapper() {
        // Catches: a plain (untracked) edit inside a tracked insertion unwrapping it, which would silently accept the change.
        let (mut state, bytes) = fixture("generated/docx/review_two_reviewers.docx");
        state.set_caret(0, 22);
        state.type_key("Z", false, false, false, false).unwrap();
        let saved = state.save_bytes(&bytes).expect("save");
        let after = reopened_runs(&saved, 0);
        assert!(
            after
                .iter()
                .any(|r| r.0.contains('Z') && r.1 == "insert" && r.2 == "Alice Reviewer"),
            "{after:?}"
        );
        assert!(after.iter().any(|r| r.0 == "late" && r.1 == "delete"));
    }

    #[test]
    fn catches_tracked_delete_in_anothers_insertion_half_applying_instead_of_refusing() {
        // Catches: a tracked delete over another reviewer's insertion mutating the model before (or instead of) refusing.
        let (mut state, _) = fixture("generated/docx/review_two_reviewers.docx");
        state.dispatch_chrome("review.author=Carol").unwrap();
        state.dispatch_chrome("review.track-on").unwrap();
        let before = runs_of(&state, 0);
        state.set_caret(0, 22);
        let err = state.type_key("Backspace", false, false, false, false);
        assert!(err.is_err(), "refuses deleting inside Alice's insertion");
        assert!(err.unwrap_err().contains("Alice Reviewer"));
        assert_eq!(runs_of(&state, 0), before, "no half-applied state");
    }

    #[test]
    fn catches_tracked_delete_of_plain_text_in_a_redlined_paragraph_not_saving() {
        // Catches: a tracked delete beside existing redlines failing to save or dropping the earlier wrappers.
        let (mut state, bytes) = fixture("generated/docx/review_two_reviewers.docx");
        state.dispatch_chrome("review.author=Carol").unwrap();
        state.dispatch_chrome("review.track-on").unwrap();
        state.set_caret(0, 3);
        state
            .type_key("Backspace", false, false, false, false)
            .unwrap();
        let saved = state.save_bytes(&bytes).expect("save");
        let after = reopened_runs(&saved, 0);
        assert!(
            after.iter().any(|r| r.1 == "delete" && r.2 == "Carol"),
            "{after:?}"
        );
        assert!(after
            .iter()
            .any(|r| r.1 == "insert" && r.2 == "Alice Reviewer"));
        assert!(after
            .iter()
            .any(|r| r.1 == "delete" && r.2 == "Alice Reviewer"));
    }

    #[test]
    fn catches_tracked_edit_in_real_world_redlined_paragraph_not_round_tripping() {
        // Catches: editing a paragraph of the real poi-delins corpus file losing its existing w:ins / w:del on save.
        let (mut state, bytes) = fixture("real/docx/poi-delins.docx");
        let redlined: Vec<usize> = {
            let host = &state.edit.as_ref().unwrap().session.host;
            (0..host.blocks.len())
                .filter(|&i| {
                    host.blocks[i]["runs"]
                        .as_array()
                        .is_some_and(|r| r.iter().any(|x| x.get("revision").is_some()))
                })
                .collect()
        };
        state
            .edit
            .as_mut()
            .unwrap()
            .session
            .host
            .ensure_base_blocks();
        let (safe, unsafe_): (Vec<usize>, Vec<usize>) = redlined.into_iter().partition(|&i| {
            nitro_xml_docx::write::paragraph_rewritable(
                &state.edit.as_ref().unwrap().session.host,
                i,
            )
        });
        assert!(
            !safe.is_empty() && !unsafe_.is_empty(),
            "corpus has both kinds: {safe:?} {unsafe_:?}"
        );
        // A redlined paragraph with fields is refused before anything changes.
        let blocked = unsafe_[0];
        let frozen = runs_of(&state, blocked);
        state.set_caret(blocked, 1);
        assert!(state.type_key("Q", false, false, false, false).is_err());
        assert_eq!(
            runs_of(&state, blocked),
            frozen,
            "refusal leaves the model untouched"
        );
        let bi = safe[0];
        let before = runs_of(&state, bi);
        let nrev = before.iter().filter(|r| !r.1.is_empty()).count();
        state.dispatch_chrome("review.author=Carol").unwrap();
        state.dispatch_chrome("review.track-on").unwrap();
        state.set_caret(bi, 1);
        state.type_key("Q", false, false, false, false).unwrap();
        let saved = state.save_bytes(&bytes).expect("save");
        let after = reopened_runs(&saved, bi);
        let kept = after
            .iter()
            .filter(|r| !r.1.is_empty() && r.2 != "Carol")
            .count();
        assert!(
            kept >= nrev,
            "original revisions kept: {before:?} -> {after:?}"
        );
        assert!(after
            .iter()
            .any(|r| r.0 == "Q" && r.2 == "Carol" && r.1 == "insert"));
        let strip = |v: &[(String, String, String)]| -> String {
            v.iter()
                .filter(|r| r.2 != "Carol")
                .map(|r| r.0.as_str())
                .collect()
        };
        assert_eq!(strip(&before), strip(&after), "original text untouched");
    }

    #[test]
    fn catches_backspace_onto_struck_text_deleting_again_instead_of_stepping_over() {
        // Catches: Backspace next to tracked-deleted text re-deleting or adding revisions instead of moving the caret past it.
        let (mut state, _) = fixture("generated/docx/review_two_reviewers.docx");
        state.dispatch_chrome("review.author=Carol").unwrap();
        state.dispatch_chrome("review.track-on").unwrap();
        let before = runs_of(&state, 0);
        // Caret right after Alice's struck "late" (bytes 15..19).
        state.set_caret(0, 19);
        state
            .type_key("Backspace", false, false, false, false)
            .unwrap();
        assert_eq!(runs_of(&state, 0), before, "no edit, only a caret move");
        let (_, off, _) = state.caret_paragraph().unwrap();
        assert_eq!(off, 15, "caret stepped to the start of the struck text");
        state
            .type_key("Backspace", false, false, false, false)
            .unwrap();
        let after = runs_of(&state, 0);
        assert!(
            after.iter().any(|r| r.1 == "delete" && r.2 == "Carol"),
            "{after:?}"
        );
    }

    fn mark_of(state: &DocxState, bi: usize) -> (String, String) {
        let b = &state.edit.as_ref().unwrap().session.host.blocks[bi];
        (
            b["markRevision"]["kind"].as_str().unwrap_or("").to_owned(),
            b["markRevision"]["author"]
                .as_str()
                .unwrap_or("")
                .to_owned(),
        )
    }

    fn reopened(saved: &[u8]) -> DocxState {
        let mut st = DocxState::open(saved).expect("reopen");
        st.ensure_edit(saved).expect("edit");
        st
    }

    #[test]
    fn catches_tracked_enter_not_writing_an_inserted_paragraph_mark() {
        // Catches: Enter under Track Changes splitting untracked (or refusing) instead of writing a w:ins paragraph mark that Reject can merge back.
        let (mut state, bytes) = fixture("generated/docx/review_two_reviewers.docx");
        state.dispatch_chrome("review.author=Carol").unwrap();
        state.dispatch_chrome("review.track-on").unwrap();
        let blocks = state.edit.as_ref().unwrap().session.host.blocks.len();
        state.set_caret(1, 7);
        state.type_key("Enter", false, false, false, false).unwrap();
        assert_eq!(
            state.edit.as_ref().unwrap().session.host.blocks.len(),
            blocks + 1
        );
        assert_eq!(mark_of(&state, 1), ("insert".into(), "Carol".into()));
        let saved = state.save_bytes(&bytes).expect("tracked Enter must save");
        let mut st = reopened(&saved);
        assert_eq!(
            st.edit.as_ref().unwrap().session.host.blocks.len(),
            blocks + 1
        );
        assert_eq!(mark_of(&st, 1), ("insert".into(), "Carol".into()));
        // Reject merges the two halves back into the original paragraph text.
        st.dispatch_chrome("review.author=Carol").unwrap();
        let id = st.edit.as_ref().unwrap().session.host.blocks[1]["markRevision"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        st.dispatch_chrome(&format!("review.reject-id={id}"))
            .unwrap();
        let again = st.save_bytes(&saved).expect("save after reject");
        let st2 = reopened(&again);
        assert_eq!(st2.edit.as_ref().unwrap().session.host.blocks.len(), blocks);
        assert_eq!(mark_of(&st2, 1), (String::new(), String::new()));
    }

    #[test]
    fn catches_tracked_join_not_marking_the_paragraph_mark_deleted() {
        // Catches: Backspace at a paragraph start under Track Changes merging text untracked instead of striking the paragraph mark.
        let (mut state, bytes) = fixture("generated/docx/review_two_reviewers.docx");
        state.dispatch_chrome("review.author=Carol").unwrap();
        state.dispatch_chrome("review.track-on").unwrap();
        let blocks = state.edit.as_ref().unwrap().session.host.blocks.len();
        state.set_caret(1, 0);
        state
            .type_key("Backspace", false, false, false, false)
            .unwrap();
        assert_eq!(
            state.edit.as_ref().unwrap().session.host.blocks.len(),
            blocks,
            "text stays"
        );
        assert_eq!(mark_of(&state, 0), ("delete".into(), "Carol".into()));
        let saved = state.save_bytes(&bytes).expect("tracked join must save");
        let st = reopened(&saved);
        assert_eq!(mark_of(&st, 0), ("delete".into(), "Carol".into()));
        // Accept merges the paragraphs.
        let mut st = st;
        let id = st.edit.as_ref().unwrap().session.host.blocks[0]["markRevision"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        st.dispatch_chrome(&format!("review.accept-id={id}"))
            .unwrap();
        let again = st.save_bytes(&saved).expect("save after accept");
        let st2 = reopened(&again);
        assert_eq!(
            st2.edit.as_ref().unwrap().session.host.blocks.len(),
            blocks - 1
        );
    }

    #[test]
    fn catches_enter_then_backspace_under_tracking_leaving_a_stray_mark() {
        // Catches: undoing your own tracked Enter with Backspace leaving a w:ins mark or a split paragraph behind.
        let (mut state, _) = fixture("generated/docx/review_two_reviewers.docx");
        state.dispatch_chrome("review.author=Carol").unwrap();
        state.dispatch_chrome("review.track-on").unwrap();
        let blocks = state.edit.as_ref().unwrap().session.host.blocks.len();
        state.set_caret(1, 7);
        state.type_key("Enter", false, false, false, false).unwrap();
        state
            .type_key("Backspace", false, false, false, false)
            .unwrap();
        assert_eq!(
            state.edit.as_ref().unwrap().session.host.blocks.len(),
            blocks
        );
        assert_eq!(mark_of(&state, 1), (String::new(), String::new()));
    }
}

/// Accept / Reject of every revision kind, saved and reopened (#628). Fixture
/// `review_kinds.docx`: Ann inserts "added " (id 1), Ben deletes "removed " (2) and inserts
/// "swapped " (3) right after it, Ann's insertion "gone " that Ben deleted (4 > 5, nested), Cy's bold
/// (6) and centred (8) formatting, and Ann's inserted paragraph mark (7) between "Split one" and
/// "Split two".
#[cfg(test)]
mod resolve_tests {
    use super::*;
    use std::collections::BTreeSet;

    fn open() -> (DocxState, Vec<u8>) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/docx/review_kinds.docx");
        let bytes = std::fs::read(path).expect("review_kinds fixture");
        let mut state = DocxState::open(&bytes).expect("open");
        state.ensure_edit(&bytes).expect("edit");
        (state, bytes)
    }

    /// Resolve `cmds`, save, and return the saved document.xml with the reopened state.
    fn resolved(cmds: &[&str]) -> (String, DocxState) {
        let (mut state, bytes) = open();
        for c in cmds {
            state
                .dispatch_chrome(c)
                .unwrap_or_else(|e| panic!("{c}: {e}"));
        }
        let saved = state.save_bytes(&bytes).expect("save");
        let xml = nitro_xml_docx::read_package(&saved)
            .expect("reopen package")
            .model
            .source_document_xml
            .unwrap_or_default();
        (xml, DocxState::open(&saved).expect("reopen"))
    }

    fn ids(state: &DocxState) -> Vec<String> {
        state
            .review_changes_json()
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_owned())
            .collect()
    }

    fn element_of(xml: &str, id: &str) -> Option<String> {
        let at = xml.find(&format!("w:id=\"{id}\""))?;
        let open = xml[..at].rfind('<')?;
        let name = xml[open + 1..].split([' ', '>', '/']).next()?;
        let close = format!("</{name}>");
        let end = xml[open..]
            .find(&close)
            .map(|e| open + e + close.len())
            .or_else(|| xml[open..].find("/>").map(|e| open + e + 2))?;
        Some(xml[open..end].to_owned())
    }

    /// An element with its attributes in a fixed order: saving may reorder them, never change them.
    fn canon(el: Option<String>) -> Option<String> {
        let el = el?;
        let (head, rest) = el.split_once('>')?;
        let mut parts: Vec<&str> = head.split(' ').collect();
        let name = parts.remove(0);
        parts.sort_unstable();
        Some(format!("{name} {}>{rest}", parts.join(" ")))
    }

    #[test]
    fn catches_revisions_listed_out_of_order_without_stable_per_author_colours() {
        // Catches: getRevisions() rows out of document order, a paragraph-mark or paragraph-format change missing from the list, or two authors sharing a colour (or one author changing colour after a save and reopen).
        let (state, bytes) = open();
        assert_eq!(ids(&state), ["1", "2", "3", "6", "7", "8"]);
        let rows = state.review_changes_json();
        let rows = rows.as_array().unwrap();
        let kinds: Vec<&str> = rows.iter().map(|r| r["kind"].as_str().unwrap()).collect();
        assert_eq!(
            kinds,
            [
                "insert",
                "delete",
                "insert",
                "formatChange",
                "insert",
                "paragraphChange"
            ]
        );
        assert_eq!(rows[4]["paragraphMark"], true);
        assert!(rows[..4].iter().all(|r| r["paragraphMark"] == false));
        assert_eq!(
            (rows[0]["start"].as_u64(), rows[0]["end"].as_u64()),
            (Some(6), Some(12))
        );
        let colour = |who: &str| rows.iter().find(|r| r["author"] == who).unwrap()["color"].clone();
        let all: BTreeSet<String> = ["Ann", "Ben", "Cy"]
            .iter()
            .map(|a| colour(a).as_str().unwrap().to_owned())
            .collect();
        assert_eq!(all.len(), 3, "three authors, three colours");
        assert_eq!(
            rows[1]["color"], rows[2]["color"],
            "one author keeps one colour"
        );
        let saved = state.save_bytes(&bytes).unwrap();
        let again = DocxState::open(&saved).unwrap();
        assert_eq!(again.review_changes_json(), state.review_changes_json());
    }

    #[test]
    fn catches_accept_or_reject_of_one_kind_writing_what_word_would_not() {
        // Catches: accept ins not unwrapping, accept del not removing, reject ins not removing, reject del not reviving the text as a normal w:t run, or any resolution touching another reviewer's markup.
        let (xml0, _) = resolved(&[]);
        // Accept insertion: text stays, wrapper gone, every other revision byte-identical.
        let (x, st) = resolved(&["review.accept-id=1"]);
        assert!(x.contains("added ") && element_of(&x, "1").is_none());
        assert_eq!(ids(&st), ["2", "3", "6", "7", "8"]);
        for other in ["2", "3", "6", "8"] {
            assert_eq!(
                canon(element_of(&x, other)),
                canon(element_of(&xml0, other)),
                "revision {other} changed"
            );
        }
        // Reject insertion: text and wrapper go.
        let (x, _) = resolved(&["review.reject-id=1"]);
        assert!(!x.contains("added ") && element_of(&x, "1").is_none());
        // Accept deletion: text and wrapper go. Reject deletion: text lives again as w:t.
        let (x, _) = resolved(&["review.accept-id=2"]);
        assert!(!x.contains("removed ") && element_of(&x, "2").is_none());
        let (x, _) = resolved(&["review.reject-id=2"]);
        assert!(
            x.contains("removed ") && !x.contains("delText xml:space=\"preserve\">removed"),
            "{x}"
        );
        assert!(element_of(&x, "2").is_none());
        // Adjacent: del 2 and ins 3 side by side resolve independently, in either order.
        let (x, st) = resolved(&["review.accept-id=3", "review.accept-id=2"]);
        assert!(x.contains("swapped ") && !x.contains("removed "));
        assert_eq!(ids(&st), ["1", "6", "7", "8"]);
        let (x, _) = resolved(&["review.reject-id=3", "review.reject-id=2"]);
        assert!(!x.contains("swapped ") && x.contains("removed "));
        // Multiple authors: resolving all of Ben's changes leaves Ann's and Cy's alone.
        let (x, st) = resolved(&["review.reject-id=2", "review.accept-id=3"]);
        assert_eq!(ids(&st), ["1", "6", "7", "8"]);
        assert_eq!(canon(element_of(&x, "1")), canon(element_of(&xml0, "1")));
    }

    #[test]
    fn catches_formatting_and_paragraph_mark_revisions_resolving_wrongly_or_corrupting() {
        // Catches: a formatting change resolved by the wrong direction, a rejected inserted paragraph mark leaving two paragraphs (or an accepted one merging them), or a paragraph-mark revision in a table / last paragraph corrupting the file instead of being refused.
        let (x, _) = resolved(&["review.accept-id=6", "review.accept-id=8"]);
        assert!(element_of(&x, "6").is_none() && element_of(&x, "8").is_none());
        assert!(x.contains("<w:b/>") && x.contains("w:jc w:val=\"center\""));
        let (x, _) = resolved(&["review.reject-id=6", "review.reject-id=8"]);
        assert!(element_of(&x, "6").is_none() && element_of(&x, "8").is_none());
        assert!(
            !x.contains("<w:b/>") && !x.contains("w:jc w:val=\"center\""),
            "{x}"
        );
        let (x, st) = resolved(&["review.accept-id=7"]);
        assert!(
            x.contains("Split one") && x.contains("Split two") && element_of(&x, "7").is_none()
        );
        assert_eq!(
            st.session.model.blocks.len(),
            5,
            "accepting an inserted mark keeps the break"
        );
        let (x, st) = resolved(&["review.reject-id=7"]);
        assert_eq!(
            st.session.model.blocks.len(),
            4,
            "rejecting it joins the two paragraphs"
        );
        assert!(x.contains("Split one") && x.contains("Split two"));
        // Unknown ids are refused by the host check with a code, never a silent no-op.
        let (mut state, _) = open();
        assert_eq!(
            state.review_precheck(true, Some("99")).unwrap_err().0,
            "revision_not_found"
        );
        assert_eq!(
            state.review_precheck(false, Some("7")).unwrap(),
            "review.reject-id=7"
        );
    }

    #[test]
    fn catches_accept_all_or_reject_all_leaving_markup_nested_text_or_extra_undo_steps() {
        // Catches: Accept All / Reject All skipping the nested w:ins > w:del the model does not list, leaving any revision element behind, duplicating a w:id, or taking more than one undo step; and the host check passing when the document has no changes.
        for (cmd, accept) in [("review.accept-all", true), ("review.reject-all", false)] {
            let (mut state, bytes) = open();
            let before = state.edit.as_ref().unwrap().session.history.done().len();
            state.dispatch_chrome(cmd).unwrap();
            assert_eq!(
                state.edit.as_ref().unwrap().session.history.done().len(),
                before + 1
            );
            let saved = state.save_bytes(&bytes).unwrap();
            let xml = nitro_xml_docx::read_package(&saved)
                .unwrap()
                .model
                .source_document_xml
                .unwrap();
            for left in [
                "<w:ins ",
                "<w:del ",
                "<w:ins>",
                "<w:del>",
                "rPrChange",
                "pPrChange",
                "gone ",
            ] {
                assert!(!xml.contains(left), "{cmd} left {left}: {xml}");
            }
            assert_eq!(xml.contains("added "), accept);
            assert_eq!(xml.contains("removed "), !accept);
            assert!(DocxState::open(&saved)
                .unwrap()
                .review_changes_json()
                .as_array()
                .unwrap()
                .is_empty());
            state.dispatch_chrome("edit.undo").unwrap();
            assert_eq!(ids(&state).len(), 6, "one undo restores every change");
            // Nothing left to resolve: refused with a code.
            let mut clean = DocxState::open(&saved).unwrap();
            clean.ensure_edit(&saved).unwrap();
            assert_eq!(
                clean.review_precheck(accept, None).unwrap_err().0,
                "no_revisions"
            );
        }
    }
}
