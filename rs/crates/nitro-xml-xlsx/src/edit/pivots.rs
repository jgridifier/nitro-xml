// SPDX-License-Identifier: MIT
//! PivotTables (#624): `createPivotTable`, `setPivotTable`, `refreshPivotTables` and `removePivotTable`, and what the
//! Fields pane shows ([`pivot_json`], [`items_json`]).
//!
//! A PivotTable's numbers are values in cells, worked out only by these commands: typing in the source changes nothing
//! until a refresh, as in Excel, so an edit costs the same with a PivotTable in the workbook as without one.
//!
//! The sheet's list of PivotTables is replaced whole by each command, and every list a sheet has had is kept in
//! [`PivotLog`]. An undo snapshot names the one in force, so undo brings back what it was worked out from as well.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError, EditScope};
use serde_json::{json, Map, Value};

use crate::view::sheets_ref::AllSheetsRef;

use super::cells::{ensure_cell, host_mut, set_style_id, sheet_err, write_value};
use super::filter::{determine_region, opt_bool, opt_str, req_u32};
use super::host::XlsxHost;
use super::sheet_refs::quote_sheet;
use super::style_patch::{apply_style_patch, StylePatch};
use crate::address::{format_address, format_range, MAX_COL, MAX_ROW};
use crate::model::{
    ActiveWorksheet, CellAddress, CellRange, DrawingObject, DumpCellValue, SheetSelection,
    WorkbookSlice,
};
use crate::names::target_of_formula;
use crate::numfmt::{format_value, is_date_format, CellValue, FormatOptions};
use crate::pivot::{
    parse_pivot_table, pivot_covering, ItemKind, PivotLayout, PivotStyleInfo, PivotTable,
};
use crate::pivot_calc::{compile, quoted, renamed, tidy, CalcField, Calculator};
use crate::pivot_dates::{
    holds_dates, natural_steps, natural_units, DateGroup, DateUnit, GroupedBy, NumberGroup,
};
use crate::pivot_engine::{
    rows_behind, work_out, Agg, BaseItem, CacheField, FieldBuilder, ItemOrder, Out, PivotCache,
    PivotGrid, PivotReport, PivotValue, ShowAs, ShowBase, ValueField, EMPTY_SIZE,
};
use crate::pivot_xml::{definition_xml, shown_one, PivotDef, PivotSource};
use crate::sheet_access::CellIndex;
use crate::styles::style_at;

/// Codes of the refusals these commands raise; the code leads the message (`code: message`).
pub const PIVOT_EDIT_REFUSAL_CODES: &[&str] = &[
    "pivot_invalid",
    "pivot_source",
    "pivot_field_names",
    "pivot_not_found",
    "pivot_unsupported",
    "pivot_would_overwrite",
    "pivot_overlap",
    "pivot_no_room",
    "pivot_too_big",
    "pivot_name_taken",
    "pivot_nothing_shown",
    "pivot_formula",
];

/// Excel's style for a new PivotTable.
const STYLE: &str = "PivotStyleLight16";
/// The most columns and rows a source may have.
const MAX_FIELDS: usize = 1_000;

/// Data a source range was read into, by the range's text.
type Held = Vec<(String, Arc<PivotCache>)>;

/// Every list of PivotTables a sheet has had this session, in order, by sheet id; a sheet's first is the one it was
/// opened with. `now` says which one each changed sheet has.
#[derive(Debug, Clone, Default)]
pub struct PivotLog {
    lists: Vec<(u32, Vec<PivotTable>)>,
    now: BTreeMap<u32, usize>,
    /// Data read to find an edit's scope, for the edit itself ([`read_now`]).
    held: Arc<Mutex<Held>>,
}

impl PivotLog {
    pub(crate) fn to_snap(&self) -> Value {
        self.now
            .iter()
            .map(|(id, at)| (id.to_string(), json!(at)))
            .collect::<Map<_, _>>()
            .into()
    }

    pub(crate) fn parse(&self, v: &Value) -> Result<BTreeMap<u32, usize>, String> {
        v.as_object()
            .ok_or("snapshot pivots is not an object")?
            .iter()
            .map(|(id, at)| {
                let id: u32 = id
                    .parse()
                    .map_err(|_| "snapshot pivots key is not a sheet id")?;
                let at = at.as_u64().map(|n| n as usize);
                let at = at
                    .filter(|n| self.lists.get(*n).is_some_and(|l| l.0 == id))
                    .ok_or("snapshot pivots entry is unknown")?;
                Ok((id, at))
            })
            .collect()
    }

    /// The list a sheet was opened with, when this session changed it.
    pub(crate) fn opened(&self, sheet_id: u32) -> Option<&[PivotTable]> {
        self.lists
            .iter()
            .find(|(id, _)| *id == sheet_id)
            .map(|(_, list)| list.as_slice())
    }

    /// Which list each changed sheet has: another answer means a PivotTable changed.
    pub fn now(&self) -> &BTreeMap<u32, usize> {
        &self.now
    }

    /// Whether the sheet's list is one this session made.
    pub(crate) fn changed(&self, sheet_id: u32) -> bool {
        self.now.contains_key(&sheet_id)
    }
}

/// Put back the lists a snapshot names.
pub(crate) fn restore(host: &mut XlsxHost, now: BTreeMap<u32, usize>) {
    for sheet in &mut host.sheets {
        let list = match now.get(&sheet.sheet_id) {
            Some(at) => host.pivot_log.lists.get(*at).map(|l| l.1.clone()),
            None => host.pivot_log.opened(sheet.sheet_id).map(<[_]>::to_vec),
        };
        if let Some(list) = list {
            sheet.pivot_tables = list;
        }
    }
    host.pivot_log.now = now;
}

fn set_list(host: &mut XlsxHost, sheet: usize, list: Vec<PivotTable>) {
    let ws = &mut host.sheets[sheet];
    let id = ws.sheet_id;
    let was = std::mem::replace(&mut ws.pivot_tables, list.clone());
    if host.pivot_log.opened(id).is_none() {
        host.pivot_log.lists.push((id, was));
    }
    host.pivot_log.lists.push((id, list));
    host.pivot_log
        .now
        .insert(id, host.pivot_log.lists.len() - 1);
    host.dirty_sheets.insert(sheet as u32);
}

fn refuse(code: &'static str, message: impl Into<String>) -> EditError {
    EditError::refused(code, message)
}

fn bad(message: impl Into<String>) -> EditError {
    refuse("pivot_invalid", message)
}

// ---------------------------------------------------------------------------------------------------------------------
// The source
// ---------------------------------------------------------------------------------------------------------------------

/// The sheet and the cells of a source, header row first and a table's total row left out.
fn cells_of(host: &XlsxHost, source: &PivotSource) -> Result<(usize, CellRange), EditError> {
    let gone = || {
        refuse(
            "pivot_source",
            format!("The PivotTable's data ({}) can't be found. Its sheet, table or name was deleted or renamed.", source.text()),
        )
    };
    let sheet_named = |name: &str| {
        host.sheets
            .iter()
            .position(|s| s.name.to_lowercase() == name.to_lowercase())
    };
    match source {
        PivotSource::Range { sheet, range } => {
            Ok((sheet_named(sheet).ok_or_else(gone)?, range.clone()))
        }
        PivotSource::Name(name) => {
            let wanted = name.to_lowercase();
            for (i, sheet) in host.sheets.iter().enumerate() {
                let mut tables = sheet.tables.iter().filter(|t| !t.removed);
                if let Some(t) = tables.find(|t| t.display_name.to_lowercase() == wanted) {
                    let mut range = t.range.clone();
                    if t.totals_row {
                        range.end.row = range.end.row.saturating_sub(1);
                    }
                    return Ok((i, range));
                }
            }
            let names: Vec<String> = host.sheets.iter().map(|s| s.name.clone()).collect();
            let defined = &host.workbook.defined_names;
            defined
                .iter()
                .find(|n| n.name.to_lowercase() == wanted)
                .and_then(|n| target_of_formula(&names, &n.formula))
                .map(|t| (t.sheet as usize, t.range))
                .ok_or_else(gone)
        }
    }
}

fn value_of(cell: &DumpCellValue, date: bool) -> PivotValue {
    let number = |n: f64| {
        if date {
            PivotValue::Date(n)
        } else {
            PivotValue::Number(n)
        }
    };
    match cell {
        DumpCellValue::Null => PivotValue::Blank,
        DumpCellValue::Number(n) => number(*n),
        DumpCellValue::NumberRaw(s) => s
            .parse()
            .map_or_else(|_| PivotValue::Text(Arc::clone(s)), number),
        DumpCellValue::String(s) if s.is_empty() => PivotValue::Blank,
        DumpCellValue::String(s) => PivotValue::Text(Arc::clone(s)),
        DumpCellValue::Bool(b) => PivotValue::Bool(*b),
        DumpCellValue::Error(e) => PivotValue::Error(Arc::clone(e)),
    }
}

/// Read the source's rows as they are now.
fn read_source(host: &XlsxHost, source: &PivotSource) -> Result<PivotCache, EditError> {
    let (at, mut range) = cells_of(host, source)?;
    let sheet = &host.sheets[at];
    // Whole columns end where the sheet's cells do.
    let last = sheet.cells.iter().map(|c| c.row).max().unwrap_or(0);
    range.end.row = range.end.row.min(last.max(range.start.row));
    let (rows, cols) = (
        (range.end.row - range.start.row) as usize,
        (range.end.col - range.start.col) as usize + 1,
    );
    if rows == 0 || cols > MAX_FIELDS {
        return Err(refuse(
            "pivot_source",
            "The PivotTable's data needs a row of column names with at least one row under it.",
        ));
    }
    let index = CellIndex::build(sheet);
    let styles = &host.workbook.styles;
    // One look at each number format, not one per cell.
    let mut dates: BTreeMap<u32, bool> = BTreeMap::new();
    let mut fields: Vec<CacheField> = Vec::with_capacity(cols);
    for col in range.start.col..=range.end.col {
        let name = super::tables::cell_text(host, sheet, range.start.row, col);
        if name.trim().is_empty() {
            return Err(refuse(
                "pivot_field_names",
                "The PivotTable field name is not valid. Every column of the data needs a name in its first row.",
            ));
        }
        let mut unique = name.clone();
        let mut n = 2;
        while fields
            .iter()
            .any(|f| f.name.to_lowercase() == unique.to_lowercase())
        {
            unique = format!("{name}{n}");
            n += 1;
        }
        let mut b = FieldBuilder::new(unique, rows);
        for row in range.start.row + 1..=range.end.row {
            let Some(cell) = index.get(sheet, row, col) else {
                b.push(PivotValue::Blank);
                continue;
            };
            let style = cell.style_id.unwrap_or(0);
            let date = *dates
                .entry(style)
                .or_insert_with(|| is_date_format(&style_at(styles, Some(style)).num_fmt));
            let value = value_of(&cell.value, date);
            if matches!(value, PivotValue::Number(_) | PivotValue::Date(_)) {
                b.format(&style_at(styles, Some(style)).num_fmt);
            }
            b.push(value);
        }
        fields.push(b.finish());
    }
    Ok(PivotCache {
        fields,
        rows,
        ..PivotCache::default()
    })
}

/// The report over a source whose columns changed: fields are found again by name, and the ones that are gone leave it.
fn follow(def: &PivotDef, cache: &PivotCache) -> PivotDef {
    let names: Vec<String> = cache.fields.iter().map(|f| f.name.clone()).collect();
    let groups = cache.date_groups();
    let calcs = cache.calcs.clone();
    if names == def.fields {
        return PivotDef {
            groups,
            calcs,
            ..def.clone()
        };
    }
    let to: Vec<Option<usize>> = def
        .fields
        .iter()
        .map(|old| {
            names
                .iter()
                .position(|n| n.to_lowercase() == old.to_lowercase())
        })
        .collect();
    let report = def.report.moved(&|f| to.get(f).copied().flatten());
    PivotDef {
        fields: names,
        groups,
        calcs,
        report,
        ..def.clone()
    }
}

/// The data grouped as `groups` says and with the calculated fields `calcs`; the same data when it is already.
fn with_made(
    cache: Arc<PivotCache>,
    groups: &[DateGroup],
    calcs: &[CalcField],
    date1904: bool,
) -> Arc<PivotCache> {
    if cache.date_groups() == groups && cache.calcs == calcs {
        cache
    } else {
        Arc::new(cache.grouped(groups, date1904).with_calcs(calcs))
    }
}

/// `{ start, end, by }`, each of them optional: the steps a column of numbers is cut into.
fn steps_of(field: &CacheField, v: &Value) -> Result<NumberGroup, EditError> {
    let cannot = |m: &str| refuse("pivot_cannot_group", m);
    let (min, max, by) = natural_steps(field).ok_or_else(|| {
        cannot("Cannot group that selection. A column can be cut into steps when it holds only numbers.")
    })?;
    let number = |key: &str| match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(n) => n
            .as_f64()
            .filter(|n| n.is_finite())
            .map(Some)
            .ok_or_else(|| bad("`start`, `end` and `by` must be numbers.")),
    };
    let steps = NumberGroup {
        start: number("start")?,
        end: number("end")?,
        by: number("by")?.unwrap_or(by),
    };
    steps.steps(min, max).map_err(cannot)?;
    Ok(steps)
}

/// What `calculated` asks for.
struct Calcs {
    all: Vec<CalcField>,
    /// The new ones, which go to Values.
    added: Vec<String>,
    /// Old and new names.
    renamed: Vec<(String, String)>,
}

/// `calcs` with the changes the command asks for: `calculated: { Margin: "Profit/Sales" }` makes or changes one, `null`
/// deletes it, `{ name, formula }` gives it another name as well.
fn calc_args(cache: &PivotCache, calcs: &[CalcField], args: &Value) -> Result<Calcs, EditError> {
    let mut out = Calcs {
        all: calcs.to_vec(),
        added: Vec::new(),
        renamed: Vec::new(),
    };
    let asked = match args.get("calculated") {
        None | Some(Value::Null) => return Ok(out),
        Some(Value::Object(all)) => all,
        Some(_) => return Err(bad("`calculated` must be an object by field name.")),
    };
    let wrong = |m: String| refuse("pivot_formula", m);
    let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    let own = &cache.fields[..cache.first_calc()];
    let names = |calcs: &[CalcField]| -> Vec<String> {
        let own = own.iter().map(|f| f.name.clone());
        own.chain(calcs.iter().map(|c| c.name.clone())).collect()
    };
    for (name, v) in asked {
        let name = name.trim();
        let at = out.all.iter().position(|c| same(&c.name, name));
        if v.is_null() {
            let at = at.ok_or_else(|| bad(format!("There is no calculated field {name}.")))?;
            let gone = own.len() + at;
            let all = names(&out.all);
            let user = out.all.iter().find(|c| {
                !same(&c.name, name)
                    && compile(&c.formula, &all).is_ok_and(|f| f.uses.contains(&gone))
            });
            if let Some(user) = user {
                return Err(wrong(format!(
                    "{} is part of the formula of {}. Change that one first.",
                    out.all[at].name, user.name
                )));
            }
            out.all.remove(at);
            continue;
        }
        let formula = v.as_str().or_else(|| v.get("formula")?.as_str());
        let wanted = v.get("name").and_then(Value::as_str).map(str::trim);
        let new_name = wanted.unwrap_or(name);
        if new_name.is_empty() {
            return Err(bad("A calculated field needs a name."));
        }
        let taken = own.iter().any(|f| same(&f.name, new_name))
            || (out.all.iter().enumerate()).any(|(i, c)| Some(i) != at && same(&c.name, new_name));
        if taken {
            return Err(refuse(
                "pivot_name_taken",
                "PivotTable field name already exists.",
            ));
        }
        let at = match (at, formula) {
            (Some(at), _) => at,
            (None, None) => {
                return Err(bad(format!("The calculated field {name} needs a formula.")))
            }
            (None, Some(_)) => {
                out.all.push(CalcField {
                    name: new_name.to_owned(),
                    formula: String::new(),
                });
                out.added.push(new_name.to_owned());
                out.all.len() - 1
            }
        };
        if out.all[at].name != new_name {
            let was = names(&out.all);
            let old = std::mem::replace(&mut out.all[at].name, new_name.to_owned());
            let now = names(&out.all);
            for c in &mut out.all {
                c.formula = renamed(&c.formula, &was, &now);
            }
            out.renamed.push((old, new_name.to_owned()));
        }
        if let Some(formula) = formula {
            out.all[at].formula = formula.trim().trim_start_matches('=').to_owned();
        }
    }
    // Once they are all there: one may name another that came after it.
    let all = names(&out.all);
    for (name, _) in asked {
        let to = out.renamed.iter().find(|r| same(&r.0, name.trim()));
        let name = to.map_or(name.trim(), |r| &r.1);
        if let Some(c) = out.all.iter_mut().find(|c| same(&c.name, name)) {
            compile(&c.formula, &all).map_err(wrong)?;
            c.formula = tidy(&c.formula, &all);
        }
    }
    let calculator = Calculator::new(&all, own.len(), &out.all);
    if let Some(i) = (0..out.all.len()).find(|i| calculator.circular(own.len() + i)) {
        return Err(wrong(format!(
            "The formula of {} comes back to itself.",
            out.all[i].name
        )));
    }
    Ok(out)
}

/// New calculated fields go to Values, as in Excel, unless the command says what stands there.
fn place_calcs(cache: &PivotCache, added: &[String], report: &mut PivotReport, args: &Value) {
    if args.get("values").is_some_and(|v| !v.is_null()) {
        return;
    }
    for name in added {
        if let Some(field) = cache.fields.iter().position(|f| f.name == *name) {
            report.values.push(ValueField {
                field,
                agg: Agg::Sum,
                show: ShowAs::Normal,
                base: None,
                name: value_name(cache, &report.values, field, Agg::Sum),
                num_fmt: "General".to_owned(),
            });
        }
    }
}

/// `groups` with the ones the command asks for (`group: { Date: ["months", "years"], Age: { by: 10 } }`, `[]` for none),
/// and the columns it names.
fn group_args(
    cache: &PivotCache,
    groups: &[DateGroup],
    args: &Value,
) -> Result<(Vec<DateGroup>, Vec<String>), EditError> {
    let mut out = groups.to_vec();
    let mut asked = Vec::new();
    let all = match args.get("group") {
        None | Some(Value::Null) => return Ok((out, asked)),
        Some(Value::Object(all)) => all,
        Some(_) => return Err(bad("`group` must be an object by field name.")),
    };
    let plain = cache.ungrouped();
    for (name, units) in all {
        let field = &plain.fields[field_of(&plain, &json!(name))?];
        if units.is_object() {
            let steps = steps_of(field, units)?;
            out.retain(|g| g.base != field.name);
            out.push(DateGroup::of_numbers(&field.name, steps));
            continue;
        }
        let units = units
            .as_array()
            .and_then(|a| {
                let each = a.iter().map(|u| u.as_str().and_then(DateUnit::parse));
                each.collect::<Option<Vec<DateUnit>>>()
            })
            .ok_or_else(|| {
                bad("`group` holds days, months, quarters and years for each field of dates, and { start, end, by } for one of numbers.")
            })?;
        out.retain(|g| g.base != field.name);
        if units.is_empty() {
            continue;
        }
        let group = DateGroup::new(&field.name, units);
        let taken = |n: &str| plain.fields.iter().any(|f| f.name.eq_ignore_ascii_case(n));
        if group.units[1..].iter().any(|(_, n)| taken(n)) {
            return Err(refuse(
                "pivot_name_taken",
                "PivotTable field name already exists.",
            ));
        }
        if plain
            .grouped(std::slice::from_ref(&group), false)
            .groups
            .is_empty()
        {
            return Err(refuse(
                "pivot_cannot_group",
                "Cannot group that selection. A column can be grouped when it holds only dates.",
            ));
        }
        asked.push(field.name.clone());
        out.push(group);
    }
    Ok((out, asked))
}

/// The fields of larger units go in front of the date column that was just grouped, largest first.
fn place_groups(cache: &PivotCache, asked: &[String], report: &mut PivotReport) {
    for (&base, raw) in &cache.raw {
        if !asked.contains(&raw.name) {
            continue;
        }
        let mut larger: Vec<(DateUnit, usize)> = (cache.groups.iter())
            .filter(|g| g.base == base && g.field != base && !report.on_axis(g.field))
            .filter_map(|g| Some((g.unit()?, g.field)))
            .collect();
        larger.small_sort_by(|a, b| b.cmp(a));
        for axis in [&mut report.rows, &mut report.cols] {
            if let Some(at) = axis.iter().position(|f| *f == base) {
                axis.splice(at..at, larger.iter().map(|l| l.1));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The sheet
// ---------------------------------------------------------------------------------------------------------------------

fn meets(a: &CellRange, b: &CellRange) -> bool {
    a.start.row <= b.end.row
        && b.start.row <= a.end.row
        && a.start.col <= b.end.col
        && b.start.col <= a.end.col
}

fn holds(r: &CellRange, row: u32, col: u32) -> bool {
    (r.start.row..=r.end.row).contains(&row) && (r.start.col..=r.end.col).contains(&col)
}

fn block(row: u32, col: u32, rows: usize, cols: usize) -> CellRange {
    CellRange {
        start: CellAddress { row, col },
        end: CellAddress {
            row: row + (rows.max(1) - 1) as u32,
            col: col + (cols.max(1) - 1) as u32,
        },
    }
}

/// What a PivotTable is put on the sheet with, besides its report.
pub(super) struct Place {
    /// The one it takes the place of.
    index: Option<usize>,
    name: String,
    top: CellAddress,
    style: PivotStyleInfo,
    part: Option<String>,
    cache_part: Option<String>,
    /// Take the place of cells that hold something.
    replace: bool,
}

/// The words of the old report's header, grand total and filter cells: a file from an Excel in another language keeps
/// them.
#[derive(Default)]
struct Words {
    rows: Option<String>,
    cols: Option<String>,
    grand: Option<String>,
    /// A filter that hides nothing.
    all: Option<String>,
    /// A filter that shows some of its items.
    several: Option<String>,
}

fn words(
    book: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    old: &PivotTable,
    cache: &PivotCache,
) -> Words {
    let text = |row: u32, col: u32| {
        let at = sheet.find_cell_pos(row, col)?;
        match &sheet.cells[at].value {
            DumpCellValue::String(s) if !s.trim().is_empty() => Some(s.to_string()),
            _ => None,
        }
    };
    let (top, left) = (old.location.start.row, old.location.start.col);
    let compact = old.layout == PivotLayout::Compact;
    let rows = (compact && old.row_field_count > 0 && old.first_data_row > 0)
        .then(|| text(top + old.first_data_row - 1, left))
        .flatten();
    let cols = (compact && old.col_field_count > 0)
        .then(|| text(top, left + old.first_data_col))
        .flatten();
    let grand = old
        .row_items
        .iter()
        .position(|i| i.kind == ItemKind::Grand)
        .and_then(|i| text(top + old.first_data_row + i as u32, left));
    let mut found = Words {
        rows,
        cols,
        grand,
        ..Words::default()
    };
    if let (Ok(def), Some(page)) = (&old.def, old.page_area()) {
        for (i, f) in def.report.filters.iter().enumerate() {
            let said = text(page.start.row + i as u32, page.start.col + 1);
            let field = cache
                .fields
                .iter()
                .find(|c| Some(&c.name) == def.fields.get(*f));
            let item =
                field.is_some_and(|c| c.items.iter().any(|v| Some(shown(book, c, v)) == said));
            if !def.report.hidden.contains_key(f) {
                found.all = found.all.or(said);
            } else if !item {
                found.several = found.several.or(said);
            }
        }
    }
    found
}

/// The report's cells with the words of its header band put in.
fn worded(grid: &PivotGrid, def: &PivotDef, cache: &PivotCache, words: &Words) -> Vec<Vec<Out>> {
    let mut cells = grid.cells.clone();
    let report = &def.report;
    let Words {
        rows, cols, grand, ..
    } = words;
    let pick = |own: &Option<String>, was: &Option<String>, plain: &str| {
        own.clone()
            .or_else(|| was.clone())
            .unwrap_or_else(|| plain.to_owned())
    };
    if grid.first_data_row > 0 {
        let head = grid.first_data_row - 1;
        if !report.rows.is_empty() {
            if report.layout == PivotLayout::Compact {
                cells[head][0] = Out::Text(pick(&def.row_words, rows, "Row Labels"));
            } else {
                for (i, f) in report.rows.iter().enumerate() {
                    cells[head][i] = Out::Text(cache.fields[*f].name.clone());
                }
            }
        }
        if !report.cols.is_empty() {
            let left = grid.first_data_col;
            if report.layout == PivotLayout::Compact {
                cells[0][left] = Out::Text(pick(&def.col_words, cols, "Column Labels"));
            } else {
                let names = report.cols.iter().map(|f| cache.fields[*f].name.clone());
                let values = (report.values.len() > 1).then(|| "Values".to_owned());
                for (i, name) in names.chain(values).enumerate() {
                    if let Some(cell) = cells[0].get_mut(left + i) {
                        *cell = Out::Text(name);
                    }
                }
            }
        }
    }
    let grand = pick(&def.grand_words, grand, "Grand Total");
    if grand != "Grand Total" {
        for row in &mut cells {
            for cell in row {
                if matches!(cell, Out::Text(t) if t == "Grand Total") {
                    *cell = Out::Text(grand.clone());
                }
            }
        }
    }
    cells
}

/// An item as its field shows it.
pub(super) fn shown(book: &WorkbookSlice, field: &CacheField, v: &PivotValue) -> String {
    match v {
        PivotValue::Number(n) | PivotValue::Date(n) => {
            let options = FormatOptions {
                date1904: book.date1904,
                width: None,
                measure: None,
            };
            format_value(&CellValue::Number(*n), &field.num_fmt, &options).text
        }
        PivotValue::Text(s) => s.to_string(),
        PivotValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_owned(),
        PivotValue::Error(e) => e.to_string(),
        PivotValue::Blank => "(blank)".to_owned(),
    }
}

/// The rows over the body: each report filter's name and what it shows.
fn filter_rows(
    def: &PivotDef,
    cache: &PivotCache,
    grid: &PivotGrid,
    words: &Words,
) -> Vec<[Out; 2]> {
    let report = &def.report;
    report
        .filters
        .iter()
        .map(|&f| {
            let field = &cache.fields[f];
            let hidden = report.hidden.get(&f).map_or(&[][..], Vec::as_slice);
            let value = match shown_one(field, &grid.items[&f], hidden) {
                Some(at) => Out::Item(f, field.items[grid.items[&f][at] as usize].clone()),
                None if hidden.iter().any(|h| field.find(h).is_some()) => Out::Text(
                    words
                        .several
                        .clone()
                        .unwrap_or_else(|| "(Multiple Items)".to_owned()),
                ),
                None => Out::Text(words.all.clone().unwrap_or_else(|| "(All)".to_owned())),
            };
            [Out::Text(field.name.clone()), value]
        })
        .collect()
}

fn overlap() -> EditError {
    refuse(
        "pivot_overlap",
        "A PivotTable report cannot overlap another PivotTable report.",
    )
}

/// A report worked out and given its cells, not yet on the sheet.
pub(super) struct Job {
    sheet: usize,
    place: Place,
    def: PivotDef,
    cache: Arc<PivotCache>,
    grid: PivotGrid,
    /// Where it stood.
    was: Option<CellRange>,
    /// The report, and the report with its filters.
    body: CellRange,
    whole: CellRange,
}

/// Work `def` out and find its cells, or say why it can't stand there.
fn lay_out(
    host: &XlsxHost,
    sheet: usize,
    mut place: Place,
    def: PivotDef,
    cache: Arc<PivotCache>,
) -> Result<Job, EditError> {
    let grid = work_out(&cache, &def.report).map_err(|m| refuse("pivot_too_big", m))?;
    let was = place
        .index
        .map(|i| host.sheets[sheet].pivot_tables[i].extent());
    let own = |row: u32, col: u32| was.as_ref().is_some_and(|w| holds(w, row, col));
    let (rows, cols) = (grid.cells.len(), grid.cells[0].len());
    let filters = def.report.filters.len();
    let ws = &host.sheets[sheet];
    let filled = |row: u32, col: u32| {
        ws.find_cell_pos(row, col).is_some_and(|i| {
            let c = &ws.cells[i];
            c.formula.is_some() || !matches!(c.value, DumpCellValue::Null)
        })
    };

    // Filters stand over the body, a blank row between. Where there is no room for them the body moves down.
    if filters > 0 {
        let need = filters as u32 + 1;
        let top = place.top.row;
        let taken = top < need
            || (top - need..top)
                .any(|r| (place.top.col..=place.top.col + 1).any(|c| filled(r, c) && !own(r, c)));
        if taken {
            let from = was.as_ref().map_or(top, |w| w.start.row);
            place.top.row = from + need;
        }
    }
    let body = block(place.top.row, place.top.col, rows, cols);
    let mut whole = body.clone();
    if filters > 0 {
        whole.start.row -= filters as u32 + 1;
        whole.end.col = whole.end.col.max(whole.start.col + 1);
    }
    if whole.end.row > MAX_ROW || whole.end.col > MAX_COL {
        return Err(refuse(
            "pivot_no_room",
            "The PivotTable report will not fit on the sheet. Put it nearer the top left, or show less in it.",
        ));
    }
    let others = ws
        .pivot_tables
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != place.index);
    if others.into_iter().any(|(_, p)| meets(&p.extent(), &whole)) {
        return Err(overlap());
    }
    // What the report already stands on in the file is no reason to refuse it there.
    let blocks = |r: &CellRange| {
        let on = |w: &CellRange| CellRange {
            start: CellAddress {
                row: r.start.row.max(w.start.row),
                col: r.start.col.max(w.start.col),
            },
            end: CellAddress {
                row: r.end.row.min(w.end.row),
                col: r.end.col.min(w.end.col),
            },
        };
        meets(r, &whole) && was.as_ref().is_none_or(|w| on(&whole) != on(w))
    };
    let on_table = ws
        .tables
        .iter()
        .filter(|t| !t.removed)
        .any(|t| blocks(&t.range));
    let on_source = cells_of(host, &def.source).is_ok_and(|(s, r)| s == sheet && blocks(&r));
    if on_table || on_source || ws.merges.iter().any(blocks) {
        return Err(refuse(
            "pivot_overlap",
            "There is no room for the PivotTable here: it would cover a table, merged cells or its own data. Put it on a new sheet, or further away.",
        ));
    }
    if !place.replace {
        let over = ws.cells.iter().any(|c| {
            holds(&whole, c.row, c.col)
                && !own(c.row, c.col)
                && (c.formula.is_some() || !matches!(c.value, DumpCellValue::Null))
        });
        if over {
            return Err(refuse(
                "pivot_would_overwrite",
                format!(
                    "There's already data in {}. Do you want to replace it?",
                    quote_sheet(&ws.name)
                ),
            ));
        }
    }

    Ok(Job {
        sheet,
        place,
        def,
        cache,
        grid,
        was,
        body,
        whole,
    })
}

/// Put a report on the sheet.
pub(super) fn put(host: &mut XlsxHost, job: Job) -> Result<(), EditError> {
    let Job {
        sheet,
        place,
        def,
        cache,
        grid,
        was,
        body,
        whole,
    } = job;
    let ws = &host.sheets[sheet];
    let old = place.index.map(|i| ws.pivot_tables[i].clone());
    // Another report of the same refresh may have grown since this one found its place.
    let mut others = ws
        .pivot_tables
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != place.index);
    if others.any(|(_, p)| meets(&p.extent(), &whole)) {
        return Err(overlap());
    }

    // The model paints from what the file will say, so the two cannot differ.
    let xml = definition_xml(
        &place.name,
        0,
        &def,
        &cache,
        &grid,
        &body,
        &place.style,
        &|_| None,
    );
    let names: Vec<String> = cache.fields.iter().map(|f| f.name.clone()).collect();
    let mut table = parse_pivot_table(&xml, &names, &mut |_| {}).map_err(sheet_err)?;
    let words = old
        .as_ref()
        .map_or_else(Words::default, |o| words(&host.workbook, ws, o, &cache));
    let mut lines: Vec<(u32, Vec<Out>)> = filter_rows(&def, &cache, &grid, &words)
        .into_iter()
        .enumerate()
        .map(|(i, r)| (whole.start.row + i as u32, r.to_vec()))
        .collect();
    for (i, row) in worded(&grid, &def, &cache, &words).into_iter().enumerate() {
        lines.push((body.start.row + i as u32, row));
    }
    // The same report over new numbers keeps the formats a person gave its cells.
    let formats: Vec<String> = def
        .report
        .values
        .iter()
        .map(|v| v.num_fmt.clone())
        .collect();
    let had: Option<Vec<String>> = old
        .as_ref()
        .and_then(|o| o.def.as_ref().ok())
        .map(|d| d.report.values.iter().map(|v| v.num_fmt.clone()).collect());
    let same = old.as_ref().is_some_and(|o| {
        o.location == table.location
            && o.row_items == table.row_items
            && o.col_items == table.col_items
            && o.page_fields == table.page_fields
            && had.as_ref() == Some(&formats)
    });

    let mut list = host.sheets[sheet].pivot_tables.clone();
    let first_data_row = body.start.row + grid.first_data_row as u32;
    let label_end = body.start.col + grid.first_data_col as u32;
    table.def = Ok(Arc::new(def));
    table.cache = Some(Arc::clone(&cache));
    table.part = place.part;
    table.cache_part = place.cache_part;
    table.authored = true;
    let at = match place.index {
        Some(i) => {
            list[i] = table;
            i
        }
        None => {
            list.push(table);
            list.len() - 1
        }
    };
    // While it is off the sheet its cells can be written.
    let before = std::mem::take(&mut host.sheets[sheet].pivot_tables);
    host.begin_value_batch();
    let ran = write_cells(
        host,
        sheet,
        &Spot {
            clear: [Some(whole), was],
            keep_formats: same,
            first_data_row,
            label_end,
        },
        &list[at],
        &lines,
    );
    host.end_value_batch();
    host.sheets[sheet].pivot_tables = before;
    ran?;
    host.styles_dirty = true;
    let extent = list[at].extent();
    let (id, name) = (host.sheets[sheet].sheet_id, list[at].name.clone());
    set_list(host, sheet, list);
    if let Some(old) = old.filter(|o| o.name != name) {
        super::pivot_slicers::renamed(host, id, &old.name, Some(&name));
    }
    super::autosize::fit_pivot(host, sheet as u32, &extent)
}

struct Spot {
    clear: [Option<CellRange>; 2],
    keep_formats: bool,
    first_data_row: u32,
    label_end: u32,
}

fn write_cells(
    host: &mut XlsxHost,
    sheet: usize,
    spot: &Spot,
    table: &PivotTable,
    lines: &[(u32, Vec<Out>)],
) -> Result<(), EditError> {
    let at = sheet as u32;
    let left = table.location.start.col;
    let old: Vec<(u32, u32)> = host.sheets[sheet]
        .cells
        .iter()
        .filter(|c| spot.clear.iter().flatten().any(|r| holds(r, c.row, c.col)))
        .map(|c| (c.row, c.col))
        .collect();
    for (row, col) in old {
        if !spot.keep_formats {
            let ws = host.sheet_mut(at).map_err(sheet_err)?;
            set_style_id(ensure_cell(ws, row, col), 0);
        }
        write_value(host, at, row, col, &CellValue::Blank)?;
    }
    let (Ok(def), Some(cache)) = (&table.def, &table.cache) else {
        return Ok(());
    };
    // One style for each number format, in the labels and in the numbers.
    let mut styles: BTreeMap<(String, bool), u32> = BTreeMap::new();
    for (row, cells) in lines {
        for (i, out) in cells.iter().enumerate() {
            let col = left + i as u32;
            let (value, format, label) = match out {
                Out::Empty => continue,
                Out::Text(t) => (CellValue::Text(t.clone()), None, false),
                Out::Item(f, v) => {
                    let field = &cache.fields[*f];
                    match v {
                        PivotValue::Number(n) | PivotValue::Date(n) => (
                            CellValue::Number(*n),
                            Some(field.num_fmt.clone()),
                            col < spot.label_end && *row >= spot.first_data_row,
                        ),
                        PivotValue::Bool(b) => (CellValue::Bool(*b), None, false),
                        PivotValue::Error(e) => (CellValue::Error(e.to_string()), None, false),
                        other => (
                            CellValue::Text(shown(&host.workbook, field, other)),
                            None,
                            false,
                        ),
                    }
                }
                Out::ItemThen(f, v, more) => {
                    let name = shown(&host.workbook, &cache.fields[*f], v);
                    (CellValue::Text(format!("{name}{more}")), None, false)
                }
                Out::Number(n, v) => {
                    let format = def.report.values[*v].num_fmt.clone();
                    (CellValue::Number(*n), Some(format), false)
                }
                Out::Error(e) => (CellValue::Error((*e).to_owned()), None, false),
            };
            let format = format.filter(|f| f != "General" || label);
            if let Some(format) = format.filter(|_| !spot.keep_formats) {
                let id = match styles.get(&(format.clone(), label)) {
                    Some(id) => *id,
                    None => {
                        let patch = StylePatch {
                            num_fmt: Some(format.clone()),
                            alignment: label
                                .then(|| json!({ "horizontal": "left" }).as_object().cloned())
                                .flatten(),
                            ..StylePatch::default()
                        };
                        let id = apply_style_patch(
                            &mut host.workbook.styles,
                            &mut host.style_cache,
                            None,
                            &patch,
                        );
                        styles.insert((format, label), id);
                        id
                    }
                };
                let ws = host.sheet_mut(at).map_err(sheet_err)?;
                set_style_id(ensure_cell(ws, *row, col), id);
            }
            write_value(host, at, *row, col, &value)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// What a command says
// ---------------------------------------------------------------------------------------------------------------------

fn field_of(cache: &PivotCache, v: &Value) -> Result<usize, EditError> {
    let found = match v {
        Value::Number(n) => n
            .as_u64()
            .map(|n| n as usize)
            .filter(|n| *n < cache.fields.len()),
        Value::String(s) => cache
            .fields
            .iter()
            .position(|f| f.name.to_lowercase() == s.to_lowercase()),
        _ => None,
    };
    found.ok_or_else(|| bad(format!("The PivotTable has no field {v}.")))
}

/// An item by its code (`s:East`) or as it is shown.
fn item_of(book: &WorkbookSlice, field: &CacheField, v: &Value) -> Result<PivotValue, EditError> {
    let missing = || bad(format!("The field {} has no item {v}.", field.name));
    let text = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => format!("n:{n}"),
        Value::Bool(b) => format!("b:{}", u8::from(*b)),
        Value::Null => "m:".to_owned(),
        _ => return Err(missing()),
    };
    let by_code = field.items.iter().find(|i| i.code() == text);
    let by_text = || {
        field
            .items
            .iter()
            .find(|i| shown(book, field, i).to_lowercase() == text.to_lowercase())
    };
    by_code.or_else(by_text).cloned().ok_or_else(missing)
}

fn value_name(cache: &PivotCache, values: &[ValueField], field: usize, agg: Agg) -> String {
    let base = format!("{} of {}", agg.word(), cache.fields[field].name);
    let mut name = base.clone();
    let mut n = 2;
    while taken(cache, values, &name) {
        name = format!("{base}{n}");
        n += 1;
    }
    name
}

fn taken(cache: &PivotCache, values: &[ValueField], name: &str) -> bool {
    let name = name.to_lowercase();
    values.iter().any(|v| v.name.to_lowercase() == name)
        || cache.fields.iter().any(|f| f.name.to_lowercase() == name)
}

/// The base field and item `v` asks for (`base`, `baseItem`), else the ones `old` has, else the innermost field of the
/// rows (or the columns) and the item before.
fn base_of(
    book: &WorkbookSlice,
    cache: &PivotCache,
    report: &PivotReport,
    show: ShowAs,
    old: Option<&ValueField>,
    v: &Value,
) -> Result<Option<ShowBase>, EditError> {
    if !show.has_base() {
        return Ok(None);
    }
    let old = old.and_then(|o| o.base.clone());
    let field = match v.get("base").filter(|b| !b.is_null()) {
        Some(b) => field_of(cache, b)?,
        None => (old.as_ref().map(|o| o.field))
            .or_else(|| report.rows.last().or(report.cols.last()).copied())
            .ok_or_else(|| {
                bad("Put a field in Rows or Columns first: the values are compared along it.")
            })?,
    };
    if cache.is_calc(field) {
        return Err(bad("The base field can't be a calculated field."));
    }
    let item = match v.get("baseItem").filter(|_| show.has_item()) {
        Some(Value::String(s)) if s == "previous" => BaseItem::Previous,
        Some(Value::String(s)) if s == "next" => BaseItem::Next,
        Some(i) if !i.is_null() => BaseItem::Item(item_of(book, &cache.fields[field], i)?),
        _ => old
            .filter(|o| o.field == field && show.has_item())
            .map_or(BaseItem::Previous, |o| o.item),
    };
    Ok(Some(ShowBase { field, item }))
}

/// Change `report` as the command's arguments say; what they leave out stays.
fn apply_args(
    book: &WorkbookSlice,
    cache: &PivotCache,
    report: &mut PivotReport,
    args: &Value,
) -> Result<(), EditError> {
    let list = |key: &str| -> Result<Option<Vec<usize>>, EditError> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(all)) => {
                let mut out: Vec<usize> = Vec::new();
                for v in all {
                    let f = field_of(cache, v)?;
                    if cache.is_calc(f) {
                        return Err(bad(format!(
                            "{} is a calculated field, which can only go in Values.",
                            cache.fields[f].name
                        )));
                    }
                    if !out.contains(&f) {
                        out.push(f);
                    }
                }
                Ok(Some(out))
            }
            Some(_) => Err(bad(format!("`{key}` must be an array of fields."))),
        }
    };
    let given = [list("rows")?, list("columns")?, list("filters")?];
    // A field is on one axis: naming it for one takes it off the others.
    for (i, fields) in given.iter().enumerate() {
        let Some(fields) = fields else { continue };
        let mut axes = [&mut report.rows, &mut report.cols, &mut report.filters];
        for (j, axis) in axes.iter_mut().enumerate() {
            if j == i {
                (**axis).clone_from(fields);
            } else {
                axis.retain(|f| !fields.contains(f));
            }
        }
    }
    if let Some(v) = args.get("values").filter(|v| !v.is_null()) {
        let all = v
            .as_array()
            .ok_or_else(|| bad("`values` must be an array."))?;
        let was = std::mem::take(&mut report.values);
        for v in all {
            let field = field_of(cache, v.get("field").unwrap_or(v))?;
            let source = cache.data(field);
            let agg = match v.get("function").and_then(Value::as_str) {
                // Its formula is worked out from sums, so there is nothing else to choose.
                _ if cache.is_calc(field) => Agg::Sum,
                Some(name) => {
                    Agg::parse(name).ok_or_else(|| bad(format!("There is no function {name}.")))?
                }
                None if source.is_numeric() => Agg::Sum,
                None => Agg::Count,
            };
            let given = v.get("name").and_then(Value::as_str);
            let same = |w: &&ValueField| w.field == field && w.agg == agg;
            // The same field can be there twice (the number and its share): its name says which one is meant.
            let old = (was
                .iter()
                .find(|w| same(w) && Some(w.name.as_str()) == given))
            .or_else(|| was.iter().find(same));
            let show = match v.get("showAs").and_then(Value::as_str) {
                Some(name) => ShowAs::parse(name)
                    .ok_or_else(|| bad(format!("Values can't be shown as {name}.")))?,
                None => old.map_or(ShowAs::Normal, |o| o.show),
            };
            let name = match v
                .get("name")
                .and_then(Value::as_str)
                .filter(|n| !n.trim().is_empty())
            {
                Some(n) if taken(cache, &report.values, n) => {
                    return Err(refuse(
                        "pivot_name_taken",
                        "PivotTable field name already exists.",
                    ));
                }
                Some(n) => n.to_owned(),
                None => old
                    .map(|o| o.name.clone())
                    .filter(|n| !taken(cache, &report.values, n))
                    .unwrap_or_else(|| value_name(cache, &report.values, field, agg)),
            };
            let num_fmt = match v.get("numberFormat").and_then(Value::as_str) {
                Some(f) => {
                    crate::numfmt::choices::validate(f).map_err(bad)?;
                    f.to_owned()
                }
                // A share is a percentage, and a number that was a share takes its column's format back.
                None if show.is_share() && !old.is_some_and(|o| o.show.is_share()) => {
                    "0.00%".to_owned()
                }
                None => match (old.filter(|o| o.show.is_share() == show.is_share()), agg) {
                    (Some(o), _) => o.num_fmt.clone(),
                    // A total of money is money; a count is not.
                    (None, Agg::Count | Agg::CountNums) => "General".to_owned(),
                    _ => source.num_fmt.clone(),
                },
            };
            let base = base_of(book, cache, report, show, old, v)?;
            report.values.push(ValueField {
                field,
                agg,
                show,
                base,
                name,
                num_fmt,
            });
        }
    }
    let object = |key: &str| -> Result<Vec<(usize, Value)>, EditError> {
        match args.get(key) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Object(m)) => m
                .iter()
                .map(|(name, v)| Ok((field_of(cache, &json!(name))?, v.clone())))
                .collect(),
            Some(_) => Err(bad(format!("`{key}` must be an object by field name."))),
        }
    };
    for (f, v) in object("hide")? {
        let field = &cache.fields[f];
        let items = v
            .as_array()
            .ok_or_else(|| bad("`hide` holds an array of items for each field."))?;
        let hidden: Vec<PivotValue> = items
            .iter()
            .map(|i| item_of(book, field, i))
            .collect::<Result<_, _>>()?;
        if !field.items.is_empty() && field.items.iter().all(|i| hidden.iter().any(|h| h.same(i))) {
            return Err(refuse(
                "pivot_nothing_shown",
                "At least one item has to stay checked.",
            ));
        }
        if hidden.is_empty() {
            report.hidden.remove(&f);
        } else {
            report.hidden.insert(f, hidden);
        }
    }
    for (f, v) in object("sort")? {
        let order = match v.as_str() {
            Some("ascending") => ItemOrder::Ascending,
            Some("descending") => ItemOrder::Descending,
            _ => return Err(bad("`sort` is ascending or descending for each field.")),
        };
        report.order.insert(f, order);
    }
    if let Some(c) = args.get("collapse").filter(|v| !v.is_null()) {
        let f = field_of(cache, c.get("field").unwrap_or(&Value::Null))?;
        let field = &cache.fields[f];
        let shut = c.get("collapsed").and_then(Value::as_bool).unwrap_or(true);
        let all = report.collapsed.entry(f).or_default();
        match c.get("item") {
            Some(i) => {
                let item = item_of(book, field, i)?;
                all.retain(|v| !v.same(&item));
                if shut {
                    all.push(item);
                }
            }
            None if shut => all.clone_from(&field.items),
            None => all.clear(),
        }
        if all.is_empty() {
            report.collapsed.remove(&f);
        }
    }
    if let Some(l) = args.get("layout").and_then(Value::as_str) {
        report.layout = match l {
            "compact" => PivotLayout::Compact,
            "outline" => PivotLayout::Outline,
            "tabular" => PivotLayout::Tabular,
            _ => return Err(bad("`layout` is compact, outline or tabular.")),
        };
    }
    report.subtotals = opt_bool(args, "subtotals", report.subtotals)?;
    report.grand_row = opt_bool(args, "grandTotalRow", report.grand_row)?;
    report.grand_col = opt_bool(args, "grandTotalColumn", report.grand_col)?;
    // A field off every axis takes its filter and its folds with it, unless a slicer still filters by it.
    let on: Vec<usize> = (0..cache.fields.len())
        .filter(|f| report.lists(*f))
        .collect();
    report.hidden.retain(|f, _| on.contains(f));
    report.collapsed.retain(|f, _| report.rows.contains(f));
    report.order.retain(|f, _| on.contains(f));
    Ok(())
}

fn style_args(style: &mut PivotStyleInfo, args: &Value) -> Result<(), EditError> {
    if let Some(name) = args.get("style") {
        style.name = match name {
            Value::Null => None,
            Value::String(s) if crate::pivot_style::look_for_style(s).is_some() => Some(s.clone()),
            _ => {
                return Err(bad(
                    "`style` must be the name of a PivotTable style, like PivotStyleLight16.",
                ))
            }
        };
    }
    for (key, slot) in [
        ("rowHeaders", &mut style.show_row_headers),
        ("columnHeaders", &mut style.show_col_headers),
        ("bandedRows", &mut style.show_row_stripes),
        ("bandedColumns", &mut style.show_col_stripes),
    ] {
        *slot = opt_bool(args, key, *slot)?;
    }
    Ok(())
}

fn sheet_arg(host: &XlsxHost, args: &Value) -> Result<usize, EditError> {
    let sheet = req_u32(args, "sheet")? as usize;
    if sheet >= host.sheets.len() {
        return Err(bad("`sheet` must be the index of a sheet that exists."));
    }
    Ok(sheet)
}

/// The PivotTable a command means: `pivot` by name, else the one at `row`, `col`.
fn find(host: &XlsxHost, args: &Value) -> Result<(usize, usize), EditError> {
    let sheet = sheet_arg(host, args)?;
    let ws = &host.sheets[sheet];
    let missing = || refuse("pivot_not_found", "Select a cell in a PivotTable first.");
    if let Some(name) = opt_str(args, "pivot")? {
        let at = ws
            .pivot_tables
            .iter()
            .position(|p| p.name.to_lowercase() == name.to_lowercase());
        return at.map(|i| (sheet, i)).ok_or_else(missing);
    }
    let (row, col) = (req_u32(args, "row")?, req_u32(args, "col")?);
    let hit = pivot_covering(ws, row, col).ok_or_else(missing)?;
    let at = ws
        .pivot_tables
        .iter()
        .position(|p| p.name == hit.name && p.location == hit.location);
    at.map(|i| (sheet, i)).ok_or_else(missing)
}

pub(super) fn def_of(table: &PivotTable) -> Result<&Arc<PivotDef>, EditError> {
    table.def.as_ref().map_err(|why| {
        refuse(
            "pivot_unsupported",
            format!("{} can't be changed or refreshed here, because {why}. It is shown and saved as it is.", table.name),
        )
    })
}

/// A chart made from a PivotTable names it, and Excel repairs a file whose chart names one that isn't there.
fn refuse_charted(host: &XlsxHost, table: &PivotTable, act: &str) -> Result<(), EditError> {
    let named = format!("!{}</", crate::write::xml_out::escape_text(&table.name));
    let charted = host.sheets.iter().flat_map(|s| &s.drawings).any(|d| {
        matches!(d, DrawingObject::Chart { chart_xml, .. }
            if chart_xml.contains("pivotSource") && chart_xml.contains(&named))
    });
    if charted {
        return Err(refuse(
            "pivot_unsupported",
            format!(
                "{} has a PivotChart, so it can't be {act} here yet.",
                table.name
            ),
        ));
    }
    Ok(())
}

/// `Data!A1:D20`, a table's name or a defined name.
fn parse_source(host: &XlsxHost, home: usize, text: &str) -> Result<PivotSource, EditError> {
    let text = text.trim().trim_start_matches('=');
    let wrong = || refuse("pivot_source", "Data source reference is not valid.");
    if text.is_empty() {
        return Err(wrong());
    }
    let names: Vec<String> = host.sheets.iter().map(|s| s.name.clone()).collect();
    let full = if text.contains('!') {
        text.to_owned()
    } else {
        format!("{}!{text}", quote_sheet(&names[home]))
    };
    let named = PivotSource::Name(text.to_owned());
    if !text.contains('!') && cells_of(host, &named).is_ok() {
        return Ok(named);
    }
    let hit = target_of_formula(&names, &full).ok_or_else(wrong)?;
    // The whole of a table is the table: the PivotTable then follows it as it grows.
    let sheet = &host.sheets[hit.sheet as usize];
    if let Some(t) = sheet
        .tables
        .iter()
        .find(|t| !t.removed && t.header_row && t.range == hit.range)
    {
        return Ok(PivotSource::Name(t.display_name.clone()));
    }
    Ok(PivotSource::Range {
        sheet: sheet.name.clone(),
        range: hit.range,
    })
}

/// The data around a cell, for the dialog: its table, or the block it stands in.
fn suggested(host: &XlsxHost, sheet: usize, args: &Value) -> Result<PivotSource, EditError> {
    let ws = &host.sheets[sheet];
    let (row, col) = (req_u32(args, "row")?, req_u32(args, "col")?);
    if let Some(t) = ws
        .tables
        .iter()
        .find(|t| !t.removed && t.contains(row, col))
    {
        return Ok(PivotSource::Name(t.display_name.clone()));
    }
    let range = determine_region(&host.workbook, ws, row, col, opt_str(args, "range")?)
        .ok_or_else(|| refuse("pivot_source", "Select the data for the PivotTable first."))?;
    Ok(PivotSource::Range {
        sheet: ws.name.clone(),
        range,
    })
}

fn free_name(host: &XlsxHost) -> String {
    let mut n = 1;
    loop {
        let name = format!("PivotTable{n}");
        let mut all = host.sheets.iter().flat_map(|s| &s.pivot_tables);
        if !all.any(|p| p.name.eq_ignore_ascii_case(&name)) {
            return name;
        }
        n += 1;
    }
}

fn create(host: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let home = sheet_arg(host, args)?;
    let source = match opt_str(args, "source")? {
        Some(text) => parse_source(host, home, text)?,
        None => suggested(host, home, args)?,
    };
    let cache = read_source(host, &source)?;
    let date1904 = host.workbook.date1904;
    let (groups, asked) = group_args(&cache, &[], args)?;
    let cache = with_made(Arc::new(cache), &groups, &[], date1904);
    let calcs = calc_args(&cache, &[], args)?;
    let cache = with_made(cache, &groups, &calcs.all, date1904);
    let mut report = PivotReport::default();
    apply_args(&host.workbook, &cache, &mut report, args)?;
    place_groups(&cache, &asked, &mut report);
    place_calcs(&cache, &calcs.added, &mut report, args);
    let mut style = PivotStyleInfo {
        name: Some(STYLE.to_owned()),
        show_row_headers: true,
        show_col_headers: true,
        show_row_stripes: false,
        show_col_stripes: false,
        show_last_column: true,
    };
    style_args(&mut style, args)?;
    let name = match opt_str(args, "name")? {
        Some(n)
            if host
                .sheets
                .iter()
                .flat_map(|s| &s.pivot_tables)
                .any(|p| p.name.eq_ignore_ascii_case(n)) =>
        {
            return Err(refuse(
                "pivot_name_taken",
                "A PivotTable report with that name already exists.",
            ));
        }
        Some(n) if !n.trim().is_empty() => n.to_owned(),
        _ => free_name(host),
    };
    let names: Vec<String> = host.sheets.iter().map(|s| s.name.clone()).collect();
    let (sheet, top) = match opt_str(args, "to")? {
        None | Some("new") => {
            let at = super::structure::add_sheet(host, None, Some(home as u32))?;
            (at as usize, CellAddress { row: 2, col: 0 })
        }
        Some(text) => {
            let text = text.trim().trim_start_matches('=');
            let full = if text.contains('!') {
                text.to_owned()
            } else {
                format!("{}!{text}", quote_sheet(&names[home]))
            };
            let hit = target_of_formula(&names, &full)
                .ok_or_else(|| bad("The place for the PivotTable is not a valid cell."))?;
            super::protection::refuse_locked_cell(
                host,
                hit.sheet,
                hit.range.start.row,
                hit.range.start.col,
            )?;
            (hit.sheet as usize, hit.range.start)
        }
    };
    let def = PivotDef {
        source,
        fields: cache.fields.iter().map(|f| f.name.clone()).collect(),
        groups: cache.date_groups(),
        calcs: calcs.all,
        report,
        row_words: None,
        col_words: None,
        grand_words: None,
        kept: Vec::new(),
        kept_ns: String::new(),
    };
    let place = Place {
        index: None,
        name,
        top,
        style,
        part: None,
        cache_part: None,
        replace: opt_bool(args, "replace", false)?,
    };
    let job = lay_out(host, sheet, place, def, cache)?;
    put(host, job)?;
    host.workbook.active_sheet = sheet as u32;
    let made = host.sheets[sheet]
        .pivot_tables
        .last()
        .map(|p| p.location.start);
    if let Some(at) = made {
        host.sheets[sheet].view.selection = Some(SheetSelection {
            active: at,
            anchor: at,
            ranges: vec![CellRange { start: at, end: at }],
        });
    }
    Ok(sheet as u32)
}

/// Show Details, a double-click on a number in Excel: the rows of the data behind it, as a table on a new sheet.
fn details(host: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let sheet = sheet_arg(host, args)?;
    let num = |key: &str| args[key].as_u64().and_then(|n| u32::try_from(n).ok());
    let place = num("row").zip(num("col"));
    let (row, col) = place.ok_or_else(|| bad("`row` and `col` must name a cell."))?;
    let ws = &host.sheets[sheet];
    let not_here = || {
        refuse(
            "pivot_not_found",
            "Select a number in a PivotTable to see the rows behind it.",
        )
    };
    let p = pivot_covering(ws, row, col).ok_or_else(not_here)?;
    let (cache, def) = cache_of(host, p)?;
    let role = p.role(row, col).ok_or_else(not_here)?;
    let at = role.data_row.zip(role.data_col).ok_or_else(not_here)?;
    if def.report.values.is_empty() {
        return Err(not_here());
    }
    let grid = work_out(&cache, &def.report).map_err(|e| refuse("pivot_too_big", e))?;
    let rows = rows_behind(&cache, &def.report, &grid, at.0 as usize, at.1 as usize)
        .ok_or_else(not_here)?;
    if rows.is_empty() {
        return Err(refuse(
            "pivot_no_rows",
            "There are no rows behind this cell.",
        ));
    }
    let made = super::structure::add_sheet(host, None, Some(sheet as u32))?;
    let columns = cache.columns();
    host.begin_value_batch();
    let ran = (0..columns).try_for_each(|f| {
        let field = cache.data(f);
        let (sheet, col) = (made, f as u32);
        write_value(host, sheet, 0, col, &CellValue::Text(field.name.clone()))?;
        let style = (field.num_fmt != "General").then(|| {
            let patch = StylePatch {
                num_fmt: Some(field.num_fmt.clone()),
                ..StylePatch::default()
            };
            apply_style_patch(
                &mut host.workbook.styles,
                &mut host.style_cache,
                None,
                &patch,
            )
        });
        for (i, r) in rows.iter().enumerate() {
            let row = i as u32 + 1;
            let value = match &field.items[field.at[*r] as usize] {
                PivotValue::Blank => continue,
                PivotValue::Text(t) => CellValue::Text(t.to_string()),
                PivotValue::Bool(b) => CellValue::Bool(*b),
                PivotValue::Error(e) => CellValue::Error(e.to_string()),
                PivotValue::Number(n) | PivotValue::Date(n) => {
                    if let Some(id) = style {
                        let ws = host.sheet_mut(sheet).map_err(sheet_err)?;
                        set_style_id(ensure_cell(ws, row, col), id);
                    }
                    CellValue::Number(*n)
                }
            };
            write_value(host, sheet, row, col, &value)?;
        }
        Ok(())
    });
    host.end_value_batch();
    ran?;
    host.styles_dirty = true;
    let whole = CellRange {
        start: CellAddress { row: 0, col: 0 },
        end: CellAddress {
            row: rows.len() as u32,
            col: columns as u32 - 1,
        },
    };
    super::tables::create_table(
        host,
        made,
        &format_range(&whole),
        Some(true),
        "TableStyleMedium2",
    )?;
    super::autosize::fit_pivot(host, made, &whole)?;
    host.workbook.active_sheet = made;
    Ok(made)
}

/// Every PivotTable that shares the cache of the one at (`sheet`, `index`), itself first.
pub(super) fn sharing(host: &XlsxHost, sheet: usize, index: usize) -> Vec<(usize, usize)> {
    let mut out = vec![(sheet, index)];
    let Some(cache) = host.sheets[sheet].pivot_tables[index].cache_part.clone() else {
        return out;
    };
    for (s, ws) in host.sheets.iter().enumerate() {
        for (i, p) in ws.pivot_tables.iter().enumerate() {
            if (s, i) != (sheet, index) && p.cache_part.as_ref() == Some(&cache) {
                out.push((s, i));
            }
        }
    }
    out
}

fn again(host: &XlsxHost, sheet: usize, index: usize, replace: bool) -> Place {
    let p = &host.sheets[sheet].pivot_tables[index];
    Place {
        index: Some(index),
        name: p.name.clone(),
        top: p.location.start,
        style: p.style.clone(),
        part: p.part.clone(),
        cache_part: p.cache_part.clone(),
        replace,
    }
}

/// The data `source` has now. What [`op_scope`] read is used once more by the command it was read for.
pub(super) fn read_now(
    host: &XlsxHost,
    source: &PivotSource,
) -> Result<Arc<PivotCache>, EditError> {
    let text = source.text();
    let mut held = host.pivot_log.held.lock().expect("pivot data");
    if let Some((_, cache)) = held.iter().find(|(t, _)| *t == text) {
        return Ok(Arc::clone(cache));
    }
    let cache = Arc::new(read_source(host, source)?);
    held.push((text, Arc::clone(&cache)));
    Ok(cache)
}

pub(super) type Change<'a> =
    &'a dyn Fn(&WorkbookSlice, &PivotCache, &mut PivotReport, &mut Place) -> Result<(), EditError>;

/// The PivotTables of `group` (which share a cache) worked out again, `change` applied to those in `changed`. `source` is
/// other data for them; `fresh` reads the data they have again.
pub(super) fn rework(
    host: &XlsxHost,
    group: &[(usize, usize)],
    changed: &[(usize, usize)],
    replace: bool,
    source: Option<&PivotSource>,
    fresh: bool,
    change: Change<'_>,
) -> Result<Vec<Job>, EditError> {
    rework_grouped(
        host,
        group,
        changed,
        replace,
        source,
        fresh,
        &Value::Null,
        change,
    )
}

/// [`rework`] with the groups and the calculated fields `args` asks for.
#[allow(clippy::too_many_arguments)]
fn rework_grouped(
    host: &XlsxHost,
    group: &[(usize, usize)],
    changed: &[(usize, usize)],
    replace: bool,
    source: Option<&PivotSource>,
    fresh: bool,
    args: &Value,
    change: Change<'_>,
) -> Result<Vec<Job>, EditError> {
    let first = group[0];
    let first_def = def_of(&host.sheets[first.0].pivot_tables[first.1])?;
    let (had, had_calcs) = (&first_def.groups, &first_def.calcs);
    let source = match source {
        Some(s) => s.clone(),
        None => def_of(&host.sheets[first.0].pivot_tables[first.1])?
            .source
            .clone(),
    };
    for (s, i) in group {
        def_of(&host.sheets[*s].pivot_tables[*i])?;
    }
    // A change of fields works on the data as it was last read, as in Excel; Refresh reads it again.
    let read = host.sheets[first.0].pivot_tables[first.1].cache.clone();
    let cache = match read.filter(|_| !fresh) {
        Some(cache) => cache,
        None => read_now(host, &source)?,
    };
    let (groups, asked) = group_args(&cache, had, args)?;
    let date1904 = host.workbook.date1904;
    let cache = with_made(cache, &groups, had_calcs, date1904);
    let calcs = calc_args(&cache, had_calcs, args)?;
    let cache = with_made(cache, &groups, &calcs.all, date1904);
    // Dates that stand as they are, or by other units, have other items: what was hidden or folded is not there now.
    let other: Vec<&str> = had
        .iter()
        .chain(&groups)
        .filter(|g| !(had.contains(g) && groups.contains(g)))
        .map(|g| g.base.as_str())
        .collect();
    // A slicer of years filters by a field that goes with its group.
    let names = |all: &[DateGroup]| -> Vec<String> {
        let larger = all.iter().flat_map(|g| g.units.iter().skip(1));
        larger.map(|(_, n)| n.clone()).collect()
    };
    let left = names(&groups);
    for gone in names(had).iter().filter(|n| !left.contains(n)) {
        let mut by = group
            .iter()
            .filter_map(|at| super::pivot_slicers::by_field(host, *at, gone));
        if let Some(slicer) = by.next() {
            return Err(refuse(
                "pivot_unsupported",
                format!(
                    "A slicer filters by {gone}. Delete the slicer {} first.",
                    slicer.name
                ),
            ));
        }
    }
    let mut jobs = Vec::with_capacity(group.len());
    for (s, i) in group {
        let mut def = (**def_of(&host.sheets[*s].pivot_tables[*i])?).clone();
        for (old, new) in &calcs.renamed {
            for name in def.fields.iter_mut().filter(|n| *n == old) {
                name.clone_from(new);
            }
        }
        let mut def = follow(&def, &cache);
        def.source = source.clone();
        for (f, _) in (cache.fields.iter().enumerate()).filter(|(_, c)| other.contains(&&*c.name)) {
            def.report.hidden.remove(&f);
            def.report.collapsed.remove(&f);
            def.report.order.remove(&f);
        }
        let mut place = again(host, *s, *i, replace);
        if changed.contains(&(*s, *i)) {
            change(&host.workbook, &cache, &mut def.report, &mut place)?;
            place_groups(&cache, &asked, &mut def.report);
            place_calcs(&cache, &calcs.added, &mut def.report, args);
        }
        jobs.push(lay_out(host, *s, place, def, Arc::clone(&cache))?);
    }
    Ok(jobs)
}

fn set_jobs(host: &XlsxHost, args: &Value) -> Result<Vec<Job>, EditError> {
    let (sheet, index) = find(host, args)?;
    let source = opt_str(args, "source")?
        .map(|t| parse_source(host, sheet, t))
        .transpose()?;
    let new_name = opt_str(args, "name")?;
    if let Some(n) = new_name {
        let mut others = host.sheets.iter().enumerate().flat_map(|(s, ws)| {
            ws.pivot_tables
                .iter()
                .enumerate()
                .map(move |(i, p)| ((s, i), &p.name))
        });
        if others.any(|(at, name)| at != (sheet, index) && name.eq_ignore_ascii_case(n))
            || n.trim().is_empty()
        {
            return Err(refuse(
                "pivot_name_taken",
                "A PivotTable report with that name already exists.",
            ));
        }
        let table = &host.sheets[sheet].pivot_tables[index];
        if table.name != *n {
            refuse_charted(host, table, "renamed")?;
        }
    }
    let mut group = sharing(host, sheet, index);
    // Other data for one of several: it gets a cache of its own.
    let apart = source.is_some() && group.len() > 1;
    if apart {
        group.truncate(1);
    }
    if apart && super::pivot_slicers::shared(host, sheet, index) {
        return Err(refuse(
            "pivot_unsupported",
            format!("{} shares a slicer with another PivotTable, so its data can't be changed here yet. Delete the slicer first.", host.sheets[sheet].pivot_tables[index].name),
        ));
    }
    let replace = opt_bool(args, "replace", false)?;
    let fresh = source.is_some();
    rework_grouped(
        host,
        &group,
        &group[..1],
        replace,
        source.as_ref(),
        fresh,
        args,
        &|book, cache, report, place| {
            apply_args(book, cache, report, args)?;
            if let Some(n) = new_name {
                place.name = n.to_owned();
            }
            if apart {
                place.cache_part = None;
            }
            style_args(&mut place.style, args)
        },
    )
}

fn refresh_jobs(host: &XlsxHost, args: &Value) -> Result<Vec<Job>, EditError> {
    let replace = opt_bool(args, "replace", false)?;
    if !opt_bool(args, "all", false)? {
        let (sheet, index) = find(host, args)?;
        let group = sharing(host, sheet, index);
        return rework(host, &group, &[], replace, None, true, &|_, _, _, _| Ok(()));
    }
    // All of them: the ones the engine doesn't do stay as they are.
    let mut jobs = Vec::new();
    let mut seen: Vec<(usize, usize)> = Vec::new();
    let mut why = refuse(
        "pivot_not_found",
        "There is no PivotTable in this workbook.",
    );
    for (s, ws) in host.sheets.iter().enumerate() {
        for i in 0..ws.pivot_tables.len() {
            if seen.contains(&(s, i)) {
                continue;
            }
            let group = sharing(host, s, i);
            seen.extend(&group);
            let mut blocked = group
                .iter()
                .filter_map(|(s, i)| def_of(&host.sheets[*s].pivot_tables[*i]).err());
            match blocked.next() {
                Some(e) => why = e,
                None => jobs.extend(rework(
                    host,
                    &group,
                    &[],
                    replace,
                    None,
                    true,
                    &|_, _, _, _| Ok(()),
                )?),
            }
        }
    }
    if jobs.is_empty() {
        return Err(why);
    }
    Ok(jobs)
}

/// Work a change out and put it on the sheets.
fn run_jobs(
    host: &mut XlsxHost,
    args: &Value,
    jobs: fn(&XlsxHost, &Value) -> Result<Vec<Job>, EditError>,
) -> Result<u32, EditError> {
    let jobs = jobs(host, args);
    put_all(host, jobs)?;
    Ok(sheet_arg(host, args)? as u32)
}

pub(super) fn put_all(
    host: &mut XlsxHost,
    jobs: Result<Vec<Job>, EditError>,
) -> Result<(), EditError> {
    host.pivot_log.held.lock().expect("pivot data").clear();
    jobs?.into_iter().try_for_each(|job| put(host, job))
}

fn set(host: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    run_jobs(host, args, set_jobs)
}

fn refresh(host: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    run_jobs(host, args, refresh_jobs)
}

/// What an undo step of the command `id` holds: the cells the report has and will have, the column widths and the
/// lists of PivotTables, not the workbook. A copy of a 100,000 row source took 0.3 s on every change of a field.
pub fn op_scope(
    host: &XlsxHost,
    id: &str,
    args: &Value,
) -> Result<(ChangeKind, Vec<EditScope>), EditError> {
    if id == "removePivotTable" {
        let (sheet, index) = find(host, args)?;
        let area = host.sheets[sheet].pivot_tables[index].extent();
        return Ok(scopes_of(vec![(sheet, area)]));
    }
    jobs_scope(host, &|| {
        if id == "setPivotTable" {
            set_jobs(host, args)
        } else {
            refresh_jobs(host, args)
        }
    })
}

/// [`op_scope`] of a command that puts the PivotTables `jobs` works out on the sheets.
pub(super) fn jobs_scope(
    host: &XlsxHost,
    jobs: &dyn Fn() -> Result<Vec<Job>, EditError>,
) -> Result<(ChangeKind, Vec<EditScope>), EditError> {
    host.pivot_log.held.lock().expect("pivot data").clear();
    let mut areas = Vec::new();
    for job in jobs()? {
        areas.extend(job.was.map(|w| (job.sheet, w)));
        areas.push((job.sheet, job.whole));
    }
    Ok(scopes_of(areas))
}

fn scopes_of(areas: Vec<(usize, CellRange)>) -> (ChangeKind, Vec<EditScope>) {
    // The slicers name the PivotTables they filter.
    let mut scopes = vec![EditScope::Parts {
        sheet: 0,
        parts: vec![super::host::SLICERS_PART.to_owned()],
    }];
    for (sheet, area) in areas {
        scopes.push(EditScope::Cells {
            sheet: sheet as u32,
            ranges: tiles(&area),
        });
        scopes.push(EditScope::Parts {
            sheet: sheet as u32,
            parts: vec![super::autosize::SIZES_PART.to_owned()],
        });
    }
    (ChangeKind::Cells, scopes)
}

/// A range in pieces small enough for a snapshot to list the empty cells of each, so undo can empty them again.
fn tiles(area: &CellRange) -> Vec<String> {
    const ROWS: u32 = 64;
    const COLS: u32 = 64;
    let mut out = Vec::new();
    for row in (area.start.row..=area.end.row).step_by(ROWS as usize) {
        for col in (area.start.col..=area.end.col).step_by(COLS as usize) {
            out.push(format_range(&CellRange {
                start: CellAddress { row, col },
                end: CellAddress {
                    row: area.end.row.min(row + ROWS - 1),
                    col: area.end.col.min(col + COLS - 1),
                },
            }));
        }
    }
    out
}

fn remove(host: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let (sheet, index) = find(host, args)?;
    refuse_charted(host, &host.sheets[sheet].pivot_tables[index], "removed")?;
    let mut list = host.sheets[sheet].pivot_tables.clone();
    let gone = list.remove(index);
    let whole = gone.extent();
    let cells: Vec<(u32, u32)> = host.sheets[sheet]
        .cells
        .iter()
        .filter(|c| holds(&whole, c.row, c.col))
        .map(|c| (c.row, c.col))
        .collect();
    set_list(host, sheet, list);
    super::pivot_slicers::renamed(host, host.sheets[sheet].sheet_id, &gone.name, None);
    host.begin_value_batch();
    let ran = cells.into_iter().try_for_each(|(row, col)| {
        let ws = host.sheet_mut(sheet as u32).map_err(sheet_err)?;
        set_style_id(ensure_cell(ws, row, col), 0);
        write_value(host, sheet as u32, row, col, &CellValue::Blank)
    });
    host.end_value_batch();
    ran?;
    Ok(sheet as u32)
}

/// A sheet was renamed, or rows and columns moved: the ranges the PivotTables take their data from follow.
/// `rewrite` takes a formula and the sheet it is on.
pub(crate) fn rewrite_sources(host: &mut XlsxHost, rewrite: &dyn Fn(&str, &str) -> String) {
    let was: Vec<String> = host.sheets.iter().map(|s| s.name.clone()).collect();
    for (sheet, was) in was.iter().enumerate() {
        let mut list = host.sheets[sheet].pivot_tables.clone();
        let mut changed = false;
        for p in &mut list {
            let Ok(def) = &p.def else { continue };
            let source @ PivotSource::Range { .. } = &def.source else {
                continue;
            };
            let old = source.text();
            let next = rewrite(&old, was);
            if next == old {
                continue;
            }
            // The sheets may carry their new names already.
            let Some(at) = next.rfind('!') else { continue };
            let name = next[..at].trim_matches('\'').replace("''", "'");
            let Some(range) = crate::address::parse_range(&next[at + 1..].replace('$', "")) else {
                continue;
            };
            let def = PivotDef {
                source: PivotSource::Range { sheet: name, range },
                ..(**def).clone()
            };
            p.def = Ok(Arc::new(def));
            changed = true;
        }
        if changed {
            let dirty = host.dirty_sheets.contains(&(sheet as u32));
            set_list(host, sheet, list);
            if !dirty {
                host.dirty_sheets.remove(&(sheet as u32));
            }
        }
    }
}

/// Move the PivotTables of `sheet` with the cells `shift` moved.
pub(crate) fn follow_shift(
    host: &mut XlsxHost,
    sheet: u32,
    shift: &super::shift::AxisShift,
    band: Option<(u32, u32)>,
) -> Result<(), EditError> {
    let own = host.sheet(sheet).map_err(super::shift::sheet_err)?;
    if let Some(list) = crate::pivot::shifted_pivots(own, shift, band)? {
        set_list(host, sheet as usize, list);
    }
    Ok(())
}

/// The PivotTables of a copied sheet: each its own, with a name of its own. One that can't be written anew is left as
/// plain cells.
///
/// `names` gets the old and the new name of each.
pub(crate) fn duplicate(
    host: &XlsxHost,
    list: &[PivotTable],
    names: &mut Vec<(String, String)>,
) -> Vec<PivotTable> {
    let mut used: Vec<String> = host
        .sheets
        .iter()
        .flat_map(|s| s.pivot_tables.iter().map(|p| p.name.to_lowercase()))
        .collect();
    let mut out = Vec::new();
    for p in list.iter().filter(|p| p.def.is_ok()) {
        let Some(cache) = p.cache.clone().or_else(|| {
            let def = p.def.as_ref().ok()?;
            let cache = read_source(host, &def.source).ok()?;
            let date1904 = host.workbook.date1904;
            let cache = with_made(Arc::new(cache), &def.groups, &def.calcs, date1904);
            (cache.fields.len() == def.fields.len()).then_some(cache)
        }) else {
            continue;
        };
        let mut n = 1;
        let name = loop {
            let name = format!("PivotTable{n}");
            if !used.contains(&name.to_lowercase()) {
                break name;
            }
            n += 1;
        };
        used.push(name.to_lowercase());
        names.push((p.name.clone(), name.clone()));
        out.push(PivotTable {
            name,
            cache: Some(cache),
            part: None,
            cache_part: None,
            authored: true,
            ..p.clone()
        });
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------------
// What the pane and the dialog show
// ---------------------------------------------------------------------------------------------------------------------

/// The data Insert > PivotTable starts from.
pub fn suggest_json(host: &XlsxHost, sheet: u32, args: &Value) -> Result<Value, EditError> {
    let mut args = args.clone();
    args["sheet"] = json!(sheet);
    let source = suggested(host, sheet as usize, &args)?;
    Ok(json!({ "source": source.text() }))
}

fn cache_of(host: &XlsxHost, p: &PivotTable) -> Result<(Arc<PivotCache>, PivotDef), EditError> {
    let def = def_of(p)?;
    match &p.cache {
        Some(c) => Ok((Arc::clone(c), (**def).clone())),
        None => {
            let cache = Arc::new(read_source(host, &def.source)?);
            let cache = with_made(cache, &def.groups, &def.calcs, host.workbook.date1904);
            let def = follow(def, &cache);
            Ok((cache, def))
        }
    }
}

/// What the grid says about the PivotTable under a cell: its name, a number that changes with every change of it, and
/// whether it can be changed here. Empty outside one. Cheap, because every frame asks.
pub fn state_at(host: &XlsxHost, sheet: u32, row: u32, col: u32) -> String {
    let Some(ws) = host.sheets.get(sheet as usize) else {
        return String::new();
    };
    if ws.pivot_tables.is_empty() {
        return String::new();
    }
    pivot_covering(ws, row, col).map_or_else(String::new, |p| {
        let version = host.pivot_log.now.get(&ws.sheet_id).map_or(0, |n| n + 1);
        let style = &p.style;
        json!({
            "name": p.name,
            "v": version,
            "blocked": p.def.is_err(),
            "rowHeaders": style.show_row_headers,
            "columnHeaders": style.show_col_headers,
            "bandedRows": style.show_row_stripes,
            "bandedColumns": style.show_col_stripes,
        })
        .to_string()
    })
}

/// The base item as a command names it; none for a running total.
fn base_item(show: ShowAs, base: &ShowBase) -> Option<String> {
    show.has_item().then(|| match &base.item {
        BaseItem::Previous => "previous".to_owned(),
        BaseItem::Next => "next".to_owned(),
        BaseItem::Item(item) => item.code(),
    })
}

/// The PivotTable at a cell (or named `pivot`), as the Fields pane and the PivotTable tab show it.
pub fn pivot_json(host: &XlsxHost, sheet: u32, args: &Value) -> Result<Value, EditError> {
    let mut args = args.clone();
    args["sheet"] = json!(sheet);
    let (s, i) = find(host, &args)?;
    let p = &host.sheets[s].pivot_tables[i];
    let extent = p.extent();
    let mut out = json!({
        "name": p.name,
        "range": format_range(&extent),
        "at": format_address(&p.location.start),
        "style": p.style.name,
        "bandedRows": p.style.show_row_stripes,
        "bandedColumns": p.style.show_col_stripes,
        "rowHeaders": p.style.show_row_headers,
        "columnHeaders": p.style.show_col_headers,
    });
    let (cache, def) = match cache_of(host, p) {
        Ok(found) => found,
        Err(e) => {
            out["blocked"] = json!(e.to_string());
            return Ok(out);
        }
    };
    let r = &def.report;
    let filtered = |f: usize| r.hidden.get(&f).is_some_and(|h| !h.is_empty());
    out["source"] = json!(def.source.text());
    out["fields"] = cache
        .fields
        .iter()
        .enumerate()
        .map(|(f, c)| {
            json!({
                "name": c.name,
                // What a formula calls it.
                "inFormula": quoted(&c.name),
                "formula": cache.is_calc(f).then(|| &cache.calcs[f - cache.first_calc()].formula),
                "numeric": cache.is_calc(f) || cache.data(f).is_numeric(),
                "filtered": filtered(f),
                // The units the dates are grouped by, and for a column of dates that isn't, the ones Excel would use.
                "group": cache.groups.iter().filter(|g| g.base == f).filter_map(|g| g.unit()).map(DateUnit::name).collect::<Vec<_>>(),
                "dates": if cache.raw.contains_key(&f) || f >= cache.columns() {
                    Vec::new()
                } else {
                    natural_units(c, host.workbook.date1904).into_iter().map(DateUnit::name).collect::<Vec<_>>()
                },
                "groupOf": cache.groups.iter().find(|g| g.field == f).map(|g| g.base),
                "canGroup": f < cache.columns() && (holds_dates(cache.data(f)) || natural_steps(cache.data(f)).is_some()),
                // The steps numbers are cut into, and the ones Excel would offer.
                "steps": cache.groups.iter().find(|g| g.field == f).and_then(|g| match g.by {
                    GroupedBy::Steps(s) => Some(json!({ "start": g.from, "end": g.to, "by": s.by, "ownStart": s.start.is_some(), "ownEnd": s.end.is_some() })),
                    GroupedBy::Unit(_) => None,
                }),
                "numbers": (f < cache.columns()).then(|| natural_steps(cache.data(f))).flatten()
                    .map(|(start, end, by)| json!({ "start": start, "end": end, "by": by })),
                "sort": match r.order.get(&f) { Some(ItemOrder::Descending) => "descending", Some(ItemOrder::Listed(_)) => "listed", _ => "ascending" },
            })
        })
        .collect();
    out["rows"] = json!(r.rows);
    out["columns"] = json!(r.cols);
    out["filters"] = json!(r.filters);
    out["values"] = r
        .values
        .iter()
        .map(|v| {
            let mut one = json!({ "field": v.field, "function": v.agg.name(), "showAs": v.show.name(), "name": v.name, "numberFormat": v.num_fmt });
            if let Some(b) = &v.base {
                one["base"] = json!(b.field);
                one["baseItem"] = json!(base_item(v.show, b));
            }
            one
        })
        .collect();
    out["layout"] = json!(match r.layout {
        PivotLayout::Compact => "compact",
        PivotLayout::Outline => "outline",
        PivotLayout::Tabular => "tabular",
    });
    out["subtotals"] = json!(r.subtotals);
    out["grandTotalRow"] = json!(r.grand_row);
    out["grandTotalColumn"] = json!(r.grand_col);
    Ok(out)
}

/// Every PivotTable of `sheets`, for the page's `getPivots()`: read from the reports, without their data.
pub fn list_json(sheets: AllSheetsRef<'_>) -> Vec<Value> {
    let mut out = Vec::new();
    for i in 0..sheets.len() {
        let Some(sheet) = sheets.get(i) else { continue };
        for p in &sheet.pivot_tables {
            let mut one = json!({
                "sheet": i,
                "sheetName": sheet.name,
                "name": p.name,
                "range": format_range(&p.extent()),
                "style": p.style.name,
            });
            match &p.def {
                Err(why) => {
                    one["readOnlyBecause"] = json!(why);
                    one["fields"] = json!(p.field_names);
                }
                Ok(def) => {
                    let r = &def.report;
                    let names =
                        |all: &[usize]| all.iter().map(|f| &def.fields[*f]).collect::<Vec<_>>();
                    one["source"] = json!(def.source.text());
                    one["fields"] = json!(def.fields);
                    one["rows"] = json!(names(&r.rows));
                    one["columns"] = json!(names(&r.cols));
                    one["filters"] = json!(names(&r.filters));
                    one["values"] = r
                        .values
                        .iter()
                        .map(|v| {
                            let mut one = json!({ "field": def.fields[v.field], "function": v.agg.name(), "showAs": v.show.name(), "name": v.name, "numberFormat": v.num_fmt });
                            if let Some(b) = &v.base {
                                one["base"] = json!(def.fields[b.field]);
                                one["baseItem"] = json!(base_item(v.show, b));
                            }
                            one
                        })
                        .collect();
                    if !def.calcs.is_empty() {
                        let all = def.calcs.iter();
                        let all = all.map(|c| (c.name.clone(), json!(c.formula)));
                        one["calculated"] = Value::Object(all.collect());
                    }
                    let filtered = r
                        .hidden
                        .iter()
                        .filter(|(f, h)| r.lists(**f) && !h.is_empty());
                    let filtered: Vec<usize> = filtered.map(|(f, _)| *f).collect();
                    one["filtered"] = json!(names(&filtered));
                }
            }
            out.push(one);
        }
    }
    out
}

/// The items of one field (`field`), as its filter lists them.
pub fn items_json(host: &XlsxHost, sheet: u32, args: &Value) -> Result<Value, EditError> {
    let mut args = args.clone();
    args["sheet"] = json!(sheet);
    let (s, i) = find(host, &args)?;
    let (cache, def) = cache_of(host, &host.sheets[s].pivot_tables[i])?;
    let f = field_of(&cache, args.get("field").unwrap_or(&Value::Null))?;
    let field = &cache.fields[f];
    let order = def.report.order.get(&f).cloned().unwrap_or_default();
    let hidden = def.report.hidden.get(&f).cloned().unwrap_or_default();
    // A group with no dates in it is not worth a line.
    let mut used = vec![!field.in_order; field.items.len()];
    for at in field.at.iter().filter(|_| field.in_order) {
        used[*at as usize] = true;
    }
    let items: Vec<Value> = crate::pivot_engine::ordered(field, &order)
        .into_iter()
        .filter(|x| used[*x as usize])
        .map(|x| {
            let v = &field.items[x as usize];
            json!({
                "code": v.code(),
                "text": shown(&host.workbook, field, v),
                "shown": !hidden.iter().any(|h| h.same(v)),
            })
        })
        .collect();
    Ok(json!({ "name": field.name, "field": f, "items": items }))
}

/// What a click on a cell of a PivotTable means: the field whose filter opens there, or the item that folds.
pub fn cell_json(host: &XlsxHost, sheet: u32, row: u32, col: u32) -> Option<Value> {
    let ws = host.sheets.get(sheet as usize)?;
    let p = pivot_covering(ws, row, col)?;
    let (cache, def) = cache_of(host, p).ok()?;
    let r = &def.report;
    if let Some(area) = p.page_area().filter(|a| holds(a, row, col)) {
        let f = *r.filters.get((row - area.start.row) as usize)?;
        return Some(json!({ "field": f, "area": "filters" }));
    }
    let role = p.role(row, col)?;
    let (dr, dc) = (row - p.location.start.row, col - p.location.start.col);
    if role.header && dr + 1 == p.first_data_row && dc < p.first_data_col && !r.rows.is_empty() {
        let level = if p.layout == PivotLayout::Compact {
            0
        } else {
            dc as usize
        };
        return Some(json!({ "field": r.rows.get(level)?, "area": "rows", "fields": r.rows }));
    }
    if role.header && dr == 0 && dc >= p.first_data_col && !r.cols.is_empty() {
        let level = if p.layout == PivotLayout::Compact {
            0
        } else {
            (dc - p.first_data_col) as usize
        };
        return Some(json!({ "field": r.cols.get(level)?, "area": "columns", "fields": r.cols }));
    }
    // A number: Show Details lists the rows behind it.
    let number = role.data_row.is_some() && role.data_col.is_some() && !r.values.is_empty();
    // A row item: the item whose line this is.
    let at = role.row_item?;
    let grid = work_out(&cache, r).ok()?;
    let line = grid.row_lines.get(at)?;
    if line.kind != ItemKind::Data || line.items.is_empty() || r.rows.is_empty() {
        return number.then(|| json!({ "area": "value", "number": true }));
    }
    let f = *r.rows.get(line.depth)?;
    let x = *grid.items.get(&f)?.get(*line.items.first()?)?;
    let mut told = json!({
        "field": f,
        "area": "item",
        "item": cache.fields[f].items[x as usize].code(),
        "collapsed": p.row_items.get(at).is_some_and(|i| i.collapsed),
    });
    if number {
        told["number"] = json!(true);
    }
    Some(told)
}

type Runner = fn(&mut XlsxHost, &Value) -> Result<u32, EditError>;

pub fn register_pivot_commands(registry: &mut CommandRegistry) {
    for (id, run) in [
        ("createPivotTable", create as Runner),
        ("showPivotDetails", details as Runner),
        ("setPivotTable", set as Runner),
        ("refreshPivotTables", refresh as Runner),
        ("removePivotTable", remove as Runner),
    ] {
        registry.register(Command::stub(id, id).with_runner(move |host, args| {
            let sheet = run(host_mut(host)?, args)?;
            Ok(ChangeSet::new(ChangeKind::Structure, id)
                .with_sheet(sheet)
                .structural())
        }));
    }
}

/// Rows and columns a PivotTable with no fields yet takes.
pub const EMPTY_PIVOT: (usize, usize) = EMPTY_SIZE;
