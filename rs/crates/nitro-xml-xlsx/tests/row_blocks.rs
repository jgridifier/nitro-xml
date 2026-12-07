// SPDX-License-Identifier: MIT
#![cfg(not(target_arch = "wasm32"))]

//! Row-block worksheet parser (#736): early first block on `cells_1m.xlsx`, and the iterator's full
//! parse equals the one-shot parse on the sample and generated fixtures.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use nitro_xml_opc::opc::Package;
use nitro_xml_opc::write::PackageWriter;
use nitro_xml_xlsx::model::{ActiveWorksheet, DumpCell, WorkbookSlice};
use nitro_xml_xlsx::row_blocks::{RowBlock, RowBlockParser, RowBlocks};
use nitro_xml_xlsx::sheet_data::{store_to_dump_cells_with_sst, CellContext};
use nitro_xml_xlsx::workbook::load_workbook_meta;
use nitro_xml_xlsx::worksheet::{load_dynamic_cells, parse_worksheet, WorksheetContext};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// Returns at most `max` bytes per `read`, so chunk boundaries land inside tags and attributes.
struct Trickle<R> {
    inner: R,
    max: usize,
}

impl<R: Read> Read for Trickle<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = buf.len().min(self.max);
        self.inner.read(&mut buf[..n])
    }
}

struct Opened {
    bytes: Vec<u8>,
    book: WorkbookSlice,
    dynamic_cells: HashSet<u32>,
}

fn open(path: &Path) -> Opened {
    let bytes = std::fs::read(path).unwrap_or_else(|e| {
        panic!(
            "{} is missing ({e}); generate it with `python3 fixtures/gen/generate.py --id <fixture id>`",
            path.display()
        )
    });
    let book = load_workbook_meta(&bytes).expect("workbook meta");
    let mut pkg = Package::open(&bytes).expect("open package");
    let dynamic_cells = load_dynamic_cells(&mut pkg, "xl/workbook.xml");
    Opened {
        bytes,
        book,
        dynamic_cells,
    }
}

fn ws_context(o: &Opened) -> WorksheetContext {
    WorksheetContext {
        shared_strings: o.book.shared_strings.clone(),
        xf_map: o.book.xf_map.clone(),
        date1904: o.book.date1904,
        palette: o.book.palette.clone(),
        dxfs: o.book.dxfs.clone(),
        dynamic_cells: o.dynamic_cells.clone(),
        warnings: Vec::new(),
    }
}

/// One-shot parse of sheet `index`, with its dump cells materialised, and the warnings it raised.
fn full_parse(o: &Opened, index: usize) -> (ActiveWorksheet, Vec<String>) {
    let stub = &o.book.sheets[index];
    let mut pkg = Package::open(&o.bytes).expect("open package");
    let mut ctx = ws_context(o);
    let mut ws = parse_worksheet(
        &mut ctx,
        &mut pkg,
        stub.part_name.as_deref().expect("worksheet part"),
        &stub.name,
        stub.sheet_id,
        stub.state,
    );
    ws.ensure_dump_cells(&o.book.shared_strings);
    (ws, ctx.warnings)
}

fn cell_context<'a>(o: &'a Opened, warnings: &'a mut Vec<String>) -> CellContext<'a> {
    CellContext {
        shared_strings: &o.book.shared_strings,
        xf_map: &o.book.xf_map,
        date1904: o.book.date1904,
        palette: o.book.palette.as_deref(),
        dynamic_cells: &o.dynamic_cells,
        warnings,
    }
}

fn dump(o: &Opened, block: &RowBlock) -> Vec<DumpCell> {
    store_to_dump_cells_with_sst(&block.store, &o.book.shared_strings)
}

fn sheet_part_bytes(o: &Opened, index: usize) -> Vec<u8> {
    let mut pkg = Package::open(&o.bytes).expect("open package");
    pkg.take_text(o.book.sheets[index].part_name.as_deref().expect("part"))
        .expect("read part")
        .expect("part exists")
        .into_bytes()
}

fn fixture_files() -> Vec<PathBuf> {
    let root = repo_root();
    let mut files = Vec::new();
    for dir in ["demo/samples", "fixtures/generated/xlsx"] {
        let Ok(rd) = std::fs::read_dir(root.join(dir)) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let big = entry
                .metadata()
                .map(|m| m.len() > 1_000_000)
                .unwrap_or(false);
            // The 1M-cell tiers are covered by `first_block_inflates_under_two_percent`.
            if p.extension().is_some_and(|e| e == "xlsx") && !big {
                files.push(p);
            }
        }
    }
    files.sort();
    files
}

#[test]
fn iterator_full_parse_equals_one_shot_parse() {
    // Catches: block-wise parsing losing state that the one-shot parse keeps (shared-formula masters,
    // spill anchors, row info, post-sheetData merges) so a full iteration differs from `parse_worksheet`.
    let files = fixture_files();
    assert!(
        files.iter().any(|p| p.ends_with("sample.xlsx")),
        "demo/samples/sample.xlsx must be part of the corpus"
    );
    assert!(
        files.len() >= 4,
        "generated xlsx fixtures missing: {files:?}"
    );
    for path in files {
        let o = open(&path);
        for index in 0..o.book.sheets.len() {
            if o.book.sheets[index].part_name.is_none() {
                continue;
            }
            let (ws, want_warnings) = full_parse(&o, index);
            let part = sheet_part_bytes(&o, index);
            for block_rows in [1usize, 7, 256, usize::MAX] {
                for trickle in [1usize, 13, 4096] {
                    if trickle == 1 && part.len() > 300_000 {
                        continue;
                    }
                    let label = format!(
                        "{} sheet {index} block {block_rows} chunk {trickle}",
                        path.display()
                    );
                    let mut warnings = Vec::new();
                    let reader = Trickle {
                        inner: Cursor::new(&part),
                        max: trickle,
                    };
                    let mut blocks =
                        RowBlocks::new(reader, cell_context(&o, &mut warnings), block_rows);
                    let head = blocks
                        .read_head()
                        .unwrap_or_else(|e| panic!("{label}: {e}"))
                        .clone();
                    assert_eq!(head.columns, ws.columns, "{label}: columns");
                    assert_eq!(head.default_row_height, ws.default_row_height, "{label}");
                    assert_eq!(head.default_col_width, ws.default_col_width, "{label}");
                    assert_eq!(head.format, ws.format, "{label}: sheetFormatPr");
                    assert_eq!(head.view, ws.view, "{label}: sheetViews");
                    let mut cells = Vec::new();
                    let mut row_info: HashMap<u32, _> = HashMap::new();
                    let mut rows = 0usize;
                    for block in blocks.by_ref() {
                        let block = block.unwrap_or_else(|e| panic!("{label}: {e}"));
                        assert!(block.row_count <= block_rows, "{label}: block too large");
                        rows += block.row_count;
                        cells.extend(dump(&o, &block));
                        row_info.extend(block.row_info);
                    }
                    assert!(blocks.parser().is_complete(), "{label}: not complete");
                    assert_eq!(
                        blocks.parser().merges(),
                        ws.merges.as_slice(),
                        "{label}: merges"
                    );
                    assert_eq!(cells, ws.cells, "{label}: cells");
                    let want_info: HashMap<u32, _> =
                        ws.row_info.iter().map(|(k, v)| (*k, v.clone())).collect();
                    assert_eq!(row_info, want_info, "{label}: row info");
                    let _ = rows;
                    drop(blocks);
                    assert_eq!(warnings, want_warnings, "{label}: warnings");
                }
            }
        }
    }
}

fn synthetic_part(sheet_data: &str, before: &str, after: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:x14ac="http://schemas.microsoft.com/office/spreadsheetml/2009/9/ac">{before}<sheetData>{sheet_data}</sheetData>{after}</worksheet>"#
    )
    .into_bytes()
}

fn run_blocks(
    part: &[u8],
    block_rows: usize,
    dynamic: &HashSet<u32>,
) -> (
    Vec<DumpCell>,
    Vec<RowBlock>,
    Vec<nitro_xml_xlsx::model::CellRange>,
) {
    let mut warnings = Vec::new();
    let ctx = CellContext {
        shared_strings: &[],
        xf_map: &[],
        date1904: false,
        palette: None,
        dynamic_cells: dynamic,
        warnings: &mut warnings,
    };
    let mut parser = RowBlockParser::new(ctx, block_rows);
    let mut blocks = Vec::new();
    for chunk in part.chunks(3) {
        parser.feed(chunk, &mut blocks).expect("feed");
    }
    parser.finish().expect("finish");
    let merges = parser.merges().to_vec();
    let mut cells = Vec::new();
    for b in &blocks {
        cells.extend(store_to_dump_cells_with_sst(&b.store, &[]));
    }
    (cells, blocks, merges)
}

fn one_shot(part: &[u8], dynamic: &HashSet<u32>) -> Vec<DumpCell> {
    let xml = std::str::from_utf8(part).unwrap();
    let open = xml.find("<sheetData>").unwrap() + "<sheetData>".len();
    let close = xml.find("</sheetData>").unwrap();
    let mut warnings = Vec::new();
    let mut ctx = CellContext {
        shared_strings: &[],
        xf_map: &[],
        date1904: false,
        palette: None,
        dynamic_cells: dynamic,
        warnings: &mut warnings,
    };
    let mut store = nitro_xml_xlsx::cells::CellStore::new();
    let mut row_info = HashMap::new();
    nitro_xml_xlsx::sheet_data::read_sheet_data_xml(
        &mut ctx,
        &xml[open..close],
        &mut store,
        &mut row_info,
    );
    store_to_dump_cells_with_sst(&store, &[])
}

#[test]
fn shared_formulas_and_spills_cross_block_boundaries() {
    // Catches: shared-formula children in a later block losing their master (formula dropped) and
    // dynamic-array spill ranges not reaching cells that arrive in a later block.
    let rows = concat!(
        r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="shared" ref="B1:B4" si="0">A1*2</f><v>2</v></c></row>"#,
        r#"<row r="2"><c r="A2"><v>2</v></c><c r="B2"><f t="shared" si="0"/><v>4</v></c></row>"#,
        r#"<row r="3"><c r="C3" cm="1"><f t="array" ref="C3:C5">SEQUENCE(3)</f><v>1</v></c></row>"#,
        r#"<row r="4"><c r="A4"><v>4</v></c><c r="B4"><f t="shared" si="0"/><v>8</v></c><c r="C4"><v>2</v></c></row>"#,
        r#"<row r="5"><c r="C5"><v>3</v></c></row>"#,
    );
    let part = synthetic_part(rows, "", "");
    let dynamic: HashSet<u32> = [1].into_iter().collect();
    let want = one_shot(&part, &dynamic);
    assert!(
        want.iter()
            .any(|c| c.row == 3 && c.col == 1 && c.formula.as_deref() == Some("A4*2")),
        "fixture must exercise a shared child: {want:?}"
    );
    assert!(
        want.iter()
            .any(|c| c.row == 4 && c.col == 2 && c.spill_anchor().is_some()),
        "fixture must exercise a spill into a later row"
    );
    for block_rows in [1, 2, 3, 100] {
        let (cells, ..) = run_blocks(&part, block_rows, &dynamic);
        assert_eq!(cells, want, "block_rows {block_rows}");
    }
}

#[test]
fn gaps_self_closing_rows_inline_strings_and_trailer_merges() {
    // Catches: row-gap / `<row/>` / inlineStr handling in the block splitter, and merges declared
    // after `<sheetData>` being dropped or reported before the parse completes.
    let rows = concat!(
        r#"<row r="2" ht="30" customHeight="1"><c r="A2" t="inlineStr"><is><t>a&lt;/row&gt;</t></is></c></row>"#,
        r#"<row r="5"/>"#,
        r#"<!-- </row> --><row r="9" x14ac:dyDescent="0.25"><c r="B9"><v>9</v></c></row>"#,
    );
    let before = r#"<dimension ref="A2:B9"/><sheetFormatPr defaultRowHeight="15"/><cols><col min="1" max="2" width="12" customWidth="1"/></cols>"#;
    let after = r#"<mergeCells count="1"><mergeCell ref="A2:B3"/></mergeCells>"#;
    let part = synthetic_part(rows, before, after);
    let dynamic = HashSet::new();
    let mut warnings = Vec::new();
    let ctx = CellContext {
        shared_strings: &[],
        xf_map: &[],
        date1904: false,
        palette: None,
        dynamic_cells: &dynamic,
        warnings: &mut warnings,
    };
    let mut parser = RowBlockParser::new(ctx, 2);
    let mut blocks = Vec::new();
    let split = part.len() - after.len() - "</worksheet>".len() + 5;
    parser.feed(&part[..split], &mut blocks).unwrap();
    let head = parser.head().expect("head parsed before rows finish");
    assert_eq!(head.dimension.as_ref().map(|d| d.end.row), Some(8));
    assert_eq!(head.columns.len(), 1);
    assert!(
        parser.merges().is_empty(),
        "merges after sheetData are not known yet"
    );
    assert!(!parser.is_complete());
    parser.feed(&part[split..], &mut blocks).unwrap();
    parser.finish().unwrap();
    assert!(parser.is_complete());
    assert_eq!(parser.merges().len(), 1, "merges are exact once complete");
    assert_eq!(
        blocks.iter().map(|b| b.row_count).collect::<Vec<_>>(),
        vec![2, 1]
    );
    assert_eq!((blocks[0].first_row, blocks[0].last_row), (1, 4));
    assert_eq!((blocks[1].first_row, blocks[1].last_row), (8, 8));
    assert_eq!(
        blocks[0].row_info.get(&1).and_then(|r| r.height),
        Some(30.0)
    );
    let (cells, ..) = run_blocks(&part, 2, &dynamic);
    assert_eq!(cells, one_shot(&part, &dynamic));
}

#[test]
fn truncated_part_is_an_error_not_a_short_result() {
    // Catches: a part cut off mid-sheetData silently yielding fewer rows instead of failing.
    let part = synthetic_part(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#, "", "");
    let cut = &part[..part.len() - "</sheetData></worksheet>".len() - 8];
    let dynamic = HashSet::new();
    let mut warnings = Vec::new();
    let ctx = CellContext {
        shared_strings: &[],
        xf_map: &[],
        date1904: false,
        palette: None,
        dynamic_cells: &dynamic,
        warnings: &mut warnings,
    };
    let mut parser = RowBlockParser::new(ctx, 4);
    let mut blocks = Vec::new();
    parser.feed(cut, &mut blocks).unwrap();
    let err = parser.finish().unwrap_err();
    assert_eq!(err.code(), "xlsx_sheet_truncated");
}

/// A workbook shaped like the generated `cells_1m.xlsx` tier (31,000 rows x 20 columns, one
/// sheet): `cells_1k.xlsx` with its sheet part swapped for a synthetic one. The real tier is
/// git-ignored and not generated by the `rust` CI step, so the test builds its own copy.
fn million_cell_workbook() -> Vec<u8> {
    let base = std::fs::read(repo_root().join("fixtures/generated/xlsx/cells_1k.xlsx"))
        .expect("cells_1k.xlsx is committed");
    let meta = load_workbook_meta(&base).expect("workbook meta");
    let part = meta.sheets[0].part_name.clone().expect("sheet part");
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:T31000"/><sheetViews><sheetView workbookViewId="0"/></sheetViews><sheetData>"#,
    );
    for r in 1..=31_000u32 {
        xml.push_str(&format!(r#"<row r="{r}">"#));
        for c in 0..20u32 {
            let col = (b'A' + c as u8) as char;
            let n = (r * 37 + c * 11) % 1_000_003;
            if c % 5 == 4 {
                xml.push_str(&format!(
                    r#"<c r="{col}{r}" t="str"><f>"s"&amp;{n}</f><v>s{n}</v></c>"#
                ));
            } else {
                xml.push_str(&format!(r#"<c r="{col}{r}"><v>{n}.25</v></c>"#));
            }
        }
        xml.push_str("</row>");
    }
    xml.push_str(
        r#"</sheetData><mergeCells count="1"><mergeCell ref="A1:B2"/></mergeCells></worksheet>"#,
    );
    let mut writer = PackageWriter::open(&base).expect("writer");
    writer.replace(&part, xml.into_bytes());
    writer.finish().expect("save")
}

#[test]
fn first_block_inflates_under_two_percent() {
    // Catches: the viewer's first screen of a million-row sheet still needing the whole sheet part
    // inflated and parsed before any row is available.
    let bytes = million_cell_workbook();
    let o = Opened {
        book: load_workbook_meta(&bytes).expect("workbook meta"),
        dynamic_cells: HashSet::new(),
        bytes,
    };
    let part = o.book.sheets[0].part_name.clone().expect("sheet part");

    let mut total = 0u64;
    let mut pkg = Package::open(&o.bytes).expect("open package");
    pkg.stream_part(&part, |chunk| {
        total += chunk.len() as u64;
        true
    })
    .expect("stream")
    .expect("part exists");
    assert!(
        total > 10_000_000,
        "fixture should be a large sheet, got {total} bytes"
    );

    let mut warnings = Vec::new();
    let mut parser = RowBlockParser::new(cell_context(&o, &mut warnings), 256);
    let mut first: Option<RowBlock> = None;
    let mut inflated = 0u64;
    let mut pkg = Package::open(&o.bytes).expect("open package");
    let finished = pkg
        .stream_part(&part, |chunk| {
            inflated += chunk.len() as u64;
            let mut out = Vec::new();
            parser.feed(chunk, &mut out).expect("feed");
            if let Some(b) = out.into_iter().next() {
                first = Some(b);
                return false;
            }
            true
        })
        .expect("stream")
        .expect("part exists");
    assert!(!finished, "inflate must stop after the first block");
    let first = first.expect("a block");
    assert!(
        inflated * 50 < total,
        "first block needed {inflated} of {total} inflated bytes (>= 2%)"
    );
    assert_eq!(first.row_count, 256);
    assert!(
        parser.merges().is_empty(),
        "merges after sheetData are not known yet"
    );

    let (ws, _) = full_parse(&o, 0);
    let want: Vec<DumpCell> = ws
        .cells
        .iter()
        .filter(|c| c.row <= first.last_row)
        .cloned()
        .collect();
    assert_eq!(want.len(), 256 * 20);
    assert_eq!(
        dump(&o, &first),
        want,
        "first block cells equal the full parse"
    );
    assert_eq!(ws.merges.len(), 1);
}
