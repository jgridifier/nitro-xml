// SPDX-License-Identifier: MIT
//! Product test through the viewer's own entry points: open a real file, make a person's edits the way the
//! loader sends them (`editorKey` per typed character, `shellAction`, `applyEdit`), run the frame after each
//! (`prepareFrame` + `takeFrameCommands`, the loader's tick), time every step, save, reopen and compare.
//!
//! ```text
//! product_session <in.docx|xlsx|pptx> <flow.json> <out-file>
//! ```
//!
//! `flow.json` is `{ "steps": [ step, ... ] }`. A step has a `name` and one of:
//! - `"caret": { "find": "text", "nth": 0, "at": "start" | "end" | <chars after the match start> }` (Word): put
//!   the caret in the paragraph holding the text, as a click does (`docx-caret`).
//! - `"select": { "find": "text", "nth": 0 }` (Word): select the matched text; `$sel` in a later `action` arg
//!   becomes `bid:before:total:bid:before:total`, `$caret` the caret at its start.
//! - `"type": "text"`: one `editorKey` per character (`\n` is Enter), each followed by the tick. The report has the
//!   median, p95 and worst key.
//! - `"key": "Backspace"` with optional `"ctrl"`, `"shift"`, `"repeat": n`.
//! - `"action": "op", "arg": "..." | {..}`: `shellAction(op, arg)` (an object arg is sent as JSON).
//! - `"edit": { applyEdit spec }`.
//! - `"expect": "err"` when a refusal is the right answer; `"gap": "why"` for a known missing feature (reported,
//!   not failed).
//!
//! Prints one JSON report: open and first-frame times, every step (ok, ms, error), the save, and the reopened
//! document's content compared with the edited one (`host-content`).
use std::panic::{self, AssertUnwindSafe};
use std::time::Instant;

use nitro_xml_wasm::Handle;
use serde_json::{json, Value};

fn ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 1e4).round() / 10.0
}

/// Run `f`, turning a panic (a JsValue error on a native build panics) into an error string.
fn guard<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    panic::catch_unwind(AssertUnwindSafe(f)).map_err(|p| {
        p.downcast_ref::<String>()
            .cloned()
            .or_else(|| p.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_else(|| "panic".into())
    })
}

fn tick(h: &mut Handle) -> usize {
    h.prepare_frame();
    h.take_frame_commands().len()
}

fn content(h: &mut Handle) -> Value {
    guard(|| h.shell_action("host-content", r#"{"limit":100000}"#).ok())
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null)
}

/// Every paragraph (and table cell paragraph) as `(view block id, text)`, in document order.
fn paragraphs(c: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let blocks = c
        .get("blocks")
        .or_else(|| c.get("content"))
        .and_then(|b| b.as_array());
    for b in blocks.into_iter().flatten() {
        if b["type"] == "paragraph" {
            out.push((
                b["id"].as_str().unwrap_or("").to_owned(),
                b["text"].as_str().unwrap_or("").to_owned(),
            ));
        }
    }
    out
}

/// `(block id, char start, char end, char total)` of the `nth` match of `find`.
fn locate(h: &mut Handle, find: &str, nth: usize) -> Option<(String, usize, usize, usize)> {
    let c = content(h);
    let mut seen = 0;
    for (id, text) in paragraphs(&c) {
        let mut from = 0;
        while let Some(at) = text[from..].find(find) {
            let byte = from + at;
            if seen == nth {
                let start = text[..byte].chars().count();
                let len = find.chars().count();
                return Some((id, start, start + len, text.chars().count()));
            }
            seen += 1;
            from = byte + find.len().max(1);
        }
    }
    None
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn key(h: &mut Handle, k: &str, ctrl: bool, shift: bool) -> Result<String, String> {
    guard(|| h.editor_key(k, ctrl, false, false, shift, false))?
        .map_err(|_| format!("editorKey {k} failed"))
}

fn main() {
    panic::set_hook(Box::new(|_| {}));
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: product_session <in> <flow.json> <out>");
        std::process::exit(2);
    }
    let bytes = std::fs::read(&args[1]).expect("read input");
    let flow: Value = serde_json::from_str(&std::fs::read_to_string(&args[2]).expect("read flow"))
        .expect("flow json");
    let name = std::path::Path::new(&args[1])
        .file_name()
        .unwrap()
        .to_string_lossy()
        .to_string();

    let t = Instant::now();
    let mut h = Handle::new(bytes.clone());
    if guard(|| h.open_document(&name).is_ok()) != Ok(true) {
        println!("{}", json!({ "file": name, "error": "open failed" }));
        std::process::exit(1);
    }
    let open_ms = ms(t);
    let t = Instant::now();
    let first_frame_bytes = tick(&mut h);
    let first_frame_ms = ms(t);
    let t = Instant::now();
    h.load_editor_chrome();
    h.set_read_only(false);
    tick(&mut h);
    let edit_ready_ms = ms(t);
    // The loader builds the calculation engine in idle slices after the open (calc-warm.js).
    let t = Instant::now();
    while guard(|| h.warm_calc(8.0).ok())
        .ok()
        .flatten()
        .is_some_and(|p| p >= 0)
    {}
    let warm_ms = ms(t);

    let mut steps = Vec::new();
    let mut sel = String::new();
    let mut caret = String::new();
    let mut failures = 0;
    for step in flow["steps"].as_array().into_iter().flatten() {
        let label = step["name"].as_str().unwrap_or("").to_owned();
        let expect_err = step["expect"] == "err";
        let gap = step.get("gap").and_then(|g| g.as_str());
        let mut times = Vec::new();
        let mut frame_ms = Vec::new();
        let t = Instant::now();
        let result: Result<String, String> = (|| {
            if let Some(img) = step
                .get("caret")
                .and_then(|c| c.get("image"))
                .and_then(|i| i.as_u64())
            {
                // The paragraph that holds the nth picture: click just after it.
                let c = content(&mut h);
                let pid = c["blocks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|b| b["type"] == "image")
                    .nth(img as usize)
                    .and_then(|b| b["paragraphId"].as_str())
                    .ok_or("no such picture")?
                    .to_owned();
                let total = paragraphs(&c)
                    .into_iter()
                    .find(|(id, _)| *id == pid)
                    .map_or(0, |(_, t)| t.chars().count());
                caret = format!("{pid}:{total}:{total}");
                return guard(|| h.shell_action("docx-caret", &caret))?
                    .map_err(|_| "docx-caret failed".into());
            }
            if let Some(t) = step
                .get("caret")
                .and_then(|c| c.get("table"))
                .and_then(|t| t.as_u64())
            {
                // Word: click at the end of a table cell's first paragraph.
                let c = &step["caret"];
                let all = content(&mut h);
                let table = all["blocks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|b| b["type"] == "table")
                    .nth(t as usize)
                    .cloned()
                    .ok_or("no such table")?;
                let row = match c["row"].as_i64().unwrap_or(0) {
                    r if r < 0 => table["rows"].as_array().map_or(0, |a| a.len() as i64 + r),
                    r => r,
                };
                let col = c["col"].as_u64().unwrap_or(0);
                let text = table["rows"][row as usize][col as usize]
                    .as_str()
                    .unwrap_or("")
                    .to_owned();
                let total = text.chars().count();
                caret = format!(
                    "{}-r{row}c{col}p0:{total}:{total}",
                    table["id"].as_str().unwrap_or("")
                );
                return guard(|| h.shell_action("docx-caret", &caret))?
                    .map_err(|_| "docx-caret failed".into());
            }
            if let Some(c) = step.get("shapeCaret") {
                // PowerPoint: go to the slide, click into the shape whose text holds `find`.
                let slide = c["slide"].as_u64().unwrap_or(0) as usize;
                let find = c["find"].as_str().unwrap_or("");
                guard(|| h.shell_action("sheet", &slide.to_string()))?
                    .map_err(|_| "go to slide failed")?;
                tick(&mut h);
                let all = content(&mut h);
                let shape = all["slides"]
                    .as_array()
                    .and_then(|s| {
                        s.iter()
                            .find(|x| x["index"].as_u64() == Some(slide as u64))
                            .or_else(|| s.get(slide))
                    })
                    .and_then(|s| s["shapes"].as_array())
                    .and_then(|shapes| {
                        shapes
                            .iter()
                            .find(|x| x["text"].as_str().is_some_and(|t| t.contains(find)))
                    })
                    .cloned()
                    .ok_or_else(|| format!("no shape with {find:?} on slide {slide}"))?;
                let text = shape["text"].as_str().unwrap_or("");
                let at = match &c["at"] {
                    Value::String(s) if s == "start" => {
                        text.find(find).map_or(0, |b| text[..b].chars().count())
                    }
                    _ => text
                        .find(find)
                        .map_or(0, |b| text[..b + find.len()].chars().count()),
                };
                let id = shape["id"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| shape["id"].to_string());
                // A click into a shape's text: select it, enter text editing, place the caret.
                guard(|| h.shell_action("select", &id))?.map_err(|_| "select shape failed")?;
                guard(|| h.shell_action("pptx-mode", "edit"))?.map_err(|_| "pptx-mode failed")?;
                return guard(|| h.shell_action("pptx-caret", &format!("{id}:{at}")))?
                    .map_err(|_| "pptx-caret failed".into());
            }
            if let Some(cell) = step.get("cell").and_then(|c| c.as_str()) {
                // Excel: click a cell (`Sheet!A1` or `A1`): the sheet tab first, then the cell.
                let (sheet, at) = match cell.rsplit_once('!') {
                    Some((s, a)) => (Some(s.trim_matches('\'').to_owned()), a.to_owned()),
                    None => (None, cell.to_owned()),
                };
                if let Some(sheet) = sheet {
                    let all = content(&mut h);
                    let index = all["sheets"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .position(|s| s["name"].as_str() == Some(sheet.as_str()))
                        .ok_or_else(|| format!("no sheet {sheet}"))?;
                    guard(|| h.shell_action("sheet", &index.to_string()))?
                        .map_err(|_| "sheet tab failed")?;
                    tick(&mut h);
                }
                return guard(|| h.shell_action("select", &at))?
                    .map_err(|_| "select failed".into());
            }
            if let Some(c) = step.get("caret") {
                let find = c["find"].as_str().unwrap_or("");
                let (id, start, end, total) =
                    locate(&mut h, find, c["nth"].as_u64().unwrap_or(0) as usize)
                        .ok_or_else(|| format!("text not found: {find}"))?;
                let at = match &c["at"] {
                    Value::Number(n) => start + n.as_u64().unwrap_or(0) as usize,
                    Value::String(s) if s == "start" => start,
                    _ => end,
                };
                caret = format!("{id}:{at}:{total}");
                return guard(|| h.shell_action("docx-caret", &caret))?
                    .map_err(|_| "docx-caret failed".into());
            }
            if let Some(s) = step.get("select") {
                let find = s["find"].as_str().unwrap_or("");
                let (id, start, end, total) =
                    locate(&mut h, find, s["nth"].as_u64().unwrap_or(0) as usize)
                        .ok_or_else(|| format!("text not found: {find}"))?;
                sel = format!("{id}:{start}:{total}:{id}:{end}:{total}");
                caret = format!("{id}:{start}:{total}");
                return guard(|| h.shell_action("docx-caret", &caret))?
                    .map_err(|_| "docx-caret failed".into());
            }
            if let Some(text) = step.get("type").and_then(|t| t.as_str()) {
                let mut last = String::new();
                for ch in text.chars() {
                    let k = if ch == '\n' {
                        "Enter".to_owned()
                    } else {
                        ch.to_string()
                    };
                    let t = Instant::now();
                    last = key(&mut h, &k, false, false)?;
                    let f = Instant::now();
                    tick(&mut h);
                    frame_ms.push(ms(f));
                    times.push(ms(t));
                }
                return Ok(last);
            }
            if let Some(k) = step.get("key").and_then(|k| k.as_str()) {
                let mut last = String::new();
                for _ in 0..step["repeat"].as_u64().unwrap_or(1) {
                    let t = Instant::now();
                    last = key(&mut h, k, step["ctrl"] == true, step["shift"] == true)?;
                    tick(&mut h);
                    times.push(ms(t));
                }
                return Ok(last);
            }
            if let Some(op) = step.get("action").and_then(|o| o.as_str()) {
                let arg = match &step["arg"] {
                    Value::String(s) => s.clone(),
                    Value::Null => String::new(),
                    v => v.to_string(),
                }
                .replace("$sel", &sel)
                .replace("$caret", &caret);
                let r = guard(|| h.shell_action(op, &arg))?
                    .map_err(|_| format!("shellAction {op} failed"));
                tick(&mut h);
                return r;
            }
            if let Some(spec) = step.get("edit") {
                let spec = spec.to_string().replace("$sel", &sel);
                let r = guard(|| h.apply_edit(&spec))?.map_err(|_| "applyEdit failed".to_owned());
                tick(&mut h);
                return r;
            }
            Err("step has no action".into())
        })();
        let total = ms(t);
        let ok = result.is_ok() != expect_err;
        if !ok && gap.is_none() {
            failures += 1;
        }
        let mut row = json!({ "name": label, "ok": ok, "ms": total });
        if let Some(g) = gap {
            row["gap"] = json!(g);
        }
        if let Err(e) = &result {
            row["error"] = json!(e);
        } else if let Ok(r) = &result {
            // Refusals travel in the result (`pe`), not as failures: show them.
            if std::env::var("PT_VERBOSE").is_ok() {
                row["result"] = json!(r.chars().take(400).collect::<String>());
            }
            if let Ok(v) = serde_json::from_str::<Value>(r) {
                if let Some(pe) = v.get("pe") {
                    row["refusal"] = pe.clone();
                }
            }
        }
        if !times.is_empty() {
            let n = times.len();
            let worst = times.iter().cloned().fold(0.0, f64::max);
            row["keys"] = json!({
                "n": n,
                "medianMs": pct(&mut times.clone(), 0.5),
                "p95Ms": pct(&mut times.clone(), 0.95),
                "worstMs": worst,
                "frameMedianMs": pct(&mut frame_ms, 0.5),
            });
        }
        steps.push(row);
    }

    let edited = content(&mut h);
    let t = Instant::now();
    let saved = guard(|| h.save_document().ok()).ok().flatten();
    let save_ms = ms(t);
    let mut report = json!({
        "file": name,
        "bytes": bytes.len(),
        "openMs": open_ms,
        "firstFrameMs": first_frame_ms,
        "firstFrameBytes": first_frame_bytes,
        "editReadyMs": edit_ready_ms,
        "calcWarmMs": warm_ms,
        "steps": steps,
        "failures": failures,
        "saveMs": save_ms,
    });
    let Some(saved) = saved else {
        report["saveError"] = json!("save failed");
        println!("{report}");
        std::process::exit(1);
    };
    std::fs::write(&args[3], &saved).expect("write output");
    report["savedBytes"] = json!(saved.len());
    let mut again = Handle::new(saved);
    let t = Instant::now();
    if guard(|| again.open_document(&name).is_ok()) != Ok(true) {
        report["reopenError"] = json!("reopen failed");
        println!("{report}");
        std::process::exit(1);
    }
    report["reopenMs"] = json!(ms(t));
    tick(&mut again);
    let reopened = content(&mut again);
    let (a, b) = (paragraphs(&edited), paragraphs(&reopened));
    let mut diffs = Vec::new();
    if a.len() != b.len() {
        diffs.push(format!("paragraph count {} -> {}", a.len(), b.len()));
    }
    for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
        if x.1 != y.1 && diffs.len() < 20 {
            diffs.push(format!("paragraph {i}: {:?} -> {:?}", x.1, y.1));
        }
    }
    if a.is_empty() && edited != reopened && edited.is_object() {
        // xlsx / pptx: compare the whole content read.
        let (sa, sb) = (edited.to_string(), reopened.to_string());
        if sa != sb {
            diffs.push(format!(
                "content differs ({} vs {} bytes)",
                sa.len(),
                sb.len()
            ));
        }
    }
    report["roundTripDiffs"] = json!(diffs);
    println!("{report}");
    if failures > 0 || !report["roundTripDiffs"].as_array().unwrap().is_empty() {
        std::process::exit(1);
    }
}
