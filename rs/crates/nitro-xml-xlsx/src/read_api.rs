// SPDX-License-Identifier: MIT
//! Read-only data API over the lazy first-view loader: sheet names, rectangular reads and
//! row-block streaming. Values are the stored cell values (numbers stay serials, no number
//! formatting); only the rows a read touches are parsed.

use std::sync::Arc;

use nitro_xml_opc::zip::RangeSource;

use crate::address::parse_address;
use crate::lazy::{open_first_view, open_first_view_range, FirstView, ViewportRect};
use crate::model::{CellRange, DumpCellValue, SheetState};

/// Rows fetched per [`SheetReader::read_block`] call made by streaming callers.
pub const ROW_BLOCK: u32 = 2_000;

/// Why a read failed. `code` is the stable machine tag surfaced to Python.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadError {
    pub code: &'static str,
    pub message: String,
}

impl ReadError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    /// Classify package-open / parse text from the OPC layer into a stable code.
    pub fn from_open(message: String) -> Self {
        let m = message.to_ascii_lowercase();
        let code = if m.contains("uncompressed content limit") {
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
        } else if m.starts_with("unsupported format") {
            "unsupported_format"
        } else if m.starts_with("missing package part") {
            "missing_part"
        } else if m.starts_with("not a valid zip") {
            "invalid_archive"
        } else if m.starts_with("zip end-of-central-directory") {
            "zip_eocd_missing"
        } else if m.starts_with("zip central directory") {
            "zip_cd_truncated"
        } else if m.starts_with("package source read failed") {
            "source_read"
        } else {
            "open_failed"
        };
        Self { code, message }
    }
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// One worksheet in workbook order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetInfo {
    pub name: String,
    pub visible: bool,
}

/// One row of a block: zero-based row index and values from column 0 to the block's last column.
pub type RowValues = (u32, Vec<DumpCellValue>);

/// Lazy workbook reader.
pub struct SheetReader {
    view: FirstView,
}

impl SheetReader {
    pub fn open_bytes(bytes: &[u8]) -> Result<Self, ReadError> {
        let view = open_first_view(bytes, first_window()).map_err(ReadError::from_open)?;
        Ok(Self { view })
    }

    /// Open through positional reads; the file is never read whole.
    pub fn open_range(source: Arc<dyn RangeSource + Send + Sync>) -> Result<Self, ReadError> {
        let view = open_first_view_range(source, first_window()).map_err(ReadError::from_open)?;
        Ok(Self { view })
    }

    pub fn sheets(&self) -> Vec<SheetInfo> {
        self.view
            .workbook()
            .sheets
            .iter()
            .map(|s| SheetInfo {
                name: s.name.clone(),
                visible: s.state == SheetState::Visible,
            })
            .collect()
    }

    pub fn sheet_index(&self, name: &str) -> Result<usize, ReadError> {
        self.view
            .workbook()
            .sheets
            .iter()
            .position(|s| s.name == name)
            .ok_or_else(|| ReadError::new("sheet_not_found", format!("no sheet named {name:?}")))
    }

    /// `<row>` elements visited by the last parse of `sheet`; a streaming read of the first
    /// block keeps this far below the sheet's row count.
    pub fn rows_parsed(&self, sheet: usize) -> u32 {
        self.view.rows_visited(sheet)
    }

    /// Used range of `sheet` (declared `<dimension>`, else the rows observed while parsing).
    /// Loads the first block when the sheet has not been touched yet.
    pub fn used_range(&mut self, sheet: usize) -> Result<CellRange, ReadError> {
        self.load(sheet, 0, 0, 0, 0)?;
        self.view
            .sheet(sheet)
            .and_then(|ws| ws.dimension.clone())
            .ok_or_else(|| ReadError::new("open_failed", "worksheet has no extent"))
    }

    /// Values of `a1_range` (e.g. `A1:D100`, or one cell) as rows of exactly the range's width.
    pub fn read_range(
        &mut self,
        sheet: usize,
        a1_range: &str,
    ) -> Result<Vec<Vec<DumpCellValue>>, ReadError> {
        let range = parse_a1_range(a1_range)?;
        let (r0, c0, r1, c1) = (
            range.start.row,
            range.start.col,
            range.end.row,
            range.end.col,
        );
        self.read_grid(sheet, r0, r1, c0, c1)
    }

    /// Rows `r0..=r1` (zero-based) from column 0 to `c1`; parses only up to `r1`.
    pub fn read_block(
        &mut self,
        sheet: usize,
        r0: u32,
        r1: u32,
        c1: u32,
    ) -> Result<Vec<RowValues>, ReadError> {
        let grid = self.read_grid(sheet, r0, r1, 0, c1)?;
        Ok(grid
            .into_iter()
            .enumerate()
            .map(|(i, row)| (r0 + i as u32, row))
            .collect())
    }

    fn read_grid(
        &mut self,
        sheet: usize,
        r0: u32,
        r1: u32,
        c0: u32,
        c1: u32,
    ) -> Result<Vec<Vec<DumpCellValue>>, ReadError> {
        self.load(sheet, r0, r1, c0, c1)?;
        self.fill(sheet, r0, r1, c0, c1)
    }

    /// The lazy loader parses from the top of the sheet and stops after `r1` (plus its slop).
    fn load(&mut self, sheet: usize, r0: u32, r1: u32, c0: u32, c1: u32) -> Result<(), ReadError> {
        let view = ViewportRect { r0, c0, r1, c1 };
        self.view
            .ensure_sheet(sheet, view)
            .map(|_| ())
            .map_err(|e| {
                if e.contains("out of range") {
                    ReadError::new("sheet_not_found", e)
                } else {
                    ReadError::from_open(e)
                }
            })
    }

    fn fill(
        &mut self,
        sheet: usize,
        r0: u32,
        r1: u32,
        c0: u32,
        c1: u32,
    ) -> Result<Vec<Vec<DumpCellValue>>, ReadError> {
        let ws = self
            .view
            .sheet(sheet)
            .ok_or_else(|| ReadError::new("sheet_not_found", "sheet was not loaded"))?;
        let height = (r1 - r0 + 1) as usize;
        let width = (c1 - c0 + 1) as usize;
        let mut grid = vec![vec![DumpCellValue::Null; width]; height];
        for cell in &ws.cells {
            if cell.row >= r0 && cell.row <= r1 && cell.col >= c0 && cell.col <= c1 {
                grid[(cell.row - r0) as usize][(cell.col - c0) as usize] = cell.value.clone();
            }
        }
        Ok(grid)
    }
}

fn first_window() -> ViewportRect {
    ViewportRect {
        r0: 0,
        c0: 0,
        r1: 0,
        c1: 0,
    }
}

/// `A1:D100` or a single cell `B2` (inclusive, zero-based result, normalised start ≤ end).
pub fn parse_a1_range(text: &str) -> Result<CellRange, ReadError> {
    let bad = || ReadError::new("bad_range", format!("bad A1 range: {text}"));
    let (a, b) = text.split_once(':').unwrap_or((text, text));
    let a = parse_address(a.trim()).ok_or_else(bad)?;
    let b = parse_address(b.trim()).ok_or_else(bad)?;
    let (r0, r1) = (a.row.min(b.row), a.row.max(b.row));
    let (c0, c1) = (a.col.min(b.col), a.col.max(b.col));
    Ok(CellRange {
        start: crate::model::CellAddress { row: r0, col: c0 },
        end: crate::model::CellAddress { row: r1, col: c1 },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nitro_xml_opc::zip::{Bytes, ZipError};
    use std::sync::atomic::{AtomicU64, Ordering};

    /// In-memory source that counts the bytes handed out.
    struct Counting {
        data: Vec<u8>,
        served: Arc<AtomicU64>,
    }

    impl RangeSource for Counting {
        fn len(&self) -> Result<u64, ZipError> {
            Ok(self.data.len() as u64)
        }
        fn read_at(&self, off: u64, len: u32) -> Result<Bytes, ZipError> {
            self.served.fetch_add(u64::from(len), Ordering::Relaxed);
            self.data.read_at(off, len)
        }
    }

    #[test]
    fn range_open_matches_bytes_open_through_positional_reads() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../fixtures/generated/xlsx/cells_1k.xlsx"
        );
        let data = std::fs::read(path).expect("cells_1k.xlsx fixture");
        let served = Arc::new(AtomicU64::new(0));
        let source = Counting {
            data: data.clone(),
            served: Arc::clone(&served),
        };
        let mut ranged = SheetReader::open_range(Arc::new(source)).expect("open range");
        let mut whole = SheetReader::open_bytes(&data).expect("open bytes");
        assert_eq!(
            ranged.read_block(0, 0, 9, 3).expect("range block"),
            whole.read_block(0, 0, 9, 3).expect("bytes block")
        );
        assert!(served.load(Ordering::Relaxed) > 0, "no positional reads");
    }

    #[test]
    fn bad_ranges_and_sheets_have_codes() {
        assert_eq!(parse_a1_range("A1:").unwrap_err().code, "bad_range");
        let r = parse_a1_range("D100:A1").unwrap();
        assert_eq!(
            (r.start.row, r.start.col, r.end.row, r.end.col),
            (0, 0, 99, 3)
        );
    }
}
