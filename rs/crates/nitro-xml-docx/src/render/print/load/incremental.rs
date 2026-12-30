// SPDX-License-Identifier: MIT
//! Re-pagination after an edit that changed paragraphs: restart where the edit is, stop where the
//! layout is the old one again.
//!
//! After a complete layout the session keeps the records its pass made ([`StepTable`]) and, once the
//! document is being edited, the layout input. An edited paragraph is adapted on its own
//! (`adapt_paragraph_patch`), the flow restarts at the page-starting step before it with the old
//! page as it stood, and the pass ends at the first page-starting step whose state equals the old
//! one: the old pages from there on are the new layout. The pages it did lay out replace the old
//! ones in place and are listed in [`PrintSession::take_changed_pages`] for the painter.
//!
//! Anything this cannot prove it reproduces exactly takes the whole-document path
//! ([`PrintSession::replace_paragraph_blocks`]) and is counted in [`RelayoutStats`].

use std::collections::BTreeMap;

use nitro_xml_render::MeasureBatch;
use serde_json::Value;

use crate::block_ids::BlockIdShift;
use crate::layout::{
    adapt_paragraph_patch, document_list_labels, prepare_layout_document_input_with_context,
    AdaptContext, CachedMeasurer, Convergence, CursorState, LayoutColumnBox, LayoutDocumentInput,
    LayoutPageBox, LayoutReviewOptions, LayoutSession, PatchDecline, SpacingRule, StepKey,
    StepKind, StepTable, BLOCK_STEP,
};

use super::{PrintSession, StringIntern, BACKGROUND_PAGE_SLICE};

/// Pages the first tick of a restarted pass lays out: the edited page, and the next, where the pass
/// almost always ends.
const RESTART_FIRST_SLICE: usize = 2;

/// What took the whole-document path, and how restarted passes ended. Read by the debug stat.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RelayoutStats {
    /// Edits that changed paragraphs.
    pub edits: u64,
    /// Edits that restarted the layout in the middle.
    pub incremental: u64,
    /// Restarted passes that stopped at a step the old layout also made.
    pub converged: u64,
    /// Restarted passes that ran to the end of the document.
    pub ran_to_end: u64,
    /// Pages the restarted passes laid out again.
    pub pages_relaid: u64,
    /// Restarts because the pass met text it had no width for.
    pub probe_restarts: u64,
    /// Edits that took the whole-document path, by reason.
    pub fallbacks: BTreeMap<String, u64>,
}

/// How an edit's re-layout was started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relayout {
    /// From the edit, see the module docs.
    Incremental,
    /// From page 1, for this reason.
    Full(&'static str),
}

/// A restarted pass.
struct Resume {
    /// The step the pass restarts at.
    start: StepKey,
    /// The cursor before that step (`None` at the start of a section).
    state: Option<CursorState>,
    /// Pages of the old layout before the step (the last one open, unless the step starts a section).
    pages_before: usize,
    /// Id of the block the restart step places: its boxes on the open page are taken off again.
    block_id: Option<String>,
    /// The old layout's page the restart step found open, as it was before any pass replaced it.
    open_page: Option<LayoutPageBox>,
    /// The last changed block's step: the pass may only stop at or after it.
    after: StepKey,
    /// Pages of the old layout from here on are still the old ones when the pass (re)started.
    min_adopt_page: usize,
    /// The first page the pass has not handed to the layout result yet.
    next_page: usize,
    ticks: u32,
}

impl Resume {
    /// The first page the restarted pass lays out.
    fn first_page(&self) -> usize {
        if self.state.is_some() {
            self.pages_before - 1
        } else {
            self.pages_before
        }
    }
}

#[derive(Default)]
pub(super) struct Incremental {
    /// Keep the layout input after a complete layout (an edit session needs it).
    pub(super) retain_input: bool,
    pub(super) context: Option<AdaptContext>,
    pub(super) steps: StepTable,
    /// No section is in columns or continuous, so a restarted pass is exact.
    pub(super) simple_sections: bool,
    resume: Option<Resume>,
    changed_pages: Vec<usize>,
    pub(super) stats: RelayoutStats,
}

const REASON_NOT_COMPLETE: &str = "layout_not_complete";
const REASON_FLOATS: &str = "anchored_floats";
const REASON_TOTALS: &str = "line_numbers_or_page_totals";
const REASON_NO_STEPS: &str = "no_step_records";
const REASON_NOTES: &str = "footnotes_or_endnotes";
const REASON_SECTIONS: &str = "columns_or_continuous_section";
const REASON_NO_INPUT: &str = "layout_input_missing";
const REASON_NO_RESTART: &str = "no_restart_point";
const REASON_PAGES: &str = "pages_missing";
const REASON_LABELS: &str = "list_labels_far_away";
const REASON_RUNNING: &str = "running_pass_restarts_in_the_edit";

/// Most list items one edit re-adapts because their number changed; past it the whole document is as quick.
const MAX_RELABELED: usize = 200;

pub(super) fn simple_sections(input: &LayoutDocumentInput) -> bool {
    input.sections.iter().all(|s| {
        s.columns.as_ref().is_none_or(|c| c.count <= 1)
            && s.section_break.as_deref() != Some("continuous")
    })
}

/// `page` without its blocks (a stand-in for a page the restarted flow only counts).
fn stub_page(page: &LayoutPageBox) -> LayoutPageBox {
    LayoutPageBox {
        index: page.index,
        section_index: page.section_index,
        section_indices: page.section_indices.clone(),
        page_in_section: page.page_in_section,
        width_px: page.width_px,
        height_px: page.height_px,
        margin_top_px: page.margin_top_px,
        margin_right_px: page.margin_right_px,
        margin_bottom_px: page.margin_bottom_px,
        margin_left_px: page.margin_left_px,
        columns: page
            .columns
            .iter()
            .map(|c| LayoutColumnBox {
                x_px: c.x_px,
                width_px: c.width_px,
                blocks: Vec::new(),
                section_index: c.section_index,
                start_y_px: c.start_y_px,
                end_y_px: c.end_y_px,
                separator: c.separator,
            })
            .collect(),
        column_separator: page.column_separator,
        floats: None,
        footnotes: None,
    }
}

fn block_id_of(value: &Value) -> Option<&str> {
    value.get("id").and_then(Value::as_str)
}

impl Incremental {
    pub(super) fn resume_pending(&self) -> bool {
        self.resume.is_some()
    }
}

impl PrintSession {
    /// Keep the layout input once a layout completes, so edits can restart it (set for an editable open).
    pub fn retain_layout_input(&mut self) {
        self.incr.retain_input = true;
    }

    /// Pages whose content changed since the painter last took the list.
    pub fn changed_pages(&self) -> &[usize] {
        &self.incr.changed_pages
    }

    pub fn take_changed_pages(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.incr.changed_pages)
    }

    pub fn relayout_stats(&self) -> &RelayoutStats {
        &self.incr.stats
    }

    /// Replace top-level paragraphs of a fully parsed model and re-lay the document out: from the
    /// edit when that is provably the same layout as from the start, otherwise from page 1 (see
    /// [`Self::reset_layout`]). Only for paragraphs whose replacement changes nothing else the open
    /// derives from the body.
    pub fn edit_paragraph_blocks(
        &mut self,
        patches: Vec<(usize, Value)>,
    ) -> Result<Relayout, String> {
        if self.body_truncated {
            return Err("cannot patch a truncated body".into());
        }
        if let Some((i, _)) = patches.iter().find(|(i, _)| *i >= self.model.blocks.len()) {
            return Err(format!("block {i} out of range"));
        }
        let dirty: Vec<usize> = patches.iter().map(|(i, _)| *i).collect();
        self.incr.stats.edits += 1;
        // The patched model is what the adapter reads; the whole-document path needs it patched too.
        if !patches.is_empty() {
            self.model.source_document_xml = None;
        }
        for (i, block) in patches {
            self.model.blocks[i] = block;
        }
        match self.begin_restart(&dirty) {
            Ok(()) => {
                self.incr.stats.incremental += 1;
                Ok(Relayout::Incremental)
            }
            Err(reason) => {
                *self
                    .incr
                    .stats
                    .fallbacks
                    .entry(reason.to_string())
                    .or_default() += 1;
                self.reset_layout();
                Ok(Relayout::Full(reason))
            }
        }
    }

    /// Space the paragraphs as the upstream reference does, not as Word does, and lay the document out again. For the
    /// visual checks that compare the two.
    pub fn space_as_reference(&mut self) {
        self.model.paragraph_spacing = SpacingRule::Reference;
        crate::picture_look::drop_looks(&mut self.model.blocks);
        self.chrome.layouts.reset();
        self.reset_layout();
    }

    fn review_options(&self) -> LayoutReviewOptions {
        LayoutReviewOptions {
            review_display_mode: Some(self.review_mode),
            markup: self.review_markup,
            comments: self.review_comments,
        }
    }

    /// Replace the paragraphs `at..at + removed` of a fully parsed model with `blocks` (Enter, joining
    /// paragraphs, undoing either) and re-lay the document out from there when that is provably the
    /// same layout as from the start, otherwise from page 1. Both counts are at least one. `blocks`
    /// carry the ids of their new positions; the ids of the blocks after them move here. Only for
    /// paragraphs whose replacement changes nothing else the open derives from the body, and never for
    /// one that ends a section with its own break.
    pub fn splice_paragraph_blocks(
        &mut self,
        at: usize,
        removed: usize,
        blocks: Vec<Value>,
    ) -> Result<Relayout, String> {
        if self.body_truncated {
            return Err("cannot patch a truncated body".into());
        }
        if removed == 0 || blocks.is_empty() || at + removed > self.model.blocks.len() {
            return Err(format!("block {at} out of range"));
        }
        self.incr.stats.edits += 1;
        let ready = self.prepare_restart();
        let shift = BlockIdShift {
            from: at + removed,
            removed,
            inserted: blocks.len(),
        };
        let model = &mut self.model;
        model.source_document_xml = None;
        let old: Vec<Value> = model.blocks.splice(at..at + removed, blocks).collect();
        for block in &mut model.blocks[at + shift.inserted..] {
            shift.apply(block);
        }
        let last_id = model.blocks.last().and_then(|b| b.get("id")).cloned();
        if let Some(sections) = model.sections.as_mut() {
            sections.iter_mut().for_each(|s| shift.apply(s));
            // The last section ends with the document, whatever its last block is now.
            if let (Some(end), Some(id)) = (
                sections.last_mut().and_then(|s| s.get_mut("endsAtBlockId")),
                last_id,
            ) {
                *end = id;
            }
        }
        self.blocks_parsed = self.blocks_parsed + shift.inserted - removed;
        match ready.and_then(|()| self.splice_layout(at, &old, &shift)) {
            Ok(()) => {
                self.incr.stats.incremental += 1;
                Ok(Relayout::Incremental)
            }
            Err(reason) => {
                *self
                    .incr
                    .stats
                    .fallbacks
                    .entry(reason.to_string())
                    .or_default() += 1;
                self.reset_layout();
                Ok(Relayout::Full(reason))
            }
        }
    }

    /// Move the layout input, pages, step records and running pass along with the spliced model, then
    /// restart at the edit. After an error the layout is half moved: the caller forgets it.
    fn splice_layout(
        &mut self,
        at: usize,
        old: &[Value],
        shift: &BlockIdShift,
    ) -> Result<(), &'static str> {
        let (removed, inserted) = (shift.removed, shift.inserted);
        let context = self.incr.context.as_mut().ok_or(REASON_NO_INPUT)?;
        // A list label depends on every numbered paragraph before it: work them out again unless
        // neither the old nor the new paragraphs can be in a list.
        let labeled = old
            .iter()
            .any(|b| block_id_of(b).is_some_and(|id| context.has_label(id)));
        let styles: Vec<Option<&Value>> = old.iter().map(|b| b.get("style")).collect();
        let relabel = self.model.numbering_catalog.is_some()
            && (labeled
                || self.model.blocks[at..at + inserted]
                    .iter()
                    .any(|b| b.get("numbering").is_some() || !styles.contains(&b.get("style"))));
        let (section, position) = context
            .splice(at, removed, inserted)
            .ok_or(PatchDecline::NoSlot.label())?;
        let input = self.layout_input.as_mut().ok_or(REASON_NO_INPUT)?;
        let present = |block: Option<&Value>, key: &str| {
            block
                .and_then(|b| b.get(key))
                .is_some_and(|v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()))
        };
        for (index, s) in input.sections.iter_mut().enumerate().skip(section) {
            let mut from = 0;
            if index == section {
                let replaced = s
                    .blocks
                    .get(position..position + removed)
                    .ok_or(REASON_NO_INPUT)?;
                for block in replaced {
                    if present(Some(block), "footnotes") {
                        return Err(PatchDecline::Notes.label());
                    }
                    if present(Some(block), "borders") {
                        return Err(PatchDecline::Borders.label());
                    }
                    if present(Some(block), "floats") {
                        return Err(PatchDecline::Floats.label());
                    }
                }
                // Bordered paragraphs that now touch share one box.
                let before = position.checked_sub(1).and_then(|i| s.blocks.get(i));
                if present(before, "borders")
                    && present(s.blocks.get(position + removed), "borders")
                {
                    return Err(PatchDecline::Borders.label());
                }
                s.blocks.splice(
                    position..position + removed,
                    std::iter::repeat_n(Value::Null, inserted),
                );
                from = position + inserted;
            }
            for block in &mut s.blocks[from..] {
                shift.apply(block);
            }
        }
        let shift_page = |page: &mut LayoutPageBox| {
            for column in &mut page.columns {
                for block in &mut column.blocks {
                    shift.apply(block);
                }
            }
        };
        self.result.pages.iter_mut().for_each(shift_page);
        self.incr.steps.splice(section, position, removed, inserted);
        if let Some(resume) = self.incr.resume.as_mut() {
            let moved = |key: StepKey| -> Option<StepKey> {
                let (s, b, phase) = key;
                if s != section || b <= position {
                    Some(key)
                } else if b >= position + removed {
                    Some((s, b - removed + inserted, phase))
                } else {
                    None
                }
            };
            resume.start = moved(resume.start).ok_or(REASON_RUNNING)?;
            resume.after = moved(resume.after).unwrap_or((section, position, BLOCK_STEP));
            if let Some(id) = resume.block_id.as_mut() {
                if let Some(new) = shift.shifted(id) {
                    *id = new;
                }
            }
            if let Some(page) = resume.open_page.as_mut() {
                shift_page(page);
            }
        }
        let mut dirty: Vec<usize> = (at..at + inserted).collect();
        if relabel {
            let changed = context.replace_labels(document_list_labels(&self.model));
            for id in changed {
                let index = id
                    .strip_prefix('p')
                    .and_then(|n| n.parse::<usize>().ok())
                    .ok_or(REASON_LABELS)?;
                if !(at..at + inserted).contains(&index) {
                    dirty.push(index);
                }
            }
            if dirty.len() > inserted + MAX_RELABELED {
                return Err(REASON_LABELS);
            }
        }
        self.begin_restart(&dirty)
    }

    /// Whether an edit can restart the layout in the middle at all, with the layout input in hand
    /// afterwards. `Err` says why not.
    fn prepare_restart(&mut self) -> Result<(), &'static str> {
        self.restart_ready()?;
        // A running pass owns the input: take it back.
        self.end_layout_pass();
        if self.layout_input.is_none() || self.incr.context.is_none() {
            let (input, notes, context) =
                prepare_layout_document_input_with_context(&self.model, self.review_options());
            for note in notes {
                if !self.warnings.iter().any(|w| w == &note) {
                    self.warnings.push(note);
                }
            }
            self.incr.simple_sections = simple_sections(&input);
            self.layout_input = Some(input);
            self.incr.context = Some(context);
        }
        if let Some(input) = self.layout_input.as_mut() {
            self.chrome.layouts.apply(input);
        }
        if !self.incr.simple_sections {
            return Err(REASON_SECTIONS);
        }
        Ok(())
    }

    /// The checks of [`Self::prepare_restart`] that need no layout input.
    fn restart_ready(&self) -> Result<(), &'static str> {
        if self.incr.resume.is_none() && !self.layout_complete {
            return Err(REASON_NOT_COMPLETE);
        }
        if self.has_floats {
            return Err(REASON_FLOATS);
        }
        if !self.pages_paint_independently() {
            return Err(REASON_TOTALS);
        }
        if self.incr.steps.is_empty() {
            return Err(REASON_NO_STEPS);
        }
        let has_notes = |n: &Option<Vec<Value>>| n.as_ref().is_some_and(|n| !n.is_empty());
        if has_notes(&self.model.footnotes) || has_notes(&self.model.endnotes) {
            return Err(REASON_NOTES);
        }
        Ok(())
    }

    /// Set up a restarted pass for the changed `dirty` model blocks, or say why the whole layout has
    /// to be redone. Nothing about the layout is changed when it declines.
    fn begin_restart(&mut self, dirty: &[usize]) -> Result<(), &'static str> {
        if dirty.is_empty() {
            return self.restart_ready();
        }
        self.prepare_restart()?;
        // A drop cap stands on the lines of the text after it: it is placed again when they change.
        let mut dirty = dirty.to_vec();
        for i in 0..dirty.len() {
            let before = dirty[i].checked_sub(1);
            let cap = before.filter(|b| self.model.blocks[*b].get("dropCap").is_some());
            dirty.extend(cap);
        }
        let options = self.review_options();
        let input = self.layout_input.as_ref().ok_or(REASON_NO_INPUT)?;
        let context = self.incr.context.as_ref().ok_or(REASON_NO_INPUT)?;
        let mut patches: Vec<((usize, usize), Value)> = Vec::with_capacity(dirty.len());
        let mut notes: Vec<String> = Vec::new();
        for &i in &dirty {
            let (section, at) = context.slot(i).ok_or(PatchDecline::NoSlot.label())?;
            let old = input
                .sections
                .get(section)
                .and_then(|s| s.blocks.get(at))
                .ok_or(REASON_NO_INPUT)?;
            let patch = adapt_paragraph_patch(&self.model, context, i, &options, old)
                .map_err(PatchDecline::label)?;
            notes.extend(patch.notes);
            patches.push((patch.slot, patch.block));
        }
        let first = patches
            .iter()
            .map(|((s, b), _)| (*s, *b, BLOCK_STEP))
            .min()
            .ok_or(REASON_NO_INPUT)?;
        let last = patches
            .iter()
            .map(|((s, b), _)| (*s, *b, BLOCK_STEP))
            .max()
            .ok_or(REASON_NO_INPUT)?;
        let (checkpoint_key, record) = self
            .incr
            .steps
            .checkpoint_for(first)
            .ok_or(REASON_NO_RESTART)?;
        let (state, block_id) = match record.kind {
            StepKind::SectionStart => (None, None),
            StepKind::PageGrowth => {
                let state = record.before.clone().ok_or(REASON_NO_RESTART)?;
                let id = input
                    .sections
                    .get(checkpoint_key.0)
                    .and_then(|s| s.blocks.get(checkpoint_key.1))
                    .and_then(block_id_of)
                    .ok_or(REASON_NO_RESTART)?
                    .to_owned();
                (Some(state), Some(id))
            }
        };
        let pages_before = record.pages_before;
        let first_page = if state.is_some() {
            pages_before.checked_sub(1).ok_or(REASON_NO_RESTART)?
        } else {
            pages_before
        };
        if self.result.pages.len() < pages_before {
            return Err(REASON_PAGES);
        }
        let open_page = match state {
            Some(_) => Some(self.result.pages[pages_before - 1].clone()),
            None => None,
        };
        let mut resume = Resume {
            start: checkpoint_key,
            state,
            pages_before,
            block_id,
            open_page,
            after: last,
            min_adopt_page: first_page,
            next_page: first_page,
            ticks: 0,
        };
        // An earlier pass that is still running restarts from the earlier of the two points; the pages
        // it already handed over are not the old layout any more.
        if let Some(running) = self.incr.resume.take() {
            resume.after = resume.after.max(running.after);
            resume.min_adopt_page = running.next_page;
            if running.start <= resume.start {
                resume.start = running.start;
                resume.state = running.state;
                resume.pages_before = running.pages_before;
                resume.block_id = running.block_id;
                resume.open_page = running.open_page;
            }
            resume.next_page = resume.first_page();
        }
        // Commit: nothing below can decline.
        if let Some(input) = self.layout_input.as_mut() {
            for ((section, at), block) in patches {
                input.sections[section].blocks[at] = block;
            }
        }
        for note in notes {
            if !self.warnings.iter().any(|w| w == &note) {
                self.warnings.push(note);
            }
        }
        self.incr.resume = Some(resume);
        self.measure_pending = Vec::new();
        self.discovered = Vec::new();
        self.discovered_keys = std::collections::HashSet::new();
        self.layout_session = None;
        self.layout_complete = false;
        Ok(())
    }

    /// Change the review display options; a change forgets the layout, which depends on them.
    pub fn set_review_options(
        &mut self,
        mode: crate::review_formatting_display::ReviewDisplayMode,
        markup: bool,
        comments: bool,
    ) {
        if self.review_mode == mode
            && self.review_markup == markup
            && self.review_comments == comments
        {
            return;
        }
        self.review_mode = mode;
        self.review_markup = markup;
        self.review_comments = comments;
        self.chrome.layouts.reset();
        self.reset_layout();
    }

    /// Whether the formatting marks show.
    pub fn marks(&self) -> bool {
        self.marks
    }

    /// Show or hide the formatting marks. Only a document with hidden text is laid out again.
    pub fn set_marks(&mut self, on: bool) {
        if self.marks == on {
            return;
        }
        self.marks = on;
        self.model.show_hidden = on;
        let hides = |v: &Value| v.to_string().contains(r#""vanish":true"#);
        let styles = [&self.model.paragraph_styles, &self.model.character_styles];
        if styles.into_iter().flatten().any(hides) || self.model.blocks.iter().any(hides) {
            self.chrome.layouts.reset();
            self.reset_layout();
        }
    }

    /// Forget the layout: the next pass lays the whole document out from page 1.
    pub(super) fn reset_layout(&mut self) {
        self.result = crate::layout::LayoutResult {
            pages: Vec::new(),
            approximations: Vec::new(),
        };
        self.warnings = self.model.warnings.clone();
        self.measure_pending = Vec::new();
        self.discovered = Vec::new();
        self.discovered_keys = std::collections::HashSet::new();
        self.layout_input = None;
        self.layout_session = None;
        self.layout_ready = false;
        self.layout_complete = false;
        self.chart_svg_cache = std::collections::HashMap::new();
        self.charts_measured = false;
        self.incr.resume = None;
        self.incr.steps = StepTable::default();
        self.incr.context = None;
        self.incr.changed_pages.clear();
    }

    /// The pages before the restart step as the restarted flow needs them: stand-ins for all but the
    /// open one, which is the old page as it stood before the step placed its block.
    fn restart_pages(&self, resume: &Resume) -> Vec<LayoutPageBox> {
        let Some(open_index) = resume.state.as_ref().map(|_| resume.pages_before - 1) else {
            return self.result.pages[..resume.pages_before]
                .iter()
                .map(stub_page)
                .collect();
        };
        let mut pages: Vec<LayoutPageBox> = self.result.pages[..open_index]
            .iter()
            .map(stub_page)
            .collect();
        let Some(mut open) = resume.open_page.clone() else {
            return pages;
        };
        open.floats = None;
        open.footnotes = None;
        if let Some(id) = resume.block_id.as_deref() {
            for column in &mut open.columns {
                column
                    .blocks
                    .retain(|b| b.get("blockId").and_then(Value::as_str) != Some(id));
                column.end_y_px = None;
            }
        }
        pages.push(open);
        pages
    }

    /// One tick of the restarted pass. Same contract as the whole-document pass in `tick_measure`.
    pub(super) fn tick_resume<I: StringIntern>(
        &mut self,
        measures: &mut MeasureBatch,
        intern: &mut I,
    ) -> bool {
        let Some(mut resume) = self.incr.resume.take() else {
            return self.layout_ready;
        };
        if self.layout_session.is_none() {
            let Some(input) = self.layout_input.take() else {
                // Cannot happen: a restart is only set up with the input in hand. Redo everything.
                *self
                    .incr
                    .stats
                    .fallbacks
                    .entry(REASON_NO_INPUT.to_string())
                    .or_default() += 1;
                self.reset_layout();
                return self.layout_ready;
            };
            let pages = self.restart_pages(&resume);
            let old = self.incr.steps.copy_from(resume.start);
            let convergence = Convergence {
                old,
                after: resume.after,
                min_adopt_page: resume.min_adopt_page,
            };
            self.layout_session = Some(LayoutSession::resume(
                input,
                resume.start,
                pages,
                resume.state.clone(),
                convergence,
            ));
            resume.next_page = resume.first_page();
        }
        let budget = if resume.ticks == 0 {
            RESTART_FIRST_SLICE
        } else {
            BACKGROUND_PAGE_SLICE
        };
        resume.ticks += 1;
        let measurer = CachedMeasurer::new(&self.measure_cache);
        let Some(session) = self.layout_session.as_mut() else {
            return self.layout_ready;
        };
        let status = session.tick(&measurer, budget);
        let pending = measurer.take_pending();
        if !pending.is_empty() {
            // Text the pass had no width for: pages laid out with stand-ins are not shown. Ask for the
            // widths, then restart the same pass.
            self.incr.stats.probe_restarts += 1;
            self.end_layout_pass();
            self.queue_pending(&pending, measures, intern);
            self.measure_pending = pending;
            self.incr.resume = Some(resume);
            return self.layout_ready;
        }
        let Some(session) = self.layout_session.as_mut() else {
            return self.layout_ready;
        };
        let taken = match status.converged_at {
            Some(adopt) => session.take_pages(resume.next_page, adopt),
            None => session.committed_since(resume.next_page, true).0,
        };
        let finished = status.converged_at.is_some() || status.complete;
        let total = status.page_count_so_far;
        let (notes, new_steps) = if finished {
            let steps = session.take_steps();
            (session.notes(), steps)
        } else {
            (Vec::new(), None)
        };
        for page in taken {
            let at = resume.next_page;
            resume.next_page += 1;
            self.incr.stats.pages_relaid += 1;
            if at >= self.result.pages.len() {
                self.result.pages.push(page);
                self.incr.changed_pages.push(at);
                continue;
            }
            // The restart page before the edit is laid out again but usually comes out the same: the painter
            // must not repaint it.
            let same = matches!(
                (serde_json::to_vec(&page), serde_json::to_vec(&self.result.pages[at])),
                (Ok(new), Ok(old)) if new == old
            );
            if !same {
                self.result.pages[at] = page;
                self.incr.changed_pages.push(at);
            }
        }
        if !finished {
            self.incr.resume = Some(resume);
            return self.layout_ready;
        }
        // The pass ended: either on the old layout (everything from `converged_at` on stays), or at the end
        // of the document (the old pages past its last one are gone).
        if status.converged_at.is_none() {
            self.result.pages.truncate(total);
            self.incr.stats.ran_to_end += 1;
        } else {
            self.incr.stats.converged += 1;
        }
        if let Some(new_steps) = new_steps {
            match status.converged_at {
                Some(_) => {
                    if let Some(last) = new_steps.last_key() {
                        self.incr.steps.remove_range(resume.start, last);
                    }
                }
                None => drop(self.incr.steps.split_off(resume.start)),
            }
            self.incr.steps.extend(new_steps);
        }
        self.merge_notes(&notes);
        self.end_layout_pass();
        self.layout_complete = true;
        self.layout_ready = true;
        self.layout_ready
    }
}
