// SPDX-License-Identifier: MIT
//! Undo/redo history matching the TS xlsx editor (ADR 0003, #64).
//!
//! Rules locked to upstream `History` / `EditSession`:
//! 1. One outer `run`/`batch` → one step; empty entries → nothing pushed.
//! 2. `push` appends to `done`, drops past `historyLimit` (default 100), clears redo.
//! 3. Undo/redo restore scoped snapshots in reverse / forward entry order.
//! 4. Typing coalescing is UI-side only — consecutive commits do not merge here.
//! 5. Selection is not stored on xlsx steps.
//! 6. Failed `run`/`batch` rolls back and records nothing.

use crate::edit::change_set::{ChangeSet, EditScope};
use crate::edit::error::EditError;
use crate::edit::transaction::{EditHost, HostSnapshot};

/// One scope's before/after host snapshots inside a history step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub before: HostSnapshot,
    pub after: HostSnapshot,
}

/// A committed undoable step (upstream `HistoryStep`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryStep {
    pub label: String,
    pub structural: bool,
    pub entries: Vec<HistoryEntry>,
    pub change: ChangeSet,
}

impl HistoryStep {
    pub fn entries_len(&self) -> usize {
        self.entries.len()
    }
}

/// Callbacks the session invokes at commit / rollback.
pub trait HistoryHooks {
    fn on_commit(&mut self, step: HistoryStep);
    fn on_rollback(&mut self, label: &str);
    fn limit(&self) -> usize {
        100
    }
}

/// Undo/redo stacks of snapshot steps — the #64 implementation.
#[derive(Debug, Default)]
pub struct EditHistory {
    done: Vec<HistoryStep>,
    undone: Vec<HistoryStep>,
    limit: usize,
    /// One id per `done` step (same order) naming the document state that step produced.
    done_ids: Vec<u64>,
    /// One id per `undone` step (same order).
    undone_ids: Vec<u64>,
    /// The state before the oldest kept step: 0 is the state the session opened with; trimming the
    /// oldest step moves it to that step's id, so the opened state is no longer reachable.
    floor_id: u64,
    next_id: u64,
    /// Bumped by changes to what a save writes that are not undo steps (see [`Self::note_persisted_change`]).
    persisted_gen: u64,
    /// Labels of rolled-back (failed) transactions — test/debug only.
    pub rolled_back: Vec<String>,
}

impl EditHistory {
    pub fn new() -> Self {
        Self {
            done: Vec::new(),
            undone: Vec::new(),
            limit: 100,
            done_ids: Vec::new(),
            undone_ids: Vec::new(),
            floor_id: 0,
            next_id: 1,
            persisted_gen: 0,
            rolled_back: Vec::new(),
        }
    }

    fn fresh_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Names the document state the history is at. Equal positions mean equal content: every step
    /// (and every merge of steps) gets a fresh id, undo and redo walk back onto earlier ids, and a
    /// state trimmed off the limit can never be named again. Unsaved changes are
    /// `position() != position at save`, with no serialising.
    pub fn position(&self) -> u64 {
        self.done_ids.last().copied().unwrap_or(self.floor_id)
    }

    /// Record a change that a save writes but that is not an undo step (a sheet's zoom, the track-changes
    /// setting). It moves [`Self::stamp`] and no undo or redo moves it back, so the document stays modified
    /// until it is saved (Word does the same when such a setting is toggled back).
    pub fn note_persisted_change(&mut self) {
        self.persisted_gen += 1;
    }

    /// [`Self::position`] together with the persisted-change count, as one number a host compares for
    /// equality (both parts stay far below 2^32 and 2^21, so it is exact in an f64).
    pub fn stamp(&self) -> f64 {
        self.position() as f64 + self.persisted_gen as f64 * 4_294_967_296.0
    }

    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit.max(1);
        self
    }

    pub fn done(&self) -> &[HistoryStep] {
        &self.done
    }

    pub fn undone(&self) -> &[HistoryStep] {
        &self.undone
    }

    /// Record that the newest step changed no cell value and nothing a formula reads (see
    /// [`ChangeSet::values_unchanged`]); undo and redo carry the mark with the step.
    pub fn mark_last_values_unchanged(&mut self) {
        if let Some(step) = self.done.last_mut() {
            step.change.values_unchanged = true;
        }
    }

    /// Record that every formula value was current when the newest step began (see
    /// [`ChangeSet::calculated_before`]).
    pub fn mark_last_calculated_before(&mut self) {
        if let Some(step) = self.done.last_mut() {
            step.change.calculated_before = true;
        }
    }

    /// Add what an edit settled after it ran (a column that widened to the calculated result) to the newest step, so
    /// that one undo and one redo cover both.
    pub fn extend_last(&mut self, entry: HistoryEntry) {
        if let Some(step) = self.done.last_mut() {
            step.entries.push(entry);
        }
    }

    /// [`Self::extend_last`] for an edit that also changed cells or parts the step did not name (a table column renamed
    /// by its header cell): the step's change covers `scopes` too.
    pub fn extend_last_change(&mut self, entry: HistoryEntry, scopes: &[EditScope]) {
        let Some(step) = self.done.last_mut() else {
            return;
        };
        let own = step.change.sheet;
        for scope in scopes {
            match scope {
                EditScope::Cells { sheet, ranges } if Some(*sheet) == own => {
                    step.change.ranges.extend(ranges.iter().cloned());
                }
                EditScope::Parts { sheet, parts } if Some(*sheet) == own => {
                    step.change.parts.extend(parts.iter().cloned());
                }
                EditScope::Workbook => {
                    step.change.structural = true;
                    step.structural = true;
                }
                _ => {}
            }
        }
        step.entries.push(entry);
    }

    /// Alias used by replay reports (`committed.len()`).
    pub fn committed(&self) -> &[HistoryStep] {
        &self.done
    }

    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.done.last().map(|s| s.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.undone.last().map(|s| s.label.as_str())
    }

    /// Labels of the steps an Undo would take, newest first: the order of an Undo list.
    pub fn done_labels(&self) -> impl Iterator<Item = &str> {
        self.done.iter().rev().map(|s| s.label.as_str())
    }

    /// Labels of the steps a Redo would take, newest first (the next Redo is the first).
    pub fn undone_labels(&self) -> impl Iterator<Item = &str> {
        self.undone.iter().rev().map(|s| s.label.as_str())
    }

    /// Rename the newest done step, so a list of the history reads in the app's words. `false` when there is
    /// no step (the command changed nothing). The label is what Undo and Redo lists show; no host reads it.
    pub fn relabel_last(&mut self, label: impl Into<String>) -> bool {
        match self.done.last_mut() {
            Some(step) => {
                step.label = label.into();
                true
            }
            None => false,
        }
    }

    /// Push a step; empty entries are ignored (upstream `finish`).
    pub fn push(&mut self, step: HistoryStep) {
        if step.entries.is_empty() {
            return;
        }
        let id = self.fresh_id();
        self.done.push(step);
        self.done_ids.push(id);
        if self.done.len() > self.limit {
            let drop_n = self.done.len() - self.limit;
            self.done.drain(0..drop_n);
            self.floor_id = self.done_ids[drop_n - 1];
            self.done_ids.drain(0..drop_n);
        }
        self.undone.clear();
        self.undone_ids.clear();
    }

    /// Fold the newest step into the one before it (typing coalescing, UI-driven): the merged
    /// step keeps the older `before` and the newer `after`. Only single-entry steps merge.
    pub fn merge_last_into_previous(&mut self) -> bool {
        if self.done.len() < 2 || !self.undone.is_empty() {
            return false;
        }
        let n = self.done.len();
        if self.done[n - 1].entries.len() != 1 || self.done[n - 2].entries.len() != 1 {
            return false;
        }
        let last = self.done.pop().expect("len checked");
        let prev = self.done.last_mut().expect("len checked");
        prev.entries[0].after = last.entries[0].after.clone();
        // The merged step changed what either half changed, and no value only when neither half did.
        let values_unchanged = prev.change.values_unchanged && last.change.values_unchanged;
        let structural = prev.change.structural || last.change.structural;
        let mut ranges = std::mem::take(&mut prev.change.ranges);
        let mut parts = std::mem::take(&mut prev.change.parts);
        // The merged step begins where the older half did; a shift no longer describes it alone.
        let calculated_before = prev.change.calculated_before;
        prev.change = last.change;
        prev.change.calculated_before = calculated_before;
        prev.change.shift = None;
        prev.change.values_unchanged = values_unchanged;
        prev.change.structural = structural;
        prev.structural |= structural;
        for range in std::mem::take(&mut prev.change.ranges) {
            if !ranges.contains(&range) {
                ranges.push(range);
            }
        }
        for part in std::mem::take(&mut prev.change.parts) {
            if !parts.contains(&part) {
                parts.push(part);
            }
        }
        prev.change.ranges = ranges;
        prev.change.parts = parts;
        self.done_ids.pop();
        let merged = self.fresh_id();
        *self.done_ids.last_mut().expect("len checked") = merged;
        true
    }

    /// Forget the newest undone step so it cannot be redone (an insert that was taken back for good).
    pub fn drop_last_undone(&mut self) {
        self.undone.pop();
        self.undone_ids.pop();
    }

    /// Restore each entry's `before` in reverse order; move step to redo stack.
    /// `Ok(None)` when there is nothing to undo. When a restore fails the step stays on the undo
    /// stack, the entries already restored are put back (best effort), and the error is returned.
    pub fn undo<H: EditHost>(&mut self, host: &mut H) -> Result<Option<HistoryStep>, EditError> {
        let Some(step) = self.done.pop() else {
            return Ok(None);
        };
        for (n, entry) in step.entries.iter().rev().enumerate() {
            if let Err(err) = host.restore(&entry.before) {
                let unwind = step
                    .entries
                    .iter()
                    .rev()
                    .take(n)
                    .rev()
                    .map(|applied| host.restore(&applied.after))
                    .collect::<Vec<_>>();
                self.done.push(step);
                return Err(with_unwind_failures(err, unwind));
            }
        }
        let id = self.done_ids.pop().expect("ids track steps");
        self.undone_ids.push(id);
        self.undone.push(step.clone());
        Ok(Some(step))
    }

    /// Restore each entry's `after` in order; move step back to undo stack. A failed restore
    /// leaves the step on the redo stack, like [`Self::undo`].
    pub fn redo<H: EditHost>(&mut self, host: &mut H) -> Result<Option<HistoryStep>, EditError> {
        let Some(step) = self.undone.pop() else {
            return Ok(None);
        };
        for (n, entry) in step.entries.iter().enumerate() {
            if let Err(err) = host.restore(&entry.after) {
                let unwind = step
                    .entries
                    .iter()
                    .take(n)
                    .rev()
                    .map(|applied| host.restore(&applied.before))
                    .collect::<Vec<_>>();
                self.undone.push(step);
                return Err(with_unwind_failures(err, unwind));
            }
        }
        let id = self.undone_ids.pop().expect("ids track steps");
        self.done_ids.push(id);
        self.done.push(step.clone());
        Ok(Some(step))
    }
}

/// `err` with the failures of putting the already-restored entries back appended, so the caller
/// learns the host may be inconsistent. `err` is returned as is when the unwind succeeded.
fn with_unwind_failures(err: EditError, unwind: Vec<Result<(), EditError>>) -> EditError {
    let failures: Vec<String> = unwind
        .into_iter()
        .filter_map(|r| r.err().map(|e| e.to_string()))
        .collect();
    if failures.is_empty() {
        return err;
    }
    EditError::Rollback {
        label: "undo/redo".into(),
        cause: format!(
            "{err}; putting back the entries already restored also failed, the document may be inconsistent: {}",
            failures.join("; ")
        ),
        code: Some(err.kind()),
    }
}

impl HistoryHooks for EditHistory {
    fn on_commit(&mut self, step: HistoryStep) {
        self.push(step);
    }

    fn on_rollback(&mut self, label: &str) {
        self.rolled_back.push(label.to_owned());
    }

    fn limit(&self) -> usize {
        self.limit
    }
}

/// Records commits for lightweight tests that do not need undo/redo restores.
#[derive(Debug, Default)]
pub struct RecordingHistory {
    pub committed: Vec<HistoryStep>,
    pub rolled_back: Vec<String>,
    limit: usize,
}

impl RecordingHistory {
    pub fn new() -> Self {
        Self {
            committed: Vec::new(),
            rolled_back: Vec::new(),
            limit: 100,
        }
    }

    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit.max(1);
        self
    }
}

impl HistoryHooks for RecordingHistory {
    fn on_commit(&mut self, step: HistoryStep) {
        self.committed.push(step);
        let limit = self.limit;
        if self.committed.len() > limit {
            let drop_n = self.committed.len() - limit;
            self.committed.drain(0..drop_n);
        }
    }

    fn on_rollback(&mut self, label: &str) {
        self.rolled_back.push(label.to_owned());
    }

    fn limit(&self) -> usize {
        self.limit
    }
}

/// No-op hooks when the caller does not care about history yet.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullHistory;

impl HistoryHooks for NullHistory {
    fn on_commit(&mut self, _step: HistoryStep) {}
    fn on_rollback(&mut self, _label: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::change_set::{ChangeKind, ChangeSet, EditScope};
    use crate::edit::transaction::NullHost;
    use std::any::Any;

    #[derive(Debug, Default)]
    struct CounterHost {
        value: i32,
    }

    impl EditHost for CounterHost {
        fn capture(&self, _scopes: &[EditScope]) -> Result<HostSnapshot, EditError> {
            Ok(HostSnapshot::bytes(self.value.to_le_bytes().to_vec()))
        }

        fn restore(&mut self, snap: &HostSnapshot) -> Result<(), EditError> {
            if snap.0.len() == 4 {
                let mut buf = [0u8; 4];
                buf.copy_from_slice(&snap.0);
                self.value = i32::from_le_bytes(buf);
            }
            Ok(())
        }

        fn as_any(&mut self) -> &mut dyn Any {
            self
        }

        fn as_any_ref(&self) -> &dyn Any {
            self
        }
    }

    fn step(label: &str, before: i32, after: i32) -> HistoryStep {
        HistoryStep {
            label: label.into(),
            structural: false,
            entries: vec![HistoryEntry {
                before: HostSnapshot::bytes(before.to_le_bytes().to_vec()),
                after: HostSnapshot::bytes(after.to_le_bytes().to_vec()),
            }],
            change: ChangeSet::new(ChangeKind::Cells, label),
        }
    }

    #[test]
    fn catches_undo_restores_before_and_redo_restores_after() {
        // Catches: undo/redo must restore the matching before/after snapshots (#64).
        let mut hist = EditHistory::new();
        let mut host = CounterHost { value: 0 };
        hist.push(step("a", 0, 1));
        host.value = 1;
        hist.push(step("b", 1, 2));
        host.value = 2;

        assert!(hist.can_undo());
        hist.undo(&mut host).unwrap();
        assert_eq!(host.value, 1);
        hist.undo(&mut host).unwrap();
        assert_eq!(host.value, 0);
        assert!(!hist.can_undo());
        assert!(hist.can_redo());

        hist.redo(&mut host).unwrap();
        assert_eq!(host.value, 1);
        hist.redo(&mut host).unwrap();
        assert_eq!(host.value, 2);
        assert!(!hist.can_redo());
    }

    #[test]
    fn catches_push_clears_redo_and_respects_limit() {
        // Catches: a new commit must clear redo; depth limit drops oldest (#64 / ADR 0003).
        let mut hist = EditHistory::new().with_limit(2);
        let mut host = NullHost;
        hist.push(step("a", 0, 1));
        hist.push(step("b", 1, 2));
        hist.undo(&mut host).unwrap();
        assert!(hist.can_redo());
        hist.push(step("c", 1, 3));
        assert!(!hist.can_redo());
        // After undo(b) then push(c): done = [a, c] (still within limit).
        assert_eq!(hist.done().len(), 2);
        assert_eq!(hist.done()[0].label, "a");
        assert_eq!(hist.done()[1].label, "c");
        // Exceeding the limit drops the oldest.
        hist.push(step("d", 3, 4));
        assert_eq!(hist.done().len(), 2);
        assert_eq!(hist.done()[0].label, "c");
        assert_eq!(hist.done()[1].label, "d");
    }

    #[test]
    fn catches_position_reading_clean_after_the_saved_state_was_edited_or_trimmed_away() {
        // Catches: an unsaved-changes check that reads clean when undo lands on a different state
        // than the saved one (a merged typing step, or the opened state trimmed off the limit).
        let mut host = NullHost;
        let mut hist = EditHistory::new();
        let opened = hist.position();
        hist.push(step("a", 0, 1));
        hist.push(step("b", 1, 2));
        let saved = hist.position();
        assert_ne!(saved, opened);
        hist.undo(&mut host).expect("undo");
        hist.redo(&mut host).expect("redo");
        assert_eq!(hist.position(), saved);
        hist.push(step("c", 2, 3));
        hist.merge_last_into_previous();
        assert_ne!(
            hist.position(),
            saved,
            "the merged step holds more than was saved"
        );

        let at = hist.stamp();
        hist.note_persisted_change();
        assert_ne!(
            hist.stamp(),
            at,
            "a setting saved outside the undo stack is a change"
        );
        hist.undo(&mut host).expect("undo");
        hist.redo(&mut host).expect("redo");
        assert_ne!(
            hist.stamp(),
            at,
            "undo and redo do not take the setting back"
        );

        let mut small = EditHistory::new().with_limit(1);
        let opened = small.position();
        small.push(step("a", 0, 1));
        small.push(step("b", 1, 2));
        small.undo(&mut host).expect("undo");
        assert_ne!(
            small.position(),
            opened,
            "the opened state is gone once trimmed"
        );
    }

    #[test]
    fn catches_empty_entries_are_not_pushed() {
        // Catches: finish() with no entries must not create an undo step.
        let mut hist = EditHistory::new();
        hist.push(HistoryStep {
            label: "noop".into(),
            structural: false,
            entries: Vec::new(),
            change: ChangeSet::new(ChangeKind::Other, "noop"),
        });
        assert!(!hist.can_undo());
    }

    #[test]
    fn catches_unwind_failure_being_dropped_from_a_refused_undo() {
        // Catches: the best-effort put-back after a failed undo swallowing its own error, so the
        // caller is told only the first failure and never that the document may be inconsistent.
        #[derive(Debug, Default)]
        struct Fussy;
        impl EditHost for Fussy {
            fn capture(&self, _s: &[EditScope]) -> Result<HostSnapshot, EditError> {
                Ok(HostSnapshot::bytes(Vec::new()))
            }
            fn restore(&mut self, snap: &HostSnapshot) -> Result<(), EditError> {
                match snap.0.as_slice() {
                    b"ok" => Ok(()),
                    b"bad" => Err(EditError::refused("restore_failed", "bad before")),
                    _ => Err(EditError::refused("restore_failed", "bad after")),
                }
            }
            fn as_any(&mut self) -> &mut dyn Any {
                self
            }
            fn as_any_ref(&self) -> &dyn Any {
                self
            }
        }
        let entry = |before: &[u8], after: &[u8]| HistoryEntry {
            before: HostSnapshot::bytes(before.to_vec()),
            after: HostSnapshot::bytes(after.to_vec()),
        };
        let mut hist = EditHistory::new();
        let mut s = step("multi", 0, 0);
        // Undo runs the last entry first (restores `ok`), then fails on the first one.
        s.entries = vec![entry(b"bad", b"x"), entry(b"ok", b"unwind-fails")];
        hist.push(s);
        let err = hist.undo(&mut Fussy).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("bad before") && msg.contains("inconsistent"),
            "{msg}"
        );
        assert!(msg.contains("bad after"), "{msg}");
        assert!(hist.can_undo() && !hist.can_redo());
    }
}
