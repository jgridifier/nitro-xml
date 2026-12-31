// SPDX-License-Identifier: MIT
//! Home > \u{b6}: the formatting marks. A dot for each space, an arrow for each tab, and what ends a line, a paragraph or a
//! section.
//!
//! The marks are drawn by the style sheet, from `data-mk` and `data-m`: none of them is text of the page, so the cursor, a
//! selection, Find and a copy see the document alone. They do not print.

use std::collections::HashMap;

use serde_json::Value;

use super::dom::{Dom, StringIntern};
use crate::layout::{LayoutFragment, LayoutLine};

/// What the painter needs to know beyond the lines.
#[derive(Default)]
pub struct MarksPaint {
    /// The paragraph that ends a section, and what its break is called.
    pub sections: HashMap<String, String>,
}

impl MarksPaint {
    pub fn of(sections: Option<&[Value]>) -> Self {
        let all = sections.unwrap_or(&[]);
        // How a section starts stands with that section; its break stands at the end of the one before.
        let named = all.iter().zip(all.iter().skip(1)).filter_map(|(at, next)| {
            let id = at.get("endsAtBlockId")?.as_str()?;
            let kind = match next.get("type").and_then(Value::as_str) {
                Some("continuous") => "Continuous",
                Some("evenPage") => "Even Page",
                Some("oddPage") => "Odd Page",
                Some("nextColumn") => "Column",
                _ => "Next Page",
            };
            Some((id.to_owned(), format!("Section Break ({kind})")))
        });
        Self {
            sections: named.collect(),
        }
    }
}

/// Mark the painted `fragment` when it is white space, or hidden text.
pub(super) fn mark_fragment<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    el: u32,
    fragment: &LayoutFragment,
) {
    if fragment.vanish == Some(true) {
        dom.attr(el, "data-mk", "hidden");
        return;
    }
    let tab = fragment.text.is_empty() && fragment.width_px > 0.0;
    let count = fragment.text.chars().count();
    let spaces = count > 0 && fragment.text.chars().all(|c| c == ' ' || c == '\u{a0}');
    if tab {
        dom.attr(el, "data-mk", "tab");
    } else if spaces {
        let fixed = fragment.text.contains('\u{a0}');
        dom.attr(el, "data-mk", if fixed { "nbsp" } else { "sp" });
        dom.px(el, "--mark", fragment.width_px / count as f64);
    } else {
        return;
    }
    dom.px(el, "--mark-w", fragment.width_px);
}

/// The marks after the last word of `line`. `section` names the section break its paragraph ends with.
pub(super) fn paint_line_end<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    parent: u32,
    line: &LayoutLine,
    section: Option<&str>,
) {
    let last = line.fragments.iter().max_by_key(|f| f.source_end);
    let right = |f: &LayoutFragment| f.x_px + f.width_px;
    let mut at = line.empty_at_px.unwrap_or(0.0);
    // The text of a right-to-left line ends at its left.
    let mut toward_left = false;
    if let Some(last) = last {
        toward_left =
            line.fragments.len() > 1 && line.fragments.iter().all(|f| f.x_px >= last.x_px);
        at = if toward_left { last.x_px } else { right(last) };
    }
    let put = |dom: &mut Dom<'_, I>, class: &str, text: &str, at: f64| {
        let el = dom.el(parent, "i");
        dom.class(el, class);
        dom.attr(el, "aria-hidden", "true");
        dom.attr(el, "data-m", text);
        dom.px(el, if toward_left { "right" } else { "left" }, at);
        if toward_left {
            dom.style(el, "right", &format!("calc(100% - {}px)", at));
        }
        if let Some(size) = last.and_then(|f| f.font_size_pt) {
            dom.style(el, "font-size", &format!("{size}pt"));
        }
        if let Some(top) = last.and_then(|f| f.top_px) {
            dom.px(el, "top", top);
        }
        match last.and_then(|f| f.box_height_px) {
            Some(height) => dom.px(el, "line-height", height),
            None => dom.px(el, "line-height", line.height_px),
        }
        el
    };
    let mut text = "\u{b7}".repeat(line.trailing_hidden.unwrap_or(0).min(40));
    let mut broken = None;
    for end in line.ends.as_deref().unwrap_or("").split(' ') {
        match end {
            "paragraph" => text.push('\u{b6}'),
            "line" => text.push('\u{21b5}'),
            "page" => broken = Some("Page Break"),
            "column" => broken = Some("Column Break"),
            _ => {}
        }
    }
    if !text.is_empty() {
        put(dom, "dve-mark", &text, at);
    }
    let ends_section = section.filter(|_| {
        line.ends
            .as_deref()
            .is_some_and(|e| e.ends_with("paragraph"))
    });
    if let Some(name) = broken.or(ends_section) {
        // It fills the line from its text to the margin.
        let class = if broken.is_some() {
            "dve-mark-break"
        } else {
            "dve-mark-break dve-mark-section"
        };
        let gap = if text.is_empty() { 0.0 } else { 14.0 };
        let el = put(
            dom,
            class,
            name,
            if toward_left { at - gap } else { at + gap },
        );
        dom.style(el, if toward_left { "left" } else { "right" }, "0");
    }
}
