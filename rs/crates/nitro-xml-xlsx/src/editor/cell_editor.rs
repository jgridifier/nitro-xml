// SPDX-License-Identifier: MIT
//! In-cell / formula-bar edit buffer. Key handling uses the #55 text surface
//! in the wasm host; this type only stores the buffer those keys update and
//! the address a commit writes with `setCellInput`.

use super::autocomplete;
use crate::address::format_address;
use crate::model::CellAddress;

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
    /// Highlighted row of the function-name list.
    suggest_sel: usize,
}

#[derive(Debug, Clone, Copy)]
struct PointRef {
    start: usize,
    end: usize,
    row: u32,
    col: u32,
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

    /// Start editing `text` (existing cell text, or the character that replaced it).
    pub fn begin(&mut self, sheet: u32, row: u32, col: u32, text: String) {
        let end = text.len();
        self.editing = true;
        self.sheet = sheet;
        self.row = row;
        self.col = col;
        self.text = text;
        self.anchor = end;
        self.focus = end;
        self.point = None;
        self.suggest_sel = 0;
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
    }

    pub fn cancel(&mut self) {
        self.editing = false;
        self.text.clear();
        self.anchor = 0;
        self.focus = 0;
        self.point = None;
        self.suggest_sel = 0;
    }

    /// Leave edit mode and return the text to commit with `setCellInput`.
    pub fn take_commit(&mut self) -> Option<(u32, u32, u32, String)> {
        if !self.editing {
            return None;
        }
        let out = (self.sheet, self.row, self.col, self.text.clone());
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
        let (start, end, from_row, from_col) = match self.point {
            Some(p) if self.focus == p.end && self.anchor == p.end => {
                let (r, c) = if extend { (p.row, p.col) } else { (row, col) };
                (p.start, p.end, r, c)
            }
            _ => {
                if self.anchor != self.focus || !expects_reference(&self.text[..self.focus]) {
                    return false;
                }
                (self.focus, self.focus, row, col)
            }
        };
        let a = CellAddress {
            row: from_row,
            col: from_col,
        };
        let b = CellAddress { row, col };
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
            row: from_row,
            col: from_col,
        });
        true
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
        c.begin(0, 20, 20, text.to_owned());
        c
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
