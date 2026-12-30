// SPDX-License-Identifier: MIT
//! Insert > Drop Cap: the first letter of a paragraph set large beside its first lines.
//!
//! Word keeps the letter in a paragraph of its own, in front of the text it belongs to, whose `w:framePr` says how it stands
//! (`dropCap` in the model). Taking the drop cap away puts the letter back at the start of the text.

use nitro_xml_opc::edit::EditError;
use serde_json::{json, Map, Value};

use super::host::DocxHost;
use super::text::split_paragraph_runs;

/// How tall the capitals of a text font stand, in font sizes.
const CAP_HEIGHT: f64 = 0.66;

#[derive(Clone, Debug, PartialEq)]
pub struct DropCap {
    /// In the margin; else the text makes room for it.
    pub margin: bool,
    /// Lines of the text it is tall: 1 to 10.
    pub lines: i64,
    /// From the letter to the text.
    pub distance_twips: i64,
}

fn refuse(message: &str) -> EditError {
    EditError::Other {
        message: message.into(),
    }
}

fn is_cap(host: &DocxHost, block: usize) -> bool {
    host.paragraph(block)
        .is_ok_and(|p| p.get("dropCap").is_some())
}

/// The drop cap that belongs to paragraph `block`: the paragraph itself, or the one before it.
pub fn cap_of(host: &DocxHost, block: usize) -> Option<usize> {
    [Some(block), block.checked_sub(1)]
        .into_iter()
        .flatten()
        .find(|b| is_cap(host, *b))
}

/// What the drop cap `block` says of itself.
pub fn read(host: &DocxHost, block: usize) -> Option<DropCap> {
    let paragraph = host.paragraph(block).ok()?;
    let cap = paragraph.get("dropCap")?;
    let number = |key: &str| cap.get(key).and_then(Value::as_i64);
    Some(DropCap {
        margin: cap.get("kind").and_then(Value::as_str) == Some("margin"),
        lines: number("lines").unwrap_or(1),
        distance_twips: number("distanceTwips").unwrap_or(0),
    })
}

/// How many bytes of `text` the drop cap takes: its first letter, with an opening quote or bracket in front of it.
fn first_letter(text: &str) -> Option<usize> {
    let mut end = 0;
    for (at, c) in text.char_indices() {
        end = at + c.len_utf8();
        if c.is_whitespace() {
            return None;
        }
        if !"\"'“‘«‹„‚([¿¡".contains(c) {
            break;
        }
    }
    (end > 0).then_some(end)
}

/// Give paragraph `block` the drop cap `cap`, take it away with `None`, or change the one it has. `line_twips` is how far
/// apart the lines of the text stand and `size_half_points` how large its letters are. Returns where the text is now.
pub fn set_drop_cap(
    host: &mut DocxHost,
    block: usize,
    cap: Option<&DropCap>,
    line_twips: f64,
    size_half_points: f64,
) -> Result<usize, EditError> {
    if host.tracking.is_some() {
        return Err(refuse(
            "A drop cap is not tracked yet: turn Track Changes off for this edit",
        ));
    }
    if host.cell_path(block).is_some() {
        return Err(refuse("A drop cap in a table is not supported yet"));
    }
    host.ensure_base_blocks();
    let at = match (cap_of(host, block), cap) {
        (None, None) => return Ok(block),
        (Some(at), None) => return take_back(host, at),
        (Some(at), Some(_)) => at,
        (None, Some(_)) => {
            split_letter(host, block)?;
            block
        }
    };
    let Some(cap) = cap else { return Ok(at) };
    let paragraph = host.paragraph_mut(at).map_err(|m| refuse(&m))?;
    let Some(p) = paragraph.as_object_mut() else {
        return Ok(at);
    };
    let lines = cap.lines.clamp(1, 10);
    let mut frame = json!({ "kind": if cap.margin { "margin" } else { "drop" }, "lines": lines });
    if cap.distance_twips > 0 {
        frame["distanceTwips"] = json!(cap.distance_twips);
    }
    p.insert("dropCap".into(), frame);
    p.insert("keepNext".into(), json!(true));
    for (key, value) in [
        ("spacingBeforeTwips", json!(0)),
        ("spacingAfterTwips", json!(0)),
        (
            "lineSpacingTwips",
            json!((lines as f64 * line_twips).round() as i64),
        ),
        ("lineSpacingRule", json!("exact")),
    ] {
        p.insert(key.into(), value);
    }
    // The letter reaches from the top of the capitals on the first line to the foot of the last line.
    let above = (lines - 1) as f64 * line_twips / 10.0;
    let size = (size_half_points + above / CAP_HEIGHT).round();
    // It stands in the middle of its tall line, a little above where the text's last line does.
    let lower = -(above * 0.4 / 2.0).round();
    let runs = p.get_mut("runs").and_then(Value::as_array_mut);
    for run in runs.into_iter().flatten().filter_map(Value::as_object_mut) {
        run.insert("fontSize".into(), json!(size / 2.0));
        run.insert("positionHalfPoints".into(), json!(lower as i64));
    }
    host.mark_touched(at);
    Ok(at + 1)
}

/// Move the first letter of `block` into a paragraph of its own in front of it.
fn split_letter(host: &mut DocxHost, block: usize) -> Result<(), EditError> {
    let paragraph = host.paragraph(block).map_err(|m| refuse(&m))?;
    let runs = paragraph.get("runs").and_then(Value::as_array);
    let first = runs.and_then(|r| {
        r.iter()
            .find(|r| r.get("text").and_then(Value::as_str) != Some(""))
    });
    let text = first.and_then(|r| r.get("text")?.as_str());
    let end = text
        .and_then(first_letter)
        .ok_or_else(|| refuse("A drop cap needs a paragraph that starts with a letter"))?;
    split_paragraph_runs(host, block, end)?;
    // The text is still the paragraph it was: its lasting id goes with it, and what only its start had goes with the letter.
    let id = host
        .paragraph_mut(block)
        .map_err(|m| refuse(&m))?
        .as_object_mut()
        .and_then(|p| p.remove("paraId"));
    let left = host
        .paragraph_mut(block)
        .map_err(|m| refuse(&m))?
        .as_object_mut();
    if let Some(p) = left {
        for key in ["numbering", "outlineLevel", "borders", "tabStops"] {
            p.remove(key);
        }
        p.remove("hangingTwips");
        p.insert("firstLineTwips".into(), json!(0));
    }
    let text = host
        .paragraph_mut(block + 1)
        .map_err(|m| refuse(&m))?
        .as_object_mut();
    if let Some(p) = text {
        if let Some(id) = id {
            p.insert("paraId".into(), id);
        }
        if p.contains_key("firstLineTwips") {
            p.insert("firstLineTwips".into(), json!(0));
        }
    }
    host.mark_touched(block + 1);
    Ok(())
}

/// Put the letter of the drop cap `at` back at the start of the text after it.
fn take_back(host: &mut DocxHost, at: usize) -> Result<usize, EditError> {
    let cap = host.paragraph(at).map_err(|m| refuse(&m))?.clone();
    let has_text = host
        .paragraph(at + 1)
        .is_ok_and(|p| p.get("runs").is_some() && p.get("dropCap").is_none());
    if !has_text {
        // Nothing follows: the letter is a paragraph like any other again.
        let paragraph = host.paragraph_mut(at).map_err(|m| refuse(&m))?;
        if let Some(p) = paragraph.as_object_mut() {
            clear(p);
        }
        host.mark_touched(at);
        return Ok(at);
    }
    let paragraph = host.paragraph_mut(at + 1).map_err(|m| refuse(&m))?;
    let runs = paragraph.get_mut("runs").and_then(Value::as_array_mut);
    if let Some(runs) = runs {
        // The letter takes the look of the text it goes back to, and keeps its own bold, color and font.
        let size = runs
            .iter()
            .find(|r| r.get("text").is_some())
            .and_then(|r| r.get("fontSize"))
            .cloned();
        let letters = cap.get("runs").and_then(Value::as_array);
        for (i, letter) in letters.into_iter().flatten().enumerate() {
            let mut letter = letter.clone();
            if let Some(run) = letter.as_object_mut() {
                run.remove("positionHalfPoints");
                run.remove("fontSize");
                if let Some(size) = &size {
                    run.insert("fontSize".into(), size.clone());
                }
            }
            join(runs, i, letter);
        }
    }
    host.mark_touched(at + 1);
    host.blocks.remove(at);
    host.touched = host
        .touched
        .iter()
        .filter(|t| **t != at)
        .map(|t| if *t > at { t - 1 } else { *t })
        .collect();
    Ok(at)
}

/// Put `letter` in front of run `i`, in that run when both look the same.
fn join(runs: &mut Vec<Value>, i: usize, letter: Value) {
    let same = |a: &Value, b: &Value| {
        let bare = |v: &Value| {
            let mut v = v.as_object().cloned().unwrap_or_default();
            v.remove("text");
            v
        };
        bare(a) == bare(b) && b.get("text").is_some_and(Value::is_string)
    };
    if runs.get(i).is_some_and(|next| same(&letter, next)) {
        let text = |v: &Value| v["text"].as_str().unwrap_or("").to_owned();
        let joined = format!("{}{}", text(&letter), text(&runs[i]));
        runs[i]["text"] = json!(joined);
    } else {
        runs.insert(i, letter);
    }
}

fn clear(p: &mut Map<String, Value>) {
    for key in ["dropCap", "keepNext", "lineSpacingTwips", "lineSpacingRule"] {
        p.remove(key);
    }
    let runs = p.get_mut("runs").and_then(Value::as_array_mut);
    for run in runs.into_iter().flatten().filter_map(Value::as_object_mut) {
        run.remove("positionHalfPoints");
        run.remove("fontSize");
    }
}
