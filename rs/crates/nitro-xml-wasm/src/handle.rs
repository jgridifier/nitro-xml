// SPDX-License-Identifier: MIT
//! Document handle conventions for the JS/WASM boundary (#14).
//!
//! Handles own the model in linear memory (`open → handle`, queries, commands,
//! `save`, `free`). The loader (#37) must also register each handle with a
//! `FinalizationRegistry` that calls `free()` if the embedder drops the last JS
//! reference without an explicit free. Crash recovery reloads into a fresh
//! worker (PRODUCT_SPEC.md §5(e)).

use crate::chrome::{EditorChrome, KeyEventLike};
use crate::docx::{is_docx_extension, DocxState};
use crate::events::{self, EventQueue};
use crate::pptx::{is_pptx_extension, PptxState};
use crate::shell::{
    apply_action, cap_chars, chrome_rest_html, open_diagnostic_code, FindMatch, FormatKind,
    PendingHyperlink, ShellAction, ShellState, ShellUi,
};
use crate::transport::StringTable;
use crate::xlsx::{is_xlsx_extension, search_options_from_json, XlsxState};
use crate::xlsx_edit::{editor_key_json, EditorKeyEffect};
use nitro_xml::opc::small_sort::SmallSort;
use serde_json::Value;

#[inline(never)]
fn process_frame_xlsx(handle: &mut Handle) {
    crate::xlsx::process_frame(handle);
}

#[inline(never)]
fn process_frame_pptx(handle: &mut Handle) {
    crate::pptx::process_frame(handle);
    if let Some(pptx) = handle.pptx.as_ref() {
        let idx = pptx.active as u32;
        if handle.shell.nav_index != idx {
            handle.shell.nav_index = idx;
            handle.shell.touch_chrome_rest();
        }
    }
}

#[inline(never)]
fn process_frame_docx(handle: &mut Handle) {
    crate::docx::process_frame(handle);
    if let Some(docx) = handle.docx.as_ref() {
        let idx = docx.active as u32;
        if handle.shell.nav_index != idx {
            handle.shell.nav_index = idx;
            handle.shell.touch_chrome_rest();
        }
    }
}

pub(crate) fn process_frame(handle: &mut Handle) {
    if handle.xlsx.is_some() {
        process_frame_xlsx(handle);
    } else if handle.pptx.is_some() {
        process_frame_pptx(handle);
    } else if handle.docx.is_some() {
        process_frame_docx(handle);
    }
}
use js_sys::{Array, Function, JsString};
use nitro_xml::opc::fonts::{resolve_webfont_plan, FontSource, FONT_SUBSTITUTION_CODE};
use nitro_xml_render::{CommandBuffer, LayoutReadBatch, MeasureBatch, OutlineBatch};
use wasm_bindgen::prelude::*;

/// Most cells `getSelection()` reads for an xlsx range; the loader reports `truncated` past it.
const HOST_SELECTION_CELL_CAP: usize = 10_000;

/// Most cells one `getRange()` call reads; the reply carries `truncated` and `nextRange`.
const HOST_RANGE_CELL_CAP: usize = 50_000;

/// Typed engine error surfaced to JS. Stable `code` strings are the machine API;
/// `message` is for humans; `part` names an OPC part when the failure is part-local.
#[wasm_bindgen]
#[derive(Clone, Debug)]
pub struct OoxmlError {
    code: String,
    message: String,
    part: Option<String>,
    limit: Option<f64>,
    actual: Option<f64>,
}

/// A host reply to a measure, outline or layout batch must echo the generation it was taken under.
/// A missing one is a protocol error; there is no default to guess.
fn require_batch_generation(generation: Option<u32>, call: &str) -> Result<u32, JsValue> {
    batch_generation(generation, call).map_err(JsValue::from)
}

fn batch_generation(generation: Option<u32>, call: &str) -> Result<u32, OoxmlError> {
    generation.ok_or_else(|| {
        OoxmlError::with_code(
            "batch_generation_missing",
            format!("{call} needs the generation its batch was taken under"),
        )
    })
}

#[wasm_bindgen]
impl OoxmlError {
    #[wasm_bindgen(getter)]
    pub fn code(&self) -> String {
        self.code.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn message(&self) -> String {
        self.message.clone()
    }

    #[wasm_bindgen(getter)]
    pub fn limit(&self) -> Option<f64> {
        self.limit
    }

    #[wasm_bindgen(getter)]
    pub fn actual(&self) -> Option<f64> {
        self.actual
    }

    #[wasm_bindgen(getter)]
    pub fn part(&self) -> Option<String> {
        self.part.clone()
    }
}

impl OoxmlError {
    #[cfg(test)]
    pub(crate) fn new(code: String, message: String, part: Option<String>) -> OoxmlError {
        OoxmlError {
            code,
            message,
            part,
            limit: None,
            actual: None,
        }
    }

    pub(crate) fn with_code(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_owned(),
            message: message.into(),
            part: None,
            limit: None,
            actual: None,
        }
    }
}

/// Map package-open `Display` text (from `OpcError` / `ZipError` via `to_string()`) to a stable
/// machine code. Size-limit kinds stay distinct so the loader can show a graceful memory message
/// instead of a generic `open_failed` / crash.
pub(crate) fn classify_open_error(message: &str) -> &'static str {
    let m = message.to_ascii_lowercase();
    if m.contains("uncompressed content limit") {
        "total_too_large"
    } else if m.contains("compressed input limit") {
        "input_too_large"
    } else if m.contains("part limit") {
        "too_many_parts"
    } else if m.contains("uncompressed part size limit") {
        "part_too_large"
    } else if m.contains("compression-ratio limit") || m.contains("zip-bomb") {
        "compression_ratio"
    } else if m.contains("does not inflate to its declared size") {
        "size_mismatch"
    } else if m.starts_with("aborted") {
        "aborted"
    } else if m.starts_with("unsupported format") {
        "unsupported_format"
    } else if m.starts_with("missing package part") {
        "missing_part"
    } else if m.starts_with("not a valid zip") {
        "invalid_archive"
    } else {
        "open_failed"
    }
}

/// Replace the safety limits for opens in this worker. `json` is an object such as
/// `{"maxParts":5000,"maxCfBlocks":10000}`; `""` restores the documented defaults. Unknown keys
/// are an `invalid_limits` error so a typo cannot silently leave a limit at its default.
#[wasm_bindgen(js_name = setLimits)]
pub fn set_limits(json: &str) -> Result<(), JsValue> {
    if json.is_empty() {
        nitro_xml::opc::opc::limits::reset();
        return Ok(());
    }
    nitro_xml::opc::opc::limits::set_from_json(json)
        .map_err(|m| JsValue::from(OoxmlError::with_code("invalid_limits", m)))
}

fn js_open_err(message: impl Into<String>) -> JsValue {
    let message = message.into();
    let code = classify_open_error(&message);
    JsValue::from(OoxmlError::with_code(code, message))
}

/// Non-fatal diagnostic. Same shape as [`OoxmlError`]; collected on the handle and surfaced through the shell
/// diagnostics (not a `wasm_bindgen` type: no JS code reads one, so no glue is generated).
#[derive(Clone, Debug)]
pub struct Warning {
    code: String,
    message: String,
    part: Option<String>,
    limit: Option<f64>,
    actual: Option<f64>,
}

impl Warning {
    pub fn new(code: String, message: String, part: Option<String>) -> Warning {
        Warning {
            code,
            message,
            part,
            limit: None,
            actual: None,
        }
    }

    pub fn limit(&self) -> Option<f64> {
        self.limit
    }

    pub fn actual(&self) -> Option<f64> {
        self.actual
    }

    pub fn code(&self) -> String {
        self.code.clone()
    }

    pub fn message(&self) -> String {
        self.message.clone()
    }

    pub fn part(&self) -> Option<String> {
        self.part.clone()
    }
}

/// Document handle: owns bytes and boundary state for one open package.
///
/// Created by bulk transfer of an `ArrayBuffer` (worker: transfer zero-copy into
/// the worker, then one copy into wasm linear memory). Explicit `free()` (from
/// wasm-bindgen) releases the Rust side; see module docs for the
/// `FinalizationRegistry` safety net (#37).
#[wasm_bindgen]
pub struct Handle {
    /// One package buffer shared with xlsx [`FirstView`](nitro_xml_xlsx::FirstView) (Arc).
    pub(crate) bytes: std::sync::Arc<[u8]>,
    warnings: Vec<Warning>,
    pub(crate) committed_geometry: Vec<String>,
    pub(crate) geometry_error: Option<JsValue>,
    font_source: FontSource,
    /// Optional host resolver: `(families: string[]) => string | null`.
    /// When set, overrides the built CSS2 href (mirror / default still apply
    /// only if the resolver returns undefined).
    font_source_resolver: Option<Function>,
    pub(crate) strings: StringTable,
    pub(crate) commands: CommandBuffer,
    /// The pending commands extend the DOM the previous frame left (docx paints a long document in slices)
    /// instead of replacing it.
    pub(crate) frame_append: bool,
    pub(crate) measures: MeasureBatch,
    pub(crate) outlines: OutlineBatch,
    pub(crate) layout_reads: LayoutReadBatch,
    pub(crate) events: EventQueue,
    pub(crate) xlsx: Option<XlsxState>,
    pub(crate) pptx: Option<PptxState>,
    pub(crate) docx: Option<DocxState>,
    pub(crate) shell: ShellState,
    pub(crate) editor: EditorChrome,
    /// Lazy dictionary checker behind the squiggle overlay (#685).
    pub(crate) spell: crate::text::spell_check::SpellChecker,
    /// Last chrome HTML sent to the host via `h` (editorKey / chrome_payload).
    /// Omit unchanged `h` so the loader skips a 50KB+ `.chrome` innerHTML swap
    /// (audit theme 8 / S3-2).
    last_chrome_html: Option<String>,
    /// Ribbon + shell + overlay (no formula bar); used to emit `hf` when only the formula changes.
    last_chrome_rest: Option<String>,
    last_formula_html: Option<String>,
    /// Formula-only delta stashed for `takeFormulaChromeIfDirty` after `takeChromeIfDirty`.
    pending_formula_chrome: Option<String>,
    /// The whole package was scanned for damage once (a later note does not rescan).
    repair_scanned: bool,
    /// Damage was found after open: saving must rewrite the package without it.
    repair_late: bool,
    #[cfg(feature = "bench")]
    pub(crate) grid: crate::bench::SyntheticGrid,
}

#[wasm_bindgen]
impl Handle {
    /// Takes ownership of the package bytes.
    ///
    /// wasm-bindgen copies the host `Uint8Array` into linear memory once as a
    /// `Vec<u8>`; we then move that into an `Arc` shared with xlsx [`FirstView`].
    /// Prefer this over `&[u8]`, which left a second pass-buffer copy alive for
    /// the life of the allocation (double residency in WASM linear memory).
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: Vec<u8>) -> Handle {
        let mut strings = StringTable::new();
        crate::events::seed_input_keys(&mut strings);
        Handle {
            bytes: std::sync::Arc::<[u8]>::from(bytes),
            warnings: Vec::new(),
            committed_geometry: Vec::new(),
            geometry_error: None,
            font_source: FontSource::default(),
            font_source_resolver: None,
            strings,
            commands: CommandBuffer::new(),
            frame_append: false,
            measures: MeasureBatch::new(),
            outlines: OutlineBatch::new(),
            layout_reads: LayoutReadBatch::new(),
            events: EventQueue::new(),
            xlsx: None,
            pptx: None,
            docx: None,
            shell: ShellState::default(),
            editor: EditorChrome::new(),
            spell: Default::default(),
            last_chrome_html: None,
            last_chrome_rest: None,
            last_formula_html: None,
            pending_formula_chrome: None,
            repair_scanned: false,
            repair_late: false,
            #[cfg(feature = "bench")]
            grid: crate::bench::SyntheticGrid::new(),
        }
    }

    /// Hold the repair notice back until the editor chrome loads (`setReadOnly(false)` releases it).
    #[wasm_bindgen(js_name = holdRepair)]
    pub fn hold_repair(&mut self, on: bool) {
        self.shell.hold_repair = on;
        if let Some(pptx) = self.pptx.as_mut() {
            pptx.editable_open = on;
        }
        self.shell.touch_chrome_rest();
    }

    /// Read-only mode hides editor ribbon and disables editing commands (#53).
    #[wasm_bindgen(js_name = setReadOnly)]
    pub fn set_read_only(&mut self, read_only: bool) {
        self.editor.set_read_only(read_only);
        if !read_only {
            self.shell.hold_repair = false;
        }
        if !read_only {
            if let Some(xlsx) = self.xlsx.as_mut() {
                let _ = xlsx.ensure_edit(&self.bytes);
                // The colour menus' theme grid: lt1, dk1, lt2, dk2, accent1..6 (SpreadsheetML theme indexes 0..=9).
                self.editor.picker_theme =
                    crate::xlsx_edit::picker_theme_colors(&xlsx.workbook.theme.colors)
                        .map(|c| c.join(","))
                        .unwrap_or_default();
            } else if let Some(pptx) = self.pptx.as_mut() {
                let _ = pptx.ensure_edit(&self.bytes);
            } else if let Some(docx) = self.docx.as_mut() {
                let _ = docx.ensure_edit(&self.bytes);
            }
        }
        self.refresh_formula_bar();
        self.shell.touch_chrome_rest();
    }

    /// Build the xlsx calculation engine for about `budget_ms` (idle ticks, so the first commit is
    /// quick): -1 when nothing is left to build, -2 when that is so and edits taken during the build were just calculated, else the percent done.
    #[wasm_bindgen(js_name = warmCalc)]
    pub fn warm_calc(&mut self, budget_ms: f64) -> Result<i32, JsValue> {
        if !budget_ms.is_finite() || budget_ms < 0.0 {
            return Err(JsValue::from(OoxmlError::with_code(
                "bad_argument",
                "warmCalc budget must be a non-negative number of milliseconds",
            )));
        }
        let budget = std::time::Duration::from_secs_f64(budget_ms.min(1000.0) / 1000.0);
        Ok(self.xlsx.as_mut().map_or(-1, |xlsx| xlsx.warm_calc(budget)))
    }

    /// Lazy-load editor chrome: register command stubs and enable ribbon HTML.
    #[wasm_bindgen(js_name = loadEditorChrome)]
    pub fn load_editor_chrome(&mut self) {
        self.editor.load();
        self.shell.touch_chrome_rest();
    }

    /// Match a keyboard event against the shortcut table; returns JSON `{command?, action?}` or `{}`.
    #[allow(clippy::too_many_arguments)]
    #[wasm_bindgen(js_name = matchShortcut)]
    pub fn match_shortcut(
        &self,
        key: &str,
        code: &str,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
        mac: bool,
    ) -> String {
        let ev = KeyEventLike {
            key,
            code: if code.is_empty() { None } else { Some(code) },
            ctrl_key: ctrl,
            meta_key: meta,
            alt_key: alt,
            shift_key: shift,
        };
        match self
            .editor
            .match_shortcut(&ev, mac, self.shell.format.as_str())
        {
            Some(m) => {
                let mut out = serde_json::Map::new();
                if let Some(c) = m.command {
                    out.insert("command".into(), serde_json::Value::String(c.to_string()));
                }
                if let Some(a) = m.action {
                    out.insert("action".into(), serde_json::Value::String(a.to_string()));
                }
                serde_json::Value::Object(out).to_string()
            }
            None => "{}".into(),
        }
    }

    #[inline(never)]
    fn open_xlsx_document(&mut self) -> Result<(), JsValue> {
        let t0 = now_ms();
        let (mut state, warnings) =
            XlsxState::open(std::sync::Arc::clone(&self.bytes)).map_err(js_open_err)?;
        self.shell = ShellState::default();
        self.shell.format = FormatKind::Xlsx;
        self.shell.diagnostics.clear_runtime();
        for w in &warnings {
            let code = open_diagnostic_code(w, "xlsx_warning");
            self.shell.diagnostics.ingest_warning(code, w, None);
            self.push_warning(code.into(), w.clone(), None);
        }
        self.shell.set_tabs(
            state
                .sheets_json()
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|s| {
                            let index = s.get("index")?.as_u64()? as u32;
                            let name = s.get("name")?.as_str()?.to_owned();
                            Some((index, name))
                        })
                        .collect()
                })
                .unwrap_or_default(),
            state.active as u32,
        );
        self.shell.set_tab_colors(state.tab_colors_by_index());
        self.shell.set_hidden_tabs(state.hidden_sheets());
        // Seed shell zoom from sheet zoomScale (upstream grid-view.ts).
        self.shell.set_zoom(state.active_view_zoom());
        state.set_zoom_pct(self.shell.zoom_pct);
        if let Some(r) = state.selection_ref_now() {
            self.shell.selection_ref = r;
        }
        self.xlsx = Some(state);
        self.pptx = None;
        self.docx = None;
        self.shell.diagnostics.parse_ms = now_ms() - t0;
        nitro_xml::opc::cancel::checkpoint().map_err(|e| js_open_err(e.to_string()))?;
        let t1 = now_ms();
        process_frame(self);
        self.shell.diagnostics.paint_ms = now_ms() - t1;
        self.shell.touch_chrome_rest();
        Ok(())
    }

    #[inline(never)]
    fn open_pptx_document(&mut self) -> Result<(), JsValue> {
        let t0 = now_ms();
        let mut state = PptxState::open(std::sync::Arc::clone(&self.bytes)).map_err(js_open_err)?;
        self.shell = ShellState::default();
        self.shell.format = FormatKind::Pptx;
        self.shell.diagnostics.clear_runtime();
        let n = state.pres.slide_count();
        self.shell.set_tabs(
            (0..n)
                .map(|i| (i as u32, format!("Slide {}", i + 1)))
                .collect(),
            state.active as u32,
        );
        self.shell.set_tab_keys(state.pres.slide_paths().to_vec());
        match state.unsupported_labels() {
            Ok(kinds) => {
                for kind in kinds {
                    self.shell
                        .diagnostics
                        .ingest_warning("unsupported_content", &kind, None);
                    self.push_warning("unsupported_content".into(), kind, None);
                }
            }
            Err(e) => {
                self.shell
                    .diagnostics
                    .ingest_warning("pptx_warning", &e, None);
                self.push_warning("pptx_warning".into(), e, None);
            }
        }
        self.pptx = Some(state);
        self.xlsx = None;
        self.docx = None;
        self.shell.diagnostics.parse_ms = now_ms() - t0;
        nitro_xml::opc::cancel::checkpoint().map_err(|e| js_open_err(e.to_string()))?;
        let t1 = now_ms();
        process_frame(self);
        self.shell.diagnostics.paint_ms = now_ms() - t1;
        self.shell.touch_chrome_rest();
        Ok(())
    }

    #[inline(never)]
    fn open_docx_document(&mut self) -> Result<(), JsValue> {
        let t0 = now_ms();
        let state = DocxState::open(&self.bytes).map_err(js_open_err)?;
        self.shell = ShellState::default();
        self.shell.format = FormatKind::Docx;
        self.shell.diagnostics.clear_runtime();
        for w in &state.session.warnings {
            let code = open_diagnostic_code(w, "docx_warning");
            self.shell.diagnostics.ingest_warning(code, w, None);
            self.push_warning(code.into(), w.clone(), None);
        }
        self.shell.set_tabs(state.page_tabs(), state.active as u32);
        self.docx = Some(state);
        self.xlsx = None;
        self.pptx = None;
        self.shell.diagnostics.parse_ms = now_ms() - t0;
        nitro_xml::opc::cancel::checkpoint().map_err(|e| js_open_err(e.to_string()))?;
        let t1 = now_ms();
        process_frame(self);
        self.shell.diagnostics.paint_ms = now_ms() - t1;
        self.shell.touch_chrome_rest();
        Ok(())
    }

    /// Open a supported OOXML document (extension hint). Xlsx viewer path loads workbook + first paint.
    #[wasm_bindgen(js_name = openDocument)]
    pub fn open_document(&mut self, name: &str) -> Result<(), JsValue> {
        nitro_xml::opc::cancel::clear();
        // Encrypted, legacy and text containers are not zips: name them (`encrypted`, `doc`, `csv`, ...)
        // instead of reporting a corrupt archive.
        if let Some(detected) = nitro_xml::opc::opc::sniff_unsupported_container(&self.bytes) {
            return Err(JsValue::from(OoxmlError::with_code(
                "unsupported_format",
                detected,
            )));
        }
        nitro_xml::opc::zip::ZipPackage::check_viewer_limits(&self.bytes).map_err(|e| {
            let mut error = OoxmlError::with_code(e.kind(), e.to_string());
            if let Some((limit, actual)) = e.sizes() {
                error.limit = Some(limit as f64);
                error.actual = Some(actual as f64);
            }
            if let nitro_xml::opc::zip::ZipError::PartTooLarge { name, .. }
            | nitro_xml::opc::zip::ZipError::CompressionRatio { name, .. } = e
            {
                error.part = Some(name);
            }
            JsValue::from(error)
        })?;
        // Office's "Strict Open XML" Save As type: read it as Transitional, which every format
        // crate understands; saving then writes Transitional, which Office opens as usual (#882).
        let strict = match nitro_xml::opc::opc::strict::strict_to_transitional(&self.bytes) {
            Ok(Some(transitional)) => {
                self.bytes = std::sync::Arc::<[u8]>::from(transitional);
                true
            }
            Ok(None) => false,
            Err(e) => {
                return Err(JsValue::from(OoxmlError::with_code(
                    "open_failed",
                    format!("Strict Open XML package could not be read: {e}"),
                )))
            }
        };
        nitro_xml::opc::opc::limits::take_notes();
        nitro_xml::opc::opc::repair::take_notes();
        self.repair_scanned = false;
        self.repair_late = false;
        self.open_by_name(name)?;
        self.repair_after_open(name)?;
        if strict {
            let message = "This file is Strict Open XML. It opened as Transitional Open XML, and saving writes Transitional.".to_owned();
            self.shell
                .diagnostics
                .ingest_warning("strict_converted", &message, None);
            self.warnings
                .push(Warning::new("strict_converted".into(), message, None));
        }
        // A host limit made a format crate load less than the file holds: say so.
        self.drain_limit_notes();
        Ok(())
    }

    fn open_by_name(&mut self, name: &str) -> Result<(), JsValue> {
        if is_xlsx_extension(name) {
            self.open_xlsx_document()
        } else if is_pptx_extension(name) {
            self.open_pptx_document()
        } else if is_docx_extension(name) {
            self.open_docx_document()
        } else {
            Err(JsValue::from(OoxmlError::with_code(
                "unsupported_format",
                format!("viewer open not implemented for {}", name),
            )))
        }
    }

    /// Office's "we found a problem with some content" step. If the open had to repair anything,
    /// rewrite the package without the unreadable content and open that, so what is shown is what
    /// saving writes. The repairs are listed in the notice; the file counts as changed.
    fn repair_after_open(&mut self, name: &str) -> Result<(), JsValue> {
        use nitro_xml::opc::opc::repair;
        let mut notes = repair::take_notes();
        if notes.is_empty() {
            return Ok(());
        }
        self.repair_scanned = true;
        let mut saves = false;
        match repair::repair_package(&self.bytes) {
            Ok(Some(fixed)) => {
                notes.extend(repair::take_notes());
                self.bytes = std::sync::Arc::<[u8]>::from(fixed);
                self.warnings.clear();
                nitro_xml::opc::opc::limits::take_notes();
                self.open_by_name(name)?;
                notes.extend(repair::take_notes());
                saves = true;
            }
            Ok(None) => notes.extend(repair::take_notes()),
            Err(e) => notes.push(repair::RepairNote {
                code: "repaired",
                part: "package".into(),
                what: repair::What::Dropped,
                detail: format!("the file cannot be rewritten without the damaged content ({e}); it is saved as it was"),
            }),
        }
        self.shell.diagnostics.repair_saves = saves;
        self.record_repairs(&notes);
        Ok(())
    }

    /// Keep repair notes for the notice and the event; each also lands in the warnings.
    fn record_repairs(&mut self, notes: &[nitro_xml::opc::opc::repair::RepairNote]) {
        let before = self.shell.diagnostics.repairs.len();
        self.shell.diagnostics.ingest_repairs(notes);
        let fresh: Vec<_> = self.shell.diagnostics.repairs[before..].to_vec();
        for item in fresh {
            let message = format!("{}: {}", item.what, item.detail);
            self.shell
                .diagnostics
                .ingest_warning("repaired", &message, Some(&item.part));
            self.warnings
                .push(Warning::new("repaired".into(), message, Some(item.part)));
        }
        if self.shell.diagnostics.repairs.len() > before {
            // A later repair shows the notice again even after a dismissal.
            self.shell.repair_dismissed = false;
            self.shell.touch_chrome_rest();
        }
    }

    /// Damage met after the open (a sheet scrolled into view, a slide visited). Scan the whole
    /// package once so every damaged part is named and saving can rewrite them.
    fn late_repairs(&mut self, mut notes: Vec<nitro_xml::opc::opc::repair::RepairNote>) {
        use nitro_xml::opc::opc::repair;
        if !self.repair_scanned {
            self.repair_scanned = true;
            match repair::repair_package(&self.bytes) {
                Ok(Some(_)) => {
                    self.repair_late = true;
                    self.shell.diagnostics.repair_saves = true;
                    notes.extend(repair::take_notes());
                }
                Ok(None) => notes.extend(repair::take_notes()),
                Err(e) => notes.push(repair::RepairNote {
                    code: "repaired",
                    part: "package".into(),
                    what: repair::What::Dropped,
                    detail: format!("the file cannot be rewritten without the damaged content ({e}); it is saved as it was"),
                }),
            }
        }
        self.record_repairs(&notes);
    }

    /// Request cooperative cancel of an open. The flag is checked at part-read, inflate-chunk
    /// and body-block boundaries. A single-threaded `openDocument` call cannot observe it
    /// raised from JS mid-call; that needs the chunked open driver (#736/#737).
    pub fn cancel(&self) {
        nitro_xml::opc::cancel::request();
    }

    /// Engine tick: apply input, repaint into the pending command buffer.
    #[wasm_bindgen(js_name = prepareFrame)]
    pub fn prepare_frame(&mut self) {
        process_frame(self);
        // An edit's recalculation may have stopped at its safety net.
        self.drain_limit_notes();
    }

    /// Drain successful pointer commits exactly once for host crash recovery.
    #[wasm_bindgen(js_name = takeGeometryCommits)]
    pub fn take_geometry_commits(&mut self) -> Vec<String> {
        std::mem::take(&mut self.committed_geometry)
    }

    #[wasm_bindgen(js_name = takeGeometryError)]
    pub fn take_geometry_error(&mut self) -> JsValue {
        self.geometry_error.take().unwrap_or(JsValue::UNDEFINED)
    }

    /// True when the active xlsx sheet's post-`sheetData` shell (merges/CF/DV) is loaded.
    /// Visual parity waits on this after the first viewport paint (deferred SeekTail).
    /// Non-xlsx documents are always complete. Short `t` keeps loader brotli under budget.
    #[wasm_bindgen(getter, js_name = t)]
    pub fn sheet_tail_complete(&self) -> bool {
        match &self.xlsx {
            Some(xlsx) => xlsx.sheet_tail_complete(),
            None => true,
        }
    }

    /// Document format after open (`xlsx`, …) or empty when not opened.
    #[wasm_bindgen(js_name = documentFormat)]
    pub fn document_format(&self) -> String {
        if self.xlsx.is_some() {
            return "xlsx".into();
        }
        if self.pptx.is_some() {
            return "pptx".into();
        }
        if self.docx.is_some() {
            return "docx".into();
        }
        String::new()
    }

    #[wasm_bindgen(js_name = cellText)]
    pub fn cell_text(&mut self, sheet_index: u32, range: &str) -> Result<String, JsValue> {
        let xlsx = self
            .xlsx
            .as_mut()
            .ok_or_else(|| JsValue::from(OoxmlError::with_code("no_document", "not opened")))?;
        xlsx.cell_text(&self.bytes, sheet_index as usize, range)
            .map_err(|e| JsValue::from(OoxmlError::with_code("bad_range", e)))
    }

    #[wasm_bindgen(js_name = search)]
    pub fn search(&mut self, query: &str, opts_json: &str) -> Result<String, JsValue> {
        let xlsx = self
            .xlsx
            .as_mut()
            .ok_or_else(|| JsValue::from(OoxmlError::with_code("no_document", "not opened")))?;
        let opts = search_options_from_json(opts_json)
            .map_err(|e| JsValue::from(OoxmlError::with_code("bad_argument", e)))?;
        let v = xlsx
            .search(&self.bytes, query, opts)
            .map_err(|e| JsValue::from(OoxmlError::with_code("search_failed", e)))?;
        Ok(nitro_xml_xlsx::stringify_json(&v))
    }

    /// True when the shell op may change the document (so a save must serialise it and the editor
    /// chrome must be live); false for view and chrome ops such as zoom, find, the repair notice.
    #[wasm_bindgen(js_name = shellOpEdits)]
    pub fn shell_op_edits(&self, op: &str) -> bool {
        crate::shell::shell_op_edits(op)
    }

    /// Apply a shell action (`zoom-in`, `find-query`, `sheet`, `copy`, `ui`, …).
    /// Returns JSON: `{ h?, c?, p?, copyText?, pendingHyperlink?, ui }`.
    /// Short keys (`h` chromeHtml, `c` copyText, `p` pendingHyperlink) keep the
    /// loader apply path tiny; long keys remain for harnesses. Op `ui` is snapshot-only.
    #[wasm_bindgen(js_name = shellAction)]
    pub fn shell_action(&mut self, op: &str, arg: &str) -> Result<String, JsValue> {
        // Host snapshots are independent of chrome generation and never create edit commands.
        // Navigation pane headings (#607): early-return before ShellAction::parse so the
        // string comparison is never DCE'd by LTO. Returns {"headings": [...]} JSON.
        // Turning editing on a slice at a time (#1399): an op, not a binding of its own, so the eager glue stays
        // in budget. `arg` is the slice's budget in ms; the answer is the percent parsed, or -1 when done.
        if op == "warm-edit" {
            let budget = arg
                .parse::<f64>()
                .ok()
                .filter(|b| b.is_finite())
                .unwrap_or(0.0)
                .clamp(0.0, 1000.0);
            let deadline = now_ms() + budget;
            let over = || now_ms() >= deadline;
            let p = if let Some(pptx) = self.pptx.as_mut() {
                pptx.warm_edit(over)
            } else if let Some(xlsx) = self.xlsx.as_mut() {
                xlsx.warm_edit(over)
            } else {
                -1
            };
            return Ok(p.to_string());
        }
        if op == "nav-headings" {
            let bytes = std::sync::Arc::clone(&self.bytes);
            let mut completed = false;
            if let Some(docx) = self.docx.as_mut() {
                // The viewer opens only the first page's body; headings need the whole document.
                if docx.edit.is_none() && !docx.viewer_model_complete() {
                    completed = docx
                        .flush_pending_body(bytes.as_ref())
                        .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
                    if docx.session.body_truncated {
                        completed |= docx
                            .session
                            .ensure_body_complete(bytes.as_ref())
                            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
                    }
                }
            }
            if completed {
                self.resync_docx_shell_diagnostics();
            }
            let headings = self
                .docx
                .as_ref()
                .map(|d| d.nav_headings_json())
                .unwrap_or_else(|| serde_json::json!([]));
            return Ok(serde_json::json!({ "headings": headings }).to_string());
        }
        // Tracked-change list for the Reviewing Pane and Previous/Next (#628); works read-only.
        if op == "review-changes" || op == "host-revisions" {
            self.complete_docx_model()?;
            let changes = self
                .docx
                .as_ref()
                .map(|d| d.review_changes_json())
                .unwrap_or_else(|| serde_json::json!([]));
            if op == "host-revisions" {
                // getRevisions() (#628): `schema: 1`, document order, works read-only.
                if self.docx.is_none() {
                    return Err(JsValue::from(OoxmlError::with_code(
                        if self.xlsx.is_some() || self.pptx.is_some() {
                            "unsupported"
                        } else {
                            "no_document"
                        },
                        "getRevisions() is only available on <nitro-docx> with a document open",
                    )));
                }
                let n = changes.as_array().map_or(0, Vec::len);
                return Ok(serde_json::json!({
                    "schema": 1, "format": "docx", "count": n, "revisions": changes
                })
                .to_string());
            }
            let tracking = self.docx.as_ref().is_some_and(|d| d.tracking_setting());
            return Ok(serde_json::json!({ "changes": changes, "tracking": tracking }).to_string());
        }
        // acceptRevision / rejectRevision / acceptAll / rejectAll (#628): validate and name the
        // chrome command the loader then runs (one undo step, same path as the ribbon).
        if op == "host-review-check" {
            let p: serde_json::Value = serde_json::from_str(arg)
                .map_err(|e| JsValue::from(OoxmlError::with_code("bad_argument", e.to_string())))?;
            let err = |code: &'static str, m: String| JsValue::from(OoxmlError::with_code(code, m));
            if self.docx.is_none() {
                return Err(err(
                    "unsupported",
                    "Accept and Reject are only available on <nitro-docx>".into(),
                ));
            }
            if self.editor.read_only() {
                return Err(err(
                    "read_only",
                    "The document is read-only; set editable to accept or reject changes.".into(),
                ));
            }
            let accept = p["action"] == "accept";
            let id = p["id"].as_str();
            let bytes = std::sync::Arc::clone(&self.bytes);
            let docx = self.docx.as_mut().expect("checked");
            docx.ensure_edit(&bytes)
                .map_err(|e| err("open_failed", e))?;
            let cmd = docx
                .review_precheck(accept, id)
                .map_err(|(code, m)| err(code, m))?;
            return Ok(serde_json::json!({ "cmd": cmd }).to_string());
        }
        // How the docx edit path re-laid the document out (diagnostics for the typing-latency harness).
        if op == "docx-relayout-stats" {
            let stats = self.docx.as_ref().map(|d| d.session.relayout_stats());
            return Ok(serde_json::json!({
                "stats": stats.map(|s| serde_json::json!({
                    "edits": s.edits, "incremental": s.incremental, "converged": s.converged,
                    "ranToEnd": s.ran_to_end, "pagesRelaid": s.pages_relaid,
                    "probeRestarts": s.probe_restarts, "fallbacks": s.fallbacks,
                })),
            })
            .to_string());
        }
        // Comment threads for the comments pane and getComments(); works read-only.
        if op == "comments" {
            self.complete_docx_model()?;
            let threads = self
                .docx
                .as_ref()
                .map(|d| d.comments_json())
                .unwrap_or_else(|| serde_json::json!({ "schema": 1, "comments": [] }));
            return Ok(threads.to_string());
        }
        // PowerPoint comment threads on every slide (#1432) for getComments(); works read-only.
        if op == "pptx-comments" {
            let threads = self
                .pptx
                .as_mut()
                .map(|p| p.comments_json())
                .unwrap_or_else(|| serde_json::json!({ "schema": 1, "comments": [] }));
            return Ok(threads.to_string());
        }
        // The current slide's shapes for the Selection Pane and getShapes(); works read-only.
        if op == "pptx-shapes" {
            let shapes =
                self.pptx.as_mut().map(|p| p.shapes_json()).unwrap_or_else(
                    || serde_json::json!({ "schema": 1, "slide": 0, "shapes": [] }),
                );
            return Ok(shapes.to_string());
        }
        // The slides a link can go to (Insert > Link).
        if op == "pptx-slide-titles" {
            let titles = self.pptx.as_ref().map(|p| p.slide_titles_json());
            return Ok(titles
                .unwrap_or_else(|| serde_json::json!({ "schema": 1, "titles": [] }))
                .to_string());
        }
        // Where a line being drawn can attach (Insert > Shapes > Line).
        if op == "pptx-sites" {
            let sites = self.pptx.as_mut().map(|p| p.sites_json());
            return Ok(sites
                .unwrap_or_else(|| serde_json::json!({ "schema": 1, "shapes": [] }))
                .to_string());
        }
        // The selected shapes' size, position and look, for the Format Shape pane and getShapeFormat().
        if op == "pptx-format" {
            let format =
                self.pptx.as_mut().map(|p| p.format_json()).unwrap_or_else(
                    || serde_json::json!({ "schema": 1, "count": 0, "kind": "none" }),
                );
            return Ok(format.to_string());
        }
        // The selected equation and the built-in gallery, for Insert > Equation (#1441).
        if op == "pptx-equation" {
            let out = self
                .pptx
                .as_ref()
                .map(|p| p.equation_json())
                .unwrap_or_else(
                    || serde_json::json!({ "schema": 1, "selected": null, "builtin": [] }),
                );
            return Ok(out.to_string());
        }
        // The selected diagram and the six layouts, for Insert > SmartArt and the Text Pane (#1442).
        if op == "pptx-smartart" {
            let out = self
                .pptx
                .as_ref()
                .map(|p| p.smartart_json())
                .unwrap_or_else(
                    || serde_json::json!({ "schema": 1, "selected": null, "layouts": [] }),
                );
            return Ok(out.to_string());
        }
        // A diagram laid out and drawn as SVG, for the SmartArt dialog's preview as the user types (#1442).
        if op == "smartart-preview" {
            return Ok(self
                .pptx
                .as_mut()
                .map(|p| p.smartart_preview(arg))
                .unwrap_or_default());
        }
        // Linear text built up as MathML, for the equation editor's preview as the user types (#1441).
        // The Equation dialog's state for whichever document is open: Word's equation beside the caret, else
        // PowerPoint's selected one.
        if op == "equation-info" || op == "docx-equation" {
            let out = match (self.docx.as_mut(), self.pptx.as_ref()) {
                (Some(d), _) => d.equation_json(),
                (None, Some(p)) if op == "equation-info" => p.equation_json(),
                _ => serde_json::json!({ "schema": 1, "selected": null, "builtin": [] }),
            };
            return Ok(out.to_string());
        }
        if op == "math-preview" {
            let expr = nitro_xml_render::math::parse_linear(arg);
            return Ok(nitro_xml_render::math::to_mathml(&expr, true));
        }
        // The current slide's effects in play order, for the Animation Pane (#1431).
        if op == "pptx-animations" {
            let effects = self
                .pptx
                .as_mut()
                .map(|p| p.animations_json())
                .unwrap_or_else(|| serde_json::json!({ "schema": 1, "slide": 0, "effects": [] }));
            return Ok(effects.to_string());
        }
        // The selected inserted chart's data, for Chart Design > Edit Data (#1434).
        if op == "pptx-chart" {
            let chart = self
                .pptx
                .as_mut()
                .map(|p| p.chart_json())
                .unwrap_or_else(|| serde_json::json!({ "schema": 1, "chart": null }));
            return Ok(chart.to_string());
        }
        // One comment edit (add / reply / edit / resolve / delete): one undo step, repainted.
        if op == "comment-op" {
            return self.docx_comment_op(arg);
        }
        // Styles gallery (#928): quick paragraph styles from the catalog; `styles` is null when
        // there is no document or no catalog, so the loader keeps its static gallery items.
        if op == "quick-styles" {
            let bytes = std::sync::Arc::clone(&self.bytes);
            let styles = match self.docx.as_ref() {
                Some(d) => d
                    .quick_styles_json(bytes.as_ref())
                    .map_err(|e| JsValue::from(OoxmlError::with_code("quick_styles_failed", e)))?,
                None => None,
            };
            let styles = styles.map_or(serde_json::Value::Null, serde_json::Value::Array);
            return Ok(serde_json::json!({ "styles": styles }).to_string());
        }
        // Off-screen measurement paint for a save: show slide `arg` (empty: go back) and report
        // its pending refits and the commit count.
        if op == "pptx-measure-slide" {
            let Some(p) = self.pptx.as_mut() else {
                return Ok("{}".into());
            };
            match arg.parse::<usize>() {
                Ok(k) => p.begin_measure_slide(k),
                Err(_) => p.end_measure_slide(),
            }
            return Ok(serde_json::json!({
                "p": p.sp_autofit.pending_refits(p.active),
                "c": p.refit_commits,
            })
            .to_string());
        }
        // The layout galleries' thumbnails (#1172): a deck of one slide per layout, as base64. Built when a gallery
        // opens, from the package as opened (layouts are not editable), and rendered by the same renderer as the rail.
        if op == "pptx-layout-deck" {
            if self.pptx.is_none() {
                return Err(JsValue::from(OoxmlError::with_code(
                    "unsupported",
                    "layout previews are for presentations",
                )));
            }
            let deck = nitro_xml_pptx::edit::layouts::layout_preview_deck_base64(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("layout_preview_failed", e)))?;
            return Ok(serde_json::json!({ "deck": deck }).to_string());
        }
        // The Shapes gallery: PowerPoint's categories, each preset the renderer draws with its name and an icon drawn from
        // its own geometry. Built once per process, so a second read is a copy.
        if op == "pptx-shape-gallery" {
            if self.pptx.is_none() {
                return Err(JsValue::from(OoxmlError::with_code(
                    "unsupported",
                    "the shapes gallery is for presentations",
                )));
            }
            return Ok(nitro_xml_pptx::edit::shape_gallery::gallery_json().to_owned());
        }
        // The Font box's deck faces: the theme's Headings and Body faces and every face the slides name.
        if op == "pptx-fonts" {
            let Some(p) = self.pptx.as_ref() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "unsupported",
                    "the font list is for presentations",
                )));
            };
            let Some(edit) = p.edit.as_ref() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "read_only",
                    "the font list needs an editable presentation",
                )));
            };
            let (major, minor) = p.pres.theme_latin_faces();
            return Ok(nitro_xml_pptx::edit::font_catalog::font_catalog_json(
                major,
                minor,
                &edit.session.host,
            )
            .to_string());
        }
        // The Undo and Redo lists (a read: no edit, no dirty state).
        if op == "host-undo-history" {
            return self.undo_history_op();
        }
        if op == "host-position" {
            let mut p =
                serde_json::json!({"scrollTop": 0, "scrollLeft": 0, "zoom": self.shell.zoom_pct});
            p["_ready"] = serde_json::json!(self.docx.as_ref().is_none_or(|d| d
                .viewer_model_complete()
                && d.paint_ready()
                && d.session.layout_complete()
                && d.paint_caught_up()));
            let key = match self.shell.format.as_str() {
                "xlsx" => "sheet",
                "docx" => "page",
                _ => "slide",
            };
            p[key] = serde_json::json!(self.shell.nav_index);
            if let Some(x) = self.xlsx.as_ref() {
                p["scrollTop"] = serde_json::json!(x.scroll_y);
                p["scrollLeft"] = serde_json::json!(x.scroll_x);
                if let Some((_, name)) = self
                    .shell
                    .tabs
                    .iter()
                    .find(|(i, _)| *i == self.shell.nav_index)
                {
                    p["sheetName"] = serde_json::json!(name);
                }
            }
            return Ok(p.to_string());
        }
        if op == "host-font-advances" {
            // The advances (CSS px, U+0020..U+007E, per font size) the browser lays the grid's Calibri text out with,
            // measured in the page by the host, so AutoFit Row Height counts the lines the browser really wraps to (#1262).
            let bad = |m: String| JsValue::from(OoxmlError::with_code("bad_argument", m));
            let v: serde_json::Value = serde_json::from_str(arg).map_err(|e| bad(e.to_string()))?;
            let list = |e: &serde_json::Value, key: &str| -> Result<Vec<f64>, JsValue> {
                e.get(key)
                    .and_then(|t| t.as_array())
                    .ok_or_else(|| bad(format!("host-font-advances needs a `{key}` array")))?
                    .iter()
                    .map(|n| {
                        n.as_f64()
                            .ok_or_else(|| bad(format!("`{key}` holds {n}, not an advance")))
                    })
                    .collect()
            };
            let mut sizes = Vec::new();
            for e in v
                .get("sizes")
                .and_then(|s| s.as_array())
                .ok_or_else(|| bad("host-font-advances needs a `sizes` array".into()))?
            {
                sizes.push(nitro_xml_xlsx::edit::wrap_metrics::MeasuredSize {
                    px: e
                        .get("px")
                        .and_then(|p| p.as_f64())
                        .ok_or_else(|| bad("a size needs `px`".into()))?,
                    regular: list(e, "regular")?,
                    bold: list(e, "bold")?,
                });
            }
            nitro_xml_xlsx::edit::wrap_metrics::set_measured_advances(&sizes).map_err(bad)?;
            // Rows AutoFit before the font arrived are shown at the height its lines need (#1316): the host paints
            // again when told so.
            let refit = self.xlsx.as_mut().is_some_and(|x| x.refit_shown_rows());
            return Ok(if refit { "{\"refit\":true}" } else { "{}" }.into());
        }
        if op == "host-column-text" {
            // Header AutoFit (#629): `sheet<TAB>col` -> `{"texts":[...]}` of displayed cell text.
            let Some(x) = self.xlsx.as_ref() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "unsupported",
                    "host-column-text is xlsx only",
                )));
            };
            let bad =
                || JsValue::from(OoxmlError::with_code("bad_range", "expected sheet<TAB>col"));
            let (sheet, col) = arg.split_once('\t').ok_or_else(bad)?;
            let sheet = sheet.parse::<usize>().map_err(|_| bad())?;
            let col = col.parse::<u32>().map_err(|_| bad())?;
            return x
                .column_texts(sheet, col)
                .map(|t| serde_json::json!({ "texts": t }).to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("bad_range", e)));
        }
        if op == "host-selection" {
            // Read-only snapshot for getSelection() (#561): xlsx `sheet<TAB>range` -> typed
            // values; pptx element id -> name, text and run lengths; docx bid -> run lengths.
            // Never edits or changes the selection.
            if let Some(x) = self.xlsx.as_mut() {
                let (sheet, range) = arg.split_once('\t').unwrap_or(("0", arg));
                let sheet = sheet.parse::<usize>().unwrap_or(0);
                return x
                    .cell_values(&self.bytes, sheet, range, HOST_SELECTION_CELL_CAP)
                    .map(|v| v.to_string())
                    .map_err(|e| JsValue::from(OoxmlError::with_code("bad_range", e)));
            }
            if let Some(p) = self.pptx.as_mut() {
                return Ok(p.host_shape(arg).to_string());
            }
            if let Some(d) = self.docx.as_ref() {
                return Ok(d.host_paragraph_runs(arg).to_string());
            }
            return Ok("{}".into());
        }
        if op == "host-range" {
            // getRange() (#630): `{ address, formulas, formats }` -> values (and formulas, number
            // formats) of any sheet range. Read-only, like host-selection.
            let p: serde_json::Value =
                serde_json::from_str(arg).map_err(|e| JsValue::from_str(&e.to_string()))?;
            let bytes = std::sync::Arc::clone(&self.bytes);
            let Some(x) = self.xlsx.as_mut() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "unsupported",
                    "getRange() reads spreadsheets only",
                )));
            };
            let Some(address) = p["address"].as_str().filter(|a| !a.trim().is_empty()) else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "bad_range",
                    "getRange() needs an address such as \"Sheet1!A1:F200\"",
                )));
            };
            return x
                .host_range(
                    &bytes,
                    address,
                    crate::xlsx::RangeReads {
                        formulas: p["formulas"].as_bool().unwrap_or(false),
                        formats: p["formats"].as_bool().unwrap_or(false),
                        styles: p["styles"].as_bool().unwrap_or(false),
                    },
                    HOST_RANGE_CELL_CAP,
                )
                .map(|v| v.to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("bad_range", e)));
        }
        if op == "host-edits" {
            // getEditList() (#698): Word edits since open, by stable paragraph id. Read-only.
            let Some(d) = self.docx.as_ref() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "unsupported",
                    "getEditList() is only available on <nitro-docx>",
                )));
            };
            let edits = d
                .edit
                .as_ref()
                .map(|e| e.session.host.edit_list())
                .unwrap_or_default();
            return Ok(
                serde_json::json!({ "schema": 1, "format": "docx", "edits": edits }).to_string(),
            );
        }
        if op == "host-doc-theme" {
            // getDocumentTheme(): the file's Office theme colours and fonts, for chrome that
            // matches the document. Read-only; `null` when the package has no theme.
            return crate::doc_theme::document_theme(&self.bytes)
                .map(|v| v.to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)));
        }
        if op == "host-content" {
            // getContent() (#630): the parsed model as `schema: 1` JSON. `arg` is
            // `{ offset, limit }`. Read-only: never edits, repaints or marks dirty.
            let p: serde_json::Value = if arg.is_empty() {
                serde_json::json!({})
            } else {
                serde_json::from_str(arg).map_err(|e| JsValue::from_str(&e.to_string()))?
            };
            let offset = p["offset"].as_u64().unwrap_or(0) as usize;
            let limit = p["limit"]
                .as_u64()
                .map_or(crate::host_content::DEFAULT_LIMIT, |n| n as usize);
            let bytes = std::sync::Arc::clone(&self.bytes);
            if let Some(x) = self.xlsx.as_mut() {
                return x
                    .host_content(&bytes)
                    .map(|v| v.to_string())
                    .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)));
            }
            if let Some(pp) = self.pptx.as_mut() {
                return crate::host_content::pptx_content(
                    pp,
                    offset,
                    limit,
                    p["formatting"].as_bool().unwrap_or(false),
                )
                .map(|v| v.to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)));
            }
            let mut completed = false;
            if let Some(docx) = self.docx.as_mut() {
                // The viewer opens only the first page's body; content needs the whole document.
                if !docx.viewer_model_complete() {
                    completed = docx
                        .flush_pending_body(bytes.as_ref())
                        .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
                    if docx.session.body_truncated {
                        completed |= docx
                            .session
                            .ensure_body_complete(bytes.as_ref())
                            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
                    }
                }
            }
            if completed {
                self.resync_docx_shell_diagnostics();
            }
            return Ok(match self.docx.as_ref() {
                // The view model, so ids match `getSelection()` and the DOM `data-bid`; edits
                // refresh it, so typing and undo are visible.
                Some(d) => {
                    let styles = d
                        .session
                        .model
                        .paragraph_styles
                        .as_ref()
                        .and_then(|s| s.get("styles"));
                    crate::host_content::docx_content(
                        &d.session.model.blocks,
                        styles,
                        offset,
                        limit,
                        p["formatting"].as_bool().unwrap_or(false),
                    )
                    .to_string()
                }
                None => {
                    return Err(JsValue::from(OoxmlError::with_code(
                        "no_document",
                        "no document is open",
                    )))
                }
            });
        }
        if matches!(op, "host-print-plan" | "host-print-page" | "host-print-end") {
            return self.print_op(op, arg);
        }
        if op == "headings" {
            let Some(x) = self.xlsx.as_mut() else {
                return Ok("{}".into());
            };
            x.headings = match arg {
                "hide" => Some(false),
                "show" => Some(true),
                _ => None,
            };
            process_frame(self);
            return self.shell_action("ui", "");
        }
        if op == "zoom-save" {
            // Ribbon / status-bar zoom: keep it as the sheet's zoomScale (see `persist_zoom`).
            let read_only = self.editor.read_only();
            if let Some(x) = self.xlsx.as_mut() {
                x.persist_zoom(&self.bytes, read_only)
                    .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
            }
            return self.shell_action("ui", "");
        }
        if op == "gridlines" {
            // Host `gridlines="hide|show"` option: paint-only, not an edit, never saved.
            let Some(x) = self.xlsx.as_mut() else {
                return Ok("{}".into());
            };
            x.gridlines = match arg {
                "hide" => Some(false),
                "show" => Some(true),
                _ => None,
            };
            process_frame(self);
            return self.shell_action("ui", "");
        }
        if op == "host-notes" {
            // Speaker notes of the active slide for the notes pane (#541): `{slide, notes, edit}`.
            // Read-only snapshot; never edits or changes the selection.
            let Some(p) = self.pptx.as_mut() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "unsupported",
                    "speaker notes exist only in presentations",
                )));
            };
            let slide = p.active;
            let notes = p
                .notes_text(slide)
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
            return Ok(
                serde_json::json!({ "slide": slide, "notes": notes.unwrap_or_default() })
                    .to_string(),
            );
        }
        if op == "host-slideshow" {
            // Slide Show data of one slide (`arg` = zero-based rail index, empty = active):
            // `{slide, notes, transition, steps, targets, debug}`. Read-only.
            let Some(p) = self.pptx.as_mut() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "unsupported",
                    "slide shows exist only in presentations",
                )));
            };
            let slide = if arg.trim().is_empty() {
                p.active
            } else {
                arg.trim().parse::<usize>().map_err(|_| {
                    JsValue::from(OoxmlError::with_code(
                        "bad_argument",
                        "slide index must be a whole number",
                    ))
                })?
            };
            return p
                .slide_show(slide)
                .map(|v| v.to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)));
        }
        if op == "host-autofilter-menu" {
            // `arg` is a column id, or empty for the active cell's column (Alt+Down).
            let Some(x) = self.xlsx.as_mut() else {
                return Ok("{}".into());
            };
            // "cell" is the cell context menu's question: the active cell's column on any row of the filter.
            let any_row = arg.trim() == "cell";
            // `table:<id>:<colId>` is a table header button's menu.
            if let Some(spec) = arg.trim().strip_prefix("table:") {
                let bad = || JsValue::from(OoxmlError::with_code("bad_col", "invalid table menu"));
                let (table_id, col_id) = spec.split_once(':').ok_or_else(bad)?;
                let table_id = table_id.parse::<u32>().map_err(|_| bad())?;
                let col_id = col_id.parse::<u32>().map_err(|_| bad())?;
                let sheet_idx = x.active;
                return x
                    .table_menu(&self.bytes, sheet_idx, table_id, col_id)
                    .map(|v| v.to_string())
                    .map_err(|e| JsValue::from(OoxmlError::with_code("autofilter_error", e)));
            }
            let col_id = match arg.trim() {
                "" | "active" | "cell" => None,
                n => Some(n.parse::<u32>().map_err(|_| {
                    JsValue::from(OoxmlError::with_code("bad_col", "invalid colId"))
                })?),
            };
            let sheet_idx = x.active;
            return x
                .autofilter_menu(&self.bytes, sheet_idx, col_id, any_row)
                .map(|v| v.to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("autofilter_error", e)));
        }
        if op == "format-cells" {
            let Some(x) = self.xlsx.as_mut() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "no_document",
                    "not an xlsx",
                )));
            };
            return x
                .number_dialog(&self.bytes, arg)
                .map(|v| v.to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("numfmt_failed", e)));
        }
        if op == "host-cf-rules" {
            let Some(x) = self.xlsx.as_mut() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "no_document",
                    "not an xlsx",
                )));
            };
            return x
                .cf_rules(&self.bytes, arg)
                .map(|v| v.to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("cf_rules_failed", e)));
        }
        if op == "host-dv-get" {
            let Some(x) = self.xlsx.as_mut() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "no_document",
                    "not an xlsx",
                )));
            };
            return x
                .dv_get(&self.bytes, arg)
                .map(|v| v.to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("dv_get_failed", e)));
        }
        if op == "xlsx-notes" {
            let Some(x) = self.xlsx.as_mut() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "no_document",
                    "not an xlsx",
                )));
            };
            return x
                .notes_get(&self.bytes, arg)
                .map(|v| v.to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("notes_get_failed", e)));
        }
        if op == "xlsx-comments" {
            let Some(x) = self.xlsx.as_ref() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "no_document",
                    "not an xlsx",
                )));
            };
            return x
                .comments_get(&self.bytes)
                .map(|v| v.to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("comments_get_failed", e)));
        }
        if op == "xlsx-pivot-list" {
            let bytes = std::sync::Arc::clone(&self.bytes);
            let Some(x) = self.xlsx.as_mut() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "no_document",
                    "not an xlsx",
                )));
            };
            return x
                .pivot_list(&bytes)
                .map(|v| v.to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)));
        }
        if op == "xlsx-slicer" {
            let bytes = std::sync::Arc::clone(&self.bytes);
            let Some(x) = self.xlsx.as_mut() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "no_document",
                    "not an xlsx",
                )));
            };
            let answer = x
                .slicer_op(&bytes, arg)
                .map_err(|e| JsValue::from(OoxmlError::with_code("slicer_failed", e)))?;
            process_frame(self);
            return Ok(answer.to_string());
        }
        if op == "host-table-detect" {
            let Some(x) = self.xlsx.as_mut() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "no_document",
                    "not an xlsx",
                )));
            };
            return x
                .table_detect(&self.bytes, arg)
                .map(|v| v.to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("table_detect_failed", e)));
        }
        if op == "host-selection-stats" {
            // The status bar's Average, Count, Sum...: `arg` is the sheet index, a line break and the selection.
            let Some(x) = self.xlsx.as_mut() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "no_document",
                    "not an xlsx",
                )));
            };
            let (sheet, refs) = arg.split_once('\n').unwrap_or(("0", arg));
            return sheet
                .parse::<usize>()
                .map_err(|e| e.to_string())
                .and_then(|i| x.selection_stats(&self.bytes, i, refs))
                .map(|v| v.to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("bad_range", e)));
        }
        if op == "host-table-styles" {
            // Word's Table Styles gallery: the built-in styles as sample tables in the document's theme.
            if let Some(d) = self.docx.as_ref() {
                return Ok(d.table_styles_json().to_string());
            }
            // The Format as Table gallery's thumbnails: the 60 built-in styles as sample tables in the workbook's theme.
            let Some(x) = self.xlsx.as_ref() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "no_document",
                    "not an xlsx",
                )));
            };
            return Ok(nitro_xml_xlsx::table_style::gallery_json(&x.workbook.theme).to_string());
        }
        if op == "host-pivot-styles" {
            // The PivotTable Styles gallery's thumbnails, in the shape of `host-table-styles`.
            let Some(x) = self.xlsx.as_ref() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "no_document",
                    "not an xlsx",
                )));
            };
            return Ok(nitro_xml_xlsx::pivot_style::gallery_json(&x.workbook.theme).to_string());
        }
        if op == "host-cf-gallery" {
            // The Conditional Formatting galleries' previews: the data bar colours, colour scale stops and icon drawings.
            if self.xlsx.is_none() {
                return Err(JsValue::from(OoxmlError::with_code(
                    "no_document",
                    "not an xlsx",
                )));
            }
            return Ok(nitro_xml_xlsx::cf::author::gallery_json().to_string());
        }
        if op == "host-cf-describe" {
            let Some(x) = self.xlsx.as_mut() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "no_document",
                    "not an xlsx",
                )));
            };
            return x
                .cf_describe(&self.bytes, arg)
                .map(|v| v.to_string())
                .map_err(|e| JsValue::from(OoxmlError::with_code("cf_rules_failed", e)));
        }
        if op == "host-sort-dialog" {
            let Some(x) = self.xlsx.as_mut() else {
                return Ok("{}".into());
            };
            return x.sort_dialog().map(|v| v.to_string()).map_err(|e| {
                JsValue::from(OoxmlError::with_code(
                    "sort_failed",
                    plain_pivot_message(e.to_string()),
                ))
            });
        }
        if op == "xlsx-pivots" {
            // Test-only (visual parity harness): paint pivots as plain cached cells, like the oracle.
            let Some(x) = self.xlsx.as_mut() else {
                return Ok("{}".into());
            };
            x.hide_pivots = arg == "hide";
            process_frame(self);
            return self.shell_action("ui", "");
        }
        if op == "docx-spacing" {
            // Test-only (visual parity harness): space the paragraphs as the oracle does, not as Word does.
            let Some(d) = self.docx.as_mut() else {
                return Ok("{}".into());
            };
            d.session.space_as_reference();
            process_frame(self);
            return self.shell_action("ui", "");
        }
        if op == "view-filter" {
            // Filtering in a read-only viewer: shown, never saved, never dirty.
            if !self.editor.read_only() {
                return Err(JsValue::from(OoxmlError::with_code(
                    "bad_shell_action",
                    "view-filter is for read-only viewers; an editable one filters with applyEdit",
                )));
            }
            let spec: serde_json::Value = serde_json::from_str(arg)
                .map_err(|e| JsValue::from(OoxmlError::with_code("bad_argument", e.to_string())))?;
            let bytes = std::sync::Arc::clone(&self.bytes);
            let Some(x) = self.xlsx.as_mut() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "unsupported",
                    "filtering reads spreadsheets only",
                )));
            };
            x.view_filter(&bytes, &spec).map_err(|e| {
                JsValue::from(OoxmlError::with_code(
                    "filter_failed",
                    plain_pivot_message(e.to_string()),
                ))
            })?;
            process_frame(self);
            return self.shell_action("ui", "");
        }
        if op == "host-scroll" {
            let p: serde_json::Value =
                serde_json::from_str(arg).map_err(|e| JsValue::from_str(&e.to_string()))?;
            let Some(x) = self.xlsx.as_mut() else {
                return Err(JsValue::from(OoxmlError::with_code(
                    "unsupported",
                    "host-scroll is for spreadsheets",
                )));
            };
            x.set_host_scroll(p["scrollLeft"].as_f64(), p["scrollTop"].as_f64())
                .map_err(|e| JsValue::from(OoxmlError::with_code("bad_shell_action", e)))?;
            process_frame(self);
            return self.shell_action("host-position", "");
        }
        if matches!(
            op,
            "formula-cancel"
                | "formula-commit"
                | "formula-fx"
                | "formula-expand"
                | "formula-focus"
                | "save"
        ) {
            return self.editor_chrome_op(op);
        }
        // Pointer events flushed just before a selection read (copy, ui) must act first, as in
        // editorKey: Ctrl+V right after a click would otherwise paste at the old selection.
        if matches!(
            op,
            "copy"
                | "ui"
                | ""
                | "zoom-fit-width"
                | "zoom-fit-page"
                | "docx-copy"
                | "docx-paste"
                | "pptx-paste"
                | "xlsx-edit-paste"
        ) && self.events.len() > 0
        {
            process_frame(self);
        }
        if op.starts_with("validation-") {
            return self.validation_shell_op(op, arg);
        }
        if let Some(r) = self.find_replace_op(op, arg) {
            return r;
        }
        if let Some(r) = self.names_op(op, arg) {
            return r;
        }
        if let Some(r) = self.cell_menu_op(op, arg) {
            return r;
        }
        if let Some(r) = self.go_to_special_op(op, arg) {
            return r;
        }
        if let Some(r) = self.formulas_op(op, arg) {
            return r;
        }
        if let Some(r) = self.auditing_op(op, arg) {
            return r;
        }
        if let Some(r) = self.error_check_op(op, arg) {
            return r;
        }
        if op == "host-outline" {
            // Asked after every edit: reads the sheet on screen, never builds an edit session for it.
            let sheet = self.xlsx.as_ref().and_then(|x| x.active_sheet());
            return Ok(sheet
                .map(nitro_xml_xlsx::edit::outline::outline_json)
                .unwrap_or_else(|| serde_json::json!({ "rows": [], "cols": [] }))
                .to_string());
        }
        if op == "host-data-tool" {
            return self.data_tool_op(arg);
        }
        if op == "host-protection" {
            return self.protection_op(arg);
        }
        if let Some(r) = self.fill_op(op, arg) {
            return r;
        }
        if let Some(r) = self.clip_op(op, arg) {
            return r;
        }
        if op == "cmd" {
            if self.pptx.is_some() && self.events.len() > 0 {
                // A click right before Delete / Ctrl+V must select before the command acts.
                process_frame(self);
            }
            return self.dispatch_chrome_command(arg);
        }
        if op == "fill-color" || op == "font-color" {
            return self.dispatch_color_pick(op, arg);
        }
        if op == "hyperlink-block" {
            let hit = arg.rsplit_once(',').and_then(|(block, run)| {
                self.docx
                    .as_ref()?
                    .hyperlink_block_at(block, run.parse().ok()?)
            });
            return Ok(serde_json::json!({ "p": hit.map(|h| serde_json::json!({
                "target": h.pending.target, "location": h.pending.location
            })) })
            .to_string());
        }
        if let Some(r) = self.spell_op(op, arg) {
            return r;
        }
        if op == "docx-caret" {
            return self.docx_caret(arg);
        }
        if op == "docx-story" {
            return self.docx_story(arg);
        }
        if op == "docx-picture" {
            return self.docx_picture(arg);
        }
        if op == "docx-word-at" {
            return crate::word_nav::word_at_json(arg)
                .map_err(|e| JsValue::from(OoxmlError::with_code("bad_argument", e)));
        }
        if op == "pptx-word-nav" {
            return crate::word_nav::pptx_nav_json(arg)
                .map_err(|e| JsValue::from(OoxmlError::with_code("bad_argument", e)));
        }
        if op == "docx-sel-delete" {
            return self.docx_sel_delete(arg);
        }
        if op == "docx-sel-format" {
            return self.docx_sel_format(arg);
        }
        // AutoCorrect as you type: the options as JSON (an absent one is on), or nothing to turn it off.
        if matches!(op, "pptx-autocorrect" | "docx-autocorrect") {
            let opts = if arg.is_empty() {
                None
            } else {
                Some(serde_json::from_str(arg).map_err(|e| {
                    JsValue::from(OoxmlError::with_code("bad_argument", e.to_string()))
                })?)
            };
            if let Some(pptx) = self.pptx.as_mut() {
                pptx.autocorrect = opts;
            } else if let Some(docx) = self.docx.as_mut() {
                docx.autocorrect = opts;
            }
            return Ok("{}".into());
        }
        if op == "pptx-caret" {
            return self.pptx_caret_op(arg);
        }
        if op == "pptx-sel-state" {
            return self.pptx_sel_state_op(arg);
        }
        if op == "pptx-mode" {
            return self.pptx_mode_op(arg);
        }
        if op == "pptx-cell" {
            return self.pptx_cell_op(arg);
        }
        if op == "pptx-cell-range" {
            return self.pptx_cell_range_op(arg);
        }
        if op == "pptx-discard-empty" {
            return self.pptx_discard_empty_op();
        }
        if op == "pptx-tab" {
            return self.pptx_tab_op(arg);
        }
        if op == "pptx-sel-delete" {
            return self.pptx_sel_delete_op(arg);
        }
        if op == "pptx-sel-replace" {
            return self.pptx_sel_replace_op(arg);
        }
        if op == "docx-sel-replace" {
            return self.docx_sel_replace_op(arg);
        }
        if op == "docx-paste" {
            return self.docx_paste_op(arg);
        }
        if op == "docx-copy" {
            return self.docx_copy_op(arg);
        }
        if op == "pptx-paste" {
            return self.pptx_paste_op(arg);
        }
        if op == "xlsx-edit-paste" {
            return self.xlsx_edit_paste_op(arg);
        }
        if op == "ui" || op.is_empty() {
            // `arg` "f" / "b": a JS frame took over the ribbon / handed it back (see `ShellState::frame_chrome`).
            let frame = match arg {
                "f" => Some(true),
                "b" => Some(false),
                _ => None,
            };
            if frame == Some(self.shell.frame_chrome) {
                // Already in that mode: nothing to rebuild or resend.
                return Ok("{}".into());
            }
            if arg == "full" {
                // A caller that is about to read the chrome (a context menu's rows) needs this answer to carry it:
                // the delta against what was last handed out is empty when a frame still being painted holds it.
                self.invalidate_chrome_delta();
            }
            if let Some(on) = frame {
                self.shell.frame_chrome = on;
                // Only an xlsx editor's chrome differs between the two (see `chrome_rest_html`).
                if self.xlsx.is_some() {
                    self.shell.touch_chrome_rest();
                    self.last_chrome_html = None;
                    self.last_chrome_rest = None;
                    self.last_formula_html = None;
                }
            }
            self.refresh_formula_bar();
            let mut ui = ShellUi::to_json(&self.shell, &self.editor);
            // The selected chart (id, type, source range, title) for the loader's chart menu and ribbon tab.
            if let (Some(chart), Some(obj)) = (
                self.xlsx.as_ref().and_then(|x| x.selected_chart_json()),
                ui.as_object_mut(),
            ) {
                obj.insert("chart".into(), chart);
            }
            let mut out = serde_json::Map::new();
            Self::insert_chrome_delta(&mut out, self.chrome_delta_from_ui());
            out.insert("ui".into(), ui);
            return Ok(serde_json::Value::Object(out).to_string());
        }
        let action = ShellAction::parse(op, arg).ok_or_else(|| {
            JsValue::from(OoxmlError::with_code(
                "bad_shell_action",
                format!("unknown shell action {op}"),
            ))
        })?;
        let prev_selection = self.shell.selection_ref.clone();
        let mut result = apply_action(&mut self.shell, &action);
        match &action {
            ShellAction::FindQuery(_) | ShellAction::FindOpts { .. } => {
                self.run_find()?;
                result.reopen_paint = false;
            }
            ShellAction::Copy => {
                let text = if self.xlsx.is_some() {
                    self.copy_selection_tsv()?
                } else if self.pptx.is_some() {
                    self.copy_pptx_selection()?
                } else if self.docx.is_some() {
                    self.copy_docx_plain()
                } else {
                    String::new()
                };
                if self.xlsx.is_some() {
                    result.copy_cells = self.copy_selection_inputs()?;
                }
                self.shell.last_copy = text.clone();
                result.copy_text = Some(text);
            }
            ShellAction::SelectRef(r) => {
                if let Some(xlsx) = self.xlsx.as_mut() {
                    match xlsx.apply_selection_ref(r) {
                        Ok(normalized) => {
                            self.shell.selection_ref = normalized;
                            result.reopen_paint = true;
                        }
                        Err(e) => {
                            return Err(JsValue::from(OoxmlError::with_code("bad_selection", e)));
                        }
                    }
                } else if let Some(pptx) = self.pptx.as_mut() {
                    if looks_like_element_id(r) && pptx.select_element_id(r) {
                        self.shell.selection_ref = r.clone();
                        result.reopen_paint = true;
                    } else {
                        self.shell.selection_ref = prev_selection;
                    }
                } else if let Some(docx) = self.docx.as_ref() {
                    if docx.has_block_id(r) {
                        self.shell.selection_ref = r.clone();
                    } else {
                        self.shell.selection_ref = prev_selection;
                    }
                }
            }
            ShellAction::HyperlinkAt { sheet, row, col } => {
                if self.xlsx.is_some() {
                    self.activate_hyperlink(*sheet, *row, *col)?;
                } else if self.docx.is_some() {
                    self.activate_docx_hyperlink(*row, *col)?;
                } else if self.pptx.is_some() {
                    // TODO(#27): slide elements do not expose a:hlinkClick targets.
                    let _ = (sheet, row, col);
                    self.shell.pending_hyperlink = None;
                }
            }
            ShellAction::Present(on) => {
                let Some(pptx) = self.pptx.as_mut() else {
                    return Err(JsValue::from(OoxmlError::with_code(
                        "bad_shell_action",
                        "present is a pptx action",
                    )));
                };
                pptx.set_presenting(*on);
                result.reopen_paint = true;
            }
            ShellAction::SlideMargin(m) => {
                let Some(pptx) = self.pptx.as_mut() else {
                    return Err(JsValue::from(OoxmlError::with_code(
                        "bad_shell_action",
                        "slide-margin is a pptx action",
                    )));
                };
                pptx.set_desk_margin(*m);
                result.reopen_paint = true;
            }
            ShellAction::ZoomFit(mode) => {
                let Some(docx) = self.docx.as_mut() else {
                    return Err(JsValue::from(OoxmlError::with_code(
                        "unsupported_zoom_fit",
                        format!("{op} is only supported for docx"),
                    )));
                };
                let pct = docx
                    .fit_zoom_pct(*mode)
                    .map_err(|e| JsValue::from(OoxmlError::with_code("zoom_fit_unavailable", e)))?;
                docx.fit = Some(*mode);
                self.shell.set_zoom_exact(pct);
            }
            ShellAction::ZoomIn | ShellAction::ZoomOut | ShellAction::ZoomSet(_) => {
                if let Some(docx) = self.docx.as_mut() {
                    docx.fit = None;
                }
            }
            ShellAction::Sheet(_) | ShellAction::NavNext | ShellAction::NavPrev => {}
            _ => {}
        }
        if let Some(idx) = result.navigate_sheet {
            if let Some(xlsx) = self.xlsx.as_mut() {
                xlsx.set_active_sheet(&self.bytes, idx as usize)
                    .map_err(|e| JsValue::from(OoxmlError::with_code("bad_sheet", e)))?;
                self.shell.nav_index = idx;
                // The Name Box and the host read the shell's selection: it is the new sheet's, not the one left behind.
                // An editor opens a sheet nobody has selected on A1, which is where the formula bar already reads.
                let selection = match xlsx.selection_ref_now() {
                    Some(sel) => Some(sel),
                    None if !self.editor.read_only() => Some(
                        xlsx.apply_selection_ref("A1")
                            .map_err(|e| JsValue::from(OoxmlError::with_code("bad_sheet", e)))?,
                    ),
                    None => None,
                };
                if let Some(sel) = selection {
                    self.shell.selection_ref = sel;
                    self.shell.touch_ui();
                    result.reopen_paint = true;
                }
            }
            if let Some(pptx) = self.pptx.as_mut() {
                pptx.set_active_slide(idx as usize)
                    .map_err(|e| JsValue::from(OoxmlError::with_code("bad_slide", e)))?;
                self.shell.nav_index = idx;
            }
            if let Some(docx) = self.docx.as_mut() {
                docx.set_active_page(idx as usize)
                    .map_err(|e| JsValue::from(OoxmlError::with_code("bad_page", e)))?;
                self.shell.nav_index = idx;
            }
        }
        if let Some((row, col)) = result.scroll_to {
            if let Some(xlsx) = self.xlsx.as_mut() {
                xlsx.scroll_to_cell(row, col);
            }
            result.reopen_paint = true;
        }
        if matches!(action, ShellAction::Sheet(_)) {
            if let Some(xlsx) = self.xlsx.as_ref() {
                self.shell.set_zoom(xlsx.active_view_zoom());
            }
        }
        if let Some(xlsx) = self.xlsx.as_mut() {
            xlsx.set_zoom_pct(self.shell.zoom_pct);
        }
        if result.reopen_paint
            || matches!(
                action,
                ShellAction::ZoomIn
                    | ShellAction::ZoomOut
                    | ShellAction::ZoomSet(_)
                    | ShellAction::ZoomFit(_)
                    | ShellAction::Sheet(_)
                    | ShellAction::NavNext
                    | ShellAction::NavPrev
                    | ShellAction::FindNext
                    | ShellAction::FindPrev
            )
        {
            let t1 = now_ms();
            process_frame(self);
            self.shell.diagnostics.paint_ms = now_ms() - t1;
        }
        let pending = self.shell.take_pending_hyperlink().map(|h| {
            let mut m = serde_json::Map::new();
            m.insert("open".into(), serde_json::json!(h.open));
            if let Some(t) = h.target {
                m.insert("target".into(), serde_json::Value::String(t));
            }
            if let Some(l) = h.location {
                m.insert("location".into(), serde_json::Value::String(l));
            }
            if let Some(tip) = h.tooltip {
                m.insert("tooltip".into(), serde_json::Value::String(tip));
            }
            serde_json::Value::Object(m)
        });
        self.refresh_formula_bar();
        let ui = ShellUi::to_json(&self.shell, &self.editor);
        let mut out = serde_json::Map::new();
        Self::insert_chrome_delta(&mut out, self.chrome_delta_from_ui());
        out.insert("c".into(), serde_json::json!(result.copy_text));
        out.insert("copyText".into(), serde_json::json!(result.copy_text));
        out.insert("cells".into(), serde_json::json!(result.copy_cells));
        out.insert(
            "p".into(),
            pending.clone().unwrap_or(serde_json::Value::Null),
        );
        out.insert(
            "pendingHyperlink".into(),
            pending.unwrap_or(serde_json::Value::Null),
        );
        out.insert("ui".into(), ui);
        Ok(serde_json::Value::Object(out).to_string())
    }

    /// Copy interned strings `from..` for the loader (`resolve` on the main thread / worker). The table only
    /// grows, so a caller that keeps what it already has asks for the new tail alone.
    #[wasm_bindgen(js_name = exportStrings)]
    pub fn export_strings(&self, from: u32) -> Array {
        let out = Array::new();
        for i in from..self.strings.len() {
            out.push(&JsValue::from(self.strings.resolve(i).unwrap_or("")));
        }
        out
    }

    /// Apply host `fontSource` in one call (loader API: omitted / string / false / `"off"` / function).
    ///
    /// - `undefined` → upstream Google Fonts CSS2 base
    /// - `false`, `"off"`, or `""` → remote fetch off
    /// - non-empty string → CSS2-compatible base URL (mirror)
    /// - function `(families: string[]) => href | null` → host resolver
    #[wasm_bindgen(js_name = setFontSource)]
    pub fn set_font_source(&mut self, value: JsValue) -> Result<(), JsValue> {
        if value.is_undefined() {
            self.set_font_source_default();
            return Ok(());
        }
        if value.is_null() {
            return Err(JsValue::from_str(
                "fontSource must be a CSS2 base URL string, false/\"off\", a resolver function, or omitted",
            ));
        }
        if let Some(b) = value.as_bool() {
            if b {
                return Err(JsValue::from_str(
                    "fontSource must be a CSS2 base URL string, false/\"off\", a resolver function, or omitted",
                ));
            }
            self.set_font_source_off();
            return Ok(());
        }
        if let Some(s) = value.as_string() {
            if s.is_empty() || s == "off" {
                self.set_font_source_off();
            } else {
                self.set_font_source_base_url(s);
            }
            return Ok(());
        }
        if value.is_function() {
            self.set_font_source_resolver(Function::from(value));
            return Ok(());
        }
        Err(JsValue::from_str(
            "fontSource must be a CSS2 base URL string, false/\"off\", a resolver function, or omitted",
        ))
    }

    /// Plan a webfont stylesheet for already-matched catalogue fragments.
    ///
    /// Returns the href the host may inject as `<link rel=stylesheet>`, or
    /// `undefined` when nothing should be fetched. With fetch off, pushes
    /// `font_substitution` warnings for each requested family and returns
    /// `undefined` (no network request).
    ///
    /// `catalogue_fragments` / `requested_families` are JS string arrays.
    #[wasm_bindgen(js_name = planWebfontStylesheet)]
    pub fn plan_webfont_stylesheet(
        &mut self,
        catalogue_fragments: Array,
        requested_families: Array,
    ) -> Option<String> {
        let fragments = array_to_strings(&catalogue_fragments);
        let requested = array_to_strings(&requested_families);

        if let Some(resolve) = self.font_source_resolver.clone() {
            // Host resolver owns the final URL; still refuse to call it when
            // the configured source is Off (resolver cleared by setFontSourceOff).
            if !self.font_source.allows_remote_fetch() {
                self.record_font_substitutions(&requested);
                return None;
            }
            let families_js = Array::new();
            for f in &requested {
                families_js.push(&JsValue::from_str(f));
            }
            match resolve.call1(&JsValue::NULL, &families_js) {
                Ok(v) if v.is_null() || v.is_undefined() => {
                    self.record_font_substitutions(&requested);
                    None
                }
                Ok(v) => v.as_string().or_else(|| {
                    // JsString / other stringy values
                    let s: String = JsString::from(v).into();
                    if s.is_empty() || s == "undefined" || s == "null" {
                        self.record_font_substitutions(&requested);
                        None
                    } else {
                        Some(s)
                    }
                }),
                Err(_) => {
                    self.record_font_substitutions(&requested);
                    None
                }
            }
        } else {
            let (href, subs) = resolve_webfont_plan(&self.font_source, &fragments, &requested);
            for sub in subs {
                let message = sub.message();
                self.shell
                    .diagnostics
                    .ingest_warning(FONT_SUBSTITUTION_CODE, &message, None);
                self.shell.touch_chrome_rest();
                self.warnings.push(Warning::new(
                    FONT_SUBSTITUTION_CODE.to_owned(),
                    message,
                    None,
                ));
            }
            href
        }
    }

    /// Size of the held document in bytes.
    #[wasm_bindgen(getter, js_name = byteLength)]
    pub fn byte_length(&self) -> usize {
        self.bytes.len()
    }

    /// Names the document state the undo history is at: equal values mean equal content, so a host
    /// compares it with the value taken at save to know about unsaved changes without serialising.
    /// View-only changes (zoom, selection, active sheet or slide, review display) do not move it.
    /// An unedited document, or one with no edit session yet, is 0.
    #[wasm_bindgen(js_name = editPosition)]
    pub fn edit_position(&self) -> f64 {
        let id = if let Some(x) = self.xlsx.as_ref() {
            x.edit.as_ref().map(|e| e.history_stamp())
        } else if let Some(p) = self.pptx.as_ref() {
            p.edit.as_ref().map(|e| e.session.history.stamp())
        } else {
            self.docx
                .as_ref()
                .and_then(|d| d.edit.as_ref())
                .map(|e| e.session.history.stamp())
        };
        id.unwrap_or(0.0)
    }

    /// Copy of the held package bytes (for host crash recovery / edit journal).
    #[wasm_bindgen(js_name = takePackageBytes)]
    pub fn take_package_bytes(&self) -> Vec<u8> {
        self.bytes.as_ref().to_vec()
    }

    /// Resolve an interned string id, or `undefined` if unknown.
    pub fn resolve(&self, id: u32) -> Option<String> {
        self.strings.resolve(id).map(str::to_owned)
    }

    /// True while a docx still has pages to lay out or paint: the loader ticks again next frame, so a view
    /// rebuilt after an edit fills back in without waiting for input.
    #[wasm_bindgen(getter)]
    pub fn more(&self) -> bool {
        self.docx
            .as_ref()
            .is_some_and(|d| !d.paint_caught_up() || !d.session.layout_complete())
            // A slide whose text is being fitted to its box is measured again at each size it tries.
            || self.refit_pending() > 0
    }

    /// True when the pending frame appends to the DOM already painted (the loader keeps its nodes).
    #[wasm_bindgen(getter, js_name = frameAppend)]
    pub fn frame_append(&self) -> bool {
        self.frame_append
    }

    /// Take the current frame's command bytes (loader applies them in one pass).
    #[wasm_bindgen(js_name = takeFrameCommands)]
    pub fn take_frame_commands(&mut self) -> Vec<u8> {
        if let Some(xlsx) = self.xlsx.as_mut() {
            xlsx.frame_taken();
        }
        self.commands.take()
    }

    /// Number of pending (not yet taken) measure requests.
    #[wasm_bindgen(getter, js_name = measureCount)]
    pub fn measure_count(&self) -> usize {
        self.measures.len()
    }

    /// Late batch replies dropped for echoing an older generation (layout, measure and outline together).
    /// Stale, not an error: the host side lost a race and the current batch still gets its own reply.
    #[wasm_bindgen(getter, js_name = staleBatchReplies)]
    pub fn stale_batch_replies(&self) -> u32 {
        self.measures
            .stale_replies()
            .saturating_add(self.outlines.stale_replies())
            .saturating_add(self.layout_reads.stale_replies())
    }

    /// Take pending measure requests for the loader (clears the queue).
    ///
    /// Returns a JS array `[Uint32Array fonts, Float32Array sizes, Uint32Array texts, generation]`; the reply echoes `generation`
    /// (older takes' late replies are dropped).
    #[wasm_bindgen(js_name = takeMeasureReqs)]
    pub fn take_measure_reqs(&mut self) -> Array {
        let (fonts, sizes, texts) = self.measures.take_requests();
        let out = Array::new();
        out.push(&js_sys::Uint32Array::from(fonts.as_slice()).into());
        out.push(&js_sys::Float32Array::from(sizes.as_slice()).into());
        out.push(&js_sys::Uint32Array::from(texts.as_slice()).into());
        out.push(&JsValue::from(self.measures.generation()));
        out
    }

    /// Loader writes measured widths back (one `f64` per taken/awaiting request).
    #[wasm_bindgen(js_name = setMeasureResults)]
    pub fn set_measure_results(
        &mut self,
        widths: &[f64],
        generation: Option<u32>,
    ) -> Result<(), JsValue> {
        let g = require_batch_generation(generation, "setMeasureResults")?;
        self.measures.set_results_gen(g, widths).map_err(|e| {
            JsValue::from(OoxmlError::with_code("measure_len_mismatch", e.to_string()))
        })
    }

    /// Pending outline probe count (WordArt). Kept so the host can dynamic-import
    /// the outline chunk only when `outlineCount > 0` (#27).
    #[wasm_bindgen(getter, js_name = outlineCount)]
    pub fn outline_count(&self) -> usize {
        self.outlines.len()
    }

    /// Take pending outline requests (clears the queue).
    /// Returns `[Uint32Array fonts, Uint32Array chars, Float32Array sizes, generation]`.
    #[wasm_bindgen(js_name = takeOutlineReqs)]
    pub fn take_outline_reqs(&mut self) -> Array {
        let (fonts, chars, sizes) = self.outlines.take_requests();
        let out = Array::new();
        out.push(&js_sys::Uint32Array::from(fonts.as_slice()).into());
        out.push(&js_sys::Uint32Array::from(chars.as_slice()).into());
        out.push(&js_sys::Float32Array::from(sizes.as_slice()).into());
        out.push(&JsValue::from(self.outlines.generation()));
        out
    }

    /// Packed contour results from `loader/lazy/glyph-outline.js` (no Reflect in glue).
    /// Per request: `ring_count`, then per ring `point_count` + `(x,y)` pairs; `0` = none.
    #[wasm_bindgen(js_name = setOutlineResults)]
    pub fn set_outline_results(
        &mut self,
        packed: &[f64],
        generation: Option<u32>,
    ) -> Result<(), JsValue> {
        use nitro_xml_render::GlyphContours;

        let g = require_batch_generation(generation, "setOutlineResults")?;
        if g != self.outlines.generation() {
            self.outlines.note_stale_reply();
            return Ok(());
        }

        let awaiting = self.outlines.awaiting();
        let mut parsed: Vec<Option<GlyphContours>> = Vec::with_capacity(awaiting);
        let mut i = 0usize;
        for _ in 0..awaiting {
            if i >= packed.len() {
                return Err(JsValue::from(OoxmlError::with_code(
                    "outline_len_mismatch",
                    "packed outline buffer truncated",
                )));
            }
            let ring_count = packed[i] as usize;
            i += 1;
            if ring_count == 0 {
                parsed.push(None);
                continue;
            }
            let mut contours: GlyphContours = Vec::with_capacity(ring_count);
            for _ in 0..ring_count {
                if i >= packed.len() {
                    return Err(JsValue::from(OoxmlError::with_code(
                        "outline_len_mismatch",
                        "packed outline buffer truncated",
                    )));
                }
                let point_count = packed[i] as usize;
                i += 1;
                let need = point_count.saturating_mul(2);
                if i + need > packed.len() {
                    return Err(JsValue::from(OoxmlError::with_code(
                        "outline_len_mismatch",
                        "packed outline buffer truncated",
                    )));
                }
                let mut ring = Vec::with_capacity(point_count);
                for _ in 0..point_count {
                    ring.push((packed[i], packed[i + 1]));
                    i += 2;
                }
                if !ring.is_empty() {
                    contours.push(ring);
                }
            }
            parsed.push(if contours.is_empty() {
                None
            } else {
                Some(contours)
            });
        }
        self.outlines
            .set_results(parsed)
            .map_err(|e| JsValue::from(OoxmlError::with_code("outline_len_mismatch", e)))
    }

    /// `a:spAutoFit` text boxes whose measured height is not yet in the model. A save waits
    /// for this to reach 0 so it never writes a stale `a:ext/@cy`.
    #[wasm_bindgen(getter, js_name = refitPending)]
    pub fn refit_pending(&self) -> u32 {
        self.pptx
            .as_ref()
            .map_or(0, |p| p.sp_autofit.pending_refits(p.active) as u32)
    }

    /// Slides other than the shown one with unmeasured autofit shapes, comma separated.
    #[wasm_bindgen(getter, js_name = refitOtherSlides)]
    pub fn refit_other_slides(&self) -> String {
        self.pptx.as_ref().map_or_else(String::new, |p| {
            p.sp_autofit
                .pending_other_slides(p.active)
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",")
        })
    }

    /// Refits written into the model so far: a save that keeps seeing new commits is following
    /// live typing, not stuck.
    #[wasm_bindgen(getter, js_name = refitCommits)]
    pub fn refit_commits(&self) -> u32 {
        self.pptx.as_ref().map_or(0, |p| p.refit_commits)
    }

    /// Pending layout requests not yet taken for a frame.
    #[wasm_bindgen(getter, js_name = layoutCount)]
    pub fn layout_count(&self) -> usize {
        self.layout_reads.len()
    }

    #[wasm_bindgen(js_name = layoutNodePtr)]
    pub fn layout_node_ptr(&self) -> *const u32 {
        self.layout_reads.node_id.as_ptr()
    }

    #[wasm_bindgen(js_name = layoutKindPtr)]
    pub fn layout_kind_ptr(&self) -> *const u8 {
        self.layout_reads.kind.as_ptr()
    }

    #[wasm_bindgen(js_name = layoutPropPtr)]
    pub fn layout_prop_ptr(&self) -> *const u32 {
        self.layout_reads.prop_id.as_ptr()
    }

    /// Take pending layout requests for post-apply read-back (clears the queue).
    ///
    /// Returns a JS array `[Uint32Array nodes, Uint8Array kinds, Uint32Array props, generation]`.
    #[wasm_bindgen(js_name = takeLayoutReqs)]
    pub fn take_layout_reqs(&mut self) -> Array {
        let (nodes, kinds, props) = self.layout_reads.take_requests();
        let out = Array::new();
        out.push(&js_sys::Uint32Array::from(nodes.as_slice()).into());
        out.push(&js_sys::Uint8Array::from(kinds.as_slice()).into());
        out.push(&js_sys::Uint32Array::from(props.as_slice()).into());
        out.push(&JsValue::from(self.layout_reads.generation()));
        out
    }

    /// Loader writes packed layout results (`awaiting * 4` f64s) in one call.
    #[wasm_bindgen(js_name = setLayoutResults)]
    pub fn set_layout_results(
        &mut self,
        values: &[f64],
        generation: Option<u32>,
    ) -> Result<(), JsValue> {
        let g = require_batch_generation(generation, "setLayoutResults")?;
        self.layout_reads.set_results_gen(g, values).map_err(|e| {
            JsValue::from(OoxmlError::with_code(
                "layout_read_len_mismatch",
                e.to_string(),
            ))
        })?;
        // Where each text shape's text is painted decides what a click lands on, so it is kept as the reply comes
        // in rather than at the next paint (which also takes the reply for the refits).
        if let Some(p) = self.pptx.as_mut() {
            if self.layout_reads.awaiting() == 0 {
                let active = p.active;
                p.sp_autofit
                    .slide_mut(active)
                    .absorb_text_extents(&self.layout_reads.values);
            }
        }
        Ok(())
    }

    /// Decode and enqueue a compact event batch from the loader (≤1 batch/frame).
    #[wasm_bindgen(js_name = pushEventBatch)]
    pub fn push_event_batch(&mut self, bytes: &[u8]) -> Result<u32, JsValue> {
        match events::decode_batch(bytes) {
            Ok(batch) => {
                let n = batch.len() as u32;
                self.events.extend(batch);
                Ok(n)
            }
            Err(e) => Err(JsValue::from(e)),
        }
    }

    /// Chrome HTML when the shell UI changed (formula bar follows the selection). `None` if clean.
    #[wasm_bindgen(js_name = takeChromeIfDirty)]
    pub fn take_chrome_if_dirty(&mut self) -> Option<String> {
        if !self.shell.dirty_ui {
            return None;
        }
        self.shell.dirty_ui = false;
        if self.editor.read_only() || !self.editor.loaded() {
            return None;
        }
        self.refresh_formula_bar();
        self.pending_formula_chrome = None;
        let delta = self.chrome_delta_from_ui();
        match delta {
            ChromeDelta::None => None,
            ChromeDelta::Full(h) => Some(h),
            ChromeDelta::Formula(f) => {
                self.pending_formula_chrome = Some(f);
                None
            }
        }
    }

    /// Formula-bar HTML when only `.xfb` changed since the last chrome update (`takeChromeIfDirty` first).
    #[wasm_bindgen(js_name = takeFormulaChromeIfDirty)]
    pub fn take_formula_chrome_if_dirty(&mut self) -> Option<String> {
        self.pending_formula_chrome.take()
    }

    /// Save the open document. Unedited documents return the original bytes (#68).
    #[wasm_bindgen(js_name = saveDocument)]
    pub fn save_document(&mut self) -> Result<Vec<u8>, JsValue> {
        let saved = self.save_document_model()?;
        if !self.repair_late {
            return Ok(saved);
        }
        // Damage found after the open: the saved package must not carry it.
        match nitro_xml::opc::opc::repair::repair_package(&saved) {
            Ok(Some(fixed)) => Ok(fixed),
            Ok(None) => Ok(saved),
            Err(e) => Err(JsValue::from(OoxmlError::with_code(
                "save_failed",
                e.to_string(),
            ))),
        }
    }

    /// Before a save: put the cell being typed in Excel into the document, with its editor left open (#572).
    #[wasm_bindgen(js_name = commitForSave)]
    pub fn commit_for_save(&mut self) -> bool {
        !self.editor.read_only() && self.xlsx.as_mut().is_some_and(|x| x.commit_for_save())
    }

    fn save_document_model(&mut self) -> Result<Vec<u8>, JsValue> {
        if self.xlsx.is_some() {
            let xlsx = self
                .xlsx
                .as_mut()
                .ok_or_else(|| JsValue::from(OoxmlError::with_code("no_document", "not opened")))?;
            if !self.editor.read_only() {
                let _ = xlsx.ensure_edit(&self.bytes);
            }
            return xlsx
                .save_bytes(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("save_failed", e)));
        }
        if self.pptx.is_some() {
            let pptx = self
                .pptx
                .as_mut()
                .ok_or_else(|| JsValue::from(OoxmlError::with_code("no_document", "not opened")))?;
            if !self.editor.read_only() {
                let _ = pptx.ensure_edit(&self.bytes);
            }
            return pptx
                .save_bytes(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("save_failed", e)));
        }
        if self.docx.is_some() {
            let docx = self
                .docx
                .as_mut()
                .ok_or_else(|| JsValue::from(OoxmlError::with_code("no_document", "not opened")))?;
            if !self.editor.read_only() {
                let _ = docx.ensure_edit(&self.bytes);
            }
            return docx
                .save_bytes(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("save_failed", e)));
        }
        Err(JsValue::from(OoxmlError::with_code(
            "no_document",
            "not opened",
        )))
    }

    /// Headless edit: `{"command":"home.bold"}` or `{"command":"setCellInput","sheet":0,...}`.
    #[wasm_bindgen(js_name = applyEdit)]
    pub fn apply_edit(&mut self, spec: &str) -> Result<String, JsValue> {
        if self.editor.read_only() {
            return Err(JsValue::from(OoxmlError::with_code(
                "read_only",
                "editing is disabled",
            )));
        }
        if self.xlsx.is_some() {
            let xlsx = self
                .xlsx
                .as_mut()
                .ok_or_else(|| JsValue::from(OoxmlError::with_code("no_document", "not opened")))?;
            xlsx.ensure_edit(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
            // A move checks the tables, autofilter and the like of the source file, which are read once, on first need;
            // so does a headerless table, a total row or a new last row, which shift cells down.
            if [
                "\"createTable\"",
                "\"headerRow\"",
                "\"totalsRow\"",
                "\"addTableRow\"",
            ]
            .iter()
            .any(|word| spec.contains(word))
                || crate::edit_spec::parse_edit_spec(spec).is_ok_and(|(c, _)| c == "moveCells")
            {
                xlsx.load_carried(&self.bytes)
                    .map_err(|e| JsValue::from(OoxmlError::with_code("cells_failed", e)))?;
            }
            let effect = xlsx.apply_raw_edit(spec).map_err(|e| {
                if let Some(message) = e.strip_prefix(crate::xlsx_edit::VALIDATION_BLOCKED) {
                    JsValue::from(OoxmlError::with_code("validation_blocked", message))
                } else {
                    xlsx_edit_error(e)
                }
            })?;
            if matches!(
                effect,
                nitro_xml_xlsx::editor::ChromeEffect::Applied { structure: true }
            ) {
                self.refresh_xlsx_tabs();
            }
            // Defer paint to the host tick's prepareFrame. applyEdit+tick used to
            // process_frame twice per cell edit (edit-to-screen lag on React embeds).
            self.refresh_formula_bar();
            return Ok(self.chrome_payload_after_formula_refresh(false));
        }
        self.apply_office_edit(spec)
    }

    /// Formula bar / in-cell keys. F2 and typing start an edit; Enter commits; Escape cancels.
    #[allow(clippy::too_many_arguments)]
    #[wasm_bindgen(js_name = editorKey)]
    pub fn editor_key(
        &mut self,
        key: &str,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
        mac: bool,
    ) -> Result<String, JsValue> {
        if self.editor.read_only() {
            return Ok(editor_key_json(EditorKeyEffect::Ignored, None));
        }
        // Pointer events flushed just before this key must act first (click, then type).
        if self.events.len() > 0 {
            process_frame(self);
        }
        if self.xlsx.is_none() {
            return self.editor_key_office(key, ctrl, meta, alt, shift, mac);
        }
        let xlsx = self
            .xlsx
            .as_mut()
            .ok_or_else(|| JsValue::from(OoxmlError::with_code("no_document", "not opened")))?;
        xlsx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        if key == "Tab" && !shift && xlsx.tab_moves_cells() {
            xlsx.load_carried(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("cells_failed", e)))?;
        }
        let effect = match xlsx.editor_key(key, shift, ctrl, meta, alt, mac) {
            Ok(effect) => effect,
            // Typing into a PivotTable: nothing changed; say why in the result, like Format Painter does.
            Err(e) => match pivot_refusal(&e) {
                Some((code, message)) => {
                    let mut payload: serde_json::Value =
                        serde_json::from_str(&editor_key_json(EditorKeyEffect::Ignored, None))
                            .unwrap_or(serde_json::json!({}));
                    payload["pe"] = serde_json::json!({ "code": code, "message": message });
                    return Ok(payload.to_string());
                }
                None => return Err(JsValue::from(OoxmlError::with_code("edit_failed", e))),
            },
        };
        if !matches!(effect, EditorKeyEffect::Ignored) {
            if let Some(sel) = self.xlsx.as_ref().and_then(|x| x.selection_ref_now()) {
                self.shell.selection_ref = sel;
            }
            // Same as applyEdit: paint on the next prepareFrame/tick, not here.
            self.refresh_formula_bar();
            self.shell.touch_ui();
        }
        let selection = self.xlsx.as_ref().and_then(|x| x.selection_ref_now());
        let mut payload: serde_json::Value =
            serde_json::from_str(&editor_key_json(effect, selection))
                .unwrap_or(serde_json::json!({}));
        if let Some(pending) = self.xlsx.as_ref().and_then(|x| x.pending_validation_json()) {
            payload["validation"] = pending;
        }
        // The selection text alone cannot say where the cursor is inside a range (Enter and Tab walk it).
        if let Some(active) = self.xlsx.as_ref().map(|x| x.active_cell_ref()) {
            payload["active"] = serde_json::json!(active);
        }
        if payload.get("handled").and_then(|v| v.as_bool()) == Some(true) {
            if let Some(obj) = payload.as_object_mut() {
                Self::insert_chrome_delta(obj, self.chrome_delta_from_ui());
            }
        }
        Ok(payload.to_string())
    }
}

/// An xlsx edit error for the loader: a chart or Format Painter refusal (`chart_no_numeric_series: ...`, possibly
/// wrapped in the history's `rolled back ...: `) carries its own code, anything else is `edit_failed`.
pub(crate) fn xlsx_edit_error(e: String) -> JsValue {
    let refusal = nitro_xml_xlsx::edit::chart::CHART_REFUSAL_CODES
        .iter()
        .chain(nitro_xml_xlsx::edit::fill::FILL_REFUSAL_CODES.iter())
        .chain(nitro_xml_xlsx::edit::painter::PAINTER_REFUSAL_CODES.iter())
        .chain(nitro_xml_xlsx::pivot::PIVOT_REFUSAL_CODES.iter())
        .chain(nitro_xml_xlsx::edit::pivots::PIVOT_EDIT_REFUSAL_CODES.iter())
        .chain(nitro_xml_xlsx::edit::protection::PROTECTION_REFUSAL_CODES.iter())
        .chain(nitro_xml_xlsx::edit::sparkline_ops::SPARKLINE_REFUSAL_CODES.iter())
        .chain(nitro_xml_xlsx::edit::merge::MERGE_REFUSAL_CODES.iter())
        .chain(nitro_xml_xlsx::edit::move_cells::MOVE_REFUSAL_CODES.iter())
        .chain(nitro_xml_xlsx::edit::paste_cells::PASTE_REFUSAL_CODES.iter())
        .chain(nitro_xml_xlsx::edit::tables::TABLE_REFUSAL_CODES.iter())
        .chain(nitro_xml_xlsx::editor::HOME_CELLS_REFUSAL_CODES.iter())
        .chain(nitro_xml_xlsx::page_layout::PAGE_LAYOUT_REFUSAL_CODES.iter())
        .find_map(|code| {
            let at = e.find(&format!("{code}: "))?;
            Some((*code, e[at + code.len() + 2..].to_owned()))
        });
    match refusal {
        Some((code, message)) => JsValue::from(OoxmlError::with_code(code, message)),
        None => JsValue::from(OoxmlError::with_code("edit_failed", e)),
    }
}

/// The refusal codes of the Font boxes and of Fill, with the message after the code.
const FONT_FILL_REFUSAL_CODES: &[&str] =
    &["font_size_invalid", "font_name_invalid", "fill_nothing"];

fn xlsx_refusal_code(e: &str) -> Option<(&'static str, String)> {
    FONT_FILL_REFUSAL_CODES.iter().find_map(|code| {
        let at = e.find(&format!("{code}: "))?;
        Some((*code, e[at + code.len() + 2..].to_owned()))
    })
}

/// A Format Painter refusal (`painter_merge_overlap: ...`, possibly wrapped by the history's `rolled back ...: `)
/// as `(code, message)`. A refusal is an answer, not a failure: it travels in the command's result (`pe`) so it
/// cannot reject whatever else the worker has in flight and take the whole viewer down.
fn painter_refusal(e: &str) -> Option<(String, String)> {
    nitro_xml_xlsx::edit::painter::PAINTER_REFUSAL_CODES
        .iter()
        .chain(nitro_xml_pptx::edit::painter::PAINTER_REFUSAL_CODES.iter())
        .find_map(|code| {
            let at = e.find(&format!("{code}: "))?;
            Some(((*code).to_owned(), e[at + code.len() + 2..].to_owned()))
        })
}

/// A refusal for changing a protected sheet, or for typing into a PivotTable cell (`pivot_cell_read_only: We can't change this part of
/// the PivotTable.`, possibly wrapped by the history's `rolled back ...: `) as `(code, message)`. It is
/// an answer, not a failure: it travels in the key's or command's result (`pe`), so it cannot reject
/// whatever else the worker has in flight.
fn pivot_refusal(e: &str) -> Option<(String, String)> {
    nitro_xml_xlsx::pivot::PIVOT_REFUSAL_CODES
        .iter()
        .chain(&[nitro_xml_xlsx::edit::protection::SHEET_PROTECTED])
        .chain(nitro_xml_xlsx::edit::flash_fill::REFUSAL_CODES)
        .find_map(|code| {
            let at = e.find(&format!("{code}: "))?;
            Some(((*code).to_owned(), e[at + code.len() + 2..].to_owned()))
        })
}

/// A PivotTable refusal's message without its code and history wrapper, so the alert reads as Excel's
/// own wording; any other message is returned unchanged.
fn plain_pivot_message(e: String) -> String {
    pivot_refusal(&e).map_or(e, |(_, message)| message)
}

/// `bid1:shown1:total1:bid2:shown2:total2`: the two ends of a Word selection. Block ids hold no colon.
#[allow(clippy::type_complexity)]
fn docx_sel(arg: &str) -> Option<((&str, usize, usize), (&str, usize, usize))> {
    let p: Vec<&str> = arg.splitn(6, ':').collect();
    let n = |i: usize| p.get(i)?.parse::<usize>().ok();
    let (s1, t1, s2, t2) = (n(1)?, n(2)?, n(4)?, n(5)?);
    Some(((p[0], s1, t1), (p[3], s2, t2)))
}

/// A docx edit error for the loader: a table refusal (`table_merge_ambiguous: ...`) carries its own
/// code, anything else is `edit_failed`.
fn docx_edit_error(e: String) -> JsValue {
    let code = nitro_xml_docx::edit::table_ops::TABLE_REFUSAL_CODES
        .iter()
        .chain(nitro_xml_docx::edit::comment_ops::COMMENT_REFUSAL_CODES.iter())
        .chain(nitro_xml_docx::edit::paste::PASTE_REFUSAL_CODES.iter())
        .find(|c| e.strip_prefix(**c).is_some_and(|r| r.starts_with(": ")));
    match code {
        Some(c) => JsValue::from(OoxmlError::with_code(c, e[c.len() + 2..].to_owned())),
        None => JsValue::from(OoxmlError::with_code("edit_failed", e)),
    }
}

enum ChromeDelta {
    None,
    Formula(String),
    Full(String),
}

impl Handle {
    /// Move structural-limit notes (open truncation, a stopped recalculation) into the
    /// diagnostics and warnings, each with `{code, part, limit, actual}`.
    fn drain_limit_notes(&mut self) {
        let late = nitro_xml::opc::opc::repair::take_notes();
        if !late.is_empty() {
            self.late_repairs(late);
        }
        for notice in nitro_xml::opc::opc::notices::take_notices() {
            if self.shell.diagnostics.has_message(&notice.message) {
                continue;
            }
            self.shell
                .diagnostics
                .ingest_warning(notice.code, &notice.message, Some(&notice.part));
            self.warnings.push(Warning::new(
                notice.code.into(),
                notice.message,
                Some(notice.part),
            ));
            self.shell.touch_chrome_rest();
        }
        for note in nitro_xml::opc::opc::limits::take_notes() {
            if self.shell.diagnostics.has_message(&note.message) {
                continue;
            }
            self.shell.diagnostics.ingest_limit(&note);
            let mut warning = Warning::new(note.code.into(), note.message, Some(note.part));
            warning.limit = Some(note.limit as f64);
            warning.actual = Some(note.actual as f64);
            self.warnings.push(warning);
            self.shell.touch_chrome_rest();
        }
    }

    /// Append a warning (used by parsers).
    pub fn push_warning(&mut self, code: String, message: String, part: Option<String>) {
        self.warnings.push(Warning::new(code, message, part));
    }

    /// Intern `s` into this document's string table; returns a stable id.
    /// Rust-only: no JS caller needs it (the loader only resolves ids).
    pub fn intern(&mut self, s: &str) -> u32 {
        self.strings.intern(s)
    }

    fn chrome_delta_from_ui(&mut self) -> ChromeDelta {
        if let Some(xlsx) = self.xlsx.as_ref() {
            let (grid, heads) = xlsx.active_view_flags();
            self.shell.set_view_hidden((!grid, !heads));
            self.shell.set_view_extra(xlsx.active_view_extra());
            self.shell.set_view_frozen(xlsx.active_view_frozen());
            self.shell.set_page_layout(xlsx.active_page_layout());
        }
        let formula = self.editor.formula_html().to_owned();
        if let Some(rest) = self.last_chrome_rest.clone() {
            if !self.shell.dirty_chrome_rest {
                let full = format!("{rest}{formula}");
                return self.take_chrome_delta(&full, &formula, &rest);
            }
        }
        // Build rest once; do not go through ShellUi::to_json (that would rebuild rest+formula).
        let rest = chrome_rest_html(&self.shell, &self.editor);
        let full = format!("{rest}{formula}");
        self.shell.dirty_chrome_rest = false;
        self.take_chrome_delta(&full, &formula, &rest)
    }

    fn insert_chrome_delta(map: &mut serde_json::Map<String, Value>, delta: ChromeDelta) {
        match delta {
            ChromeDelta::None => {}
            ChromeDelta::Formula(f) => {
                map.insert("hf".into(), Value::String(f));
            }
            ChromeDelta::Full(h) => {
                map.insert("h".into(), Value::String(h));
            }
        }
    }

    /// Emit full `h` when ribbon/shell/overlay change; `hf` when only the formula bar changes.
    fn take_chrome_delta(&mut self, full: &str, formula: &str, rest: &str) -> ChromeDelta {
        if self.last_chrome_html.as_deref() == Some(full) {
            return ChromeDelta::None;
        }
        let formula_only = self.last_chrome_rest.as_deref() == Some(rest)
            && self.last_formula_html.as_deref() != Some(formula);
        if formula_only {
            self.last_formula_html = Some(formula.to_owned());
            self.last_chrome_html = Some(full.to_owned());
            return ChromeDelta::Formula(formula.to_owned());
        }
        self.last_chrome_html = Some(full.to_owned());
        self.last_chrome_rest = Some(rest.to_owned());
        self.last_formula_html = Some(formula.to_owned());
        ChromeDelta::Full(full.to_owned())
    }

    /// The next chrome delta is the whole chrome, whatever earlier deltas were taken and not delivered.
    pub(crate) fn invalidate_chrome_delta(&mut self) {
        self.last_chrome_html = None;
        self.last_chrome_rest = None;
        self.last_formula_html = None;
    }

    pub(crate) fn refresh_formula_bar(&mut self) {
        // The one place every move of the active cell is read back: the bar below and the `active` the loader is told
        // both come from the same selection, so neither can lag the other.
        self.shell.active_cell = self.xlsx.as_ref().map(|xlsx| xlsx.active_cell_ref());
        if self.editor.read_only() || !self.editor.loaded() {
            self.editor.set_formula_html(String::new());
            self.editor.set_office_ribbon(String::new());
            return;
        }
        // An edit can move the selection too (a PivotTable put on a new sheet, an undo on another one): the ref the loader
        // reads must be that of the cell the bar shows, not of the sheet left behind.
        // A sheet nobody has selected on (the rows listed behind a PivotTable's number) opens on A1, as a press on its tab does.
        if let Some(xlsx) = self.xlsx.as_mut() {
            let sel = match xlsx.selection_ref_now() {
                None if self.shell.selection_ref != "A1" => xlsx.apply_selection_ref("A1").ok(),
                now => now,
            };
            if let Some(sel) = sel.filter(|sel| *sel != self.shell.selection_ref) {
                self.shell.selection_ref = sel;
                self.shell.dirty_ui = true;
            }
        }
        let html = self
            .xlsx
            .as_ref()
            .map(|xlsx| xlsx.formula_bar_html(false))
            .unwrap_or_default();
        self.editor.set_formula_html(html);
        self.refresh_office_ribbon();
        if let Some(xlsx) = self.xlsx.as_ref() {
            let on = xlsx.pressed_commands().into_iter().map(String::from);
            if self.editor.commands.set_checked(on) {
                self.shell.touch_chrome_rest();
            }
            if let Some(name) = xlsx.number_format_name() {
                if self.editor.set_number_format(name) {
                    self.shell.touch_chrome_rest();
                }
            }
            if let Some((face, size)) = xlsx.cell_font_text() {
                if self.editor.set_cell_font(face, size) {
                    self.shell.touch_chrome_rest();
                }
            }
        }
    }

    /// Pptx/docx command strip. Xlsx leaves it empty so the Home ribbon is unchanged.
    fn refresh_office_ribbon(&mut self) {
        let html = if let Some(pptx) = self.pptx.as_ref() {
            pptx.ribbon_html()
        } else if let Some(docx) = self.docx.as_ref() {
            docx.ribbon_html()
        } else {
            String::new()
        };
        if html != self.editor.office_ribbon() {
            self.shell.touch_chrome_rest();
        }
        self.editor.set_office_ribbon(html);
    }

    pub(crate) fn sync_office_tabs(&mut self) {
        if let Some(pptx) = self.pptx.as_ref() {
            let n = pptx.pres.slide_count();
            let tabs: Vec<(u32, String)> = (0..n)
                .map(|i| (i as u32, format!("Slide {}", i + 1)))
                .collect();
            let active = pptx.active as u32;
            if self.shell.tabs.len() != n || self.shell.nav_index != active {
                self.shell.set_tabs(tabs, active);
            }
            self.shell.set_tab_keys(pptx.pres.slide_paths().to_vec());
        } else if let Some(docx) = self.docx.as_ref() {
            let tabs = docx.page_tabs();
            let active = docx.active as u32;
            if self.shell.tabs.len() != tabs.len() || self.shell.nav_index != active {
                self.shell.set_tabs(tabs, active);
            }
        }
    }

    pub(crate) fn refresh_office_view(&mut self) -> Result<(), JsValue> {
        if let Some(pptx) = self.pptx.as_mut() {
            pptx.refresh_view(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("save_failed", e)))?;
            // An edit can change the selection (a new text box, a paste, a duplicate): the shell
            // label `getSelection()` reads must follow the painted selection, not wait for a click.
            let label = pptx.selection_label();
            if self.shell.selection_ref != label {
                self.shell.selection_ref = label;
                self.shell.dirty_ui = true;
            }
        } else if let Some(docx) = self.docx.as_mut() {
            docx.refresh_view(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("save_failed", e)))?;
        }
        Ok(())
    }

    fn dispatch_office_command(
        &mut self,
        id: &str,
    ) -> Result<crate::office_edit::OfficeEffect, JsValue> {
        if let Some(pptx) = self.pptx.as_mut() {
            pptx.ensure_edit(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
            return match pptx.dispatch_chrome(id) {
                Err(e) if id.starts_with("home.format-") => match painter_refusal(&e) {
                    Some((code, message)) => {
                        Ok(crate::office_edit::OfficeEffect::Refused { code, message })
                    }
                    None => Err(JsValue::from(OoxmlError::with_code("edit_failed", e))),
                },
                other => other.map_err(|e| JsValue::from(OoxmlError::with_code("edit_failed", e))),
            };
        }
        if let Some(docx) = self.docx.as_mut() {
            docx.ensure_edit(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
            return docx.dispatch_chrome(id).map_err(docx_edit_error);
        }
        Err(JsValue::from(OoxmlError::with_code(
            "no_document",
            "not opened",
        )))
    }

    fn editor_key_office(
        &mut self,
        key: &str,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
        mac: bool,
    ) -> Result<String, JsValue> {
        let mut moved = false;
        let handled = if let Some(pptx) = self.pptx.as_mut() {
            pptx.ensure_edit(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
            match pptx.type_key(key, ctrl, meta, alt, shift) {
                Ok(handled) => handled,
                // Typing into a merged table cell: nothing changed; say why in the result, not as a failure.
                Err(e) => return self.cell_refusal_reply(e),
            }
        } else if let Some(docx) = self.docx.as_mut() {
            docx.ensure_edit(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
            // Option+Arrow is Word's word / paragraph move on macOS, as Ctrl+Arrow elsewhere.
            let option_nav = mac
                && alt
                && !ctrl
                && !meta
                && matches!(key, "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown");
            let (ctrl, alt) = if option_nav {
                (true, false)
            } else {
                (ctrl, alt)
            };
            match docx
                .type_key(key, ctrl, meta, alt, shift)
                .map_err(docx_edit_error)?
            {
                crate::docx_edit::KeyOutcome::Ignored => false,
                crate::docx_edit::KeyOutcome::Moved => {
                    moved = true;
                    true
                }
                crate::docx_edit::KeyOutcome::Edited => true,
            }
        } else {
            return Err(JsValue::from(OoxmlError::with_code(
                "no_document",
                "not opened",
            )));
        };
        if !handled {
            return Ok(editor_key_json(EditorKeyEffect::Ignored, None));
        }
        let mut payload: serde_json::Value =
            serde_json::from_str(&editor_key_json(EditorKeyEffect::Handled, None))
                .unwrap_or(serde_json::json!({}));
        if !moved {
            self.refresh_office_view()?;
            self.sync_office_tabs();
            process_frame(self);
            self.refresh_formula_bar();
            self.shell.touch_chrome_rest();
            if let Some(obj) = payload.as_object_mut() {
                Self::insert_chrome_delta(obj, self.chrome_delta_from_ui());
            }
        }
        if let (Some(docx), Some(obj)) = (self.docx.as_mut(), payload.as_object_mut()) {
            if let Some(k) = docx.caret_json() {
                obj.insert("k".into(), k);
            }
            // Tab into a table cell selects its content: the other end of the selection.
            if let Some(a) = docx.take_key_anchor() {
                obj.insert("a".into(), a);
            }
        }
        // Return pptx text-caret position so the JS overlay can advance (#561).
        if let (Some(pptx), Some(obj)) = (self.pptx.as_mut(), payload.as_object_mut()) {
            if let Some(k) = pptx.caret_for_viewer() {
                obj.insert("k".into(), k);
            }
        }
        Ok(payload.to_string())
    }

    /// A finished pptx drag's `patchShapeGeometry` specs as one undo step, then one repaint.
    pub(crate) fn apply_pptx_geometry_batch(
        &mut self,
        specs: &[String],
    ) -> Result<String, JsValue> {
        let Some(pptx) = self.pptx.as_mut() else {
            return Err(JsValue::from(OoxmlError::with_code(
                "no_document",
                "not opened",
            )));
        };
        pptx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        pptx.apply_geometry_batch(specs)
            .map_err(|e| JsValue::from(OoxmlError::with_code("edit_failed", e)))?;
        self.refresh_office_view()?;
        self.sync_office_tabs();
        process_frame(self);
        self.shell.touch_chrome_rest();
        Ok(self.chrome_payload(false))
    }

    pub(crate) fn apply_office_edit(&mut self, spec: &str) -> Result<String, JsValue> {
        let effect = if let Some(pptx) = self.pptx.as_mut() {
            pptx.ensure_edit(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
            pptx.apply_raw_edit(spec)
                .map_err(|e| JsValue::from(OoxmlError::with_code("edit_failed", e)))?
        } else if let Some(docx) = self.docx.as_mut() {
            docx.ensure_edit(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
            // Refreshes the view itself, so an edit the writer cannot save is taken back whole (#1343).
            let effect = docx
                .apply_raw_edit_and_refresh(spec, &self.bytes)
                .map_err(docx_edit_error)?;
            if !matches!(effect, crate::office_edit::OfficeEffect::Save) {
                self.sync_office_tabs();
                process_frame(self);
            }
            self.shell.touch_chrome_rest();
            let save = matches!(effect, crate::office_edit::OfficeEffect::Save);
            return Ok(self.chrome_payload(save));
        } else {
            return Err(JsValue::from(OoxmlError::with_code(
                "no_document",
                "not opened",
            )));
        };
        let save = matches!(effect, crate::office_edit::OfficeEffect::Save);
        if !save {
            self.refresh_office_view()?;
            self.sync_office_tabs();
            process_frame(self);
        }
        self.shell.touch_chrome_rest();
        Ok(self.chrome_payload(save))
    }

    pub(crate) fn refresh_xlsx_tabs(&mut self) {
        let Some(xlsx) = self.xlsx.as_ref() else {
            return;
        };
        let sheets = xlsx.sheets_json();
        let colors = xlsx.tab_colors_by_index();
        let tabs = sheets
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|s| {
                        let index = s.get("index")?.as_u64()? as u32;
                        let name = s.get("name")?.as_str()?.to_owned();
                        Some((index, name))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let active = xlsx.active as u32;
        let hidden = xlsx.hidden_sheets();
        self.shell.set_tab_colors(colors);
        self.shell.set_hidden_tabs(hidden);
        self.shell.set_tabs(tabs, active);
    }

    pub(crate) fn chrome_payload(&mut self, save: bool) -> String {
        self.build_chrome_payload(save, true)
    }

    fn chrome_payload_after_formula_refresh(&mut self, save: bool) -> String {
        self.build_chrome_payload(save, false)
    }

    fn build_chrome_payload(&mut self, save: bool, refresh_formula: bool) -> String {
        self.drain_limit_notes();
        if refresh_formula {
            self.refresh_formula_bar();
        }
        let delta = self.chrome_delta_from_ui();
        // Formula-only / unchanged: host already has chrome from `hf`/`h`; skip ~50KB chromeHtml.
        let include_chrome_html = matches!(delta, ChromeDelta::Full(_));
        let ui = ShellUi::to_json_with_chrome(&self.shell, &self.editor, include_chrome_html);
        let mut out = serde_json::Map::new();
        Self::insert_chrome_delta(&mut out, delta);
        out.insert("ui".into(), ui);
        out.insert("save".into(), serde_json::json!(save));
        out.insert(
            "ribbonAction".into(),
            serde_json::json!(self.editor.commands.last_ribbon_action),
        );
        serde_json::Value::Object(out).to_string()
    }

    /// Print path (`host-print-plan`, `host-print-page <n>`, `host-print-end`): the plan of what a printout holds, then
    /// one page painted in place of the view (xlsx), then the view back. pptx has only a plan (slide
    /// size and hidden slides); the host steps through the slides itself.
    fn print_op(&mut self, op: &str, arg: &str) -> Result<String, JsValue> {
        let coded = |code: &'static str, message: String| {
            JsValue::from(OoxmlError::with_code(code, message))
        };
        if let Some(p) = self.pptx.as_mut() {
            if op != "host-print-plan" {
                return Err(coded(
                    "bad_shell_action",
                    format!("{op} is for spreadsheets"),
                ));
            }
            return p
                .print_plan()
                .map(|v| v.to_string())
                .map_err(|e| coded("open_failed", e));
        }
        let Some(x) = self.xlsx.as_mut() else {
            return Err(coded(
                "unsupported",
                format!("{op}: only spreadsheets and presentations are planned in the engine"),
            ));
        };
        match op {
            "host-print-plan" => {
                let bytes = std::sync::Arc::clone(&self.bytes);
                x.print_plan(&bytes)
                    .map(|v| v.to_string())
                    .map_err(|e| coded(e.code, e.message))
            }
            "host-print-page" => {
                let i: usize = arg.trim().parse().map_err(|_| {
                    coded("bad_argument", "host-print-page takes a page number".into())
                })?;
                x.print_page(Some(i))
                    .map_err(|e| coded("bad_argument", e))?;
                process_frame(self);
                self.shell_action("ui", "")
            }
            _ => {
                x.print_end();
                process_frame(self);
                self.shell_action("ui", "")
            }
        }
    }

    fn editor_chrome_op(&mut self, op: &str) -> Result<String, JsValue> {
        if self.editor.read_only() {
            return Ok(self.chrome_payload(false));
        }
        if let Some(xlsx) = self.xlsx.as_mut() {
            xlsx.ensure_edit(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
            match op {
                "formula-cancel" => xlsx.formula_cancel(),
                "formula-commit" => {
                    if let Err(e) = xlsx.formula_commit() {
                        let Some((code, message)) = pivot_refusal(&e) else {
                            return Err(JsValue::from(OoxmlError::with_code("edit_failed", e)));
                        };
                        let mut payload: serde_json::Value =
                            serde_json::from_str(&self.chrome_payload(false))
                                .unwrap_or(serde_json::json!({}));
                        payload["pe"] = serde_json::json!({ "code": code, "message": message });
                        return Ok(payload.to_string());
                    }
                }
                "formula-fx" => {
                    xlsx.formula_fx()
                        .map_err(|e| JsValue::from(OoxmlError::with_code("edit_failed", e)))?;
                }
                "formula-expand" => xlsx.formula_expand(),
                "formula-focus" => {
                    xlsx.formula_focus()
                        .map_err(|e| JsValue::from(OoxmlError::with_code("edit_failed", e)))?;
                }
                "save" => {}
                _ => {}
            }
        }
        let save = op == "save";
        if !save {
            process_frame(self);
        }
        Ok(self.chrome_payload(save))
    }

    /// Docx caret: `bid:before:total` places it from a pointer hit, anything else just reads it.
    /// Returns `{ k: [block id, chars before caret, chars in paragraph] }`.
    fn docx_caret(&mut self, arg: &str) -> Result<String, JsValue> {
        let Some(docx) = self.docx.as_mut() else {
            return Ok("{}".into());
        };
        if self.editor.read_only() {
            return Ok("{}".into());
        }
        docx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        let mut it = arg.rsplitn(3, ':');
        let total = it.next().and_then(|v| v.parse::<usize>().ok());
        let before = it.next().and_then(|v| v.parse::<usize>().ok());
        let moved = if let (Some(total), Some(before), Some(bid)) = (total, before, it.next()) {
            docx.set_caret_from_view(bid, before, total);
            docx.pick_picture("");
            true
        } else {
            false
        };
        let mut out = serde_json::json!({ "k": docx.caret_json(), "runs": docx.caret_runs_json() });
        if moved {
            // The caret run decides which Home toggles read as pressed; hand the strip back
            // so the ribbon follows the caret without another round trip.
            self.refresh_office_ribbon();
            let delta = self.chrome_delta_from_ui();
            if let Some(map) = out.as_object_mut() {
                Self::insert_chrome_delta(map, delta);
            }
        }
        Ok(out.to_string())
    }

    /// `<page>:header` or `<page>:footer` opens that page's header or footer for typing (page `-`: the active one),
    /// `at:<page>:<y>` the one at that point of the page if there is one (`y` CSS pixels at 100%), an empty argument goes back
    /// to the text. Returns the caret, like [`Self::docx_caret`]; `{}` when the point is in the text.
    fn docx_story(&mut self, arg: &str) -> Result<String, JsValue> {
        if self.editor.read_only() {
            return Ok("{}".into());
        }
        let bytes = std::sync::Arc::clone(&self.bytes);
        let Some(docx) = self.docx.as_mut() else {
            return Ok("{}".into());
        };
        let point = arg.strip_prefix("at:").and_then(|p| {
            let (page, y) = p.split_once(':')?;
            Some((
                page.to_owned(),
                docx.story_zone(page.parse().ok()?, y.parse().ok()?),
            ))
        });
        let at = match &point {
            Some((_, "")) => return Ok("{}".into()),
            Some((page, part)) => Some((page.as_str(), *part)),
            None => arg.split_once(':'),
        };
        match at {
            Some((page, part)) => {
                let page = page.parse().unwrap_or(docx.active);
                docx.open_story(&bytes, page, part != "footer")
                    .map_err(docx_edit_error)?;
            }
            None => docx.close_story(),
        }
        process_frame(self);
        self.refresh_office_ribbon();
        self.shell.touch_chrome_rest();
        let mut payload: serde_json::Value =
            serde_json::from_str(&self.chrome_payload(false)).unwrap_or(serde_json::json!({}));
        if let (Some(k), Some(obj)) = (
            self.docx.as_mut().and_then(|d| d.caret_json()),
            payload.as_object_mut(),
        ) {
            obj.insert("k".into(), k);
        }
        Ok(payload.to_string())
    }

    /// Pick the picture under the pointer (`DocxState::pick_picture`), or with `?` say whether one still is picked; the
    /// ribbon's Picture Format follows.
    fn docx_picture(&mut self, arg: &str) -> Result<String, JsValue> {
        if self.docx.is_none() || self.editor.read_only() {
            return Ok("{}".into());
        }
        let bytes = std::sync::Arc::clone(&self.bytes);
        let Some(docx) = self.docx.as_mut() else {
            return Ok("{}".into());
        };
        docx.ensure_edit(&bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        if arg != "?" {
            docx.pick_picture(arg);
        }
        let mut out = docx.picked_json();
        self.refresh_office_ribbon();
        let delta = self.chrome_delta_from_ui();
        if let Some(map) = out.as_object_mut() {
            Self::insert_chrome_delta(map, delta);
        }
        Ok(out.to_string())
    }

    /// The viewer opens only the first page's body; list and navigation reads need the whole model.
    fn complete_docx_model(&mut self) -> Result<(), JsValue> {
        let bytes = std::sync::Arc::clone(&self.bytes);
        let mut completed = false;
        if let Some(docx) = self.docx.as_mut() {
            if docx.edit.is_none() && !docx.viewer_model_complete() {
                completed = docx
                    .flush_pending_body(bytes.as_ref())
                    .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
                if docx.session.body_truncated {
                    completed |= docx
                        .session
                        .ensure_body_complete(bytes.as_ref())
                        .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
                }
            }
        }
        if completed {
            self.resync_docx_shell_diagnostics();
        }
        Ok(())
    }

    /// A comment edit from the pane or the host API. Refuses read-only documents; failures reject
    /// with the engine's `comment_*` code.
    fn docx_comment_op(&mut self, arg: &str) -> Result<String, JsValue> {
        if self.docx.is_none() {
            return Err(JsValue::from(OoxmlError::with_code(
                "no_document",
                "not opened",
            )));
        }
        if self.editor.read_only() {
            return Err(JsValue::from(OoxmlError::with_code(
                "read_only",
                "editing is disabled",
            )));
        }
        if let Some(docx) = self.docx.as_mut() {
            docx.ensure_edit(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        }
        let out = match self.docx.as_mut() {
            Some(docx) => docx.comment_op(arg).map_err(docx_edit_error)?,
            None => serde_json::json!({}),
        };
        self.refresh_office_view()?;
        self.sync_office_tabs();
        process_frame(self);
        self.shell.touch_chrome_rest();
        let mut payload = serde_json::from_str::<serde_json::Value>(&self.chrome_payload(false))
            .unwrap_or_else(|_| serde_json::json!({}));
        if let (Some(o), Some(p)) = (out.as_object(), payload.as_object_mut()) {
            for (k, v) in o {
                p.insert(k.clone(), v.clone());
            }
        }
        Ok(payload.to_string())
    }

    /// Run a Home command on the selected text or its paragraphs, and repaint (#523, #928).
    /// arg: `command|bid1:shown1:total1:bid2:shown2:total2`. Returns `{}` when nothing changed.
    fn docx_sel_format(&mut self, arg: &str) -> Result<String, JsValue> {
        if self.docx.is_none() || self.editor.read_only() {
            return Ok("{}".into());
        }
        let Some((cmd, sel)) = arg.split_once('|') else {
            return Ok("{}".into());
        };
        let parts: Vec<&str> = sel.splitn(6, ':').collect();
        let nums: Vec<usize> = parts
            .iter()
            .enumerate()
            .filter(|(i, _)| i % 3 != 0)
            .filter_map(|(_, p)| p.parse().ok())
            .collect();
        if parts.len() < 6 || nums.len() < 4 {
            return Ok("{}".into());
        }
        let Some(docx) = self.docx.as_mut() else {
            return Ok("{}".into());
        };
        docx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        let Some(docx) = self.docx.as_mut() else {
            return Ok("{}".into());
        };
        let (start, end) = ((parts[0], nums[0], nums[1]), (parts[3], nums[2], nums[3]));
        let effect = match docx.format_selection(cmd, start, end) {
            Some(effect) => effect.map_err(docx_edit_error)?,
            None => return Ok("{}".into()),
        };
        let k = docx.caret_json();
        if matches!(effect, crate::office_edit::OfficeEffect::Applied) {
            self.refresh_office_view()?;
            self.sync_office_tabs();
            process_frame(self);
        }
        self.shell.touch_chrome_rest();
        let mut payload = serde_json::from_str::<serde_json::Value>(&self.chrome_payload(false))
            .unwrap_or_else(|_| serde_json::json!({}));
        if let (Some(k_val), Some(obj)) = (k, payload.as_object_mut()) {
            obj.insert("k".into(), k_val);
            if let crate::office_edit::OfficeEffect::Refused { code, message } = effect {
                obj.insert(
                    "pe".into(),
                    serde_json::json!({ "code": code, "message": message }),
                );
            }
        }
        Ok(payload.to_string())
    }

    /// Delete the selected range (anchor..focus) as a single undo step and repaint (#561).
    /// arg: `bid1:shown1:total1:bid2:shown2:total2`
    fn docx_sel_delete(&mut self, arg: &str) -> Result<String, JsValue> {
        let Some(docx) = self.docx.as_mut() else {
            return Ok("{}".into());
        };
        if self.editor.read_only() {
            return Ok("{}".into());
        }
        docx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        // arg: "bid1:shown1:total1:bid2:shown2:total2" — block IDs are alphanumeric, no colons.
        let parts: Vec<&str> = arg.splitn(6, ':').collect();
        if parts.len() < 6 {
            return Ok("{}".into());
        }
        let (shown1, total1) = match (parts[1].parse::<usize>(), parts[2].parse::<usize>()) {
            (Ok(s), Ok(t)) => (s, t),
            _ => return Ok("{}".into()),
        };
        let (shown2, total2) = match (parts[4].parse::<usize>(), parts[5].parse::<usize>()) {
            (Ok(s), Ok(t)) => (s, t),
            _ => return Ok("{}".into()),
        };
        let Some(docx) = self.docx.as_mut() else {
            return Ok("{}".into());
        };
        let k = docx.delete_range((parts[0], shown1, total1), (parts[3], shown2, total2));
        if k.is_some() {
            self.refresh_office_view()?;
            self.sync_office_tabs();
            process_frame(self);
            self.shell.touch_chrome_rest();
            let k = self.docx.as_mut().and_then(|d| d.caret_json()).or(k);
            let mut payload =
                serde_json::from_str::<serde_json::Value>(&self.chrome_payload(false))
                    .unwrap_or_else(|_| serde_json::json!({}));
            if let (Some(k_val), Some(obj)) = (k, payload.as_object_mut()) {
                obj.insert("k".into(), k_val);
            }
            Ok(payload.to_string())
        } else {
            Ok("{}".into())
        }
    }

    /// Get or set the pptx text caret position within a shape (#561).
    /// arg: "" → return current; "element_id:offset" → set and return.
    fn pptx_caret_op(&mut self, arg: &str) -> Result<String, JsValue> {
        let Some(pptx) = self.pptx.as_mut() else {
            return Ok("{}".into());
        };
        if arg.is_empty() {
            let k = pptx.caret_for_viewer();
            // `ps`: the caret is at the start of a paragraph (what Tab does there, whether or not it is painted yet).
            let ps = pptx.caret_at_paragraph_start();
            return Ok(serde_json::json!({ "k": k, "ps": ps }).to_string());
        }
        if arg == "@selected" {
            // The caret goes to the start of the selected shape's text (a shape just inserted).
            let Some(id) = pptx.selected_ids.first().cloned() else {
                pptx.text_caret = None;
                return Ok(serde_json::json!({ "k": null }).to_string());
            };
            pptx.ensure_edit(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
            let k = pptx.set_text_caret(&id, 0);
            return Ok(serde_json::json!({ "k": k }).to_string());
        }
        // "element_id:offset" — element IDs contain "ppt/slides/slideN.xml-shape-N" (no colons after the last hyphen)
        // Split on the last ':' to get offset.
        let colon = arg.rfind(':');
        let (shape_id, offset_str) = match colon {
            Some(i) => (&arg[..i], &arg[i + 1..]),
            None => return Ok("{}".into()),
        };
        let offset: usize = offset_str.parse().unwrap_or(0);
        pptx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        let before = pptx.text_caret.as_ref().map(|c| c.shape_id.clone());
        let (k, released) = pptx.set_text_caret_reporting(shape_id, offset);
        // The caret moved to another cell: the alignment buttons and Split Cells follow the cell it is in.
        let to_other_cell = pptx.text_caret.as_ref().is_some_and(|c| {
            crate::pptx_edit::split_cell_id(&c.shape_id).is_some()
                && before.as_ref() != Some(&c.shape_id)
        });
        if released || to_other_cell {
            // A character format held for the next typed text went with the caret move: Bold lets go.
            return Ok(self.chrome_payload_with_caret(k));
        }
        Ok(serde_json::json!({ "k": k }).to_string())
    }

    /// The chrome as it stands now (the ribbon reads the caret and the held format), with the caret `k`.
    fn chrome_payload_with_caret(&mut self, k: serde_json::Value) -> String {
        self.shell.touch_chrome_rest();
        let mut payload = serde_json::from_str::<serde_json::Value>(&self.chrome_payload(false))
            .unwrap_or_else(|_| serde_json::json!({}));
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("k".into(), k);
        }
        payload.to_string()
    }

    /// `pptx-sel-state`: the loader tells the engine which text range is selected (`shape:from:to`, or nothing when the
    /// shape itself is selected) so the ribbon's paragraph state (Bullets, Numbering, the Line Spacing check) follows
    /// the paragraphs it touches. Replies with the chrome.
    fn pptx_sel_state_op(&mut self, arg: &str) -> Result<String, JsValue> {
        let bad = |message: String| JsValue::from(OoxmlError::with_code("bad_argument", message));
        let Some(pptx) = self.pptx.as_mut() else {
            return Ok("{}".into());
        };
        pptx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        pptx.ribbon_selection = if arg.is_empty() {
            None
        } else {
            // "shape:from:to": the shape id has no colon after its last hyphen, so split from the right.
            let mut parts = arg.rsplitn(3, ':');
            let (to, from, shape) = (parts.next(), parts.next(), parts.next());
            let (Some(to), Some(from), Some(shape)) = (to, from, shape) else {
                return Err(bad(format!(
                    "pptx-sel-state: expected shape:from:to, got {arg}"
                )));
            };
            let number = |n: &str| {
                n.parse::<usize>()
                    .map_err(|_| bad(format!("pptx-sel-state: {n} is not a text offset")))
            };
            let slide = pptx.active;
            Some(crate::pptx::PptxRibbonSelection {
                shape_id: pptx.host_shape_id(slide, shape),
                from: number(from)?,
                to: number(to)?,
            })
        };
        Ok(self.chrome_payload_with_caret(serde_json::Value::Null))
    }

    /// `pptx-cell-range`: the loader tells the engine which cells of the selected table are selected as a range
    /// (`<table>:<row>:<col>:<row>:<col>`, or nothing when no range is), so Merge Cells and the cell alignments know what
    /// they act on and the ribbon enables Merge Cells only for more than one cell. Replies with the chrome.
    fn pptx_cell_range_op(&mut self, arg: &str) -> Result<String, JsValue> {
        let Some(pptx) = self.pptx.as_mut() else {
            return Ok("{}".into());
        };
        pptx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        pptx.set_cell_range(arg)
            .map_err(|e| JsValue::from(OoxmlError::with_code("bad_argument", e)))?;
        Ok(self.chrome_payload_with_caret(serde_json::Value::Null))
    }

    /// Set what the selection outline shows: `edit` (dashed, the caret is in the selected shape's text),
    /// `select` (solid, the shape is selected) or `none` (drop the selection). Repaints when it changed.
    fn pptx_mode_op(&mut self, arg: &str) -> Result<String, JsValue> {
        let Some(pptx) = self.pptx.as_mut() else {
            return Ok("{}".into());
        };
        let (edit, clear) = match arg {
            "edit" => (true, false),
            "select" => (false, false),
            "none" => (false, true),
            _ => {
                return Err(JsValue::from(OoxmlError::with_code(
                    "bad_shell_action",
                    format!("unknown pptx-mode {arg}"),
                )))
            }
        };
        // Only an outline on screen needs repainting; a press about to select paints the new mode itself.
        let changed = !pptx.selected_ids.is_empty() && (pptx.text_edit != edit || clear);
        pptx.text_edit = edit;
        // Out of text editing there is no caret in a table cell: the table is selected as a whole, and typing
        // must not go to the cell the caret was last in.
        if !edit {
            pptx.drop_cell_caret();
        }
        if clear {
            pptx.selected_ids.clear();
            pptx.text_caret = None;
            if let Some(e) = pptx.edit.as_mut() {
                e.selection.clear();
            }
        }
        if changed {
            process_frame(self);
        }
        Ok("{}".into())
    }

    /// Tab (`next`) / Shift+Tab (`prev`) with no text being edited: select the next or previous shape of the slide in
    /// z-order and repaint. Reply `{ "id", "name" }` of the shape now selected, `{}` on a slide with no shapes.
    /// `placeholder` (Ctrl+Enter) selects the next title or body placeholder: `{ "id" }`, `{}` after the last one.
    fn pptx_tab_op(&mut self, arg: &str) -> Result<String, JsValue> {
        if arg == "placeholder" {
            if self.events.len() > 0 {
                process_frame(self);
            }
            let next = match self.pptx.as_mut() {
                Some(pptx) if !self.editor.read_only() => {
                    pptx.ensure_edit(&self.bytes)
                        .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
                    pptx.next_text_placeholder()
                }
                _ => None,
            };
            return Ok(match next {
                Some(id) => serde_json::json!({ "id": id }).to_string(),
                None => "{}".into(),
            });
        }
        let backwards = match arg {
            "next" => false,
            "prev" => true,
            _ => {
                return Err(JsValue::from(OoxmlError::with_code(
                    "bad_shell_action",
                    format!("unknown pptx-tab {arg}"),
                )))
            }
        };
        if self.pptx.is_none() {
            return Ok("{}".into());
        }
        // A press about to select, or a key still queued, is applied first so the step starts from what is selected.
        if self.events.len() > 0 {
            process_frame(self);
        }
        let Some(pptx) = self.pptx.as_mut() else {
            return Ok("{}".into());
        };
        let picked = pptx
            .select_adjacent_shape(backwards)
            .map_err(|e| JsValue::from(OoxmlError::with_code("select_failed", e)))?;
        let Some((id, name)) = picked else {
            return Ok("{}".into());
        };
        if let Some(edit) = pptx.edit.as_mut() {
            edit.selection.clear();
        }
        process_frame(self);
        self.shell.touch_chrome_rest();
        let mut payload: serde_json::Value = serde_json::from_str(&self.chrome_payload(false))
            .map_err(|e| JsValue::from(OoxmlError::with_code("bad_payload", e.to_string())))?;
        let obj = payload.as_object_mut().ok_or_else(|| {
            JsValue::from(OoxmlError::with_code(
                "bad_payload",
                "the chrome payload is not an object",
            ))
        })?;
        obj.insert("tab".into(), serde_json::json!({ "id": id, "name": name }));
        Ok(payload.to_string())
    }

    /// A refused table cell edit as the result of the key or action that asked for it (`pe`: code and message), so a
    /// merged cell is an answer and not a failure that takes the viewer down. Any other error still fails.
    fn cell_refusal_reply(&self, e: String) -> Result<String, JsValue> {
        match crate::pptx_edit::cell_refusal(&e) {
            Some((code, message)) => {
                let mut payload: serde_json::Value =
                    serde_json::from_str(&editor_key_json(EditorKeyEffect::Ignored, None))
                        .unwrap_or(serde_json::json!({}));
                payload["pe"] = serde_json::json!({ "code": code, "message": message });
                Ok(payload.to_string())
            }
            None => Err(JsValue::from(OoxmlError::with_code("edit_failed", e))),
        }
    }

    /// Tab (`next`) or Shift+Tab (`prev`) in a table: the caret goes to another cell, a row is added after the last
    /// one (one undo step). Reply: the chrome payload with `k` = `[cell id, text length]`, or `pe` for a refusal.
    fn pptx_cell_op(&mut self, arg: &str) -> Result<String, JsValue> {
        if self.editor.read_only() {
            return Ok("{}".into());
        }
        let back = match arg {
            "next" => false,
            "prev" => true,
            _ => {
                return Err(JsValue::from(OoxmlError::with_code(
                    "bad_shell_action",
                    format!("unknown pptx-cell {arg}"),
                )))
            }
        };
        if self.events.len() > 0 {
            process_frame(self);
        }
        let Some(pptx) = self.pptx.as_mut() else {
            return Ok("{}".into());
        };
        pptx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        let k = match pptx.move_cell(back) {
            Ok(k) => k,
            Err(e) => return self.cell_refusal_reply(e),
        };
        self.refresh_office_view()?;
        self.sync_office_tabs();
        process_frame(self);
        self.shell.touch_chrome_rest();
        let mut payload = serde_json::from_str::<serde_json::Value>(&self.chrome_payload(false))
            .unwrap_or_else(|_| serde_json::json!({}));
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("k".into(), k);
        }
        Ok(payload.to_string())
    }

    /// After a click away from a fresh, still empty Insert > Text Box: remove the box.
    /// Reply `{ "d": removed, "k": still being typed into }`.
    fn pptx_discard_empty_op(&mut self) -> Result<String, JsValue> {
        if self.editor.read_only() || self.pptx.is_none() {
            return Ok("{}".into());
        }
        if self.events.len() > 0 {
            process_frame(self);
        }
        let Some(pptx) = self.pptx.as_mut() else {
            return Ok("{}".into());
        };
        pptx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        let (gone, kept) = pptx
            .discard_fresh_box()
            .map_err(|e| JsValue::from(OoxmlError::with_code("edit_failed", e)))?;
        if gone {
            self.refresh_office_view()?;
            self.sync_office_tabs();
            process_frame(self);
            self.shell.touch_chrome_rest();
        }
        let mut payload = serde_json::from_str::<serde_json::Value>(&self.chrome_payload(false))
            .unwrap_or_else(|_| serde_json::json!({}));
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("d".into(), serde_json::json!(gone));
            obj.insert("k".into(), serde_json::json!(kept));
        }
        Ok(payload.to_string())
    }

    /// Delete the selected range within a pptx shape and repaint (#561).
    /// arg: `element_id:off1:off2`
    fn pptx_sel_delete_op(&mut self, arg: &str) -> Result<String, JsValue> {
        if self.editor.read_only() {
            return Ok("{}".into());
        }
        let Some(pptx) = self.pptx.as_mut() else {
            return Ok("{}".into());
        };
        pptx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        // Split on last two colons to get off2, then off1, then shape_id.
        // element IDs are "ppt/slides/slideN.xml-shape-N" — no trailing colons.
        let parts: Vec<&str> = arg.rsplitn(3, ':').collect();
        if parts.len() < 3 {
            return Ok("{}".into());
        }
        // rsplitn reverses: [off2, off1, shape_id]
        let off2: usize = parts[0].parse().unwrap_or(0);
        let off1: usize = parts[1].parse().unwrap_or(0);
        let shape_id = parts[2];
        let Some(pptx) = self.pptx.as_mut() else {
            return Ok("{}".into());
        };
        let k = match pptx.delete_text_range(shape_id, off1, off2) {
            Ok(k) => k,
            Err(e) => return self.cell_refusal_reply(e),
        };
        self.refresh_office_view()?;
        self.sync_office_tabs();
        process_frame(self);
        self.shell.touch_chrome_rest();
        let mut payload = serde_json::from_str::<serde_json::Value>(&self.chrome_payload(false))
            .unwrap_or_else(|_| serde_json::json!({}));
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("k".into(), k);
        }
        Ok(payload.to_string())
    }

    /// Replace a pptx shape text range with a single char, atomically (#561).
    /// arg: `element_id:off1:off2:codepoint`  — codepoint avoids colon ambiguity.
    fn pptx_sel_replace_op(&mut self, arg: &str) -> Result<String, JsValue> {
        if self.editor.read_only() {
            return Ok("{}".into());
        }
        let Some(pptx) = self.pptx.as_mut() else {
            return Ok("{}".into());
        };
        pptx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        // arg: "element_id:off1:off2:codepoint" — rsplitn 4 gives [codepoint, off2, off1, shape_id]
        let parts: Vec<&str> = arg.rsplitn(4, ':').collect();
        if parts.len() < 4 {
            return Ok("{}".into());
        }
        let cp: u32 = parts[0].parse().unwrap_or(0);
        let ch = char::from_u32(cp).ok_or_else(|| JsValue::from("invalid codepoint"))?;
        let off2: usize = parts[1].parse().unwrap_or(0);
        let off1: usize = parts[2].parse().unwrap_or(0);
        let shape_id = parts[3];
        let Some(pptx) = self.pptx.as_mut() else {
            return Ok("{}".into());
        };
        let mut k = match pptx.replace_range_with_char(shape_id, off1, off2, ch) {
            Ok(k) => k,
            Err(e) => return self.cell_refusal_reply(e),
        };
        // A quote typed over a selection curls as part of replacing it: one Ctrl+Z brings the selection back.
        match pptx.autocorrect_typed() {
            Ok(true) => {
                if let Some(edit) = pptx.edit.as_mut() {
                    edit.session.history.merge_last_into_previous();
                }
                k = pptx.caret_for_viewer().unwrap_or(k);
            }
            Ok(false) => {}
            Err(e) => return self.cell_refusal_reply(e),
        }
        self.refresh_office_view()?;
        self.sync_office_tabs();
        process_frame(self);
        self.shell.touch_chrome_rest();
        let mut payload = serde_json::from_str::<serde_json::Value>(&self.chrome_payload(false))
            .unwrap_or_else(|_| serde_json::json!({}));
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("k".into(), k);
        }
        Ok(payload.to_string())
    }

    /// Replace a docx text range with a single char, atomically as one undo step (#561).
    /// arg: `bid1:shown1:total1:bid2:shown2:total2:codepoint`
    fn docx_sel_replace_op(&mut self, arg: &str) -> Result<String, JsValue> {
        let Some(docx) = self.docx.as_mut() else {
            return Ok("{}".into());
        };
        if self.editor.read_only() {
            return Ok("{}".into());
        }
        docx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        // arg: "bid1:shown1:total1:bid2:shown2:total2:codepoint"
        let parts: Vec<&str> = arg.splitn(8, ':').collect();
        if parts.len() < 7 {
            return Ok("{}".into());
        }
        let (shown1, total1) = match (parts[1].parse::<usize>(), parts[2].parse::<usize>()) {
            (Ok(s), Ok(t)) => (s, t),
            _ => return Ok("{}".into()),
        };
        let (shown2, total2) = match (parts[4].parse::<usize>(), parts[5].parse::<usize>()) {
            (Ok(s), Ok(t)) => (s, t),
            _ => return Ok("{}".into()),
        };
        let cp: u32 = parts[6].parse().unwrap_or(0);
        let ch_str = char::from_u32(cp)
            .map(|c| c.to_string())
            .unwrap_or_default();
        if ch_str.is_empty() {
            return Ok("{}".into());
        }
        let Some(docx) = self.docx.as_mut() else {
            return Ok("{}".into());
        };
        let k = docx.delete_range_and_type(
            (parts[0], shown1, total1),
            (parts[3], shown2, total2),
            &ch_str,
        );
        if k.is_some() {
            self.refresh_office_view()?;
            self.sync_office_tabs();
            process_frame(self);
            self.shell.touch_chrome_rest();
            let k = self.docx.as_mut().and_then(|d| d.caret_json()).or(k);
            let mut payload =
                serde_json::from_str::<serde_json::Value>(&self.chrome_payload(false))
                    .unwrap_or_else(|_| serde_json::json!({}));
            if let (Some(k_val), Some(obj)) = (k, payload.as_object_mut()) {
                obj.insert("k".into(), k_val);
            }
            Ok(payload.to_string())
        } else {
            Ok("{}".into())
        }
    }

    /// The selected text with its look (`docx-copy`), as `docx-paste` takes it back in `rich`; `{}` when there is none.
    /// arg: `bid1:shown1:total1:bid2:shown2:total2`. Changes nothing.
    fn docx_copy_op(&mut self, arg: &str) -> Result<String, JsValue> {
        let bad = |m: &str| JsValue::from(OoxmlError::with_code("bad_argument", m));
        let (a, b) = docx_sel(arg).ok_or_else(|| bad("bid:shown:total:bid:shown:total"))?;
        let Some(docx) = self.docx.as_mut() else {
            return Ok("{}".into());
        };
        docx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        let rich = docx.copy_rich(a, b);
        Ok(serde_json::json!({ "rich": rich }).to_string())
    }

    /// Paste text over the selection (or at the caret) as one undo step and one repaint.
    /// arg: JSON `{"text": "...", "sel": "bid1:shown1:total1:bid2:shown2:total2" | null, "rich": {...} | null}`;
    /// `rich` is what `docx-copy` gave, or the same read from another program's HTML, and brings its own text.
    /// A vertical tab pastes as a line break and a form feed as a page break; other control
    /// characters are removed and counted in the reply's `removedControlChars`.
    fn docx_paste_op(&mut self, arg: &str) -> Result<String, JsValue> {
        if self.editor.read_only() {
            return Ok("{}".into());
        }
        let bad = |m: &str| JsValue::from(OoxmlError::with_code("paste_bad_argument", m));
        let v: serde_json::Value = serde_json::from_str(arg).map_err(|e| bad(&e.to_string()))?;
        let text = v
            .get("text")
            .and_then(|t| t.as_str())
            .ok_or_else(|| bad("text must be a string"))?;
        let sel = match v.get("sel").and_then(|s| s.as_str()) {
            None => None,
            Some(s) => Some(
                docx_sel(s).ok_or_else(|| bad("sel must be bid:shown:total:bid:shown:total"))?,
            ),
        };
        let Some(docx) = self.docx.as_mut() else {
            return Ok("{}".into());
        };
        docx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        let (k, removed) = docx
            .paste_text(sel, text, v.get("rich"))
            .map_err(docx_edit_error)?;
        self.refresh_office_view()?;
        self.sync_office_tabs();
        process_frame(self);
        self.shell.touch_chrome_rest();
        let k = self.docx.as_mut().and_then(|d| d.caret_json()).or(k);
        let mut payload = serde_json::from_str::<serde_json::Value>(&self.chrome_payload(false))
            .unwrap_or_else(|_| serde_json::json!({}));
        if let (Some(k_val), Some(obj)) = (k, payload.as_object_mut()) {
            obj.insert("k".into(), k_val);
        }
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("removedControlChars".into(), removed.into());
        }
        Ok(payload.to_string())
    }

    /// Plain-text paste into the text being edited in a slide, as one `pasteText` command.
    /// arg: `{"text": "...", "at": "shapeId:from" | "shapeId:from:to" | null}`; without `at` the
    /// engine's own text caret is used. The reply carries `k` (the caret after the text) and
    /// `removedControlChars`.
    fn pptx_paste_op(&mut self, arg: &str) -> Result<String, JsValue> {
        if self.editor.read_only() {
            return Ok("{}".into());
        }
        let bad = |m: &str| JsValue::from(OoxmlError::with_code("paste_bad_argument", m));
        let v: serde_json::Value = serde_json::from_str(arg).map_err(|e| bad(&e.to_string()))?;
        let text = v
            .get("text")
            .and_then(|t| t.as_str())
            .ok_or_else(|| bad("text must be a string"))?;
        let offsets = |parts: &[&str]| -> Option<Vec<usize>> {
            parts.iter().map(|p| p.parse::<usize>().ok()).collect()
        };
        let at = match v.get("at") {
            None | Some(serde_json::Value::Null) => None,
            Some(a) => {
                let a = a.as_str().ok_or_else(|| bad("at must be a string"))?;
                // Shape ids hold no colon after the last hyphen: peel the offsets off the end.
                let parts: Vec<&str> = a.rsplitn(3, ':').collect();
                let parsed = match parts.as_slice() {
                    [b, a2, id] => offsets(&[a2, b]).map(|o| (*id, o[0], Some(o[1]))),
                    [b, id] => offsets(&[b]).map(|o| (*id, o[0], None)),
                    _ => None,
                };
                Some(parsed.ok_or_else(|| bad("at must be shapeId:from or shapeId:from:to"))?)
            }
        };
        let Some(pptx) = self.pptx.as_mut() else {
            return Ok("{}".into());
        };
        pptx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        let (k, removed) = pptx.paste_text(at, text).map_err(|e| {
            let code = nitro_xml_pptx::edit::paste::PASTE_REFUSAL_CODES
                .iter()
                .find(|c| e.strip_prefix(**c).is_some_and(|r| r.starts_with(": ")));
            match code {
                Some(c) => JsValue::from(OoxmlError::with_code(c, e[c.len() + 2..].to_owned())),
                None => JsValue::from(OoxmlError::with_code("edit_failed", e)),
            }
        })?;
        self.refresh_office_view()?;
        self.sync_office_tabs();
        process_frame(self);
        self.shell.touch_chrome_rest();
        let mut payload = serde_json::from_str::<serde_json::Value>(&self.chrome_payload(false))
            .unwrap_or_else(|_| serde_json::json!({}));
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("k".into(), k);
            obj.insert("removedControlChars".into(), removed.into());
        }
        Ok(payload.to_string())
    }

    /// Plain-text paste into the cell being edited, in one operation (Excel keeps the line breaks in the
    /// cell). arg: `{"text": "..."}`. The reply is what a handled key returns (selection, chrome patch)
    /// plus `removedControlChars`.
    fn xlsx_edit_paste_op(&mut self, arg: &str) -> Result<String, JsValue> {
        if self.editor.read_only() {
            return Ok("{}".into());
        }
        let bad = |m: &str| JsValue::from(OoxmlError::with_code("paste_bad_argument", m));
        let v: serde_json::Value = serde_json::from_str(arg).map_err(|e| bad(&e.to_string()))?;
        let text = v
            .get("text")
            .and_then(|t| t.as_str())
            .ok_or_else(|| bad("text must be a string"))?;
        let Some(xlsx) = self.xlsx.as_mut() else {
            return Ok("{}".into());
        };
        xlsx.ensure_edit(&self.bytes)
            .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        let removed = xlsx.paste_into_edit(text).map_err(|e| {
            match ["paste_not_editing", "paste_bad_argument", "paste_bad_range"]
                .into_iter()
                .find(|c| e.strip_prefix(*c).is_some_and(|r| r.starts_with(": ")))
            {
                Some(c) => JsValue::from(OoxmlError::with_code(c, e[c.len() + 2..].to_owned())),
                None => JsValue::from(OoxmlError::with_code("edit_failed", e)),
            }
        })?;
        if let Some(sel) = self.xlsx.as_ref().and_then(|x| x.selection_ref_now()) {
            self.shell.selection_ref = sel;
        }
        self.refresh_formula_bar();
        self.shell.touch_ui();
        let selection = self.xlsx.as_ref().and_then(|x| x.selection_ref_now());
        let mut payload: serde_json::Value =
            serde_json::from_str(&editor_key_json(EditorKeyEffect::Handled, selection))
                .unwrap_or(serde_json::json!({}));
        if let Some(obj) = payload.as_object_mut() {
            Self::insert_chrome_delta(obj, self.chrome_delta_from_ui());
            obj.insert("removedControlChars".into(), removed.into());
        }
        Ok(payload.to_string())
    }

    /// Palette pick from the Fill/Font Color popover (#588). `color` is 6-char hex, "none" or "auto".
    fn dispatch_color_pick(&mut self, op: &str, color: &str) -> Result<String, JsValue> {
        let cmd_id = if op == "fill-color" {
            "home.fill-color"
        } else {
            "home.font-color"
        };
        if !self.editor.read_only() {
            if let Some(xlsx) = self.xlsx.as_mut() {
                xlsx.ensure_edit(&self.bytes)
                    .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
                xlsx.dispatch_chrome(&format!("{cmd_id}={color}"))
                    .map_err(|e| JsValue::from(OoxmlError::with_code("color_failed", e)))?;
                if op == "fill-color" {
                    xlsx.last_fill_color = color.to_string();
                    self.editor.last_fill_color = color.to_string();
                } else {
                    xlsx.last_font_color = color.to_string();
                    self.editor.last_font_color = color.to_string();
                }
            }
        }
        process_frame(self);
        self.shell.touch_chrome_rest();
        Ok(self.chrome_payload(false))
    }

    fn dispatch_chrome_command(&mut self, id: &str) -> Result<String, JsValue> {
        // `edit.undo-n:3` / `edit.redo-n:2`: several history steps as one operation (see `undo_history.rs`).
        if let Some((redo, steps)) = crate::undo_history::history_run(id)? {
            return self.run_history_steps(redo, steps).map_err(JsValue::from);
        }
        let mut save = false;
        let mut structure = false;
        let mut office_applied = false;
        let mut copied: Option<String> = None;
        let mut refusal: Option<(String, String)> = None;
        if self.editor.read_only() {
            // Review display modes (#628) need no edit session: a read-only embed still shows redlines.
            if let (Some(docx), Some(mode)) = (self.docx.as_mut(), id.strip_prefix("review.view-"))
            {
                let comments = docx.session.review_comments;
                docx.session.set_review_options(
                    nitro_xml_docx::ReviewDisplayMode::parse(mode),
                    true,
                    comments,
                );
                office_applied = true;
            }
            // So are the formatting marks.
            if let Some(r) = self.docx.as_mut().and_then(|d| d.marks_command(id)) {
                r.map_err(|e| JsValue::from(OoxmlError::with_code("marks_invalid", e)))?;
                office_applied = true;
            }
            // Comment highlights are display only, so a read-only viewer toggles them too.
            if let (Some(docx), true) = (
                self.docx.as_mut(),
                id == "review.comments-on" || id == "review.comments-off",
            ) {
                let (mode, markup) = (docx.session.review_mode, docx.session.review_markup);
                docx.session
                    .set_review_options(mode, markup, id == "review.comments-on");
                office_applied = true;
            }
        }
        if !self.editor.read_only() {
            if let Some(xlsx) = self.xlsx.as_mut() {
                xlsx.ensure_edit(&self.bytes)
                    .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
                if id.contains("-shift-")
                    || id.starts_with("table.total-row")
                    || id.starts_with("table.header-row")
                {
                    xlsx.load_carried(&self.bytes)
                        .map_err(|e| JsValue::from(OoxmlError::with_code("cells_failed", e)))?;
                }
                let dispatched = xlsx.dispatch_chrome(id);
                if id.starts_with("edit.select-") {
                    // Select row / column move the selection the shell reports to the loader.
                    if let Some(sel) = xlsx.selection_ref_now() {
                        self.shell.selection_ref = sel;
                        self.shell.touch_ui();
                    }
                }
                match dispatched {
                    Ok(nitro_xml_xlsx::editor::ChromeEffect::Save) => save = true,
                    Ok(nitro_xml_xlsx::editor::ChromeEffect::Applied { structure: s }) => {
                        structure = s;
                    }
                    Ok(nitro_xml_xlsx::editor::ChromeEffect::Unmapped) => {}
                    // A protected sheet: every command gets the same answer, which the loader shows.
                    Err(e) if e.contains(nitro_xml_xlsx::edit::protection::SHEET_PROTECTED) => {
                        refusal = pivot_refusal(&e);
                    }
                    // No pattern, no example, a merged cell in the way: the loader says which in a box.
                    Err(e) if id == "data.flash-fill" => refusal = pivot_refusal(&e),
                    // A rule that cannot be authored (e.g. a partial clear of a formula rule) must say so.
                    Err(e) if id.starts_with("home.cf-") => {
                        return Err(JsValue::from(OoxmlError::with_code(
                            "cf_failed",
                            e.to_string(),
                        )));
                    }
                    // A sort Excel would refuse (merged cells of differing sizes, an array): the
                    // loader shows the message in an alert.
                    Err(e) if id.starts_with("data.sort") => {
                        return Err(JsValue::from(OoxmlError::with_code("sort_failed", e)));
                    }
                    Err(e) if id.starts_with("data.filter") => {
                        return Err(JsValue::from(OoxmlError::with_code("filter_failed", e)));
                    }
                    // Group, Ungroup, Show / Hide Detail: the loader shows why in a message box (`xlsx-outline.js`).
                    Err(e)
                        if matches!(
                            id,
                            "data.group"
                                | "data.ungroup"
                                | "data.show-detail"
                                | "data.hide-detail"
                                | "data.clear-outline"
                        ) =>
                    {
                        return Err(xlsx_edit_error(e))
                    }
                    // A rename the name rules refuse, a hide of the last sheet: the tab bar shows why.
                    Err(e) if id.starts_with("sheet.do:") => {
                        return Err(JsValue::from(OoxmlError::with_code(
                            "sheet_failed",
                            e.to_string(),
                        )));
                    }
                    // Insert/Delete Cells, Rows, Columns: a refused shift (cells pushed off the sheet, part of an
                    // array or a merged cell) is reported, not dropped.
                    Err(e) if id.starts_with("cells.") => {
                        return Err(JsValue::from(OoxmlError::with_code(
                            "cells_failed",
                            plain_pivot_message(e.to_string()),
                        )));
                    }
                    // Insert Chart on a range with nothing to chart: the refusal's code reaches the host.
                    Err(e)
                        if id.starts_with("insert.chart")
                            || id.starts_with("chart.")
                            || id.starts_with("sparkline.")
                            || id.starts_with("table.") =>
                    {
                        return Err(xlsx_edit_error(e))
                    }
                    // Format Painter: a refused copy or paint says why (merge overlap, nothing copied, ...).
                    Err(e)
                        if matches!(
                            id,
                            "home.format-painter" | "home.format-copy" | "home.format-paste"
                        ) =>
                    {
                        match painter_refusal(&e) {
                            Some(r) => refusal = Some(r),
                            None => return Err(xlsx_edit_error(e)),
                        }
                    }
                    // A merge that would discard values and was not confirmed: the loader asks, then resends.
                    Err(e)
                        if (id.starts_with("home.merge-")
                            || id.starts_with(nitro_xml_xlsx::editor::FORMAT_APPLY_PREFIX))
                            && nitro_xml_xlsx::edit::merge::MERGE_REFUSAL_CODES
                                .iter()
                                .any(|c| e.to_string().contains(&format!("{c}: "))) =>
                    {
                        return Err(xlsx_edit_error(e.to_string()))
                    }
                    // Format Cells' OK with a code Excel refuses: the dialog shows the message and stays usable.
                    Err(e)
                        if id.starts_with(nitro_xml_xlsx::editor::NUMBER_FORMAT_PREFIX)
                            || id.starts_with(nitro_xml_xlsx::editor::FORMAT_APPLY_PREFIX) =>
                    {
                        let message = e.to_string();
                        let from = message
                            .find(nitro_xml_xlsx::numfmt::choices::REFUSAL_PREFIX)
                            .unwrap_or(0);
                        return Err(JsValue::from(OoxmlError::with_code(
                            "numfmt_failed",
                            message[from..].to_owned(),
                        )));
                    }
                    // A Fill / Font Color choice the engine cannot read: the More Colors dialog shows the reason.
                    Err(e)
                        if nitro_xml_xlsx::editor::color_pick::split_color_id(id).is_some()
                            || nitro_xml_xlsx::editor::color_pick::split_border_color_id(id)
                                .is_some() =>
                    {
                        return Err(JsValue::from(OoxmlError::with_code("color_failed", e)));
                    }
                    // A typed size or name the Font boxes refuse, and Fill with nothing to copy: the code reaches the host.
                    Err(e)
                        if nitro_xml_xlsx::editor::font_pick::split_font_id(id).is_some()
                            || matches!(
                                id,
                                "home.fill-down"
                                    | "home.fill-up"
                                    | "home.fill-right"
                                    | "home.fill-left"
                            ) =>
                    {
                        match xlsx_refusal_code(&e) {
                            Some((code, message)) => {
                                return Err(JsValue::from(OoxmlError::with_code(code, message)))
                            }
                            // Over a PivotTable: Excel's refusal, shown by the loader; anything else is an error.
                            None => match pivot_refusal(&e) {
                                Some(r) => refusal = Some(r),
                                None => return Err(xlsx_edit_error(e)),
                            },
                        }
                    }
                    // Hiding the last visible sheet: the tab bar's `sheet_failed`, as for the sheet bar's own Hide.
                    Err(e) if id == "sheet.hide" => {
                        return Err(JsValue::from(OoxmlError::with_code(
                            "sheet_failed",
                            e.to_string(),
                        )));
                    }
                    // Home > Format's sizes and Hide & Unhide: a refusal is an error the host hears, never dropped.
                    // So is a Page Layout refusal (a scale out of range, print titles that are not whole rows).
                    Err(e) if id.starts_with("format.") || id.starts_with("page.") => {
                        return Err(xlsx_edit_error(e))
                    }
                    // F4 ran a command again and Excel would refuse it here: the loader reports it, never swallows it.
                    Err(e) if id == nitro_xml_xlsx::editor::REPEAT_ID => match pivot_refusal(&e) {
                        Some(r) => refusal = Some(r),
                        None => return Err(xlsx_edit_error(e)),
                    },
                    // Fill, clear and the like over a PivotTable: Excel's refusal, shown by the loader.
                    Err(e) => refusal = pivot_refusal(&e.to_string()),
                }
            } else if self.pptx.is_some() || self.docx.is_some() {
                match self.dispatch_office_command(id)? {
                    crate::office_edit::OfficeEffect::Save => save = true,
                    crate::office_edit::OfficeEffect::Applied => office_applied = true,
                    crate::office_edit::OfficeEffect::Chrome => {}
                    crate::office_edit::OfficeEffect::Refused { code, message } => {
                        refusal = Some((code, message));
                    }
                    crate::office_edit::OfficeEffect::Clipboard { text, changed } => {
                        office_applied = changed;
                        if !text.is_empty() {
                            self.shell.last_copy = text.clone();
                            copied = Some(text);
                        }
                    }
                }
            }
        }
        let host: &mut dyn std::any::Any = &mut ();
        let _ran = self.editor.dispatch_command(id, host);
        if structure {
            self.refresh_xlsx_tabs();
        }
        if office_applied {
            self.refresh_office_view()?;
            self.sync_office_tabs();
        }
        // Paint here for chrome commands (bold/etc). applyEdit defers paint instead;
        // xlsx shellAction stays off mut-frame, so skipping paint here only added a
        // tick round-trip without a time win and nudged JS peak on bold S/M.
        if !save {
            process_frame(self);
        }
        self.shell.touch_chrome_rest();
        let mut payload = self.chrome_payload(save);
        if let Some(text) = copied {
            if let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&payload) {
                // Shapes copied or cut as shapes (not their text) travel as `t`: the pptx viewer
                // writes the system clipboard itself and reports a refusal; `c` is the generic
                // text-copy channel the element writes without a way to report.
                let key = if self.pptx.is_some() && matches!(id, "home.copy" | "home.cut") {
                    "t"
                } else {
                    "c"
                };
                if let Some(obj) = v.as_object_mut() {
                    obj.insert(key.into(), serde_json::Value::String(text));
                }
                payload = v.to_string();
            }
        }
        if let Some((code, message)) = refusal {
            if let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&payload) {
                if let Some(obj) = v.as_object_mut() {
                    obj.insert(
                        "pe".into(),
                        serde_json::json!({ "code": code, "message": message }),
                    );
                }
                payload = v.to_string();
            }
        }
        Ok(payload)
    }

    fn set_font_source_default(&mut self) {
        self.font_source = FontSource::google_fonts();
        self.font_source_resolver = None;
    }

    fn set_font_source_base_url(&mut self, base_url: String) {
        self.font_source = FontSource::mirror(base_url);
        self.font_source_resolver = None;
    }

    fn set_font_source_off(&mut self) {
        self.font_source = FontSource::off();
        self.font_source_resolver = None;
    }

    fn set_font_source_resolver(&mut self, resolve: Function) {
        // Resolver implies remote fetch is allowed; keep default base for any
        // engine-built href passed into future painter paths.
        if !self.font_source.allows_remote_fetch() {
            self.font_source = FontSource::google_fonts();
        }
        self.font_source_resolver = Some(resolve);
    }

    fn record_font_substitutions(&mut self, requested: &[String]) {
        for family in requested {
            let sub = nitro_xml::opc::fonts::FontSubstitution::local(family.clone());
            let message = sub.message();
            self.shell
                .diagnostics
                .ingest_warning(FONT_SUBSTITUTION_CODE, &message, None);
            self.shell.touch_chrome_rest();
            self.warnings.push(Warning::new(
                FONT_SUBSTITUTION_CODE.to_owned(),
                message,
                None,
            ));
        }
    }

    /// Rebuild shell diagnostics from the current docx session warnings.
    /// Needed after `ensure_body_complete` so truncated open-time lists catch up.
    pub(crate) fn resync_docx_shell_diagnostics(&mut self) {
        let Some(docx) = self.docx.as_ref() else {
            return;
        };
        let warnings = docx.session.warnings.clone();
        self.shell.diagnostics.clear_runtime();
        self.warnings.clear();
        for w in warnings {
            let code = open_diagnostic_code(&w, "docx_warning");
            self.shell.diagnostics.ingest_warning(code, &w, None);
            self.push_warning(code.into(), w, None);
        }
    }

    fn run_find(&mut self) -> Result<(), JsValue> {
        let query = self.shell.find.query.clone();
        let case_sensitive = self.shell.find.case_sensitive;
        let match_entire = self.shell.find.match_entire;
        let matches = if self.xlsx.is_some() {
            self.find_xlsx(&query, case_sensitive, match_entire)?
        } else if self.docx.is_some() {
            let bytes = std::sync::Arc::clone(&self.bytes);
            let mut completed = false;
            if let Some(docx) = self.docx.as_mut() {
                completed = docx
                    .flush_pending_body(bytes.as_ref())
                    .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
                if docx.session.body_truncated {
                    completed |= docx
                        .session
                        .ensure_body_complete(bytes.as_ref())
                        .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
                }
            }
            if completed {
                self.resync_docx_shell_diagnostics();
            }
            self.docx
                .as_ref()
                .map(|d| d.search_body(&query, case_sensitive, match_entire))
                .unwrap_or_default()
        } else if let Some(pptx) = self.pptx.as_mut() {
            pptx.search(&query, case_sensitive, match_entire)
                .map_err(|e| JsValue::from(OoxmlError::with_code("search_failed", e)))?
        } else {
            Vec::new()
        };
        self.install_find_matches(matches);
        Ok(())
    }

    fn find_xlsx(
        &mut self,
        query: &str,
        case_sensitive: bool,
        match_entire: bool,
    ) -> Result<Vec<FindMatch>, JsValue> {
        let opts = nitro_xml_xlsx::SearchOptions {
            case_sensitive,
            match_entire,
        };
        let xlsx = self
            .xlsx
            .as_mut()
            .ok_or_else(|| JsValue::from(OoxmlError::with_code("no_document", "not opened")))?;
        let v = xlsx
            .search(&self.bytes, query, opts)
            .map_err(|e| JsValue::from(OoxmlError::with_code("search_failed", e)))?;
        let arr = v.as_array().ok_or_else(|| {
            JsValue::from(OoxmlError::with_code(
                "search_failed",
                "the workbook search did not return a list",
            ))
        })?;
        let field = |item: &serde_json::Value, key: &str| -> Result<u32, JsValue> {
            item.get(key)
                .and_then(|x| x.as_u64())
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| {
                    JsValue::from(OoxmlError::with_code(
                        "search_failed",
                        format!("a search hit has no numeric `{key}`"),
                    ))
                })
        };
        let mut matches = Vec::with_capacity(arr.len());
        for item in arr {
            let text = item
                .get("text")
                .and_then(|x| x.as_str())
                .ok_or_else(|| {
                    JsValue::from(OoxmlError::with_code(
                        "search_failed",
                        "a search hit has no `text`",
                    ))
                })?
                .to_owned();
            matches.push(FindMatch {
                sheet: field(item, "sheet")?,
                row: field(item, "row")?,
                col: field(item, "col")?,
                text,
            });
        }
        Ok(matches)
    }

    pub(crate) fn install_find_matches(&mut self, matches: Vec<FindMatch>) {
        self.shell.find.matches = matches;
        self.shell.find.index = if self.shell.find.matches.is_empty() {
            None
        } else {
            Some(0)
        };
        self.shell.touch_chrome_rest();
    }

    fn copy_docx_plain(&self) -> String {
        let selection = self.shell.selection_ref.clone();
        self.docx
            .as_ref()
            .map(|d| d.copy_plain(&selection))
            .unwrap_or_default()
    }

    fn activate_docx_hyperlink(&mut self, row: u32, col: u32) -> Result<(), JsValue> {
        let hit = self.docx.as_ref().and_then(|d| d.hyperlink_at(row, col));
        let Some(hit) = hit else {
            self.shell.pending_hyperlink = None;
            self.shell.touch_chrome_rest();
            return Ok(());
        };
        if let Some(page) = hit.page {
            if let Some(docx) = self.docx.as_mut() {
                docx.set_active_page(page as usize)
                    .map_err(|e| JsValue::from(OoxmlError::with_code("bad_page", e)))?;
            }
            self.shell.nav_index = page;
        }
        if let Some(id) = hit.block_id {
            if !id.is_empty() {
                self.shell.selection_ref = id;
            }
        }
        self.shell.pending_hyperlink = Some(hit.pending);
        self.shell.touch_chrome_rest();
        Ok(())
    }

    /// Shell projection for the #29 differential (zoom, tabs, find, copy, links, diagnostics).
    /// `negative` forces zoom `0` so the comparator must reject the snapshot.
    pub fn shell_parity_json(&mut self, negative: bool) -> String {
        if self.pptx.is_some() {
            let id = self.pptx.as_mut().and_then(|p| p.first_text_element_id());
            if let Some(id) = id {
                let _ = self.shell_action("select", &id);
            }
        }
        let _ = self.shell_action("find-query", "a");
        let _ = self.shell_action("copy", "");
        // Docx shell dump matches the TS oracle's whole-body `copySample`; interactive
        // `copy` without a block id stays empty so live selection can use DOM text.
        // Do not unconditionally resync diagnostics here: that clears layout-time
        // warnings and breaks shell parity on non-truncated opens. Truncated bodies
        // already resync inside run_find / process_frame after ensure_body_complete.
        let docx_body = self.docx.as_ref().map(|d| d.body_plain());
        if let Some(body) = docx_body {
            self.shell.last_copy = body;
        }
        let links = if let Some(docx) = self.docx.as_ref() {
            docx.hyperlinks_json()
        } else {
            // TODO(#27): pptx a:hlinkClick targets are not on the slide model.
            Vec::new()
        };
        let find: Vec<serde_json::Value> = self
            .shell
            .find
            .matches
            .iter()
            .take(20)
            .map(|m| {
                serde_json::json!({
                    "sheet": m.sheet,
                    "row": m.row,
                    "col": m.col,
                    "text": m.text,
                })
            })
            .collect();
        let tabs: Vec<serde_json::Value> = self
            .shell
            .tabs
            .iter()
            .map(|(index, name)| {
                serde_json::json!({
                    "index": index,
                    "name": name,
                    "active": *index == self.shell.nav_index,
                })
            })
            .collect();
        let selection_kind = if self.pptx.is_some() {
            if self.shell.selection_ref.is_empty() || self.shell.selection_ref == "A1" {
                "none"
            } else {
                "shape"
            }
        } else if self.docx.is_some() {
            if self.shell.selection_ref.is_empty() || self.shell.selection_ref == "A1" {
                "body"
            } else {
                "paragraph"
            }
        } else {
            "cell"
        };
        let mut diagnostics = self.shell.diagnostics.to_json();
        if let Some(obj) = diagnostics.as_object_mut() {
            obj.remove("parseMs");
            obj.remove("paintMs");
            for key in ["warnings", "fontSubstitutions", "unsupported"] {
                if let Some(arr) = obj.get_mut(key).and_then(|v| v.as_array_mut()) {
                    arr.small_sort_by(|a, b| {
                        let message = |v: &serde_json::Value| {
                            v.get("message")
                                .and_then(|x| x.as_str())
                                .unwrap_or("")
                                .to_owned()
                        };
                        let code = |v: &serde_json::Value| {
                            v.get("code")
                                .and_then(|x| x.as_str())
                                .unwrap_or("")
                                .to_owned()
                        };
                        (message(a), code(a)).cmp(&(message(b), code(b)))
                    });
                }
            }
        }
        serde_json::json!({
            "format": self.shell.format.as_str(),
            "zoom": if negative { 0.0 } else { self.shell.zoom_pct },
            "navIndex": self.shell.nav_index,
            "tabs": tabs,
            "selectionKind": selection_kind,
            "copySample": cap_chars(&self.shell.last_copy, 4096),
            "hyperlinks": links,
            "findSample": find,
            "diagnostics": diagnostics,
        })
        .to_string()
    }

    fn copy_pptx_selection(&mut self) -> Result<String, JsValue> {
        let pptx = self
            .pptx
            .as_mut()
            .ok_or_else(|| JsValue::from(OoxmlError::with_code("no_document", "not opened")))?;
        Ok(pptx.selected_text())
    }

    fn copy_selection_tsv(&mut self) -> Result<String, JsValue> {
        let range = self.shell.selection_ref.clone();
        let sheet = self.shell.nav_index;
        let xlsx = self
            .xlsx
            .as_mut()
            .ok_or_else(|| JsValue::from(OoxmlError::with_code("no_document", "not opened")))?;
        xlsx.cell_text(&self.bytes, sheet as usize, &range)
            .map_err(|e| JsValue::from(OoxmlError::with_code("bad_range", e)))
    }

    /// Largest copied block whose input texts ride along for a formula-preserving paste.
    const COPY_CELLS_CAP: u64 = 100_000;

    fn copy_selection_inputs(&mut self) -> Result<Option<serde_json::Value>, JsValue> {
        let range = self.shell.selection_ref.clone();
        let sheet = self.shell.nav_index;
        let xlsx = self
            .xlsx
            .as_mut()
            .ok_or_else(|| JsValue::from(OoxmlError::with_code("no_document", "not opened")))?;
        xlsx.cell_inputs(&self.bytes, sheet as usize, &range, Self::COPY_CELLS_CAP)
            .map_err(|e| JsValue::from(OoxmlError::with_code("bad_range", e)))
    }

    /// Data-validation queries and the alert answer (xlsx only, #777).
    fn validation_shell_op(&mut self, op: &str, arg: &str) -> Result<String, JsValue> {
        let xlsx = self
            .xlsx
            .as_mut()
            .ok_or_else(|| JsValue::from(OoxmlError::with_code("no_document", "not an xlsx")))?;
        if matches!(op, "validation-rule" | "validation-check") && xlsx.edit.is_none() {
            if op == "validation-rule" && !xlsx.active_sheet_has_validations() {
                return Ok(r#"{"v":{"info":null}}"#.to_owned());
            }
            xlsx.ensure_edit(&self.bytes)
                .map_err(|e| JsValue::from(OoxmlError::with_code("open_failed", e)))?;
        }
        xlsx.validation_op(op, arg)
            .unwrap_or_else(|| Err(format!("unknown validation op {op}")))
            .map_err(|e| JsValue::from(OoxmlError::with_code("bad_validation", e)))
    }

    fn activate_hyperlink(&mut self, sheet: u32, row: u32, col: u32) -> Result<(), JsValue> {
        let xlsx = self
            .xlsx
            .as_mut()
            .ok_or_else(|| JsValue::from(OoxmlError::with_code("no_document", "not opened")))?;
        match xlsx.hyperlink_at(&self.bytes, sheet as usize, row, col) {
            Ok(Some(v)) => {
                let target = v.get("target").and_then(|x| x.as_str()).map(str::to_owned);
                let location = v
                    .get("location")
                    .and_then(|x| x.as_str())
                    .map(str::to_owned);
                let open = v.get("open").and_then(|x| x.as_bool()).unwrap_or(false);
                let tooltip = v.get("tooltip").and_then(|x| x.as_str()).map(str::to_owned);
                self.shell.pending_hyperlink = Some(PendingHyperlink {
                    target,
                    location,
                    open,
                    tooltip,
                });
                Ok(())
            }
            Ok(None) => {
                self.shell.pending_hyperlink = None;
                Ok(())
            }
            Err(e) => Err(JsValue::from(OoxmlError::with_code("bad_sheet", e))),
        }
    }
}

/// A non-A1 argument that is not an A1 range (pptx shape / element id).
fn looks_like_element_id(r: &str) -> bool {
    let t = r.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("A1") {
        return false;
    }
    nitro_xml_xlsx::parse_range(t).is_none()
}

fn now_ms() -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64() * 1000.0)
            .unwrap_or(0.0)
    }
}

fn array_to_strings(arr: &Array) -> Vec<String> {
    let mut out = Vec::with_capacity(arr.length() as usize);
    for i in 0..arr.length() {
        let v = arr.get(i);
        if let Some(s) = v.as_string() {
            out.push(s);
        } else if !v.is_null() && !v.is_undefined() {
            out.push(JsString::from(v).into());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn catches_batch_reply_without_generation_being_accepted_under_a_guessed_one() {
        // Catches: a measure/outline/layout reply with no generation silently taking the current one, so a
        // late reply for an older batch with the same length was applied to the wrong batch.
        let e = super::batch_generation(None, "setLayoutResults").expect_err("missing generation");
        assert_eq!(e.code(), "batch_generation_missing");
        assert_eq!(
            super::batch_generation(Some(3), "setLayoutResults").ok(),
            Some(3)
        );
    }

    use super::*;

    #[test]
    fn ooxml_error_part_is_optional() {
        // Catches: JS consumers must treat missing `part` as undefined, not "".
        let e = OoxmlError::new("unsupported_format".into(), "CSV".into(), None);
        assert!(e.part().is_none());
        let e2 = OoxmlError::new(
            "bad_part".into(),
            "x".into(),
            Some("xl/workbook.xml".into()),
        );
        assert_eq!(e2.part().as_deref(), Some("xl/workbook.xml"));
    }

    #[test]
    fn intern_deduplicates_per_document() {
        // Catches: duplicate strings must reuse the same id (interned table, not per-call copies).
        let mut h = Handle::new(Vec::new());
        let a = h.intern("Calibri");
        let b = h.intern("Calibri");
        let c = h.intern("Arial");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(h.resolve(a).as_deref(), Some("Calibri"));
    }

    #[test]
    fn chrome_html_omitted_when_unchanged() {
        // Catches: every handled key re-sending identical chrome HTML so the host
        // re-parses a 50KB+ ribbon/formula-bar swap (audit theme 8 / S3-2).
        let mut h = Handle::new(Vec::new());
        let rest = "<div class=\"ribbon\"></div>";
        let f1 = "<div class=\"xfb\">A1</div>";
        let f2 = "<div class=\"xfb\">B2</div>";
        let full1 = format!("{rest}{f1}");
        let full2 = format!("{rest}{f2}");
        assert!(matches!(
            h.take_chrome_delta(&full1, f1, rest),
            ChromeDelta::Full(s) if s == full1
        ));
        assert!(matches!(
            h.take_chrome_delta(&full1, f1, rest),
            ChromeDelta::None
        ));
        assert!(matches!(
            h.take_chrome_delta(&full2, f2, rest),
            ChromeDelta::Formula(s) if s == f2
        ));
        assert!(matches!(
            h.take_chrome_delta(&full2, f2, rest),
            ChromeDelta::None
        ));
    }

    #[test]
    fn formula_only_chrome_emits_hf_not_full_h() {
        // Catches: formula-only chrome still shipping full ribbon HTML on every key.
        let mut h = Handle::new(Vec::new());
        let rest = "<ribbon>static</ribbon><div data-hk=\"\"></div>";
        let f1 = "<div class=\"xfb\">=1</div>";
        let f2 = "<div class=\"xfb\">=12</div>";
        let full1 = format!("{rest}{f1}");
        let full2 = format!("{rest}{f2}");
        assert!(matches!(
            h.take_chrome_delta(&full1, f1, rest),
            ChromeDelta::Full(_)
        ));
        let d = h.take_chrome_delta(&full2, f2, rest);
        assert!(matches!(&d, ChromeDelta::Formula(s) if s == f2));
        let mut out = serde_json::Map::new();
        Handle::insert_chrome_delta(&mut out, d);
        assert!(out.get("h").is_none());
        assert_eq!(out.get("hf").and_then(|v| v.as_str()), Some(f2));
    }

    #[test]
    fn ui_full_resends_a_chrome_already_handed_out() {
        // Catches: a context menu reading chrome that a frame still being painted holds, because the `ui` read answered
        // with an empty delta (nothing changed since the last one handed out).
        let mut h = Handle::new(Vec::new());
        h.editor.load();
        h.editor.set_read_only(false);
        let first: serde_json::Value =
            serde_json::from_str(&h.shell_action("ui", "").unwrap()).unwrap();
        assert!(first.get("h").is_some());
        let again: serde_json::Value =
            serde_json::from_str(&h.shell_action("ui", "").unwrap()).unwrap();
        assert!(again.get("h").is_none());
        let full: serde_json::Value =
            serde_json::from_str(&h.shell_action("ui", "full").unwrap()).unwrap();
        assert!(full.get("h").is_some());
    }

    #[test]
    fn formula_only_chrome_skips_chrome_rest_html_build() {
        // Catches: formula-only chrome path still allocated full chrome_rest_html.
        use crate::shell::{
            chrome_rest_html_calls, chrome_rest_html_calls_lock, chrome_rest_html_calls_reset,
        };

        let _guard = chrome_rest_html_calls_lock();
        let mut h = Handle::new(Vec::new());
        h.editor.load();
        h.editor.set_read_only(false);
        let rest = "<ribbon>static</ribbon>";
        h.last_chrome_rest = Some(rest.to_string());
        h.last_formula_html = Some("<div class=\"xfb\">=1</div>".into());
        h.last_chrome_html = Some(format!("{rest}<div class=\"xfb\">=1</div>"));
        h.shell.dirty_chrome_rest = false;
        h.editor
            .set_formula_html("<div class=\"xfb\">=12</div>".into());

        chrome_rest_html_calls_reset();
        let delta = h.chrome_delta_from_ui();
        assert!(matches!(delta, ChromeDelta::Formula(_)));
        assert_eq!(chrome_rest_html_calls(), 0);

        h.shell.dirty_chrome_rest = true;
        chrome_rest_html_calls_reset();
        let _ = h.chrome_delta_from_ui();
        assert!(chrome_rest_html_calls() >= 1);
    }

    #[test]
    fn formula_only_chrome_payload_omits_ui_chrome_html() {
        // Catches: formula-only applyEdit payload still embedded full ui.chromeHtml (~50KB).
        use crate::shell::{
            chrome_rest_html_calls, chrome_rest_html_calls_lock, chrome_rest_html_calls_reset,
        };

        let _guard = chrome_rest_html_calls_lock();
        let mut h = Handle::new(Vec::new());
        h.editor.load();
        h.editor.set_read_only(false);
        let rest = "<ribbon>static</ribbon>";
        h.last_chrome_rest = Some(rest.to_string());
        h.last_formula_html = Some("<div class=\"xfb\">=1</div>".into());
        h.last_chrome_html = Some(format!("{rest}<div class=\"xfb\">=1</div>"));
        h.shell.dirty_chrome_rest = false;
        h.editor
            .set_formula_html("<div class=\"xfb\">=99</div>".into());

        chrome_rest_html_calls_reset();
        let raw = h.chrome_payload_after_formula_refresh(false);
        assert_eq!(chrome_rest_html_calls(), 0);
        let v: serde_json::Value = serde_json::from_str(&raw).expect("json");
        assert_eq!(
            v.get("hf").and_then(|x| x.as_str()),
            Some("<div class=\"xfb\">=99</div>")
        );
        assert!(v.get("h").is_none());
        assert!(v
            .pointer("/ui/chromeHtml")
            .and_then(|x| x.as_str())
            .is_none());
        assert!(v.pointer("/ui/zoom").is_some());
    }

    #[test]
    fn catches_open_document_monolith_tiers_foreign_format_paths() {
        // Catches: open_document remaining one wasm function so docx open tiers xlsx/pptx bodies (peak RSS).
        const DOCX: &[u8] = include_bytes!("../../../../fixtures/generated/docx/pages_10.docx");
        let mut h = Handle::new(DOCX.to_vec());
        h.open_document("pages.docx").expect("open docx");
        assert_eq!(h.document_format(), "docx");
        assert!(h.xlsx.is_none() && h.pptx.is_none() && h.docx.is_some());
        h.prepare_frame();
        assert!(h.shell.diagnostics.paint_ms >= 0.0);
    }
    #[test]
    fn catches_host_selection_values_empty_or_stringly() {
        // Catches: getSelection() xlsx values left as a placeholder [] or numbers sent as text (#561).
        let mut h = Handle::new(include_bytes!("../../../../demo/samples/sample.xlsx").to_vec());
        h.open_document("sample.xlsx").expect("open");
        let v: serde_json::Value =
            serde_json::from_str(&h.shell_action("host-selection", "0\tB2:C3").expect("sel"))
                .expect("json");
        assert_eq!(
            v,
            serde_json::json!({"values": [[4.0, 6.0], [6.0, 9.0]], "truncated": false})
        );
        let big: serde_json::Value = serde_json::from_str(
            &h.shell_action("host-selection", "0\tA1:K1000")
                .expect("sel"),
        )
        .expect("json");
        assert_eq!(big["truncated"], serde_json::json!(true));
        let rows = big["values"].as_array().expect("rows");
        assert_eq!(rows.len() * rows[0].as_array().expect("cols").len(), 9999);
        let bytes = h.bytes.clone();
        let x = h.xlsx.as_mut().expect("xlsx");
        assert!(x.cell_values(&bytes, 0, "not a range", 10).is_err());
        assert!(x.cell_values(&bytes, 9, "A1", 10).is_err());
    }

    #[test]
    fn catches_host_selection_formula_without_cached_value_blank() {
        // Catches: getSelection() returning null for a formula without a cached value (openpyxl output, fullCalcOnLoad) instead of its computed value (#680).
        let mut h = Handle::new(
            include_bytes!("../../../../fixtures/agent-generated/openpyxl.xlsx").to_vec(),
        );
        h.open_document("openpyxl.xlsx").expect("open");
        let v: serde_json::Value =
            serde_json::from_str(&h.shell_action("host-selection", "0\tB3").expect("sel"))
                .expect("json");
        assert_eq!(
            v,
            serde_json::json!({"values": [[42.0]], "truncated": false})
        );
    }

    #[test]
    fn catches_font_list_read_that_names_no_theme_face() {
        // Catches: the Font box's "Theme Fonts" entries coming up empty because the theme's Headings and Body faces were
        // not read from the presentation's theme.
        let mut h = Handle::new(include_bytes!("../../../../demo/samples/deck.pptx").to_vec());
        h.open_document("deck.pptx").expect("open");
        h.set_read_only(false);
        let v: serde_json::Value =
            serde_json::from_str(&h.shell_action("pptx-fonts", "").expect("fonts")).expect("json");
        assert!(v["major"].as_str().is_some_and(|f| !f.is_empty()), "{v}");
        assert!(v["minor"].as_str().is_some_and(|f| !f.is_empty()), "{v}");
        assert!(v["used"].is_array(), "{v}");
        let g: serde_json::Value =
            serde_json::from_str(&h.shell_action("pptx-shape-gallery", "").expect("gallery"))
                .expect("json");
        assert_eq!(
            g["categories"][1]["shapes"][1]["name"],
            "Rectangle: Rounded Corners"
        );
    }

    #[test]
    fn catches_host_selection_shape_name_missing() {
        // Catches: getSelection() pptx shapeId/shapeName left null for a selected shape (#561).
        let mut h = Handle::new(include_bytes!("../../../../demo/samples/deck.pptx").to_vec());
        h.open_document("deck.pptx").expect("open");
        let v: serde_json::Value = serde_json::from_str(
            &h.shell_action("host-selection", "ppt/slides/slide1.xml-shape-0")
                .expect("sel"),
        )
        .expect("json");
        assert_eq!(v["shapeId"], "ppt/slides/slide1.xml-shape-0");
        assert_eq!(v["shapeName"], "TextBox 1");
        assert!(v["shapeText"].as_str().expect("text").starts_with("Nitro"));
        assert_eq!(v["paragraphs"], serde_json::json!([[9]]));
        assert_eq!(h.shell_action("host-selection", "nope").expect("sel"), "{}");
    }

    #[test]
    fn catches_host_selection_docx_and_pptx_multi_run_lengths_missing() {
        // Catches: docx and pptx getSelection() flattening all runs to run=0 (#615).
        let mut hd = Handle::new(include_bytes!("../../../../demo/samples/notes.docx").to_vec());
        hd.open_document("notes.docx").expect("open docx");
        let dr: serde_json::Value =
            serde_json::from_str(&hd.shell_action("host-selection", "p10").expect("docx sel"))
                .expect("json");
        assert_eq!(dr["runs"], serde_json::json!([4, 2, 6, 5, 10, 28]));

        let mut hp = Handle::new(
            include_bytes!("../../../../fixtures/real/pptx/poi-with_japanese.pptx").to_vec(),
        );
        hp.open_document("poi-with_japanese.pptx")
            .expect("open pptx");
        let pr: serde_json::Value = serde_json::from_str(
            &hp.shell_action("host-selection", "ppt/slides/slide1.xml-shape-4")
                .expect("pptx sel"),
        )
        .expect("json");
        assert_eq!(
            pr["paragraphs"].as_array().expect("paragraphs")[2],
            serde_json::json!([4, 1, 6, 1, 9, 1, 11, 1, 9])
        );
    }

    fn host_json(h: &mut Handle, op: &str, arg: &str) -> serde_json::Value {
        serde_json::from_str(&h.shell_action(op, arg).expect(op)).expect("json")
    }

    #[test]
    fn catches_host_revisions_hidden_while_read_only_or_check_naming_the_wrong_command() {
        // Catches: getRevisions() needing an edit session (empty in a read-only embed), or acceptRevision(id) resolving a different id or the whole document (#628).
        let mut h = Handle::new(
            include_bytes!("../../../../fixtures/generated/docx/review_kinds.docx").to_vec(),
        );
        h.open_document("review_kinds.docx").expect("open");
        let v = host_json(&mut h, "host-revisions", "");
        assert_eq!(v["schema"], 1);
        assert_eq!(v["count"], 6);
        assert_eq!(v["revisions"][0]["id"], "1");
        h.set_read_only(false);
        let c = host_json(
            &mut h,
            "host-review-check",
            r#"{"action":"accept","id":"3"}"#,
        );
        assert_eq!(c["cmd"], "review.accept-id=3");
        let c = host_json(&mut h, "host-review-check", r#"{"action":"reject"}"#);
        assert_eq!(c["cmd"], "review.reject-all");
    }

    #[test]
    fn catches_host_content_docx_dropping_table_cells_list_level_or_image_alt() {
        // Catches: docx getContent() omitting tables, list levels or images, or ids that differ from getSelection (#630).
        let mut h = Handle::new(
            include_bytes!("../../../../fixtures/agent-generated/python-docx.docx").to_vec(),
        );
        h.open_document("python-docx.docx").expect("open");
        let v = host_json(&mut h, "host-content", "");
        assert_eq!(v["schema"], 1);
        assert_eq!(v["format"], "docx");
        let blocks = v["blocks"].as_array().expect("blocks");
        let table = blocks.iter().find(|b| b["type"] == "table").expect("table");
        assert_eq!(table["rows"].as_array().expect("rows").len(), 2);
        assert!(blocks.iter().any(|b| b["type"] == "image"));
        assert!(blocks.iter().any(|b| b["listLevel"] == 0));
        // Ids are the viewer paragraph ids host-selection resolves.
        let para = blocks
            .iter()
            .find(|b| b["type"] == "paragraph")
            .expect("para");
        let runs = host_json(&mut h, "host-selection", para["id"].as_str().expect("id"));
        assert!(runs["runs"].is_array(), "{runs}");
    }

    #[test]
    fn catches_host_content_docx_outline_missing_headings_or_title() {
        // Catches: docx getContent() outline empty or not pointing at block ids (#630).
        let mut h = Handle::new(include_bytes!("../../../../demo/samples/notes.docx").to_vec());
        h.open_document("notes.docx").expect("open");
        let v = host_json(&mut h, "host-content", "");
        let outline = v["outline"].as_array().expect("outline");
        assert!(!outline.is_empty());
        let blocks = v["blocks"].as_array().expect("blocks");
        for o in outline {
            let b = &blocks[o["block"].as_u64().expect("block") as usize];
            assert_eq!(b["id"], o["id"]);
        }
        let paged = host_json(&mut h, "host-content", r#"{"offset":1,"limit":2}"#);
        assert_eq!(paged["blocks"].as_array().expect("blocks").len(), 2);
        assert_eq!(paged["truncated"], true);
        assert_eq!(paged["nextOffset"], 3);
    }

    #[test]
    fn catches_host_content_docx_formatting_missing_or_always_on() {
        // Catches: getContent({ formatting: true }) not showing a bolded run, or runs leaking into plain getContent().
        let mut h = Handle::new(include_bytes!("../../../../demo/samples/notes.docx").to_vec());
        h.open_document("notes.docx").expect("open");
        h.set_read_only(false);
        let plain = host_json(&mut h, "host-content", "");
        let target = plain["blocks"]
            .as_array()
            .expect("blocks")
            .iter()
            .find(|b| b["type"] == "paragraph" && b["text"].as_str().is_some_and(|t| !t.is_empty()))
            .expect("a paragraph with text")
            .clone();
        assert!(target.get("runs").is_none(), "{target}");
        let spec = serde_json::json!({
            "command": "setRunFormatting",
            "blockIndex": target["index"],
            "bold": true,
            "color": "C00000",
        });
        h.apply_edit(&spec.to_string()).expect("format");
        let v = host_json(&mut h, "host-content", r#"{"formatting":true}"#);
        let b = v["blocks"]
            .as_array()
            .expect("blocks")
            .iter()
            .find(|b| b["id"] == target["id"])
            .expect("same block");
        let runs = b["runs"].as_array().expect("runs");
        assert!(!runs.is_empty(), "{b}");
        assert!(runs.iter().all(|r| r["bold"] == true), "{b}");
        let text: String = runs.iter().filter_map(|r| r["text"].as_str()).collect();
        assert_eq!(text, target["text"].as_str().expect("text"));
    }

    #[test]
    fn catches_host_content_pptx_formatting_missing_or_always_on() {
        // Catches: getContent({ formatting: true }) missing bold or a new fill, plain getContent() growing runs, or setShapeFill with only fillColor saving nothing.
        let mut h = Handle::new(
            include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx").to_vec(),
        );
        h.open_document("python-pptx.pptx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        let plain = host_json(&mut h, "host-content", "");
        assert!(plain["slides"][0]["shapes"][0].get("paragraphs").is_none());
        let before = host_json(&mut h, "host-content", r#"{"formatting":true}"#);
        let shape = before["slides"][0]["shapes"]
            .as_array()
            .expect("shapes")
            .iter()
            .find(|s| {
                s["paragraphs"]
                    .as_array()
                    .is_some_and(|p| p.iter().any(|p| p["runs"][0]["bold"] != true))
            })
            .expect("a shape with text that is not bold")
            .clone();
        assert_ne!(shape["fill"], "#FFF2CC");
        let id = shape["id"].as_str().expect("id");
        for spec in [
            serde_json::json!({ "command": "setShapeTextStyle", "slideIndex": 0, "elementId": id, "bold": true }),
            serde_json::json!({ "command": "setShapeFill", "slideIndex": 0, "elementId": id, "fillColor": "#FFF2CC" }),
        ] {
            h.apply_edit(&spec.to_string()).expect("edit");
        }
        {
            // The fill is saved, not just shown: only fillColor was sent, with no fillMode.
            let saved = h.save_document().expect("save");
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(saved)).expect("zip");
            let mut xml = String::new();
            std::io::Read::read_to_string(
                &mut zip.by_name("ppt/slides/slide1.xml").expect("slide"),
                &mut xml,
            )
            .expect("read");
            assert!(
                xml.to_ascii_uppercase().contains("FFF2CC"),
                "fill not saved"
            );
        }
        let v = host_json(&mut h, "host-content", r#"{"formatting":true}"#);
        let s = v["slides"][0]["shapes"]
            .as_array()
            .expect("shapes")
            .iter()
            .find(|s| s["id"] == id)
            .expect("same shape");
        let runs: Vec<&serde_json::Value> = s["paragraphs"]
            .as_array()
            .expect("paragraphs")
            .iter()
            .flat_map(|p| p["runs"].as_array().into_iter().flatten())
            .collect();
        assert!(!runs.is_empty(), "{s}");
        assert!(runs.iter().all(|r| r["bold"] == true), "{s}");
        assert_eq!(
            s["fill"].as_str().map(str::to_ascii_uppercase).as_deref(),
            Some("#FFF2CC"),
            "{s}"
        );
    }

    #[test]
    fn catches_host_range_formulas_formats_or_other_sheet_missing() {
        // Catches: getRange() limited to the selection, losing formulas, or number formats (#630).
        let mut h = Handle::new(
            include_bytes!("../../../../fixtures/agent-generated/openpyxl.xlsx").to_vec(),
        );
        h.open_document("openpyxl.xlsx").expect("open");
        let arg = r#"{"address":"Summary!A1:B3","formulas":true,"formats":true}"#;
        let v = host_json(&mut h, "host-range", arg);
        assert_eq!(v["sheet"], "Summary");
        assert_eq!(v["range"], "A1:B3");
        assert_eq!(v["values"][2][1], 42.0);
        assert_eq!(v["formulas"][2][1], "=SUM(B2:B2)");
        assert_eq!(v["formulas"][0][0], serde_json::Value::Null);
        assert_eq!(v["formats"].as_array().expect("formats").len(), 3);
        assert_eq!(v["truncated"], false);
        let bytes = h.bytes.clone();
        let x = h.xlsx.as_mut().expect("xlsx");
        assert!(x
            .host_range(&bytes, "Nope!A1", Default::default(), 10)
            .is_err());
        assert!(x
            .host_range(&bytes, "Summary!not a range", Default::default(), 10)
            .is_err());
        let c = host_json(&mut h, "host-content", "");
        assert_eq!(c["sheets"][0]["name"], "Summary");
        assert!(c["sheets"][0]["usedRange"].is_string());
    }

    #[test]
    fn catches_host_range_styles_missing_or_not_patch_shaped() {
        // Catches: getRange({ styles: true }) not reporting a bold cell, or styles not shared through styleTable.
        let mut h = Handle::new(
            include_bytes!("../../../../fixtures/agent-generated/openpyxl.xlsx").to_vec(),
        );
        h.open_document("openpyxl.xlsx").expect("open");
        h.set_read_only(false);
        h.apply_edit(
            r#"{"command":"applyStyle","sheet":0,"range":"A1:A2","patch":{"font":{"bold":true}}}"#,
        )
        .expect("bold");
        let v = host_json(
            &mut h,
            "host-range",
            r#"{"address":"Summary!A1:B3","styles":true}"#,
        );
        let table = v["styleTable"].as_array().expect("styleTable");
        let style = |r: usize, c: usize| &table[v["styles"][r][c].as_u64().expect("slot") as usize];
        assert_eq!(style(0, 0)["font"]["bold"], true, "{v}");
        assert_eq!(style(1, 0)["font"]["bold"], true, "{v}");
        assert_ne!(style(2, 1)["font"]["bold"], true, "{v}");
        assert!(table.len() < 6, "{v}");
        assert_ne!(v["styles"][0][0], 0, "slot 0 is the default style: {v}");
        assert!(
            host_json(&mut h, "host-range", r#"{"address":"Summary!A1"}"#)
                .get("styles")
                .is_none()
        );
    }

    #[test]
    fn catches_host_range_big_read_not_chunked() {
        // Catches: a huge getRange() reading unbounded cells instead of truncating with nextRange (#630).
        let mut h = Handle::new(include_bytes!("../../../../demo/samples/sample.xlsx").to_vec());
        h.open_document("sample.xlsx").expect("open");
        let v = host_json(&mut h, "host-range", r#"{"address":"A1:Z5000"}"#);
        assert_eq!(v["truncated"], true);
        assert_eq!(
            v["nextRange"].as_str().expect("next"),
            format!("A{}:Z5000", v["rows"].as_u64().expect("rows") + 1)
        );
    }

    #[test]
    fn catches_host_content_pptx_missing_title_shapes_or_notes() {
        // Catches: pptx getContent() without slide title, shape ids or speaker notes (#630).
        let mut h = Handle::new(
            include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx").to_vec(),
        );
        h.open_document("python-pptx.pptx").expect("open");
        let v = host_json(&mut h, "host-content", "");
        assert_eq!(v["slides"][0]["title"], "Agent fixture");
        let shapes = v["slides"][0]["shapes"].as_array().expect("shapes");
        assert!(shapes.iter().any(|s| s["text"]
            .as_str()
            .is_some_and(|t| t.contains("First bullet"))));
        let id = shapes[0]["id"].as_str().expect("id");
        let sel = host_json(&mut h, "host-selection", id);
        assert_eq!(sel["shapeId"], id);
    }

    #[test]
    fn catches_host_content_pptx_omitting_textless_shapes_added_in_the_session() {
        // Catches: pptx getContent() listing only shapes with text, so an inserted picture (and table) is missing, or undo/redo/delete leaving the list out of step (#1220).
        let mut h = Handle::new(
            include_bytes!("../../../../fixtures/generated/pptx/slides_10.pptx").to_vec(),
        );
        h.open_document("slides.pptx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        let shapes = |h: &mut Handle| -> Vec<serde_json::Value> {
            host_json(h, "host-content", "")["slides"][0]["shapes"]
                .as_array()
                .expect("shapes")
                .clone()
        };
        let pictures = |s: &[serde_json::Value]| -> Vec<serde_json::Value> {
            s.iter()
                .filter(|v| v["type"] == "picture")
                .cloned()
                .collect()
        };
        let before = shapes(&mut h);
        let png = nitro_xml_pptx::edit::picture::encode_base64(
            nitro_xml_pptx::edit::picture::INSERTED_PNG,
        );
        h.apply_edit(&format!(
            r#"{{"command":"insert.picture","data":"{png}","x":300,"y":200}}"#
        ))
        .expect("picture");
        let after = shapes(&mut h);
        assert_eq!(after.len(), before.len() + 1, "inserted picture not listed");
        let last = after.last().expect("last");
        // The new shape is on top, and its id is one getSelection() resolves.
        let id = last["id"].as_str().expect("id").to_owned();
        assert!(id.contains("-pic-"), "{id}");
        assert_eq!(host_json(&mut h, "host-selection", &id)["shapeId"], id);
        assert_eq!(last["type"], "picture");
        assert_eq!(last["text"], "");
        assert!(last["name"]
            .as_str()
            .is_some_and(|n| n.starts_with("Picture")));
        let (w, hh) = (
            last["frame"]["width"].as_f64().expect("w"),
            last["frame"]["height"].as_f64().expect("h"),
        );
        assert!(w > 0.0 && hh > 0.0, "picture frame is empty: {last}");
        assert!((last["frame"]["x"].as_f64().expect("x") + w / 2.0 - 300.0).abs() < 1.0);

        // Duplicate lists the copy; delete removes the selected copy again.
        h.shell_action("cmd", "home.duplicate").expect("duplicate");
        assert_eq!(pictures(&shapes(&mut h)).len(), pictures(&after).len() + 1);
        h.shell_action("cmd", "home.delete").expect("delete");
        assert_eq!(shapes(&mut h), after, "delete left the copy listed");

        // Other session-added shapes are listed too.
        for cmd in ["insert.shape", "insert.text-box", "insert.table"] {
            let n = shapes(&mut h).len();
            h.shell_action("cmd", cmd).expect(cmd);
            assert_eq!(shapes(&mut h).len(), n + 1, "{cmd} not listed");
        }
        // Undo the three inserts.
        for _ in 0..3 {
            h.shell_action("cmd", "edit.undo").expect("undo");
        }
        assert_eq!(shapes(&mut h), after);
        // Undo the delete, the duplicate and the insert.
        for _ in 0..3 {
            h.shell_action("cmd", "edit.undo").expect("undo");
        }
        assert_eq!(shapes(&mut h), before, "undo left the picture listed");
        // Redo the insert only: the picture is back, the duplicate is not.
        h.shell_action("cmd", "edit.redo").expect("redo");
        assert_eq!(shapes(&mut h), after, "redo did not bring the picture back");
    }

    #[test]
    fn catches_host_reads_missing_unsaved_edits_or_moving_selection() {
        // Catches: getContent()/getRange() reading the opened bytes instead of the edited model, or a read moving the selection (#630).
        let editable = |bytes: &[u8], name: &str| {
            let mut h = Handle::new(bytes.to_vec());
            h.open_document(name).expect("open");
            h.load_editor_chrome();
            h.set_read_only(false);
            h
        };
        let mut x = editable(
            include_bytes!("../../../../fixtures/agent-generated/openpyxl.xlsx"),
            "openpyxl.xlsx",
        );
        x.apply_edit(
            r#"{"command":"setCellInput","sheet":1,"row":0,"col":0,"text":"EDITED-CELL"}"#,
        )
        .expect("edit");
        let selection = host_json(&mut x, "ui", "")["ui"]["selection"].clone();
        let sheet = host_json(&mut x, "host-content", "")["sheets"][1]["name"]
            .as_str()
            .expect("sheet name")
            .to_string();
        let v = host_json(
            &mut x,
            "host-range",
            &format!(r#"{{"address":"'{sheet}'!A1:A1"}}"#),
        );
        assert_eq!(v["values"][0][0], "EDITED-CELL");
        assert_eq!(host_json(&mut x, "ui", "")["ui"]["selection"], selection);

        let mut p = editable(
            include_bytes!("../../../../fixtures/generated/pptx/slides_10.pptx"),
            "slides.pptx",
        );
        p.apply_edit(
            r#"{"command":"setShapeText","slideIndex":0,"elementIndex":0,"text":"EDITED-SHAPE"}"#,
        )
        .expect("edit");
        let v = host_json(&mut p, "host-content", "");
        assert!(v.to_string().contains("EDITED-SHAPE"), "{}", v["slides"][0]);

        let mut d = editable(
            include_bytes!("../../../../fixtures/generated/docx/pages_10.docx"),
            "pages.docx",
        );
        d.apply_edit(r#"{"command":"insertText","blockIndex":0,"offset":0,"text":"EDITED-PARA "}"#)
            .expect("edit");
        let v = host_json(&mut d, "host-content", "");
        assert!(
            v["blocks"][0]["text"]
                .as_str()
                .is_some_and(|t| t.starts_with("EDITED-PARA ")),
            "{}",
            v["blocks"][0]
        );
    }

    #[test]
    fn catches_docx_para_ids_missing_from_content_edits_or_edit_list() {
        // Catches: getContent() without stable paraIds, applyEdit ignoring `paraId`, or
        // getEditList() naming paragraphs by position instead of id (#698).
        let mut d = Handle::new(
            include_bytes!("../../../../fixtures/generated/docx/pages_10.docx").to_vec(),
        );
        d.open_document("pages.docx").expect("open");
        d.load_editor_chrome();
        d.set_read_only(false);
        let none = host_json(&mut d, "host-edits", "");
        assert_eq!(none["edits"].as_array().map(Vec::len), Some(0), "{none}");
        let v = host_json(&mut d, "host-content", "");
        let paras: Vec<&serde_json::Value> = v["blocks"]
            .as_array()
            .expect("blocks")
            .iter()
            .filter(|b| b["type"] == "paragraph")
            .collect();
        let target = paras
            .iter()
            .find(|b| b["text"].as_str().is_some_and(|t| t.starts_with("Page 3")))
            .expect("page 3 paragraph");
        let pid = target["paraId"].as_str().expect("paraId").to_owned();
        d.apply_edit(&format!(
            r#"{{"command":"insertText","paraId":"{pid}","offset":0,"text":"BY-ID "}}"#
        ))
        .expect("edit by paraId");
        let v = host_json(&mut d, "host-content", "");
        let hit = v["blocks"]
            .as_array()
            .expect("blocks")
            .iter()
            .find(|b| b["paraId"] == pid.as_str())
            .expect("same id after the edit");
        assert!(
            hit["text"]
                .as_str()
                .is_some_and(|t| t.starts_with("BY-ID Page 3")),
            "{hit}"
        );
        let list = host_json(&mut d, "host-edits", "");
        assert_eq!(list["edits"][0]["op"], "setText", "{list}");
        assert_eq!(list["edits"][0]["paraId"], pid.as_str(), "{list}");
        assert_eq!(list["edits"].as_array().map(Vec::len), Some(1), "{list}");
    }

    /// Open one format's state without the Handle. The Handle openers surface errors as
    /// `JsValue`, which cannot be constructed on a native target — a cancelled native
    /// open would abort inside `JsValue::from` instead of returning `Err`. The state
    /// openers return `Result<_, String>`, so the abort is observable natively.
    fn open_state(bytes: &[u8], name: &str) -> Result<(), String> {
        match name.rsplit('.').next() {
            Some("xlsx") => {
                crate::xlsx::XlsxState::open(std::sync::Arc::<[u8]>::from(bytes)).map(|_| ())
            }
            Some("pptx") => {
                crate::pptx::PptxState::open(std::sync::Arc::<[u8]>::from(bytes)).map(|_| ())
            }
            _ => crate::docx::DocxState::open(bytes).map(|_| ()),
        }
    }

    /// Full-run checkpoint count, then a run cancelled after `n`; returns (full, cancelled).
    /// Note: the state openers are driven directly (see `open_state`), because the Handle
    /// openers' `JsValue` errors are unrepresentable natively. The per-format early-stop
    /// claim lives in the state openers (docx body blocks, xlsx inflate chunks, pptx part
    /// loads); the `JsValue` surfacing is pinned by
    /// `catches_aborted_message_classified_as_generic_open_failure` and by the browser run
    /// of this suite (wasm.sh).
    fn checkpoints_full_vs_cancelled(bytes: &[u8], name: &str, n: u32) -> (u32, u32) {
        use nitro_xml::opc::cancel;
        cancel::clear();
        open_state(bytes, name).expect("uncancelled open");
        let full = cancel::checkpoints_seen();
        cancel::clear();
        cancel::request_after(n);
        let r = open_state(bytes, name);
        assert!(
            r.is_err(),
            "{name} must fail when cancelled after {n} checkpoints"
        );
        (full, cancel::checkpoints_seen())
    }

    #[test]
    fn catches_docx_cancel_mid_parse_still_walking_every_block() {
        // Catches: a cancel raised mid-parse being ignored so docx keeps parsing every body block.
        let bytes = include_bytes!("../../../../fixtures/generated/docx/pages_100.docx");
        let (full, cancelled) = checkpoints_full_vs_cancelled(bytes, "p.docx", 12);
        assert!(cancelled < full, "cancelled {cancelled} vs full {full}");
    }

    #[test]
    fn catches_xlsx_cancel_mid_stream_still_inflating_every_chunk() {
        // Catches: a cancel raised during the sheet stream being ignored so xlsx inflates every chunk.
        let bytes = include_bytes!("../../../../fixtures/generated/xlsx/cells_100k.xlsx");
        let (full, cancelled) = checkpoints_full_vs_cancelled(bytes, "c.xlsx", 4);
        assert!(cancelled < full, "cancelled {cancelled} vs full {full}");
    }

    #[test]
    fn catches_pptx_cancel_mid_open_still_loading_every_part() {
        // Catches: a cancel raised mid-open being ignored so pptx keeps loading slide and theme parts.
        let bytes = include_bytes!("../../../../fixtures/generated/pptx/slides_50.pptx");
        let (full, cancelled) = checkpoints_full_vs_cancelled(bytes, "s.pptx", 3);
        assert!(cancelled < full, "cancelled {cancelled} vs full {full}");
    }

    #[test]
    fn catches_cancel_before_open_starts_not_reported_per_format() {
        // Catches: a flag raised before open being ignored (or cleared too late) for any format.
        for (bytes, name) in [
            (
                &include_bytes!("../../../../fixtures/generated/docx/pages_10.docx")[..],
                "a.docx",
            ),
            (
                &include_bytes!("../../../../demo/samples/sample.xlsx")[..],
                "a.xlsx",
            ),
            (
                &include_bytes!("../../../../demo/samples/deck.pptx")[..],
                "a.pptx",
            ),
        ] {
            nitro_xml::opc::cancel::clear();
            nitro_xml::opc::cancel::request();
            let r = open_state(bytes, name);
            // The "aborted" code for this exact failure is proven by
            // catches_aborted_message_classified_as_generic_open_failure.
            assert!(r.is_err(), "{name} must fail when cancelled before open");
        }
        nitro_xml::opc::cancel::clear();
    }

    #[test]
    fn catches_open_document_not_clearing_a_stale_cancel() {
        // Catches: a cancel from a previous open making every later open fail as aborted.
        nitro_xml::opc::cancel::request();
        let mut h = Handle::new(
            include_bytes!("../../../../fixtures/generated/docx/pages_10.docx").to_vec(),
        );
        h.open_document("a.docx")
            .expect("stale flag must be cleared");
    }

    #[test]
    fn catches_aborted_message_classified_as_generic_open_failure() {
        // Catches: classify_open_error mapping the aborted message to open_failed.
        assert_eq!(classify_open_error("aborted: open cancelled"), "aborted");
        // Same check on the exact string the cancel checkpoint produces, so the
        // Handle-level tests above (which can only assert failure, not the code,
        // because a JsValue error cannot be unwrapped in a native test) still pin
        // the "aborted" code end to end.
        assert_eq!(
            classify_open_error(&nitro_xml::opc::opc::OpcError::Aborted.to_string()),
            "aborted"
        );
    }
}
