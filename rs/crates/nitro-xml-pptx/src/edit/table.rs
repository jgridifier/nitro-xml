// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/pptx/editor/render/table-layout.ts
// and src/core/pptx/editor/render/table-cell-edit.ts; changes listed in PROVENANCE.md.

//! Slide table edits. Op names are pptx-specific so they do not overload docx table ops (#85).

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde::{Deserialize, Serialize};

use super::host::{EditableElement, PptxHost};
use super::shapes::{arg_id, arg_str, arg_u32, arg_u32_opt, host_mut, map_err};

/// Default pixel height of a freshly inserted row (`DEFAULT_INSERTED_ROW_HEIGHT`).
pub const DEFAULT_INSERTED_ROW_HEIGHT: f64 = 40.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TableModel {
    #[serde(rename = "columnWidths")]
    pub column_widths: Vec<f64>,
    pub rows: Vec<TableRowModel>,
    /// The size in px of text that names none (the deck's table text size), for stepping a size with Grow Font.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_font_px: Option<f64>,
    /// What each grid column stands for in the opened file, parallel to `column_widths` (kept in step by every insert
    /// and delete; a table whose list is short reads the missing columns as made up).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<TableColumnModel>,
}

/// A table's Table Style Options (`a:tblPr` flags) and the table style it names (`a:tableStyleId`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TableLook {
    /// Header Row: the first row takes the style's `firstRow` part.
    #[serde(default)]
    pub first_row: bool,
    /// Total Row.
    #[serde(default)]
    pub last_row: bool,
    /// First Column.
    #[serde(default)]
    pub first_col: bool,
    /// Last Column.
    #[serde(default)]
    pub last_col: bool,
    /// Banded Rows.
    #[serde(default)]
    pub band_row: bool,
    /// Banded Columns.
    #[serde(default)]
    pub band_col: bool,
    /// The style's GUID, `None` when the table names none (plain grid).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_id: Option<String>,
}

impl TableLook {
    /// What PowerPoint gives a table it inserts: Header Row and Banded Rows on, Medium Style 2 - Accent 1.
    pub fn inserted() -> Self {
        Self {
            first_row: true,
            band_row: true,
            style_id: Some("{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}".to_owned()),
            ..Self::default()
        }
    }
}

/// A grid column's tie to the `a:gridCol` of the opened file, whose attributes and extension list (`a16:colId`) are
/// kept on save, as a row keeps its `a:tr` ([`TableRowModel::source_row`]). Kept in undo snapshots.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TableColumnModel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_col: Option<usize>,
    /// The column was made by copying `source_col`: on save it takes a new `a16:colId` (unique in the table) in place
    /// of the copied one, and keeps the rest of the column's extension list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fresh_col_id: bool,
}

/// A cell's shading (Table Design > Shading, #1427): a solid colour (`RRGGBB`) or no fill.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CellFill {
    None,
    Solid { color: String },
}

/// One edge of a cell (Table Design > Borders): a line `width` EMU wide in `color` (`RRGGBB`), or no line when
/// `color` is `None`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CellEdge {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default)]
    pub width: i64,
}

/// Which edges Table Design > Borders sets on the selected cells, as PowerPoint's Borders menu names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderSet {
    None,
    All,
    Outside,
    Inside,
    Top,
    Bottom,
    Left,
    Right,
    InsideHorizontal,
    InsideVertical,
}

impl BorderSet {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "none" => Self::None,
            "all" => Self::All,
            "outside" => Self::Outside,
            "inside" => Self::Inside,
            "top" => Self::Top,
            "bottom" => Self::Bottom,
            "left" => Self::Left,
            "right" => Self::Right,
            "inside-horizontal" => Self::InsideHorizontal,
            "inside-vertical" => Self::InsideVertical,
            _ => return None,
        })
    }
}

fn no_edges(e: &[Option<CellEdge>; 4]) -> bool {
    e.iter().all(Option::is_none)
}

/// Where a cell's text sits between its top and bottom edge (`a:tcPr@anchor`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum CellAnchor {
    #[serde(rename = "t")]
    Top,
    #[serde(rename = "ctr")]
    Middle,
    #[serde(rename = "b")]
    Bottom,
}

impl CellAnchor {
    /// The `a:tcPr@anchor` value.
    pub fn attr_value(self) -> &'static str {
        match self {
            Self::Top => "t",
            Self::Middle => "ctr",
            Self::Bottom => "b",
        }
    }

    /// The anchor the painter's `vertical-align` names (`top`, `middle`, `bottom`).
    fn from_css(v: &str) -> Option<Self> {
        match v {
            "top" => Some(Self::Top),
            "middle" => Some(Self::Middle),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TableRowModel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    pub cells: Vec<TableCellModel>,
    /// The `a:tr` of the opened file this row stands for (its attributes and extension list are kept on save).
    /// A row added by a command copies it from the row it was modelled on. Kept in undo snapshots (which are the
    /// serialised host), so Undo does not turn the table into one the model made up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_row: Option<usize>,
    /// The row was made by copying `source_row`: on save it takes a new `a16:rowId` (unique in the table) in place of
    /// the copied one, and keeps the rest of the row's extension list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fresh_row_id: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TableCellModel {
    pub text: String,
    #[serde(default, skip_serializing_if = "span_is_one", rename = "gridSpan")]
    pub grid_span: u32,
    #[serde(default, skip_serializing_if = "span_is_one", rename = "rowSpan")]
    pub row_span: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not", rename = "hMerge")]
    pub h_merge: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not", rename = "vMerge")]
    pub v_merge: bool,
    /// `(row, column)` of the `a:tc` of the opened file whose `a:tcPr` and run properties this cell keeps on save.
    /// A cell of a row added by Tab names the cell above it; one the model made up has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<(usize, usize)>,
    /// The source cell holds a line break (`U+000B` in `text`) or a field (`U+FFFC`). Its text can't be moved to another
    /// cell, which has no `a:fld` to write for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rich_content: bool,
    /// Character formats of the cell's text (the opened runs', then those an edit set), as ranges of `text`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub formats: Vec<super::cell_format::CellFormat>,
    /// What an edit set on each paragraph of the cell (alignment, line spacing, list), with the list each showed when
    /// the file was opened; empty until one was formatted, and while no paragraph shows a list or a level.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        rename = "paragraphFormats"
    )]
    pub paragraph_formats: Vec<super::cell_format::CellParaFormat>,
    /// Where the cell's text sits vertically: what the opened `a:tcPr@anchor` said, then what an edit set. `None` when
    /// the file names none (the text sits at the top), in which case the cell's `a:tcPr` is left as it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<CellAnchor>,
    /// Shading an edit set (`a:tcPr` fill); `None` keeps the cell's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<CellFill>,
    /// Edges an edit set, left, right, top and bottom (`a:lnL` .. `a:lnB`); `None` keeps the cell's own.
    #[serde(default, skip_serializing_if = "no_edges")]
    pub edges: [Option<CellEdge>; 4],
    /// Cell Margins an edit set, left, right, top and bottom in EMU (`a:tcPr@marL` .. `@marB`); `None` keeps the
    /// cell's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margins: Option<[i64; 4]>,
    /// Character formats an edit set that text typed into this empty cell takes: those of the text it held, or of the
    /// cell the row or column it is in was copied from. Laid over the opened ones in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty", rename = "typingStyle")]
    pub typing_style: Vec<serde_json::Map<String, serde_json::Value>>,
    /// What text typed into this empty cell already looks like by the opened file: the run properties it, or the cell it
    /// was copied from, had. `typing_style` lies over it, and it is never written back.
    #[serde(default, skip_serializing_if = "Vec::is_empty", rename = "openedStyle")]
    pub opened_style: Vec<serde_json::Map<String, serde_json::Value>>,
    /// Fill, edges and margins Format Painter painted; `fill`, `edges` and `margins` above are later choices over it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Box<CellLook>>,
}

/// The fill, edges and margins of a cell as its `a:tcPr` states them, for Format Painter.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CellLook {
    /// `a:lnL` .. `a:lnB`, the diagonals and the fill.
    #[serde(default)]
    pub parts: Vec<super::shapes::XmlSnap>,
    /// `marL`, `marR`, `marT` and `marB`, those the cell states.
    #[serde(default)]
    pub margins: Vec<(String, i64)>,
    /// What `parts` leaves out goes from the painted cell too. Off for a neighbour that only shares a painted edge.
    #[serde(default)]
    pub whole: bool,
    /// The source's fill is a picture, which stays with its slide: the painted cell keeps its own fill.
    #[serde(default)]
    pub keep_fill: bool,
}

/// `a:tcPr` children [`CellLook`] carries, the fills last.
pub(crate) const CELL_LOOK_PARTS: &[&str] = &[
    "lnL",
    "lnR",
    "lnT",
    "lnB",
    "lnTlToBr",
    "lnBlToTr",
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
];
/// Where the fills start in [`CELL_LOOK_PARTS`].
pub(crate) const CELL_LOOK_FILLS: usize = 6;

impl CellLook {
    /// The look of a cell, read off its `a:tc`.
    pub fn of_cell(tc: &nitro_xml_opc::xml::Element) -> Self {
        use nitro_xml_opc::xml::{ns, Node};
        let mut look = Self {
            whole: true,
            ..Self::default()
        };
        let Some(pr) = crate::inheritance::child_local(tc, "tcPr", ns::A) else {
            return look;
        };
        for name in ["marL", "marR", "marT", "marB"] {
            let emu = crate::inheritance::attr(pr, name).and_then(|v| v.trim().parse().ok());
            look.margins.extend(emu.map(|v| (name.to_owned(), v)));
        }
        for n in &pr.children {
            let Node::Element(e) = n else { continue };
            if e.ns.as_deref() != Some(ns::A) {
                continue;
            }
            let Some(at) = CELL_LOOK_PARTS.iter().position(|p| *p == e.local) else {
                continue;
            };
            match super::shapes::XmlSnap::from_element(e) {
                Some(part) => look.parts.push(part),
                None => look.keep_fill |= at >= CELL_LOOK_FILLS,
            }
        }
        look
    }
}

/// Give the cell at `(row, col)` the fill, edges and margins of `look`. A painted edge goes on the cell it is shared with
/// too, so that cell's own line does not show through.
pub fn paint_cell_look(
    table: &mut TableModel,
    (row, col): (usize, usize),
    look: &CellLook,
) -> Result<(), EditError> {
    cell_at(table, row, col).ok_or_else(|| out_of_range(row, col))?;
    let (r0, c0, r1, c1) = merged_extent(table, row, col);
    let cell = &mut table.rows[row].cells[col];
    cell.look = Some(Box::new(look.clone()));
    cell.fill = None;
    cell.edges = Default::default();
    cell.margins = None;
    let shared = [
        ("lnL", "lnR", 1, c0.checked_sub(1).map(|c| (r0, c))),
        ("lnR", "lnL", 0, Some((r0, c1 + 1))),
        ("lnT", "lnB", 3, r0.checked_sub(1).map(|r| (r, c0))),
        ("lnB", "lnT", 2, Some((r1 + 1, c0))),
    ];
    for (own, facing, slot, at) in shared {
        let Some(edge) = look.parts.iter().find(|p| p.name == own) else {
            continue;
        };
        let Some(next) = at.and_then(|(r, c)| table.rows.get_mut(r)?.cells.get_mut(c)) else {
            continue;
        };
        let mut edge = edge.clone();
        edge.name = facing.to_owned();
        next.edges[slot] = None;
        let look = next.look.get_or_insert_default();
        look.parts.retain(|p| p.name != facing);
        look.parts.push(edge);
    }
    Ok(())
}

fn span_is_one(n: &u32) -> bool {
    *n <= 1
}

impl TableCellModel {
    fn blank() -> Self {
        Self {
            text: String::new(),
            grid_span: 1,
            row_span: 1,
            h_merge: false,
            v_merge: false,
            source: None,
            rich_content: false,
            formats: Vec::new(),
            paragraph_formats: Vec::new(),
            anchor: None,
            fill: None,
            edges: Default::default(),
            margins: None,
            typing_style: Vec::new(),
            opened_style: Vec::new(),
            look: None,
        }
    }

    /// The cell is covered by the merged cell to its left or above it: it is no stop for the caret, Tab or a click.
    pub fn is_covered(&self) -> bool {
        self.h_merge || self.v_merge
    }

    /// Whether an edit set a format on this cell, which save writes over the opened runs.
    pub fn has_authored_format(&self) -> bool {
        self.formats.iter().any(|f| !f.opened)
            || self.paragraph_formats.iter().any(|p| p.is_authored())
    }

    /// Why the cell cannot be typed into, as `(code, message)`. A cell a merge covers holds no text of its own; the cell
    /// a merge is anchored in is an ordinary cell.
    pub fn edit_refusal(&self) -> Option<(&'static str, &'static str)> {
        if self.is_covered() {
            Some((
                "table_cell_merged",
                "This cell is covered by a merged cell. Edit the merged cell instead.",
            ))
        } else {
            None
        }
    }

    fn continuation(vertical: bool) -> Self {
        let mut cell = Self::blank();
        if vertical {
            cell.v_merge = true;
        } else {
            cell.h_merge = true;
        }
        cell
    }
}

impl TableModel {
    /// Equal-width grid used by a ribbon Insert Table (2×2 by default).
    pub(crate) fn blank_grid(rows: usize, cols: usize) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let frac = 1.0 / cols as f64;
        Self {
            column_widths: vec![frac; cols],
            columns: vec![TableColumnModel::default(); cols],
            default_font_px: None,
            rows: (0..rows)
                .map(|_| TableRowModel {
                    height: Some(DEFAULT_INSERTED_ROW_HEIGHT),
                    cells: (0..cols).map(|_| TableCellModel::blank()).collect(),
                    source_row: None,
                    fresh_row_id: false,
                })
                .collect(),
        }
    }

    pub(crate) fn from_parsed(data: &crate::table::TableData) -> Self {
        Self {
            column_widths: data.column_widths.clone(),
            columns: (0..data.column_widths.len())
                .map(|i| TableColumnModel {
                    source_col: Some(i),
                    fresh_col_id: false,
                })
                .collect(),
            rows: data
                .rows
                .iter()
                .enumerate()
                .map(|(ri, row)| TableRowModel {
                    height: row.height_px.filter(|h| *h > 0.0),
                    cells: row
                        .cells
                        .iter()
                        .enumerate()
                        .map(|(ci, cell)| TableCellModel {
                            text: cell.model_text.clone().unwrap_or_else(|| cell.text.clone()),
                            grid_span: cell.grid_span.max(1),
                            row_span: cell.row_span.max(1),
                            h_merge: cell.h_merge,
                            v_merge: cell.v_merge,
                            source: Some((ri, ci)),
                            rich_content: cell.model_text.is_some(),
                            formats: super::cell_format::opened_formats(cell),
                            paragraph_formats: super::cell_format::opened_paragraph_formats(cell),
                            anchor: cell.rich.style.v_align.and_then(CellAnchor::from_css),
                            fill: None,
                            edges: Default::default(),
                            margins: None,
                            typing_style: Vec::new(),
                            opened_style: super::cell_format::opened_empty_style(cell),
                            look: None,
                        })
                        .collect(),
                    source_row: Some(ri),
                    fresh_row_id: false,
                })
                .collect(),
            default_font_px: data
                .default_cell_font_size_pt
                .filter(|p| *p > 0.0)
                .map(|p| p * 96.0 / 72.0),
        }
    }
}

/// `setCellText`. Refused when the element is not a table (negative control), the cell does not exist, or the
/// cell is covered by a merged one. Nothing changes when it refuses.
pub fn set_cell_text(
    el: &mut EditableElement,
    row: u32,
    col: u32,
    text: &str,
) -> Result<(), EditError> {
    let not_table =
        || EditError::refused("table_not_table", "setSlideCellText rejected: not a table");
    if el.type_ != "table" {
        return Err(not_table());
    }
    let table = el.table.as_mut().ok_or_else(not_table)?;
    let cell = table
        .rows
        .get_mut(row as usize)
        .and_then(|r| r.cells.get_mut(col as usize))
        .ok_or_else(|| {
            EditError::refused(
                "table_cell_range",
                format!("The table has no cell at row {row}, column {col}."),
            )
        })?;
    if let Some((code, message)) = cell.edit_refusal() {
        return Err(EditError::refused(code, message));
    }
    super::cell_format::rebase(cell, text);
    cell.text = text.to_owned();
    Ok(())
}

/// `insertTableRow`. Merge anchors that span the insertion grow by one.
pub fn insert_row(table: &mut TableModel, row_idx: usize, position: &str) {
    let insert_idx = if position == "above" {
        row_idx
    } else {
        row_idx + 1
    };
    let col_count = table.column_widths.len();
    let mut new_cells = Vec::with_capacity(col_count);
    for c in 0..col_count {
        let mut inside = false;
        for r in 0..insert_idx {
            let Some(cell) = table.rows.get(r).and_then(|row| row.cells.get(c)) else {
                continue;
            };
            let rs = cell.row_span.max(1);
            if rs > 1 && r + rs as usize > insert_idx && !cell.v_merge && !cell.h_merge {
                inside = true;
                break;
            }
        }
        new_cells.push(if inside {
            TableCellModel::continuation(true)
        } else {
            TableCellModel::blank()
        });
    }
    for ri in 0..insert_idx.min(table.rows.len()) {
        let mut needs = false;
        let updated: Vec<TableCellModel> = table.rows[ri]
            .cells
            .iter()
            .map(|cell| {
                let rs = cell.row_span.max(1);
                if rs > 1 && ri + rs as usize > insert_idx && !cell.v_merge && !cell.h_merge {
                    needs = true;
                    let mut next = cell.clone();
                    next.row_span = rs + 1;
                    next
                } else {
                    cell.clone()
                }
            })
            .collect();
        if needs {
            table.rows[ri].cells = updated;
        }
    }
    let row = TableRowModel {
        height: Some(DEFAULT_INSERTED_ROW_HEIGHT),
        cells: new_cells,
        source_row: None,
        fresh_row_id: false,
    };
    let at = insert_idx.min(table.rows.len());
    table.rows.insert(at, row);
}

/// A row below `row_idx` that copies that row's height and every cell's properties (`a:tcPr`, run properties)
/// with the text emptied, as Tab in the last cell of a PowerPoint table does. A cell that spans columns keeps its span
/// in the new row; one a vertical merge reaches the last row from is a plain cell in the new row (a merge does not
/// grow by Tab). Text typed into a new cell takes the character formats of the cell above it.
pub fn insert_row_like(table: &mut TableModel, row_idx: usize) -> Result<(), EditError> {
    let source = table.rows.get(row_idx).ok_or_else(|| {
        EditError::refused(
            "table_row_range",
            format!("table has no row {row_idx} to add a row after"),
        )
    })?;
    let row = TableRowModel {
        height: source.height,
        cells: source
            .cells
            .iter()
            .map(|cell| TableCellModel {
                text: String::new(),
                rich_content: false,
                formats: Vec::new(),
                paragraph_formats: cell
                    .paragraph_formats
                    .first()
                    .cloned()
                    .into_iter()
                    .collect(),
                typing_style: super::cell_format::first_style(cell),
                opened_style: super::cell_format::first_opened_style(cell),
                row_span: 1,
                v_merge: false,
                ..cell.clone()
            })
            .collect(),
        source_row: source.source_row,
        fresh_row_id: source.source_row.is_some(),
    };
    table.rows.insert(row_idx + 1, row);
    Ok(())
}

/// An empty cell that keeps the cell properties (`a:tcPr`) and the text formats of `from`, with no merge: what PowerPoint
/// puts in a row or column it inserts next to `from`.
fn emptied_copy(from: &TableCellModel) -> TableCellModel {
    TableCellModel {
        source: from.source,
        anchor: from.anchor,
        fill: from.fill.clone(),
        edges: from.edges.clone(),
        margins: from.margins,
        look: from.look.clone(),
        paragraph_formats: from
            .paragraph_formats
            .first()
            .cloned()
            .into_iter()
            .collect(),
        typing_style: super::cell_format::first_style(from),
        opened_style: super::cell_format::first_opened_style(from),
        ..TableCellModel::blank()
    }
}

/// Table Layout > Insert Above / Insert Below: [`insert_row`], and the new row copies the height, the row's own
/// properties and every cell's properties of row `row_idx`, the row the caret is in, as PowerPoint does. A cell the
/// insertion continues a vertical merge into stays a continuation. Refused when the row does not exist.
pub fn insert_row_copying(
    table: &mut TableModel,
    row_idx: usize,
    position: &str,
) -> Result<(), EditError> {
    if row_idx >= table.rows.len() {
        return Err(EditError::refused(
            "table_row_range",
            format!("The table has no row {}.", row_idx + 1),
        ));
    }
    insert_row(table, row_idx, position);
    let (new_at, from_at) = if position == "above" {
        (row_idx, row_idx + 1)
    } else {
        (row_idx + 1, row_idx)
    };
    let from = table.rows[from_at].clone();
    let row = &mut table.rows[new_at];
    row.height = from.height;
    row.source_row = from.source_row;
    row.fresh_row_id = from.source_row.is_some();
    for (cell, source) in row.cells.iter_mut().zip(&from.cells) {
        if !cell.v_merge {
            *cell = emptied_copy(source);
        }
    }
    Ok(())
}

/// Table Layout > Insert Left / Insert Right: [`insert_column`], and each row's new cell copies the cell properties of
/// that row's cell in column `col_idx`, the column the caret is in. Refused when the column does not exist.
pub fn insert_column_copying(
    table: &mut TableModel,
    col_idx: usize,
    position: &str,
) -> Result<(), EditError> {
    if col_idx >= table.column_widths.len() {
        return Err(EditError::refused(
            "table_col_range",
            format!("The table has no column {}.", col_idx + 1),
        ));
    }
    insert_column(table, col_idx, position);
    let (new_at, from_at) = if position == "left" {
        (col_idx, col_idx + 1)
    } else {
        (col_idx + 1, col_idx)
    };
    // The new column stands for a copy of the caret's column: its `a:gridCol` (and so its `a16:colId`, renewed on save).
    let from_col = table.columns[from_at].source_col;
    table.columns[new_at] = TableColumnModel {
        source_col: from_col,
        fresh_col_id: from_col.is_some(),
    };
    for row in &mut table.rows {
        let Some(source) = row.cells.get(from_at).cloned() else {
            continue;
        };
        if let Some(cell) = row.cells.get_mut(new_at) {
            if !cell.h_merge {
                *cell = emptied_copy(&source);
            }
        }
    }
    Ok(())
}

/// `deleteTableRow`. One-row tables and out-of-range indexes are unchanged.
pub fn delete_row(table: &mut TableModel, row_idx: usize) {
    if table.rows.len() <= 1 || row_idx >= table.rows.len() {
        return;
    }
    let removed = table.rows[row_idx].clone();
    for c in 0..removed.cells.len() {
        let cell = &removed.cells[c];
        if cell.v_merge {
            for r in (0..row_idx).rev() {
                let Some(above) = table.rows.get(r).and_then(|row| row.cells.get(c)) else {
                    break;
                };
                if !above.v_merge {
                    let rs = above.row_span.max(1);
                    if rs > 1 {
                        let new_span = if rs - 1 > 1 { rs - 1 } else { 1 };
                        table.rows[r].cells[c].row_span = new_span;
                    }
                    break;
                }
            }
        } else {
            let rs = cell.row_span.max(1);
            if rs > 1 {
                let next_row = row_idx + 1;
                if next_row < table.rows.len() {
                    if let Some(next) = table.rows[next_row].cells.get_mut(c) {
                        if !cell.text.is_empty() {
                            next.text = cell.text.clone();
                        }
                        let new_rs = rs - 1;
                        next.row_span = if new_rs > 1 { new_rs } else { 1 };
                        next.v_merge = false;
                        next.grid_span = cell.grid_span;
                    }
                }
            }
        }
    }
    table.rows.remove(row_idx);
}

fn normalize_widths(widths: &[f64]) -> Vec<f64> {
    let sum: f64 = widths.iter().sum();
    if sum > 0.0 {
        widths.iter().map(|w| w / sum).collect()
    } else {
        widths.to_vec()
    }
}

/// `insertTableColumn`. The source column's width is split in half, then renormalised.
pub fn insert_column(table: &mut TableModel, col_idx: usize, position: &str) {
    let insert_idx = if position == "left" {
        col_idx
    } else {
        col_idx + 1
    };
    let mut new_widths = table.column_widths.clone();
    if new_widths.is_empty() {
        return;
    }
    let split_source = if insert_idx < new_widths.len() {
        insert_idx
    } else {
        new_widths.len() - 1
    };
    let original = new_widths[split_source];
    let half = original / 2.0;
    new_widths[split_source] = half;
    let at = insert_idx.min(new_widths.len());
    new_widths.insert(at, half);
    // The new column is made up: it ties to no column of the opened file until a command makes it a copy of one.
    table
        .columns
        .resize(table.column_widths.len(), TableColumnModel::default());
    table.columns.insert(at, TableColumnModel::default());
    table.column_widths = normalize_widths(&new_widths);

    for row in &mut table.rows {
        let mut inside = false;
        for c in 0..insert_idx.min(row.cells.len()) {
            let cell = &row.cells[c];
            let gs = cell.grid_span.max(1);
            if gs > 1 && c + gs as usize > insert_idx && !cell.h_merge {
                inside = true;
                break;
            }
        }
        let cell = if inside {
            TableCellModel::continuation(false)
        } else {
            TableCellModel::blank()
        };
        let at = insert_idx.min(row.cells.len());
        row.cells.insert(at, cell);
    }

    for row in &mut table.rows {
        let mut needs = false;
        let updated: Vec<TableCellModel> = row
            .cells
            .iter()
            .enumerate()
            .map(|(ci, cell)| {
                if ci >= insert_idx {
                    return cell.clone();
                }
                let gs = cell.grid_span.max(1);
                if gs > 1 && ci + gs as usize > insert_idx && !cell.h_merge && !cell.v_merge {
                    needs = true;
                    let mut next = cell.clone();
                    next.grid_span = gs + 1;
                    next
                } else {
                    cell.clone()
                }
            })
            .collect();
        if needs {
            row.cells = updated;
        }
    }
}

/// `deleteTableColumn`. One-column tables and out-of-range indexes are unchanged.
pub fn delete_column(table: &mut TableModel, col_idx: usize) {
    if table.column_widths.len() <= 1 || col_idx >= table.column_widths.len() {
        return;
    }
    for row in &mut table.rows {
        if col_idx >= row.cells.len() {
            continue;
        }
        let cell = row.cells[col_idx].clone();
        if cell.h_merge {
            for c in (0..col_idx).rev() {
                let left = &row.cells[c];
                if !left.h_merge {
                    let gs = left.grid_span.max(1);
                    if gs > 1 {
                        row.cells[c].grid_span = if gs - 1 > 1 { gs - 1 } else { 1 };
                    }
                    break;
                }
            }
        } else {
            let gs = cell.grid_span.max(1);
            if gs > 1 {
                let next_col = col_idx + 1;
                if next_col < row.cells.len() {
                    let next = &mut row.cells[next_col];
                    if !cell.text.is_empty() {
                        next.text = cell.text.clone();
                    }
                    let new_gs = gs - 1;
                    next.grid_span = if new_gs > 1 { new_gs } else { 1 };
                    next.h_merge = false;
                    next.row_span = cell.row_span;
                }
            }
        }
        row.cells.remove(col_idx);
    }
    let mut widths = table.column_widths.clone();
    widths.remove(col_idx);
    table
        .columns
        .resize(table.column_widths.len(), TableColumnModel::default());
    table.columns.remove(col_idx);
    table.column_widths = normalize_widths(&widths);
}

/// The cell `(row, col)` of the grid, which is none when the row is short or the index is out of range.
fn cell_at(table: &TableModel, row: usize, col: usize) -> Option<&TableCellModel> {
    table.rows.get(row)?.cells.get(col)
}

/// The cell a merge anchors in that covers `(row, col)`: the cell itself when it is not covered. A covered cell names
/// its anchor by the cells to its left (`hMerge`) and above it (`vMerge`).
pub fn merge_anchor_of(table: &TableModel, row: usize, col: usize) -> (usize, usize) {
    let (mut r, mut c) = (row, col);
    while let Some(cell) = cell_at(table, r, c) {
        if cell.h_merge && c > 0 {
            c -= 1;
        } else if cell.v_merge && r > 0 {
            r -= 1;
        } else {
            break;
        }
    }
    (r, c)
}

/// The grid cells `(first row, first column, last row, last column)` the cell anchored at `(row, col)` covers, cut to
/// the table.
pub fn merged_extent(table: &TableModel, row: usize, col: usize) -> (usize, usize, usize, usize) {
    let (rs, cs) = cell_at(table, row, col).map_or((1, 1), |c| {
        (c.row_span.max(1) as usize, c.grid_span.max(1) as usize)
    });
    let last_row = (row + rs - 1).min(table.rows.len().saturating_sub(1));
    let last_col = (col + cs - 1).min(table.column_widths.len().saturating_sub(1));
    (row, col, last_row, last_col)
}

fn out_of_range(row: usize, col: usize) -> EditError {
    EditError::refused(
        "table_cell_range",
        format!(
            "The table has no cell at row {}, column {}.",
            row + 1,
            col + 1
        ),
    )
}

/// Table Layout > Merge Cells: the cells `cells` (all the cells of a rectangle of the grid, a covered one included)
/// become one cell anchored in the top-left, as PowerPoint writes it: the anchor holds `gridSpan` and `rowSpan`, the
/// first row's other cells `hMerge`, the first column's other cells `vMerge`, the rest both. The anchor keeps its text
/// and every other cell's text that is not empty follows it as new paragraphs, in reading order; the covered cells are
/// emptied. Refused, with the table unchanged, when the cells are not one rectangle (`table_merge_shape`), when the
/// rectangle cuts through a merged cell (`table_merge_partial`), when it is one cell or one merged cell already
/// (`table_merge_single`), or when text that would move holds a line break or a field (`table_cell_rich`).
/// Returns the anchor `(row, col)`.
pub fn merge_cells(
    table: &mut TableModel,
    cells: &[(usize, usize)],
) -> Result<(usize, usize), EditError> {
    for &(r, c) in cells {
        cell_at(table, r, c).ok_or_else(|| out_of_range(r, c))?;
    }
    let (Some(r0), Some(r1), Some(c0), Some(c1)) = (
        cells.iter().map(|p| p.0).min(),
        cells.iter().map(|p| p.0).max(),
        cells.iter().map(|p| p.1).min(),
        cells.iter().map(|p| p.1).max(),
    ) else {
        return Err(EditError::refused(
            "table_merge_single",
            "Select two or more cells to merge.",
        ));
    };
    let distinct: std::collections::BTreeSet<(usize, usize)> = cells.iter().copied().collect();
    if distinct.len() != (r1 - r0 + 1) * (c1 - c0 + 1) {
        return Err(EditError::refused(
            "table_merge_shape",
            "Merge needs a rectangle of cells. Select cells that form a rectangle.",
        ));
    }
    let mut anchors = std::collections::BTreeSet::new();
    for r in r0..=r1 {
        for c in c0..=c1 {
            let (ar, ac) = merge_anchor_of(table, r, c);
            let (er0, ec0, er1, ec1) = merged_extent(table, ar, ac);
            if er0 < r0 || ec0 < c0 || er1 > r1 || ec1 > c1 {
                return Err(EditError::refused(
                    "table_merge_partial",
                    "The selection cuts through a merged cell. Select all of the merged cell, or none of it.",
                ));
            }
            anchors.insert((ar, ac));
        }
    }
    if anchors.len() == 1 {
        return Err(EditError::refused(
            "table_merge_single",
            if distinct.len() == 1 {
                "Select two or more cells to merge."
            } else {
                "These cells are already one merged cell."
            },
        ));
    }
    // The text that follows the anchor's: every other cell's, in reading order.
    let mut moved: Vec<&str> = Vec::new();
    for r in r0..=r1 {
        for c in c0..=c1 {
            if (r, c) == (r0, c0) {
                continue;
            }
            let cell = &table.rows[r].cells[c];
            if !cell.text.is_empty() {
                if cell.rich_content {
                    return Err(EditError::refused(
                        "table_cell_rich",
                        "A cell with line breaks or fields can't be merged here yet.",
                    ));
                }
                moved.push(&cell.text);
            }
        }
    }
    let anchor = &table.rows[r0].cells[c0];
    let joined: String = std::iter::once(anchor.text.as_str())
        .filter(|t| !t.is_empty())
        .chain(moved.iter().copied())
        .collect::<Vec<_>>()
        .join("\n");
    for r in r0..=r1 {
        for c in c0..=c1 {
            let cell = &mut table.rows[r].cells[c];
            if (r, c) == (r0, c0) {
                if joined != cell.text {
                    super::cell_format::rebase(cell, &joined);
                    cell.text = joined.clone();
                }
                cell.grid_span = (c1 - c0 + 1) as u32;
                cell.row_span = (r1 - r0 + 1) as u32;
                cell.h_merge = false;
                cell.v_merge = false;
            } else {
                if !cell.text.is_empty() {
                    super::cell_format::rebase(cell, "");
                    cell.text.clear();
                }
                cell.grid_span = 1;
                cell.row_span = 1;
                cell.h_merge = c > c0;
                cell.v_merge = r > r0;
            }
        }
    }
    Ok((r0, c0))
}

/// Table Layout > Split Cells: the merged cell that covers `(row, col)` goes back to the `cols` columns and `rows` rows
/// of the grid it spans, each cell of it as it was (the text stays in the cell it was merged into).
///
/// This is the whole of what is supported: splitting into the grid the cell covers. Splitting a cell that is not merged,
/// or a merged cell into another number of columns or rows, would insert grid columns or rows and widen the spans of the
/// cells beside it, which is refused with `table_split_unsupported` and its reason. Sizes outside 1 to
/// [`MAX_SPLIT_SIDE`] are refused with `table_split_size`. Returns the cell split.
pub fn split_cell(
    table: &mut TableModel,
    row: usize,
    col: usize,
    cols: u32,
    rows: u32,
) -> Result<(usize, usize), EditError> {
    cell_at(table, row, col).ok_or_else(|| out_of_range(row, col))?;
    if !(1..=MAX_SPLIT_SIDE).contains(&cols) || !(1..=MAX_SPLIT_SIDE).contains(&rows) {
        return Err(EditError::refused(
            "table_split_size",
            format!(
                "Enter a whole number from 1 to {MAX_SPLIT_SIDE} for the columns and the rows."
            ),
        ));
    }
    let (ar, ac) = merge_anchor_of(table, row, col);
    let (r0, c0, r1, c1) = merged_extent(table, ar, ac);
    let (span_cols, span_rows) = ((c1 - c0 + 1) as u32, (r1 - r0 + 1) as u32);
    if span_cols == 1 && span_rows == 1 {
        return Err(EditError::refused(
            "table_split_unsupported",
            "This cell is not merged. Splitting it would add columns or rows to the table, which can't be done here yet.",
        ));
    }
    if (cols, rows) != (span_cols, span_rows) {
        return Err(EditError::refused(
            "table_split_unsupported",
            format!(
                "This merged cell can only be split into the {span_cols} columns and {span_rows} rows it covers. Splitting it into another number would add columns or rows to the table, which can't be done here yet."
            ),
        ));
    }
    for r in r0..=r1 {
        for c in c0..=c1 {
            let cell = &mut table.rows[r].cells[c];
            cell.grid_span = 1;
            cell.row_span = 1;
            cell.h_merge = false;
            cell.v_merge = false;
        }
    }
    Ok((r0, c0))
}

/// Most columns or rows Split Cells takes, as the Insert Table dialog's limit.
pub const MAX_SPLIT_SIDE: u32 = 75;

/// Table Layout > Align Top / Center Vertically / Align Bottom: sets where the text of each cell in `cells` sits. A
/// cell a merge covers is left as it is (its merged cell is the one that shows). Refused when a cell is not in the table.
pub fn set_cell_anchor(
    table: &mut TableModel,
    cells: &[(usize, usize)],
    anchor: CellAnchor,
) -> Result<(), EditError> {
    for &(r, c) in cells {
        cell_at(table, r, c).ok_or_else(|| out_of_range(r, c))?;
    }
    for &(r, c) in cells {
        let cell = &mut table.rows[r].cells[c];
        if !cell.is_covered() {
            cell.anchor = Some(anchor);
        }
    }
    Ok(())
}

/// Table Layout > Cell Margins presets, left, right, top and bottom in EMU, as PowerPoint's menu sets them.
pub fn margin_preset(name: &str) -> Option<[i64; 4]> {
    const IN: i64 = 914_400;
    Some(match name {
        "normal" => [IN / 10, IN / 10, IN / 20, IN / 20],
        "none" => [0, 0, 0, 0],
        "narrow" => [IN / 20; 4],
        "wide" => [IN * 3 / 20; 4],
        _ => return None,
    })
}

/// Table Layout > Cell Margins: `margins` (left, right, top, bottom EMU) on each cell of `cells`.
pub fn set_cell_margins(
    table: &mut TableModel,
    cells: &[(usize, usize)],
    margins: [i64; 4],
) -> Result<(), EditError> {
    for &(r, c) in cells {
        cell_at(table, r, c).ok_or_else(|| out_of_range(r, c))?;
    }
    for &(r, c) in cells {
        table.rows[r].cells[c].margins = Some(margins);
    }
    Ok(())
}

/// Height the writer gives a row that names none (slide px).
pub const DEFAULT_ROW_PX: f64 = 40.0;

/// What Table Layout > Cell Size changes: the height of some rows, the width of some columns, or spreads either evenly.
#[derive(Debug, Clone, PartialEq)]
pub enum CellSize {
    /// Each of these rows this tall (px).
    Height(Vec<usize>, f64),
    /// Each of these columns this wide (px).
    Width(Vec<usize>, f64),
    /// These rows share their total height evenly.
    DistributeRows(Vec<usize>),
    /// These columns share their total width evenly.
    DistributeColumns(Vec<usize>),
}

/// Apply `size` to a table element: rows keep their own heights (px) and the frame grows or shrinks by what they
/// changed; columns are fractions of the frame's width, so a new width moves the frame's width and every fraction.
pub fn resize_table(el: &mut EditableElement, size: &CellSize) -> Result<(), EditError> {
    let frame_w = el.width;
    let table = require_table(el).map_err(map_err)?;
    let (rows, cols) = (table.rows.len(), table.column_widths.len());
    let check = |list: &[usize], n: usize, what: &str| -> Result<(), EditError> {
        if list.is_empty() {
            return Err(EditError::refused(
                "table_cell_range",
                format!("Pick the {what}s to size."),
            ));
        }
        match list.iter().find(|i| **i >= n) {
            Some(i) => Err(EditError::refused(
                "table_cell_range",
                format!("The table has no {what} {}.", i + 1),
            )),
            None => Ok(()),
        }
    };
    let row_px = |t: &TableModel, r: usize| {
        t.rows[r]
            .height
            .filter(|h| *h > 0.0)
            .unwrap_or(DEFAULT_ROW_PX)
    };
    let mut height_delta = 0.0;
    let mut new_width = None;
    let mut columns = |list: &[usize], set_px: Option<f64>| -> Result<(), EditError> {
        check(list, cols, "column")?;
        let sum: f64 = table.column_widths.iter().sum();
        let sum = if sum > 0.0 { sum } else { 1.0 };
        let mut px: Vec<f64> = table
            .column_widths
            .iter()
            .map(|f| f / sum * frame_w)
            .collect();
        let each =
            set_px.unwrap_or_else(|| list.iter().map(|&c| px[c]).sum::<f64>() / list.len() as f64);
        for &c in list {
            px[c] = each;
        }
        let total: f64 = px.iter().sum();
        table.column_widths = px.iter().map(|w| w / total).collect();
        new_width = Some(total);
        Ok(())
    };
    match size {
        CellSize::Width(list, px) => columns(list, Some(*px))?,
        CellSize::DistributeColumns(list) => columns(list, None)?,
        CellSize::Height(list, px) => {
            check(list, rows, "row")?;
            for &r in list {
                height_delta += px - row_px(table, r);
                table.rows[r].height = Some(*px);
            }
        }
        CellSize::DistributeRows(list) => {
            check(list, rows, "row")?;
            let total: f64 = list.iter().map(|&r| row_px(table, r)).sum();
            let each = total / list.len() as f64;
            for &r in list {
                table.rows[r].height = Some(each);
            }
        }
    }
    if height_delta != 0.0 {
        el.height = (el.height + height_delta).max(1.0);
    }
    if let Some(w) = new_width {
        el.width = w;
    }
    Ok(())
}

/// Table Design > Shading: `fill` on each cell of `cells` (a covered cell too, so a later split keeps the colour).
pub fn set_cell_fill(
    table: &mut TableModel,
    cells: &[(usize, usize)],
    fill: CellFill,
) -> Result<(), EditError> {
    for &(r, c) in cells {
        cell_at(table, r, c).ok_or_else(|| out_of_range(r, c))?;
    }
    for &(r, c) in cells {
        table.rows[r].cells[c].fill = Some(fill.clone());
    }
    Ok(())
}

/// Table Design > Borders: the edges `set` names on the rectangle `cells` spans get `line` (or no line). An edge two
/// cells share is set on both, so neither cell's own line shows through.
pub fn set_cell_borders(
    table: &mut TableModel,
    cells: &[(usize, usize)],
    set: BorderSet,
    line: CellEdge,
) -> Result<(), EditError> {
    for &(r, c) in cells {
        cell_at(table, r, c).ok_or_else(|| out_of_range(r, c))?;
    }
    let Some(&(r0, c0)) = cells.iter().min() else {
        return Ok(());
    };
    let r1 = cells.iter().map(|c| c.0).max().unwrap_or(r0);
    let c1 = cells.iter().map(|c| c.1).max().unwrap_or(c0);
    let (top, bottom, left, right) = (0usize, 1usize, 2usize, 3usize);
    let none = CellEdge {
        color: None,
        width: line.width,
    };
    let put = |t: &mut TableModel, r: usize, c: usize, side: usize, edge: &CellEdge| {
        // side: 0 top, 1 bottom, 2 left, 3 right; edges are stored left, right, top, bottom.
        let (slot, nr, nc, nslot) = match side {
            0 => (2, r.checked_sub(1), Some(c), 3),
            1 => (3, Some(r + 1), Some(c), 2),
            2 => (0, Some(r), c.checked_sub(1), 1),
            _ => (1, Some(r), Some(c + 1), 0),
        };
        t.rows[r].cells[c].edges[slot] = Some(edge.clone());
        if let (Some(nr), Some(nc)) = (nr, nc) {
            if let Some(cell) = t.rows.get_mut(nr).and_then(|row| row.cells.get_mut(nc)) {
                cell.edges[nslot] = Some(edge.clone());
            }
        }
    };
    for r in r0..=r1 {
        for c in c0..=c1 {
            for side in [top, bottom, left, right] {
                let outer = match side {
                    0 => r == r0,
                    1 => r == r1,
                    2 => c == c0,
                    _ => c == c1,
                };
                let horizontal = side == top || side == bottom;
                let on = match set {
                    BorderSet::None | BorderSet::All => true,
                    BorderSet::Outside => outer,
                    BorderSet::Inside => !outer,
                    BorderSet::Top => side == top && r == r0,
                    BorderSet::Bottom => side == bottom && r == r1,
                    BorderSet::Left => side == left && c == c0,
                    BorderSet::Right => side == right && c == c1,
                    BorderSet::InsideHorizontal => horizontal && !outer,
                    BorderSet::InsideVertical => !horizontal && !outer,
                };
                if on {
                    let edge = if set == BorderSet::None { &none } else { &line };
                    put(table, r, c, side, edge);
                }
            }
        }
    }
    Ok(())
}

fn require_table(el: &mut EditableElement) -> Result<&mut TableModel, String> {
    if el.type_ != "table" {
        return Err("element is not a table".into());
    }
    el.table
        .as_mut()
        .ok_or_else(|| "element is not a table".to_owned())
}

fn change(kind: ChangeKind, label: &str) -> ChangeSet {
    ChangeSet::new(kind, label)
}

pub fn register_table_commands(registry: &mut CommandRegistry) {
    super::cell_format::register_cell_format_commands(registry);
    registry.register(
        Command::stub("setSlideCellText", "setSlideCellText").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let row = arg_u32(args, "row")?;
            let col = arg_u32(args, "col")?;
            let text = arg_str(args, "text")?.to_owned();
            h.set_slide_cell_text(
                slide,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                row,
                col,
                &text,
            )?;
            Ok(change(ChangeKind::Other, "setSlideCellText"))
        }),
    );
    registry.register(
        Command::stub("insertSlideTableRow", "insertSlideTableRow").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let row = arg_u32(args, "row")?;
            let position = arg_str(args, "position")?.to_owned();
            // `copyRow` (Tab in the last cell): the new row copies the cell properties and height of `row`.
            let copy_row = match args.get("copyRow") {
                None => false,
                Some(v) => v.as_bool().ok_or_else(|| EditError::Other {
                    message: "`copyRow` must be a boolean".into(),
                })?,
            };
            h.insert_slide_row(
                slide,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                row,
                &position,
                copy_row,
            )?;
            Ok(change(ChangeKind::Structure, "insertSlideTableRow"))
        }),
    );
    registry.register(
        Command::stub("deleteSlideTableRow", "deleteSlideTableRow").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let row = arg_u32(args, "row")?;
            h.delete_slide_row(slide, arg_id(args), arg_u32_opt(args, "elementIndex"), row)
                .map_err(map_err)?;
            Ok(change(ChangeKind::Structure, "deleteSlideTableRow"))
        }),
    );
    registry.register(
        Command::stub("insertSlideTableColumn", "insertSlideTableColumn").with_runner(
            |host, args| {
                let h = host_mut(host)?;
                let slide = arg_u32(args, "slideIndex")?;
                let col = arg_u32(args, "col")?;
                let position = arg_str(args, "position")?.to_owned();
                h.insert_slide_column(
                    slide,
                    arg_id(args),
                    arg_u32_opt(args, "elementIndex"),
                    col,
                    &position,
                )
                .map_err(map_err)?;
                Ok(change(ChangeKind::Structure, "insertSlideTableColumn"))
            },
        ),
    );
    registry.register(
        Command::stub("deleteSlideTableColumn", "deleteSlideTableColumn").with_runner(
            |host, args| {
                let h = host_mut(host)?;
                let slide = arg_u32(args, "slideIndex")?;
                let col = arg_u32(args, "col")?;
                h.delete_slide_column(slide, arg_id(args), arg_u32_opt(args, "elementIndex"), col)
                    .map_err(map_err)?;
                Ok(change(ChangeKind::Structure, "deleteSlideTableColumn"))
            },
        ),
    );
}

impl PptxHost {
    /// Set the Table Style Options and style of the tables `looks` names (`(element id, look)`), as one change.
    /// Refused, with nothing changed, when an id is missing or not a table.
    pub fn set_table_looks(
        &mut self,
        slide_index: u32,
        looks: &[(String, TableLook)],
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            for (id, _) in looks {
                if !slide
                    .elements
                    .iter()
                    .any(|e| e.id == *id && e.type_ == "table")
                {
                    return Err(format!("element {id} is not a table on this slide"));
                }
            }
            for (id, look) in looks {
                if let Some(el) = slide.elements.iter_mut().find(|e| e.id == *id) {
                    el.table_look = Some(look.clone());
                }
            }
        }
        self.touch(slide_index)
    }

    /// Change Shape (#1430): give each shape in `ids` the preset `prst`. Only shapes (not pictures, tables or lines)
    /// change; anything else is an error and changes nothing.
    pub fn set_shape_types(
        &mut self,
        slide_index: u32,
        ids: &[String],
        prst: &str,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            for id in ids {
                let ok = slide.elements.iter().any(|e| {
                    e.id == *id
                        && matches!(e.type_.as_str(), "shape" | "text")
                        && !crate::render::is_open_line_preset(e.shape_type.as_deref())
                });
                if !ok {
                    return Err(format!("element {id} is not a shape on this slide"));
                }
            }
            for el in slide.elements.iter_mut().filter(|e| ids.contains(&e.id)) {
                el.shape_type = Some(prst.to_owned());
            }
        }
        self.touch(slide_index)
    }

    pub fn set_slide_cell_text(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        row: u32,
        col: u32,
        text: &str,
    ) -> Result<(), EditError> {
        let changed = {
            let slide = self.slide_mut(slide_index).map_err(map_err)?;
            let idx = Self::resolve_index(slide, element_id, element_index).map_err(map_err)?;
            let before = slide.elements[idx]
                .table
                .as_ref()
                .and_then(|t| t.rows.get(row as usize))
                .and_then(|r| r.cells.get(col as usize))
                .map(|c| c.text.clone());
            set_cell_text(&mut slide.elements[idx], row, col, text)?;
            let after = slide.elements[idx]
                .table
                .as_ref()
                .and_then(|t| t.rows.get(row as usize))
                .and_then(|r| r.cells.get(col as usize))
                .map(|c| c.text.clone());
            if before != after {
                slide.elements[idx].table_authored = true;
            }
            before != after
        };
        if changed {
            self.touch(slide_index).map_err(map_err)?;
        }
        Ok(())
    }

    pub fn insert_slide_row(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        row: u32,
        position: &str,
        copy_row: bool,
    ) -> Result<(), EditError> {
        if !matches!(position, "above" | "below") {
            return Err(map_err(format!("insertSlideTableRow position {position}")));
        }
        if copy_row && position != "below" {
            return Err(map_err("copyRow goes with position below".to_owned()));
        }
        let changed = {
            let slide = self.slide_mut(slide_index).map_err(map_err)?;
            let idx = Self::resolve_index(slide, element_id, element_index).map_err(map_err)?;
            let before = slide.elements[idx]
                .table
                .as_ref()
                .map(|t| t.rows.len())
                .unwrap_or(0);
            let table = require_table(&mut slide.elements[idx]).map_err(map_err)?;
            if copy_row {
                insert_row_like(table, row as usize)?;
            } else {
                insert_row(table, row as usize, position);
            }
            let after = slide.elements[idx]
                .table
                .as_ref()
                .map(|t| t.rows.len())
                .unwrap_or(0);
            if after != before {
                slide.elements[idx].table_authored = true;
            }
            after != before
        };
        if changed {
            self.touch(slide_index).map_err(map_err)?;
        }
        Ok(())
    }

    /// Table Layout > Insert Above / Below: one new row copying row `row` (see [`insert_row_copying`]).
    pub fn insert_slide_row_copying(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        row: u32,
        position: &str,
    ) -> Result<(), EditError> {
        if !matches!(position, "above" | "below") {
            return Err(map_err(format!("insert row position {position}")));
        }
        self.edit_table_structure(slide_index, element_id, |table| {
            insert_row_copying(table, row as usize, position)
        })
    }

    /// Table Layout > Insert Left / Right: one new column copying column `col` (see [`insert_column_copying`]).
    pub fn insert_slide_column_copying(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        col: u32,
        position: &str,
    ) -> Result<(), EditError> {
        if !matches!(position, "left" | "right") {
            return Err(map_err(format!("insert column position {position}")));
        }
        self.edit_table_structure(slide_index, element_id, |table| {
            insert_column_copying(table, col as usize, position)
        })
    }

    /// Table Layout > Merge Cells on the rectangle of `cells` (see [`merge_cells`]); returns the anchor `(row, col)`.
    pub fn merge_slide_cells(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        cells: &[(usize, usize)],
    ) -> Result<(usize, usize), EditError> {
        let mut anchor = None;
        self.edit_table_structure(slide_index, element_id, |table| {
            anchor = Some(merge_cells(table, cells)?);
            Ok(())
        })?;
        anchor.ok_or_else(|| EditError::Other {
            message: "merge made no anchor".into(),
        })
    }

    /// Table Layout > Split Cells on the cell `(row, col)` (see [`split_cell`]); returns the cell split.
    pub fn split_slide_cell(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        (row, col): (usize, usize),
        (cols, rows): (u32, u32),
    ) -> Result<(usize, usize), EditError> {
        let mut at = None;
        self.edit_table_structure(slide_index, element_id, |table| {
            at = Some(split_cell(table, row, col, cols, rows)?);
            Ok(())
        })?;
        at.ok_or_else(|| EditError::Other {
            message: "split found no cell".into(),
        })
    }

    /// Table Layout > Align Top / Center Vertically / Align Bottom on `cells` (see [`set_cell_anchor`]).
    pub fn anchor_slide_cells(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        cells: &[(usize, usize)],
        anchor: CellAnchor,
    ) -> Result<(), EditError> {
        self.edit_table_structure(slide_index, element_id, |table| {
            set_cell_anchor(table, cells, anchor)
        })
    }

    /// Table Design > Shading on `cells` of the table.
    pub fn shade_slide_cells(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        cells: &[(usize, usize)],
        fill: CellFill,
    ) -> Result<(), EditError> {
        self.edit_table_structure(slide_index, element_id, |table| {
            set_cell_fill(table, cells, fill)
        })
    }

    /// Table Design > Borders on `cells` of the table.
    pub fn border_slide_cells(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        cells: &[(usize, usize)],
        set: BorderSet,
        line: CellEdge,
    ) -> Result<(), EditError> {
        self.edit_table_structure(slide_index, element_id, |table| {
            set_cell_borders(table, cells, set, line)
        })
    }

    /// Run `edit` on the table `element_id` of the slide; a table it changed is written back on save.
    /// Table Layout > Cell Size and Distribute Rows / Columns (see [`resize_table`]).
    pub fn resize_slide_table(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        size: &CellSize,
    ) -> Result<(), EditError> {
        {
            let slide = self.slide_mut(slide_index).map_err(map_err)?;
            let idx = Self::resolve_index(slide, element_id, None).map_err(map_err)?;
            resize_table(&mut slide.elements[idx], size)?;
            slide.elements[idx].table_authored = true;
        }
        self.touch(slide_index).map_err(map_err)
    }

    /// Table Layout > Cell Margins.
    pub fn margin_slide_cells(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        cells: &[(usize, usize)],
        margins: [i64; 4],
    ) -> Result<(), EditError> {
        self.edit_table_structure(slide_index, element_id, |table| {
            set_cell_margins(table, cells, margins)
        })
    }

    fn edit_table_structure(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        edit: impl FnOnce(&mut TableModel) -> Result<(), EditError>,
    ) -> Result<(), EditError> {
        {
            let slide = self.slide_mut(slide_index).map_err(map_err)?;
            let idx = Self::resolve_index(slide, element_id, None).map_err(map_err)?;
            let table = require_table(&mut slide.elements[idx]).map_err(map_err)?;
            edit(table)?;
            slide.elements[idx].table_authored = true;
        }
        self.touch(slide_index).map_err(map_err)
    }

    pub fn delete_slide_row(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        row: u32,
    ) -> Result<(), String> {
        let changed = {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            let before = slide.elements[idx]
                .table
                .as_ref()
                .map(|t| t.rows.len())
                .unwrap_or(0);
            delete_row(require_table(&mut slide.elements[idx])?, row as usize);
            let after = slide.elements[idx]
                .table
                .as_ref()
                .map(|t| t.rows.len())
                .unwrap_or(0);
            if after != before {
                slide.elements[idx].table_authored = true;
            }
            after != before
        };
        if changed {
            self.touch(slide_index)?;
        }
        Ok(())
    }

    pub fn insert_slide_column(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        col: u32,
        position: &str,
    ) -> Result<(), String> {
        if !matches!(position, "left" | "right") {
            return Err(format!("insertSlideTableColumn position {position}"));
        }
        let changed = {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            let before = slide.elements[idx]
                .table
                .as_ref()
                .map(|t| t.column_widths.len())
                .unwrap_or(0);
            insert_column(
                require_table(&mut slide.elements[idx])?,
                col as usize,
                position,
            );
            let after = slide.elements[idx]
                .table
                .as_ref()
                .map(|t| t.column_widths.len())
                .unwrap_or(0);
            if after != before {
                slide.elements[idx].table_authored = true;
            }
            after != before
        };
        if changed {
            self.touch(slide_index)?;
        }
        Ok(())
    }

    pub fn delete_slide_column(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        col: u32,
    ) -> Result<(), String> {
        let changed = {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            let before = slide.elements[idx]
                .table
                .as_ref()
                .map(|t| t.column_widths.len())
                .unwrap_or(0);
            delete_column(require_table(&mut slide.elements[idx])?, col as usize);
            let after = slide.elements[idx]
                .table
                .as_ref()
                .map(|t| t.column_widths.len())
                .unwrap_or(0);
            if after != before {
                slide.elements[idx].table_authored = true;
            }
            after != before
        };
        if changed {
            self.touch(slide_index)?;
        }
        Ok(())
    }
}
