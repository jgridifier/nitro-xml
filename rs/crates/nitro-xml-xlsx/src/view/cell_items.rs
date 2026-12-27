// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/ui/grid/cell-items.ts; changes listed in PROVENANCE.md.

use std::collections::HashSet;

use crate::cf::CfPaintCache;
use crate::model::{ActiveWorksheet, CellRange, WorkbookSlice};
use crate::sheet_access::CellIndex;
use crate::view::cell_paint::{hashes, repeat_to_fill, FontCssMemo};
use crate::view::cell_view::{
    cell_view_with_cf_cache, is_blank_view, CellViewOptions, StylePaintCache,
};
use crate::view::metrics::GridMetrics;
use crate::view::number_fit::fit_number;
use crate::view::sheet_queries::overflow_extent;
use crate::view::sheets_ref::AllSheetsRef;
use crate::view::text_measure::TextMeasure;
use crate::view::types::{CellItem, CellView};

const PADDING: i32 = 2;

fn cell_opts<'a>(
    input: &'a BuildInput<'a>,
    not_in_merge: bool,
    comment_at: Option<&'a dyn Fn(u32, u32) -> bool>,
    style_cache: Option<&'a mut StylePaintCache>,
) -> CellViewOptions<'a> {
    CellViewOptions {
        sheet_index: Some(input.sheet_index),
        all_sheets: Some(input.all_sheets),
        not_in_merge,
        comment_at,
        style_cache,
        hide_pivots: input.hide_pivots,
        ..CellViewOptions::default()
    }
}

pub struct BuildInput<'a> {
    pub workbook: &'a WorkbookSlice,
    pub sheet: &'a ActiveWorksheet,
    pub sheet_index: usize,
    pub all_sheets: AllSheetsRef<'a>,
    pub index: &'a CellIndex,
    pub metrics: &'a GridMetrics,
    pub zoom: f64,
    pub rows: &'a [u32],
    pub cols: &'a [u32],
    pub has_formula: &'a dyn Fn(u32, u32) -> bool,
    /// Live painter only: whether error checking flags the cell (a number stored as text, an inconsistent formula, an
    /// error value, minus the cells told to be ignored). `None` keeps upstream's mark, a formula showing an error
    /// value, which is what the view-IR dumps and the visual-parity harness compare.
    pub error_check: Option<&'a dyn Fn(u32, u32) -> bool>,
    /// Live grid only (upstream `grid-view.ts`); view-IR dumps omit this so FakeTextMeasure
    /// stays differential-clean against the TS oracle dump path.
    pub enable_number_fit: bool,
    /// Live painter only: drop blank views before `make_item` (upstream CellViewCache
    /// returns null). View-IR dumps keep blanks for the oracle (#30).
    pub skip_blank_items: bool,
    /// View-IR dumps need `key`; live paint never reads it (#30).
    pub include_item_keys: bool,
    /// Paint PivotTable cells as plain cells (view-IR dumps compared with the upstream oracle).
    pub hide_pivots: bool,
}

fn text_width_of(
    input: &BuildInput,
    measure: &mut dyn TextMeasure,
    font_memo: &mut FontCssMemo,
    view: &CellView,
    text: &str,
) -> f64 {
    if let Some(rich) = &view.rich {
        return rich
            .iter()
            .map(|run| {
                let font = font_memo.get_or_compute(&run.font, input.zoom);
                measure.measure(&run.text, font)
            })
            .sum();
    }
    let font = font_memo.get_or_compute(&view.font, input.zoom);
    let mut widest = 0.0f64;
    for line in text.split('\n') {
        widest = widest.max(measure.measure(line, font));
    }
    widest
}

fn make_item(
    input: &BuildInput,
    measure: &mut dyn TextMeasure,
    font_memo: &mut FontCssMemo,
    row: u32,
    col: u32,
    mut view: CellView,
    merge: Option<&CellRange>,
) -> CellItem {
    let metrics = input.metrics;
    let x = metrics.col_left(col);
    let y = metrics.row_top(row);
    let w = if let Some(m) = merge {
        metrics.col_left(m.end.col + 1) - x
    } else {
        metrics.col_width(col)
    };
    let h = if let Some(m) = merge {
        metrics.row_top(m.end.row + 1) - y
    } else {
        metrics.row_height(row)
    };
    // Live paint: move display text (avoid clone). View-IR keeps both in sync (#30).
    let text = if input.include_item_keys {
        view.text.clone()
    } else {
        std::mem::take(&mut view.text)
    };
    let is_error = view.is_error;
    let mut item = CellItem {
        key: if input.include_item_keys {
            format!("{}:{}", row, col)
        } else {
            String::new()
        },
        row,
        col,
        x,
        y,
        w,
        h,
        view,
        text,
        text_custom: false,
        text_left: 0,
        text_width: w,
        overflowing: false,
        font_scale: 1.0,
        merged: merge.is_some(),
        error_mark: match input.error_check {
            Some(flagged) => flagged(row, col),
            None => is_error && (input.has_formula)(row, col),
        },
    };
    if item.text.is_empty()
        || item.view.wrap
        || item.view.vertical_text
        || item.view.rotation != 0.0
    {
        return item;
    }
    let inner = (w - 2 * PADDING) as f64 - item.view.indent_px * (input.zoom / 100.0);
    let measured = text_width_of(input, measure, font_memo, &item.view, &item.text);
    if item.view.h_align == "fill" {
        item.text = repeat_to_fill(&item.text, measured, inner);
        item.text_custom = true;
        return item;
    }
    if item.view.shrink {
        if measured > inner && measured > 0.0 {
            item.font_scale = (inner / measured).max(0.1);
        }
        return item;
    }
    // An Accounting-style fill (`* `) lays the number out against the cell's width even when it fits.
    let fill_fit = item.view.num_fill && input.enable_number_fit;
    if item.view.is_number && (measured > inner || fill_fit) && item.view.rich.is_none() {
        let font = font_memo.get_or_compute(&item.view.font, input.zoom);
        // Catches: General numbers that still fit after Excel-style decimal drop must not
        // become `###` (poi-WithChartSheet D8/D10/D12 live paint vs TS).
        if input.enable_number_fit {
            let measure_ptr: *mut dyn TextMeasure = measure;
            let measure_fn = |text: &str| unsafe { (*measure_ptr).measure(text, font) };
            let fitted = fit_number(
                input.workbook,
                input.sheet,
                input.index,
                row,
                col,
                inner,
                &measure_fn,
            );
            match fitted {
                Some(text) => item.text = text,
                None if measured > inner => item.text = hashes(inner, measure.measure("#", font)),
                None => return item,
            }
        } else {
            item.text = hashes(inner, measure.measure("#", font));
        }
        item.text_custom = true;
        return item;
    }
    if item.view.overflow && merge.is_none() && measured > inner {
        let extent = overflow_extent(
            input.sheet,
            input.index,
            metrics,
            row,
            col,
            measured + 2.0 * PADDING as f64,
            &item.view.h_align,
            256,
        );
        item.text_left = extent.left - x;
        item.text_width = extent.right - extent.left;
        item.overflowing = extent.start_col != col || extent.end_col != col;
    }
    item
}

fn merges_in(sheet: &ActiveWorksheet, rows: &[u32], cols: &[u32]) -> Vec<CellRange> {
    if sheet.merges.is_empty() || rows.is_empty() || cols.is_empty() {
        return Vec::new();
    }
    let r0 = rows[0];
    let r1 = rows[rows.len() - 1];
    let c0 = cols[0];
    let c1 = cols[cols.len() - 1];
    sheet
        .merges
        .iter()
        .filter(|m| m.start.row <= r1 && m.end.row >= r0 && m.start.col <= c1 && m.end.col >= c0)
        .cloned()
        .collect()
}

pub fn build_items(input: &BuildInput, measure: &mut dyn TextMeasure) -> Vec<CellItem> {
    let rows = input.rows;
    let cols = input.cols;
    if rows.is_empty() || cols.is_empty() {
        return Vec::new();
    }
    let merges = merges_in(input.sheet, rows, cols);
    let covered = |row: u32, col: u32| {
        merges.iter().any(|m| {
            row >= m.start.row && row <= m.end.row && col >= m.start.col && col <= m.end.col
        })
    };
    // One CF range-scan cache for the whole frame (color-scale / data-bar / …).
    let mut cf_cache = CfPaintCache::default();
    // Style→font/fill/borders once per style_id (cells_1k shares style 0; #30).
    let mut style_cache = StylePaintCache::default();
    let comment_set: Option<HashSet<(u32, u32)>> = if input.sheet.notes.is_empty() {
        None
    } else {
        Some(input.sheet.notes.iter().map(|a| (a.row, a.col)).collect())
    };
    let comment_lookup = |r: u32, c: u32| -> bool {
        comment_set
            .as_ref()
            .is_some_and(|set| set.contains(&(r, c)))
    };
    let comment_at: Option<&dyn Fn(u32, u32) -> bool> = if comment_set.is_some() {
        Some(&comment_lookup)
    } else {
        None
    };
    let mut font_memo = FontCssMemo::new();
    let mut out = Vec::with_capacity(rows.len() * cols.len() + merges.len());
    for merge in &merges {
        let view = cell_view_with_cf_cache(
            input.workbook,
            input.sheet,
            input.index,
            merge.start.row,
            merge.start.col,
            cell_opts(input, false, comment_at, Some(&mut style_cache)),
            Some(&mut cf_cache),
        );
        out.push(make_item(
            input,
            measure,
            &mut font_memo,
            merge.start.row,
            merge.start.col,
            view,
            Some(merge),
        ));
    }
    let first_col = cols[0];
    let last_col = cols[cols.len() - 1];
    for &row in rows {
        for &col in cols {
            if !merges.is_empty() && covered(row, col) {
                continue;
            }
            let view = cell_view_with_cf_cache(
                input.workbook,
                input.sheet,
                input.index,
                row,
                col,
                // Covered cells skipped above — skip merges.iter().any per cell (#30).
                cell_opts(input, true, comment_at, Some(&mut style_cache)),
                Some(&mut cf_cache),
            );
            // Keep formula blanks — paint marks them `xg-stale` after edits (#30).
            if input.skip_blank_items && is_blank_view(&view) && !(input.has_formula)(row, col) {
                continue;
            }
            out.push(make_item(
                input,
                measure,
                &mut font_memo,
                row,
                col,
                view,
                None,
            ));
        }
        if let Some(stored) = input.index.row_cols(row) {
            for col in stored {
                if col >= first_col && col <= last_col {
                    continue;
                }
                let cell = input.index.get(input.sheet, row, col);
                let is_string = matches!(
                    cell.map(|c| &c.value),
                    Some(crate::model::DumpCellValue::String(s)) if !s.is_empty()
                );
                if !is_string {
                    continue;
                }
                let dist = if col < first_col {
                    first_col - col
                } else {
                    col - last_col
                };
                if dist > 64 {
                    continue;
                }
                let view = cell_view_with_cf_cache(
                    input.workbook,
                    input.sheet,
                    input.index,
                    row,
                    col,
                    cell_opts(input, false, comment_at, Some(&mut style_cache)),
                    Some(&mut cf_cache),
                );
                if !view.overflow {
                    continue;
                }
                let item = make_item(input, measure, &mut font_memo, row, col, view, None);
                let left = item.x + item.text_left;
                let right = left + item.text_width;
                let view_left = input.metrics.col_left(first_col);
                let view_right = input.metrics.col_left(last_col + 1);
                if item.overflowing && right > view_left && left < view_right {
                    out.push(item);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ColumnInfo, DumpCell, DumpCellValue, SheetState};
    use crate::sheet_props::default_sheet_view;
    use crate::view::metrics::{create_grid_metrics, GridMetricsOptions};
    use crate::view::text_measure::FakeTextMeasure;
    use crate::workbook::{default_cell_style, default_theme};
    use std::collections::BTreeMap;

    /// Paints A1 (number or text, style `num_fmt`) in a column `width` characters wide.
    fn paint(value: DumpCellValue, num_fmt: &str, width: f64, live_fit: bool) -> String {
        let mut style = default_cell_style();
        style.num_fmt = num_fmt.into();
        let workbook = WorkbookSlice {
            format: "xlsx".into(),
            date1904: false,
            active_sheet: 0,
            sheets: vec![],
            defined_names: vec![],
            theme: default_theme(),
            styles: vec![default_cell_style(), style],
            named_styles: vec![],
            xf_map: vec![0, 1],
            palette: None,
            dxfs: vec![],
            shared_strings: vec![],
            warnings: vec![],
            full_calc_on_load: None,
            structure_locked: None,
            calc_mode: None,
            iterate: None,
            workbook_password_hash: None,
            workbook_modern_hash: None,
            active_worksheet: None,
            charts_follow_cells: false,
        };
        let sheet = ActiveWorksheet {
            name: "t".into(),
            sheet_id: 1,
            state: SheetState::Visible,
            part_name: None,
            default_row_height: 15.0,
            default_col_width: None,
            format: None,
            view: default_sheet_view(),
            columns: vec![ColumnInfo {
                min: 0,
                max: 0,
                width: Some(width),
                custom_width: Some(true),
                hidden: None,
                style_id: None,
                outline_level: None,
                collapsed: None,
                best_fit: None,
            }],
            merges: vec![],
            row_info: BTreeMap::new(),
            cell_store: None,
            cells: vec![DumpCell {
                row: 0,
                col: 0,
                value,
                type_tag: None,
                formula: None,
                style_id: Some(1),
                ext: None,
            }],
            cell_pos: Default::default(),
            data_validations: vec![],
            notes: vec![],
            hyperlinks: vec![],
            ext_lst: vec![],
            sparkline_groups: vec![],
            drawings: vec![],
            conditional_formats: vec![],
            auto_filter: None,
            pivot_tables: Vec::new(),
            tables: Vec::new(),
            data_tables: Vec::new(),
            dimension: None,
            fitted: Default::default(),
            ignored_errors: Vec::new(),
            page_layout: Default::default(),
        };
        let index = CellIndex::build(&sheet);
        let metrics = create_grid_metrics(&sheet, GridMetricsOptions::default());
        let no_formula = |_: u32, _: u32| false;
        let input = BuildInput {
            workbook: &workbook,
            sheet: &sheet,
            sheet_index: 0,
            all_sheets: AllSheetsRef::Sparse(&[]),
            index: &index,
            metrics: &metrics,
            zoom: 1.0,
            rows: &[0],
            cols: &[0],
            has_formula: &no_formula,
            error_check: None,
            enable_number_fit: live_fit,
            skip_blank_items: false,
            include_item_keys: false,
            hide_pivots: false,
        };
        build_items(&input, &mut FakeTextMeasure).remove(0).text
    }

    fn is_hashes(text: &str) -> bool {
        !text.is_empty() && text.chars().all(|c| c == '#')
    }

    #[test]
    fn fixed_format_numbers_paint_hashes_when_too_wide() {
        // Catches: a too-wide fixed-format number painting scientific or a shortened value
        // instead of `#` filling the cell (#1170).
        let phone = "[<=9999999]###-####;(###) ###-####";
        for (value, code) in [
            (2_125_551_234.0, phone),
            (1e12, "0.00"),
            (1234567.0, "$#,##0.00"),
            (45000.0, "dddd, mmmm d, yyyy"),
        ] {
            let text = paint(DumpCellValue::Number(value), code, 4.0, true);
            assert!(is_hashes(&text), "{code}: {text}");
            let raw = paint(
                DumpCellValue::NumberRaw(value.to_string().into()),
                code,
                4.0,
                true,
            );
            assert!(is_hashes(&raw), "raw {code}: {raw}");
        }
    }

    #[test]
    fn general_number_shrinks_and_text_never_hashes() {
        // Catches: General losing shrink-to-fit, or text cells hash-filling instead of overflowing.
        let general = paint(DumpCellValue::Number(2_125_551_234.0), "General", 8.0, true);
        assert!(!is_hashes(&general), "{general}");
        let text = paint(
            DumpCellValue::String("a long piece of text".into()),
            "0.00",
            4.0,
            true,
        );
        assert_eq!(text, "a long piece of text");
    }
}
