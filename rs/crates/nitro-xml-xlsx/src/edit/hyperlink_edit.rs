// SPDX-License-Identifier: MIT
//! `setHyperlink` and `removeHyperlink`: the cell menu's Link / Edit Link and Remove Link (#1248). Each is one
//! undo step that covers the cell it names and the sheet's links; save regenerates the links of a sheet edited
//! here from the model (`link_authored`).

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use crate::address::format_range;
use crate::edit::sheet_refs::quote_sheet;
use crate::model::{CellRange, DumpCellValue, HyperlinkInfo};
use crate::names::{resolve_reference, split_qualifier};
use crate::numfmt::CellValue;
use crate::styles::style_at;

use super::cells::{
    cell_style_id, ensure_cell, host_mut, prune_cell, refuse_in_pivot, set_style_id, write_value,
};
use super::filter::req_u32;
use super::host::XlsxHost;
use super::style_patch::{apply_style_patch, StylePatch};

/// Longest address Excel lets a link hold.
pub const ADDRESS_MAX: usize = 2_083;
/// Longest ScreenTip Excel lets a link hold.
pub const TOOLTIP_MAX: usize = 255;

fn refuse(code: &'static str, message: impl Into<String>) -> EditError {
    EditError::refused(code, message)
}

fn opt_text<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, EditError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(refuse(
            "link_bad_argument",
            format!("`{key}` must be text."),
        )),
    }
}

/// An address as Excel stores it: `www.` gets `http://`, a bare email address gets `mailto:`.
pub fn normalized_address(raw: &str) -> String {
    let t = raw.trim();
    let lower = t.to_ascii_lowercase();
    let bare_email = t.contains('@')
        && !t.contains(':')
        && !t.contains('/')
        && !t.contains('\\')
        && !t.contains(char::is_whitespace);
    if lower.starts_with("www.") {
        format!("http://{t}")
    } else if bare_email {
        format!("mailto:{t}")
    } else {
        t.to_owned()
    }
}

fn link_at(links: &[HyperlinkInfo], row: u32, col: u32) -> Option<usize> {
    links.iter().position(|l| {
        let (a, b) = (&l.range.start, &l.range.end);
        (a.row.min(b.row)..=a.row.max(b.row)).contains(&row)
            && (a.col.min(b.col)..=a.col.max(b.col)).contains(&col)
    })
}

/// True when the cell shows the look Excel's Hyperlink style gives: underlined, in the hyperlink colour.
fn has_link_look(h: &XlsxHost, sheet: u32, row: u32, col: u32) -> Result<bool, EditError> {
    let s = h.sheet(sheet).map_err(|e| refuse("link_bad_sheet", e))?;
    let style = style_at(&h.workbook.styles, cell_style_id(s, row, col));
    let colour = style.font.color.as_ref();
    let blue = colour.is_some_and(|c| {
        c.theme == Some(10.0)
            || c.rgb
                .as_deref()
                .is_some_and(|r| r.ends_with("0563C1") || r.ends_with("0000FF"))
    });
    Ok(style.cell_style_name.as_deref() == Some("Hyperlink")
        || (style.font.underline.as_deref() == Some("single") && blue))
}

fn restyle(
    h: &mut XlsxHost,
    sheet: u32,
    row: u32,
    col: u32,
    patch: &StylePatch,
) -> Result<(), EditError> {
    let current = {
        let s = h.sheet(sheet).map_err(|e| refuse("link_bad_sheet", e))?;
        cell_style_id(s, row, col)
    };
    let next = apply_style_patch(&mut h.workbook.styles, &mut h.style_cache, current, patch);
    let s = h
        .sheet_mut(sheet)
        .map_err(|e| refuse("link_bad_sheet", e))?;
    let cell = ensure_cell(s, row, col);
    set_style_id(cell, next);
    prune_cell(s, row, col);
    h.styles_dirty = true;
    Ok(())
}

fn font_patch(font: Value) -> Result<StylePatch, EditError> {
    let Value::Object(map) = font else {
        return Err(refuse("link_bad_argument", "font patch must be an object"));
    };
    Ok(StylePatch {
        font: Some(map),
        ..StylePatch::default()
    })
}

/// A place in this workbook as the file stores it: `Sheet2!A1`, a quoted sheet, or a defined name.
fn checked_location(h: &XlsxHost, sheet: u32, raw: &str) -> Result<String, EditError> {
    let text = raw.trim().trim_start_matches('#');
    let sheets: Vec<String> = h.sheets.iter().map(|s| s.name.clone()).collect();
    let target = resolve_reference(&sheets, &h.workbook.defined_names, sheet, text)
        .map_err(|e| refuse("reference_invalid", e.message))?;
    let qualified = split_qualifier(text)
        .map_err(|e| refuse("reference_invalid", e.message))?
        .is_some();
    if qualified || crate::address::parse_range(text).is_none() {
        // A sheet-qualified reference or a defined name is stored as typed.
        return Ok(text.to_owned());
    }
    let name = &sheets[target.sheet as usize];
    Ok(format!(
        "{}!{}",
        quote_sheet(name),
        format_range(&target.range)
    ))
}

/// `setHyperlink {sheet, row, col, address? | location?, tooltip?, text?}`.
pub fn set_hyperlink(h: &mut XlsxHost, args: &Value) -> Result<(), EditError> {
    let sheet = req_u32(args, "sheet")?;
    let (row, col) = (req_u32(args, "row")?, req_u32(args, "col")?);
    refuse_in_pivot(h, sheet, row, col)?;
    let address = opt_text(args, "address")?
        .map(str::trim)
        .filter(|a| !a.is_empty());
    let location = opt_text(args, "location")?
        .map(str::trim)
        .filter(|a| !a.is_empty());
    let (target, location) = match (address, location) {
        (Some(_), Some(_)) => {
            return Err(refuse(
                "link_two_targets",
                "A link goes to an address or to a place in this document, not both.",
            ))
        }
        (Some(a), None) => {
            let a = normalized_address(a);
            if a.chars().count() > ADDRESS_MAX {
                return Err(refuse(
                    "link_address_too_long",
                    format!("The address is too long. A link address can hold at most {ADDRESS_MAX} characters."),
                ));
            }
            (Some(a), None)
        }
        (None, Some(l)) => (None, Some(checked_location(h, sheet, l)?)),
        (None, None) => {
            return Err(refuse(
                "link_address_required",
                "Type the address of the page or file to link to.",
            ))
        }
    };
    let tooltip = opt_text(args, "tooltip")?.filter(|t| !t.is_empty());
    if tooltip.is_some_and(|t| t.chars().count() > TOOLTIP_MAX) {
        return Err(refuse(
            "link_tooltip_too_long",
            format!("The ScreenTip is too long. It can hold at most {TOOLTIP_MAX} characters."),
        ));
    }
    let shown = target.clone().or_else(|| location.clone());
    let typed = opt_text(args, "text")?.filter(|t| !t.is_empty());
    let id = h
        .sheet(sheet)
        .map_err(|e| refuse("link_bad_sheet", e))?
        .sheet_id;

    let existing = link_at(
        &h.sheet(sheet)
            .map_err(|e| refuse("link_bad_sheet", e))?
            .hyperlinks,
        row,
        col,
    );
    let range = match existing {
        Some(i) => h.sheets[sheet as usize].hyperlinks[i].range.clone(),
        None => CellRange {
            start: crate::model::CellAddress { row, col },
            end: crate::model::CellAddress { row, col },
        },
    };
    let info = HyperlinkInfo {
        range,
        tooltip: tooltip.map(str::to_owned),
        target,
        location,
    };
    match existing {
        Some(i) => h.sheets[sheet as usize].hyperlinks[i] = info,
        None => h.sheets[sheet as usize].hyperlinks.push(info),
    }

    // The cell shows the text to display; an empty cell shows the address, as Excel's Insert Hyperlink does.
    let (has_value, has_formula) = {
        let s = h.sheet(sheet).map_err(|e| refuse("link_bad_sheet", e))?;
        let c = super::cells::get_cell(s, row, col);
        (
            c.is_some_and(|c| !matches!(c.value, DumpCellValue::Null)),
            c.is_some_and(|c| c.formula.is_some()),
        )
    };
    if let Some(text) = typed {
        write_value(h, sheet, row, col, &CellValue::Text(text.to_owned()))?;
    } else if !has_value && !has_formula {
        if let Some(text) = shown {
            write_value(h, sheet, row, col, &CellValue::Text(text))?;
        }
    }
    if !has_link_look(h, sheet, row, col)? {
        restyle(
            h,
            sheet,
            row,
            col,
            &font_patch(json!({"underline": "single", "color": {"theme": 10}}))?,
        )?;
    }
    h.link_authored.insert(id);
    h.dirty_sheets.insert(sheet);
    h.mark_touched(sheet, row, col);
    Ok(())
}

/// `removeHyperlink {sheet, row, col}`: the link goes, the text stays, and so does any format of the cell other
/// than the link look (underline, hyperlink colour, the Hyperlink style name), which goes with it as in Excel.
pub fn remove_hyperlink(h: &mut XlsxHost, args: &Value) -> Result<(), EditError> {
    let sheet = req_u32(args, "sheet")?;
    let (row, col) = (req_u32(args, "row")?, req_u32(args, "col")?);
    refuse_in_pivot(h, sheet, row, col)?;
    let id = h
        .sheet(sheet)
        .map_err(|e| refuse("link_bad_sheet", e))?
        .sheet_id;
    let Some(i) = link_at(
        &h.sheet(sheet)
            .map_err(|e| refuse("link_bad_sheet", e))?
            .hyperlinks,
        row,
        col,
    ) else {
        return Err(refuse("link_none", "This cell has no link to remove."));
    };
    let range = h.sheets[sheet as usize].hyperlinks.remove(i).range;
    let (a, b) = (&range.start, &range.end);
    let (rows, cols) = (
        a.row.min(b.row)..=a.row.max(b.row),
        a.col.min(b.col)..=a.col.max(b.col),
    );
    // A link over many cells restyles at most the cells that are stored; never walks an empty sheet-wide range.
    let cells: Vec<(u32, u32)> = if rows.clone().count() * cols.clone().count() <= 4_096 {
        rows.flat_map(|r| cols.clone().map(move |c| (r, c)))
            .collect()
    } else {
        return Err(refuse(
            "link_range_too_large",
            "This link covers too many cells to remove here.",
        ));
    };
    for (r, c) in cells {
        if has_link_look(h, sheet, r, c)? {
            restyle(
                h,
                sheet,
                r,
                c,
                &StylePatch {
                    font: Some(
                        json!({"underline": null, "color": null})
                            .as_object()
                            .cloned()
                            .unwrap_or_default(),
                    ),
                    cell_style_name: Some(None),
                    ..StylePatch::default()
                },
            )?;
        }
    }
    h.link_authored.insert(id);
    h.dirty_sheets.insert(sheet);
    h.mark_touched(sheet, row, col);
    Ok(())
}

pub fn register_link_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("setHyperlink", "setHyperlink").with_runner(|host, args| {
            let h = host_mut(host)?;
            set_hyperlink(h, args)?;
            let sheet = req_u32(args, "sheet")?;
            Ok(ChangeSet::new(ChangeKind::Cells, "setHyperlink").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("removeHyperlink", "removeHyperlink").with_runner(|host, args| {
            let h = host_mut(host)?;
            remove_hyperlink(h, args)?;
            let sheet = req_u32(args, "sheet")?;
            Ok(ChangeSet::new(ChangeKind::Cells, "removeHyperlink").with_sheet(sheet))
        }),
    );
}

/// The link covering a cell, as the loader's menu reads it: `{"link": null}` when there is none.
pub fn link_json(h: &XlsxHost, sheet: u32, row: u32, col: u32) -> Result<Value, EditError> {
    let s = h.sheet(sheet).map_err(|e| refuse("link_bad_sheet", e))?;
    let Some(i) = link_at(&s.hyperlinks, row, col) else {
        return Ok(json!({ "link": Value::Null }));
    };
    let l = &s.hyperlinks[i];
    Ok(json!({ "link": {
        "address": l.target,
        "location": l.location,
        "tooltip": l.tooltip,
        "range": format_range(&l.range),
    }}))
}
