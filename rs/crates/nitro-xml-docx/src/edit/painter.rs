// SPDX-License-Identifier: MIT
//! Format Painter and Clear All Formatting for a docx paragraph (#589).
//!
//! The painter copies the direct formatting the writer can save: the run properties of the
//! source run and the paragraph properties of its paragraph. Clearing drops the same keys so
//! the paragraph falls back to its style.

use serde_json::{Map, Value};

use nitro_xml_opc::edit::EditError;

use super::host::DocxHost;

/// Run keys `write/run.rs` persists; anything else on a run is content, not formatting.
const RUN_KEYS: &[&str] = &[
    "bold",
    "italic",
    "underline",
    "underlineStyle",
    "fontSize",
    "color",
    "strike",
    "doubleStrike",
    "highlight",
    "verticalAlign",
    "fontFamily",
    "fontFamilyEastAsia",
    "fontFamilyComplexScript",
    "caps",
    "smallCaps",
    "vanish",
    "characterSpacingTwips",
    "textScalePercent",
];

/// Paragraph keys `write/paragraph.rs` persists. `style` is only copied, never cleared.
const PARAGRAPH_KEYS: &[&str] = &[
    "align",
    "justification",
    "spacingBeforeTwips",
    "spacingAfterTwips",
    "lineSpacingTwips",
    "lineSpacingRule",
    "indentLeftTwips",
    "indentRightTwips",
    "indentStartTwips",
    "indentEndTwips",
    "firstLineTwips",
    "hangingTwips",
    "pageBreakBefore",
    "borders",
    "shadingFill",
];

/// Formatting captured from one run and its paragraph.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CopiedFormat {
    pub run: Map<String, Value>,
    pub paragraph: Map<String, Value>,
}

fn pick(source: &Value, keys: &[&str]) -> Map<String, Value> {
    keys.iter()
        .filter_map(|k| source.get(*k).map(|v| ((*k).to_owned(), v.clone())))
        .collect()
}

fn other(message: impl Into<String>) -> EditError {
    EditError::Other {
        message: message.into(),
    }
}

/// Read the formatting at `run_index` of the paragraph at `block_index`.
pub fn capture(
    host: &DocxHost,
    block_index: usize,
    run_index: usize,
) -> Result<CopiedFormat, EditError> {
    let block = host.paragraph(block_index).map_err(other)?;
    let run = block
        .get("runs")
        .and_then(|r| r.as_array())
        .and_then(|r| r.get(run_index).or_else(|| r.first()));
    let mut paragraph = pick(block, PARAGRAPH_KEYS);
    if let Some(style) = block.get("style") {
        paragraph.insert("style".into(), style.clone());
    }
    if let Some(numbering) = block.get("numbering") {
        paragraph.insert("numbering".into(), numbering.clone());
    }
    Ok(CopiedFormat {
        run: run.map(|r| pick(r, RUN_KEYS)).unwrap_or_default(),
        paragraph,
    })
}

fn reset(target: &mut Value, keys: &[&str]) {
    if let Some(obj) = target.as_object_mut() {
        for k in keys {
            obj.remove(*k);
        }
    }
}

fn set_all(target: &mut Value, values: &Map<String, Value>) {
    if let Some(obj) = target.as_object_mut() {
        for (k, v) in values {
            obj.insert(k.clone(), v.clone());
        }
    }
}

/// Replace the direct formatting of every run and the paragraph with `format`.
pub fn paint(
    host: &mut DocxHost,
    block_index: usize,
    format: &CopiedFormat,
) -> Result<(), EditError> {
    let block = host.paragraph_mut(block_index).map_err(other)?;
    reset(block, PARAGRAPH_KEYS);
    reset(block, &["style", "numbering"]);
    set_all(block, &format.paragraph);
    if let Some(runs) = block.get_mut("runs").and_then(|r| r.as_array_mut()) {
        for run in runs {
            reset(run, RUN_KEYS);
            set_all(run, &format.run);
        }
    }
    host.mark_touched(block_index);
    Ok(())
}

/// Drop direct run and paragraph formatting; the paragraph keeps its style and list.
pub fn clear(host: &mut DocxHost, block_index: usize) -> Result<(), EditError> {
    let block = host.paragraph_mut(block_index).map_err(other)?;
    reset(block, PARAGRAPH_KEYS);
    if let Some(runs) = block.get_mut("runs").and_then(|r| r.as_array_mut()) {
        for run in runs {
            reset(run, RUN_KEYS);
        }
    }
    host.mark_touched(block_index);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn host() -> DocxHost {
        DocxHost::stub(vec![
            json!({ "type": "paragraph", "id": "a", "style": "Heading1", "align": "center",
                    "spacingAfterTwips": 240,
                    "runs": [{ "text": "Head", "bold": true, "fontSize": 20.0, "color": "FF0000" }] }),
            json!({ "type": "paragraph", "id": "b",
                    "runs": [{ "text": "x", "italic": true }, { "text": "y" }] }),
        ])
    }

    #[test]
    fn painting_replaces_run_and_paragraph_formatting_and_clearing_drops_it() {
        // Catches: Format Painter merging into (instead of replacing) the target's formatting,
        // and Clear All Formatting leaving direct run or paragraph properties behind.
        let mut h = host();
        let copied = capture(&h, 0, 0).expect("capture");
        paint(&mut h, 1, &copied).expect("paint");
        let b = h.paragraph(1).unwrap().clone();
        assert_eq!(b["align"], "center");
        assert_eq!(b["style"], "Heading1");
        for run in b["runs"].as_array().unwrap() {
            assert_eq!(run["bold"], true);
            assert_eq!(run["color"], "FF0000");
            assert!(run.get("italic").is_none(), "old italic is replaced");
        }
        clear(&mut h, 1).expect("clear");
        let b = h.paragraph(1).unwrap();
        assert!(b.get("align").is_none());
        assert_eq!(b["style"], "Heading1", "style is kept");
        assert!(b["runs"][0].get("bold").is_none());
        assert_eq!(b["runs"][0]["text"], "x", "text is untouched");
    }
}
