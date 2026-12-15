// SPDX-License-Identifier: MIT
//! Fixes the error-checking smart tag offers. `convertToNumber` turns the cells that hold a number as text into
//! numbers, all of them in one undo step. Ignore Error is not a command: it changes the sheet's `<ignoredErrors>`
//! and, as in Excel, is not an undo step ([`ignore_errors`]).

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use crate::address::format_address;
use crate::error_check::{ignore_cells, text_as_number, Rule};
use crate::model::CellAddress;
use crate::styles::style_at;

use super::cells::{
    base_style_id, clear_contents, ensure_cell, get_cell, host_mut, refuse_in_pivot, sheet_err,
};
use super::host::XlsxHost;
use super::style_patch::intern_style;

/// A cell the command acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct At {
    pub sheet: u32,
    pub row: u32,
    pub col: u32,
}

/// `{ "cells": [{ "sheet", "row", "col" }, ...] }`; every field is required.
pub fn cells_from_args(args: &Value) -> Result<Vec<At>, EditError> {
    let bad = |m: String| EditError::Other { message: m };
    let list = args
        .get("cells")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("convertToNumber needs a `cells` array".into()))?;
    list.iter()
        .enumerate()
        .map(|(i, c)| {
            let n = |k: &str| {
                c.get(k)
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| bad(format!("convertToNumber cells[{i}] needs a numeric `{k}`")))
            };
            Ok(At {
                sheet: n("sheet")?,
                row: n("row")?,
                col: n("col")?,
            })
        })
        .collect()
}

/// Convert every cell, or none: a cell that does not hold a number as text refuses the whole command before any
/// is written. The number format stays, except that Text becomes General (or the format the text implies, such as a
/// percentage), as in Excel.
pub fn convert_to_number(host: &mut XlsxHost, cells: &[At]) -> Result<(), EditError> {
    if cells.is_empty() {
        return Err(EditError::refused(
            "convert_nothing",
            "There are no cells to convert to numbers.",
        ));
    }
    let mut plan = Vec::with_capacity(cells.len());
    for at in cells {
        refuse_in_pivot(host, at.sheet, at.row, at.col)?;
        let sheet = host.sheet(at.sheet).map_err(sheet_err)?;
        let cell = get_cell(sheet, at.row, at.col).filter(|c| c.formula.is_none());
        let Some((number, implied)) = cell.and_then(|c| text_as_number(&c.value)) else {
            return Err(EditError::refused(
                "convert_not_number_text",
                format!(
                    "{} does not hold a number stored as text.",
                    format_address(&CellAddress {
                        row: at.row,
                        col: at.col
                    })
                ),
            ));
        };
        let style_id = cell
            .and_then(|c| c.style_id)
            .or_else(|| base_style_id(sheet, at.row, at.col));
        let current = style_at(&host.workbook.styles, style_id);
        let format = match (current.num_fmt.as_str(), implied) {
            ("@", implied) => Some(implied.unwrap_or_else(|| "General".to_owned())),
            ("General", Some(implied)) => Some(implied),
            _ => None,
        };
        plan.push((
            *at,
            number,
            style_id,
            format,
            current.quote_prefix == Some(true),
        ));
    }
    for (at, number, style_id, format, quoted) in plan {
        host.mark_touched(at.sheet, at.row, at.col);
        if format.is_some() || quoted {
            let mut style = style_at(&host.workbook.styles, style_id).clone();
            if let Some(format) = format {
                style.num_fmt = format;
            }
            style.quote_prefix = None;
            let next = intern_style(&mut host.workbook.styles, &mut host.style_cache, style);
            let sheet = host.sheet_mut(at.sheet).map_err(sheet_err)?;
            let cell = ensure_cell(sheet, at.row, at.col);
            cell.style_id = (next != 0).then_some(next);
            host.styles_dirty = true;
        }
        let sheet = host.sheet_mut(at.sheet).map_err(sheet_err)?;
        let cell = ensure_cell(sheet, at.row, at.col);
        clear_contents(cell);
        cell.value = crate::model::DumpCellValue::Number(number);
        host.note_value_edit(at.sheet, at.row, at.col);
    }
    Ok(())
}

/// Leave `rule` off for `cells` of one sheet (Ignore Error). The sheet is rewritten at save with the new
/// `<ignoredErrors>`; the history holds nothing for it.
pub fn ignore_errors(
    host: &mut XlsxHost,
    sheet: u32,
    rule: Rule,
    cells: &[(u32, u32)],
) -> Result<(), EditError> {
    let ws = host.sheet_mut(sheet).map_err(sheet_err)?;
    ignore_cells(&mut ws.ignored_errors, rule, cells);
    let id = ws.sheet_id;
    host.ignored_authored.insert(id);
    Ok(())
}

pub fn register_error_fix_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("convertToNumber", "convertToNumber").with_runner(|host, args| {
            let h = host_mut(host)?;
            let cells = cells_from_args(args)?;
            convert_to_number(h, &cells)?;
            Ok(ChangeSet::new(ChangeKind::Cells, "convertToNumber"))
        }),
    );
}
