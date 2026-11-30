// SPDX-License-Identifier: MIT
//! Insert Chart (#606): a clustered column / bar / line / pie chart from one contiguous range.
//!
//! The chart is held as a small spec ([`InsertedChart`]) on the host. Its `c:chartSpace` (with
//! caches that match the range) is rebuilt from the cells whenever they change, so the painter
//! and the saved part always agree. Save writes the chart part and drawing anchor.

use std::any::Any;
use std::collections::HashSet;

use nitro_xml_opc::drawingml::EMU_PER_PIXEL;
use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use crate::address::{format_range, parse_range};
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
/// Excel's own limits: 255 series, 32 000 points per series.
const MAX_SERIES: u32 = 255;
const MAX_POINTS: u32 = 32_000;
const DEFAULT_COLS: u32 = 8;
const DEFAULT_ROWS: u32 = 15;
const MAX_COL: u32 = 16_383;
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
    pub sheet: u32,
    pub kind: ChartKind,
    pub range: CellRange,
    /// First range row holds the series names.
    pub header_row: bool,
    /// First range column holds the category labels.
    pub cat_col: bool,
    pub anchor: DrawingAnchor,
}

impl InsertedChart {
    pub fn to_json(&self) -> Value {
        let m = |m: &DrawingMarker| json!([m.row, m.col, m.row_offset, m.col_offset]);
        json!({
            "id": self.id, "sheet": self.sheet, "kind": self.kind.as_str(),
            "range": format_range(&self.range),
            "headerRow": self.header_row, "catCol": self.cat_col,
            "from": m(&self.anchor.from),
            "to": self.anchor.to.as_ref().map(m),
        })
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let marker = |v: &Value| -> Option<DrawingMarker> {
            let a = v.as_array()?;
            Some(DrawingMarker {
                row: a.first()?.as_u64()? as u32,
                col: a.get(1)?.as_u64()? as u32,
                row_offset: a.get(2)?.as_i64()?,
                col_offset: a.get(3)?.as_i64()?,
            })
        };
        Some(Self {
            id: v.get("id")?.as_u64()? as u32,
            sheet: v.get("sheet")?.as_u64()? as u32,
            kind: ChartKind::parse(v.get("kind")?.as_str()?)?,
            range: parse_range(v.get("range")?.as_str()?)?,
            header_row: v.get("headerRow")?.as_bool()?,
            cat_col: v.get("catCol")?.as_bool()?,
            anchor: DrawingAnchor {
                from: marker(v.get("from")?)?,
                to: v.get("to").and_then(marker),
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
    matches!(value_at(sheet, row, col), DumpCellValue::String(_))
}

/// One cell selected: grow to the block of connected non-empty cells (Excel's current region).
pub fn current_region(sheet: &ActiveWorksheet, at: &CellAddress) -> CellRange {
    let filled: HashSet<(u32, u32)> = sheet
        .cells
        .iter()
        .filter(|c| !matches!(c.value, DumpCellValue::Null))
        .map(|c| (c.row, c.col))
        .collect();
    let (mut r0, mut r1, mut c0, mut c1) = (at.row, at.row, at.col, at.col);
    loop {
        let (nr0, nr1) = (r0.saturating_sub(1), r1 + 1);
        let (nc0, nc1) = (c0.saturating_sub(1), c1 + 1);
        let touches = filled.iter().any(|&(r, c)| {
            (nr0..=nr1).contains(&r)
                && (nc0..=nc1).contains(&c)
                && !((r0..=r1).contains(&r) && (c0..=c1).contains(&c))
        });
        if !touches {
            break;
        }
        let grown = filled
            .iter()
            .filter(|&&(r, c)| (nr0..=nr1).contains(&r) && (nc0..=nc1).contains(&c))
            .fold((r0, r1, c0, c1), |(a, b, c_, d), &(r, c)| {
                (a.min(r), b.max(r), c_.min(c), d.max(c))
            });
        if grown == (r0, r1, c0, c1) {
            break;
        }
        (r0, r1, c0, c1) = grown;
    }
    CellRange {
        start: CellAddress { row: r0, col: c0 },
        end: CellAddress { row: r1, col: c1 },
    }
}

/// Decide the series/category layout of `range`, or say why it cannot be charted.
pub fn resolve_layout(sheet: &ActiveWorksheet, range: &CellRange) -> Result<(bool, bool), String> {
    let (r0, r1, c0, c1) = (
        range.start.row,
        range.end.row,
        range.start.col,
        range.end.col,
    );
    let any_number = |rows: std::ops::RangeInclusive<u32>, cols: std::ops::RangeInclusive<u32>| {
        rows.into_iter()
            .any(|r| cols.clone().any(|c| number_at(sheet, r, c).is_some()))
    };
    let header_row = r1 > r0
        && !any_number(r0..=r0, c0..=c1)
        && (c0..=c1).any(|c| is_text(sheet, r0, c))
        && any_number(r0 + 1..=r1, c0..=c1);
    let body0 = r0 + u32::from(header_row);
    let cat_col =
        c1 > c0 && !any_number(body0..=r1, c0..=c0) && (body0..=r1).any(|r| is_text(sheet, r, c0));
    let first_series = c0 + u32::from(cat_col);
    if !any_number(body0..=r1, first_series..=c1) {
        return Err("Select a range that contains numbers to chart.".into());
    }
    if c1 - first_series + 1 > MAX_SERIES || r1 - body0 + 1 > MAX_POINTS {
        return Err("The selection is too large to chart (255 series, 32,000 points).".into());
    }
    Ok((header_row, cat_col))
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
    let a = |r: u32, c: u32| format!("${}${}", crate::address::column_label(c), r + 1);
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
    let (r0, r1, c0, c1) = (r.start.row, r.end.row, r.start.col, r.end.col);
    let body0 = r0 + u32::from(chart.header_row);
    let first_series = c0 + u32::from(chart.cat_col);
    let last_series = if chart.kind == ChartKind::Pie {
        first_series
    } else {
        c1
    };
    let cat_cells = move || (body0..=r1).map(move |row| (row, c0));
    let mut sers = String::new();
    for (n, col) in (first_series..=last_series).enumerate() {
        let n = n as u32;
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
        let head = format!("<c:idx val=\"{n}\"/><c:order val=\"{n}\"/>{tx}");
        sers.push_str("<c:ser>");
        sers.push_str(&head);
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
            "<c:catAx><c:axId val=\"{AX_CAT}\"/><c:scaling><c:orientation val=\"{}\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{cat_pos}\"/><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"none\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"{AX_VAL}\"/><c:crosses val=\"autoZero\"/><c:auto val=\"1\"/><c:lblAlgn val=\"ctr\"/><c:lblOffset val=\"100\"/><c:noMultiLvlLbl val=\"0\"/></c:catAx><c:valAx><c:axId val=\"{AX_VAL}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{val_pos}\"/><c:majorGridlines/><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"none\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"{AX_CAT}\"/><c:crosses val=\"autoZero\"/><c:crossBetween val=\"between\"/></c:valAx>",
            if chart.kind == ChartKind::Bar { "maxMin" } else { "minMax" }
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

fn default_anchor(range: &CellRange) -> DrawingAnchor {
    let col = (range.end.col + 2).min(MAX_COL - DEFAULT_COLS);
    let mk = |row, col| DrawingMarker {
        row,
        col,
        row_offset: 0,
        col_offset: 0,
    };
    DrawingAnchor {
        from: mk(range.start.row, col),
        to: Some(mk(range.start.row + DEFAULT_ROWS, col + DEFAULT_COLS)),
        ext: None,
    }
}

impl XlsxHost {
    /// Rebuild the painter's chart drawings from the specs and the current cell values.
    pub fn refresh_charts(&mut self) {
        for sheet in &mut self.sheets {
            sheet
                .drawings
                .retain(|d| !matches!(d, DrawingObject::Chart { part_name, .. } if part_name.starts_with(SESSION_PART_PREFIX)));
        }
        for chart in &self.charts {
            let Some(sheet) = self.sheets.get_mut(chart.sheet as usize) else {
                continue;
            };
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
        let sheet = self.sheets.get(chart.sheet as usize)?;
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

fn err(message: impl Into<String>) -> EditError {
    EditError::Other {
        message: message.into(),
    }
}

/// Insert a chart of `kind` over `range` (a single cell expands to its current region).
pub fn insert_chart(
    host: &mut XlsxHost,
    sheet_index: u32,
    range: &str,
    kind: ChartKind,
) -> Result<u32, EditError> {
    let sheet = host.sheet(sheet_index).map_err(err)?;
    let parsed = parse_range(range).ok_or_else(|| err(format!("Bad range {range}")))?;
    let range = if parsed.start == parsed.end {
        current_region(sheet, &parsed.start)
    } else {
        parsed
    };
    let (header_row, cat_col) = resolve_layout(sheet, &range).map_err(err)?;
    let id = host.next_chart_id;
    let anchor = default_anchor(&range);
    host.next_chart_id += 1;
    host.charts.push(InsertedChart {
        id,
        sheet: sheet_index,
        kind,
        range,
        header_row,
        cat_col,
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
) -> Result<(), EditError> {
    let pos = host
        .charts
        .iter()
        .position(|c| c.id == id)
        .ok_or_else(|| err(format!("No chart {id}")))?;
    let sheet = host.sheet(host.charts[pos].sheet).map_err(err)?;
    let anchor = anchor_for_box(sheet, x, y, w, h);
    let index = host.charts[pos].sheet;
    host.charts[pos].anchor = anchor;
    host.dirty_sheets.insert(index);
    host.refresh_charts();
    Ok(())
}

pub fn register_chart_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("insertChart", "insertChart").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = args.get("sheet").and_then(Value::as_u64).unwrap_or(0) as u32;
            let range = args
                .get("range")
                .and_then(Value::as_str)
                .ok_or_else(|| err("insertChart missing range"))?;
            let kind = args
                .get("kind")
                .and_then(Value::as_str)
                .and_then(ChartKind::parse)
                .ok_or_else(|| err("insertChart needs kind column|bar|line|pie"))?;
            insert_chart(h, sheet, range, kind)?;
            Ok(ChangeSet::new(ChangeKind::Other, "insertChart").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("setChartBox", "setChartBox").with_runner(|host, args| {
            let h = host_mut(host)?;
            let n = |k: &str| {
                args.get(k)
                    .and_then(Value::as_f64)
                    .map(|v| v.round() as i64)
                    .ok_or_else(|| err(format!("setChartBox missing {k}")))
            };
            let id = n("id")? as u32;
            set_chart_box(h, id, (n("x")?, n("y")?, n("w")?, n("h")?))?;
            let sheet = h.charts.iter().find(|c| c.id == id).map(|c| c.sheet);
            let mut cs = ChangeSet::new(ChangeKind::Other, "setChartBox");
            cs.sheet = sheet;
            Ok(cs)
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditorSession, SelectionTarget};
    use nitro_xml_opc::opc::{relationship_types as rt, Package};
    use std::path::Path;

    fn session_with_table() -> EditorSession {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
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
        s
    }

    fn insert(s: &mut EditorSession, kind: &str) {
        s.apply_raw(
            "insertChart",
            json!({ "sheet": 0, "range": "AE51:AG53", "kind": kind }),
        )
        .expect("insert chart");
    }

    #[test]
    fn catches_saved_chart_dropping_parts_rels_or_cache_and_undo_leaving_it_behind() {
        // Catches: Insert Chart that is not one undo step, saves without a chart/drawing part
        // reachable from the sheet, writes a cache that disagrees with the cells, or keeps
        // showing stale values after a source cell edit.
        let mut s = session_with_table();
        for kind in ["column", "bar", "line", "pie"] {
            insert(&mut s, kind);
        }
        assert_eq!(s.host().charts.len(), 4);
        let sheet_name = s.host().sheets[0].name.clone();
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/xlsx/cells_1k.xlsx");
        let original = std::fs::read(path).expect("read");
        let bytes = s.save(&original).expect("save");
        let mut pkg = Package::open(&bytes).expect("reopen");
        let sheet_part = s.host().sheets[0].part_name.clone().expect("part");
        let rel = pkg
            .target_of_type(&sheet_part, rt::DRAWING)
            .expect("rels")
            .expect("sheet reaches its drawing");
        let drawing = pkg.text(&rel).expect("read").expect("drawing").to_owned();
        assert_eq!(drawing.matches("<xdr:twoCellAnchor").count(), 4);
        let chart_rels: Vec<_> = pkg
            .rels(&rel)
            .expect("drawing rels")
            .values()
            .filter(|r| r.type_ == rt::CHART)
            .cloned()
            .collect();
        assert_eq!(chart_rels.len(), 4);
        let first = nitro_xml_opc::opc::resolve_part_path(&rel, &chart_rels[0].target);
        let chart = pkg
            .text(&first)
            .expect("read")
            .expect("chart part")
            .to_owned();
        assert!(
            chart.contains("<c:barChart><c:barDir val=\"col\"/><c:grouping val=\"clustered\"/>")
        );
        assert!(chart.contains(&format!(
            "<c:f>{}!$AF$52:$AF$53</c:f>",
            quote_sheet(&sheet_name)
        )));
        assert!(chart
            .contains("<c:pt idx=\"0\"><c:v>5</c:v></c:pt><c:pt idx=\"1\"><c:v>9</c:v></c:pt>"));
        assert!(chart.contains("<c:legend>"));

        // Reopen: the chart paints from the saved part.
        let reopened = crate::edit::XlsxHost::open(&bytes).expect("host");
        let charts = reopened.sheets[0]
            .drawings
            .iter()
            .filter(|d| matches!(d, DrawingObject::Chart { .. }))
            .count();
        assert_eq!(charts, 4);

        // Editing a source cell refreshes the chart text the painter reads.
        s.apply_raw(
            "setCellInput",
            json!({ "sheet": 0, "row": 51, "col": 31, "text": "99" }),
        )
        .expect("edit source");
        let painted = s.host().sheets[0]
            .drawings
            .iter()
            .find_map(|d| match d {
                DrawingObject::Chart { chart_xml, .. } => Some(chart_xml.clone()),
                _ => None,
            })
            .expect("chart drawing");
        assert!(painted.contains("<c:v>99</c:v>"), "{painted}");

        // Each insert is one undo step; undoing all four leaves no chart and no chart-only dirt.
        let target = SelectionTarget::cell(0, 0, 0);
        s.apply_raw(
            "setCellInput",
            json!({ "sheet": 0, "row": 51, "col": 31, "text": "5" }),
        )
        .expect("restore");
        // The two source edits are the newest steps; undo them, then the four inserts one at a time.
        s.dispatch_chrome("edit.undo", &target)
            .expect("undo restore");
        s.dispatch_chrome("edit.undo", &target).expect("undo edit");
        assert_eq!(s.host().charts.len(), 4);
        for expected in [3, 2, 1, 0] {
            s.dispatch_chrome("edit.undo", &target).expect("undo");
            assert_eq!(s.host().charts.len(), expected);
        }
        assert!(s.host().sheets[0]
            .drawings
            .iter()
            .all(|d| !matches!(d, DrawingObject::Chart { part_name, .. } if part_name.starts_with(SESSION_PART_PREFIX))));
    }

    #[test]
    fn catches_move_not_restoring_the_old_anchor_on_undo() {
        // Catches: setChartBox mutating the chart without a snapshot, so undo cannot put it back.
        let mut s = session_with_table();
        insert(&mut s, "line");
        let before = s.host().charts[0].anchor.clone();
        s.apply_raw(
            "setChartBox",
            json!({ "sheet": 0, "id": 1, "x": 500, "y": 300, "w": 240, "h": 160 }),
        )
        .expect("move");
        assert_ne!(s.host().charts[0].anchor, before);
        s.dispatch_chrome("edit.undo", &SelectionTarget::cell(0, 0, 0))
            .expect("undo");
        assert_eq!(s.host().charts[0].anchor, before);
    }

    #[test]
    fn catches_single_cell_selection_not_expanding_or_text_only_range_accepted() {
        // Catches: a one-cell selection charting one cell, or a range with no numbers charting nothing silently.
        let mut s = session_with_table();
        s.apply_raw(
            "insertChart",
            json!({ "sheet": 0, "range": "AF52", "kind": "pie" }),
        )
        .expect("current region");
        assert_eq!(format_range(&s.host().charts[0].range), "AE51:AG53");
        let err = s
            .apply_raw(
                "insertChart",
                json!({ "sheet": 0, "range": "AE51:AE53", "kind": "column" }),
            )
            .expect_err("text only");
        assert!(err.to_string().contains("numbers"), "{err}");
    }
}
