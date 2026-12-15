// SPDX-License-Identifier: MIT
//! What the Format Cells dialog (Number tab) asks the engine: the active cell's current choice, and for a
//! changed choice its code, Excel's verdict on the code, and the active cell's value shown in it.

use serde_json::{json, Value};

use crate::edit::host::XlsxHost;
use crate::numfmt::choices::{
    classify, escape_literals, validate, Category, Choice, MAX_DECIMALS, NEGATIVES, SYMBOLS,
};
use crate::numfmt::{format_value, CellValue, FormatOptions};
use crate::sheet_access::dump_value_to_cell_value;
use crate::styles::style_at;

use super::SelectionTarget;

/// The active cell's value and number format code.
pub(super) fn active_cell(host: &XlsxHost, target: &SelectionTarget) -> (CellValue, String) {
    let cell = host.sheet(target.sheet).ok().and_then(|sheet| {
        sheet
            .cells
            .iter()
            .find(|c| c.row == target.row && c.col == target.col)
    });
    let value = cell
        .map(|c| dump_value_to_cell_value(&c.value))
        .unwrap_or(CellValue::Blank);
    let code = style_at(&host.workbook.styles, cell.and_then(|c| c.style_id))
        .num_fmt
        .clone();
    (value, code)
}

thread_local! {
    /// Category by format code: [`classify`] tries every choice a category offers, so a code is classified once.
    static CATEGORY_OF_CODE: std::cell::RefCell<std::collections::HashMap<String, &'static str>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// A workbook uses far fewer distinct codes than this; past it the memo restarts rather than grows.
const CATEGORY_MEMO_LIMIT: usize = 512;

/// The Number Format box of Home: the Number tab category of the active cell's format (General, Currency, Date ...).
pub fn number_format_category(host: &XlsxHost, target: &SelectionTarget) -> &'static str {
    let (_, code) = active_cell(host, target);
    CATEGORY_OF_CODE.with(|memo| {
        let mut memo = memo.borrow_mut();
        if let Some(name) = memo.get(&code) {
            return *name;
        }
        let name = classify(&code).category.name();
        if memo.len() >= CATEGORY_MEMO_LIMIT {
            memo.clear();
        }
        memo.insert(code, name);
        name
    })
}

fn choice_json(c: &Choice) -> Value {
    json!({
        "category": c.category.name(),
        "decimals": c.decimals,
        "thousands": c.thousands,
        "negative": c.negative,
        "symbol": c.symbol,
        "kind": c.kind,
        "custom": c.custom,
    })
}

fn choice_from_json(v: &Value) -> Result<Choice, String> {
    let name = v
        .get("category")
        .and_then(Value::as_str)
        .ok_or("choice needs a category")?;
    let category = Category::from_name(name).ok_or_else(|| format!("unknown category {name}"))?;
    let mut c = Choice::new(category);
    let small = |key: &str| v.get(key).and_then(Value::as_u64);
    if let Some(n) = small("decimals") {
        // Out of range is the dialog's error to show, not a value to clamp.
        c.decimals = u8::try_from(n.min(u64::from(MAX_DECIMALS) + 1)).unwrap_or(u8::MAX);
    }
    if let Some(b) = v.get("thousands").and_then(Value::as_bool) {
        c.thousands = b;
    }
    if let Some(n) = small("negative") {
        c.negative = n as usize;
    }
    if let Some(n) = small("kind") {
        c.kind = n as usize;
    }
    match v.get("symbol") {
        Some(Value::String(s)) => c.symbol = Some(s.clone()),
        Some(Value::Null) => c.symbol = None,
        _ => {}
    }
    if let Some(s) = v.get("custom").and_then(Value::as_str) {
        c.custom = s.to_owned();
    }
    Ok(c)
}

fn sample(value: &CellValue, code: &str, date1904: bool) -> String {
    format_value(
        value,
        code,
        &FormatOptions {
            date1904,
            width: None,
            measure: None,
        },
    )
    .text
}

/// `arg` is `""`/`{}` (describe the active cell's format) or `{"choice": {...}}` (describe that choice).
pub fn number_dialog(
    host: &XlsxHost,
    target: &SelectionTarget,
    arg: &str,
) -> Result<Value, String> {
    let spec: Value = if arg.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(arg).map_err(|e| format!("bad format dialog argument: {e}"))?
    };
    let (value, current) = active_cell(host, target);
    let date1904 = host.workbook.date1904;
    let choice = match spec.get("choice") {
        Some(c) => choice_from_json(c)?,
        None => classify(&current),
    };
    let (code, error) = match choice.code().and_then(|k| {
        let k = escape_literals(&k);
        validate(&k).map(|()| k)
    }) {
        Ok(k) => (k, Value::Null),
        Err(e) => (String::new(), json!(e)),
    };
    let category = choice.category;
    let types: Vec<Value> = category
        .types()
        .iter()
        .map(|t| json!({ "code": t, "sample": sample(&value, t, date1904) }))
        .collect();
    let numeric = matches!(
        category,
        Category::Number | Category::Currency | Category::Accounting
    );
    // The other tabs' fields are read once, when the dialog opens.
    let state = if spec.get("choice").is_none() {
        super::format_state::format_state(host, target)
    } else {
        Value::Null
    };
    Ok(json!({
        "state": state,
        "choice": choice_json(&choice),
        "code": code,
        "error": error,
        "sample": if error.is_null() { sample(&value, &code, date1904) } else { String::new() },
        "types": types,
        "uses": {
            "decimals": numeric || matches!(category, Category::Percentage | Category::Scientific),
            "thousands": category == Category::Number,
            "negative": matches!(category, Category::Number | Category::Currency),
            "symbol": matches!(category, Category::Currency | Category::Accounting),
            "types": !category.types().is_empty(),
            "custom": category == Category::Custom,
        },
        "categories": Category::ALL.iter().map(|c| c.name()).collect::<Vec<_>>(),
        "symbols": SYMBOLS.iter().map(|(s, _)| s).collect::<Vec<_>>(),
        "negatives": NEGATIVES,
        "maxDecimals": MAX_DECIMALS,
    }))
}
