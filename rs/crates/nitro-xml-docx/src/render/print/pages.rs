// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/docx/print-layout.ts; changes listed in PROVENANCE.md.

use nitro_xml_render::CommandBuffer;

use super::blocks::parse_block;
use super::change_bars::paint_change_bars;
use super::chrome::paint_chrome;
use super::dom::{js_num, Dom, StringIntern};
use super::header_footer::decorate_pages;
use super::line_numbers::{paint_line_number_labels, LineCounter};
use super::marks::{mark_fragment, paint_line_end};
use super::options::PrintLayoutOptions;
use super::page_borders::paint_page_border_box;
use super::picture::{paint_picture, PicturePaint};
use super::semantics::{index_model, SemanticsIndex};
use super::styles::inject_print_styles;
use super::table::paint_table;
use crate::layout::{
    css_font_stack, ligature_css, LayoutBlockBox, LayoutFragment, LayoutLine, LayoutLook,
    LayoutPageBox, LayoutParagraphBorder, LayoutParagraphBox, LayoutParagraphFrame, LayoutResult,
    DEFAULT_FONT_SIZE_PT,
};

const LEADER_CHARACTERS: &[(&str, &str)] = &[("dot", "."), ("hyphen", "-"), ("middleDot", "·")];

/// Where a paint call puts its pages: the whole document (replace the DOM root), or the next run of
/// pages appended to the page stack an earlier frame created.
#[derive(Clone, Copy, Debug)]
pub struct PagePaint {
    /// First page to paint.
    pub from: usize,
    /// One past the last page to paint.
    pub to: usize,
    /// `Some` appends under that earlier frame's page stack instead of starting a new root.
    pub append: Option<PageStack>,
}

/// The page stack a frame left in the DOM: its node id and the next free node id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageStack {
    pub container: u32,
    pub next_id: u32,
}

/// Paint one Print Layout frame into `buf` (caller-owned; this begins the buffer).
pub fn paint_print_layout<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    result: &LayoutResult,
    options: &PrintLayoutOptions<'_>,
) {
    let all = PagePaint {
        from: 0,
        to: result.pages.len(),
        append: None,
    };
    paint_print_pages(buf, intern, result, options, all);
}

/// The node ids a page's elements were created with: `first..end`. A page painted on its own owns a
/// contiguous run, so replacing it can free exactly those ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageSpan {
    pub first: u32,
    pub end: u32,
}

/// The node ids of a painted page, and of its header and footer: inside the page's own run as the page was painted,
/// outside it once they were painted again on their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaintedPage {
    pub page: PageSpan,
    pub chrome: Option<PageSpan>,
}

impl PaintedPage {
    /// Take a header painted apart from its page out of the DOM: the page's own ids do not cover it.
    fn drop_chrome<I: StringIntern>(&self, dom: &mut Dom<'_, I>) {
        if let Some(chrome) = self.chrome {
            if chrome.first < self.page.first || chrome.first >= self.page.end {
                dom.replace_child(chrome.first, 0, chrome.end);
            }
        }
    }
}

/// Paint pages `paint.from..paint.to` of `result`. Appending keeps what earlier frames put in the
/// DOM (node ids continue from `append.next_id`) and the commands still pending in `buf`, so a growing
/// document costs O(new pages) a frame.
/// Returns the page stack to append to next.
pub fn paint_print_pages<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    result: &LayoutResult,
    options: &PrintLayoutOptions<'_>,
    paint: PagePaint,
) -> PageStack {
    paint_print_pages_spans(buf, intern, result, options, paint).0
}

/// [`paint_print_pages`], also returning the node ids of each page painted (in page order).
pub fn paint_print_pages_spans<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    result: &LayoutResult,
    options: &PrintLayoutOptions<'_>,
    paint: PagePaint,
) -> (PageStack, Vec<PaintedPage>) {
    // An append extends whatever an earlier frame left pending, so it must not clear the buffer.
    if paint.append.is_none() {
        buf.begin();
    }
    let to = paint.to.min(result.pages.len());
    let from = paint.from.min(to);
    let (mut dom, container) = match paint.append {
        Some(stack) => (Dom::resume(buf, intern, stack.next_id), stack.container),
        None => {
            let mut dom = Dom::new(buf, intern);
            inject_print_styles(&mut dom, 0);
            let container = dom.el(0, "div");
            dom.class(container, "dve-print-pages");
            let zoom = if options.zoom.is_finite() && options.zoom > 0.0 {
                options.zoom
            } else {
                1.0
            };
            dom.style(container, "--dve-zoom", &js_num(zoom));
            if let Some(color) = options.page_color {
                dom.style(container, "--dve-page-color", color);
            }
            (dom, container)
        }
    };
    dom.attr(
        container,
        "data-page-count",
        &result.pages.len().to_string(),
    );

    let semantics = options.model.map(index_model).unwrap_or_default();
    let mut counter = LineCounter::default();
    let mut spans = Vec::with_capacity(to - from);
    for page_index in from..to {
        let first = dom.next_id();
        let (_, chrome) = paint_page(
            &mut dom,
            container,
            result,
            page_index,
            options,
            &semantics,
            &mut counter,
        );
        spans.push(PaintedPage {
            page: PageSpan {
                first,
                end: dom.next_id(),
            },
            chrome,
        });
    }
    (
        PageStack {
            container,
            next_id: dom.next_id(),
        },
        spans,
    )
}

/// Pages of an earlier frame's page stack to repaint, and the ones to drop.
pub struct PageEdits<'a> {
    /// `(page index, the node ids the page was painted with)`: the page is painted again and takes its place.
    pub replace: &'a [(usize, PaintedPage)],
    /// Pages past the end of the document: removed.
    pub remove: &'a [PaintedPage],
    /// `(page index, the node ids the page was painted with)`: only the header and footer are painted again.
    pub chrome: &'a [(usize, PaintedPage)],
    /// `(page index, the node ids the page was painted with)`: pages that stay as they are, but whose
    /// "Page N of M" label is told the current total.
    pub relabel: &'a [(usize, PaintedPage)],
}

/// Repaint single pages of the stack `stack` in place (the document is edited, the pages around them are
/// not). Only for pages that paint independently of the others (no line numbers, no page totals).
/// Returns the stack, and the new node ids of each replaced page in `edits.replace` order, then of each page in
/// `edits.chrome`.
pub fn paint_print_page_edits<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    result: &LayoutResult,
    options: &PrintLayoutOptions<'_>,
    stack: PageStack,
    edits: PageEdits<'_>,
) -> (PageStack, Vec<PaintedPage>) {
    let mut dom = Dom::resume(buf, intern, stack.next_id);
    dom.attr(
        stack.container,
        "data-page-count",
        &result.pages.len().to_string(),
    );
    let semantics = options.model.map(index_model).unwrap_or_default();
    let mut counter = LineCounter::default();
    let mut spans = Vec::with_capacity(edits.replace.len() + edits.chrome.len());
    for &(page_index, old) in edits.replace {
        let first = dom.next_id();
        let (sheet, chrome) = paint_page(
            &mut dom,
            stack.container,
            result,
            page_index,
            options,
            &semantics,
            &mut counter,
        );
        spans.push(PaintedPage {
            page: PageSpan {
                first,
                end: dom.next_id(),
            },
            chrome,
        });
        old.drop_chrome(&mut dom);
        dom.replace_child(old.page.first, sheet, old.page.end);
    }
    for &(page_index, old) in edits.chrome {
        let chrome = match (&options.chrome, old.chrome) {
            (Some(paint), Some(was)) => {
                let first = paint_chrome(
                    &mut dom,
                    old.page.first,
                    page_index,
                    &result.pages,
                    options,
                    paint,
                );
                let end = dom.next_id();
                dom.replace_child(was.first, first, was.end);
                Some(PageSpan { first, end })
            }
            _ => old.chrome,
        };
        spans.push(PaintedPage {
            page: old.page,
            chrome,
        });
    }
    for old in edits.remove {
        old.drop_chrome(&mut dom);
        dom.replace_child(old.page.first, 0, old.page.end);
    }
    for &(page_index, old) in edits.relabel {
        // A span starts with its page's sheet element.
        dom.attr(
            old.page.first,
            "aria-label",
            &page_label(page_index, result.pages.len()),
        );
    }
    (
        PageStack {
            container: stack.container,
            next_id: dom.next_id(),
        },
        spans,
    )
}

fn page_label(page_index: usize, total: usize) -> String {
    format!("Page {} of {}", page_index + 1, total)
}

/// One page of `result` as the next child of `container`; returns its sheet element and the node ids of its header and footer.
fn paint_page<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    container: u32,
    result: &LayoutResult,
    page_index: usize,
    options: &PrintLayoutOptions<'_>,
    semantics: &SemanticsIndex,
    counter: &mut LineCounter,
) -> (u32, Option<PageSpan>) {
    let page = &result.pages[page_index];
    let sheet = dom.el(container, "div");
    dom.class(sheet, "dve-print-page");
    dom.attr(sheet, "data-page-index", &page_index.to_string());
    // A page is structure for navigation, not content: the break between pages is never spoken.
    dom.attr(sheet, "role", "group");
    dom.attr(
        sheet,
        "aria-label",
        &page_label(page_index, result.pages.len()),
    );
    if options.current_page == Some(page_index) {
        dom.attr(sheet, "data-nitro-current", "1");
    }
    dom.px(sheet, "width", page.width_px);
    dom.px(sheet, "height", page.height_px);
    if let Some(borders) = options
        .page_borders
        .get(page.section_index)
        .and_then(|b| b.as_ref())
    {
        paint_page_border_box(dom, sheet, page, borders);
    }
    for (i, column) in page.columns.iter().enumerate() {
        if i > 0 {
            paint_column_rule(dom, sheet, page, &page.columns[i - 1], column);
        }
        let column_el = dom.el(sheet, "div");
        dom.class(column_el, "dve-print-column");
        dom.px(column_el, "top", page.margin_top_px);
        dom.px(column_el, "left", page.margin_left_px + column.x_px);
        dom.px(column_el, "width", column.width_px);
        dom.px(
            column_el,
            "height",
            page.height_px - page.margin_top_px - page.margin_bottom_px,
        );
        // Consecutive items of one list share a `role=list` wrapper (`display: contents`, so the
        // absolutely positioned paragraphs keep their column-relative geometry).
        let mut open_list: Option<(i64, u32)> = None;
        for value in &column.blocks {
            let Some(block) = parse_block(value) else {
                continue;
            };
            let list_id = match &block {
                LayoutBlockBox::Paragraph(p) => list_of(semantics, &p.block_id),
                LayoutBlockBox::Table(_) => None,
            };
            let target = match (list_id, open_list) {
                (Some(id), Some((open_id, el))) if id == open_id => el,
                (Some(id), _) => {
                    let el = dom.el(column_el, "div");
                    dom.attr(el, "role", "list");
                    dom.style(el, "display", "contents");
                    open_list = Some((id, el));
                    el
                }
                (None, _) => {
                    open_list = None;
                    column_el
                }
            };
            paint_block(
                dom,
                target,
                &block,
                column.width_px,
                options,
                semantics,
                "data-bid",
            );
        }
    }
    let mut bands: Vec<(usize, Vec<usize>)> = Vec::new();
    for (i, column) in page.columns.iter().enumerate() {
        let index = column.section_index.unwrap_or(page.section_index);
        if let Some((_, cols)) = bands.iter_mut().find(|(s, _)| *s == index) {
            cols.push(i);
        } else {
            bands.push((index, vec![i]));
        }
    }
    if !options.change_bars.is_empty() {
        let all: Vec<_> = page.columns.iter().collect();
        paint_change_bars(dom, sheet, page, &all, options.change_bars);
    }
    for (section_index, cols) in &bands {
        if let Some(numbering) = options
            .line_numbers
            .get(*section_index)
            .and_then(|n| n.as_ref())
        {
            let columns: Vec<_> = cols.iter().map(|i| &page.columns[*i]).collect();
            paint_line_number_labels(
                dom,
                sheet,
                page,
                *section_index,
                &columns,
                numbering,
                counter,
                options.suppressed_line_number_paragraphs,
            );
        }
    }
    if page.footnotes.as_ref().is_some_and(|n| !n.is_empty()) {
        paint_footnotes(dom, sheet, page, options);
    }
    if let Some(floats) = &page.floats {
        for float in floats {
            let el = paint_picture(
                dom,
                sheet,
                &PicturePaint {
                    part_name: &float.part_name,
                    content_type: &float.content_type,
                    width_px: float.width_px,
                    height_px: float.height_px,
                    chart: None,
                    alt: float.alt_text.as_deref().unwrap_or(""),
                    decorative: float.decorative,
                    look: float.look.map(|look| LayoutLook {
                        width_px: float.width_px,
                        height_px: float.height_px,
                        look,
                    }),
                },
                options.picture_urls,
                options.chart_spaces,
                options.chart_color_palettes,
                options.chart_svg_cache,
                options.model.and_then(|m| m.theme.as_ref()),
            );
            let mut class = String::from("dve-print-picture dve-print-float");
            if options.picture_urls.get(&float.part_name).is_none() {
                class = format!("dve-print-picture-missing {class}");
            }
            if float.behind_text {
                class.push_str(" dve-print-float-behind");
            }
            dom.class(el, &class);
            dom.px(el, "left", float.x_px);
            dom.px(el, "top", float.y_px);
        }
    }
    let chrome = match &options.chrome {
        Some(paint) => {
            let first = paint_chrome(dom, sheet, page_index, &result.pages, options, paint);
            Some(PageSpan {
                first,
                end: dom.next_id(),
            })
        }
        None => {
            decorate_pages(dom, &[sheet], page_index, &result.pages, options);
            None
        }
    };
    (sheet, chrome)
}

fn paint_column_rule<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    sheet: u32,
    page: &LayoutPageBox,
    previous: &crate::layout::LayoutColumnBox,
    column: &crate::layout::LayoutColumnBox,
) {
    let sep = column.separator.or(page.column_separator).unwrap_or(false);
    if !sep {
        return;
    }
    let prev_sec = previous.section_index.unwrap_or(page.section_index);
    let col_sec = column.section_index.unwrap_or(page.section_index);
    if prev_sec != col_sec {
        return;
    }
    let rule = dom.el(sheet, "div");
    dom.class(rule, "dve-print-column-rule");
    dom.style(rule, "position", "absolute");
    dom.px(
        rule,
        "left",
        page.margin_left_px + (previous.x_px + previous.width_px + column.x_px) / 2.0,
    );
    let start = column.start_y_px.unwrap_or(0.0);
    dom.px(rule, "top", page.margin_top_px + start);
    let end = column
        .end_y_px
        .unwrap_or(page.height_px - page.margin_top_px - page.margin_bottom_px);
    dom.px(rule, "height", end - start);
    dom.style(rule, "border-left", "1px solid currentColor");
}

/// The list a heading-free paragraph belongs to, by numbering id.
fn list_of(semantics: &SemanticsIndex, block_id: &str) -> Option<i64> {
    let s = semantics.get(block_id)?;
    if s.heading_level.is_some() {
        return None;
    }
    s.list.map(|(num_id, _)| num_id)
}

fn paint_block<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    parent: u32,
    block: &LayoutBlockBox,
    column_width_px: f64,
    options: &PrintLayoutOptions<'_>,
    semantics: &SemanticsIndex,
    id_attr: &str,
) -> u32 {
    match block {
        LayoutBlockBox::Paragraph(paragraph) => {
            paint_paragraph(dom, parent, paragraph, options, semantics, true, id_attr)
        }
        // Table cells are not wrapped in a list, so a list paragraph there stays a plain block.
        LayoutBlockBox::Table(table) => paint_table(
            dom,
            parent,
            table,
            column_width_px,
            |dom, parent, paragraph| {
                paint_paragraph(dom, parent, paragraph, options, semantics, false, id_attr);
            },
        ),
    }
}

/// A block of a header or footer, painted as the body's are; `id_attr` names the attribute that carries its id.
pub(super) fn paint_story_block<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    parent: u32,
    block: &serde_json::Value,
    width_px: f64,
    options: &PrintLayoutOptions<'_>,
    id_attr: &str,
) {
    if let Some(block) = parse_block(block) {
        paint_block(
            dom,
            parent,
            &block,
            width_px,
            options,
            &SemanticsIndex::new(),
            id_attr,
        );
    }
}

fn paint_paragraph<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    parent: u32,
    paragraph: &LayoutParagraphBox,
    options: &PrintLayoutOptions<'_>,
    semantics: &SemanticsIndex,
    in_list_wrapper: bool,
    id_attr: &str,
) -> u32 {
    let el = dom.el(parent, "div");
    dom.class(el, "dve-print-block");
    // `data-bid`: the loader's caret hit-test maps a pointer position back to this paragraph.
    dom.attr(el, id_attr, &paragraph.block_id);
    if let Some(s) = semantics.get(&paragraph.block_id) {
        if let Some(level) = s.heading_level {
            dom.attr(el, "role", "heading");
            dom.attr(el, "aria-level", &level.to_string());
        } else if let (Some((_, level)), true) = (s.list, in_list_wrapper) {
            dom.attr(el, "role", "listitem");
            dom.attr(el, "aria-level", &(level + 1).to_string());
        }
    }
    dom.px(el, "top", paragraph.y_px);
    dom.px(el, "height", paragraph.height_px);
    if let Some((left, width)) = paragraph.cap {
        // Over the lines beside it, so that it can be clicked.
        dom.px(el, "left", left);
        dom.px(el, "width", width);
        dom.style(el, "z-index", "1");
    }
    if let Some(frame) = &paragraph.frame {
        paint_paragraph_frame(dom, el, frame, paragraph.height_px);
    }
    for line in &paragraph.lines {
        let line_el = paint_line(dom, el, line, options);
        // A dropped letter's own mark would cover the text beside it.
        if let Some(marks) = options.marks.filter(|_| paragraph.cap.is_none()) {
            let section = marks.sections.get(&paragraph.block_id);
            paint_line_end(dom, line_el, line, section.map(String::as_str));
        }
    }
    el
}

fn paint_paragraph_frame<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    parent: u32,
    frame: &LayoutParagraphFrame,
    height_px: f64,
) {
    let el = dom.el(parent, "div");
    dom.class(el, "dve-print-paragraph-frame");
    dom.px(el, "left", frame.left_px);
    dom.px(el, "width", frame.width_px);
    dom.px(el, "height", height_px);
    if let Some(shading) = &frame.shading {
        dom.style(el, "background", shading);
    }
    if let Some(borders) = &frame.borders {
        side(dom, el, "top", borders.top.as_ref());
        side(dom, el, "right", borders.right.as_ref());
        side(dom, el, "bottom", borders.bottom.as_ref());
        side(dom, el, "left", borders.left.as_ref());
    }
}

fn side<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    el: u32,
    name: &str,
    line: Option<&LayoutParagraphBorder>,
) {
    let Some(line) = line else { return };
    let prop = format!("border-{name}");
    let val = format!("{}px {} {}", js_num(line.width_px), line.style, line.color);
    dom.style(el, &prop, &val);
}

fn paint_line<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    parent: u32,
    line: &LayoutLine,
    options: &PrintLayoutOptions<'_>,
) -> u32 {
    let line_el = dom.el(parent, "div");
    dom.class(line_el, "dve-print-line");
    if let Some(n) = line.trailing_hidden {
        dom.attr(line_el, "data-trail", &n.to_string());
    }
    if line.ends.as_deref().is_some_and(|e| e.starts_with("line")) {
        // A line break is a character the caret counts.
        dom.attr(line_el, "data-brk", "");
    }
    dom.px(line_el, "top", line.y_px);
    dom.px(line_el, "height", line.height_px);
    for fragment in &line.fragments {
        if let Some(math) = fragment.object.as_ref().and_then(|o| o.math.as_ref()) {
            paint_equation(dom, line_el, fragment, math);
            continue;
        }
        if let Some(object) = &fragment.object {
            let picture = paint_picture(
                dom,
                line_el,
                &PicturePaint {
                    part_name: &object.part_name,
                    content_type: &object.content_type,
                    width_px: object.width_px,
                    height_px: object.height_px,
                    chart: object.chart.as_ref(),
                    alt: object.alt_text.as_deref().unwrap_or(""),
                    decorative: object.decorative,
                    look: object.look,
                },
                options.picture_urls,
                options.chart_spaces,
                options.chart_color_palettes,
                options.chart_svg_cache,
                options.model.and_then(|m| m.theme.as_ref()),
            );
            dom.px(picture, "left", fragment.x_px);
            dom.px(picture, "top", fragment.top_px.unwrap_or(0.0));
            continue;
        }
        if fragment.leader.is_some() {
            let leader = paint_leader(dom, line_el, fragment);
            if options.marks.is_some() {
                mark_fragment(dom, leader, fragment);
            }
            continue;
        }
        if fragment.text.is_empty() && fragment.width_px == 0.0 {
            continue;
        }
        let span = dom.el(line_el, "span");
        dom.attr(span, "data-run", &fragment.run_index.to_string());
        style_fragment(dom, span, fragment);
        if options.marks.is_some() {
            mark_fragment(dom, span, fragment);
        }
    }
    line_el
}

/// An equation on the line: its built-up drawing, read out as its linear text.
fn paint_equation<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    parent: u32,
    fragment: &LayoutFragment,
    math: &crate::layout::LayoutMath,
) {
    let el = dom.el(parent, "span");
    dom.class(el, "dve-print-equation");
    dom.attr(el, "data-run", &fragment.run_index.to_string());
    dom.attr(el, "role", "math");
    dom.attr(el, "aria-label", &math.linear);
    dom.style(el, "position", "absolute");
    dom.style(el, "display", "block");
    dom.style(el, "line-height", "0");
    dom.px(el, "left", fragment.x_px);
    dom.px(el, "top", fragment.top_px.unwrap_or(0.0));
    if let Some(color) = &fragment.color {
        dom.style(el, "color", color);
    }
    dom.markup(el, &math.svg);
}

fn paint_leader<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    parent: u32,
    fragment: &LayoutFragment,
) -> u32 {
    let el = dom.el(parent, "span");
    let mut blank = fragment.clone();
    blank.text.clear();
    style_fragment(dom, el, &blank);
    dom.class(el, "dve-print-leader");
    let scale = fragment.text_scale_percent.unwrap_or(100.0) / 100.0;
    let width = if scale == 0.0 {
        fragment.width_px
    } else {
        fragment.width_px / scale
    };
    dom.px(el, "width", width);
    dom.style(el, "overflow", "hidden");
    dom.style(el, "text-align", "right");
    let leader = fragment.leader.as_deref().unwrap_or("");
    let character = LEADER_CHARACTERS
        .iter()
        .find(|(k, _)| *k == leader)
        .map(|(_, c)| *c);
    if let Some(character) = character {
        let size_px = fragment.font_size_pt.unwrap_or(DEFAULT_FONT_SIZE_PT) * 96.0 / 72.0;
        let denom = (if scale == 0.0 { 1.0 } else { scale }) * size_px * 0.25;
        let count = if denom == 0.0 {
            1
        } else {
            (fragment.width_px / denom).ceil() as usize + 1
        };
        dom.text(el, &character.repeat(count));
        dom.style(el, "direction", "rtl");
    } else {
        dom.style(el, "height", "1em");
        let px = if leader == "heavy" { 2 } else { 1 };
        dom.style(el, "border-bottom", &format!("{px}px solid currentColor"));
    }
    el
}

fn style_fragment<I: StringIntern>(dom: &mut Dom<'_, I>, el: u32, fragment: &LayoutFragment) {
    dom.style(el, "position", "absolute");
    dom.px(el, "left", fragment.x_px);
    dom.style(el, "white-space", "pre");
    if fragment.bold == Some(true) {
        dom.style(el, "font-weight", "700");
    }
    if fragment.italic == Some(true) {
        dom.style(el, "font-style", "italic");
    }
    dom.style(
        el,
        "font-family",
        &css_font_stack(fragment.font_family.as_deref()),
    );
    let size = fragment.font_size_pt.unwrap_or(DEFAULT_FONT_SIZE_PT)
        * if fragment.script.is_some() { 0.65 } else { 1.0 };
    dom.style(el, "font-size", &format!("{}pt", js_num(size)));
    let scale = fragment.text_scale_percent.unwrap_or(100.0) / 100.0;
    if fragment.text.is_empty() {
        let width = if scale == 0.0 {
            fragment.width_px
        } else {
            fragment.width_px / scale
        };
        dom.px(el, "width", width);
    }
    if scale != 1.0 {
        dom.style(el, "transform", &format!("scaleX({})", js_num(scale)));
        dom.style(el, "transform-origin", "left center");
    }
    if let Some(spacing) = fragment.character_spacing_px {
        let px = if scale == 0.0 { 0.0 } else { spacing / scale };
        dom.px(el, "letter-spacing", px);
    }
    if let Some(threshold) = fragment.kerning_threshold_pt {
        let size_pt = fragment.font_size_pt.unwrap_or(DEFAULT_FONT_SIZE_PT);
        let kern = if threshold > 0.0 && size_pt >= threshold {
            "normal"
        } else {
            "none"
        };
        dom.style(el, "font-kerning", kern);
    }
    if let Some(top) = fragment.top_px {
        dom.px(el, "top", top);
    }
    if let Some(h) = fragment.box_height_px {
        dom.px(el, "line-height", h);
    }
    if let Some(color) = &fragment.color {
        dom.style(el, "color", color);
    }
    if let Some(ligatures) = &fragment.ligatures {
        dom.style(el, "font-variant-ligatures", &ligature_css(ligatures));
    }
    if fragment.small_caps == Some(true) {
        dom.style(el, "font-variant", "small-caps");
    }
    let mut lines: Vec<&str> = Vec::new();
    if fragment.underline == Some(true) {
        lines.push("underline");
    }
    if fragment.strike == Some(true) || fragment.double_strike == Some(true) {
        lines.push("line-through");
    }
    if !lines.is_empty() {
        dom.style(el, "text-decoration-line", &lines.join(" "));
    }
    if fragment.double_strike == Some(true) {
        dom.style(el, "text-decoration-style", "double");
    }
    if let Some(css) = fragment.highlight.as_deref().and_then(highlight_css) {
        dom.style(el, "background-color", css);
    } else if let Some(tint) = &fragment.comment_color {
        dom.style(el, "background-color", tint);
    }
    if let Some(ids) = &fragment.comment_ids {
        dom.attr(el, "data-cids", ids);
    }
    dom.text(el, &fragment.text);
}

fn highlight_css(name: &str) -> Option<&'static str> {
    Some(match name {
        "yellow" => "#FFFF00",
        "green" => "#00FF00",
        "cyan" => "#00FFFF",
        "magenta" => "#FF00FF",
        "blue" => "#0000FF",
        "red" => "#FF0000",
        "darkBlue" => "#000080",
        "darkCyan" => "#008080",
        "darkGreen" => "#008000",
        "darkMagenta" => "#800080",
        "darkRed" => "#800000",
        "darkYellow" => "#808000",
        "darkGray" => "#808080",
        "lightGray" => "#C0C0C0",
        "black" => "#000000",
        "white" => "#FFFFFF",
        _ => return None,
    })
}

fn paint_footnotes<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    sheet: u32,
    page: &LayoutPageBox,
    options: &PrintLayoutOptions<'_>,
) {
    let notes = page.footnotes.as_deref().unwrap_or(&[]);
    let height_px: f64 = notes.iter().map(|n| n.height_px).sum();
    let width_px = page.width_px - page.margin_left_px - page.margin_right_px;
    let area = dom.el(sheet, "div");
    dom.class(area, "dve-print-footnotes");
    dom.attr(area, "role", "group");
    dom.attr(area, "aria-label", "Footnotes");
    dom.px(area, "left", page.margin_left_px);
    dom.px(area, "width", width_px);
    dom.px(
        area,
        "top",
        page.height_px - page.margin_bottom_px - height_px,
    );
    dom.px(area, "height", height_px);
    let separator = dom.el(area, "div");
    dom.class(separator, "dve-print-footnote-separator");
    for note in notes {
        let note_el = dom.el(area, "div");
        dom.class(note_el, "dve-print-footnote");
        dom.attr(note_el, "data-note-id", &note.id);
        dom.px(note_el, "top", note.y_px);
        dom.px(note_el, "height", note.height_px);
        for paragraph in &note.paragraphs {
            paint_paragraph(
                dom,
                note_el,
                paragraph,
                options,
                &SemanticsIndex::new(),
                false,
                "data-bid",
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::dom::StringIntern;
    use super::super::options::{PrintLayoutOptions, PrintNow};
    use super::*;
    use crate::review_formatting_display::ReviewDisplayMode;
    use serde_json::json;
    use std::collections::{HashMap, HashSet};

    struct Rec(Vec<String>);
    impl StringIntern for Rec {
        fn intern(&mut self, s: &str) -> u32 {
            if let Some(i) = self.0.iter().position(|x| x == s) {
                return i as u32;
            }
            self.0.push(s.to_string());
            (self.0.len() - 1) as u32
        }
    }

    #[test]
    fn column_block_json_paints_fragment_text() {
        // Catches: column.blocks `kind` tag failing to deserialize into LayoutBlockBox, so body text never reaches the frame.
        let block = json!({
            "kind": "paragraph",
            "blockId": "p1",
            "yPx": 0.0,
            "heightPx": 20.0,
            "lines": [{
                "yPx": 0.0,
                "heightPx": 20.0,
                "fragments": [{ "text": "Hi", "xPx": 1.0, "widthPx": 12.0, "runIndex": 0 }],
                "sourceStart": 0,
                "sourceEnd": 2
            }]
        });
        let result = LayoutResult {
            pages: vec![LayoutPageBox {
                index: 0,
                section_index: 0,
                section_indices: None,
                page_in_section: 0,
                width_px: 100.0,
                height_px: 100.0,
                margin_top_px: 10.0,
                margin_right_px: 10.0,
                margin_bottom_px: 10.0,
                margin_left_px: 10.0,
                columns: vec![crate::layout::LayoutColumnBox {
                    x_px: 0.0,
                    width_px: 80.0,
                    blocks: vec![block],
                    section_index: None,
                    start_y_px: None,
                    end_y_px: None,
                    separator: None,
                }],
                column_separator: None,
                floats: None,
                footnotes: None,
            }],
            approximations: Vec::new(),
        };
        let lines = Vec::new();
        let borders = Vec::new();
        let suppressed = HashSet::new();
        let urls = HashMap::new();
        let charts = HashMap::new();
        let palettes = HashMap::new();
        let chart_svg_cache = HashMap::new();
        let options = PrintLayoutOptions {
            line_numbers: &lines,
            page_borders: &borders,
            suppressed_line_number_paragraphs: &suppressed,
            picture_urls: &urls,
            chart_spaces: &charts,
            chart_color_palettes: &palettes,
            model: None,
            review_mode: ReviewDisplayMode::All,
            marks: None,
            change_bars: &HashMap::new(),
            now: PrintNow::default(),
            page_color: None,
            zoom: 1.0,
            current_page: Some(0),
            chrome: None,
            chart_svg_cache: &chart_svg_cache,
        };
        let mut buf = CommandBuffer::new();
        let mut intern = Rec(Vec::new());
        paint_print_layout(&mut buf, &mut intern, &result, &options);
        assert!(
            intern.0.iter().any(|s| s == "Hi"),
            "fragment text missing from the frame: {:?}",
            intern.0.iter().filter(|s| s.len() < 8).collect::<Vec<_>>()
        );
        assert!(intern.0.iter().any(|s| s == "dve-print-line"));
    }

    #[test]
    fn catches_small_caps_painting_lowercase_at_full_size() {
        // Catches: Small caps leaving the painted run in mixed case at full size, so lowercase letters stay tall.
        let block = json!({
            "kind": "paragraph",
            "blockId": "p1",
            "yPx": 0.0,
            "heightPx": 20.0,
            "lines": [{
                "yPx": 0.0,
                "heightPx": 20.0,
                "fragments": [{
                    "text": "Hi",
                    "xPx": 1.0,
                    "widthPx": 12.0,
                    "runIndex": 0,
                    "smallCaps": true
                }],
                "sourceStart": 0,
                "sourceEnd": 2
            }]
        });
        let result = LayoutResult {
            pages: vec![LayoutPageBox {
                index: 0,
                section_index: 0,
                section_indices: None,
                page_in_section: 0,
                width_px: 100.0,
                height_px: 100.0,
                margin_top_px: 10.0,
                margin_right_px: 10.0,
                margin_bottom_px: 10.0,
                margin_left_px: 10.0,
                columns: vec![crate::layout::LayoutColumnBox {
                    x_px: 0.0,
                    width_px: 80.0,
                    blocks: vec![block],
                    section_index: None,
                    start_y_px: None,
                    end_y_px: None,
                    separator: None,
                }],
                column_separator: None,
                floats: None,
                footnotes: None,
            }],
            approximations: Vec::new(),
        };
        let lines = Vec::new();
        let borders = Vec::new();
        let suppressed = HashSet::new();
        let urls = HashMap::new();
        let charts = HashMap::new();
        let palettes = HashMap::new();
        let chart_svg_cache = HashMap::new();
        let options = PrintLayoutOptions {
            line_numbers: &lines,
            page_borders: &borders,
            suppressed_line_number_paragraphs: &suppressed,
            picture_urls: &urls,
            chart_spaces: &charts,
            chart_color_palettes: &palettes,
            model: None,
            review_mode: ReviewDisplayMode::All,
            marks: None,
            change_bars: &HashMap::new(),
            now: PrintNow::default(),
            page_color: None,
            zoom: 1.0,
            current_page: Some(0),
            chrome: None,
            chart_svg_cache: &chart_svg_cache,
        };
        let mut buf = CommandBuffer::new();
        let mut intern = Rec(Vec::new());
        paint_print_layout(&mut buf, &mut intern, &result, &options);
        assert!(intern.0.iter().any(|s| s == "Hi"));
        assert!(intern.0.iter().any(|s| s == "font-variant"));
        assert!(intern.0.iter().any(|s| s == "small-caps"));
    }

    #[test]
    fn catches_double_strike_painting_one_line() {
        // Catches: Double strikethrough painting a single line-through, so it looks like ordinary strike.
        let block = json!({
            "kind": "paragraph",
            "blockId": "p1",
            "yPx": 0.0,
            "heightPx": 20.0,
            "lines": [{
                "yPx": 0.0,
                "heightPx": 20.0,
                "fragments": [{
                    "text": "Hi",
                    "xPx": 1.0,
                    "widthPx": 12.0,
                    "runIndex": 0,
                    "doubleStrike": true
                }],
                "sourceStart": 0,
                "sourceEnd": 2
            }]
        });
        let result = LayoutResult {
            pages: vec![LayoutPageBox {
                index: 0,
                section_index: 0,
                section_indices: None,
                page_in_section: 0,
                width_px: 100.0,
                height_px: 100.0,
                margin_top_px: 10.0,
                margin_right_px: 10.0,
                margin_bottom_px: 10.0,
                margin_left_px: 10.0,
                columns: vec![crate::layout::LayoutColumnBox {
                    x_px: 0.0,
                    width_px: 80.0,
                    blocks: vec![block],
                    section_index: None,
                    start_y_px: None,
                    end_y_px: None,
                    separator: None,
                }],
                column_separator: None,
                floats: None,
                footnotes: None,
            }],
            approximations: Vec::new(),
        };
        let lines = Vec::new();
        let borders = Vec::new();
        let suppressed = HashSet::new();
        let urls = HashMap::new();
        let charts = HashMap::new();
        let palettes = HashMap::new();
        let chart_svg_cache = HashMap::new();
        let options = PrintLayoutOptions {
            line_numbers: &lines,
            page_borders: &borders,
            suppressed_line_number_paragraphs: &suppressed,
            picture_urls: &urls,
            chart_spaces: &charts,
            chart_color_palettes: &palettes,
            model: None,
            review_mode: ReviewDisplayMode::All,
            marks: None,
            change_bars: &HashMap::new(),
            now: PrintNow::default(),
            page_color: None,
            zoom: 1.0,
            current_page: Some(0),
            chrome: None,
            chart_svg_cache: &chart_svg_cache,
        };
        let mut buf = CommandBuffer::new();
        let mut intern = Rec(Vec::new());
        paint_print_layout(&mut buf, &mut intern, &result, &options);
        assert!(intern.0.iter().any(|s| s == "line-through"));
        assert!(intern.0.iter().any(|s| s == "text-decoration-style"));
        assert!(intern.0.iter().any(|s| s == "double"));
    }
    #[test]
    fn appended_page_slices_paint_the_same_as_one_pass() {
        // Catches: a long document painted in page slices diverging from one whole paint (node ids restarting, or the
        // footer's page number taken from the slice instead of the document), which no short corpus file exercises.
        let page = |i: usize| LayoutPageBox {
            index: i,
            section_index: 0,
            section_indices: None,
            page_in_section: i,
            width_px: 100.0,
            height_px: 100.0,
            margin_top_px: 10.0,
            margin_right_px: 10.0,
            margin_bottom_px: 10.0,
            margin_left_px: 10.0,
            columns: vec![crate::layout::LayoutColumnBox {
                x_px: 0.0,
                width_px: 80.0,
                blocks: vec![json!({
                    "kind": "paragraph", "blockId": format!("p{i}"), "yPx": 0.0, "heightPx": 20.0,
                    "lines": [{ "yPx": 0.0, "heightPx": 20.0, "sourceStart": 0, "sourceEnd": 2,
                        "fragments": [{ "text": format!("T{i}"), "xPx": 1.0, "widthPx": 12.0, "runIndex": 0 }] }]
                })],
                section_index: None,
                start_y_px: None,
                end_y_px: None,
                separator: None,
            }],
            column_separator: None,
            floats: None,
            footnotes: None,
        };
        let result = LayoutResult {
            pages: (0..20).map(page).collect(),
            approximations: Vec::new(),
        };
        let model = crate::body::DocumentModel {
            format: "docx".into(),
            blocks: Vec::new(),
            page: json!({}),
            warnings: Vec::new(),
            paragraph_styles: None,
            character_styles: None,
            table_styles: None,
            numbering_catalog: None,
            theme: None,
            sections: Some(vec![json!({
                "footers": { "default": { "blocks": [{ "type": "paragraph",
                    "runs": [{ "text": "x", "field": { "instr": "PAGE" } }] }] } }
            })]),
            footnotes: None,
            endnotes: None,
            footnote_num_fmt: None,
            endnote_num_fmt: None,
            even_and_odd_headers: false,
            auto_hyphenation: false,
            paragraph_spacing: Default::default(),
            show_hidden: false,
            page_background: None,
            comments: None,
            track_changes: None,
            track_formatting: None,
            track_moves: None,
            media_part_names: Vec::new(),
            source_document_xml: None,
        };
        let (lines, borders, suppressed) = (Vec::new(), Vec::new(), HashSet::new());
        let (urls, charts, palettes, svg) = (
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
            HashMap::new(),
        );
        let bars = HashMap::new();
        let options = PrintLayoutOptions {
            line_numbers: &lines,
            page_borders: &borders,
            suppressed_line_number_paragraphs: &suppressed,
            picture_urls: &urls,
            chart_spaces: &charts,
            chart_color_palettes: &palettes,
            model: Some(&model),
            review_mode: ReviewDisplayMode::All,
            marks: None,
            change_bars: &bars,
            now: PrintNow::default(),
            page_color: None,
            zoom: 1.0,
            current_page: Some(0),
            chrome: None,
            chart_svg_cache: &svg,
        };
        let mut whole = CommandBuffer::new();
        let mut intern = Rec(Vec::new());
        paint_print_layout(&mut whole, &mut intern, &result, &options);
        let whole = whole.take();

        let mut buf = CommandBuffer::new();
        let mut first = |from, to, append| {
            let stack = paint_print_pages(
                &mut buf,
                &mut intern,
                &result,
                &options,
                PagePaint { from, to, append },
            );
            (stack, buf.take())
        };
        let (stack, head) = first(0, 8, None);
        let (stack, mid) = first(8, 14, Some(stack));
        let (_, tail) = first(14, 20, Some(stack));
        let sliced: Vec<u8> = [head, mid, tail].concat();

        // The DOM the commands build, ids dropped: tag, attributes, styles, text, children in creation order.
        fn dom(bytes: &[u8], strings: &[String]) -> String {
            use std::collections::BTreeMap;
            #[derive(Default)]
            struct Node {
                tag: String,
                attrs: BTreeMap<String, String>,
                text: String,
                kids: Vec<u32>,
            }
            let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
            let str_at = |i: usize| strings[u32_at(i) as usize].clone();
            let mut nodes: BTreeMap<u32, Node> = BTreeMap::new();
            let mut roots = Vec::new();
            let mut i = 0;
            while i < bytes.len() {
                match bytes[i] {
                    5 => {
                        let (id, parent) = (u32_at(i + 1), u32_at(i + 9));
                        let tag = str_at(i + 5);
                        nodes.insert(
                            id,
                            Node {
                                tag,
                                ..Node::default()
                            },
                        );
                        match nodes.get_mut(&parent) {
                            Some(p) => p.kids.push(id),
                            None => roots.push(id),
                        }
                        i += 13;
                    }
                    6 | 9 => {
                        let key = format!("{}{}", bytes[i], str_at(i + 5));
                        let val = str_at(i + 9);
                        nodes
                            .get_mut(&u32_at(i + 1))
                            .unwrap()
                            .attrs
                            .insert(key, val);
                        i += 13;
                    }
                    8 => {
                        let text = str_at(i + 5);
                        nodes.get_mut(&u32_at(i + 1)).unwrap().text = text;
                        i += 9;
                    }
                    op => panic!("unexpected opcode {op}"),
                }
            }
            fn walk(nodes: &BTreeMap<u32, Node>, id: u32, out: &mut String) {
                let n = &nodes[&id];
                out.push_str(&format!("<{} {:?} {:?}>", n.tag, n.attrs, n.text));
                for k in &n.kids {
                    walk(nodes, *k, out);
                }
                out.push_str("</>");
            }
            let mut out = String::new();
            for r in roots {
                walk(&nodes, r, &mut out);
            }
            out
        }
        let (whole_dom, sliced_dom) = (dom(&whole, &intern.0), dom(&sliced, &intern.0));
        assert!(
            whole_dom.contains("20"),
            "the last page's footer number is missing"
        );
        assert!(
            whole_dom == sliced_dom,
            "sliced paint builds a different DOM than the whole paint"
        );
    }
}
