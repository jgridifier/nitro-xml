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

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::Value;

use nitro_xml_opc::xml::{ns, parse_xml_str, Element, Node};

use crate::body::{parse_isolated_paragraph, parse_isolated_table};
use crate::breaks::has_special_break;
use crate::edit::host::DocxHost;
use crate::layout::review_markup::paragraph_refs;
use crate::write::{
    new_paragraph_element_for_save, paragraph_element_for_save, reanchor_paragraph_comments,
    roundtrip_body_block, table_element_for_save,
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
    is_plain(el, numbering_part_exists, false)
}

/// `w:` element names a plain table may hold besides those of its plain paragraphs. Floating
/// tables (`tblpPr`), nested tables and anything else decline.
const TABLE_NAMES: &[&str] = &[
    "tbl",
    "tblPr",
    "tblStyle",
    "tblW",
    "tblInd",
    "tblBorders",
    "insideH",
    "insideV",
    "start",
    "end",
    "tblLayout",
    "tblCellMar",
    "tblLook",
    "tblStyleRowBandSize",
    "tblStyleColBandSize",
    "tblCellSpacing",
    "tblGrid",
    "gridCol",
    "tr",
    "trPr",
    "trHeight",
    "tblHeader",
    "cantSplit",
    "tc",
    "tcPr",
    "tcW",
    "gridSpan",
    "vMerge",
    "hMerge",
    "tcBorders",
    "tl2br",
    "tr2bl",
    "vAlign",
    "noWrap",
    "tcMar",
    "hideMark",
    "tcFitText",
];

/// A table whose every element is a table structure name from [`TABLE_NAMES`], a property name
/// from [`PLAIN_NAMES`] or plain paragraph content ([`element_is_plain`]), with no table inside a
/// cell: its parse is local to it.
pub fn table_is_plain(el: &Element, numbering_part_exists: bool) -> bool {
    fn walk(el: &Element, numbering_part_exists: bool, in_cell: bool) -> bool {
        if el.ns.as_deref() != Some(ns::W) {
            return false;
        }
        if el.local == "p" {
            return element_is_plain(el, numbering_part_exists);
        }
        // Table and cell properties reuse paragraph property names (`jc`, `shd`, borders).
        let name = el.local.as_str();
        if !(TABLE_NAMES.contains(&name) || PLAIN_NAMES.contains(&name))
            || (in_cell && name == "tbl")
        {
            return false;
        }
        let in_cell = in_cell || el.local == "tc";
        el.children.iter().all(|c| match c {
            Node::Element(e) => walk(e, numbering_part_exists, in_cell),
            Node::Text(t) => t.trim().is_empty(),
        })
    }
    el.local == "tbl" && walk(el, numbering_part_exists, false)
}

/// Comment markers: local to the paragraph only when every range starts, ends and has its
/// reference inside it (see [`self_contained_comments`]).
const COMMENT_MARKER_NAMES: &[&str] = &["commentRangeStart", "commentRangeEnd", "commentReference"];

fn is_plain(el: &Element, numbering_part_exists: bool, comments: bool) -> bool {
    let name = el.local.as_str();
    if el.ns.as_deref() != Some(ns::W)
        || !(PLAIN_NAMES.contains(&name) || comments && COMMENT_MARKER_NAMES.contains(&name))
    {
        return false;
    }
    if el.local == "br" && has_special_break(el) {
        return false;
    }
    if el.local == "numPr" && !numbering_part_exists {
        return false;
    }
    el.children.iter().all(|c| match c {
        Node::Element(e) => is_plain(e, numbering_part_exists, comments),
        Node::Text(_) => true,
    })
}

/// A plain paragraph that may also hold comments, each wholly inside it: its parse does not depend
/// on any other paragraph either.
fn is_plain_with_comments(el: &Element, numbering_part_exists: bool) -> bool {
    self_contained_comments(el).is_some() && is_plain(el, numbering_part_exists, true)
}

/// The comment ids whose range start, range end and reference each appear exactly once inside
/// `el`; `None` when any comment marker in it lacks one of its partners there.
pub fn self_contained_comments(el: &Element) -> Option<BTreeSet<String>> {
    fn walk(el: &Element, seen: &mut HashMap<String, [u8; 3]>) {
        for c in &el.children {
            let Node::Element(e) = c else { continue };
            if e.ns.as_deref() == Some(ns::W) {
                if let Some(k) = COMMENT_MARKER_NAMES.iter().position(|n| *n == e.local) {
                    let id = e
                        .attrs
                        .iter()
                        .find(|a| a.local == "id" && a.ns.as_deref() == Some(ns::W))
                        .map(|a| a.value.clone())
                        .unwrap_or_default();
                    seen.entry(id).or_default()[k] += 1;
                }
            }
            walk(e, seen);
        }
    }
    let mut seen: HashMap<String, [u8; 3]> = HashMap::new();
    walk(el, &mut seen);
    seen.iter()
        .all(|(id, n)| !id.is_empty() && *n == [1, 1, 1])
        .then(|| seen.into_keys().collect())
}

/// What a table's cell paragraphs need from the package's other parts: each paragraph's style and
/// list. A table edit that keeps within these cannot make the saver add a style or a list definition.
pub fn table_part_refs(table: &Value) -> BTreeSet<String> {
    paragraph_refs(std::slice::from_ref(table))
        .into_iter()
        .flat_map(|p| {
            [
                p.get("style").map(|v| format!("s:{v}")),
                p.get("numbering").map(|v| format!("n:{v}")),
            ]
        })
        .flatten()
        .collect()
}

/// Whether any cell paragraph of a table view block carries a comment or a field (its parse then
/// depends on the rest of the document).
pub fn table_has_context(table: &Value) -> bool {
    paragraph_refs(std::slice::from_ref(table))
        .into_iter()
        .flat_map(|p| {
            p.get("runs")
                .and_then(|r| r.as_array())
                .into_iter()
                .flatten()
        })
        .any(|r| {
            r.get("commentIds").is_some()
                || r.get("field").is_some()
                || r.get("fieldFlags").is_some()
        })
}

/// The comment ids carried by the runs of a paragraph block.
pub fn block_comment_ids(block: &Value) -> BTreeSet<String> {
    block
        .get("runs")
        .and_then(|r| r.as_array())
        .into_iter()
        .flatten()
        .filter_map(|r| r.get("commentIds").and_then(|v| v.as_array()))
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// Per top-level block of `word/document.xml`: is it a plain paragraph (see [`element_is_plain`])
/// or a plain table (see [`table_is_plain`])? Indexed like the model's `blocks`.
pub fn plain_block_flags(xml: &str, numbering_part_exists: bool) -> Result<Vec<bool>, String> {
    let doc = parse_xml_str(xml).map_err(|e| e.to_string())?;
    let body = find_body(&doc.root).ok_or("w:body not found")?;
    Ok(crate::body_blocks::blocks(body)
        .into_iter()
        .map(|e| {
            (e.local == "p"
                && (element_is_plain(e, numbering_part_exists)
                    || is_plain_with_comments(e, numbering_part_exists)))
                || table_is_plain(e, numbering_part_exists)
        })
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
    view_paragraph_comment_context(view_block).is_some_and(|ids| ids.is_empty())
}

/// [`view_paragraph_is_context_free`], except that runs may carry comments: the comment ids they
/// carry, or `None` when a field run or no text run makes the paragraph depend on its neighbours.
/// The comments must then each lie wholly inside the paragraph (the caller checks it with
/// [`SourceBlocks::view_paragraph`]).
pub fn view_paragraph_comment_context(view_block: &Value) -> Option<BTreeSet<String>> {
    let runs = view_block.get("runs").and_then(|r| r.as_array())?;
    let mut has_text = false;
    for run in runs {
        if run.get("field").is_some() || run.get("fieldFlags").is_some() {
            return None;
        }
        if run
            .get("text")
            .and_then(|t| t.as_str())
            .is_some_and(|t| !t.is_empty())
        {
            has_text = true;
        }
    }
    has_text.then(|| block_comment_ids(view_block))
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

    /// The table block `view_id` as the view would show it after saving `host_block` (a table of
    /// `host` that the file has). `None` when the table is not a plain one or a cell holds a comment
    /// or a field.
    pub fn view_table(
        &self,
        host: &DocxHost,
        host_block: &Value,
        view_id: &str,
        numbering_part_exists: bool,
    ) -> Result<Option<Value>, String> {
        if host_block.get("type").and_then(|t| t.as_str()) != Some("table") {
            return Ok(None);
        }
        let Some(id) = host_block.get("id").and_then(|v| v.as_str()) else {
            return Ok(None);
        };
        if table_has_context(host_block) {
            return Ok(None);
        }
        // Only tables from the file: a new one can add a table style to the package when saved.
        let Some(&node) = self.node_by_id.get(id) else {
            return Ok(None);
        };
        let base = self
            .base_by_id
            .get(id)
            .and_then(|&i| host.base_blocks.get(i));
        let element = table_element_for_save(host_block, Some(&self.nodes[node]), base)?;
        if !table_is_plain(&element, numbering_part_exists) {
            return Ok(None);
        }
        let saved = roundtrip_body_block(&element)?;
        Ok(Some(parse_isolated_table(&saved, view_id)))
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
        let ids = block_comment_ids(host_block);
        let element = if ids.is_empty() {
            if !element_is_plain(&element, numbering_part_exists) {
                return Ok(None);
            }
            element
        } else {
            // Comments: only ones the session has not edited, each wholly inside this paragraph in
            // the file and carried by no other paragraph now. Their markers are then rebuilt from
            // this paragraph alone, exactly as the saver rebuilds them around a changed paragraph.
            let Some(&node) = self.node_by_id.get(id) else {
                return Ok(None);
            };
            if host.comments_touched
                || self_contained_comments(&self.nodes[node]).as_ref() != Some(&ids)
            {
                return Ok(None);
            }
            let elsewhere = paragraph_refs(&host.blocks).into_iter().any(|p| {
                p.get("id").and_then(|v| v.as_str()) != Some(id)
                    && !block_comment_ids(p).is_disjoint(&ids)
            });
            if elsewhere {
                return Ok(None);
            }
            let refresh: HashSet<String> = ids.iter().cloned().collect();
            let element = reanchor_paragraph_comments(&element, host_block, &refresh)?;
            if self_contained_comments(&element).as_ref() != Some(&ids)
                || !is_plain(&element, numbering_part_exists, true)
            {
                return Ok(None);
            }
            element
        };
        let saved = roundtrip_body_block(&element)?;
        Ok(Some(parse_isolated_paragraph(&saved, view_id.to_owned())))
    }
}
