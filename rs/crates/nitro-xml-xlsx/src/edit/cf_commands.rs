// SPDX-License-Identifier: MIT
//! Manage Rules commands: `updateCfRule`, `deleteCfRule`, `moveCfRule`, `setCfRuleRange`.
//! Every argument is checked and a refusal names what was wrong; each command is one undo step.
//! The rule list itself is a read ([`crate::cf::manage::list_json`]), not a command.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use crate::cf::author::CfOp;
use crate::cf::manage;

use super::cells::host_mut;
use super::filter::{opt_str, req_u32};
use super::host::XlsxHost;

fn bad(m: impl AsRef<str>) -> EditError {
    EditError::refused("bad_argument", m.as_ref())
}

/// A required string argument.
pub(crate) fn req_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, EditError> {
    opt_str(args, key)?.ok_or_else(|| bad(format!("`{key}` is required.")))
}

fn apply(h: &mut XlsxHost, sheet: u32, op: CfOp) -> Result<(), EditError> {
    h.cf_apply(sheet, op)
        .map_err(|m| EditError::refused("cf_refused", &m))
}

pub fn register_cf_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("updateCfRule", "updateCfRule").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let id = req_str(args, "id")?;
            let rule = args
                .get("rule")
                .filter(|r| !r.is_null())
                .ok_or_else(|| bad("`rule` is required."))?;
            let op = manage::plan_update(h, sheet, id, rule)?;
            apply(h, sheet, op)?;
            Ok(ChangeSet::new(ChangeKind::Format, "updateCfRule").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("deleteCfRule", "deleteCfRule").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let op = manage::plan_delete(h, sheet, req_str(args, "id")?)?;
            apply(h, sheet, op)?;
            Ok(ChangeSet::new(ChangeKind::Format, "deleteCfRule").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("moveCfRule", "moveCfRule").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let up = match req_str(args, "direction")? {
                "up" => true,
                "down" => false,
                _ => return Err(bad("`direction` must be \"up\" or \"down\".")),
            };
            let op =
                manage::plan_move(h, sheet, req_str(args, "id")?, up, opt_str(args, "range")?)?;
            apply(h, sheet, op)?;
            Ok(ChangeSet::new(ChangeKind::Format, "moveCfRule").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("setCfRuleRange", "setCfRuleRange").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let op =
                manage::plan_set_range(h, sheet, req_str(args, "id")?, req_str(args, "sqref")?)?;
            apply(h, sheet, op)?;
            Ok(ChangeSet::new(ChangeKind::Format, "setCfRuleRange").with_sheet(sheet))
        }),
    );
}
