// SPDX-License-Identifier: MIT
//! Shell ops of the error-checking smart tag, read by the lazy `xlsx-error-check.js`:
//! `host-error-check` (what, if anything, flags the active cell, with the menu's heading, hover text and fixes)
//! and `error-check-fix` (a fix or Ignore Error, `{"fix": id, "row", "col"}`, applied to every cell of the
//! selection flagged for the same reason as the tag's cell, as one undo step; Ignore Error is not an undo step).
//! The fix is deliberately not named `host-...`: the worker treats every `host-` op as a read that leaves the
//! document clean (`shell_op_edits`), and a fix must make the document dirty so that a save writes it.
//!
//! The check reads the viewer's model, the one the painter marks cells from, so the tag and the green triangle
//! never disagree. A fix runs on the edit session's full sheet.

use nitro_xml_xlsx::error_check::{check, Finding};
use nitro_xml_xlsx::format_address;
use nitro_xml_xlsx::model::CellAddress;
use serde_json::{json, Value};
use wasm_bindgen::JsValue;

use crate::handle::{Handle, OoxmlError};
use crate::xlsx::process_frame;

fn refuse(code: &'static str, message: impl Into<String>) -> JsValue {
    JsValue::from(OoxmlError::with_code(code, message.into()))
}

fn finding_json(f: &Finding) -> Value {
    let kind = match f {
        Finding::NumberAsText => "numberAsText",
        Finding::Inconsistent { .. } => "inconsistentFormula",
        Finding::Error(_) => "errorValue",
    };
    let fixes: Vec<Value> = f
        .fixes()
        .iter()
        .map(|x| json!({ "id": x.id, "label": x.label }))
        .collect();
    json!({
        "kind": kind,
        "rule": f.rule().attr(),
        "heading": f.heading(),
        "detail": f.detail(),
        "fixes": fixes,
    })
}

impl Handle {
    /// `None` for ops that are not the error-check tag's.
    pub(crate) fn error_check_op(
        &mut self,
        op: &str,
        arg: &str,
    ) -> Option<Result<String, JsValue>> {
        matches!(op, "host-error-check" | "error-check-fix")
            .then(|| self.error_check_inner(op, arg))
    }

    fn error_check_inner(&mut self, op: &str, arg: &str) -> Result<String, JsValue> {
        if self.xlsx.is_none() {
            return Err(refuse("unsupported", "error checking is for spreadsheets"));
        }
        if op == "host-error-check" {
            self.error_check_read()
        } else {
            self.error_check_fix(arg)
        }
    }

    fn error_check_read(&mut self) -> Result<String, JsValue> {
        let x = self
            .xlsx
            .as_mut()
            .ok_or_else(|| refuse("no_document", "no spreadsheet"))?;
        let target = x.selection_target();
        let sheet = x
            .sheet_mut(x.active)
            .ok_or_else(|| refuse("no_document", "no active sheet"))?;
        sheet.ensure_cell_pos();
        let sheet = &*sheet;
        let get = |r: u32, c: u32| sheet.find_cell_pos(r, c).and_then(|i| sheet.cells.get(i));
        let (row, col) = (target.row, target.col);
        Ok(match check(&sheet.ignored_errors, &get, row, col) {
            Some(f) => json!({
                "sheet": target.sheet,
                "row": row,
                "col": col,
                "cell": format_address(&CellAddress { row, col }),
                "finding": finding_json(&f),
            }),
            None => json!({ "sheet": target.sheet, "row": row, "col": col, "finding": null }),
        }
        .to_string())
    }

    fn error_check_fix(&mut self, arg: &str) -> Result<String, JsValue> {
        if self.editor.read_only() {
            return Err(refuse("read_only", "this workbook is read-only"));
        }
        let bad = |m: String| refuse("bad_argument", m);
        let v: Value = serde_json::from_str(arg)
            .map_err(|e| bad(format!("error-check-fix: not valid JSON: {e}")))?;
        let field = |k: &str| -> Result<&Value, JsValue> {
            v.get(k)
                .ok_or_else(|| bad(format!("error-check-fix: `{k}` is required")))
        };
        let fix = field("fix")?
            .as_str()
            .ok_or_else(|| bad("`fix` must be a string".into()))?
            .to_owned();
        let index = |k: &str| -> Result<u32, JsValue> {
            field(k)?
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| bad(format!("`{k}` must be a cell index")))
        };
        let (row, col) = (index("row")?, index("col")?);
        let x = self
            .xlsx
            .as_mut()
            .ok_or_else(|| refuse("no_document", "no spreadsheet"))?;
        x.ensure_edit(&self.bytes)
            .map_err(|e| refuse("open_failed", e))?;
        let failed = |e: String| refuse("error_check_failed", e);
        let found = x.error_findings().map_err(failed)?;
        let tag = found
            .iter()
            .find(|(r, c, _)| (*r, *c) == (row, col))
            .map(|(_, _, f)| f.clone())
            .ok_or_else(|| {
                refuse(
                    "error_check_stale",
                    format!(
                        "{} is not flagged any more.",
                        format_address(&CellAddress { row, col })
                    ),
                )
            })?;
        match fix.as_str() {
            "convertToNumber" => {
                let cells: Vec<(u32, u32)> = found
                    .iter()
                    .filter(|(_, _, f)| *f == Finding::NumberAsText)
                    .map(|(r, c, _)| (*r, *c))
                    .collect();
                x.error_convert_to_number(&cells).map_err(failed)?;
            }
            "copyFormulaAbove" | "copyFormulaLeft" => {
                x.error_copy_formula(row, col, fix == "copyFormulaAbove")
                    .map_err(failed)?;
            }
            "ignore" => {
                let rule = tag.rule();
                let cells: Vec<(u32, u32)> = found
                    .iter()
                    .filter(|(_, _, f)| f.rule() == rule)
                    .map(|(r, c, _)| (*r, *c))
                    .collect();
                x.error_ignore(rule, &cells).map_err(failed)?;
            }
            other => return Err(bad(format!("unknown error-check fix `{other}`"))),
        }
        process_frame(self);
        self.refresh_formula_bar();
        self.invalidate_chrome_delta();
        Ok(self.chrome_payload(false))
    }
}
