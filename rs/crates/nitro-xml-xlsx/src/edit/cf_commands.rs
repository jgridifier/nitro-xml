// SPDX-License-Identifier: MIT
//! Manage Rules commands: `updateCfRule`, `deleteCfRule`, `moveCfRule`, `setCfRuleRange`.
//! Every argument is checked and a refusal names what was wrong; each command is one undo step.
//! The rule list itself is a read ([`crate::cf::manage::list_json`]), not a command.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use crate::cf::author::{CfOp, Highlight};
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
    register_cf_batch(registry);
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

/// The id of the rule at `at` in the sheet's priority-ordered list, as it stands now.
fn id_at(h: &XlsxHost, sheet: u32, at: &Value) -> Result<String, EditError> {
    let n = at
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| bad("`at` must be a non-negative integer."))?;
    let list = manage::list_json(h, sheet, None)?;
    list["rules"]
        .as_array()
        .and_then(|r| r.get(n))
        .and_then(|r| r["id"].as_str())
        .map(str::to_owned)
        .ok_or_else(|| bad(format!("There is no rule at position {n}.")))
}

fn batch_op(h: &mut XlsxHost, sheet: u32, op: &Value) -> Result<(), EditError> {
    let kind = req_str(op, "op")?;
    let allowed: &[&str] = match kind {
        "add" => &["op", "range", "preset", "rule", "stopIfTrue"],
        "update" => &["op", "at", "rule"],
        "delete" => &["op", "at"],
        "move" => &["op", "at", "direction"],
        "setRange" => &["op", "at", "sqref"],
        _ => {
            return Err(bad(format!(
                "`{kind}` is not a change (add, update, delete, move, setRange)."
            )))
        }
    };
    if let Some(k) = op
        .as_object()
        .and_then(|o| o.keys().find(|k| !allowed.contains(&k.as_str())))
    {
        return Err(bad(format!("`{k}` does not belong to a `{kind}` change.")));
    }
    let at = || op.get("at").ok_or_else(|| bad("`at` is required."));
    match kind {
        "add" => {
            let range = req_str(op, "range")?.to_owned();
            let stop = match op.get("stopIfTrue") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => return Err(bad("`stopIfTrue` must be true or false.")),
            };
            let add = match op.get("rule").filter(|r| !r.is_null()) {
                Some(rule) => CfOp::Highlight {
                    range,
                    rule: Highlight::from_json(rule).map_err(bad)?,
                },
                None => CfOp::Add {
                    range,
                    preset: req_str(op, "preset")?.to_owned(),
                },
            };
            apply(h, sheet, add)?;
            if stop {
                // The new rule has the lowest priority: it is last in the list.
                let n = manage::list_json(h, sheet, None)?["rules"]
                    .as_array()
                    .map_or(0, Vec::len);
                let id = id_at(h, sheet, &Value::from(n.saturating_sub(1)))?;
                let op =
                    manage::plan_update(h, sheet, &id, &serde_json::json!({"stopIfTrue": true}))?;
                apply(h, sheet, op)?;
            }
        }
        "update" => {
            let id = id_at(h, sheet, at()?)?;
            let rule = op
                .get("rule")
                .filter(|r| !r.is_null())
                .ok_or_else(|| bad("`rule` is required."))?;
            let planned = manage::plan_update(h, sheet, &id, rule)?;
            apply(h, sheet, planned)?;
        }
        "delete" => {
            let id = id_at(h, sheet, at()?)?;
            let planned = manage::plan_delete(h, sheet, &id)?;
            apply(h, sheet, planned)?;
        }
        "move" => {
            let up = match req_str(op, "direction")? {
                "up" => true,
                "down" => false,
                _ => return Err(bad("`direction` must be \"up\" or \"down\".")),
            };
            let id = id_at(h, sheet, at()?)?;
            let planned = manage::plan_move(h, sheet, &id, up, None)?;
            apply(h, sheet, planned)?;
        }
        _ => {
            let id = id_at(h, sheet, at()?)?;
            let planned = manage::plan_set_range(h, sheet, &id, req_str(op, "sqref")?)?;
            apply(h, sheet, planned)?;
        }
    }
    Ok(())
}

/// `applyCfChanges {sheet, changes:[...]}`: the whole Manage Rules session as one undo step. `at` is a position in the
/// sheet's priority-ordered list as it stands when that change runs. A refused change refuses the batch (naming its
/// number) and puts everything back.
pub fn register_cf_batch(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("applyCfChanges", "applyCfChanges").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = req_u32(args, "sheet")?;
            let changes = args
                .get("changes")
                .and_then(Value::as_array)
                .filter(|c| !c.is_empty())
                .ok_or_else(|| bad("`changes` must be a non-empty list."))?;
            let cp = h.cf_checkpoint(sheet).map_err(bad)?;
            for (i, change) in changes.iter().enumerate() {
                if let Err(e) = batch_op(h, sheet, change) {
                    h.cf_rollback(cp);
                    let why = match &e {
                        EditError::Refused { message, .. } => message.clone(),
                        other => other.to_string(),
                    };
                    return Err(EditError::refused(
                        "cf_batch_refused",
                        format!("Change {} of {}: {why}", i + 1, changes.len()),
                    ));
                }
            }
            Ok(ChangeSet::new(ChangeKind::Format, "applyCfChanges").with_sheet(sheet))
        }),
    );
}
