// SPDX-License-Identifier: MIT
//! The Page Layout tab's edits: `setPageLayout` (orientation, paper, margins, scale, fit to page, gridlines and headings
//! printed), `setPrintArea` and `setPrintTitles`. Each is one command and so one undo step; a value Excel would not take is
//! refused with a coded message and nothing changes. None is named `host-*`: those ops leave the document clean.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use crate::page_layout::{
    parse_print_area, parse_title_span, refused, set_print_area, set_titles, Axis, LayoutPatch,
    TitleEdit,
};

use super::cells::host_mut;
use super::host::XlsxHost;

fn sheet_arg(host: &XlsxHost, args: &Value, op: &str) -> Result<u32, EditError> {
    let index = args
        .get("sheet")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| {
            refused(
                "page_layout_invalid",
                format!("{op} needs the `sheet` index."),
            )
        })?;
    if (index as usize) >= host.sheets.len() {
        return Err(refused(
            "page_layout_invalid",
            format!("No sheet at index {index}."),
        ));
    }
    Ok(index)
}

fn sheet_names(host: &XlsxHost) -> Vec<String> {
    host.sheets.iter().map(|s| s.name.clone()).collect()
}

/// A text-or-null argument: `None` for null (clear), a refusal for anything that is not text.
fn text_or_null<'a>(
    args: &'a Value,
    key: &str,
    code: &'static str,
) -> Result<Option<&'a str>, EditError> {
    match args.get(key) {
        Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        _ => Err(refused(
            code,
            format!("`{key}` must be text, or null to clear it."),
        )),
    }
}

pub fn register_page_layout_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("setPageLayout", "setPageLayout").with_runner(|host, args| {
            let h = host_mut(host)?;
            let index = sheet_arg(h, args, "setPageLayout")?;
            let patch = LayoutPatch::from_args(args)?;
            h.sheets[index as usize].page_layout.apply(&patch)?;
            h.dirty_sheets.insert(index);
            Ok(ChangeSet::new(ChangeKind::Meta, "setPageLayout").with_sheet(index))
        }),
    );
    registry.register(
        Command::stub("setPrintArea", "setPrintArea").with_runner(|host, args| {
            let h = host_mut(host)?;
            let index = sheet_arg(h, args, "setPrintArea")?;
            let range = match text_or_null(args, "range", "print_area_invalid")? {
                Some(text) => Some(parse_print_area(text)?),
                None => None,
            };
            let sheets = sheet_names(h);
            set_print_area(
                &mut h.workbook.defined_names,
                &sheets,
                index,
                range.as_ref(),
            )?;
            h.workbook_dirty = true;
            Ok(ChangeSet::new(ChangeKind::Meta, "setPrintArea").with_sheet(index))
        }),
    );
    registry.register(
        Command::stub("setPrintTitles", "setPrintTitles").with_runner(|host, args| {
            let h = host_mut(host)?;
            let index = sheet_arg(h, args, "setPrintTitles")?;
            let sheets = sheet_names(h);
            // A field that is absent stays as the file has it; null clears it; text sets it.
            let field = |key: &str, want: Axis| -> Result<TitleEdit, EditError> {
                if args.get(key).is_none() {
                    return Ok(TitleEdit::Keep);
                }
                Ok(match text_or_null(args, key, "print_titles_invalid")? {
                    Some(text) => {
                        TitleEdit::Set(parse_title_span(text, &sheets[index as usize], want)?)
                    }
                    None => TitleEdit::Clear,
                })
            };
            let (rows, cols) = (field("rows", Axis::Rows)?, field("cols", Axis::Cols)?);
            if rows == TitleEdit::Keep && cols == TitleEdit::Keep {
                return Err(refused(
                    "print_titles_invalid",
                    "setPrintTitles needs `rows`, `cols` or both.",
                ));
            }
            set_titles(&mut h.workbook.defined_names, &sheets, index, rows, cols)?;
            h.workbook_dirty = true;
            Ok(ChangeSet::new(ChangeKind::Meta, "setPrintTitles").with_sheet(index))
        }),
    );
}
