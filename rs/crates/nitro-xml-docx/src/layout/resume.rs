// SPDX-License-Identifier: MIT
//! What a layout pass remembers so a later pass can restart in the middle and stop early.
//!
//! A flow places one block per step. Its state between two steps is the cursor's scalars
//! ([`CursorState`]) plus the open page. A pass records that state at the two kinds of step that
//! start a page, so an edit to one paragraph restarts at the page-starting step before it
//! ([`StepRecord::before`] plus the old page) instead of at page 1, and the pass stops at the first
//! page-starting step after the edit whose state is identical to the recorded one: from there on
//! the old layout is what the new flow would produce.
//!
//! Records are keyed by [`StepKey`].

use std::collections::BTreeMap;

use super::page_cursor::CursorState;

/// `(section index, block index within the section, phase)` of a step: phase 0 is the start of the
/// section's flow (block index 0), phase 1 a block's step. A section's start sorts before its first block.
pub type StepKey = (usize, usize, u8);

pub(crate) const SECTION_START: u8 = 0;
pub(crate) const BLOCK_STEP: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StepKind {
    /// The flow of a new section began (key block index 0); `pages_*` bracket the page it opened.
    SectionStart,
    /// The step placed its block across a page break; `pages_*` bracket the pages it opened.
    PageGrowth,
}

#[derive(Clone, Debug)]
pub(crate) struct StepRecord {
    pub(crate) kind: StepKind,
    /// Pages before the step; the open page, when the step began, was `pages_before - 1`.
    pub(crate) pages_before: usize,
    /// The cursor before the step (page-growth steps only).
    pub(crate) before: Option<CursorState>,
    /// Pages after the step; the open page after it is `pages_after - 1`.
    pub(crate) pages_after: usize,
    /// Fingerprint of the cursor and the open page after the step.
    pub(crate) after_sig: u64,
}

/// The step records of one complete layout.
#[derive(Clone, Debug, Default)]
pub struct StepTable {
    map: BTreeMap<StepKey, StepRecord>,
}

impl StepTable {
    pub(crate) fn insert(&mut self, key: StepKey, record: StepRecord) {
        self.map.insert(key, record);
    }

    pub(crate) fn get(&self, key: &StepKey) -> Option<&StepRecord> {
        self.map.get(key)
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// The last record at or before `key`: where a pass restarts for an edit at `key`.
    pub(crate) fn checkpoint_for(&self, key: StepKey) -> Option<(StepKey, &StepRecord)> {
        self.map.range(..=key).next_back().map(|(k, r)| (*k, r))
    }

    /// The records at or after `key`, removed from this table.
    pub(crate) fn split_off(&mut self, key: StepKey) -> StepTable {
        StepTable {
            map: self.map.split_off(&key),
        }
    }

    /// A copy of the records at or after `key`.
    pub(crate) fn copy_from(&self, key: StepKey) -> StepTable {
        StepTable {
            map: self
                .map
                .range(key..)
                .map(|(k, r)| (*k, r.clone()))
                .collect(),
        }
    }

    /// Drop the records from `key` up to and including `last` (a restarted pass replaces them).
    pub(crate) fn remove_range(&mut self, key: StepKey, last: StepKey) {
        let keys: Vec<StepKey> = self.map.range(key..=last).map(|(k, _)| *k).collect();
        for k in keys {
            self.map.remove(&k);
        }
    }

    /// The blocks `at..at + removed` of `section` became `inserted` blocks: records of later blocks
    /// move with them, and those of the replaced blocks go, except the first one's (its state before
    /// the step does not depend on the block it placed).
    pub(crate) fn splice(&mut self, section: usize, at: usize, removed: usize, inserted: usize) {
        if removed == inserted {
            return;
        }
        let tail = self.map.split_off(&(section, at + 1, BLOCK_STEP));
        self.map
            .extend(tail.into_iter().filter_map(|(key, record)| {
                let (s, b, phase) = key;
                if s != section {
                    return Some((key, record));
                }
                (b >= at + removed.max(1)).then(|| ((s, b - removed + inserted, phase), record))
            }));
    }

    /// The greatest key.
    pub(crate) fn last_key(&self) -> Option<StepKey> {
        self.map.keys().next_back().copied()
    }

    /// Absorb `other`'s records (a finished pass's), replacing equal keys.
    pub(crate) fn extend(&mut self, other: StepTable) {
        self.map.extend(other.map);
    }
}

/// How a restarted pass may stop early.
#[derive(Debug)]
pub(crate) struct Convergence {
    /// The records of the layout being replaced, at and after the restart.
    pub(crate) old: StepTable,
    /// A pass may only converge at or after this key (the step of the last changed block).
    pub(crate) after: StepKey,
    /// A pass may only converge where the old layout's pages from `pages_after - 1` on are still the
    /// old ones: never below this page.
    pub(crate) min_adopt_page: usize,
}

impl Convergence {
    /// Whether `record`, just made at `key`, equals the old layout's record there.
    pub(crate) fn matches(&self, key: StepKey, record: &StepRecord) -> bool {
        key >= self.after
            && record.pages_after > self.min_adopt_page
            && self.old.get(&key).is_some_and(|old| {
                old.kind == record.kind
                    && old.pages_before == record.pages_before
                    && old.pages_after == record.pages_after
                    && old.after_sig == record.after_sig
            })
    }
}
