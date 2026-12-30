// SPDX-License-Identifier: MIT
//! Headers and footers laid out by the engine that lays out the body: styles, tab stops, tables, borders and lists show as
//! they do in the text, and the caret finds their lines the same way.
//!
//! A header is adapted once per text width. What changes from page to page (the page number, the totals) stays in the
//! adapted blocks as a marked run and is filled in for each page, so a page costs one small layout. The widths of page
//! numbers are the sums of their digits, measured once: no page waits for the host to measure "173".
//!
//! A header taller than the top margin pushes the text of its pages down, a footer pushes it up, as in Word: see [`insets`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::Value;

use super::input::{LayoutDocumentInput, LayoutPageGeometry, LayoutSectionSerde};
use super::layout::{layout_document, prepare_layout_document_input_with_context};
use super::measure::{CachedMeasurer, LayoutFontSpec, MeasureCache, MeasureKey, TextMeasurer};
use super::page_fields::PageFieldContext;
use super::result::LayoutPageBox;
use super::review_display::LayoutReviewOptions;
use super::SpacingRule;
use crate::body::DocumentModel;
use crate::fields::{date_field_result, field_name, is_field_locked};

/// Marks a run whose text is a field that each page fills in. A private use character: no document has it.
const FIELD: char = '\u{F8F0}';
/// Taller than any header: the story never breaks to a second page.
const ENDLESS_PX: f64 = 1.0e6;

/// The page margins of a section's pages where a header or a footer needs more than the margin gives it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChromeInsets {
    /// Top and bottom margin of the section's first page, of even pages and of the others.
    pub first: Option<(f64, f64)>,
    pub even: Option<(f64, f64)>,
    pub other: (f64, f64),
}

/// A header or footer laid out for one page.
#[derive(Debug, Default)]
pub struct StoryLayout {
    /// Block boxes, as in a page column.
    pub blocks: Vec<Value>,
    pub height_px: f64,
}

/// Which story a page shows at its top or bottom.
pub struct Shown<'a> {
    pub content: &'a Value,
    pub part: &'a str,
}

/// The story `kind` (`headers` or `footers`) of the pages that use `slot`, in section `section`: its own, or the nearest
/// earlier section's.
pub fn story_of<'a>(
    model: &'a DocumentModel,
    section: usize,
    kind: &str,
    slot: &str,
) -> Option<Shown<'a>> {
    let sections = model.sections.as_ref()?;
    (0..=section.min(sections.len().checked_sub(1)?))
        .rev()
        .find_map(|i| {
            sections[i]
                .get(kind)?
                .get(slot)
                .filter(|content| !content.is_null())
        })
        .map(|content| Shown {
            content,
            part: content
                .get("partName")
                .and_then(Value::as_str)
                .unwrap_or(""),
        })
}

pub fn has_title_page(model: &DocumentModel, section: usize) -> bool {
    model
        .sections
        .as_ref()
        .and_then(|s| s.get(section))
        .and_then(|s| s.get("titlePage"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// `first`, `even` or `default`: the slot a page takes its header and footer from.
pub fn slot_of(model: &DocumentModel, page: &LayoutPageBox, page_number: i32) -> &'static str {
    if page.page_in_section == 0 && has_title_page(model, page.section_index) {
        "first"
    } else if model.even_and_odd_headers && page_number % 2 == 0 {
        "even"
    } else {
        "default"
    }
}

/// How far the header (or the footer) stands from the edge of the page.
pub fn distance_px(model: &DocumentModel, section: usize, kind: &str) -> f64 {
    let key = if kind == "headers" {
        "headerDistanceTwips"
    } else {
        "footerDistanceTwips"
    };
    model
        .sections
        .as_ref()
        .and_then(|s| s.get(section))
        .and_then(|s| s.get(key))
        .and_then(Value::as_f64)
        .unwrap_or(720.0)
        / 15.0
}

fn text_width_px(model: &DocumentModel, section: usize) -> f64 {
    let s = model.sections.as_ref().and_then(|s| s.get(section));
    let n = |key: &str, or: f64| {
        s.and_then(|s| s.get(key))
            .and_then(Value::as_f64)
            .unwrap_or(or)
    };
    ((n("pageWidthTwips", 12240.0) - n("marginLeftTwips", 1440.0) - n("marginRightTwips", 1440.0))
        / 15.0)
        .max(1.0)
}

/// A story's blocks as layout input, with its page fields marked.
struct Story {
    blocks: Vec<Value>,
    has_fields: bool,
}

type StoryKey = (String, u64);

/// The stories of one document and their layouts. Layouts are kept until the story or the width changes.
#[derive(Default)]
pub struct Chrome {
    stories: RefCell<HashMap<StoryKey, Rc<Story>>>,
    placed: RefCell<HashMap<(StoryKey, String), Rc<StoryLayout>>>,
    /// Every width the stories need is measured, and the insets below follow from them.
    ready: bool,
    insets: Vec<Option<ChromeInsets>>,
}

impl Chrome {
    pub fn ready(&self) -> bool {
        self.ready
    }

    /// The stories changed: work everything out again.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The story in `part` changed.
    pub fn forget(&mut self, part: &str) {
        self.stories.get_mut().retain(|(p, _), _| p != part);
        self.placed.get_mut().retain(|((p, _), _), _| p != part);
        self.ready = false;
    }

    /// Lay every story out once, so that `measurer` learns the widths they need, and work out how far they push the text.
    /// Call again until the measurer has nothing pending, then [`Self::settle`].
    pub fn prime(
        &mut self,
        model: &DocumentModel,
        options: &LayoutReviewOptions,
        now: &dyn Fn(&str) -> PageFieldContext,
        measurer: &dyn TextMeasurer,
    ) {
        self.insets.clear();
        if model.paragraph_spacing == SpacingRule::Reference {
            return;
        }
        let sections = model.sections.as_deref().unwrap_or(&[]);
        let mut heights: HashMap<StoryKey, f64> = HashMap::new();
        for (index, section) in sections.iter().enumerate() {
            let mut height = |kind: &str, slot: &str| -> Option<f64> {
                let shown = story_of(model, index, kind, slot)?;
                let width = text_width_px(model, index);
                let key = (shown.part.to_owned(), width.to_bits());
                if let Some(h) = heights.get(&key) {
                    return Some(*h);
                }
                let story = self.story(model, options, &shown, width);
                let h = layout_story(&story, &now("1"), width, measurer).height_px;
                if story.has_fields {
                    for c in number_characters(section) {
                        layout_story(&story, &now(&c.to_string()), width, measurer);
                    }
                }
                heights.insert(key, h);
                Some(h)
            };
            let n = |key: &str| section.get(key).and_then(Value::as_f64).unwrap_or(1440.0) / 15.0;
            let (top, bottom) = (n("marginTopTwips"), n("marginBottomTwips"));
            // A negative margin is Word's "exactly": the header may run into the text.
            let need = |margin: f64, kind: &str, height: Option<f64>| match height {
                Some(h) if margin >= 0.0 => margin.max(distance_px(model, index, kind) + h),
                _ => margin.abs(),
            };
            let mut of = |slot: &str| {
                (
                    need(top, "headers", height("headers", slot)),
                    need(bottom, "footers", height("footers", slot)),
                )
            };
            let plain = (top, bottom);
            let insets = ChromeInsets {
                first: has_title_page(model, index).then(|| of("first")),
                even: model.even_and_odd_headers.then(|| of("even")),
                other: of("default"),
            };
            let same = insets.other == plain
                && insets.first.is_none_or(|i| i == plain)
                && insets.even.is_none_or(|i| i == plain);
            self.insets.push((!same).then_some(insets));
        }
    }

    /// The widths are all known: the last [`Self::prime`] holds.
    pub fn settle(&mut self) {
        self.ready = true;
    }

    pub fn insets(&self) -> &[Option<ChromeInsets>] {
        &self.insets
    }

    /// Give the sections of a layout input the margins their headers and footers leave.
    pub fn apply(&self, input: &mut LayoutDocumentInput) {
        for (section, insets) in input.sections.iter_mut().zip(&self.insets) {
            section.page.chrome = *insets;
        }
    }

    fn story(
        &self,
        model: &DocumentModel,
        options: &LayoutReviewOptions,
        shown: &Shown<'_>,
        width_px: f64,
    ) -> Rc<Story> {
        let key = (shown.part.to_owned(), width_px.to_bits());
        if let Some(story) = self.stories.borrow().get(&key) {
            return Rc::clone(story);
        }
        let story = Rc::new(adapt_story(model, options, shown.content, width_px));
        self.stories.borrow_mut().insert(key, Rc::clone(&story));
        story
    }

    /// The story a page shows, laid out with that page's numbers.
    pub fn layout(
        &self,
        model: &DocumentModel,
        options: &LayoutReviewOptions,
        shown: &Shown<'_>,
        page: &LayoutPageBox,
        values: &PageFieldContext,
        cache: &MeasureCache,
    ) -> Rc<StoryLayout> {
        let width = (page.width_px - page.margin_left_px - page.margin_right_px).max(1.0);
        let story = self.story(model, options, shown, width);
        let numbers = if story.has_fields {
            format!(
                "{}|{}|{}",
                values.page, values.num_pages, values.section_pages
            )
        } else {
            String::new()
        };
        let key = ((shown.part.to_owned(), width.to_bits()), numbers);
        if let Some(layout) = self.placed.borrow().get(&key) {
            return Rc::clone(layout);
        }
        let measurer = SumMeasurer {
            cached: CachedMeasurer::new(cache),
            cache,
        };
        let layout = Rc::new(layout_story(&story, values, width, &measurer));
        // Every page of a long document has numbers of its own: keep what is near, not all of it.
        let mut placed = self.placed.borrow_mut();
        if placed.len() > 512 {
            placed.clear();
        }
        placed.insert(key, Rc::clone(&layout));
        layout
    }
}

/// The characters page numbers of a section are written with.
fn number_characters(section: &Value) -> std::str::Chars<'static> {
    match section
        .get("pageNumbering")
        .and_then(|n| n.get("format"))
        .and_then(Value::as_str)
        .unwrap_or("decimal")
    {
        "lowerRoman" => "0123456789ivxlcdm".chars(),
        "upperRoman" => "0123456789IVXLCDM".chars(),
        "lowerLetter" => "0123456789abcdefghijklmnopqrstuvwxyz".chars(),
        "upperLetter" => "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ".chars(),
        _ => "0123456789".chars(),
    }
}

/// Measured widths; text not measured on its own (a page number) is as wide as its characters.
struct SumMeasurer<'a> {
    cached: CachedMeasurer<'a>,
    cache: &'a MeasureCache,
}

impl TextMeasurer for SumMeasurer<'_> {
    fn width_of(&self, text: &str, font: &LayoutFontSpec) -> f64 {
        if let Some(width) = self.cache.width(&MeasureKey::width(font, text)) {
            return width;
        }
        let mut one = [0; 4];
        text.chars()
            .map(|c| {
                let c: &str = c.encode_utf8(&mut one);
                self.cached.width_of(c, font)
            })
            .sum()
    }

    fn line_height_of(&self, font: &LayoutFontSpec) -> f64 {
        self.cached.line_height_of(font)
    }

    fn ascent_of(&self, font: &LayoutFontSpec) -> Option<f64> {
        self.cached.ascent_of(font)
    }
}

/// Every paragraph's `runs` in `blocks`, table cells included. `cells` leads from a table row to its cells: rows are arrays
/// in the model and objects in the layout input.
fn each_runs(blocks: &mut [Value], f: &mut dyn FnMut(&mut Vec<Value>)) {
    for block in blocks {
        if let Some(runs) = block.get_mut("runs").and_then(Value::as_array_mut) {
            f(runs);
        }
        let rows = block.get_mut("rows").and_then(Value::as_array_mut);
        for row in rows.into_iter().flatten() {
            let cells = match row {
                Value::Array(cells) => Some(cells),
                other => other.get_mut("cells").and_then(Value::as_array_mut),
            };
            for cell in cells.into_iter().flatten() {
                if let Some(paragraphs) = cell.get_mut("paragraphs").and_then(Value::as_array_mut) {
                    each_runs(paragraphs, f);
                }
            }
        }
    }
}

/// Put a mark in place of the text of every page field: `FIELD`, a letter for what it shows, and a date's instruction.
fn mark_fields(blocks: &mut [Value]) -> bool {
    let mut any = false;
    each_runs(blocks, &mut |runs| {
        let mut last: Option<String> = None;
        for run in runs {
            if run.get("field").is_none() || is_field_locked(run) {
                last = None;
                continue;
            }
            let instr = run["field"]
                .get("instr")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            // Only the runs of a field's result say so, side by side; a `w:fldSimple` is one run with an id.
            let whole = run.get("fieldInstanceId").is_some();
            let again = !whole && last.as_ref() == Some(&instr);
            last = (!whole).then(|| instr.clone());
            let mark = match field_name(&instr).as_str() {
                "PAGE" => 'P',
                "NUMPAGES" => 'N',
                "SECTIONPAGES" => 'S',
                "DATE" | "TIME" => 'D',
                _ => continue,
            };
            // A result Word saved in several runs: the first shows all of it.
            let text = if again {
                String::new()
            } else {
                format!(
                    "{FIELD}{mark}{}",
                    if mark == 'D' { instr.as_str() } else { "" }
                )
            };
            any = true;
            if let Some(run) = run.as_object_mut() {
                run.insert("text".into(), Value::String(text));
                run.remove("field");
            }
        }
    });
    any
}

fn fill_fields(blocks: &mut [Value], values: &PageFieldContext) {
    each_runs(blocks, &mut |runs| {
        for run in runs {
            let Some(rest) = run
                .get("text")
                .and_then(Value::as_str)
                .and_then(|t| t.strip_prefix(FIELD))
            else {
                continue;
            };
            let text = match rest.chars().next() {
                Some('P') => values.page.clone(),
                Some('N') => values.num_pages.clone(),
                Some('S') => values.section_pages.clone(),
                _ => {
                    let instr = rest.get(1..).unwrap_or("");
                    date_field_result(
                        &field_name(instr),
                        instr,
                        values.year,
                        values.month,
                        values.day,
                        values.hour,
                        values.minute,
                    )
                }
            };
            run["text"] = Value::String(text);
        }
    });
}

fn adapt_story(
    model: &DocumentModel,
    options: &LayoutReviewOptions,
    content: &Value,
    width_px: f64,
) -> Story {
    let mut blocks: Vec<Value> = content
        .get("blocks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    each_runs(&mut blocks, &mut |runs| {
        for run in runs {
            // A page or column break means nothing here, and a watermark is painted behind the page.
            if let Some(run) = run.as_object_mut() {
                run.remove("break");
                if run
                    .get("image")
                    .is_some_and(|i| i.get("watermark").is_some())
                {
                    run.remove("image");
                    run.insert("text".into(), Value::String(String::new()));
                }
            }
        }
    });
    let has_fields = mark_fields(&mut blocks);
    let story = DocumentModel {
        format: model.format.clone(),
        blocks,
        page: serde_json::json!({
            "width": width_px, "height": ENDLESS_PX,
            "marginTop": 0.0, "marginRight": 0.0, "marginBottom": 0.0, "marginLeft": 0.0,
        }),
        warnings: Vec::new(),
        paragraph_styles: model.paragraph_styles.clone(),
        character_styles: model.character_styles.clone(),
        table_styles: model.table_styles.clone(),
        numbering_catalog: model.numbering_catalog.clone(),
        theme: model.theme.clone(),
        sections: None,
        footnotes: None,
        endnotes: None,
        footnote_num_fmt: None,
        endnote_num_fmt: None,
        even_and_odd_headers: false,
        auto_hyphenation: false,
        paragraph_spacing: model.paragraph_spacing,
        show_hidden: model.show_hidden,
        page_background: None,
        comments: None,
        track_changes: None,
        track_formatting: None,
        track_moves: None,
        media_part_names: Vec::new(),
        source_document_xml: None,
    };
    let (input, _, _) = prepare_layout_document_input_with_context(&story, options.clone());
    let mut blocks = input
        .sections
        .into_iter()
        .next()
        .map(|s| s.blocks)
        .unwrap_or_default();
    // Floating pictures stand on the page, not in the story's lines: the painter places them.
    for block in &mut blocks {
        if let Some(block) = block.as_object_mut() {
            block.remove("floats");
        }
    }
    Story { blocks, has_fields }
}

fn layout_story(
    story: &Story,
    values: &PageFieldContext,
    width_px: f64,
    measurer: &dyn TextMeasurer,
) -> StoryLayout {
    if story.blocks.is_empty() {
        return StoryLayout::default();
    }
    let mut blocks = story.blocks.clone();
    if story.has_fields {
        fill_fields(&mut blocks, values);
    }
    let after = blocks
        .last()
        .and_then(|b| b.get("spacingAfterTwips"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        / 15.0;
    let input = LayoutDocumentInput {
        sections: vec![LayoutSectionSerde {
            page: LayoutPageGeometry {
                width_px,
                height_px: ENDLESS_PX,
                margin_top_px: 0.0,
                margin_right_px: 0.0,
                margin_bottom_px: 0.0,
                margin_left_px: 0.0,
                chrome: None,
            },
            columns: None,
            blocks,
            section_break: None,
            vertical_align: None,
        }],
    };
    let mut pages = layout_document(&input, measurer).pages;
    let blocks = pages
        .first_mut()
        .and_then(|p| p.columns.first_mut())
        .map(|c| std::mem::take(&mut c.blocks))
        .unwrap_or_default();
    let bottom = blocks
        .iter()
        .map(|b| {
            let n = |key: &str| b.get(key).and_then(Value::as_f64).unwrap_or(0.0);
            n("yPx") + n("heightPx")
        })
        .fold(0.0, f64::max);
    StoryLayout {
        blocks,
        height_px: bottom + after,
    }
}
