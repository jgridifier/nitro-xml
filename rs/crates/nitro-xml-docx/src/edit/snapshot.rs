// SPDX-License-Identifier: MIT
//! Undo snapshots of the docx host that share what an edit did not change.
//!
//! A step used to record two serialised copies of the whole document (about 5 MB a command for a
//! 300-page book, ~80 ms each). A snapshot here is a list of `Arc`ed top-level blocks plus `Arc`ed
//! small state, so the next snapshot reuses every block the step left alone and a step costs what
//! it changed. Typing and deleting inside one paragraph say which block they touch
//! ([`DocxHost::hint_local_edit`]) and only that block is looked at again; any other command is
//! compared block by block against the last snapshot, which is always correct and still shares.
//!
//! Debug builds re-check every snapshot against the live host, so a command that changes a block
//! its hint does not name fails the test suites instead of corrupting undo.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::Value;

use super::host::DocxHost;

/// Everything undo restores, structurally shared with the snapshots taken around it.
#[derive(Debug)]
pub struct DocxSnapshot {
    pub(crate) format: String,
    pub(crate) blocks: Vec<Arc<Value>>,
    /// `None` while the host had not materialised its open-time baseline (the blocks are the baseline).
    pub(crate) base_blocks: Option<Arc<Vec<Value>>>,
    pub(crate) source_document_xml: Arc<str>,
    pub(crate) numbering_catalog: Option<Arc<Value>>,
    pub(crate) paragraph_styles: Option<Arc<Value>>,
    pub(crate) character_styles: Option<Arc<Value>>,
    pub(crate) sections: Option<Arc<Value>>,
    pub(crate) base_sections: Option<Arc<Value>>,
    pub(crate) page: Option<Arc<Value>>,
    pub(crate) base_page: Option<Arc<Value>>,
    pub(crate) even_and_odd_headers: bool,
    pub(crate) comments: Option<Arc<Vec<Value>>>,
    pub(crate) comments_touched: bool,
    pub(crate) touched: BTreeSet<usize>,
    pub(crate) revision_ops: Vec<(String, bool)>,
    pub(crate) package_ops: Arc<Vec<Value>>,
}

/// The tracker behind a lock, so the host stays `Sync` (the Python binding shares it) while
/// `capture(&self)` can still record what it took.
#[derive(Debug, Default)]
pub(crate) struct SnapshotCell(std::sync::Mutex<SnapshotTracker>);

impl Clone for SnapshotCell {
    fn clone(&self) -> Self {
        Self(std::sync::Mutex::new(self.lock().clone()))
    }
}

impl SnapshotCell {
    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, SnapshotTracker> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn get_mut(&mut self) -> &mut SnapshotTracker {
        self.0
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// What the host last matched, so the next snapshot only looks at what may have changed.
#[derive(Debug, Clone)]
pub(crate) struct SnapshotTracker {
    last: Option<Arc<DocxSnapshot>>,
    /// A step is open: its `before` snapshot was taken and its `after` has not been.
    in_step: bool,
    /// Top-level blocks a hinted step may have changed since a view last took the list.
    view_dirty: BTreeSet<usize>,
    /// Something a hint does not describe may have changed since then: every block is a candidate.
    view_unknown: bool,
}

impl Default for SnapshotTracker {
    fn default() -> Self {
        Self {
            last: None,
            in_step: false,
            view_dirty: BTreeSet::new(),
            view_unknown: true,
        }
    }
}

/// The `Arc` in `previous` when it holds `current`, otherwise a new one.
fn share<T: PartialEq + Clone>(previous: Option<&Arc<T>>, current: &T) -> Arc<T> {
    match previous {
        Some(p) if **p == *current => Arc::clone(p),
        _ => Arc::new(current.clone()),
    }
}

fn share_opt<T: PartialEq + Clone>(
    previous: Option<&Option<Arc<T>>>,
    current: &Option<T>,
) -> Option<Arc<T>> {
    current
        .as_ref()
        .map(|c| share(previous.and_then(|p| p.as_ref()), c))
}

impl SnapshotTracker {
    /// A snapshot of `host`. With `local` (the one top-level block the coming step may change) and a
    /// previous snapshot with the same block count, only that block is read again.
    pub(crate) fn capture(&mut self, host: &DocxHost, local: Option<usize>) -> Arc<DocxSnapshot> {
        let prev = self.last.as_deref();
        let same_shape = prev.is_some_and(|p| p.blocks.len() == host.blocks.len());
        let blocks: Vec<Arc<Value>> = match (prev, local) {
            (Some(p), Some(block)) if same_shape && block < host.blocks.len() => {
                let mut blocks = p.blocks.clone();
                if *blocks[block] != host.blocks[block] {
                    blocks[block] = Arc::new(host.blocks[block].clone());
                }
                blocks
            }
            (Some(p), _) if same_shape => p
                .blocks
                .iter()
                .zip(&host.blocks)
                .map(|(old, now)| {
                    if **old == *now {
                        Arc::clone(old)
                    } else {
                        Arc::new(now.clone())
                    }
                })
                .collect(),
            _ => host.blocks.iter().map(|b| Arc::new(b.clone())).collect(),
        };
        let trusted = local.is_some() && same_shape;
        match local {
            Some(block) if trusted => {
                self.view_dirty.insert(block);
            }
            _ => self.view_unknown = true,
        }
        let base_blocks = if host.base_blocks_ready {
            Some(Arc::clone(&host.base_blocks))
        } else {
            None
        };
        let source_document_xml = match prev {
            Some(p) if trusted || *p.source_document_xml == *host.source_document_xml => {
                Arc::clone(&p.source_document_xml)
            }
            _ => Arc::clone(&host.source_document_xml),
        };
        let snap = Arc::new(DocxSnapshot {
            format: host.format.clone(),
            blocks,
            base_blocks,
            source_document_xml,
            numbering_catalog: share_opt(
                prev.map(|p| &p.numbering_catalog),
                &host.numbering_catalog,
            ),
            paragraph_styles: share_opt(prev.map(|p| &p.paragraph_styles), &host.paragraph_styles),
            character_styles: share_opt(prev.map(|p| &p.character_styles), &host.character_styles),
            sections: share_opt(prev.map(|p| &p.sections), &host.sections),
            base_sections: share_opt(prev.map(|p| &p.base_sections), &host.base_sections),
            page: share_opt(prev.map(|p| &p.page), &host.page),
            base_page: share_opt(prev.map(|p| &p.base_page), &host.base_page),
            even_and_odd_headers: host.even_and_odd_headers,
            comments: share_opt(prev.map(|p| &p.comments), &host.comments),
            comments_touched: host.comments_touched,
            touched: host.touched.clone(),
            revision_ops: host.revision_ops.clone(),
            package_ops: share(prev.map(|p| &p.package_ops), &host.package_ops),
        });
        #[cfg(debug_assertions)]
        verify(&snap, host);
        self.last = Some(Arc::clone(&snap));
        // Captures come in before/after pairs around a step; a restore while one is open is a rollback.
        self.in_step = !self.in_step;
        snap
    }

    /// The host now equals `snap` (after a restore).
    pub(crate) fn matched(&mut self, snap: &Arc<DocxSnapshot>) {
        self.last = Some(Arc::clone(snap));
        self.view_unknown = true;
    }

    /// The blocks changed since the last call, or `None` when any state may have changed. Either
    /// way the tracker is clean afterwards.
    pub(crate) fn take_view_dirty(&mut self) -> Option<Vec<usize>> {
        let unknown = std::mem::take(&mut self.view_unknown);
        let dirty = std::mem::take(&mut self.view_dirty);
        (!unknown).then(|| dirty.into_iter().collect())
    }

    pub(crate) fn last(&self) -> Option<&Arc<DocxSnapshot>> {
        self.last.as_ref()
    }
}

/// Panics when `snap` is not what `host` holds: a hinted command changed a block it did not name.
#[cfg(debug_assertions)]
fn verify(snap: &DocxSnapshot, host: &DocxHost) {
    assert_eq!(
        snap.blocks.len(),
        host.blocks.len(),
        "undo snapshot: block count"
    );
    for (i, (a, b)) in snap.blocks.iter().zip(&host.blocks).enumerate() {
        assert!(**a == *b, "undo snapshot reused a stale block {i}: a command changed a block its hint did not name");
    }
    assert!(
        *snap.source_document_xml == *host.source_document_xml,
        "undo snapshot: source document changed under a local-edit hint"
    );
    if host.base_blocks_ready {
        // A snapshot taken before the baseline was materialised stands for "the baseline is the blocks".
        let same = match snap.base_blocks.as_deref() {
            Some(base) => *base == *host.base_blocks,
            None => {
                snap.blocks.len() == host.base_blocks.len()
                    && snap
                        .blocks
                        .iter()
                        .zip(host.base_blocks.iter())
                        .all(|(a, b)| **a == *b)
            }
        };
        assert!(same, "undo snapshot: baseline blocks differ");
    }
}

impl DocxHost {
    /// What a view built from this host must look at again: the top-level blocks edited since the last
    /// call when every edit since named its block (typing, deleting), `None` when any other state may
    /// have changed. The first call after the host is built, and the first after a restore, say `None`.
    pub fn take_view_dirty_blocks(&self) -> Option<Vec<usize>> {
        self.snapshots.lock().take_view_dirty()
    }

    /// State outside the blocks changed with no edit step (a document setting): the next view
    /// refresh must check everything.
    pub fn mark_view_unknown(&self) {
        self.snapshots.lock().view_unknown = true;
    }

    /// A view was just rebuilt from the whole host: nothing is dirty.
    pub fn mark_view_clean(&self) {
        let mut tracker = self.snapshots.lock();
        tracker.take_view_dirty();
    }

    /// Restore the state `snap` holds. `snap` and the last snapshot share the blocks a step did not
    /// change, so an undo or redo copies only the blocks they do not share. A rollback (a restore
    /// inside an open step) can find the host half changed: with a local-edit hint only the named
    /// block can differ, without one every block is compared.
    pub(crate) fn restore_snapshot(&mut self, snap: &Arc<DocxSnapshot>) {
        let local = self.local_edit;
        let tracker = self.snapshots.get_mut();
        let rollback = std::mem::take(&mut tracker.in_step);
        let last = tracker.last().cloned();
        let aligned = last.as_ref().filter(|l| {
            l.blocks.len() == self.blocks.len() && snap.blocks.len() == self.blocks.len()
        });
        match aligned {
            Some(last) if !rollback || local.is_some() => {
                for (i, wanted) in snap.blocks.iter().enumerate() {
                    let named = rollback && local == Some(i);
                    if named || !Arc::ptr_eq(wanted, &last.blocks[i]) {
                        self.blocks[i] = (**wanted).clone();
                    }
                }
            }
            Some(_) => {
                for (i, wanted) in snap.blocks.iter().enumerate() {
                    if self.blocks[i] != **wanted {
                        self.blocks[i] = (**wanted).clone();
                    }
                }
            }
            None => self.blocks = snap.blocks.iter().map(|b| (**b).clone()).collect(),
        }
        self.format = snap.format.clone();
        match &snap.base_blocks {
            Some(base) => self.base_blocks = Arc::clone(base),
            None => self.base_blocks = Arc::new(self.blocks.clone()),
        }
        self.base_blocks_ready = true;
        self.source_document_xml = Arc::clone(&snap.source_document_xml);
        self.numbering_catalog = snap.numbering_catalog.as_deref().cloned();
        self.paragraph_styles = snap.paragraph_styles.as_deref().cloned();
        self.character_styles = snap.character_styles.as_deref().cloned();
        self.sections = snap.sections.as_deref().cloned();
        self.base_sections = snap.base_sections.as_deref().cloned();
        self.page = snap.page.as_deref().cloned();
        self.base_page = snap.base_page.as_deref().cloned();
        self.even_and_odd_headers = snap.even_and_odd_headers;
        self.comments = snap.comments.as_deref().cloned();
        self.comments_touched = snap.comments_touched;
        self.revision_ops = snap.revision_ops.clone();
        self.package_ops = (*snap.package_ops).clone();
        self.touched = snap.touched.clone();
        self.snapshots.get_mut().matched(snap);
        #[cfg(debug_assertions)]
        verify(snap, self);
    }
}
