// SPDX-License-Identifier: MIT
//! The References tab: table of contents, footnotes and endnotes, captions.

use std::collections::HashMap;

use nitro_xml_docx::edit::references::{
    find_toc, headings, insert_caption, insert_note, insert_toc, note_at, remove_toc, update_toc,
};
use nitro_xml_docx::edit::{DocxHost, EditError};
use nitro_xml_docx::page_numbers;
use nitro_xml_docx::write::package_ops::notes::last_id;
use serde_json::{json, Value};

use super::Item;
use crate::docx::DocxState;
use crate::office_edit::{esc, OfficeEffect};

pub(super) const ITEMS: &[Item] = &[
    ("references.toc", "Table of Contents"),
    ("references.footnote", "Insert Footnote"),
    ("references.endnote", "Insert Endnote"),
    ("references.caption", "Insert Caption"),
];

impl DocxState {
    pub(super) fn references_command(
        &mut self,
        name: &str,
        arg: Option<&str>,
    ) -> Option<Result<OfficeEffect, String>> {
        Some(match name {
            "references.toc" => self.toc(arg.unwrap_or("")),
            "references.footnote" => self.note("footnote", arg.unwrap_or("")),
            "references.endnote" => self.note("endnote", arg.unwrap_or("")),
            "references.caption" => self.caption(arg.unwrap_or("")),
            _ => return None,
        })
    }

    /// The number of the page each heading is on, by its block, as far as the pages are laid out.
    fn heading_pages(&self) -> HashMap<usize, String> {
        let Some(edit) = self.edit.as_ref() else {
            return HashMap::new();
        };
        let model = &self.session.model;
        let pages = &self.session.result.pages;
        let numbers = page_numbers(model, pages);
        let mut page_of: HashMap<&str, &String> = HashMap::new();
        for (page, number) in pages.iter().zip(&numbers) {
            for block in page.columns.iter().flat_map(|c| &c.blocks) {
                if let Some(id) = block.get("blockId").and_then(Value::as_str) {
                    page_of.entry(id).or_insert(number);
                }
            }
        }
        let last = numbers.last().cloned().unwrap_or_else(|| "1".to_owned());
        headings(&edit.session.host)
            .into_iter()
            .map(|h| {
                let id = model
                    .blocks
                    .get(h.block)
                    .and_then(|b| b.get("id")?.as_str());
                let page = id.and_then(|id| page_of.get(id).copied());
                (h.block, page.unwrap_or(&last).clone())
            })
            .collect()
    }

    /// `` puts one in at the caret, `update` writes it anew, `remove` takes it away.
    fn toc(&mut self, arg: &str) -> Result<OfficeEffect, String> {
        if arg == "remove" {
            let edit = self.edit.as_mut().ok_or("no edit session")?;
            let (at, _) = edit
                .session
                .batch("remove table of contents", remove_toc)
                .map_err(crate::docx_edit::edit_err)?;
            self.set_caret(at, 0);
            return Ok(OfficeEffect::Applied);
        }
        if !matches!(arg, "" | "insert" | "update") {
            return Err(format!(
                "toc_invalid: {arg} is not insert, update or remove"
            ));
        }
        let (block, offset, _) = self.caret_paragraph().ok_or("no paragraph at the caret")?;
        let pages = self.heading_pages();
        let page = |b: usize| pages.get(&b).cloned().unwrap_or_else(|| "1".to_owned());
        let width = self.column_width();
        let edit = self.edit.as_mut().ok_or("no edit session")?;
        if headings(&edit.session.host).is_empty() {
            return Err(
                "toc_no_headings: Give the document's titles a Heading style first; the table lists those"
                    .into(),
            );
        }
        let update = arg == "update";
        let (to, _) = edit
            .session
            .batch("table of contents", |host: &mut DocxHost| {
                if update {
                    update_toc(host, width, &page).map(|_| None)
                } else {
                    insert_toc(host, block, offset, width, &page).map(Some)
                }
            })
            .map_err(crate::docx_edit::edit_err)?;
        if let Some(to) = to {
            self.set_caret(to, 0);
        }
        // The table itself moves what is below it: its numbers are right once the pages are laid out again.
        self.toc_pending = true;
        Ok(OfficeEffect::Applied)
    }

    /// Correct the page numbers of a table of contents just written, now that the pages are laid out. Whether the view has to
    /// be refreshed.
    pub(crate) fn settle_toc(&mut self) -> bool {
        if !self.toc_pending || !self.session.layout_complete() {
            return false;
        }
        self.toc_pending = false;
        let pages = self.heading_pages();
        let width = self.column_width();
        let Some(edit) = self.edit.as_mut() else {
            return false;
        };
        let host = &mut edit.session.host;
        if find_toc(host).is_none() {
            return false;
        }
        let page = |b: usize| pages.get(&b).cloned().unwrap_or_else(|| "1".to_owned());
        matches!(
            host.amend(|host| update_toc(host, width, &page)),
            Ok(Ok(true))
        )
    }

    /// A note at the caret with `text`, or the text of the note the caret is at.
    fn note(&mut self, kind: &str, text: &str) -> Result<OfficeEffect, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err(format!("note_empty: Type the {kind}'s text"));
        }
        let (block, offset, _) = self.caret_paragraph().ok_or("no paragraph at the caret")?;
        let model = &self.session.model;
        let notes = match kind {
            "footnote" => model.footnotes.as_deref(),
            _ => model.endnotes.as_deref(),
        };
        let taken = last_id(notes);
        let edit = self.edit.as_mut().ok_or("no edit session")?;
        edit.session
            .batch(kind, |host: &mut DocxHost| -> Result<(), EditError> {
                host.ensure_base_blocks();
                let id = match note_at(host, block, offset).filter(|(k, _)| k == kind) {
                    Some((_, id)) => id,
                    None => insert_note(host, block, offset, kind, taken)?,
                };
                host.package_ops
                    .push(json!({ "op": "note", "kind": kind, "id": id, "text": text }));
                Ok(())
            })
            .map_err(crate::docx_edit::edit_err)?;
        self.set_caret(block, offset);
        Ok(OfficeEffect::Applied)
    }

    /// `{"label","text"}`: a numbered line under the caret's paragraph, or over the table it is in.
    fn caption(&mut self, arg: &str) -> Result<OfficeEffect, String> {
        let spec: Value = serde_json::from_str(arg).unwrap_or(Value::Null);
        let field = |key: &str| spec.get(key).and_then(Value::as_str).unwrap_or("").trim();
        let label = field("label");
        // One word: it is the name of the counter too.
        if label.is_empty() || !label.chars().all(char::is_alphanumeric) {
            return Err("caption_invalid: a caption's label is one word, like Figure".into());
        }
        let (block, _, _) = self.caret_paragraph().ok_or("no paragraph at the caret")?;
        let edit = self.edit.as_mut().ok_or("no edit session")?;
        let (at, _) = edit
            .session
            .batch("caption", |host: &mut DocxHost| {
                host.ensure_base_blocks();
                insert_caption(host, block, label, field("text"))
            })
            .map_err(crate::docx_edit::edit_err)?;
        self.set_caret(at, 0);
        Ok(OfficeEffect::Applied)
    }

    /// `data-wnote`: the note at the caret (`{kind,text}`), for its dialog.
    pub(super) fn references_state(&self) -> String {
        let shown = || {
            let edit = self.edit.as_ref()?;
            let caret = edit.caret();
            let (kind, id) = note_at(&edit.session.host, caret.block_index, caret.offset)?;
            let model = &self.session.model;
            let notes = match kind.as_str() {
                "footnote" => model.footnotes.as_ref(),
                _ => model.endnotes.as_ref(),
            }?;
            let note = notes.iter().find(|n| n["id"] == json!(id))?;
            let lines: Vec<String> = note["blocks"]
                .as_array()?
                .iter()
                .map(|b| {
                    let runs = b.get("runs").and_then(Value::as_array);
                    runs.into_iter()
                        .flatten()
                        .filter_map(|r| r.get("text")?.as_str())
                        .collect()
                })
                .collect();
            Some(json!({ "kind": kind, "text": lines.join("\n").trim() }).to_string())
        };
        format!(
            "<span hidden data-wnote=\"{}\"></span>",
            esc(&shown().unwrap_or_default())
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::docx::DocxState;
    use crate::docx_refresh::tests::settle;

    const NOTES: &[u8] = include_bytes!("../../../../../demo/samples/notes.docx");

    fn state() -> DocxState {
        let mut s = DocxState::open(NOTES).expect("open");
        s.ensure_edit(NOTES).expect("edit");
        settle(&mut s);
        s
    }

    fn run(s: &mut DocxState, id: &str) {
        s.dispatch_chrome(id)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        s.refresh_view(NOTES).expect("refresh");
        settle(s);
        if s.settle_toc() {
            s.refresh_view(NOTES).expect("refresh");
            settle(s);
        }
    }

    fn text(s: &DocxState, i: usize) -> String {
        let runs = s.session.model.blocks[i]["runs"].as_array().expect("runs");
        runs.iter().filter_map(|r| r["text"].as_str()).collect()
    }

    #[test]
    fn a_table_of_contents_says_the_page_each_heading_is_on_after_it_moved_them() {
        // Catches: page numbers read before the table pushed the headings down, and numbers that undo of the next edit puts back.
        let mut s = state();
        run(&mut s, "home.page-break-before");
        s.set_caret(0, 0);
        run(&mut s, "references.toc");
        assert_eq!(text(&s, 0), "Contents");
        // A page break before the title puts everything after the table on the next page.
        assert!(text(&s, 1).ends_with("\t2"), "{}", text(&s, 1));
        let last = s.session.model.blocks.len() - 1;
        s.set_caret(last, 0);
        s.type_key("x", false, false, false, false).expect("type");
        s.refresh_view(NOTES).expect("refresh");
        run(&mut s, "edit.undo");
        assert!(text(&s, 1).ends_with("\t2"), "{}", text(&s, 1));
        run(&mut s, "references.toc=remove");
        assert_ne!(text(&s, 0), "Contents");
    }

    #[test]
    fn a_footnote_shows_at_the_foot_of_the_page_and_its_text_can_be_changed() {
        // Catches: a footnote that is only a number, a second note made when the first is edited, and undo leaving its text in the file.
        let mut s = state();
        s.set_caret(1, 3);
        run(&mut s, "references.footnote=See the annex.");
        let shown = serde_json::to_string(&s.session.result.pages).expect("pages");
        assert!(shown.contains("annex"), "not on the page");
        assert!(s.references_state().contains("See the annex."));
        run(&mut s, "references.footnote=See annex B.");
        assert_eq!(s.session.model.footnotes.as_ref().map(Vec::len), Some(1));
        assert!(s.references_state().contains("annex B"));
        run(&mut s, "edit.undo");
        run(&mut s, "edit.undo");
        assert_eq!(s.save_bytes(NOTES).expect("save"), NOTES);
    }
}
