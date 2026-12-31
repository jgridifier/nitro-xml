// SPDX-License-Identifier: MIT
//! Headers and footers on the page, painted from their own layout ([`crate::layout::chrome`]).
//!
//! Everything a page's header and footer put in the DOM sits in one element, so it can be painted again without the page
//! ([`paint_chrome`]). A story being edited gives its lines the ids the caret looks for; on every other page they are
//! `data-hid`, which no caret, selection or search takes for the document's text.

use std::cell::OnceCell;

use super::dom::{Dom, StringIntern};
use super::header_footer::{page_values, paint_floating_pictures, paint_watermark, watermark_text};
use super::options::PrintLayoutOptions;
use super::pages::paint_story_block;
use crate::layout::chrome::{distance_px, slot_of, story_of, Chrome};
use crate::layout::{
    page_number_values, page_numbers, LayoutPageBox, LayoutReviewOptions, MeasureCache,
};

/// The story someone is typing in: the header or footer of one page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveStory {
    pub page: usize,
    pub header: bool,
}

/// What [`paint_chrome`] needs besides the print options.
pub struct ChromePaint<'a> {
    pub chrome: &'a Chrome,
    pub cache: &'a MeasureCache,
    pub review: LayoutReviewOptions,
    pub active: Option<ActiveStory>,
    /// Page numbers of the whole document, as text and as a count, worked out for the first page painted.
    pub numbers: OnceCell<(Vec<String>, Vec<i32>)>,
}

/// The header and footer of page `index`, in one element under `sheet`; returns it.
pub fn paint_chrome<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    sheet: u32,
    index: usize,
    pages: &[LayoutPageBox],
    options: &PrintLayoutOptions<'_>,
    paint: &ChromePaint<'_>,
) -> u32 {
    let root = dom.el(sheet, "div");
    dom.class(root, "dve-print-chrome");
    let (Some(model), Some(page)) = (options.model, pages.get(index)) else {
        return root;
    };
    let (labels, values) = paint
        .numbers
        .get_or_init(|| (page_numbers(model, pages), page_number_values(model, pages)));
    let label = labels.get(index).cloned().unwrap_or_default();
    let number = values.get(index).copied().unwrap_or(index as i32 + 1);
    let slot = slot_of(model, page, number);
    let values = page_values(pages, page, label, options);
    for kind in ["headers", "footers"] {
        let header = kind == "headers";
        let Some(shown) = story_of(model, page.section_index, kind, slot) else {
            continue;
        };
        let story = paint
            .chrome
            .layout(model, &paint.review, &shown, page, &values, paint.cache);
        let active = paint.active
            == Some(ActiveStory {
                page: index,
                header,
            });
        let distance = distance_px(model, page.section_index, kind);
        let el = dom.el(root, "div");
        dom.class(
            el,
            match (header, active) {
                (true, false) => "dve-print-header",
                (false, false) => "dve-print-footer",
                (true, true) => "dve-print-header dve-story-on",
                (false, true) => "dve-print-footer dve-story-on",
            },
        );
        dom.attr(el, "role", "group");
        dom.attr(el, "aria-label", if header { "Header" } else { "Footer" });
        dom.px(el, "left", page.margin_left_px);
        dom.px(el, "right", page.margin_right_px);
        dom.px(el, if header { "top" } else { "bottom" }, distance);
        dom.px(el, "height", story.height_px);
        let width = (page.width_px - page.margin_left_px - page.margin_right_px).max(1.0);
        let attr = if active { "data-bid" } else { "data-hid" };
        for block in &story.blocks {
            paint_story_block(dom, el, block, width, options, attr);
        }
        let top = if header {
            distance
        } else {
            page.height_px - distance - story.height_px
        };
        paint_floating_pictures(dom, root, shown.content, page, top, options);
        if header {
            if let Some(mark) = watermark_text(shown.content, page, options.review_mode) {
                // Created after columns; z-index 0 keeps it behind text, matching Word.
                paint_watermark(dom, root, page, &mark);
            }
        }
    }
    root
}
