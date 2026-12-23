// SPDX-License-Identifier: MIT
//! Atomic transactions with rollback; emits change-sets on commit (#63).

use std::any::Any;
use std::sync::Arc;

use crate::edit::change_set::{ChangeKind, ChangeSet, EditScope};
use crate::edit::error::EditError;
use crate::edit::history::{EditHistory, HistoryEntry, HistoryHooks, HistoryStep};

/// A host's snapshot of the state a step restores. Most hosts serialise it into the bytes; a host
/// whose state is large keeps it in `shared` instead, structurally shared with the snapshots around it,
/// so recording a step costs what the step changed and not the size of the document.
#[derive(Clone, Default)]
pub struct HostSnapshot(pub Vec<u8>, pub Option<Arc<dyn Any + Send + Sync>>);

impl HostSnapshot {
    /// A snapshot that is just bytes.
    pub fn bytes(bytes: Vec<u8>) -> Self {
        Self(bytes, None)
    }

    /// A snapshot that is a host-defined shared value.
    pub fn shared(value: Arc<dyn Any + Send + Sync>) -> Self {
        Self(Vec::new(), Some(value))
    }

    /// The shared value, if the host stored one.
    pub fn shared_value(&self) -> Option<&Arc<dyn Any + Send + Sync>> {
        self.1.as_ref()
    }
}

impl std::fmt::Debug for HostSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostSnapshot")
            .field("bytes", &self.0.len())
            .field("shared", &self.1.is_some())
            .finish()
    }
}

impl PartialEq for HostSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
            && match (&self.1, &other.1) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
    }
}

impl Eq for HostSnapshot {}

/// Document host the session snapshots around a mutation.
pub trait EditHost: Any {
    /// Snapshot the state `scopes` cover. A snapshot that cannot be taken is an error, never an
    /// empty snapshot: an edit with no usable undo step must not commit.
    fn capture(&self, scopes: &[EditScope]) -> Result<HostSnapshot, EditError>;
    /// Put the host back to `snap`. An unreadable snapshot is an error, not a silent no-op, and
    /// should leave the host unchanged where the format can parse before it mutates.
    fn restore(&mut self, snap: &HostSnapshot) -> Result<(), EditError>;
    fn as_any(&mut self) -> &mut dyn Any;
    fn as_any_ref(&self) -> &dyn Any;
    /// Restore the host's own invariants after an edit ran and before its undo step is captured
    /// (Word: every paragraph keeps a unique stable id). Default: nothing to do.
    fn settle(&mut self) {}
}

/// Host with no model — structural replay and unit tests only.
#[derive(Debug, Default, Clone)]
pub struct NullHost;

impl EditHost for NullHost {
    fn capture(&self, _scopes: &[EditScope]) -> Result<HostSnapshot, EditError> {
        Ok(HostSnapshot::bytes(Vec::new()))
    }

    fn restore(&mut self, _snap: &HostSnapshot) -> Result<(), EditError> {
        Ok(())
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }

    fn as_any_ref(&self) -> &dyn Any {
        self
    }
}

#[derive(Debug)]
struct OpenStep {
    label: String,
    kind: ChangeKind,
    scopes: Vec<EditScope>,
    before: HostSnapshot,
    structural: bool,
    sheet: Option<u32>,
    ranges: Vec<String>,
    entries_len: usize,
}

/// Shared edit session: `run` / `batch` with history hooks (ADR 0003).
pub struct EditSession<H: EditHost, Hist: HistoryHooks> {
    pub host: H,
    pub history: Hist,
    open: Option<OpenStep>,
}

impl<H: EditHost, Hist: HistoryHooks> EditSession<H, Hist> {
    pub fn new(host: H, history: Hist) -> Self {
        Self {
            host,
            history,
            open: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// One undoable step confined to `scopes`. Nested calls append to the outer step.
    pub fn run<R>(
        &mut self,
        label: impl Into<String>,
        kind: ChangeKind,
        scopes: Vec<EditScope>,
        mut f: impl FnMut(&mut H) -> Result<R, EditError>,
    ) -> Result<(R, ChangeSet), EditError> {
        let label = label.into();
        let nested = self.open.is_some();
        if !nested {
            // Refused before anything runs: nothing to roll back.
            let before = self.host.capture(&scopes)?;
            let sheet = scopes.iter().find_map(|s| match s {
                EditScope::Cells { sheet, .. }
                | EditScope::Parts { sheet, .. }
                | EditScope::Sheet { sheet }
                | EditScope::Shift { sheet, .. } => Some(*sheet),
                _ => None,
            });
            let ranges = scopes
                .iter()
                .filter_map(|s| match s {
                    EditScope::Cells { ranges, .. } => Some(ranges.clone()),
                    _ => None,
                })
                .flatten()
                .collect();
            let structural = matches!(
                kind,
                ChangeKind::Structure | ChangeKind::Sheets | ChangeKind::Batch
            ) || scopes.iter().any(|s| {
                matches!(
                    s,
                    EditScope::Sheet { .. }
                        | EditScope::Shift { .. }
                        | EditScope::Workbook
                        | EditScope::Refs
                )
            });
            self.open = Some(OpenStep {
                label: label.clone(),
                kind,
                scopes,
                before,
                structural,
                sheet,
                ranges,
                entries_len: 1,
            });
        } else if let Some(step) = self.open.as_mut() {
            step.entries_len += 1;
        }

        match f(&mut self.host) {
            Ok(value) => {
                if nested {
                    let change = ChangeSet::new(kind, label);
                    return Ok((value, change));
                }
                let step = self.open.take().expect("open step");
                self.host.settle();
                let after = match self.host.capture(&step.scopes) {
                    Ok(after) => after,
                    Err(capture_err) => {
                        // The edit ran but cannot be undone: take it back rather than commit it.
                        let restored = self.host.restore(&step.before);
                        self.history.on_rollback(&step.label);
                        let cause = match restored {
                            Ok(()) => capture_err.to_string(),
                            Err(e) => format!("{capture_err}; rollback failed: {e}"),
                        };
                        return Err(EditError::Rollback {
                            label: step.label,
                            cause,
                            code: None,
                        });
                    }
                };
                let mut change = ChangeSet::new(step.kind, step.label.clone());
                change.sheet = step.sheet;
                change.ranges = step.ranges.clone();
                for scope in &step.scopes {
                    match scope {
                        EditScope::Parts { parts, .. } => {
                            for part in parts {
                                if !change.parts.contains(part) {
                                    change.parts.push(part.clone());
                                }
                            }
                        }
                        EditScope::Shift {
                            sheet,
                            axis,
                            at,
                            count,
                        } => {
                            change.shift = Some(crate::edit::change_set::ShiftChange {
                                sheet: *sheet,
                                axis: axis.clone(),
                                at: *at,
                                count: *count,
                            });
                        }
                        _ => {}
                    }
                }
                if step.structural {
                    change = change.structural();
                }
                // One host-wide entry per outer transaction (format codecs may split later).
                let entries = vec![HistoryEntry {
                    before: step.before,
                    after,
                }];
                self.history.on_commit(HistoryStep {
                    label: step.label,
                    structural: step.structural,
                    entries,
                    change: change.clone(),
                });
                Ok((value, change))
            }
            Err(err) => {
                if nested {
                    return Err(err);
                }
                let step = self.open.take().expect("open step");
                let restored = self.host.restore(&step.before);
                self.history.on_rollback(&step.label);
                let code = match &err {
                    EditError::Refused { code, .. } => Some(*code),
                    _ => None,
                };
                let cause = match restored {
                    Ok(()) => err.to_string(),
                    Err(restore_err) => format!("{err}; rollback failed: {restore_err}"),
                };
                Err(EditError::Rollback {
                    label: step.label,
                    cause,
                    code,
                })
            }
        }
    }

    /// Groups mutations into one history step. Nested batches flatten (outer label wins).
    pub fn batch<R>(
        &mut self,
        label: impl Into<String>,
        f: impl FnMut(&mut H) -> Result<R, EditError>,
    ) -> Result<(R, ChangeSet), EditError> {
        self.run(label, ChangeKind::Batch, vec![EditScope::Workbook], f)
    }
}

impl<H: EditHost> EditSession<H, EditHistory> {
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.history.undo_label()
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.history.redo_label()
    }

    /// Undo one step; restores host snapshots. Returns the step label when something undid.
    /// A snapshot that cannot be restored refuses the undo and leaves the step on the undo stack.
    pub fn undo(&mut self) -> Result<Option<String>, EditError> {
        Ok(self.history.undo(&mut self.host)?.map(|s| s.label))
    }

    /// Redo one step; restores host snapshots. Returns the step label when something redid.
    /// A snapshot that cannot be restored refuses the redo and leaves the step on the redo stack.
    pub fn redo(&mut self) -> Result<Option<String>, EditError> {
        Ok(self.history.redo(&mut self.host)?.map(|s| s.label))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::history::RecordingHistory;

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

    /// Host whose snapshot fails after `ok_captures` successful ones.
    #[derive(Debug, Default)]
    struct FlakyHost {
        value: i32,
        ok_captures: std::cell::Cell<u32>,
    }

    impl EditHost for FlakyHost {
        fn capture(&self, _scopes: &[EditScope]) -> Result<HostSnapshot, EditError> {
            let left = self.ok_captures.get();
            if left == 0 {
                return Err(EditError::refused("snapshot_failed", "no snapshot"));
            }
            self.ok_captures.set(left - 1);
            Ok(HostSnapshot::bytes(self.value.to_le_bytes().to_vec()))
        }

        fn restore(&mut self, snap: &HostSnapshot) -> Result<(), EditError> {
            self.value = i32::from_le_bytes(snap.0[..4].try_into().expect("4 bytes"));
            Ok(())
        }

        fn as_any(&mut self) -> &mut dyn Any {
            self
        }

        fn as_any_ref(&self) -> &dyn Any {
            self
        }
    }

    #[test]
    fn catches_edit_committing_without_a_usable_undo_snapshot() {
        // Catches: a snapshot that cannot be taken becoming an empty one, so the edit commits
        // with no undo step and the failure only shows up when the user presses undo.
        for (ok_captures, ran) in [(0, false), (1, true)] {
            let host = FlakyHost {
                ok_captures: ok_captures.into(),
                ..Default::default()
            };
            let mut session = EditSession::new(host, RecordingHistory::new());
            let mut closure_ran = false;
            let err = session
                .run("bump", ChangeKind::Cells, vec![EditScope::Meta], |host| {
                    closure_ran = true;
                    host.value = 7;
                    Ok(())
                })
                .unwrap_err();
            assert_eq!(
                closure_ran, ran,
                "before-capture refuses before the edit runs"
            );
            assert!(err.to_string().contains("no snapshot"), "{err}");
            assert_eq!(session.host.value, 0, "the edit is taken back");
            assert!(session.history.committed.is_empty());
            assert!(!session.is_open());
        }
    }

    #[test]
    fn catches_failed_run_restores_host_and_skips_history() {
        // Catches: a failing transaction must not leave host mutations or a history step.
        let mut session = EditSession::new(CounterHost::default(), RecordingHistory::new());
        let err = session
            .run("bump", ChangeKind::Cells, vec![EditScope::Meta], |host| {
                host.value = 7;
                Err::<(), EditError>(EditError::unsupported("setCellInput"))
            })
            .unwrap_err();
        assert_eq!(err.kind(), "rollback");
        assert_eq!(session.host.value, 0);
        assert!(session.history.committed.is_empty());
        assert_eq!(session.history.rolled_back, vec!["bump".to_string()]);
    }

    #[test]
    fn catches_successful_run_commits_one_history_step() {
        // Catches: a successful transaction must commit exactly one history step.
        let mut session = EditSession::new(NullHost, RecordingHistory::new());
        let (_v, change) = session
            .run("ok", ChangeKind::Cells, vec![EditScope::Meta], |_host| {
                Ok(1)
            })
            .unwrap();
        assert_eq!(change.label, "ok");
        assert_eq!(session.history.committed.len(), 1);
        assert_eq!(session.history.committed[0].entries_len(), 1);
    }

    #[test]
    fn catches_session_undo_redo_round_trips_host() {
        // Catches: EditSession undo/redo must restore host state through EditHistory (#64).
        let mut session = EditSession::new(CounterHost::default(), EditHistory::new());
        session
            .run("bump", ChangeKind::Cells, vec![EditScope::Meta], |host| {
                host.value = 9;
                Ok(())
            })
            .unwrap();
        assert_eq!(session.host.value, 9);
        assert_eq!(session.undo().unwrap().as_deref(), Some("bump"));
        assert_eq!(session.host.value, 0);
        assert_eq!(session.redo().unwrap().as_deref(), Some("bump"));
        assert_eq!(session.host.value, 9);
    }
}
