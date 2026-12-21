// SPDX-License-Identifier: MIT
//! Paragraph-level view refresh for the docx editor.
//!
//! After an edit the viewer shows `parse(save(host))`. For an edit that only changed the text or
//! character formatting of top-level paragraphs, that value can be rebuilt one paragraph at a
//! time: write the paragraph the way the saver would, take the same XML round trip the saved
//! package takes, and parse it with the body parser. This module holds the pieces that need the
//! writer and parser internals; the caller decides *when* it may be used (see
//! `nitro-xml-wasm/src/docx_refresh.rs`) and falls back to the full save-and-reopen otherwise.
//!
//! A paragraph is refreshed in isolation only when nothing outside it can change how it parses or
//! what the document-level warnings say. Both rest on [`element_is_plain`], a closed list of
//! element names whose parse is local to the paragraph and which feed no document-level warning.

use std::collections::HashMap;

use serde_json::Value;

use nitro_xml_opc::xml::{ns, parse_xml_str, Element, Node};

use crate::body::parse_isolated_paragraph;
use crate::breaks::has_special_break;
use crate::edit::host::DocxHost;
use crate::write::{
    new_paragraph_element_for_save, paragraph_element_for_save, roundtrip_body_block,
};

/// `w:` element names a plain paragraph may contain.
const PLAIN_NAMES: &[&str] = &[
    // paragraph properties
    "p",
    "pPr",
    "pStyle",
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "widowControl",
    "spacing",
    "ind",
    "contextualSpacing",
    "jc",
    "bidi",
    "shd",
    "pBdr",
    "top",
    "left",
    "right",
    "bottom",
    "between",
    "bar",
    "tabs",
    "tab",
    "outlineLvl",
    "textAlignment",
    "textDirection",
    "autoSpaceDE",
    "autoSpaceDN",
    "wordWrap",
    "overflowPunct",
    "topLinePunct",
    "adjustRightInd",
    "snapToGrid",
    "mirrorIndents",
    "suppressAutoHyphens",
    "kinsoku",
    "cnfStyle",
    "numPr",
    "ilvl",
    "numId",
    // run properties
    "rPr",
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "vanish",
    "webHidden",
    "color",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    // content
    "r",
    "t",
    "br",
    "noBreakHyphen",
    "softHyphen",
    "delText",
    "ins",
    "del",
    "proofErr",
    "lastRenderedPageBreak",
];

/// True when every element of `el` is a `w:` name from [`PLAIN_NAMES`], a `w:br` is a plain line
/// break, and a `w:numPr` appears only when `numbering_part_exists` (without that part the
/// document-level warning depends on whether any paragraph carries `numPr`).
pub fn element_is_plain(el: &Element, numbering_part_exists: bool) -> bool {
    if el.ns.as_deref() != Some(ns::W) || !PLAIN_NAMES.contains(&el.local.as_str()) {
        return false;
    }
    if el.local == "br" && has_special_break(el) {
        return false;
    }
    if el.local == "numPr" && !numbering_part_exists {
        return false;
    }
    el.children.iter().all(|c| match c {
        Node::Element(e) => element_is_plain(e, numbering_part_exists),
        Node::Text(_) => true,
    })
}

/// Per top-level block of `word/document.xml`: is it a plain paragraph (see [`element_is_plain`])?
/// Tables are never plain. Indexed like the model's `blocks`.
pub fn plain_block_flags(xml: &str, numbering_part_exists: bool) -> Result<Vec<bool>, String> {
    let doc = parse_xml_str(xml).map_err(|e| e.to_string())?;
    let body = find_body(&doc.root).ok_or("w:body not found")?;
    Ok(crate::body_blocks::blocks(body)
        .into_iter()
        .map(|e| e.local == "p" && element_is_plain(e, numbering_part_exists))
        .collect())
}

fn find_body(root: &Element) -> Option<&Element> {
    if root.local == "body" && root.ns.as_deref() == Some(ns::W) {
        return Some(root);
    }
    root.children.iter().find_map(|c| match c {
        Node::Element(e) => find_body(e),
        Node::Text(_) => None,
    })
}

/// Can a text run of this view paragraph be re-parsed without the state of its neighbours?
/// A run inside an open comment range or a multi-paragraph field carries that fact (`commentIds`,
/// `field`); a paragraph with at least one non-empty text run and no such run was parsed with
/// neither open, so none can be open while it is parsed again.
pub fn view_paragraph_is_context_free(view_block: &Value) -> bool {
    let Some(runs) = view_block.get("runs").and_then(|r| r.as_array()) else {
        return false;
    };
    let mut has_text = false;
    for run in runs {
        if run.get("commentIds").is_some()
            || run.get("field").is_some()
            || run.get("fieldFlags").is_some()
        {
            return false;
        }
        if run
            .get("text")
            .and_then(|t| t.as_str())
            .is_some_and(|t| !t.is_empty())
        {
            has_text = true;
        }
    }
    has_text
}

/// The elements of the package's original `word/document.xml`, indexed the way the saver finds
/// them: the block with an id, and the base block it was opened as.
pub struct SourceBlocks {
    nodes: Vec<Element>,
    /// Same insertion rule as the saver's `old_by_id`: the last block with an id wins.
    node_by_id: HashMap<String, usize>,
    base_by_id: HashMap<String, usize>,
    base_len: usize,
}

impl SourceBlocks {
    /// `None` when the host cannot be saved paragraph by paragraph: no open-time blocks yet.
    pub fn from_host(host: &DocxHost) -> Result<Option<Self>, String> {
        if !host.base_blocks_ready {
            return Ok(None);
        }
        let doc = parse_xml_str(&host.source_document_xml).map_err(|e| e.to_string())?;
        let body = find_body(&doc.root).ok_or("w:body not found")?;
        let nodes: Vec<Element> = crate::body_blocks::blocks(body)
            .into_iter()
            .cloned()
            .collect();
        let mut node_by_id = HashMap::new();
        for (i, block) in host.base_blocks.iter().zip(nodes.iter()).enumerate() {
            if let Some(id) = block.0.get("id").and_then(|v| v.as_str()) {
                node_by_id.insert(id.to_owned(), i);
            }
        }
        let mut base_by_id = HashMap::new();
        for (i, block) in host.base_blocks.iter().enumerate() {
            if let Some(id) = block.get("id").and_then(|v| v.as_str()) {
                base_by_id.insert(id.to_owned(), i);
            }
        }
        Ok(Some(Self {
            nodes,
            node_by_id,
            base_by_id,
            base_len: host.base_blocks.len(),
        }))
    }

    /// Whether `host` still has the open-time blocks this index was built from.
    pub fn matches(&self, host: &DocxHost) -> bool {
        host.base_blocks_ready && host.base_blocks.len() == self.base_len
    }

    /// The paragraph block `view_id` as the view would show it after saving `host_block` (a
    /// paragraph of `host`, from the file or made in this session). `None` when the paragraph is not
    /// a plain one.
    pub fn view_paragraph(
        &self,
        host: &DocxHost,
        host_block: &Value,
        view_id: &str,
        numbering_part_exists: bool,
    ) -> Result<Option<Value>, String> {
        if host_block.get("type").and_then(|t| t.as_str()) != Some("paragraph") {
            return Ok(None);
        }
        let Some(id) = host_block.get("id").and_then(|v| v.as_str()) else {
            return Ok(None);
        };
        let element = match self.node_by_id.get(id) {
            Some(&node) => {
                let base = self
                    .base_by_id
                    .get(id)
                    .and_then(|&i| host.base_blocks.get(i));
                paragraph_element_for_save(host_block, &self.nodes[node], base)?
            }
            // A paragraph made in this session (Enter, paste): the saver writes it from scratch.
            None if !self.base_by_id.contains_key(id) => {
                new_paragraph_element_for_save(host_block)?
            }
            None => return Ok(None),
        };
        if !element_is_plain(&element, numbering_part_exists) {
            return Ok(None);
        }
        let saved = roundtrip_body_block(&element)?;
        Ok(Some(parse_isolated_paragraph(&saved, view_id.to_owned())))
    }
}
