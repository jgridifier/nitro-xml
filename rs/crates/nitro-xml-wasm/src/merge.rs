// SPDX-License-Identifier: MIT
//! `mergeXlsx` / `mergeDocx` / `mergePptx`: three-way merge of two edited copies of one
//! workbook, Word document or deck (#698). Stateless: takes the three files' bytes, returns the merged file and a JSON
//! report of conflicts.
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
    Ok(outcome(&out.bytes, &out.report.to_string()))
}

#[wasm_bindgen(js_name = mergeDocx)]
pub fn merge_docx(
    base: &[u8],
    mine: &[u8],
    theirs: &[u8],
    prefer: &str,
) -> Result<js_sys::Object, OoxmlError> {
    use nitro_xml_docx::merge3 as docx;
    let prefer =
        docx::Prefer::parse(prefer).map_err(|e| OoxmlError::with_code("bad_argument", e))?;
    let out = docx::merge3(base, mine, theirs, &docx::MergeOptions { prefer })
        .map_err(|e| OoxmlError::with_code("merge_failed", e))?;
    Ok(outcome(&out.bytes, &out.report.to_string()))
}

#[wasm_bindgen(js_name = mergePptx)]
pub fn merge_pptx(
    base: &[u8],
    mine: &[u8],
    theirs: &[u8],
    prefer: &str,
) -> Result<js_sys::Object, OoxmlError> {
    use nitro_xml_pptx::merge3 as pptx;
    let prefer =
        pptx::Prefer::parse(prefer).map_err(|e| OoxmlError::with_code("bad_argument", e))?;
    let out = pptx::merge3(base, mine, theirs, &pptx::MergeOptions { prefer })
        .map_err(|e| OoxmlError::with_code("merge_failed", e))?;
    Ok(outcome(&out.bytes, &out.report.to_string()))
}

fn outcome(bytes: &[u8], report: &str) -> js_sys::Object {
    let obj = js_sys::Object::new();
    let bytes = js_sys::Uint8Array::from(bytes);
    let _ = js_sys::Reflect::set(&obj, &"bytes".into(), &bytes);
    let _ = js_sys::Reflect::set(&obj, &"report".into(), &report.into());
    obj
}
