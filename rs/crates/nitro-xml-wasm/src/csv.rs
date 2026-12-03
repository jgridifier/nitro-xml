// SPDX-License-Identifier: MIT
//! xlsx → CSV pull stream for the Node entry (#744). The logic is
//! [`nitro_xml::xlsx::csv_export::CsvSession`]; this is the wasm-bindgen shell. JS calls
//! `next()` once per consumer demand, which is what makes a `Readable` honour backpressure.

use nitro_xml::xlsx::csv_export::{CsvError, CsvSession, SheetSelector};
use wasm_bindgen::prelude::*;

use crate::handle::{classify_open_error, OoxmlError};

fn js_err(e: CsvError) -> JsValue {
    let code = match &e {
        CsvError::Workbook(m) => match classify_open_error(m) {
            "open_failed" => "invalid_workbook",
            other => other,
        },
        other => other.code(),
    };
    JsValue::from(OoxmlError::with_code(code, e.to_string()))
}

/// One sheet of an `.xlsx`, exported as RFC 4180 CSV in ~64 KiB pulls.
#[wasm_bindgen(js_name = CsvExport)]
pub struct CsvExport {
    session: CsvSession,
}

#[wasm_bindgen(js_class = CsvExport)]
impl CsvExport {
    /// `sheet` is a zero-based index (number) or an exact sheet name (string).
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: Vec<u8>, sheet: JsValue) -> Result<CsvExport, JsValue> {
        let name = sheet.as_string();
        let selector = match (&name, sheet.as_f64()) {
            (Some(n), _) => SheetSelector::Name(n),
            (None, Some(i)) if i >= 0.0 && i.fract() == 0.0 => SheetSelector::Index(i as usize),
            _ => {
                return Err(JsValue::from(OoxmlError::with_code(
                    "invalid_argument",
                    "sheet must be a non-negative integer index or a sheet name",
                )))
            }
        };
        let session = CsvSession::open(bytes, selector).map_err(js_err)?;
        Ok(CsvExport { session })
    }

    /// Next CSV chunk, or `undefined` when the sheet is complete.
    #[wasm_bindgen(js_name = next)]
    pub fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, JsValue> {
        self.session.next_chunk().map_err(js_err)
    }

    /// Lines written so far.
    pub fn rows(&self) -> f64 {
        self.session.stats().rows as f64
    }
}
