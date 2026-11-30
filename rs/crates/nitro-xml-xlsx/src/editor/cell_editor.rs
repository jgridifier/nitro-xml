// SPDX-License-Identifier: MIT
//! In-cell / formula-bar edit buffer. Key handling uses the #55 text surface
//! in the wasm host; this type only stores the buffer those keys update and
//! the address a commit writes with `setCellInput`.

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
    }

    /// Replace the buffer after a text-surface key. Offsets are UTF-8 bytes.
    pub fn set_buffer(&mut self, text: String, anchor: usize, focus: usize) {
        let len = text.len();
        self.text = text;
        self.anchor = anchor.min(len);
        self.focus = focus.min(len);
        self.editing = true;
        self.point = None;
    }

    pub fn cancel(&mut self) {
        self.editing = false;
        self.text.clear();
        self.anchor = 0;
        self.focus = 0;
        self.point = None;
    }

    /// Leave edit mode and return the text to commit with `setCellInput`.
    pub fn take_commit(&mut self) -> Option<(u32, u32, u32, String)> {
        if !self.editing {
            return None;
        }
        let out = (self.sheet, self.row, self.col, self.text.clone());
        self.editing = false;
        self.point = None;
        Some(out)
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
    fn catches_point_mode_hijacking_clicks_that_should_commit() {
        assert!(!editing("hello").point_ref(1, 1, false));
        assert!(!editing("=B2").point_ref(1, 1, false));
        assert!(!editing("=SUM(B2)").point_ref(1, 1, false));
        let mut c = editing("=SUM(");
        assert!(c.point_ref(1, 1, false));
        assert_eq!(c.text(), "=SUM(B2");
    }
}
