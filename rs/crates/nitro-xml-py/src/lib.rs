// SPDX-License-Identifier: MIT
//! PyO3 bindings: open OOXML packages, read cell/text, xlsx data API (sheets, ranges, streaming
//! rows, CSV), lossless save.

#![allow(clippy::useless_conversion)] // PyO3 `PyResult<T>` vs `Result<T, PyErr>` in exported signatures.

use nitro_xml_docx::{save_docx, DocxEditor};
use nitro_xml_opc::zip::{Bytes, RangeSource, ZipError};
use nitro_xml_pptx::edit::host::EditableElement;
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_xlsx::address::parse_address;
use nitro_xml_xlsx::editor::EditorSession;
use nitro_xml_xlsx::model::DumpCellValue;
use nitro_xml_xlsx::read_api::{ReadError, SheetReader, ROW_BLOCK};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyList};
use std::collections::VecDeque;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pyo3::create_exception!(
    _native,
    NitroError,
    PyValueError,
    "Failure with a stable machine-readable `code` (same tags as the JS `NitroError`)."
);

/// A `NitroError` whose `.code` attribute carries `code`.
fn nitro_err(code: &str, message: impl Into<String>) -> PyErr {
    let message = message.into();
    Python::attach(|py| {
        let err = NitroError::new_err(message);
        // Setting an attribute on a fresh exception instance cannot fail.
        err.value(py)
            .setattr("code", code)
            .expect("set NitroError.code");
        err
    })
}

fn py_value_err(message: String) -> PyErr {
    let code = if message.starts_with("bad cell address") {
        "bad_range"
    } else if message.contains("only supported for") || message.starts_with("unsupported extension")
    {
        "unsupported_format"
    } else {
        ReadError::from_open(message.clone()).code
    };
    nitro_err(code, message)
}

fn read_err(e: ReadError) -> PyErr {
    nitro_err(e.code, e.message)
}

/// Positional-read source over a file: each read is one `pread`, the file is never loaded whole.
struct FileSource {
    file: File,
    len: u64,
}

impl FileSource {
    fn open(path: &Path) -> std::io::Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Self { file, len })
    }
}

impl RangeSource for FileSource {
    fn len(&self) -> Result<u64, ZipError> {
        Ok(self.len)
    }

    fn read_at(&self, off: u64, len: u32) -> Result<Bytes, ZipError> {
        let mut buf = vec![0u8; len as usize];
        #[cfg(unix)]
        std::os::unix::fs::FileExt::read_exact_at(&self.file, &mut buf, off)
            .map_err(|e| ZipError::SourceRead(e.to_string()))?;
        #[cfg(windows)]
        {
            let mut done = 0usize;
            while done < buf.len() {
                let n = std::os::windows::fs::FileExt::seek_read(
                    &self.file,
                    &mut buf[done..],
                    off + done as u64,
                )
                .map_err(|e| ZipError::SourceRead(e.to_string()))?;
                if n == 0 {
                    return Err(ZipError::SourceRead(format!(
                        "range {off}+{len} is outside the source"
                    )));
                }
                done += n;
            }
        }
        Ok(buf)
    }
}

fn value_to_py(py: Python<'_>, v: &DumpCellValue) -> PyResult<Py<PyAny>> {
    Ok(match v {
        DumpCellValue::Null => py.None(),
        DumpCellValue::Number(n) => number_to_py(py, *n),
        DumpCellValue::NumberRaw(raw) => match raw.parse::<f64>() {
            Ok(n) => number_to_py(py, n),
            Err(_) => raw.into_pyobject(py)?.into_any().unbind(),
        },
        DumpCellValue::String(s) | DumpCellValue::Error(s) => {
            s.into_pyobject(py)?.into_any().unbind()
        }
        DumpCellValue::Bool(b) => b.into_pyobject(py)?.to_owned().into_any().unbind(),
    })
}

fn number_to_py(py: Python<'_>, n: f64) -> Py<PyAny> {
    // Whole numbers inside the exactly-representable range read back as `int`.
    if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        (n as i64)
            .into_pyobject(py)
            .expect("i64")
            .into_any()
            .unbind()
    } else {
        n.into_pyobject(py).expect("f64").into_any().unbind()
    }
}

fn csv_field(v: &DumpCellValue) -> String {
    let text = match v {
        DumpCellValue::Null => return String::new(),
        DumpCellValue::Number(n) => {
            if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
                format!("{}", *n as i64)
            } else {
                format!("{n}")
            }
        }
        DumpCellValue::NumberRaw(raw) => raw.to_string(),
        DumpCellValue::String(s) | DumpCellValue::Error(s) => s.to_string(),
        DumpCellValue::Bool(true) => "TRUE".into(),
        DumpCellValue::Bool(false) => "FALSE".into(),
    };
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OfficeFormat {
    Xlsx,
    Docx,
    Pptx,
}

fn format_from_name(name: &str) -> Result<OfficeFormat, String> {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "xlsx" | "xlsm" | "xltx" | "xltm" => Ok(OfficeFormat::Xlsx),
        "docx" | "docm" | "dotx" | "dotm" => Ok(OfficeFormat::Docx),
        "pptx" | "pptm" | "potx" | "potm" => Ok(OfficeFormat::Pptx),
        _ => Err(format!("unsupported extension in name: {name}")),
    }
}

fn paragraph_plain_text(block: &serde_json::Value) -> String {
    block
        .get("runs")
        .and_then(|r| r.as_array())
        .map(|rs| {
            rs.iter()
                .map(|r| r.get("text").and_then(|t| t.as_str()).unwrap_or(""))
                .collect::<String>()
        })
        .unwrap_or_default()
}

fn format_label(fmt: OfficeFormat) -> &'static str {
    match fmt {
        OfficeFormat::Xlsx => "xlsx",
        OfficeFormat::Docx => "docx",
        OfficeFormat::Pptx => "pptx",
    }
}

enum DocumentState {
    Xlsx(Box<EditorSession>),
    Docx(Box<DocxEditor>),
    Pptx(Box<PptxEditor>),
}

impl DocumentState {
    fn format(&self) -> OfficeFormat {
        match self {
            DocumentState::Xlsx(_) => OfficeFormat::Xlsx,
            DocumentState::Docx(_) => OfficeFormat::Docx,
            DocumentState::Pptx(_) => OfficeFormat::Pptx,
        }
    }

    fn open(bytes: Vec<u8>, fmt: OfficeFormat) -> Result<Self, String> {
        match fmt {
            OfficeFormat::Xlsx => {
                EditorSession::open(&bytes).map(|s| DocumentState::Xlsx(Box::new(s)))
            }
            OfficeFormat::Docx => {
                DocxEditor::open(&bytes).map(|s| DocumentState::Docx(Box::new(s)))
            }
            OfficeFormat::Pptx => {
                PptxEditor::open(&bytes).map(|s| DocumentState::Pptx(Box::new(s)))
            }
        }
    }

    fn save_xlsx_docx(&self, original: &[u8]) -> Result<Vec<u8>, String> {
        match self {
            DocumentState::Xlsx(session) => session.save(original),
            DocumentState::Docx(editor) => save_docx(&editor.session.host, original),
            DocumentState::Pptx(_) => unreachable!(),
        }
    }

    fn save_pptx(&mut self) -> Result<Vec<u8>, String> {
        match self {
            DocumentState::Pptx(editor) => editor.save(),
            _ => unreachable!(),
        }
    }

    fn cell_text(&self, sheet_index: u32, address: &str) -> Result<String, String> {
        let session = match self {
            DocumentState::Xlsx(s) => s,
            _ => return Err("cell_text is only supported for xlsx".into()),
        };
        let addr = parse_address(address).ok_or_else(|| format!("bad cell address: {address}"))?;
        Ok(session.input_text(sheet_index, addr.row, addr.col))
    }

    fn text(&self) -> Result<String, String> {
        match self {
            DocumentState::Docx(editor) => Ok(docx_plain_text(&editor.session.host)),
            DocumentState::Pptx(editor) => Ok(pptx_plain_text(&editor.session.host)),
            DocumentState::Xlsx(_) => Err("text() is only supported for docx and pptx".into()),
        }
    }
}

fn docx_plain_text(host: &nitro_xml_docx::edit::host::DocxHost) -> String {
    let mut lines = Vec::new();
    for block in &host.blocks {
        match block.get("type").and_then(|t| t.as_str()) {
            Some("paragraph") => {
                let t = paragraph_plain_text(block);
                if !t.is_empty() {
                    lines.push(t);
                }
            }
            Some("table") => {
                if let Some(rows) = block.get("rows").and_then(|r| r.as_array()) {
                    for row in rows {
                        if let Some(cells) = row.get("cells").and_then(|c| c.as_array()) {
                            for cell in cells {
                                if let Some(paras) =
                                    cell.get("paragraphs").and_then(|p| p.as_array())
                                {
                                    for para in paras {
                                        let t = paragraph_plain_text(para);
                                        if !t.is_empty() {
                                            lines.push(t);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    lines.join("\n")
}

fn pptx_element_text(el: &EditableElement, out: &mut Vec<String>) {
    if let Some(t) = &el.text {
        let trimmed = t.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }
    if let Some(table) = &el.table {
        for row in &table.rows {
            for cell in &row.cells {
                let trimmed = cell.text.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_string());
                }
            }
        }
    }
    for child in &el.children {
        pptx_element_text(child, out);
    }
}

fn pptx_plain_text(host: &nitro_xml_pptx::edit::host::PptxHost) -> String {
    let mut parts = Vec::new();
    for slide in &host.slides {
        for el in &slide.elements {
            pptx_element_text(el, &mut parts);
        }
    }
    parts.join("\n")
}

#[pyclass]
struct Document {
    /// Package bytes. Empty for a path-opened xlsx until a method that needs them runs.
    original: Vec<u8>,
    format: OfficeFormat,
    path: Option<PathBuf>,
    /// Editable state; built on first use for a path-opened xlsx.
    state: Option<DocumentState>,
    /// Lazy read API (xlsx only); built on first use for a bytes-opened document.
    reader: Option<SheetReader>,
}

impl Document {
    fn state(&mut self) -> PyResult<&mut DocumentState> {
        if self.state.is_none() {
            // Path-opened xlsx: the editable model needs the whole package, so this read is
            // the one place the file is loaded whole.
            let path = self
                .path
                .clone()
                .ok_or_else(|| nitro_err("open_failed", "document has neither state nor a path"))?;
            let data = std::fs::read(&path)
                .map_err(|e| nitro_err("io_error", format!("read {}: {e}", path.display())))?;
            let state = DocumentState::open(data.clone(), self.format).map_err(py_value_err)?;
            self.original = data;
            self.state = Some(state);
        }
        Ok(self.state.as_mut().expect("state just built"))
    }

    fn reader(&mut self) -> PyResult<&mut SheetReader> {
        if self.format != OfficeFormat::Xlsx {
            return Err(nitro_err(
                "unsupported_format",
                "the data API is only supported for xlsx",
            ));
        }
        if self.reader.is_none() {
            self.reader = Some(SheetReader::open_bytes(&self.original).map_err(read_err)?);
        }
        Ok(self.reader.as_mut().expect("reader just built"))
    }

    fn sheet_index(&mut self, sheet: &Bound<'_, PyAny>) -> PyResult<usize> {
        let reader = self.reader()?;
        if let Ok(name) = sheet.extract::<String>() {
            return reader.sheet_index(&name).map_err(read_err);
        }
        let idx: usize = sheet.extract().map_err(|_| {
            nitro_err(
                "bad_sheet",
                "sheet must be a name (str) or a zero-based index",
            )
        })?;
        if idx >= reader.sheets().len() {
            return Err(nitro_err(
                "sheet_not_found",
                format!("sheet index {idx} out of range"),
            ));
        }
        Ok(idx)
    }
}

#[pymethods]
#[allow(clippy::useless_conversion)] // PyO3 maps `Result<T, PyErr>` to `PyResult<T>` in signatures.
impl Document {
    #[getter]
    fn format(&self) -> &'static str {
        format_label(self.format)
    }

    fn cell_text(&mut self, sheet_index: u32, address: &str) -> PyResult<String> {
        self.state()?
            .cell_text(sheet_index, address)
            .map_err(py_value_err)
    }

    fn text(&mut self) -> PyResult<String> {
        self.state()?.text().map_err(py_value_err)
    }

    /// Sheet names in workbook order (xlsx).
    fn sheets(&mut self) -> PyResult<Vec<String>> {
        Ok(self
            .reader()?
            .sheets()
            .into_iter()
            .map(|s| s.name)
            .collect())
    }

    /// Values of an A1 range as a list of rows; empty cells are `None`, whole numbers `int`.
    fn read_range<'py>(
        &mut self,
        py: Python<'py>,
        sheet: &Bound<'py, PyAny>,
        range: &str,
    ) -> PyResult<Bound<'py, PyList>> {
        let idx = self.sheet_index(sheet)?;
        let rows = self.reader()?.read_range(idx, range).map_err(read_err)?;
        rows_to_py(py, rows.iter())
    }

    /// Stream the sheet's rows (from column A through the last used column) in blocks; the
    /// sheet is parsed one block at a time.
    fn iter_rows(slf: &Bound<'_, Self>, sheet: &Bound<'_, PyAny>) -> PyResult<RowIter> {
        let mut doc = slf.borrow_mut();
        let idx = doc.sheet_index(sheet)?;
        let dim = doc.reader()?.used_range(idx).map_err(read_err)?;
        Ok(RowIter {
            doc: slf.clone().unbind(),
            sheet: idx,
            next_row: 0,
            last_row: dim.end.row,
            last_col: dim.end.col,
            buf: VecDeque::new(),
        })
    }

    #[allow(clippy::wrong_self_convention)] // `to_csv` writes a file; the name is the public API.
    /// Write the sheet as RFC 4180 CSV (UTF-8, `\n` line ends), one block at a time.
    fn to_csv(&mut self, sheet: &Bound<'_, PyAny>, path: &str) -> PyResult<()> {
        let idx = self.sheet_index(sheet)?;
        let reader = self.reader()?;
        let dim = reader.used_range(idx).map_err(read_err)?;
        let file =
            File::create(path).map_err(|e| nitro_err("io_error", format!("create {path}: {e}")))?;
        let mut out = std::io::BufWriter::new(file);
        let io = |e: std::io::Error| nitro_err("io_error", format!("write {path}: {e}"));
        let mut r0 = 0u32;
        while r0 <= dim.end.row {
            let r1 = r0.saturating_add(ROW_BLOCK - 1).min(dim.end.row);
            for (_, row) in reader
                .read_block(idx, r0, r1, dim.end.col)
                .map_err(read_err)?
            {
                let line: Vec<String> = row.iter().map(csv_field).collect();
                writeln!(out, "{}", line.join(",")).map_err(io)?;
            }
            r0 = r1 + 1;
        }
        out.flush().map_err(io)
    }

    /// Debug counter: `<row>` elements the lazy parser has visited for `sheet` in its last
    /// parse. Streaming reads keep this below the sheet's row count until the end.
    fn debug_rows_parsed(&mut self, sheet: &Bound<'_, PyAny>) -> PyResult<u32> {
        let idx = self.sheet_index(sheet)?;
        Ok(self.reader()?.rows_parsed(idx))
    }

    fn save<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let format = self.format;
        self.state()?;
        let state = self.state.as_mut().expect("state built");
        let out = match state.format() {
            OfficeFormat::Pptx => state.save_pptx(),
            _ => state.save_xlsx_docx(&self.original),
        }
        .map_err(py_value_err)?;
        if matches!(format, OfficeFormat::Pptx) {
            self.original = out.clone();
        }
        Ok(PyBytes::new(py, &out))
    }
}

fn rows_to_py<'a, 'py>(
    py: Python<'py>,
    rows: impl Iterator<Item = &'a Vec<DumpCellValue>>,
) -> PyResult<Bound<'py, PyList>> {
    let out = PyList::empty(py);
    for row in rows {
        out.append(row_to_py(py, row)?)?;
    }
    Ok(out)
}

fn row_to_py<'py>(py: Python<'py>, row: &[DumpCellValue]) -> PyResult<Bound<'py, PyList>> {
    let list = PyList::empty(py);
    for v in row {
        list.append(value_to_py(py, v)?)?;
    }
    Ok(list)
}

/// Iterator over a sheet's rows; fetches `ROW_BLOCK` rows at a time.
#[pyclass]
struct RowIter {
    doc: Py<Document>,
    sheet: usize,
    next_row: u32,
    last_row: u32,
    last_col: u32,
    buf: VecDeque<Vec<DumpCellValue>>,
}

#[pymethods]
impl RowIter {
    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__<'py>(&mut self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyList>>> {
        if self.buf.is_empty() {
            if self.next_row > self.last_row {
                return Ok(None);
            }
            let r1 = self
                .next_row
                .saturating_add(ROW_BLOCK - 1)
                .min(self.last_row);
            let mut doc = self.doc.bind(py).borrow_mut();
            let block = doc
                .reader()?
                .read_block(self.sheet, self.next_row, r1, self.last_col)
                .map_err(read_err)?;
            self.buf.extend(block.into_iter().map(|(_, row)| row));
            self.next_row = r1 + 1;
        }
        match self.buf.pop_front() {
            Some(row) => Ok(Some(row_to_py(py, &row)?)),
            None => Ok(None),
        }
    }
}

fn open_bytes_impl(data: Vec<u8>, name: &str) -> PyResult<Document> {
    let format = format_from_name(name).map_err(py_value_err)?;
    let state = DocumentState::open(data.clone(), format).map_err(py_value_err)?;
    Ok(Document {
        original: data,
        format,
        path: None,
        state: Some(state),
        reader: None,
    })
}

#[allow(clippy::useless_conversion)]
#[pyfunction]
fn open_bytes(data: &[u8], name: &str) -> PyResult<Document> {
    open_bytes_impl(data.to_vec(), name)
}

/// Open a file. An xlsx is opened through positional reads (end-of-file directory plus the
/// parts a read touches); other formats read the file whole.
#[allow(clippy::useless_conversion)]
#[pyfunction]
fn open_path(path: &str) -> PyResult<Document> {
    let name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path);
    let format = format_from_name(name).map_err(py_value_err)?;
    if format != OfficeFormat::Xlsx {
        let data =
            std::fs::read(path).map_err(|e| nitro_err("io_error", format!("read {path}: {e}")))?;
        let mut doc = open_bytes_impl(data, name)?;
        doc.path = Some(PathBuf::from(path));
        return Ok(doc);
    }
    let source = FileSource::open(Path::new(path))
        .map_err(|e| nitro_err("io_error", format!("read {path}: {e}")))?;
    let reader = SheetReader::open_range(Arc::new(source)).map_err(read_err)?;
    Ok(Document {
        original: Vec::new(),
        format,
        path: Some(PathBuf::from(path)),
        state: None,
        reader: Some(reader),
    })
}

/// Three-way merge of two edited copies of one workbook (#698): `base` is the revision both
/// started from, `mine` this side's edits, `theirs` the newer revision in storage. Returns the
/// merged file and the JSON report (conflicts, changes it could not carry over).
#[allow(clippy::useless_conversion)]
#[pyfunction]
#[pyo3(signature = (base, mine, theirs, prefer = "theirs"))]
fn merge_xlsx<'py>(
    py: Python<'py>,
    base: &[u8],
    mine: &[u8],
    theirs: &[u8],
    prefer: &str,
) -> PyResult<(Bound<'py, PyBytes>, String)> {
    use nitro_xml_xlsx::edit::merge3::{merge3, MergeOptions, Prefer};
    let prefer = Prefer::parse(prefer).map_err(|e| nitro_err("bad_argument", e))?;
    let out = py
        .detach(|| merge3(base, mine, theirs, &MergeOptions { prefer }))
        .map_err(|e| nitro_err("merge_failed", e))?;
    Ok((PyBytes::new(py, &out.bytes), out.report.to_string()))
}

/// Three-way merge of two edited copies of one Word document (#698), matched by paragraph id.
/// Same arguments and result as `merge_xlsx`.
#[allow(clippy::useless_conversion)]
#[pyfunction]
#[pyo3(signature = (base, mine, theirs, prefer = "theirs"))]
fn merge_docx<'py>(
    py: Python<'py>,
    base: &[u8],
    mine: &[u8],
    theirs: &[u8],
    prefer: &str,
) -> PyResult<(Bound<'py, PyBytes>, String)> {
    use nitro_xml_docx::merge3::{merge3, MergeOptions, Prefer};
    let prefer = Prefer::parse(prefer).map_err(|e| nitro_err("bad_argument", e))?;
    let out = py
        .detach(|| merge3(base, mine, theirs, &MergeOptions { prefer }))
        .map_err(|e| nitro_err("merge_failed", e))?;
    Ok((PyBytes::new(py, &out.bytes), out.report.to_string()))
}

/// Three-way merge of two edited copies of one PowerPoint deck (#698), matched by slide id and
/// shape id. Same arguments and result as `merge_xlsx`.
#[allow(clippy::useless_conversion)]
#[pyfunction]
#[pyo3(signature = (base, mine, theirs, prefer = "theirs"))]
fn merge_pptx<'py>(
    py: Python<'py>,
    base: &[u8],
    mine: &[u8],
    theirs: &[u8],
    prefer: &str,
) -> PyResult<(Bound<'py, PyBytes>, String)> {
    use nitro_xml_pptx::merge3::{merge3, MergeOptions, Prefer};
    let prefer = Prefer::parse(prefer).map_err(|e| nitro_err("bad_argument", e))?;
    let out = py
        .detach(|| merge3(base, mine, theirs, &MergeOptions { prefer }))
        .map_err(|e| nitro_err("merge_failed", e))?;
    Ok((PyBytes::new(py, &out.bytes), out.report.to_string()))
}

#[pymodule(name = "_native")]
fn nitro_xml_native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Document>()?;
    m.add_class::<RowIter>()?;
    m.add("NitroError", m.py().get_type::<NitroError>())?;
    m.add_function(wrap_pyfunction!(open_bytes, m)?)?;
    m.add_function(wrap_pyfunction!(open_path, m)?)?;
    m.add_function(wrap_pyfunction!(merge_xlsx, m)?)?;
    m.add_function(wrap_pyfunction!(merge_docx, m)?)?;
    m.add_function(wrap_pyfunction!(merge_pptx, m)?)?;
    Ok(())
}
