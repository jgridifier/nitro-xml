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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderFooterSlot {
    Default,
    Even,
    First,
}

impl HeaderFooterSlot {
    fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Even => "even",
            Self::First => "first",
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

/// Make sure the default header/footer slot exists with at least one paragraph.
pub fn ensure_story(
    host: &mut DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
) -> Result<(), EditError> {
    let slot = HeaderFooterSlot::Default;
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

/// Insert a `PAGE` field aligned `left`, `center` or `right` in the default story.
/// An existing page number is realigned, never duplicated.
pub fn insert_page_number(
    host: &mut DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
    align: &str,
) -> Result<(), EditError> {
    let slot = HeaderFooterSlot::Default;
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

/// Replace the typed text of the default story's first paragraph, keeping its fields.
pub fn set_story_text(
    host: &mut DocxHost,
    section_index: usize,
    kind: HeaderFooterKind,
    text: &str,
) -> Result<(), EditError> {
    let slot = HeaderFooterSlot::Default;
    let mut blocks = header_footer_blocks(host, section_index, kind, slot);
    let at = match blocks.iter().position(|b| {
        b.get("type")
            .and_then(|t| t.as_str())
            .unwrap_or("paragraph")
            == "paragraph"
    }) {
        Some(at) => at,
        None => {
            blocks.insert(0, story_paragraph("hf0", None, Vec::new()));
            0
        }
    };
    let runs = blocks[at]
        .get("runs")
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default();
    let first_text = runs.iter().position(|r| r.get("field").is_none());
    let mut next: Vec<Value> = runs
        .into_iter()
        .filter(|r| r.get("field").is_some())
        .collect();
    next.insert(
        first_text.unwrap_or(0).min(next.len()),
        json!({ "text": text }),
    );
    blocks[at]["runs"] = Value::Array(next);
    set_header_footer_blocks(host, section_index, kind, slot, blocks)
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
}
