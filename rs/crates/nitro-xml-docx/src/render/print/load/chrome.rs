// SPDX-License-Identifier: MIT
//! The session's side of headers and footers: measuring them before the pages, painting them again when only they change,
//! and showing a story as it is typed.

use std::collections::BTreeSet;

use serde_json::Value;

use super::super::chrome::{ActiveStory, ChromePaint};
use super::super::header_footer::field_values;
use super::PrintSession;
use crate::layout::chrome::{slot_of, story_of, Chrome};
use crate::layout::{
    field_display_text, page_number_values, CachedMeasurer, LayoutReviewOptions, PageFieldContext,
    PendingMeasure, SpacingRule,
};

#[derive(Default)]
pub(super) struct ChromeState {
    pub(super) layouts: Chrome,
    active: Option<ActiveStory>,
    /// Pages whose header or footer in the DOM is not the current one.
    stale: BTreeSet<usize>,
}

impl PrintSession {
    /// Headers and footers have layouts of their own (always, but in the comparisons with the upstream reference).
    pub(super) fn own_chrome(&self) -> bool {
        self.model.paragraph_spacing != SpacingRule::Reference
    }

    /// Lay the headers and footers out until every width they need is known. Returns what is still to be measured.
    pub(super) fn prime_chrome(&mut self, options: &LayoutReviewOptions) -> Vec<PendingMeasure> {
        if self.chrome.layouts.ready() {
            return Vec::new();
        }
        let before = self.chrome.layouts.insets().to_vec();
        let measurer = CachedMeasurer::new(&self.measure_cache);
        let now = self.now;
        self.chrome.layouts.prime(
            &self.model,
            options,
            &|number| field_values(number.to_owned(), 1, 1, &now).with_totals(number),
            &measurer,
        );
        let pending = measurer.take_pending();
        if !pending.is_empty() {
            return pending;
        }
        self.chrome.layouts.settle();
        // The pages laid out so far stood under other headers.
        if !self.result.pages.is_empty() && self.chrome.layouts.insets() != before {
            let stale = std::mem::take(&mut self.chrome.stale);
            self.reset_layout();
            self.chrome.stale = stale;
        }
        Vec::new()
    }

    pub(super) fn chrome_paint(&self) -> Option<ChromePaint<'_>> {
        self.own_chrome().then(|| ChromePaint {
            chrome: &self.chrome.layouts,
            cache: &self.measure_cache,
            review: LayoutReviewOptions {
                review_display_mode: Some(self.review_mode),
                markup: self.review_markup,
                comments: self.review_comments,
            },
            active: self.chrome.active,
            numbers: std::cell::OnceCell::new(),
        })
    }

    pub fn active_story(&self) -> Option<ActiveStory> {
        self.chrome.active
    }

    /// Start or stop showing a page's header or footer as text being edited.
    pub fn set_active_story(&mut self, active: Option<ActiveStory>) {
        let was = std::mem::replace(&mut self.chrome.active, active);
        if was != active {
            self.chrome
                .stale
                .extend(was.iter().chain(&active).map(|a| a.page));
        }
    }

    /// The header or footer page `index` shows: which section, slot (`first`, `even`, `default`) and package part. The part
    /// is `None` when it has none yet.
    pub fn story_at(
        &self,
        index: usize,
        header: bool,
    ) -> Option<(usize, &'static str, Option<String>)> {
        let page = self.result.pages.get(index)?;
        let number = page_number_values(&self.model, &self.result.pages)
            .get(index)
            .copied()
            .unwrap_or(1);
        let slot = slot_of(&self.model, page, number);
        let kind = if header { "headers" } else { "footers" };
        let part = story_of(&self.model, page.section_index, kind, slot).map(|s| s.part.to_owned());
        Some((page.section_index, slot, part))
    }

    /// What the page fields of page `index` read: number, total, pages of the section.
    pub fn page_field_texts(&self, index: usize) -> (String, String, String) {
        let pages = &self.result.pages;
        let label = crate::layout::page_numbers(&self.model, pages)
            .get(index)
            .cloned()
            .unwrap_or_else(|| (index + 1).to_string());
        let section = pages.get(index).map_or(0, |p| p.section_index);
        let own = pages.iter().filter(|p| p.section_index == section).count();
        (label, pages.len().to_string(), own.max(1).to_string())
    }

    /// What a page field shows on page `index`; `None` for a field the page does not decide.
    pub fn shown_field(&self, index: usize, instr: &str) -> Option<String> {
        if !crate::fields::is_page_field(instr) {
            return None;
        }
        let (page, pages, section) = self.page_field_texts(index);
        let values = field_values(page, 1, 1, &self.now);
        let values = PageFieldContext {
            num_pages: pages,
            section_pages: section,
            ..values
        };
        let run = serde_json::json!({ "field": { "instr": instr } });
        Some(field_display_text(&run, &values))
    }

    /// Show `blocks` as the header (or footer) `part` of the `slot` pages, in a document that has none: the first section
    /// gets it, as [`crate::write::package_ops::story`] saves it.
    pub fn add_story(&mut self, header: bool, slot: &str, part: &str, blocks: &[Value]) {
        let kind = if header { "headers" } else { "footers" };
        let Some(section) = self.model.sections.iter_mut().flatten().next() else {
            return;
        };
        if !section.get(kind).is_some_and(Value::is_object) {
            section[kind] = serde_json::json!({});
        }
        section[kind][slot] = serde_json::json!({ "partName": part, "blocks": blocks });
        self.story_changed(part);
    }

    /// Take the header or footer `part` out of the view: nothing was typed in it.
    pub fn drop_story(&mut self, part: &str) {
        for section in self.model.sections.iter_mut().flatten() {
            for kind in ["headers", "footers"] {
                if let Some(slots) = section.get_mut(kind).and_then(Value::as_object_mut) {
                    slots.retain(|_, c| c.get("partName").and_then(Value::as_str) != Some(part));
                    if slots.is_empty() {
                        if let Some(section) = section.as_object_mut() {
                            section.remove(kind);
                        }
                    }
                }
            }
        }
        self.story_changed(part);
    }

    fn story_changed(&mut self, part: &str) {
        self.chrome.layouts.forget(part);
        self.totals_in_chrome = std::cell::OnceCell::new();
        self.chrome.stale.extend(0..self.result.pages.len());
    }

    /// Put `blocks` in the story kept in `part`, wherever the document shows it. The pages that do are painted again, the
    /// page being typed in first; the text is laid out again only when the story outgrows its margin.
    pub fn set_story_blocks(&mut self, part: &str, blocks: &[Value]) {
        let mut any = false;
        for section in self.model.sections.iter_mut().flatten() {
            for kind in ["headers", "footers"] {
                let slots = section.get_mut(kind).and_then(Value::as_object_mut);
                for (_, content) in slots.into_iter().flatten() {
                    if content.get("partName").and_then(Value::as_str) == Some(part)
                        && content
                            .get("blocks")
                            .and_then(Value::as_array)
                            .map(Vec::as_slice)
                            != Some(blocks)
                    {
                        content["blocks"] = Value::Array(blocks.to_vec());
                        any = true;
                    }
                }
            }
        }
        if any {
            self.story_changed(part);
        }
    }

    /// Paint every header and footer again (their page numbers or totals changed).
    pub fn mark_chrome_stale(&mut self) {
        self.chrome.stale.extend(0..self.result.pages.len());
    }

    pub fn chrome_stale(&self) -> bool {
        self.own_chrome() && self.chrome.layouts.ready() && !self.chrome.stale.is_empty()
    }

    /// The next pages, at most `most` of the `painted` ones, whose header and footer are to be painted again: the one being
    /// typed in first, then those nearest to it.
    pub fn take_stale_chrome(&mut self, painted: usize, most: usize) -> Vec<usize> {
        if !self.chrome_stale() {
            return Vec::new();
        }
        let near = self.chrome.active.map_or(0, |a| a.page);
        let mut pages: Vec<usize> = self.chrome.stale.iter().copied().collect();
        // Pages not in the DOM yet are painted with their header when they come.
        pages.retain(|&i| i < painted);
        pages.sort_by_key(|&i| i.abs_diff(near));
        pages.truncate(most);
        if pages.is_empty() {
            self.chrome.stale.clear();
        }
        for i in &pages {
            self.chrome.stale.remove(i);
        }
        pages
    }

    /// The page was painted whole just now, its header included.
    pub fn chrome_painted(&mut self, pages: std::ops::Range<usize>) {
        self.chrome.stale.retain(|i| !pages.contains(i));
    }
}
