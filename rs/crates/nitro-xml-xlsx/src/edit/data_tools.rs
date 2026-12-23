// SPDX-License-Identifier: MIT
//! Data > Data Tools: `removeDuplicates`, `textToColumns` and the What-If `createDataTable` (#1466).
//!
//! Each one plans first and writes second: the dialogs ask for the plan (how many rows repeat, how a line splits,
//! whether data would be replaced) and the command runs the same plan, so what the dialog said is what happens.

use std::collections::{HashMap, HashSet};

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError, EditScope};
use serde_json::{json, Value};

use crate::address::{format_range, parse_address, parse_range, MAX_COL};
use crate::data_table::DataTable;
use crate::formula_translate::translate_formula;
use crate::model::{
    ActiveWorksheet, CellAddress, CellRange, DumpCell, DumpCellValue, WorkbookSlice,
};
use crate::numfmt::CellValue;
use crate::sheet_access::{get_cell, CellIndex};
use crate::table::live_tables;
use crate::view::cell_view::{cell_view, CellViewOptions};

use super::cells::{ensure_cell, host_mut, set_style_id, sheet_err, write_input, write_value};
use super::filter::{determine_region, normalize_range, opt_bool, opt_bool_opt, opt_str, req_u32};
use super::host::XlsxHost;
use super::sort::detect_header;
use super::style_patch::{apply_style_patch, StylePatch};

/// Cells of a scope past which the undo step keeps the whole sheet instead.
const SCOPE_CELL_CAP: u64 = 262_144;

pub(super) fn refuse(code: &'static str, message: &str) -> EditError {
    EditError::refused(code, message)
}

fn overlaps(a: &CellRange, b: &CellRange) -> bool {
    a.start.row <= b.end.row
        && a.end.row >= b.start.row
        && a.start.col <= b.end.col
        && a.end.col >= b.start.col
}

fn inside(range: &CellRange, row: u32, col: u32) -> bool {
    row >= range.start.row && row <= range.end.row && col >= range.start.col && col <= range.end.col
}

/// Edits that move cells about refuse a PivotTable, merged cells, an array formula or a data table in the way.
pub(super) fn check_movable(sheet: &ActiveWorksheet, range: &CellRange) -> Result<(), EditError> {
    crate::pivot::refuse_pivot_range(sheet, range)?;
    if sheet.merges.iter().any(|m| overlaps(m, range)) {
        return Err(refuse(
            "data_tools_merged",
            "This can't be done with merged cells in the range. Unmerge them first.",
        ));
    }
    if sheet
        .cells
        .iter()
        .any(|c| inside(range, c.row, c.col) && c.array_range().is_some())
    {
        return Err(refuse(
            "data_tools_array",
            "You can't change part of an array.",
        ));
    }
    if sheet.data_tables.iter().any(|t| overlaps(&t.range, range)) {
        return Err(refuse(
            "data_tools_data_table",
            "Cannot change part of a data table.",
        ));
    }
    Ok(())
}

/// What a cell shows, as Remove Duplicates and Text to Columns read it.
pub(super) fn shown(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    index: &CellIndex,
    row: u32,
    col: u32,
) -> String {
    match get_cell(sheet, index, row, col) {
        None => String::new(),
        Some(c) => match &c.value {
            DumpCellValue::String(s) => s.to_string(),
            DumpCellValue::Null if c.formula.is_none() => String::new(),
            _ => cell_view(workbook, sheet, index, row, col, CellViewOptions::default()).text,
        },
    }
}

// ---------------------------------------------------------------------------------------------
// Remove Duplicates

/// The rows a Remove Duplicates looks at: the table around the cell, else the selection or the region.
struct DupArea {
    range: CellRange,
    header: bool,
    /// The table these rows are the data of, when it can shrink with them (no totals row under it).
    table: Option<usize>,
}

fn dup_area(host: &XlsxHost, sheet_index: u32, args: &Value) -> Result<DupArea, EditError> {
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let (row, col) = (req_u32(args, "row")?, req_u32(args, "col")?);
    let none = || refuse("no_data", "There is no data here to look through.");
    if let Some((i, t)) = sheet
        .tables
        .iter()
        .enumerate()
        .find(|(_, t)| !t.removed && t.contains(row, col))
    {
        let mut range = t.range.clone();
        if t.totals_row {
            range.end.row = range.end.row.saturating_sub(1).max(range.start.row);
        }
        return Ok(DupArea {
            range,
            header: t.header_row,
            table: (!t.totals_row).then_some(i),
        });
    }
    let range = determine_region(&host.workbook, sheet, row, col, opt_str(args, "range")?)
        .ok_or_else(none)?;
    let header = match opt_bool_opt(args, "header")? {
        Some(h) => h,
        None => detect_header(sheet, &CellIndex::build(sheet), &range),
    };
    Ok(DupArea {
        range,
        header,
        table: None,
    })
}

/// Which rows stay and which go.
pub struct DupPlan {
    range: CellRange,
    table: Option<usize>,
    /// Data rows kept, in order.
    keep: Vec<u32>,
    removed: Vec<u32>,
    first_data: u32,
}

/// The rows of the range whose chosen columns show the same as an earlier row's (letter case ignored, as in Excel).
/// `columns` are sheet columns; absent means all of them.
pub fn duplicates_plan(
    host: &XlsxHost,
    sheet_index: u32,
    args: &Value,
) -> Result<DupPlan, EditError> {
    let area = dup_area(host, sheet_index, args)?;
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let range = area.range;
    let columns: Vec<u32> = match args.get("columns") {
        None | Some(Value::Null) => (range.start.col..=range.end.col).collect(),
        Some(Value::Array(list)) => list
            .iter()
            .map(|v| {
                v.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|c| (range.start.col..=range.end.col).contains(c))
                    .ok_or_else(|| {
                        refuse("bad_argument", "A column to compare is outside the range.")
                    })
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(refuse("bad_argument", "`columns` must be an array.")),
    };
    if columns.is_empty() {
        return Err(refuse(
            "no_columns",
            "Select at least one column that contains duplicates.",
        ));
    }
    check_movable(sheet, &range)?;
    let first_data = range.start.row + u32::from(area.header);
    let index = CellIndex::build(sheet);
    let mut seen: HashSet<String> = HashSet::new();
    let (mut keep, mut removed) = (Vec::new(), Vec::new());
    for row in first_data..=range.end.row {
        let mut key = String::new();
        for &col in &columns {
            key.push_str(&shown(&host.workbook, sheet, &index, row, col).to_lowercase());
            key.push('\u{1f}');
        }
        if seen.insert(key) {
            keep.push(row);
        } else {
            removed.push(row);
        }
    }
    Ok(DupPlan {
        range,
        table: area.table,
        keep,
        removed,
        first_data,
    })
}

/// Excel's message after Remove Duplicates.
fn duplicates_message(removed: usize, unique: usize) -> String {
    let s = |n: usize| if n == 1 { "" } else { "s" };
    if removed == 0 {
        return "No duplicate values found.".into();
    }
    format!(
        "{removed} duplicate value{} found and removed; {unique} unique value{} remain{}.",
        s(removed),
        s(unique),
        if unique == 1 { "s" } else { "" }
    )
}

/// What the Remove Duplicates dialog opens with (range, header guess, columns) and, for the columns picked so far,
/// how many rows repeat.
pub fn duplicates_json(
    host: &XlsxHost,
    sheet_index: u32,
    args: &Value,
) -> Result<Value, EditError> {
    let area = dup_area(host, sheet_index, args)?;
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let index = CellIndex::build(sheet);
    let columns: Vec<Value> = (area.range.start.col..=area.range.end.col)
        .map(|c| {
            let head = shown(&host.workbook, sheet, &index, area.range.start.row, c);
            json!({ "col": c, "label": crate::address::column_label(c), "header": head })
        })
        .collect();
    let plan = duplicates_plan(host, sheet_index, args)?;
    Ok(json!({
        "range": format_range(&area.range),
        "header": area.header,
        // A table says itself whether it has a header row; the dialog can't change that.
        "table": sheet.tables.iter().any(|t| !t.removed && t.contains(area.range.start.row, area.range.start.col)),
        "columns": columns,
        "removed": plan.removed.len(),
        "unique": plan.keep.len(),
        "message": duplicates_message(plan.removed.len(), plan.keep.len()),
    }))
}

fn remove_duplicates(host: &mut XlsxHost, sheet_index: u32, args: &Value) -> Result<(), EditError> {
    let plan = duplicates_plan(host, sheet_index, args)?;
    if plan.removed.is_empty() {
        return Ok(());
    }
    let row_map: HashMap<u32, u32> = plan
        .keep
        .iter()
        .enumerate()
        .map(|(i, &row)| (row, plan.first_data + i as u32))
        .collect();
    let range = plan.range.clone();
    let in_data = |row: u32, col: u32| row >= plan.first_data && inside(&range, row, col);
    let mut touched: HashSet<(u32, u32)> = HashSet::new();
    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
    let mut cells: Vec<DumpCell> = Vec::with_capacity(sheet.cells.len());
    for mut cell in std::mem::take(&mut sheet.cells) {
        if in_data(cell.row, cell.col) {
            touched.insert((cell.row, cell.col));
            let Some(&to) = row_map.get(&cell.row) else {
                continue;
            };
            if to != cell.row {
                touched.insert((to, cell.col));
                let up = to as i32 - cell.row as i32;
                cell.row = to;
                if let Some(f) = &cell.formula {
                    cell.formula = Some(translate_formula(f, up, 0));
                }
                cell.set_spill_anchor(None);
            }
        }
        cells.push(cell);
    }
    sheet.replace_cells(cells);
    sheet.hyperlinks.retain_mut(|link| {
        let (s, e) = (link.range.start, link.range.end);
        if s != e || !in_data(s.row, s.col) {
            return true;
        }
        match row_map.get(&s.row) {
            Some(&to) => {
                link.range.start.row = to;
                link.range.end.row = to;
                true
            }
            None => false,
        }
    });
    sheet.notes.retain_mut(|note| {
        if !in_data(note.row, note.col) {
            return true;
        }
        match row_map.get(&note.row) {
            Some(&to) => {
                note.row = to;
                true
            }
            None => false,
        }
    });
    if let Some(i) = plan.table {
        // The table ends with its last row, as Excel's does.
        let end = plan.first_data + plan.keep.len() as u32 - 1;
        let table = &mut sheet.tables[i];
        table.range.end.row = end;
        table.part_edited = true;
    }
    host.dirty_sheets.insert(sheet_index);
    host.begin_value_batch();
    for (row, col) in touched {
        host.mark_touched(sheet_index, row, col);
        host.note_value_edit(sheet_index, row, col);
    }
    host.end_value_batch();
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Text to Columns

/// How one output column is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColumnFormat {
    General,
    Text,
    /// A date whose parts come in this order (`mdy`, `dmy`, `ymd`, `myd`, `dym`, `ydm`).
    Date([char; 3]),
    Skip,
}

enum Splitter {
    Delimited {
        delimiters: Vec<char>,
        /// Treat consecutive delimiters as one.
        merge: bool,
        qualifier: Option<char>,
    },
    /// Character positions a new column starts at.
    Fixed(Vec<usize>),
}

impl Splitter {
    fn split(&self, text: &str) -> Vec<String> {
        match self {
            Self::Fixed(breaks) => {
                let chars: Vec<char> = text.chars().collect();
                let mut out = Vec::with_capacity(breaks.len() + 1);
                let mut from = 0;
                for &at in breaks.iter().chain(std::iter::once(&usize::MAX)) {
                    let to = at.min(chars.len()).max(from);
                    let part: String = chars[from..to].iter().collect();
                    out.push(part.trim().to_owned());
                    from = to;
                }
                while out.len() > 1 && out.last().is_some_and(String::is_empty) {
                    out.pop();
                }
                out
            }
            Self::Delimited {
                delimiters,
                merge,
                qualifier,
            } => {
                let mut out = Vec::new();
                let mut field = String::new();
                let mut quoted = false;
                let mut after_delimiter = false;
                let mut chars = text.chars().peekable();
                while let Some(c) = chars.next() {
                    if quoted {
                        if Some(c) == *qualifier {
                            // A doubled qualifier inside a quoted field is one of itself.
                            if chars.peek() == Some(&c) {
                                chars.next();
                                field.push(c);
                            } else {
                                quoted = false;
                            }
                        } else {
                            field.push(c);
                        }
                        continue;
                    }
                    if Some(c) == *qualifier && field.is_empty() {
                        quoted = true;
                        after_delimiter = false;
                    } else if delimiters.contains(&c) {
                        if !(*merge && after_delimiter) {
                            out.push(std::mem::take(&mut field));
                        }
                        after_delimiter = true;
                    } else {
                        field.push(c);
                        after_delimiter = false;
                    }
                }
                out.push(field);
                out
            }
        }
    }
}

struct SplitPlan {
    /// The one source column.
    source: CellRange,
    dest: CellAddress,
    formats: Vec<ColumnFormat>,
    /// Source row and its fields, for the rows that hold anything.
    rows: Vec<(u32, Vec<String>)>,
    /// Output columns the widest row needs (skipped ones left out).
    width: u32,
}

impl SplitPlan {
    fn format(&self, field: usize) -> ColumnFormat {
        self.formats
            .get(field)
            .copied()
            .unwrap_or(ColumnFormat::General)
    }

    /// Every cell the command writes: `(row, col, field text, how it is read)`.
    fn writes(&self) -> Vec<(u32, u32, &str, ColumnFormat)> {
        let mut out = Vec::new();
        for (row, fields) in &self.rows {
            let mut col = self.dest.col;
            for (i, field) in fields.iter().enumerate() {
                let format = self.format(i);
                if format == ColumnFormat::Skip {
                    continue;
                }
                out.push((
                    self.dest.row + (row - self.source.start.row),
                    col,
                    field.as_str(),
                    format,
                ));
                col += 1;
            }
        }
        out
    }

    fn area(&self) -> CellRange {
        CellRange {
            start: self.dest,
            end: CellAddress {
                row: self.dest.row + (self.source.end.row - self.source.start.row),
                col: self.dest.col + self.width.max(1) - 1,
            },
        }
    }
}

fn one_char(v: &Value) -> Option<char> {
    let s = v.as_str()?;
    let mut chars = s.chars();
    let c = chars.next()?;
    chars.next().is_none().then_some(c)
}

fn splitter_from_args(args: &Value) -> Result<Splitter, EditError> {
    let bad = |m: &str| refuse("bad_argument", m);
    if let Some(list) = args.get("breaks").filter(|v| !v.is_null()) {
        let mut breaks = list
            .as_array()
            .ok_or_else(|| bad("`breaks` must be an array of character positions."))?
            .iter()
            .map(|v| {
                v.as_u64()
                    .map(|n| n as usize)
                    .filter(|n| *n > 0)
                    .ok_or_else(|| {
                        bad("A column break must be a position after the first character.")
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        breaks.sort_unstable();
        breaks.dedup();
        return Ok(Splitter::Fixed(breaks));
    }
    let delimiters = match args.get("delimiters") {
        None | Some(Value::Null) => vec!['\t'],
        Some(Value::Array(list)) => list
            .iter()
            .map(|v| one_char(v).ok_or_else(|| bad("Each delimiter must be one character.")))
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(bad("`delimiters` must be an array of characters.")),
    };
    let qualifier = match args.get("qualifier") {
        None => Some('"'),
        Some(Value::Null) => None,
        Some(v) => {
            Some(one_char(v).ok_or_else(|| bad("The text qualifier must be one character."))?)
        }
    };
    Ok(Splitter::Delimited {
        delimiters,
        merge: opt_bool(args, "consecutive", false)?,
        qualifier,
    })
}

fn formats_from_args(args: &Value) -> Result<Vec<ColumnFormat>, EditError> {
    let list = match args.get("formats") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(list)) => list,
        Some(_) => return Err(refuse("bad_argument", "`formats` must be an array.")),
    };
    list.iter()
        .map(|v| match v.as_str() {
            Some("general") => Ok(ColumnFormat::General),
            Some("text") => Ok(ColumnFormat::Text),
            Some("skip") => Ok(ColumnFormat::Skip),
            Some("mdy") => Ok(ColumnFormat::Date(['m', 'd', 'y'])),
            Some("dmy") => Ok(ColumnFormat::Date(['d', 'm', 'y'])),
            Some("ymd") => Ok(ColumnFormat::Date(['y', 'm', 'd'])),
            Some("myd") => Ok(ColumnFormat::Date(['m', 'y', 'd'])),
            Some("dym") => Ok(ColumnFormat::Date(['d', 'y', 'm'])),
            Some("ydm") => Ok(ColumnFormat::Date(['y', 'd', 'm'])),
            _ => Err(refuse(
                "bad_argument",
                "A column format is general, text, skip or a date order such as mdy.",
            )),
        })
        .collect()
}

fn split_plan(host: &XlsxHost, sheet_index: u32, args: &Value) -> Result<SplitPlan, EditError> {
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let mut source = opt_str(args, "range")?
        .and_then(parse_range)
        .map(normalize_range)
        .ok_or_else(|| refuse("bad_argument", "Text to Columns needs a range."))?;
    if source.start.col != source.end.col {
        return Err(refuse(
            "text_columns_one_column",
            "Text to Columns converts one column at a time. Select a range that is one column wide.",
        ));
    }
    // A whole column stops at its last cell.
    let col = source.start.col;
    let last = sheet
        .cells
        .iter()
        .filter(|c| {
            c.col == col && !(matches!(c.value, DumpCellValue::Null) && c.formula.is_none())
        })
        .map(|c| c.row)
        .filter(|r| (source.start.row..=source.end.row).contains(r))
        .max()
        .ok_or_else(|| refuse("text_columns_empty", "No data was selected to parse."))?;
    source.end.row = last;
    let dest = match opt_str(args, "destination")? {
        None => source.start,
        Some(s) if s.trim().is_empty() => source.start,
        Some(s) => parse_address(&s.trim().replace('$', "").to_uppercase())
            .ok_or_else(|| refuse("bad_destination", "The destination reference is not valid."))?,
    };
    let splitter = splitter_from_args(args)?;
    let formats = formats_from_args(args)?;
    let index = CellIndex::build(sheet);
    let mut rows = Vec::new();
    let mut width = 0;
    for row in source.start.row..=source.end.row {
        let text = shown(&host.workbook, sheet, &index, row, col);
        if text.is_empty() {
            continue;
        }
        let fields = splitter.split(&text);
        let used = fields
            .iter()
            .enumerate()
            .filter(|(i, _)| formats.get(*i) != Some(&ColumnFormat::Skip))
            .count() as u32;
        width = width.max(used);
        rows.push((row, fields));
    }
    let plan = SplitPlan {
        source,
        dest,
        formats,
        rows,
        width,
    };
    let area = plan.area();
    if area.end.col > MAX_COL || area.end.row > crate::address::MAX_ROW {
        return Err(refuse(
            "text_columns_edge",
            "The split columns would run past the edge of the sheet.",
        ));
    }
    Ok(plan)
}

/// The Text to Columns dialog's preview: the first rows as they would split, and whether the split would replace
/// data to the right (Excel asks first).
pub fn split_json(host: &XlsxHost, sheet_index: u32, args: &Value) -> Result<Value, EditError> {
    let plan = split_plan(host, sheet_index, args)?;
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let index = CellIndex::build(sheet);
    let replaces = plan.writes().iter().any(|&(row, col, _, _)| {
        !inside(&plan.source, row, col)
            && get_cell(sheet, &index, row, col)
                .is_some_and(|c| !matches!(c.value, DumpCellValue::Null) || c.formula.is_some())
    });
    let sample: Vec<Value> = plan
        .rows
        .iter()
        .take(50)
        .map(|(row, fields)| {
            json!({
                "text": shown(&host.workbook, sheet, &index, *row, plan.source.start.col),
                "fields": fields,
            })
        })
        .collect();
    Ok(json!({
        "range": format_range(&plan.source),
        "destination": crate::address::format_address(&plan.dest),
        "area": format_range(&plan.area()),
        "columns": plan.rows.iter().map(|(_, f)| f.len()).max().unwrap_or(0),
        "rows": plan.rows.len(),
        "sample": sample,
        "replaces": replaces,
    }))
}

/// `31.12.2026` read in the given order, as a serial.
fn date_in_order(text: &str, order: [char; 3], date1904: bool) -> Option<f64> {
    let digits = text.trim();
    let parts: Vec<String> =
        if digits.chars().all(|c| c.is_ascii_digit()) && matches!(digits.len(), 6 | 8) {
            // 20261231: no separators, the year takes the digits two-digit parts leave.
            let year = digits.len() - 4;
            let mut at = 0;
            order
                .iter()
                .map(|p| {
                    let len = if *p == 'y' { year } else { 2 };
                    let part = digits[at..at + len].to_owned();
                    at += len;
                    part
                })
                .collect()
        } else {
            digits
                .split(|c: char| !c.is_alphanumeric())
                .filter(|p| !p.is_empty())
                .map(str::to_owned)
                .collect()
        };
    let [a, b, c] = parts.as_slice() else {
        return None;
    };
    let (mut y, mut m, mut d) = (None, None, None);
    for (kind, part) in order.iter().zip([a, b, c]) {
        match kind {
            'y' => y = Some(part),
            'm' => m = Some(part),
            _ => d = Some(part),
        }
    }
    let year = {
        let text = y?;
        let n: i32 = text.parse().ok()?;
        match text.len() {
            1 | 2 if n < 30 => 2000 + n,
            1 | 2 => 1900 + n,
            _ => n,
        }
    };
    let month = match m?.parse::<u32>() {
        Ok(n) => n,
        Err(_) => {
            const NAMES: [&str; 12] = [
                "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
            ];
            let name: String = m?.to_lowercase().chars().take(3).collect();
            NAMES.iter().position(|n| *n == name)? as u32 + 1
        }
    };
    crate::numfmt::serial_of(year, month, d?.parse().ok()?, date1904)
}

fn set_num_fmt(
    host: &mut XlsxHost,
    sheet_index: u32,
    row: u32,
    col: u32,
    code: &str,
) -> Result<(), EditError> {
    let style = {
        let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
        ensure_cell(sheet, row, col).style_id
    };
    let next = apply_style_patch(
        &mut host.workbook.styles,
        &mut host.style_cache,
        style,
        &StylePatch {
            num_fmt: Some(code.to_owned()),
            ..StylePatch::default()
        },
    );
    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
    set_style_id(ensure_cell(sheet, row, col), next);
    host.styles_dirty = true;
    Ok(())
}

fn text_to_columns(host: &mut XlsxHost, sheet_index: u32, args: &Value) -> Result<(), EditError> {
    let plan = split_plan(host, sheet_index, args)?;
    check_movable(host.sheet(sheet_index).map_err(sheet_err)?, &plan.area())?;
    let date1904 = host.workbook.date1904;
    host.begin_value_batch();
    let mut run = || -> Result<(), EditError> {
        for (row, col, field, format) in plan.writes() {
            match format {
                ColumnFormat::Skip => {}
                ColumnFormat::General => {
                    write_input(host, sheet_index, row, col, field.trim_end())?
                }
                ColumnFormat::Text => {
                    write_value(
                        host,
                        sheet_index,
                        row,
                        col,
                        &CellValue::Text(field.to_owned()),
                    )?;
                    set_num_fmt(host, sheet_index, row, col, "@")?;
                }
                ColumnFormat::Date(order) => match date_in_order(field, order, date1904) {
                    Some(serial) => {
                        write_value(host, sheet_index, row, col, &CellValue::Number(serial))?;
                        set_num_fmt(host, sheet_index, row, col, "m/d/yyyy")?;
                    }
                    // Not a date in that order: kept as it is, as Excel does.
                    None => write_input(host, sheet_index, row, col, field)?,
                },
            }
        }
        Ok(())
    };
    let ran = run();
    host.end_value_batch();
    ran
}

// ---------------------------------------------------------------------------------------------
// What-If Analysis > Data Table

/// `range` is the selection Excel asks for: the formula row or column and the input values as well as the results.
fn data_table_from_args(sheet: &ActiveWorksheet, args: &Value) -> Result<DataTable, EditError> {
    let whole = opt_str(args, "range")?
        .and_then(parse_range)
        .map(normalize_range)
        .filter(|r| r.end.row > r.start.row && r.end.col > r.start.col)
        .ok_or_else(|| {
            refuse(
                "data_table_range",
                "Select the input values and the formula cell with them: at least two rows and two columns.",
            )
        })?;
    let input = |key: &str| -> Result<Option<CellAddress>, EditError> {
        match opt_str(args, key)?.map(str::trim).filter(|s| !s.is_empty()) {
            None => Ok(None),
            Some(s) => parse_address(&s.replace('$', "").to_uppercase())
                .map(Some)
                .ok_or_else(|| refuse("data_table_input", "Input cell reference is not valid.")),
        }
    };
    let (row_input, col_input) = (input("rowInput")?, input("colInput")?);
    if row_input.is_none() && col_input.is_none() {
        return Err(refuse(
            "data_table_input",
            "Enter a row input cell, a column input cell, or both.",
        ));
    }
    if [row_input, col_input]
        .into_iter()
        .flatten()
        .any(|at| inside(&whole, at.row, at.col))
    {
        return Err(refuse(
            "data_table_input",
            "Input cell reference is not valid: the input cell can't be inside the table.",
        ));
    }
    if row_input.is_some() && row_input == col_input {
        return Err(refuse(
            "data_table_input",
            "The row and column input cells must be different cells.",
        ));
    }
    let table = DataTable {
        range: CellRange {
            start: CellAddress {
                row: whole.start.row + 1,
                col: whole.start.col + 1,
            },
            end: whole.end,
        },
        row_input,
        col_input,
        deleted: false,
    };
    if live_tables(sheet).any(|t| overlaps(&t.range, &table.range)) {
        return Err(refuse(
            "data_table_range",
            "A data table can't be made inside a table. Convert the table to a range first.",
        ));
    }
    check_movable(sheet, &table.range)?;
    Ok(table)
}

fn create_data_table(host: &mut XlsxHost, sheet_index: u32, args: &Value) -> Result<(), EditError> {
    let table = data_table_from_args(host.sheet(sheet_index).map_err(sheet_err)?, args)?;
    host.begin_value_batch();
    let r = table.range.clone();
    for row in r.start.row..=r.end.row {
        for col in r.start.col..=r.end.col {
            write_input(host, sheet_index, row, col, "")?;
        }
    }
    host.end_value_batch();
    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
    // The file keeps the table on its first result cell, so that cell exists from the start.
    ensure_cell(sheet, r.start.row, r.start.col);
    sheet.data_tables.push(table);
    host.dirty_sheets.insert(sheet_index);
    Ok(())
}

// ---------------------------------------------------------------------------------------------

/// The undo scope of the command: the cells it writes when that is a bounded block, else the sheet.
pub(crate) fn op_scope(
    host: &XlsxHost,
    id: &str,
    args: &Value,
) -> Result<(ChangeKind, Vec<EditScope>), EditError> {
    let sheet = req_u32(args, "sheet")?;
    let whole = (ChangeKind::Structure, vec![EditScope::Sheet { sheet }]);
    let (range, parts) = match id {
        "removeDuplicates" => {
            let area = dup_area(host, sheet, args)?;
            if area.table.is_some() {
                return Ok(whole);
            }
            (
                area.range,
                vec![
                    super::host::LINK_PART.to_owned(),
                    super::host::NOTES_PART.to_owned(),
                ],
            )
        }
        "textToColumns" => (split_plan(host, sheet, args)?.area(), Vec::new()),
        _ => return Ok(whole),
    };
    let Some(ranges) = super::paste_cells::banded_ranges_up_to(&range, SCOPE_CELL_CAP) else {
        return Ok(whole);
    };
    let mut scopes = vec![EditScope::Cells { sheet, ranges }];
    if !parts.is_empty() {
        scopes.push(EditScope::Parts { sheet, parts });
    }
    Ok((ChangeKind::Cells, scopes))
}

pub fn register_data_tool_commands(registry: &mut CommandRegistry) {
    type Run = fn(&mut XlsxHost, u32, &Value) -> Result<(), EditError>;
    let tools: [(&'static str, Run); 3] = [
        ("removeDuplicates", remove_duplicates),
        ("textToColumns", text_to_columns),
        ("createDataTable", create_data_table),
    ];
    for (id, run) in tools {
        registry.register(Command::stub(id, id).with_runner(move |host, args| {
            let sheet = req_u32(args, "sheet")?;
            run(host_mut(host)?, sheet, args)?;
            Ok(ChangeSet::new(ChangeKind::Structure, id).with_sheet(sheet))
        }));
    }
}
