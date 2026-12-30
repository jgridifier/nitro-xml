// SPDX-License-Identifier: MIT
//! AutoFilter commands (#577): toggleAutoFilter, applyColumnFilter, clearAutoFilter,
//! reapplyAutoFilter, and the filter-menu data. Sorting lives in [`super::sort`].
//!
//! A filter is applied in two phases so the same code serves an editable host and a read-only
//! viewer: [`plan_column_filter`] / [`plan_reapply`] only read the sheets and return a
//! [`FilterPlan`]; [`commit_plan`] writes it to the one sheet. Nothing clones the workbook.

use nitro_xml_opc::small_sort::SmallSort;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use crate::address::{column_label, parse_range, MAX_COL, MAX_ROW};
use crate::fast_hash::FastMap;
use crate::model::{
    ActiveWorksheet, AutoFilter, AutoFilterValues, CellAddress, CellRange, CustomFilter,
    CustomFilters, DumpCellValue, FilterColumn, RowInfo, WorkbookSlice,
};
use crate::render::current_region;
use crate::sheet_access::{get_cell, used_range, CellIndex};
use crate::view::cell_view::{cell_view, CellViewOptions};
use crate::view::sheets_ref::AllSheetsRef;

use super::cells::{host_mut, sheet_err};
use super::host::XlsxHost;
use super::slicers::Buttons;
use super::sort::{sort_cmp_key, sort_key_from_cell};

/// Most distinct values the menu lists. More than this and the menu says so (`truncated`) and
/// the loader offers conditions instead of a checklist, so a filter never silently drops values.
const MAX_MENU_VALUES: usize = 200_000;

/// The sheet's own cell index, or one built for the call when the sheet's is out of date.
fn index_of(sheet: &ActiveWorksheet) -> Cow<'_, CellIndex> {
    if sheet.cell_pos.synced_len() == sheet.cells.len() && !sheet.cells.is_empty() {
        Cow::Borrowed(&sheet.cell_pos)
    } else {
        Cow::Owned(CellIndex::build(sheet))
    }
}

pub(super) fn is_row_hidden(sheet: &ActiveWorksheet, row: u32) -> bool {
    sheet.row_info.get(&row).and_then(|r| r.hidden) == Some(true)
}

pub(super) fn set_row_hidden(sheet: &mut ActiveWorksheet, row: u32, hidden: bool) {
    if is_row_hidden(sheet, row) == hidden {
        return;
    }
    let mut info = sheet.row_info.get(&row).cloned().unwrap_or_default();
    if hidden {
        info.hidden = Some(true);
    } else {
        info.hidden = None;
        if info.height == Some(0.0) {
            info.height = None;
        }
    }
    if info == RowInfo::default() {
        sheet.row_info.remove(&row);
    } else {
        sheet.row_info.insert(row, info);
    }
}

pub(crate) fn normalize_range(r: CellRange) -> CellRange {
    CellRange {
        start: CellAddress {
            row: r.start.row.min(r.end.row),
            col: r.start.col.min(r.end.col),
        },
        end: CellAddress {
            row: r.start.row.max(r.end.row),
            col: r.start.col.max(r.end.col),
        },
    }
}

/// The range a filter or a sort acts on: an explicit selection of more than one cell (whole
/// rows and columns clipped to the used range), else the current region around the active cell,
/// else the used range.
pub fn determine_region(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    row: u32,
    col: u32,
    range_str: Option<&str>,
) -> Option<CellRange> {
    let used = used_range(sheet);
    if let Some(raw) = range_str.filter(|s| !s.is_empty()) {
        if let Some(parsed) = parse_range(raw).map(normalize_range) {
            let whole_sheet = parsed.start.row == 0
                && parsed.end.row == MAX_ROW
                && parsed.start.col == 0
                && parsed.end.col == MAX_COL;
            let single = parsed.start.row == parsed.end.row && parsed.start.col == parsed.end.col;
            if !whole_sheet && !single {
                let mut out = parsed;
                if out.start.row == 0 && out.end.row == MAX_ROW {
                    if let Some(u) = &used {
                        out.start.row = u.start.row;
                        out.end.row = u.end.row.max(u.start.row);
                    }
                }
                if out.start.col == 0 && out.end.col == MAX_COL {
                    if let Some(u) = &used {
                        out.start.col = u.start.col;
                        out.end.col = u.end.col.max(u.start.col);
                    }
                }
                return Some(out);
            }
        }
    }

    let cr = current_region(workbook, sheet, CellAddress { row, col });
    if cr.start.row != cr.end.row || cr.start.col != cr.end.col {
        return Some(cr);
    }
    used
}

/// Where the sheets are read from while a filter is evaluated.
pub struct FilterCtx<'a> {
    pub workbook: &'a WorkbookSlice,
    pub sheet: &'a ActiveWorksheet,
    pub index: &'a CellIndex,
    pub sheet_index: usize,
    pub all_sheets: Option<AllSheetsRef<'a>>,
}

impl FilterCtx<'_> {
    /// Displayed text and, for a numeric cell, its value.
    fn cell(&self, row: u32, col: u32) -> (String, Option<f64>) {
        let opts = CellViewOptions {
            sheet_index: self.all_sheets.map(|_| self.sheet_index),
            all_sheets: self.all_sheets,
            ..CellViewOptions::default()
        };
        let text = cell_view(self.workbook, self.sheet, self.index, row, col, opts).text;
        let num = match get_cell(self.sheet, self.index, row, col).map(|c| &c.value) {
            Some(DumpCellValue::Number(n)) => Some(*n),
            Some(DumpCellValue::NumberRaw(s)) => s.trim().parse::<f64>().ok(),
            _ => None,
        };
        (text, num)
    }
}

/// A cell's value as a key, for texts worked out once.
#[derive(PartialEq, Eq, Hash)]
enum ValueKey<'a> {
    Null,
    Number(u64),
    Bool(bool),
    Text(&'a str),
}

/// The displayed texts of one column, each worked out once: a long column seldom has many different ones.
struct ColumnTexts<'a, 'c> {
    ctx: &'a FilterCtx<'c>,
    col: u32,
    /// The text of a cell rests on its value and style alone.
    plain: bool,
    seen: FastMap<(ValueKey<'c>, u32), usize>,
    texts: Vec<(String, Option<f64>)>,
}

impl<'a, 'c> ColumnTexts<'a, 'c> {
    fn new(ctx: &'a FilterCtx<'c>, col: u32) -> Self {
        let sheet = ctx.sheet;
        Self {
            ctx,
            col,
            plain: sheet.conditional_formats.is_empty()
                && sheet.pivot_tables.is_empty()
                && sheet.view.show_formulas != Some(true),
            seen: FastMap::default(),
            texts: Vec::new(),
        }
    }

    /// Where the text of the cell in `row` is in `texts`.
    fn at(&mut self, row: u32) -> usize {
        let cell = get_cell(self.ctx.sheet, self.ctx.index, row, self.col);
        let key = match cell.map(|c| &c.value) {
            _ if !self.plain => None,
            None | Some(DumpCellValue::Null) => Some(ValueKey::Null),
            Some(DumpCellValue::Number(n)) => Some(ValueKey::Number(n.to_bits())),
            Some(DumpCellValue::Bool(b)) => Some(ValueKey::Bool(*b)),
            Some(DumpCellValue::String(s)) => Some(ValueKey::Text(s)),
            Some(_) => None,
        };
        let key = key.map(|k| {
            let style = cell.and_then(|c| c.style_id).unwrap_or(0);
            (k, style)
        });
        if let Some(at) = key.as_ref().and_then(|k| self.seen.get(k)) {
            return *at;
        }
        self.texts.push(self.ctx.cell(row, self.col));
        let at = self.texts.len() - 1;
        if let Some(key) = key {
            self.seen.insert(key, at);
        }
        at
    }
}

/// Excel's wildcard match for `*` (any run), `?` (one char) and `~` (escape), case-insensitive.
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    fn go(p: &[char], t: &[char]) -> bool {
        match p.first() {
            None => t.is_empty(),
            Some('*') => (0..=t.len()).any(|k| go(&p[1..], &t[k..])),
            Some('?') => !t.is_empty() && go(&p[1..], &t[1..]),
            Some('~') if p.len() > 1 => !t.is_empty() && t[0] == p[1] && go(&p[2..], &t[1..]),
            Some(&c) => !t.is_empty() && t[0] == c && go(&p[1..], &t[1..]),
        }
    }
    go(&p, &t)
}

/// One `customFilter` condition against a cell.
fn custom_matches(f: &CustomFilter, text: &str, num: Option<f64>) -> bool {
    let wild = f.val.contains('*') || f.val.contains('?');
    let val_num = f.val.trim().parse::<f64>().ok();
    let relational = matches!(
        f.operator.as_str(),
        "greaterThan" | "greaterThanOrEqual" | "lessThan" | "lessThanOrEqual"
    );
    let ord = if wild {
        None
    } else if let (Some(n), Some(v)) = (num, val_num) {
        n.partial_cmp(&v)
    } else if relational && val_num.is_some() {
        // A number condition never matches text.
        None
    } else {
        Some(text.to_lowercase().cmp(&f.val.to_lowercase()))
    };
    match f.operator.as_str() {
        "notEqual" => match ord {
            Some(o) => o.is_ne(),
            None => !wildcard_match(&f.val, text),
        },
        "greaterThan" => ord.is_some_and(|o| o.is_gt()) && !text.is_empty(),
        "greaterThanOrEqual" => ord.is_some_and(|o| o.is_ge()) && !text.is_empty(),
        "lessThan" => ord.is_some_and(|o| o.is_lt()) && !text.is_empty(),
        "lessThanOrEqual" => ord.is_some_and(|o| o.is_le()) && !text.is_empty(),
        _ => match ord {
            Some(o) => o.is_eq(),
            None => wildcard_match(&f.val, text),
        },
    }
}

fn custom_filters_match(cf: &CustomFilters, text: &str, num: Option<f64>) -> bool {
    if cf.and {
        cf.items.iter().all(|i| custom_matches(i, text, num))
    } else {
        cf.items.iter().any(|i| custom_matches(i, text, num))
    }
}

/// Whether a cell passes one column's criteria; `None` when the column carries criteria this
/// model does not evaluate (top 10, dynamic, colour).
fn column_passes(fc: &FilterColumn, text: &str, num: Option<f64>) -> Option<bool> {
    if let Some(fl) = &fc.filters {
        return Some(if text.is_empty() {
            fl.blank
        } else {
            fl.values.iter().any(|v| v == text)
        });
    }
    if let Some(cf) = &fc.custom {
        return Some(custom_filters_match(cf, text, num));
    }
    None
}

fn evaluable(fc: &FilterColumn) -> bool {
    fc.filters.is_some() || fc.custom.is_some()
}

fn column_is_filtered(fc: &FilterColumn) -> bool {
    evaluable(fc) || fc.raw_xml.is_some()
}

/// Data rows of an AutoFilter (every row under the header).
fn data_rows(af: &AutoFilter) -> std::ops::RangeInclusive<u32> {
    af.range.start.row.saturating_add(1)..=af.range.end.row
}

/// Which data rows `af` hides, in row order. Rows hidden by criteria this model cannot evaluate
/// (top 10, dynamic, colour) stay hidden until the filter is cleared.
fn hidden_rows(ctx: &FilterCtx<'_>, af: &AutoFilter, skip_col_id: Option<u32>) -> Vec<bool> {
    let first = af.range.start.row.saturating_add(1);
    let n = if af.range.end.row >= first {
        (af.range.end.row - first + 1) as usize
    } else {
        0
    };
    let mut hidden = vec![false; n];
    let mut opaque = false;
    for fc in af
        .filter_columns
        .iter()
        .filter(|f| Some(f.col_id) != skip_col_id)
    {
        if !evaluable(fc) {
            opaque |= fc.raw_xml.is_some();
            continue;
        }
        let col = af.range.start.col + fc.col_id;
        let value_set: Option<HashSet<&str>> = fc
            .filters
            .as_ref()
            .map(|f| f.values.iter().map(String::as_str).collect());
        let mut texts = ColumnTexts::new(ctx, col);
        let mut passes: Vec<bool> = Vec::new();
        for (i, h) in hidden.iter_mut().enumerate() {
            if *h {
                continue;
            }
            let at = texts.at(first + i as u32);
            if at == passes.len() {
                let (text, num) = &texts.texts[at];
                passes.push(match (&value_set, &fc.filters) {
                    (Some(set), Some(fl)) => {
                        if text.is_empty() {
                            fl.blank
                        } else {
                            set.contains(text.as_str())
                        }
                    }
                    _ => column_passes(fc, text, *num).unwrap_or(true),
                });
            }
            *h = !passes[at];
        }
    }
    if opaque {
        for (i, h) in hidden.iter_mut().enumerate() {
            *h |= is_row_hidden(ctx.sheet, first + i as u32);
        }
    }
    hidden
}

/// The hidden rows of `sheet` that its AutoFilter hid, as opposed to rows hidden by hand: data rows whose
/// cells fail a column's criteria (or, for criteria this model cannot evaluate, every hidden data row).
/// Empty when the sheet has no AutoFilter or the filter has no criteria. SUBTOTAL leaves these out for
/// every function number, like Excel (`isFilteredRow` upstream).
pub fn filtered_rows(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: Option<AllSheetsRef<'_>>,
) -> BTreeSet<u32> {
    let Some(af) = sheet.auto_filter.as_ref() else {
        return BTreeSet::new();
    };
    if !af.filter_columns.iter().any(column_is_filtered) {
        return BTreeSet::new();
    }
    let first = af.range.start.row.saturating_add(1);
    let any_hidden = sheet
        .row_info
        .range(first..=af.range.end.row.max(first))
        .any(|(_, info)| info.hidden == Some(true));
    if !any_hidden {
        return BTreeSet::new();
    }
    let index = index_of(sheet);
    let ctx = FilterCtx {
        workbook,
        sheet,
        index: &index,
        sheet_index,
        all_sheets,
    };
    hidden_rows(&ctx, af, None)
        .into_iter()
        .enumerate()
        .filter(|(i, fails)| *fails && is_row_hidden(sheet, first + *i as u32))
        .map(|(i, _)| first + i as u32)
        .collect()
}

/// A filter change worked out but not yet written.
pub struct FilterPlan {
    pub auto_filter: AutoFilter,
    /// Hidden flag per data row (the row under the header first).
    pub hidden: Vec<bool>,
}

/// What a column's checklist or condition now asks for.
pub enum ColumnCriteria {
    Values { blank: bool, values: Vec<String> },
    Custom(CustomFilters),
    Clear,
}

/// Plan one column's new criteria. Reads only.
pub fn plan_column_filter(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: Option<AllSheetsRef<'_>>,
    col_id: u32,
    criteria: ColumnCriteria,
) -> Result<FilterPlan, String> {
    let af = sheet
        .auto_filter
        .as_ref()
        .ok_or_else(|| "There is no AutoFilter on this sheet.".to_string())?;
    plan_column_filter_on(
        af,
        workbook,
        sheet,
        sheet_index,
        all_sheets,
        col_id,
        criteria,
    )
}

/// [`plan_column_filter`] for any filter over `sheet`'s cells: the sheet's own, or a table's.
pub fn plan_column_filter_on(
    af: &AutoFilter,
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: Option<AllSheetsRef<'_>>,
    col_id: u32,
    criteria: ColumnCriteria,
) -> Result<FilterPlan, String> {
    let width = af.range.end.col.saturating_sub(af.range.start.col) + 1;
    if col_id >= width {
        return Err(format!("AutoFilter column {col_id} is outside the range"));
    }
    let index = index_of(sheet);
    let ctx = FilterCtx {
        workbook,
        sheet,
        index: &index,
        sheet_index,
        all_sheets,
    };
    let mut next = af.clone();
    next.filter_columns.retain(|fc| fc.col_id != col_id);
    let keep = match criteria {
        ColumnCriteria::Clear => None,
        ColumnCriteria::Custom(cf) => {
            if cf.items.is_empty() || cf.items.len() > 2 {
                return Err("A condition filter needs one or two conditions.".into());
            }
            Some((None, Some(cf)))
        }
        ColumnCriteria::Values { blank, values } => {
            // Everything checked is the same as no filter on this column.
            let col = af.range.start.col + col_id;
            let selected: HashSet<&str> = values.iter().map(String::as_str).collect();
            let all_selected = data_rows(af).all(|r| {
                let (text, _) = ctx.cell(r, col);
                if text.is_empty() {
                    blank
                } else {
                    selected.contains(text.as_str())
                }
            });
            if all_selected {
                None
            } else {
                Some((Some(AutoFilterValues { blank, values }), None))
            }
        }
    };
    if let Some((filters, custom)) = keep {
        next.filter_columns.push(FilterColumn {
            col_id,
            hidden_button: None,
            show_button: None,
            filters,
            custom,
            raw_xml: None,
        });
        next.filter_columns.small_sort_by_key(|fc| fc.col_id);
    }
    // Rows hidden by criteria nobody can evaluate only stay hidden while such a column remains.
    let hidden = hidden_rows(&ctx, &next, None);
    Ok(FilterPlan {
        auto_filter: next,
        hidden,
    })
}

/// Plan Reapply: re-evaluate every column's criteria against the current cells.
pub fn plan_reapply(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: Option<AllSheetsRef<'_>>,
) -> Result<FilterPlan, String> {
    let af = sheet
        .auto_filter
        .as_ref()
        .ok_or_else(|| "There is no AutoFilter on this sheet.".to_string())?;
    Ok(plan_reapply_on(
        af,
        workbook,
        sheet,
        sheet_index,
        all_sheets,
    ))
}

/// [`plan_reapply`] for any filter over `sheet`'s cells: the sheet's own, or a table's.
pub fn plan_reapply_on(
    af: &AutoFilter,
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: Option<AllSheetsRef<'_>>,
) -> FilterPlan {
    let index = index_of(sheet);
    let ctx = FilterCtx {
        workbook,
        sheet,
        index: &index,
        sheet_index,
        all_sheets,
    };
    FilterPlan {
        auto_filter: af.clone(),
        hidden: hidden_rows(&ctx, af, None),
    }
}

/// Write a plan to its sheet.
pub fn commit_plan(sheet: &mut ActiveWorksheet, plan: FilterPlan) {
    let auto_filter = plan.auto_filter.clone();
    commit_hidden_rows(sheet, plan);
    sheet.auto_filter = Some(auto_filter);
}

/// Hide and show the data rows of a plan. The filter itself is the caller's to store (a table keeps its own).
pub fn commit_hidden_rows(sheet: &mut ActiveWorksheet, plan: FilterPlan) {
    let first = plan.auto_filter.range.start.row.saturating_add(1);
    for (i, h) in plan.hidden.into_iter().enumerate() {
        set_row_hidden(sheet, first + i as u32, h);
    }
}

/// The "N of M records found" pair for the status bar: visible and total data rows, when a
/// column filter is active.
pub fn record_counts(sheet: &ActiveWorksheet) -> Option<(u32, u32)> {
    record_counts_on(sheet, sheet.auto_filter.as_ref()?)
}

/// [`record_counts`] for any filter over `sheet`'s cells: the sheet's own, or a table's.
pub fn record_counts_on(sheet: &ActiveWorksheet, af: &AutoFilter) -> Option<(u32, u32)> {
    if !af.filter_columns.iter().any(column_is_filtered) {
        return None;
    }
    let first = af.range.start.row.saturating_add(1);
    if af.range.end.row < first {
        return None;
    }
    let total = af.range.end.row - first + 1;
    let hidden = sheet
        .row_info
        .range(first..=af.range.end.row)
        .filter(|(_, r)| r.hidden == Some(true))
        .count() as u32;
    Some((total - hidden.min(total), total))
}

/// Toggle AutoFilter on the active sheet: in a table, its own filter buttons. Turning it off shows the filtered rows again.
pub fn toggle_auto_filter(
    host: &mut XlsxHost,
    sheet_idx: u32,
    row: u32,
    col: u32,
    range_str: Option<&str>,
) -> Result<(), EditError> {
    if let Some((at, on)) = table_index_at(host, sheet_idx, row, col) {
        return super::table_design::set_filter_button(host, sheet_idx, at, !on);
    }
    let existing = host
        .sheet(sheet_idx)
        .map_err(sheet_err)?
        .auto_filter
        .as_ref()
        .map(data_rows);
    if let Some(rows) = existing {
        let sheet = host.sheet_mut(sheet_idx).map_err(sheet_err)?;
        sheet.auto_filter = None;
        for r in rows {
            set_row_hidden(sheet, r, false);
        }
        host.mark_filter_readers_stale(sheet_idx);
        return Ok(());
    }
    let range = {
        let sheet = host.sheet(sheet_idx).map_err(sheet_err)?;
        determine_region(&host.workbook, sheet, row, col, range_str)
    };
    let Some(range) = range else {
        return Err(EditError::refused(
            "filter_no_data",
            "There is no data to filter.",
        ));
    };
    crate::pivot::refuse_pivot_range(host.sheet(sheet_idx).map_err(sheet_err)?, &range)?;
    let sheet = host.sheet_mut(sheet_idx).map_err(sheet_err)?;
    sheet.auto_filter = Some(AutoFilter {
        range,
        filter_columns: Vec::new(),
        sort_state: None,
    });
    host.dirty_sheets.insert(sheet_idx);
    Ok(())
}

/// The table at (`row`, `col`), by its place in the sheet's list, and whether it has filter buttons.
fn table_index_at(host: &XlsxHost, sheet_idx: u32, row: u32, col: u32) -> Option<(usize, bool)> {
    let sheet = host.sheet(sheet_idx).ok()?;
    let at = sheet
        .tables
        .iter()
        .position(|t| !t.removed && t.contains(row, col))?;
    Some((at, sheet.tables[at].auto_filter))
}

fn run_plan(
    host: &mut XlsxHost,
    sheet_idx: u32,
    plan: impl FnOnce(
        &WorkbookSlice,
        &ActiveWorksheet,
        Option<AllSheetsRef<'_>>,
    ) -> Result<FilterPlan, String>,
) -> Result<(), EditError> {
    let plan = {
        let sheet = host.sheet(sheet_idx).map_err(sheet_err)?;
        if let Some(af) = &sheet.auto_filter {
            crate::pivot::refuse_pivot_range(sheet, &af.range)?;
        }
        plan(
            &host.workbook,
            sheet,
            Some(AllSheetsRef::Dense(&host.sheets)),
        )
        .map_err(|message| EditError::refused("filter_refused", message))?
    };
    commit_plan(host.sheet_mut(sheet_idx).map_err(sheet_err)?, plan);
    host.mark_filter_readers_stale(sheet_idx);
    Ok(())
}

/// Apply one column's criteria (checklist values, a condition, or none).
pub fn apply_column_filter(
    host: &mut XlsxHost,
    sheet_idx: u32,
    col_id: u32,
    criteria: ColumnCriteria,
) -> Result<(), EditError> {
    run_plan(host, sheet_idx, |wb, sheet, all| {
        plan_column_filter(wb, sheet, sheet_idx as usize, all, col_id, criteria)
    })
}

/// Excel's "Filter by Selected Cell's Value": filter the active cell's column to that cell's displayed text
/// (blank cell: blanks only). With no AutoFilter on the sheet one is switched on over the current region first,
/// so the whole gesture is one command and one undo step.
pub fn filter_by_cell_value(
    host: &mut XlsxHost,
    sheet_idx: u32,
    row: u32,
    col: u32,
    range_str: Option<&str>,
) -> Result<(), EditError> {
    if let Some((at, on)) = table_index_at(host, sheet_idx, row, col) {
        return super::table_filter::filter_by_cell(host, sheet_idx, at, on, (row, col));
    }
    let had_filter = host
        .sheet(sheet_idx)
        .map_err(sheet_err)?
        .auto_filter
        .is_some();
    if !had_filter {
        toggle_auto_filter(host, sheet_idx, row, col, range_str)?;
    }
    let outcome = filter_active_column(host, sheet_idx, row, col);
    if outcome.is_err() && !had_filter {
        // Refused after the arrows went on: leave the sheet as it was.
        host.sheet_mut(sheet_idx).map_err(sheet_err)?.auto_filter = None;
    }
    outcome
}

fn filter_active_column(
    host: &mut XlsxHost,
    sheet_idx: u32,
    row: u32,
    col: u32,
) -> Result<(), EditError> {
    let (col_id, criteria) = {
        let sheet = host.sheet(sheet_idx).map_err(sheet_err)?;
        let af = sheet
            .auto_filter
            .as_ref()
            .ok_or_else(|| EditError::refused("filter_no_data", "There is no data to filter."))?;
        let r = af.range.clone();
        if col < r.start.col || col > r.end.col || row <= r.start.row || row > r.end.row {
            return Err(EditError::refused(
                "filter_refused",
                "Select a cell in the data below the header row to filter by its value.",
            ));
        }
        (
            col - r.start.col,
            cell_criteria(host, sheet, sheet_idx, row, col),
        )
    };
    apply_column_filter(host, sheet_idx, col_id, criteria)
}

/// The checklist that keeps the rows showing what (`row`, `col`) shows (blanks, for an empty cell).
pub(super) fn cell_criteria(
    host: &XlsxHost,
    sheet: &ActiveWorksheet,
    sheet_idx: u32,
    row: u32,
    col: u32,
) -> ColumnCriteria {
    let index = index_of(sheet);
    let ctx = FilterCtx {
        workbook: &host.workbook,
        sheet,
        index: &index,
        sheet_index: sheet_idx as usize,
        all_sheets: Some(AllSheetsRef::Dense(&host.sheets)),
    };
    let text = ctx.cell(row, col).0;
    ColumnCriteria::Values {
        blank: text.is_empty(),
        values: if text.is_empty() {
            Vec::new()
        } else {
            vec![text]
        },
    }
}

/// Clear all column filters while keeping the arrows on.
pub fn clear_auto_filter(host: &mut XlsxHost, sheet_idx: u32) -> Result<(), EditError> {
    let sheet = host.sheet_mut(sheet_idx).map_err(sheet_err)?;
    let Some(af) = sheet.auto_filter.as_mut() else {
        return Ok(());
    };
    af.filter_columns.clear();
    let rows = data_rows(af);
    for r in rows {
        set_row_hidden(sheet, r, false);
    }
    host.mark_filter_readers_stale(sheet_idx);
    Ok(())
}

/// Reapply: re-evaluate the filters, then repeat the remembered sort.
pub fn reapply_auto_filter(host: &mut XlsxHost, sheet_idx: u32) -> Result<(), EditError> {
    run_plan(host, sheet_idx, |wb, sheet, all| {
        plan_reapply(wb, sheet, sheet_idx as usize, all)
    })?;
    super::sort::reapply_sort(host, sheet_idx)
}

/// Menu payload for one column: distinct values (with check state), blanks, the current
/// condition, and whether the column is numeric.
pub fn autofilter_menu_json(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: Option<AllSheetsRef<'_>>,
    col_id: u32,
) -> Result<Value, String> {
    let af = sheet
        .auto_filter
        .as_ref()
        .ok_or_else(|| "There is no AutoFilter on this sheet.".to_string())?;
    autofilter_menu_json_on(af, workbook, sheet, sheet_index, all_sheets, col_id)
}

/// [`autofilter_menu_json`] for any filter over `sheet`'s cells: the sheet's own, or a table's.
pub fn autofilter_menu_json_on(
    af: &AutoFilter,
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: Option<AllSheetsRef<'_>>,
    col_id: u32,
) -> Result<Value, String> {
    let width = af.range.end.col.saturating_sub(af.range.start.col) + 1;
    if col_id >= width {
        return Err(format!("AutoFilter column {col_id} is outside the range"));
    }
    let col = af.range.start.col + col_id;
    let index = index_of(sheet);
    let ctx = FilterCtx {
        workbook,
        sheet,
        index: &index,
        sheet_index,
        all_sheets,
    };
    let header_text = ctx.cell(af.range.start.row, col).0;
    let fc = af.filter_columns.iter().find(|f| f.col_id == col_id);
    let active_filter = fc.and_then(|f| f.filters.as_ref());
    let blank_checked = active_filter.is_none_or(|f| f.blank);
    let selected: Option<HashSet<&str>> =
        active_filter.map(|f| f.values.iter().map(String::as_str).collect());

    // Only rows the other columns leave visible feed this column's list, as in Excel.
    let others = hidden_rows(&ctx, af, Some(col_id));
    let first = af.range.start.row.saturating_add(1);
    let mut has_blanks = false;
    let mut truncated = false;
    let mut numeric = 0usize;
    // How many of the numbers are dates, and the last style asked about (a column seldom has more than one).
    let mut dates = 0usize;
    let mut last_format: Option<(u32, bool)> = None;
    let mut seen: BTreeMap<String, crate::edit::sort::SortKey> = BTreeMap::new();
    for (i, hide) in others.iter().enumerate() {
        if *hide {
            continue;
        }
        let r = first + i as u32;
        let (text, num) = ctx.cell(r, col);
        if text.is_empty() {
            has_blanks = true;
            continue;
        }
        if num.is_some() {
            numeric += 1;
            let id = crate::view::cell_view::effective_style_id(sheet, &index, r, col);
            if last_format.is_none_or(|(seen, _)| seen != id) {
                let format = &crate::styles::style_at(&workbook.styles, Some(id)).num_fmt;
                last_format = Some((id, crate::numfmt::is_date_format(format)));
            }
            dates += usize::from(last_format.is_some_and(|(_, date)| date));
        }
        if !seen.contains_key(&text) {
            if seen.len() >= MAX_MENU_VALUES {
                truncated = true;
                continue;
            }
            let key = sort_key_from_cell(get_cell(sheet, &index, r, col), &text);
            seen.insert(text, key);
        }
    }
    let total_non_blank: usize = others.iter().filter(|h| !**h).count();
    let numeric_col =
        numeric > 0 && numeric * 2 >= total_non_blank.saturating_sub(has_blanks as usize);

    let mut items: Vec<(String, crate::edit::sort::SortKey)> = seen.into_iter().collect();
    items.small_sort_by(|a, b| sort_cmp_key(&a.1, &b.1, true));
    let values: Vec<Value> = items
        .into_iter()
        .map(|(val, _)| {
            let checked = selected
                .as_ref()
                .is_none_or(|set| set.contains(val.as_str()));
            json!({ "val": val, "checked": checked })
        })
        .collect();

    let custom = fc.and_then(|f| f.custom.as_ref()).map(|c| {
        json!({
            "and": c.and,
            "items": c.items.iter().map(|i| json!({ "operator": i.operator, "val": i.val })).collect::<Vec<_>>(),
        })
    });
    Ok(json!({
        "sheet": sheet_index,
        "colId": col_id,
        "col": col,
        "headerRow": af.range.start.row,
        "colLabel": column_label(col),
        "headerText": header_text,
        "hasBlanks": has_blanks,
        "blankChecked": blank_checked,
        "isFiltered": fc.is_some_and(column_is_filtered),
        "numeric": numeric_col,
        "dates": numeric_col && dates * 2 >= numeric,
        "custom": custom,
        "opaque": fc.is_some_and(|f| !evaluable(f) && f.raw_xml.is_some()),
        "truncated": truncated,
        "values": values,
    }))
}

/// One button of a slicer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlicerValue {
    /// The displayed text; empty for the blank cells.
    pub text: String,
    /// The filter lets it through.
    pub selected: bool,
    /// Rows with it are left by the other filters.
    pub data: bool,
}

/// The values of column `col_id` of a filter for a slicer's buttons, ascending with the blanks last. Unlike the filter menu, values that another column's filter hides are listed too.
pub fn slicer_values(
    af: &AutoFilter,
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    all_sheets: Option<AllSheetsRef<'_>>,
    col_id: u32,
) -> Buttons {
    let index = index_of(sheet);
    let index = &*index;
    let ctx = FilterCtx {
        workbook,
        sheet,
        index,
        sheet_index,
        all_sheets,
    };
    let fc = af.filter_columns.iter().find(|f| f.col_id == col_id);
    let col = af.range.start.col + col_id;
    let first = af.range.start.row.saturating_add(1);
    let mut texts = ColumnTexts::new(&ctx, col);
    // Per distinct cell: the button it belongs to.
    let mut button: Vec<usize> = Vec::new();
    let mut by_text: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<(crate::edit::sort::SortKey, SlicerValue)> = Vec::new();
    for (i, hide) in hidden_rows(&ctx, af, Some(col_id)).into_iter().enumerate() {
        let row = first + i as u32;
        let at = texts.at(row);
        if at == button.len() {
            let (text, num) = &texts.texts[at];
            let known = by_text.get(text).copied().unwrap_or_else(|| {
                let key = if text.is_empty() {
                    crate::edit::sort::SortKey::Blank
                } else {
                    sort_key_from_cell(get_cell(sheet, index, row, col), text)
                };
                let selected = fc.is_none_or(|f| column_passes(f, text, *num).unwrap_or(true));
                out.push((
                    key,
                    SlicerValue {
                        text: text.clone(),
                        selected,
                        data: false,
                    },
                ));
                by_text.insert(text.clone(), out.len() - 1);
                out.len() - 1
            });
            button.push(known);
        }
        out[button[at]].1.data |= !hide;
    }
    out.small_sort_by(|a, b| sort_cmp_key(&a.0, &b.0, true));
    let read: Vec<u32> = af
        .filter_columns
        .iter()
        .filter(|f| column_is_filtered(f))
        .map(|f| af.range.start.col + f.col_id)
        .chain([col])
        .collect();
    let formulas = data_rows(af).any(|row| {
        read.iter()
            .any(|c| get_cell(sheet, index, row, *c).is_some_and(|c| c.formula.is_some()))
    });
    Buttons {
        values: out.into_iter().map(|(_, v)| v).collect(),
        filtered: fc.is_some_and(column_is_filtered),
        formulas,
    }
}

/// The column (`colId`) the cell `(row, col)` heads, when it is on an AutoFilter header row.
pub fn header_col_id(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<u32> {
    let af = sheet.auto_filter.as_ref()?;
    (row == af.range.start.row && col >= af.range.start.col && col <= af.range.end.col)
        .then(|| col - af.range.start.col)
}

/// The column (`colId`) of the AutoFilter that sheet column `col` falls in, on any row.
pub fn column_id_at(sheet: &ActiveWorksheet, col: u32) -> Option<u32> {
    let af = sheet.auto_filter.as_ref()?;
    (col >= af.range.start.col && col <= af.range.end.col).then(|| col - af.range.start.col)
}

fn bad_arg(m: impl AsRef<str>) -> EditError {
    EditError::refused("bad_argument", m.as_ref())
}

/// A required unsigned integer argument that fits a `u32`. Missing or wrong-typed input is refused: a caller
/// that forgets `sheet`, `row`, `col` or `colId` must not silently act on sheet 0 or A1.
pub fn req_u32(args: &Value, key: &str) -> Result<u32, EditError> {
    match args.get(key) {
        None | Some(Value::Null) => Err(bad_arg(format!("`{key}` is required."))),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| bad_arg(format!("`{key}` must be a non-negative integer."))),
    }
}

/// An optional boolean: absent (or null) gives `default`, a non-boolean is refused.
pub(crate) fn opt_bool(args: &Value, key: &str, default: bool) -> Result<bool, EditError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad_arg(format!("`{key}` must be true or false."))),
    }
}

/// An optional boolean with no default (absent is `None`), a non-boolean is refused.
pub(crate) fn opt_bool_opt(args: &Value, key: &str) -> Result<Option<bool>, EditError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(bad_arg(format!("`{key}` must be true or false."))),
    }
}

/// An optional string: absent (or null) is `None`, a non-string is refused.
pub(crate) fn opt_str<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, EditError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(bad_arg(format!("`{key}` must be a string."))),
    }
}

fn custom_from_args(v: &Value) -> Result<CustomFilters, EditError> {
    let bad = |m: &str| EditError::refused("filter_refused", m);
    let items = v
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("A condition filter needs its conditions."))?;
    if items.is_empty() || items.len() > 2 {
        return Err(bad("A condition filter takes one or two conditions."));
    }
    let items = items
        .iter()
        .map(|i| {
            let operator = i
                .get("operator")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("A condition needs an operator."))?;
            if !matches!(
                operator,
                "equal"
                    | "notEqual"
                    | "greaterThan"
                    | "greaterThanOrEqual"
                    | "lessThan"
                    | "lessThanOrEqual"
            ) {
                return Err(bad("Unknown condition operator."));
            }
            let val = i
                .get("val")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("A condition needs a value (`val`, a string)."))?;
            Ok(CustomFilter {
                operator: operator.to_owned(),
                val: val.to_owned(),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(CustomFilters {
        // ECMA-376 `customFilters/@and` defaults to false (OR).
        and: opt_bool(v, "and", false)?,
        items,
    })
}

/// The column criteria an `applyColumnFilter` (or a viewer's `view-filter`) input describes. One parse path for both.
pub fn criteria_from_args(args: &Value) -> Result<ColumnCriteria, EditError> {
    if opt_bool(args, "clear", false)? {
        return Ok(ColumnCriteria::Clear);
    }
    if let Some(c) = args.get("custom").filter(|c| !c.is_null()) {
        return Ok(ColumnCriteria::Custom(custom_from_args(c)?));
    }
    let values = args
        .get("values")
        .and_then(Value::as_array)
        .ok_or_else(|| bad_arg("A value filter needs `values`, an array of strings."))?
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| bad_arg("`values` may only hold strings."))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ColumnCriteria::Values {
        // ECMA-376 `filters/@blank` defaults to false.
        blank: opt_bool(args, "blank", false)?,
        values,
    })
}

/// `row` and `col`, when a command names the active cell: in a table it acts on the table's filter.
fn optional_cell(args: &Value) -> Result<Option<(u32, u32)>, EditError> {
    if args.get("row").is_none_or(Value::is_null) {
        return Ok(None);
    }
    Ok(Some((req_u32(args, "row")?, req_u32(args, "col")?)))
}

pub fn register_filter_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("toggleAutoFilter", "toggleAutoFilter").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let row = req_u32(args, "row")?;
            let col = req_u32(args, "col")?;
            let range = opt_str(args, "range")?;
            toggle_auto_filter(h, sheet, row, col, range)?;
            Ok(ChangeSet::new(ChangeKind::Structure, "toggleAutoFilter").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("applyColumnFilter", "applyColumnFilter").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let col_id = req_u32(args, "colId")?;
            let criteria = criteria_from_args(args)?;
            apply_column_filter(h, sheet, col_id, criteria)?;
            Ok(ChangeSet::new(ChangeKind::Structure, "applyColumnFilter").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("filterByCellValue", "filterByCellValue").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let row = req_u32(args, "row")?;
            let col = req_u32(args, "col")?;
            let range = opt_str(args, "range")?;
            filter_by_cell_value(h, sheet, row, col, range)?;
            Ok(ChangeSet::new(ChangeKind::Structure, "filterByCellValue").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("clearAutoFilter", "clearAutoFilter").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            match optional_cell(args)?.and_then(|(r, c)| table_index_at(h, sheet, r, c)) {
                Some((at, _)) => super::table_filter::clear(h, sheet, at)?,
                None => clear_auto_filter(h, sheet)?,
            }
            Ok(ChangeSet::new(ChangeKind::Structure, "clearAutoFilter").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("reapplyAutoFilter", "reapplyAutoFilter").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            match optional_cell(args)?.and_then(|(r, c)| table_index_at(h, sheet, r, c)) {
                Some((at, _)) => super::table_filter::reapply(h, sheet, at)?,
                None => reapply_auto_filter(h, sheet)?,
            }
            Ok(ChangeSet::new(ChangeKind::Structure, "reapplyAutoFilter").with_sheet(sheet))
        }),
    );
}
