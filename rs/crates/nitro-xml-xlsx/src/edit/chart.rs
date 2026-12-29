// SPDX-License-Identifier: MIT
//! Insert Chart (#606): a clustered column / bar / line / pie chart from one range.
//!
//! The chart is held as a small spec ([`InsertedChart`]) on the host. Its `c:chartSpace` (with
//! caches that match the range) is rebuilt from the cells whenever they change, so the painter
//! and the saved part always agree. Save writes the chart part and a two-cell drawing anchor; a
//! chart that was deleted (or undone) is simply not in the list, so none of its parts are written.
//!
//! A chart is held as per-series references ([`ChartRef`]): each series name, the category labels and the values are
//! cells of the chart's own sheet, or `#REF!` once every one of them was deleted (the series stays, as in Excel).
//! Rows and columns inserted or deleted move them ([`super::chart_refs`]). The edit commands change an existing chart:
//! `setChartType`, `setChartLook` (Chart Design: type, title, legend, labels, gridlines, axis titles), `setChartRange` ("Select Data": the layout is read again from the new
//! range), `setChartTitle` and `deleteChart`; each is one undo step. Only charts made by Insert Chart are edited here
//! (the model holds all of such a chart); a chart read from the file is moved with its rows but not edited.
//!
//! Every argument of the commands is checked: a missing or mistyped one is refused with a stable
//! `chart_*` code ([`CHART_REFUSAL_CODES`]), never defaulted.

use std::any::Any;

use nitro_xml_opc::chart::{change_chart, ChartChange, CHART_TYPES};
use nitro_xml_opc::drawingml::EMU_PER_PIXEL;
use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use crate::address::{column_label, format_range, parse_range, MAX_COL, MAX_ROW};
use crate::model::{
    ActiveWorksheet, CellAddress, CellRange, DrawingAnchor, DrawingMarker, DrawingObject,
    DumpCellValue, EditAs,
};
use crate::number_format::js_number_string;
use crate::view::anchors::anchor_to_pixel_box;
use crate::view::metrics::{create_grid_metrics, GridMetrics, GridMetricsOptions};
use crate::write::xml_out::escape_text;

use super::chart_refs::{shift_anchor, SHIFT_REF_UNSUPPORTED};
use super::file_charts::{self, is_file_chart};
use super::host::XlsxHost;
use super::shift::{shift_range, Axis, AxisShift};

/// Prefix of the in-session part name; save maps it to a real `xl/charts/chartN.xml`.
pub const SESSION_PART_PREFIX: &str = "nitro:chart:";
/// Stable refusal tags of the chart commands (the loader surfaces them as `NitroError.code`).
pub const CHART_REFUSAL_CODES: &[&str] = &[
    "chart_bad_argument",
    "chart_bad_range",
    "chart_empty_selection",
    "chart_no_numeric_series",
    "chart_too_large",
    "chart_not_found",
    "chart_not_selected",
    "chart_no_change",
    super::chart_refs::SHIFT_REF_UNSUPPORTED,
    super::chart_refs::SHIFT_ANCHOR_UNSUPPORTED,
];
/// Excel's own limits: 255 series, 32 000 points per series.
const MAX_SERIES: usize = 255;
const MAX_POINTS: u32 = 32_000;
/// Rows and columns kept free below / right of a new chart's top-left when the sheet edge is near.
const DEFAULT_COLS: u32 = 16;
const DEFAULT_ROWS: u32 = 15;
/// A new chart is 5 in by 3 in (480 by 288 px at 96 dpi), as in Excel.
const DEFAULT_CHART_W_PX: i64 = 480;
const DEFAULT_CHART_H_PX: i64 = 288;
const MIN_PX: i64 = 40;

/// The eight resize handles of a selected chart: corners and edge midpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartHandle {
    NorthWest,
    North,
    NorthEast,
    East,
    SouthEast,
    South,
    SouthWest,
    West,
}

impl ChartHandle {
    pub const ALL: [ChartHandle; 8] = [
        Self::NorthWest,
        Self::North,
        Self::NorthEast,
        Self::East,
        Self::SouthEast,
        Self::South,
        Self::SouthWest,
        Self::West,
    ];

    /// Compass name used as the `data-handle` attribute and in the CSS cursor.
    pub fn compass(self) -> &'static str {
        match self {
            Self::NorthWest => "nw",
            Self::North => "n",
            Self::NorthEast => "ne",
            Self::East => "e",
            Self::SouthEast => "se",
            Self::South => "s",
            Self::SouthWest => "sw",
            Self::West => "w",
        }
    }

    fn west(self) -> bool {
        matches!(self, Self::NorthWest | Self::West | Self::SouthWest)
    }

    fn east(self) -> bool {
        matches!(self, Self::NorthEast | Self::East | Self::SouthEast)
    }

    fn north(self) -> bool {
        matches!(self, Self::NorthWest | Self::North | Self::NorthEast)
    }

    fn south(self) -> bool {
        matches!(self, Self::SouthWest | Self::South | Self::SouthEast)
    }

    pub fn is_corner(self) -> bool {
        (self.west() || self.east()) && (self.north() || self.south())
    }

    /// Where the handle sits on a box `(x, y, w, h)`.
    pub fn center(self, (x, y, w, h): (i64, i64, i64, i64)) -> (i64, i64) {
        let cx = if self.west() {
            x
        } else if self.east() {
            x + w
        } else {
            x + w / 2
        };
        let cy = if self.north() {
            y
        } else if self.south() {
            y + h
        } else {
            y + h / 2
        };
        (cx, cy)
    }
}

/// The box `(x, y, w, h)` after dragging `handle` by `(dx, dy)`: the edges of the handle move, the opposite ones stay.
/// A box never gets smaller than the minimum or crosses the sheet's top-left edge. On a corner, `keep_aspect` keeps
/// the starting width : height ratio, anchored at the opposite corner.
pub fn resized_box(
    orig: (i64, i64, i64, i64),
    handle: ChartHandle,
    (dx, dy): (i64, i64),
    keep_aspect: bool,
) -> (i64, i64, i64, i64) {
    let (x, y, w, h) = orig;
    let (w, h) = (w.max(1), h.max(1));
    let (mut l, mut t, mut r, mut b) = (x, y, x + w, y + h);
    if handle.west() {
        l = (l + dx).max(0).min(r - MIN_PX);
    }
    if handle.east() {
        r = (r + dx).max(l + MIN_PX);
    }
    if handle.north() {
        t = (t + dy).max(0).min(b - MIN_PX);
    }
    if handle.south() {
        b = (b + dy).max(t + MIN_PX);
    }
    if keep_aspect && handle.is_corner() {
        let wanted = ((r - l) as f64 / w as f64).max((b - t) as f64 / h as f64);
        let mut room = f64::INFINITY;
        if handle.west() {
            room = room.min(r as f64 / w as f64);
        }
        if handle.north() {
            room = room.min(b as f64 / h as f64);
        }
        let least = MIN_PX as f64 / w.min(h) as f64;
        let scale = wanted.min(room).max(least);
        let (nw, nh) = (
            (w as f64 * scale).round() as i64,
            (h as f64 * scale).round() as i64,
        );
        if handle.west() {
            l = r - nw;
        } else {
            r = l + nw;
        }
        if handle.north() {
            t = b - nh;
        } else {
            b = t + nh;
        }
    }
    (l, t, r - l, b - t)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartKind {
    Column,
    Bar,
    Line,
    Pie,
    /// Any other of [`CHART_TYPES`]: written as the plain type it comes from, then changed to this one.
    Styled(&'static str),
}

impl ChartKind {
    /// The plain type this module writes.
    fn base(self) -> Self {
        match self {
            Self::Styled("doughnut") => Self::Pie,
            Self::Styled(k) if k.starts_with("bar") => Self::Bar,
            Self::Styled(k) if k.starts_with("line") => Self::Line,
            Self::Styled(_) => Self::Column,
            plain => plain,
        }
    }

    fn is_scatter(self) -> bool {
        matches!(self, Self::Styled(k) if k.starts_with("scatter"))
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Styled(k) => k,
            Self::Column => "column",
            Self::Bar => "bar",
            Self::Line => "line",
            Self::Pie => "pie",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "column" => Self::Column,
            "bar" => Self::Bar,
            "line" => Self::Line,
            "pie" => Self::Pie,
            other => Self::Styled(CHART_TYPES.iter().find(|k| **k == other)?),
        })
    }
}

/// One end of a series formula: cells on the chart's sheet, or `#REF!` once every one of them was deleted (Excel
/// keeps the series and shows the error in its formula).
#[derive(Debug, Clone, PartialEq)]
pub enum ChartRef {
    At(CellRange),
    /// Cells of another sheet, by its sheet id: they were cut from the chart's sheet and pasted there.
    On(u32, CellRange),
    Lost,
}

impl ChartRef {
    fn json(&self) -> Value {
        match self {
            Self::At(r) => json!(format_range(r)),
            Self::On(id, r) => json!(format!("{id}!{}", format_range(r))),
            Self::Lost => json!(LOST_REF),
        }
    }

    fn from_json(v: &Value, what: &str) -> Result<Self, String> {
        let text = v
            .as_str()
            .ok_or_else(|| format!("chart snapshot {what} is not text"))?;
        if text == LOST_REF {
            return Ok(Self::Lost);
        }
        let read = match text.split_once('!') {
            None => parse_range(text).map(Self::At),
            Some((id, cells)) => id
                .parse()
                .ok()
                .zip(parse_range(cells))
                .map(|(id, range)| Self::On(id, range)),
        };
        read.ok_or_else(|| format!("chart snapshot {what} range is unreadable"))
    }
}

const LOST_REF: &str = "#REF!";

fn opt_ref_json(r: &Option<ChartRef>) -> Value {
    r.as_ref().map_or(Value::Null, ChartRef::json)
}

fn opt_ref_from(v: &Value, what: &str) -> Result<Option<ChartRef>, String> {
    match v {
        Value::Null => Ok(None),
        v => ChartRef::from_json(v, what).map(Some),
    }
}

/// One plotted series: the cell holding its name (none: "SeriesN") and the cells holding its values.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartSeries {
    pub name: Option<ChartRef>,
    pub values: ChartRef,
}

/// A chart made by Insert Chart in this session.
#[derive(Debug, Clone, PartialEq)]
pub struct InsertedChart {
    pub id: u32,
    /// Stable id of the sheet the chart sits on (an index would shift when sheets move). Its data is on this sheet too.
    pub sheet_id: u32,
    pub kind: ChartKind,
    /// Chart Design's legend, data labels, gridlines and axis titles.
    pub look: ChartChange,
    /// Title text; `None` shows no title.
    pub title: Option<String>,
    /// The title is still the one Insert Chart made from the range, so changing the range renames it.
    pub title_auto: bool,
    /// Category labels (the first series' `c:cat`), when the data had a label column.
    pub cat: Option<ChartRef>,
    pub series: Vec<ChartSeries>,
    pub anchor: DrawingAnchor,
}

fn marker_json(m: &DrawingMarker) -> Value {
    json!([m.row, m.col, m.row_offset, m.col_offset])
}

fn marker_from(v: &Value) -> Result<DrawingMarker, String> {
    let bad = || format!("bad chart anchor marker {v}");
    let a = v.as_array().ok_or_else(bad)?;
    let int = |i: usize| a.get(i).and_then(Value::as_i64).ok_or_else(bad);
    Ok(DrawingMarker {
        row: u32::try_from(int(0)?).map_err(|_| bad())?,
        col: u32::try_from(int(1)?).map_err(|_| bad())?,
        row_offset: int(2)?,
        col_offset: int(3)?,
    })
}

fn edit_as_str(e: EditAs) -> &'static str {
    match e {
        EditAs::TwoCell => "twoCell",
        EditAs::OneCell => "oneCell",
        EditAs::Absolute => "absolute",
        EditAs::Unrecognised => "unrecognised",
    }
}

/// A drawing anchor as snapshot JSON (the undo snapshot keeps the anchors of charts loaded from the file).
pub fn anchor_to_json(a: &DrawingAnchor) -> Value {
    json!({
        "from": marker_json(&a.from),
        "to": a.to.as_ref().map(marker_json),
        "ext": a.ext.map(|(x, y)| json!([x, y])),
        "editAs": edit_as_str(a.edit_as),
    })
}

pub fn anchor_from_json(v: &Value) -> Result<DrawingAnchor, String> {
    let field = |k: &str| v.get(k).ok_or_else(|| format!("anchor snapshot lacks {k}"));
    let ext = match field("ext")? {
        Value::Null => None,
        e => {
            let pair = e.as_array().filter(|a| a.len() == 2);
            let n = |i: usize| pair.and_then(|a| a[i].as_i64());
            Some((
                n(0).ok_or("anchor snapshot ext is unreadable")?,
                n(1).ok_or("anchor snapshot ext is unreadable")?,
            ))
        }
    };
    Ok(DrawingAnchor {
        from: marker_from(field("from")?)?,
        to: match field("to")? {
            Value::Null => None,
            m => Some(marker_from(m)?),
        },
        ext,
        edit_as: field("editAs")?
            .as_str()
            .and_then(|t| {
                if t == "unrecognised" {
                    Some(EditAs::Unrecognised)
                } else {
                    EditAs::parse(t)
                }
            })
            .ok_or("anchor snapshot editAs is unknown")?,
    })
}

/// Rows `r0..=r1` of one column (or any block) as a chart reference.
fn block(r0: u32, r1: u32, c0: u32, c1: u32) -> ChartRef {
    ChartRef::At(CellRange {
        start: CellAddress { row: r0, col: c0 },
        end: CellAddress { row: r1, col: c1 },
    })
}

/// The cells a [`Layout`] of `range` plots: `(categories, series)`.
fn refs_for(range: &CellRange, layout: &Layout) -> (Option<ChartRef>, Vec<ChartSeries>) {
    let (p0, p1, s0) = if layout.by_rows {
        (range.start.col, range.end.col, range.start.row)
    } else {
        (range.start.row, range.end.row, range.start.col)
    };
    // Points `a..=b` of the series (or the categories) in line `at`.
    let line = |a: u32, b: u32, at: u32| {
        if layout.by_rows {
            block(at, at, a, b)
        } else {
            block(a, b, at, at)
        }
    };
    let body0 = p0 + u32::from(layout.names);
    let cat = layout.cats.then(|| line(body0, p1, s0));
    let series = layout
        .series
        .iter()
        .map(|&at| ChartSeries {
            name: layout.names.then(|| line(p0, p0, at)),
            values: line(body0, p1, at),
        })
        .collect();
    (cat, series)
}

/// What Excel titles a chart with before anyone edits the title: one series with a header cell uses that cell's text
/// (the series name); several series, or no header text, use the placeholder "Chart Title" (newer Excel shows the
/// placeholder for several series, older Excel shows no title; this editor always shows one the person can rename).
/// A header Excel could not hold as a title (over 255 characters or with a control character) also gets the placeholder.
fn auto_title(sheet: &ActiveWorksheet, series: &[ChartSeries]) -> String {
    const PLACEHOLDER: &str = "Chart Title";
    let [only] = series else {
        return PLACEHOLDER.to_owned();
    };
    let Some(ChartRef::At(name)) = &only.name else {
        return PLACEHOLDER.to_owned();
    };
    match text_at(sheet, name.start.row, name.start.col) {
        Some(t)
            if !t.is_empty()
                && t.chars().count() <= MAX_TITLE_CHARS
                && !t.chars().any(|c| c.is_control() && c != '\n') =>
        {
            t
        }
        _ => PLACEHOLDER.to_owned(),
    }
}

impl InsertedChart {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id, "sheetId": self.sheet_id, "kind": self.kind.as_str(),
            "title": self.title, "titleAuto": self.title_auto, "look": self.look,
            "cat": opt_ref_json(&self.cat),
            "series": self.series.iter().map(|s| json!({
                "name": opt_ref_json(&s.name), "values": s.values.json(),
            })).collect::<Vec<_>>(),
            "range": self.source_range().map(|r| format_range(&r)),
            "from": marker_json(&self.anchor.from),
            "to": self.anchor.to.as_ref().map(marker_json),
            "editAs": edit_as_str(self.anchor.edit_as),
        })
    }

    pub fn from_json(v: &Value) -> Result<Self, String> {
        let field = |k: &str| v.get(k).ok_or_else(|| format!("chart snapshot lacks {k}"));
        let uint = |k: &str| {
            field(k)?
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| format!("chart snapshot {k} is not a number"))
        };
        let kind = field("kind")?
            .as_str()
            .and_then(ChartKind::parse)
            .ok_or("chart snapshot kind is unknown")?;
        let title = match field("title")? {
            Value::Null => None,
            Value::String(t) => Some(t.clone()),
            _ => return Err("chart snapshot title is not text".into()),
        };
        let title_auto = field("titleAuto")?
            .as_bool()
            .ok_or("chart snapshot titleAuto is not a boolean")?;
        let series = field("series")?
            .as_array()
            .ok_or("chart snapshot series is not a list")?
            .iter()
            .map(|s| {
                Ok(ChartSeries {
                    name: opt_ref_from(
                        s.get("name").ok_or("chart series lacks name")?,
                        "series name",
                    )?,
                    values: ChartRef::from_json(
                        s.get("values").ok_or("chart series lacks values")?,
                        "series values",
                    )?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let to = match field("to")? {
            Value::Null => None,
            m => Some(marker_from(m)?),
        };
        let edit_as = field("editAs")?
            .as_str()
            .and_then(EditAs::parse)
            .ok_or("chart snapshot editAs is unknown")?;
        Ok(Self {
            id: uint("id")?,
            sheet_id: uint("sheetId")?,
            kind,
            look: match v.get("look") {
                Some(look) => ChartChange::from_args(look)?,
                None => ChartChange::default(),
            },
            title,
            title_auto,
            cat: opt_ref_from(field("cat")?, "categories")?,
            series,
            anchor: DrawingAnchor {
                from: marker_from(field("from")?)?,
                to,
                ext: None,
                edit_as,
            },
        })
    }

    /// The box around every cell of its own sheet the chart still reads (what "Select Data" shows); `None` when it
    /// reads none.
    pub fn source_range(&self) -> Option<CellRange> {
        let refs = self.cat.iter().chain(
            self.series
                .iter()
                .flat_map(|s| s.name.iter().chain([&s.values])),
        );
        refs.filter_map(|r| match r {
            ChartRef::At(range) => Some(range),
            ChartRef::On(..) | ChartRef::Lost => None,
        })
        .fold(None, |acc: Option<CellRange>, r| {
            Some(match acc {
                None => r.clone(),
                Some(a) => CellRange {
                    start: CellAddress {
                        row: a.start.row.min(r.start.row),
                        col: a.start.col.min(r.start.col),
                    },
                    end: CellAddress {
                        row: a.end.row.max(r.end.row),
                        col: a.end.col.max(r.end.col),
                    },
                },
            })
        })
    }

    pub fn session_part(&self) -> String {
        format!("{SESSION_PART_PREFIX}{}", self.id)
    }

    pub fn display_name(&self) -> String {
        format!("Chart {}", self.id)
    }

    /// This chart after a row / column insert or delete (or Insert / Delete Cells when `band` is set).
    /// `sheet` is the id of the sheet whose cells move.
    pub fn shifted(
        &self,
        sheet: u32,
        shift: &AxisShift,
        band: Option<(u32, u32)>,
    ) -> Result<Self, EditError> {
        let mut next = self.clone();
        let own = self.sheet_id == sheet;
        let mv = |r: &ChartRef| match r {
            ChartRef::At(range) if own => shift_ref(range, shift, band),
            ChartRef::On(id, range) if *id == sheet => Ok(match shift_ref(range, shift, band)? {
                ChartRef::At(moved) => ChartRef::On(*id, moved),
                lost => lost,
            }),
            _ => Ok(r.clone()),
        };
        next.cat = self.cat.as_ref().map(mv).transpose()?;
        for (s, old) in next.series.iter_mut().zip(&self.series) {
            s.name = old.name.as_ref().map(mv).transpose()?;
            s.values = mv(&old.values)?;
        }
        if own {
            next.anchor = shift_anchor(&self.anchor, shift, band)?;
        }
        Ok(next)
    }
}

/// A series range after the shift: smaller, bigger or `#REF!` as Excel moves it.
fn shift_ref(
    range: &CellRange,
    shift: &AxisShift,
    band: Option<(u32, u32)>,
) -> Result<ChartRef, EditError> {
    if let Some((b0, b1)) = band {
        let (line_end, x0, x1) = match shift.axis {
            Axis::Row => (range.end.row, range.start.col, range.end.col),
            Axis::Col => (range.end.col, range.start.row, range.end.row),
        };
        if line_end >= shift.at {
            if x1 < b0 || x0 > b1 {
                return Ok(ChartRef::At(range.clone()));
            }
            if x0 < b0 || x1 > b1 {
                return Err(EditError::refused(
                    SHIFT_REF_UNSUPPORTED,
                    format!(
                        "You can't {} cells here: a chart's data ({}) reaches past the cells being moved, so it could not follow them.",
                        if shift.count > 0 { "insert" } else { "delete" },
                        format_range(range)
                    ),
                ));
            }
        }
    }
    Ok(shift_range(range, shift).map_or(ChartRef::Lost, ChartRef::At))
}

fn value_at(sheet: &ActiveWorksheet, row: u32, col: u32) -> &DumpCellValue {
    static NULL: DumpCellValue = DumpCellValue::Null;
    sheet
        .find_cell_pos(row, col)
        .map_or(&NULL, |i| &sheet.cells[i].value)
}

pub(super) fn number_at(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<f64> {
    match value_at(sheet, row, col) {
        DumpCellValue::Number(n) => Some(*n),
        DumpCellValue::NumberRaw(s) => s.parse().ok(),
        _ => None,
    }
}

pub(super) fn text_at(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<String> {
    match value_at(sheet, row, col) {
        DumpCellValue::Null => None,
        DumpCellValue::Number(n) => Some(js_number_string(*n)),
        DumpCellValue::NumberRaw(s) | DumpCellValue::String(s) | DumpCellValue::Error(s) => {
            Some(s.to_string())
        }
        DumpCellValue::Bool(b) => Some(if *b { "TRUE" } else { "FALSE" }.into()),
    }
}

fn is_text(sheet: &ActiveWorksheet, row: u32, col: u32) -> bool {
    matches!(value_at(sheet, row, col), DumpCellValue::String(s) if !s.is_empty())
}

fn is_filled(sheet: &ActiveWorksheet, row: u32, col: u32) -> bool {
    match value_at(sheet, row, col) {
        DumpCellValue::Null => false,
        DumpCellValue::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// One cell selected: grow to the block of connected non-empty cells (Excel's current region).
/// The box grows while any cell on the ring around it is filled.
pub fn current_region(sheet: &ActiveWorksheet, at: &CellAddress) -> CellRange {
    crate::render::grow_region(
        *at,
        |row, from, to| (from..=to).any(|c| is_filled(sheet, row, c)),
        |col, from, to| (from..=to).any(|r| is_filled(sheet, r, col)),
    )
}

/// How a range is laid out as series and categories.
#[derive(Debug, PartialEq)]
pub struct Layout {
    /// Each series is a row; else a column.
    pub by_rows: bool,
    /// The first cell of each series names it.
    pub names: bool,
    /// The first line holds the categories.
    pub cats: bool,
    /// The rows (or columns) that are series.
    pub series: Vec<u32>,
}

/// As Excel does: the longer side of the range is the axis, so a table with a year in each column has a series in each row.
fn wide(range: &CellRange) -> bool {
    range.end.col - range.start.col > range.end.row - range.start.row
}

/// Decide the series/category layout of `range`, or refuse with the reason it cannot be charted. `by_rows` says which way
/// the series run; `None` leaves it to the shape of the range.
pub fn resolve_layout(
    sheet: &ActiveWorksheet,
    range: &CellRange,
    by_rows: Option<bool>,
) -> Result<Layout, EditError> {
    let (r0, r1, c0, c1) = (
        range.start.row,
        range.end.row,
        range.start.col,
        range.end.col,
    );
    if !(r0..=r1).any(|r| (c0..=c1).any(|c| is_filled(sheet, r, c))) {
        return Err(EditError::refused(
            "chart_empty_selection",
            "Select the cells to chart first; the selection is empty.",
        ));
    }
    let Some(by_rows) = by_rows else {
        // The shape decides, unless nothing can be plotted that way.
        let first = resolve_layout(sheet, range, Some(wide(range)));
        return match first {
            Err(e) if wide(range) => resolve_layout(sheet, range, Some(false)).map_err(|_| e),
            other => other,
        };
    };
    // Points run along the series, `at` tells the series apart.
    let cell = |point: u32, at: u32| if by_rows { (at, point) } else { (point, at) };
    let (p0, p1, s0, s1) = if by_rows {
        (c0, c1, r0, r1)
    } else {
        (r0, r1, c0, c1)
    };
    let number = |point: u32, at: u32| {
        let (r, c) = cell(point, at);
        number_at(sheet, r, c).is_some()
    };
    let text = |point: u32, at: u32| {
        let (r, c) = cell(point, at);
        is_text(sheet, r, c)
    };
    let line_has_number = |from: u32, at: u32| (from..=p1).any(|p| number(p, at));
    let point_has_number = |p: u32| (s0..=s1).any(|at| number(p, at));
    // Nothing in the corner: what is beside it and under it are labels, years and other numbers too.
    let corner = p1 > p0
        && s1 > s0
        && !is_filled(sheet, r0, c0)
        && (s0 + 1..=s1).any(|at| is_filled(sheet, cell(p0, at).0, cell(p0, at).1))
        && (p0 + 1..=p1).any(|p| is_filled(sheet, cell(p, s0).0, cell(p, s0).1))
        && (s0 + 1..=s1).any(|at| line_has_number(p0 + 1, at));
    let names = corner
        || p1 > p0
            && !point_has_number(p0)
            && (s0..=s1).any(|at| text(p0, at))
            && (p0 + 1..=p1).any(point_has_number);
    let body0 = p0 + u32::from(names);
    let cats =
        corner || s1 > s0 && !line_has_number(body0, s0) && (body0..=p1).any(|p| text(p, s0));
    let series: Vec<u32> = (s0 + u32::from(cats)..=s1)
        .filter(|&at| line_has_number(body0, at))
        .collect();
    if series.is_empty() {
        return Err(EditError::refused(
            "chart_no_numeric_series",
            "The selection has no numbers to chart; select a range with at least one column of numbers.",
        ));
    }
    if series.len() > MAX_SERIES || p1 - body0 + 1 > MAX_POINTS {
        return Err(EditError::refused(
            "chart_too_large",
            "The selection is too large to chart (255 series, 32,000 points).",
        ));
    }
    Ok(Layout {
        by_rows,
        names,
        cats,
        series,
    })
}

pub(super) fn quote_sheet(name: &str) -> String {
    let plain = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    if plain {
        name.to_owned()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

fn abs_ref(sheet: &str, range: &CellRange) -> String {
    let (r0, c0, r1, c1) = (
        range.start.row,
        range.start.col,
        range.end.row,
        range.end.col,
    );
    let a = |r: u32, c: u32| format!("${}${}", column_label(c), r + 1);
    if (r0, c0) == (r1, c1) {
        format!("{}!{}", quote_sheet(sheet), a(r0, c0))
    } else {
        format!("{}!{}:{}", quote_sheet(sheet), a(r0, c0), a(r1, c1))
    }
}

/// `sheet` is the name of the sheet `r` is on.
pub(super) fn ref_formula(sheet: &str, r: &ChartRef) -> String {
    match r {
        ChartRef::At(range) | ChartRef::On(_, range) => abs_ref(sheet, range),
        ChartRef::Lost => format!("{}!{LOST_REF}", quote_sheet(sheet)),
    }
}

/// The cells of `r` in reading order (none once the reference is lost).
pub(super) fn cells_of(r: &ChartRef) -> Vec<(u32, u32)> {
    match r {
        ChartRef::Lost => Vec::new(),
        ChartRef::At(range) | ChartRef::On(_, range) => (range.start.row..=range.end.row)
            .flat_map(|row| (range.start.col..=range.end.col).map(move |col| (row, col)))
            .collect(),
    }
}

/// The sheets a chart made this session reads: its own and, for cells cut to another sheet, that one.
#[derive(Clone, Copy)]
struct Sources<'a> {
    sheets: &'a [ActiveWorksheet],
    own: &'a ActiveWorksheet,
}

impl<'a> Sources<'a> {
    /// The sheet `r` is on, with the cells of it that `r` names in reading order; none once they are gone.
    fn cells(&self, r: &ChartRef) -> (&'a ActiveWorksheet, Vec<(u32, u32)>) {
        match r {
            ChartRef::On(id, _) => match self.sheets.iter().find(|s| s.sheet_id == *id) {
                Some(sheet) => (sheet, cells_of(r)),
                None => (self.own, Vec::new()),
            },
            _ => (self.own, cells_of(r)),
        }
    }

    fn formula(&self, r: &ChartRef) -> String {
        match r {
            ChartRef::On(id, _) => match self.sheets.iter().find(|s| s.sheet_id == *id) {
                Some(sheet) => ref_formula(&sheet.name, r),
                // Its sheet was deleted.
                None => LOST_REF.to_owned(),
            },
            _ => ref_formula(&self.own.name, r),
        }
    }
}

fn str_cache(from: Sources, r: &ChartRef) -> String {
    let (sheet, cells) = from.cells(r);
    let mut pts = String::new();
    for (i, &(row, col)) in cells.iter().enumerate() {
        if let Some(t) = text_at(sheet, row, col) {
            pts.push_str(&format!(
                "<c:pt idx=\"{i}\"><c:v>{}</c:v></c:pt>",
                escape_text(&t)
            ));
        }
    }
    format!(
        "<c:strRef><c:f>{}</c:f><c:strCache><c:ptCount val=\"{}\"/>{pts}</c:strCache></c:strRef>",
        escape_text(&from.formula(r)),
        cells.len()
    )
}

fn num_cache(from: Sources, r: &ChartRef) -> String {
    let (sheet, cells) = from.cells(r);
    let mut pts = String::new();
    for (i, &(row, col)) in cells.iter().enumerate() {
        if let Some(v) = number_at(sheet, row, col) {
            pts.push_str(&format!(
                "<c:pt idx=\"{i}\"><c:v>{}</c:v></c:pt>",
                js_number_string(v)
            ));
        }
    }
    format!(
        "<c:numRef><c:f>{}</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val=\"{}\"/>{pts}</c:numCache></c:numRef>",
        escape_text(&from.formula(r)),
        cells.len()
    )
}

fn accent(i: u32) -> String {
    format!(
        "<a:solidFill><a:schemeClr val=\"accent{}\"/></a:solidFill>",
        i % 6 + 1
    )
}

const NS: &str = "xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
const AX_CAT: u32 = 500_000_001;
const AX_VAL: u32 = 500_000_002;

/// `c:chartSpace` for `chart`, with caches read from the cells. `own` is the sheet the chart is on, one of `sheets`.
pub fn chart_space_xml(
    sheets: &[ActiveWorksheet],
    own: &ActiveWorksheet,
    chart: &InsertedChart,
) -> String {
    let base = chart.kind.base();
    let plain = plain_space_xml(Sources { sheets, own }, chart, base);
    let change = ChartChange {
        kind: (base != chart.kind).then(|| chart.kind.as_str().to_owned()),
        ..chart.look.clone()
    };
    if change.is_empty() {
        return plain;
    }
    change_chart(&plain, &change).unwrap_or(plain)
}

/// The chart as one of the plain types, its title included.
fn plain_space_xml(from: Sources, chart: &InsertedChart, kind: ChartKind) -> String {
    // A scatter chart takes its X values from the first column: the labels when they are numbers, else the first series.
    let numbers = |r: &ChartRef| {
        let (sheet, cells) = from.cells(r);
        !cells.is_empty()
            && cells
                .iter()
                .all(|&(row, col)| number_at(sheet, row, col).is_some())
    };
    let scatter = chart.kind.is_scatter();
    let first_is_x = scatter && chart.cat.is_none() && chart.series.len() > 1;
    let cat_ref = if first_is_x {
        chart.series.first().map(|s| &s.values)
    } else {
        chart.cat.as_ref()
    };
    let cat_xml = cat_ref.map_or_else(String::new, |c| {
        let cache = if scatter && numbers(c) {
            num_cache(from, c)
        } else {
            str_cache(from, c)
        };
        format!("<c:cat>{cache}</c:cat>")
    });
    // A pie shows one series: the first.
    let shown = if kind == ChartKind::Pie {
        &chart.series[..chart.series.len().min(1)]
    } else {
        &chart.series[usize::from(first_is_x)..]
    };
    let mut sers = String::new();
    for (n, series) in (0u32..).zip(shown) {
        let tx = match &series.name {
            Some(name) => format!("<c:tx>{}</c:tx>", str_cache(from, name)),
            None => format!("<c:tx><c:v>Series{}</c:v></c:tx>", n + 1),
        };
        let cat = &cat_xml;
        let val = format!("<c:val>{}</c:val>", num_cache(from, &series.values));
        sers.push_str(&format!(
            "<c:ser><c:idx val=\"{n}\"/><c:order val=\"{n}\"/>{tx}"
        ));
        match kind {
            ChartKind::Column | ChartKind::Bar => sers.push_str(&format!(
                "<c:spPr>{}</c:spPr><c:invertIfNegative val=\"0\"/>{cat}{val}",
                accent(n)
            )),
            ChartKind::Line | ChartKind::Styled(_) => sers.push_str(&format!(
                "<c:spPr><a:ln w=\"28575\" cap=\"rnd\">{}<a:round/></a:ln></c:spPr><c:marker><c:symbol val=\"circle\"/><c:size val=\"5\"/><c:spPr>{}</c:spPr></c:marker>{cat}{val}<c:smooth val=\"0\"/>",
                accent(n),
                accent(n)
            )),
            ChartKind::Pie => {
                sers.push_str("<c:spPr><a:ln w=\"19050\"><a:solidFill><a:schemeClr val=\"lt1\"/></a:solidFill></a:ln></c:spPr>");
                for i in 0..cells_of(&series.values).len() as u32 {
                    sers.push_str(&format!(
                        "<c:dPt><c:idx val=\"{i}\"/><c:bubble3D val=\"0\"/><c:spPr>{}</c:spPr></c:dPt>",
                        accent(i)
                    ));
                }
                sers.push_str(&format!("{cat}{val}"));
            }
        }
        sers.push_str("</c:ser>");
    }
    let (title_xml, title_deleted) = match &chart.title {
        Some(t) => (
            format!(
                "<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>{}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title>",
                escape_text(t)
            ),
            0,
        ),
        None => (String::new(), 1),
    };
    let axes = format!("<c:axId val=\"{AX_CAT}\"/><c:axId val=\"{AX_VAL}\"/>");
    let plot = match kind {
        ChartKind::Column | ChartKind::Bar => format!(
            "<c:barChart><c:barDir val=\"{}\"/><c:grouping val=\"clustered\"/><c:varyColors val=\"0\"/>{sers}<c:gapWidth val=\"150\"/>{axes}</c:barChart>",
            if kind == ChartKind::Bar { "bar" } else { "col" }
        ),
        ChartKind::Line | ChartKind::Styled(_) => format!(
            "<c:lineChart><c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>{sers}<c:marker val=\"1\"/>{axes}</c:lineChart>"
        ),
        ChartKind::Pie => format!(
            "<c:pieChart><c:varyColors val=\"1\"/>{sers}<c:firstSliceAng val=\"0\"/></c:pieChart>"
        ),
    };
    let axis_xml = if kind == ChartKind::Pie {
        String::new()
    } else {
        let (cat_pos, val_pos) = if kind == ChartKind::Bar {
            ("l", "b")
        } else {
            ("b", "l")
        };
        format!(
            "<c:catAx><c:axId val=\"{AX_CAT}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{cat_pos}\"/><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"none\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"{AX_VAL}\"/><c:crosses val=\"autoZero\"/><c:auto val=\"1\"/><c:lblAlgn val=\"ctr\"/><c:lblOffset val=\"100\"/><c:noMultiLvlLbl val=\"0\"/></c:catAx><c:valAx><c:axId val=\"{AX_VAL}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{val_pos}\"/><c:majorGridlines/><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"none\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"{AX_CAT}\"/><c:crosses val=\"autoZero\"/><c:crossBetween val=\"between\"/></c:valAx>"
        )
    };
    // Excel's default: a chart of one series has no legend (the title names the series); a pie, whose legend lists its
    // slices, and a chart of several series keep one on the right.
    let legend_xml = if kind == ChartKind::Pie || shown.len() > 1 {
        "<c:legend><c:legendPos val=\"r\"/><c:overlay val=\"0\"/></c:legend>"
    } else {
        ""
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<c:chartSpace {NS}><c:date1904 val=\"0\"/><c:roundedCorners val=\"0\"/><c:chart>{title_xml}<c:autoTitleDeleted val=\"{title_deleted}\"/><c:plotArea><c:layout/>{plot}{axis_xml}</c:plotArea>{legend_xml}<c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"gap\"/></c:chart></c:chartSpace>"
    )
}

/// Marker for a plane point (pixels at 100% zoom).
fn marker_at(metrics: &GridMetrics, x: i64, y: i64) -> DrawingMarker {
    let x = x.max(0);
    let y = y.max(0);
    let col = metrics.col_at(x as i32);
    let row = metrics.row_at(y as i32);
    DrawingMarker {
        row,
        col,
        row_offset: (y - i64::from(metrics.row_top(row))).max(0) * EMU_PER_PIXEL,
        col_offset: (x - i64::from(metrics.col_left(col))).max(0) * EMU_PER_PIXEL,
    }
}

pub fn metrics_100(sheet: &ActiveWorksheet) -> GridMetrics {
    create_grid_metrics(
        sheet,
        GridMetricsOptions {
            zoom: Some(100.0),
            ..GridMetricsOptions::default()
        },
    )
}

/// Anchor of a plane rectangle `(x, y, w, h)` in pixels at 100% zoom.
pub fn anchor_for_box(sheet: &ActiveWorksheet, x: i64, y: i64, w: i64, h: i64) -> DrawingAnchor {
    let m = metrics_100(sheet);
    let w = w.max(MIN_PX);
    let h = h.max(MIN_PX);
    DrawingAnchor {
        from: marker_at(&m, x, y),
        to: Some(marker_at(&m, x + w, y + h)),
        ext: None,
        edit_as: EditAs::TwoCell,
    }
}

/// Where a new chart of 5 in by 3 in goes. Beside its source (one blank column after the source's last column, level
/// with its top row) when that whole box is inside the visible scrolling area `view` `(x, y, w, h)`; otherwise centred
/// in the visible area, clamped so it is fully visible and never above row 1 or left of column A. Whether it covers
/// data does not matter. With no `view` (no window, as in a script) it goes beside its source.
fn default_anchor(
    sheet: &ActiveWorksheet,
    range: &CellRange,
    view: Option<(i64, i64, i64, i64)>,
) -> DrawingAnchor {
    let metrics = metrics_100(sheet);
    let top = range.start.row.min(MAX_ROW - DEFAULT_ROWS);
    let col = (range.end.col + 2).min(MAX_COL - DEFAULT_COLS);
    let beside = (
        i64::from(metrics.col_left(col)),
        i64::from(metrics.row_top(top)),
    );
    let (x, y) = match view {
        None => beside,
        Some((vx, vy, vw, vh)) => {
            let fits = beside.0 >= vx
                && beside.1 >= vy
                && beside.0 + DEFAULT_CHART_W_PX <= vx + vw
                && beside.1 + DEFAULT_CHART_H_PX <= vy + vh;
            if fits {
                beside
            } else {
                let centre = |start: i64, len: i64, size: i64| {
                    (start + (len - size) / 2)
                        .min(start + len - size)
                        .max(start)
                        .max(0)
                };
                (
                    centre(vx, vw, DEFAULT_CHART_W_PX),
                    centre(vy, vh, DEFAULT_CHART_H_PX),
                )
            }
        }
    };
    anchor_for_box(sheet, x, y, DEFAULT_CHART_W_PX, DEFAULT_CHART_H_PX)
}

impl XlsxHost {
    /// Index of the sheet with `sheet_id`, or `None` once it is deleted.
    pub fn sheet_index_by_id(&self, sheet_id: u32) -> Option<usize> {
        self.sheets.iter().position(|s| s.sheet_id == sheet_id)
    }

    /// Rebuild the painter's chart drawings from the specs and the current cell values.
    pub fn refresh_charts(&mut self) {
        let is_session = |d: &DrawingObject| matches!(d, DrawingObject::Chart { part_name, .. } if part_name.starts_with(SESSION_PART_PREFIX));
        if self.charts.is_empty()
            && !self
                .sheets
                .iter()
                .any(|s| s.drawings.iter().any(is_session))
        {
            return;
        }
        for sheet in &mut self.sheets {
            sheet.drawings.retain(|d| !is_session(d));
        }
        for chart in &self.charts {
            let Some(index) = self
                .sheets
                .iter()
                .position(|s| s.sheet_id == chart.sheet_id)
            else {
                continue;
            };
            let xml = chart_space_xml(&self.sheets, &self.sheets[index], chart);
            self.sheets[index].drawings.push(DrawingObject::Chart {
                anchor: chart.anchor.clone(),
                part_name: chart.session_part(),
                name: Some(chart.display_name()),
                chart_xml: xml,
                axis_font_size_pt: None,
                legend_font_size_pt: None,
                title_font_size_pt: None,
            });
        }
    }

    pub fn chart_box_px(&self, chart: &InsertedChart) -> Option<(i64, i64, i64, i64)> {
        let sheet = self.sheets.get(self.sheet_index_by_id(chart.sheet_id)?)?;
        let b = anchor_to_pixel_box(&chart.anchor, &metrics_100(sheet));
        Some((b.x.into(), b.y.into(), b.w.into(), b.h.into()))
    }
}

fn host_mut(host: &mut dyn Any) -> Result<&mut XlsxHost, EditError> {
    host.downcast_mut::<XlsxHost>()
        .ok_or_else(|| EditError::Other {
            message: "expected XlsxHost".into(),
        })
}

fn bad_arg(command: &str, message: impl std::fmt::Display) -> EditError {
    EditError::refused("chart_bad_argument", format!("{command}: {message}"))
}

fn arg_u32(command: &str, args: &Value, key: &str) -> Result<u32, EditError> {
    args.get(key)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| {
            bad_arg(
                command,
                format!("`{key}` is required and must be a whole number"),
            )
        })
}

fn arg_str<'a>(command: &str, args: &'a Value, key: &str) -> Result<&'a str, EditError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| bad_arg(command, format!("`{key}` is required and must be a string")))
}

fn arg_px(command: &str, args: &Value, key: &str) -> Result<i64, EditError> {
    args.get(key)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && v.abs() < 1e9)
        .map(|v| v.round() as i64)
        .ok_or_else(|| bad_arg(command, format!("`{key}` is required and must be a number")))
}

pub(super) fn not_found(id: u32) -> EditError {
    EditError::refused("chart_not_found", format!("There is no chart {id}."))
}

/// A whole-row or whole-column selection charts only the cells in use.
fn clamp_to_used(sheet: &ActiveWorksheet, mut range: CellRange) -> CellRange {
    if range.end.row < MAX_ROW && range.end.col < MAX_COL {
        return range;
    }
    let filled = sheet
        .cells
        .iter()
        .filter(|c| is_filled(sheet, c.row, c.col));
    let (last_row, last_col) =
        filled.fold((0, 0), |(r, c), cell| (r.max(cell.row), c.max(cell.col)));
    range.end.row = range.end.row.min(last_row);
    range.end.col = range.end.col.min(last_col);
    if range.end.row < range.start.row || range.end.col < range.start.col {
        range.end = range.start;
    }
    range
}

/// Insert a chart of `kind` over `range` (a single cell expands to its current region).
pub fn insert_chart(
    host: &mut XlsxHost,
    sheet_index: u32,
    range: &str,
    kind: ChartKind,
) -> Result<u32, EditError> {
    let sheet = host
        .sheet(sheet_index)
        .map_err(|e| bad_arg("insertChart", e))?;
    let parsed = parse_range(range).ok_or_else(|| {
        EditError::refused("chart_bad_range", format!("`{range}` is not a cell range."))
    })?;
    let range = if parsed.start == parsed.end {
        current_region(sheet, &parsed.start)
    } else {
        clamp_to_used(sheet, parsed)
    };
    let layout = resolve_layout(sheet, &range, None)?;
    let sheet_id = sheet.sheet_id;
    let (cat, series) = refs_for(&range, &layout);
    let title = auto_title(sheet, &series);
    let id = host.next_chart_id;
    let anchor = default_anchor(sheet, &range, host.chart_view_px);
    host.next_chart_id += 1;
    host.charts.push(InsertedChart {
        id,
        sheet_id,
        kind,
        look: ChartChange::default(),
        title: Some(title),
        title_auto: true,
        cat,
        series,
        anchor,
    });
    host.dirty_sheets.insert(sheet_index);
    host.refresh_charts();
    Ok(id)
}

/// The categories and series Insert Chart and Select Data read out of `range` (one cell stands for the data around it).
pub(super) fn plotted(
    sheet: &ActiveWorksheet,
    range: &str,
    by_rows: Option<bool>,
) -> Result<(Option<ChartRef>, Vec<ChartSeries>), EditError> {
    let parsed = parse_range(range).ok_or_else(|| {
        EditError::refused("chart_bad_range", format!("`{range}` is not a cell range."))
    })?;
    let range = if parsed.start == parsed.end {
        current_region(sheet, &parsed.start)
    } else {
        clamp_to_used(sheet, parsed)
    };
    Ok(refs_for(&range, &resolve_layout(sheet, &range, by_rows)?))
}

/// The charts made this session on the sheet `from`, again on `to`, its duplicate, reading the cells there.
pub(super) fn copy_sheet(host: &mut XlsxHost, from: u32, to: u32) {
    let own: Vec<InsertedChart> = host
        .charts
        .iter()
        .filter(|c| c.sheet_id == from)
        .cloned()
        .collect();
    for chart in own {
        host.charts.push(InsertedChart {
            id: host.next_chart_id,
            sheet_id: to,
            ..chart
        });
        host.next_chart_id += 1;
    }
    host.refresh_charts();
}

/// Move or resize chart `id` to the plane box `(x, y, w, h)` (pixels at 100% zoom).
pub fn set_chart_box(
    host: &mut XlsxHost,
    id: u32,
    (x, y, w, h): (i64, i64, i64, i64),
) -> Result<u32, EditError> {
    if is_file_chart(id) {
        return file_charts::set_box(host, id, (x, y, w, h));
    }
    if super::slicers::is_slicer(id) {
        return super::slicers::set_box(host, id, (x, y, w, h));
    }
    let pos = host
        .charts
        .iter()
        .position(|c| c.id == id)
        .ok_or_else(|| not_found(id))?;
    let sheet_id = host.charts[pos].sheet_id;
    let index = host
        .sheet_index_by_id(sheet_id)
        .ok_or_else(|| not_found(id))?;
    let anchor = anchor_for_box(&host.sheets[index], x, y, w, h);
    host.charts[pos].anchor = anchor;
    host.dirty_sheets.insert(index as u32);
    host.refresh_charts();
    Ok(index as u32)
}

/// Move chart `id` by `(dx, dy)` pixels at 100% zoom (the arrow keys), keeping its size. A chart cannot cross the
/// sheet's top-left edge; a nudge that would not move it is refused as `chart_no_change`.
pub fn nudge_chart(host: &mut XlsxHost, id: u32, (dx, dy): (i64, i64)) -> Result<u32, EditError> {
    let (x, y, w, h) = host.any_chart_box(id).ok_or_else(|| not_found(id))?;
    let next = ((x + dx).max(0), (y + dy).max(0), w, h);
    if next == (x, y, w, h) {
        return Err(EditError::refused(
            "chart_no_change",
            format!("Chart {id} cannot move that way."),
        ));
    }
    set_chart_box(host, id, next)
}

/// The chart `id` and the index of the sheet it sits on.
fn chart_pos(host: &XlsxHost, id: u32) -> Result<(usize, usize), EditError> {
    let pos = host
        .charts
        .iter()
        .position(|c| c.id == id)
        .ok_or_else(|| not_found(id))?;
    let index = host
        .sheet_index_by_id(host.charts[pos].sheet_id)
        .ok_or_else(|| not_found(id))?;
    Ok((pos, index))
}

/// Change chart `id` to `kind`; the data and the look of the series stay.
pub fn set_chart_type(host: &mut XlsxHost, id: u32, kind: ChartKind) -> Result<u32, EditError> {
    if is_file_chart(id) {
        let change = ChartChange {
            kind: Some(kind.as_str().to_owned()),
            ..ChartChange::default()
        };
        return file_charts::change(host, id, &change);
    }
    let (pos, index) = chart_pos(host, id)?;
    if host.charts[pos].kind == kind {
        return Err(EditError::refused(
            "chart_no_change",
            format!("Chart {id} is already a {} chart.", kind.as_str()),
        ));
    }
    host.charts[pos].kind = kind;
    host.dirty_sheets.insert(index as u32);
    host.refresh_charts();
    Ok(index as u32)
}

/// Chart Design: change what `change` names of chart `id`, its type and title included. One undo step.
pub fn set_chart_look(
    host: &mut XlsxHost,
    id: u32,
    change: &ChartChange,
) -> Result<u32, EditError> {
    if is_file_chart(id) {
        return file_charts::change(host, id, change);
    }
    let (pos, index) = chart_pos(host, id)?;
    let old = host.charts[pos].clone();
    let chart = &mut host.charts[pos];
    if let Some(kind) = change.kind.as_deref().and_then(ChartKind::parse) {
        chart.kind = kind;
    }
    if let Some(title) = &change.title {
        chart.title = Some(title.clone()).filter(|t| !t.is_empty());
        chart.title_auto = false;
    }
    chart.look = chart.look.then(&ChartChange {
        kind: None,
        title: None,
        ..change.clone()
    });
    if *chart == old {
        return Err(EditError::refused(
            "chart_no_change",
            format!("Chart {id} already looks like that."),
        ));
    }
    host.dirty_sheets.insert(index as u32);
    host.refresh_charts();
    Ok(index as u32)
}

/// Point chart `id` at a new source range of its own sheet ("Select Data"): the layout is read again as Insert Chart
/// reads it, so series, names and categories follow the new cells. `by_rows` says which way the series run (`None`: as
/// Insert Chart would).
pub fn set_chart_range(
    host: &mut XlsxHost,
    id: u32,
    range: &str,
    by_rows: Option<bool>,
) -> Result<u32, EditError> {
    if is_file_chart(id) {
        return file_charts::set_range(host, id, range, by_rows);
    }
    let (pos, index) = chart_pos(host, id)?;
    let sheet = &host.sheets[index];
    let (cat, series) = plotted(sheet, range, by_rows)?;
    let auto = auto_title(sheet, &series);
    let chart = &mut host.charts[pos];
    if chart.cat == cat && chart.series == series {
        return Err(EditError::refused(
            "chart_no_change",
            format!("Chart {id} already reads those cells."),
        ));
    }
    chart.cat = cat;
    chart.series = series;
    if chart.title_auto {
        chart.title = Some(auto);
    }
    host.dirty_sheets.insert(index as u32);
    host.refresh_charts();
    Ok(index as u32)
}

/// The block of cells chart `id` reads now (Switch Row/Column reads them the other way).
fn range_now(host: &XlsxHost, id: u32) -> Result<String, EditError> {
    let told = host.describe_chart(id).ok_or_else(|| not_found(id))?;
    told["range"].as_str().map(str::to_owned).ok_or_else(|| {
        EditError::refused(
            "chart_bad_range",
            "The chart's cells don't form one block, so its rows and columns can't be switched. Pick them again with Select Data.",
        )
    })
}

/// Which way the series of a chart run, by the cells of their values.
pub(super) fn series_in<'a>(mut values: impl Iterator<Item = &'a CellRange>) -> &'static str {
    let in_row = |r: &CellRange| r.start.row == r.end.row && r.start.col < r.end.col;
    if values.any(in_row) {
        "rows"
    } else {
        "columns"
    }
}

/// Longest chart title Excel accepts.
const MAX_TITLE_CHARS: usize = 255;

/// Set the title text of chart `id`; empty text removes the title.
pub fn set_chart_title(host: &mut XlsxHost, id: u32, title: &str) -> Result<u32, EditError> {
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(bad_arg(
            "setChartTitle",
            format!("`title` is longer than {MAX_TITLE_CHARS} characters"),
        ));
    }
    if title.chars().any(|c| c.is_control() && c != '\n') {
        return Err(bad_arg("setChartTitle", "`title` has a control character"));
    }
    if is_file_chart(id) {
        let change = ChartChange {
            title: Some(title.to_owned()),
            ..ChartChange::default()
        };
        return file_charts::change(host, id, &change);
    }
    let (pos, index) = chart_pos(host, id)?;
    let next = (!title.is_empty()).then(|| title.to_owned());
    let chart = &mut host.charts[pos];
    if chart.title == next && !chart.title_auto {
        return Err(EditError::refused(
            "chart_no_change",
            format!("Chart {id} already has that title."),
        ));
    }
    chart.title = next;
    chart.title_auto = false;
    host.dirty_sheets.insert(index as u32);
    host.refresh_charts();
    Ok(index as u32)
}

/// Remove chart `id`: it is no longer painted and save writes none of its parts.
pub fn delete_chart(host: &mut XlsxHost, id: u32) -> Result<u32, EditError> {
    if is_file_chart(id) {
        return file_charts::delete(host, id);
    }
    if super::slicers::is_slicer(id) {
        return super::slicers::delete(host, id);
    }
    let pos = host
        .charts
        .iter()
        .position(|c| c.id == id)
        .ok_or_else(|| not_found(id))?;
    let chart = host.charts.remove(pos);
    let index = host
        .sheet_index_by_id(chart.sheet_id)
        .ok_or_else(|| not_found(id))?;
    host.dirty_sheets.insert(index as u32);
    host.refresh_charts();
    Ok(index as u32)
}

pub fn register_chart_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("insertChart", "insertChart").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32("insertChart", args, "sheet")?;
            let range = arg_str("insertChart", args, "range")?;
            let kind = arg_str("insertChart", args, "kind")?;
            let kind = ChartKind::parse(kind).ok_or_else(|| {
                bad_arg(
                    "insertChart",
                    format!("`kind` must be one of {}", CHART_TYPES.join(", ")),
                )
            })?;
            insert_chart(h, sheet, range, kind)?;
            Ok(ChangeSet::new(ChangeKind::Other, "insertChart").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("setChartBox", "setChartBox").with_runner(|host, args| {
            let h = host_mut(host)?;
            let id = arg_u32("setChartBox", args, "id")?;
            let b = (
                arg_px("setChartBox", args, "x")?,
                arg_px("setChartBox", args, "y")?,
                arg_px("setChartBox", args, "w")?,
                arg_px("setChartBox", args, "h")?,
            );
            let sheet = set_chart_box(h, id, b)?;
            Ok(ChangeSet::new(ChangeKind::Other, "setChartBox").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("nudgeChart", "nudgeChart").with_runner(|host, args| {
            let h = host_mut(host)?;
            let id = arg_u32("nudgeChart", args, "id")?;
            let by = (
                arg_px("nudgeChart", args, "dx")?,
                arg_px("nudgeChart", args, "dy")?,
            );
            let sheet = nudge_chart(h, id, by)?;
            Ok(ChangeSet::new(ChangeKind::Other, "nudgeChart").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("setChartType", "setChartType").with_runner(|host, args| {
            let h = host_mut(host)?;
            let id = arg_u32("setChartType", args, "id")?;
            let kind = arg_str("setChartType", args, "kind")?;
            let kind = ChartKind::parse(kind).ok_or_else(|| {
                bad_arg(
                    "setChartType",
                    format!("`kind` must be one of {}", CHART_TYPES.join(", ")),
                )
            })?;
            let sheet = set_chart_type(h, id, kind)?;
            Ok(ChangeSet::new(ChangeKind::Other, "setChartType").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("setChartLook", "setChartLook").with_runner(|host, args| {
            let h = host_mut(host)?;
            let id = arg_u32("setChartLook", args, "id")?;
            let change = ChartChange::from_args(args).map_err(|e| bad_arg("setChartLook", e))?;
            if change.is_empty() {
                return Err(bad_arg("setChartLook", "nothing to change was given"));
            }
            let sheet = set_chart_look(h, id, &change)?;
            Ok(ChangeSet::new(ChangeKind::Other, "setChartLook").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("setChartRange", "setChartRange").with_runner(|host, args| {
            let h = host_mut(host)?;
            let id = arg_u32("setChartRange", args, "id")?;
            let by_rows = match &args["seriesIn"] {
                Value::Null => None,
                v if v == "rows" => Some(true),
                v if v == "columns" => Some(false),
                _ => {
                    return Err(bad_arg(
                        "setChartRange",
                        "`seriesIn` must be rows or columns",
                    ))
                }
            };
            // `seriesIn` without a range: the cells it reads now.
            let range = if args["range"].is_null() && by_rows.is_some() {
                range_now(h, id)?
            } else {
                arg_str("setChartRange", args, "range")?.to_owned()
            };
            let sheet = set_chart_range(h, id, &range, by_rows)?;
            Ok(ChangeSet::new(ChangeKind::Other, "setChartRange").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("setChartTitle", "setChartTitle").with_runner(|host, args| {
            let h = host_mut(host)?;
            let id = arg_u32("setChartTitle", args, "id")?;
            let title = arg_str("setChartTitle", args, "title")?;
            let sheet = set_chart_title(h, id, title)?;
            Ok(ChangeSet::new(ChangeKind::Other, "setChartTitle").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("deleteChart", "deleteChart").with_runner(|host, args| {
            let h = host_mut(host)?;
            let id = arg_u32("deleteChart", args, "id")?;
            let sheet = delete_chart(h, id)?;
            Ok(ChangeSet::new(ChangeKind::Other, "deleteChart").with_sheet(sheet))
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditorSession, SelectionTarget};
    use nitro_xml_opc::opc::{relationship_types as rt, resolve_part_path, Package};
    use std::path::{Path, PathBuf};

    fn fixture(rel: &str) -> (PathBuf, Vec<u8>) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures")
            .join(rel);
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        (path, bytes)
    }

    /// A 3x3 table (text header, text first column, numbers) at AE51:AG53 of a plain sheet.
    fn session_with_table() -> (EditorSession, Vec<u8>) {
        let (_, bytes) = fixture("generated/xlsx/cells_1k.xlsx");
        let mut s = EditorSession::open(&bytes).expect("open");
        let rows = [
            ["Region", "Q1", "Q2"],
            ["North", "5", "7"],
            ["South", "9", "4"],
        ];
        for (r, row) in rows.iter().enumerate() {
            for (c, text) in row.iter().enumerate() {
                s.apply_raw(
                    "setCellInput",
                    json!({ "sheet": 0, "row": 50 + r, "col": 30 + c, "text": text }),
                )
                .expect("set cell");
            }
        }
        (s, bytes)
    }

    fn insert(s: &mut EditorSession, range: &str, kind: &str) {
        s.apply_raw(
            "insertChart",
            json!({ "sheet": 0, "range": range, "kind": kind }),
        )
        .expect("insert chart");
    }

    fn undo(s: &mut EditorSession) {
        s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
            .expect("undo");
    }

    fn assert_well_formed(xml: &str) {
        let mut reader = quick_xml::Reader::from_str(xml);
        while !matches!(
            reader.read_event().expect("chart XML is not well-formed"),
            quick_xml::events::Event::Eof
        ) {}
    }

    /// `(drawing xml, chart part names)` of sheet `index` in a saved package.
    fn drawing_of(bytes: &[u8], sheet_part: &str) -> (String, Vec<String>) {
        let mut pkg = Package::open(bytes).expect("reopen");
        let drawing = pkg
            .target_of_type(sheet_part, rt::DRAWING)
            .expect("sheet rels")
            .expect("sheet reaches a drawing");
        let xml = pkg
            .text(&drawing)
            .expect("read")
            .expect("drawing part")
            .to_owned();
        let charts = pkg
            .rels(&drawing)
            .expect("drawing rels")
            .values()
            .filter(|r| r.type_ == rt::CHART)
            .map(|r| resolve_part_path(&drawing, &r.target))
            .collect();
        (xml, charts)
    }

    #[test]
    fn catches_saved_chart_without_a_reachable_well_formed_part_or_with_a_cache_off_the_cells() {
        // Catches: a chart saved without a chart/drawing part reachable from the sheet, a part that
        // is not well-formed XML or has no content type, or a cache that disagrees with the cells.
        let (mut s, original) = session_with_table();
        for kind in ["column", "bar", "line", "pie"] {
            insert(&mut s, "AE51:AG53", kind);
        }
        let bytes = s.save(&original).expect("save");
        let sheet_part = s.host().sheets[0].part_name.clone().expect("part");
        let (drawing, parts) = drawing_of(&bytes, &sheet_part);
        assert_eq!(drawing.matches("<xdr:twoCellAnchor").count(), 4);
        assert_eq!(parts.len(), 4);
        let mut pkg = Package::open(&bytes).expect("reopen");
        let sheet_name = s.host().sheets[0].name.clone();
        for part in &parts {
            let xml = pkg
                .text(part)
                .expect("read")
                .expect("chart part")
                .to_owned();
            assert_well_formed(&xml);
            assert_eq!(
                pkg.content_type(part),
                Some("application/vnd.openxmlformats-officedocument.drawingml.chart+xml"),
                "{part}"
            );
            assert!(xml.contains("<c:legend>"));
        }
        let column = pkg.text(&parts[0]).expect("read").expect("part").to_owned();
        assert!(column.contains("<c:barDir val=\"col\"/><c:grouping val=\"clustered\"/>"));
        assert!(column.contains(&format!(
            "<c:f>{}!$AF$52:$AF$53</c:f>",
            quote_sheet(&sheet_name)
        )));
        assert!(column
            .contains("<c:pt idx=\"0\"><c:v>5</c:v></c:pt><c:pt idx=\"1\"><c:v>9</c:v></c:pt>"));
        assert_well_formed(&drawing);

        // The saved file opens again and the charts paint from the saved parts.
        let reopened = crate::edit::XlsxHost::open(&bytes).expect("host");
        let painted = reopened.sheets[0]
            .drawings
            .iter()
            .filter(|d| matches!(d, DrawingObject::Chart { .. }))
            .count();
        assert_eq!(painted, 4);
    }

    #[test]
    fn catches_chart_titled_with_the_range_instead_of_the_series_name_or_placeholder() {
        // Catches: Insert Chart titling the chart with its range text ("AE51:AF53") instead of Excel's default (the
        // header cell for one series, "Chart Title" for several series or with no header), and the title costing
        // more than the one undo step the insert already is.
        let (mut s, _) = session_with_table();
        insert(&mut s, "AE51:AF53", "column");
        assert_eq!(
            s.host().charts[0].title.as_deref(),
            Some("Q1"),
            "one series"
        );
        insert(&mut s, "AE51:AG53", "column");
        assert_eq!(
            s.host().charts[1].title.as_deref(),
            Some("Chart Title"),
            "several series"
        );
        insert(&mut s, "AF52:AF53", "column");
        assert_eq!(
            s.host().charts[2].title.as_deref(),
            Some("Chart Title"),
            "no header"
        );
        undo(&mut s);
        undo(&mut s);
        assert_eq!(s.host().charts.len(), 1, "each insert is one undo step");
        assert_eq!(s.host().charts[0].title.as_deref(), Some("Q1"));
        undo(&mut s);
        assert!(s.host().charts.is_empty());
    }

    #[test]
    fn catches_chart_ops_that_are_not_one_undo_step_or_leave_parts_behind() {
        // Catches: Insert Chart / move / Delete that is not exactly one undo step, a deleted or
        // undone chart still written on save, and a source-cell edit that leaves stale values on
        // the painted chart.
        let (mut s, original) = session_with_table();
        insert(&mut s, "AE51:AG53", "column");
        insert(&mut s, "AE51:AG53", "line");
        s.apply_raw(
            "setChartBox",
            json!({ "id": 1, "x": 500, "y": 300, "w": 240, "h": 160 }),
        )
        .expect("move");
        let moved = s.host().charts[0].anchor.clone();
        s.apply_raw("deleteChart", json!({ "id": 2 }))
            .expect("delete");
        assert_eq!(s.host().charts.len(), 1);
        let bytes = s.save(&original).expect("save");
        let sheet_part = s.host().sheets[0].part_name.clone().expect("part");
        let (drawing, parts) = drawing_of(&bytes, &sheet_part);
        assert_eq!(parts.len(), 1, "a deleted chart must not be written");
        assert_eq!(drawing.matches("<xdr:twoCellAnchor").count(), 1);
        assert!(Package::open(&bytes)
            .expect("reopen")
            .text("xl/charts/chart2.xml")
            .expect("read")
            .is_none());

        // The painted chart follows its source cells.
        s.apply_raw(
            "setCellInput",
            json!({ "sheet": 0, "row": 51, "col": 31, "text": "99" }),
        )
        .expect("edit source");
        let painted = |s: &EditorSession| {
            s.host().sheets[0].drawings.iter().find_map(|d| match d {
                DrawingObject::Chart { chart_xml, .. } => Some(chart_xml.clone()),
                _ => None,
            })
        };
        assert!(painted(&s).expect("chart").contains("<c:v>99</c:v>"));
        undo(&mut s);
        assert!(!painted(&s).expect("chart").contains("<c:v>99</c:v>"));

        undo(&mut s); // delete
        assert_eq!(s.host().charts.len(), 2);
        undo(&mut s); // move
        assert_ne!(s.host().charts[0].anchor, moved);
        undo(&mut s);
        undo(&mut s);
        assert!(s.host().charts.is_empty());
        assert!(s.host().sheets[0]
            .drawings
            .iter()
            .all(|d| !matches!(d, DrawingObject::Chart { part_name, .. } if part_name.starts_with(SESSION_PART_PREFIX))));
        assert!(s.host().charts.is_empty());
    }

    #[test]
    fn catches_insert_chart_guessing_instead_of_refusing() {
        // Catches: Insert Chart that charts nothing silently or defaults a missing or mistyped
        // argument (sheet 0, an empty range, a column chart) instead of refusing with a code.
        let (mut s, _) = session_with_table();
        let code = |s: &mut EditorSession, args: Value| {
            let err = s.apply_raw("insertChart", args).expect_err("must refuse");
            CHART_REFUSAL_CODES
                .iter()
                .find(|c| err.to_string().contains(&format!("{c}:")))
                .copied()
                .unwrap_or_else(|| panic!("no chart code in {err}"))
        };
        assert_eq!(
            code(&mut s, json!({ "range": "AE51:AG53", "kind": "pie" })),
            "chart_bad_argument"
        );
        assert_eq!(
            code(
                &mut s,
                json!({ "sheet": "0", "range": "AE51:AG53", "kind": "pie" })
            ),
            "chart_bad_argument"
        );
        assert_eq!(
            code(
                &mut s,
                json!({ "sheet": 99, "range": "AE51:AG53", "kind": "pie" })
            ),
            "chart_bad_argument"
        );
        assert_eq!(
            code(&mut s, json!({ "sheet": 0, "kind": "pie" })),
            "chart_bad_argument"
        );
        assert_eq!(
            code(&mut s, json!({ "sheet": 0, "range": "AE51:AG53" })),
            "chart_bad_argument"
        );
        assert_eq!(
            code(
                &mut s,
                json!({ "sheet": 0, "range": "AE51:AG53", "kind": "donut" })
            ),
            "chart_bad_argument"
        );
        assert_eq!(
            code(
                &mut s,
                json!({ "sheet": 0, "range": "nope", "kind": "pie" })
            ),
            "chart_bad_range"
        );
        assert_eq!(
            code(
                &mut s,
                json!({ "sheet": 0, "range": "AX200:AZ210", "kind": "pie" })
            ),
            "chart_empty_selection"
        );
        assert_eq!(
            code(
                &mut s,
                json!({ "sheet": 0, "range": "AX200", "kind": "pie" })
            ),
            "chart_empty_selection"
        );
        // Text only (the first column of the table): no numeric series.
        assert_eq!(
            code(
                &mut s,
                json!({ "sheet": 0, "range": "AE51:AE53", "kind": "column" })
            ),
            "chart_no_numeric_series"
        );
        for (op, args) in [
            (
                "setChartBox",
                json!({ "id": 7, "x": 0, "y": 0, "w": 90, "h": 90 }),
            ),
            ("deleteChart", json!({ "id": 7 })),
        ] {
            let err = s.apply_raw(op, args).expect_err("no such chart");
            assert!(err.to_string().contains("chart_not_found:"), "{err}");
        }
        let err = s
            .apply_raw("setChartBox", json!({ "id": 1, "x": 0, "y": 0, "w": 90 }))
            .expect_err("missing h");
        assert!(err.to_string().contains("chart_bad_argument:"), "{err}");
        assert!(s.host().charts.is_empty());
    }

    #[test]
    fn catches_single_cell_not_growing_to_its_region_and_header_or_category_misread() {
        // Catches: a one-cell selection charting one cell, a header row read as data, or a text
        // first column plotted as a series instead of the categories.
        let (mut s, _) = session_with_table();
        insert(&mut s, "AF52", "pie");
        let chart = &s.host().charts[0];
        assert_eq!(
            format_range(&chart.source_range().expect("range")),
            "AE51:AG53"
        );
        assert!(
            chart.series.iter().all(|s| s.name.is_some()),
            "header row read as names"
        );
        assert!(chart.cat.is_some(), "text first column read as categories");
        let value_cols: Vec<u32> = chart
            .series
            .iter()
            .map(|s| match &s.values {
                ChartRef::At(r) => r.start.col,
                _ => u32::MAX,
            })
            .collect();
        assert_eq!(value_cols, vec![31, 32]);
        // A single selected cell with nothing around it is not a chart.
        assert!(s
            .apply_raw(
                "insertChart",
                json!({ "sheet": 0, "range": "AX200", "kind": "line" })
            )
            .is_err());
    }

    #[test]
    fn catches_a_chart_that_cannot_turn_its_rows_into_series() {
        // Catches: Switch Row/Column that keeps the series, mixes up names and categories, isn't one undo step or doesn't
        // reach the file; a table wider than tall plotted column by column; years in the first row plotted as numbers.
        let (mut s, original) = session_with_table();
        let refs = |s: &EditorSession| {
            let c = s.host().charts.last().expect("chart").clone();
            let at = |r: &ChartRef| r.json().as_str().unwrap_or_default().to_owned();
            let series: Vec<(String, String)> = c
                .series
                .iter()
                .map(|s| (s.name.as_ref().map(at).unwrap_or_default(), at(&s.values)))
                .collect();
            (c.cat.as_ref().map(at).unwrap_or_default(), series)
        };
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        insert(&mut s, "AE51:AG53", "column");
        let first = refs(&s);
        assert_eq!(first.0, "AE52:AE53");
        s.apply_raw("setChartRange", json!({ "id": 1, "seriesIn": "rows" }))
            .expect("switch");
        let turned = refs(&s);
        assert_eq!(turned.0, "AF51:AG51");
        assert_eq!(
            turned.1,
            [pair("AE52", "AF52:AG52"), pair("AE53", "AF53:AG53")]
        );
        assert_eq!(s.host().describe_chart(1).unwrap()["seriesIn"], "rows");
        let xml = chart_part(&s.save(&original).expect("save"), &s);
        assert!(xml.contains("$AF$52:$AG$52") && xml.contains("<c:v>North</c:v>"));
        undo(&mut s);
        assert_eq!(refs(&s), first);

        // A year in each column, nothing in the corner, more columns than rows: a series in each row.
        for (r, row) in [
            ["", "2023", "2024", "2025"],
            ["Revenue", "10", "12", "15"],
            ["Costs", "6", "7", "9"],
        ]
        .iter()
        .enumerate()
        {
            for (c, text) in row.iter().enumerate().filter(|(_, t)| !t.is_empty()) {
                s.apply_raw(
                    "setCellInput",
                    json!({ "sheet": 0, "row": 60 + r, "col": 30 + c, "text": text }),
                )
                .expect("set cell");
            }
        }
        insert(&mut s, "AE61:AH63", "line");
        let years = refs(&s);
        assert_eq!(years.0, "AF61:AH61");
        assert_eq!(
            years.1,
            [pair("AE62", "AF62:AH62"), pair("AE63", "AF63:AH63")]
        );
        for bad in [json!("sideways"), json!(3)] {
            assert!(s
                .apply_raw("setChartRange", json!({ "id": 1, "seriesIn": bad }))
                .is_err());
        }
    }

    #[test]
    fn catches_existing_drawing_or_comments_lost_when_a_chart_is_added() {
        // Catches: a chart added to a sheet that already has a drawing replacing it (the original
        // chart and its anchors vanish), or to a sheet with comments dropping its relationships.
        let (_, original) = fixture("real/xlsx/poi-45544.xlsx");
        let before = Package::open(&original).expect("open");
        let names_before: Vec<String> = before.part_names().map(str::to_owned).collect();
        drop(before);
        let mut s = EditorSession::open(&original).expect("open");
        let rel_targets = |bytes: &[u8], part: &str| -> Vec<(String, String)> {
            let mut pkg = Package::open(bytes).expect("open");
            let mut v: Vec<_> = pkg
                .rels(part)
                .expect("rels")
                .values()
                .map(|r| (r.type_.clone(), r.target.clone()))
                .collect();
            v.sort();
            v
        };
        let with_drawing: Vec<usize> = (0..s.host().sheets.len())
            .filter(|&i| {
                s.host().sheets[i]
                    .drawings
                    .iter()
                    .any(|d| matches!(d, DrawingObject::Chart { .. }))
            })
            .collect();
        assert!(!with_drawing.is_empty(), "fixture has no charted sheet");
        for i in 0..s.host().sheets.len() {
            s.apply_raw(
                "setCellInput",
                json!({ "sheet": i, "row": 80, "col": 0, "text": "x" }),
            )
            .expect("cell");
            s.apply_raw(
                "setCellInput",
                json!({ "sheet": i, "row": 80, "col": 1, "text": "y" }),
            )
            .expect("cell");
            s.apply_raw(
                "setCellInput",
                json!({ "sheet": i, "row": 81, "col": 0, "text": "a" }),
            )
            .expect("cell");
            s.apply_raw(
                "setCellInput",
                json!({ "sheet": i, "row": 81, "col": 1, "text": "4" }),
            )
            .expect("cell");
            s.apply_raw(
                "insertChart",
                json!({ "sheet": i, "range": "A81:B82", "kind": "column" }),
            )
            .expect("insert");
        }
        let bytes = s.save(&original).expect("save");
        let mut pkg = Package::open(&bytes).expect("reopen");
        let names_after: Vec<String> = pkg.part_names().map(str::to_owned).collect();
        for name in names_before
            .iter()
            .filter(|n| !n.ends_with("calcChain.xml"))
        {
            assert!(names_after.contains(name), "{name} was dropped on save");
        }
        for i in 0..s.host().sheets.len() {
            let sheet_part = s.host().sheets[i].part_name.clone().expect("part");
            let (drawing, charts) = drawing_of(&bytes, &sheet_part);
            let had = with_drawing.contains(&i);
            // Every relationship the sheet had (comments, vml, printer settings...) is still there.
            for kept in rel_targets(&original, &sheet_part) {
                assert!(
                    rel_targets(&bytes, &sheet_part).contains(&kept),
                    "sheet {i} lost {kept:?}"
                );
            }
            assert_eq!(charts.len(), 1 + usize::from(had), "sheet {i}");
            assert_well_formed(&drawing);
            for part in &charts {
                assert_well_formed(pkg.text(part).expect("read").expect("chart part"));
            }
        }
    }

    /// The code a refused command carries, or panics when it was accepted or has none.
    fn refusal(s: &mut EditorSession, op: &str, args: Value) -> &'static str {
        let err = s.apply_raw(op, args).expect_err("must refuse");
        CHART_REFUSAL_CODES
            .iter()
            .find(|c| err.to_string().contains(&format!("{c}:")))
            .copied()
            .unwrap_or_else(|| panic!("no chart code in {err}"))
    }

    fn chart_part(bytes: &[u8], s: &EditorSession) -> String {
        let sheet_part = s.host().sheets[0].part_name.clone().expect("part");
        let (_, parts) = drawing_of(bytes, &sheet_part);
        Package::open(bytes)
            .expect("reopen")
            .text(&parts[0])
            .expect("read")
            .expect("chart part")
            .to_owned()
    }

    #[test]
    fn catches_edit_commands_that_lose_the_series_or_are_not_one_undo_step() {
        // Catches: changing the type, the source range or the title of an inserted chart rebuilding it from scratch (the
        // title or series lost), not being exactly one undo step, a saved part that does not carry the edit, and a
        // reopened chart that differs from the one saved.
        let (mut s, original) = session_with_table();
        insert(&mut s, "AE51:AG53", "column");
        let first = s.host().charts[0].clone();
        s.apply_raw(
            "setChartTitle",
            json!({ "id": 1, "title": "Q1 & Q2 <sales>" }),
        )
        .expect("title");
        s.apply_raw("setChartType", json!({ "id": 1, "kind": "line" }))
            .expect("type");
        assert_eq!(s.host().charts[0].title.as_deref(), Some("Q1 & Q2 <sales>"));
        assert_eq!(
            s.host().charts[0].series,
            first.series,
            "a new type keeps the data"
        );
        s.apply_raw("setChartRange", json!({ "id": 1, "range": "AE51:AF53" }))
            .expect("range");
        let chart = s.host().charts[0].clone();
        assert_eq!(chart.series.len(), 1, "one series column now");
        assert_eq!(
            chart.title.as_deref(),
            Some("Q1 & Q2 <sales>"),
            "an edited title is not renamed with the range"
        );
        let bytes = s.save(&original).expect("save");
        let part = chart_part(&bytes, &s);
        assert_well_formed(&part);
        assert!(part.contains("<c:lineChart>") && !part.contains("<c:barChart>"));
        assert!(part.contains("<a:t>Q1 &amp; Q2 &lt;sales&gt;</a:t>"));
        assert!(
            !part.contains("$AG$"),
            "the series outside the new range is gone: {part}"
        );
        // Reopened: the saved chart paints from its own part with the same type, title and refs.
        let reopened = crate::edit::XlsxHost::open(&bytes).expect("host");
        let DrawingObject::Chart { chart_xml, .. } = reopened.sheets[0]
            .drawings
            .iter()
            .find(|d| matches!(d, DrawingObject::Chart { .. }))
            .expect("chart")
        else {
            unreachable!()
        };
        assert_eq!(chart_xml, &part);
        // Three edits, three undo steps; each puts back the chart exactly.
        undo(&mut s);
        assert_eq!(s.host().charts[0].series.len(), 2);
        undo(&mut s);
        assert_eq!(s.host().charts[0].kind, ChartKind::Column);
        undo(&mut s);
        assert_eq!(s.host().charts[0], first);
        // Clearing the title leaves a chart with none, and the auto title follows the range until edited.
        s.apply_raw("setChartRange", json!({ "id": 1, "range": "AE51:AF53" }))
            .expect("range");
        // Two series gave "Chart Title"; one series column now, so the header cell names it.
        assert_eq!(s.host().charts[0].title.as_deref(), Some("Q1"));
        s.apply_raw("setChartTitle", json!({ "id": 1, "title": "" }))
            .expect("clear");
        assert_eq!(s.host().charts[0].title, None);
        let cleared = chart_part(&s.save(&original).expect("save"), &s);
        assert!(
            !cleared.contains("<c:title>") && cleared.contains("<c:autoTitleDeleted val=\"1\"/>")
        );
    }

    #[test]
    fn catches_chart_design_changes_lost_on_save_undo_or_the_next_cell_edit() {
        // Catches: a stacked, combo or scatter type, a legend side, labels or axis titles that the ribbon sets but the
        // saved part doesn't have, that the next rebuild from the cells drops, or that take more than one undo; and a
        // scatter chart that plots its X column as a series.
        let (mut s, original) = session_with_table();
        insert(&mut s, "AE51:AG53", "column-stacked");
        let told = |s: &mut EditorSession, original: &[u8]| {
            let bytes = s.save(original).expect("save");
            nitro_xml_opc::chart::describe_chart(&chart_part(&bytes, s)).expect("describe")
        };
        assert_eq!(told(&mut s, &original)["kind"], "column-stacked");
        s.apply_raw(
            "setChartLook",
            json!({ "id": 1, "kind": "combo-secondary", "legend": "bottom", "labels": "value",
                    "gridlines": false, "title": "Sales", "valueTitle": "$m" }),
        )
        .expect("look");
        s.apply_raw("setChartLook", json!({ "id": 1, "categoryTitle": "Year" }))
            .expect("one more");
        s.host_mut().refresh_charts();
        assert_eq!(
            told(&mut s, &original),
            json!({ "kind": "combo-secondary", "title": "Sales", "legend": "bottom", "labels": "value",
                    "gridlines": false, "axes": true, "categoryTitle": "Year", "valueTitle": "$m" })
        );
        undo(&mut s);
        undo(&mut s);
        let back = told(&mut s, &original);
        assert_eq!(
            (&back["kind"], &back["labels"]),
            (&json!("column-stacked"), &json!("none"))
        );
        assert_eq!(
            refusal(
                &mut s,
                "setChartLook",
                json!({ "id": 1, "kind": "column-stacked" })
            ),
            "chart_no_change"
        );
        for bad in [
            json!({ "id": 1 }),
            json!({ "id": 1, "legend": "middle" }),
            json!({ "id": 1, "kind": "donut" }),
        ] {
            assert_eq!(refusal(&mut s, "setChartLook", bad), "chart_bad_argument");
        }

        // Two columns of numbers: the first is X.
        s.apply_raw("setChartRange", json!({ "id": 1, "range": "AF51:AG53" }))
            .expect("range");
        s.apply_raw("setChartType", json!({ "id": 1, "kind": "scatter-lines" }))
            .expect("scatter");
        let bytes = s.save(&original).expect("save");
        let xml = chart_part(&bytes, &s);
        assert_eq!(xml.matches("<c:ser>").count(), 1, "{xml}");
        assert!(
            xml.contains("<c:xVal><c:numRef>") && xml.contains("$AF$52:$AF$53"),
            "{xml}"
        );
    }

    #[test]
    fn catches_edit_commands_guessing_instead_of_refusing() {
        // Catches: setChartType / setChartRange / setChartTitle defaulting a missing or mistyped argument, accepting a
        // range with nothing to chart or a title Excel would not hold, acting on a chart that does not exist, or
        // recording an edit that changes nothing as an undo step.
        let (mut s, _) = session_with_table();
        insert(&mut s, "AE51:AG53", "column");
        let before = s.host().charts[0].clone();
        let cases: Vec<(&str, Value, &str)> = vec![
            (
                "setChartType",
                json!({ "kind": "line" }),
                "chart_bad_argument",
            ),
            (
                "setChartType",
                json!({ "id": "1", "kind": "line" }),
                "chart_bad_argument",
            ),
            ("setChartType", json!({ "id": 1 }), "chart_bad_argument"),
            (
                "setChartType",
                json!({ "id": 1, "kind": "donut" }),
                "chart_bad_argument",
            ),
            (
                "setChartType",
                json!({ "id": 1, "kind": 4 }),
                "chart_bad_argument",
            ),
            (
                "setChartType",
                json!({ "id": 9, "kind": "line" }),
                "chart_not_found",
            ),
            (
                "setChartType",
                json!({ "id": 1, "kind": "column" }),
                "chart_no_change",
            ),
            ("setChartRange", json!({ "id": 1 }), "chart_bad_argument"),
            (
                "setChartRange",
                json!({ "id": 1, "range": 5 }),
                "chart_bad_argument",
            ),
            (
                "setChartRange",
                json!({ "id": 1, "range": "nope" }),
                "chart_bad_range",
            ),
            (
                "setChartRange",
                json!({ "id": 1, "range": "AX200:AZ210" }),
                "chart_empty_selection",
            ),
            (
                "setChartRange",
                json!({ "id": 1, "range": "AE51:AE53" }),
                "chart_no_numeric_series",
            ),
            (
                "setChartRange",
                json!({ "id": 1, "range": "AE51:AG53" }),
                "chart_no_change",
            ),
            (
                "setChartRange",
                json!({ "id": 9, "range": "AE51:AG53" }),
                "chart_not_found",
            ),
            ("setChartTitle", json!({ "id": 1 }), "chart_bad_argument"),
            (
                "setChartTitle",
                json!({ "id": 1, "title": null }),
                "chart_bad_argument",
            ),
            (
                "setChartTitle",
                json!({ "id": 1, "title": "a\u{7}b" }),
                "chart_bad_argument",
            ),
            (
                "setChartTitle",
                json!({ "id": 1, "title": "x".repeat(256) }),
                "chart_bad_argument",
            ),
            (
                "setChartTitle",
                json!({ "id": 9, "title": "t" }),
                "chart_not_found",
            ),
        ];
        for (op, args, want) in cases {
            assert_eq!(refusal(&mut s, op, args.clone()), want, "{op} {args}");
        }
        assert_eq!(s.host().charts[0], before, "a refusal changes nothing");
        s.apply_raw("setChartTitle", json!({ "id": 1, "title": "Same" }))
            .expect("title");
        undo(&mut s);
        assert_eq!(
            s.host().charts[0],
            before,
            "a refusal is no undo step of its own"
        );
        s.apply_raw("setChartTitle", json!({ "id": 1, "title": "Same" }))
            .expect("title");
        assert_eq!(
            refusal(&mut s, "setChartTitle", json!({ "id": 1, "title": "Same" })),
            "chart_no_change"
        );
    }

    #[test]
    fn catches_chart_of_a_deleted_sheet_saved_or_dropped_silently() {
        // Catches: deleting a sheet leaving its chart behind to be written against a missing sheet
        // (or skipped on save without a word), and undo of the delete not bringing the chart back.
        let (mut s, original) = session_with_table();
        s.apply_raw("addSheet", json!({ "name": "Other" }))
            .expect("add");
        insert(&mut s, "AE51:AG53", "column");
        s.apply_raw("addSheet", json!({ "name": "Third" }))
            .expect("add");
        s.apply_raw("deleteSheet", json!({ "index": 0 }))
            .expect("delete the charted sheet");
        assert!(s.host().charts.is_empty(), "the chart goes with its sheet");
        let bytes = s.save(&original).expect("save after the delete");
        assert!(Package::open(&bytes)
            .expect("reopen")
            .part_names()
            .all(|n| !n.starts_with("xl/charts/")));
        undo(&mut s);
        assert_eq!(s.host().charts.len(), 1);
        let bytes = s.save(&original).expect("save after undo");
        assert!(Package::open(&bytes)
            .expect("reopen")
            .part_names()
            .any(|n| n.starts_with("xl/charts/chart")));
    }

    fn chart_box(s: &EditorSession) -> (i64, i64, i64, i64) {
        s.host().chart_box_px(&s.host().charts[0]).expect("box")
    }

    /// The first chart's box (px at 100%) read back from the saved file's own anchor and sizes.
    fn saved_box(s: &mut EditorSession, original: &[u8]) -> (i64, i64, i64, i64) {
        let bytes = s.save(original).expect("save");
        let host = crate::edit::XlsxHost::open(&bytes).expect("reopen");
        let sheet = &host.sheets[0];
        let anchor = sheet
            .drawings
            .iter()
            .find_map(|d| match d {
                DrawingObject::Chart { anchor, .. } => Some(anchor.clone()),
                _ => None,
            })
            .expect("saved chart");
        let b = anchor_to_pixel_box(&anchor, &metrics_100(sheet));
        (b.x.into(), b.y.into(), b.w.into(), b.h.into())
    }

    #[test]
    fn catches_a_resize_handle_that_moves_the_wrong_edge_or_a_saved_anchor_off_the_box() {
        // Catches: a handle that moves the wrong edge (or the opposite one), a resize that is not one undo step, and a
        // saved twoCellAnchor whose cells and offsets, across rows and columns of custom size, do not read back as the
        // box that was dragged to.
        let (mut s, original) = session_with_table();
        s.apply_raw(
            "setColumnWidth",
            json!({ "sheet": 0, "cols": [31, 33], "width": 30.0 }),
        )
        .expect("wide columns");
        s.apply_raw(
            "setRowHeight",
            json!({ "sheet": 0, "rows": [52, 54], "height": 45.0 }),
        )
        .expect("tall rows");
        insert(&mut s, "AE51:AG53", "column");
        let base = (300, 200, 240, 160);
        s.apply_raw(
            "setChartBox",
            json!({ "id": 1, "x": base.0, "y": base.1, "w": base.2, "h": base.3 }),
        )
        .expect("place");
        let by = (30, 20);
        let cases = [
            (ChartHandle::NorthWest, (330, 220, 210, 140)),
            (ChartHandle::North, (300, 220, 240, 140)),
            (ChartHandle::NorthEast, (300, 220, 270, 140)),
            (ChartHandle::East, (300, 200, 270, 160)),
            (ChartHandle::SouthEast, (300, 200, 270, 180)),
            (ChartHandle::South, (300, 200, 240, 180)),
            (ChartHandle::SouthWest, (330, 200, 210, 180)),
            (ChartHandle::West, (330, 200, 210, 160)),
        ];
        for (handle, want) in cases {
            let (x, y, w, h) = resized_box(base, handle, by, false);
            assert_eq!((x, y, w, h), want, "{handle:?}");
            s.apply_raw(
                "setChartBox",
                json!({ "id": 1, "x": x, "y": y, "w": w, "h": h }),
            )
            .expect("resize");
            assert_eq!(chart_box(&s), want, "{handle:?} in the model");
            assert_eq!(saved_box(&mut s, &original), want, "{handle:?} saved");
            undo(&mut s);
            assert_eq!(chart_box(&s), base, "{handle:?}: one undo restores it");
        }
    }

    #[test]
    fn catches_shift_resize_that_drifts_off_the_aspect_or_is_pushed_past_the_sheet_edge() {
        // Catches: Shift+corner changing the width : height ratio, resizing from the dragged corner instead of the
        // opposite one, and a box that grows past the sheet's top-left edge or shrinks below the minimum.
        let base = (300, 200, 240, 160);
        assert_eq!(
            resized_box(base, ChartHandle::SouthEast, (60, 0), true),
            (300, 200, 300, 200)
        );
        assert_eq!(
            resized_box(base, ChartHandle::NorthWest, (-60, 0), true),
            (240, 160, 300, 200)
        );
        assert_eq!(
            resized_box(base, ChartHandle::NorthEast, (0, -40), true),
            (300, 160, 300, 200)
        );
        assert_eq!(
            resized_box((50, 50, 200, 100), ChartHandle::NorthWest, (-500, 0), true),
            (0, 25, 250, 125)
        );
        assert_eq!(
            resized_box(base, ChartHandle::West, (1000, 0), false),
            (500, 200, MIN_PX, 160)
        );
        // An edge handle ignores Shift.
        assert_eq!(
            resized_box(base, ChartHandle::East, (30, 0), true),
            (300, 200, 270, 160)
        );
    }

    #[test]
    fn catches_nudge_that_resizes_is_not_one_undo_step_or_leaves_the_edge() {
        // Catches: an arrow-key nudge that changes the chart's size (a rounding drift in the anchor), spends more than
        // one undo step, moves a chart off the sheet's top-left edge, or records a step when nothing moved.
        let (mut s, _) = session_with_table();
        insert(&mut s, "AE51:AG53", "column");
        let start = chart_box(&s);
        for (dx, dy) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
            s.apply_raw("nudgeChart", json!({ "id": 1, "dx": dx, "dy": dy }))
                .expect("nudge");
            let (_, _, w, h) = chart_box(&s);
            assert_eq!((w, h), (start.2, start.3), "size after ({dx}, {dy})");
            undo(&mut s);
            assert_eq!(chart_box(&s), start, "one undo reverts ({dx}, {dy})");
        }
        s.apply_raw(
            "setChartBox",
            json!({ "id": 1, "x": 0, "y": 0, "w": 240, "h": 160 }),
        )
        .expect("to the corner");
        for (dx, dy) in [(-1, 0), (0, -1)] {
            let err = s
                .apply_raw("nudgeChart", json!({ "id": 1, "dx": dx, "dy": dy }))
                .expect_err("cannot leave the sheet");
            assert!(err.to_string().contains("chart_no_change"), "{err}");
        }
        undo(&mut s);
        assert_eq!(chart_box(&s), start, "the refused nudges recorded nothing");
        let err = s
            .apply_raw("nudgeChart", json!({ "id": 1, "dx": 1 }))
            .expect_err("dy is required");
        assert!(err.to_string().contains("chart_bad_argument"), "{err}");
    }

    #[test]
    fn catches_new_chart_placed_over_data_or_not_the_size_of_excels_default() {
        // Catches: a new chart placed off the visible area (beside its source when that box is not fully in view, or
        // not centred and clamped to the window), a chart beside its source not one blank column after it and level
        // with its top, a placement that depends on the data it covers, and a default size other than 480 by 288.
        let (mut s, _) = session_with_table();
        let source_left = i64::from(metrics_100(&s.host().sheets[0]).col_left(34));

        // No window (a script): beside the source.
        insert(&mut s, "AE51:AG53", "column");
        let chart = &s.host().charts[0];
        assert_eq!((chart.anchor.from.row, chart.anchor.from.col), (50, 34));
        assert_eq!(
            (chart.anchor.from.row_offset, chart.anchor.from.col_offset),
            (0, 0)
        );
        assert_eq!(chart_box(&s).2, 480);
        assert_eq!(chart_box(&s).3, 288);
        undo(&mut s);

        // The beside box is fully in view: beside the source, however much data it covers.
        for (row, col) in [(51, 35), (60, 37)] {
            s.apply_raw(
                "setCellInput",
                json!({ "sheet": 0, "row": row, "col": col, "text": "x" }),
            )
            .expect("data");
        }
        s.host_mut().chart_view_px = Some((source_left - 100, 900, 1200, 700));
        insert(&mut s, "AE51:AG53", "column");
        assert_eq!(
            (
                s.host().charts[0].anchor.from.row,
                s.host().charts[0].anchor.from.col
            ),
            (50, 34),
            "one blank column after the source, over the data"
        );
        undo(&mut s);

        // Not fully in view (the window ends inside the box): centred in the window.
        s.host_mut().chart_view_px = Some((source_left - 100, 900, 500, 700));
        insert(&mut s, "AE51:AG53", "column");
        assert_eq!(
            chart_box(&s),
            (source_left - 100 + 10, 900 + 206, 480, 288),
            "centred in the window"
        );
        undo(&mut s);

        // A window smaller than the chart, and one at the sheet's top-left corner: never above row 1 or left of A.
        s.host_mut().chart_view_px = Some((0, 0, 300, 200));
        insert(&mut s, "AE51:AG53", "column");
        assert_eq!(
            chart_box(&s),
            (0, 0, 480, 288),
            "top-left of a small window"
        );
        undo(&mut s);
        s.host_mut().chart_view_px = Some((0, 0, 1000, 600));
        insert(&mut s, "AE51:AG53", "column");
        assert_eq!(chart_box(&s), (260, 156, 480, 288));
        undo(&mut s);
        assert!(s.host().charts.is_empty(), "the insert is one undo step");
    }

    #[test]
    fn catches_single_series_chart_with_a_legend_or_a_title_other_than_the_series_name() {
        // Catches: a newly inserted chart of one series carrying a legend (Excel's default has none and titles the
        // chart with the series name), and losing the legend of several series or of a pie, whose legend lists slices.
        let (mut s, _) = session_with_table();
        let xml = |s: &EditorSession| {
            s.host().sheets[0]
                .drawings
                .iter()
                .find_map(|d| match d {
                    DrawingObject::Chart { chart_xml, .. } => Some(chart_xml.clone()),
                    _ => None,
                })
                .expect("chart")
        };
        insert(&mut s, "AE51:AF53", "column");
        let one = xml(&s);
        assert!(!one.contains("<c:legend"), "{one}");
        assert!(one.contains("<c:autoTitleDeleted val=\"0\"/>"));
        assert!(one.contains("<a:t>Q1</a:t>"));
        assert_well_formed(&one);
        undo(&mut s);
        insert(&mut s, "AE51:AG53", "line");
        assert!(xml(&s).contains("<c:legend>"), "several series");
        undo(&mut s);
        insert(&mut s, "AE51:AF53", "pie");
        assert!(xml(&s).contains("<c:legend>"), "a pie lists its slices");
    }
}
