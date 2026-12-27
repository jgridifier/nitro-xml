// SPDX-License-Identifier: MIT
//! Xlsx editor UI helpers: formula bar, cell editor, stale marks, live session (#69),
//! and session calculation after edits (#77).
//!
//! The live [`EditorSession`] owns the workbook the ribbon and formula bar mutate.
//! The wasm handle keeps that session and paints from it. Crash recovery stays a
//! loader journal (`TODO(#62)`); this session is in-memory only.

pub mod autocomplete;
mod autosum;
mod cell_editor;
pub mod color_pick;
mod commands;
pub mod font_pick;
mod format_state;
mod formula_bar;
pub mod formula_check;
pub mod formula_refs;
pub mod function_catalog;
pub(crate) mod input_text;
mod number_dialog;
pub mod ref_cycle;
mod session;
mod session_calc;
pub mod signature;
mod stale_mark;
pub mod undo_names;

pub use cell_editor::{CellEditor, EditorMode};
pub use commands::{
    pressed_commands, SelectionTarget, FORMAT_APPLY_PREFIX, HOME_CELLS_REFUSAL_CODES,
    MERGE_CONFIRM_SUFFIX, NUMBER_FORMAT_PREFIX, PAGE_LAYOUT_COMMANDS,
};
pub use formula_bar::{formula_bar_html, FormulaBarView};
pub use input_text::{cell_input_text, cell_inputs_block};
pub use number_dialog::{number_dialog, number_format_category};
pub use session::{
    ChromeEffect, EditorSession, ReplaceReport, RestoredScope, CALCULATE_NOW_ID, FORMAT_PASTE_ID,
    REPEAT_ID,
};
pub use session_calc::{
    evaluation, formula_cells_json, link_graph, CalcHint, EditorStep, SessionCalculator, ShiftAxis,
    StepMode, WarmProgress,
};
pub use stale_mark::mark_stale_class;
