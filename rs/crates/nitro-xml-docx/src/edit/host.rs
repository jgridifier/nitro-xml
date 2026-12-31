// SPDX-License-Identifier: MIT
//! Mutable docx edit host: paragraph/run JSON model (#78).
//!
//! Mirrors the TS `loadDocx` model shape used by `parity/edit` / `parity/undo`.
//! Package writers land elsewhere; this host owns in-memory blocks for edit/undo parity.

use std::any::Any;
use std::collections::BTreeSet;
use std::sync::Arc;

use nitro_xml_opc::edit::{EditError, EditHost, EditScope, HostSnapshot};
use serde_json::{json, Map, Value};

use nitro_xml_opc::opc::Package;

use crate::body::{read_package, DocumentModel};

/// In-memory docx document the text/format/table/section runners mutate.
#[derive(Debug, Clone)]
pub struct DocxHost {
    pub format: String,
    pub blocks: Vec<Value>,
    /// Model at open time (TS `binding.base.blocks` for save identity).
    /// Empty while [`Self::base_blocks_ready`] is false — live `blocks` is still the open snapshot.
    pub base_blocks: Arc<Vec<Value>>,
    /// When false, skip the open-time `blocks` clone; materialize on first edit / undo capture.
    pub base_blocks_ready: bool,
    /// Original `word/document.xml` text for in-place block rewrite (#80).
    pub source_document_xml: Arc<str>,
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
    /// `comments` at open. A resolve, reply or text edit changes no block, so the save compares
    /// the list itself to know the package needs new comment parts.
    pub base_comments: Option<Vec<Value>>,
    pub comments_touched: bool,
    /// Block indices touched this session (for differential dumps).
    pub touched: BTreeSet<usize>,
    /// Accept (true) / Reject (false) decisions by revision id, applied to the source XML at save
    /// so Word's own `w:ins` / `w:del` markup is resolved in place (#628). Part of undo snapshots.
    pub revision_ops: Vec<(String, bool)>,
    /// Changes outside the body's blocks (page setup, headers, styles ...), applied in order to the saved package; see
    /// [`crate::write::package_ops`]. Part of undo snapshots.
    pub package_ops: Vec<Value>,
    /// The bytes of pictures put in this session, by part name. Only ever added to: undo takes the run that names one,
    /// and a part nothing names is not saved.
    pub media: std::collections::BTreeMap<String, Arc<[u8]>>,
    /// Track Changes: when set, typing and deleting write `w:ins` / `w:del` for this author (#628).
    /// A UI mode, not document state, so it is not part of undo snapshots.
    pub tracking: Option<Tracking>,
    /// The last revision id handed out while one command makes many tracked changes (Replace All), so that
    /// [`Self::next_revision_id`] does not read the document for each. `None` outside such a command.
    pub(crate) revision_seq: Option<u64>,
    /// `w:trackRevisions` as the file had it at open (#1073).
    pub base_track_revisions: bool,
    /// The Track Changes setting the user chose this session; `None` leaves `word/settings.xml`
    /// alone. Unlike [`Self::tracking`] this is document state: the writer saves it (#1073).
    pub track_revisions: Option<bool>,
    /// Editor UI: refuse edits to redlined paragraphs the writer could not save (set by the
    /// interactive shell; the differential suites leave it off).
    pub guard_redlines: bool,
    /// The top-level block the step about to run may change, when the caller knows (typing, deleting
    /// within a paragraph). The undo snapshot then reads only that block again; see [`super::snapshot`].
    pub(crate) local_edit: Option<usize>,
    /// What the last undo snapshot matched.
    pub(crate) snapshots: super::snapshot::SnapshotCell,
    /// Per open-time block, whether the writer can rewrite it (see `write::paragraph_rewritable`),
    /// worked out once per source document instead of on every tracked keystroke.
    pub(crate) rewritable: RewritableCache,
}

/// A paragraph inside a table cell: table block index, row, cell, paragraph in the cell.
/// The flags `write::paragraph_rewritable` reads, with the source document they came from (the
/// `Arc` is never edited in place, only replaced).
#[derive(Debug, Default)]
pub(crate) struct RewritableCache(std::sync::Mutex<Option<RewritableFlags>>);

/// A source document and its per-block flags.
type RewritableFlags = (Arc<str>, Arc<Vec<bool>>);

impl Clone for RewritableCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl RewritableCache {
    pub(crate) fn get_or_build(
        &self,
        source: &Arc<str>,
        build: impl FnOnce() -> Vec<bool>,
    ) -> Arc<Vec<bool>> {
        let mut slot = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((from, flags)) = slot.as_ref() {
            if Arc::ptr_eq(from, source) {
                return Arc::clone(flags);
            }
        }
        let flags = Arc::new(build());
        *slot = Some((Arc::clone(source), Arc::clone(&flags)));
        flags
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellPath {
    pub block: usize,
    pub row: usize,
    pub col: usize,
    pub para: usize,
}

/// `(row, cell, paragraph count)` for every cell of a table block (empty for other blocks).
pub(super) fn table_cells(block: &Value) -> Vec<(usize, usize, usize)> {
    if block.get("type").and_then(|t| t.as_str()) != Some("table") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let rows = block.get("rows").and_then(|r| r.as_array());
    for (ri, row) in rows.into_iter().flatten().enumerate() {
        for (ci, cell) in row.as_array().into_iter().flatten().enumerate() {
            let n = cell
                .get("paragraphs")
                .and_then(|p| p.as_array())
                .map_or(0, Vec::len);
            out.push((ri, ci, n));
        }
    }
    out
}

/// The paragraph a [`CellPath`] names in `blocks`.
pub fn cell_paragraph(blocks: &[Value], p: CellPath) -> Option<&Value> {
    blocks
        .get(p.block)?
        .get("rows")?
        .get(p.row)?
        .get(p.col)?
        .get("paragraphs")?
        .get(p.para)
}

/// Locate the cell paragraph with `id` in `blocks`.
pub fn find_cell_paragraph(blocks: &[Value], id: &str) -> Option<CellPath> {
    for (block, b) in blocks.iter().enumerate() {
        for (row, col, count) in table_cells(b) {
            for para in 0..count {
                let path = CellPath {
                    block,
                    row,
                    col,
                    para,
                };
                if cell_paragraph(blocks, path)
                    .and_then(|p| p.get("id"))
                    .and_then(|v| v.as_str())
                    == Some(id)
                {
                    return Some(path);
                }
            }
        }
    }
    None
}

/// Who is making tracked edits, and when (the host stamps `date` before each edit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tracking {
    pub author: String,
    pub date: String,
}

impl DocxHost {
    /// Minimal host for unit tests (no package binding).
    #[cfg(test)]
    pub(crate) fn stub(blocks: Vec<Value>) -> Self {
        let base_blocks = Arc::new(blocks.clone());
        Self {
            format: "docx".into(),
            blocks,
            base_blocks,
            base_blocks_ready: true,
            source_document_xml: Arc::from(
                r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body/></w:document>"#,
            ),
            numbering_catalog: None,
            paragraph_styles: None,
            character_styles: None,
            sections: None,
            base_sections: None,
            page: None,
            base_page: None,
            even_and_odd_headers: false,
            comments: None,
            base_comments: None,
            comments_touched: false,
            touched: BTreeSet::new(),
            revision_ops: Vec::new(),
            package_ops: Vec::new(),
            media: std::collections::BTreeMap::new(),
            tracking: None,
            revision_seq: None,
            base_track_revisions: false,
            track_revisions: None,
            guard_redlines: false,
            local_edit: None,
            snapshots: super::snapshot::SnapshotCell::default(),
            rewritable: RewritableCache::default(),
        }
    }

    /// Clone live `blocks` into `base_blocks` once, before the first mutating edit or undo capture.
    pub fn ensure_base_blocks(&mut self) {
        if !self.base_blocks_ready {
            self.base_blocks = Arc::new(self.blocks.clone());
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
            base_blocks: Arc::new(Vec::new()),
            base_blocks_ready: false,
            source_document_xml: Arc::from(source_document_xml),
            numbering_catalog: model.numbering_catalog.clone(),
            paragraph_styles: model.paragraph_styles.clone(),
            character_styles: model.character_styles.clone(),
            sections: sections.clone(),
            base_sections: sections,
            page: page.clone(),
            base_page: page,
            even_and_odd_headers: model.even_and_odd_headers,
            comments: model.comments.clone(),
            base_comments: model.comments.clone(),
            comments_touched: false,
            touched: BTreeSet::new(),
            revision_ops: Vec::new(),
            package_ops: Vec::new(),
            media: std::collections::BTreeMap::new(),
            tracking: None,
            revision_seq: None,
            base_track_revisions: model.track_changes == Some(true),
            track_revisions: None,
            guard_redlines: false,
            local_edit: None,
            snapshots: super::snapshot::SnapshotCell::default(),
            rewritable: RewritableCache::default(),
        }
    }

    /// Like [`Self::from_document_model`], but consumes the model (headless `open` path).
    /// Still clones once for `base_*` snapshots; skips the extra clone of every field from `&model`.
    pub fn from_document_model_owned(model: DocumentModel, source_document_xml: String) -> Self {
        let track_base = model.track_changes == Some(true);
        let blocks = model.blocks;
        let sections = model.sections.map(|s| json!(s));
        let page = Some(model.page);
        Self {
            format: model.format,
            blocks: blocks.clone(),
            base_blocks: Arc::new(blocks),
            base_blocks_ready: true,
            source_document_xml: Arc::from(source_document_xml),
            numbering_catalog: model.numbering_catalog,
            paragraph_styles: model.paragraph_styles,
            character_styles: model.character_styles,
            sections: sections.clone(),
            base_sections: sections,
            page: page.clone(),
            base_page: page,
            even_and_odd_headers: model.even_and_odd_headers,
            base_comments: model.comments.clone(),
            comments: model.comments,
            comments_touched: false,
            touched: BTreeSet::new(),
            revision_ops: Vec::new(),
            package_ops: Vec::new(),
            media: std::collections::BTreeMap::new(),
            tracking: None,
            revision_seq: None,
            base_track_revisions: track_base,
            track_revisions: None,
            guard_redlines: false,
            local_edit: None,
            snapshots: super::snapshot::SnapshotCell::default(),
            rewritable: RewritableCache::default(),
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
        blocks_dirty
            || !self.revision_ops.is_empty()
            || !self.package_ops.is_empty()
            || self.page != self.base_page
            || self.sections != self.base_sections
            || self.comments.as_deref().unwrap_or(&[])
                != self.base_comments.as_deref().unwrap_or(&[])
    }

    /// Next unused revision id (above every `w:id` the model already carries).
    pub fn next_revision_id(&self) -> String {
        if let Some(n) = self.revision_seq {
            return (n + 1).to_string();
        }
        let max = super::revisions::all_revision_ids(&self.blocks)
            .iter()
            .filter_map(|i| i.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        (max.max(9000) + 1).to_string()
    }

    pub fn mark_touched(&mut self, block: usize) {
        // A cell paragraph marks the table that owns it.
        let block = self.cell_path(block).map_or(block, |p| p.block);
        self.touched.insert(block);
    }

    pub fn mark_all_blocks_touched(&mut self) {
        for i in 0..self.blocks.len() {
            self.touched.insert(i);
        }
    }

    /// Where the table-cell paragraph addressed by `index` lives. Cell paragraphs are numbered
    /// after the top-level blocks (`blocks.len() + n`, `n` counting every cell paragraph of every
    /// table in document order), so a paragraph command can target them with the same `blockIndex`.
    /// `None` for a real top-level block or an index past the last cell paragraph.
    pub fn cell_path(&self, index: usize) -> Option<CellPath> {
        let mut n = index.checked_sub(self.blocks.len())?;
        for (block, b) in self.blocks.iter().enumerate() {
            for (row, col, count) in table_cells(b) {
                if n < count {
                    return Some(CellPath {
                        block,
                        row,
                        col,
                        para: n,
                    });
                }
                n -= count;
            }
        }
        None
    }

    /// Paragraph index (see [`Self::cell_path`]) of a cell paragraph.
    pub fn cell_index(&self, path: CellPath) -> Option<usize> {
        let mut n = self.blocks.len();
        for (block, b) in self.blocks.iter().enumerate() {
            for (row, col, count) in table_cells(b) {
                if (block, row, col) == (path.block, path.row, path.col) {
                    return (path.para < count).then_some(n + path.para);
                }
                n += count;
            }
        }
        None
    }

    /// What changed since the document was opened, addressed by stable `paraId` (#698); see
    /// [`crate::edit_list`].
    pub fn edit_list(&self) -> Vec<Value> {
        if !self.base_blocks_ready {
            return Vec::new();
        }
        crate::edit_list::edit_list(&self.base_blocks, &self.blocks)
    }

    /// `blockIndex` (see [`Self::cell_path`]) of the body paragraph whose stable `paraId` (#698)
    /// is `para_id`, compared case-insensitively.
    pub fn paragraph_index_by_para_id(&self, para_id: &str) -> Option<usize> {
        let same = |p: &Value| {
            p.get("paraId")
                .and_then(Value::as_str)
                .is_some_and(|v| v.eq_ignore_ascii_case(para_id))
        };
        if let Some(i) = self
            .blocks
            .iter()
            .position(|b| b.get("type").and_then(Value::as_str) == Some("paragraph") && same(b))
        {
            return Some(i);
        }
        let mut n = self.blocks.len();
        for b in &self.blocks {
            for (row, col, count) in table_cells(b) {
                let paras = b["rows"][row][col]["paragraphs"].as_array();
                if let Some(k) = paras.into_iter().flatten().position(same) {
                    return Some(n + k);
                }
                n += count;
            }
        }
        None
    }

    /// An edit's arguments with `paraId` turned into the `blockIndex` commands take, so a caller
    /// can address a paragraph by the id that survives saves and other people's edits. Arguments
    /// that already give `blockIndex`, or no `paraId`, pass through unchanged.
    pub fn resolve_para_id_arg<'a>(
        &self,
        args: &'a Value,
    ) -> Result<std::borrow::Cow<'a, Value>, EditError> {
        let Some(id) = args.get("paraId") else {
            return Ok(std::borrow::Cow::Borrowed(args));
        };
        if args.get("blockIndex").is_some() {
            return Ok(std::borrow::Cow::Borrowed(args));
        }
        let id = id.as_str().ok_or_else(|| {
            EditError::refused("bad_argument", "paraId must be an 8-digit hex string")
        })?;
        let index = self.paragraph_index_by_para_id(id).ok_or_else(|| {
            EditError::refused(
                "unknown_para_id",
                format!("no paragraph has paraId {id}; read the ids with getContent()"),
            )
        })?;
        let mut out = args.clone();
        out["blockIndex"] = serde_json::json!(index);
        Ok(std::borrow::Cow::Owned(out))
    }

    /// The cell paragraph with this id, if any table holds one.
    pub fn find_cell_paragraph(&self, id: &str) -> Option<CellPath> {
        find_cell_paragraph(&self.blocks, id)
    }

    /// Top-level block or table-cell paragraph at `index` (see [`Self::cell_path`]).
    pub fn block_at(&self, index: usize) -> Option<&Value> {
        match self.blocks.get(index) {
            Some(b) => Some(b),
            None => {
                let p = self.cell_path(index)?;
                cell_paragraph(&self.blocks, p)
            }
        }
    }

    pub fn paragraph_mut(&mut self, block_index: usize) -> Result<&mut Value, String> {
        self.ensure_base_blocks();
        let path = self.cell_path(block_index);
        let block = match path {
            Some(p) => self
                .blocks
                .get_mut(p.block)
                .and_then(|t| t.get_mut("rows"))
                .and_then(|r| r.get_mut(p.row))
                .and_then(|r| r.get_mut(p.col))
                .and_then(|c| c.get_mut("paragraphs"))
                .and_then(|ps| ps.get_mut(p.para)),
            None => self.blocks.get_mut(block_index),
        }
        .ok_or_else(|| format!("block {block_index} missing"))?;
        let ty = block.get("type").and_then(|t| t.as_str()).unwrap_or("");
        if ty != "paragraph" {
            return Err(format!("block {block_index} is not a paragraph (got {ty})"));
        }
        Ok(block)
    }

    pub fn paragraph(&self, block_index: usize) -> Result<&Value, String> {
        let block = self
            .block_at(block_index)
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

    /// The top-level block holding paragraph `index` (a table for a cell paragraph); `None` when no block does.
    pub fn top_level_block_of(&self, index: usize) -> Option<usize> {
        if index < self.blocks.len() {
            return Some(index);
        }
        self.cell_path(index).map(|p| p.block)
    }

    /// Change the document as part of the step that came before (page numbers known only once the pages are laid out): no undo
    /// step of its own.
    pub fn amend<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> Result<R, EditError> {
        self.local_edit = None;
        let result = f(self);
        self.settle();
        // The next step's snapshot starts from this state.
        self.capture(&[])?;
        Ok(result)
    }

    /// Say which top-level block the next step may change (`None` clears it), so its undo snapshot
    /// reads only that block. Only for steps that change nothing else.
    pub fn hint_local_edit(&mut self, block: Option<usize>) {
        self.local_edit = block;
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
}

impl EditHost for DocxHost {
    /// Infallible: the snapshot shares the host's blocks by `Arc`, nothing is serialised.
    fn capture(&self, _scopes: &[EditScope]) -> Result<HostSnapshot, EditError> {
        let snap = self.snapshots.lock().capture(self, self.local_edit);
        Ok(HostSnapshot::shared(snap))
    }

    fn restore(&mut self, snap: &HostSnapshot) -> Result<(), EditError> {
        let unreadable = |why: &str| {
            EditError::refused(
                "restore_failed",
                format!("document snapshot unreadable: {why}"),
            )
        };
        let shared = snap
            .shared_value()
            .ok_or_else(|| unreadable("not a document snapshot"))?;
        let snapshot = Arc::clone(shared)
            .downcast::<super::snapshot::DocxSnapshot>()
            .map_err(|_| unreadable("wrong snapshot type"))?;
        self.restore_snapshot(&snapshot);
        Ok(())
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }

    fn as_any_ref(&self) -> &dyn Any {
        self
    }

    /// New paragraphs (a split, an insert, a paste) get their stable `paraId` here, and a copied
    /// one is replaced, so ids stay unique without every edit having to remember (#698).
    fn settle(&mut self) {
        if !crate::para_ids::needs_para_ids(&self.blocks) {
            return;
        }
        let owners = crate::para_ids::para_id_owners(&self.base_blocks);
        if crate::para_ids::ensure_para_ids_owned(&mut self.blocks, Some(&owners)) {
            // The change may reach past the block a local-edit snapshot would record.
            self.local_edit = None;
        }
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

#[cfg(test)]
mod restore_tests {
    use super::*;
    use nitro_xml_opc::edit::{
        ChangeKind, ChangeSet, EditHistory, EditSession, HistoryEntry, HistoryStep,
    };

    #[test]
    fn catches_undo_of_an_unreadable_snapshot_succeeding_and_moving_history() {
        // Catches: restore ignoring a snapshot that is not a document snapshot, so undo reports
        // success and the step moves to redo while the document is unchanged.
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/docx/pages_10.docx");
        let host = DocxHost::open(&std::fs::read(path).expect("fixture")).expect("open");
        let blocks = host.blocks.len();
        let wrong_type = HostSnapshot::shared(Arc::new(7_u32));
        for corrupt in [HostSnapshot::bytes(Vec::new()), wrong_type] {
            let mut session = EditSession::new(host.clone(), EditHistory::new());
            session.history.push(HistoryStep {
                label: "edit".into(),
                structural: false,
                entries: vec![HistoryEntry {
                    before: corrupt,
                    after: HostSnapshot::bytes(Vec::new()),
                }],
                change: ChangeSet::new(ChangeKind::Cells, "edit"),
            });
            let err = session.undo().expect_err("undo");
            assert_eq!(err.kind(), "restore_failed");
            assert!(session.can_undo() && !session.can_redo());
            assert_eq!(session.host.blocks.len(), blocks);
        }
    }
}
