// SPDX-License-Identifier: MIT
//! What the in-cell editor looks like: the cell's own font, colours, alignment, size and the sheet's zoom, so the text
//! stays where it is and as it is when an edit starts and when it is committed, as in Excel.

use crate::model::{ActiveWorksheet, WorkbookSlice};
use crate::sheet_access::CellIndex;
use crate::styles::style_at;
use crate::view::cell_paint::{css_font, fill_paint, text_align};
use crate::view::cell_view::{cell_view, effective_style_id, CellViewOptions};
use crate::view::fake_measure::estimate_width_sized;
use crate::view::metrics::GridMetrics;
use crate::view::sheets_ref::AllSheetsRef;

pub(super) struct EditLook {
    pub font: String,
    pub font_px: f64,
    pub color: String,
    pub background: String,
    pub text_align: &'static str,
    /// CSS `align-content` for the cell's vertical alignment.
    pub align_content: &'static str,
    /// A wrapped cell's editor keeps the cell's width and grows downward.
    pub wrap: bool,
    /// The cell's size: the whole merged area for a merged cell.
    pub width: i32,
    pub height: i32,
    /// The sheet's zoom as a factor.
    pub scale: f64,
}

impl EditLook {
    /// The estimated height of `text` when it wraps at `width`.
    pub fn text_height(&self, text: &str, width: i32) -> i32 {
        let bold = self.font.contains("bold");
        let width = f64::from(width.max(1));
        let lines: f64 = text
            .split('\n')
            .map(|line| {
                (estimate_width_sized(line, self.font_px, bold) / width)
                    .ceil()
                    .max(1.0)
            })
            .sum();
        (lines * self.font_px * 1.15).ceil() as i32
    }
}

/// Where the edited cell's look comes from.
pub(super) struct Edited<'a> {
    pub workbook: &'a WorkbookSlice,
    pub sheet: &'a ActiveWorksheet,
    pub index: &'a CellIndex,
    pub sheet_index: usize,
    pub all_sheets: AllSheetsRef<'a>,
    pub hide_pivots: bool,
}

pub(super) fn edit_look(
    edited: &Edited<'_>,
    metrics: &GridMetrics,
    row: u32,
    col: u32,
) -> EditLook {
    let Edited {
        workbook,
        sheet,
        index,
        ..
    } = *edited;
    let view = cell_view(
        workbook,
        sheet,
        index,
        row,
        col,
        CellViewOptions {
            sheet_index: Some(edited.sheet_index),
            all_sheets: Some(edited.all_sheets),
            hide_pivots: edited.hide_pivots,
            ..Default::default()
        },
    );
    let style = style_at(
        &workbook.styles,
        Some(effective_style_id(sheet, index, row, col)),
    );
    // The number's own side (right) is for the finished value: what is typed starts at the left unless the cell says otherwise.
    let align = style.alignment.as_ref();
    let horizontal = align.and_then(|a| a.horizontal.as_deref()).unwrap_or("");
    let vertical = align
        .and_then(|a| a.vertical.as_deref())
        .unwrap_or("bottom");
    let merge = sheet
        .merges
        .iter()
        .find(|m| row >= m.start.row && row <= m.end.row && col >= m.start.col && col <= m.end.col);
    let (width, height) = match merge {
        Some(m) => (
            metrics.col_left(m.end.col + 1) - metrics.col_left(m.start.col),
            metrics.row_top(m.end.row + 1) - metrics.row_top(m.start.row),
        ),
        None => (metrics.col_width(col), metrics.row_height(row)),
    };
    let fill = fill_paint(view.fill.as_ref()).and_then(|f| f.background);
    EditLook {
        font: css_font(&view.font, metrics.zoom),
        font_px: view.font.size_px * (metrics.zoom / 100.0),
        color: view.font.color.clone(),
        background: fill.unwrap_or_else(|| "var(--xve-sheet-bg, #fff)".to_owned()),
        text_align: text_align(horizontal),
        align_content: match vertical {
            "top" => "start",
            "center" | "distributed" | "justify" => "center",
            _ => "end",
        },
        wrap: view.wrap,
        width: width.max(8),
        height: height.max(8),
        scale: metrics.zoom / 100.0,
    }
}
