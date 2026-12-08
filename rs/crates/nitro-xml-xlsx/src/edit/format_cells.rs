// SPDX-License-Identifier: MIT
//! `formatCells`: the Format Cells dialog's OK as one command, so it is one undo step. It is `applyStyle` (same
//! arguments, same checks) plus an optional `merge`: `true` merges the range, `false` unmerges it, absent leaves
//! merging alone. A merge that would discard values is refused (`merge_discards_values`) unless `confirm` is `true`.
//! Everything is parsed before anything changes.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};

use super::cells::{host_mut, parse_style_args, patch_range};
use super::merge::{arg_confirm, merge_range, unmerge_range};

pub fn register_format_cells(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("formatCells", "formatCells").with_runner(|host, args| {
            let h = host_mut(host)?;
            let (sheet, range, patch) = parse_style_args(args)?;
            let merge = match args.get("merge") {
                None => None,
                Some(v) => Some(v.as_bool().ok_or_else(|| EditError::Other {
                    message: "formatCells merge must be true or false".into(),
                })?),
            };
            if merge == Some(true) {
                // The text was parsed by `parse_style_args`; the cap names it as Merge Cells does.
                let text =
                    args.get("range")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| EditError::Other {
                            message: "formatCells missing range".into(),
                        })?;
                super::cells::refuse_over_cap(&range, text, "Merging")?;
            }
            // Merge first: a merged range keeps one cell, and the format then goes onto every cell of it.
            match merge {
                Some(true) => merge_range(h, sheet, &range, arg_confirm(args)?)?,
                Some(false) => unmerge_range(h, sheet, &range)?,
                None => {}
            }
            patch_range(h, sheet, &range, &patch)?;
            let kind = if merge.is_some() {
                ChangeKind::Sheets
            } else {
                ChangeKind::Format
            };
            Ok(ChangeSet::new(kind, "formatCells").with_sheet(sheet))
        }),
    );
}
