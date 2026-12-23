// SPDX-License-Identifier: MIT
//! In-cell / formula-bar edit buffer. Key handling uses the #55 text surface
//! in the wasm host; this type only stores the buffer those keys update and
//! the address a commit writes with `setCellInput`.

use super::autocomplete;
use super::formula_refs;
use crate::address::{format_address, MAX_COL, MAX_ROW};
use crate::model::{CellAddress, CellRange};

/// Excel's status-bar mode for the cell editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorMode {
    Ready,
    Enter,
    Edit,
    Point,
}

impl EditorMode {
    /// The word the status bar shows.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::Enter => "Enter",
            Self::Edit => "Edit",
            Self::Point => "Point",
        }
    }
}

/// One cell's edit session, shared by the formula bar and the in-cell overlay.
#[derive(Debug, Clone, Default)]
pub struct CellEditor {
    editing: bool,
    sheet: u32,
    row: u32,
    col: u32,
    text: String,
    anchor: usize,
    focus: usize,
    expanded: bool,
    /// Point mode: the reference last inserted by a grid click, so the next click or drag
    /// replaces it instead of appending another.
    point: Option<PointRef>,
    /// Excel's Edit mode (F2, a double click, the formula bar): arrow keys move the caret. Off is
    /// Enter mode (typing started the edit): at an operand position arrows point at cells.
    edit_mode: bool,
    /// Highlighted row of the function-name list.
    suggest_sel: usize,
    /// AutoComplete: the entry of this column whose end is offered behind the caret, as that cell spells it.
    completion: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct PointRef {
    start: usize,
    end: usize,
    /// The cell the reference grew from, and the cell its far corner is on now.
    row: u32,
    col: u32,
    end_row: u32,
    end_col: u32,
}

impl CellEditor {
    pub fn is_editing(&self) -> bool {
        self.editing
    }

    pub fn sheet(&self) -> u32 {
        self.sheet
    }

    pub fn row(&self) -> u32 {
        self.row
    }

    pub fn col(&self) -> u32 {
        self.col
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn anchor(&self) -> usize {
        self.anchor
    }

    pub fn focus(&self) -> usize {
        self.focus
    }

    pub fn expanded(&self) -> bool {
        self.expanded
    }

    pub fn set_expanded(&mut self, expanded: bool) {
        self.expanded = expanded;
    }

    pub fn toggle_expanded(&mut self) {
        self.expanded = !self.expanded;
    }

    /// Start editing `text` (existing cell text, or the character that replaced it). `edit_mode`
    /// is Excel's Edit mode: true when the cell was opened (F2, double click, formula bar), false
    /// when typing replaced it.
    pub fn begin(&mut self, sheet: u32, row: u32, col: u32, text: String, edit_mode: bool) {
        let end = text.len();
        self.editing = true;
        self.sheet = sheet;
        self.row = row;
        self.col = col;
        self.text = text;
        self.anchor = end;
        self.focus = end;
        self.point = None;
        self.edit_mode = edit_mode;
        self.suggest_sel = 0;
        self.completion = None;
    }

    /// Start editing a formula whose reference at `start..end` is the one being pointed at
    /// (AutoSum's proposed range): the caret sits at its end and a click or arrow replaces it.
    pub fn begin_pointing(
        &mut self,
        (sheet, row, col): (u32, u32, u32),
        text: String,
        (start, end): (usize, usize),
        pointed: CellRange,
    ) {
        self.begin(sheet, row, col, text, false);
        self.anchor = end;
        self.focus = end;
        self.point = Some(PointRef {
            start,
            end,
            row: pointed.start.row,
            col: pointed.start.col,
            end_row: pointed.end.row,
            end_col: pointed.end.col,
        });
    }

    /// Start editing a formula with the caret at `caret` (AutoSum with nothing to add up: `=SUM()`).
    pub fn begin_at(&mut self, at: (u32, u32, u32), text: String, caret: usize) {
        self.begin(at.0, at.1, at.2, text, false);
        self.anchor = caret;
        self.focus = caret;
    }

    pub fn in_edit_mode(&self) -> bool {
        self.edit_mode
    }

    /// The mode Excel names at the left of its status bar: Ready (no edit), Enter (typing replaced the cell), Edit
    /// (F2, a double click, the formula bar) and Point (a formula whose caret sits on the reference a click or arrow
    /// just inserted).
    pub fn mode(&self) -> EditorMode {
        if !self.editing {
            return EditorMode::Ready;
        }
        let pointing = self
            .point
            .is_some_and(|p| self.focus == p.end && self.anchor == p.end);
        match (self.edit_mode, pointing) {
            (true, _) => EditorMode::Edit,
            (false, true) => EditorMode::Point,
            (false, false) => EditorMode::Enter,
        }
    }

    /// F2 while editing: switch between Edit mode (arrows move the caret) and Enter / Point mode.
    pub fn toggle_edit_mode(&mut self) {
        self.edit_mode = !self.edit_mode;
    }

    /// The far corner of the reference being pointed at, when there is one.
    pub fn pointed_cell(&self) -> Option<(u32, u32)> {
        self.point.map(|p| (p.end_row, p.end_col))
    }

    /// Reference colours for the text being edited (empty unless it is a formula).
    pub fn ref_tokens(&self) -> Vec<formula_refs::RefToken> {
        if self.editing {
            formula_refs::ref_tokens(&self.text)
        } else {
            Vec::new()
        }
    }

    /// Replace the buffer after a text-surface key. Offsets are UTF-8 bytes.
    pub fn set_buffer(&mut self, text: String, anchor: usize, focus: usize) {
        let len = text.len();
        self.text = text;
        self.anchor = anchor.min(len);
        self.focus = focus.min(len);
        self.editing = true;
        self.point = None;
        self.suggest_sel = 0;
        self.completion = None;
    }

    pub fn cancel(&mut self) {
        self.editing = false;
        self.text.clear();
        self.anchor = 0;
        self.focus = 0;
        self.point = None;
        self.suggest_sel = 0;
        self.completion = None;
    }

    /// What has been typed so far when AutoComplete may finish it: text (not a formula) typed over the cell, with the
    /// caret at its end.
    pub fn completable(&self) -> Option<&str> {
        let end = self.text.len();
        let plain = !self.text.starts_with(['=', '+', '-', '@']) && !self.text.contains('\n');
        (self.editing
            && !self.edit_mode
            && self.anchor == end
            && self.focus == end
            && plain
            && !self.text.trim().is_empty())
        .then_some(self.text.as_str())
    }

    /// Offer the rest of `entry` (which starts with what is typed, in any letter case) selected behind the caret: the
    /// next key replaces it, and committing takes the entry as its cell spells it.
    pub fn complete(&mut self, entry: &str) {
        let typed = self.text.len();
        self.text
            .extend(entry.chars().skip(self.text.chars().count()));
        self.anchor = self.text.len();
        self.focus = typed;
        self.completion = Some(entry.to_owned());
    }

    /// Leave edit mode and return the text to commit with `setCellInput`.
    pub fn take_commit(&mut self) -> Option<(u32, u32, u32, String)> {
        if !self.editing {
            return None;
        }
        let text = self.completion.take().unwrap_or_else(|| self.text.clone());
        let out = (self.sheet, self.row, self.col, text);
        self.editing = false;
        self.point = None;
        self.suggest_sel = 0;
        Some(out)
    }

    /// Function names offered for the identifier left of the caret (empty unless it is a
    /// collapsed caret in a formula).
    pub fn suggestions(&self) -> Vec<&'static str> {
        if !self.editing || self.anchor != self.focus {
            return Vec::new();
        }
        autocomplete::suggest(&self.text, self.focus)
    }

    /// Signature hint for the function call the caret is inside, while editing a formula.
    pub fn arg_tooltip(&self) -> Option<super::signature::ArgTooltip> {
        if !self.editing {
            return None;
        }
        super::signature::tooltip(&self.text, self.focus)
    }

    pub fn suggestion_index(&self) -> usize {
        self.suggest_sel
    }

    /// Move the highlight in the function list, wrapping. False when no list is showing.
    pub fn move_suggestion(&mut self, delta: isize) -> bool {
        let n = self.suggestions().len();
        if n == 0 {
            return false;
        }
        self.suggest_sel = (self.suggest_sel as isize + delta).rem_euclid(n as isize) as usize;
        true
    }

    /// Tab: replace the typed prefix with the highlighted name and an opening parenthesis.
    pub fn accept_suggestion(&mut self) -> bool {
        let list = self.suggestions();
        let (Some(name), Some(start)) = (
            list.get(self.suggest_sel),
            autocomplete::token_start(&self.text, self.focus),
        ) else {
            return false;
        };
        let insert = format!("{name}(");
        self.text.replace_range(start..self.focus, &insert);
        let end = start + insert.len();
        self.anchor = end;
        self.focus = end;
        self.point = None;
        self.suggest_sel = 0;
        true
    }

    /// Point mode: a grid click while the buffer is a formula whose caret sits where a
    /// reference is expected (right after `=` or an operator, or on a reference the previous
    /// click inserted) writes `B2` there. `extend` (shift-click or drag) grows the inserted
    /// reference into `B2:C3` from the first cell. Returns false when the click is not a
    /// reference, so the caller commits the edit as usual.
    pub fn point_ref(&mut self, row: u32, col: u32, extend: bool) -> bool {
        if !self.editing || !self.text.starts_with('=') {
            return false;
        }
        let Some((start, end, from_row, from_col)) = self.point_target(extend, (row, col)) else {
            return false;
        };
        self.write_point(start, end, (from_row, from_col), (row, col));
        true
    }

    /// Point mode from the keyboard: in Enter mode an arrow key at an operand position inserts the
    /// reference to the neighbouring cell (starting from the cell being edited) or moves the one
    /// already pointed at; Shift grows it into a range. False in Edit mode or anywhere a
    /// reference is not expected, so the arrow moves the caret instead.
    pub fn point_arrow(&mut self, d_row: i32, d_col: i32, extend: bool) -> bool {
        if !self.editing || self.edit_mode || !self.text.starts_with('=') {
            return false;
        }
        let from = match self.point {
            Some(p) if self.focus == p.end && self.anchor == p.end => (p.end_row, p.end_col),
            _ => (self.row, self.col),
        };
        let step = |at: u32, d: i32, max: u32| (at as i64 + d as i64).clamp(0, max as i64) as u32;
        let to = (step(from.0, d_row, MAX_ROW), step(from.1, d_col, MAX_COL));
        let Some((start, end, from_row, from_col)) = self.point_target(extend, to) else {
            return false;
        };
        self.write_point(start, end, (from_row, from_col), to);
        true
    }

    /// Where a pointed reference goes: `(start, end, anchor row, anchor col)`, or `None` when the
    /// caret is not at an operand position and not on the reference last pointed at.
    fn point_target(&self, extend: bool, to: (u32, u32)) -> Option<(usize, usize, u32, u32)> {
        match self.point {
            Some(p) if self.focus == p.end && self.anchor == p.end => {
                let (r, c) = if extend { (p.row, p.col) } else { to };
                Some((p.start, p.end, r, c))
            }
            _ => {
                if self.anchor != self.focus || !expects_reference(&self.text[..self.focus]) {
                    return None;
                }
                Some((self.focus, self.focus, to.0, to.1))
            }
        }
    }

    /// Replace `start..end` with the reference between two cells and remember it as the one pointed at.
    fn write_point(&mut self, start: usize, end: usize, from: (u32, u32), to: (u32, u32)) {
        let a = CellAddress {
            row: from.0,
            col: from.1,
        };
        let b = CellAddress {
            row: to.0,
            col: to.1,
        };
        let reference = if a == b {
            format_address(&a)
        } else {
            let lo = CellAddress {
                row: a.row.min(b.row),
                col: a.col.min(b.col),
            };
            let hi = CellAddress {
                row: a.row.max(b.row),
                col: a.col.max(b.col),
            };
            format!("{}:{}", format_address(&lo), format_address(&hi))
        };
        self.text.replace_range(start..end, &reference);
        let new_end = start + reference.len();
        self.anchor = new_end;
        self.focus = new_end;
        self.point = Some(PointRef {
            start,
            end: new_end,
            row: from.0,
            col: from.1,
            end_row: to.0,
            end_col: to.1,
        });
    }
}

/// True when a reference may start right after `before` (the formula text left of the caret).
fn expects_reference(before: &str) -> bool {
    matches!(
        before.trim_end().chars().next_back(),
        Some('=' | '+' | '-' | '*' | '/' | '^' | '&' | '(' | ',' | ';' | '<' | '>')
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editing(text: &str) -> CellEditor {
        let mut c = CellEditor::default();
        c.begin(0, 20, 20, text.to_owned(), false);
        c
    }

    #[test]
    fn catches_status_bar_mode_stuck_on_enter_or_edit_while_pointing_or_after_the_edit_ends() {
        // Catches: the status bar saying Enter while a click or arrow has just inserted a reference (Point), saying Point
        // once the caret leaves that reference or typing resumes, F2 not switching Enter and Edit, and a finished edit
        // not going back to Ready.
        let mut c = editing("=SUM(");
        assert_eq!(c.mode(), EditorMode::Enter);
        assert!(c.point_arrow(-1, 0, false));
        assert_eq!(c.mode(), EditorMode::Point);
        c.set_buffer("=SUM(U20+".to_owned(), 9, 9);
        assert_eq!(c.mode(), EditorMode::Enter, "typing an operator ends Point");
        c.toggle_edit_mode();
        assert_eq!(c.mode(), EditorMode::Edit);
        c.cancel();
        assert_eq!(c.mode(), EditorMode::Ready);
        assert_eq!(CellEditor::default().mode().label(), "Ready");
    }

    #[test]
    fn catches_arrows_pointing_in_edit_mode_or_off_an_operand_position() {
        // Catches: arrows inserting references while F2 Edit mode is on, after an operand, or walking off the sheet.
        let mut c = editing("=SUM(");
        assert!(c.point_arrow(-1, 0, false));
        assert_eq!(
            c.text(),
            "=SUM(U20",
            "first arrow starts from the edited cell"
        );
        assert!(c.point_arrow(-1, 0, false));
        assert_eq!(c.text(), "=SUM(U19");
        assert!(c.point_arrow(0, 1, true));
        assert_eq!(c.text(), "=SUM(U19:V19", "shift grows the reference");
        c.toggle_edit_mode();
        assert!(
            !c.point_arrow(1, 0, false),
            "Edit mode: arrows belong to the caret"
        );
        c.toggle_edit_mode();
        c.set_buffer("=A1".to_owned(), 3, 3);
        assert!(
            !c.point_arrow(1, 0, false),
            "after an operand the caret moves"
        );
        let mut top = CellEditor::default();
        top.begin(0, 0, 0, "=".to_owned(), false);
        assert!(top.point_arrow(-1, -1, false));
        assert_eq!(top.text(), "=A1", "clamped at the sheet edge");
    }

    #[test]
    fn catches_point_mode_dropping_the_formula_and_not_replacing_the_previous_click() {
        let mut c = editing("=");
        assert!(c.point_ref(1, 1, false));
        assert_eq!(c.text(), "=B2");
        // A second click replaces the pointed ref rather than appending.
        assert!(c.point_ref(1, 2, false));
        assert_eq!(c.text(), "=C2");
        // Drag grows it into a range from the first cell of the click.
        assert!(c.point_ref(3, 3, true));
        assert_eq!(c.text(), "=C2:D4");
        // Typing an operator ends the pointed ref; the next click inserts after it.
        c.set_buffer("=C2:D4+".to_owned(), 7, 7);
        assert!(c.point_ref(1, 1, false));
        assert_eq!(c.text(), "=C2:D4+B2");
    }

    #[test]
    fn catches_tab_accepting_the_wrong_name_or_dropping_the_paren() {
        let mut c = editing("=1+su");
        assert!(c.move_suggestion(2));
        assert_eq!(c.suggestions()[2], "SUM");
        assert!(c.accept_suggestion());
        assert_eq!(c.text(), "=1+SUM(");
        assert_eq!(c.focus(), 7);
        assert!(!c.accept_suggestion(), "no list after the paren");
    }

    #[test]
    fn catches_point_mode_hijacking_clicks_that_should_commit() {
        assert!(!editing("hello").point_ref(1, 1, false));
        assert!(!editing("=B2").point_ref(1, 1, false));
        assert!(!editing("=SUM(B2)").point_ref(1, 1, false));
        let mut c = editing("=SUM(");
        assert!(c.point_ref(1, 1, false));
        assert_eq!(c.text(), "=SUM(B2");
    }
}
