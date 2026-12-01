// SPDX-License-Identifier: MIT
//! Headless range render (#746): an xlsx sheet region as a standalone SVG or a self-contained HTML
//! table, for previews and emails. Cell styling, widths, merges and gridlines come from the same
//! view model the grid painter uses ([`cell_view`], [`create_grid_metrics`]).
//!
//! Output is static: HTML has inline styles only (no `<script>`, no event handlers, no links);
//! every piece of cell text and every style value is escaped or allow-list validated. Wrapped
//! text, rotation, data bars, icons, sparklines and charts are not drawn (charts: follow-up).

use std::fmt::Write as _;

use crate::address::parse_range;
use crate::model::{ActiveWorksheet, CellRange, SheetState, WorkbookSlice};
use crate::sheet_access::{merge_at, CellIndex};
use crate::view::cell_view::{cell_view, CellViewOptions};
use crate::view::metrics::{create_grid_metrics, GridMetrics, GridMetricsOptions};
use crate::view::sheets_ref::AllSheetsRef;
use crate::view::types::{BordersView, CellView, EdgeView, FillView};

/// Most cells a single render may cover. Larger ranges fail with [`RenderError::RANGE_TOO_LARGE`].
pub const MAX_RENDER_CELLS: u64 = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderTarget {
    Svg,
    Html,
}

impl RenderTarget {
    /// Parses the `to` option (`"svg"` or `"html"`).
    pub fn parse(s: &str) -> Result<Self, RenderError> {
        match s {
            "svg" => Ok(Self::Svg),
            "html" => Ok(Self::Html),
            other => Err(RenderError::new(
                RenderError::UNSUPPORTED_TARGET,
                format!("unsupported render target {other:?}; expected \"svg\" or \"html\""),
            )),
        }
    }
}

pub struct RenderRangeOptions<'a> {
    /// Sheet name; `None` renders the workbook's active sheet.
    pub sheet: Option<&'a str>,
    /// A1-style range, e.g. `A1:H40`.
    pub range: &'a str,
    pub to: RenderTarget,
}

/// Failure with a stable machine `code` (surfaced as `NitroError.code`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderError {
    pub code: &'static str,
    pub message: String,
}

impl RenderError {
    pub const RANGE_TOO_LARGE: &'static str = "render_range_too_large";
    pub const INVALID_RANGE: &'static str = "render_invalid_range";
    pub const SHEET_NOT_FOUND: &'static str = "render_sheet_not_found";
    pub const OPEN_FAILED: &'static str = "render_open_failed";
    pub const UNSUPPORTED_TARGET: &'static str = "render_unsupported_target";
    pub const UNSAFE_STYLE: &'static str = "render_unsafe_style";

    fn new(code: &'static str, message: String) -> Self {
        Self { code, message }
    }
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for RenderError {}

/// Renders `opts.range` of one sheet of the `.xlsx` in `bytes`.
pub fn render_range(bytes: &[u8], opts: &RenderRangeOptions<'_>) -> Result<String, RenderError> {
    let range = parse_range(opts.range).ok_or_else(|| {
        RenderError::new(
            RenderError::INVALID_RANGE,
            format!("invalid range {:?}", opts.range),
        )
    })?;
    let cells = (range.end.row - range.start.row) as u64 + 1;
    let cells = cells * ((range.end.col - range.start.col) as u64 + 1);
    if cells > MAX_RENDER_CELLS {
        return Err(RenderError::new(
            RenderError::RANGE_TOO_LARGE,
            format!(
                "range {} covers {cells} cells; the limit is {MAX_RENDER_CELLS}",
                opts.range
            ),
        ));
    }
    let open = |e: String| RenderError::new(RenderError::OPEN_FAILED, e);
    let workbook = crate::load_workbook_meta(bytes).map_err(open)?;
    let sheet_index = match opts.sheet {
        Some(name) => workbook
            .sheets
            .iter()
            .position(|s| s.name == name)
            .ok_or_else(|| {
                RenderError::new(
                    RenderError::SHEET_NOT_FOUND,
                    format!("no sheet named {name:?}"),
                )
            })?,
        None => workbook
            .sheets
            .iter()
            .enumerate()
            .find(|(i, s)| *i == workbook.active_sheet as usize && s.state == SheetState::Visible)
            .or_else(|| {
                workbook
                    .sheets
                    .iter()
                    .enumerate()
                    .find(|(_, s)| s.state == SheetState::Visible)
            })
            .map(|(i, _)| i)
            .ok_or_else(|| {
                RenderError::new(
                    RenderError::SHEET_NOT_FOUND,
                    "workbook has no visible sheet".into(),
                )
            })?,
    };
    let sheet = crate::parse_worksheet_at(bytes, &workbook, sheet_index).map_err(open)?;
    render_sheet_range(&workbook, &sheet, sheet_index, &range, opts.to)
}

struct Layout {
    cols: Vec<u32>,
    rows: Vec<u32>,
    /// Pixel size per visible col/row (hidden are absent).
    col_px: Vec<f64>,
    row_px: Vec<f64>,
}

fn layout(metrics: &GridMetrics, range: &CellRange) -> Layout {
    let cols: Vec<u32> = (range.start.col..=range.end.col)
        .filter(|c| !metrics.is_col_hidden(*c))
        .collect();
    let rows: Vec<u32> = (range.start.row..=range.end.row)
        .filter(|r| !metrics.is_row_hidden(*r))
        .collect();
    let col_px = cols.iter().map(|c| metrics.col_width(*c) as f64).collect();
    let row_px = rows.iter().map(|r| metrics.row_height(*r) as f64).collect();
    Layout {
        cols,
        rows,
        col_px,
        row_px,
    }
}

fn render_sheet_range(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    sheet_index: usize,
    range: &CellRange,
    to: RenderTarget,
) -> Result<String, RenderError> {
    let metrics = create_grid_metrics(
        sheet,
        GridMetricsOptions {
            zoom: Some(100.0),
            extra_rows: Some(0),
            extra_cols: Some(0),
            ..GridMetricsOptions::default()
        },
    );
    let lay = layout(&metrics, range);
    let index = CellIndex::build(sheet);
    let view_at = |row: u32, col: u32| -> CellView {
        cell_view(
            workbook,
            sheet,
            &index,
            row,
            col,
            CellViewOptions {
                sheet_index: Some(sheet_index),
                all_sheets: Some(AllSheetsRef::Dense(&[])),
                ..CellViewOptions::default()
            },
        )
    };
    match to {
        RenderTarget::Html => html(sheet, range, &lay, &view_at),
        RenderTarget::Svg => svg(sheet, range, &lay, &view_at),
    }
}

/// The merge covering `(row, col)` clipped to `range`, with its true origin.
fn merge_info(
    sheet: &ActiveWorksheet,
    range: &CellRange,
    row: u32,
    col: u32,
) -> Option<(CellRange, CellRange)> {
    let m = merge_at(sheet, row, col)?;
    let clipped = CellRange {
        start: crate::model::CellAddress {
            row: m.start.row.max(range.start.row),
            col: m.start.col.max(range.start.col),
        },
        end: crate::model::CellAddress {
            row: m.end.row.min(range.end.row),
            col: m.end.col.min(range.end.col),
        },
    };
    Some((m.clone(), clipped))
}

// ---- escaping and style validation -------------------------------------------------------------

fn esc(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            // XML 1.0 forbids most control characters; they would break the SVG document.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
}

/// CSS values come from the workbook (colours, font names). Only a conservative character set is
/// allowed into a `style`/attribute value; anything else is an error, never silently dropped.
fn css(value: &str) -> Result<&str, RenderError> {
    let ok = !value.is_empty()
        && value.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '#' | '%' | '.' | ',' | '(' | ')' | ' ' | '-' | '_')
        });
    if ok {
        Ok(value)
    } else {
        Err(RenderError::new(
            RenderError::UNSAFE_STYLE,
            format!("style value {value:?} contains characters outside the render allow-list"),
        ))
    }
}

fn solid_fill(fill: &Option<FillView>) -> Result<Option<&str>, RenderError> {
    match fill {
        Some(FillView::Background { background }) => css(background).map(Some),
        Some(FillView::Pattern { bg, .. }) => css(bg).map(Some),
        // Gradients are CSS-only; the static render leaves them unfilled.
        Some(FillView::Gradient { .. }) | None => Ok(None),
    }
}

fn edge_css(name: &str, e: &Option<EdgeView>, out: &mut String) -> Result<(), RenderError> {
    if let Some(e) = e {
        let _ = write!(
            out,
            "border-{name}:{}px {} {};",
            e.width_px,
            css(&e.style)?,
            css(&e.color)?
        );
    }
    Ok(())
}

fn text_align(v: &CellView) -> &'static str {
    match v.h_align.as_str() {
        "right" => "right",
        "center" | "centerContinuous" => "center",
        _ => "left",
    }
}

// ---- HTML --------------------------------------------------------------------------------------

type ViewAt<'a> = dyn Fn(u32, u32) -> CellView + 'a;

fn html(
    sheet: &ActiveWorksheet,
    range: &CellRange,
    lay: &Layout,
    view_at: &ViewAt<'_>,
) -> Result<String, RenderError> {
    let gridlines = sheet.view.show_grid_lines;
    let total_w: f64 = lay.col_px.iter().sum();
    let mut out = String::new();
    let _ = write!(
        out,
        "<table style=\"border-collapse:collapse;table-layout:fixed;width:{total_w}px\">\n<colgroup>"
    );
    for w in &lay.col_px {
        let _ = write!(out, "<col style=\"width:{w}px\">");
    }
    out.push_str("</colgroup>\n<tbody>\n");
    for (ri, &row) in lay.rows.iter().enumerate() {
        let _ = writeln!(out, "<tr style=\"height:{}px\">", lay.row_px[ri]);
        for &col in &lay.cols {
            let (origin, colspan, rowspan) = match merge_info(sheet, range, row, col) {
                Some((m, clipped)) => {
                    if clipped.start.row != row || clipped.start.col != col {
                        continue; // covered by the merge anchor
                    }
                    let cs = lay
                        .cols
                        .iter()
                        .filter(|c| **c >= clipped.start.col && **c <= clipped.end.col)
                        .count();
                    let rs = lay
                        .rows
                        .iter()
                        .filter(|r| **r >= clipped.start.row && **r <= clipped.end.row)
                        .count();
                    ((m.start.row, m.start.col), cs, rs)
                }
                None => ((row, col), 1, 1),
            };
            let v = view_at(origin.0, origin.1);
            let mut style = String::from("padding:0 2px;overflow:hidden;white-space:nowrap;");
            let _ = write!(
                style,
                "text-align:{};vertical-align:{};",
                text_align(&v),
                match v.v_align.as_str() {
                    "top" => "top",
                    "center" => "middle",
                    _ => "bottom",
                }
            );
            let f = &v.font;
            let _ = write!(
                style,
                "font-family:{};font-size:{}px;color:{};",
                css(&f.family)?,
                f.size_px,
                css(&f.color)?
            );
            if f.bold {
                style.push_str("font-weight:bold;");
            }
            if f.italic {
                style.push_str("font-style:italic;");
            }
            match (f.underline.is_some(), f.strike) {
                (true, true) => style.push_str("text-decoration:underline line-through;"),
                (true, false) => style.push_str("text-decoration:underline;"),
                (false, true) => style.push_str("text-decoration:line-through;"),
                _ => {}
            }
            if let Some(bg) = solid_fill(&v.fill)? {
                let _ = write!(style, "background-color:{bg};");
            }
            if gridlines {
                style.push_str("border:1px solid #d4d4d4;");
            }
            let b: &BordersView = &v.borders;
            edge_css("top", &b.top, &mut style)?;
            edge_css("right", &b.right, &mut style)?;
            edge_css("bottom", &b.bottom, &mut style)?;
            edge_css("left", &b.left, &mut style)?;
            out.push_str("<td");
            if colspan > 1 {
                let _ = write!(out, " colspan=\"{colspan}\"");
            }
            if rowspan > 1 {
                let _ = write!(out, " rowspan=\"{rowspan}\"");
            }
            let _ = write!(out, " style=\"{style}\">");
            esc(&v.text, &mut out);
            out.push_str("</td>\n");
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</tbody>\n</table>\n");
    Ok(out)
}

// ---- SVG ---------------------------------------------------------------------------------------

fn svg(
    sheet: &ActiveWorksheet,
    range: &CellRange,
    lay: &Layout,
    view_at: &ViewAt<'_>,
) -> Result<String, RenderError> {
    let gridlines = sheet.view.show_grid_lines;
    let mut xs = vec![0.0];
    for w in &lay.col_px {
        xs.push(xs.last().unwrap() + w);
    }
    let mut ys = vec![0.0];
    for h in &lay.row_px {
        ys.push(ys.last().unwrap() + h);
    }
    let (w, h) = (*xs.last().unwrap(), *ys.last().unwrap());
    let mut out = String::new();
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">"
    );
    let _ = writeln!(out, "<rect width=\"{w}\" height=\"{h}\" fill=\"#FFFFFF\"/>");
    let mut text_layer = String::new();
    let mut line_layer = String::new();
    for (ri, &row) in lay.rows.iter().enumerate() {
        for (ci, &col) in lay.cols.iter().enumerate() {
            let (origin, c1, r1) = match merge_info(sheet, range, row, col) {
                Some((m, clipped)) => {
                    if clipped.start.row != row || clipped.start.col != col {
                        continue;
                    }
                    let last_c = lay
                        .cols
                        .iter()
                        .rposition(|c| *c <= clipped.end.col)
                        .unwrap_or(ci);
                    let last_r = lay
                        .rows
                        .iter()
                        .rposition(|r| *r <= clipped.end.row)
                        .unwrap_or(ri);
                    ((m.start.row, m.start.col), last_c + 1, last_r + 1)
                }
                None => ((row, col), ci + 1, ri + 1),
            };
            let (x, y) = (xs[ci], ys[ri]);
            let (cw, ch) = (xs[c1] - x, ys[r1] - y);
            let v = view_at(origin.0, origin.1);
            if let Some(bg) = solid_fill(&v.fill)? {
                let _ = writeln!(
                    out,
                    "<rect x=\"{x}\" y=\"{y}\" width=\"{cw}\" height=\"{ch}\" fill=\"{bg}\"/>"
                );
            }
            if gridlines {
                let _ = writeln!(
                    line_layer,
                    "<rect x=\"{x}\" y=\"{y}\" width=\"{cw}\" height=\"{ch}\" fill=\"none\" stroke=\"#d4d4d4\" stroke-width=\"1\"/>"
                );
            }
            let b = &v.borders;
            for (e, x1, y1, x2, y2) in [
                (&b.top, x, y, x + cw, y),
                (&b.bottom, x, y + ch, x + cw, y + ch),
                (&b.left, x, y, x, y + ch),
                (&b.right, x + cw, y, x + cw, y + ch),
            ] {
                if let Some(e) = e {
                    let dash = match e.style.as_str() {
                        "dashed" => " stroke-dasharray=\"4 2\"",
                        "dotted" => " stroke-dasharray=\"1 2\"",
                        _ => "",
                    };
                    let _ = writeln!(
                        line_layer,
                        "<line x1=\"{x1}\" y1=\"{y1}\" x2=\"{x2}\" y2=\"{y2}\" stroke=\"{}\" stroke-width=\"{}\"{dash}/>",
                        css(&e.color)?,
                        e.width_px
                    );
                }
            }
            if v.text.is_empty() {
                continue;
            }
            let f = &v.font;
            let (anchor, tx) = match text_align(&v) {
                "right" => ("end", cw - 2.0),
                "center" => ("middle", cw / 2.0),
                _ => ("start", 2.0),
            };
            let (baseline, ty) = match v.v_align.as_str() {
                "top" => ("hanging", 2.0),
                "center" => ("central", ch / 2.0),
                _ => ("alphabetic", ch - 3.0),
            };
            // A nested <svg> clips the text to its cell.
            let _ = write!(
                text_layer,
                "<svg x=\"{x}\" y=\"{y}\" width=\"{cw}\" height=\"{ch}\"><text x=\"{tx}\" y=\"{ty}\" text-anchor=\"{anchor}\" dominant-baseline=\"{baseline}\" font-family=\"{}\" font-size=\"{}\" fill=\"{}\"",
                css(&f.family)?,
                f.size_px,
                css(&f.color)?
            );
            if f.bold {
                text_layer.push_str(" font-weight=\"bold\"");
            }
            if f.italic {
                text_layer.push_str(" font-style=\"italic\"");
            }
            if f.underline.is_some() || f.strike {
                let _ = write!(
                    text_layer,
                    " text-decoration=\"{}\"",
                    match (f.underline.is_some(), f.strike) {
                        (true, true) => "underline line-through",
                        (true, false) => "underline",
                        _ => "line-through",
                    }
                );
            }
            text_layer.push('>');
            esc(&v.text, &mut text_layer);
            text_layer.push_str("</text></svg>\n");
        }
    }
    out.push_str(&line_layer);
    out.push_str(&text_layer);
    out.push_str("</svg>\n");
    Ok(out)
}
