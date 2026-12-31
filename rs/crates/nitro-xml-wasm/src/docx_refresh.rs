// SPDX-License-Identifier: MIT
//! Rebuild only what an edit changed in the docx view (the Word per-keystroke refresh).
//!
//! The painted view is `parse(save(host))`, which `DocxState::refresh_view` computes by zipping the
//! whole package and opening it again. [`DocxState::refresh_view_incremental`] gives the same
//! view without the package: when the edit changed, added or removed only top-level paragraphs (or
//! changed a plain table), each is written and parsed on its own (`nitro_xml_docx::view_refresh`).
//! Anything it cannot prove it reproduces exactly (any other changed state, a section, a field,
//! bookmark or hyperlink in or around the paragraph, a comment that reaches past it, a changed
//! picture) declines, and the caller takes the full path.

use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hasher};

use nitro_xml_docx::edit::host::DocxHost;
use nitro_xml_docx::view_refresh::{
    block_comment_ids, links_of, marks_of, picture_runs, plain_block_flags, same_pictures,
    saved_comment_ids, table_has_context, table_part_refs, view_paragraph_comment_context,
    view_paragraph_is_context_free, SourceBlocks,
};
use nitro_xml_docx::Relayout;
use serde_json::Value;

use crate::docx::DocxState;

/// What the painted view was last built from.
pub(crate) struct ViewSync {
    /// Fingerprint of each top-level host block when the view was last rebuilt.
    block_fps: Vec<u64>,
    /// Fingerprint of everything else the saved package depends on.
    rest_fp: u64,
    /// Whether each view block is a plain paragraph (see `element_is_plain`), read from the saved
    /// document on first use and kept current after that.
    plain: Option<Vec<bool>>,
    /// The package's original block elements (they never change within a session).
    source: Option<SourceBlocks>,
    /// Identity of the open-time blocks `source` was built from.
    base_key: (usize, usize),
    /// Fingerprint of each open-time block (what `is_dirty` compares the live blocks with).
    base_fps: Vec<u64>,
    /// Whether the saver rewrote the document when the view was last built. A clean host saves the
    /// original package, which differs from a rewritten one beyond the paragraphs (page margins).
    rewritten: bool,
    /// The part of `is_dirty` that does not come from the blocks.
    other_dirty: bool,
    /// Blocks whose current fingerprint differs from the open-time one (what `is_dirty` counts).
    differs_from_base: BTreeSet<usize>,
}

fn hash_value(v: &Value, h: &mut DefaultHasher) {
    match v {
        Value::Null => h.write_u8(0),
        Value::Bool(b) => {
            h.write_u8(1);
            h.write_u8(u8::from(*b));
        }
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                h.write_u8(2);
                h.write_i64(i);
            } else if let Some(u) = n.as_u64() {
                h.write_u8(3);
                h.write_u64(u);
            } else {
                h.write_u8(4);
                h.write_u64(n.as_f64().map_or(0, f64::to_bits));
            }
        }
        Value::String(s) => {
            h.write_u8(5);
            h.write_usize(s.len());
            h.write(s.as_bytes());
        }
        Value::Array(a) => {
            h.write_u8(6);
            h.write_usize(a.len());
            for x in a {
                hash_value(x, h);
            }
        }
        Value::Object(o) => {
            h.write_u8(7);
            h.write_usize(o.len());
            for (k, x) in o {
                h.write_usize(k.len());
                h.write(k.as_bytes());
                hash_value(x, h);
            }
        }
    }
}

fn block_fingerprint(block: &Value) -> u64 {
    let mut h = DefaultHasher::new();
    hash_value(block, &mut h);
    h.finish()
}

/// Paragraph properties that say how the paragraph itself is laid out and nothing about its neighbours or another part
/// of the package: an edit to one refreshes that paragraph alone. A border is not one (it merges with the next
/// paragraph's), nor a style or a list (a save may add their definitions).
const OWN_LOOK: &[&str] = &[
    "align",
    "justification",
    "indentLeftTwips",
    "indentRightTwips",
    "indentStartTwips",
    "indentEndTwips",
    "firstLineTwips",
    "hangingTwips",
    "spacingBeforeTwips",
    "spacingAfterTwips",
    "lineSpacingTwips",
    "lineSpacingRule",
    "shadingFill",
];

/// The two paragraph objects hold the same properties; only `runs`, [`OWN_LOOK`] (and the id) may differ.
fn same_but_look(a: &Value, b: &Value) -> bool {
    let (Some(a), Some(b)) = (a.as_object(), b.as_object()) else {
        return false;
    };
    let kept = |k: &str| k != "runs" && k != "id" && !OWN_LOOK.contains(&k);
    let keys = |o: &serde_json::Map<String, Value>| o.keys().filter(|k| kept(k)).count();
    keys(a) == keys(b)
        && a.iter()
            .filter(|(k, _)| kept(k))
            .all(|(k, v)| b.get(k) == Some(v))
}

fn base_key(host: &DocxHost) -> (usize, usize) {
    (host.base_blocks.as_ptr() as usize, host.base_blocks.len())
}

/// `DocxHost::is_dirty` without its block comparison.
fn other_dirty(host: &DocxHost) -> bool {
    !host.revision_ops.is_empty()
        || !host.package_ops.is_empty()
        || host.page != host.base_page
        || host.sections != host.base_sections
        || host.comments.as_deref().unwrap_or(&[]) != host.base_comments.as_deref().unwrap_or(&[])
}

/// Everything besides the top-level blocks that the saved package depends on. The original
/// document text and the open-time blocks are compared by identity: they are assigned once and
/// replaced whole (undo restore), never edited in place.
fn rest_fingerprint(host: &DocxHost) -> u64 {
    let mut h = DefaultHasher::new();
    let opt = |v: &Option<Value>, h: &mut DefaultHasher| match v {
        Some(v) => {
            h.write_u8(1);
            hash_value(v, h);
        }
        None => h.write_u8(0),
    };
    h.write(host.format.as_bytes());
    opt(&host.sections, &mut h);
    opt(&host.base_sections, &mut h);
    opt(&host.page, &mut h);
    opt(&host.base_page, &mut h);
    opt(&host.paragraph_styles, &mut h);
    opt(&host.character_styles, &mut h);
    opt(&host.numbering_catalog, &mut h);
    h.write_u8(u8::from(host.even_and_odd_headers));
    h.write_u8(u8::from(host.comments_touched));
    h.write_u8(host.track_revisions.map_or(2, u8::from));
    match &host.base_comments {
        Some(c) => {
            h.write_usize(c.len() + 1);
            for x in c {
                hash_value(x, &mut h);
            }
        }
        None => h.write_usize(0),
    }
    match &host.comments {
        Some(c) => {
            h.write_usize(c.len() + 1);
            for x in c {
                hash_value(x, &mut h);
            }
        }
        None => h.write_usize(0),
    }
    for (id, accept) in &host.revision_ops {
        h.write(id.as_bytes());
        h.write_u8(u8::from(*accept));
    }
    h.write_usize(host.package_ops.len());
    for op in &host.package_ops {
        hash_value(op, &mut h);
    }
    h.write_usize(host.source_document_xml.as_ptr() as usize);
    h.write_usize(host.source_document_xml.len());
    let (ptr, len) = base_key(host);
    h.write_usize(ptr);
    h.write_usize(len);
    h.write_u8(u8::from(host.base_blocks_ready));
    h.finish()
}

impl ViewSync {
    /// Record `host` as what the view currently shows.
    pub(crate) fn capture(host: &DocxHost, previous: Option<ViewSync>) -> Self {
        let base_key = base_key(host);
        let (source, base_fps) = match previous.filter(|p| p.base_key == base_key) {
            Some(p) => (p.source, p.base_fps),
            None => (
                None,
                host.base_blocks.iter().map(block_fingerprint).collect(),
            ),
        };
        let block_fps: Vec<u64> = host.blocks.iter().map(block_fingerprint).collect();
        let differs_from_base = block_fps
            .iter()
            .enumerate()
            .filter(|(i, fp)| base_fps.get(*i) != Some(fp))
            .map(|(i, _)| i)
            .collect();
        Self {
            block_fps,
            differs_from_base,
            rest_fp: rest_fingerprint(host),
            plain: None,
            source,
            base_key,
            base_fps,
            rewritten: host.is_dirty(),
            other_dirty: other_dirty(host),
        }
    }
}

impl DocxState {
    /// Whether the view was built from a rewritten package, which a header's text alone does not change again.
    pub(crate) fn view_is_rewritten(&self) -> bool {
        self.view_sync.as_ref().is_some_and(|s| s.rewritten)
    }

    /// Whether anything but the text's blocks changed since the view was built.
    pub(crate) fn rest_changed(&self) -> bool {
        match (self.edit.as_ref(), self.view_sync.as_ref()) {
            (Some(edit), Some(sync)) => rest_fingerprint(&edit.session.host) != sync.rest_fp,
            _ => true,
        }
    }

    /// The view took a header's text over from the package log: nothing else changed.
    pub(crate) fn capture_story_sync(&mut self) {
        if let (Some(edit), Some(sync)) = (self.edit.as_ref(), self.view_sync.as_mut()) {
            let host = &edit.session.host;
            host.mark_view_clean();
            sync.rest_fp = rest_fingerprint(host);
            sync.other_dirty = other_dirty(host);
        }
    }

    /// Re-sync the incremental bookkeeping with the edit session after the view was rebuilt in
    /// full from the saved package.
    pub(crate) fn capture_view_sync(&mut self) {
        let previous = self.view_sync.take();
        self.view_sync = self.edit.as_ref().map(|e| {
            e.session.host.mark_view_clean();
            ViewSync::capture(&e.session.host, previous)
        });
    }

    /// The view `next` was just built in full from the saved package. When it is this view with the
    /// text of some paragraphs changed (nothing else the layout reads differs), keep this view's layout
    /// and patch those paragraphs into it, instead of laying the whole document out again.
    /// `Ok(false)` leaves everything as it was.
    pub(crate) fn adopt_edited_paragraphs(&mut self, next: &mut DocxState) -> Result<bool, String> {
        if self.edit.is_none() {
            return Ok(false);
        }
        let (old, new) = (&self.session.model, &next.session.model);
        if self.session.body_truncated
            || next.session.body_truncated
            || old.blocks.len() != new.blocks.len()
            || !old.same_apart_from_blocks(new)
            || self.session.suppressed != next.session.suppressed
            || self.session.picture_urls.len() != next.session.picture_urls.len()
            || self.session.chart_spaces.len() != next.session.chart_spaces.len()
        {
            return Ok(false);
        }
        let mut patches: Vec<(usize, Value)> = Vec::new();
        for (i, (was, now)) in old.blocks.iter().zip(&new.blocks).enumerate() {
            if was == now {
                continue;
            }
            if !is_paragraph(was)
                || !is_paragraph(now)
                || was.get("id") != now.get("id")
                || !view_paragraph_is_context_free(now)
                || !same_but_look(was, now)
            {
                return Ok(false);
            }
            patches.push((i, now.clone()));
        }
        let numbering_part_exists = old.numbering_catalog.is_some();
        let plain = match next.session.model.source_document_xml.take() {
            Some(xml) => plain_block_flags(&xml, numbering_part_exists).ok(),
            None => None,
        };
        match self.session.edit_paragraph_blocks(patches)? {
            Relayout::Incremental => self.reset_view_fields_keeping_paint(),
            Relayout::Full(_) => self.reset_unkept_view_fields(),
        }
        self.capture_view_sync();
        if let Some(sync) = self.view_sync.as_mut() {
            sync.plain = plain.filter(|flags| flags.len() == self.session.model.blocks.len());
        }
        Ok(true)
    }

    /// Bring the view up to date with the edit session by re-parsing only the paragraphs it
    /// changed. `Ok(false)` means the edit is not one this can reproduce exactly; nothing was
    /// changed and the caller must rebuild in full. `Err` is a failure the full path would hit too.
    pub(crate) fn refresh_view_incremental(&mut self) -> Result<bool, String> {
        let Some(edit) = self.edit.as_ref() else {
            return Ok(false);
        };
        let host = &edit.session.host;
        if host.blocks.len() != self.session.model.blocks.len() {
            return self.refresh_view_spliced();
        }
        let Some(sync) = self.view_sync.as_mut() else {
            return Ok(false);
        };
        let model = &self.session.model;
        if self.session.body_truncated
            || model.blocks.len() != host.blocks.len()
            || sync.block_fps.len() != host.blocks.len()
            || !host.base_blocks_ready
            || !host.revision_ops.is_empty()
        {
            return Ok(false);
        }
        // Edits that named their block (typing, deleting) say which fingerprints can have changed;
        // anything else may have changed any state, so everything is checked. Once a comment was
        // added or edited the comment parts are rewritten on save, so the rest is checked on every
        // edit: a key that changed the thread list rebuilds the view (and its comment pane).
        let hinted = host.take_view_dirty_blocks();
        if (hinted.is_none() || host.comments_touched) && rest_fingerprint(host) != sync.rest_fp {
            return Ok(false);
        }
        // A table cell paragraph is named after the top-level blocks (`DocxHost::cell_path`): its
        // edit changed the table that holds it.
        let mut tops: BTreeSet<usize> = BTreeSet::new();
        for i in hinted
            .clone()
            .unwrap_or_else(|| (0..host.blocks.len()).collect())
        {
            let top = if i < host.blocks.len() {
                i
            } else {
                match host.cell_path(i) {
                    Some(path) => path.block,
                    None => return Ok(false),
                }
            };
            tops.insert(top);
        }
        let candidates: Vec<usize> = tops.into_iter().collect();
        let candidate_fps: Vec<(usize, u64)> = candidates
            .iter()
            .map(|&i| (i, block_fingerprint(&host.blocks[i])))
            .collect();
        #[cfg(debug_assertions)]
        if hinted.is_some() {
            // The hint is a claim about every other block and the rest of the host: check it.
            let named: BTreeSet<usize> = candidates.iter().copied().collect();
            for (i, block) in host.blocks.iter().enumerate() {
                assert!(
                    named.contains(&i) || block_fingerprint(block) == sync.block_fps[i],
                    "view refresh: block {i} changed but no edit named it"
                );
            }
            assert_eq!(
                rest_fingerprint(host),
                sync.rest_fp,
                "view refresh: state besides the blocks changed under a block hint"
            );
        }
        let dirty: Vec<usize> = candidate_fps
            .iter()
            .filter(|(i, fp)| sync.block_fps[*i] != *fp)
            .map(|(i, _)| *i)
            .collect();
        let mut differs = sync.differs_from_base.clone();
        for &(i, fp) in candidate_fps.iter().filter(|(i, _)| dirty.contains(i)) {
            if sync.base_fps.get(i) == Some(&fp) {
                differs.remove(&i);
            } else {
                differs.insert(i);
            }
        }
        if !sync.rewritten || !(!differs.is_empty() || sync.other_dirty) {
            return Ok(false);
        }
        let numbering_part_exists = model.numbering_catalog.is_some();
        let mut patches: Vec<(usize, Value)> = Vec::with_capacity(dirty.len());
        if !dirty.is_empty() {
            if sync.plain.is_none() {
                let Some(xml) = model.source_document_xml.as_deref() else {
                    return Ok(false);
                };
                let flags = plain_block_flags(xml, numbering_part_exists)?;
                if flags.len() != model.blocks.len() {
                    return Ok(false);
                }
                sync.plain = Some(flags);
            }
            if sync.source.is_none() {
                sync.source = SourceBlocks::from_host(host)?;
            }
            let (Some(plain), Some(source)) = (sync.plain.as_ref(), sync.source.as_ref()) else {
                return Ok(false);
            };
            for &i in &dirty {
                let old = &model.blocks[i];
                let new = &host.blocks[i];
                let is_table = |b: &Value| b.get("type").and_then(Value::as_str) == Some("table");
                if is_table(old) || is_table(new) {
                    // A table from the file, typed in or reshaped: re-parse it alone when it needs no
                    // style or list the package lacks and no cell depends on the rest of the document.
                    if !plain[i]
                        || !is_table(old)
                        || !is_table(new)
                        || table_has_context(old)
                        || !table_part_refs(new).is_subset(&table_part_refs(old))
                    {
                        return Ok(false);
                    }
                    let Some(view_id) = old.get("id").and_then(|v| v.as_str()) else {
                        return Ok(false);
                    };
                    match source.view_table(host, new, view_id, numbering_part_exists)? {
                        // Whether a table's rows and columns can be edited feeds a document warning.
                        Some(block)
                            if block.get("structureEditable") == old.get("structureEditable")
                                && marks_of(&block) == marks_of(old) =>
                        {
                            patches.push((i, block))
                        }
                        _ => return Ok(false),
                    }
                    continue;
                }
                // Some paragraph properties (style, list) can add definitions to `word/styles.xml` and
                // `word/numbering.xml` on save: only the runs and the paragraph's own look may differ.
                // Comments in the paragraph are fine when the edit kept the same ones (the source
                // check proves each lies wholly inside it).
                let context_free = match view_paragraph_comment_context(old) {
                    Some(ids) => ids == saved_comment_ids(host, new),
                    // An empty paragraph (the one Enter just made) says nothing itself.
                    None => {
                        block_comment_ids(new).is_empty()
                            && nothing_open_before(&model.blocks, plain, i)
                    }
                };
                if !plain[i]
                    || !context_free
                    || !same_but_look(old, new)
                    || !same_pictures(&picture_runs(old), &picture_runs(new))
                    || !links_of(new).iter().all(|l| links_of(old).contains(l))
                {
                    return Ok(false);
                }
                let Some(view_id) = old.get("id").and_then(|v| v.as_str()) else {
                    return Ok(false);
                };
                let pictures = picture_runs(old);
                match source.view_paragraph(host, new, view_id, numbering_part_exists, &pictures)? {
                    Some(block) if marks_of(&block) == marks_of(old) => patches.push((i, block)),
                    _ => return Ok(false),
                }
            }
        }
        // Everything is proven: commit.
        let fps: Vec<(usize, u64)> = candidate_fps
            .into_iter()
            .filter(|(i, _)| dirty.contains(i))
            .collect();
        match self.session.edit_paragraph_blocks(patches)? {
            Relayout::Incremental => self.reset_view_fields_keeping_paint(),
            Relayout::Full(_) => self.reset_unkept_view_fields(),
        }
        if let Some(sync) = self.view_sync.as_mut() {
            for (i, fp) in fps {
                sync.block_fps[i] = fp;
            }
            sync.differs_from_base = differs;
        }
        Ok(true)
    }

    /// [`Self::refresh_view_incremental`] for an edit that added or removed paragraphs (Enter, joining
    /// two, a paste of a few, undoing any of them): the blocks before and after the changed stretch
    /// are the ones the view shows, so only that stretch is parsed again and the rest moves.
    fn refresh_view_spliced(&mut self) -> Result<bool, String> {
        let (Some(edit), Some(sync)) = (self.edit.as_ref(), self.view_sync.as_mut()) else {
            return Ok(false);
        };
        let host = &edit.session.host;
        let model = &self.session.model;
        if self.session.body_truncated
            || sync.block_fps.len() != model.blocks.len()
            || !host.base_blocks_ready
            || !host.revision_ops.is_empty()
            || !sync.rewritten
            || rest_fingerprint(host) != sync.rest_fp
        {
            return Ok(false);
        }
        let fps: Vec<u64> = host.blocks.iter().map(block_fingerprint).collect();
        let was = &sync.block_fps;
        let same = |(a, b): &(&u64, &u64)| a == b;
        let mut at = fps.iter().zip(was).take_while(same).count();
        let tail = fps[at..]
            .iter()
            .rev()
            .zip(was[at..].iter().rev())
            .take_while(same)
            .count();
        let mut removed = was.len() - at - tail;
        let mut inserted = fps.len() - at - tail;
        let differs: BTreeSet<usize> = (0..fps.len())
            .filter(|&i| sync.base_fps.get(i) != Some(&fps[i]))
            .collect();
        if inserted > MAX_SPLICE || removed > MAX_SPLICE || differs.is_empty() && !sync.other_dirty
        {
            return Ok(false);
        }
        let numbering_part_exists = model.numbering_catalog.is_some();
        if sync.plain.is_none() {
            let Some(xml) = model.source_document_xml.as_deref() else {
                return Ok(false);
            };
            sync.plain = Some(plain_block_flags(xml, numbering_part_exists)?);
        }
        if sync.source.is_none() {
            sync.source = SourceBlocks::from_host(host)?;
        }
        let (Some(plain), Some(source)) = (sync.plain.as_mut(), sync.source.as_ref()) else {
            return Ok(false);
        };
        if plain.len() != model.blocks.len() {
            return Ok(false);
        }
        // Nothing outside may be open across the stretch (a comment range, a field). A paragraph with
        // text shows it; an unchanged one before the stretch is taken in when the stretch has none.
        let shows_context = |i: usize| {
            view_paragraph_comment_context(&model.blocks[i]).is_some_and(|c| c.is_empty())
        };
        let mut taken_in = 0;
        while removed == 0 || inserted == 0 || !(at..at + removed).any(shows_context) {
            if at == 0 || taken_in == MAX_CONTEXT_STEPS {
                return Ok(false);
            }
            at -= 1;
            removed += 1;
            inserted += 1;
            taken_in += 1;
        }
        let old = &model.blocks[at..at + removed];
        let new = &host.blocks[at..at + inserted];
        if !plain[at..at + removed].iter().all(|p| *p)
            || old
                .iter()
                .chain(new)
                .any(|b| !is_paragraph(b) || has_field_or_comment(b))
        {
            return Ok(false);
        }
        // A style or a list the package does not have yet would be added to it on save.
        let styles = model
            .paragraph_styles
            .as_ref()
            .and_then(|c| c.get("styles"));
        let known = |b: &Value| {
            let style = b.get("style");
            let numbering = b.get("numbering");
            (style.is_none()
                || old.iter().any(|o| o.get("style") == style)
                || style
                    .and_then(Value::as_str)
                    .is_some_and(|name| styles.is_some_and(|s| s.get(name).is_some())))
                && (numbering.is_none() || old.iter().any(|o| o.get("numbering") == numbering))
        };
        let shown: Vec<&Value> = old.iter().flat_map(picture_runs).collect();
        let pictures: Vec<&Value> = new.iter().flat_map(picture_runs).collect();
        if !new.iter().all(known)
            || !same_pictures(&shown, &pictures)
            || !new
                .iter()
                .flat_map(links_of)
                .all(|l| old.iter().any(|o| links_of(o).contains(&l)))
        {
            return Ok(false);
        }
        let mut blocks = Vec::with_capacity(inserted);
        let mut next_picture = 0;
        for (k, block) in new.iter().enumerate() {
            let id = format!("p{}", at + k);
            let own = next_picture..next_picture + picture_runs(block).len();
            next_picture = own.end;
            match source.view_paragraph(host, block, &id, numbering_part_exists, &shown[own])? {
                Some(view) => blocks.push(view),
                None => return Ok(false),
            }
        }
        let marks = |blocks: &[Value]| -> Vec<Value> { blocks.iter().flat_map(marks_of).collect() };
        if marks(old) != marks(&blocks) {
            return Ok(false);
        }
        // Everything is proven: commit.
        host.mark_view_clean();
        plain.splice(at..at + removed, std::iter::repeat_n(true, inserted));
        sync.block_fps = fps;
        sync.differs_from_base = differs;
        match self.session.splice_paragraph_blocks(at, removed, blocks)? {
            Relayout::Incremental => self.reset_view_fields_keeping_paint(),
            Relayout::Full(_) => self.reset_unkept_view_fields(),
        }
        Ok(true)
    }
}

fn is_paragraph(b: &Value) -> bool {
    b.get("type").and_then(Value::as_str) == Some("paragraph")
}

/// Whether some run of the paragraph sits in a field or a comment range.
fn has_field_or_comment(b: &Value) -> bool {
    b.get("runs").and_then(Value::as_array).is_some_and(|runs| {
        runs.iter().any(|r| {
            ["field", "fieldFlags", "commentIds"]
                .iter()
                .any(|k| r.get(k).is_some())
        })
    })
}

/// Whether no field and no comment range is open at the text-less paragraph `i`: a run of plain
/// paragraphs up to it opens none, and one of them has text that shows it.
fn nothing_open_before(blocks: &[Value], plain: &[bool], i: usize) -> bool {
    for j in (i.saturating_sub(MAX_CONTEXT_STEPS)..=i).rev() {
        if !plain[j] || !is_paragraph(&blocks[j]) || has_field_or_comment(&blocks[j]) {
            return false;
        }
        // Nothing is open at the start of the document either.
        if j == 0 || view_paragraph_is_context_free(&blocks[j]) {
            return true;
        }
    }
    false
}

/// Most paragraphs added or removed by one edit that are refreshed on their own.
const MAX_SPLICE: usize = 200;
/// Most unchanged paragraphs looked at before the edited ones for one with text.
const MAX_CONTEXT_STEPS: usize = 16;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::transport::StringTable;
    use nitro_xml_render::MeasureBatch;
    use serde_json::json;
    use std::path::{Path, PathBuf};

    /// The widths a host answers for the requests waiting in `measures`: fixed ones, so runs compare.
    fn answers(measures: &mut MeasureBatch, strings: &StringTable) -> Vec<f64> {
        let (_fonts, sizes, texts) = measures.take_requests();
        sizes
            .iter()
            .zip(&texts)
            .map(|(&size, &t)| match size {
                -1.0 => 18.0,
                -2.0 => 14.0,
                s => {
                    strings.resolve(t).map_or(0, |x| x.chars().count()) as f64 * f64::from(s) * 0.5
                }
            })
            .collect()
    }

    /// Lay the view out the way `process_frame` does, answering every probe with a deterministic
    /// width, until the whole document is laid out.
    pub(crate) fn settle(state: &mut DocxState) {
        settle_with(state, &mut MeasureBatch::new(), &mut StringTable::new());
    }

    fn settle_with(state: &mut DocxState, measures: &mut MeasureBatch, strings: &mut StringTable) {
        for _ in 0..200_000 {
            if state.session.layout_complete() {
                return;
            }
            state.session.tick_measure(measures, strings);
            if !measures.is_empty() {
                let widths = answers(measures, strings);
                measures.set_results(&widths).expect("widths");
            }
        }
        panic!("layout did not finish");
    }

    #[test]
    fn widths_that_arrive_after_the_next_letter_are_not_taken_for_its_word() {
        // Catches: #1045 "body text" typed fast painting "text" over the end of "body": the width asked for "bod" came
        // back after the "y", and was kept as the width of "body".
        let bytes = std::fs::read(root().join("demo/samples/notes.docx")).expect("notes.docx");
        let (mut state, mut full) = (open_edit(&bytes).unwrap(), open_edit(&bytes).unwrap());
        settle(&mut state);
        let (mut measures, mut strings) = (MeasureBatch::new(), StringTable::new());
        let mut late: Option<Vec<f64>> = None;
        for state in [&mut state, &mut full] {
            state.set_caret(2, 0);
        }
        for key in ["b", "o", "d", "y", " ", "t", "e", "x", "t", " "] {
            for state in [&mut state, &mut full] {
                assert_eq!(apply(state, &Op::Key(key)), Ok(true));
            }
            state.refresh_view_reporting(&bytes).unwrap();
            full.refresh_view_full(&bytes).unwrap();
            state.session.tick_measure(&mut measures, &mut strings);
            if let Some(widths) = late.take() {
                measures.set_results(&widths).expect("widths");
                // The frame of the reply, and that of the next key's message, before the new request leaves.
                state.session.tick_measure(&mut measures, &mut strings);
                state.session.tick_measure(&mut measures, &mut strings);
            }
            if !measures.is_empty() {
                late = Some(answers(&mut measures, &strings));
            }
        }
        if let Some(widths) = late.take() {
            measures.set_results(&widths).expect("widths");
        }
        settle_with(&mut state, &mut measures, &mut strings);
        settle(&mut full);
        assert_eq!(
            serde_json::to_value(&state.session.result.pages).unwrap(),
            serde_json::to_value(&full.session.result.pages).unwrap()
        );
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n.max(1) as u64) as usize
        }
    }

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn open_edit(bytes: &[u8]) -> Option<DocxState> {
        let mut state = DocxState::open(bytes).ok()?;
        state.flush_pending_body(bytes).ok()?;
        state.ensure_edit(bytes).ok()?;
        Some(state)
    }

    #[derive(Debug, Clone)]
    enum Op {
        Key(&'static str),
        Chrome(&'static str),
        Caret(usize, usize),
        Replace(&'static str, &'static str),
        /// A comment `add` on the first characters of top-level block `n`, or a `reply` / `resolve`
        /// on the first thread.
        Comment(&'static str, usize),
    }

    const LETTERS: &[&str] = &["a", "b", "e", "t", " ", "Q", "7", "é", "-"];
    const CHROME: &[&str] = &[
        "home.bold",
        "home.italic",
        "home.underline",
        "home.strikethrough",
        "home.caps",
        "home.indent",
        "home.outdent",
        "home.bullets",
        "home.numbering",
        "home.style-apply=Heading1",
        "home.style-apply=Normal",
        "home.align-center",
        "home.align-justify",
        "home.line-spacing=1.5",
        "home.paragraph=before:6;after:0;indent:36;first:-18",
        "home.shading=FFC000",
        "home.borders=all",
        "home.numbering=romanLcPeriod",
        "home.font-color=scheme:accent2",
        "home.highlight=00FF00",
        "home.change-case=toggle",
        "home.clear-format",
        r#"insert.link={"href":"https://example.com","text":"here"}"#,
        r#"insert.link={"remove":true}"#,
        "insert.text=May 4",
        "insert.page-break",
        "insert.break=nextPage",
        "insert.drop-cap=drop",
        "insert.drop-cap=margin",
        "insert.drop-cap=none",
        "home.marks",
        "insert.table=2x2",
        "insert.page-number=bottom:center",
        "review.track-on",
        "review.track-off",
        "edit.undo",
        "edit.redo",
        "tablelayout.row-below",
        "tablelayout.col-right",
        "tablelayout.delete-row",
        "tablelayout.merge",
        "tablelayout.split=2x2",
        "tablelayout.align=middle-right",
        "tablelayout.sort=desc",
        "tablelayout.to-text",
        "tabledesign.style=GridTable4-Accent2",
        "tabledesign.banded-rows",
        "tabledesign.shading=scheme:accent1",
        "tabledesign.borders=outside",
        "review.view-final",
        "review.view-all",
    ];

    fn random_op(rng: &mut Rng, paragraphs: usize) -> Op {
        match rng.below(100) {
            0..=44 => Op::Key(LETTERS[rng.below(LETTERS.len())]),
            45..=54 => Op::Key("Backspace"),
            55..=57 => Op::Key("Delete"),
            58..=61 => Op::Key("Enter"),
            62..=67 => Op::Key(if rng.below(2) == 0 {
                "ArrowLeft"
            } else {
                "ArrowRight"
            }),
            68..=79 => Op::Caret(rng.below(paragraphs.max(1)), rng.below(12)),
            80..=95 => Op::Chrome(CHROME[rng.below(CHROME.len())]),
            96..=97 => Op::Replace(
                ["the", "a", "e"][rng.below(3)],
                ["X", "", "yy"][rng.below(3)],
            ),
            _ => Op::Comment(
                ["add", "reply", "resolve"][rng.below(3)],
                rng.below(paragraphs.max(1)),
            ),
        }
    }

    /// Places a caret can go: the top-level blocks, then every table cell paragraph (addressed after
    /// them, as `DocxHost::cell_path` numbers them).
    fn caret_targets(host: &DocxHost) -> usize {
        let cells = (0..)
            .take_while(|k| host.cell_path(host.blocks.len() + k).is_some())
            .count();
        host.blocks.len() + cells
    }

    /// Apply `op`; true when the key or command changed the view (the handle refreshes then).
    fn apply(state: &mut DocxState, op: &Op) -> Result<bool, String> {
        match op {
            Op::Key(k) => state.type_key(k, false, false, false, false).map(|o| {
                o != crate::docx_edit::KeyOutcome::Moved
                    && o != crate::docx_edit::KeyOutcome::Ignored
            }),
            Op::Chrome(id) => state.dispatch_chrome(id).map(|_| true),
            Op::Caret(bi, off) => {
                // Top-level blocks, then every table cell paragraph (addressed after them).
                let n = state
                    .edit
                    .as_ref()
                    .map_or(0, |e| caret_targets(&e.session.host));
                if n > 0 {
                    state.set_caret(bi % n, *off);
                }
                Ok(false)
            }
            Op::Comment(kind, n) => {
                let host = &state.edit.as_ref().ok_or("no edit")?.session.host;
                let arg = match *kind {
                    "add" => {
                        let Some(block) = host.blocks.get(n % host.blocks.len().max(1)) else {
                            return Ok(false);
                        };
                        let (Some(id), Some("paragraph")) = (
                            block.get("id").and_then(Value::as_str),
                            block.get("type").and_then(Value::as_str),
                        ) else {
                            return Ok(false);
                        };
                        json!({ "op": "add", "author": "Ada", "text": "note",
                            "range": { "start": { "paragraph": id, "offset": 0 },
                                       "end": { "paragraph": id, "offset": 1 } } })
                    }
                    kind => {
                        let Some(id) = host
                            .comments
                            .as_deref()
                            .and_then(|c| c.first())
                            .and_then(|c| c.get("id"))
                            .and_then(Value::as_str)
                        else {
                            return Ok(false);
                        };
                        json!({ "op": kind, "author": "Ada", "id": id, "text": "ok" })
                    }
                };
                Ok(state.comment_op(&arg.to_string()).is_ok())
            }
            Op::Replace(find, with) => {
                let edit = state.edit.as_mut().ok_or("no edit")?;
                edit.dispatch_command("search.find", &json!({ "query": find }))
                    .map_err(|e| e.to_string())?;
                edit.dispatch_command("search.replaceAll", &json!({ "replacement": with }))
                    .map_err(|e| e.to_string())?;
                Ok(true)
            }
        }
    }

    /// Run `ops` on two sessions of `bytes`, one refreshing incrementally where it can and one
    /// always in full. Returns how many refreshes were incremental and how many ran.
    fn compare_script(
        name: &str,
        bytes: &[u8],
        seed: u64,
        ops: usize,
        layout_every: usize,
    ) -> (usize, usize) {
        let (Some(mut inc), Some(mut full)) = (open_edit(bytes), open_edit(bytes)) else {
            return (0, 0);
        };
        let mut rng = Rng(seed | 1);
        let (mut incremental, mut refreshes) = (0, 0);
        for step in 0..ops {
            let paragraphs = full
                .edit
                .as_ref()
                .map_or(1, |e| caret_targets(&e.session.host));
            let op = random_op(&mut rng, paragraphs);
            let (a, b) = (apply(&mut inc, &op), apply(&mut full, &op));
            assert_eq!(
                a.is_ok(),
                b.is_ok(),
                "{name} step {step} {op:?}: edit outcome diverged: {a:?} vs {b:?}"
            );
            if !matches!(a, Ok(true)) {
                continue;
            }
            refreshes += 1;
            let r_inc = inc.refresh_view_reporting(bytes);
            let took = r_inc == Ok(true);
            if took {
                incremental += 1;
            }
            let r_inc = r_inc.map(|_| ());
            let r_full = full.refresh_view_full(bytes);
            assert_eq!(
                r_inc, r_full,
                "{name} step {step} {op:?}: refresh outcome diverged"
            );
            if layout_every > 0 && step % layout_every == layout_every - 1 {
                settle(&mut inc);
                settle(&mut full);
            }
            let (mut di, mut df) = (inc.view_dump(), full.view_dump());
            // The incremental refresh keeps the pages already laid out and painted while it re-lays
            // out what changed; the full one starts over. They agree once both have settled.
            let settled =
                di["session"]["layoutComplete"] == true && df["session"]["layoutComplete"] == true;
            for dump in [&mut di, &mut df] {
                if let Some(state) = dump["state"].as_object_mut() {
                    state.remove("painted");
                }
                if let Some(session) = dump["session"].as_object_mut() {
                    if !settled {
                        for key in [
                            "layoutReady",
                            "layoutComplete",
                            "pages",
                            "approximations",
                            "warnings",
                        ] {
                            session.remove(key);
                        }
                    }
                }
            }
            if di != df {
                let diff = ["model", "session", "state"]
                    .iter()
                    .flat_map(|part| {
                        let (di, df) = (&di, &df);
                        di[part].as_object().into_iter().flat_map(move |o| {
                            o.iter()
                                .filter(|(k, v)| df[part][k.as_str()] != **v)
                                .map(|(k, _)| format!("{part}.{k}"))
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect::<Vec<_>>();
                if let Some(first) = diff.first() {
                    let (part, key) = first.split_once('.').unwrap_or(("", first));
                    eprintln!(
                        "incremental: {}\nfull:        {}",
                        di[part][key], df[part][key]
                    );
                }
                panic!("{name} step {step} {op:?} (incremental={took}): views differ in {diff:?}");
            }
        }
        (incremental, refreshes)
    }

    #[test]
    fn typing_in_a_commented_paragraph_refreshes_incrementally() {
        // Catches: every key in a paragraph that holds a comment rebuilding the whole view (0.45 s a
        // key on a 300-page contract), or the quick path dropping or moving the comment's range.
        let bytes =
            std::fs::read(root().join("fixtures/product-test/docx/services_agreement.docx"))
                .expect("fixture");
        let (Some(mut inc), Some(mut full)) = (open_edit(&bytes), open_edit(&bytes)) else {
            panic!("open");
        };
        let commented = inc
            .edit
            .as_ref()
            .unwrap()
            .session
            .host
            .blocks
            .iter()
            .position(|b| {
                b["runs"]
                    .as_array()
                    .is_some_and(|r| r.iter().any(|x| x.get("commentIds").is_some()))
            });
        let bi = commented.expect("the agreement has a commented paragraph");
        // The first key rebuilds in full (the view is not yet one the host rewrote); the rest must not.
        let mut quick = 0;
        for (k, op) in [
            Op::Caret(bi, 40),
            Op::Key("x"),
            Op::Key("y"),
            Op::Key("Backspace"),
            Op::Key("z"),
        ]
        .iter()
        .enumerate()
        {
            let (a, b) = (apply(&mut inc, op), apply(&mut full, op));
            assert_eq!(a, b);
            if a != Ok(true) {
                continue;
            }
            if inc.refresh_view_reporting(&bytes) == Ok(true) {
                quick += 1;
            }
            full.refresh_view_full(&bytes).expect("full");
            assert_eq!(
                inc.view_dump()["model"],
                full.view_dump()["model"],
                "step {k} {op:?}"
            );
        }
        assert!(quick >= 3, "only {quick} of 4 keys refreshed incrementally");
        let ids = |s: &DocxState| {
            nitro_xml_docx::view_refresh::block_comment_ids(&s.session.model.blocks[bi])
        };
        assert!(
            !ids(&inc).is_empty(),
            "the comment still covers the paragraph"
        );
    }

    #[test]
    fn typing_after_adding_a_comment_refreshes_incrementally() {
        // Catches: once a comment was added, every key anywhere in the document rebuilding the whole
        // view (40 ms a key on 3 pages, far more on long contracts), or the quick path missing a
        // key's change to the comment threads.
        let bytes =
            std::fs::read(root().join("fixtures/product-test/docx/services_agreement.docx"))
                .expect("fixture");
        let (Some(mut inc), Some(mut full)) = (open_edit(&bytes), open_edit(&bytes)) else {
            panic!("open");
        };
        let host = &inc.edit.as_ref().unwrap().session.host;
        let n = host.blocks.len();
        let para = (0..n)
            .find(|&i| {
                host.blocks[i].get("type").and_then(Value::as_str) == Some("paragraph")
                    && block_comment_ids(&host.blocks[i]).is_empty()
            })
            .expect("a plain paragraph");
        let cell = n + 1;
        let mut quick = 0;
        for (k, op) in [
            Op::Comment("add", para),
            Op::Comment("reply", 0),
            Op::Caret(para + 1, 2),
            Op::Key("x"),
            Op::Key("Backspace"),
            Op::Caret(cell, 0),
            Op::Key("y"),
            Op::Key("z"),
        ]
        .iter()
        .enumerate()
        {
            let (a, b) = (apply(&mut inc, op), apply(&mut full, op));
            assert_eq!(a, b);
            if a != Ok(true) {
                continue;
            }
            if inc.refresh_view_reporting(&bytes) == Ok(true) {
                quick += 1;
            }
            full.refresh_view_full(&bytes).expect("full");
            assert_eq!(
                inc.view_dump()["model"],
                full.view_dump()["model"],
                "step {k} {op:?}"
            );
        }
        assert_eq!(
            quick, 4,
            "every key after the comment refreshes incrementally"
        );
    }

    #[test]
    fn typing_in_a_table_cell_refreshes_incrementally() {
        // Catches: every key in a table cell rebuilding the whole view (0.48 s a key on a 300-page
        // contract), or the quick path re-parsing the table differently from the saved file.
        let bytes =
            std::fs::read(root().join("fixtures/product-test/docx/services_agreement.docx"))
                .expect("fixture");
        let (Some(mut inc), Some(mut full)) = (open_edit(&bytes), open_edit(&bytes)) else {
            panic!("open");
        };
        let n = inc.edit.as_ref().unwrap().session.host.blocks.len();
        // The second cell paragraph of the first table (a defined term's meaning).
        let cell = n + 1;
        assert!(inc
            .edit
            .as_ref()
            .unwrap()
            .session
            .host
            .cell_path(cell)
            .is_some());
        let mut quick = 0;
        for (k, op) in [
            Op::Caret(cell, 4),
            Op::Key("x"),
            Op::Key("y"),
            Op::Key("Backspace"),
            Op::Key("z"),
        ]
        .iter()
        .enumerate()
        {
            let (a, b) = (apply(&mut inc, op), apply(&mut full, op));
            assert_eq!(a, b);
            if a != Ok(true) {
                continue;
            }
            if inc.refresh_view_reporting(&bytes) == Ok(true) {
                quick += 1;
            }
            full.refresh_view_full(&bytes).expect("full");
            assert_eq!(
                inc.view_dump()["model"],
                full.view_dump()["model"],
                "step {k} {op:?}"
            );
        }
        assert!(quick >= 3, "only {quick} of 4 keys refreshed incrementally");
    }

    /// Runs `ops` on two sessions of `bytes`, checks each refresh against a full one (pages included), and
    /// returns how many of the refreshes were incremental.
    fn quick_refreshes(bytes: &[u8], ops: &[Op]) -> Vec<bool> {
        let (Some(mut inc), Some(mut full)) = (open_edit(bytes), open_edit(bytes)) else {
            panic!("open");
        };
        inc.session.retain_layout_input();
        settle(&mut inc);
        let mut quick = Vec::new();
        for (k, op) in ops.iter().enumerate() {
            let (a, b) = (apply(&mut inc, op), apply(&mut full, op));
            assert_eq!(a, b, "step {k} {op:?}");
            if a != Ok(true) {
                continue;
            }
            quick.push(inc.refresh_view_reporting(bytes) == Ok(true));
            full.refresh_view_full(bytes).expect("full");
            settle(&mut inc);
            settle(&mut full);
            let (di, df) = (inc.view_dump(), full.view_dump());
            for part in ["blocks", "sections", "warnings", "paragraphStyles"] {
                assert_eq!(
                    di["model"][part], df["model"][part],
                    "step {k} {op:?}: {part}"
                );
            }
            assert_eq!(
                di["session"]["pages"], df["session"]["pages"],
                "step {k} {op:?}: pages"
            );
        }
        quick
    }

    #[test]
    fn enter_and_joining_paragraphs_refresh_incrementally() {
        // Catches: Enter, Backspace at the start of a paragraph and undoing either rebuilding the whole
        // view (0.45 s on a 300-page contract, and every page painted again), or the quick path leaving
        // the later paragraphs, list numbers or pages where they were before the edit.
        let bytes =
            std::fs::read(root().join("fixtures/product-test/docx/services_agreement.docx"))
                .expect("fixture");
        let state = open_edit(&bytes).expect("open");
        let blocks = &state.edit.as_ref().unwrap().session.host.blocks;
        let text_len = |b: &Value| {
            b["runs"].as_array().map_or(0, |r| {
                r.iter()
                    .map(|x| x["text"].as_str().map_or(0, str::len))
                    .sum::<usize>()
            })
        };
        let plain = blocks
            .iter()
            .position(|b| {
                b["type"] == "paragraph"
                    && b.get("numbering").is_none()
                    && text_len(b) > 60
                    && block_comment_ids(b).is_empty()
            })
            .expect("a clause");
        let item = blocks
            .iter()
            .position(|b| b["style"].as_str() == Some("ListNumber") && text_len(b) > 10)
            .expect("a list item");
        let quick = quick_refreshes(
            &bytes,
            &[
                Op::Caret(plain, 5),
                Op::Key("x"),
                Op::Key("Enter"),
                Op::Key("y"),
                Op::Key("Backspace"),
                Op::Key("Backspace"),
                Op::Caret(plain, 9999),
                Op::Key("Enter"),
                Op::Key("Enter"),
                Op::Key("z"),
                Op::Caret(item, 4),
                Op::Key("Enter"),
                Op::Key("a"),
                Op::Chrome("edit.undo"),
                Op::Chrome("edit.undo"),
                Op::Chrome("edit.redo"),
            ],
        );
        // The first key rebuilds in full: the view is not yet one the host rewrote.
        assert!(quick[1..].iter().all(|q| *q), "{quick:?}");
    }

    #[test]
    fn a_paragraphs_own_look_refreshes_incrementally() {
        // Catches: Center, an indent, line spacing or shading rebuilding the whole view (0.45 s a click on a 300-page
        // contract), or the quick path leaving the lines or the pages after it where they were.
        let bytes =
            std::fs::read(root().join("fixtures/product-test/docx/services_agreement.docx"))
                .expect("fixture");
        let state = open_edit(&bytes).expect("open");
        let blocks = &state.edit.as_ref().unwrap().session.host.blocks;
        let plain = blocks
            .iter()
            .position(|b| {
                b["type"] == "paragraph"
                    && b.get("numbering").is_none()
                    && b["runs"][0]["text"].as_str().is_some_and(|t| t.len() > 60)
                    && block_comment_ids(b).is_empty()
            })
            .expect("a clause");
        let quick = quick_refreshes(
            &bytes,
            &[
                Op::Caret(plain, 5),
                Op::Key("x"),
                Op::Chrome("home.align-center"),
                Op::Chrome("home.line-spacing=2"),
                Op::Chrome("home.paragraph=before:24;after:36;indent:72;right:36;first:-18"),
                Op::Chrome("home.shading=scheme:accent1:40000:60000"),
                Op::Chrome("home.outdent"),
                Op::Chrome("edit.undo"),
                Op::Chrome("home.align-justify"),
            ],
        );
        assert!(quick[1..].iter().all(|q| *q), "{quick:?}");
    }

    #[test]
    fn typing_beside_a_bookmark_or_a_link_refreshes_incrementally() {
        // Catches: every key in a paragraph with a bookmark, a link or a footnote mark rebuilding the
        // whole view. Word leaves a bookmark (`_GoBack`) where the last edit was, so the first place
        // most people type was the slow one: 4.5 s a key on a 12 MB contract.
        let mut seen = [0usize; 3];
        for rel in [
            "fixtures/real/docx/poi-Bug54849.docx",
            "fixtures/real/docx/poi-form_footnotes.docx",
            "fixtures/product-test/docx/services_agreement.docx",
        ] {
            let bytes = std::fs::read(root().join(rel)).expect(rel);
            let state = open_edit(&bytes).expect("open");
            let blocks = &state.edit.as_ref().unwrap().session.host.blocks;
            for (at, b) in blocks.iter().enumerate() {
                let runs = b["runs"].as_array().map_or(&[][..], Vec::as_slice);
                let has = |k: &str| runs.iter().any(|r| r.get(k).is_some());
                let kind = if has("field") || has("commentIds") {
                    continue;
                } else if b.get("bookmarks").is_some() {
                    0
                } else if has("link") {
                    1
                } else if has("noteReference") {
                    2
                } else {
                    continue;
                };
                if seen[kind] > 0 {
                    continue;
                }
                let ops = [Op::Caret(at, 1), Op::Key("x"), Op::Key("y"), Op::Key("z")];
                let quick = quick_refreshes(&bytes, &ops);
                if quick.len() == 3 && quick[1..].iter().all(|q| *q) {
                    seen[kind] += 1;
                }
            }
        }
        assert!(
            seen.iter().all(|n| *n > 0),
            "bookmark, link, note: {seen:?}"
        );
    }

    #[test]
    fn tracked_text_saves_with_the_look_of_the_text_it_follows() {
        // Catches: text typed with Track Changes on at the end of a clause with a bold lead-in saved
        // bold (#1461), and a deletion in the middle handing later runs their neighbour's look.
        let bytes =
            std::fs::read(root().join("fixtures/product-test/docx/services_agreement.docx"))
                .expect("fixture");
        let mut state = open_edit(&bytes).expect("open");
        let bold = |r: &Value| r.get("bold").and_then(Value::as_bool) == Some(true);
        let at = state
            .edit
            .as_ref()
            .unwrap()
            .session
            .host
            .blocks
            .iter()
            .position(|b| {
                b["runs"]
                    .as_array()
                    .is_some_and(|r| r.len() >= 2 && bold(&r[0]) && !bold(r.last().unwrap()))
            })
            .expect("a clause with a bold lead-in");
        for op in [
            Op::Chrome("review.track-on"),
            Op::Caret(at, 9999),
            Op::Key("c"),
            Op::Key("a"),
            Op::Key("p"),
            Op::Caret(at, 2),
            Op::Key("Delete"),
        ] {
            apply(&mut state, &op).expect("edit");
        }
        let looks = |b: &Value| -> Vec<(String, bool)> {
            b["runs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| (r["text"].as_str().unwrap_or("").to_owned(), bold(r)))
                .collect()
        };
        let saved = state.save_bytes(&bytes).expect("save");
        let again = open_edit(&saved).expect("reopen");
        let host = |s: &DocxState| looks(&s.edit.as_ref().unwrap().session.host.blocks[at]);
        assert_eq!(host(&state), host(&again));
        assert!(host(&again).len() > 4, "{:?}", host(&again));
    }

    #[test]
    fn typing_beside_a_picture_refreshes_incrementally() {
        // Catches: every key in a paragraph that holds a picture rebuilding the whole view (37 ms a key
        // on two pages, far more on long documents), or the quick path losing or moving the picture.
        let bytes = std::fs::read(root().join("fixtures/product-test/docx/board_memo.docx"))
            .expect("fixture");
        let state = open_edit(&bytes).expect("open");
        let blocks = &state.edit.as_ref().unwrap().session.host.blocks;
        let at = blocks
            .iter()
            .position(|b| !picture_runs(b).is_empty())
            .expect("a picture");
        let quick = quick_refreshes(
            &bytes,
            &[
                Op::Caret(at, 9999),
                Op::Key("x"),
                Op::Key("y"),
                Op::Key("Backspace"),
                Op::Key("Enter"),
                Op::Key("z"),
            ],
        );
        assert!(quick[1..].iter().all(|q| *q), "{quick:?}");
    }

    #[test]
    fn typing_in_a_paragraph_commented_in_this_session_refreshes_incrementally() {
        // Catches: every key in the paragraph someone just commented on rebuilding the whole view
        // (0.4 s a key on a 300-page contract), or the quick path giving the comment another id or place
        // than the saved file does.
        let bytes =
            std::fs::read(root().join("fixtures/product-test/docx/services_agreement.docx"))
                .expect("fixture");
        let quick = quick_refreshes(
            &bytes,
            &[
                Op::Comment("add", 3),
                Op::Caret(3, 1),
                Op::Key("x"),
                Op::Key("y"),
                Op::Key("Backspace"),
                Op::Caret(3, 20),
                Op::Key("z"),
                Op::Comment("reply", 0),
                Op::Key("w"),
            ],
        );
        // Adding a comment and replying rebuild in full once each.
        assert_eq!(quick.iter().filter(|q| !**q).count(), 2, "{quick:?}");
    }

    #[test]
    fn incremental_refresh_matches_full_refresh_after_random_edits() {
        // Catches: an incremental view refresh that differs from the save-and-reopen one (stale or
        // wrongly re-parsed paragraph, warnings, layout state), whatever the edit script.
        let corpus = [
            "fixtures/generated/docx/pages_10.docx",
            "fixtures/generated/docx/review_kinds.docx",
            "demo/samples/paged.docx",
            "demo/samples/sample.docx",
            "fixtures/real/docx/python-docx-tbl-cell-access.docx",
            "fixtures/product-test/docx/services_agreement.docx",
            "fixtures/product-test/docx/board_memo.docx",
        ];
        let mut incremental = 0;
        for (n, rel) in corpus.iter().enumerate() {
            let bytes = std::fs::read(root().join(rel)).expect(rel);
            let (i, _) = compare_script(rel, &bytes, 0x9E37_79B9 + n as u64 * 7919, 60, 5);
            incremental += i;
        }
        assert!(
            incremental > 20,
            "only {incremental} refreshes were incremental: the gate is too tight"
        );
    }

    /// The whole docx corpus, longer scripts: `NITRO_DOCX_REFRESH_SWEEP=<ops> cargo test -p
    /// nitro-xml-wasm docx_refresh_sweep -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn docx_refresh_sweep() {
        let ops: usize = std::env::var("NITRO_DOCX_REFRESH_SWEEP")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(80);
        let mut files = Vec::new();
        for dir in ["fixtures", "demo/samples"] {
            let mut stack = vec![root().join(dir)];
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d).expect("dir").flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if p
                        .extension()
                        .is_some_and(|x| x == "docx" || x == "docm" || x == "dotx")
                        && !p.to_string_lossy().contains("repeated-paragraphs")
                        && std::fs::metadata(&p).is_ok_and(|m| m.len() < 900_000)
                    {
                        files.push(p);
                    }
                }
            }
        }
        files.sort();
        // One file, or a few: NITRO_DOCX_REFRESH_ONLY=<part of the path>.
        let only = std::env::var("NITRO_DOCX_REFRESH_ONLY").unwrap_or_default();
        let (mut inc, mut all) = (0, 0);
        for (n, p) in files.iter().enumerate() {
            if !p.to_string_lossy().contains(&only) {
                continue;
            }
            let bytes = std::fs::read(p).expect("read");
            let (i, a) = compare_script(
                &p.display().to_string(),
                &bytes,
                0xC0FFEE + n as u64 * 104_729,
                ops,
                20,
            );
            println!(
                "{:>4}/{:<4} {:<70} refreshes {a:>3} incremental {i:>3}",
                n + 1,
                files.len(),
                p.strip_prefix(root()).unwrap_or(p).display()
            );
            inc += i;
            all += a;
        }
        println!("total refreshes {all}, incremental {inc}");
    }
}
