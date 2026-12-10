// SPDX-License-Identifier: MIT
//! Shell ops behind the cell right-click menu (#1248). All three read the workbook as the edit session holds it
//! and change nothing: `host-autocomplete` (the Pick From Drop-down List entries), `host-name-defaults` (what the
//! New Name dialog opens with) and `host-link` (the link on the active cell, for Edit Link and Open Link).
//! The edits themselves are the `defineName`, `setHyperlink` and `removeHyperlink` commands.

use nitro_xml_xlsx::autocomplete::autocomplete_values;
use nitro_xml_xlsx::edit::hyperlink_edit::link_json;
use nitro_xml_xlsx::model::{ActiveWorksheet, DumpCellValue};
use nitro_xml_xlsx::names::suggest_name;
use serde_json::{json, Value};
use wasm_bindgen::JsValue;

use crate::handle::{Handle, OoxmlError};

fn refuse(code: &'static str, message: impl Into<String>) -> JsValue {
    JsValue::from(OoxmlError::with_code(code, message.into()))
}

/// The text of the cell at `(row, col)`, `None` for a blank, a number or any other kind of value.
fn text_at(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<String> {
    sheet
        .cells
        .iter()
        .find(|c| c.row == row && c.col == col)
        .and_then(|c| match &c.value {
            DumpCellValue::String(s) if !s.trim().is_empty() => Some(s.to_string()),
            _ => None,
        })
}

impl Handle {
    /// `None` for ops that are not the cell menu's.
    pub(crate) fn cell_menu_op(&mut self, op: &str, _arg: &str) -> Option<Result<String, JsValue>> {
        matches!(op, "host-autocomplete" | "host-name-defaults" | "host-link")
            .then(|| self.cell_menu_op_inner(op))
    }

    fn cell_menu_op_inner(&mut self, op: &str) -> Result<String, JsValue> {
        let bytes = std::sync::Arc::clone(&self.bytes);
        let x = self
            .xlsx
            .as_mut()
            .ok_or_else(|| refuse("unsupported", "The cell menu exists only in spreadsheets."))?;
        // The full sheet, never the lazily loaded window.
        x.ensure_edit(&bytes)
            .map_err(|e| refuse("open_failed", e))?;
        let target = x.selection_target();
        let host = x
            .edit
            .as_ref()
            .map(|e| e.host())
            .ok_or_else(|| refuse("no_document", "no edit session"))?;
        let sheet = host
            .sheets
            .get(target.sheet as usize)
            .ok_or_else(|| refuse("no_document", "no active sheet"))?;
        match op {
            "host-autocomplete" => Ok(json!({
                "sheet": target.sheet,
                "row": target.row,
                "col": target.col,
                "items": autocomplete_values(sheet, target.row, target.col),
            })
            .to_string()),
            "host-link" => {
                let mut out = link_json(host, target.sheet, target.row, target.col)
                    .map_err(|e| refuse("link_read_failed", e.to_string()))?;
                if let Some(m) = out.as_object_mut() {
                    m.insert("sheet".into(), json!(target.sheet));
                    m.insert("row".into(), json!(target.row));
                    m.insert("col".into(), json!(target.col));
                    m.insert("text".into(), json!(text_at(sheet, target.row, target.col)));
                    m.insert(
                        "sheets".into(),
                        json!(host
                            .sheets
                            .iter()
                            .map(|s| s.name.clone())
                            .collect::<Vec<_>>()),
                    );
                }
                Ok(out.to_string())
            }
            _ => {
                let first =
                    nitro_xml_xlsx::address::parse_range(&target.range).ok_or_else(|| {
                        refuse("bad_selection", format!("selection `{}`", target.range))
                    })?;
                let (row, col) = (first.start.row, first.start.col);
                // Excel offers the label to the left of the selection, else the one above it.
                let label = col
                    .checked_sub(1)
                    .and_then(|c| text_at(sheet, row, c))
                    .or_else(|| row.checked_sub(1).and_then(|r| text_at(sheet, r, col)));
                let book = self
                    .xlsx
                    .as_ref()
                    .map(|x| x.name_book())
                    .ok_or_else(|| refuse("no_document", "no spreadsheet"))?;
                let refers_to = self.selection_formula(&book)?;
                let name: Value = json!(label.as_deref().and_then(suggest_name));
                Ok(json!({
                    "refersTo": format!("={refers_to}"),
                    "name": name,
                    "activeSheet": target.sheet,
                    "sheets": book.sheets,
                })
                .to_string())
            }
        }
    }
}
