// SPDX-License-Identifier: MIT
//! `mergeXlsx`: three-way merge of two edited copies of one workbook (#698). Stateless: takes
//! the three files' bytes, returns the merged file and a JSON report of conflicts.
use crate::OoxmlError;
use nitro_xml_xlsx::edit::merge3::{merge3, MergeOptions, Prefer};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(js_name = mergeXlsx)]
pub fn merge_xlsx(
    base: &[u8],
    mine: &[u8],
    theirs: &[u8],
    prefer: &str,
) -> Result<js_sys::Object, OoxmlError> {
    let prefer = Prefer::parse(prefer).map_err(|e| OoxmlError::with_code("bad_argument", e))?;
    let out = merge3(base, mine, theirs, &MergeOptions { prefer })
        .map_err(|e| OoxmlError::with_code("merge_failed", e))?;
    let obj = js_sys::Object::new();
    let bytes = js_sys::Uint8Array::from(out.bytes.as_slice());
    let _ = js_sys::Reflect::set(&obj, &"bytes".into(), &bytes);
    let _ = js_sys::Reflect::set(&obj, &"report".into(), &out.report.to_string().into());
    Ok(obj)
}
