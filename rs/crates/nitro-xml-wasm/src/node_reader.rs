// SPDX-License-Identifier: MIT
//! Headless Node reader (`node` feature, #740): an xlsx opened through positional reads. The host
//! supplies a synchronous `read(offset, length) -> Uint8Array`; nothing here touches the DOM and
//! the package is never read whole.

use crate::handle::OoxmlError;
use js_sys::{Function, Uint8Array};
use nitro_xml_opc::zip::{Bytes, RangeSource, ZipError};
use nitro_xml_xlsx::model::DumpCellValue;
use nitro_xml_xlsx::read_api::{ReadError, SheetReader};
use serde_json::{json, Value};
use std::sync::Arc;
use wasm_bindgen::prelude::*;

/// A host `read` callback as a [`RangeSource`].
struct JsSource {
    read: Function,
    len: u64,
}

// SAFETY: wasm32-unknown-unknown has no threads; the source never leaves the one that built it.
unsafe impl Send for JsSource {}
unsafe impl Sync for JsSource {}

impl RangeSource for JsSource {
    fn len(&self) -> Result<u64, ZipError> {
        Ok(self.len)
    }

    fn read_at(&self, off: u64, len: u32) -> Result<Bytes, ZipError> {
        let got = self
            .read
            .call2(
                &JsValue::NULL,
                &JsValue::from_f64(off as f64),
                &JsValue::from(len),
            )
            .map_err(|e| ZipError::SourceRead(e.as_string().unwrap_or_else(|| format!("{e:?}"))))?;
        let bytes = got
            .dyn_into::<Uint8Array>()
            .map_err(|_| ZipError::SourceRead("read() must return a Uint8Array".into()))?
            .to_vec();
        if bytes.len() != len as usize {
            return Err(ZipError::SourceRead(format!(
                "range {off}+{len} returned {} bytes",
                bytes.len()
            )));
        }
        Ok(bytes)
    }
}

fn js_err(e: ReadError) -> JsValue {
    JsValue::from(OoxmlError::with_code(e.code, e.message))
}

fn cell_json(v: &DumpCellValue) -> Value {
    match v {
        DumpCellValue::Null => Value::Null,
        DumpCellValue::Number(n) => json!(n),
        DumpCellValue::NumberRaw(raw) => {
            raw.parse::<f64>().map_or_else(|_| json!(raw), |n| json!(n))
        }
        DumpCellValue::String(s) | DumpCellValue::Error(s) => json!(s),
        DumpCellValue::Bool(b) => json!(b),
    }
}

/// Lazy xlsx reader over a host-provided positional `read`.
#[wasm_bindgen]
pub struct NodeReader {
    inner: SheetReader,
}

#[wasm_bindgen]
impl NodeReader {
    /// Open from `read(offset, length) -> Uint8Array` over a source of `len` bytes.
    #[wasm_bindgen(constructor)]
    pub fn new(read: Function, len: f64) -> Result<NodeReader, JsValue> {
        let source = Arc::new(JsSource {
            read,
            len: len as u64,
        });
        let inner = SheetReader::open_range(source).map_err(js_err)?;
        Ok(NodeReader { inner })
    }

    /// `[{name, visible}]` in workbook order, as JSON.
    pub fn sheets(&self) -> String {
        let list: Vec<Value> = self
            .inner
            .sheets()
            .into_iter()
            .map(|s| json!({ "name": s.name, "visible": s.visible }))
            .collect();
        Value::Array(list).to_string()
    }

    /// Zero-based index of the sheet named `name`.
    #[wasm_bindgen(js_name = sheetIndex)]
    pub fn sheet_index(&self, name: &str) -> Result<u32, JsValue> {
        self.inner
            .sheet_index(name)
            .map(|i| i as u32)
            .map_err(js_err)
    }

    /// Values of an A1 range as a JSON array of rows.
    #[wasm_bindgen(js_name = readRange)]
    pub fn read_range(&mut self, sheet: u32, range: &str) -> Result<String, JsValue> {
        let rows = self
            .inner
            .read_range(sheet as usize, range)
            .map_err(js_err)?;
        let grid: Vec<Value> = rows
            .iter()
            .map(|r| Value::Array(r.iter().map(cell_json).collect()))
            .collect();
        Ok(Value::Array(grid).to_string())
    }
}
