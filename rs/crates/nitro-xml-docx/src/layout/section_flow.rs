// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/layout/section-flow.ts; changes listed in PROVENANCE.md.

use std::cell::OnceCell;
use std::collections::HashMap;

use serde_json::Value;

use super::flow_paragraph::place_paragraph;
use super::flow_table::place_table;
use super::input::{parse_block, LayoutBlock, LayoutSectionSerde, SpacingRule};
use super::keep_rules::{space_between, suppresses_spacing, ParagraphSpacingCtx};
use super::measure::TextMeasurer;
use super::page_cursor::{BalanceHint, CursorState, PageCursor};
use super::paragraph_layout::{layout_paragraph, ParagraphLayoutResult};
use super::result::{LayoutFootnoteBox, LayoutPageBox};
use super::table_layout::{layout_row, stack_paragraphs};
use super::wrap::Exclusion;

/// How far past the next block a step reads: the keep-with-next chain stops at depth 64.
const KEEP_CHAIN_LOOKAHEAD: usize = 66;

pub struct SectionFlow {
    pub cursor: PageCursor,
    pub balance_valid: bool,
    pub balanced: bool,
    /// Layout JSON of each block; `Null` for a block not supplied yet (see [`Self::supply`]).
    raw: Vec<Value>,
    /// `raw` parsed on first use.
    blocks: Vec<OnceCell<LayoutBlock>>,
    /// Blocks before this index of `raw` are supplied (all of them for an eager flow).
    supplied_to: usize,
    paragraph_cache: HashMap<String, ParagraphLayoutResult>,
    first_row_height_cache: HashMap<String, f64>,
    block_index: usize,
}

impl SectionFlow {
    pub fn new(
        section: LayoutSectionSerde,
        pages: Vec<LayoutPageBox>,
        _measurer: &dyn TextMeasurer,
        section_index: usize,
        _exclusions: Option<HashMap<usize, Vec<Exclusion>>>,
        continue_at: Option<f64>,
        balance: Option<BalanceHint>,
    ) -> Self {
        Self::new_from_block(
            section,
            pages,
            section_index,
            _exclusions,
            continue_at,
            balance,
            0,
            false,
        )
    }

    pub(crate) fn new_from_block(
        section: LayoutSectionSerde,
        pages: Vec<LayoutPageBox>,
        section_index: usize,
        _exclusions: Option<HashMap<usize, Vec<Exclusion>>>,
        continue_at: Option<f64>,
        balance: Option<BalanceHint>,
        start_block_index: usize,
        resume_same_section: bool,
    ) -> Self {
        let raw = section.blocks;
        let columns = section.columns.unwrap_or(super::input::LayoutColumns {
            count: 1,
            gap_px: 0.0,
            separator: None,
            widths: None,
        });
        let cursor = if continue_at.is_some() {
            PageCursor::new(
                pages,
                section.page.clone(),
                columns.clone(),
                section_index,
                continue_at,
                balance,
            )
        } else if resume_same_section && !pages.is_empty() {
            PageCursor::resume_on_existing(
                pages,
                section.page.clone(),
                columns,
                section_index,
                balance,
            )
        } else {
            PageCursor::new(pages, section.page, columns, section_index, None, balance)
        };
        let supplied_to = raw.len();
        Self {
            cursor,
            balance_valid: true,
            balanced: false,
            blocks: raw.iter().map(|_| OnceCell::new()).collect(),
            raw,
            supplied_to,
            paragraph_cache: HashMap::new(),
            first_row_height_cache: HashMap::new(),
            block_index: start_block_index,
        }
    }

    /// A flow over `section` that copies its blocks from the caller as it reaches them (see
    /// [`Self::supply`]) instead of owning a copy of the whole section. With `state` it continues in
    /// the middle of the section from block `start_block_index`: `pages` ends with the open page and
    /// `state` is what [`PageCursor::state`] returned there. Without it, it starts the section on a
    /// new page after `pages`.
    pub(crate) fn lazy(
        section: &LayoutSectionSerde,
        pages: Vec<LayoutPageBox>,
        section_index: usize,
        start_block_index: usize,
        state: Option<CursorState>,
        continue_at: Option<f64>,
    ) -> Self {
        let columns = section
            .columns
            .clone()
            .unwrap_or(super::input::LayoutColumns {
                count: 1,
                gap_px: 0.0,
                separator: None,
                widths: None,
            });
        let cursor = match state {
            Some(state) => {
                PageCursor::from_state(pages, section.page.clone(), columns, section_index, state)
            }
            None => PageCursor::new(
                pages,
                section.page.clone(),
                columns,
                section_index,
                continue_at,
                None,
            ),
        };
        let n = section.blocks.len();
        Self {
            cursor,
            balance_valid: true,
            balanced: false,
            raw: vec![Value::Null; n],
            blocks: (0..n).map(|_| OnceCell::new()).collect(),
            supplied_to: start_block_index.saturating_sub(1),
            paragraph_cache: HashMap::new(),
            first_row_height_cache: HashMap::new(),
            block_index: start_block_index,
        }
    }

    /// Copy from `source` (the section's blocks) every block the next step can look at: the one
    /// before the next block (spacing between paragraphs), the next block, and the keep-with-next
    /// chain after it.
    pub(crate) fn supply(&mut self, source: &[Value]) {
        let to = (self.block_index + KEEP_CHAIN_LOOKAHEAD).min(self.raw.len());
        while self.supplied_to < to {
            self.raw[self.supplied_to] = source[self.supplied_to].clone();
            self.supplied_to += 1;
        }
    }

    pub(crate) fn block_index(&self) -> usize {
        self.block_index
    }

    fn block(&self, index: usize) -> Option<&LayoutBlock> {
        let cell = self.blocks.get(index)?;
        Some(cell.get_or_init(|| parse_block(&self.raw[index])))
    }

    pub fn is_finished(&self) -> bool {
        self.block_index >= self.blocks.len()
    }

    fn paragraph_layout(
        &mut self,
        index: usize,
        measurer: &dyn TextMeasurer,
    ) -> ParagraphLayoutResult {
        let key = format!("{}:{}", index, self.cursor.column_width_px());
        if let Some(cached) = self.paragraph_cache.get(&key) {
            return cached.clone();
        }
        let paragraph = match self.block(index) {
            Some(LayoutBlock::Paragraph(p)) => p.clone(),
            _ => panic!("not paragraph"),
        };
        let mut noop = |_message: &str| {};
        let cached = layout_paragraph(
            &paragraph,
            self.cursor.column_width_px(),
            measurer,
            &mut noop,
            None,
            0,
        );
        self.paragraph_cache.insert(key, cached.clone());
        cached
    }

    fn first_row_height(&mut self, index: usize, measurer: &dyn TextMeasurer) -> f64 {
        let key = format!("{}:{}", index, self.cursor.column_width_px());
        if let Some(cached) = self.first_row_height_cache.get(&key) {
            return *cached;
        }
        let table = match self.block(index) {
            Some(LayoutBlock::Table(t)) => t,
            _ => return 0.0,
        };
        let cached = table
            .rows
            .first()
            .map(|row| {
                let mut noop = |_message: &str| {};
                layout_row(
                    row,
                    self.cursor.column_width_px(),
                    measurer,
                    &mut noop,
                    None,
                )
                .height_px
            })
            .unwrap_or(0.0);
        self.first_row_height_cache.insert(key, cached);
        cached
    }

    /// Whether the paragraph is spaced as Word does it, not as the upstream reference.
    fn word_spacing(&self, index: usize) -> bool {
        matches!(self.block(index), Some(LayoutBlock::Paragraph(p)) if p.spacing_rule != SpacingRule::Reference)
    }

    fn spacing_before_for(&mut self, index: usize, measurer: &dyn TextMeasurer) -> f64 {
        if !matches!(self.block(index), Some(LayoutBlock::Paragraph(_))) {
            return 0.0;
        }
        let layout = self.paragraph_layout(index, measurer);
        if self.word_spacing(index) {
            if index == 0 || self.cursor.at_column_top() {
                return layout.spacing_before_px;
            }
            if let (Some(LayoutBlock::Paragraph(prev)), Some(LayoutBlock::Paragraph(cur))) =
                (self.block(index - 1), self.block(index))
            {
                return space_between(prev, cur);
            }
            return layout.spacing_before_px;
        }
        let previous = index > 0;
        if previous {
            if let (Some(LayoutBlock::Paragraph(prev)), Some(LayoutBlock::Paragraph(cur))) =
                (self.block(index - 1), self.block(index))
            {
                if suppresses_spacing(
                    Some(&ParagraphSpacingCtx {
                        style_id: prev.style_id.clone(),
                        contextual_spacing: prev.contextual_spacing.unwrap_or(false),
                    }),
                    &ParagraphSpacingCtx {
                        style_id: cur.style_id.clone(),
                        contextual_spacing: cur.contextual_spacing.unwrap_or(false),
                    },
                ) {
                    return 0.0;
                }
            }
        }
        layout.spacing_before_px
    }

    fn required_keep_height(
        &mut self,
        index: usize,
        depth: usize,
        measurer: &dyn TextMeasurer,
    ) -> f64 {
        if index >= self.blocks.len() || depth > 64 {
            return 0.0;
        }
        match self.block(index).expect("index checked") {
            LayoutBlock::Table(_) => self.first_row_height(index, measurer),
            LayoutBlock::Paragraph(paragraph) => {
                let keep_lines = paragraph.keep_lines.unwrap_or(false);
                let keep_next = paragraph.keep_next.unwrap_or(false);
                let layout = self.paragraph_layout(index, measurer);
                let before = self.spacing_before_for(index, measurer);
                let own = before
                    + if keep_lines {
                        layout.content_height_px + layout.spacing_after_px
                    } else {
                        layout.lines.first().map(|l| l.height_px).unwrap_or(0.0)
                    };
                if keep_next {
                    own + self.required_keep_height(index + 1, depth + 1, measurer)
                } else {
                    own
                }
            }
        }
    }

    /// Lay out the next block. Returns whether a new page was started.
    pub fn step(&mut self, measurer: &dyn TextMeasurer, note: &mut dyn FnMut(&str)) -> bool {
        if self.is_finished() {
            return false;
        }
        let index = self.block_index;
        let pages_before = self.cursor.pages.len();
        match self.block(index).expect("flow is not finished").clone() {
            LayoutBlock::Table(table) => {
                place_table(&mut self.cursor, &table, measurer, note);
            }
            LayoutBlock::Paragraph(paragraph) => {
                if paragraph.after_table_section_break.unwrap_or(false) {
                    self.cursor.end_balance();
                }
                let spacing_before_px = self.spacing_before_for(index, measurer);
                let layout = self.paragraph_layout(index, measurer);
                if let Some(notes) = &paragraph.footnotes {
                    if !notes.is_empty() {
                        let footnote_boxes: Vec<LayoutFootnoteBox> = notes
                            .iter()
                            .map(|note| {
                                let mut noop = |_message: &str| {};
                                let stacked = stack_paragraphs(
                                    &note.paragraphs,
                                    self.cursor.column_width_px(),
                                    measurer,
                                    &mut noop,
                                    0.0,
                                    None,
                                );
                                LayoutFootnoteBox {
                                    id: note.id.clone(),
                                    y_px: 0.0,
                                    height_px: stacked.0,
                                    paragraphs: stacked.1,
                                }
                            })
                            .collect();
                        self.cursor
                            .hold_footnotes(paragraph.id.clone(), footnote_boxes);
                    }
                }
                let required_together_px = if paragraph.keep_next.unwrap_or(false) {
                    self.required_keep_height(index, 0, measurer)
                } else if paragraph.keep_lines.unwrap_or(false) {
                    spacing_before_px + layout.content_height_px + layout.spacing_after_px
                } else {
                    0.0
                };
                place_paragraph(
                    &mut self.cursor,
                    &paragraph,
                    layout,
                    spacing_before_px,
                    required_together_px,
                    measurer,
                    note,
                );
            }
        }
        self.block_index += 1;
        self.cursor.pages.len() > pages_before
    }

    pub fn run(&mut self, measurer: &dyn TextMeasurer, note: &mut dyn FnMut(&str)) {
        while !self.is_finished() {
            self.step(measurer, note);
        }
    }
}
