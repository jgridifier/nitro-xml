// SPDX-License-Identifier: MIT
//! Character formatting over a text range inside one paragraph (#523): split the runs at the
//! range edges, then patch only the runs inside it.

use serde_json::{Map, Value};

use super::format::{effective_run_font_pt, step_office_font_pt};
use super::host::DocxHost;
use super::set_run_formatting;
use nitro_xml_opc::edit::EditError;

pub(super) fn text_of(run: &Value) -> Option<&str> {
    run.get("text").and_then(|t| t.as_str())
}

/// Split the run covering byte offset `at` of the paragraph text into two runs (no-op when
/// `at` already falls on a run edge). Offsets are bytes into the concatenated run text, the same
/// unit `deleteText` and `split_paragraph_runs` use.
pub(super) fn split_at(runs: &mut Vec<Value>, at: usize) -> Result<(), EditError> {
    let mut pos = 0usize;
    for i in 0..runs.len() {
        let Some(t) = text_of(&runs[i]) else { continue };
        let (rs, re) = (pos, pos + t.len());
        pos = re;
        if at > rs && at < re {
            let cut = at - rs;
            if !t.is_char_boundary(cut) {
                return Err(EditError::Other {
                    message: "format range not on char boundary".into(),
                });
            }
            let (l, r) = (t[..cut].to_owned(), t[cut..].to_owned());
            let mut right = runs[i].clone();
            runs[i]["text"] = Value::String(l);
            right["text"] = Value::String(r);
            runs.insert(i + 1, right);
            return Ok(());
        }
    }
    Ok(())
}

/// Indices of non-empty text runs fully inside `[start, end)` (call after splitting).
fn runs_in(runs: &[Value], start: usize, end: usize) -> Vec<usize> {
    let mut pos = 0usize;
    let mut out = Vec::new();
    for (i, run) in runs.iter().enumerate() {
        let Some(t) = text_of(run) else { continue };
        let (rs, re) = (pos, pos + t.len());
        pos = re;
        if re > rs && rs >= start && re <= end {
            out.push(i);
        }
    }
    out
}

/// True when every text run overlapping `[start, end)` of the paragraph has `key` set.
pub fn range_all_have(host: &DocxHost, block: usize, start: usize, end: usize, key: &str) -> bool {
    let Some(runs) = host
        .paragraph(block)
        .ok()
        .and_then(|b| b.get("runs"))
        .and_then(|r| r.as_array())
    else {
        return true;
    };
    let mut pos = 0usize;
    for run in runs {
        let Some(t) = text_of(run) else { continue };
        let (rs, re) = (pos, pos + t.len());
        pos = re;
        if re > rs
            && rs < end
            && re > start
            && !run.get(key).and_then(|v| v.as_bool()).unwrap_or(false)
        {
            return false;
        }
    }
    true
}

/// Apply `patch` to exactly the characters in `[start, end)` of paragraph `block`.
pub fn format_text_range(
    host: &mut DocxHost,
    block: usize,
    start: usize,
    end: usize,
    patch: &Map<String, Value>,
) -> Result<(), EditError> {
    for i in split_out_runs(host, block, start, end)? {
        set_run_formatting(host, block, i, patch)?;
    }
    Ok(())
}

/// Grow Font / Shrink Font on `[start, end)`: every run steps from the size it shows, so a selection that
/// mixes sizes keeps its proportions (Word).
pub fn step_font_range(
    host: &mut DocxHost,
    block: usize,
    start: usize,
    end: usize,
    grow: bool,
) -> Result<(), EditError> {
    for i in split_out_runs(host, block, start, end)? {
        let next = step_office_font_pt(effective_run_font_pt(host, block, i), grow);
        let mut patch = Map::new();
        patch.insert("fontSize".into(), Value::from(next));
        set_run_formatting(host, block, i, &patch)?;
    }
    Ok(())
}

/// Split the runs at `start` and `end` and give the indices of the runs between them.
pub(super) fn split_out_runs(
    host: &mut DocxHost,
    block: usize,
    start: usize,
    end: usize,
) -> Result<Vec<usize>, EditError> {
    if start >= end {
        return Ok(Vec::new());
    }
    host.ensure_base_blocks();
    let runs = host
        .paragraph_mut(block)
        .map_err(|e| EditError::Other { message: e })?
        .get_mut("runs")
        .and_then(|r| r.as_array_mut())
        .ok_or_else(|| EditError::Other {
            message: "runs missing".into(),
        })?;
    split_at(runs, start)?;
    split_at(runs, end)?;
    let indices = runs_in(runs, start, end);
    host.mark_touched(block);
    Ok(indices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn host_with(runs: Value) -> DocxHost {
        DocxHost::stub(vec![
            json!({ "type": "paragraph", "id": "p1", "runs": runs }),
        ])
    }

    #[test]
    fn catches_ctrl_b_on_one_word_bolding_the_whole_paragraph() {
        // Catches: formatting a selected word applied to the entire run (#523).
        let mut h = host_with(json!([{ "text": "This sample document" }]));
        let patch = json!({ "bold": true }).as_object().unwrap().clone();
        format_text_range(&mut h, 0, 5, 11, &patch).unwrap();
        let runs = h.blocks[0]["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0]["text"], "This ");
        assert!(runs[0].get("bold").is_none());
        assert_eq!(
            (runs[1]["text"].as_str(), runs[1]["bold"].as_bool()),
            (Some("sample"), Some(true))
        );
        assert_eq!(runs[2]["text"], " document");
        assert!(runs[2].get("bold").is_none());
        assert!(range_all_have(&h, 0, 5, 11, "bold"));
        assert!(!range_all_have(&h, 0, 0, 11, "bold"));
    }

    #[test]
    fn grow_font_steps_each_size_in_the_selection() {
        // Catches: Grow Font on a selection resizing the caret's whole run, or giving mixed sizes one size (#544).
        let mut h = host_with(
            json!([{ "text": "small " , "fontSize": 11.0 }, { "text": "large", "fontSize": 20.0 }]),
        );
        step_font_range(&mut h, 0, 3, 11, true).unwrap();
        let sizes: Vec<_> = h.blocks[0]["runs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["text"].as_str().unwrap().to_owned(),
                    r["fontSize"].as_f64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            sizes,
            [
                ("sma".into(), 11.0),
                ("ll ".into(), 12.0),
                ("large".into(), 22.0)
            ]
        );
    }
}
