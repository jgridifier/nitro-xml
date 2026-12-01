// SPDX-License-Identifier: MIT
//! Mutable docx edit host: paragraph/run JSON model (#78).
//!
//! Mirrors the TS `loadDocx` model shape used by `parity/edit` / `parity/undo`.
//! Package writers land elsewhere; this host owns in-memory blocks for edit/undo parity.

use std::any::Any;
use std::collections::BTreeSet;

use nitro_xml_opc::edit::{EditError, EditHost, EditScope, HostSnapshot};
use serde_json::{json, Map, Value};

use nitro_xml_opc::opc::Package;

use super::header_footer::{
    ensure_story_slot, header_footer_blocks, set_header_footer_blocks, HeaderFooterKind,
    HeaderFooterSlot,
};
use crate::body::{read_package, DocumentModel};

/// In-memory docx document the text/format/table/section runners mutate.
#[derive(Debug, Clone)]
pub struct DocxHost {
    pub format: String,
    pub blocks: Vec<Value>,
    /// Model at open time (TS `binding.base.blocks` for save identity).
    /// Empty while [`Self::base_blocks_ready`] is false — live `blocks` is still the open snapshot.
    pub base_blocks: Vec<Value>,
    /// When false, skip the open-time `blocks` clone; materialize on first edit / undo capture.
    pub base_blocks_ready: bool,
    /// Original `word/document.xml` text for in-place block rewrite (#80).
    pub source_document_xml: String,
    pub numbering_catalog: Option<Value>,
    pub paragraph_styles: Option<Value>,
    pub character_styles: Option<Value>,
    /// Section properties including header/footer stories (#79).
    pub sections: Option<Value>,
    /// Section snapshot at open. Page-setup edits compare against this so a
    /// landscape toggle is dirty without rewriting paragraph blocks.
    pub base_sections: Option<Value>,
    pub page: Option<Value>,
    /// `page` at open. Same role as [`Self::base_sections`].
    pub base_page: Option<Value>,
    pub even_and_odd_headers: bool,
    pub comments: Option<Vec<Value>>,
    pub comments_touched: bool,
    /// Block indices touched this session (for differential dumps).
    pub touched: BTreeSet<usize>,
}

impl DocxHost {
    /// Minimal host for unit tests (no package binding).
    #[cfg(test)]
    pub(crate) fn stub(blocks: Vec<Value>) -> Self {
        let base_blocks = blocks.clone();
        Self {
            format: "docx".into(),
            blocks,
            base_blocks,
            base_blocks_ready: true,
            source_document_xml: r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body/></w:document>"#.into(),
            numbering_catalog: None,
            paragraph_styles: None,
            character_styles: None,
            sections: None,
            base_sections: None,
            page: None,
            base_page: None,
            even_and_odd_headers: false,
            comments: None,
            comments_touched: false,
            touched: BTreeSet::new(),
        }
    }

    /// Clone live `blocks` into `base_blocks` once, before the first mutating edit or undo capture.
    pub fn ensure_base_blocks(&mut self) {
        if !self.base_blocks_ready {
            self.base_blocks = self.blocks.clone();
            self.base_blocks_ready = true;
        }
    }

    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        let mut loaded = read_package(bytes).map_err(|e| e.to_string())?;
        // Slice 28: reuse DocumentModel cache from #471 — no second Package::open.
        let source_document_xml = loaded
            .model
            .source_document_xml
            .take()
            .ok_or_else(|| "word/document.xml cache missing after read_package".to_string())?;
        // Slice 29: move remaining model fields — `loaded` is discarded after open.
        Ok(Self::from_document_model_owned(
            loaded.model,
            source_document_xml,
        ))
    }

    /// Edit host from an already-loaded [`DocumentModel`] (viewer / print session soft-share).
    /// Only re-opens the zip for `word/document.xml` text — no second body parse.
    pub fn from_document_model(model: &DocumentModel, source_document_xml: String) -> Self {
        // Slice 30: one blocks clone for live; defer base_blocks until first edit.
        let blocks = model.blocks.clone();
        let sections = model.sections.as_ref().map(|s| json!(s));
        let page = Some(model.page.clone());
        Self {
            format: model.format.clone(),
            blocks,
            base_blocks: Vec::new(),
            base_blocks_ready: false,
            source_document_xml,
            numbering_catalog: model.numbering_catalog.clone(),
            paragraph_styles: model.paragraph_styles.clone(),
            character_styles: model.character_styles.clone(),
            sections: sections.clone(),
            base_sections: sections,
            page: page.clone(),
            base_page: page,
            even_and_odd_headers: model.even_and_odd_headers,
            comments: model.comments.clone(),
            comments_touched: false,
            touched: BTreeSet::new(),
        }
    }

    /// Like [`Self::from_document_model`], but consumes the model (headless `open` path).
    /// Still clones once for `base_*` snapshots; skips the extra clone of every field from `&model`.
    pub fn from_document_model_owned(model: DocumentModel, source_document_xml: String) -> Self {
        let blocks = model.blocks;
        let sections = model.sections.map(|s| json!(s));
        let page = Some(model.page);
        Self {
            format: model.format,
            blocks: blocks.clone(),
            base_blocks: blocks,
            base_blocks_ready: true,
            source_document_xml,
            numbering_catalog: model.numbering_catalog,
            paragraph_styles: model.paragraph_styles,
            character_styles: model.character_styles,
            sections: sections.clone(),
            base_sections: sections,
            page: page.clone(),
            base_page: page,
            even_and_odd_headers: model.even_and_odd_headers,
            comments: model.comments,
            comments_touched: false,
            touched: BTreeSet::new(),
        }
    }

    /// Like [`Self::from_document_model`], loading `word/document.xml` from `bytes`.
    pub fn from_document_model_bytes(model: &DocumentModel, bytes: &[u8]) -> Result<Self, String> {
        Self::from_document_model_with_xml(model, model.source_document_xml.clone(), bytes)
    }

    /// Soft-share path: pass `cached_document_xml` from [`DocumentModel::source_document_xml`]
    /// (e.g. after `take()`) to skip a second zip read of `word/document.xml`.
    pub fn from_document_model_with_xml(
        model: &DocumentModel,
        cached_document_xml: Option<String>,
        bytes: &[u8],
    ) -> Result<Self, String> {
        let source_document_xml = if let Some(xml) = cached_document_xml {
            xml
        } else if let Some(xml) = &model.source_document_xml {
            xml.clone()
        } else {
            Self::source_document_xml_from_package(bytes)?
        };
        Ok(Self::from_document_model(model, source_document_xml))
    }

    fn source_document_xml_from_package(bytes: &[u8]) -> Result<String, String> {
        let mut pkg = Package::open(bytes).map_err(|e| e.to_string())?;
        pkg.text("word/document.xml")
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "word/document.xml missing".to_string())
            .map(|s| s.to_owned())
    }

    /// True when the live model differs from the package-open snapshot (TS save dirty check).
    pub fn is_dirty(&self) -> bool {
        let blocks_dirty = if self.base_blocks_ready {
            !blocks_json_equal(&self.blocks, &self.base_blocks)
        } else {
            false
        };
        blocks_dirty || self.page != self.base_page || self.sections != self.base_sections
    }

    pub fn mark_touched(&mut self, block: usize) {
        self.touched.insert(block);
    }

    pub fn mark_all_blocks_touched(&mut self) {
        for i in 0..self.blocks.len() {
            self.touched.insert(i);
        }
    }

    /// Run `f` with `host.blocks` temporarily pointing at the given header/footer story's blocks
    /// (read-only view; never marks `base_blocks_ready` or mutates sections).
    pub fn read_story_blocks<R>(
        &mut self,
        section: usize,
        kind: HeaderFooterKind,
        slot: HeaderFooterSlot,
        f: impl FnOnce(&DocxHost) -> R,
    ) -> R {
        let mut story = header_footer_blocks(self, section, kind, slot);
        if story.is_empty() {
            story.push(json!({ "type": "paragraph", "id": "hf0", "runs": [{ "text": "" }] }));
        }
        std::mem::swap(&mut self.blocks, &mut story);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self)));
        std::mem::swap(&mut self.blocks, &mut story);
        match res {
            Ok(v) => v,
            Err(e) => std::panic::resume_unwind(e),
        }
    }

    /// Run `f` with `host.blocks` temporarily pointing at the given header/footer story's blocks,
    /// persisting the updated story blocks back into `sections` on `Ok`.
    pub fn edit_story_blocks<R>(
        &mut self,
        section: usize,
        kind: HeaderFooterKind,
        slot: HeaderFooterSlot,
        f: impl FnOnce(&mut DocxHost) -> Result<R, EditError>,
    ) -> Result<R, EditError> {
        ensure_story_slot(self, section, kind, slot)?;
        let mut story = header_footer_blocks(self, section, kind, slot);
        let saved_touched = std::mem::take(&mut self.touched);
        let saved_base_ready = self.base_blocks_ready;
        self.base_blocks_ready = true;
        std::mem::swap(&mut self.blocks, &mut story);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self)));
        std::mem::swap(&mut self.blocks, &mut story);
        self.touched = saved_touched;
        self.base_blocks_ready = saved_base_ready;
        let out = match res {
            Ok(r) => r?,
            Err(e) => std::panic::resume_unwind(e),
        };
        set_header_footer_blocks(self, section, kind, slot, story)?;
        Ok(out)
    }

    pub fn paragraph_mut(&mut self, block_index: usize) -> Result<&mut Value, String> {
        self.ensure_base_blocks();
        let block = self
            .blocks
            .get_mut(block_index)
            .ok_or_else(|| format!("block {block_index} missing"))?;
        let ty = block.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if ty != "paragraph" {
            return Err(format!("block {block_index} is not a paragraph (got {ty})"));
        }
        Ok(block)
    }

    pub fn paragraph(&self, block_index: usize) -> Result<&Value, String> {
        let block = self
            .blocks
            .get(block_index)
            .ok_or_else(|| format!("block {block_index} missing"))?;
        let ty = block.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if ty != "paragraph" {
            return Err(format!("block {block_index} is not a paragraph (got {ty})"));
        }
        Ok(block)
    }

    pub fn table_mut(&mut self, block_index: usize) -> Result<&mut Value, String> {
        self.ensure_base_blocks();
        let block = self
            .blocks
            .get_mut(block_index)
            .ok_or_else(|| format!("block {block_index} missing"))?;
        let ty = block.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if ty != "table" {
            return Err(format!("block {block_index} is not a table (got {ty})"));
        }
        Ok(block)
    }

    /// Mutable access to the block list (structure edits). Snapshots `base_blocks` first.
    pub fn blocks_mut(&mut self) -> &mut Vec<Value> {
        self.ensure_base_blocks();
        &mut self.blocks
    }

    /// Differential dump: touched paragraphs only (edit-parity model compare).
    pub fn model_snapshot(&self) -> Value {
        let mut blocks = Vec::new();
        for &i in &self.touched {
            if let Some(b) = self.blocks.get(i) {
                blocks.push(project_block(i, b));
            }
        }
        let mut snap = json!({ "format": "docx", "blocks": blocks });
        if self.comments_touched {
            if let Some(c) = &self.comments {
                snap.as_object_mut()
                    .expect("object")
                    .insert("comments".into(), project_comments(c));
            }
        }
        snap
    }

    /// Canonical undo-parity projection — matches `parity/undo/snapshot.mjs` `snapshotDocx`.
    pub fn undo_parity_snapshot(&self) -> Value {
        let blocks: Vec<Value> = self
            .blocks
            .iter()
            .enumerate()
            .map(|(index, b)| project_block(index, b))
            .collect();
        let mut snap = json!({ "format": "docx", "blocks": blocks });
        if let Some(c) = &self.comments {
            snap.as_object_mut()
                .expect("object")
                .insert("comments".into(), project_comments(c));
        }
        snap
    }

    fn state_json(&self) -> Value {
        // Before the first edit, live blocks are the open snapshot — emit them as baseBlocks
        // so undo restore materializes a real base without forcing a clone at open.
        let base_blocks = if self.base_blocks_ready {
            &self.base_blocks
        } else {
            &self.blocks
        };
        json!({
            "format": self.format,
            "blocks": self.blocks,
            "baseBlocks": base_blocks,
            "sourceDocumentXml": self.source_document_xml,
            "numberingCatalog": self.numbering_catalog,
            "paragraphStyles": self.paragraph_styles,
            "characterStyles": self.character_styles,
            "sections": self.sections,
            "baseSections": self.base_sections,
            "page": self.page,
            "basePage": self.base_page,
            "evenAndOddHeaders": self.even_and_odd_headers,
            "comments": self.comments,
            "commentsTouched": self.comments_touched,
            "touched": self.touched.iter().copied().collect::<Vec<_>>(),
        })
    }

    fn apply_state_json(&mut self, v: &Value) -> Result<(), String> {
        self.format = v
            .get("format")
            .and_then(|x| x.as_str())
            .unwrap_or("docx")
            .to_owned();
        self.blocks = v
            .get("blocks")
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default();
        if let Some(arr) = v.get("baseBlocks").and_then(|x| x.as_array()) {
            self.base_blocks = arr.clone();
            self.base_blocks_ready = true;
        } else {
            self.base_blocks = self.blocks.clone();
            self.base_blocks_ready = true;
        }
        if let Some(s) = v.get("sourceDocumentXml").and_then(|x| x.as_str()) {
            self.source_document_xml = s.to_owned();
        }
        self.numbering_catalog = v.get("numberingCatalog").cloned().filter(|x| !x.is_null());
        self.paragraph_styles = v.get("paragraphStyles").cloned().filter(|x| !x.is_null());
        self.character_styles = v.get("characterStyles").cloned().filter(|x| !x.is_null());
        self.sections = v.get("sections").cloned().filter(|x| !x.is_null());
        if v.get("baseSections").is_some() {
            self.base_sections = v.get("baseSections").cloned().filter(|x| !x.is_null());
        }
        self.page = v.get("page").cloned().filter(|x| !x.is_null());
        if v.get("basePage").is_some() {
            self.base_page = v.get("basePage").cloned().filter(|x| !x.is_null());
        }
        self.even_and_odd_headers = v
            .get("evenAndOddHeaders")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        self.comments = v.get("comments").and_then(|x| x.as_array()).cloned();
        self.comments_touched = v
            .get("commentsTouched")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        self.touched.clear();
        if let Some(arr) = v.get("touched").and_then(|x| x.as_array()) {
            for x in arr {
                if let Some(i) = x.as_u64() {
                    self.touched.insert(i as usize);
                }
            }
        }
        Ok(())
    }
}

impl EditHost for DocxHost {
    fn capture(&self, _scopes: &[EditScope]) -> HostSnapshot {
        HostSnapshot(serde_json::to_vec(&self.state_json()).unwrap_or_default())
    }

    fn restore(&mut self, snap: &HostSnapshot) {
        if snap.0.is_empty() {
            return;
        }
        if let Ok(v) = serde_json::from_slice::<Value>(&snap.0) {
            let _ = self.apply_state_json(&v);
        }
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }

    fn as_any_ref(&self) -> &dyn Any {
        self
    }
}

fn project_revision(rev: Option<&Value>) -> Value {
    match rev {
        None => Value::Null,
        Some(r) => {
            let mut obj = Map::new();
            if let Some(id) = r.get("id") {
                obj.insert("id".into(), id.clone());
            }
            if let Some(kind) = r.get("kind") {
                obj.insert("kind".into(), kind.clone());
            }
            if let Some(author) = r.get("author") {
                obj.insert("author".into(), author.clone());
            }
            if let Some(mv) = r.get("move") {
                obj.insert("move".into(), mv.clone());
            }
            Value::Object(obj)
        }
    }
}

fn project_run(r: &Value) -> Value {
    json!({
        "text": r.get("text").and_then(|t| t.as_str()).unwrap_or(""),
        "bold": r.get("bold").and_then(|b| b.as_bool()).unwrap_or(false),
        "italic": r.get("italic").and_then(|b| b.as_bool()).unwrap_or(false),
        "underline": r.get("underline").and_then(|b| b.as_bool()).unwrap_or(false),
        "fontSize": r.get("fontSize").cloned().unwrap_or(Value::Null),
        "color": r.get("color").cloned().unwrap_or(Value::Null),
        "commentIds": r.get("commentIds").cloned().unwrap_or(Value::Null),
        "revision": project_revision(r.get("revision")),
        "formatRevision": project_revision(r.get("formatRevision")),
    })
}

fn project_comments(comments: &[Value]) -> Value {
    let rows: Vec<Value> = comments
        .iter()
        .map(|c| {
            json!({
                "id": c.get("id").cloned().unwrap_or(Value::Null),
                "author": c.get("author").cloned().unwrap_or(Value::Null),
                "text": c.get("text").cloned().unwrap_or(Value::Null),
                "resolved": c.get("resolved").and_then(|v| v.as_bool()).unwrap_or(false),
                "parentId": c.get("parentId").cloned().unwrap_or(Value::Null),
            })
        })
        .collect();
    Value::Array(rows)
}

fn project_block(index: usize, b: &Value) -> Value {
    let ty = b
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("paragraph");
    if ty == "table" {
        let rows: Vec<Value> = b
            .get("rows")
            .and_then(|r| r.as_array())
            .map(|rows| {
                rows.iter()
                    .map(|row| {
                        let cells: Vec<Value> = row
                            .as_array()
                            .map(|cells| {
                                cells
                                    .iter()
                                    .map(|cell| {
                                        let paragraphs: Vec<Value> = cell
                                            .get("paragraphs")
                                            .and_then(|p| p.as_array())
                                            .map(|paras| {
                                                paras
                                                    .iter()
                                                    .map(|p| {
                                                        json!({
                                                            "align": p.get("align").cloned().unwrap_or(Value::Null),
                                                            "markRevision": project_revision(p.get("markRevision")),
                                                            "formatRevision": project_revision(p.get("formatRevision")),
                                                            "runs": p.get("runs").and_then(|r| r.as_array()).map(|rs| {
                                                                rs.iter().map(project_run).collect::<Vec<_>>()
                                                            }).unwrap_or_default(),
                                                        })
                                                    })
                                                    .collect()
                                            })
                                            .unwrap_or_default();
                                        json!({ "paragraphs": paragraphs })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        Value::Array(cells)
                    })
                    .collect()
            })
            .unwrap_or_default();
        return json!({ "index": index, "type": "table", "rows": rows });
    }
    let runs: Vec<Value> = b
        .get("runs")
        .and_then(|r| r.as_array())
        .map(|rs| rs.iter().map(project_run).collect())
        .unwrap_or_default();
    json!({
        "index": index,
        "type": ty,
        "align": b.get("align").cloned().unwrap_or(Value::Null),
        "markRevision": project_revision(b.get("markRevision")),
        "formatRevision": project_revision(b.get("formatRevision")),
        "runs": runs,
    })
}

/// Build a single-run paragraph replacement payload (TS `setParagraphText`).
fn blocks_json_equal(a: &[Value], b: &[Value]) -> bool {
    serde_json::to_vec(a).ok() == serde_json::to_vec(b).ok()
}

pub fn make_run(text: &str, attrs: &Map<String, Value>) -> Value {
    let mut run = Map::new();
    run.insert("text".into(), json!(text));
    for key in ["bold", "italic", "fontSize", "color", "underline"] {
        if let Some(v) = attrs.get(key) {
            run.insert(key.into(), v.clone());
        }
    }
    Value::Object(run)
}
