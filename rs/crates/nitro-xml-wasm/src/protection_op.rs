// SPDX-License-Identifier: MIT
//! `host-protection`: what the Protect Sheet and Unprotect Sheet dialogs ask (#1466). `arg` is `{}` for the active
//! sheet's state, `{"password": "...", "salt": [bytes]}` for the hash of a new password, or `{"check": "..."}` for the
//! hash that unprotects the sheet. A password stops here: the `protectSheet` command carries only a hash.

use nitro_xml_xlsx::edit::protection::{matching_hash, password_hash, state};
use serde_json::{json, Value};
use wasm_bindgen::JsValue;

use crate::handle::{xlsx_edit_error, Handle};

impl Handle {
    pub(crate) fn protection_op(&mut self, arg: &str) -> Result<String, JsValue> {
        self.protection(arg)
            .map(|v| v.to_string())
            .map_err(xlsx_edit_error)
    }

    fn protection(&self, arg: &str) -> Result<Value, String> {
        let args: Value = if arg.is_empty() {
            json!({})
        } else {
            serde_json::from_str(arg)
                .map_err(|e| format!("protect_sheet_invalid: not valid JSON: {e}"))?
        };
        let x = self.xlsx.as_ref().ok_or_else(|| {
            "protect_sheet_invalid: Only a spreadsheet has sheets to protect.".to_owned()
        })?;
        let sheet = x
            .edited_sheet()
            .ok_or_else(|| "protect_sheet_invalid: There is no sheet on screen.".to_owned())?;
        if let Some(password) = args.get("check").and_then(Value::as_str) {
            let hash = matching_hash(sheet, password).map_err(|e| e.to_string())?;
            return Ok(json!({ "hash": hash }));
        }
        if let Some(password) = args.get("password").and_then(Value::as_str) {
            let salt: Vec<u8> = args
                .get("salt")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|v| v.as_u64().and_then(|n| u8::try_from(n).ok()))
                        .collect()
                })
                .unwrap_or_default();
            if salt.len() < 16 {
                return Err("protect_sheet_invalid: `salt` needs 16 random bytes.".to_owned());
            }
            return Ok(json!({ "hash": password_hash(password, &salt) }));
        }
        Ok(
            json!({ "sheet": x.selection_target().sheet, "name": sheet.name, "state": state(sheet) }),
        )
    }
}
