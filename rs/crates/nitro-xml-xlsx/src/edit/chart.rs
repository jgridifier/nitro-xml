// SPDX-License-Identifier: MIT
//! Insert Chart (#606): a clustered column / bar / line / pie chart from one range.
//!
//! The chart is held as a small spec ([`InsertedChart`]) on the host. Its `c:chartSpace` (with
//! caches that match the range) is rebuilt from the cells whenever they change, so the painter
//! and the saved part always agree. Save writes the chart part and a two-cell drawing anchor; a
//! chart that was deleted (or undone) is simply not in the list, so none of its parts are written.
//!
//! Every argument of the commands is checked: a missing or mistyped one is refused with a stable
//! `chart_*` code ([`CHART_REFUSAL_CODES`]), never defaulted.

use std::any::Any;

use nitro_xml_opc::drawingml::EMU_PER_PIXEL;
use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use crate::address::{column_label, format_range, parse_range, MAX_COL, MAX_ROW};
use crate::model::{
    ActiveWorksheet, CellAddress, CellRange, DrawingAnchor, DrawingMarker, DrawingObject,
    DumpCellValue,
};
use crate::number_format::js_number_string;
use crate::view::anchors::anchor_to_pixel_box;
use crate::view::metrics::{create_grid_metrics, GridMetrics, GridMetricsOptions};
use crate::write::xml_out::escape_text;

use super::host::XlsxHost;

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
];
/// Excel's own limits: 255 series, 32 000 points per series.
const MAX_SERIES: usize = 255;
const MAX_POINTS: u32 = 32_000;
const DEFAULT_COLS: u32 = 8;
const DEFAULT_ROWS: u32 = 15;
const MIN_PX: i64 = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartKind {
    Column,
    Bar,
    Line,
    Pie,
}

impl ChartKind {
    pub fn as_str(self) -> &'static str {
        match self {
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
            _ => return None,
        })
    }
}

/// A chart made by Insert Chart in this session.
#[derive(Debug, Clone, PartialEq)]
pub struct InsertedChart {
    pub id: u32,
    /// Stable id of the sheet the chart sits on (an index would shift when sheets move).
    pub sheet_id: u32,
    pub kind: ChartKind,
    pub range: CellRange,
    /// First range row holds the series names.
    pub header_row: bool,
    /// First range column holds the category labels.
    pub cat_col: bool,
    /// Columns that hold the series values, left to right (text-only columns are not charted).
    pub series: Vec<u32>,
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

impl InsertedChart {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.id, "sheetId": self.sheet_id, "kind": self.kind.as_str(),
            "range": format_range(&self.range),
            "headerRow": self.header_row, "catCol": self.cat_col,
            "series": self.series,
            "from": marker_json(&self.anchor.from),
            "to": self.anchor.to.as_ref().map(marker_json),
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
        let flag = |k: &str| {
            field(k)?
                .as_bool()
                .ok_or_else(|| format!("chart snapshot {k} is not a boolean"))
        };
        let kind = field("kind")?
            .as_str()
            .and_then(ChartKind::parse)
            .ok_or("chart snapshot kind is unknown")?;
        let range = field("range")?
            .as_str()
            .and_then(parse_range)
            .ok_or("chart snapshot range is unreadable")?;
        let series = field("series")?
            .as_array()
            .ok_or("chart snapshot series is not a list")?
            .iter()
            .map(|c| {
                c.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| "chart snapshot series column is not a number".to_owned())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let to = match field("to")? {
            Value::Null => None,
            m => Some(marker_from(m)?),
        };
        Ok(Self {
            id: uint("id")?,
            sheet_id: uint("sheetId")?,
            kind,
            range,
            header_row: flag("headerRow")?,
            cat_col: flag("catCol")?,
            series,
            anchor: DrawingAnchor {
                from: marker_from(field("from")?)?,
                to,
                ext: None,
            },
        })
    }

    pub fn session_part(&self) -> String {
        format!("{SESSION_PART_PREFIX}{}", self.id)
    }

    pub fn display_name(&self) -> String {
        format!("Chart {}", self.id)
    }
}

fn value_at(sheet: &ActiveWorksheet, row: u32, col: u32) -> &DumpCellValue {
    static NULL: DumpCellValue = DumpCellValue::Null;
    sheet
        .find_cell_pos(row, col)
        .map_or(&NULL, |i| &sheet.cells[i].value)
}

fn number_at(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<f64> {
    match value_at(sheet, row, col) {
        DumpCellValue::Number(n) => Some(*n),
        DumpCellValue::NumberRaw(s) => s.parse().ok(),
        _ => None,
    }
}

fn text_at(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<String> {
    match value_at(sheet, row, col) {
        DumpCellValue::Null => None,
        DumpCellValue::Number(n) => Some(js_number_string(*n)),
        DumpCellValue::NumberRaw(s) | DumpCellValue::String(s) | DumpCellValue::Error(s) => {
            Some(s.clone())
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
    let (mut r0, mut r1, mut c0, mut c1) = (at.row, at.row, at.col, at.col);
    loop {
        let (cl, cr) = (c0.saturating_sub(1), (c1 + 1).min(MAX_COL));
        let (rt, rb) = (r0.saturating_sub(1), (r1 + 1).min(MAX_ROW));
        let top = r0 > 0 && (cl..=cr).any(|c| is_filled(sheet, r0 - 1, c));
        let bottom = r1 < MAX_ROW && (cl..=cr).any(|c| is_filled(sheet, r1 + 1, c));
        let left = c0 > 0 && (rt..=rb).any(|r| is_filled(sheet, r, c0 - 1));
        let right = c1 < MAX_COL && (rt..=rb).any(|r| is_filled(sheet, r, c1 + 1));
        if !(top || bottom || left || right) {
            break;
        }
        r0 -= u32::from(top);
        r1 += u32::from(bottom);
        c0 -= u32::from(left);
        c1 += u32::from(right);
    }
    CellRange {
        start: CellAddress { row: r0, col: c0 },
        end: CellAddress { row: r1, col: c1 },
    }
}

/// How a range is laid out as series and categories.
#[derive(Debug, PartialEq)]
pub struct Layout {
    pub header_row: bool,
    pub cat_col: bool,
    pub series: Vec<u32>,
}

/// Decide the series/category layout of `range`, or refuse with the reason it cannot be charted.
pub fn resolve_layout(sheet: &ActiveWorksheet, range: &CellRange) -> Result<Layout, EditError> {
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
    let col_has_number = |rows: std::ops::RangeInclusive<u32>, c: u32| {
        rows.into_iter().any(|r| number_at(sheet, r, c).is_some())
    };
    let row_has_number = |r: u32| (c0..=c1).any(|c| number_at(sheet, r, c).is_some());
    let header_row = r1 > r0
        && !row_has_number(r0)
        && (c0..=c1).any(|c| is_text(sheet, r0, c))
        && (r0 + 1..=r1).any(row_has_number);
    let body0 = r0 + u32::from(header_row);
    let cat_col =
        c1 > c0 && !col_has_number(body0..=r1, c0) && (body0..=r1).any(|r| is_text(sheet, r, c0));
    let first_series = c0 + u32::from(cat_col);
    let series: Vec<u32> = (first_series..=c1)
        .filter(|&c| col_has_number(body0..=r1, c))
        .collect();
    if series.is_empty() {
        return Err(EditError::refused(
            "chart_no_numeric_series",
            "The selection has no numbers to chart; select a range with at least one column of numbers.",
        ));
    }
    if series.len() > MAX_SERIES || r1 - body0 + 1 > MAX_POINTS {
        return Err(EditError::refused(
            "chart_too_large",
            "The selection is too large to chart (255 series, 32,000 points).",
        ));
    }
    Ok(Layout {
        header_row,
        cat_col,
        series,
    })
}

fn quote_sheet(name: &str) -> String {
    let plain = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    if plain {
        name.to_owned()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

fn abs_ref(sheet: &str, r0: u32, c0: u32, r1: u32, c1: u32) -> String {
    let a = |r: u32, c: u32| format!("${}${}", column_label(c), r + 1);
    if (r0, c0) == (r1, c1) {
        format!("{}!{}", quote_sheet(sheet), a(r0, c0))
    } else {
        format!("{}!{}:{}", quote_sheet(sheet), a(r0, c0), a(r1, c1))
    }
}

fn str_cache(
    sheet: &ActiveWorksheet,
    cells: impl Iterator<Item = (u32, u32)> + Clone,
    f: &str,
) -> String {
    let n = cells.clone().count();
    let mut pts = String::new();
    for (i, (r, c)) in cells.enumerate() {
        if let Some(t) = text_at(sheet, r, c) {
            pts.push_str(&format!(
                "<c:pt idx=\"{i}\"><c:v>{}</c:v></c:pt>",
                escape_text(&t)
            ));
        }
    }
    format!(
        "<c:strRef><c:f>{}</c:f><c:strCache><c:ptCount val=\"{n}\"/>{pts}</c:strCache></c:strRef>",
        escape_text(f)
    )
}

fn num_cache(
    sheet: &ActiveWorksheet,
    cells: impl Iterator<Item = (u32, u32)> + Clone,
    f: &str,
) -> String {
    let n = cells.clone().count();
    let mut pts = String::new();
    for (i, (r, c)) in cells.enumerate() {
        if let Some(v) = number_at(sheet, r, c) {
            pts.push_str(&format!(
                "<c:pt idx=\"{i}\"><c:v>{}</c:v></c:pt>",
                js_number_string(v)
            ));
        }
    }
    format!(
        "<c:numRef><c:f>{}</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val=\"{n}\"/>{pts}</c:numCache></c:numRef>",
        escape_text(f)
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

/// `c:chartSpace` for `chart`, with caches read from `sheet` (the sheet the range lives on).
pub fn chart_space_xml(sheet: &ActiveWorksheet, chart: &InsertedChart) -> String {
    let r = &chart.range;
    let (r0, r1, c0) = (r.start.row, r.end.row, r.start.col);
    let body0 = r0 + u32::from(chart.header_row);
    // A pie shows one series: the first.
    let shown = if chart.kind == ChartKind::Pie {
        &chart.series[..chart.series.len().min(1)]
    } else {
        &chart.series[..]
    };
    let cat_cells = move || (body0..=r1).map(move |row| (row, c0));
    let mut sers = String::new();
    for (n, &col) in (0u32..).zip(shown) {
        let tx = if chart.header_row {
            let f = abs_ref(&sheet.name, r0, col, r0, col);
            format!(
                "<c:tx>{}</c:tx>",
                str_cache(sheet, std::iter::once((r0, col)), &f)
            )
        } else {
            format!("<c:tx><c:v>Series{}</c:v></c:tx>", n + 1)
        };
        let cat = if chart.cat_col {
            let f = abs_ref(&sheet.name, body0, c0, r1, c0);
            format!("<c:cat>{}</c:cat>", str_cache(sheet, cat_cells(), &f))
        } else {
            String::new()
        };
        let f = abs_ref(&sheet.name, body0, col, r1, col);
        let val = format!(
            "<c:val>{}</c:val>",
            num_cache(sheet, (body0..=r1).map(move |row| (row, col)), &f)
        );
        sers.push_str(&format!(
            "<c:ser><c:idx val=\"{n}\"/><c:order val=\"{n}\"/>{tx}"
        ));
        match chart.kind {
            ChartKind::Column | ChartKind::Bar => sers.push_str(&format!(
                "<c:spPr>{}</c:spPr><c:invertIfNegative val=\"0\"/>{cat}{val}",
                accent(n)
            )),
            ChartKind::Line => sers.push_str(&format!(
                "<c:spPr><a:ln w=\"28575\" cap=\"rnd\">{}<a:round/></a:ln></c:spPr><c:marker><c:symbol val=\"circle\"/><c:size val=\"5\"/><c:spPr>{}</c:spPr></c:marker>{cat}{val}<c:smooth val=\"0\"/>",
                accent(n),
                accent(n)
            )),
            ChartKind::Pie => {
                sers.push_str("<c:spPr><a:ln w=\"19050\"><a:solidFill><a:schemeClr val=\"lt1\"/></a:solidFill></a:ln></c:spPr>");
                for i in 0..(r1 + 1 - body0) {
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
    // Titled from the range, as the proposal asks.
    let title = format_range(r);
    let axes = format!("<c:axId val=\"{AX_CAT}\"/><c:axId val=\"{AX_VAL}\"/>");
    let plot = match chart.kind {
        ChartKind::Column | ChartKind::Bar => format!(
            "<c:barChart><c:barDir val=\"{}\"/><c:grouping val=\"clustered\"/><c:varyColors val=\"0\"/>{sers}<c:gapWidth val=\"150\"/>{axes}</c:barChart>",
            if chart.kind == ChartKind::Bar { "bar" } else { "col" }
        ),
        ChartKind::Line => format!(
            "<c:lineChart><c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>{sers}<c:marker val=\"1\"/>{axes}</c:lineChart>"
        ),
        ChartKind::Pie => format!(
            "<c:pieChart><c:varyColors val=\"1\"/>{sers}<c:firstSliceAng val=\"0\"/></c:pieChart>"
        ),
    };
    let axis_xml = if chart.kind == ChartKind::Pie {
        String::new()
    } else {
        let (cat_pos, val_pos) = if chart.kind == ChartKind::Bar {
            ("l", "b")
        } else {
            ("b", "l")
        };
        format!(
            "<c:catAx><c:axId val=\"{AX_CAT}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{cat_pos}\"/><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"none\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"{AX_VAL}\"/><c:crosses val=\"autoZero\"/><c:auto val=\"1\"/><c:lblAlgn val=\"ctr\"/><c:lblOffset val=\"100\"/><c:noMultiLvlLbl val=\"0\"/></c:catAx><c:valAx><c:axId val=\"{AX_VAL}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{val_pos}\"/><c:majorGridlines/><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"none\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"{AX_CAT}\"/><c:crosses val=\"autoZero\"/><c:crossBetween val=\"between\"/></c:valAx>"
        )
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<c:chartSpace {NS}><c:date1904 val=\"0\"/><c:roundedCorners val=\"0\"/><c:chart><c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr/></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>{}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title><c:autoTitleDeleted val=\"0\"/><c:plotArea><c:layout/>{plot}{axis_xml}</c:plotArea><c:legend><c:legendPos val=\"r\"/><c:overlay val=\"0\"/></c:legend><c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"gap\"/></c:chart></c:chartSpace>",
        escape_text(&title)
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
    }
}

/// Right of the data, level with its first row, clear of the sheet edge.
fn default_anchor(range: &CellRange) -> DrawingAnchor {
    let col = (range.end.col + 2).min(MAX_COL - DEFAULT_COLS);
    let row = range.start.row.min(MAX_ROW - DEFAULT_ROWS);
    let mk = |row, col| DrawingMarker {
        row,
        col,
        row_offset: 0,
        col_offset: 0,
    };
    DrawingAnchor {
        from: mk(row, col),
        to: Some(mk(row + DEFAULT_ROWS, col + DEFAULT_COLS)),
        ext: None,
    }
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
            let sheet = &mut self.sheets[index];
            let xml = chart_space_xml(sheet, chart);
            sheet.drawings.push(DrawingObject::Chart {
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

fn not_found(id: u32) -> EditError {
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
    let layout = resolve_layout(sheet, &range)?;
    let sheet_id = sheet.sheet_id;
    let id = host.next_chart_id;
    let anchor = default_anchor(&range);
    host.next_chart_id += 1;
    host.charts.push(InsertedChart {
        id,
        sheet_id,
        kind,
        range,
        header_row: layout.header_row,
        cat_col: layout.cat_col,
        series: layout.series,
        anchor,
    });
    host.dirty_sheets.insert(sheet_index);
    host.refresh_charts();
    Ok(id)
}

/// Move or resize chart `id` to the plane box `(x, y, w, h)` (pixels at 100% zoom).
pub fn set_chart_box(
    host: &mut XlsxHost,
    id: u32,
    (x, y, w, h): (i64, i64, i64, i64),
) -> Result<u32, EditError> {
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

/// Remove chart `id`: it is no longer painted and save writes none of its parts.
pub fn delete_chart(host: &mut XlsxHost, id: u32) -> Result<u32, EditError> {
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
            let kind = ChartKind::parse(kind)
                .ok_or_else(|| bad_arg("insertChart", "`kind` must be column, bar, line or pie"))?;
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
        assert_eq!(format_range(&chart.range), "AE51:AG53");
        assert!(chart.header_row && chart.cat_col);
        assert_eq!(chart.series, vec![31, 32]);
        // A single selected cell with nothing around it is not a chart.
        assert!(s
            .apply_raw(
                "insertChart",
                json!({ "sheet": 0, "range": "AX200", "kind": "line" })
            )
            .is_err());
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
}
