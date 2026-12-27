// SPDX-License-Identifier: MIT
//! Print setup and pagination of one worksheet.
//!
//! `print_setup` reads `pageSetup`, `pageMargins`, `printOptions` and `sheetPr/pageSetUpPr` from the
//! sheet's [`PageLayout`] (what the Page Layout tab edits). `plan` splits the print range into pages in
//! Excel's default order (down, then over); fit to page picks the largest scale at which the range
//! fits the pages asked for. The pages are painted by `render::print_page` with the ordinary cell
//! painter, so the printout shows what the grid shows. Nothing here defaults a value the file got
//! wrong: a malformed attribute or a setup that cannot print is a typed [`PrintError`].

use serde_json::{json, Value};

use crate::model::{ActiveWorksheet, CellAddress, CellRange, WorkbookSlice};
use crate::page_layout::{read_title_spans, PageLayout, TitleSpans, PRINT_AREA, PRINT_TITLES};
use crate::sheet_access::used_range;
use crate::view::anchors::anchor_to_pixel_box;
use crate::view::metrics::{create_grid_metrics, GridMetricsOptions};

/// CSS pixels per inch.
const PX_PER_IN: f64 = 96.0;
/// More pages than this is a mistake (a whole-sheet print area), not a document.
pub const MAX_PRINT_PAGES: usize = 2000;

#[derive(Debug, Clone, PartialEq)]
pub struct PrintError {
    pub code: &'static str,
    pub message: String,
}

impl PrintError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Page margins in inches.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Margins {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PrintSetup {
    /// Paper (portrait) in inches.
    pub paper: (f64, f64),
    pub landscape: bool,
    pub margins: Margins,
    pub scale: f64,
    /// Fit to page: `(pages wide, pages tall)`, 0 for automatic. `scale` then holds the scale the fit chose.
    pub fit: Option<(u32, u32)>,
    pub grid_lines: bool,
    pub headings: bool,
    pub h_centered: bool,
    pub v_centered: bool,
    pub over_then_down: bool,
    /// Rows and columns repeated on every page that starts beyond them (`_xlnm.Print_Titles`).
    pub titles: TitleSpans,
    /// Things the file asks for that this print does not do, said out loud.
    pub notes: Vec<String>,
}

pub(crate) fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!(" {name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let len = tag[start..].find('"')?;
    Some(&tag[start..start + len])
}

fn flag(tag: &str, name: &str) -> Result<bool, PrintError> {
    match attr(tag, name) {
        None => Ok(false),
        Some("1" | "true") => Ok(true),
        Some("0" | "false") => Ok(false),
        Some(v) => Err(PrintError::new(
            "print_setup_invalid",
            format!("{name}=\"{v}\" is not a boolean"),
        )),
    }
}

fn number(tag: &str, name: &str) -> Result<Option<f64>, PrintError> {
    match attr(tag, name) {
        None => Ok(None),
        Some(v) => v
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n >= 0.0)
            .map(Some)
            .ok_or_else(|| {
                PrintError::new(
                    "print_setup_invalid",
                    format!("{name}=\"{v}\" is not a non-negative number"),
                )
            }),
    }
}

/// Paper size by the `paperSize` code of ECMA-376 18.18.? (portrait inches): Letter, Tabloid, Legal, A3 and A4.
fn paper_inches(code: u32) -> Option<(f64, f64)> {
    match code {
        1 => Some((8.5, 11.0)),
        3 => Some((11.0, 17.0)),
        5 => Some((8.5, 14.0)),
        8 => Some((297.0 / 25.4, 420.0 / 25.4)),
        9 => Some((210.0 / 25.4, 297.0 / 25.4)),
        _ => None,
    }
}

/// Read the print setup out of a worksheet part's XML. Missing elements take Excel's own defaults
/// (Letter, portrait, 100 %, "Normal" margins, no gridlines or headings); present ones must be valid.
pub fn parse_print_setup(xml: &str) -> Result<PrintSetup, PrintError> {
    if !xml.contains("<sheetData") {
        return Err(PrintError::new(
            "print_setup_invalid",
            "worksheet part has no sheetData",
        ));
    }
    print_setup(&PageLayout::read(xml))
}

/// The print setup a sheet's [`PageLayout`] holds. Missing elements take Excel's own defaults (Letter, portrait,
/// 100 %, "Normal" margins, no gridlines or headings); present ones must be valid.
pub fn print_setup(layout: &PageLayout) -> Result<PrintSetup, PrintError> {
    let mut notes = Vec::new();
    let mut paper = (8.5, 11.0);
    let mut landscape = false;
    let mut scale = 100.0;
    let mut over_then_down = false;
    if let Some(t) = layout.page_setup.as_deref() {
        if let Some(code) = attr(t, "paperSize") {
            let n: u32 = code.parse().map_err(|_| {
                PrintError::new(
                    "print_setup_invalid",
                    format!("paperSize=\"{code}\" is not a whole number"),
                )
            })?;
            match paper_inches(n) {
                Some(p) => paper = p,
                None => notes.push(format!(
                    "paperSize {n} is not supported (Letter, Legal, A4, A3 and Tabloid are); printing on Letter"
                )),
            }
        }
        match attr(t, "orientation") {
            None | Some("default" | "portrait") => {}
            Some("landscape") => landscape = true,
            Some(v) => {
                return Err(PrintError::new(
                    "print_setup_invalid",
                    format!("orientation=\"{v}\" is not portrait or landscape"),
                ))
            }
        }
        if let Some(s) = number(t, "scale")? {
            if !(10.0..=400.0).contains(&s) {
                return Err(PrintError::new(
                    "print_setup_invalid",
                    format!("scale=\"{s}\" is outside 10 to 400"),
                ));
            }
            scale = s;
        }
        match attr(t, "pageOrder") {
            None | Some("downThenOver") => {}
            Some("overThenDown") => over_then_down = true,
            Some(v) => {
                return Err(PrintError::new(
                    "print_setup_invalid",
                    format!("pageOrder=\"{v}\" is not downThenOver or overThenDown"),
                ))
            }
        }
    }
    let mut fit = None;
    if let Some(t) = layout.page_set_up_pr.as_deref() {
        if flag(t, "fitToPage")? {
            let pages = |name: &str| -> Result<u32, PrintError> {
                match number(layout.page_setup.as_deref().unwrap_or(""), name)? {
                    None => Ok(1),
                    Some(n)
                        if n.fract() == 0.0
                            && n <= f64::from(crate::page_layout::MAX_FIT_PAGES) =>
                    {
                        Ok(n as u32)
                    }
                    Some(n) => Err(PrintError::new(
                        "print_setup_invalid",
                        format!("{name}=\"{n}\" is not a whole number of pages"),
                    )),
                }
            };
            fit = Some((pages("fitToWidth")?, pages("fitToHeight")?));
        }
    }
    let mut margins = Margins {
        left: 0.7,
        right: 0.7,
        top: 0.75,
        bottom: 0.75,
    };
    if let Some(t) = layout.page_margins.as_deref() {
        for (name, slot) in [
            ("left", &mut margins.left),
            ("right", &mut margins.right),
            ("top", &mut margins.top),
            ("bottom", &mut margins.bottom),
        ] {
            *slot = number(t, name)?.ok_or_else(|| {
                PrintError::new(
                    "print_setup_invalid",
                    format!("pageMargins has no {name} attribute"),
                )
            })?;
        }
    }
    let (mut grid_lines, mut headings, mut h_centered, mut v_centered) =
        (false, false, false, false);
    if let Some(t) = layout.print_options.as_deref() {
        grid_lines = flag(t, "gridLines")?;
        headings = flag(t, "headings")?;
        h_centered = flag(t, "horizontalCentered")?;
        v_centered = flag(t, "verticalCentered")?;
    }
    Ok(PrintSetup {
        paper,
        landscape,
        margins,
        scale,
        fit,
        grid_lines,
        headings,
        h_centered,
        v_centered,
        over_then_down,
        titles: TitleSpans::default(),
        notes,
    })
}

/// One printed page: the cells it holds and where its grid sits on the paper (CSS px).
#[derive(Debug, Clone, PartialEq)]
pub struct PrintPage {
    pub row0: u32,
    pub row1: u32,
    pub col0: u32,
    pub col1: u32,
    /// Size of the painted grid, headings included.
    pub width: i32,
    pub height: i32,
    /// Offset of the grid from the paper's top-left corner.
    pub x: f64,
    pub y: f64,
    /// The repeated title rows / columns this page starts with (before its own `row0` / `col0`); `None` when the page
    /// starts at or inside them, or the sheet has none.
    pub title_rows: Option<(u32, u32)>,
    pub title_cols: Option<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PrintPlan {
    /// Paper in CSS px, orientation applied.
    pub page_width: f64,
    pub page_height: f64,
    pub range: CellRange,
    pub setup: PrintSetup,
    pub pages: Vec<PrintPage>,
}

/// Split `start..=end` into runs whose summed `size` fits `avail`; zero-size (hidden) indexes never
/// open a run. A single index larger than `avail` gets a run of its own. A run that opens at index `i` leaves `reserve(i)`
/// of the room to the repeated titles it will start with.
fn split_axis(
    start: u32,
    end: u32,
    avail: i32,
    size: impl Fn(u32) -> i32,
    reserve: impl Fn(u32) -> i32,
) -> Vec<(u32, u32)> {
    let mut runs = Vec::new();
    let mut open: Option<(u32, u32)> = None;
    let mut used = 0;
    let mut room = avail;
    for i in start..=end {
        let s = size(i);
        if s == 0 {
            if let Some((_, last)) = open.as_mut() {
                *last = i;
            }
            continue;
        }
        if open.is_some() && used + s > room {
            runs.extend(open.take());
            used = 0;
        }
        if open.is_none() {
            room = avail - reserve(i);
        }
        let run = open.get_or_insert((i, i));
        run.1 = i;
        used += s;
    }
    runs.extend(open);
    runs
}

/// The last row and column any drawing reaches (the cell under its bottom-right pixel), at 100%.
fn drawings_end(sheet: &ActiveWorksheet) -> Option<CellAddress> {
    if sheet.drawings.is_empty() {
        return None;
    }
    let metrics = create_grid_metrics(
        sheet,
        GridMetricsOptions {
            zoom: Some(100.0),
            ignore_freeze: true,
            ..GridMetricsOptions::default()
        },
    );
    let mut end = CellAddress { row: 0, col: 0 };
    for drawing in &sheet.drawings {
        let b = anchor_to_pixel_box(drawing.anchor(), &metrics);
        end.col = end.col.max(metrics.col_at(b.x + b.w - 1));
        end.row = end.row.max(metrics.row_at(b.y + b.h - 1));
    }
    Some(end)
}

/// The range to print: the print area when the sheet has one, else A1 to the last used cell
/// (what Excel prints), widened to take in every drawing (chart, picture, shape). A sheet with
/// nothing on it has nothing to print.
pub fn print_range(
    sheet: &ActiveWorksheet,
    print_area: Option<&CellRange>,
) -> Result<CellRange, PrintError> {
    if let Some(area) = print_area {
        return Ok(area.clone());
    }
    let drawings = drawings_end(sheet);
    let mut end = match (used_range(sheet), drawings) {
        (Some(used), _) => used.end,
        (None, Some(end)) => end,
        (None, None) => {
            return Err(PrintError::new(
                "print_empty",
                format!("sheet \"{}\" has nothing to print", sheet.name),
            ))
        }
    };
    if let Some(d) = drawings {
        end.row = end.row.max(d.row);
        end.col = end.col.max(d.col);
    }
    for m in &sheet.merges {
        end.row = end.row.max(m.end.row);
        end.col = end.col.max(m.end.col);
    }
    Ok(CellRange {
        start: CellAddress { row: 0, col: 0 },
        end,
    })
}

pub fn plan(
    sheet: &ActiveWorksheet,
    range: CellRange,
    mut setup: PrintSetup,
) -> Result<PrintPlan, PrintError> {
    let (pw, ph) = if setup.landscape {
        (setup.paper.1, setup.paper.0)
    } else {
        setup.paper
    };
    let (page_width, page_height) = (pw * PX_PER_IN, ph * PX_PER_IN);
    let m = setup.margins;
    let avail_w = page_width - (m.left + m.right) * PX_PER_IN;
    let avail_h = page_height - (m.top + m.bottom) * PX_PER_IN;
    if avail_w < 1.0 || avail_h < 1.0 {
        return Err(PrintError::new(
            "print_setup_invalid",
            "the page margins leave no room on the paper",
        ));
    }
    // The pages at one scale. Frozen panes hide scrolled-off rows and columns on screen; paper has no panes.
    let at_scale = |scale: f64| {
        let metrics = create_grid_metrics(
            sheet,
            GridMetricsOptions {
                zoom: Some(scale),
                headers: Some(setup.headings),
                ignore_freeze: true,
                ..GridMetricsOptions::default()
            },
        );
        let head = crate::render::header_sizes(sheet, &metrics, range.end.row);
        let cells_w = avail_w as i32 - head.w;
        let cells_h = avail_h as i32 - head.h;
        if cells_w < 1 || cells_h < 1 {
            return Err(PrintError::new(
                "print_setup_invalid",
                "the headings leave no room on the paper",
            ));
        }
        // A page that starts beyond the title rows (columns) opens with them, so they take their room off the page.
        let title_h = setup
            .titles
            .rows
            .map_or(0, |(a, b)| metrics.row_top(b + 1) - metrics.row_top(a));
        let title_w = setup
            .titles
            .cols
            .map_or(0, |(a, b)| metrics.col_left(b + 1) - metrics.col_left(a));
        let repeats =
            |titles: Option<(u32, u32)>, end: u32| titles.is_some_and(|(_, last)| end > last);
        if repeats(setup.titles.rows, range.end.row) && title_h >= cells_h {
            return Err(PrintError::new(
                "print_titles_invalid",
                "the rows to repeat at the top leave no room for any other row on the page",
            ));
        }
        if repeats(setup.titles.cols, range.end.col) && title_w >= cells_w {
            return Err(PrintError::new(
                "print_titles_invalid",
                "the columns to repeat at the left leave no room for any other column on the page",
            ));
        }
        let col_runs = split_axis(
            range.start.col,
            range.end.col,
            cells_w,
            |c| metrics.col_width(c),
            |c| match setup.titles.cols {
                Some((_, last)) if c > last => title_w,
                _ => 0,
            },
        );
        let row_runs = split_axis(
            range.start.row,
            range.end.row,
            cells_h,
            |r| metrics.row_height(r),
            |r| match setup.titles.rows {
                Some((_, last)) if r > last => title_h,
                _ => 0,
            },
        );
        Ok((metrics, head, col_runs, row_runs))
    };
    // Fit to page: Excel only shrinks, and stops at 10 %. The page count falls as the scale does, so search for the
    // largest whole percent that fits.
    let mut scale = setup.scale;
    if let Some((wide, tall)) = setup.fit {
        let fits = |s: u32| {
            at_scale(f64::from(s)).is_ok_and(|(_, _, cols, rows)| {
                (wide == 0 || cols.len() <= wide as usize)
                    && (tall == 0 || rows.len() <= tall as usize)
            })
        };
        let (mut low, mut high) = (10, 100);
        scale = f64::from(if fits(high) {
            high
        } else if !fits(low) {
            low
        } else {
            while high - low > 1 {
                let mid = (low + high) / 2;
                if fits(mid) {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            low
        });
    }
    let (metrics, head, col_runs, row_runs) = at_scale(scale)?;
    setup.scale = scale;
    let total = col_runs.len().saturating_mul(row_runs.len());
    if total == 0 {
        return Err(PrintError::new(
            "print_empty",
            "every row or column of the print range is hidden",
        ));
    }
    if total > MAX_PRINT_PAGES {
        return Err(PrintError::new(
            "print_too_large",
            format!("the print range needs {total} pages; the limit is {MAX_PRINT_PAGES}"),
        ));
    }
    let mut pages = Vec::with_capacity(total);
    let mut push = |&(col0, col1): &(u32, u32), &(row0, row1): &(u32, u32)| {
        let title_rows = setup.titles.rows.filter(|(_, last)| row0 > *last);
        let title_cols = setup.titles.cols.filter(|(_, last)| col0 > *last);
        let title_w = title_cols.map_or(0, |(a, b)| metrics.col_left(b + 1) - metrics.col_left(a));
        let title_h = title_rows.map_or(0, |(a, b)| metrics.row_top(b + 1) - metrics.row_top(a));
        let width = head.w + title_w + metrics.col_left(col1 + 1) - metrics.col_left(col0);
        let height = head.h + title_h + metrics.row_top(row1 + 1) - metrics.row_top(row0);
        let x = m.left * PX_PER_IN
            + if setup.h_centered {
                (avail_w - f64::from(width)).max(0.0) / 2.0
            } else {
                0.0
            };
        let y = m.top * PX_PER_IN
            + if setup.v_centered {
                (avail_h - f64::from(height)).max(0.0) / 2.0
            } else {
                0.0
            };
        pages.push(PrintPage {
            row0,
            row1,
            col0,
            col1,
            width,
            height,
            x,
            y,
            title_rows,
            title_cols,
        });
    };
    if setup.over_then_down {
        for r in &row_runs {
            for c in &col_runs {
                push(c, r);
            }
        }
    } else {
        for c in &col_runs {
            for r in &row_runs {
                push(c, r);
            }
        }
    }
    Ok(PrintPlan {
        page_width,
        page_height,
        range,
        setup,
        pages,
    })
}

/// Plan the printout of worksheet `index`: its print setup (as edited, when it was), its print area (or used range), and
/// the pages. `sheet` must be fully parsed, not the viewer's windowed first view.
pub fn plan_sheet(
    workbook: &WorkbookSlice,
    index: usize,
    sheet: &ActiveWorksheet,
) -> Result<PrintPlan, PrintError> {
    let stub = workbook
        .sheets
        .get(index)
        .ok_or_else(|| PrintError::new("print_empty", "no such sheet"))?;
    let scoped = |name: &str| {
        workbook
            .defined_names
            .iter()
            .find(|n| n.name == name && n.local_sheet == Some(index as u32))
    };
    // The loader lifts a print area it can read into the page setup; the editor keeps it among the names. What neither
    // can read (several ranges, a formula) stays a name that cannot be printed yet.
    let area = match scoped(PRINT_AREA) {
        Some(name) => Some(
            crate::workbook::match_print_area_formula(&name.formula)
                .and_then(crate::address::parse_range)
                .ok_or_else(|| {
                    PrintError::new(
                        "print_area_unsupported",
                        format!(
                            "the print area of \"{}\" is not a single range; it cannot be printed yet",
                            stub.name
                        ),
                    )
                })?,
        ),
        None => stub.page_setup.as_ref().and_then(|p| p.print_area.clone()),
    };
    let mut setup = print_setup(&sheet.page_layout)?;
    if let Some(name) = scoped(PRINT_TITLES) {
        setup.titles = read_title_spans(&name.formula, &stub.name).map_err(|why| {
            PrintError::new(
                "print_titles_invalid",
                format!(
                    "the print titles of \"{}\" cannot be read ({why}); fix or clear them in the Page Layout tab",
                    stub.name
                ),
            )
        })?;
    }
    let range = print_range(sheet, area.as_ref())?;
    plan(sheet, range, setup)
}

impl PrintPlan {
    pub fn to_json(&self, sheet_name: &str) -> Value {
        json!({
            "format": "xlsx",
            "sheet": sheet_name,
            "pageWidth": self.page_width,
            "pageHeight": self.page_height,
            "pages": self.pages.iter().map(|p| json!({
                "x": p.x, "y": p.y, "width": p.width, "height": p.height,
                "rows": [p.row0, p.row1], "cols": [p.col0, p.col1],
                "titleRows": p.title_rows, "titleCols": p.title_cols,
            })).collect::<Vec<_>>(),
            "notes": self.setup.notes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_indexes_never_open_a_page_and_oversize_gets_its_own() {
        // Catches: a hidden row at a page boundary printing an empty page, and a row taller than the
        // page being dropped instead of printed alone.
        let sizes = [0, 20, 20, 0, 0, 20, 500, 20];
        let runs = split_axis(0, 7, 45, |i| sizes[i as usize], |_| 0);
        assert_eq!(runs, vec![(1, 4), (5, 5), (6, 6), (7, 7)]);
    }

    fn blank_sheet() -> ActiveWorksheet {
        ActiveWorksheet {
            name: "S".into(),
            sheet_id: 1,
            state: crate::model::SheetState::Visible,
            part_name: None,
            default_row_height: 15.0,
            default_col_width: None,
            format: None,
            view: crate::sheet_props::default_sheet_view(),
            columns: Vec::new(),
            merges: Vec::new(),
            row_info: Default::default(),
            cell_store: None,
            cells: Vec::new(),
            cell_pos: Default::default(),
            data_validations: Vec::new(),
            notes: Vec::new(),
            hyperlinks: Vec::new(),
            ext_lst: Vec::new(),
            sparkline_groups: Vec::new(),
            drawings: Vec::new(),
            conditional_formats: Vec::new(),
            auto_filter: None,
            pivot_tables: Vec::new(),
            tables: Vec::new(),
            data_tables: Vec::new(),
            dimension: None,
            fitted: Default::default(),
            ignored_errors: Vec::new(),
            page_layout: Default::default(),
        }
    }

    fn sheet_with_drawing(to: crate::model::DrawingMarker) -> ActiveWorksheet {
        use crate::model::{DrawingAnchor, DrawingMarker, DrawingObject};
        let mut sheet = blank_sheet();
        sheet.push_cell(crate::model::DumpCell {
            row: 0,
            col: 0,
            value: crate::model::DumpCellValue::Number(1.0),
            type_tag: None,
            formula: None,
            style_id: None,
            ext: None,
        });
        sheet.drawings.push(DrawingObject::Unsupported {
            anchor: DrawingAnchor {
                from: DrawingMarker {
                    row: 4,
                    col: 12,
                    row_offset: 0,
                    col_offset: 0,
                },
                to: Some(to),
                ext: None,
                edit_as: Default::default(),
            },
            description: "chart".into(),
        });
        sheet
    }

    #[test]
    fn print_range_takes_in_a_drawing_beyond_the_cells() {
        // Catches: a chart right of or below the data being cut from the printout, because the print range
        // stopped at the last used cell; and a drawing that ends exactly on a cell edge printing an extra
        // blank row and column.
        use crate::model::DrawingMarker;
        let marker = |row, col, row_offset, col_offset| DrawingMarker {
            row,
            col,
            row_offset,
            col_offset,
        };
        let sheet = sheet_with_drawing(marker(30, 15, 9_525, 9_525));
        let range = print_range(&sheet, None).unwrap();
        assert_eq!(
            (range.end.row, range.end.col),
            (30, 15),
            "reaches into the cell"
        );
        let sheet = sheet_with_drawing(marker(30, 15, 0, 0));
        let range = print_range(&sheet, None).unwrap();
        assert_eq!(
            (range.end.row, range.end.col),
            (29, 14),
            "ends on the cell edge"
        );
        assert_eq!(range.start, CellAddress { row: 0, col: 0 });
    }

    /// The plan of a sheet whose used range is A1 to (`rows`, `cols`), on Letter portrait at 100 %, with `titles`.
    fn plan_with_titles(
        rows: u32,
        cols: u32,
        area: Option<CellRange>,
        titles: TitleSpans,
    ) -> PrintPlan {
        let mut sheet = blank_sheet();
        for (row, col) in [(0, 0), (rows - 1, cols - 1)] {
            sheet.push_cell(crate::model::DumpCell {
                row,
                col,
                value: crate::model::DumpCellValue::Number(1.0),
                type_tag: None,
                formula: None,
                style_id: None,
                ext: None,
            });
        }
        let mut setup = print_setup(&PageLayout::default()).unwrap();
        setup.titles = titles;
        let range = print_range(&sheet, area.as_ref()).unwrap();
        plan(&sheet, range, setup).unwrap()
    }

    const TWO_ROWS: Option<(u32, u32)> = Some((0, 1));
    const FIRST_COL: Option<(u32, u32)> = Some((0, 0));

    #[test]
    fn title_rows_open_every_later_page_without_doubling_the_first() {
        // Catches: print titles that never repeat (pages 2 and 3 starting at their own first row), page 1 printing them
        // twice, and a page that does not leave room for them (its rows pushed past the paper's bottom margin).
        let plain = plan_with_titles(120, 1, None, TitleSpans::default());
        let titled = plan_with_titles(
            120,
            1,
            None,
            TitleSpans {
                rows: TWO_ROWS,
                cols: None,
            },
        );
        assert_eq!(plain.pages.len(), 3);
        assert_eq!(titled.pages.len(), 3);
        assert_eq!(
            titled.pages[0].title_rows, None,
            "page 1 already starts with them"
        );
        assert_eq!(titled.pages[0].height, plain.pages[0].height);
        for page in &titled.pages[1..] {
            assert_eq!(page.title_rows, TWO_ROWS, "{page:?}");
            assert!(page.row0 > 1);
        }
        assert!(
            titled.pages[1].row0 < plain.pages[1].row1 + 1,
            "the repeated rows take room: a page holds fewer rows of its own"
        );
        let paper = titled.page_height - 2.0 * 0.75 * 96.0;
        for page in &titled.pages {
            assert!(
                f64::from(page.height) <= paper,
                "{page:?} overflows {paper}"
            );
        }
    }

    #[test]
    fn title_columns_open_every_page_across() {
        // Catches: columns to repeat at left ignored, repeated on the pages down the first column band (where they are
        // already), or not counted in the page width.
        let titled = plan_with_titles(
            3,
            25,
            None,
            TitleSpans {
                rows: None,
                cols: FIRST_COL,
            },
        );
        let plain = plan_with_titles(3, 25, None, TitleSpans::default());
        assert_eq!(plain.pages.len(), 3);
        assert_eq!(titled.pages[0].title_cols, None);
        assert!(titled.pages[1..].iter().all(|p| p.title_cols == FIRST_COL));
        assert!(titled.pages.len() >= plain.pages.len());
        let paper = titled.page_width - 2.0 * 0.7 * 96.0;
        assert!(titled.pages.iter().all(|p| f64::from(p.width) <= paper));
    }

    #[test]
    fn rows_and_columns_together_repeat_independently() {
        // Catches: titles of one kind switching the other off, or the corner page (right of the columns and below the
        // rows) missing either.
        let titled = plan_with_titles(
            120,
            25,
            None,
            TitleSpans {
                rows: TWO_ROWS,
                cols: FIRST_COL,
            },
        );
        assert!(titled.pages.len() >= 9);
        for p in &titled.pages {
            assert_eq!(p.title_rows.is_some(), p.row0 > 1, "{p:?}");
            assert_eq!(p.title_cols.is_some(), p.col0 > 0, "{p:?}");
        }
        assert!(titled
            .pages
            .iter()
            .any(|p| p.title_rows.is_some() && p.title_cols.is_some()));
    }

    #[test]
    fn titles_repeat_though_the_print_area_excludes_them() {
        // Catches: titles dropped because they lie outside the print area (the usual header row above a data area), or the
        // first page of such an area printing without them.
        let area = CellRange {
            start: CellAddress { row: 50, col: 0 },
            end: CellAddress { row: 99, col: 0 },
        };
        let titled = plan_with_titles(
            120,
            1,
            Some(area),
            TitleSpans {
                rows: TWO_ROWS,
                cols: None,
            },
        );
        assert_eq!(titled.pages[0].row0, 50);
        assert!(titled.pages.iter().all(|p| p.title_rows == TWO_ROWS));
        assert_eq!(titled.pages.last().map(|p| p.row1), Some(99));
    }

    #[test]
    fn setup_reads_orientation_paper_margins_and_refuses_garbage() {
        // Catches: pageSetup read from the wrong place (it follows sheetData), and a malformed
        // attribute silently turning into a default.
        let xml = r#"<worksheet><sheetData><row r="1"/></sheetData><printOptions gridLines="1"/><pageMargins left="0.5" right="0.5" top="1" bottom="1" header="0.3" footer="0.3"/><pageSetup paperSize="9" orientation="landscape"/></worksheet>"#;
        let s = parse_print_setup(xml).unwrap();
        assert!(s.landscape && s.grid_lines && !s.headings);
        assert_eq!(s.margins.top, 1.0);
        assert!((s.paper.0 - 8.2677).abs() < 1e-3);
        let odd = xml.replace("paperSize=\"9\"", "paperSize=\"2\"");
        let s = parse_print_setup(&odd).unwrap();
        assert_eq!(s.paper, (8.5, 11.0));
        assert!(s.notes[0].contains("paperSize 2"));
        let bad = xml.replace("orientation=\"landscape\"", "orientation=\"sideways\"");
        assert_eq!(
            parse_print_setup(&bad).unwrap_err().code,
            "print_setup_invalid"
        );
    }
}
