// SPDX-License-Identifier: MIT
// Margin change bars for tracked changes (#628): a thin bar beside every line of a changed paragraph.

use std::collections::HashMap;

use serde_json::Value;

use super::blocks::parse_block;
use super::dom::{Dom, StringIntern};
use crate::layout::review_markup::{author_color, paragraph_refs, revision_authors};
use crate::layout::{LayoutBlockBox, LayoutColumnBox, LayoutPageBox};

/// Paragraph id -> bar colour (the first change's author colour) for every paragraph holding a
/// tracked run or formatting change.
pub fn changed_paragraphs(blocks: &[Value]) -> HashMap<String, String> {
    let authors = revision_authors(blocks);
    let mut out = HashMap::new();
    for p in paragraph_refs(blocks) {
        let Some(id) = p.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let who = p
            .get("runs")
            .and_then(|r| r.as_array())
            .into_iter()
            .flatten()
            .find_map(|run| {
                run.get("revision")
                    .or_else(|| run.get("formatRevision"))
                    .map(|r| r.get("author").and_then(|a| a.as_str()).unwrap_or(""))
            });
        if let Some(who) = who {
            out.insert(id.to_owned(), author_color(&authors, who).to_owned());
        }
    }
    out
}

pub fn paint_change_bars<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    parent: u32,
    page: &LayoutPageBox,
    columns: &[&LayoutColumnBox],
    changed: &HashMap<String, String>,
) {
    if changed.is_empty() {
        return;
    }
    for column in columns {
        for value in &column.blocks {
            let Some(LayoutBlockBox::Paragraph(paragraph)) = parse_block(value) else {
                continue;
            };
            let Some(color) = changed.get(&paragraph.block_id) else {
                continue;
            };
            for line in &paragraph.lines {
                let bar = dom.el(parent, "span");
                dom.class(bar, "dve-print-change-bar");
                dom.style(bar, "background", color);
                dom.px(bar, "left", page.margin_left_px + column.x_px - 10.0);
                dom.px(bar, "top", page.margin_top_px + paragraph.y_px + line.y_px);
                dom.px(bar, "height", line.height_px);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catches_change_bars_missing_for_changed_paragraphs_or_added_to_clean_ones() {
        // Catches: a margin change bar drawn beside unchanged paragraphs, or in the wrong author colour.
        let blocks = vec![
            json!({"type":"paragraph","id":"a","runs":[{"text":"x"}]}),
            json!({"type":"paragraph","id":"b","runs":[
                {"text":"y","revision":{"kind":"insert","author":"Ann","id":"1"}}]}),
            json!({"type":"paragraph","id":"c","runs":[
                {"text":"z","revision":{"kind":"delete","author":"Bo","id":"2"}}]}),
        ];
        let m = changed_paragraphs(&blocks);
        assert!(!m.contains_key("a"));
        assert_ne!(m["b"], m["c"]);
    }
}
