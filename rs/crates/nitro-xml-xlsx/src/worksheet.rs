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
use crate::comments::load_comment_addresses;
use crate::drawing::load_sheet_drawings;
use crate::hyperlinks::read_hyperlinks;
use crate::metadata::parse_dynamic_array_metadata;
use crate::model::{ActiveWorksheet, DifferentialStyle, SharedString};
use crate::sheet_data::{
    read_sheet_data_element, read_sheet_data_xml_with_state, CellContext, SheetDataState,
};
use crate::sheet_data_source::{sheet_data_bounds, SheetDataBounds};
use crate::sheet_props::{read_columns, read_data_validations, read_sheet_format, read_sheet_view};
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

/// Parse one worksheet part in one go. Same result as driving a [`WorksheetParseJob`] to the end.
pub fn parse_worksheet(
    ctx: &mut WorksheetContext,
    pkg: &mut Package,
    part_name: &str,
    name: &str,
    sheet_id: u32,
    state: crate::model::SheetState,
) -> ActiveWorksheet {
    let mut job = WorksheetParseJob::begin(ctx, pkg, part_name, name, sheet_id, state);
    while !job.step(ctx, usize::MAX) {}
    job.finish(ctx, pkg)
}

/// Resumable worksheet parse (#737): `<sheetData>` is read in row-aligned slices so a caller can
/// yield between [`step`](Self::step) calls (the worker keeps serving paints and scrolls) while
/// the rest of the sheet parses. [`parse_worksheet`] is `begin` + `step` to the end + `finish`.
pub struct WorksheetParseJob {
    name: String,
    sheet_id: u32,
    state: crate::model::SheetState,
    part_name: String,
    /// `None` when the part is missing (an empty sheet plus a warning at `finish`).
    xml: Option<String>,
    /// `None` when the part has no splittable `<sheetData>`; the cells then parse in `finish`.
    bounds: Option<SheetDataBounds>,
    /// The shell did not parse: `finish` returns an empty sheet, as the one-shot parse did.
    shell_failed: bool,
    cursor: usize,
    store: CellStore,
    row_info: HashMap<u32, crate::model::RowInfo>,
    sd_state: SheetDataState,
}

impl WorksheetParseJob {
    pub fn begin(
        ctx: &mut WorksheetContext,
        pkg: &mut Package,
        part_name: &str,
        name: &str,
        sheet_id: u32,
        state: crate::model::SheetState,
    ) -> Self {
        // Take ownership (no text_cache retain). Keep one full-part buffer and borrow
        // sheetData from it — avoid cloning the cell XML alongside the cache + shell.
        let xml = pkg.take_text(part_name).ok().flatten();
        let mut job = Self {
            name: name.to_owned(),
            sheet_id,
            state,
            part_name: part_name.to_owned(),
            xml: None,
            bounds: None,
            shell_failed: false,
            cursor: 0,
            store: CellStore::new(),
            row_info: HashMap::new(),
            sd_state: SheetDataState::default(),
        };
        let Some(xml) = xml else {
            push_warn(
                &mut ctx.warnings,
                format!("Sheet \"{name}\" has no part {part_name}; it was loaded empty."),
            );
            return job;
        };
        job.bounds = sheet_data_bounds(&xml);
        job.cursor = job.bounds.as_ref().map_or(0, |b| b.inner_start);
        let shell = job
            .bounds
            .as_ref()
            .map_or(xml.as_str(), |b| b.shell_xml.as_str());
        match parse_xml_str(shell) {
            Ok(doc) => {
                let dim = elements(&doc.root)
                    .into_iter()
                    .find(|n| n.local == "dimension")
                    .and_then(|n| att(Some(n), "ref"))
                    .and_then(parse_range);
                if let Some(dim) = dim {
                    let rows = dim.end.row.saturating_sub(dim.start.row) + 1;
                    let cols = dim.end.col.saturating_sub(dim.start.col) + 1;
                    job.store.reserve(rows.saturating_mul(cols) as usize);
                }
            }
            Err(_) => job.shell_failed = true,
        }
        job.xml = Some(xml);
        job
    }

    /// Parse the next slice of `<sheetData>` (about `max_bytes`, extended to the end of the row it
    /// lands in). Returns `true` once every row has been read.
    pub fn step(&mut self, ctx: &mut WorksheetContext, max_bytes: usize) -> bool {
        let (Some(xml), Some(bounds)) = (self.xml.as_ref(), self.bounds.as_ref()) else {
            return true;
        };
        if self.shell_failed || self.cursor >= bounds.inner_end {
            return true;
        }
        let mut from = self.cursor.saturating_add(max_bytes).min(bounds.inner_end);
        while !xml.is_char_boundary(from) {
            from += 1;
        }
        let end = if from >= bounds.inner_end {
            bounds.inner_end
        } else {
            xml[from..bounds.inner_end]
                .find("</row>")
                .map_or(bounds.inner_end, |i| from + i + "</row>".len())
        };
        let mut cell_ctx = CellContext {
            shared_strings: &ctx.shared_strings,
            xf_map: &ctx.xf_map,
            date1904: ctx.date1904,
            palette: ctx.palette.as_deref(),
            dynamic_cells: &ctx.dynamic_cells,
            warnings: &mut ctx.warnings,
        };
        read_sheet_data_xml_with_state(
            &mut cell_ctx,
            &xml[self.cursor..end],
            &mut self.store,
            &mut self.row_info,
            &mut self.sd_state,
        );
        self.cursor = end;
        end >= bounds.inner_end
    }

    /// Fraction of `<sheetData>` bytes read so far (1.0 when there is nothing to split).
    pub fn progress(&self) -> f64 {
        match &self.bounds {
            Some(b) if b.inner_end > b.inner_start => {
                (self.cursor - b.inner_start) as f64 / (b.inner_end - b.inner_start) as f64
            }
            _ => 1.0,
        }
    }

    pub fn finish(self, ctx: &mut WorksheetContext, pkg: &mut Package) -> ActiveWorksheet {
        let Self {
            name,
            sheet_id,
            state,
            part_name,
            xml,
            bounds,
            shell_failed,
            mut store,
            mut row_info,
            sd_state,
            ..
        } = self;
        let part_name = part_name.as_str();
        let name = name.as_str();
        let Some(xml) = xml else {
            return empty_worksheet(
                name,
                sheet_id,
                state,
                Some(part_name.to_owned()),
                store,
                row_info,
            );
        };
        if shell_failed {
            return empty_worksheet(
                name,
                sheet_id,
                state,
                Some(part_name.to_owned()),
                store,
                row_info,
            );
        }
        let shell = match &bounds {
            Some(b) => b.shell_xml.as_str(),
            None => xml.as_str(),
        };
        let doc = match parse_xml_str(shell) {
            Ok(d) => d,
            Err(_) => {
                return empty_worksheet(
                    name,
                    sheet_id,
                    state,
                    Some(part_name.to_owned()),
                    store,
                    row_info,
                )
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
        let view = read_sheet_view(by_name.get("sheetViews").copied());
        let (default_row_height, default_col_width, format) =
            read_sheet_format(by_name.get("sheetFormatPr").copied());
        let columns = read_columns(by_name.get("cols").copied(), &ctx.xf_map);
        let merges_parent = by_name.get("mergeCells").copied().unwrap_or(root);
        let merges = x_children(merges_parent, "mergeCell")
            .into_iter()
            .filter_map(|node| att(Some(node), "ref").and_then(parse_range))
            .collect();

        if bounds.is_some() {
            sd_state.mark_spills(&mut store);
        } else if let Some(data) = by_name.get("sheetData") {
            let mut cell_ctx = CellContext {
                shared_strings: &ctx.shared_strings,
                xf_map: &ctx.xf_map,
                date1904: ctx.date1904,
                palette: ctx.palette.as_deref(),
                dynamic_cells: &ctx.dynamic_cells,
                warnings: &mut ctx.warnings,
            };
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
        let data_validations = read_data_validations(by_name.get("dataValidations").copied());
        let comment_addresses = load_comment_addresses(pkg, part_name);
        let hyperlinks = read_hyperlinks(pkg, part_name, by_name.get("hyperlinks").copied());
        let mut warn = |m: String| push_warn(&mut ctx.warnings, m);
        let drawings = load_sheet_drawings(pkg, part_name, Some(root), &mut warn);
        let mut conditional_formats =
            read_conditional_formats(&cf_blocks, &ctx.dxfs, ctx.palette.as_deref(), &mut warn);
        crate::cf::link_data_bar_extensions(&mut conditional_formats, &ext_lst);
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
            comment_addresses,
            hyperlinks,
            ext_lst,
            sparkline_groups,
            drawings,
            conditional_formats,
            dimension: None,
        }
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
        comment_addresses: Vec::new(),
        hyperlinks: Vec::new(),
        ext_lst: Vec::new(),
        sparkline_groups: Vec::new(),
        drawings: Vec::new(),
        conditional_formats: Vec::new(),
        dimension: None,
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
    let xml = metadata.and_then(|p| pkg.text(&p).ok().flatten());
    parse_dynamic_array_metadata(xml)
}

#[cfg(test)]
mod tests {
    include!("worksheet_tests.rs");
}
