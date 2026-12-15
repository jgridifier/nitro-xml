// SPDX-License-Identifier: MIT
//! `host-range-occupied`: whether a drag-drop of cells would cover data. The arguments are strict JSON
//! (`{"sheet": n, "range": "D2:E3", "skip": "B2:C3"?}`): `skip` is the block a move takes along, whose cells do not
//! count. Anything else is refused with `bad_argument`, never defaulted. Nothing is edited.

use nitro_xml_xlsx::parse_range;
use serde_json::{json, Value};
use wasm_bindgen::JsValue;

use crate::handle::{Handle, OoxmlError};

fn refuse(code: &'static str, message: impl Into<String>) -> JsValue {
    JsValue::from(OoxmlError::with_code(code, message.into()))
}

fn bad(message: impl Into<String>) -> JsValue {
    refuse("bad_argument", message)
}

impl Handle {
    /// `None` for ops that are not the clipboard's.
    pub(crate) fn clip_op(&mut self, op: &str, arg: &str) -> Option<Result<String, JsValue>> {
        (op == "host-range-occupied").then(|| self.range_occupied_inner(arg))
    }

    fn range_occupied_inner(&mut self, arg: &str) -> Result<String, JsValue> {
        let spec: Value =
            serde_json::from_str(arg).map_err(|e| bad(format!("range-occupied: {e}")))?;
        let obj = spec
            .as_object()
            .ok_or_else(|| bad("the argument must be an object"))?;
        if let Some(k) = obj
            .keys()
            .find(|k| !matches!(k.as_str(), "sheet" | "range" | "skip"))
        {
            return Err(bad(format!("unknown field `{k}`")));
        }
        let sheet = obj
            .get("sheet")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| bad("`sheet` must be a non-negative integer"))?;
        let range_of = |key: &str, text: &Value| {
            text.as_str()
                .and_then(parse_range)
                .ok_or_else(|| bad(format!("`{key}` must be a cell range")))
        };
        let range = range_of(
            "range",
            obj.get("range").ok_or_else(|| bad("missing `range`"))?,
        )?;
        let skip = obj.get("skip").map(|s| range_of("skip", s)).transpose()?;
        let bytes = std::sync::Arc::clone(&self.bytes);
        let xlsx = self
            .xlsx
            .as_mut()
            .ok_or_else(|| refuse("unsupported", "range-occupied is for spreadsheets"))?;
        xlsx.ensure_edit(&bytes)
            .map_err(|e| refuse("open_failed", e))?;
        let edit = xlsx
            .edit
            .as_ref()
            .ok_or_else(|| refuse("no_document", "not opened for editing"))?;
        let occupied =
            nitro_xml_xlsx::edit::paste_cells::occupied(edit.host(), sheet, &range, skip.as_ref())
                .map_err(|e| refuse("bad_argument", e.to_string()))?;
        Ok(json!({ "action": "range-occupied", "occupied": occupied }).to_string())
    }
}
