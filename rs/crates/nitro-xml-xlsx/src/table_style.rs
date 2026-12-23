// SPDX-License-Identifier: MIT
//! Built-in table styles (`TableStyleLight1..21`, `TableStyleMedium1..28`, `TableStyleDark1..11`)
//! as a per-cell look, and the gallery list Format as Table offers.
//!
//! Upstream ooxml has no table-style painting. The looks come from the ECMA-376 preset definitions
//! (`presetTableStyles.xml`, transcribed into [`table_style_presets`](self) by
//! `scripts/gen/table_style_presets.py`): which parts of a table (whole table, header row, totals row,
//! first and last column, first and second row and column stripes) take which fill, bold, text colour
//! and lines, as theme colours so a recoloured theme recolours the table. The layers stack in Excel's
//! order; a cell's own formatting wins over the style ([`under_cell_style`]).
//!
//! Not painted: custom table styles from `styles.xml` and the table's own header/data `dxf`s
//! (`headerRowDxfId`, `dataDxfId`); a table with such a style name or none paints as plain cells.

use crate::model::{
    ActiveWorksheet, Border, BorderEdge, CellStyle, Color, DifferentialStyle, Fill, Font,
};
use crate::table::{table_at, Table};

#[path = "table_style_presets.rs"]
mod table_style_presets;

/// One gallery entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableStyleInfo {
    pub family: Family,
    /// 1-based number within the family.
    pub index: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Light,
    Medium,
    Dark,
}

impl Family {
    fn prefix(self) -> &'static str {
        match self {
            Family::Light => "TableStyleLight",
            Family::Medium => "TableStyleMedium",
            Family::Dark => "TableStyleDark",
        }
    }

    fn count(self) -> u32 {
        match self {
            Family::Light => 21,
            Family::Medium => 28,
            Family::Dark => 11,
        }
    }
}

impl TableStyleInfo {
    pub fn name(&self) -> String {
        format!("{}{}", self.family.prefix(), self.index)
    }
}

/// The 60 built-in styles in Excel's gallery order: Light 1-21, Medium 1-28, Dark 1-11.
pub fn builtin_styles() -> Vec<TableStyleInfo> {
    [Family::Light, Family::Medium, Family::Dark]
        .into_iter()
        .flat_map(|family| (1..=family.count()).map(move |index| TableStyleInfo { family, index }))
        .collect()
}

/// Parses a built-in style name; `None` for any other (custom styles, out-of-range numbers).
pub fn parse_style_name(name: &str) -> Option<TableStyleInfo> {
    [Family::Light, Family::Medium, Family::Dark]
        .into_iter()
        .find_map(|family| {
            let n = name.strip_prefix(family.prefix())?;
            let index: u32 = n
                .parse()
                .ok()
                .filter(|i| (1..=family.count()).contains(i))?;
            (n == index.to_string()).then_some(TableStyleInfo { family, index })
        })
}

/// A theme colour with a tint, so the look follows the workbook's theme.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ThemeColor {
    theme: u8,
    tint: f64,
}

impl ThemeColor {
    fn color(self) -> Color {
        Color {
            rgb: None,
            theme: Some(f64::from(self.theme)),
            tint: (self.tint != 0.0).then_some(self.tint),
            indexed: None,
            auto: None,
        }
    }
}

const fn tc(theme: u8, tint: f64) -> ThemeColor {
    ThemeColor { theme, tint }
}

/// A border line's weight, as the preset definitions name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pen(&'static str);

const THIN: Pen = Pen("thin");
const MEDIUM: Pen = Pen("medium");
const THICK: Pen = Pen("thick");
const DOUBLE: Pen = Pen("double");

#[derive(Debug, Clone, Copy, PartialEq)]
struct Edge {
    color: ThemeColor,
    pen: Pen,
}

const fn edge(pen: Pen, color: ThemeColor) -> Option<Edge> {
    Some(Edge { color, pen })
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Layer {
    bold: bool,
    text: Option<ThemeColor>,
    fill: Option<ThemeColor>,
    top: Option<Edge>,
    bottom: Option<Edge>,
    left: Option<Edge>,
    right: Option<Edge>,
    /// Lines between rows and between columns (the whole-table layer only).
    inner_h: Option<Edge>,
    inner_v: Option<Edge>,
}

const NONE: Layer = Layer {
    bold: false,
    text: None,
    fill: None,
    top: None,
    bottom: None,
    left: None,
    right: None,
    inner_h: None,
    inner_v: None,
};

/// The resolved look of one built-in table style.
#[derive(Debug, Clone, PartialEq)]
pub struct TableLook {
    whole: Layer,
    header: Layer,
    total: Layer,
    first_col: Layer,
    last_col: Layer,
    /// Odd data rows (the first, third, ...) and even ones; Light 8-14 line every row this way.
    row_stripe: Layer,
    row_stripe2: Layer,
    col_stripe: Layer,
    col_stripe2: Layer,
}

/// The look of a built-in style, as ECMA-376 defines it.
pub fn look_for(info: TableStyleInfo) -> TableLook {
    table_style_presets::preset(info.family, info.index)
}

/// The look of `table`'s style; `None` when the table has no style or a style that is not built in.
pub fn look_for_table(table: &Table) -> Option<TableLook> {
    table
        .style_name
        .as_deref()
        .and_then(parse_style_name)
        .map(look_for)
}

impl TableLook {
    /// The look of one cell of `table`, from the layers its role selects, lowest first (whole
    /// table, column stripe, row stripe, last column, first column, header or totals row).
    pub fn style_at(&self, table: &Table, row: u32, col: u32) -> Option<DifferentialStyle> {
        let r = &table.range;
        let is_header = table.header_row && row == r.start.row;
        let is_total = table.totals_row && row == r.end.row;
        let is_data = !is_header && !is_total;
        let col_index = col - r.start.col;
        let mut layers: Vec<&Layer> = vec![&self.whole];
        if is_data && table.show_column_stripes {
            layers.push(if col_index.is_multiple_of(2) {
                &self.col_stripe
            } else {
                &self.col_stripe2
            });
        }
        if is_data && table.show_row_stripes {
            layers.push(if (row - table.first_data_row()).is_multiple_of(2) {
                &self.row_stripe
            } else {
                &self.row_stripe2
            });
        }
        if table.show_last_column && col == r.end.col {
            layers.push(&self.last_col);
        }
        if table.show_first_column && col == r.start.col {
            layers.push(&self.first_col);
        }
        if is_header {
            layers.push(&self.header);
        }
        if is_total {
            layers.push(&self.total);
        }

        let mut bold = false;
        let mut text = None;
        let mut fill = None;
        let mut edges: [Option<Edge>; 4] = [None; 4];
        // Whole-table lines: the outer edge on the table's boundary, the inner line elsewhere.
        edges[0] = if row == r.start.row {
            self.whole.top
        } else {
            self.whole.inner_h
        };
        edges[1] = if row == r.end.row {
            self.whole.bottom
        } else {
            self.whole.inner_h
        };
        edges[2] = if col == r.start.col {
            self.whole.left
        } else {
            self.whole.inner_v
        };
        edges[3] = if col == r.end.col {
            self.whole.right
        } else {
            self.whole.inner_v
        };
        for l in &layers {
            bold |= l.bold;
            text = l.text.or(text);
            fill = l.fill.or(fill);
            if !std::ptr::eq(*l, &self.whole) {
                for (slot, edge) in edges.iter_mut().zip([l.top, l.bottom, l.left, l.right]) {
                    *slot = edge.or(*slot);
                }
            }
        }
        let edge = |e: Option<Edge>| {
            e.map(|e| BorderEdge {
                style: e.pen.0.into(),
                color: Some(e.color.color()),
            })
        };
        let border = Border {
            top: edge(edges[0]),
            bottom: edge(edges[1]),
            left: edge(edges[2]),
            right: edge(edges[3]),
            ..Border::default()
        };
        let has_border = edges.iter().any(Option::is_some);
        let font = (bold || text.is_some()).then(|| Font {
            name: None,
            size: None,
            bold: bold.then_some(true),
            italic: None,
            underline: None,
            strike: None,
            color: text.map(ThemeColor::color),
            vert_align: None,
            family: None,
            scheme: None,
        });
        let fill = fill.map(|c| Fill::Pattern {
            pattern: "solid".into(),
            fg_color: Some(c.color()),
            bg_color: None,
        });
        if font.is_none() && fill.is_none() && !has_border {
            return None;
        }
        Some(DifferentialStyle {
            font,
            fill,
            border: has_border.then_some(border),
            num_fmt: None,
        })
    }
}

/// One cell of a style thumbnail: `{fill?, text?, bold?, top?, bottom?, left?, right?}` in the workbook's theme.
pub(crate) fn drawn_cell(
    style: &DifferentialStyle,
    theme: &crate::model::ThemePalette,
) -> serde_json::Value {
    use crate::view::colors::resolve_color;
    use serde_json::{json, Map, Value};

    let hex = |c: Option<&Color>| resolve_color(c, theme, None, &[]);
    let mut cell = Map::new();
    if let Some(Fill::Pattern { fg_color, .. }) = &style.fill {
        if let Some(fill) = hex(fg_color.as_ref()) {
            cell.insert("fill".into(), json!(fill));
        }
    }
    if let Some(font) = &style.font {
        if font.bold == Some(true) {
            cell.insert("bold".into(), json!(true));
        }
        if let Some(text) = hex(font.color.as_ref()) {
            cell.insert("text".into(), json!(text));
        }
    }
    if let Some(border) = &style.border {
        for (key, e) in [
            ("top", &border.top),
            ("bottom", &border.bottom),
            ("left", &border.left),
            ("right", &border.right),
        ] {
            let Some(e) = e else { continue };
            if let Some(color) = hex(e.color.as_ref()) {
                cell.insert(
                    key.into(),
                    json!({ "color": color, "medium": e.style != "thin" }),
                );
            }
        }
    }
    Value::Object(cell)
}

/// Rows and columns of the sample table each gallery thumbnail is drawn from: a header row over four
/// data rows (so both stripes show), three columns (so the outer and the inner lines show).
const SAMPLE_ROWS: u32 = 5;
const SAMPLE_COLS: u32 = 3;

/// The 60 built-in styles for the Format as Table gallery, in gallery order, each as the look of a small
/// sample table (header row, banded rows) read from the real style definitions and resolved against the
/// workbook theme: `[{name, family, index, cells: [[{fill?, text?, bold?, top?, bottom?, left?, right?}]]}]`.
/// A cell holds only what its style sets; an edge is `{color, medium}` (`medium` for any line heavier than thin).
pub fn gallery_json(theme: &crate::model::ThemePalette) -> serde_json::Value {
    use serde_json::{json, Value};

    let sample = |info: TableStyleInfo| Table {
        id: 0,
        name: String::new(),
        display_name: String::new(),
        range: crate::model::CellRange {
            start: crate::model::CellAddress { row: 0, col: 0 },
            end: crate::model::CellAddress {
                row: SAMPLE_ROWS - 1,
                col: SAMPLE_COLS - 1,
            },
        },
        header_row: true,
        totals_row: false,
        columns: Vec::new(),
        column_ids: Vec::new(),
        style_name: Some(info.name()),
        show_row_stripes: true,
        show_column_stripes: false,
        show_first_column: false,
        show_last_column: false,
        auto_filter: true,
        filter_columns: Vec::new(),
        sort_state: None,
        part_edited: false,
        part_name: None,
        removed: false,
    };
    let styles = builtin_styles()
        .into_iter()
        .map(|info| {
            let table = sample(info);
            let look = look_for(info);
            let cells: Vec<Vec<Value>> = (0..SAMPLE_ROWS)
                .map(|row| {
                    (0..SAMPLE_COLS)
                        .map(|col| {
                            look.style_at(&table, row, col)
                                .map_or_else(|| json!({}), |style| drawn_cell(&style, theme))
                        })
                        .collect()
                })
                .collect();
            json!({
                "name": info.name(),
                "family": match info.family {
                    Family::Light => "Light",
                    Family::Medium => "Medium",
                    Family::Dark => "Dark",
                },
                "index": info.index,
                "cells": cells,
            })
        })
        .collect::<Vec<_>>();
    json!({ "rows": SAMPLE_ROWS, "cols": SAMPLE_COLS, "styles": styles })
}

/// The table style of the cell at (`row`, `col`), before the cell's own formatting is taken into account.
pub fn table_cell_style(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<DifferentialStyle> {
    let table = table_at(sheet, row, col)?;
    look_for_table(table)?.style_at(table, row, col)
}

fn has_edge(edge: &Option<BorderEdge>) -> bool {
    edge.as_ref()
        .is_some_and(|e| e.style != "none" && !e.style.is_empty())
}

/// A font colour the cell sets itself: anything but the default text colour (`dk1`, automatic, none, or the colour
/// `normal`, the workbook's default font, has: many writers spell that one out as plain black).
fn font_color_is_set(font: &Font, normal: Option<&Font>) -> bool {
    if normal.is_some_and(|n| n.color == font.color) {
        return false;
    }
    font.color.as_ref().is_some_and(|c| {
        !(c.auto == Some(true) || (c.theme == Some(1.0) && c.tint.is_none() && c.rgb.is_none()))
    })
}

/// The table style under the cell's own formatting, which wins as direct formatting does in
/// Excel: a fill, a border edge or a text colour the cell sets itself replaces the style's. `normal` is the
/// workbook's default font.
pub fn under_cell_style(
    table_style: &DifferentialStyle,
    cell: &CellStyle,
    normal: Option<&Font>,
) -> DifferentialStyle {
    let mut out = table_style.clone();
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
    if let Some(font) = out.font.as_mut() {
        if font_color_is_set(&cell.font, normal) {
            font.color = None;
        }
        if cell.font.bold == Some(true) {
            font.bold = None;
        }
    }
    if out
        .font
        .as_ref()
        .is_some_and(|f| f.bold.is_none() && f.color.is_none())
    {
        out.font = None;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::parse_range;

    fn table(style: &str, range: &str) -> Table {
        Table {
            id: 1,
            name: "T".into(),
            display_name: "T".into(),
            range: parse_range(range).unwrap(),
            header_row: true,
            totals_row: false,
            columns: Vec::new(),
            column_ids: Vec::new(),
            style_name: Some(style.into()),
            show_row_stripes: true,
            show_column_stripes: false,
            show_first_column: false,
            show_last_column: false,
            auto_filter: true,
            filter_columns: Vec::new(),
            sort_state: None,
            part_edited: false,
            part_name: None,
            removed: false,
        }
    }

    #[test]
    fn names_resolve_only_for_built_in_styles() {
        // Catches: a custom or out-of-range style name painting as a built-in one.
        assert_eq!(builtin_styles().len(), 60);
        assert!(parse_style_name("TableStyleMedium28").is_some());
        assert!(parse_style_name("TableStyleDark11").is_some());
        assert!(parse_style_name("TableStyleLight22").is_none());
        assert!(parse_style_name("TableStyleMedium02").is_none());
        assert!(parse_style_name("PivotStyleLight16").is_none());
        assert!(parse_style_name("MyCustomStyle").is_none());
    }

    fn fill_tint(look: &TableLook, t: &Table, row: u32, col: u32) -> Option<(u8, f64)> {
        look.style_at(t, row, col)
            .and_then(|d| d.fill)
            .map(|f| match f {
                Fill::Pattern { fg_color, .. } => {
                    let c = fg_color.unwrap();
                    (c.theme.unwrap() as u8, c.tint.unwrap_or(0.0))
                }
                Fill::Gradient { .. } => panic!("gradient"),
            })
    }

    #[test]
    fn stripes_start_on_the_first_data_row_and_the_header_is_not_striped() {
        // Catches: banding starting on the header row, or hitting the first data row's neighbour.
        let t = table("TableStyleMedium2", "A1:C6");
        let look = look_for_table(&t).unwrap();
        // ECMA-376 Medium 2: accent1 header, accent1 80% on the first stripe, no fill on the second.
        assert_eq!(fill_tint(&look, &t, 0, 1), Some((4, 0.0)));
        assert_eq!(fill_tint(&look, &t, 1, 1), Some((4, 0.7999816888943144)));
        assert_eq!(fill_tint(&look, &t, 2, 1), None);
        assert_eq!(fill_tint(&look, &t, 3, 1), Some((4, 0.7999816888943144)));
    }

    #[test]
    fn medium_16_and_dark_9_follow_their_ecma_definitions() {
        // Catches: Medium 16-21 and Dark 8-11 drawn with the looks of Medium 2-7 and Dark 1-4 (#1243).
        let t = table("TableStyleMedium16", "A1:C5");
        let look = look_for_table(&t).unwrap();
        // Header accent1 with white bold text and a medium dk1 line under it; grey (lt1 -15%) stripes.
        let header = look.style_at(&t, 0, 1).unwrap();
        assert_eq!(fill_tint(&look, &t, 0, 1), Some((4, 0.0)));
        let font = header.font.unwrap();
        assert_eq!(
            (font.bold, font.color.unwrap().theme),
            (Some(true), Some(0.0))
        );
        let under = header.border.unwrap().bottom.unwrap();
        assert_eq!(
            (under.style.as_str(), under.color.unwrap().theme),
            ("medium", Some(1.0))
        );
        assert_eq!(fill_tint(&look, &t, 1, 1), Some((0, -0.1499984740745262)));
        // The table's outer top and bottom are medium dk1, with no side lines.
        let last = look.style_at(&t, 4, 0).unwrap().border.unwrap();
        assert_eq!(last.bottom.unwrap().style, "medium");
        assert!(last.left.is_none());

        let t = table("TableStyleDark9", "A1:C5");
        let look = look_for_table(&t).unwrap();
        // Header accent2, body accent1 80%, stripes accent1 60%.
        assert_eq!(fill_tint(&look, &t, 0, 0), Some((5, 0.0)));
        assert_eq!(fill_tint(&look, &t, 1, 0), Some((4, 0.5999938962981048)));
        assert_eq!(fill_tint(&look, &t, 2, 0), Some((4, 0.7999816888943144)));
    }

    #[test]
    fn every_gallery_thumbnail_is_different() {
        // Catches: built-in styles that share a look, so the Format as Table gallery shows duplicates (#1243).
        let theme = crate::workbook::default_theme();
        let gallery = gallery_json(&theme);
        let styles = gallery["styles"].as_array().unwrap();
        assert_eq!(styles.len(), 60);
        let distinct: std::collections::HashSet<String> =
            styles.iter().map(|s| s["cells"].to_string()).collect();
        assert_eq!(distinct.len(), 60);
    }

    #[test]
    fn a_cells_own_fill_and_text_colour_win_over_the_style() {
        // Catches: table-style formatting overriding direct formatting (Excel lets the cell win).
        let t = table("TableStyleMedium2", "A1:B3");
        let header = look_for_table(&t).unwrap().style_at(&t, 0, 0).unwrap();
        assert!(header.fill.is_some());
        let mut cell = crate::workbook::default_cell_style();
        cell.fill = Fill::Pattern {
            pattern: "solid".into(),
            fg_color: Some(Color {
                rgb: Some("FFFFFF00".into()),
                theme: None,
                tint: None,
                indexed: None,
                auto: None,
            }),
            bg_color: None,
        };
        cell.font.color = Some(Color {
            rgb: Some("FFFF0000".into()),
            theme: None,
            tint: None,
            indexed: None,
            auto: None,
        });
        let merged = under_cell_style(&header, &cell, None);
        assert!(merged.fill.is_none());
        assert!(merged
            .font
            .as_ref()
            .is_some_and(|f| f.color.is_none() && f.bold == Some(true)));
    }

    #[test]
    fn the_workbooks_own_default_colour_does_not_hide_the_header_text() {
        // Catches: black header text on the dark header of a table, in a workbook whose default font spells out black.
        let t = table("TableStyleMedium2", "A1:B3");
        let header = look_for_table(&t).unwrap().style_at(&t, 0, 0).unwrap();
        let mut cell = crate::workbook::default_cell_style();
        cell.font.color = Some(Color {
            rgb: Some("FF000000".into()),
            theme: None,
            tint: None,
            indexed: None,
            auto: None,
        });
        let normal = cell.font.clone();
        let text = |normal| under_cell_style(&header, &cell, normal).font.unwrap().color;
        assert_eq!(text(Some(&normal)).unwrap().theme, Some(0.0));
        assert!(text(None).is_none(), "black set on the cell itself wins");
    }
}
