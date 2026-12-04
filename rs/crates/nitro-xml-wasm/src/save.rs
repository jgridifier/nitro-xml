// SPDX-License-Identifier: MIT
//! Save metadata shared by host Blob saves and browser downloads.
use crate::OoxmlError;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(js_name = saveMetadata)]
pub fn save_metadata(name: &str, tag: &str) -> Result<String, OoxmlError> {
    let name = if name.is_empty() {
        match tag {
            "nitro-docx" => "document.docx",
            "nitro-pptx" => "document.pptx",
            "nitro-xlsx" => "document.xlsx",
            _ => {
                return Err(OoxmlError::with_code(
                    "unsupported_format",
                    "unknown document format",
                ))
            }
        }
    } else {
        name
    };
    let extension = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let mime = match extension.as_str() {
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "docm" => "application/vnd.ms-word.document.macroEnabled.12",
        "dotx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.template",
        "dotm" => "application/vnd.ms-word.template.macroEnabled.12",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsm" => "application/vnd.ms-excel.sheet.macroEnabled.12",
        "xltx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.template",
        "xltm" => "application/vnd.ms-excel.template.macroEnabled.12",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "pptm" => "application/vnd.ms-powerpoint.presentation.macroEnabled.12",
        "potx" => "application/vnd.openxmlformats-officedocument.presentationml.template",
        "potm" => "application/vnd.ms-powerpoint.template.macroEnabled.12",
        _ => {
            return Err(OoxmlError::with_code(
                "unsupported_format",
                "unknown save extension",
            ))
        }
    };
    Ok(serde_json::json!({ "name": name, "type": mime }).to_string())
}
