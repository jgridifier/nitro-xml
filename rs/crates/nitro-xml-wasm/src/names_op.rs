// SPDX-License-Identifier: MIT
//! Name Box and Go To shell ops (#1060): `host-names` (what the list offers), `host-goto` (go to a name or
//! reference) and `host-name-box` (what a typed Name Box entry means). They read the workbook and move the
//! selection; none edits, so none counts toward the dirty state. A new name is written by the loader through
//! the `defineName` edit command, which is the one undo step.

use nitro_xml_xlsx::model::{DefinedName, SheetState};
use nitro_xml_xlsx::names::{
    classify_entry, list_names, range_formula, resolve_listed, resolve_reference, NameBoxEntry,
    NameError, Target,
};
use nitro_xml_xlsx::{address::MAX_COL, address::MAX_ROW, format_range};
use serde_json::{json, Value};
use wasm_bindgen::JsValue;

use crate::handle::{Handle, OoxmlError};
use crate::xlsx::{process_frame, XlsxState};

/// How many recent references Excel's Go To dialog lists: the last four places gone to.
// Excel's Go To history size (unverified offline, per the PR body).
const RECENT_GOTO_MAX: usize = 4;

/// The workbook as names see it: sheet names, which sheets a person can be taken to, and the names.
pub(crate) struct Book {
    pub(crate) sheets: Vec<String>,
    visible: Vec<bool>,
    defined: Vec<DefinedName>,
}

impl XlsxState {
    /// How many ranges the active sheet's selection holds; `None` without an active sheet.
    fn selection_range_count(&self) -> Option<usize> {
        let sheet = self.sheet_ref(self.active)?;
        Some(sheet.view.selection.as_ref().map_or(1, |s| s.ranges.len()))
    }

    /// Push a reference that was gone to onto the front of Go To's list: no duplicates, at most `RECENT_GOTO_MAX`.
    fn remember_goto(&mut self, reference: String) {
        push_recent(&mut self.recent_goto, reference);
    }

    /// Read from the edit session when one is open (it holds names defined or undone since the file opened).
    pub(crate) fn name_book(&self) -> Book {
        match &self.edit {
            Some(edit) => {
                let host = edit.host();
                Book {
                    sheets: host.sheets.iter().map(|s| s.name.clone()).collect(),
                    visible: host
                        .sheets
                        .iter()
                        .map(|s| s.state == SheetState::Visible)
                        .collect(),
                    defined: host.workbook.defined_names.clone(),
                }
            }
            None => Book {
                sheets: self
                    .workbook
                    .sheets
                    .iter()
                    .map(|s| s.name.clone())
                    .collect(),
                visible: self
                    .workbook
                    .sheets
                    .iter()
                    .map(|s| s.state == SheetState::Visible)
                    .collect(),
                defined: self.workbook.defined_names.clone(),
            },
        }
    }
}

fn refuse(e: NameError) -> JsValue {
    JsValue::from(OoxmlError::with_code(e.code, e.message))
}

impl Handle {
    /// `None` for ops that are not the Name Box's.
    pub(crate) fn names_op(&mut self, op: &str, arg: &str) -> Option<Result<String, JsValue>> {
        if !matches!(op, "host-names" | "host-goto" | "host-name-box") {
            return None;
        }
        Some(self.names_op_inner(op, arg))
    }

    fn names_op_inner(&mut self, op: &str, arg: &str) -> Result<String, JsValue> {
        let Some(x) = self.xlsx.as_ref() else {
            return Err(JsValue::from(OoxmlError::with_code(
                "unsupported",
                "named ranges exist only in spreadsheets",
            )));
        };
        let book = x.name_book();
        let active = x.active as u32;
        match op {
            "host-names" => Ok(names_json(&book, &x.recent_goto).to_string()),
            "host-goto" => {
                let target = go_target(&book, active, arg)?;
                self.go_to(&book, &target)
            }
            _ => match classify_entry(&book.sheets, &book.defined, active, arg).map_err(refuse)? {
                NameBoxEntry::Goto(target) => self.go_to(&book, &target),
                NameBoxEntry::Define(name) => {
                    let formula = self.selection_formula(&book)?;
                    Ok(json!({ "action": "define", "name": name, "formula": formula }).to_string())
                }
            },
        }
    }

    /// `Sheet!$B$2:$B$13` for the one range selected.
    pub(crate) fn selection_formula(&self, book: &Book) -> Result<String, JsValue> {
        let x = self.xlsx.as_ref().ok_or_else(no_sheet)?;
        let target = x.selection_target();
        if x.selection_range_count().ok_or_else(no_sheet)? > 1 {
            return Err(JsValue::from(OoxmlError::with_code(
                "multi_selection",
                "That command cannot be used on multiple selections.",
            )));
        }
        let range = nitro_xml_xlsx::address::parse_range(&target.range)
            .ok_or_else(|| refuse(reference_invalid()))?;
        let sheet = book
            .sheets
            .get(target.sheet as usize)
            .ok_or_else(no_sheet)?;
        Ok(range_formula(sheet, &range))
    }

    /// Switch to the target's sheet, select its range with the first cell active, and scroll it into view.
    fn go_to(&mut self, book: &Book, target: &Target) -> Result<String, JsValue> {
        if !book
            .visible
            .get(target.sheet as usize)
            .copied()
            .unwrap_or(false)
        {
            return Err(refuse(reference_invalid()));
        }
        let (range, sheet) = (&target.range, target.sheet);
        let current = self.xlsx.as_ref().map(|x| x.active).ok_or_else(no_sheet)?;
        if current != sheet as usize {
            self.shell_action("sheet", &sheet.to_string())?;
        }
        self.shell_action("select", &format_range(range))?;
        let x = self.xlsx.as_mut().ok_or_else(no_sheet)?;
        // A whole column keeps the rows on screen, a whole row the columns.
        x.remember_goto(range_formula(&book.sheets[sheet as usize], range));
        let (top, left) = x.visible_top_left();
        let whole_rows = range.start.col == 0 && range.end.col == MAX_COL;
        let whole_cols = range.start.row == 0 && range.end.row == MAX_ROW;
        let row = if whole_cols { top } else { range.start.row };
        let col = if whole_rows { left } else { range.start.col };
        x.scroll_to_cell(row, col);
        process_frame(self);
        // The chrome changes those actions made were spent when they were taken, and their answers dropped; the
        // reply to `ui` carries the whole chrome as it stands (the Name Box shows the name the target is).
        self.invalidate_chrome_delta();
        let ui = self.shell_action("ui", "")?;
        let mut out: Value = serde_json::from_str(&ui)
            .map_err(|e| JsValue::from(OoxmlError::with_code("goto_failed", e.to_string())))?;
        if let Some(m) = out.as_object_mut() {
            m.insert("action".into(), json!("goto"));
            m.insert("sheet".into(), json!(sheet));
            m.insert("sheetName".into(), json!(book.sheets[sheet as usize]));
            m.insert("ref".into(), json!(format_range(range)));
            m.insert(
                "recent".into(),
                json!(self.xlsx.as_ref().map(|x| x.recent_goto.clone())),
            );
        }
        Ok(out.to_string())
    }
}

fn push_recent(list: &mut Vec<String>, reference: String) {
    list.retain(|r| *r != reference);
    list.insert(0, reference);
    list.truncate(RECENT_GOTO_MAX);
}

fn reference_invalid() -> NameError {
    NameError {
        code: "reference_invalid",
        message: nitro_xml_xlsx::names::REFERENCE_INVALID.to_owned(),
    }
}

fn no_sheet() -> JsValue {
    JsValue::from(OoxmlError::with_code("no_document", "no active sheet"))
}

/// A listed name picked exactly (`{"name":..,"sheet":null|n}`), or text as typed into Go To.
fn go_target(book: &Book, active: u32, arg: &str) -> Result<Target, JsValue> {
    if arg.starts_with('{') {
        let v: Value = serde_json::from_str(arg)
            .map_err(|e| JsValue::from(OoxmlError::with_code("bad_argument", e.to_string())))?;
        let bad = || {
            JsValue::from(OoxmlError::with_code(
                "bad_argument",
                "host-goto: expected {name, sheet}",
            ))
        };
        let name = v.get("name").and_then(Value::as_str).ok_or_else(bad)?;
        let scope = match v.get("sheet") {
            Some(Value::Null) => None,
            Some(s) => Some(
                s.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(bad)?,
            ),
            None => return Err(bad()),
        };
        return resolve_listed(&book.sheets, &book.defined, name, scope).map_err(refuse);
    }
    resolve_reference(&book.sheets, &book.defined, active, arg).map_err(refuse)
}

fn names_json(book: &Book, recent: &[String]) -> Value {
    let list: Vec<Value> = list_names(&book.sheets, &book.defined)
        .into_iter()
        .map(|n| {
            json!({
                "name": n.name,
                "ref": n.refers_to,
                "scope": n.scope.map_or("Workbook".to_owned(), |s| book.sheets[s as usize].clone()),
                "sheet": n.scope,
            })
        })
        .collect();
    json!({ "names": list, "recent": recent })
}

#[cfg(test)]
mod recent_tests {
    use super::*;

    #[test]
    fn a_repeat_moves_to_the_front_and_the_oldest_falls_off() {
        // Catches: a repeated Go To listing twice, or the fifth reference growing the list past Excel's four
        let mut l = Vec::new();
        for r in ["A", "B", "C", "D", "B", "E"] {
            push_recent(&mut l, r.to_owned());
        }
        assert_eq!(l, ["E", "B", "D", "C"]);
    }
}
