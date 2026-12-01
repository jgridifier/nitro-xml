// SPDX-License-Identifier: MIT
//! Streaming `.xlsx` sheet → RFC 4180 CSV (#744).
//!
//! The worksheet part is inflated in chunks ([`nitro_xml_opc::opc::Package::stream_part`]) and
//! parsed one `<row>` at a time, so memory is the parsed shared-string table plus one row and one
//! output buffer, independent of the sheet's row count. Output goes to any [`std::io::Write`]
//! sink in [`CHUNK_BYTES`]-sized writes.
//!
//! Semantics (raw values only; number formats are not rendered, see #744 out of scope):
//! - Numbers are emitted as the text stored in the file's `<v>`; booleans as `TRUE`/`FALSE`;
//!   errors as their code (`#N/A`); shared, inline and formula strings as their text.
//! - Cells whose style's number format is a date/time format are emitted as ISO 8601 using the
//!   workbook's date system (1900 or 1904): `YYYY-MM-DD`, `YYYY-MM-DDTHH:MM:SS[.mmm]`, or
//!   `HH:MM:SS` for serials below 1 (except serial 0 in the 1904 system, which is 1904-01-01). Out-of-range serials stay raw numbers.
//! - Formula cells emit the cached `<v>`; a formula with no cached value is an empty field.
//! - A merged range emits its value in the top-left cell only; other cells in it are empty.
//! - Rows start at A1 so CSV line N is sheet row N. Each line ends after its last non-empty
//!   field (no padding), blank rows between data rows are kept as empty lines, and trailing
//!   blank rows are not written. Lines end in CRLF.
//! - Fields containing `,`, `"`, CR or LF are quoted with `"` doubled.

use std::io::Write;

use nitro_xml_opc::opc::Package;
use quick_xml::escape::resolve_xml_entity;
use quick_xml::events::Event;
use quick_xml::reader::Reader;

use crate::address::{parse_address, parse_range};
use crate::model::CellRange;
use crate::numfmt::{is_date_format, serial_to_date, UtcDateTime};
use crate::workbook::load_workbook_meta;

/// Size of each write to the sink.
pub const CHUNK_BYTES: usize = 64 * 1024;

/// Largest prelude (everything before `<sheetData>`) we buffer while looking for the first row.
const MAX_PRELUDE_BYTES: usize = 16 * 1024 * 1024;
/// Largest single `<row>` element we buffer.
const MAX_ROW_BYTES: usize = 64 * 1024 * 1024;

/// Which sheet to export.
#[derive(Debug, Clone, Copy)]
pub enum SheetSelector<'a> {
    /// Zero-based position in the workbook's sheet order.
    Index(usize),
    /// Sheet name, matched exactly.
    Name(&'a str),
}

/// What an export wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CsvStats {
    /// Lines written (including blank lines between data rows).
    pub rows: u64,
    /// Non-empty fields written.
    pub fields: u64,
    /// Bytes written to the sink.
    pub bytes: u64,
}

/// Export failure. `code()` is the stable string the Node layer maps onto `NitroError.code`.
#[derive(Debug)]
pub enum CsvError {
    /// Workbook / package could not be read.
    Workbook(String),
    /// No sheet matches the selector.
    SheetNotFound(String),
    /// The sheet exists but is not a worksheet (chart sheet, dialog sheet, missing part).
    NotWorksheet(String),
    /// The worksheet part is malformed or violates a streaming precondition.
    Xml(String),
    /// The sink rejected a write.
    Io(std::io::Error),
}

impl CsvError {
    pub fn code(&self) -> &'static str {
        match self {
            CsvError::Workbook(_) => "invalid-workbook",
            CsvError::SheetNotFound(_) => "sheet-not-found",
            CsvError::NotWorksheet(_) => "not-a-worksheet",
            CsvError::Xml(_) => "invalid-sheet-xml",
            CsvError::Io(_) => "sink-error",
        }
    }
}

impl std::fmt::Display for CsvError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CsvError::Workbook(m)
            | CsvError::SheetNotFound(m)
            | CsvError::NotWorksheet(m)
            | CsvError::Xml(m) => f.write_str(m),
            CsvError::Io(e) => write!(f, "csv sink write failed: {e}"),
        }
    }
}

impl std::error::Error for CsvError {}

impl From<std::io::Error> for CsvError {
    fn from(e: std::io::Error) -> Self {
        CsvError::Io(e)
    }
}

/// Everything resolved before the first row: the exporter state and the worksheet part name.
fn prepare<'b>(
    bytes: &'b [u8],
    sheet: SheetSelector<'_>,
) -> Result<(Exporter, String, Package<'b>), CsvError> {
    let mut meta = load_workbook_meta(bytes).map_err(CsvError::Workbook)?;
    let stub = match sheet {
        SheetSelector::Index(i) => meta
            .sheets
            .get(i)
            .ok_or_else(|| CsvError::SheetNotFound(format!("sheet index {i} out of range")))?,
        SheetSelector::Name(n) => meta
            .sheets
            .iter()
            .find(|s| s.name == n)
            .ok_or_else(|| CsvError::SheetNotFound(format!("no sheet named \"{n}\"")))?,
    };
    let part = stub.part_name.clone().ok_or_else(|| {
        CsvError::NotWorksheet(format!("sheet \"{}\" has no worksheet part", stub.name))
    })?;
    let mut pkg = Package::open(bytes).map_err(|e| CsvError::Workbook(e.to_string()))?;

    let merges = collect_merges(&mut pkg, &part)?;

    // One flag per cell-style index (`s` attribute), so a cell is classified without touching
    // the format string.
    let date_style: Vec<bool> = meta
        .xf_map
        .iter()
        .map(|&style| {
            meta.styles
                .get(style as usize)
                .is_some_and(|s| is_date_format(&s.num_fmt))
        })
        .collect();

    let ex = Exporter {
        sst: std::mem::take(&mut meta.shared_strings),
        date_style,
        date1904: meta.date1904,
        merges,
        merge_next: 0,
        merge_active: Vec::new(),
        out: Vec::with_capacity(CHUNK_BYTES + 4096),
        stats: CsvStats::default(),
        next_row: 0,
        prev_row: None,
        fields: Vec::new(),
        nfields: 0,
        cur_row: 0,
        buf: Vec::new(),
        row_tag: None,
        done: false,
    };
    Ok((ex, part, pkg))
}

/// Convert one sheet of the `.xlsx` in `bytes` to CSV, writing to `sink`.
///
/// Push model: the sheet is inflated straight out of `bytes` (no copy) and `sink` receives
/// writes of about [`CHUNK_BYTES`]. For a pull model with caller-controlled pacing use
/// [`CsvSession`].
pub fn export_sheet_csv<W: Write>(
    bytes: &[u8],
    sheet: SheetSelector<'_>,
    sink: &mut W,
) -> Result<CsvStats, CsvError> {
    let (mut ex, part, mut pkg) = prepare(bytes, sheet)?;
    let mut failure: Option<CsvError> = None;
    let r = pkg.stream_part(&part, |chunk| {
        let step = ex.feed(chunk).and_then(|()| {
            if ex.out.len() >= CHUNK_BYTES {
                ex.write_out(sink)
            } else {
                Ok(())
            }
        });
        match step {
            Ok(()) => true,
            Err(e) => {
                failure = Some(e);
                false
            }
        }
    });
    if let Some(e) = failure {
        return Err(e);
    }
    r.map_err(|e| CsvError::Workbook(e.to_string()))?
        .ok_or_else(|| CsvError::NotWorksheet(format!("worksheet part {part} is missing")))?;
    ex.end()?;
    ex.write_out(sink)?;
    sink.flush()?;
    Ok(ex.stats)
}

/// Pull-model export: the caller asks for one chunk at a time, so a slow consumer simply stops
/// asking and nothing is inflated or parsed in the meantime (this is how the Node `Readable`
/// honours backpressure). Memory is the input bytes, the parsed shared strings, one inflate
/// buffer and one output chunk.
pub struct CsvSession {
    bytes: Vec<u8>,
    ex: Exporter,
    inflater: nitro_xml_opc::zip::PartInflater,
    scratch: Vec<u8>,
    inflated_all: bool,
    ended: bool,
}

impl CsvSession {
    pub fn open(bytes: Vec<u8>, sheet: SheetSelector<'_>) -> Result<Self, CsvError> {
        let (ex, part, mut pkg) = prepare(&bytes, sheet)?;
        let inflater = pkg
            .part_inflater(&part)
            .map_err(|e| CsvError::Workbook(e.to_string()))?
            .ok_or_else(|| CsvError::NotWorksheet(format!("worksheet part {part} is missing")))?;
        drop(pkg);
        Ok(Self {
            bytes,
            ex,
            inflater,
            scratch: Vec::new(),
            inflated_all: false,
            ended: false,
        })
    }

    /// The next piece of CSV (at least [`CHUNK_BYTES`] unless it is the last), or `None` once the
    /// sheet is fully written.
    pub fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, CsvError> {
        while self.ex.out.len() < CHUNK_BYTES && !self.inflated_all {
            self.scratch.clear();
            self.inflated_all = self
                .inflater
                .pull(&self.bytes, &mut self.scratch)
                .map_err(|e| CsvError::Workbook(e.to_string()))?;
            self.ex.feed(&self.scratch)?;
        }
        if self.inflated_all && !self.ended {
            self.ex.end()?;
            self.ended = true;
        }
        if self.ex.out.is_empty() {
            return Ok(None);
        }
        self.ex.stats.bytes += self.ex.out.len() as u64;
        Ok(Some(std::mem::replace(
            &mut self.ex.out,
            Vec::with_capacity(CHUNK_BYTES + 4096),
        )))
    }

    pub fn stats(&self) -> CsvStats {
        self.ex.stats
    }
}

/// Pass 1: `<mergeCells>` come after `<sheetData>`, so they are read in a separate inflate pass.
fn collect_merges(pkg: &mut Package<'_>, part: &str) -> Result<Vec<CellRange>, CsvError> {
    const TAG: &[u8] = b"<mergeCell ";
    let mut merges = Vec::new();
    let mut carry: Vec<u8> = Vec::new();
    let mut bad: Option<String> = None;
    pkg.stream_part(part, |chunk| {
        carry.extend_from_slice(chunk);
        let mut pos = 0;
        while let Some(at) = memchr::memmem::find(&carry[pos..], TAG) {
            let start = pos + at;
            let Some(end) = memchr::memchr(b'>', &carry[start..]) else {
                break;
            };
            let tag = &carry[start..start + end];
            match attr_value(tag, b"ref").and_then(|r| parse_range(&r)) {
                Some(range) => merges.push(range),
                None => {
                    bad = Some("mergeCell without a valid ref".to_owned());
                    return false;
                }
            }
            pos = start + end;
        }
        // Keep only a possible partial tag at the end.
        let keep_from = memchr::memrchr(b'<', &carry[pos..]).map_or(carry.len(), |i| pos + i);
        carry.drain(..keep_from);
        true
    })
    .map_err(|e| CsvError::Workbook(e.to_string()))?
    .ok_or_else(|| CsvError::NotWorksheet(format!("worksheet part {part} is missing")))?;
    if let Some(m) = bad {
        return Err(CsvError::Xml(m));
    }
    merges.sort_by_key(|r| (r.start.row, r.start.col));
    Ok(merges)
}

/// Value of attribute `name` in a start-tag byte slice (no entity decoding beyond the five
/// predefined, which is all `ref`, `r`, `s` and `t` ever need).
fn attr_value(tag: &[u8], name: &[u8]) -> Option<String> {
    let mut i = 0;
    while let Some(at) = memchr::memmem::find(&tag[i..], name) {
        let s = i + at;
        let before_ok = s > 0 && tag[s - 1].is_ascii_whitespace();
        let mut j = s + name.len();
        while tag.get(j).is_some_and(u8::is_ascii_whitespace) {
            j += 1;
        }
        if before_ok && tag.get(j) == Some(&b'=') {
            j += 1;
            while tag.get(j).is_some_and(u8::is_ascii_whitespace) {
                j += 1;
            }
            let quote = *tag.get(j)?;
            if quote != b'"' && quote != b'\'' {
                return None;
            }
            let rest = &tag[j + 1..];
            let end = memchr::memchr(quote, rest)?;
            return Some(String::from_utf8_lossy(&rest[..end]).into_owned());
        }
        i = s + name.len();
    }
    None
}

struct Exporter {
    sst: Vec<crate::model::SharedString>,
    date_style: Vec<bool>,
    date1904: bool,
    merges: Vec<CellRange>,
    merge_next: usize,
    merge_active: Vec<usize>,
    out: Vec<u8>,
    stats: CsvStats,
    /// Zero-based index of the next line to write.
    next_row: u32,
    /// Row index of the previous `<row>` seen, to enforce ascending order.
    prev_row: Option<u32>,
    /// Reused `(column, text)` slots; the first `nfields` are live for the current row.
    fields: Vec<(u32, String)>,
    nfields: usize,
    /// Zero-based index of the row being parsed (for merge lookups).
    cur_row: u32,
    /// Inflated bytes not yet consumed (at most one row plus a partial tag).
    buf: Vec<u8>,
    /// `(open, close)` tag names of `<row>` once `<sheetData>` has been entered.
    row_tag: Option<(Vec<u8>, Vec<u8>)>,
    /// `</sheetData>` seen.
    done: bool,
}

impl Exporter {
    /// Add inflated worksheet bytes and emit every row they complete.
    fn feed(&mut self, chunk: &[u8]) -> Result<(), CsvError> {
        if self.done {
            return Ok(());
        }
        self.buf.extend_from_slice(chunk);
        self.drain()
    }

    /// The worksheet part ended: it must have closed `<sheetData>` if it opened it.
    fn end(&mut self) -> Result<(), CsvError> {
        if self.row_tag.is_some() && !self.done {
            return Err(CsvError::Xml(
                "worksheet ended before </sheetData> (truncated part)".to_owned(),
            ));
        }
        // A worksheet without `<sheetData>` has no rows: valid, empty CSV.
        Ok(())
    }

    fn write_out<W: Write>(&mut self, sink: &mut W) -> Result<(), CsvError> {
        if !self.out.is_empty() {
            sink.write_all(&self.out)?;
            self.stats.bytes += self.out.len() as u64;
            self.out.clear();
        }
        Ok(())
    }

    /// Consume every complete `<row>` in `buf`.
    fn drain(&mut self) -> Result<(), CsvError> {
        let mut buf = std::mem::take(&mut self.buf);
        let r = self.drain_buf(&mut buf);
        self.buf = buf;
        r
    }

    fn drain_buf(&mut self, buf: &mut Vec<u8>) -> Result<(), CsvError> {
        if self.row_tag.is_none() {
            let Some((prefix, consumed)) = find_sheet_data_open(buf) else {
                if buf.len() > MAX_PRELUDE_BYTES {
                    return Err(CsvError::Xml(
                        "no <sheetData> within the first 16 MiB of the worksheet".to_owned(),
                    ));
                }
                return Ok(());
            };
            let mut open = prefix.clone();
            open.extend_from_slice(b"row");
            let mut close = b"</".to_vec();
            close.extend_from_slice(&open);
            buf.drain(..consumed);
            self.row_tag = Some((open, close));
        }
        let (open, close) = self.row_tag.clone().expect("set above");
        let mut pos = 0;
        loop {
            let Some(rel) = find_tag_start(&buf[pos..], &open) else {
                // Nothing but (possibly) the end of sheetData or a partial tag: keep the tail.
                if let Some(end) = memchr::memmem::find(&buf[pos..], b"</") {
                    if is_sheet_data_close(&buf[pos + end..]) {
                        self.done = true;
                        pos = buf.len();
                    } else {
                        pos += end;
                    }
                } else {
                    pos = buf.len().saturating_sub(open.len() + 1).max(pos);
                }
                break;
            };
            let start = pos + rel;
            let Some(gt) = memchr::memchr(b'>', &buf[start..]) else {
                pos = start;
                break;
            };
            let self_closing = buf[start + gt - 1] == b'/';
            let end = if self_closing {
                start + gt + 1
            } else {
                match memchr::memmem::find(&buf[start + gt..], &close) {
                    Some(c) => {
                        let at = start + gt + c;
                        match memchr::memchr(b'>', &buf[at..]) {
                            Some(g) => at + g + 1,
                            None => {
                                pos = start;
                                break;
                            }
                        }
                    }
                    None => {
                        if buf.len() - start > MAX_ROW_BYTES {
                            return Err(CsvError::Xml("a <row> exceeds 64 MiB".to_owned()));
                        }
                        pos = start;
                        break;
                    }
                }
            };
            self.row(&buf[start..end])?;
            pos = end;
        }
        buf.drain(..pos);
        Ok(())
    }

    fn row(&mut self, xml: &[u8]) -> Result<(), CsvError> {
        let mut reader = Reader::from_reader(xml);
        let mut ev_buf = Vec::new();
        let mut row_idx: Option<u32> = None;
        let mut cur_col: u32 = 0;
        let mut have_cell = false;
        let mut cell_style: usize = 0;
        let mut cell_type = String::new();
        let mut value = String::new();
        let mut in_v = false;
        let mut in_is = false;
        let mut in_is_t = false;
        let mut skip_depth = 0usize;
        self.nfields = 0;
        loop {
            let ev = reader
                .read_event_into(&mut ev_buf)
                .map_err(|e| CsvError::Xml(format!("row XML: {e}")))?;
            match ev {
                Event::Start(ref e) | Event::Empty(ref e) => {
                    let empty = matches!(ev, Event::Empty(_));
                    let name = e.local_name();
                    let name = name.as_ref();
                    if skip_depth > 0 {
                        if !empty {
                            skip_depth += 1;
                        }
                    } else if name == b"row" && row_idx.is_none() {
                        row_idx = Some(match attr_of(e, b"r")? {
                            Some(r) => r
                                .trim()
                                .parse::<u32>()
                                .ok()
                                .filter(|&n| n >= 1)
                                .map(|n| n - 1)
                                .ok_or_else(|| CsvError::Xml(format!("bad row r=\"{r}\"")))?,
                            None => self.prev_row.map_or(0, |p| p + 1),
                        });
                        self.start_row(row_idx.expect("just set"))?;
                    } else if name == b"c" {
                        have_cell = true;
                        value.clear();
                        cell_type.clear();
                        cell_style = attr_of(e, b"s")?
                            .and_then(|s| s.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if let Some(t) = attr_of(e, b"t")? {
                            cell_type = t;
                        }
                        match attr_of(e, b"r")? {
                            Some(r) => {
                                cur_col = parse_address(&r)
                                    .ok_or_else(|| CsvError::Xml(format!("bad cell ref \"{r}\"")))?
                                    .col;
                            }
                            None => {
                                if self.nfields > 0 {
                                    cur_col += 1;
                                }
                            }
                        }
                        if empty {
                            have_cell = false;
                        }
                    } else if have_cell && name == b"v" && !empty {
                        in_v = true;
                    } else if have_cell && name == b"is" {
                        in_is = !empty;
                    } else if in_is && name == b"t" && !empty {
                        in_is_t = true;
                    } else if in_is && (name == b"rPh" || name == b"phoneticPr") && !empty {
                        // Phonetic runs are not part of the cell's text.
                        skip_depth = 1;
                    }
                }
                Event::End(ref e) => {
                    let name = e.local_name();
                    let name = name.as_ref();
                    if skip_depth > 0 {
                        skip_depth -= 1;
                    } else if name == b"v" {
                        in_v = false;
                    } else if name == b"t" {
                        in_is_t = false;
                    } else if name == b"is" {
                        in_is = false;
                    } else if name == b"c" && have_cell {
                        have_cell = false;
                        self.finish_cell(cur_col, cell_style, &cell_type, &value)?;
                    }
                }
                Event::Text(ref t) if skip_depth == 0 && (in_v || in_is_t) => {
                    let s = t
                        .decode()
                        .map_err(|e| CsvError::Xml(format!("cell text: {e}")))?;
                    value.push_str(&s);
                }
                Event::GeneralRef(ref r) if skip_depth == 0 && (in_v || in_is_t) => {
                    value.push_str(&resolve_ref(r)?);
                }
                Event::CData(ref c) if skip_depth == 0 && (in_v || in_is_t) => {
                    value.push_str(&String::from_utf8_lossy(c));
                }
                Event::Eof => break,
                _ => {}
            }
            ev_buf.clear();
        }
        let r = row_idx.ok_or_else(|| CsvError::Xml("<row> element expected".to_owned()))?;
        self.emit_row(r)
    }

    /// Rows must ascend; also moves the merge window to `r`.
    fn start_row(&mut self, r: u32) -> Result<(), CsvError> {
        if let Some(p) = self.prev_row {
            if r <= p {
                return Err(CsvError::Xml(format!(
                    "rows out of order: row {} after row {}",
                    r + 1,
                    p + 1
                )));
            }
        }
        self.prev_row = Some(r);
        self.cur_row = r;
        while self.merge_next < self.merges.len() && self.merges[self.merge_next].start.row <= r {
            self.merge_active.push(self.merge_next);
            self.merge_next += 1;
        }
        let merges = &self.merges;
        self.merge_active.retain(|&i| merges[i].end.row >= r);
        Ok(())
    }

    fn finish_cell(&mut self, col: u32, style: usize, ty: &str, raw: &str) -> Result<(), CsvError> {
        if self.in_merge_tail(col) {
            return Ok(());
        }
        let slot = self.nfields;
        if self.fields.len() == slot {
            self.fields.push((0, String::new()));
        }
        let mut text = std::mem::take(&mut self.fields[slot].1);
        text.clear();
        match ty {
            "s" => {
                let i: usize = raw
                    .trim()
                    .parse()
                    .map_err(|_| CsvError::Xml(format!("bad shared-string index \"{raw}\"")))?;
                let s = self.sst.get(i).ok_or_else(|| {
                    CsvError::Xml(format!("shared-string index {i} out of range"))
                })?;
                text.push_str(&s.text);
            }
            "b" => match raw.trim() {
                "" => {}
                "1" => text.push_str("TRUE"),
                "0" => text.push_str("FALSE"),
                t if t.eq_ignore_ascii_case("true") => text.push_str("TRUE"),
                t if t.eq_ignore_ascii_case("false") => text.push_str("FALSE"),
                t => return Err(CsvError::Xml(format!("bad boolean \"{t}\""))),
            },
            "str" | "inlineStr" | "e" | "d" => text.push_str(raw),
            // `n` and absent `t`.
            _ => {
                let t = raw.trim();
                if !t.is_empty() {
                    let iso = self
                        .date_style
                        .get(style)
                        .copied()
                        .unwrap_or(false)
                        .then(|| t.parse::<f64>().ok().and_then(|n| self.iso(n)))
                        .flatten();
                    match iso {
                        Some(iso) => text.push_str(&iso),
                        None => text.push_str(t),
                    }
                }
            }
        }
        let keep = !text.is_empty();
        self.fields[slot] = (col, text);
        if keep {
            self.nfields += 1;
        }
        Ok(())
    }

    /// ISO 8601 text for a date-formatted serial, `None` when the serial is outside Excel's
    /// date range (the raw number is kept).
    fn iso(&self, serial: f64) -> Option<String> {
        use crate::numfmt::MAX_DATE_SERIAL;
        if !serial.is_finite() || !(0.0..MAX_DATE_SERIAL + 1.0).contains(&serial) {
            return None;
        }
        let d: UtcDateTime = serial_to_date(serial, self.date1904);
        let time = format!("{:02}:{:02}:{:02}", d.hour, d.minute, d.second);
        let time = if d.millis != 0 {
            format!("{time}.{:03}", d.millis)
        } else {
            time
        };
        // 1900 system: serial 0 is "day 0", so serials below 1 are times of day. 1904 system:
        // serial 0 is the epoch date 1904-01-01.
        let time_only = serial < 1.0 && (serial > 0.0 || !self.date1904);
        Some(if time_only {
            time
        } else if serial.fract() == 0.0 {
            format!("{:04}-{:02}-{:02}", d.year, d.month, d.day)
        } else {
            format!("{:04}-{:02}-{:02}T{time}", d.year, d.month, d.day)
        })
    }

    /// True when `(current row, col)` is inside a merged range but not its top-left cell.
    fn in_merge_tail(&self, col: u32) -> bool {
        // `prev_row` is set after the row is parsed, so the row being parsed is `cur_row`.
        let row = self.cur_row;
        self.merge_active.iter().any(|&i| {
            let m = &self.merges[i];
            row >= m.start.row
                && row <= m.end.row
                && col >= m.start.col
                && col <= m.end.col
                && !(row == m.start.row && col == m.start.col)
        })
    }

    fn emit_row(&mut self, row: u32) -> Result<(), CsvError> {
        if self.nfields == 0 {
            return Ok(());
        }
        while self.next_row < row {
            self.out.extend_from_slice(b"\r\n");
            self.stats.rows += 1;
            self.next_row += 1;
        }
        let mut last: Option<u32> = None;
        for i in 0..self.nfields {
            let (col, text) = &self.fields[i];
            let commas = match last {
                None => *col,
                Some(l) => *col - l,
            };
            self.out.extend(std::iter::repeat_n(b',', commas as usize));
            write_field(&mut self.out, text);
            last = Some(*col);
        }
        self.out.extend_from_slice(b"\r\n");
        self.stats.rows += 1;
        self.stats.fields += self.nfields as u64;
        self.next_row = row + 1;
        Ok(())
    }
}

/// RFC 4180 field: quoted only when it contains `,`, `"`, CR or LF.
fn write_field(out: &mut Vec<u8>, text: &str) {
    let bytes = text.as_bytes();
    if !bytes
        .iter()
        .any(|&b| matches!(b, b',' | b'"' | b'\r' | b'\n'))
    {
        out.extend_from_slice(bytes);
        return;
    }
    out.push(b'"');
    for &b in bytes {
        if b == b'"' {
            out.push(b'"');
        }
        out.push(b);
    }
    out.push(b'"');
}

fn attr_of(e: &quick_xml::events::BytesStart<'_>, name: &[u8]) -> Result<Option<String>, CsvError> {
    for a in e.attributes() {
        let a = a.map_err(|err| CsvError::Xml(format!("attribute: {err}")))?;
        if a.key.local_name().as_ref() == name {
            let v = a
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map_err(|err| CsvError::Xml(format!("attribute value: {err}")))?;
            return Ok(Some(v.into_owned()));
        }
    }
    Ok(None)
}

fn resolve_ref(r: &quick_xml::events::BytesRef<'_>) -> Result<String, CsvError> {
    if let Some(ch) = r
        .resolve_char_ref()
        .map_err(|e| CsvError::Xml(format!("character reference: {e}")))?
    {
        return Ok(ch.to_string());
    }
    let name = r
        .decode()
        .map_err(|e| CsvError::Xml(format!("entity: {e}")))?;
    resolve_xml_entity(&name)
        .map(str::to_owned)
        .ok_or_else(|| CsvError::Xml(format!("unknown entity &{name};")))
}

/// Finds `<[prefix:]sheetData…>` and returns its prefix (`"p:"` or empty) and the offset just
/// past the open tag. A self-closed `<sheetData/>` is returned as consumed with no rows.
fn find_sheet_data_open(buf: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut from = 0;
    while let Some(at) = memchr::memmem::find(&buf[from..], b"sheetData") {
        let at = from + at;
        let after = *buf.get(at + 9)?;
        let lt = memchr::memrchr(b'<', &buf[..at])?;
        let head = &buf[lt + 1..at];
        let is_open = matches!(after, b' ' | b'/' | b'>')
            && !head.starts_with(b"/")
            && head.iter().all(|&b| b != b' ' && b != b'>');
        if is_open {
            let gt = at + memchr::memchr(b'>', &buf[at..])?;
            return Some((head.to_vec(), gt + 1));
        }
        from = at + 9;
    }
    None
}

/// Offset of `<name` followed by whitespace, `/` or `>` (so `<row` does not match `<rowBreaks`).
fn find_tag_start(buf: &[u8], open: &[u8]) -> Option<usize> {
    let mut needle = Vec::with_capacity(open.len() + 1);
    needle.push(b'<');
    needle.extend_from_slice(open);
    let mut from = 0;
    while let Some(at) = memchr::memmem::find(&buf[from..], &needle) {
        let s = from + at;
        match buf.get(s + needle.len()) {
            Some(b' ' | b'/' | b'>' | b'\t' | b'\r' | b'\n') => return Some(s),
            Some(_) => from = s + needle.len(),
            None => return None,
        }
    }
    None
}

fn is_sheet_data_close(buf: &[u8]) -> bool {
    let end = memchr::memchr(b'>', buf).unwrap_or(buf.len());
    buf[..end].ends_with(b"sheetData")
}
