// SPDX-License-Identifier: MIT
//! Product test driver: open a real-world model, calculate it, run an analyst's edit flow, save, reopen and check.
//!
//! ```text
//! xlsx_product_test <in.xlsx> <flow.json> <out.xlsx> <values.json>
//! ```
//!
//! `flow.json` is `{ "steps": [ { "name", "cmd", "args", "expect"? } ] }`, where `cmd` is an `applyEdit` op
//! (`setCellInput`, `insertRows`, `renameSheet`, `sortRange`, ...). In `args`, `"cell": "IS!C4"` becomes `sheet`,
//! `row`, `col` and `"sheet": "IS"` becomes the sheet's index. `expect: "err"` marks a refusal as the right answer.
//!
//! Prints a JSON report (open, first full calculation, each edit with its recalculation, save, reopen and its
//! calculation, all in ms; formula cells whose value differs between the edited session and the reopened file) and
//! writes every formula cell's value after the edits to `values.json` as `{ "Sheet!A1": value }`.
use std::collections::BTreeMap;
use std::fs;
use std::process;
use std::time::{Duration, Instant};

use nitro_xml_xlsx::editor::{formula_cells_json, EditorSession, WarmProgress};
use serde_json::{json, Map, Value};

fn ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0
}

fn col_name(mut c: u32) -> String {
    let mut s = String::new();
    c += 1;
    while c > 0 {
        let r = (c - 1) % 26;
        s.insert(0, (b'A' + r as u8) as char);
        c = (c - 1) / 26;
    }
    s
}

fn parse_a1(a1: &str) -> Option<(u32, u32)> {
    let a1 = a1.replace('$', "");
    let split = a1.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = a1.split_at(split);
    let mut col = 0u32;
    for ch in letters.chars() {
        col = col * 26 + (ch.to_ascii_uppercase() as u32 - 'A' as u32 + 1);
    }
    Some((digits.parse::<u32>().ok()? - 1, col - 1))
}

fn sheet_index(s: &EditorSession, name: &str) -> Option<u32> {
    s.host()
        .sheets
        .iter()
        .position(|sh| sh.name.eq_ignore_ascii_case(name.trim_matches('\'')))
        .map(|i| i as u32)
}

/// `cell: "IS!C4"` -> sheet / row / col; `sheet: "IS"` -> index.
fn resolve(s: &EditorSession, args: &Value) -> Result<Value, String> {
    let mut out = args.as_object().cloned().unwrap_or_default();
    if let Some(cell) = args.get("cell").and_then(Value::as_str) {
        let (sh, a1) = cell
            .rsplit_once('!')
            .ok_or(format!("cell needs a sheet: {cell}"))?;
        let sheet = sheet_index(s, sh).ok_or(format!("no sheet {sh}"))?;
        let (row, col) = parse_a1(a1).ok_or(format!("bad cell {cell}"))?;
        out.remove("cell");
        out.insert("sheet".into(), json!(sheet));
        out.insert("row".into(), json!(row));
        out.insert("col".into(), json!(col));
    }
    for key in ["sheet", "index"] {
        if let Some(name) = args.get(key).and_then(Value::as_str) {
            let sheet = sheet_index(s, name).ok_or(format!("no sheet {name}"))?;
            out.insert(key.into(), json!(sheet));
        }
    }
    Ok(Value::Object(out))
}

fn warm(s: &mut EditorSession) -> f64 {
    let t = Instant::now();
    while matches!(
        s.warm_calc(Duration::from_millis(50)),
        WarmProgress::Working(_)
    ) {}
    ms(t)
}

fn values(s: &EditorSession) -> BTreeMap<String, Value> {
    let names: Vec<String> = s.host().sheets.iter().map(|sh| sh.name.clone()).collect();
    let mut out = BTreeMap::new();
    // Data table results (#1451) are values, not formulas: dump them too.
    for (i, sh) in s.host().sheets.iter().enumerate() {
        for t in &sh.data_tables {
            for c in &sh.cells {
                if t.contains(c.row, c.col) {
                    let key = format!("{}!{}{}", names[i], col_name(c.col), c.row + 1);
                    let v = match &c.value {
                        nitro_xml_xlsx::model::DumpCellValue::Number(n) => json!(n),
                        nitro_xml_xlsx::model::DumpCellValue::NumberRaw(t) => t
                            .parse::<f64>()
                            .map(|n| json!(n))
                            .unwrap_or(json!(t.to_string())),
                        other => other.to_json(),
                    };
                    out.insert(key, v);
                }
            }
        }
    }
    if let Value::Array(cells) = formula_cells_json(s.host()) {
        for c in cells {
            let sheet = c["sheet"].as_u64().unwrap_or(0) as usize;
            let key = format!(
                "{}!{}{}",
                names.get(sheet).cloned().unwrap_or_default(),
                col_name(c["col"].as_u64().unwrap_or(0) as u32),
                c["row"].as_u64().unwrap_or(0) + 1
            );
            out.insert(key, c["v"].clone());
        }
    }
    out
}

fn error_of(v: &Value) -> Option<&str> {
    v.get("error")
        .and_then(Value::as_str)
        .or_else(|| v.as_str().filter(|s| s.starts_with('#')))
}

fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() <= 1e-6 * x.abs().max(y.abs()).max(1.0),
        _ => a == b,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 4 {
        eprintln!("usage: xlsx_product_test <in.xlsx> <flow.json> <out.xlsx> <values.json>");
        process::exit(2);
    }
    let bytes = fs::read(&args[0]).expect("read input");
    let flow: Value =
        serde_json::from_str(&fs::read_to_string(&args[1]).expect("flow")).expect("flow json");

    let t = Instant::now();
    let mut s = match EditorSession::open(&bytes) {
        Ok(s) => s,
        Err(e) => {
            println!("{}", json!({ "fatal": format!("open: {e}") }));
            process::exit(1);
        }
    };
    let open_ms = ms(t);
    let calc_ms = warm(&mut s);
    let opened = values(&s);

    let mut steps = Vec::new();
    let mut failures = 0;
    for step in flow["steps"].as_array().expect("steps") {
        let name = step["name"].as_str().unwrap_or("?");
        let cmd = step["cmd"].as_str().expect("cmd");
        let want_err = step["expect"] == "err";
        let t = Instant::now();
        let result = resolve(&s, step.get("args").unwrap_or(&Value::Null))
            .and_then(|a| s.apply_raw(cmd, a).map_err(|e| e.to_string()));
        let elapsed = ms(t);
        let ok = result.is_ok() != want_err;
        if !ok {
            failures += 1;
        }
        steps.push(
            json!({ "name": name, "cmd": cmd, "ok": ok, "ms": elapsed, "error": result.err() }),
        );
    }
    let edited = values(&s);

    let t = Instant::now();
    let saved = match s.save_settled(&bytes) {
        Ok(b) => b,
        Err(e) => {
            println!(
                "{}",
                json!({ "fatal": format!("save: {e}"), "steps": steps })
            );
            process::exit(1);
        }
    };
    let save_ms = ms(t);
    fs::write(&args[2], &saved).expect("write out");
    let mut vals = Map::new();
    for (k, v) in &edited {
        vals.insert(k.clone(), v.clone());
    }
    fs::write(
        &args[3],
        serde_json::to_string(&Value::Object(vals)).unwrap(),
    )
    .expect("values");

    let t = Instant::now();
    let reopen = EditorSession::open(&saved);
    let reopen_ms = ms(t);
    let (reopen_calc_ms, diffs) = match reopen {
        Ok(mut again) => {
            let c = warm(&mut again);
            let back = values(&again);
            let mut d = Vec::new();
            for (k, v) in &edited {
                match back.get(k) {
                    None => d.push(format!("{k}: formula gone after reopen")),
                    Some(w) if !same(v, w) => d.push(format!("{k}: {v} edited, {w} reopened")),
                    _ => {}
                }
            }
            for k in back.keys().filter(|k| !edited.contains_key(*k)) {
                d.push(format!("{k}: new formula after reopen"));
            }
            (c, d)
        }
        Err(e) => (0.0, vec![format!("reopen failed: {e}")]),
    };
    let errors: Vec<String> = edited
        .iter()
        .filter_map(|(k, v)| error_of(v).map(|e| format!("{k} = {e}")))
        .collect();
    let opened_errors = opened.values().filter(|v| error_of(v).is_some()).count();
    let report = json!({
        "input": args[0],
        "formulas": edited.len(),
        "openMs": open_ms,
        "firstCalcMs": calc_ms,
        "errorCellsAtOpen": opened_errors,
        "steps": steps,
        "stepFailures": failures,
        "errorCellsAfterEdits": errors,
        "saveMs": save_ms,
        "reopenMs": reopen_ms,
        "reopenCalcMs": reopen_calc_ms,
        "roundTripDiffs": diffs,
        "outputBytes": saved.len(),
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
