// SPDX-License-Identifier: MIT
//! Header and footer story editing (#79).
//!
//! Mutates `sections[i].headers|footers.{default|even|first}.blocks` the same
//! way upstream header/footer editors do. No corpus ops yet.

use nitro_xml_opc::edit::EditError;
use serde_json::{json, Value};

use super::host::DocxHost;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderFooterKind {
    Header,
    Footer,
}

impl HeaderFooterKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Header => "header",
            Self::Footer => "footer",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "header" => Some(Self::Header),
            "footer" => Some(Self::Footer),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderFooterSlot {
    Default,
    Even,
    First,
}

impl HeaderFooterSlot {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Even => "even",
            Self::First => "first",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "default" => Some(Self::Default),
            "even" => Some(Self::Even),
            "first" => Some(Self::First),
            _ => None,
        }
    }
}

fn slot_map_key(kind: HeaderFooterKind) -> &'static str {
    match kind {
        HeaderFooterKind::Header => "headers",
        HeaderFooterKind::Footer => "footers",
    }
}

fn ensure_slot(
    host: &mut DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
    slot: HeaderFooterSlot,
) -> Result<&mut Value, EditError> {
    let sections = host.sections.get_or_insert_with(|| json!([]));
    let arr = sections.as_array_mut().ok_or_else(|| EditError::Other {
        message: "sections not array".into(),
    })?;
    while arr.len() <= section_index {
        arr.push(json!({
            "page": {},
            "headers": {},
            "footers": {},
        }));
    }
    let section = &mut arr[section_index];
    let map_key = slot_map_key(kind);
    let map = section
        .as_object_mut()
        .ok_or_else(|| EditError::Other {
            message: "section not object".into(),
        })?
        .entry(map_key)
        .or_insert_with(|| json!({}));
    let slot_val = map
        .as_object_mut()
        .ok_or_else(|| EditError::Other {
            message: format!("{map_key} not object"),
        })?
        .entry(slot.as_str())
        .or_insert_with(|| {
            json!({
                "partName": format!("word/{}_{}.xml", map_key.trim_end_matches('s'), slot.as_str()),
                "blocks": [],
            })
        });
    Ok(slot_val)
}

/// Replace header/footer story blocks (paragraph/table JSON like the body).
pub fn set_header_footer_blocks(
    host: &mut DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
    slot: HeaderFooterSlot,
    blocks: Vec<Value>,
) -> Result<(), EditError> {
    let slot_val = ensure_slot(host, section_index, kind, slot)?;
    if let Some(obj) = slot_val.as_object_mut() {
        obj.insert("blocks".into(), Value::Array(blocks));
    }
    if matches!(slot, HeaderFooterSlot::Even) {
        host.even_and_odd_headers = true;
    }
    Ok(())
}

/// Set plain text into the first paragraph of a header/footer slot (creates one if empty).
pub fn set_header_footer_text(
    host: &mut DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
    slot: HeaderFooterSlot,
    text: &str,
) -> Result<(), EditError> {
    set_header_footer_blocks(
        host,
        section_index,
        kind,
        slot,
        vec![json!({
            "type": "paragraph",
            "id": "hf0",
            "runs": [{ "text": text }],
        })],
    )
}

/// Read header/footer blocks (empty vec if missing).
pub fn header_footer_blocks(
    host: &DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
    slot: HeaderFooterSlot,
) -> Vec<Value> {
    let Some(sections) = host.sections.as_ref().and_then(|s| s.as_array()) else {
        return Vec::new();
    };
    let Some(section) = sections.get(section_index) else {
        return Vec::new();
    };
    section
        .get(slot_map_key(kind))
        .and_then(|m| m.get(slot.as_str()))
        .and_then(|s| s.get("blocks"))
        .and_then(|b| b.as_array())
        .cloned()
        .unwrap_or_default()
}

/// Index of the section that holds body block `block` (document order; the last
/// section when no `endsAtBlockId` reaches it, and 0 for a document without sections).
pub fn section_for_block(host: &DocxHost, block: usize) -> usize {
    let Some(sections) = host.sections.as_ref().and_then(|s| s.as_array()) else {
        return 0;
    };
    for (index, section) in sections.iter().enumerate() {
        let Some(end_id) = section.get("endsAtBlockId").and_then(|v| v.as_str()) else {
            continue;
        };
        let end = host
            .blocks
            .iter()
            .position(|b| b.get("id").and_then(|v| v.as_str()) == Some(end_id));
        if end.is_some_and(|end| end >= block) {
            return index;
        }
    }
    sections.len().saturating_sub(1)
}

fn story_paragraph(id: &str, align: Option<&str>, runs: Vec<Value>) -> Value {
    let mut p = json!({ "type": "paragraph", "id": id, "runs": runs });
    if let Some(align) = align {
        p["align"] = json!(align);
    }
    p
}

fn is_empty_paragraph(block: &Value) -> bool {
    block
        .get("runs")
        .and_then(|r| r.as_array())
        .is_none_or(|runs| {
            runs.iter().all(|run| {
                run.get("field").is_none()
                    && run.get("image").is_none()
                    && run
                        .get("text")
                        .and_then(|t| t.as_str())
                        .unwrap_or("")
                        .is_empty()
            })
        })
}

fn is_page_field(run: &Value) -> bool {
    run.get("field")
        .and_then(|f| f.get("instr"))
        .and_then(|v| v.as_str())
        .is_some_and(|i| {
            i.split_whitespace()
                .next()
                .is_some_and(|c| c.eq_ignore_ascii_case("PAGE"))
        })
}

/// Make sure the given header/footer slot exists with at least one paragraph.
pub fn ensure_story_slot(
    host: &mut DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
    slot: HeaderFooterSlot,
) -> Result<(), EditError> {
    if header_footer_blocks(host, section_index, kind, slot).is_empty() {
        set_header_footer_blocks(
            host,
            section_index,
            kind,
            slot,
            vec![story_paragraph("hf0", None, vec![json!({ "text": "" })])],
        )?;
    }
    Ok(())
}

/// Make sure the default header/footer slot exists with at least one paragraph.
pub fn ensure_story(
    host: &mut DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
) -> Result<(), EditError> {
    ensure_story_slot(host, section_index, kind, HeaderFooterSlot::Default)
}

/// Insert a `PAGE` field aligned `left`, `center` or `right` in the given story slot.
/// An existing page number is realigned, never duplicated.
pub fn insert_page_number_slot(
    host: &mut DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
    slot: HeaderFooterSlot,
    align: &str,
) -> Result<(), EditError> {
    let mut blocks = header_footer_blocks(host, section_index, kind, slot);
    let page_run = json!({ "text": "1", "field": { "instr": "PAGE" } });
    let existing = blocks.iter_mut().find(|b| {
        b.get("runs")
            .and_then(|r| r.as_array())
            .is_some_and(|runs| runs.iter().any(is_page_field))
    });
    if let Some(block) = existing {
        block["align"] = json!(align);
    } else if let Some(block) = blocks.iter_mut().find(|b| is_empty_paragraph(b)) {
        block["align"] = json!(align);
        block["runs"] = json!([page_run]);
    } else {
        let id = format!("hf{}", blocks.len());
        blocks.push(story_paragraph(&id, Some(align), vec![page_run]));
    }
    set_header_footer_blocks(host, section_index, kind, slot, blocks)
}

/// Insert a `PAGE` field aligned `left`, `center` or `right` in the default story.
/// An existing page number is realigned, never duplicated.
pub fn insert_page_number(
    host: &mut DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
    align: &str,
) -> Result<(), EditError> {
    insert_page_number_slot(host, section_index, kind, HeaderFooterSlot::Default, align)
}

fn is_editable_text_run(run: &Value) -> bool {
    run.get("field").is_none()
        && run.get("image").is_none()
        && run.get("break").is_none()
        && run.get("text").and_then(|t| t.as_str()).is_some()
}

/// Plain text of a story paragraph (excluding field, image, and break runs).
pub fn story_plain_text(block: &Value) -> String {
    block
        .get("runs")
        .and_then(|r| r.as_array())
        .map(|runs| {
            runs.iter()
                .filter(|r| is_editable_text_run(r))
                .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
                .collect()
        })
        .unwrap_or_default()
}

/// Index of the first editable text run in `blocks[block_index]` (or `0` when only fields exist).
pub fn story_target_run(blocks: &[Value], block_index: usize) -> usize {
    blocks
        .get(block_index)
        .and_then(|b| b.get("runs"))
        .and_then(|r| r.as_array())
        .and_then(|runs| runs.iter().position(is_editable_text_run))
        .unwrap_or(0)
}

/// Index of the first paragraph in `blocks` (creating one if none exists).
fn ensure_paragraph_at(blocks: &mut Vec<Value>, preferred: usize) -> usize {
    if blocks.get(preferred).is_some_and(|b| {
        b.get("type")
            .and_then(|t| t.as_str())
            .unwrap_or("paragraph")
            == "paragraph"
    }) {
        return preferred;
    }
    if let Some(at) = blocks.iter().position(|b| {
        b.get("type")
            .and_then(|t| t.as_str())
            .unwrap_or("paragraph")
            == "paragraph"
    }) {
        return at;
    }
    blocks.insert(0, story_paragraph("hf0", None, vec![json!({ "text": "" })]));
    0
}

/// Insert `text` at byte `offset` within the story paragraph's editable text runs, preserving formatting.
pub fn insert_story_text_at(
    host: &mut DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
    slot: HeaderFooterSlot,
    block_index: usize,
    offset: usize,
    text: &str,
) -> Result<(), EditError> {
    let mut blocks = header_footer_blocks(host, section_index, kind, slot);
    let at = ensure_paragraph_at(&mut blocks, block_index);
    if blocks[at].get("runs").and_then(|r| r.as_array()).is_none() {
        blocks[at]["runs"] = json!([]);
    }
    let runs = blocks[at]["runs"]
        .as_array_mut()
        .ok_or_else(|| EditError::Other {
            message: "story runs not array".into(),
        })?;
    let mut start = 0usize;
    let mut target: Option<(usize, usize)> = None;
    for (i, run) in runs.iter().enumerate() {
        if !is_editable_text_run(run) {
            continue;
        }
        let t = run.get("text").and_then(|v| v.as_str()).unwrap_or("");
        if target.is_none() {
            target = Some((i, 0));
        }
        if offset > start && offset <= start + t.len() {
            target = Some((i, offset - start));
            break;
        }
        if offset <= start {
            break;
        }
        target = Some((i, t.len()));
        start += t.len();
    }
    match target {
        Some((i, pos)) => {
            let t = runs[i].get("text").and_then(|v| v.as_str()).unwrap_or("");
            if !t.is_char_boundary(pos) {
                return Err(EditError::Other {
                    message: "story insert offset not on char boundary".into(),
                });
            }
            let mut next = String::with_capacity(t.len() + text.len());
            next.push_str(&t[..pos]);
            next.push_str(text);
            next.push_str(&t[pos..]);
            runs[i]["text"] = json!(next);
        }
        None => {
            // Only field/non-text runs exist: place the new typed run before or after them.
            let insert_at = if offset == 0 { 0 } else { runs.len() };
            runs.insert(insert_at, json!({ "text": text }));
        }
    }
    set_header_footer_blocks(host, section_index, kind, slot, blocks)
}

/// Delete byte range `start..end` from the story paragraph's editable text runs, preserving formatting and fields.
pub fn delete_story_text_at(
    host: &mut DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
    slot: HeaderFooterSlot,
    block_index: usize,
    start: usize,
    end: usize,
) -> Result<(), EditError> {
    let mut blocks = header_footer_blocks(host, section_index, kind, slot);
    let at = ensure_paragraph_at(&mut blocks, block_index);
    let Some(runs) = blocks[at].get_mut("runs").and_then(|r| r.as_array_mut()) else {
        return Ok(());
    };
    let mut pos = 0usize;
    let mut emptied = Vec::new();
    let mut text_runs = 0usize;
    for (i, run) in runs.iter_mut().enumerate() {
        if !is_editable_text_run(run) {
            continue;
        }
        text_runs += 1;
        let t = run
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let (rs, re) = (pos, pos + t.len());
        pos = re;
        let (a, b) = (start.max(rs), end.min(re));
        if a >= b {
            continue;
        }
        let (la, lb) = (a - rs, b - rs);
        if !t.is_char_boundary(la) || !t.is_char_boundary(lb) {
            return Err(EditError::Other {
                message: "story delete range not on char boundary".into(),
            });
        }
        let next = format!("{}{}", &t[..la], &t[lb..]);
        if next.is_empty() {
            emptied.push(i);
        }
        run["text"] = json!(next);
    }
    if emptied.len() >= text_runs && !emptied.is_empty() {
        emptied.remove(0);
    }
    for i in emptied.into_iter().rev() {
        runs.remove(i);
    }
    set_header_footer_blocks(host, section_index, kind, slot, blocks)
}

/// Replace the typed text of the story's first paragraph, keeping its fields and first text run's formatting.
pub fn set_story_text_slot(
    host: &mut DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
    slot: HeaderFooterSlot,
    text: &str,
) -> Result<(), EditError> {
    let mut blocks = header_footer_blocks(host, section_index, kind, slot);
    let at = ensure_paragraph_at(&mut blocks, 0);
    let runs = blocks[at]
        .get("runs")
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default();
    let first_text_pos = runs.iter().position(is_editable_text_run);
    let mut styled_run = first_text_pos
        .and_then(|i| runs.get(i))
        .cloned()
        .unwrap_or_else(|| json!({ "text": text }));
    styled_run["text"] = json!(text);
    let mut next: Vec<Value> = runs
        .into_iter()
        .filter(|r| !is_editable_text_run(r))
        .collect();
    next.insert(first_text_pos.unwrap_or(0).min(next.len()), styled_run);
    blocks[at]["runs"] = Value::Array(next);
    set_header_footer_blocks(host, section_index, kind, slot, blocks)
}

/// Replace the typed text of the default story's first paragraph, keeping its fields.
pub fn set_story_text(
    host: &mut DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
    text: &str,
) -> Result<(), EditError> {
    set_story_text_slot(host, section_index, kind, HeaderFooterSlot::Default, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_header_text_lands_in_default_slot_blocks() {
        // Catches: header edit writing body blocks instead of section header slots (#79).
        let mut host = DocxHost::stub(vec![serde_json::json!({
            "type": "paragraph",
            "id": "body",
            "runs": [{ "text": "body" }],
        })]);
        set_header_footer_text(
            &mut host,
            0,
            HeaderFooterKind::Header,
            HeaderFooterSlot::Default,
            "Hdr",
        )
        .unwrap();
        let blocks = header_footer_blocks(
            &host,
            0,
            HeaderFooterKind::Header,
            HeaderFooterSlot::Default,
        );
        assert_eq!(blocks[0]["runs"][0]["text"], "Hdr");
        assert_eq!(host.blocks[0]["runs"][0]["text"], "body");
    }

    #[test]
    fn catches_story_text_edit_dropping_formatting_or_page_field() {
        // Catches: inserting/deleting text in a header stripping run formatting or PAGE fields (#579).
        let mut host = DocxHost::stub(vec![]);
        set_header_footer_blocks(
            &mut host,
            0,
            HeaderFooterKind::Header,
            HeaderFooterSlot::First,
            vec![json!({
                "type": "paragraph",
                "id": "hf0",
                "runs": [
                    { "text": "Title", "bold": true },
                    { "text": "1", "field": { "instr": "PAGE" } }
                ],
            })],
        )
        .unwrap();
        insert_story_text_at(
            &mut host,
            0,
            HeaderFooterKind::Header,
            HeaderFooterSlot::First,
            0,
            5,
            "!",
        )
        .unwrap();
        delete_story_text_at(
            &mut host,
            0,
            HeaderFooterKind::Header,
            HeaderFooterSlot::First,
            0,
            0,
            1,
        )
        .unwrap();
        let blocks =
            header_footer_blocks(&host, 0, HeaderFooterKind::Header, HeaderFooterSlot::First);
        assert_eq!(blocks[0]["runs"][0]["text"], "itle!");
        assert_eq!(blocks[0]["runs"][0]["bold"], true);
        assert_eq!(blocks[0]["runs"][1]["field"]["instr"], "PAGE");
    }
}
