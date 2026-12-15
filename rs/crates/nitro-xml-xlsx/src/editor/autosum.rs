// SPDX-License-Identifier: MIT
//! AutoSum (Home > Editing, Alt+=): write `=SUM(range)` (or AVERAGE / COUNT / MAX / MIN) with the
//! range Excel would guess, as one `setCellBlock` step.

use serde_json::json;

use super::commands::{MappedCommand, SelectionTarget};
use crate::address::{format_address, parse_range};
use crate::edit::host::XlsxHost;
use crate::model::{CellAddress, CellRange, DumpCellValue};

fn function_for(id: &str) -> Option<&'static str> {
    Some(match id {
        "home.autosum" => "SUM",
        "home.autosum-average" => "AVERAGE",
        "home.autosum-count" => "COUNT",
        "home.autosum-max" => "MAX",
        "home.autosum-min" => "MIN",
        _ => return None,
    })
}

/// A number (typed or a formula's cached result) that AutoSum would include. Text, blanks,
/// booleans and errors end the run, as in Excel; so does an earlier AutoSum total.
fn is_data(host: &XlsxHost, sheet: u32, row: u32, col: u32) -> bool {
    let Ok(ws) = host.sheet(sheet) else {
        return false;
    };
    let Some(cell) = ws.cells.iter().find(|c| c.row == row && c.col == col) else {
        return false;
    };
    if let Some(f) = &cell.formula {
        let f = f.trim_start_matches('=').to_ascii_uppercase();
        if ["SUM(", "AVERAGE(", "COUNT(", "MAX(", "MIN(", "SUBTOTAL("]
            .iter()
            .any(|p| f.starts_with(p))
        {
            return false;
        }
    }
    matches!(
        cell.value,
        DumpCellValue::Number(_) | DumpCellValue::NumberRaw(_)
    )
}

/// The run of numbers ending next to `(row, col)`: above it, else to its left.
fn guess_range(host: &XlsxHost, sheet: u32, row: u32, col: u32) -> Option<CellRange> {
    let at = |row, col| CellAddress { row, col };
    if row > 0 && is_data(host, sheet, row - 1, col) {
        let mut top = row - 1;
        while top > 0 && is_data(host, sheet, top - 1, col) {
            top -= 1;
        }
        return Some(CellRange {
            start: at(top, col),
            end: at(row - 1, col),
        });
    }
    if col > 0 && is_data(host, sheet, row, col - 1) {
        let mut left = col - 1;
        while left > 0 && is_data(host, sheet, row, left - 1) {
            left -= 1;
        }
        return Some(CellRange {
            start: at(row, left),
            end: at(row, col - 1),
        });
    }
    None
}

fn span(r: &CellRange) -> String {
    if r.start == r.end {
        format_address(&r.start)
    } else {
        format!("{}:{}", format_address(&r.start), format_address(&r.end))
    }
}

/// What AutoSum on one cell opens for editing (Excel shows the formula; Enter commits it).
pub struct EditProposal {
    pub text: String,
    /// The guessed range: its byte span in `text` and the cells, pointed at so a click or arrow
    /// replaces it. `None` when there is nothing to add up and the call is left empty.
    pub pointed: Option<((usize, usize), CellRange)>,
    /// Caret for the empty call: between the parentheses.
    pub caret: usize,
}

/// The edit AutoSum opens on a single selected cell; `None` for another command or a selection of
/// several cells, which AutoSum writes straight away ([`autosum_op`]).
pub fn edit_proposal(id: &str, target: &SelectionTarget, host: &XlsxHost) -> Option<EditProposal> {
    let func = function_for(id)?;
    let a = CellAddress {
        row: target.row,
        col: target.col,
    };
    let sel = parse_range(&target.range).unwrap_or(CellRange { start: a, end: a });
    if sel.start != sel.end {
        return None;
    }
    let open = func.len() + 2;
    Some(
        match guess_range(host, target.sheet, target.row, target.col) {
            Some(range) => {
                let reference = span(&range);
                EditProposal {
                    text: format!("={func}({reference})"),
                    pointed: Some(((open, open + reference.len()), range)),
                    caret: open + reference.len(),
                }
            }
            None => EditProposal {
                text: format!("={func}()"),
                pointed: None,
                caret: open,
            },
        },
    )
}

pub fn autosum_op(id: &str, target: &SelectionTarget, host: &XlsxHost) -> MappedCommand {
    let Some(func) = function_for(id) else {
        return MappedCommand::Unmapped;
    };
    let a = CellAddress {
        row: target.row,
        col: target.col,
    };
    let sel = parse_range(&target.range).unwrap_or(CellRange { start: a, end: a });
    let (r0, r1, c0, c1) = (sel.start.row, sel.end.row, sel.start.col, sel.end.col);
    let (out_row, out_col, rows) = if r1 > r0 {
        // Block: one total per column in the row below.
        let cells = (c0..=c1)
            .map(|c| {
                let r = CellRange {
                    start: CellAddress { row: r0, col: c },
                    end: CellAddress { row: r1, col: c },
                };
                format!("={func}({})", span(&r))
            })
            .collect::<Vec<_>>();
        (r1 + 1, c0, vec![cells])
    } else if c1 > c0 {
        // One row selected: the total goes in the column to its right.
        let r = CellRange {
            start: CellAddress { row: r0, col: c0 },
            end: CellAddress { row: r0, col: c1 },
        };
        (r0, c1 + 1, vec![vec![format!("={func}({})", span(&r))]])
    } else {
        let Some(range) = guess_range(host, target.sheet, target.row, target.col) else {
            return MappedCommand::Unmapped;
        };
        (
            target.row,
            target.col,
            vec![vec![format!("={func}({})", span(&range))]],
        )
    };
    MappedCommand::Op {
        id: "setCellBlock",
        args: json!({ "sheet": target.sheet, "row": out_row, "col": out_col, "rows": rows }),
        structure: false,
        label: "AutoSum",
    }
}
