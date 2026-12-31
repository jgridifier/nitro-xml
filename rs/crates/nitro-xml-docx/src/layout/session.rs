// SPDX-License-Identifier: MIT
//! Lazy pagination session.
//!
//! [`LayoutSession::tick`] lays out a bounded number of pages. When it finishes,
//! the logical pages match [`super::layout::layout_document`] for the same measurer.
//! UAX #9 reordering is a visual post-pass (`visual_pages`) and does not change
//! the page count.

use std::collections::HashSet;

use super::bidi::apply_uax9_result;
use super::input::LayoutDocumentInput;
use super::layout::finalize_floats;
use super::measure::TextMeasurer;
use super::result::{LayoutPageBox, LayoutResult};
use super::resume::{
    Convergence, StepKey, StepKind, StepRecord, StepTable, BLOCK_STEP, SECTION_START,
};
use super::section_flow::SectionFlow;

#[derive(Clone, Debug)]
pub struct TickStatus {
    pub pages_ready: usize,
    pub complete: bool,
    pub page_count_so_far: usize,
    /// A restarted pass reached a step the old layout also made, in the same state: the pages before
    /// this index are new, the old layout's pages from it on are what the rest of the document is.
    pub converged_at: Option<usize>,
}

enum Phase {
    InSection { index: usize, flow: SectionFlow },
    Finalize,
    Done,
}

/// The record of a section's first step: the flow just opened `pages_after - 1`.
fn section_start_record(pages_before: usize, flow: &SectionFlow) -> StepRecord {
    StepRecord {
        kind: StepKind::SectionStart,
        pages_before,
        before: None,
        pages_after: flow.cursor.pages.len(),
        after_sig: flow.cursor.state_signature(),
    }
}

pub struct LayoutSession {
    input: LayoutDocumentInput,
    priority_start: usize,
    priority_end: usize,
    uax9: bool,
    phase: Phase,
    notes: HashSet<String>,
    pending_pages: Vec<LayoutPageBox>,
    result_pages: Vec<LayoutPageBox>,
    result_approximations: Vec<String>,
    visual_pages: Option<Vec<LayoutPageBox>>,
    complete: bool,
    /// Records of the steps that start a page, when the pass keeps them (see [`StepTable`]).
    steps: Option<StepTable>,
    /// A restarted pass: where it may stop early.
    convergence: Option<Convergence>,
    converged_at: Option<usize>,
}

impl LayoutSession {
    pub fn new(input: LayoutDocumentInput) -> Self {
        let mut session = Self {
            input,
            priority_start: 0,
            priority_end: usize::MAX,
            uax9: true,
            phase: Phase::Done,
            notes: HashSet::new(),
            pending_pages: Vec::new(),
            result_pages: Vec::new(),
            result_approximations: Vec::new(),
            visual_pages: None,
            complete: false,
            steps: None,
            convergence: None,
            converged_at: None,
        };
        if session.input.sections.is_empty() {
            session.complete = true;
            session.phase = Phase::Done;
            return session;
        }
        let flow = SectionFlow::lazy(&session.input.sections[0], Vec::new(), 0, 0, None, None);
        session.phase = Phase::InSection { index: 0, flow };
        session
    }

    /// Keep a record of every step that starts a page, for [`Self::take_steps`]. Call before the first tick.
    pub fn record_steps(&mut self) {
        let mut table = StepTable::default();
        if let Phase::InSection { index, flow } = &self.phase {
            table.insert((*index, 0, SECTION_START), section_start_record(0, flow));
        }
        self.steps = Some(table);
    }

    /// The records this pass made. Only meaningful for a pass that ran to the end of the document, or
    /// to the step it converged at.
    pub fn take_steps(&mut self) -> Option<StepTable> {
        self.steps.take()
    }

    /// A pass that restarts in the middle of the layout `input` describes. `pages` are the pages of the
    /// old layout before the restart point, the last one open (as it stood before the step at `key`).
    /// `state` is the cursor before that step, or `None` when `key` is the start of a section.
    /// The pass records its steps and stops at the first one equal to the old layout's, see
    /// [`Convergence`].
    pub(crate) fn resume(
        input: LayoutDocumentInput,
        key: StepKey,
        pages: Vec<LayoutPageBox>,
        state: Option<super::page_cursor::CursorState>,
        convergence: Convergence,
    ) -> Self {
        let pages_before = pages.len();
        let flow = SectionFlow::lazy(&input.sections[key.0], pages, key.0, key.1, state, None);
        let mut table = StepTable::default();
        if key.2 == SECTION_START {
            table.insert(
                (key.0, 0, SECTION_START),
                section_start_record(pages_before, &flow),
            );
        }
        Self {
            input,
            priority_start: 0,
            priority_end: usize::MAX,
            uax9: false,
            phase: Phase::InSection { index: key.0, flow },
            notes: HashSet::new(),
            pending_pages: Vec::new(),
            result_pages: Vec::new(),
            result_approximations: Vec::new(),
            visual_pages: None,
            complete: false,
            steps: Some(table),
            convergence: Some(convergence),
            converged_at: None,
        }
    }

    /// Pages in `[start, end)` are the priority window. A tick may return once
    /// that window is committed, then later ticks continue through the document.
    pub fn set_priority(&mut self, start: usize, end: usize) {
        self.priority_start = start;
        self.priority_end = end;
    }

    /// When set, [`Self::visual_pages`] reorders committed lines with UAX #9.
    pub fn set_uax9(&mut self, enabled: bool) {
        self.uax9 = enabled;
        if !enabled {
            self.visual_pages = None;
        }
    }

    pub fn tick(&mut self, measurer: &dyn TextMeasurer, page_budget: usize) -> TickStatus {
        if self.complete {
            return self.status();
        }
        let priority_done_at_start = self.priority_satisfied();
        let start_committed = self.committed_count();
        let budget = page_budget.max(1);
        let mut steps = 0usize;
        loop {
            if self.complete || steps > 100_000 {
                break;
            }
            if !self.step_one(measurer) {
                break;
            }
            if self.converged_at.is_some() {
                break;
            }
            steps += 1;
            let gained = self.committed_count().saturating_sub(start_committed);
            if gained >= budget {
                break;
            }
            if !priority_done_at_start && self.priority_satisfied() {
                break;
            }
        }
        if self.complete {
            self.ensure_visual();
        }
        self.status()
    }

    /// Logical pages committed so far (no UAX #9). Grows until [`Self::result`] is available.
    pub fn committed_layout_result(&self) -> LayoutResult {
        LayoutResult {
            pages: self.committed_pages(),
            approximations: self.notes.iter().cloned().collect(),
        }
    }

    /// Committed pages from index `start` on, and the notes so far. Cloning only the pages a host has not
    /// seen keeps a long document's background layout linear (the whole-result clone is quadratic).
    ///
    /// With `release` the block content moves to the returned pages and the session keeps the page boxes
    /// without it: the host then holds the only copy of a long document's layout. Later steps only read the
    /// open (last) page, so a committed page's blocks are never needed again; callers that run the float
    /// pass at the end (which reads every page) must not release.
    pub fn committed_since(
        &mut self,
        start: usize,
        release: bool,
    ) -> (Vec<LayoutPageBox>, Vec<String>) {
        let n = self.stable_count();
        let complete = self.complete;
        let source: &mut [LayoutPageBox] = if complete {
            &mut self.result_pages
        } else {
            match &mut self.phase {
                Phase::InSection { flow, .. } => &mut flow.cursor.pages[..],
                Phase::Finalize => &mut self.pending_pages,
                Phase::Done => &mut self.result_pages,
            }
        };
        let end = n.min(source.len());
        let mut out = Vec::with_capacity(end.saturating_sub(start));
        for page in source.iter_mut().take(end).skip(start) {
            if release {
                let blocks: Vec<Vec<serde_json::Value>> = page
                    .columns
                    .iter_mut()
                    .map(|c| std::mem::take(&mut c.blocks))
                    .collect();
                let mut copy = page.clone();
                for (column, blocks) in copy.columns.iter_mut().zip(blocks) {
                    column.blocks = blocks;
                }
                out.push(copy);
            } else {
                out.push(page.clone());
            }
        }
        (out, self.notes.iter().cloned().collect())
    }

    /// Pages `start..end` of the open flow, their block content moved out (see [`Self::committed_since`]).
    /// For a restarted pass that stopped: every page before the one it stopped on is final, whether or
    /// not a following section could still continue it.
    pub(crate) fn take_pages(&mut self, start: usize, end: usize) -> Vec<LayoutPageBox> {
        let source: &mut [LayoutPageBox] = match &mut self.phase {
            Phase::InSection { flow, .. } => &mut flow.cursor.pages[..],
            Phase::Finalize => &mut self.pending_pages,
            Phase::Done => &mut self.result_pages,
        };
        let end = end.min(source.len());
        let mut out = Vec::with_capacity(end.saturating_sub(start));
        for page in source.iter_mut().take(end).skip(start) {
            let blocks: Vec<Vec<serde_json::Value>> = page
                .columns
                .iter_mut()
                .map(|c| std::mem::take(&mut c.blocks))
                .collect();
            let mut copy = page.clone();
            for (column, blocks) in copy.columns.iter_mut().zip(blocks) {
                column.blocks = blocks;
            }
            out.push(copy);
        }
        out
    }

    /// Free the block content of every committed page. For a pass whose pages will be thrown away (it is
    /// only finding which text still needs measuring) this keeps the pass from holding the whole document's
    /// layout; the page boxes stay, so numbering and the open page are untouched. Only the last, still open,
    /// page can change after it is committed past, so nothing the flow reads goes missing.
    pub fn discard_committed_blocks(&mut self) {
        if self.complete {
            return;
        }
        let n = self.stable_count();
        match &mut self.phase {
            Phase::InSection { flow, .. } => {
                for page in flow.cursor.pages.iter_mut().take(n) {
                    for column in &mut page.columns {
                        column.blocks = Vec::new();
                    }
                }
            }
            Phase::Finalize => {
                for page in &mut self.pending_pages {
                    for column in &mut page.columns {
                        column.blocks = Vec::new();
                    }
                }
            }
            Phase::Done => {}
        }
    }

    /// The approximation notes the pass has made so far.
    pub(crate) fn notes(&self) -> Vec<String> {
        if self.complete {
            self.result_approximations.clone()
        } else {
            self.notes.iter().cloned().collect()
        }
    }

    /// Give the input back (the pass is abandoned).
    pub fn into_input(self) -> LayoutDocumentInput {
        self.input
    }

    /// Move the finished result out (a complete session only); the session keeps nothing of it.
    pub fn take_result(&mut self) -> Option<LayoutResult> {
        if !self.complete {
            return None;
        }
        self.visual_pages = None;
        Some(LayoutResult {
            pages: std::mem::take(&mut self.result_pages),
            approximations: std::mem::take(&mut self.result_approximations),
        })
    }

    /// Logical pages. Matches eager [`super::layout::layout_document`] once complete.
    pub fn result(&self) -> Option<LayoutResult> {
        if !self.complete {
            return None;
        }
        Some(LayoutResult {
            pages: self.result_pages.clone(),
            approximations: self.result_approximations.clone(),
        })
    }

    /// Pages with UAX #9 visual fragment order, when the session was constructed
    /// with reordering enabled (the default).
    pub fn visual_pages(&self) -> Option<&[LayoutPageBox]> {
        self.visual_pages.as_deref()
    }

    fn ensure_visual(&mut self) {
        if !self.uax9 || self.visual_pages.is_some() {
            return;
        }
        let mut result = LayoutResult {
            pages: self.result_pages.clone(),
            approximations: Vec::new(),
        };
        apply_uax9_result(&mut result);
        self.visual_pages = Some(result.pages);
    }

    fn status(&self) -> TickStatus {
        TickStatus {
            pages_ready: self.pages_ready(),
            complete: self.complete,
            page_count_so_far: self.page_count_so_far(),
            converged_at: self.converged_at,
        }
    }

    fn pages_ready(&self) -> usize {
        let committed = self.committed_count();
        let start = self.priority_start;
        let end = self.priority_end;
        if end <= start {
            return 0;
        }
        committed.min(end).saturating_sub(start)
    }

    fn priority_satisfied(&self) -> bool {
        if self.priority_end <= self.priority_start {
            return true;
        }
        self.committed_count() >= self.priority_end
    }

    fn page_count_so_far(&self) -> usize {
        if self.complete {
            return self.result_pages.len();
        }
        match &self.phase {
            Phase::InSection { flow, .. } => flow.cursor.pages.len(),
            Phase::Finalize => self.pending_pages.len(),
            Phase::Done => self.result_pages.len(),
        }
    }

    fn committed_pages(&self) -> Vec<LayoutPageBox> {
        if self.complete {
            return self.result_pages.clone();
        }
        match &self.phase {
            Phase::InSection { flow, .. } => {
                let n = self.committed_count();
                flow.cursor.pages.iter().take(n).cloned().collect()
            }
            Phase::Finalize => self.pending_pages.clone(),
            Phase::Done => self.result_pages.clone(),
        }
    }

    /// Pages no later step will touch. The last page of a finished section is still open while another
    /// section follows: a continuous break carries on in it, so it only counts once the document ends.
    fn stable_count(&self) -> usize {
        let committed = self.committed_count();
        match &self.phase {
            Phase::InSection { index, .. }
                if !self.complete && index + 1 < self.input.sections.len() =>
            {
                committed.saturating_sub(1)
            }
            _ => committed,
        }
    }

    fn committed_count(&self) -> usize {
        if self.complete {
            return self.result_pages.len();
        }
        match &self.phase {
            Phase::InSection { flow, .. } => {
                let len = flow.cursor.pages.len();
                if flow.is_finished() {
                    len
                } else {
                    len.saturating_sub(1)
                }
            }
            Phase::Finalize => self.pending_pages.len(),
            Phase::Done => self.result_pages.len(),
        }
    }

    /// Keep the record of the step at `key`, and stop the pass when it is the old layout's record there.
    fn note_step(&mut self, key: StepKey, record: StepRecord) {
        if self.converged_at.is_none()
            && self
                .convergence
                .as_ref()
                .is_some_and(|c| c.matches(key, &record))
        {
            self.converged_at = Some(record.pages_after - 1);
        }
        if let Some(steps) = self.steps.as_mut() {
            steps.insert(key, record);
        }
    }

    fn step_one(&mut self, measurer: &dyn TextMeasurer) -> bool {
        let phase = std::mem::replace(&mut self.phase, Phase::Done);
        match phase {
            Phase::Done => false,
            Phase::Finalize => {
                let pages = std::mem::take(&mut self.pending_pages);
                let notes = std::mem::take(&mut self.notes);
                let result = LayoutResult {
                    pages,
                    approximations: notes.into_iter().collect(),
                };
                // A restarted pass only runs on documents without floats, and holds stand-ins for the
                // pages before its restart point: there is nothing to position.
                let result = if self.convergence.is_some() {
                    result
                } else {
                    finalize_floats(&self.input, measurer, result)
                };
                self.result_pages = result.pages;
                self.result_approximations = result.approximations;
                self.complete = true;
                self.phase = Phase::Done;
                true
            }
            Phase::InSection { index, mut flow } => {
                if !flow.is_finished() {
                    flow.supply(&self.input.sections[index].blocks);
                    let key = (index, flow.block_index(), BLOCK_STEP);
                    let before = self.steps.is_some().then(|| flow.cursor.state());
                    let pages_before = flow.cursor.pages.len();
                    let mut messages = Vec::new();
                    {
                        let mut note = |message: &str| messages.push(message.to_string());
                        flow.step(measurer, &mut note);
                    }
                    for message in messages {
                        self.notes.insert(message);
                    }
                    if flow.cursor.pages.len() > pages_before && self.steps.is_some() {
                        let record = StepRecord {
                            kind: StepKind::PageGrowth,
                            pages_before,
                            before,
                            pages_after: flow.cursor.pages.len(),
                            after_sig: flow.cursor.state_signature(),
                        };
                        self.note_step(key, record);
                    }
                    self.phase = Phase::InSection { index, flow };
                    return true;
                }
                if index + 1 < self.input.sections.len() {
                    let next_section = &self.input.sections[index + 1];
                    let continuous = next_section.section_break.as_deref() == Some("continuous");
                    let continue_at = if continuous {
                        Some(flow.cursor.finish_band())
                    } else {
                        None
                    };
                    // The finished section's flow ends here, so its pages move on instead of being cloned
                    // (a clone per section is quadratic in pages for a document of many sections).
                    let pages = std::mem::take(&mut flow.cursor.pages);
                    let pages_before = pages.len();
                    let next =
                        SectionFlow::lazy(next_section, pages, index + 1, 0, None, continue_at);
                    if self.steps.is_some() {
                        let record = section_start_record(pages_before, &next);
                        self.note_step((index + 1, 0, SECTION_START), record);
                    }
                    self.phase = Phase::InSection {
                        index: index + 1,
                        flow: next,
                    };
                    return true;
                }
                self.pending_pages = flow.cursor.pages;
                self.phase = Phase::Finalize;
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::input::{LayoutDocumentInput, LayoutPageGeometry, LayoutSectionSerde};
    use crate::layout::layout::layout_document;
    use crate::layout::measure::create_fake_measurer;
    use serde_json::json;

    fn sample_input() -> LayoutDocumentInput {
        let blocks = (0..4)
            .map(|index| {
                json!({
                    "kind": "paragraph",
                    "id": format!("p{index}"),
                    "pageBreakBefore": index > 0,
                    "widowControl": false,
                    "runs": [{ "text": format!("Paragraph {index} stays on its own page") }]
                })
            })
            .collect();
        LayoutDocumentInput {
            sections: vec![LayoutSectionSerde {
                page: LayoutPageGeometry {
                    width_px: 612.0,
                    height_px: 792.0,
                    margin_top_px: 72.0,
                    margin_right_px: 72.0,
                    margin_bottom_px: 72.0,
                    margin_left_px: 72.0,
                    chrome: None,
                },
                columns: None,
                blocks,
                section_break: None,
                vertical_align: None,
            }],
        }
    }

    #[test]
    fn lazy_session_page_count_matches_eager() {
        // Catches: lazy session final page count differs from eager layout.
        let input = sample_input();
        let measurer = create_fake_measurer();
        let eager = layout_document(&input, &measurer);
        let mut session = LayoutSession::new(input);
        session.set_priority(0, 2);
        let first = session.tick(&measurer, 1);
        assert!(
            !first.complete,
            "page budget 1 must not finish a multi-page document"
        );
        assert!(first.page_count_so_far < eager.pages.len());
        let mut status = first;
        let mut guard = 0;
        while !status.complete {
            status = session.tick(&measurer, 1);
            guard += 1;
            assert!(guard < 32, "session did not finish");
        }
        assert_eq!(status.page_count_so_far, eager.pages.len());
        assert_eq!(
            session.result().map(|result| result.pages.len()),
            Some(eager.pages.len())
        );
        assert!(session.visual_pages().is_some());
    }
}
