// SPDX-License-Identifier: MIT
//! Screen-reader semantics for Print Layout paragraphs: heading level and list membership.
//!
//! Layout boxes carry geometry only, so the painter looks each paragraph up in the document model by
//! block id. The index is built once per frame; headings come from the paragraph's own
//! `outlineLevel`, then its style chain (`Heading 1` carries `w:outlineLvl`), lists from the same
//! numbering resolution the layout uses for list labels.

use std::collections::HashMap;

use serde_json::Value;

use crate::body::DocumentModel;
use crate::numbering::resolve_paragraph_numbering;
use crate::styles::ParagraphProps;

/// A style chain deeper than this is treated as cyclic and read as body text.
const MAX_STYLE_DEPTH: usize = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParagraphSemantics {
    /// 1-based outline level when the paragraph is a heading.
    pub heading_level: Option<i64>,
    /// `(numId, level)` when the paragraph is a list item.
    pub list: Option<(i64, i64)>,
}

pub type SemanticsIndex = HashMap<String, ParagraphSemantics>;

fn outline_of(formatting: Option<&Value>) -> Option<i64> {
    formatting?.get("outlineLevel")?.as_i64()
}

fn style_outline_level(catalog: &Value, style_id: &str) -> Option<i64> {
    let styles = catalog.get("styles")?;
    let mut current = Some(style_id);
    for _ in 0..MAX_STYLE_DEPTH {
        let style = styles.get(current?)?;
        if let Some(level) = outline_of(style.get("formatting")) {
            return Some(level);
        }
        current = style.get("basedOn").and_then(Value::as_str);
    }
    None
}

fn paragraph_numbering(paragraph: &Value) -> Option<(i64, i64)> {
    let n = paragraph.get("numbering").filter(|n| !n.is_null())?;
    let num_id = n.get("numId")?.as_i64()?;
    let level = n.get("level").and_then(Value::as_i64).unwrap_or(0);
    Some((num_id, level))
}

fn semantics_of(model: &DocumentModel, paragraph: &Value) -> ParagraphSemantics {
    let style = paragraph.get("style").and_then(Value::as_str);
    let level = outline_of(Some(paragraph)).or_else(|| {
        let catalog = model.paragraph_styles.as_ref()?;
        style_outline_level(catalog, style?)
    });
    let props = ParagraphProps {
        id: String::new(),
        style: style.map(str::to_owned),
        numbering: paragraph_numbering(paragraph),
        direct: Value::Null,
    };
    ParagraphSemantics {
        // Outline level 0 is "body text"; it never makes a heading.
        heading_level: level.filter(|l| *l >= 1),
        list: resolve_paragraph_numbering(
            &props,
            model.paragraph_styles.as_ref(),
            model.numbering_catalog.as_ref(),
        ),
    }
}

/// Index every body and table-cell paragraph that is a heading or a list item.
pub fn index_model(model: &DocumentModel) -> SemanticsIndex {
    let mut out = SemanticsIndex::new();
    let mut add = |paragraph: &Value| {
        let Some(id) = paragraph.get("id").and_then(Value::as_str) else {
            return;
        };
        let s = semantics_of(model, paragraph);
        if s != ParagraphSemantics::default() {
            out.insert(id.to_owned(), s);
        }
    };
    for block in &model.blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("paragraph") => add(block),
            Some("table") => {
                let rows = block.get("rows").and_then(Value::as_array);
                for cell in rows
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_array)
                    .flatten()
                {
                    for p in cell
                        .get("paragraphs")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        add(p);
                    }
                }
            }
            _ => {}
        }
    }
    out
}
