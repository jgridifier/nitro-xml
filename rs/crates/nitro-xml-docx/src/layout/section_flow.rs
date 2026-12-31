// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/layout/section-flow.ts; changes listed in PROVENANCE.md.

use std::cell::OnceCell;
use std::collections::HashMap;

use serde_json::Value;

use super::flow_paragraph::place_paragraph;
use super::flow_table::place_table;
use super::input::{
    parse_block, LayoutBlock, LayoutDropCap, LayoutParagraph, LayoutSectionSerde, SpacingRule,
};
use super::keep_rules::{space_between, suppresses_spacing, ParagraphSpacingCtx};
use super::measure::TextMeasurer;
use super::page_cursor::{BalanceHint, CursorState, PageCursor};
use super::paragraph_layout::{layout_paragraph, LineBoxInsets, ParagraphLayoutResult};
use super::result::{LayoutBlockBox, LayoutFootnoteBox, LayoutPageBox, LayoutParagraphBox};
use super::table_layout::{layout_row, stack_paragraphs};
use super::units::twips_to_px;
use super::wrap::{line_box, Exclusion};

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
    /// The pictures the text goes around, by page.
    exclusions: HashMap<usize, Vec<Exclusion>>,
}

impl SectionFlow {
    pub fn new(
        section: LayoutSectionSerde,
        pages: Vec<LayoutPageBox>,
        _measurer: &dyn TextMeasurer,
        section_index: usize,
        exclusions: Option<HashMap<usize, Vec<Exclusion>>>,
        continue_at: Option<f64>,
        balance: Option<BalanceHint>,
    ) -> Self {
        Self::new_from_block(
            section,
            pages,
            section_index,
            exclusions,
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
        exclusions: Option<HashMap<usize, Vec<Exclusion>>>,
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
            exclusions: exclusions.unwrap_or_default(),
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
            exclusions: HashMap::new(),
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
        let width = self.cursor.column_width_px();
        let mut key = format!("{index}:{width}");
        let before = if self.exclusions.is_empty() {
            0.0
        } else {
            let (left, top, page) = self.cursor.place_on_page();
            key = format!("{key}:{page}:{left}:{top}");
            self.space_before(index)
        };
        if let Some(cached) = self.paragraph_cache.get(&key) {
            return cached.clone();
        }
        let paragraph = match self.block(index) {
            Some(LayoutBlock::Paragraph(p)) => p.clone(),
            _ => panic!("not paragraph"),
        };
        let cap = self.cap_beside(index, measurer);
        let cached = lay_beside(
            &paragraph,
            &self.cursor,
            before,
            &self.exclusions,
            cap.map(|(lines, room, _)| (lines, room)),
            measurer,
            0,
        );
        self.paragraph_cache.insert(key, cached.clone());
        cached
    }

    /// The drop cap `index`, and the paragraph after it. One with no text after it is a paragraph like any other.
    fn cap_and_text(
        &self,
        index: usize,
    ) -> Option<(&LayoutParagraph, &LayoutDropCap, &LayoutParagraph)> {
        let (Some(LayoutBlock::Paragraph(cap)), Some(LayoutBlock::Paragraph(text))) =
            (self.block(index), self.block(index + 1))
        else {
            return None;
        };
        let look = cap.drop_cap.as_ref()?;
        text.drop_cap.is_none().then_some((cap, look, text))
    }

    /// The drop cap that stands beside paragraph `index`: how many lines, the room it takes from them, and its index.
    fn cap_beside(&self, index: usize, measurer: &dyn TextMeasurer) -> Option<(usize, f64, usize)> {
        let at = index.checked_sub(1)?;
        let (paragraph, cap, _) = self.cap_and_text(at)?;
        let room = if cap.margin {
            0.0
        } else {
            let laid = lay_cap(paragraph, self.cursor.column_width_px(), measurer);
            cap_width(&laid) + cap.distance_px
        };
        Some((cap.lines, room, at))
    }

    /// The space Word puts above paragraph `index`, from the paragraphs alone.
    fn space_before(&self, index: usize) -> f64 {
        let Some(LayoutBlock::Paragraph(current)) = self.block(index) else {
            return 0.0;
        };
        let own = twips_to_px(current.spacing_before_twips.unwrap_or(0));
        let previous = index.checked_sub(1).and_then(|i| self.block(i));
        match previous {
            // The space above both stands above the cap.
            Some(_) if index > 0 && self.cap_and_text(index - 1).is_some() => 0.0,
            _ if self.cursor.at_column_top() => own,
            Some(LayoutBlock::Paragraph(previous)) => space_between(previous, current),
            _ => own,
        }
    }

    /// Place the drop cap `index` where the text it stands beside begins; that text follows at the same height.
    fn place_cap(&mut self, index: usize, measurer: &dyn TextMeasurer) {
        let Some((paragraph, cap, beside)) = self.cap_and_text(index) else {
            return;
        };
        let (paragraph, cap, beside) = (paragraph.clone(), cap.clone(), beside.clone());
        let above = |flow: &Self| {
            let own = twips_to_px(beside.spacing_before_twips.unwrap_or(0));
            let previous = index.checked_sub(1).and_then(|i| flow.block(i));
            match previous {
                Some(LayoutBlock::Paragraph(p)) if !flow.cursor.at_column_top() => {
                    space_between(p, &beside)
                }
                _ => own,
            }
        };
        if beside.page_break_before == Some(true) && self.cursor.has_page_content() {
            self.cursor.new_page();
        }
        let mut before = above(self);
        let text = self.paragraph_layout(index + 1, measurer);
        let (baseline, height) = cap_place(&text, cap.lines);
        // They stay together: what the text itself would move to the next page for moves both.
        let mut need = before + height;
        if text.lines.len() == cap.lines + 1 || beside.keep_lines.unwrap_or(false) {
            need = need.max(before + text.content_height_px);
        }
        if beside.keep_next.unwrap_or(false) {
            need = need.max(before + self.required_keep_height(index + 1, 0, measurer));
        }
        let fits = need <= self.cursor.column_height_px();
        if fits && need > self.cursor.remaining_height_px() && !self.cursor.at_column_top() {
            self.cursor.new_column();
            before = above(self);
        }
        let width = self.cursor.column_width_px();
        let mut laid = lay_cap(&paragraph, width, measurer);
        let wide = cap_width(&laid);
        let rtl = beside.direction.as_deref() == Some("rtl");
        let x = match (cap.margin, rtl) {
            (false, false) => 0.0,
            (false, true) => width - wide,
            (true, false) => -(wide + cap.distance_px),
            (true, true) => width + cap.distance_px,
        };
        // Its last line stands on the last of the lines beside it.
        let own = laid.lines.last();
        let own = own.map_or(0.0, |l| l.y_px + l.baseline_px.unwrap_or(l.height_px));
        for line in &mut laid.lines {
            line.y_px += baseline - own;
        }
        self.cursor.place(
            LayoutBlockBox::Paragraph(LayoutParagraphBox {
                kind: "paragraph".into(),
                block_id: paragraph.id.clone(),
                y_px: before,
                height_px: height,
                lines: laid.lines,
                frame: None,
                cap: Some((x, wide)),
            }),
            before,
        );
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
            return self.space_before(index);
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
                if self.cap_and_text(index).is_some() {
                    self.place_cap(index, measurer);
                    self.block_index += 1;
                    return self.cursor.pages.len() > pages_before;
                }
                let spacing_before_px = self.spacing_before_for(index, measurer);
                let mut layout = self.paragraph_layout(index, measurer);
                let cap = self.cap_beside(index, measurer);
                if let Some((lines, ..)) = cap {
                    // Text shorter than its cap: what follows starts under the cap.
                    let (_, height) = cap_place(&layout, lines);
                    layout.spacing_after_px += (height - layout.content_height_px).max(0.0);
                    layout.spacing_before_px = 0.0;
                }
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
                let exclusions = &self.exclusions;
                place_paragraph(
                    &mut self.cursor,
                    &paragraph,
                    layout,
                    spacing_before_px,
                    required_together_px,
                    !exclusions.is_empty(),
                    &|cursor, start| {
                        let cap = cap.filter(|_| start == 0).map(|(n, room, _)| (n, room));
                        let before = if start == 0 { spacing_before_px } else { 0.0 };
                        lay_beside(&paragraph, cursor, before, exclusions, cap, measurer, start)
                    },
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

/// Lay `paragraph` out where `cursor` stands: around the pictures of the page, and beside a drop cap (lines and room).
fn lay_beside(
    paragraph: &LayoutParagraph,
    cursor: &PageCursor,
    before_px: f64,
    exclusions: &HashMap<usize, Vec<Exclusion>>,
    cap: Option<(usize, f64)>,
    measurer: &dyn TextMeasurer,
    start_token: usize,
) -> ParagraphLayoutResult {
    let width = cursor.column_width_px();
    let (left, top, page) = cursor.place_on_page();
    // The reference lets the text run under its pictures.
    let word = paragraph.spacing_rule != SpacingRule::Reference;
    let around = exclusions.get(&page).filter(|e| word && !e.is_empty());
    let mut noop = |_message: &str| {};
    if around.is_none() && cap.is_none() {
        return layout_paragraph(paragraph, width, measurer, &mut noop, None, start_token);
    }
    let rtl = paragraph.direction.as_deref() == Some("rtl");
    let beside = |index: usize, y: f64, height: f64| {
        let mut room = match around {
            Some(e) => line_box(e, top + before_px + y, height, left, width),
            None => LineBoxInsets {
                left_inset_px: 0.0,
                right_inset_px: 0.0,
                gap_before_px: 0.0,
            },
        };
        if let Some((_, cap)) = cap.filter(|(lines, _)| index < *lines) {
            if rtl {
                room.right_inset_px += cap;
            } else {
                room.left_inset_px += cap;
            }
        }
        room
    };
    layout_paragraph(
        paragraph,
        width,
        measurer,
        &mut noop,
        Some(&beside),
        start_token,
    )
}

/// A drop cap on its own: its letter starts where the text's own lines would.
fn lay_cap(
    paragraph: &LayoutParagraph,
    width_px: f64,
    measurer: &dyn TextMeasurer,
) -> ParagraphLayoutResult {
    let mut noop = |_message: &str| {};
    let mut cap = paragraph.clone();
    cap.align = Some("left".into());
    // Word lowers the letter in its tall line until it stands on the last line beside it, where it is put here anyway.
    for run in &mut cap.runs {
        run.position_px = None;
    }
    layout_paragraph(&cap, width_px, measurer, &mut noop, None, 0)
}

fn cap_width(laid: &ParagraphLayoutResult) -> f64 {
    let ends = laid.lines.iter().flat_map(|l| &l.fragments);
    ends.map(|f| f.x_px + f.width_px).fold(0.0, f64::max)
}

/// Where the last of the first `lines` lines of `text` has its baseline and where it ends, from the top of the text. A
/// shorter text goes on in lines like its last.
fn cap_place(text: &ParagraphLayoutResult, lines: usize) -> (f64, f64) {
    let at = lines.min(text.lines.len());
    let Some(line) = at.checked_sub(1).and_then(|i| text.lines.get(i)) else {
        return (0.0, 0.0);
    };
    let more = (lines - at) as f64 * line.height_px;
    let baseline = line.baseline_px.unwrap_or(line.height_px);
    (
        line.y_px + baseline + more,
        line.y_px + line.height_px + more,
    )
}
