// SPDX-License-Identifier: MIT
//! Slicer commands (#1466): `insertSlicer`, `setSlicer`, `setSlicerItems` and `deleteSlicer`, and the buttons a slicer
//! shows.
//!
//! The session's slicers are one list ([`Slicers`]); each is also a drawing of its sheet, put there by
//! [`XlsxHost::refresh_slicers`]. Pressing a button is the table's own filter ([`super::table_filter`]), so the filter
//! button of the column, the slicer and the rows never disagree. A slicer whose table or column is gone stays in the
//! list, not shown and not saved: undoing the command that took the table away brings the slicer back with it.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::HashSet;

use nitro_xml_opc::drawingml::EMU_PER_PIXEL;
use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError, EditScope};
use serde_json::{json, Value};

use crate::address::{MAX_COL, MAX_ROW};
use crate::model::{
    ActiveWorksheet, AutoFilter, CellAddress, CellRange, DrawingAnchor, DrawingObject, EditAs,
    WorkbookSlice,
};
use crate::slicer::{
    is_live, pivots_of, table_of, CrossFilter, PivotLink, Slicer, SlicerSource, ROW_HEIGHT,
};
use crate::table::{live_tables, Table};
use crate::view::anchors::anchor_to_pixel_box;
use crate::view::sheets_ref::AllSheetsRef;

use super::cells::{host_mut, sheet_err};
use super::chart::{anchor_for_box, anchor_from_json, anchor_to_json, metrics_100};
use super::filter::{slicer_values, ColumnCriteria, SlicerValue};
use super::host::XlsxHost;

/// Ids from here on are slicers, for the commands that move, resize and delete whatever stands on a sheet.
pub const SLICER_ID: u32 = 2_000_000_000;

/// Refusal codes of this module.
pub const SLICER_REFUSAL_CODES: &[&str] = &[
    "slicer_not_found",
    "slicer_invalid",
    "slicer_no_source",
    "slicer_no_change",
];

const STYLES: [&str; 12] = [
    "SlicerStyleLight1",
    "SlicerStyleLight2",
    "SlicerStyleLight3",
    "SlicerStyleLight4",
    "SlicerStyleLight5",
    "SlicerStyleLight6",
    "SlicerStyleDark1",
    "SlicerStyleDark2",
    "SlicerStyleDark3",
    "SlicerStyleDark4",
    "SlicerStyleDark5",
    "SlicerStyleDark6",
];

/// A new slicer: 2 by 2.6 inches, as Excel makes it.
const WIDTH_PX: i64 = 192;
const HEIGHT_PX: i64 = 250;
const GAP_PX: i64 = 12;

/// The slicers of the workbook.
#[derive(Debug, Clone, Default)]
pub struct Slicers {
    pub list: Vec<Slicer>,
    /// As opened: save writes a sheet's slicers only when they differ from these.
    opened: Vec<Slicer>,
    /// Where the file has the lower right corner of each opened one (see [`file_anchor`]).
    corners: Vec<DrawingAnchor>,
    /// Every name there has been; the place gives the id.
    ids: Vec<String>,
}

/// One with a fixed size keeps that size when rows under it are hidden (as its own filter does): it is held by its
/// corner and size, not by two corners.
fn held(sheet: &ActiveWorksheet, anchor: &DrawingAnchor) -> DrawingAnchor {
    if anchor.edit_as == EditAs::TwoCell || anchor.to.is_none() {
        return anchor.clone();
    }
    let b = anchor_to_pixel_box(anchor, &metrics_100(sheet));
    DrawingAnchor {
        from: anchor.from.clone(),
        to: None,
        ext: Some((
            i64::from(b.w) * EMU_PER_PIXEL,
            i64::from(b.h) * EMU_PER_PIXEL,
        )),
        edit_as: anchor.edit_as,
    }
}

/// The anchor as the file states it: both corners, where they are among the rows and columns as they stand.
pub(crate) fn file_anchor(sheet: &ActiveWorksheet, anchor: &DrawingAnchor) -> DrawingAnchor {
    if anchor.to.is_some() {
        return anchor.clone();
    }
    let b = anchor_to_pixel_box(anchor, &metrics_100(sheet));
    let placed = anchor_for_box(sheet, b.x.into(), b.y.into(), b.w.into(), b.h.into());
    DrawingAnchor {
        from: anchor.from.clone(),
        to: placed.to,
        ext: None,
        edit_as: anchor.edit_as,
    }
}

impl Slicers {
    /// Take over the slicers the file came with; their drawings then hold them the way the list does.
    pub fn of(sheets: &mut [ActiveWorksheet]) -> Self {
        let mut out = Self::default();
        for sheet in sheets {
            for i in 0..sheet.drawings.len() {
                let DrawingObject::Slicer(s) = &sheet.drawings[i] else {
                    continue;
                };
                let mut s = (**s).clone();
                s.sheet_id = sheet.sheet_id;
                s.anchor = held(sheet, &s.anchor);
                sheet.drawings[i] = DrawingObject::Slicer(Box::new(s.clone()));
                out.corners.push(file_anchor(sheet, &s.anchor));
                out.ids.push(s.name.clone());
                out.opened.push(s.clone());
                out.list.push(s);
            }
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty() && self.opened.is_empty()
    }

    fn add(&mut self, slicer: Slicer) {
        if !self.ids.contains(&slicer.name) {
            self.ids.push(slicer.name.clone());
        }
        self.list.push(slicer);
    }

    pub(crate) fn opened(&self) -> &[Slicer] {
        &self.opened
    }

    pub(crate) fn was_read(&self, name: &str) -> bool {
        self.opened.iter().any(|s| s.name == name)
    }

    /// Where the file has the opened slicer `name`, once the rows it covers are as they were read.
    pub(crate) fn corner_at_open(&self, name: &str) -> Option<&DrawingAnchor> {
        let at = self.opened.iter().position(|s| s.name == name)?;
        self.corners.get(at)
    }

    pub fn to_json(&self) -> Value {
        Value::Array(self.list.iter().map(to_json).collect())
    }

    /// The list out of a snapshot; nothing is changed yet.
    pub fn parse(v: &Value) -> Result<Vec<Slicer>, String> {
        v.as_array()
            .ok_or("snapshot slicers is not a list")?
            .iter()
            .map(from_json)
            .collect()
    }
}

fn source_snap(s: &SlicerSource) -> Value {
    match s {
        SlicerSource::Table { table, column } => json!({ "table": table, "column": column }),
        SlicerSource::Pivot(l) => json!({
            "pivots": l.tables,
            "field": l.field,
            "cacheId": l.cache_id,
            "seen": l.seen,
            "hideNoData": l.hide_no_data,
            "showMissing": l.show_missing,
        }),
    }
}

fn to_json(s: &Slicer) -> Value {
    json!({
        "name": s.name,
        "cache": s.cache,
        "source": source_snap(&s.source),
        "caption": s.caption,
        "showCaption": s.show_caption,
        "columns": s.columns,
        "style": s.style,
        "rowHeight": s.row_height,
        "descending": s.descending,
        "crossFilter": s.cross_filter.as_str(),
        "startItem": s.start_item,
        "level": s.level,
        "locked": s.locked,
        "customListSort": s.custom_list_sort,
        "sheetId": s.sheet_id,
        "anchor": anchor_to_json(&s.anchor),
        "part": s.part,
        "cachePart": s.cache_part,
    })
}

/// The inverse of [`to_json`]; every key is written, so one that is missing means a corrupt snapshot.
fn from_json(v: &Value) -> Result<Slicer, String> {
    let bad = |k: &str| format!("slicer snapshot `{k}` is unreadable");
    let text = |k: &str| v[k].as_str().map(str::to_owned).ok_or_else(|| bad(k));
    let flag = |k: &str| v[k].as_bool().ok_or_else(|| bad(k));
    let num = |v: &Value, k: &str| {
        v[k].as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| bad(k))
    };
    let source = &v["source"];
    let source = if source["pivots"].is_array() {
        let flag = |k: &str| source[k].as_bool().ok_or_else(|| bad(k));
        SlicerSource::Pivot(PivotLink {
            tables: serde_json::from_value(source["pivots"].clone()).map_err(|_| bad("pivots"))?,
            field: source["field"]
                .as_str()
                .ok_or_else(|| bad("field"))?
                .to_owned(),
            cache_id: num(source, "cacheId").ok(),
            seen: serde_json::from_value(source["seen"].clone()).map_err(|_| bad("seen"))?,
            hide_no_data: flag("hideNoData")?,
            show_missing: flag("showMissing")?,
        })
    } else {
        SlicerSource::Table {
            table: num(source, "table")?,
            column: num(source, "column")?,
        }
    };
    let optional = |k: &str| v[k].as_str().map(str::to_owned);
    Ok(Slicer {
        name: text("name")?,
        cache: text("cache")?,
        source,
        caption: text("caption")?,
        show_caption: flag("showCaption")?,
        columns: num(v, "columns")?,
        style: optional("style"),
        row_height: v["rowHeight"].as_i64().ok_or_else(|| bad("rowHeight"))?,
        descending: flag("descending")?,
        cross_filter: v["crossFilter"]
            .as_str()
            .and_then(CrossFilter::parse)
            .ok_or_else(|| bad("crossFilter"))?,
        start_item: num(v, "startItem").ok(),
        level: num(v, "level")?,
        locked: flag("locked")?,
        custom_list_sort: flag("customListSort")?,
        sheet_id: num(v, "sheetId")?,
        anchor: anchor_from_json(&v["anchor"])?,
        part: optional("part"),
        cache_part: optional("cachePart"),
    })
}

/// The buttons a slicer shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Buttons {
    pub values: Vec<SlicerValue>,
    /// Some filter is set: the clear button is live.
    pub filtered: bool,
    /// Formulas are among the cells it reads: any edit can change the buttons.
    pub formulas: bool,
}

/// A table's rows as a filter, with or without filter buttons on its header.
pub(super) fn rows_of(table: &Table) -> Option<AutoFilter> {
    table.header_row.then(|| AutoFilter {
        range: CellRange {
            start: table.range.start,
            end: CellAddress {
                row: table.last_data_row(),
                col: table.range.end.col,
            },
        },
        filter_columns: table.filter_columns.clone(),
        sort_state: None,
    })
}

/// The buttons of `slicer`, in the order it shows them. `None` when what it filters is gone.
pub fn buttons(
    workbook: &WorkbookSlice,
    sheets: AllSheetsRef<'_>,
    slicer: &Slicer,
) -> Option<Buttons> {
    let Buttons {
        mut values,
        filtered,
        formulas,
    } = match slicer.pivot() {
        Some(link) => {
            let (items, filtered) = super::pivot_slicers::items(workbook, sheets, link, false)?;
            Buttons {
                values: items.into_iter().map(|i| i.button).collect(),
                filtered,
                formulas: false,
            }
        }
        None => {
            let (index, sheet, table, col) = table_of(sheets, slicer)?;
            rows_of(table).map_or_else(Buttons::default, |af| {
                slicer_values(&af, workbook, sheet, index, Some(sheets), col)
            })
        }
    };
    if slicer.descending {
        // The blanks stay last.
        let blank = |v: &SlicerValue| v.text.is_empty() || slicer.is_pivot() && v.text == "(blank)";
        let blanks = values.iter().take_while(|v| !blank(v)).count();
        values[..blanks].reverse();
    }
    match slicer.cross_filter {
        CrossFilter::Last => values.small_sort_by_key(|v| !v.data),
        CrossFilter::InPlace => {}
        CrossFilter::Off => values.iter_mut().for_each(|v| v.data = true),
    }
    Some(Buttons {
        values,
        filtered,
        formulas,
    })
}

/// The settings of a slicer that stands on the sheet at `index`, and what it filters.
pub fn settings(sheets: AllSheetsRef<'_>, index: usize, slicer: &Slicer) -> Option<Value> {
    let source = match slicer.pivot() {
        Some(link) => {
            let tables = pivots_of(sheets, link).into_iter().filter_map(|(s, i)| {
                Some(json!({ "sheet": s, "name": sheets.get(s)?.pivot_tables[i].name }))
            });
            let tables: Vec<Value> = tables.collect();
            if tables.is_empty() {
                return None;
            }
            json!({ "pivots": tables, "field": link.field, "hideNoData": link.hide_no_data })
        }
        None => {
            let (home, _, table, col) = table_of(sheets, slicer)?;
            json!({
                "table": table.display_name,
                "tableSheet": home,
                "field": table.columns.get(col as usize),
            })
        }
    };
    let mut out = json!({
        "name": slicer.name,
        "sheet": index,
        "caption": slicer.caption,
        "showCaption": slicer.show_caption,
        "columns": slicer.columns,
        "style": slicer.style.as_deref().unwrap_or(STYLES[0]),
        "descending": slicer.descending,
        "crossFilter": slicer.cross_filter.as_str(),
    });
    for (k, v) in source.as_object().into_iter().flatten() {
        out[k] = v.clone();
    }
    Some(out)
}

/// [`settings`] with the buttons, for the page's `getSlicers()`.
pub fn describe(
    workbook: &WorkbookSlice,
    sheets: AllSheetsRef<'_>,
    index: usize,
    slicer: &Slicer,
) -> Option<Value> {
    let mut out = settings(sheets, index, slicer)?;
    let b = buttons(workbook, sheets, slicer)?;
    out["filtered"] = b.filtered.into();
    out["items"] = b
        .values
        .iter()
        .map(|v| json!({ "text": v.text, "selected": v.selected, "hasData": v.data }))
        .collect();
    Some(out)
}

fn refuse(code: &'static str, message: impl Into<String>) -> EditError {
    EditError::refused(code, message.into())
}

pub fn is_slicer(id: u32) -> bool {
    id >= SLICER_ID
}

impl XlsxHost {
    /// What the drawings show follows the list: moved, restyled, added and deleted slicers.
    pub fn refresh_slicers(&mut self) {
        for sheet in &mut self.sheets {
            let mut want: Vec<Slicer> = self
                .slicers
                .list
                .iter()
                .filter(|s| s.sheet_id == sheet.sheet_id)
                .cloned()
                .collect();
            sheet.drawings.retain_mut(|d| {
                let DrawingObject::Slicer(s) = d else {
                    return true;
                };
                match want.iter().position(|w| w.name == s.name) {
                    Some(at) => {
                        **s = want.remove(at);
                        true
                    }
                    None => false,
                }
            });
            let new = want.into_iter().map(|s| DrawingObject::Slicer(Box::new(s)));
            sheet.drawings.extend(new);
        }
    }

    pub(super) fn put_slicers(&mut self, list: Vec<Slicer>) {
        self.slicers.list = list;
        self.refresh_slicers();
    }

    pub fn slicer(&self, name: &str) -> Option<&Slicer> {
        self.slicers.list.iter().find(|s| s.name == name)
    }

    /// The id the drag, nudge and delete commands know a slicer by.
    pub fn slicer_id(&self, name: &str) -> Option<u32> {
        let at = self.slicers.ids.iter().position(|n| n == name)?;
        Some(SLICER_ID + at as u32)
    }

    pub fn slicer_by_id(&self, id: u32) -> Option<&Slicer> {
        let name = self.slicers.ids.get(id.checked_sub(SLICER_ID)? as usize)?;
        self.slicer(name)
    }

    /// The box of a slicer in pixels at 100% zoom.
    pub(super) fn slicer_box(&self, slicer: &Slicer) -> Option<(i64, i64, i64, i64)> {
        let sheet = &self.sheets[self.sheet_index_by_id(slicer.sheet_id)?];
        let b = anchor_to_pixel_box(&slicer.anchor, &metrics_100(sheet));
        Some((b.x.into(), b.y.into(), b.w.into(), b.h.into()))
    }

    /// Whether what `slicer` filters, and the sheet it stands on, are still in the workbook.
    pub fn slicer_is_live(&self, slicer: &Slicer) -> bool {
        self.sheet_index_by_id(slicer.sheet_id).is_some()
            && is_live(AllSheetsRef::Dense(&self.sheets), slicer)
    }

    /// The settings of `slicer` for the Slicer tab (see [`settings`]).
    pub fn slicer_settings(&self, slicer: &Slicer) -> Option<Value> {
        let index = self.sheet_index_by_id(slicer.sheet_id)?;
        settings(AllSheetsRef::Dense(&self.sheets), index, slicer)
    }

    /// The slicers that stand on the sheet at `index`.
    pub fn slicers_on(&self, index: usize) -> impl Iterator<Item = &Slicer> {
        let id = self.sheets.get(index).map(|s| s.sheet_id);
        self.slicers
            .list
            .iter()
            .filter(move |s| Some(s.sheet_id) == id)
    }
}

fn not_found(name: &str) -> EditError {
    refuse(
        "slicer_not_found",
        format!("There is no slicer named {name}."),
    )
}

/// `name`, or `name 1`, `name 2`, ... when it is taken.
fn free(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_owned();
    }
    (1..)
        .map(|n| format!("{name} {n}"))
        .find(|n| !taken(n))
        .unwrap_or_default()
}

/// A slicer's cache is also a defined name: letters, digits, dots and underscores.
fn cache_name(host: &XlsxHost, field: &str) -> String {
    let base: String = field
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '.' {
                c
            } else {
                '_'
            }
        })
        .take(200)
        .collect();
    let base = format!("Slicer_{base}");
    let taken = |n: &str| {
        let same = |other: &str| other.to_lowercase() == n.to_lowercase();
        host.slicers.list.iter().any(|s| same(&s.cache))
            || host.workbook.defined_names.iter().any(|d| same(&d.name))
    };
    if !taken(&base) {
        return base;
    }
    (1..)
        .map(|n| format!("{base}{n}"))
        .find(|n| !taken(n))
        .unwrap_or(base)
}

/// Where `count` new slicers go: side by side, one column after what they filter; inside the part of the sheet in view
/// when that box is not.
fn boxes(
    host: &XlsxHost,
    sheet: &ActiveWorksheet,
    beside: &CellRange,
    count: usize,
) -> Vec<(i64, i64)> {
    let m = metrics_100(sheet);
    let mut x = i64::from(m.col_left((beside.end.col + 2).min(MAX_COL - 10)));
    let mut y = i64::from(m.row_top(beside.start.row.min(MAX_ROW - 20)));
    let n = count as i64;
    // Past the ones that already stand there.
    for s in host
        .slicers
        .list
        .iter()
        .filter(|s| s.sheet_id == sheet.sheet_id)
    {
        if let Some((sx, sy, w, h)) = host.slicer_box(s) {
            if sx < x + WIDTH_PX && x < sx + w && sy < y + HEIGHT_PX && y < sy + h {
                x = sx + w + GAP_PX;
            }
        }
    }
    let width = n * WIDTH_PX + (n - 1) * GAP_PX;
    if let Some((vx, vy, vw, vh)) = host.chart_view_px {
        if x + WIDTH_PX.min(width) > vx + vw || x < vx {
            x = (vx + vw - width - GAP_PX).max(vx + GAP_PX);
        }
        if y + HEIGHT_PX > vy + vh || y < vy {
            y = (vy + (vh - HEIGHT_PX) / 2).max(vy);
        }
    }
    (0..n)
        .map(|i| (x + i * (WIDTH_PX + GAP_PX), y.max(0)))
        .collect()
}

fn fixed(sheet: &ActiveWorksheet, (x, y, w, h): (i64, i64, i64, i64)) -> DrawingAnchor {
    let placed = anchor_for_box(sheet, x, y, w, h);
    held(
        sheet,
        &DrawingAnchor {
            edit_as: EditAs::OneCell,
            ..placed
        },
    )
}

fn is(name: &str, other: &str) -> bool {
    name.to_lowercase() == other.to_lowercase()
}

/// `insertSlicer`: one slicer for each of `fields`, on the sheet `sheet`, for the table with that cell or that name.
fn insert(host: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let sheet = super::filter::req_u32(args, "sheet")?;
    let fields = fields_of(args)?;
    host.sheet(sheet).map_err(sheet_err)?;
    let named = args["table"].as_str();
    let pivot = named
        .is_none()
        .then(|| super::pivot_slicers::named(host, args))
        .flatten();
    let (range, sources) = match pivot {
        Some(at) => {
            let links = super::pivot_slicers::insert(host, at, &fields)?;
            let range = host.sheets[at.0].pivot_tables[at.1].extent();
            let sources = links
                .into_iter()
                .map(|l| (l.field.clone(), SlicerSource::Pivot(l)))
                .collect();
            (range, sources)
        }
        None if !args["pivot"].is_null() => {
            return Err(refuse(
                "slicer_no_source",
                format!(
                    "There is no PivotTable named {} on this sheet.",
                    args["pivot"].as_str().unwrap_or_default()
                ),
            ))
        }
        None => table_columns(host, sheet, named, &fields, args)?,
    };
    let own = &host.sheets[sheet as usize];
    let sheet_id = own.sheet_id;
    let places = boxes(host, own, &range, sources.len());
    let mut made = Vec::new();
    for ((field, source), (x, y)) in sources.into_iter().zip(places) {
        let name = free(&field, |n| {
            host.slicers.list.iter().any(|s| is(&s.name, n))
                || host.slicers.opened.iter().any(|s| is(&s.name, n))
        });
        let slicer = Slicer {
            cache: cache_name(host, &field),
            name: name.clone(),
            source,
            caption: field,
            show_caption: true,
            columns: 1,
            style: Some(STYLES[0].to_owned()),
            row_height: ROW_HEIGHT,
            descending: false,
            cross_filter: CrossFilter::default(),
            start_item: None,
            level: 0,
            locked: false,
            custom_list_sort: true,
            sheet_id,
            anchor: fixed(&host.sheets[sheet as usize], (x, y, WIDTH_PX, HEIGHT_PX)),
            part: None,
            cache_part: None,
        };
        host.slicers.add(slicer);
        made.push(name);
    }
    host.refresh_slicers();
    Ok(sheet)
}

/// The `fields` of `insertSlicer`.
pub(super) fn fields_of(args: &Value) -> Result<Vec<&str>, EditError> {
    let invalid = |m: &str| refuse("slicer_invalid", m);
    let fields: Vec<&str> = match (&args["fields"], &args["field"]) {
        (Value::Array(all), _) => all.iter().filter_map(Value::as_str).collect(),
        (_, Value::String(one)) => vec![one],
        _ => return Err(invalid("`fields` must be a list of column names.")),
    };
    if fields.is_empty() {
        return Err(invalid("Pick at least one column for a slicer."));
    }
    Ok(fields)
}

/// The columns of a table new slicers filter: the table's cells, and each column's name and source.
fn table_columns(
    host: &XlsxHost,
    sheet: u32,
    named: Option<&str>,
    fields: &[&str],
    args: &Value,
) -> Result<(CellRange, Vec<(String, SlicerSource)>), EditError> {
    let invalid = |m: &str| refuse("slicer_invalid", m);
    {
        let own = host.sheet(sheet).map_err(sheet_err)?;
        let found = match named {
            Some(n) => host
                .sheets
                .iter()
                .flat_map(live_tables)
                .find(|t| is(&t.display_name, n) || is(&t.name, n)),
            None => {
                let row = super::filter::req_u32(args, "row")?;
                let col = super::filter::req_u32(args, "col")?;
                live_tables(own).find(|t| t.contains(row, col))
            }
        };
        let table = found.ok_or_else(|| {
            refuse(
                "slicer_no_source",
                "Select a cell in a table to add a slicer for it.",
            )
        })?;
        if !table.header_row {
            return Err(refuse(
                "slicer_no_source",
                "Turn on the table's header row to filter it with a slicer.",
            ));
        }
        let mut columns = Vec::new();
        for f in fields {
            let at = table.columns.iter().position(|c| is(c, f)).ok_or_else(|| {
                invalid(&format!("{} has no column named {f}.", table.display_name))
            })?;
            columns.push((
                table.columns[at].clone(),
                SlicerSource::Table {
                    table: table.id,
                    column: table.column_ids[at],
                },
            ));
        }
        Ok((table.range.clone(), columns))
    }
}

/// The slicers of a copied sheet filter the copies of the tables and PivotTables that stand on it (`tables`: old and new
/// ids; `pivots`: old and new names). One that filters something on another sheet stays with the original.
pub(super) fn copy_sheet(
    host: &mut XlsxHost,
    from: u32,
    to: u32,
    tables: &[(u32, u32)],
    pivots: &[(String, String)],
) {
    let own: Vec<Slicer> = host
        .slicers
        .list
        .iter()
        .filter(|s| s.sheet_id == from && host.slicer_is_live(s))
        .cloned()
        .collect();
    for mut s in own {
        match &mut s.source {
            SlicerSource::Table { table, .. } => {
                let Some((_, new)) = tables.iter().find(|t| t.0 == *table) else {
                    continue;
                };
                *table = *new;
            }
            SlicerSource::Pivot(link) => {
                link.tables = link
                    .tables
                    .iter()
                    .filter(|t| t.0 == from)
                    .filter_map(|t| Some((to, pivots.iter().find(|p| p.0 == t.1)?.1.clone())))
                    .collect();
                if link.tables.is_empty() {
                    continue;
                }
                link.cache_id = None;
            }
        }
        let field = match &s.source {
            SlicerSource::Pivot(l) => l.field.clone(),
            SlicerSource::Table { .. } => s.caption.clone(),
        };
        s.name = free(&s.name, |n| host.slicers.ids.iter().any(|s| is(s, n)));
        s.cache = cache_name(host, &field);
        s.sheet_id = to;
        s.part = None;
        s.cache_part = None;
        host.slicers.add(s);
    }
    host.refresh_slicers();
}

/// What Insert > Slicer lists for the active cell: the columns of its table. With none, `message` says what to do.
pub fn source_json(host: &XlsxHost, sheet: u32, row: u32, col: u32) -> Value {
    let at = json!({ "sheet": sheet, "row": row, "col": col });
    if let Some((s, i)) = super::pivot_slicers::named(host, &at) {
        let pivot = &host.sheets[s].pivot_tables[i];
        return match super::pivots::def_of(pivot) {
            Ok(def) => {
                // A calculated field has no items to press.
                let columns = &def.fields[..def.fields.len() - def.calcs.len()];
                json!({ "name": pivot.name, "fields": columns, "at": at })
            }
            Err(e) => json!({ "message": e.to_string() }),
        };
    }
    let table = host
        .sheets
        .get(sheet as usize)
        .and_then(|s| live_tables(s).find(|t| t.contains(row, col)));
    match table {
        Some(t) if t.header_row => json!({
            "name": t.display_name,
            "fields": t.columns,
            "at": at,
        }),
        Some(_) => {
            json!({ "message": "Turn on the table's header row to filter it with a slicer." })
        }
        None => json!({
            "message": "Select a cell in a table or a PivotTable first. Ctrl+T makes the selected cells a table.",
        }),
    }
}

fn sheet_of(host: &XlsxHost, slicer: &Slicer) -> Result<u32, EditError> {
    host.sheet_index_by_id(slicer.sheet_id)
        .map(|i| i as u32)
        .ok_or_else(|| not_found(&slicer.name))
}

fn arg_name(args: &Value) -> Result<&str, EditError> {
    args["name"]
        .as_str()
        .ok_or_else(|| refuse("slicer_invalid", "`name` must be the slicer's name."))
}

/// `setSlicer`: its caption, header, columns, style, order, dimmed buttons and place.
fn set(host: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let invalid = |m: String| refuse("slicer_invalid", m);
    let name = arg_name(args)?;
    let was = host.slicer(name).ok_or_else(|| not_found(name))?.clone();
    let sheet = sheet_of(host, &was)?;
    let mut s = was.clone();
    let flag = |k: &str| match &args[k] {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(*b)),
        _ => Err(invalid(format!("`{k}` must be true or false."))),
    };
    let text = |k: &str| match &args[k] {
        Value::Null => Ok(None),
        Value::String(t) => Ok(Some(t.as_str())),
        _ => Err(invalid(format!("`{k}` must be text."))),
    };
    if let Some(caption) = text("caption")? {
        if caption.chars().count() > 255 {
            return Err(invalid("A caption has at most 255 characters.".into()));
        }
        caption.clone_into(&mut s.caption);
    }
    if let Some(on) = flag("showCaption")? {
        s.show_caption = on;
    }
    if !args["columns"].is_null() {
        s.columns = args["columns"]
            .as_u64()
            .filter(|n| (1..=100).contains(n))
            .ok_or_else(|| invalid("A slicer has 1 to 100 columns.".into()))?
            as u32;
    }
    if let Some(style) = text("style")? {
        if !STYLES.contains(&style) {
            return Err(invalid(format!("There is no slicer style {style}.")));
        }
        s.style = Some(style.to_owned());
    }
    if let Some(on) = flag("descending")? {
        s.descending = on;
    }
    if let Some(way) = text("crossFilter")? {
        s.cross_filter = CrossFilter::parse(way).ok_or_else(|| {
            invalid(
                "`crossFilter` must be showItemsWithDataAtTop, showItemsWithNoData or none.".into(),
            )
        })?;
    }
    if let Some(on) = flag("hideNoData")? {
        match &mut s.source {
            SlicerSource::Pivot(link) => link.hide_no_data = on,
            SlicerSource::Table { .. } => {
                return Err(invalid(
                    "`hideNoData` is only for a PivotTable's slicer.".into(),
                ))
            }
        }
    }
    if let Some(b) = args.get("box").filter(|b| !b.is_null()) {
        let at = |k: &str| {
            b[k].as_f64()
                .filter(|v| v.is_finite() && v.abs() < 1e7)
                .map(|v| v.round() as i64)
                .ok_or_else(|| invalid("`box` needs x, y, w and h in pixels.".into()))
        };
        let next = (at("x")?, at("y")?, at("w")?, at("h")?);
        s.anchor = placed(&host.sheets[sheet as usize], &s, next);
    }
    if s == was {
        return Err(refuse(
            "slicer_no_change",
            "The slicer already looks like that.",
        ));
    }
    let (cache, descending, cross_filter) = (s.cache.clone(), s.descending, s.cross_filter);
    let source = s.source.clone();
    for other in &mut host.slicers.list {
        if other.name == s.name {
            *other = s.clone();
        } else if other.cache == cache {
            // The order of the buttons belongs to the cache they share.
            other.descending = descending;
            other.cross_filter = cross_filter;
            other.source = source.clone();
        }
    }
    host.refresh_slicers();
    Ok(sheet)
}

fn placed(
    sheet: &ActiveWorksheet,
    slicer: &Slicer,
    (x, y, w, h): (i64, i64, i64, i64),
) -> DrawingAnchor {
    let next = (x.max(0), y.max(0), w.max(40), h.max(40));
    if slicer.anchor.edit_as == EditAs::TwoCell {
        anchor_for_box(sheet, next.0, next.1, next.2, next.3)
    } else {
        fixed(sheet, next)
    }
}

/// Move or resize one to a box in pixels at 100% zoom.
pub(super) fn set_box(
    host: &mut XlsxHost,
    id: u32,
    next: (i64, i64, i64, i64),
) -> Result<u32, EditError> {
    let s = host.slicer_by_id(id).ok_or_else(|| not_found(""))?.clone();
    let sheet = sheet_of(host, &s)?;
    let anchor = placed(&host.sheets[sheet as usize], &s, next);
    for other in &mut host.slicers.list {
        if other.name == s.name {
            other.anchor = anchor.clone();
        }
    }
    host.refresh_slicers();
    Ok(sheet)
}

/// Delete one. What it filtered stays filtered, as in Excel; a PivotTable's field that is on no axis does not.
pub(super) fn delete(host: &mut XlsxHost, id: u32) -> Result<u32, EditError> {
    let s = host.slicer_by_id(id).ok_or_else(|| not_found(""))?.clone();
    let sheet = sheet_of(host, &s)?;
    super::pivot_slicers::delete(host, &s)?;
    host.slicers.list.retain(|o| o.name != s.name);
    host.refresh_slicers();
    Ok(sheet)
}

/// The buttons `setSlicerItems` leaves pressed; `None` when that is all of them, or none is named: no filter.
pub(super) fn wanted(
    host: &XlsxHost,
    s: &Slicer,
    args: &Value,
) -> Result<Option<HashSet<String>>, EditError> {
    let all = buttons(&host.workbook, AllSheetsRef::Dense(&host.sheets), s)
        .ok_or_else(|| not_found(&s.name))?;
    let named: Option<HashSet<String>> = match &args["items"] {
        Value::Null => None,
        Value::Array(list) => Some(
            list.iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| refuse("slicer_invalid", "`items` must be a list of texts."))
                })
                .collect::<Result<_, _>>()?,
        ),
        _ => return Err(refuse("slicer_invalid", "`items` must be a list of texts.")),
    };
    if let Some(unknown) = named
        .iter()
        .flatten()
        .find(|w| !all.values.iter().any(|v| v.text == **w))
    {
        return Err(refuse(
            "slicer_invalid",
            format!("{} has no button {unknown}.", s.caption),
        ));
    }
    let on = |v: &SlicerValue| named.as_ref().is_none_or(|w| w.contains(&v.text));
    let clear = all.values.iter().all(on) || !all.values.iter().any(on);
    let same = if clear {
        !all.filtered
    } else {
        all.filtered && all.values.iter().all(|v| v.selected == on(v))
    };
    if same {
        return Err(refuse(
            "slicer_no_change",
            "Those buttons are already pressed.",
        ));
    }
    Ok(named.filter(|_| !clear))
}

/// `setSlicerItems`: press the buttons named by `items` (all of them, or none named: no filter).
fn press(host: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let name = arg_name(args)?;
    let s = host.slicer(name).ok_or_else(|| not_found(name))?.clone();
    let wanted = wanted(host, &s, args)?;
    if let Some(link) = s.pivot() {
        return super::pivot_slicers::press(host, link, wanted.as_ref(), args);
    }
    let (index, _, table, col) =
        table_of(AllSheetsRef::Dense(&host.sheets), &s).ok_or_else(|| not_found(name))?;
    let (table_id, buttons_on) = (table.id, table.auto_filter);
    let sheet = index as u32;
    if !buttons_on {
        let at = host.sheets[index]
            .tables
            .iter()
            .position(|t| !t.removed && t.id == table_id)
            .ok_or_else(|| not_found(name))?;
        super::table_design::set_filter_button(host, sheet, at, true)?;
    }
    let criteria = match wanted {
        None => ColumnCriteria::Clear,
        Some(on) => ColumnCriteria::Values {
            blank: on.contains(""),
            values: on.into_iter().filter(|t| !t.is_empty()).collect(),
        },
    };
    super::table_filter::apply_table_filter(host, sheet, table_id, col, criteria)?;
    Ok(sheet)
}

/// What Undo has to keep for `setSlicerItems`: the filter and hidden rows of the sheet its table is on.
pub(crate) fn press_scope(host: &XlsxHost, args: &Value) -> Vec<EditScope> {
    let sheet = arg_name(args)
        .ok()
        .and_then(|n| host.slicer(n))
        .and_then(|s| table_of(AllSheetsRef::Dense(&host.sheets), s))
        .map_or(0, |(index, ..)| index as u32);
    vec![EditScope::Parts {
        sheet,
        parts: vec![
            super::host::TABLE_FILTER_PART.to_owned(),
            super::host::LAYOUT_PART.to_owned(),
        ],
    }]
}

pub fn register_slicer_commands(registry: &mut CommandRegistry) {
    type Run = fn(&mut XlsxHost, &Value) -> Result<u32, EditError>;
    let delete_named: Run = |h, args| {
        let name = arg_name(args)?;
        let id = h.slicer_id(name).ok_or_else(|| not_found(name))?;
        h.slicer(name).ok_or_else(|| not_found(name))?;
        delete(h, id)
    };
    let all: [(&'static str, ChangeKind, Run); 4] = [
        ("insertSlicer", ChangeKind::Other, insert),
        ("setSlicer", ChangeKind::Other, set),
        ("setSlicerItems", ChangeKind::Structure, press),
        ("deleteSlicer", ChangeKind::Other, delete_named),
    ];
    for (name, kind, run) in all {
        registry.register(Command::stub(name, name).with_runner(move |host, args| {
            let host = host_mut(host)?;
            let pivots = host.pivot_log.now().clone();
            let sheet = run(host, args)?;
            // A PivotTable worked out again changes the cells of every sheet it is on.
            if *host.pivot_log.now() != pivots {
                return Ok(ChangeSet::new(ChangeKind::Structure, name)
                    .with_sheet(sheet)
                    .structural());
            }
            Ok(ChangeSet::new(kind, name).with_sheet(sheet))
        }));
    }
}
