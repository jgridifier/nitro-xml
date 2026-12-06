// SPDX-License-Identifier: MIT
//! `replaceCells`: Find & Replace's write. One command for every changed cell, so Replace All is one undo step.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use super::cells::{host_mut, write_input};

/// One cell's new input text (what the user would type into it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellText {
    pub sheet: u32,
    pub row: u32,
    pub col: u32,
    pub text: String,
}

/// `{ "cells": [{ "sheet", "row", "col", "text" }, ...] }`; every field is required.
pub fn cells_from_args(args: &Value) -> Result<Vec<CellText>, EditError> {
    let bad = |m: String| EditError::Other { message: m };
    let list = args
        .get("cells")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("replaceCells needs a `cells` array".into()))?;
    let mut out = Vec::with_capacity(list.len());
    for (i, c) in list.iter().enumerate() {
        let n = |k: &str| {
            c.get(k)
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| bad(format!("replaceCells cells[{i}] needs a numeric `{k}`")))
        };
        let text = c
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| bad(format!("replaceCells cells[{i}] needs a string `text`")))?;
        out.push(CellText {
            sheet: n("sheet")?,
            row: n("row")?,
            col: n("col")?,
            text: text.to_owned(),
        });
    }
    Ok(out)
}

pub fn register_replace_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("replaceCells", "replaceCells").with_runner(|host, args| {
            let h = host_mut(host)?;
            let cells = cells_from_args(args)?;
            for c in &cells {
                write_input(h, c.sheet, c.row, c.col, &c.text)?;
            }
            Ok(ChangeSet::new(ChangeKind::Cells, "replaceCells"))
        }),
    );
}
