// SPDX-License-Identifier: MIT
//! Borders over whole rows and whole columns, with Excel's edge semantics. The line style carries
//! the edges the line shares with the selection (the left and right edges of a column range, the
//! top and bottom edges of a row range); an edge across the line lives on the cells at its end
//! (a column range's top border on row 1, its bottom border on the last row; a row range's left
//! border on column A, its right border on the last column), and every cell already stored in the
//! selection takes the preset for its own position.

use std::collections::HashMap;

use nitro_xml_opc::edit::EditError;

use crate::model::{CellRange, Color};
use crate::styles::style_at;

use super::borders::with_preset;
use super::cells::finish_lines;
use super::format_lines::{is_whole_columns, is_whole_rows, patch_lines, Boundary, Sides};
use super::host::XlsxHost;
use super::style_patch::intern_style;

/// Draws `preset` over whole rows or whole columns `range` (normalized). The whole sheet takes
/// only the presets that draw no outer edge: there is no row or cell at the end of the sheet to
/// carry one.
pub(super) fn apply_border_lines(
    host: &mut XlsxHost,
    sheet_index: u32,
    range: &CellRange,
    preset: &str,
    color: &Color,
) -> Result<(), EditError> {
    let cols = is_whole_columns(range);
    let rows = is_whole_rows(range);
    if cols && rows && !matches!(preset, "all" | "none") {
        return Err(EditError::refused(
            "borders_whole_sheet",
            format!(
                "Borders: only All Borders and No Border can cover the whole sheet, not {preset}. Select rows or columns, or a block."
            ),
        ));
    }
    let outside = matches!(preset, "outside" | "thick-outside");
    let boundary = Boundary {
        top: cols && !rows && (outside || preset == "top"),
        bottom: cols && !rows && (outside || matches!(preset, "bottom" | "bottom-double")),
        left: rows && !cols && (outside || preset == "left"),
        right: rows && !cols && (outside || preset == "right"),
    };
    let mut memo: HashMap<(u32, Sides), u32> = HashMap::new();
    let sheet = host
        .sheets
        .get_mut(sheet_index as usize)
        .ok_or_else(|| EditError::Other {
            message: format!("No sheet at index {sheet_index}"),
        })?;
    let (styles, cache) = (&mut host.workbook.styles, &mut host.style_cache);
    let touched = patch_lines(sheet, range, boundary, &mut |id, sides| {
        let old = id.unwrap_or(0);
        *memo.entry((old, sides)).or_insert_with(|| {
            let base = style_at(styles, id).clone();
            match with_preset(&base.border, preset, sides, color) {
                Some(border) => {
                    let mut style = base;
                    style.border = border;
                    intern_style(styles, cache, style)
                }
                None => old,
            }
        })
    })?;
    finish_lines(host, sheet_index, touched);
    Ok(())
}
