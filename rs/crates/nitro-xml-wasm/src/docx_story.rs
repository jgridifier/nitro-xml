// SPDX-License-Identifier: MIT
//! Typing in headers and footers.
//!
//! A header (or footer) being edited is a small document of its own (`write::package_ops::story`): a [`DocxState`] inside the
//! document's, with its own host, caret and view, so every command that edits the body edits it too. The entry points of the
//! document's state hand over to it (see [`DocxState::story_mut`]); after each edit [`DocxState::refresh_story`] writes what
//! changed into the document as one package op, one undo step a step, and paints the header where the pages show it.
//!
//! The document's history is the only one: undo takes the op back, and the header is opened again as it then was.

use nitro_xml::opc::edit::EditHistory;
use nitro_xml::opc::opc::Package;
use nitro_xml_docx::write::package_ops::story;
use nitro_xml_docx::ActiveStory;
use serde_json::{json, Value};

use crate::docx::DocxState;
use crate::docx_edit::{edit_err, paragraph_text};
use crate::office_edit::{esc, OfficeEffect};

/// Undo steps that only changed a header's or footer's text.
const LABELS: [&str; 2] = ["header text", "footer text"];

pub(crate) struct Story {
    pub(crate) doc: Box<DocxState>,
    /// The package `doc` was made from, and the one `doc` edits: the same until an undo.
    opened: Vec<u8>,
    bytes: Vec<u8>,
    /// The blocks the pages showed when it was opened.
    was_shown: Vec<Value>,
    part: String,
    header: bool,
    page: usize,
    /// Where the pages take it from: the section, and what the page is in it.
    section: usize,
    slot: &'static str,
    first_page: bool,
    page_number: i32,
    /// The document has no such part: the op makes it.
    create: bool,
    /// The document's package log when this was opened.
    log: usize,
    /// The op this session wrote, at the end of the log.
    op: Option<Value>,
    /// The step and the number of steps of `doc` that the document has.
    seen: (u64, usize),
    /// The document's step after the last one from here.
    mark: u64,
}

fn position(doc: &DocxState) -> (u64, usize) {
    doc.edit.as_ref().map_or((0, 0), |e| {
        let h = &e.session.history;
        (h.position(), h.done().len())
    })
}

/// What an op brings besides the text: the view has to be read again when it changes.
fn extras(op: Option<&Value>) -> [Option<&Value>; 3] {
    ["styles", "numbering", "media"].map(|k| op.and_then(|o| o.get(k)))
}

fn is_op_of(op: &Value, part: &str) -> bool {
    op.get("op").and_then(Value::as_str) == Some("story")
        && op.get("part").and_then(Value::as_str) == Some(part)
}

/// Whether a command edits text, and so the header while one is open. The others change the document.
fn edits_text(id: &str) -> bool {
    const DOCUMENT: &[&str] = &[
        "home.landscape",
        "home.narrow-margins",
        "home.moderate-margins",
        "home.wide-margins",
        "home.page-",
        "insert.header",
        "insert.footer",
        "insert.page-number",
    ];
    const PLAIN: &[&str] = &["cut", "copy", "paste"];
    ([
        "home.",
        "insert.",
        "table",
        "picture.",
        "format.",
        "arrange.",
        "equation.",
    ]
    .iter()
    .any(|p| id.starts_with(p))
        && !DOCUMENT.iter().any(|p| id.starts_with(p)))
        || PLAIN.contains(&id)
        || !id.contains('.')
}

/// What has no place in a header.
fn body_only(id: &str) -> bool {
    [
        "insert.break",
        "insert.drop-cap",
        "insert.page-break",
        "insert.blank-page",
        "references.",
        "home.page-break-before",
    ]
    .iter()
    .any(|p| id.starts_with(p))
}

impl DocxState {
    /// The header or footer being edited.
    pub(crate) fn story_mut(&mut self) -> Option<&mut DocxState> {
        self.story.as_mut().map(|s| s.doc.as_mut())
    }

    pub(crate) fn story_ref(&self) -> Option<&DocxState> {
        self.story.as_ref().map(|s| s.doc.as_ref())
    }

    /// Whether the painted block `id` is in the header or footer being edited.
    pub(crate) fn in_story(&self, id: &str) -> bool {
        self.story
            .as_ref()
            .is_some_and(|s| id.starts_with(&s.doc.id_prefix))
    }

    /// Open the header (or footer) of page `page` for typing. The caret starts at its beginning.
    pub(crate) fn open_story(
        &mut self,
        original: &[u8],
        page: usize,
        header: bool,
    ) -> Result<(), String> {
        self.ensure_edit(original)?;
        if let Some(s) = self.story.as_ref() {
            if s.page == page && s.header == header {
                return Ok(());
            }
        }
        self.close_story();
        let (section, slot, _) = self
            .session
            .story_at(page, header)
            .ok_or("story_no_page: the page is not laid out yet")?;
        let first_page = self.session.result.pages[page].page_in_section == 0;
        let page_number =
            nitro_xml_docx::page_number_values(&self.session.model, &self.session.result.pages)
                .get(page)
                .copied()
                .unwrap_or(1);
        self.enter(
            original,
            Place {
                page,
                header,
                section,
                slot,
                first_page,
                page_number,
            },
        )
    }

    /// `header` or `footer` when the point `y` CSS pixels down page `page` (at 100%) is in its top or bottom margin, else ``.
    pub(crate) fn story_zone(&self, page: usize, y: f64) -> &'static str {
        match self.session.result.pages.get(page) {
            Some(p) if y < p.margin_top_px => "header",
            Some(p) if y > p.height_px - p.margin_bottom_px => "footer",
            _ => "",
        }
    }

    fn enter(&mut self, original: &[u8], at: Place) -> Result<(), String> {
        let kind = if at.header { "headers" } else { "footers" };
        let shown = nitro_xml_docx::story_of(&self.session.model, at.section, kind, at.slot);
        let part = shown.as_ref().map(|s| s.part.to_owned());
        let blocks = shown.and_then(|s| s.content.get("blocks")?.as_array().cloned());
        let section = self
            .session
            .model
            .sections
            .as_ref()
            .and_then(|s| s.get(at.section))
            .cloned()
            .unwrap_or(Value::Null);
        let saved = self.save_bytes(original)?;
        let opened = story::open(
            &saved,
            &story::StoryAt {
                part: part.as_deref(),
                header: at.header,
                section: &section,
            },
            &|instr| self.session.shown_field(at.page, instr),
        )?;
        let create = part.is_none();
        let part = match part {
            Some(part) => part,
            None => free_part(&saved, at.header)?,
        };
        let doc = self.story_doc(&opened, &part, at.page)?;
        let was_shown = match blocks {
            Some(blocks) if !create => blocks,
            _ => {
                let (_, blocks) = story::change(&opened, &opened, &part, at.header, None)?;
                self.session.add_story(at.header, at.slot, &part, &blocks);
                blocks
            }
        };
        self.session.set_active_story(Some(ActiveStory {
            page: at.page,
            header: at.header,
        }));
        let log = self
            .edit
            .as_ref()
            .map_or(0, |e| e.session.host.package_ops.len());
        self.typing = None;
        self.picked = None;
        self.story = Some(Story {
            seen: position(&doc),
            doc: Box::new(doc),
            bytes: opened.clone(),
            opened,
            was_shown,
            part,
            header: at.header,
            page: at.page,
            section: at.section,
            slot: at.slot,
            first_page: at.first_page,
            page_number: at.page_number,
            create,
            log,
            op: None,
            mark: 0,
        });
        Ok(())
    }

    /// The editing state of the story package `bytes`.
    fn story_doc(&self, bytes: &[u8], part: &str, page: usize) -> Result<DocxState, String> {
        let mut doc = DocxState::open(bytes)?;
        doc.flush_pending_body(bytes)?;
        doc.review_author = self.review_author.clone();
        doc.text_clip = self.text_clip.clone();
        doc.session.review_mode = self.session.review_mode;
        doc.session.review_markup = self.session.review_markup;
        doc.session.set_marks(self.session.marks());
        doc.ensure_edit(bytes)?;
        doc.session.now = self.session.now;
        doc.shown_fields = Some(self.session.page_field_texts(page).into());
        doc.id_prefix = nitro_xml_docx::story_id_prefix(part);
        if let Some(edit) = doc.edit.as_mut() {
            // The document's history limits undo; this one only counts.
            edit.session.history = EditHistory::new().with_limit(usize::MAX);
        }
        Ok(doc)
    }

    /// Back to the text of the document.
    pub(crate) fn close_story(&mut self) {
        let Some(story) = self.story.take() else {
            return;
        };
        self.text_clip = story.doc.text_clip;
        self.session.set_active_story(None);
        let host = self.edit.as_ref().map(|e| &e.session.host);
        let made = host.is_some_and(|h| h.package_ops.iter().any(|op| is_op_of(op, &story.part)));
        if story.create && !made {
            self.session.drop_story(&story.part);
        }
    }

    /// A command while a header or footer is open. `None`: it is the document's.
    pub(crate) fn story_command(&mut self, id: &str) -> Option<Result<OfficeEffect, String>> {
        let story = self.story.as_mut()?;
        if body_only(id) {
            return Some(Ok(OfficeEffect::Refused {
                code: "story_refused".into(),
                message: "That can't go in a header or footer. Close the header and footer first."
                    .into(),
            }));
        }
        edits_text(id).then(|| story.doc.dispatch_chrome(id))
    }

    /// The label of the step an undo (or redo) would take, when it is a header's or footer's text.
    pub(crate) fn story_step(&self, redo: bool) -> bool {
        let session = self.edit.as_ref().map(|e| &e.session);
        let label = session.and_then(|s| if redo { s.redo_label() } else { s.undo_label() });
        label.is_some_and(|l| LABELS.contains(&l))
    }

    /// Bring the view up to date while a header or footer is open. Whether the pages' text was left alone.
    pub(crate) fn refresh_story(&mut self, original: &[u8]) -> Result<bool, String> {
        let Some(mut story) = self.story.take() else {
            return Ok(false);
        };
        if position(&story.doc) == story.seen {
            self.story = Some(story);
            return self.follow_document(original);
        }
        let result = self.absorb(&mut story, original);
        if result.is_err() {
            // The document could not take the edit: neither does the header.
            story.doc.take_back_last_step();
            if story.doc.refresh_view(&story.bytes).is_ok() {
                story.seen = position(&story.doc);
            }
        }
        self.story = Some(story);
        result
    }

    /// Write what the header's last step changed into the document, and show it.
    fn absorb(&mut self, story: &mut Story, original: &[u8]) -> Result<bool, String> {
        story.doc.refresh_view(&story.bytes)?;
        let saved = story.doc.save_bytes(&story.bytes)?;
        let slot = story.create.then_some(story.slot);
        let (op, blocks) = story::change(&story.opened, &saved, &story.part, story.header, slot)?;
        let now = position(&story.doc);
        self.ensure_edit(original)?;
        let edit = self.edit.as_mut().ok_or("no edit session")?;
        let from = story.doc.edit.as_ref().ok_or("no edit session")?;
        for (name, bytes) in &from.session.host.media {
            edit.session
                .host
                .media
                .entry(name.clone())
                .or_insert_with(|| bytes.clone());
        }
        // Typing goes on in the step it began in, as in the body.
        let same_step = now.1 <= story.seen.1
            && story.op.is_some()
            && edit.session.history.position() == story.mark;
        let lists = (op.get("numbering").is_some())
            .then(|| from.session.host.numbering_catalog.clone())
            .flatten();
        let replace = story.op.is_some()
            && edit
                .session
                .host
                .package_ops
                .last()
                .is_some_and(|last| is_op_of(last, &story.part));
        // Only the log changes: the undo snapshot need not compare the text.
        edit.session.host.hint_local_edit(Some(0));
        let done = edit
            .session
            .batch(LABELS[usize::from(!story.header)], |host| {
                host.ensure_base_blocks();
                if replace {
                    host.package_ops.pop();
                }
                host.package_ops.push(op.clone());
                if let Some(lists) = &lists {
                    merge_lists(&mut host.numbering_catalog, lists);
                }
                Ok(())
            });
        edit.session.host.hint_local_edit(None);
        done.map_err(edit_err)?;
        if same_step {
            edit.session.history.merge_last_into_previous();
        }
        story.mark = edit.session.history.position();
        story.seen = now;
        let same_parts = extras(story.op.as_ref()) == extras(Some(&op));
        let first = story.op.replace(op).is_none();
        self.show_story(
            story,
            &blocks,
            same_parts && !(first && story.create),
            original,
        )
    }

    /// Show the header's `blocks` on the pages; with `quick` not set, by reading the whole document again.
    fn show_story(
        &mut self,
        story: &Story,
        blocks: &[Value],
        quick: bool,
        original: &[u8],
    ) -> Result<bool, String> {
        if quick && self.view_is_rewritten() {
            self.session.set_story_blocks(&story.part, blocks);
            self.reset_view_fields_keeping_paint();
            self.capture_story_sync();
            return Ok(true);
        }
        self.refresh_view_full(original).map(|()| false)
    }

    /// The document changed under the open header (an undo, a page setup): open it again as it now is.
    fn follow_document(&mut self, original: &[u8]) -> Result<bool, String> {
        let stepped = std::mem::take(&mut self.story_stepped);
        let Some(mut story) = self.story.take() else {
            return Ok(false);
        };
        if !self.rest_changed() {
            // Only the document's own text did, if anything.
            let done = self.refresh_document(original);
            self.story = Some(story);
            return done;
        }
        let log = self
            .edit
            .as_ref()
            .map_or(&[][..], |e| &e.session.host.package_ops[..]);
        // An undo or redo of text typed here: the header goes back to what the log ends with.
        let own = match log.len().checked_sub(story.log) {
            Some(0) => Some(None),
            Some(1) => log.last().filter(|op| is_op_of(op, &story.part)).map(Some),
            _ => None,
        };
        if let (Some(op), true) = (own, stepped) {
            let op = op.cloned();
            let quick =
                extras(op.as_ref()) == extras(story.op.as_ref()) && (op.is_some() || !story.create);
            let bytes = match &op {
                None => story.opened.clone(),
                Some(op) => {
                    let host = self.edit.as_ref().map(|e| &e.session.host);
                    story::with(&story.opened, op, &|name| {
                        Some(host?.media.get(name)?.to_vec())
                    })?
                }
            };
            let doc = self.story_doc(&bytes, &story.part, story.page)?;
            let was = std::mem::replace(&mut story.doc, Box::new(doc));
            put_caret_back(&was, &mut story.doc);
            story.seen = position(&story.doc);
            story.mark = 0;
            let blocks = match &op {
                None => story.was_shown.clone(),
                Some(_) => story::change(&story.opened, &bytes, &story.part, story.header, None)?.1,
            };
            story.bytes = bytes;
            story.op = op;
            let shown = self.show_story(&story, &blocks, quick, original);
            self.story = Some(story);
            return shown;
        }
        let done = self.refresh_document(original);
        let slot = if story.first_page
            && nitro_xml_docx::has_title_page(&self.session.model, story.section)
        {
            "first"
        } else if self.session.model.even_and_odd_headers && story.page_number % 2 == 0 {
            "even"
        } else {
            "default"
        };
        let at = Place {
            page: story.page,
            header: story.header,
            section: story.section,
            slot,
            first_page: story.first_page,
            page_number: story.page_number,
        };
        let part = story.part.clone();
        self.story = Some(story);
        let was = self.story.as_ref().map(|s| s.doc.caret_place());
        self.close_story();
        self.enter(original, at)?;
        if let (Some(Some((block, offset))), Some(now)) = (was, self.story.as_mut()) {
            if now.part == part {
                now.doc.set_caret(block, offset);
            }
        }
        done
    }

    fn caret_place(&self) -> Option<(usize, usize)> {
        let c = self.edit.as_ref()?.caret();
        Some((c.block_index, c.offset))
    }

    /// `data-wstory`: the header or footer being edited, for the Header & Footer tab.
    pub(crate) fn story_state(&self) -> String {
        let section = self.story.as_ref().map(|s| s.section);
        let sections = self.session.model.sections.as_deref().unwrap_or(&[]);
        let here = self.caret_section().map(|(_, s)| s);
        let inch = |key: &str| {
            let twips = here
                .and_then(|s| s.get(key))
                .and_then(Value::as_f64)
                .unwrap_or(720.0);
            (twips / 14.4).round() / 100.0
        };
        let flag = |key: &str| here.and_then(|s| s.get(key)).and_then(Value::as_bool) == Some(true);
        let (first, odd_even) = (flag("titlePage"), self.session.model.even_and_odd_headers);
        // Where the header ends and the text begins on the page, for the line between them.
        let edge = self.story.as_ref().and_then(|s| {
            let p = self.session.result.pages.get(s.page)?;
            let edge = if s.header {
                p.margin_top_px
            } else {
                p.height_px - p.margin_bottom_px
            };
            Some(edge / p.height_px)
        });
        let state = json!({
            "part": self.story.as_ref().map(|s| if s.header { "header" } else { "footer" }),
            "slot": self.story.as_ref().map(|s| s.slot),
            "section": section.map(|i| i + 1),
            "sections": sections.len(),
            "page": self.story.as_ref().map(|s| s.page),
            "edge": edge,
        });
        format!(
            "<span hidden data-wstory=\"{}\" data-whfirst=\"{}\" data-whodd=\"{}\" data-whtop=\"{}\" data-whbot=\"{}\"></span>",
            esc(&state.to_string()),
            u8::from(first),
            u8::from(odd_even),
            inch("headerDistanceTwips"),
            inch("footerDistanceTwips"),
        )
    }

    /// The section the open header or footer is taken from by its page.
    pub(crate) fn story_section(&self) -> Option<usize> {
        self.story.as_ref().map(|s| s.section)
    }

    /// The Header & Footer tab's own commands.
    pub(crate) fn header_footer_command(
        &mut self,
        name: &str,
        arg: &str,
    ) -> Option<Result<OfficeEffect, String>> {
        let what = name.strip_prefix("headerfooter.")?;
        let (at, here) = self.caret_section()?;
        // Without an argument these two turn the other way.
        let on = match (what, arg) {
            (_, "on") => Some(true),
            (_, "off") => Some(false),
            ("first", "") => Some(here.get("titlePage").and_then(Value::as_bool) != Some(true)),
            ("odd-even", "") => Some(!self.session.model.even_and_odd_headers),
            _ => None,
        };
        let sections = self.session.model.sections.as_deref().unwrap_or(&[]);
        let index = sections
            .iter()
            .position(|s| std::ptr::eq(s, here))
            .unwrap_or(0);
        Some(match (what, on) {
            ("first", Some(on)) => self.push_package_op(
                "different first page",
                json!({ "op": "section", "at": at, "titlePage": on }),
            ),
            ("odd-even", Some(on)) => self.push_package_op(
                "different odd and even pages",
                json!({ "op": "evenOdd", "on": on }),
            ),
            ("header-distance" | "footer-distance", None) => {
                let Some(inches) = arg.parse::<f64>().ok().filter(|n| (0.0..=22.0).contains(n))
                else {
                    return Some(Err(
                        "page_setup_invalid: a distance is 0 to 22 inches".into()
                    ));
                };
                let key = if what == "header-distance" {
                    "headerDistance"
                } else {
                    "footerDistance"
                };
                let mut op = json!({ "op": "section", "at": at });
                op[key] = json!((inches * 1440.0).round() as i64);
                self.push_package_op("header and footer position", op)
            }
            ("remove", None) if matches!(arg, "header" | "footer") => {
                let kind = format!("{arg}s");
                let parts: Vec<String> = ["default", "first", "even"]
                    .iter()
                    .filter_map(|slot| {
                        nitro_xml_docx::story_of(&self.session.model, index, &kind, slot)
                    })
                    .map(|s| s.part.to_owned())
                    .collect();
                self.push_package_op(
                    if arg == "header" {
                        "remove header"
                    } else {
                        "remove footer"
                    },
                    json!({ "op": "clearStory", "parts": parts }),
                )
            }
            _ => Err(format!("header_footer_invalid: {name}={arg}")),
        })
    }
}

struct Place {
    page: usize,
    header: bool,
    section: usize,
    slot: &'static str,
    first_page: bool,
    page_number: i32,
}

/// A name for a header or footer the package does not use.
fn free_part(saved: &[u8], header: bool) -> Result<String, String> {
    let package = Package::open(saved).map_err(|e| e.to_string())?;
    let stem = if header { "word/header" } else { "word/footer" };
    (1..)
        .map(|n| format!("{stem}{n}.xml"))
        .find(|name| !package.has(name))
        .ok_or_else(|| "no free name".to_owned())
}

/// Take the lists of `from` that `into` does not have.
fn merge_lists(into: &mut Option<Value>, from: &Value) {
    let Some(into) = into.as_mut() else {
        *into = Some(from.clone());
        return;
    };
    for key in ["nums", "abstractNums"] {
        let Some(lists) = from.get(key).and_then(Value::as_object) else {
            continue;
        };
        if !into.get(key).is_some_and(Value::is_object) {
            into[key] = json!({});
        }
        for (id, list) in lists {
            if into[key].get(id).is_none() {
                into[key][id] = list.clone();
            }
        }
    }
}

/// After an undo or redo the caret stands at the end of what it changed, as in Word.
fn put_caret_back(was: &DocxState, now: &mut DocxState) {
    let blocks = |s: &DocxState| -> Vec<(usize, String)> {
        let Some(edit) = s.edit.as_ref() else {
            return Vec::new();
        };
        let host = &edit.session.host;
        (0..)
            .map_while(|i| Some((i, paragraph_text(host.block_at(i)?))))
            .collect()
    };
    let (old, new) = (blocks(was), blocks(now));
    let same = old.iter().zip(&new).take_while(|(a, b)| a.1 == b.1).count();
    let Some((index, text)) = new.get(same) else {
        // Only the look changed, or lines went from the end.
        match (was.caret_place(), new.last()) {
            (Some((block, offset)), _) if same == old.len() => now.set_caret(block, offset),
            (_, Some((block, text))) => now.set_caret(*block, text.len()),
            _ => {}
        }
        return;
    };
    let before = old.get(same).map_or("", |b| b.1.as_str());
    let shared = |a: &mut dyn Iterator<Item = char>, b: &mut dyn Iterator<Item = char>| {
        a.zip(b)
            .take_while(|(a, b)| a == b)
            .map(|(a, _)| a.len_utf8())
            .sum::<usize>()
    };
    let head = shared(&mut before.chars(), &mut text.chars());
    let tail = shared(
        &mut before[head..].chars().rev(),
        &mut text[head..].chars().rev(),
    );
    now.set_caret(*index, text.len() - tail);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docx_edit::KeyOutcome;
    use crate::docx_refresh::tests::settle;

    const NOTES: &[u8] = include_bytes!("../../../../demo/samples/notes.docx");
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

    fn fixture(name: &str) -> Vec<u8> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        std::fs::read(root.join(name)).expect(name)
    }

    fn open(bytes: &[u8]) -> DocxState {
        let mut s = DocxState::open(bytes).expect("open");
        s.flush_pending_body(bytes).expect("body");
        s.ensure_edit(bytes).expect("edit");
        settle(&mut s);
        s
    }

    /// The view is what opening the saved file shows, and laid out.
    fn check(s: &mut DocxState, bytes: &[u8], what: &str) {
        settle(s);
        let saved = s.save_bytes(bytes).expect(what);
        let again = DocxState::open(&saved).expect(what);
        let made = s.story.as_ref().is_some_and(|s| s.create && s.op.is_none());
        if !made {
            assert_eq!(
                s.session.model.sections, again.session.model.sections,
                "{what}"
            );
        }
        assert_eq!(
            s.session.model.paragraph_styles, again.session.model.paragraph_styles,
            "{what}"
        );
    }

    fn keys(s: &mut DocxState, bytes: &[u8], keys: &[&str]) {
        for key in keys {
            let out = s.type_key(key, false, false, false, false).expect(key);
            if out == KeyOutcome::Edited {
                s.refresh_view(bytes).expect(key);
                check(s, bytes, key);
            }
        }
    }

    fn run(s: &mut DocxState, bytes: &[u8], id: &str) {
        s.dispatch_chrome(id)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        s.refresh_view(bytes).expect(id);
        check(s, bytes, id);
    }

    /// The text of the header (or footer) the saved document's first section has in `slot`, by paragraph.
    fn saved_text(s: &DocxState, bytes: &[u8], kind: &str, slot: &str) -> Option<Vec<String>> {
        let saved = s.save_bytes(bytes).expect("save");
        let again = DocxState::open(&saved).expect("open");
        let content = nitro_xml_docx::story_of(&again.session.model, 0, kind, slot)?;
        let blocks = content.content.get("blocks")?.as_array()?;
        Some(blocks.iter().map(paragraph_text).collect())
    }

    #[test]
    fn typing_in_a_page_with_no_header_makes_one_and_undo_takes_it_away() {
        // Catches: text typed at the top of a page lost on save, a header made by only looking, or a step undo cannot take back.
        let mut s = open(NOTES);
        s.open_story(NOTES, 0, true).expect("open");
        assert_eq!(s.caret_json().expect("caret")[1], 0);
        assert_eq!(s.save_bytes(NOTES).expect("save"), NOTES);
        keys(&mut s, NOTES, &["H", "i", "Enter", "y", "o"]);
        let text = saved_text(&s, NOTES, "headers", "default").expect("header");
        assert_eq!(text, ["Hi", "yo"]);
        // The ids the page is painted with are the ones the caret answers.
        let k = s.caret_json().expect("caret");
        assert_eq!(k, json!(["wordheader1xml-p1", 2, 2]));
        assert!(s.in_story("wordheader1xml-p1"));
        while s.edit.as_ref().unwrap().session.can_undo() {
            run(&mut s, NOTES, "edit.undo");
        }
        assert_eq!(s.save_bytes(NOTES).expect("save"), NOTES);
        run(&mut s, NOTES, "edit.redo");
        assert_eq!(
            saved_text(&s, NOTES, "headers", "default").expect("header")[0],
            "Hi"
        );
        s.close_story();
        assert!(s.story.is_none() && s.session.active_story().is_none());
        // The document's own text is typed in again.
        s.set_caret(0, 0);
        keys(&mut s, NOTES, &["Q"]);
        assert!(paragraph_text(&s.edit.as_ref().unwrap().session.host.blocks[0]).starts_with('Q'));
    }

    #[test]
    fn a_new_header_keeps_the_caret_while_the_formatting_marks_show() {
        // Catches: the first letter of a header taking the caret to the title, and Tab there going nowhere, with \u{b6} on.
        let mut s = open(NOTES);
        s.session.set_marks(true);
        s.open_story(NOTES, 0, true).expect("open");
        keys(&mut s, NOTES, &["H", "Tab", "m"]);
        let k = s.caret_json().expect("caret");
        assert_eq!(k, json!(["wordheader1xml-p0", 3, 3]));
        let text = saved_text(&s, NOTES, "headers", "default").expect("header");
        assert_eq!(text, ["H\tm"]);
    }

    #[test]
    fn looking_at_an_empty_header_leaves_the_document_as_it_was() {
        // Catches: a header painted, or counted, after it was opened and closed with nothing typed.
        let mut s = open(NOTES);
        let before = s.session.model.sections.clone();
        s.open_story(NOTES, 0, false).expect("open");
        assert_ne!(s.session.model.sections, before);
        s.close_story();
        assert_eq!(s.session.model.sections, before);
    }

    #[test]
    fn everything_the_text_takes_a_header_takes() {
        // Catches: formatting, a list, a table, a picture, a link or a page number that works in the text and is lost in a header.
        let mut s = open(NOTES);
        s.open_story(NOTES, 0, true).expect("open");
        keys(&mut s, NOTES, &["a", "b"]);
        let id = "wordheader1xml-p0";
        for command in ["home.bold", "home.font-color=C00000", "home.font-size=20"] {
            s.format_selection(command, (id, 0, 2), (id, 1, 2))
                .expect(command)
                .expect(command);
            s.refresh_view(NOTES).expect(command);
            check(&mut s, NOTES, command);
        }
        run(&mut s, NOTES, "home.align-right");
        run(&mut s, NOTES, "insert.field=PAGE");
        run(
            &mut s,
            NOTES,
            "insert.link={\"href\":\"https://example.com\",\"text\":\"site\"}",
        );
        keys(&mut s, NOTES, &["Enter"]);
        run(&mut s, NOTES, "home.bullets");
        keys(&mut s, NOTES, &["x", "Enter", "Enter"]);
        let picture = format!("insert.picture={{\"data\":\"{PNG}\",\"width\":40,\"height\":20}}");
        run(&mut s, NOTES, &picture);
        run(&mut s, NOTES, "insert.table=2x2");
        keys(&mut s, NOTES, &["c"]);
        let saved = s.save_bytes(NOTES).expect("save");
        let mut package = Package::open(&saved).expect("package");
        let xml = package
            .text("word/header1.xml")
            .expect("text")
            .expect("part")
            .to_owned();
        for part in [
            "<w:b/>",
            "C00000",
            " PAGE ",
            "w:hyperlink",
            "<w:numPr>",
            "<w:tbl>",
            "a:blip",
        ] {
            assert!(xml.contains(part), "{part} not in {xml}");
        }
        let rels = package.rels("word/header1.xml").expect("rels").clone();
        assert_eq!(rels.len(), 2, "{rels:?}");
        let picture = rels
            .values()
            .find(|r| r.target.contains("media"))
            .expect("picture");
        let part = package.target("word/header1.xml", picture).expect("target");
        assert!(package.has(&part), "{part}");
        assert!(package
            .text("word/numbering.xml")
            .expect("text")
            .expect("lists")
            .contains("bullet"));
        while s.edit.as_ref().unwrap().session.can_undo() {
            run(&mut s, NOTES, "edit.undo");
        }
        assert_eq!(s.save_bytes(NOTES).expect("save"), NOTES);
        while s.edit.as_ref().unwrap().session.can_redo() {
            run(&mut s, NOTES, "edit.redo");
        }
        assert_eq!(s.save_bytes(NOTES).expect("save"), saved);
    }

    #[test]
    fn page_setup_with_a_header_open_moves_to_the_header_the_page_now_shows() {
        // Catches: typing on after Different First Page going into the header of the other pages.
        let mut s = open(NOTES);
        s.open_story(NOTES, 0, true).expect("open");
        keys(&mut s, NOTES, &["a"]);
        run(&mut s, NOTES, "headerfooter.first=on");
        keys(&mut s, NOTES, &["f"]);
        assert_eq!(saved_text(&s, NOTES, "headers", "first").unwrap(), ["f"]);
        assert_eq!(saved_text(&s, NOTES, "headers", "default").unwrap(), ["a"]);
        run(&mut s, NOTES, "headerfooter.header-distance=0.25");
        assert!(s.story_state().contains("data-whtop=\"0.25\""));
        run(&mut s, NOTES, "headerfooter.first=off");
        assert_eq!(s.caret_json().unwrap(), json!(["wordheader1xml-p0", 0, 1]));
        run(&mut s, NOTES, "headerfooter.odd-even");
        assert!(s.session.model.even_and_odd_headers);
        run(&mut s, NOTES, "headerfooter.remove=header");
        assert_eq!(saved_text(&s, NOTES, "headers", "default").unwrap(), [""]);
        for _ in 0..4 {
            run(&mut s, NOTES, "edit.undo");
        }
        assert_eq!(saved_text(&s, NOTES, "headers", "first").unwrap(), ["f"]);
    }

    #[test]
    fn typing_in_the_headers_of_real_files_keeps_the_rest_of_them() {
        // Catches: a header with fields, pictures or tables from Word losing them, or its caret off by a page number's width.
        for name in [
            "fixtures/product-test/docx/services_agreement.docx",
            "fixtures/product-test/docx/board_memo.docx",
            "fixtures/real/docx/python-docx-hdr-header-footer.docx",
            "fixtures/real/docx/poi-60316.docx",
            "fixtures/real/docx/poi-60329.docx",
            "fixtures/real/docx/poi-WordWithAttachments.docx",
            "demo/samples/notes.docx",
        ] {
            let bytes = fixture(name);
            let mut s = open(&bytes);
            for header in [true, false] {
                let (_, slot, part) = s.session.story_at(0, header).expect(name);
                s.open_story(&bytes, 0, header).expect(name);
                keys(&mut s, &bytes, &["Z"]);
                let kind = if header { "headers" } else { "footers" };
                let text = saved_text(&s, &bytes, kind, slot).expect(name);
                let typed = text.iter().any(|t| t.starts_with('Z'));
                assert!(typed, "{name} {part:?}: {text:?}");
                run(&mut s, &bytes, "edit.undo");
            }
            s.close_story();
            assert_eq!(s.save_bytes(&bytes).expect("save"), bytes, "{name}");
        }
    }
}
