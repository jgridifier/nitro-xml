// SPDX-License-Identifier: MIT
//! What a PivotTable adds to one cell's view: the pivot style underlay, compact-form indent, room
//! for the expand/collapse button, and the header caption of an empty header cell.
//! See [`crate::pivot`] for the layout facts and [`crate::pivot_style`] for the look.

use crate::model::{ActiveWorksheet, Border, CellStyle, DifferentialStyle, Fill};
use crate::pivot::ItemKind;
use crate::view::style_view::{merge_border, merge_font};

/// Side of the expand/collapse box, in CSS pixels at 100% zoom.
pub const DRILL_BOX_PX: f64 = 11.0;
/// Left margin of the box inside the cell, at 100% zoom.
pub const DRILL_MARGIN_PX: f64 = 3.0;
/// Room the label leaves for the box: margin, box and a gap.
pub const DRILL_PAD_PX: f64 = DRILL_MARGIN_PX + DRILL_BOX_PX + 3.0;

/// Pivot-specific parts of one cell's view.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PivotCellPaint {
    /// Style underlay: below the cell's own formatting, above nothing, below conditional formats.
    pub style: Option<DifferentialStyle>,
    /// Compact-form indent levels for a row label whose cell carries no indent of its own.
    pub indent_levels: u32,
    /// The label cell has an expand/collapse button: `Some(true)` expanded (minus).
    pub drill: Option<bool>,
    /// Text for a header-caption cell the sheet left empty ("Row Labels", "Column Labels").
    pub caption: Option<String>,
}

/// The pivot's contribution to the cell, or `None` outside every pivot.
pub fn pivot_cell_paint(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<PivotCellPaint> {
    for pivot in &sheet.pivot_tables {
        let Some(role) = pivot.role(row, col) else {
            continue;
        };
        let style = pivot
            .look
            .as_ref()
            .and_then(|look| look.style_at(pivot, &role));
        let mut paint = PivotCellPaint {
            style,
            ..PivotCellPaint::default()
        };
        if let Some(i) = role.row_item {
            let item = &pivot.row_items[i];
            if item.kind == ItemKind::Data && pivot.label_column(item.depth) == col {
                paint.indent_levels = pivot.indent_levels(item);
                paint.drill = pivot.drill_state(i);
            }
        }
        if role.header {
            paint.caption = pivot
                .captions()
                .into_iter()
                .find(|c| c.row == row && c.col == col)
                .map(|c| c.text);
        }
        return Some(paint);
    }
    None
}

fn has_edge(edge: &Option<crate::model::BorderEdge>) -> bool {
    edge.as_ref()
        .is_some_and(|e| e.style != "none" && !e.style.is_empty())
}

/// The pivot style under the cell's own formatting: a fill or a border edge the cell sets itself
/// replaces the style's, as direct formatting does in Excel.
pub fn under_cell_style(pivot_style: &DifferentialStyle, cell: &CellStyle) -> DifferentialStyle {
    let mut out = pivot_style.clone();
    let cell_fill = match &cell.fill {
        Fill::Pattern { pattern, .. } => pattern != "none" && !pattern.is_empty(),
        Fill::Gradient { .. } => true,
    };
    if cell_fill {
        out.fill = None;
    }
    if let Some(border) = out.border.as_mut() {
        let own = &cell.border;
        if has_edge(&own.top) {
            border.top = None;
        }
        if has_edge(&own.bottom) {
            border.bottom = None;
        }
        if has_edge(&own.left) {
            border.left = None;
        }
        if has_edge(&own.right) {
            border.right = None;
        }
    }
    out
}

/// `over` (a conditional-format differential style) laid on `base` (the pivot underlay).
pub fn merge_differential(base: DifferentialStyle, over: &DifferentialStyle) -> DifferentialStyle {
    let font = match (&base.font, &over.font) {
        (Some(b), Some(o)) => Some(merge_font(b, Some(o))),
        (None, Some(o)) => Some(o.clone()),
        (b, None) => b.clone(),
    };
    let border: Option<Border> = match (&base.border, &over.border) {
        (Some(b), Some(o)) => Some(merge_border(b, Some(o))),
        (None, Some(o)) => Some(o.clone()),
        (b, None) => b.clone(),
    };
    DifferentialStyle {
        font,
        fill: over.fill.clone().or(base.fill),
        border,
        num_fmt: over.num_fmt.clone().or(base.num_fmt),
    }
}
