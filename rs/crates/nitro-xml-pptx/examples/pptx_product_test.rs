// SPDX-License-Identifier: MIT
//! Product test driver: open a real-world deck, run a deck builder's edit flow, save, reopen and check.
//!
//! ```text
//! pptx_product_test <in.pptx> <flow.json> <out.pptx>
//! ```
//!
//! `flow.json` is `{ "steps": [ { "name", "slide"?, "select"?, "cmd", "args"?, "expect"? } ] }`:
//! - `slide`: make this slide current first (0-based; negative counts from the end).
//! - `select`: `{ "text": "..." }` (first shape whose text contains it), `{ "name": "..." }`,
//!   `{ "type": "chart" | "table" | "picture" | "shape" | ..., "nth": 0 }`, or `"none"`. The id is
//!   substituted for `"$id"` anywhere in `args`; `"$slide"` becomes the current slide index.
//! - `expect`: `"ok"` (default) or `"err"` (a refusal is the right answer).
//!
//! Prints one JSON report: per-step result and time, open / paint-all / save / reopen times, and every
//! difference between the edited model and the model reopened from the saved file (element count, type,
//! text, notes per slide), plus a second untouched save of the reopened file.
use std::fs;
use std::process;
use std::time::Instant;

use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::render::{
    paint_slide_frame, SlidePaintViewport, SpAutofitPaintState, StringIntern,
};
use nitro_xml_pptx::Presentation;
use nitro_xml_render::measure::{MeasureBatch, OutlineBatch};
use nitro_xml_render::{CommandBuffer, LayoutReadBatch};
use serde_json::{json, Value};

#[derive(Default)]
struct Intern(std::collections::HashMap<String, u32>);

impl StringIntern for Intern {
    fn intern(&mut self, s: &str) -> u32 {
        let n = self.0.len() as u32;
        *self.0.entry(s.to_owned()).or_insert(n)
    }
}

fn ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0
}

/// Parse every slide and paint each one at 1280x720, as the viewer does on open and on scroll.
fn paint_all(bytes: &[u8]) -> Result<Value, String> {
    let t = Instant::now();
    let mut pres = Presentation::open(bytes).map_err(|e| format!("open: {e}"))?;
    let open_ms = ms(t);
    let count = pres.slide_count();
    let t = Instant::now();
    let mut first_ms = 0.0;
    let mut commands = 0usize;
    let mut errors = Vec::new();
    let mut intern = Intern::default();
    let mut autofit = SpAutofitPaintState::default();
    for i in 0..count {
        let mut buffer = CommandBuffer::new();
        let mut measure = MeasureBatch::default();
        let mut outline = OutlineBatch::default();
        let mut reads = LayoutReadBatch::default();
        let viewport = SlidePaintViewport {
            slide_index: i,
            scale: 0.0,
            viewport_w: 1280,
            viewport_h: 720,
            ..SlidePaintViewport::default()
        };
        match paint_slide_frame(
            &mut buffer,
            &mut intern,
            &mut measure,
            &mut outline,
            &mut reads,
            &mut pres,
            &mut autofit,
            &viewport,
        ) {
            Ok(_) => commands += buffer.as_slice().len(),
            Err(e) => errors.push(format!("slide {}: {e}", i + 1)),
        }
        if i == 0 {
            first_ms = ms(t);
        }
    }
    Ok(json!({
        "slides": count,
        "openMs": open_ms,
        "firstSlidePaintMs": first_ms,
        "paintAllMs": ms(t),
        "commandBytes": commands,
        "errors": errors,
    }))
}

fn slide_summary(ed: &PptxEditor) -> Vec<Value> {
    ed.session
        .host
        .slides
        .iter()
        .map(|s| {
            let els: Vec<Value> = s
                .elements
                .iter()
                .map(|e| {
                    json!([
                        e.type_,
                        e.text.clone().unwrap_or_default().trim_end().to_owned()
                    ])
                })
                .collect();
            json!({ "elements": els, "notes": s.notes.clone().unwrap_or_default().trim_end() })
        })
        .collect()
}

fn diff(a: &[Value], b: &[Value]) -> Vec<String> {
    let mut out = Vec::new();
    if a.len() != b.len() {
        out.push(format!(
            "slide count {} edited, {} reopened",
            a.len(),
            b.len()
        ));
    }
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if x["notes"] != y["notes"] {
            out.push(format!(
                "slide {}: notes {} -> {}",
                i + 1,
                x["notes"],
                y["notes"]
            ));
        }
        let (xe, ye) = (
            x["elements"].as_array().unwrap(),
            y["elements"].as_array().unwrap(),
        );
        if xe.len() != ye.len() {
            out.push(format!(
                "slide {}: {} elements edited, {} reopened",
                i + 1,
                xe.len(),
                ye.len()
            ));
        }
        for (j, (p, q)) in xe.iter().zip(ye).enumerate() {
            if p != q {
                out.push(format!("slide {} element {}: {} -> {}", i + 1, j, p, q));
            }
        }
    }
    out
}

fn resolve_slide(ed: &PptxEditor, v: &Value) -> Option<u32> {
    let n = v.as_i64()?;
    let count = ed.slide_count() as i64;
    Some(if n < 0 { count + n } else { n } as u32)
}

fn select(ed: &PptxEditor, slide: usize, sel: &Value) -> Result<Option<String>, String> {
    if sel.is_null() || sel == "none" {
        return Ok(None);
    }
    let els = &ed
        .session
        .host
        .slides
        .get(slide)
        .ok_or("no such slide")?
        .elements;
    let nth = sel.get("nth").and_then(Value::as_u64).unwrap_or(0) as usize;
    let found = if let Some(t) = sel.get("text").and_then(Value::as_str) {
        els.iter()
            .filter(|e| e.text.as_deref().is_some_and(|x| x.contains(t)))
            .nth(nth)
    } else if let Some(n) = sel.get("name").and_then(Value::as_str) {
        els.iter()
            .filter(|e| e.name.as_deref().or(e.orig_name.as_deref()) == Some(n))
            .nth(nth)
    } else if let Some(ty) = sel.get("type").and_then(Value::as_str) {
        els.iter().filter(|e| e.type_ == ty).nth(nth)
    } else {
        return Err(format!("bad select {sel}"));
    };
    found
        .map(|e| Some(e.id.clone()))
        .ok_or_else(|| format!("nothing matches {sel} on slide {}", slide + 1))
}

fn substitute(v: &Value, id: Option<&str>, slide: u32) -> Value {
    match v {
        Value::String(s) if s == "$id" => id.map_or(Value::Null, |i| json!(i)),
        Value::String(s) if s == "$slide" => json!(slide),
        Value::Array(a) => Value::Array(a.iter().map(|x| substitute(x, id, slide)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), substitute(x, id, slide)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 3 {
        eprintln!("usage: pptx_product_test <in.pptx> <flow.json> <out.pptx>");
        process::exit(2);
    }
    let bytes = fs::read(&args[0]).unwrap_or_else(|e| {
        eprintln!("read {}: {e}", args[0]);
        process::exit(1);
    });
    let flow: Value =
        serde_json::from_str(&fs::read_to_string(&args[1]).expect("flow")).expect("flow json");

    let view_original = paint_all(&bytes);

    let t = Instant::now();
    let mut ed = match PptxEditor::open(&bytes) {
        Ok(ed) => ed,
        Err(e) => {
            println!("{}", json!({ "fatal": format!("editor open: {e}") }));
            process::exit(1);
        }
    };
    let editor_open_ms = ms(t);

    let mut steps = Vec::new();
    let mut failures = 0;
    for step in flow["steps"].as_array().expect("steps") {
        let name = step["name"].as_str().unwrap_or("?");
        let cmd = step["cmd"].as_str().expect("cmd");
        let want_err = step["expect"] == "err";
        let t = Instant::now();
        let result = (|| -> Result<(), String> {
            if let Some(s) = step.get("slide").and_then(|v| resolve_slide(&ed, v)) {
                ed.set_slide(s).map_err(|e| format!("set_slide {s}: {e}"))?;
            }
            let slide = ed.selection.slide_index;
            let id = match step.get("select") {
                Some(sel) => select(&ed, slide as usize, sel)?,
                None => None,
            };
            if let Some(id) = &id {
                ed.select_elements([id.clone()]);
            }
            let args = substitute(
                step.get("args").unwrap_or(&Value::Null),
                id.as_deref(),
                slide as u32,
            );
            ed.dispatch_command(cmd, &args).map_err(|e| e.to_string())
        })();
        let elapsed = ms(t);
        let ok = result.is_ok() != want_err;
        if !ok {
            failures += 1;
        }
        steps.push(json!({
            "name": name,
            "cmd": cmd,
            "ok": ok,
            "ms": elapsed,
            "error": result.err(),
        }));
    }

    let edited = slide_summary(&ed);
    let t = Instant::now();
    let saved = match ed.save() {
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

    let t = Instant::now();
    let reopened = PptxEditor::open(&saved);
    let reopen_ms = ms(t);
    let (round_trip, resave) = match reopened {
        Ok(mut again) => {
            let d = diff(&edited, &slide_summary(&again));
            let t = Instant::now();
            let resave = match again.save() {
                Ok(b) => {
                    let save2 = ms(t);
                    match PptxEditor::open(&b) {
                        Ok(third) => json!({
                            "ms": save2,
                            "bytes": b.len(),
                            "diffs": diff(&slide_summary(&again), &slide_summary(&third)),
                        }),
                        Err(e) => json!({ "error": format!("reopen after resave: {e}") }),
                    }
                }
                Err(e) => json!({ "error": format!("resave: {e}") }),
            };
            (json!(d), resave)
        }
        Err(e) => (json!([format!("reopen failed: {e}")]), Value::Null),
    };

    let report = json!({
        "input": args[0],
        "output": args[2],
        "inputBytes": bytes.len(),
        "outputBytes": saved.len(),
        "editorOpenMs": editor_open_ms,
        "viewOriginal": view_original.unwrap_or_else(|e| json!({ "error": e })),
        "viewSaved": paint_all(&saved).unwrap_or_else(|e| json!({ "error": e })),
        "steps": steps,
        "stepFailures": failures,
        "saveMs": save_ms,
        "reopenMs": reopen_ms,
        "roundTripDiffs": round_trip,
        "resave": resave,
    });
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}
