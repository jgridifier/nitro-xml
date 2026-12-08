// SPDX-License-Identifier: MIT
//! Strict readers for undo/redo snapshot JSON.
//!
//! A snapshot is written by our own serializers, so a value of the wrong type is corruption and
//! the restore is refused before it changes anything. Where a writer leaves a key out when a value
//! is unset, `opt_*` accepts the absent key (and only that: a present key of the wrong type, null
//! included, is an error). Where a writer emits `null` for an unset value, `nullable_*` accepts it.

use serde_json::{Map, Value};

use crate::model::{
    Alignment, Border, BorderEdge, CellStyle, Color, Fill, Font, GradientStop, Protection,
    RichTextRun,
};

pub(super) fn object<'a>(v: &'a Value, what: &str) -> Result<&'a Map<String, Value>, String> {
    v.as_object()
        .ok_or_else(|| format!("snapshot {what} must be an object"))
}

fn bad(key: &str, want: &str) -> String {
    format!("snapshot {key} is not {want}")
}

fn present<'a>(v: &'a Value, key: &str) -> Result<&'a Value, String> {
    v.get(key).ok_or_else(|| format!("snapshot missing {key}"))
}

pub(super) fn req_str(v: &Value, key: &str) -> Result<String, String> {
    present(v, key)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| bad(key, "text"))
}

pub(super) fn req_f64(v: &Value, key: &str) -> Result<f64, String> {
    present(v, key)?
        .as_f64()
        .ok_or_else(|| bad(key, "a number"))
}

fn to_u32(x: &Value, key: &str) -> Result<u32, String> {
    x.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| bad(key, "a number"))
}

pub(super) fn opt_str(v: &Value, key: &str) -> Result<Option<String>, String> {
    v.get(key)
        .map(|x| {
            x.as_str()
                .map(str::to_owned)
                .ok_or_else(|| bad(key, "text"))
        })
        .transpose()
}

pub(super) fn opt_bool(v: &Value, key: &str) -> Result<Option<bool>, String> {
    v.get(key)
        .map(|x| x.as_bool().ok_or_else(|| bad(key, "a boolean")))
        .transpose()
}

pub(super) fn opt_f64(v: &Value, key: &str) -> Result<Option<f64>, String> {
    v.get(key)
        .map(|x| x.as_f64().ok_or_else(|| bad(key, "a number")))
        .transpose()
}

pub(super) fn opt_u32(v: &Value, key: &str) -> Result<Option<u32>, String> {
    v.get(key).map(|x| to_u32(x, key)).transpose()
}

/// The key must be present; `null` is the writer's "unset".
pub(super) fn nullable_bool(v: &Value, key: &str) -> Result<Option<bool>, String> {
    match present(v, key)? {
        Value::Null => Ok(None),
        x => x.as_bool().map(Some).ok_or_else(|| bad(key, "a boolean")),
    }
}

/// The key must be present; `null` is the writer's "unset".
pub(super) fn nullable_str(v: &Value, key: &str) -> Result<Option<String>, String> {
    match present(v, key)? {
        Value::Null => Ok(None),
        x => x
            .as_str()
            .map(|s| Some(s.to_owned()))
            .ok_or_else(|| bad(key, "text")),
    }
}

fn opt_with<T>(
    v: &Value,
    key: &str,
    parse: impl FnOnce(&Value) -> Result<T, String>,
) -> Result<Option<T>, String> {
    v.get(key).map(parse).transpose()
}

fn color(v: &Value) -> Result<Color, String> {
    object(v, "color")?;
    Ok(Color {
        rgb: opt_str(v, "rgb")?,
        theme: opt_f64(v, "theme")?,
        tint: opt_f64(v, "tint")?,
        indexed: opt_f64(v, "indexed")?,
        auto: opt_bool(v, "auto")?,
    })
}

fn font(v: &Value) -> Result<Font, String> {
    object(v, "font")?;
    Ok(Font {
        name: opt_str(v, "name")?,
        size: opt_f64(v, "size")?,
        bold: opt_bool(v, "bold")?,
        italic: opt_bool(v, "italic")?,
        underline: opt_str(v, "underline")?,
        strike: opt_bool(v, "strike")?,
        color: opt_with(v, "color", color)?,
        vert_align: opt_str(v, "vertAlign")?,
        family: opt_f64(v, "family")?,
        scheme: opt_str(v, "scheme")?,
    })
}

/// Reads the `richText` list of a cell from the [`RichTextRun::to_json`] shape: `text` is always
/// written, `font` only when the run has one.
pub(super) fn rich_text_from_snap(v: &Value) -> Result<Vec<RichTextRun>, String> {
    v.as_array()
        .ok_or_else(|| bad("richText", "a list"))?
        .iter()
        .map(|r| {
            object(r, "rich text run")?;
            Ok(RichTextRun {
                text: req_str(r, "text")?,
                font: opt_with(r, "font", font)?,
            })
        })
        .collect()
}

fn fill(v: &Value) -> Result<Fill, String> {
    object(v, "fill")?;
    // `Fill::to_json` always writes `type`, and every field of its kind except the optional ones.
    match req_str(v, "type")?.as_str() {
        "gradient" => {
            let stops = present(v, "stops")?
                .as_array()
                .ok_or_else(|| bad("stops", "a list"))?
                .iter()
                .map(|s| {
                    object(s, "gradient stop")?;
                    Ok(GradientStop {
                        position: req_f64(s, "position")?,
                        color: color(present(s, "color")?)?,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(Fill::Gradient {
                gradient: req_str(v, "gradient")?,
                degree: opt_f64(v, "degree")?,
                stops,
            })
        }
        "pattern" => Ok(Fill::Pattern {
            pattern: req_str(v, "pattern")?,
            fg_color: opt_with(v, "fgColor", color)?,
            bg_color: opt_with(v, "bgColor", color)?,
        }),
        other => Err(format!("snapshot fill type {other:?} is unknown")),
    }
}

fn edge(v: &Value) -> Result<BorderEdge, String> {
    object(v, "border edge")?;
    Ok(BorderEdge {
        style: req_str(v, "style")?,
        color: opt_with(v, "color", color)?,
    })
}

fn border(v: &Value) -> Result<Border, String> {
    object(v, "border")?;
    Ok(Border {
        left: opt_with(v, "left", edge)?,
        right: opt_with(v, "right", edge)?,
        top: opt_with(v, "top", edge)?,
        bottom: opt_with(v, "bottom", edge)?,
        diagonal: opt_with(v, "diagonal", edge)?,
        diagonal_up: opt_bool(v, "diagonalUp")?,
        diagonal_down: opt_bool(v, "diagonalDown")?,
    })
}

fn alignment(v: &Value) -> Result<Alignment, String> {
    object(v, "alignment")?;
    Ok(Alignment {
        horizontal: opt_str(v, "horizontal")?,
        vertical: opt_str(v, "vertical")?,
        wrap_text: opt_bool(v, "wrapText")?,
        shrink_to_fit: opt_bool(v, "shrinkToFit")?,
        indent: opt_f64(v, "indent")?,
        text_rotation: opt_f64(v, "textRotation")?,
        reading_order: opt_f64(v, "readingOrder")?,
    })
}

fn protection(v: &Value) -> Result<Protection, String> {
    object(v, "protection")?;
    Ok(Protection {
        locked: opt_bool(v, "locked")?,
        hidden: opt_bool(v, "hidden")?,
    })
}

/// Reads a [`CellStyle`] from the [`CellStyle::to_json`] shape of a snapshot. Unlike the
/// edit-script reader it has no defaults: `font`, `fill`, `border` and `numFmt` are always written.
pub(super) fn cell_style_from_snap(v: &Value) -> Result<CellStyle, String> {
    object(v, "cell style")?;
    Ok(CellStyle {
        font: font(present(v, "font")?)?,
        fill: fill(present(v, "fill")?)?,
        border: border(present(v, "border")?)?,
        num_fmt: req_str(v, "numFmt")?,
        alignment: opt_with(v, "alignment", alignment)?,
        protection: opt_with(v, "protection", protection)?,
        cell_style_name: opt_str(v, "cellStyleName")?,
        // Written only when true.
        quote_prefix: opt_bool(v, "quotePrefix")?,
        pivot_button: opt_bool(v, "pivotButton")?,
    })
}
