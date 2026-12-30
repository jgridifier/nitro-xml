// SPDX-License-Identifier: MIT
//! Word's Table Design and Table Layout tabs on the model: merge and split, sizes, alignment, header rows, shading, borders,
//! style options, sorting and turning a table into text. Inserting and deleting rows and columns is [`super::table_ops`].

use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::small_sort::SmallSort;
use serde_json::{json, Map, Value};

use super::home::Pos;
use super::host::{CellPath, DocxHost};
use super::table_ops::{
    blank_cell, cells_of, check_table, delete_column, delete_row, grid_widths, insert_column,
    insert_row, rows_of, span_of, starts,
};
use super::text::is_atom_run;

/// The smallest column and row, in twips.
const MIN_COLUMN: i64 = 240;
/// Word's cell margins, left and right together.
const CELL_MARGINS: i64 = 216;

fn refuse(code: &'static str, message: impl Into<String>) -> EditError {
    EditError::refused(code, message.into())
}

fn other(message: impl Into<String>) -> EditError {
    EditError::Other {
        message: message.into(),
    }
}

/// A block of cells of one table: rows `r0..=r1`, grid columns `g0..g1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cells {
    pub block: usize,
    pub r0: usize,
    pub r1: usize,
    pub g0: usize,
    pub g1: usize,
}

impl Cells {
    /// The cells between two positions of one table, or the cell of `a` when `b` is outside it. `None` outside tables.
    pub fn between(host: &DocxHost, a: Pos, b: Pos) -> Option<Self> {
        let here = host.cell_path(a.0).or_else(|| host.cell_path(b.0))?;
        let ends = [a.0, b.0].map(|p| {
            host.cell_path(p)
                .filter(|c| c.block == here.block)
                .unwrap_or(here)
        });
        let table = host.blocks.get(here.block)?;
        let grid = |c: CellPath| {
            let row = rows_of(table).get(c.row)?;
            let start = *starts(row).get(c.col)?;
            Some((start, start + span_of(cells_of(row).get(c.col)?)))
        };
        let (x, y) = (grid(ends[0])?, grid(ends[1])?);
        Some(Self {
            block: here.block,
            r0: ends[0].row.min(ends[1].row),
            r1: ends[0].row.max(ends[1].row),
            g0: x.0.min(y.0),
            g1: x.1.max(y.1),
        })
    }

    /// `(row, cell index)` of every cell that overlaps the block.
    fn list(&self, table: &Value) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for r in self.r0..=self.r1 {
            let Some(row) = rows_of(table).get(r) else {
                continue;
            };
            for (c, start) in starts(row).into_iter().enumerate() {
                let end = start + span_of(&cells_of(row)[c]);
                if start < self.g1 && end > self.g0 {
                    out.push((r, c));
                }
            }
        }
        out
    }

    /// The block widened until no merged cell sticks out of it.
    fn closed(mut self, table: &Value) -> Self {
        loop {
            let was = self;
            for (r, c) in self.list(table) {
                let row = &rows_of(table)[r];
                let start = starts(row)[c];
                self.g0 = self.g0.min(start);
                self.g1 = self.g1.max(start + span_of(&cells_of(row)[c]));
                let (top, bottom) = vertical_extent(table, r, start);
                self.r0 = self.r0.min(top);
                self.r1 = self.r1.max(bottom);
            }
            if self == was {
                return self;
            }
        }
    }
}

fn merge_kind(cell: &Value) -> &str {
    cell.get("verticalMerge")
        .and_then(Value::as_str)
        .unwrap_or("")
}

/// The cell of row `r` that starts at grid column `start`.
fn cell_at(table: &Value, r: usize, start: usize) -> Option<(usize, &Value)> {
    let row = rows_of(table).get(r)?;
    let c = starts(row).iter().position(|s| *s == start)?;
    Some((c, &cells_of(row)[c]))
}

/// First and last row of the vertically merged cell at (`r`, grid column `start`).
fn vertical_extent(table: &Value, r: usize, start: usize) -> (usize, usize) {
    let kind = |r: usize| cell_at(table, r, start).map_or("", |(_, c)| merge_kind(c));
    let mut top = r;
    while kind(top) == "continue" && top > 0 {
        top -= 1;
    }
    let mut bottom = r;
    if !kind(r).is_empty() {
        while kind(bottom + 1) == "continue" {
            bottom += 1;
        }
    }
    (top, bottom)
}

fn table_mut(host: &mut DocxHost, block: usize) -> Result<&mut Map<String, Value>, EditError> {
    host.table_mut(block)
        .map_err(other)?
        .as_object_mut()
        .ok_or_else(|| other("table is not an object"))
}

fn cell_mut(host: &mut DocxHost, block: usize, r: usize, c: usize) -> Option<&mut Value> {
    host.blocks
        .get_mut(block)?
        .get_mut("rows")?
        .get_mut(r)?
        .get_mut(c)
}

fn paragraphs(cell: &Value) -> &[Value] {
    cell.get("paragraphs")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn text_of(p: &Value) -> String {
    p.get("runs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| r.get("text")?.as_str())
        .collect()
}

fn is_blank(p: &Value) -> bool {
    text_of(p).is_empty()
        && !p
            .get("runs")
            .and_then(Value::as_array)
            .is_some_and(|r| r.iter().any(is_atom_run))
}

/// What a command of the two tabs does to a block of cells.
#[derive(Debug, Clone)]
pub enum Command {
    Merge,
    Split {
        rows: usize,
        cols: usize,
    },
    SplitTable,
    ToText,
    /// As many rows as are picked, above (`false`) or below them.
    InsertRows(bool),
    /// As many columns as are picked, left (`false`) or right of them.
    InsertColumns(bool),
    DeleteRows,
    DeleteColumns,
    DeleteTable,
    /// Vertical (`top`, `center`, `bottom`) and horizontal alignment.
    Align(&'static str, &'static str),
    /// Twips; `None` lets the text decide.
    RowHeight(Option<i64>),
    ColumnWidth(i64),
    DistributeRows,
    DistributeColumns,
    /// `true`: as wide as the page's text column (given in twips), `false`: as the text needs.
    AutoFit(bool, i64),
    HeaderRows,
    CellMargins([i64; 4]),
    Position(&'static str),
    Sort {
        descending: bool,
    },
    /// A `w:tblLook` flag to turn over.
    Look(&'static str),
    Style(Option<String>),
    /// `#RRGGBB`, or `None` for no colour.
    Shading(Option<String>),
    /// Which lines, and the line itself (`None`: take them away).
    Borders(&'static str, Option<Value>),
}

const LINES: &[&str] = &[
    "none", "all", "outside", "inside", "top", "bottom", "left", "right", "insideH", "insideV",
];

fn inches(text: &str, low: f64, high: f64) -> Result<i64, String> {
    let bare = text.trim().trim_end_matches('"').trim();
    let (bare, per) = [
        ("in", 1440.0),
        ("cm", 1440.0 / 2.54),
        ("mm", 144.0 / 2.54),
        ("pt", 20.0),
    ]
    .iter()
    .find_map(|(unit, per)| Some((bare.strip_suffix(unit)?.trim(), *per)))
    .unwrap_or((bare, 1440.0));
    bare.parse::<f64>()
        .ok()
        .map(|n| n * per / 1440.0)
        .filter(|n| (low..=high).contains(n))
        .map(|n| (n * 1440.0).round() as i64)
        .ok_or_else(|| {
            format!("table_size_invalid: type a size from {low} to {high} inches, such as 0.5")
        })
}

impl Command {
    /// A `tablelayout.*` or `tabledesign.*` id without its argument. `None`: not a command of these tabs.
    pub fn parse(name: &str, arg: Option<&str>, column_width: i64) -> Option<Result<Self, String>> {
        let text = arg.unwrap_or("");
        let bad = |what: &str| Err(format!("table_command_invalid: {what}"));
        Some(match name {
            "tablelayout.merge" => Ok(Self::Merge),
            // Columns first, as PowerPoint's command has it.
            "tablelayout.split" => {
                let sides = text
                    .split_once('x')
                    .and_then(|(c, r)| Some((r.parse().ok()?, c.parse().ok()?)));
                match sides {
                    Some((rows, cols)) if (1..=20).contains(&rows) && (1..=20).contains(&cols) => {
                        Ok(Self::Split { rows, cols })
                    }
                    _ => bad("a cell splits into 1 to 20 rows and 1 to 20 columns"),
                }
            }
            "tablelayout.row-above" => Ok(Self::InsertRows(false)),
            "tablelayout.row-below" => Ok(Self::InsertRows(true)),
            "tablelayout.col-left" => Ok(Self::InsertColumns(false)),
            "tablelayout.col-right" => Ok(Self::InsertColumns(true)),
            "tablelayout.delete-row" => Ok(Self::DeleteRows),
            "tablelayout.delete-column" => Ok(Self::DeleteColumns),
            "tablelayout.delete-table" => Ok(Self::DeleteTable),
            "tablelayout.split-table" => Ok(Self::SplitTable),
            "tablelayout.to-text" => Ok(Self::ToText),
            "tablelayout.align" => {
                let mut parts = text.split('-');
                let v = match parts.next() {
                    Some("top") => "top",
                    Some("middle") => "center",
                    Some("bottom") => "bottom",
                    _ => {
                        return Some(bad(
                            "align is top, middle or bottom, then left, center or right",
                        ))
                    }
                };
                let h = match parts.next() {
                    Some("left") => "left",
                    Some("center") => "center",
                    Some("right") => "right",
                    _ => {
                        return Some(bad(
                            "align is top, middle or bottom, then left, center or right",
                        ))
                    }
                };
                Ok(Self::Align(v, h))
            }
            "tablelayout.height" if matches!(text, "auto" | "0") => Ok(Self::RowHeight(None)),
            "tablelayout.height" => inches(text, 0.01, 22.0).map(|h| Self::RowHeight(Some(h))),
            "tablelayout.width" => inches(text, 0.17, 22.0).map(Self::ColumnWidth),
            "tablelayout.distribute-rows" => Ok(Self::DistributeRows),
            "tablelayout.distribute-columns" => Ok(Self::DistributeColumns),
            "tablelayout.autofit" => match text {
                "window" => Ok(Self::AutoFit(true, column_width)),
                "contents" => Ok(Self::AutoFit(false, column_width)),
                _ => bad("autofit is contents or window"),
            },
            "tablelayout.repeat-header" => Ok(Self::HeaderRows),
            "tablelayout.cell-margins" => {
                let sides: Option<Vec<i64>> =
                    text.split(',').map(|s| inches(s, 0.0, 2.0).ok()).collect();
                match sides.as_deref() {
                    Some(&[t, r, b, l]) => Ok(Self::CellMargins([t, r, b, l])),
                    _ => bad("cell margins are four sizes in inches from 0 to 2"),
                }
            }
            "tablelayout.position" => match text {
                "left" => Ok(Self::Position("left")),
                "center" => Ok(Self::Position("center")),
                "right" => Ok(Self::Position("right")),
                _ => bad("position is left, center or right"),
            },
            "tablelayout.sort" => match text {
                "asc" => Ok(Self::Sort { descending: false }),
                "desc" => Ok(Self::Sort { descending: true }),
                _ => bad("sort is asc or desc"),
            },
            "tabledesign.header-row" => Ok(Self::Look("firstRow")),
            "tabledesign.total-row" => Ok(Self::Look("lastRow")),
            "tabledesign.banded-rows" => Ok(Self::Look("noHBand")),
            "tabledesign.first-column" => Ok(Self::Look("firstColumn")),
            "tabledesign.last-column" => Ok(Self::Look("lastColumn")),
            "tabledesign.banded-columns" => Ok(Self::Look("noVBand")),
            "tabledesign.style" => Ok(Self::Style(arg.filter(|s| *s != "none").map(str::to_owned))),
            "tabledesign.borders" => {
                let mut parts = text.split(':');
                let which = parts.next().unwrap_or("");
                let Some(which) = LINES.iter().find(|l| **l == which) else {
                    return Some(bad("unknown borders"));
                };
                let line = (*which != "none").then(|| {
                    let style = parts.next().filter(|s| !s.is_empty()).unwrap_or("single");
                    let size = parts.next().and_then(|n| n.parse::<f64>().ok()).unwrap_or(0.5);
                    let color = parts.next().filter(|s| !s.is_empty()).unwrap_or("auto");
                    json!({ "style": style, "sizeEighthPoints": (size.clamp(0.25, 6.0) * 8.0).round() as i64,
                        "spacePoints": 0, "color": color })
                });
                Ok(Self::Borders(which, line))
            }
            _ => return None,
        })
    }

    /// The name of the undo step.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Merge => "merge cells",
            Self::Split { .. } => "split cells",
            Self::SplitTable => "split table",
            Self::ToText => "convert to text",
            Self::InsertRows(_) => "insert rows",
            Self::InsertColumns(_) => "insert columns",
            Self::DeleteRows => "delete rows",
            Self::DeleteColumns => "delete columns",
            Self::DeleteTable => "delete table",
            Self::Align(..) => "cell alignment",
            Self::RowHeight(_) => "row height",
            Self::ColumnWidth(_) => "column width",
            Self::DistributeRows => "distribute rows",
            Self::DistributeColumns => "distribute columns",
            Self::AutoFit(..) => "autofit",
            Self::HeaderRows => "repeat header rows",
            Self::CellMargins(_) => "cell margins",
            Self::Position(_) => "table alignment",
            Self::Sort { .. } => "sort",
            Self::Look(_) => "table style options",
            Self::Style(_) => "table style",
            Self::Shading(_) => "shading",
            Self::Borders(..) => "borders",
        }
    }

    /// Change the cells `at`. Returns the host paragraph the caret goes to when its own is gone.
    pub fn apply(&self, host: &mut DocxHost, at: Cells) -> Result<Option<usize>, EditError> {
        host.ensure_base_blocks();
        let table = host.table_mut(at.block).map_err(other)?.clone();
        let done = self.run(host, at, &table)?;
        host.mark_touched(at.block);
        Ok(done)
    }

    fn run(
        &self,
        host: &mut DocxHost,
        at: Cells,
        table: &Value,
    ) -> Result<Option<usize>, EditError> {
        match self {
            Self::Merge => return merge(host, at, table),
            Self::Split { rows, cols } => return split(host, at, table, *rows, *cols),
            Self::SplitTable => return split_table(host, at, table),
            Self::ToText => return to_text(host, at, table),
            Self::InsertRows(below) => {
                let edge = if *below { at.r1 } else { at.r0 };
                for _ in at.r0..=at.r1 {
                    insert_row(host, at.block, edge, *below)?;
                }
                return Ok(first_cell(
                    host,
                    at.block,
                    edge + usize::from(*below),
                    at.g0,
                ));
            }
            Self::InsertColumns(right) => {
                // The merged cell over the edge is not one the column can go beside: take a row with a cell edge there.
                let edge = if *right { at.g1 } else { at.g0 };
                let (r, c) = cell_with_edge(table, edge, *right).ok_or_else(|| {
                    refuse(
                        "table_merge_ambiguous",
                        "A merged cell covers this edge in every row",
                    )
                })?;
                for _ in at.g0..at.g1 {
                    insert_column(host, at.block, r, c, *right)?;
                }
                return Ok(first_cell(host, at.block, at.r0, edge));
            }
            Self::DeleteTable => {
                super::table::delete_table(host, at.block)?;
                return Ok(None);
            }
            Self::DeleteRows => {
                if at.r0 == 0 && at.r1 + 1 >= rows_of(table).len() {
                    super::table::delete_table(host, at.block)?;
                    return Ok(None);
                }
                for r in (at.r0..=at.r1).rev() {
                    delete_row(host, at.block, r)?;
                }
                return Ok(first_cell(host, at.block, at.r0, at.g0));
            }
            Self::DeleteColumns => {
                if at.g0 == 0 && at.g1 >= widths(table).len() {
                    super::table::delete_table(host, at.block)?;
                    return Ok(None);
                }
                for g in (at.g0..at.g1).rev() {
                    let now = host.table_mut(at.block).map_err(other)?.clone();
                    let single = (0..rows_of(&now).len()).find_map(|r| {
                        let (c, cell) = cell_at(&now, r, g)?;
                        (span_of(cell) == 1).then_some((r, c))
                    });
                    let (r, c) = single.ok_or_else(|| {
                        refuse(
                            "table_merge_ambiguous",
                            "A merged cell covers this column in every row",
                        )
                    })?;
                    delete_column(host, at.block, r, c)?;
                }
                return Ok(first_cell(host, at.block, at.r0, at.g0));
            }
            Self::Align(v, h) => {
                for (r, c) in at.list(table) {
                    let Some(cell) = cell_mut(host, at.block, r, c) else {
                        continue;
                    };
                    cell["verticalAlign"] = json!(v);
                    for p in cell
                        .get_mut("paragraphs")
                        .and_then(Value::as_array_mut)
                        .into_iter()
                        .flatten()
                    {
                        p["align"] = json!(h);
                    }
                }
            }
            Self::RowHeight(height) => {
                for r in at.r0..=at.r1 {
                    let row = row_props(host, at.block, r)?;
                    match height {
                        Some(h) => {
                            row.insert("heightTwips".into(), json!(h));
                            row.entry("heightRule").or_insert(json!("atLeast"));
                        }
                        None => {
                            row.remove("heightTwips");
                            row.remove("heightRule");
                        }
                    }
                }
            }
            Self::DistributeRows => {
                let (r0, r1) = whole_when_one(at.r0, at.r1, rows_of(table).len());
                let height = |r: usize| {
                    let props = table.get("rowProperties").and_then(|p| p.get(r));
                    props.and_then(|p| p.get("heightTwips")?.as_i64())
                };
                // A row whose height the text decides is about a line high.
                let total: i64 = (r0..=r1).map(|r| height(r).unwrap_or(360)).sum();
                let each = total / (r1 - r0 + 1) as i64;
                for r in r0..=r1 {
                    let row = row_props(host, at.block, r)?;
                    row.insert("heightTwips".into(), json!(each));
                    row.entry("heightRule").or_insert(json!("atLeast"));
                }
            }
            Self::ColumnWidth(width) => {
                let mut grid = widths(table);
                for g in at.g0..at.g1.min(grid.len()) {
                    grid[g] = (width / (at.g1 - at.g0) as i64).max(MIN_COLUMN);
                }
                set_grid(host, at.block, &grid)?;
            }
            Self::DistributeColumns => {
                let mut grid = widths(table);
                let (g0, g1) = whole_when_one(at.g0, at.g1.saturating_sub(1), grid.len());
                let each = grid[g0..=g1].iter().sum::<i64>() / (g1 - g0 + 1) as i64;
                grid[g0..=g1].fill(each);
                set_grid(host, at.block, &grid)?;
            }
            Self::AutoFit(window, column) => {
                let grid = if *window {
                    scaled(&widths(table), *column)
                } else {
                    text_widths(table, *column)
                };
                set_grid(host, at.block, &grid)?;
                let t = table_mut(host, at.block)?;
                t.insert("tableLayout".into(), json!("autofit"));
            }
            Self::HeaderRows => {
                let on = (0..=at.r1).all(|r| {
                    let props = table.get("rowProperties").and_then(|p| p.get(r));
                    props.and_then(|p| p.get("header")).is_some()
                });
                // Header rows are the rows from the top down to the one picked.
                for r in 0..rows_of(table).len() {
                    let row = row_props(host, at.block, r)?;
                    if !on && r <= at.r1 {
                        row.insert("header".into(), json!(true));
                    } else {
                        row.remove("header");
                    }
                }
            }
            Self::CellMargins([t, r, b, l]) => {
                table_mut(host, at.block)?.insert(
                    "cellMargins".into(),
                    json!({ "top": t, "right": r, "bottom": b, "left": l }),
                );
            }
            Self::Position(p) => {
                let t = table_mut(host, at.block)?;
                t.insert("justification".into(), json!(p));
                t.remove("alignment");
                t.remove("indentTwips");
            }
            Self::Sort { descending } => sort(host, at, table, *descending)?,
            Self::Look(flag) => {
                let t = table_mut(host, at.block)?;
                let look = t.entry("look").or_insert_with(|| {
                    json!({ "firstRow": true, "lastRow": false, "firstColumn": true,
                        "lastColumn": false, "noHBand": false, "noVBand": true })
                });
                let now = look.get(*flag).and_then(Value::as_bool).unwrap_or(false);
                look[*flag] = json!(!now);
            }
            Self::Style(id) => {
                let t = table_mut(host, at.block)?;
                match id {
                    Some(id) => t.insert("style".into(), json!(id)),
                    None => t.remove("style"),
                };
                // The new look shows: lines and fills set by hand on the old one go, as in Word.
                t.remove("borders");
                t.entry("look").or_insert_with(|| {
                    json!({ "firstRow": true, "lastRow": false, "firstColumn": true,
                        "lastColumn": false, "noHBand": false, "noVBand": true })
                });
                for cell in t
                    .get_mut("rows")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_array_mut)
                    .flatten()
                    .filter_map(Value::as_object_mut)
                {
                    cell.remove("borders");
                    cell.remove("shadingFill");
                }
            }
            Self::Shading(color) => {
                for (r, c) in at.list(table) {
                    let Some(cell) = cell_mut(host, at.block, r, c).and_then(Value::as_object_mut)
                    else {
                        continue;
                    };
                    match color {
                        Some(color) => cell.insert("shadingFill".into(), json!(color)),
                        // Over a style's fill as well.
                        None => cell.insert("shadingFill".into(), json!("auto")),
                    };
                }
            }
            Self::Borders(which, line) => borders(host, at, table, which, line.as_ref()),
        }
        Ok(None)
    }
}

/// The first paragraph of the cell over grid column `g` of row `r`, or of the nearest one there is.
fn first_cell(host: &DocxHost, block: usize, r: usize, g: usize) -> Option<usize> {
    let rows = rows_of(host.blocks.get(block)?);
    let row = r.min(rows.len().checked_sub(1)?);
    let col = starts(&rows[row]).iter().filter(|s| **s <= g).count();
    host.cell_index(CellPath {
        block,
        row,
        col: col.saturating_sub(1),
        para: 0,
    })
}

/// A cell whose left (`right == false`) or right edge is the grid line `line`.
fn cell_with_edge(table: &Value, line: usize, right: bool) -> Option<(usize, usize)> {
    rows_of(table).iter().enumerate().find_map(|(r, row)| {
        let at = starts(row);
        let c = (0..at.len()).find(|c| {
            let edge = if right {
                at[*c] + span_of(&cells_of(row)[*c])
            } else {
                at[*c]
            };
            edge == line
        })?;
        Some((r, c))
    })
}

/// One row or column picked means all of them (Word's Distribute).
fn whole_when_one(from: usize, to: usize, len: usize) -> (usize, usize) {
    if from == to {
        (0, len.saturating_sub(1))
    } else {
        (from, to.min(len.saturating_sub(1)))
    }
}

fn row_props(
    host: &mut DocxHost,
    block: usize,
    r: usize,
) -> Result<&mut Map<String, Value>, EditError> {
    let t = table_mut(host, block)?;
    let rows = t.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
    let props = t
        .entry("rowProperties")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| other("rowProperties is not an array"))?;
    while props.len() < rows {
        props.push(json!({}));
    }
    props
        .get_mut(r)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| other(format!("no table row {r}")))
}

/// The grid's column widths, from the cells or an even share when the file gives none.
fn widths(table: &Value) -> Vec<i64> {
    let count = rows_of(table)
        .iter()
        .map(|r| cells_of(r).iter().map(span_of).sum::<usize>())
        .max()
        .unwrap_or(1);
    match grid_widths(table) {
        Some(g) if g.iter().all(|w| *w > 0) => g.iter().map(|w| *w as i64).collect(),
        _ => {
            let total = table
                .get("widthTwips")
                .and_then(Value::as_i64)
                .unwrap_or(9360);
            vec![(total / count.max(1) as i64).max(MIN_COLUMN); count.max(1)]
        }
    }
}

/// `grid` stretched or squeezed to `total`.
fn scaled(grid: &[i64], total: i64) -> Vec<i64> {
    let now: i64 = grid.iter().sum::<i64>().max(1);
    grid.iter()
        .map(|w| (w * total / now).max(MIN_COLUMN))
        .collect()
}

/// Columns as wide as their longest line, by a rough width a letter; together no wider than the page's text. Word measures
/// again when it opens the file.
fn text_widths(table: &Value, column: i64) -> Vec<i64> {
    let mut out = vec![MIN_COLUMN * 2; widths(table).len()];
    for row in rows_of(table) {
        for (cell, start) in cells_of(row).iter().zip(starts(row)) {
            if span_of(cell) > 1 {
                continue;
            }
            for p in paragraphs(cell) {
                let size = p
                    .get("runs")
                    .and_then(Value::as_array)
                    .and_then(|r| r.iter().find_map(|r| r.get("fontSize")?.as_f64()))
                    .unwrap_or(11.0);
                let longest = text_of(p)
                    .split('\n')
                    .map(|l| l.chars().count())
                    .max()
                    .unwrap_or(0);
                let need = (longest as f64 * size * 20.0 * 0.52) as i64 + CELL_MARGINS + 60;
                out[start] = out[start].max(need);
            }
        }
    }
    if out.iter().sum::<i64>() > column {
        out = scaled(&out, column);
    }
    out
}

/// Give the table new column widths: the grid, every cell and the table itself.
fn set_grid(host: &mut DocxHost, block: usize, grid: &[i64]) -> Result<(), EditError> {
    let t = table_mut(host, block)?;
    t.insert("grid".into(), json!(grid));
    t.insert("widthTwips".into(), json!(grid.iter().sum::<i64>()));
    for row in t
        .get_mut("rows")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let at = starts(row);
        for (cell, start) in row.as_array_mut().into_iter().flatten().zip(at) {
            let end = (start + span_of(cell)).min(grid.len());
            cell["widthTwips"] = json!(grid[start.min(end)..end].iter().sum::<i64>());
        }
    }
    Ok(())
}

/// Put the paragraphs `text` into a cell. A blank one it starts with takes the first text in, so that no empty line is left.
/// It stays the cell's first paragraph, by which the saver knows the cell.
pub(super) fn take_text(into: &mut Vec<Value>, mut text: Vec<Value>) {
    let plain = |p: &Value| {
        !p.get("runs")
            .and_then(Value::as_array)
            .is_some_and(|r| r.iter().any(is_atom_run))
    };
    if into.len() == 1 && is_blank(&into[0]) && text.first().is_some_and(plain) {
        into[0]["runs"] = text.remove(0)["runs"].clone();
    }
    into.extend(text);
}

fn merge(host: &mut DocxHost, at: Cells, table: &Value) -> Result<Option<usize>, EditError> {
    check_table(host, at.block)?;
    let at = at.closed(table);
    let cells = at.list(table);
    if cells.len() < 2 {
        return Err(refuse(
            "table_merge_one_cell",
            "Select two or more cells to merge",
        ));
    }
    // All the text goes into the first cell, one cell under the other.
    let mut kept: Vec<Value> = Vec::new();
    for (r, c) in &cells {
        let cell = &cells_of(&rows_of(table)[*r])[*c];
        if merge_kind(cell) != "continue" {
            kept.extend(paragraphs(cell).iter().filter(|p| !is_blank(p)).cloned());
        }
    }
    let (r0, c0) = cells[0];
    let first = cells_of(&rows_of(table)[r0])[c0].clone();
    let own: Vec<Value> = paragraphs(&first).first().cloned().into_iter().collect();
    let mut text = own;
    if text.iter().any(|p| !is_blank(p)) {
        text = kept;
    } else {
        take_text(&mut text, kept);
    }
    let span = at.g1 - at.g0;
    let width: i64 = widths(table)[at.g0..at.g1.min(widths(table).len())]
        .iter()
        .sum();
    for r in at.r0..=at.r1 {
        let row: Vec<usize> = cells.iter().filter(|c| c.0 == r).map(|c| c.1).collect();
        let (Some(&from), Some(&to)) = (row.first(), row.last()) else {
            continue;
        };
        let source = cells_of(&rows_of(table)[r])[from].clone();
        let mut cell = if r == at.r0 {
            let mut c = first.clone();
            c["paragraphs"] = json!(text);
            c
        } else {
            blank_cell(host, table, &source, span, &format!("m{r}c{from}"))
        };
        if span > 1 {
            cell["gridSpan"] = json!(span);
        } else if let Some(o) = cell.as_object_mut() {
            o.remove("gridSpan");
        }
        cell["widthTwips"] = json!(width);
        if at.r1 > at.r0 {
            cell["verticalMerge"] = json!(if r == at.r0 { "restart" } else { "continue" });
        } else if let Some(o) = cell.as_object_mut() {
            o.remove("verticalMerge");
        }
        let t = table_mut(host, at.block)?;
        if let Some(cells) = t
            .get_mut("rows")
            .and_then(|r_| r_.get_mut(r))
            .and_then(Value::as_array_mut)
        {
            cells.splice(from..=to, [cell]);
        }
    }
    prune_grid(host, at.block)?;
    Ok(host.cell_index(CellPath {
        block: at.block,
        row: r0,
        col: c0,
        para: 0,
    }))
}

fn split(
    host: &mut DocxHost,
    at: Cells,
    table: &Value,
    rows: usize,
    cols: usize,
) -> Result<Option<usize>, EditError> {
    check_table(host, at.block)?;
    let (r, c) = *at
        .list(table)
        .first()
        .ok_or_else(|| other("no cell to split"))?;
    let start = starts(&rows_of(table)[r])[c];
    let (top, bottom) = vertical_extent(table, r, start);
    let (c, cell) = cell_at(table, top, start)
        .map(|(c, v)| (c, v.clone()))
        .ok_or_else(|| other("no cell to split"))?;
    let covered = bottom - top + 1;
    if rows == 1 && cols == 1 {
        return Ok(None);
    }
    if covered > 1 && rows != 1 && rows != covered {
        return Err(refuse(
            "table_split_rows",
            format!("This cell covers {covered} rows: split it into {covered} rows, or into columns only"),
        ));
    }
    // 1. Rows. A merged cell comes apart into the rows it covers; one row is cut into `rows` rows, which the other cells
    //    of the row span.
    if covered > 1 && rows == covered {
        for row in top..=bottom {
            if let Some((i, _)) = cell_at(table, row, start) {
                if let Some(o) = cell_mut(host, at.block, row, i).and_then(Value::as_object_mut) {
                    o.remove("verticalMerge");
                }
            }
        }
    } else if covered == 1 && rows > 1 {
        let row = rows_of(table)[top].clone();
        let mut fresh = Vec::new();
        for n in 1..rows {
            let cells: Vec<Value> = cells_of(&row)
                .iter()
                .enumerate()
                .map(|(i, tpl)| {
                    let mut new =
                        blank_cell(host, table, tpl, span_of(tpl), &format!("s{top}-{n}c{i}"));
                    if i != c {
                        new["verticalMerge"] = json!("continue");
                    }
                    new
                })
                .collect();
            fresh.push(Value::Array(cells));
        }
        for i in (0..cells_of(&row).len()).filter(|i| *i != c) {
            if let Some(cell) = cell_mut(host, at.block, top, i) {
                if merge_kind(cell).is_empty() {
                    cell["verticalMerge"] = json!("restart");
                }
            }
        }
        let t = table_mut(host, at.block)?;
        if let Some(all) = t.get_mut("rows").and_then(Value::as_array_mut) {
            all.splice(top + 1..top + 1, fresh);
        }
        if let Some(props) = t.get_mut("rowProperties").and_then(Value::as_array_mut) {
            let mut copy = props.get(top).cloned().unwrap_or_else(|| json!({}));
            if let Some(h) = copy.get("heightTwips").and_then(Value::as_i64) {
                copy["heightTwips"] = json!(h / rows as i64);
                props[top] = copy.clone();
            }
            for _ in 1..rows {
                props.insert((top + 1).min(props.len()), copy.clone());
            }
        }
    }
    if cols > 1 {
        let last = if covered == 1 { top + rows - 1 } else { bottom };
        split_columns(host, at.block, (top, last), start, span_of(&cell), cols)?;
    }
    prune_grid(host, at.block)?;
    Ok(host.cell_index(CellPath {
        block: at.block,
        row: top,
        col: c,
        para: 0,
    }))
}

/// Cut the cells of rows `rows` that start at grid column `start` and cover `span` columns into `cols` cells of one width.
/// Where the grid has no line at a cut it gets one, and every other cell over it covers one more column.
fn split_columns(
    host: &mut DocxHost,
    block: usize,
    rows: (usize, usize),
    start: usize,
    span: usize,
    cols: usize,
) -> Result<(), EditError> {
    let table = host.table_mut(block).map_err(other)?.clone();
    let grid = widths(&table);
    // Grid lines as distances from the left edge.
    let mut lines = vec![0i64];
    for w in &grid {
        lines.push(lines[lines.len() - 1] + w);
    }
    let (left, right) = (lines[start], lines[(start + span).min(grid.len())]);
    let near = |a: i64, b: i64| (a - b).abs() <= 15;
    let cuts: Vec<i64> = (1..cols as i64)
        .map(|k| left + (right - left) * k / cols as i64)
        .collect();
    if (right - left) / (cols as i64) < 60 {
        return Err(refuse(
            "table_split_columns",
            "This cell is too narrow to split into that many columns",
        ));
    }
    let mut all = lines.clone();
    for cut in &cuts {
        if !lines.iter().any(|l| near(*l, *cut)) {
            all.push(*cut);
        }
    }
    all.sort_unstable();
    let index = |x: i64| all.iter().position(|l| near(*l, x)).unwrap_or(0);
    let mut new_rows = Vec::new();
    for (r, row) in rows_of(&table).iter().enumerate() {
        let mut out = Vec::new();
        for (i, (cell, s)) in cells_of(row).iter().zip(starts(row)).enumerate() {
            let (x0, x1) = (lines[s], lines[(s + span_of(cell)).min(grid.len())]);
            if (rows.0..=rows.1).contains(&r) && s == start {
                let mut edge = x0;
                for (n, next) in cuts.iter().copied().chain([x1]).enumerate() {
                    let covers = index(next) - index(edge);
                    let mut part = if n == 0 {
                        cell.clone()
                    } else {
                        let mut new =
                            blank_cell(host, &table, cell, covers, &format!("x{r}c{i}-{n}"));
                        if !merge_kind(cell).is_empty() {
                            new["verticalMerge"] = json!(merge_kind(cell));
                        }
                        new
                    };
                    set_span(&mut part, covers);
                    part["widthTwips"] = json!(all[index(next)] - all[index(edge)]);
                    out.push(part);
                    edge = next;
                }
            } else {
                let mut cell = cell.clone();
                set_span(&mut cell, index(x1) - index(x0));
                out.push(cell);
            }
        }
        new_rows.push(Value::Array(out));
    }
    let grid: Vec<i64> = all.windows(2).map(|w| w[1] - w[0]).collect();
    let t = table_mut(host, block)?;
    t.insert("rows".into(), Value::Array(new_rows));
    t.insert("grid".into(), json!(grid));
    Ok(())
}

/// Take out the grid lines that no cell edge uses any more, so that a merge or a split leaves plain cells where it can.
fn prune_grid(host: &mut DocxHost, block: usize) -> Result<(), EditError> {
    let table = host.table_mut(block).map_err(other)?;
    let grid = widths(table);
    let mut used = vec![false; grid.len() + 1];
    for row in rows_of(table) {
        for (cell, start) in cells_of(row).iter().zip(starts(row)) {
            used[start.min(grid.len())] = true;
            used[(start + span_of(cell)).min(grid.len())] = true;
        }
    }
    if used.iter().all(|u| *u) {
        return Ok(());
    }
    // The number of the column that starts at each line, once the unused lines are gone.
    let index: Vec<usize> = used
        .iter()
        .scan(0, |n, u| {
            let at = *n;
            *n += usize::from(*u);
            Some(at)
        })
        .collect();
    let mut kept: Vec<i64> = Vec::new();
    for (g, w) in grid.iter().enumerate() {
        match kept.last_mut().filter(|_| !used[g]) {
            Some(last) => *last += w,
            None => kept.push(*w),
        }
    }
    let t = table_mut(host, block)?;
    for row in t
        .get_mut("rows")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let at = starts(row);
        for (cell, start) in row.as_array_mut().into_iter().flatten().zip(at) {
            let end = (start + span_of(cell)).min(grid.len());
            set_span(cell, index[end] - index[start.min(end)]);
        }
    }
    t.insert("grid".into(), json!(kept));
    Ok(())
}

pub(super) fn set_span(cell: &mut Value, span: usize) {
    if span > 1 {
        cell["gridSpan"] = json!(span);
    } else if let Some(o) = cell.as_object_mut() {
        o.remove("gridSpan");
    }
}

/// Text that leaves its table is written anew: refuse what a new paragraph cannot hold.
fn refuse_atoms(cells: &[Value], what: &str) -> Result<(), EditError> {
    let has = cells
        .iter()
        .flat_map(|row| cells_of(row))
        .flat_map(paragraphs)
        .filter_map(|p| p.get("runs")?.as_array())
        .flatten()
        .any(|r| is_atom_run(r) && r.get("image").and_then(|i| i.get("inserted")).is_none());
    if has {
        return Err(refuse(
            "table_content_locked",
            format!("The table holds pictures, notes or fields that {what} would lose"),
        ));
    }
    Ok(())
}

fn split_table(host: &mut DocxHost, at: Cells, table: &Value) -> Result<Option<usize>, EditError> {
    check_table(host, at.block)?;
    let r = at.r0;
    if r == 0 {
        // Word puts a line above a table when it is split at the first row.
        let p = json!({ "type": "paragraph", "id": free_id(host, table, "before"), "runs": [{ "text": "" }] });
        host.blocks.insert(at.block, p);
        shift_touched(host, at.block, 1);
        return Ok(Some(at.block));
    }
    if cells_of(&rows_of(table)[r])
        .iter()
        .any(|c| merge_kind(c) == "continue")
    {
        return Err(refuse(
            "table_merge_ambiguous",
            "A merged cell crosses this row; split the table at another row",
        ));
    }
    let moved = rows_of(table)[r..].to_vec();
    refuse_atoms(&moved, "splitting it")?;
    let mut below = table.clone();
    below["id"] = json!(free_id(host, table, "split"));
    below["rows"] = json!(moved);
    let props = |range: std::ops::Range<usize>| {
        table
            .get("rowProperties")
            .and_then(Value::as_array)
            .map(|p| json!(p[range.start.min(p.len())..range.end.min(p.len())]))
    };
    let len = rows_of(table).len();
    if let Some(p) = props(r..len) {
        below["rowProperties"] = p;
    }
    let t = table_mut(host, at.block)?;
    if let Some(p) = props(0..r) {
        t.insert("rowProperties".into(), p);
    }
    if let Some(rows) = t.get_mut("rows").and_then(Value::as_array_mut) {
        rows.truncate(r);
    }
    let gap =
        json!({ "type": "paragraph", "id": free_id(host, table, "gap"), "runs": [{ "text": "" }] });
    host.blocks.splice(at.block + 1..at.block + 1, [gap, below]);
    shift_touched(host, at.block + 1, 2);
    Ok(Some(at.block + 1))
}

fn free_id(host: &DocxHost, table: &Value, seed: &str) -> String {
    let base = table.get("id").and_then(Value::as_str).unwrap_or("tbl");
    let taken = |id: &str| {
        host.blocks
            .iter()
            .any(|b| b.get("id").and_then(Value::as_str) == Some(id))
    };
    let mut n = 1;
    loop {
        let id = format!("{base}-{seed}{n}");
        if !taken(&id) {
            return id;
        }
        n += 1;
    }
}

/// `count` blocks went in at `at`.
pub(super) fn shift_touched(host: &mut DocxHost, at: usize, count: usize) {
    let mut touched: std::collections::BTreeSet<usize> = host
        .touched
        .iter()
        .map(|i| if *i >= at { i + count } else { *i })
        .collect();
    touched.extend(at..at + count);
    host.touched = touched;
}

/// One paragraph a row, its cells between tabs (Word's default separator); a cell's further paragraphs follow on their own.
fn to_text(host: &mut DocxHost, at: Cells, table: &Value) -> Result<Option<usize>, EditError> {
    refuse_atoms(rows_of(table), "turning it into text")?;
    let mut out: Vec<Value> = Vec::new();
    for (r, row) in rows_of(table).iter().enumerate() {
        let mut line: Option<Value> = None;
        for cell in cells_of(row) {
            if merge_kind(cell) == "continue" {
                continue;
            }
            for (n, p) in paragraphs(cell).iter().enumerate() {
                match line.as_mut().filter(|_| n == 0) {
                    Some(line) => {
                        if let Some(runs) = line.get_mut("runs").and_then(Value::as_array_mut) {
                            runs.push(json!({ "text": "\t" }));
                            runs.extend(
                                p.get("runs")
                                    .and_then(Value::as_array)
                                    .into_iter()
                                    .flatten()
                                    .cloned(),
                            );
                        }
                    }
                    None => {
                        out.extend(line.take());
                        line = Some(p.clone());
                    }
                }
            }
        }
        let mut line =
            line.unwrap_or_else(|| json!({ "type": "paragraph", "runs": [{ "text": "" }] }));
        line["id"] = json!(format!("{}t{r}", free_id(host, table, "text")));
        out.push(line);
    }
    for (i, p) in out.iter_mut().enumerate() {
        p["type"] = json!("paragraph");
        p["id"] = json!(format!("{}l{i}", p["id"].as_str().unwrap_or("p")));
    }
    let count = out.len();
    host.blocks.splice(at.block..=at.block, out);
    if count > 1 {
        shift_touched(host, at.block + 1, count - 1);
    }
    host.mark_touched(at.block);
    Ok(Some(at.block))
}

/// Sort the rows by the picked column: numbers by value, anything else as text. A header row stays on top.
fn sort(host: &mut DocxHost, at: Cells, table: &Value, descending: bool) -> Result<(), EditError> {
    check_table(host, at.block)?;
    let rows = rows_of(table);
    if rows
        .iter()
        .flat_map(|r| cells_of(r))
        .any(|c| !merge_kind(c).is_empty() || span_of(c) > 1)
    {
        return Err(refuse(
            "table_merge_ambiguous",
            "A table with merged cells cannot be sorted",
        ));
    }
    let props: Vec<Value> = (0..rows.len())
        .map(|r| {
            let p = table.get("rowProperties").and_then(|p| p.get(r));
            p.cloned().unwrap_or_else(|| json!({}))
        })
        .collect();
    let key = |r: usize| -> String {
        cells_of(&rows[r])
            .get(at.g0)
            .map(|c| {
                paragraphs(c)
                    .iter()
                    .map(text_of)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default()
            .trim()
            .to_lowercase()
    };
    let number = |t: &str| -> Option<f64> {
        let bare: String = t
            .chars()
            .filter(|c| !matches!(c, '$' | '€' | '£' | '%' | ',' | ' '))
            .collect();
        match bare.strip_prefix('(').and_then(|b| b.strip_suffix(')')) {
            Some(b) => b.parse::<f64>().ok().map(|n| -n),
            None => bare.parse().ok(),
        }
    };
    let look = table.get("look").and_then(|l| l.get("firstRow"));
    let flagged = props
        .iter()
        .take_while(|p| p.get("header").is_some())
        .count();
    // A first row of words over a column of numbers is a header, marked as one or not.
    let words_over_numbers = rows.len() > 2
        && number(&key(0)).is_none()
        && (1..rows.len()).all(|r| key(r).is_empty() || number(&key(r)).is_some());
    let header = if flagged > 0 {
        flagged
    } else {
        usize::from(look.and_then(Value::as_bool) == Some(true) || words_over_numbers)
    };
    let mut order: Vec<usize> = (header.min(rows.len())..rows.len()).collect();
    let numeric = order
        .iter()
        .all(|r| key(*r).is_empty() || number(&key(*r)).is_some());
    order.small_sort_by(|a, b| {
        let (ka, kb) = (key(*a), key(*b));
        // Empty cells go last either way.
        let blank = ka.is_empty().cmp(&kb.is_empty());
        let by = if numeric {
            number(&ka)
                .partial_cmp(&number(&kb))
                .unwrap_or(std::cmp::Ordering::Equal)
        } else {
            ka.cmp(&kb)
        };
        blank.then(if descending { by.reverse() } else { by })
    });
    let order: Vec<usize> = (0..header.min(rows.len())).chain(order).collect();
    let sorted: Vec<Value> = order.iter().map(|r| rows[*r].clone()).collect();
    let sorted_props: Vec<Value> = order.iter().map(|r| props[*r].clone()).collect();
    let had_props = table.get("rowProperties").is_some();
    let t = table_mut(host, at.block)?;
    t.insert("rows".into(), json!(sorted));
    if had_props {
        t.insert("rowProperties".into(), json!(sorted_props));
    }
    Ok(())
}

/// Lines on the picked cells. A shared edge is set on the cells of both its sides, so it shows whichever side wins.
fn borders(host: &mut DocxHost, at: Cells, table: &Value, which: &str, line: Option<&Value>) {
    let off = json!({ "style": "nil" });
    let set = |host: &mut DocxHost, r: usize, c: usize, side: &str, line: Option<&Value>| {
        let Some(cell) = cell_mut(host, at.block, r, c) else {
            return;
        };
        if !cell.get("borders").is_some_and(Value::is_object) {
            cell["borders"] = json!({});
        }
        cell["borders"][side] = line.unwrap_or(&off).clone();
    };
    let rows = rows_of(table).len();
    let cols = widths(table).len();
    for (r, c) in at.list(table) {
        let row = &rows_of(table)[r];
        let start = starts(row)[c];
        let end = start + span_of(&cells_of(row)[c]);
        for (side, outer) in [
            ("top", r == at.r0),
            ("bottom", r == at.r1),
            ("left", start <= at.g0),
            ("right", end >= at.g1),
        ] {
            let horizontal = matches!(side, "top" | "bottom");
            let on = match which {
                "none" | "all" => true,
                "outside" => outer,
                "inside" => !outer,
                "insideH" => !outer && horizontal,
                "insideV" => !outer && !horizontal,
                side_only => side_only == side && outer,
            };
            if !on {
                continue;
            }
            set(host, r, c, side, line);
            // The neighbour's side of the same edge.
            if !outer {
                continue;
            }
            let (next, back) = match side {
                "top" if r > 0 => ((r - 1, start, end), "bottom"),
                "bottom" if r + 1 < rows => ((r + 1, start, end), "top"),
                "left" if start > 0 => ((r, start - 1, start), "right"),
                "right" if end < cols => ((r, end, end + 1), "left"),
                _ => continue,
            };
            let beside = Cells {
                block: at.block,
                r0: next.0,
                r1: next.0,
                g0: next.1,
                g1: next.2,
            };
            for (nr, nc) in beside.list(table) {
                set(host, nr, nc, back, line);
            }
        }
    }
}

/// What the two tabs show for the cell at paragraph `p`.
pub fn state(host: &DocxHost, p: usize) -> Option<Value> {
    let path = host.cell_path(p)?;
    let table = host.blocks.get(path.block)?;
    let row = rows_of(table).get(path.row)?;
    let cell = cells_of(row).get(path.col)?;
    let start = starts(row)[path.col];
    let grid = widths(table);
    let props = table.get("rowProperties").and_then(|r| r.get(path.row));
    let look = |k: &str| {
        table
            .get("look")
            .and_then(|l| l.get(k))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    let has_look = table.get("look").is_some();
    let (top, bottom) = vertical_extent(table, path.row, start);
    let inch = |t: i64| ((t as f64 / 1440.0) * 100.0).round() / 100.0;
    let align = super::home::paragraph_value(host, p, "align", false)
        .and_then(|a| Some(a.as_str()?.to_owned()))
        .unwrap_or_else(|| "left".into());
    // Without its own the table has Word's: 0.08 inch left and right.
    let margins: Vec<f64> = ["top", "right", "bottom", "left"]
        .iter()
        .map(|side| {
            let set = table
                .get("cellMargins")
                .and_then(|m| m.get(*side)?.as_i64());
            let normal = if matches!(*side, "left" | "right") {
                108
            } else {
                0
            };
            inch(set.unwrap_or(normal))
        })
        .collect();
    Some(json!({
        "height": props.and_then(|p| p.get("heightTwips")?.as_i64()).map(inch),
        "width": inch(grid[start..(start + span_of(cell)).min(grid.len())].iter().sum()),
        "valign": cell.get("verticalAlign").and_then(Value::as_str).unwrap_or("top"),
        "header": props.and_then(|p| p.get("header")).is_some(),
        "position": table.get("alignment").or(table.get("justification")).and_then(Value::as_str).unwrap_or("left"),
        "style": table.get("style").and_then(Value::as_str).unwrap_or(""),
        "headerRow": look("firstRow"),
        "totalRow": look("lastRow"),
        "bandedRows": has_look && !look("noHBand"),
        "firstColumn": look("firstColumn"),
        "lastColumn": look("lastColumn"),
        "bandedColumns": has_look && !look("noVBand"),
        "merged": bottom > top || span_of(cell) > 1,
        "covers": bottom - top + 1,
        "span": span_of(cell),
        "align": align,
        "cellMargins": margins,
    }))
}

#[cfg(test)]
mod tests {
    use super::super::table_ops::tests::{
        cell, cell_text, docx, plain, save_and_check, table_block,
    };
    use super::*;

    fn at(host: &DocxHost, r: usize, c: usize) -> usize {
        host.cell_index(CellPath {
            block: table_block(host),
            row: r,
            col: c,
            para: 0,
        })
        .expect("cell")
    }

    fn cells(host: &DocxHost, a: (usize, usize), b: (usize, usize)) -> Cells {
        Cells::between(host, (at(host, a.0, a.1), 0), (at(host, b.0, b.1), 0)).expect("cells")
    }

    fn run(host: &mut DocxHost, id: &str, a: (usize, usize), b: (usize, usize)) -> Option<usize> {
        let (name, arg) = id.split_once('=').map_or((id, None), |(n, a)| (n, Some(a)));
        let cells = cells(host, a, b);
        Command::parse(name, arg, 9360)
            .expect("known")
            .expect("valid")
            .apply(host, cells)
            .unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    fn open(bytes: &[u8]) -> DocxHost {
        DocxHost::open(bytes).expect("open")
    }

    #[test]
    fn catches_merge_losing_text_or_saving_a_table_word_repairs() {
        // Catches: Merge Cells keeping only the first cell's text, rows that no longer add up to the grid, or a split that does not give the cells back.
        let bytes = plain();
        let mut host = open(&bytes);
        let b = table_block(&host);
        run(&mut host, "tablelayout.merge", (0, 0), (1, 1));
        let (again, _) = save_and_check(&host, &bytes);
        let text: Vec<String> = paragraphs(&again.blocks[b]["rows"][0][0])
            .iter()
            .map(text_of)
            .collect();
        assert_eq!(text, ["A", "B", "C", "D"]);
        assert_eq!(again.blocks[b]["rows"][1][0]["verticalMerge"], "continue");
        assert_eq!(again.blocks[b]["grid"], json!([8000]));
        // Split it back into two rows and two columns.
        run(&mut host, "tablelayout.split=2x2", (0, 0), (0, 0));
        let (again, xml) = save_and_check(&host, &bytes);
        assert!(
            !xml.contains("vMerge") && !xml.contains("gridSpan"),
            "{xml}"
        );
        assert_eq!(again.blocks[b]["rows"][1].as_array().unwrap().len(), 2);
    }

    #[test]
    fn catches_a_split_cell_moving_the_cells_of_other_rows() {
        // Catches: cutting one cell in three shifting the grid, so that the cells under it change width or the rows no longer line up.
        let bytes = plain();
        let mut host = open(&bytes);
        let b = table_block(&host);
        run(&mut host, "tablelayout.split=3x2", (0, 1), (0, 1));
        let (again, _) = save_and_check(&host, &bytes);
        let t = &again.blocks[b];
        assert_eq!(t["rows"].as_array().unwrap().len(), 3);
        assert_eq!(t["rows"][0].as_array().unwrap().len(), 4);
        assert_eq!(t["rows"][0][0]["verticalMerge"], "restart");
        assert_eq!(t["rows"][1][0]["verticalMerge"], "continue");
        assert_eq!(t["rows"][2][1]["gridSpan"], 3);
        assert_eq!(widths(t).iter().sum::<i64>(), 8000);
        assert_eq!(cell_text(&again, 2, 1), "D");
    }

    #[test]
    fn catches_table_layout_and_design_choices_not_reaching_the_file() {
        // Catches: a Table Layout or Table Design button that changes the screen only: size, alignment, header row, margins, position, style options, shading or borders missing from the saved file.
        let bytes = plain();
        for (id, a, z, want) in [
            (
                "tablelayout.align=middle-right",
                (0, 0),
                (0, 1),
                r#"<w:vAlign w:val="center"/>"#,
            ),
            (
                "tablelayout.align=middle-right",
                (0, 0),
                (0, 1),
                r#"<w:jc w:val="right"/>"#,
            ),
            ("tablelayout.height=0.5", (0, 0), (0, 0), r#"w:val="720""#),
            (
                "tablelayout.width=1",
                (0, 0),
                (0, 0),
                r#"<w:gridCol w:w="1440"/>"#,
            ),
            (
                "tablelayout.distribute-columns",
                (0, 0),
                (0, 0),
                r#"<w:gridCol w:w="4000"/><w:gridCol w:w="4000"/>"#,
            ),
            ("tablelayout.distribute-rows", (0, 0), (0, 0), "w:trHeight"),
            (
                "tablelayout.autofit=window",
                (0, 0),
                (0, 0),
                r#"<w:gridCol w:w="3510"/><w:gridCol w:w="5850"/>"#,
            ),
            (
                "tablelayout.autofit=contents",
                (0, 0),
                (0, 0),
                r#"<w:gridCol w:w="480"/>"#,
            ),
            ("tablelayout.repeat-header", (0, 0), (0, 0), "w:tblHeader"),
            (
                "tablelayout.cell-margins=0.1,0.2,0.1,0.2",
                (0, 0),
                (0, 0),
                "w:tblCellMar",
            ),
            (
                "tablelayout.position=center",
                (0, 0),
                (0, 0),
                r#"<w:jc w:val="center"/>"#,
            ),
            ("tabledesign.total-row", (0, 0), (0, 0), r#"w:lastRow="1""#),
            (
                "tabledesign.borders=all:double:1.5:#FF0000",
                (0, 0),
                (1, 1),
                r#"w:val="double" w:sz="12""#,
            ),
            ("tabledesign.borders=none", (0, 0), (1, 1), r#"w:val="nil""#),
        ] {
            let mut host = open(&bytes);
            run(&mut host, id, a, z);
            let (again, xml) = save_and_check(&host, &bytes);
            assert!(xml.contains(want), "{id}: no {want} in {xml}");
            assert_eq!(cell_text(&again, 1, 1), "D", "{id}");
        }
        let mut host = open(&bytes);
        let one = cells(&host, (1, 0), (1, 0));
        Command::Shading(Some("#00FF00".into()))
            .apply(&mut host, one)
            .expect("shading");
        let (again, xml) = save_and_check(&host, &bytes);
        assert!(xml.contains(r#"w:fill="00FF00""#), "{xml}");
        let b = table_block(&again);
        assert_eq!(again.blocks[b]["rows"][1][0]["shadingFill"], "#00FF00");
    }

    #[test]
    fn catches_rows_or_columns_of_a_selection_changed_one_at_a_time() {
        // Catches: with two rows or columns selected, Insert adding one and Delete removing only the last, or deleting every row leaving an empty table.
        let bytes = plain();
        let mut host = open(&bytes);
        let b = table_block(&host);
        run(&mut host, "tablelayout.row-below", (0, 0), (1, 0));
        assert_eq!(rows_of(&host.blocks[b]).len(), 4);
        run(&mut host, "tablelayout.delete-row", (2, 0), (3, 1));
        run(&mut host, "tablelayout.col-left", (0, 0), (1, 1));
        assert_eq!(cells_of(&rows_of(&host.blocks[b])[0]).len(), 4);
        assert_eq!(cell_text(&host, 0, 2), "A");
        run(&mut host, "tablelayout.delete-column", (0, 0), (0, 1));
        let (again, _) = save_and_check(&host, &bytes);
        assert_eq!(cell_text(&again, 1, 1), "D");
        run(&mut host, "tablelayout.delete-row", (0, 0), (1, 0));
        assert!(host.blocks.iter().all(|b| b["type"] != "table"));
    }

    #[test]
    fn catches_outside_borders_drawn_inside_the_selection() {
        // Catches: Outside Borders on two cells drawing the line between them, or leaving the neighbour's side of a shared edge off.
        let bytes = plain();
        let mut host = open(&bytes);
        run(&mut host, "tabledesign.borders=outside", (0, 0), (0, 1));
        let (again, _) = save_and_check(&host, &bytes);
        let rows = &again.blocks[table_block(&again)]["rows"];
        assert_eq!(rows[0][0]["borders"]["left"]["style"], "single");
        assert!(rows[0][0]["borders"].get("right").is_none());
        assert_eq!(rows[1][0]["borders"]["top"]["style"], "single");
        assert!(rows[1][0]["borders"].get("bottom").is_none());
    }

    #[test]
    fn catches_sort_ordering_numbers_as_text_or_moving_the_header() {
        // Catches: 10 sorted before 9, or the header row sorted into the data.
        let row =
            |a: &str, b: &str| format!("<w:tr>{}{}</w:tr>", cell(a, 3000, ""), cell(b, 5000, ""));
        let bytes = docx(&format!(
            r#"<w:tbl><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="5000"/></w:tblGrid>{}{}{}{}</w:tbl>"#,
            row("Name", "Sales"),
            row("x", "$1,000"),
            row("y", "9"),
            row("z", "10")
        ));
        let mut host = open(&bytes);
        run(&mut host, "tablelayout.sort=asc", (1, 1), (1, 1));
        let (again, _) = save_and_check(&host, &bytes);
        let order: Vec<String> = (0..4).map(|r| cell_text(&again, r, 0)).collect();
        assert_eq!(order, ["Name", "y", "z", "x"]);
    }

    #[test]
    fn catches_split_table_or_convert_to_text_losing_rows() {
        // Catches: Split Table dropping the rows below, or Convert to Text losing a cell or leaving the table in the file.
        let bytes = plain();
        let mut host = open(&bytes);
        let gap = run(&mut host, "tablelayout.split-table", (1, 0), (1, 0)).expect("caret");
        assert_eq!(host.blocks[gap]["type"], "paragraph");
        let (again, xml) = save_and_check(&host, &bytes);
        assert_eq!(xml.matches("<w:tbl>").count(), 2, "{xml}");
        assert_eq!(cell_text(&again, 0, 0), "A");
        assert_eq!(
            text_of(&again.blocks[gap + 1]["rows"][0][1]["paragraphs"][0]),
            "D"
        );

        let mut host = open(&bytes);
        run(&mut host, "tablelayout.to-text", (0, 0), (0, 0));
        let saved = crate::write::save_docx(&host, &bytes).expect("save");
        let again = open(&saved);
        let text: Vec<String> = again.blocks.iter().map(text_of).collect();
        assert_eq!(text, ["before", "A\tB", "C\tD", "after"]);
    }
}
