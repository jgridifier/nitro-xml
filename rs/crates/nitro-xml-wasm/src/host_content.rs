// SPDX-License-Identifier: MIT
//! `getContent()` for docx and pptx (#630): the parsed model as plain JSON (`schema: 1`).
//! Read-only: builds a fresh value from the model, never edits, repaints or marks dirty.

use crate::docx::{nav_heading_level, paragraph_plain};
use crate::pptx::PptxState;
use nitro_xml_pptx::render::copy_text;
use serde_json::{json, Value};

/// Blocks (docx) or slides (pptx) returned when the host passes no `limit`.
pub(crate) const DEFAULT_LIMIT: usize = 10_000;

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

/// Plain text of a table cell: its paragraphs, then any nested table, joined by `\n`.
fn cell_text(cell: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(paras) = cell.get("paragraphs").and_then(|v| v.as_array()) {
        parts.extend(paras.iter().map(paragraph_plain));
    }
    if let Some(nested) = cell.get("nestedTables").and_then(|v| v.as_array()) {
        for t in nested {
            for row in t
                .get("rows")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
            {
                let cells = row.as_array().into_iter().flatten().map(cell_text);
                parts.push(cells.collect::<Vec<_>>().join("\t"));
            }
        }
    }
    parts.join("\n")
}

/// First value `pick` finds on the paragraph's style or the styles it is based on.
fn from_style_chain<T>(
    block: &Value,
    styles: Option<&Value>,
    pick: impl Fn(&Value) -> Option<T>,
) -> Option<T> {
    let all = styles?;
    let mut id = block.get("style").and_then(|v| v.as_str());
    // A cyclic `basedOn` would loop forever; the chain is never longer than the style count.
    for _ in 0..all.as_object().map_or(0, |m| m.len()) {
        let style = all.get(id?)?;
        if let Some(found) = pick(style) {
            return Some(found);
        }
        id = style.get("basedOn").and_then(|v| v.as_str());
    }
    None
}

/// Heading level of a top-level paragraph: its style name, else an `outlineLevel` (0-based)
/// set directly or by its style.
fn heading_level(block: &Value, styles: Option<&Value>) -> Option<i64> {
    nav_heading_level(str_of(block, "style")).or_else(|| {
        block
            .get("outlineLevel")
            .and_then(|v| v.as_i64())
            .or_else(|| {
                from_style_chain(block, styles, |s| {
                    s.pointer("/formatting/outlineLevel")?.as_i64()
                })
            })
            .filter(|n| (0..9).contains(n))
            .map(|n| n + 1)
    })
}

/// List nesting level (0-based) from direct numbering or the paragraph style; `None` outside lists.
fn list_level(block: &Value, styles: Option<&Value>) -> Option<i64> {
    block
        .pointer("/numbering/level")
        .and_then(|v| v.as_i64())
        .or_else(|| from_style_chain(block, styles, |s| s.pointer("/numbering/level")?.as_i64()))
}

/// docx `getContent()` from the body `blocks`: title, heading outline (complete) and the typed
/// block list (paragraph / table / image), paged by `offset` and `limit`. Block ids are the
/// viewer ids `getSelection()` and the DOM `data-bid` use.
/// Run properties `getContent({ formatting: true })` reports, as the docx model names them.
const RUN_FORMAT_KEYS: &[&str] = &[
    "bold",
    "italic",
    "underline",
    "strike",
    "fontSize",
    "color",
    "highlight",
    "fontFamily",
    "verticalAlign",
];

/// Text runs of a paragraph with their direct formatting (style-inherited formatting is not
/// resolved), for previews and agents that need to see bold or colour, not just text.
fn paragraph_runs(block: &Value) -> Vec<Value> {
    block
        .get("runs")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let text = r.get("text").and_then(|t| t.as_str())?;
            let mut out = serde_json::Map::new();
            out.insert("text".into(), json!(text));
            for k in RUN_FORMAT_KEYS {
                if let Some(v) = r.get(*k).filter(|v| !v.is_null()) {
                    out.insert((*k).into(), v.clone());
                }
            }
            Some(Value::Object(out))
        })
        .collect()
}

pub(crate) fn docx_content(
    blocks: &[Value],
    styles: Option<&Value>,
    offset: usize,
    limit: usize,
    formatting: bool,
) -> Value {
    let mut outline = Vec::new();
    let mut title: Option<String> = None;
    let mut out = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        let id = str_of(block, "id");
        match str_of(block, "type") {
            "paragraph" => {
                let text = paragraph_plain(block);
                if let Some(level) = heading_level(block, styles) {
                    if level == 0 && title.is_none() {
                        title = Some(text.clone());
                    }
                    outline.push(
                        json!({ "id": id, "level": level, "text": text, "block": out.len() }),
                    );
                }
                // `index` is the `blockIndex` that applyEdit takes, so an agent can address a block by id.
                let mut p = json!({ "type": "paragraph", "id": id, "index": index, "text": text });
                // Stable across saves, reloads and other people's edits (#698); `applyEdit`
                // takes it in place of `blockIndex`.
                if let Some(pid) = block.get("paraId").and_then(|v| v.as_str()) {
                    p["paraId"] = json!(pid);
                }
                if let Some(s) = block.get("style").and_then(|v| v.as_str()) {
                    p["style"] = json!(s);
                }
                if let Some(l) = list_level(block, styles) {
                    p["listLevel"] = json!(l);
                }
                if formatting {
                    if let Some(a) = block.get("align").filter(|v| !v.is_null()) {
                        p["align"] = a.clone();
                    }
                    p["runs"] = json!(paragraph_runs(block));
                }
                out.push(p);
                let runs = block.get("runs").and_then(|v| v.as_array());
                for (k, img) in runs
                    .into_iter()
                    .flatten()
                    .filter_map(|r| r.get("image"))
                    .enumerate()
                {
                    out.push(json!({
                        "type": "image",
                        "id": format!("{id}-img{k}"),
                        "paragraphId": id,
                        "alt": img.get("altText").and_then(|v| v.as_str()).unwrap_or(""),
                    }));
                }
            }
            "table" => {
                let rows: Vec<Value> = block
                    .get("rows")
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                    .map(|row| {
                        json!(row
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(cell_text)
                            .collect::<Vec<_>>())
                    })
                    .collect();
                out.push(json!({ "type": "table", "id": id, "index": index, "rows": rows }));
            }
            _ => {}
        }
    }
    // Outline entries keep `block`, the index into the full block list, so they stay valid
    // across pages.
    let total = out.len();
    let page: Vec<Value> = out.into_iter().skip(offset).take(limit).collect();
    let truncated = offset + page.len() < total;
    let mut v = json!({
        "schema": 1,
        "format": "docx",
        "title": title,
        "outline": outline,
        "blocks": page,
        "blockCount": total,
        "truncated": truncated,
    });
    if truncated {
        v["nextOffset"] = json!(offset + page.len());
    }
    v
}

/// pptx `getContent()`: per slide, the title, every top-level shape in z-order (document order)
/// with its shape id, name, type, frame in slide px and text (empty for a picture), and the
/// speaker notes. Slides are paged by `offset` and `limit`.
pub(crate) fn pptx_content(
    p: &mut PptxState,
    offset: usize,
    limit: usize,
    formatting: bool,
) -> Result<Value, String> {
    let total = p.pres.slide_count();
    let end = total.min(offset.saturating_add(limit));
    let mut slides = Vec::new();
    for index in offset.min(total)..end {
        let slide = p
            .pres
            .slide(index)
            .map_err(|e| format!("slide {} could not be read: {e}", index + 1))?;
        let mut title: Option<String> = None;
        let mut shapes = Vec::new();
        for el in &slide.elements {
            // Every top-level shape is listed, text or not: a picture, table or line has no text
            // but is still on the slide (#1220).
            let text = copy_text(slide, std::slice::from_ref(&el.id));
            let is_title = matches!(el.placeholder_type.as_deref(), Some("title" | "ctrTitle"));
            if is_title && title.is_none() {
                title = Some(text.clone());
            }
            let mut shape = json!({
                "id": el.id,
                "name": el.name,
                "type": el.type_,
                "frame": { "x": el.x, "y": el.y, "width": el.width, "height": el.height },
                "title": is_title,
                "text": text,
            });
            if formatting {
                // As painted: inherited run properties resolved, colours as `#RRGGBB`, sizes in pt.
                if let Some(c) = &el.fill_color {
                    shape["fill"] = json!(c);
                } else if el.fill_mode.as_deref() == Some("none") {
                    shape["fill"] = Value::Null;
                }
                if let Some(c) = &el.stroke_color {
                    shape["line"] = json!({ "color": c, "width": el.stroke_width_px });
                }
                let paragraphs: Vec<Value> = el
                    .text_paint_paragraphs
                    .iter()
                    .flatten()
                    .map(|para| {
                        let runs: Vec<Value> = para
                            .runs
                            .iter()
                            .filter(|r| !r.line_break)
                            .map(|r| {
                                let mut m = serde_json::Map::new();
                                m.insert("text".into(), json!(r.text));
                                let mut put = |k: &str, v: Option<Value>| {
                                    if let Some(v) = v {
                                        m.insert(k.into(), v);
                                    }
                                };
                                put("bold", r.run_font_bold.map(Value::from));
                                put("italic", r.run_font_italic.map(Value::from));
                                put("underline", r.underline.then_some(Value::from(true)));
                                put("strike", r.strikethrough.then_some(Value::from(true)));
                                put(
                                    "fontSize",
                                    r.run_font_size_px
                                        .map(|px| json!((px * 0.75 * 100.0).round() / 100.0)),
                                );
                                put("fontFamily", r.run_font_family.clone().map(Value::from));
                                put("color", r.run_text_color.clone().map(Value::from));
                                Value::Object(m)
                            })
                            .collect();
                        let mut pj = json!({ "runs": runs });
                        if let Some(a) = para.align {
                            pj["align"] = json!(a.as_css());
                        }
                        pj
                    })
                    .collect();
                if !paragraphs.is_empty() {
                    shape["paragraphs"] = json!(paragraphs);
                }
            }
            shapes.push(shape);
        }
        slides.push(json!({
            "index": index,
            "title": title,
            "shapes": shapes,
            "notes": slide.notes_text,
        }));
    }
    let truncated = end < total;
    let mut v = json!({
        "schema": 1,
        "format": "pptx",
        "title": slides.first().and_then(|s| s.get("title")).cloned().unwrap_or(Value::Null),
        "slideCount": total,
        "slides": slides,
        "truncated": truncated,
    });
    if truncated {
        v["nextOffset"] = json!(end);
    }
    Ok(v)
}
