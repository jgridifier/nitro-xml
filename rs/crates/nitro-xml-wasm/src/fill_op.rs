// SPDX-License-Identifier: MIT
//! Fill-handle host ops (#1194): `host-fill-doubleclick` fills down to the end of the data next to the selection
//! (one undo step), `host-fill-last` says which fill the Auto Fill Options button belongs to, and `host-fill-option`
//! (`series` | `copy` | `formats` | `noformats`) re-does that fill in another mode: the fill is undone and made again,
//! so the drag and the re-do are one undo step in all. `host-fill-series` is Home > Fill > Series...: the dialog's
//! answers (`axis`, `type`, `dateUnit`, `step`, `stop`) become one `fillSeries` over the selection. The rules (extent, patterns, modes) are the engine's; a refusal
//! travels as an error with the engine's code and sentence, never a silent no-op.

use serde_json::{json, Value};
use wasm_bindgen::JsValue;

use crate::handle::{xlsx_edit_error, Handle, OoxmlError};
use crate::xlsx::process_frame;

fn refuse(code: &'static str, message: impl Into<String>) -> JsValue {
    JsValue::from(OoxmlError::with_code(code, message.into()))
}

impl Handle {
    /// `None` for ops that are not the fill handle's.
    pub(crate) fn fill_op(&mut self, op: &str, arg: &str) -> Option<Result<String, JsValue>> {
        matches!(
            op,
            "host-fill-last" | "host-fill-doubleclick" | "host-fill-option" | "host-fill-series"
        )
        .then(|| self.fill_inner(op, arg))
    }

    fn fill_inner(&mut self, op: &str, arg: &str) -> Result<String, JsValue> {
        if self.xlsx.is_none() {
            return Err(refuse(
                "unsupported",
                "the fill handle exists only in spreadsheets",
            ));
        }
        // Pointer events flushed just before this op (the press that selected the cell) must act first.
        if self.events.len() > 0 {
            process_frame(self);
        }
        let bytes = std::sync::Arc::clone(&self.bytes);
        let x = self
            .xlsx
            .as_mut()
            .ok_or_else(|| refuse("no_document", "not opened"))?;
        if op == "host-fill-last" {
            // The active sheet rides along: the Series dialog names it in its command.
            return Ok(
                json!({ "action": "fill-last", "fill": x.last_fill_json(), "sheet": x.active })
                    .to_string(),
            );
        }
        if self.editor.read_only() {
            return Err(refuse("read_only", "editing is disabled"));
        }
        x.ensure_edit(&bytes)
            .map_err(|e| refuse("open_failed", e))?;
        let selection = match op {
            "host-fill-doubleclick" => x.fill_double_click(),
            "host-fill-series" => x.fill_series(arg),
            _ => x.fill_option(arg),
        }
        .map_err(xlsx_edit_error)?;
        let fill = x.last_fill_json();
        self.shell.selection_ref = selection;
        process_frame(self);
        self.refresh_formula_bar();
        self.invalidate_chrome_delta();
        let ui = self.shell_action("ui", "")?;
        let mut out: Value =
            serde_json::from_str(&ui).map_err(|e| refuse("fill_failed", e.to_string()))?;
        if let Some(m) = out.as_object_mut() {
            m.insert("action".into(), json!("fill"));
            m.insert("fill".into(), fill);
        }
        Ok(out.to_string())
    }
}
