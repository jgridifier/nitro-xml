// SPDX-License-Identifier: MIT
//! `fillRange`: the fill handle (AutoFill) and Fill Down / Right / Up / Left, `fillSeries`: Home > Fill > Series...
//! One command each, so one undo step. The pattern rules are in `fill_pattern`, the Series dialog's in `fill_series`.

use std::collections::BTreeSet;

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError, EditScope};
use serde_json::Value;

use crate::address::{format_range, parse_range, MAX_COL, MAX_ROW};
use crate::editor::cell_input_text;
use crate::model::{CellAddress, CellRange};

use super::cells::{ensure_cell, host_mut, sheet_err, write_input};
use super::fill_pattern::{bad, refuse, req_str, req_u64, MAX_FILL_CELLS};
pub use super::fill_pattern::{copy_line, fill_line};
pub use super::fill_series::series_area;
use super::host::XlsxHost;

/// Codes of the fill refusals a host can show as an answer (the message is the sentence for a person).
pub const FILL_REFUSAL_CODES: &[&str] = &[
    "fill_bad_argument",
    "fill_too_large",
    "fill_off_sheet",
    "fill_whole_line",
    "fill_no_adjacent_data",
    "fill_nothing",
    "fill_date_range",
    "fill_series_nothing",
    "fill_series_seed",
    "fill_series_stop",
    "fill_series_overflow",
    "fill_series_needs_options",
];

/// What a fill writes: the pattern continued (or copied), and whether the source's formats come along.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FillMode {
    /// Auto Fill Options > Fill Series (the drag's default): values continue the pattern, formats are copied.
    Series,
    /// Copy Cells: values and formats repeat; formulas move with the cell.
    Copy,
    /// Fill Formatting Only: formats are copied, values left alone.
    FormatsOnly,
    /// Fill Without Formatting: values continue the pattern, formats left alone.
    WithoutFormats,
}

impl FillMode {
    fn parse(s: &str) -> Result<Self, EditError> {
        match s {
            "series" => Ok(Self::Series),
            "copy" => Ok(Self::Copy),
            "formats" => Ok(Self::FormatsOnly),
            "noformats" => Ok(Self::WithoutFormats),
            other => Err(bad(format!(
                "`mode` must be \"series\", \"copy\", \"formats\" or \"noformats\", not \"{other}\""
            ))),
        }
    }
}

/// Parsed `fillRange` args: normalized source block, direction and the number of lines to add.
struct FillArgs {
    sheet: u32,
    range: CellRange,
    dir: &'static str,
    count: u32,
    mode: FillMode,
}

fn fill_args(args: &Value) -> Result<FillArgs, EditError> {
    let sheet = u32::try_from(req_u64(args, "sheet")?).map_err(|_| bad("`sheet` is too large"))?;
    let text = req_str(args, "range")?;
    let r = parse_range(text).ok_or_else(|| bad(format!("`{text}` is not a cell range")))?;
    let range = CellRange {
        start: CellAddress {
            row: r.start.row.min(r.end.row),
            col: r.start.col.min(r.end.col),
        },
        end: CellAddress {
            row: r.start.row.max(r.end.row),
            col: r.start.col.max(r.end.col),
        },
    };
    let dir = match req_str(args, "direction")? {
        "down" => "down",
        "up" => "up",
        "right" => "right",
        "left" => "left",
        other => {
            return Err(bad(format!(
                "`direction` must be \"down\", \"up\", \"right\" or \"left\", not \"{other}\""
            )))
        }
    };
    let mode = FillMode::parse(req_str(args, "mode")?)?;
    let count = req_u64(args, "count")?;
    if count == 0 {
        return Err(bad("`count` must be at least 1"));
    }
    let vertical = matches!(dir, "down" | "up");
    let (span, cross) = if vertical {
        (
            range.end.row - range.start.row + 1,
            range.end.col - range.start.col + 1,
        )
    } else {
        (
            range.end.col - range.start.col + 1,
            range.end.row - range.start.row + 1,
        )
    };
    let room = (MAX_FILL_CELLS / cross as u64).saturating_sub(span as u64);
    if count > room {
        return Err(refuse(
            "fill_too_large",
            format!("A fill covers at most {MAX_FILL_CELLS} cells; {count} more lines do not fit"),
        ));
    }
    let off_sheet = match dir {
        "down" => range.end.row as u64 + count > MAX_ROW as u64,
        "up" => count > range.start.row as u64,
        "right" => range.end.col as u64 + count > MAX_COL as u64,
        _ => count > range.start.col as u64,
    };
    if off_sheet {
        return Err(refuse("fill_off_sheet", "The fill would run off the sheet"));
    }
    Ok(FillArgs {
        sheet,
        range,
        dir,
        count: count as u32,
        mode,
    })
}

/// The block a `fillRange` rewrites (source plus extension); the undo scope.
pub fn fill_area(args: &Value) -> Option<CellRange> {
    let FillArgs {
        mut range,
        dir,
        count,
        ..
    } = fill_args(args).ok()?;
    match dir {
        "down" => range.end.row += count,
        "up" => range.start.row -= count,
        "right" => range.end.col += count,
        _ => range.start.col -= count,
    }
    Some(range)
}

/// The undo scope of a `fillRange`: its cells, and the sheet's sparklines when the filled block has some.
pub fn fill_scopes(host: &XlsxHost, args: &Value) -> Option<Vec<EditScope>> {
    let FillArgs { sheet, range, .. } = fill_args(args).ok()?;
    super::sparkline_ops::any_in(host, sheet, &range).then(|| {
        vec![
            EditScope::Cells {
                sheet,
                ranges: fill_area(args).iter().map(format_range).collect(),
            },
            EditScope::Parts {
                sheet,
                parts: vec![super::host::SPARK_PART.to_owned()],
            },
        ]
    })
}

/// Where a double-click on the fill handle fills to: the source block and how many lines to add below it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FillExtent {
    pub range: CellRange,
    pub count: u32,
}

/// Double-click on the fill handle: down to the end of the contiguous data in the column left of the
/// selection (else right of it), starting at the selection's last row.
pub fn double_click_extent(
    h: &XlsxHost,
    sheet: u32,
    selection: &CellRange,
) -> Result<FillExtent, EditError> {
    let (r1, c0, c1) = (selection.end.row, selection.start.col, selection.end.col);
    if (selection.start.row == 0 && r1 >= MAX_ROW) || (c0 == 0 && c1 >= MAX_COL) {
        return Err(refuse(
            "fill_whole_line",
            "Select the cells to fill, not whole rows or columns",
        ));
    }
    let ws = h.sheet(sheet).map_err(sheet_err)?;
    let filled = |col: u32| -> BTreeSet<u32> {
        ws.cells
            .iter()
            .filter(|c| c.col == col)
            .filter(|c| {
                !crate::editor::input_text::formula_bar_text(&h.workbook, Some(c)).is_empty()
            })
            .map(|c| c.row)
            .collect()
    };
    let left = c0.checked_sub(1).map(filled).filter(|s| s.contains(&r1));
    let right = (c1 < MAX_COL)
        .then(|| filled(c1 + 1))
        .filter(|s| s.contains(&r1));
    let Some(rows) = left.or(right) else {
        return Err(refuse(
            "fill_no_adjacent_data",
            "There is no data next to the selection to fill down to",
        ));
    };
    let mut end = r1;
    while rows.contains(&(end + 1)) {
        end += 1;
    }
    if end == r1 {
        return Err(refuse(
            "fill_nothing",
            "The data next to the selection ends at the selection: there is nothing to fill",
        ));
    }
    crate::pivot::refuse_pivot_range(
        ws,
        &CellRange {
            start: selection.start,
            end: CellAddress {
                row: end,
                col: selection.end.col,
            },
        },
    )?;
    Ok(FillExtent {
        range: selection.clone(),
        count: end - r1,
    })
}

fn run_fill(h: &mut XlsxHost, args: &Value) -> Result<u32, EditError> {
    let FillArgs {
        sheet,
        range,
        dir,
        count,
        mode,
    } = fill_args(args)?;
    let date1904 = h.workbook.date1904;
    let (r0, r1) = (range.start.row, range.end.row);
    let (c0, c1) = (range.start.col, range.end.col);
    let area = fill_area(args).ok_or_else(|| bad("fill area"))?;
    crate::pivot::refuse_pivot_range(h.sheet(sheet).map_err(sheet_err)?, &area)?;
    let vertical = matches!(dir, "down" | "up");
    let sign: i32 = if matches!(dir, "down" | "right") {
        1
    } else {
        -1
    };
    let lines = if vertical { c0..=c1 } else { r0..=r1 };
    let sparks = mode != FillMode::FormatsOnly && super::sparkline_ops::any_in(h, sheet, &range);
    let mut spark_pairs = Vec::new();
    for line in lines {
        let cell = |along: u32| {
            if vertical {
                (along, line)
            } else {
                (line, along)
            }
        };
        let ws = h.sheet(sheet).map_err(sheet_err)?;
        let is_hidden_row =
            |row: u32| ws.row_info.get(&row).and_then(|info| info.hidden) == Some(true);
        let (lo, hi) = if vertical { (r0, r1) } else { (c0, c1) };
        let along: Vec<u32> = if sign > 0 {
            (lo..=hi)
                .filter(|&a| !vertical || !is_hidden_row(a))
                .collect()
        } else {
            (lo..=hi)
                .rev()
                .filter(|&a| !vertical || !is_hidden_row(a))
                .collect()
        };
        if along.is_empty() {
            continue;
        }
        let src: Vec<String> = along
            .iter()
            .map(|&a| {
                let (r, c) = cell(a);
                cell_input_text(&h.workbook, ws, r, c)
            })
            .collect();
        let styles: Vec<Option<u32>> = along
            .iter()
            .map(|&a| {
                let (r, c) = cell(a);
                ws.cells
                    .iter()
                    .find(|x| x.row == r && x.col == c)
                    .and_then(|x| x.style_id)
            })
            .collect();
        let edge = if sign > 0 { hi } else { lo } as i64;
        let targets: Vec<u32> = (1..=count as i64)
            .filter_map(|i| {
                let a = (edge + sign as i64 * i) as u32;
                if vertical && is_hidden_row(a) {
                    None
                } else {
                    Some(a)
                }
            })
            .collect();
        let out = match mode {
            FillMode::Copy => copy_line(&src, targets.len(), sign, vertical),
            FillMode::Series | FillMode::WithoutFormats => {
                fill_line(&src, targets.len(), sign, vertical, date1904)?
            }
            FillMode::FormatsOnly => Vec::new(),
        };
        for (i, &target) in targets.iter().enumerate() {
            let (r, c) = cell(target);
            if sparks {
                let (row, col) = cell(along[i % along.len()]);
                spark_pairs.push((CellAddress { row, col }, CellAddress { row: r, col: c }));
            }
            if mode == FillMode::FormatsOnly {
                h.mark_touched(sheet, r, c);
            } else {
                write_input(h, sheet, r, c, &out[i])?;
            }
            if mode == FillMode::WithoutFormats {
                continue;
            }
            let style = styles[i % src.len()];
            let ws = h.sheet_mut(sheet).map_err(sheet_err)?;
            // A plain source cell clears the format under it only for Fill Formatting Only.
            let clears =
                mode == FillMode::FormatsOnly && ws.cells.iter().any(|x| x.row == r && x.col == c);
            if style.is_some() || clears {
                ensure_cell(ws, r, c).style_id = style;
            }
        }
    }
    super::sparkline_ops::copy_cells(h, sheet, sheet, &spark_pairs);
    h.dirty_sheets.insert(sheet);
    Ok(sheet)
}

pub fn register_fill_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("fillSeries", "fillSeries").with_runner(|host, args| {
            let h = host_mut(host)?;
            super::fill_series::run(h, args)?;
            let sheet = req_u64(args, "sheet")? as u32;
            Ok(ChangeSet::new(ChangeKind::Cells, "fillSeries").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("fillRange", "fillRange").with_runner(|host, args| {
            let sheet = run_fill(host_mut(host)?, args)?;
            Ok(ChangeSet::new(ChangeKind::Cells, "fillRange").with_sheet(sheet))
        }),
    );
}
