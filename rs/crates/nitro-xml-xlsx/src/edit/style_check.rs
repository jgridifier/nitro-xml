// SPDX-License-Identifier: MIT
//! Parse-before-mutate check of a [`StylePatch`]: a value Excel cannot store is refused with the property and the
//! values it takes, before any cell or style table changes. `null` always clears a property.

use serde_json::{Map, Value};

use super::style_patch::StylePatch;
use crate::model::Fill;

const H_ALIGN: &[&str] = &[
    "general",
    "left",
    "center",
    "right",
    "fill",
    "justify",
    "centerContinuous",
    "distributed",
];
const V_ALIGN: &[&str] = &["top", "center", "bottom", "justify", "distributed"];
const UNDERLINE: &[&str] = &["single", "double", "singleAccounting", "doubleAccounting"];
const VERT_ALIGN: &[&str] = &["superscript", "subscript", "baseline"];
/// ST_PatternType: what the Format Cells Pattern Style list offers, plus none and solid.
pub const PATTERNS: &[&str] = &[
    "none",
    "solid",
    "mediumGray",
    "darkGray",
    "lightGray",
    "darkHorizontal",
    "darkVertical",
    "darkDown",
    "darkUp",
    "darkGrid",
    "darkTrellis",
    "lightHorizontal",
    "lightVertical",
    "lightDown",
    "lightUp",
    "lightGrid",
    "lightTrellis",
    "gray125",
    "gray0625",
];
/// Excel's limits: 1..=409 pt, 31-character font names, indent up to 250.
const MAX_FONT_SIZE: f64 = 409.0;
const MAX_FONT_NAME: usize = 31;
pub(super) const MAX_INDENT: f64 = 250.0;

fn one_of(what: &str, v: &Value, allowed: &[&str]) -> Result<(), String> {
    match v.as_str() {
        Some(s) if allowed.contains(&s) => Ok(()),
        _ => Err(format!("{what} must be one of {}", allowed.join(", "))),
    }
}

fn flag(what: &str, v: &Value) -> Result<(), String> {
    v.is_boolean()
        .then_some(())
        .ok_or_else(|| format!("{what} must be true or false"))
}

fn whole(what: &str, v: &Value, min: f64, max: f64) -> Result<f64, String> {
    match v.as_f64() {
        Some(n) if n.fract() == 0.0 && (min..=max).contains(&n) => Ok(n),
        _ => Err(format!("{what} must be a whole number from {min} to {max}")),
    }
}

/// A colour is `rgb` (6 or 8 hex digits), `theme` (0..=11), `indexed` (0..=65) or `auto`; `tint` is -1..=1.
pub fn check_color(what: &str, v: &Value) -> Result<(), String> {
    let o = v
        .as_object()
        .ok_or_else(|| format!("{what} must be an object"))?;
    let mut sources = 0;
    for (k, x) in o {
        match k.as_str() {
            "rgb" => {
                sources += 1;
                let hex = x.as_str().map(|s| s.trim_start_matches('#'));
                if !hex.is_some_and(|h| {
                    matches!(h.len(), 6 | 8) && h.bytes().all(|b| b.is_ascii_hexdigit())
                }) {
                    return Err(format!("{what}.rgb must be 6 or 8 hex digits"));
                }
            }
            "theme" => {
                sources += 1;
                whole(&format!("{what}.theme"), x, 0.0, 11.0)?;
            }
            "indexed" => {
                sources += 1;
                whole(&format!("{what}.indexed"), x, 0.0, 65.0)?;
            }
            "auto" => {
                sources += 1;
                flag(&format!("{what}.auto"), x)?;
            }
            "tint" => match x.as_f64() {
                Some(t) if (-1.0..=1.0).contains(&t) => {}
                _ => return Err(format!("{what}.tint must be from -1 to 1")),
            },
            other => return Err(format!("{what} has no `{other}`")),
        }
    }
    if sources != 1 {
        return Err(format!(
            "{what} needs exactly one of rgb, theme, indexed, auto"
        ));
    }
    Ok(())
}

/// Every key must be one this property group has; a `null` clears it, anything else goes to `check`.
fn each(
    what: &str,
    map: &Map<String, Value>,
    known: &[&str],
    check: impl Fn(&str, &Value) -> Result<(), String>,
) -> Result<(), String> {
    for (k, v) in map {
        if !known.contains(&k.as_str()) {
            return Err(format!("{what} has no `{k}`"));
        }
        if !v.is_null() {
            check(k, v)?;
        }
    }
    Ok(())
}

fn check_font(map: &Map<String, Value>) -> Result<(), String> {
    const KNOWN: &[&str] = &[
        "name",
        "size",
        "bold",
        "italic",
        "underline",
        "strike",
        "color",
        "vertAlign",
        "family",
        "scheme",
    ];
    each("font", map, KNOWN, |k, v| match k {
        "name" => match v.as_str() {
            Some(s) if !s.is_empty() && s.chars().count() <= MAX_FONT_NAME => Ok(()),
            _ => Err(format!("font.name must be 1 to {MAX_FONT_NAME} characters")),
        },
        "size" => match v.as_f64() {
            Some(n) if (1.0..=MAX_FONT_SIZE).contains(&n) => Ok(()),
            _ => Err(format!("font.size must be from 1 to {MAX_FONT_SIZE}")),
        },
        "bold" | "italic" | "strike" => flag(&format!("font.{k}"), v),
        "underline" => one_of("font.underline", v, UNDERLINE),
        "vertAlign" => one_of("font.vertAlign", v, VERT_ALIGN),
        "color" => check_color("font.color", v),
        // `family` and `scheme` come from the file, never from a dialog.
        _ => Ok(()),
    })
}

fn check_alignment(map: &Map<String, Value>) -> Result<(), String> {
    const KNOWN: &[&str] = &[
        "horizontal",
        "vertical",
        "wrapText",
        "shrinkToFit",
        "indent",
        "textRotation",
        "readingOrder",
        "indentBy",
    ];
    each("alignment", map, KNOWN, |k, v| match k {
        "horizontal" => one_of("alignment.horizontal", v, H_ALIGN),
        "vertical" => one_of("alignment.vertical", v, V_ALIGN),
        "wrapText" | "shrinkToFit" => flag(&format!("alignment.{k}"), v),
        "indent" => whole("alignment.indent", v, 0.0, MAX_INDENT).map(|_| ()),
        "indentBy" => whole("alignment.indentBy", v, -MAX_INDENT, MAX_INDENT).map(|_| ()),
        // 0..=90 up, 91..=180 down (90 + degrees below horizontal), 255 stacked.
        "textRotation" => whole("alignment.textRotation", v, 0.0, 255.0).and_then(|n| {
            (n <= 180.0 || n == 255.0)
                .then_some(())
                .ok_or_else(|| "alignment.textRotation must be 0 to 180, or 255".to_owned())
        }),
        _ => whole("alignment.readingOrder", v, 0.0, 2.0).map(|_| ()),
    })?;
    let on = |k: &str| map.get(k).and_then(Value::as_bool) == Some(true);
    if on("wrapText") && on("shrinkToFit") {
        return Err("alignment.wrapText and alignment.shrinkToFit cannot both be on".into());
    }
    Ok(())
}

/// Refuse a patch that holds a value Excel cannot store. Nothing is changed.
pub fn check_patch(patch: &StylePatch) -> Result<(), String> {
    if let Some(font) = &patch.font {
        check_font(font)?;
    }
    if let Some(alignment) = &patch.alignment {
        check_alignment(alignment)?;
    }
    if let Some(Fill::Pattern { pattern, .. }) = &patch.fill {
        if !PATTERNS.contains(&pattern.as_str()) {
            return Err(format!(
                "fill.pattern must be one of {}",
                PATTERNS.join(", ")
            ));
        }
    }
    Ok(())
}

/// A pattern fill from a host must say which pattern and use real colours: a missing pattern is refused, not read
/// as `none`.
pub fn check_fill_json(v: &Value) -> Result<(), String> {
    let o = v
        .as_object()
        .ok_or_else(|| "fill must be an object".to_owned())?;
    if o.get("type").and_then(Value::as_str) == Some("gradient") {
        return Ok(());
    }
    if !o.get("pattern").is_some_and(Value::is_string) {
        return Err(format!(
            "fill.pattern must be one of {}",
            PATTERNS.join(", ")
        ));
    }
    for key in ["fgColor", "bgColor"] {
        if let Some(c) = o.get(key) {
            check_color(&format!("fill.{key}"), c)?;
        }
    }
    Ok(())
}
