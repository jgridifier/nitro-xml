// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/read/worksheet.ts; changes listed in PROVENANCE.md.
//! Parse one worksheet part (Stage 16).

use std::collections::{HashMap, HashSet};

use nitro_xml_opc::opc::Package;
use nitro_xml_opc::xml::parse_xml_str;
use nitro_xml_opc::xml::Element;

use crate::address::parse_range;
use crate::cells::CellStore;
use crate::cf::read_conditional_formats;
use crate::drawing::load_sheet_drawings;
use crate::hyperlinks::read_hyperlinks;
use crate::metadata::parse_dynamic_array_metadata;
use crate::model::{ActiveWorksheet, DifferentialStyle, SharedString};
use crate::notes::load_notes;
use crate::sheet_data::{
    read_sheet_data_element, read_sheet_data_xml, read_sheet_data_xml_with_state, CellContext,
    SheetDataState,
};
use crate::sheet_data_source::{sheet_data_bounds, SheetDataBounds};
use crate::sheet_props::{
    read_auto_filter, read_columns, read_data_validations, read_sheet_format, read_sheet_view,
    read_x14_data_validations,
};
use crate::sparklines::{extract_ext_lst, read_sparkline_groups_from_ext};
use crate::xml_util::{att, elements, x_children};

pub struct WorksheetContext {
    pub shared_strings: Vec<SharedString>,
    pub xf_map: Vec<u32>,
    pub date1904: bool,
    pub palette: Option<Vec<String>>,
    pub dxfs: Vec<DifferentialStyle>,
    pub dynamic_cells: HashSet<u32>,
    pub warnings: Vec<String>,
}

pub fn parse_worksheet(
    ctx: &mut WorksheetContext,
    pkg: &mut Package,
    part_name: &str,
    name: &str,
    sheet_id: u32,
    state: crate::model::SheetState,
) -> ActiveWorksheet {
    parse_worksheet_prepared(ctx, pkg, part_name, name, sheet_id, state, None)
}

/// Rows of one worksheet's `<sheetData>` read a slice at a time (#1399), so a 1,000,000-cell sheet
/// does not stop the worker for the whole read. [`Self::begin`] reads the part, [`Self::step`]
/// reads rows until the caller is out of time, and [`parse_worksheet_prepared`] finishes the sheet
/// from what was read: the same worksheet [`parse_worksheet`] returns.
pub struct SheetDataJob {
    xml: Option<String>,
    bounds: Option<SheetDataBounds>,
    /// `</row>`, or `</x:row>` when the part's rows carry a prefix.
    row_close: String,
    /// Next unread byte of `sheetData`.
    pos: usize,
    store: CellStore,
    row_info: HashMap<u32, crate::model::RowInfo>,
    state: SheetDataState,
}

/// Bytes of rows read between two looks at the clock (about 12,000 plain cells).
const ROWS_SLICE_BYTES: usize = 256 * 1024;

#[cfg(test)]
thread_local! {
    /// Tests read in tiny slices so a small sheet crosses many slice ends.
    pub(crate) static TEST_SLICE_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(ROWS_SLICE_BYTES) };
}

#[cfg(not(test))]
fn slice_bytes() -> usize {
    ROWS_SLICE_BYTES
}

#[cfg(test)]
fn slice_bytes() -> usize {
    TEST_SLICE_BYTES.with(std::cell::Cell::get)
}

impl SheetDataJob {
    /// Read (inflate and check) the part. Its rows are read by [`Self::step`].
    pub fn begin(pkg: &mut Package, part_name: &str) -> Self {
        let xml = nitro_xml_opc::opc::repair::ok_or_note(part_name, pkg.take_text(part_name));
        let bounds = xml.as_deref().and_then(sheet_data_bounds);
        let mut store = CellStore::new();
        let mut row_close = String::from("</row>");
        let mut pos = 0;
        if let (Some(xml), Some(b)) = (xml.as_deref(), bounds.as_ref()) {
            let prefix = b.sheet_data_tag.strip_suffix("sheetData").unwrap_or("");
            row_close = format!("</{prefix}row>");
            pos = b.inner_start;
            if let Some(cells) = claimed_cells(&xml[..b.inner_start], prefix, xml.len()) {
                store.reserve(cells);
            }
        }
        Self {
            xml,
            bounds,
            row_close,
            pos,
            store,
            row_info: HashMap::new(),
            state: SheetDataState::deferring_spills(),
        }
    }

    /// Every row read (or nothing to read here: a part without a plain `sheetData` is read whole
    /// when the sheet is finished).
    pub fn is_done(&self) -> bool {
        self.bounds.as_ref().is_none_or(|b| self.pos >= b.inner_end)
    }

    /// Percent of the rows read.
    pub fn percent(&self) -> u32 {
        match &self.bounds {
            Some(b) if b.inner_end > b.inner_start => {
                let done = self.pos.saturating_sub(b.inner_start) as u64;
                let all = (b.inner_end - b.inner_start) as u64;
                (done * 100 / all).min(100) as u32
            }
            _ => 100,
        }
    }

    /// Read rows until `out_of_time()` (asked after each slice of rows) or the last row.
    pub fn step(
        &mut self,
        ctx: &mut WorksheetContext,
        part_name: &str,
        mut out_of_time: impl FnMut() -> bool,
    ) {
        let (Some(xml), Some(b)) = (self.xml.as_deref(), self.bounds.as_ref()) else {
            return;
        };
        nitro_xml_opc::opc::repair::set_context(part_name);
        let mut cell_ctx = CellContext {
            shared_strings: &ctx.shared_strings,
            xf_map: &ctx.xf_map,
            date1904: ctx.date1904,
            palette: ctx.palette.as_deref(),
            dynamic_cells: &ctx.dynamic_cells,
            warnings: &mut ctx.warnings,
        };
        while self.pos < b.inner_end {
            let end = row_boundary(xml, self.pos + slice_bytes(), b.inner_end, &self.row_close);
            read_sheet_data_xml_with_state(
                &mut cell_ctx,
                &xml[self.pos..end],
                &mut self.store,
                &mut self.row_info,
                &mut self.state,
            );
            self.pos = end;
            if out_of_time() {
                break;
            }
        }
    }
}

/// The end of the first row that closes at or after `from` and is followed by a row with its own
/// `r` (or by nothing): a block that starts there numbers its rows as the whole part would.
fn row_boundary(xml: &str, from: usize, end: usize, row_close: &str) -> usize {
    let hay = &xml.as_bytes()[..end];
    let mut at = from;
    while at < end {
        let Some(i) = memchr::memmem::find(&hay[at..], row_close.as_bytes()) else {
            return end;
        };
        let cut = at + i + row_close.len();
        let next = &hay[cut..];
        let next = &next[next.iter().take_while(|b| b.is_ascii_whitespace()).count()..];
        let tag_end = memchr::memchr(b'>', next).unwrap_or(next.len());
        let tag = &next[..tag_end];
        let row_open = &row_close.as_bytes()[2..row_close.len() - 1];
        let is_row = tag.first() == Some(&b'<')
            && tag[1..].starts_with(row_open)
            && tag
                .get(1 + row_open.len())
                .is_none_or(|b| b.is_ascii_whitespace() || *b == b'/');
        let has_r = tag
            .windows(3)
            .any(|w| w[0].is_ascii_whitespace() && w[1] == b'r' && w[2] == b'=');
        if !is_row || has_r {
            return cut;
        }
        at = cut;
    }
    end
}

/// Cells `<dimension>` claims, bounded by the part's length as [`parse_worksheet`] bounds it.
fn claimed_cells(head: &str, prefix: &str, part_len: usize) -> Option<usize> {
    let open = format!("<{prefix}dimension");
    let at = memchr::memmem::find(head.as_bytes(), open.as_bytes())?;
    let tag = &head[at..];
    let tag = &tag[..tag.find('>')?];
    let r = tag.find("ref=")? + 4;
    let quote = tag[r..].chars().next()?;
    let value = &tag[r + 1..];
    let dim = parse_range(&value[..value.find(quote)?])?;
    let rows = dim.end.row.saturating_sub(dim.start.row) + 1;
    let cols = dim.end.col.saturating_sub(dim.start.col) + 1;
    Some((u64::from(rows) * u64::from(cols)).min((part_len / 8) as u64) as usize)
}

/// [`parse_worksheet`], with the rows of `<sheetData>` already read (or partly read) by `job`.
pub fn parse_worksheet_prepared(
    ctx: &mut WorksheetContext,
    pkg: &mut Package,
    part_name: &str,
    name: &str,
    sheet_id: u32,
    state: crate::model::SheetState,
    job: Option<SheetDataJob>,
) -> ActiveWorksheet {
    let mut store = CellStore::new();
    let mut row_info: HashMap<u32, crate::model::RowInfo> = HashMap::new();
    let mut read_rows: Option<SheetDataBounds> = None;
    // Take ownership (no text_cache retain). Keep one full-part buffer and borrow
    // sheetData from it — avoid cloning the cell XML alongside the cache + shell.
    let xml_owned = match job {
        Some(mut job) => {
            job.step(ctx, part_name, || false);
            if job.bounds.is_some() {
                job.state.mark_spills(&mut job.store);
                store = job.store;
                row_info = job.row_info;
                read_rows = job.bounds;
            }
            job.xml
        }
        None => nitro_xml_opc::opc::repair::ok_or_note(part_name, pkg.take_text(part_name)),
    };

    if xml_owned.is_none() {
        nitro_xml_opc::opc::repair::note(
            part_name,
            nitro_xml_opc::opc::repair::What::Dropped,
            format!("sheet \"{name}\" could not be read; it was loaded empty"),
        );
        push_warn(
            &mut ctx.warnings,
            format!("Sheet \"{name}\" has no part {part_name}; it was loaded empty."),
        );
        return empty_worksheet(
            name,
            sheet_id,
            state,
            Some(part_name.to_owned()),
            store,
            row_info,
        );
    }
    let xml = xml_owned.unwrap();
    let data_tables = crate::data_table::scan_worksheet(&xml);
    let rows_read = read_rows.is_some();
    let bounds = read_rows.or_else(|| sheet_data_bounds(&xml));
    let shell = match &bounds {
        Some(b) => b.shell_xml.as_str(),
        None => xml.as_str(),
    };
    let page_layout = crate::page_layout::PageLayout::read(shell);
    let doc = match parse_xml_str(shell) {
        Ok(d) => d,
        Err(e) => {
            nitro_xml_opc::opc::repair::note(
                part_name,
                nitro_xml_opc::opc::repair::What::Dropped,
                format!("sheet \"{name}\" could not be parsed ({e}); it was loaded empty"),
            );
            // Loaded empty, also when a job already read its rows.
            return empty_worksheet(
                name,
                sheet_id,
                state,
                Some(part_name.to_owned()),
                CellStore::new(),
                HashMap::new(),
            );
        }
    };
    let root = &doc.root;
    let mut by_name: HashMap<String, &Element> = HashMap::new();
    let mut cf_blocks: Vec<&Element> = Vec::new();
    for node in elements(root) {
        if node.local == "conditionalFormatting" {
            cf_blocks.push(node);
        } else if !by_name.contains_key(&node.local) {
            by_name.insert(node.local.clone(), node);
        }
    }
    cap_cf_blocks(&mut cf_blocks, name, part_name);
    let view = read_sheet_view(by_name.get("sheetViews").copied());
    let (default_row_height, default_col_width, format) =
        read_sheet_format(by_name.get("sheetFormatPr").copied());
    let columns = read_columns(by_name.get("cols").copied(), &ctx.xf_map);
    let merges_parent = by_name.get("mergeCells").copied().unwrap_or(root);
    let merges = x_children(merges_parent, "mergeCell")
        .into_iter()
        .filter_map(|node| att(Some(node), "ref").and_then(parse_range))
        .collect();

    if let Some(dim) = by_name
        .get("dimension")
        .filter(|_| !rows_read)
        .and_then(|n| att(Some(n), "ref"))
        .and_then(parse_range)
    {
        let rows = dim.end.row.saturating_sub(dim.start.row) + 1;
        let cols = dim.end.col.saturating_sub(dim.start.col) + 1;
        // `<dimension>` is attacker-controlled: A1:XFD1048576 would reserve 17 billion cells and
        // abort the worker. A cell takes at least 8 bytes of XML, so the part length bounds it.
        let claimed = u64::from(rows) * u64::from(cols);
        let possible = (xml.len() / 8) as u64;
        store.reserve(claimed.min(possible) as usize);
    }
    nitro_xml_opc::opc::repair::set_context(part_name);
    let mut cell_ctx = CellContext {
        shared_strings: &ctx.shared_strings,
        xf_map: &ctx.xf_map,
        date1904: ctx.date1904,
        palette: ctx.palette.as_deref(),
        dynamic_cells: &ctx.dynamic_cells,
        warnings: &mut ctx.warnings,
    };
    if rows_read {
        // Read by the job, a slice at a time.
    } else if let Some(b) = &bounds {
        read_sheet_data_xml(
            &mut cell_ctx,
            &xml[b.inner_start..b.inner_end],
            &mut store,
            &mut row_info,
        );
    } else if let Some(data) = by_name.get("sheetData") {
        read_sheet_data_element(&mut cell_ctx, data, &mut store, &mut row_info);
    }
    store.shrink_to_fit();
    // Drop the full part (and cell borrow); keep only the small emptied shell for extLst.
    let shell_owned = match bounds {
        Some(b) => {
            drop(xml);
            b.shell_xml
        }
        None => xml,
    };

    let ext_lst = extract_ext_lst(&shell_owned);
    let sparkline_groups = by_name
        .get("extLst")
        .map(|e| read_sparkline_groups_from_ext(e))
        .unwrap_or_default();
    let mut data_validations = read_data_validations(by_name.get("dataValidations").copied());
    if let Some(ext) = by_name.get("extLst") {
        data_validations.extend(read_x14_data_validations(ext));
    }
    let auto_filter = read_auto_filter(by_name.get("autoFilter").copied());
    let notes = load_notes(pkg, part_name);
    let hyperlinks = read_hyperlinks(pkg, part_name, by_name.get("hyperlinks").copied());
    let mut warn = |m: String| push_warn(&mut ctx.warnings, m);
    let drawings = load_sheet_drawings(pkg, part_name, Some(root), &mut warn);
    let mut conditional_formats =
        read_conditional_formats(&cf_blocks, &ctx.dxfs, ctx.palette.as_deref(), &mut warn);
    crate::cf::link_data_bar_extensions(&mut conditional_formats, &ext_lst);
    let pivot_tables =
        crate::pivot::read_pivot_tables(pkg, part_name, sheet_id, ctx.date1904, &mut warn);
    let tables = crate::table::read_tables(pkg, part_name, &mut warn);
    ActiveWorksheet {
        name: name.to_owned(),
        sheet_id,
        state,
        part_name: Some(part_name.to_owned()),
        default_row_height,
        default_col_width,
        format,
        view,
        columns,
        merges,
        row_info: row_info.into_iter().collect(),
        // Living store: materialize DumpCell only via ensure_dump_cells / to_json_with_sst.
        cell_store: Some(store),
        cells: Vec::new(),
        cell_pos: Default::default(),
        data_validations,
        notes,
        hyperlinks,
        ext_lst,
        sparkline_groups,
        drawings,
        conditional_formats,
        auto_filter,
        pivot_tables,
        tables,
        data_tables,
        dimension: None,
        fitted: Default::default(),
        ignored_errors: crate::error_check::read_ignored_errors(
            by_name.get("ignoredErrors").copied(),
        ),
        page_layout,
    }
}

fn empty_worksheet(
    name: &str,
    sheet_id: u32,
    state: crate::model::SheetState,
    part_name: Option<String>,
    store: CellStore,
    row_info: HashMap<u32, crate::model::RowInfo>,
) -> ActiveWorksheet {
    ActiveWorksheet {
        name: name.to_owned(),
        sheet_id,
        state,
        part_name,
        default_row_height: 15.0,
        default_col_width: None,
        format: None,
        view: crate::sheet_props::default_sheet_view(),
        columns: Vec::new(),
        merges: Vec::new(),
        row_info: row_info.into_iter().collect(),
        cell_store: Some(store),
        cells: Vec::new(),
        cell_pos: Default::default(),
        data_validations: Vec::new(),
        notes: Vec::new(),
        hyperlinks: Vec::new(),
        ext_lst: Vec::new(),
        sparkline_groups: Vec::new(),
        drawings: Vec::new(),
        conditional_formats: Vec::new(),
        auto_filter: None,
        pivot_tables: Vec::new(),
        tables: Vec::new(),
        data_tables: Vec::new(),
        dimension: None,
        fitted: Default::default(),
        ignored_errors: Vec::new(),
        page_layout: Default::default(),
    }
}

fn push_warn(warnings: &mut Vec<String>, message: String) {
    if !warnings.contains(&message) {
        warnings.push(message);
    }
}

pub fn load_dynamic_cells(pkg: &mut Package, workbook_part: &str) -> HashSet<u32> {
    let metadata = pkg
        .target_of_type(
            workbook_part,
            nitro_xml_opc::opc::relationship_types::SHEET_METADATA,
        )
        .ok()
        .flatten();
    let xml = metadata.and_then(|p| nitro_xml_opc::opc::repair::ok_or_note(&p, pkg.text(&p)));
    parse_dynamic_array_metadata(xml)
}

/// Keep at most `maxCfBlocks` conditional-format blocks and note the rest (hostile-file limit).
pub(crate) fn cap_cf_blocks<T>(blocks: &mut Vec<T>, name: &str, part_name: &str) {
    let max_cf = nitro_xml_opc::opc::limits::current().max_cf_blocks;
    if blocks.len() > max_cf {
        nitro_xml_opc::opc::limits::note(nitro_xml_opc::opc::limits::LimitNote::new(
            part_name.to_string(),
            max_cf as u64,
            blocks.len() as u64,
            format!(
                "Sheet \"{name}\" ({part_name}) has {} conditional formatting blocks; only the first {max_cf} were loaded (host limit maxCfBlocks).",
                blocks.len()
            ),
        ));
        blocks.truncate(max_cf);
    }
}

#[cfg(test)]
mod tests {
    include!("worksheet_tests.rs");
}
