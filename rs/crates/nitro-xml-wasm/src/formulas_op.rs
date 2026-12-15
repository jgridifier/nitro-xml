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
