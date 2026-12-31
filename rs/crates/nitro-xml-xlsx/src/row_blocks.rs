// SPDX-License-Identifier: MIT
//! Incremental worksheet parse: yield `<sheetData>` rows in blocks while the part is still inflating.
//!
//! [`RowBlockParser`] is a push parser. Feed it inflated chunks; it buffers only the unfinished
//! block and hands back a [`RowBlock`] every `block_rows` rows, so the first screen of a huge sheet
//! parses without touching the rest of the part. [`RowBlocks`] wraps it as an iterator over any
//! [`Read`], and [`stream_row_blocks`] drives it from a package part so inflation stops as soon as
//! the caller has enough blocks.
//!
//! Sheet-level data is split by where it sits in the part:
//! - before `<sheetData>` (`<dimension>`, `<sheetViews>`, `<sheetFormatPr>`, `<cols>`): available as
//!   [`RowBlockParser::head`] before the first block.
//! - after `<sheetData>` (`<mergeCells>` and friends): only known once the whole part has been
//!   read. [`RowBlockParser::merges`] returns what has been declared so far and becomes exact when
//!   [`RowBlockParser::is_complete`] is true. Merges declared before `<sheetData>` are included
//!   immediately.
//!
//! Shared-formula masters and dynamic-array spills carry across blocks, so concatenating every
//! block gives the same cells as the one-shot parse of the whole part.

use std::collections::HashMap;
use std::fmt;
use std::io::Read;

use nitro_xml_opc::opc::Package;
use nitro_xml_opc::xml::{parse_xml_str, Element};

use crate::address::parse_range;
use crate::cells::CellStore;
use crate::model::{CellRange, ColumnInfo, RowInfo, SheetFormat, SheetView};
use crate::sheet_data::{read_sheet_data_xml_with_state, CellContext, SheetDataState};
use crate::sheet_props::{read_columns, read_sheet_format, read_sheet_view};
use crate::xml_util::{att, elements, x_children};

/// Bytes pulled from the reader per call by [`RowBlocks`].
const READ_CHUNK: usize = 16 * 1024;

/// Why a row-block parse stopped.
#[derive(Debug)]
pub enum RowBlockError {
    /// The underlying reader or inflater failed.
    Read(String),
    /// The part is not a worksheet this parser can split (`code` is stable, `message` is for humans).
    Malformed { code: &'static str, message: String },
}

impl RowBlockError {
    /// Stable machine-readable code for host `NitroError` mapping.
    pub fn code(&self) -> &'static str {
        match self {
            RowBlockError::Read(_) => "xlsx_sheet_read_failed",
            RowBlockError::Malformed { code, .. } => code,
        }
    }

    fn malformed(code: &'static str, message: impl Into<String>) -> Self {
        RowBlockError::Malformed {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for RowBlockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RowBlockError::Read(m) => write!(f, "worksheet read failed: {m}"),
            RowBlockError::Malformed { message, .. } => write!(f, "malformed worksheet: {message}"),
        }
    }
}

impl std::error::Error for RowBlockError {}

/// Sheet-level data declared before `<sheetData>`.
#[derive(Debug, Clone)]
pub struct SheetHead {
    pub dimension: Option<CellRange>,
    pub default_row_height: f64,
    pub default_col_width: Option<f64>,
    pub format: Option<SheetFormat>,
    pub view: SheetView,
    pub columns: Vec<ColumnInfo>,
}

/// A run of consecutive `<row>` elements, parsed.
pub struct RowBlock {
    /// Number of `<row>` elements in this block (gaps in row numbers do not count).
    pub row_count: usize,
    /// Zero-based index of the first row element in the block.
    pub first_row: u32,
    /// Zero-based index of the last row element in the block.
    pub last_row: u32,
    pub store: CellStore,
    pub row_info: HashMap<u32, RowInfo>,
}

#[derive(PartialEq, Eq)]
enum Phase {
    Head,
    Rows,
    Tail,
    Done,
}

pub(crate) enum TagKind {
    Start,
    End,
    Empty,
}

pub(crate) struct Tag {
    pub start: usize,
    /// Index one past the closing `>`.
    pub end: usize,
    pub kind: TagKind,
    /// Qualified name range within the buffer.
    pub name: (usize, usize),
}

pub(crate) enum Scan {
    /// More input is needed to classify the next tag; resume from this offset.
    NeedMore(usize),
    Tag(Tag),
}

/// Push parser: [`feed`](Self::feed) inflated bytes, collect finished [`RowBlock`]s.
pub struct RowBlockParser<'a> {
    ctx: CellContext<'a>,
    state: SheetDataState,
    block_rows: usize,
    phase: Phase,
    buf: Vec<u8>,
    scan_pos: usize,
    head_bytes: Vec<u8>,
    sheet_data_open: Vec<u8>,
    tail_bytes: Vec<u8>,
    head: Option<SheetHead>,
    merges: Vec<CellRange>,
    rows_in_block: usize,
    block_first_row: u32,
    next_row: u32,
    last_row: u32,
}

impl<'a> RowBlockParser<'a> {
    /// `block_rows` is the number of `<row>` elements per block (clamped to at least 1).
    pub fn new(ctx: CellContext<'a>, block_rows: usize) -> Self {
        Self {
            ctx,
            state: SheetDataState::default(),
            block_rows: block_rows.max(1),
            phase: Phase::Head,
            buf: Vec::new(),
            scan_pos: 0,
            head_bytes: Vec::new(),
            sheet_data_open: Vec::new(),
            tail_bytes: Vec::new(),
            head: None,
            merges: Vec::new(),
            rows_in_block: 0,
            block_first_row: 0,
            next_row: 0,
            last_row: 0,
        }
    }

    /// Sheet data declared before `<sheetData>`; `None` until that much of the part has been fed.
    pub fn head(&self) -> Option<&SheetHead> {
        self.head.as_ref()
    }

    /// Merged ranges declared so far. Merges after `<sheetData>` are exact only once
    /// [`is_complete`](Self::is_complete).
    pub fn merges(&self) -> &[CellRange] {
        &self.merges
    }

    /// True once the whole part has been consumed and the trailer parsed.
    pub fn is_complete(&self) -> bool {
        self.phase == Phase::Done
    }

    /// Warnings raised while parsing cells (same strings as the one-shot parse).
    pub fn warnings(&self) -> &[String] {
        self.ctx.warnings
    }

    /// Consume `chunk`, appending any blocks that became complete to `out`.
    pub fn feed(&mut self, chunk: &[u8], out: &mut Vec<RowBlock>) -> Result<(), RowBlockError> {
        match self.phase {
            Phase::Done => {
                if chunk.iter().any(|b| !b.is_ascii_whitespace()) {
                    return Err(RowBlockError::malformed(
                        "xlsx_sheet_trailing_data",
                        "data after the worksheet root element",
                    ));
                }
                return Ok(());
            }
            Phase::Tail => {
                self.tail_bytes.extend_from_slice(chunk);
                return Ok(());
            }
            Phase::Head | Phase::Rows => self.buf.extend_from_slice(chunk),
        }
        loop {
            match self.phase {
                Phase::Head => {
                    if !self.scan_head()? {
                        return Ok(());
                    }
                }
                Phase::Rows => {
                    if !self.scan_rows(out)? {
                        return Ok(());
                    }
                }
                Phase::Tail | Phase::Done => {
                    // The scanner moved to the tail with bytes still in `buf`.
                    let rest = std::mem::take(&mut self.buf);
                    self.tail_bytes.extend_from_slice(&rest);
                    return Ok(());
                }
            }
        }
    }

    /// Signal end of input. Errors if the part ended before `</worksheet>` was reachable.
    pub fn finish(&mut self) -> Result<(), RowBlockError> {
        match self.phase {
            Phase::Tail => {
                self.finish_tail()?;
                Ok(())
            }
            Phase::Done => Ok(()),
            Phase::Head => Err(RowBlockError::malformed(
                "xlsx_sheet_no_sheet_data",
                "worksheet part ended before <sheetData>",
            )),
            Phase::Rows => Err(RowBlockError::malformed(
                "xlsx_sheet_truncated",
                "worksheet part ended inside <sheetData>",
            )),
        }
    }

    /// Returns `Ok(true)` when the phase advanced and scanning should continue.
    fn scan_head(&mut self) -> Result<bool, RowBlockError> {
        loop {
            match next_tag(&self.buf, self.scan_pos) {
                Scan::NeedMore(resume) => {
                    self.scan_pos = resume;
                    return Ok(false);
                }
                Scan::Tag(tag) => {
                    self.scan_pos = tag.end;
                    if !matches!(tag.kind, TagKind::End)
                        && local_name(&self.buf[tag.name.0..tag.name.1]) == b"sheetData"
                    {
                        let head_bytes = self.buf[..tag.start].to_vec();
                        self.sheet_data_open = self.buf[tag.start..tag.end].to_vec();
                        self.parse_head(head_bytes)?;
                        let is_empty = matches!(tag.kind, TagKind::Empty);
                        self.buf.drain(..tag.end);
                        self.scan_pos = 0;
                        if is_empty {
                            self.phase = Phase::Tail;
                        } else {
                            self.phase = Phase::Rows;
                        }
                        return Ok(true);
                    }
                }
            }
        }
    }

    fn scan_rows(&mut self, out: &mut Vec<RowBlock>) -> Result<bool, RowBlockError> {
        loop {
            let tag = match next_tag(&self.buf, self.scan_pos) {
                Scan::NeedMore(resume) => {
                    self.scan_pos = resume;
                    return Ok(false);
                }
                Scan::Tag(tag) => tag,
            };
            self.scan_pos = tag.end;
            let local = local_name(&self.buf[tag.name.0..tag.name.1]);
            match (&tag.kind, local) {
                (TagKind::Start | TagKind::Empty, b"row") => {
                    let r = attr_value(&self.buf[tag.start..tag.end], b"r")
                        .and_then(|v| std::str::from_utf8(v).ok()?.parse::<u32>().ok());
                    let index = match r {
                        Some(r) => r.saturating_sub(1).min(crate::address::MAX_ROW),
                        None => self.next_row,
                    };
                    if self.rows_in_block == 0 {
                        self.block_first_row = index;
                    }
                    self.last_row = index;
                    self.next_row = index.saturating_add(1);
                    if matches!(tag.kind, TagKind::Empty) {
                        self.row_done(tag.end, out)?;
                    }
                }
                (TagKind::End, b"row") => self.row_done(tag.end, out)?,
                (TagKind::End, b"sheetData") => {
                    // Flush the partial final block, keep `</sheetData>` onward for the trailer.
                    self.flush_block(tag.start, out)?;
                    self.buf.drain(..tag.start);
                    self.scan_pos = 0;
                    self.phase = Phase::Tail;
                    return Ok(true);
                }
                _ => {}
            }
        }
    }

    /// One `<row>` ended at `end`; emit a block when it is full.
    fn row_done(&mut self, end: usize, out: &mut Vec<RowBlock>) -> Result<(), RowBlockError> {
        self.rows_in_block += 1;
        if self.rows_in_block >= self.block_rows {
            self.flush_block(end, out)?;
            self.buf.drain(..end);
            self.scan_pos = 0;
        }
        Ok(())
    }

    /// Parse `buf[..end]` as one block of rows (no-op when it holds no rows).
    fn flush_block(&mut self, end: usize, out: &mut Vec<RowBlock>) -> Result<(), RowBlockError> {
        if self.rows_in_block == 0 {
            return Ok(());
        }
        let xml = std::str::from_utf8(&self.buf[..end]).map_err(|e| {
            RowBlockError::malformed(
                "xlsx_sheet_not_utf8",
                format!("sheetData is not UTF-8: {e}"),
            )
        })?;
        let mut store = CellStore::new();
        let mut row_info = HashMap::new();
        read_sheet_data_xml_with_state(
            &mut self.ctx,
            xml,
            &mut store,
            &mut row_info,
            &mut self.state,
        );
        self.state.mark_spills(&mut store);
        out.push(RowBlock {
            row_count: self.rows_in_block,
            first_row: self.block_first_row,
            last_row: self.last_row,
            store,
            row_info,
        });
        self.rows_in_block = 0;
        Ok(())
    }

    fn parse_head(&mut self, head_bytes: Vec<u8>) -> Result<(), RowBlockError> {
        let root = root_open_name(&head_bytes).ok_or_else(|| {
            RowBlockError::malformed("xlsx_sheet_no_root", "worksheet root element not found")
        })?;
        let head_str = std::str::from_utf8(&head_bytes).map_err(|e| {
            RowBlockError::malformed(
                "xlsx_sheet_not_utf8",
                format!("worksheet head is not UTF-8: {e}"),
            )
        })?;
        let doc = parse_xml_str(&format!("{head_str}</{root}>")).map_err(|e| {
            RowBlockError::malformed("xlsx_sheet_head_invalid", format!("worksheet head: {e}"))
        })?;
        let by_name = first_by_name(&doc.root);
        let (default_row_height, default_col_width, format) =
            read_sheet_format(by_name.get("sheetFormatPr").copied());
        self.merges = merge_cells(&doc.root);
        self.head = Some(SheetHead {
            dimension: by_name
                .get("dimension")
                .and_then(|n| att(Some(n), "ref"))
                .and_then(parse_range),
            default_row_height,
            default_col_width,
            format,
            view: read_sheet_view(by_name.get("sheetViews").copied()),
            columns: read_columns(by_name.get("cols").copied(), self.ctx.xf_map),
        });
        self.head_bytes = head_bytes;
        Ok(())
    }

    /// Parse the trailer once EOF is reached: head + empty `<sheetData>` + tail, for merges.
    fn finish_tail(&mut self) -> Result<(), RowBlockError> {
        let rest = std::mem::take(&mut self.buf);
        self.tail_bytes.extend_from_slice(&rest);
        let mut shell = std::mem::take(&mut self.head_bytes);
        let root = root_open_name(&shell).ok_or_else(|| {
            RowBlockError::malformed("xlsx_sheet_no_root", "worksheet root element not found")
        })?;
        shell.extend_from_slice(&self.sheet_data_open);
        shell.extend_from_slice(&std::mem::take(&mut self.tail_bytes));
        let shell = String::from_utf8(shell).map_err(|e| {
            RowBlockError::malformed(
                "xlsx_sheet_not_utf8",
                format!("worksheet tail is not UTF-8: {e}"),
            )
        })?;
        if !shell.trim_end().ends_with(&format!("</{root}>")) {
            return Err(RowBlockError::malformed(
                "xlsx_sheet_truncated",
                "worksheet part ended before the closing root element",
            ));
        }
        let doc = parse_xml_str(&shell).map_err(|e| {
            RowBlockError::malformed("xlsx_sheet_tail_invalid", format!("worksheet tail: {e}"))
        })?;
        self.merges = merge_cells(&doc.root);
        self.phase = Phase::Done;
        Ok(())
    }
}

fn first_by_name(root: &Element) -> HashMap<String, &Element> {
    let mut by_name: HashMap<String, &Element> = HashMap::new();
    for node in elements(root) {
        by_name.entry(node.local.clone()).or_insert(node);
    }
    by_name
}

fn merge_cells(root: &Element) -> Vec<CellRange> {
    let by_name = first_by_name(root);
    let parent = by_name.get("mergeCells").copied().unwrap_or(root);
    x_children(parent, "mergeCell")
        .into_iter()
        .filter_map(|node| att(Some(node), "ref").and_then(parse_range))
        .collect()
}

/// Qualified name of the first start tag after the XML declaration.
fn root_open_name(head: &[u8]) -> Option<String> {
    let mut pos = 0;
    loop {
        match next_tag(head, pos) {
            Scan::NeedMore(_) => return None,
            Scan::Tag(tag) => {
                if matches!(tag.kind, TagKind::Start) {
                    return String::from_utf8(head[tag.name.0..tag.name.1].to_vec()).ok();
                }
                pos = tag.end;
            }
        }
    }
}

pub(crate) fn local_name(qname: &[u8]) -> &[u8] {
    qname
        .iter()
        .rposition(|&b| b == b':')
        .map(|i| &qname[i + 1..])
        .unwrap_or(qname)
}

/// Value of attribute `key` (by local name) in a start tag; no entity decoding (row numbers only).
fn attr_value<'t>(tag: &'t [u8], key: &[u8]) -> Option<&'t [u8]> {
    let mut i = 1;
    // Skip the element name.
    while i < tag.len() && !tag[i].is_ascii_whitespace() && tag[i] != b'>' && tag[i] != b'/' {
        i += 1;
    }
    loop {
        while i < tag.len() && tag[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < tag.len()
            && !matches!(tag[i], b'=' | b'>' | b'/')
            && !tag[i].is_ascii_whitespace()
        {
            i += 1;
        }
        if i >= tag.len() || name_start == i {
            return None;
        }
        let name = &tag[name_start..i];
        while i < tag.len() && tag[i].is_ascii_whitespace() {
            i += 1;
        }
        if tag.get(i) != Some(&b'=') {
            return None;
        }
        i += 1;
        while i < tag.len() && tag[i].is_ascii_whitespace() {
            i += 1;
        }
        let quote = *tag.get(i)?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        let value_start = i + 1;
        let value_len = tag[value_start..].iter().position(|&b| b == quote)?;
        if local_name(name) == key {
            return Some(&tag[value_start..value_start + value_len]);
        }
        i = value_start + value_len + 1;
    }
}

/// Finds the next element tag at or after `from`, skipping comments, CDATA, PIs and the DOCTYPE.
/// A tag cut off by the end of the buffer yields [`Scan::NeedMore`] with the offset to resume at.
pub(crate) fn next_tag(buf: &[u8], from: usize) -> Scan {
    let mut pos = from;
    loop {
        let Some(rel) = memchr::memchr(b'<', &buf[pos..]) else {
            return Scan::NeedMore(buf.len());
        };
        let start = pos + rel;
        let rest = &buf[start..];
        if rest.starts_with(b"<!--") {
            match memchr::memmem::find(&rest[4..], b"-->") {
                Some(i) => pos = start + 4 + i + 3,
                None => return Scan::NeedMore(start),
            }
            continue;
        }
        if rest.starts_with(b"<![CDATA[") {
            match memchr::memmem::find(&rest[9..], b"]]>") {
                Some(i) => pos = start + 9 + i + 3,
                None => return Scan::NeedMore(start),
            }
            continue;
        }
        if rest.len() < 4 && (b"<!--".starts_with(rest) || b"<![CDATA[".starts_with(rest)) {
            return Scan::NeedMore(start);
        }
        // Closing `>` outside quoted attribute values.
        let mut quote: Option<u8> = None;
        let mut end = None;
        for (i, &b) in rest.iter().enumerate().skip(1) {
            match quote {
                Some(q) if b == q => quote = None,
                Some(_) => {}
                None if b == b'"' || b == b'\'' => quote = Some(b),
                None if b == b'>' => {
                    end = Some(start + i + 1);
                    break;
                }
                None => {}
            }
        }
        let Some(end) = end else {
            return Scan::NeedMore(start);
        };
        if rest[1] == b'?' || rest[1] == b'!' {
            pos = end;
            continue;
        }
        let closing = rest[1] == b'/';
        let name_start = start + if closing { 2 } else { 1 };
        let mut name_end = name_start;
        while name_end < end
            && !buf[name_end].is_ascii_whitespace()
            && !matches!(buf[name_end], b'/' | b'>')
        {
            name_end += 1;
        }
        let kind = if closing {
            TagKind::End
        } else if buf[end - 2] == b'/' {
            TagKind::Empty
        } else {
            TagKind::Start
        };
        return Scan::Tag(Tag {
            start,
            end,
            kind,
            name: (name_start, name_end),
        });
    }
}

/// Iterator over the row blocks of a worksheet part read from `reader`.
pub struct RowBlocks<'a, R: Read> {
    reader: R,
    parser: RowBlockParser<'a>,
    pending: std::collections::VecDeque<RowBlock>,
    eof: bool,
    failed: bool,
}

impl<'a, R: Read> RowBlocks<'a, R> {
    pub fn new(reader: R, ctx: CellContext<'a>, block_rows: usize) -> Self {
        Self {
            reader,
            parser: RowBlockParser::new(ctx, block_rows),
            pending: std::collections::VecDeque::new(),
            eof: false,
            failed: false,
        }
    }

    pub fn parser(&self) -> &RowBlockParser<'a> {
        &self.parser
    }

    /// Reads until the sheet head is parsed (before any block). Returns it, or `None` when the part
    /// ended without a `<sheetData>`.
    pub fn read_head(&mut self) -> Result<&SheetHead, RowBlockError> {
        let mut out = Vec::new();
        while self.parser.head.is_none() {
            if !self.pull(&mut out)? {
                break;
            }
        }
        self.pending.extend(out);
        self.parser.head.as_ref().ok_or_else(|| {
            RowBlockError::malformed(
                "xlsx_sheet_no_sheet_data",
                "worksheet part ended before <sheetData>",
            )
        })
    }

    /// Reads one chunk. Returns `false` at EOF (after `finish`).
    fn pull(&mut self, out: &mut Vec<RowBlock>) -> Result<bool, RowBlockError> {
        if self.eof {
            return Ok(false);
        }
        let mut chunk = [0u8; READ_CHUNK];
        let n = loop {
            match self.reader.read(&mut chunk) {
                Ok(n) => break n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(RowBlockError::Read(e.to_string())),
            }
        };
        if n == 0 {
            self.eof = true;
            self.parser.finish()?;
            return Ok(false);
        }
        self.parser.feed(&chunk[..n], out)?;
        Ok(true)
    }
}

impl<R: Read> Iterator for RowBlocks<'_, R> {
    type Item = Result<RowBlock, RowBlockError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        loop {
            if let Some(block) = self.pending.pop_front() {
                return Some(Ok(block));
            }
            let mut out = Vec::new();
            let more = match self.pull(&mut out) {
                Ok(more) => more,
                Err(e) => {
                    self.failed = true;
                    return Some(Err(e));
                }
            };
            self.pending.extend(out);
            if !more && self.pending.is_empty() {
                return None;
            }
        }
    }
}

/// Stream part `part_name` of `pkg` through a [`RowBlockParser`], calling `on_block` per block.
/// `on_block` returns `false` to stop: inflation halts and the rest of the part is never read.
/// Returns `Ok(true)` when the whole part was consumed (so merges are exact), `Ok(false)` when the
/// callback stopped early, and `Ok(None)`-style absence as a `xlsx_sheet_missing` error.
pub fn stream_row_blocks<F>(
    pkg: &mut Package,
    part_name: &str,
    parser: &mut RowBlockParser<'_>,
    mut on_block: F,
) -> Result<bool, RowBlockError>
where
    F: FnMut(RowBlock) -> bool,
{
    let mut failure: Option<RowBlockError> = None;
    let mut stopped = false;
    let mut out = Vec::new();
    let status = pkg
        .stream_part(part_name, |chunk| {
            out.clear();
            if let Err(e) = parser.feed(chunk, &mut out) {
                failure = Some(e);
                return false;
            }
            for block in out.drain(..) {
                if !on_block(block) {
                    stopped = true;
                    return false;
                }
            }
            true
        })
        .map_err(|e| RowBlockError::Read(e.to_string()))?;
    if let Some(e) = failure {
        return Err(e);
    }
    match status {
        None => Err(RowBlockError::malformed(
            "xlsx_sheet_missing",
            format!("worksheet part {part_name} not found"),
        )),
        Some(_) if stopped => Ok(false),
        Some(_) => {
            parser.finish()?;
            Ok(true)
        }
    }
}
