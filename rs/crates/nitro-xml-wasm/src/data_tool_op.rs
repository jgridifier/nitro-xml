// SPDX-License-Identifier: MIT
//! `host-data-tool`: what the Data Tools and What-If dialogs ask before they change anything (#1466). `arg` is
//! `{"tool": "duplicates" | "split" | "subtotal" | "goal-seek" | "selection" | "pivot" | "pivot-items" | "pivot-cell" |
//! "pivot-source" | "slicer-source", ...}`; the cells come from the selection unless the
//! dialog names them. The answers are the engine's plans, so the dialog's counts and previews are what the command
//! (`removeDuplicates`, `textToColumns`, `subtotal`, `createDataTable`) then does.

use nitro_xml_xlsx::address::parse_address;
use nitro_xml_xlsx::edit::data_tools::{duplicates_json, split_json};
use nitro_xml_xlsx::edit::pivots::{cell_json, items_json, pivot_json, suggest_json};
use nitro_xml_xlsx::edit::slicers::source_json;
use nitro_xml_xlsx::edit::subtotal::subtotal_json;
use serde_json::{json, Value};
use wasm_bindgen::JsValue;

use crate::handle::{xlsx_edit_error, Handle, OoxmlError};
use crate::xlsx::{process_frame, XlsxState};

fn refuse(code: &'static str, message: impl Into<String>) -> JsValue {
    JsValue::from(OoxmlError::with_code(code, message.into()))
}

impl Handle {
    pub(crate) fn data_tool_op(&mut self, arg: &str) -> Result<String, JsValue> {
        // A press that selected the cells must act first.
        if self.xlsx.is_some() && self.events.len() > 0 {
            process_frame(self);
        }
        let bytes = std::sync::Arc::clone(&self.bytes);
        let read_only = self.editor.read_only();
        let x = self
            .xlsx
            .as_mut()
            .ok_or_else(|| refuse("unsupported", "data tools exist only in spreadsheets"))?;
        if read_only {
            return Err(refuse("read_only", "editing is disabled"));
        }
        x.ensure_edit(&bytes)
            .map_err(|e| refuse("open_failed", e))?;
        x.data_tool(arg)
            .map(|v| v.to_string())
            .map_err(xlsx_edit_error)
    }
}

impl XlsxState {
    fn data_tool(&mut self, arg: &str) -> Result<Value, String> {
        let mut args: Value =
            serde_json::from_str(arg).map_err(|e| format!("bad_argument: not valid JSON: {e}"))?;
        let target = self.selection_target();
        let map = args
            .as_object_mut()
            .ok_or_else(|| "bad_argument: expected a JSON object".to_string())?;
        for (key, value) in [
            ("row", json!(target.row)),
            ("col", json!(target.col)),
            ("range", json!(target.range)),
        ] {
            map.entry(key).or_insert(value);
        }
        let sheet = target.sheet;
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        let answer = match args.get("tool").and_then(Value::as_str) {
            Some("selection") => Ok(json!({ "range": target.range })),
            Some("duplicates") => duplicates_json(edit.host(), sheet, &args),
            Some("subtotal") => subtotal_json(edit.host(), sheet, &args),
            Some("split") => split_json(edit.host(), sheet, &args),
            Some("pivot") => pivot_json(edit.host(), sheet, &args),
            Some("pivot-items") => items_json(edit.host(), sheet, &args),
            Some("pivot-source") => suggest_json(edit.host(), sheet, &args),
            Some("slicer-source") => Ok(source_json(edit.host(), sheet, target.row, target.col)),
            Some("pivot-cell") => {
                let at = |key: &str| args.get(key).and_then(Value::as_u64).unwrap_or(0) as u32;
                let cell = cell_json(edit.host(), sheet, at("row"), at("col"));
                Ok(cell.unwrap_or_else(|| json!({})))
            }
            Some("goal-seek") => {
                let cell = |key: &str| {
                    args.get(key)
                        .and_then(Value::as_str)
                        .and_then(|s| parse_address(&s.trim().replace('$', "").to_uppercase()))
                        .ok_or_else(|| "bad_reference: Reference is not valid.".to_string())
                };
                let (goal, input) = (cell("goal")?, cell("input")?);
                let to = args
                    .get("target")
                    .and_then(Value::as_f64)
                    .ok_or_else(|| "bad_argument: The target must be a number.".to_string())?;
                edit.goal_seek(sheet, goal, to, input).map(|f| {
                    json!({
                        "input": f.input, "value": f.value, "reached": f.reached,
                        "row": input.row, "col": input.col,
                    })
                })
            }
            _ => return Err("bad_argument: unknown data tool".into()),
        }
        .map_err(|e| e.to_string())?;
        let mut answer = answer;
        answer["sheet"] = json!(sheet);
        for (key, value) in [("row", target.row), ("col", target.col)] {
            if answer.get(key).is_none() {
                answer[key] = json!(value);
            }
        }
        Ok(answer)
    }
}
