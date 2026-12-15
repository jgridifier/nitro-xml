// SPDX-License-Identifier: MIT
//! Change-sets drive incremental repaint / relayout after a committed transaction (#63, #81).

use serde::{Deserialize, Serialize};

/// What kind of model mutation a change-set summarises (upstream `WorkbookChange.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeKind {
    Cells,
    Format,
    Structure,
    Sheets,
    Batch,
    Undo,
    Redo,
    Meta,
    Other,
}

/// Scope recorded for history snapshots (upstream `EditScope`). Full codecs land in #64.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EditScope {
    Cells {
        sheet: u32,
        ranges: Vec<String>,
    },
    Parts {
        sheet: u32,
        parts: Vec<String>,
    },
    Sheet {
        sheet: u32,
    },
    Refs,
    Shift {
        sheet: u32,
        axis: String,
        at: u32,
        count: i32,
    },
    Meta,
    Workbook,
}

/// Rows or columns inserted or deleted by one step (see [`ChangeSet::shift`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShiftChange {
    pub sheet: u32,
    /// `row` or `col`.
    pub axis: String,
    pub at: u32,
    pub count: i32,
}

/// Stable dirty summary after a successful commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeSet {
    pub kind: ChangeKind,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ranges: Vec<String>,
    #[serde(default)]
    pub structural: bool,
    /// The step changed no cell value and nothing a formula reads (a format, a column width, the zoom), so
    /// applying, undoing or redoing it needs no recalculation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub values_unchanged: bool,
    /// The parts a step's `EditScope::Parts` named (a sheet's view settings, its column and row sizes, ...):
    /// with `ranges`, what the step can have changed, so a viewer can re-read just that after undo or redo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
    /// The rows or columns the step inserted (`count` > 0) or deleted (`count` < 0), from its
    /// `EditScope::Shift`: what a recalculation must look at once the cells have moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shift: Option<ShiftChange>,
    /// Every formula value was current when the step began, so its `before` snapshot holds results a
    /// recalculation can keep (set by the host's session after the commit).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub calculated_before: bool,
    /// OPC part names that must be rewritten on save (#65); empty until writers land.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dirty_parts: Vec<String>,
}

impl ChangeSet {
    pub fn new(kind: ChangeKind, label: impl Into<String>) -> Self {
        Self {
            kind,
            label: label.into(),
            sheet: None,
            ranges: Vec::new(),
            structural: false,
            values_unchanged: false,
            parts: Vec::new(),
            shift: None,
            calculated_before: false,
            dirty_parts: Vec::new(),
        }
    }

    pub fn with_sheet(mut self, sheet: u32) -> Self {
        self.sheet = Some(sheet);
        self
    }

    pub fn with_ranges(mut self, ranges: Vec<String>) -> Self {
        self.ranges = ranges;
        self
    }

    pub fn structural(mut self) -> Self {
        self.structural = true;
        self
    }
}
