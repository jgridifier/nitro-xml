// SPDX-License-Identifier: MIT
//! `defineName`: the Name Box's "type a new name over a selection" (#1060). One command, one undo step.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use crate::model::DefinedName;
use crate::names::{name_taken, target_of_formula, validate_name, REFERENCE_INVALID};

use super::cells::host_mut;

fn arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, EditError> {
    args.get(key).and_then(Value::as_str).ok_or_else(|| {
        EditError::refused("bad_argument", format!("defineName needs a string `{key}`"))
    })
}

/// `defineName {name, formula, localSheet?}`: adds a `definedName`. A name Excel would refuse, a name already
/// taken in that scope, or a formula that is not one reference on a sheet of the workbook is refused.
pub fn register_name_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("defineName", "defineName").with_runner(|host, args| {
            let h = host_mut(host)?;
            let name = arg_str(args, "name")?;
            let formula = arg_str(args, "formula")?;
            let local_sheet = match args.get("localSheet") {
                None | Some(Value::Null) => None,
                Some(v) => Some(
                    v.as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .filter(|n| (*n as usize) < h.sheets.len())
                        .ok_or_else(|| {
                            EditError::refused(
                                "bad_argument",
                                "defineName `localSheet` is not a sheet of this workbook",
                            )
                        })?,
                ),
            };
            validate_name(name).map_err(|e| EditError::refused(e.code, e.message))?;
            if name_taken(&h.workbook.defined_names, name, local_sheet) {
                return Err(EditError::refused(
                    "name_exists",
                    format!("The name `{name}` already exists."),
                ));
            }
            let sheets: Vec<String> = h.sheets.iter().map(|s| s.name.clone()).collect();
            // Only a reference the Name Box could go to is a name this command writes.
            if target_of_formula(&sheets, formula).is_none() {
                return Err(EditError::refused("reference_invalid", REFERENCE_INVALID));
            }
            h.workbook.defined_names.push(DefinedName {
                name: name.to_owned(),
                formula: formula.to_owned(),
                local_sheet,
                hidden: None,
                comment: None,
            });
            h.workbook_dirty = true;
            // The workbook-scope snapshot makes this a structural step, so the calculator rebuilds and `=Name`
            // resolves at once.
            Ok(ChangeSet::new(ChangeKind::Meta, "defineName"))
        }),
    );
}
