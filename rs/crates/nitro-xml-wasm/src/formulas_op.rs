// SPDX-License-Identifier: MIT
//! Shell ops of the Formulas tab, read by the lazy `xlsx-formulas.js`:
//! `host-functions` (the Insert Function dialog's list: categories, names and syntax lines),
//! `host-insert-function` (its OK: `NAME(` at the caret of the cell being edited, or a new formula in the
//! active cell) and `host-selection-formula` (`Sheet1!$A$1:$B$2` for the selection, which Define Name offers).

use serde_json::json;
use wasm_bindgen::JsValue;

use crate::handle::{Handle, OoxmlError};

fn refuse(code: &'static str, message: impl Into<String>) -> JsValue {
    JsValue::from(OoxmlError::with_code(code, message.into()))
}

impl Handle {
    /// `None` for ops that are not the Formulas tab's.
    pub(crate) fn formulas_op(&mut self, op: &str, arg: &str) -> Option<Result<String, JsValue>> {
        matches!(
            op,
            "host-functions" | "host-insert-function" | "host-selection-formula"
        )
        .then(|| self.formulas_inner(op, arg))
    }

    fn formulas_inner(&mut self, op: &str, arg: &str) -> Result<String, JsValue> {
        if self.xlsx.is_none() {
            return Err(refuse(
                "unsupported",
                "the Formulas tab is for spreadsheets",
            ));
        }
        match op {
            "host-functions" => {
                Ok(nitro_xml_xlsx::editor::function_catalog::catalog_json().to_string())
            }
            "host-selection-formula" => {
                let book = self.xlsx.as_ref().map(|x| x.name_book());
                let book = book.ok_or_else(|| refuse("no_document", "no spreadsheet"))?;
                let formula = self.selection_formula(&book)?;
                Ok(json!({ "formula": formula }).to_string())
            }
            _ => {
                if self.editor.read_only() {
                    return Err(refuse("read_only", "this workbook is read-only"));
                }
                let xlsx = self
                    .xlsx
                    .as_mut()
                    .ok_or_else(|| refuse("no_document", "no spreadsheet"))?;
                xlsx.ensure_edit(&self.bytes)
                    .map_err(|e| refuse("open_failed", e))?;
                xlsx.insert_function_call(arg)
                    .map_err(|e| refuse("unknown_function", e))?;
                crate::xlsx::process_frame(self);
                Ok(self.chrome_payload(false))
            }
        }
    }
}

/// `host-trace` (`precedents`, `dependents` or `remove`): the arrows, one level further with each press. Answers
/// `{"added": n}`; 0 means there is nothing further.
/// `host-evaluate` (`start`, `step`, `restart` or `close`): Evaluate Formula, as
/// `{"cell", "before", "part", "after", "done"}`.
impl Handle {
    pub(crate) fn auditing_op(&mut self, op: &str, arg: &str) -> Option<Result<String, JsValue>> {
        matches!(op, "host-trace" | "host-evaluate").then(|| self.auditing_inner(op, arg))
    }

    fn auditing_inner(&mut self, op: &str, arg: &str) -> Result<String, JsValue> {
        // A press that selected the cell must act first.
        if self.xlsx.is_some() && self.events.len() > 0 {
            crate::xlsx::process_frame(self);
        }
        let bytes = std::sync::Arc::clone(&self.bytes);
        let x = self
            .xlsx
            .as_mut()
            .ok_or_else(|| refuse("unsupported", "the Formulas tab is for spreadsheets"))?;
        x.ensure_edit(&bytes)
            .map_err(|e| refuse("open_failed", e))?;
        let target = x.selection_target();
        let at = nitro_xml_xlsx::model::CellAddress {
            row: target.row,
            col: target.col,
        };
        let host = x
            .edit
            .as_ref()
            .map(|e| e.host())
            .ok_or_else(|| refuse("no_document", "no edit session"))?;
        if op == "host-trace" {
            if arg == "remove" {
                x.trace.clear();
                crate::xlsx::process_frame(self);
                return Ok(json!({ "added": 0 }).to_string());
            }
            if !matches!(arg, "precedents" | "dependents") {
                return Err(refuse(
                    "bad_argument",
                    "trace precedents, dependents or remove",
                ));
            }
            let engine = nitro_xml_xlsx::editor::link_graph(host);
            let added = x
                .trace
                .extend(host, &engine, target.sheet, at, arg == "precedents");
            crate::xlsx::process_frame(self);
            return Ok(json!({ "added": added }).to_string());
        }
        match arg {
            "close" => {
                x.evaluation = None;
                return Ok("{}".into());
            }
            "start" => {
                let hidden = (x.edit.as_ref())
                    .is_some_and(|e| e.hides_formula(target.sheet, target.row, target.col));
                if hidden {
                    return Err(refuse(
                        "sheet_protected",
                        "This cell's formula is hidden. To see it, unprotect the sheet (Review > Unprotect Sheet).",
                    ));
                }
                x.evaluation = nitro_xml_xlsx::editor::evaluation(host, target.sheet, at);
            }
            "step" | "restart" => {}
            _ => {
                return Err(refuse(
                    "bad_argument",
                    "evaluate start, step, restart or close",
                ))
            }
        }
        let cell = nitro_xml_xlsx::format_address(&at);
        let sheet = host
            .sheets
            .get(target.sheet as usize)
            .map_or("", |s| s.name.as_str());
        let cell = format!("{sheet}!{cell}");
        let Some(e) = x.evaluation.as_mut() else {
            return Err(refuse(
                "no_formula",
                "The active cell must contain a formula.",
            ));
        };
        match arg {
            "step" => e.step(),
            "restart" => e.restart(),
            _ => {}
        }
        let now = e.shown();
        Ok(json!({
            "cell": cell, "before": now.before, "part": now.part, "after": now.after, "done": now.done,
        })
        .to_string())
    }
}
