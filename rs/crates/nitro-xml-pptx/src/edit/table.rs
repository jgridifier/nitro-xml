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
    /// The source cell holds a line break or a field, which the flat `text` cannot carry back.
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
        }
    }

    /// Whether an edit set a format on this cell, which save writes over the opened runs.
    pub fn has_authored_format(&self) -> bool {
        self.formats.iter().any(|f| !f.opened)
            || self.paragraph_formats.iter().any(|p| p.is_authored())
    }

    /// Why the cell cannot be typed into, as `(code, message)`. Merged cells and cells with line breaks or fields
    /// are not modelled for editing yet; refusing keeps the file as it was.
    pub fn edit_refusal(&self) -> Option<(&'static str, &'static str)> {
        if self.grid_span > 1 || self.row_span > 1 || self.h_merge || self.v_merge {
            Some((
                "table_cell_merged",
                "This cell is part of a merged cell, and merged cells can't be edited here yet.",
            ))
        } else if self.rich_content {
            Some((
                "table_cell_rich",
                "This cell has line breaks or fields, which can't be edited here yet.",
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
                            text: cell.text.clone(),
                            grid_span: cell.grid_span.max(1),
                            row_span: cell.row_span.max(1),
                            h_merge: cell.h_merge,
                            v_merge: cell.v_merge,
                            source: Some((ri, ci)),
                            rich_content: cell.has_break_or_field,
                            formats: super::cell_format::opened_formats(cell),
                            paragraph_formats: super::cell_format::opened_paragraph_formats(cell),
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
/// cell is merged or holds a line break or field. Nothing changes when it refuses.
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
/// with the text emptied, as Tab in the last cell of a PowerPoint table does. A row holding a merged cell is
/// refused: the copy would need the merge continued, which the model does not do here.
pub fn insert_row_like(table: &mut TableModel, row_idx: usize) -> Result<(), EditError> {
    let source = table.rows.get(row_idx).ok_or_else(|| {
        EditError::refused(
            "table_row_range",
            format!("table has no row {row_idx} to add a row after"),
        )
    })?;
    if let Some((code, message)) = source.cells.iter().find_map(TableCellModel::edit_refusal) {
        return Err(EditError::refused(code, message));
    }
    let row = TableRowModel {
        height: source.height,
        cells: source
            .cells
            .iter()
            .map(|cell| TableCellModel {
                text: String::new(),
                // The new cell starts empty: what was set on the text above it stays above.
                formats: Vec::new(),
                paragraph_formats: Vec::new(),
                ..cell.clone()
            })
            .collect(),
        source_row: source.source_row,
        fresh_row_id: source.source_row.is_some(),
    };
    table.rows.insert(row_idx + 1, row);
    Ok(())
}

/// An empty cell that keeps the cell properties (`a:tcPr`) and the run properties of the empty text of `from`, with no
/// merge: what PowerPoint puts in a row or column it inserts next to `from`.
fn emptied_copy(from: &TableCellModel) -> TableCellModel {
    TableCellModel {
        source: from.source,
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
    table.column_widths = normalize_widths(&widths);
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

    /// Run `edit` on the table `element_id` of the slide; a table it changed is written back on save.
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
