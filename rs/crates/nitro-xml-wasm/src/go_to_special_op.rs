// SPDX-License-Identifier: MIT
//! `host-goto-special` (#1126): Excel's Go To Special over the active sheet. The arguments are strict JSON
//! (`{"type": ..., "values"?: {numbers, text, logicals, errors}}`): an unknown type, an unknown or mistyped field,
//! or `values` on a type that takes none is refused with `bad_argument`, never defaulted. Matching runs on the
//! full sheet model of the edit session (the same load Find uses), never on the lazily loaded window. The matches
//! become a multi-range selection, the first match active; nothing is edited. `which` (`all` or `same`) picks the
//! sub-option of `conditionalFormats` and `dataValidation`, `levels` (`direct` or `all`) that of `precedents` and
//! `dependents`; each defaults to Excel's dialog default when left out and is refused on any other type.

use nitro_xml_xlsx::go_to_special::{
    go_to_special_linked, Depth, Links, Match, Special, SpecialError, ValueKinds,
};
use nitro_xml_xlsx::{format_range, parse_range};
use serde_json::{json, Map, Value};
use wasm_bindgen::JsValue;

use crate::handle::{Handle, OoxmlError};
use crate::xlsx::process_frame;

const TYPES: [&str; 14] = [
    "blanks",
    "constants",
    "formulas",
    "currentRegion",
    "lastCell",
    "visibleCells",
    "notes",
    "conditionalFormats",
    "dataValidation",
    "rowDifferences",
    "columnDifferences",
    "precedents",
    "dependents",
    "currentArray",
];
const VALUE_KEYS: [&str; 4] = ["numbers", "text", "logicals", "errors"];

fn refuse(code: &'static str, message: impl Into<String>) -> JsValue {
    JsValue::from(OoxmlError::with_code(code, message.into()))
}

fn bad(message: impl Into<String>) -> JsValue {
    refuse("bad_argument", message)
}

fn special_err(e: SpecialError) -> JsValue {
    refuse(e.code, e.message)
}

/// Which sub-checkboxes are on; every one defaults on when `values` is left out, as in Excel's dialog.
fn value_kinds(values: Option<&Value>) -> Result<ValueKinds, JsValue> {
    let Some(values) = values else {
        return Ok(ValueKinds::ALL);
    };
    let Value::Object(m) = values else {
        return Err(bad("`values` must be an object"));
    };
    if let Some(k) = m.keys().find(|k| !VALUE_KEYS.contains(&k.as_str())) {
        return Err(bad(format!("`values` has unknown field `{k}`")));
    }
    let flag = |k: &str| -> Result<bool, JsValue> {
        match m.get(k) {
            None => Ok(true),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(bad(format!("`values.{k}` must be true or false"))),
        }
    };
    Ok(ValueKinds {
        numbers: flag("numbers")?,
        text: flag("text")?,
        logicals: flag("logicals")?,
        errors: flag("errors")?,
    })
}

/// One of two spellings (the first is the default when `v` is left out); anything else is refused.
fn option<'a>(
    v: Option<&'a Value>,
    field: &str,
    first: &'static str,
    second: &'static str,
) -> Result<&'a str, JsValue> {
    match v {
        None => Ok(first),
        Some(Value::String(s)) if s == first || s == second => Ok(s),
        Some(_) => Err(bad(format!(
            "`{field}` must be \"{first}\" or \"{second}\""
        ))),
    }
}

fn parse_special(arg: &str) -> Result<Special, JsValue> {
    let v: Value = serde_json::from_str(arg)
        .map_err(|e| bad(format!("host-goto-special: not valid JSON: {e}")))?;
    let Value::Object(m) = v else {
        return Err(bad("host-goto-special: expected a JSON object"));
    };
    parse_fields(&m)
}

fn parse_fields(m: &Map<String, Value>) -> Result<Special, JsValue> {
    if let Some(k) = m
        .keys()
        .find(|k| !["type", "values", "which", "levels"].contains(&k.as_str()))
    {
        return Err(bad(format!("unknown field `{k}`")));
    }
    let kind = m
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("`type` must be a string"))?;
    if !TYPES.contains(&kind) {
        return Err(bad(format!(
            "unknown Go To Special type `{kind}`; use one of {}",
            TYPES.join(", ")
        )));
    }
    let takes_values = matches!(kind, "constants" | "formulas");
    if m.contains_key("values") && !takes_values {
        return Err(bad(format!(
            "`values` is only for constants and formulas, not `{kind}`"
        )));
    }
    let takes_which = matches!(kind, "conditionalFormats" | "dataValidation");
    let takes_levels = matches!(kind, "precedents" | "dependents");
    if m.contains_key("which") && !takes_which {
        return Err(bad(format!(
            "`which` is only for conditionalFormats and dataValidation, not `{kind}`"
        )));
    }
    if m.contains_key("levels") && !takes_levels {
        return Err(bad(format!(
            "`levels` is only for precedents and dependents, not `{kind}`"
        )));
    }
    let which = || {
        option(m.get("which"), "which", "all", "same").map(|s| match s {
            "same" => Match::Same,
            _ => Match::All,
        })
    };
    let levels = || {
        option(m.get("levels"), "levels", "direct", "all").map(|s| match s {
            "all" => Depth::AllLevels,
            _ => Depth::Direct,
        })
    };
    Ok(match kind {
        "notes" => Special::Notes,
        "conditionalFormats" => Special::ConditionalFormats(which()?),
        "dataValidation" => Special::DataValidation(which()?),
        "rowDifferences" => Special::RowDifferences,
        "columnDifferences" => Special::ColumnDifferences,
        "precedents" => Special::Precedents(levels()?),
        "dependents" => Special::Dependents(levels()?),
        "currentArray" => Special::CurrentArray,
        "blanks" => Special::Blanks,
        "constants" => Special::Constants(value_kinds(m.get("values"))?),
        "formulas" => Special::Formulas(value_kinds(m.get("values"))?),
        "currentRegion" => Special::CurrentRegion,
        "lastCell" => Special::LastCell,
        _ => Special::VisibleCells,
    })
}

impl Handle {
    /// `None` for ops that are not Go To Special's.
    pub(crate) fn go_to_special_op(
        &mut self,
        op: &str,
        arg: &str,
    ) -> Option<Result<String, JsValue>> {
        (op == "host-goto-special").then(|| self.go_to_special_inner(arg))
    }

    fn go_to_special_inner(&mut self, arg: &str) -> Result<String, JsValue> {
        let what = parse_special(arg)?;
        let bytes = std::sync::Arc::clone(&self.bytes);
        let x = self
            .xlsx
            .as_mut()
            .ok_or_else(|| refuse("unsupported", "Go To Special exists only in spreadsheets"))?;
        // The full sheet, never the lazily loaded window.
        x.ensure_edit(&bytes)
            .map_err(|e| refuse("open_failed", e))?;
        let target = x.selection_target();
        let mut selection = Vec::new();
        for text in std::iter::once(&target.range).chain(&target.extra_ranges) {
            selection.push(
                parse_range(text)
                    .ok_or_else(|| refuse("bad_selection", format!("selection `{text}`")))?,
            );
        }
        let active = nitro_xml_xlsx::model::CellAddress {
            row: target.row,
            col: target.col,
        };
        let host = x
            .edit
            .as_ref()
            .map(|e| e.host())
            .ok_or_else(|| refuse("no_document", "no edit session"))?;
        let sheet = host
            .sheets
            .get(x.active)
            .ok_or_else(|| refuse("no_document", "no active sheet"))?;
        // The graph is built for the two kinds that read it, from the workbook as it is now.
        let graph = matches!(what, Special::Precedents(_) | Special::Dependents(_))
            .then(|| nitro_xml_xlsx::editor::link_graph(host));
        let links = graph.as_ref().map(|engine| Links {
            engine,
            sheet: x.active as u32,
        });
        let ranges = go_to_special_linked(sheet, &selection, active, what, links.as_ref())
            .map_err(special_err)?;
        let refs: Vec<String> = ranges.iter().map(format_range).collect();
        let first = refs
            .first()
            .ok_or_else(|| refuse("no_cells", nitro_xml_xlsx::go_to_special::NO_CELLS))?
            .clone();
        let first_cell = ranges[0].start;
        // The engine's own `select` takes everything a selection change needs (chrome, formula bar); the other
        // ranges are laid on after it.
        self.shell_action("select", &first)?;
        let x = self
            .xlsx
            .as_mut()
            .ok_or_else(|| refuse("no_document", "no spreadsheet"))?;
        let joined = x
            .apply_multi_selection(ranges)
            .map_err(|e| refuse("bad_selection", e))?;
        x.scroll_to_cell(first_cell.row, first_cell.col);
        self.shell.selection_ref = joined;
        process_frame(self);
        self.refresh_formula_bar();
        self.invalidate_chrome_delta();
        let ui = self.shell_action("ui", "")?;
        let mut out: Value =
            serde_json::from_str(&ui).map_err(|e| refuse("goto_failed", e.to_string()))?;
        if let Some(m) = out.as_object_mut() {
            m.insert("action".into(), json!("goto"));
            m.insert("ranges".into(), json!(refs));
            m.insert(
                "active".into(),
                json!(nitro_xml_xlsx::format_address(&first_cell)),
            );
        }
        Ok(out.to_string())
    }
}
