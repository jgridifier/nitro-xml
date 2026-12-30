// SPDX-License-Identifier: MIT
//! What PowerPoint's Format Shape pane shows for the selected shapes: the look as it is painted, so what a theme style, a
//! layout or the file gives reads the same as what an edit set, and the frame as the editor has it.
//!
//! A value the selected shapes do not agree on is `null` (the pane leaves its box blank); a whole group (`fill`, `line`,
//! `shadow`, `text`, `picture`) is `null` when no selected shape can take it.

use serde_json::{json, Value};

use crate::edit::color::encode_scheme;
use crate::edit::effects::{shadow_spec, ShadowSpec};
use crate::edit::host::EditableElement;
use crate::edit::shapes::{EffectsSnap, XmlSnap};
use crate::slide::DumpElement;
use crate::text_layout::{TextAutoFitMode, TextBodyVAlign, TextVert};

use super::format::PX_PER_INCH;

/// Slide pixels as inches, to a ten-thousandth (finer than one EMU matters to nobody).
fn inches(px: f64) -> f64 {
    (px / PX_PER_INCH * 10_000.0).round() / 10_000.0
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// The value every one of `all` gives, else `null`.
fn same<T>(all: &[T], pick: impl Fn(&T) -> Value) -> Value {
    let mut values = all.iter().map(pick);
    let Some(first) = values.next() else {
        return Value::Null;
    };
    if values.all(|v| v == first) {
        first
    } else {
        Value::Null
    }
}

/// `#RRGGBB` or `rgba(r, g, b, a)` as `RRGGBB` and the percent it lets through.
fn css_colour(css: &str) -> Option<(String, f64)> {
    if let Some(hex) = css.strip_prefix('#') {
        return (hex.len() == 6).then(|| (hex.to_ascii_uppercase(), 0.0));
    }
    let body = css
        .strip_prefix("rgba(")
        .or_else(|| css.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let mut parts = body.split(',').map(|p| p.trim().parse::<f64>().ok());
    let mut channel = || parts.next().flatten().map(|c| c.clamp(0.0, 255.0) as u8);
    let (r, g, b) = (channel()?, channel()?, channel()?);
    let alpha = parts.next().flatten().unwrap_or(1.0);
    Some((
        format!("{r:02X}{g:02X}{b:02X}"),
        ((1.0 - alpha) * 100.0).round(),
    ))
}

/// The colour inside a painted `box-shadow` (`2px 2px 3px rgba(...)`).
fn shadow_colour(css: &str) -> Option<String> {
    let at = css.find("rgb").or_else(|| css.find('#'))?;
    let rest = &css[at..];
    let end = rest.find(')').map_or(rest.len().min(7), |i| i + 1);
    css_colour(&rest[..end]).map(|(hex, _)| hex)
}

fn number(el: &XmlSnap, name: &str) -> Option<i64> {
    el.attrs
        .iter()
        .find(|(n, _)| n == name)
        .and_then(|(_, v)| v.trim().parse().ok())
}

/// A shadow of the file's own `a:effectLst`.
fn read_shadow(list: &XmlSnap) -> Option<ShadowSpec> {
    let shdw = list
        .children
        .iter()
        .find(|c| matches!(c.name.as_str(), "outerShdw" | "innerShdw"))?;
    let colour = shdw.children.first();
    let alpha = colour
        .and_then(|c| c.children.iter().find(|k| k.name == "alpha"))
        .and_then(|a| number(a, "val"))
        .unwrap_or(100_000);
    let outer = shdw.name == "outerShdw";
    Some(ShadowSpec {
        outer,
        blur: number(shdw, "blurRad").unwrap_or(0),
        dist: number(shdw, "dist").unwrap_or(0),
        dir: number(shdw, "dir").unwrap_or(0),
        algn: "ctr",
        size: number(shdw, "sx").unwrap_or(100_000),
        alpha,
        color: colour.and_then(|c| {
            let (_, val) = c.attrs.iter().find(|(n, _)| n == "val")?;
            let part = |name: &str| {
                let p = c.children.iter().find(|k| k.name == name)?;
                number(p, "val").and_then(|v| u64::try_from(v).ok())
            };
            match c.name.as_str() {
                "srgbClr" => Some(val.to_ascii_uppercase()),
                "schemeClr" => Some(encode_scheme(val, part("lumMod"), part("lumOff"))),
                _ => None,
            }
        }),
    })
}

/// `scheme:accent1;lumMod=75000` as the arguments `format.shadow` takes, so the pane can send the theme colour back with
/// another number instead of fixing it to what it looks like now.
fn scheme_args(color: Option<&str>) -> Value {
    let Some(rest) = color.and_then(|c| c.strip_prefix("scheme:")) else {
        return Value::Null;
    };
    let mut parts = rest.split(';');
    let mut out = json!({ "scheme": parts.next() });
    for part in parts {
        if let Some((key, Ok(v))) = part.split_once('=').map(|(k, v)| (k, v.parse::<u64>())) {
            out[key] = json!(v);
        }
    }
    out
}

fn shadow_of((el, painted): &(&EditableElement, &DumpElement)) -> Value {
    let spec = match el.shadow.as_deref() {
        Some(name) => shadow_spec(name),
        None => match &painted.sp_effects {
            EffectsSnap::Set(list) => read_shadow(list),
            _ => None,
        },
    };
    let painted_css = painted.box_shadow.as_deref();
    let Some(s) = spec else {
        // A shadow the theme's effect style draws has numbers of its own, which are not the shape's to show.
        return json!({ "type": if painted_css.is_some() { "theme" } else { "none" } });
    };
    let pt = |emu: i64| round2(emu as f64 / 12_700.0);
    json!({
        "type": if s.outer { "outer" } else { "inner" },
        "blur": pt(s.blur),
        "distance": pt(s.dist),
        "angle": round2(s.dir as f64 / 60_000.0),
        "size": round2(s.size as f64 / 1000.0),
        "transparency": round2(100.0 - s.alpha as f64 / 1000.0),
        "preset": el.shadow.as_deref().filter(|n| !n.starts_with("custom:")),
        "scheme": scheme_args(s.color.as_deref()),
        "color": painted_css
            .and_then(shadow_colour)
            .or(s.color.filter(|c| c.len() == 6))
            .unwrap_or_else(|| "000000".to_owned()),
    })
}

fn paint(css: Option<&str>) -> (Value, Value) {
    match css.and_then(css_colour) {
        Some((hex, clear)) => (json!(hex), json!(clear)),
        None => (Value::Null, Value::Null),
    }
}

/// One group's fields over the shapes that take it.
fn group(rows: &[Value]) -> Value {
    let Some(Value::Object(first)) = rows.first() else {
        return Value::Null;
    };
    let mut out = serde_json::Map::new();
    for key in first.keys() {
        out.insert(key.clone(), same(rows, |r| r[key.as_str()].clone()));
    }
    Value::Object(out)
}

/// The pane's state for `shapes` (each as the editor has it and as it is painted), on a slide of `slide_px`.
pub fn format_view(shapes: &[(&EditableElement, &DumpElement)], slide_px: (f64, f64)) -> Value {
    let kind = |el: &EditableElement| -> &'static str {
        let line = crate::render::is_open_line_preset(el.shape_type.as_deref());
        match el.type_.as_str() {
            "connector" => "line",
            "shape" | "text" if line => "line",
            "shape" | "text" => "shape",
            "picture" => "picture",
            "table" => "table",
            "chart" => "chart",
            "group" => "group",
            _ => "object",
        }
    };
    let takes = |want: &[&str]| -> Vec<(&EditableElement, &DumpElement)> {
        shapes
            .iter()
            .filter(|(el, _)| want.contains(&kind(el)))
            .copied()
            .collect()
    };
    let fill: Vec<Value> = takes(&["shape"])
        .iter()
        .map(|(_, d)| {
            let (color, transparency) = paint(d.fill_color.as_deref());
            json!({
                "mode": match d.fill_mode.as_deref() {
                    Some("image") => "picture",
                    Some(m @ ("solid" | "gradient" | "pattern")) => m,
                    _ => "none",
                },
                "color": color,
                "transparency": transparency,
            })
        })
        .collect();
    let line: Vec<Value> = takes(&["shape", "line", "picture"])
        .iter()
        .map(|(_, d)| {
            let (color, transparency) = paint(d.stroke_color.as_deref());
            let drawn = d.stroke_color.is_some();
            json!({
                "mode": if drawn { "solid" } else { "none" },
                "color": color,
                "transparency": transparency,
                "width": if drawn { json!(round2(d.stroke_width_px.unwrap_or(1.0) * 0.75)) } else { Value::Null },
                "dash": d.stroke_dash.as_deref().unwrap_or("solid"),
                "head": d.connector_start_arrow.as_deref().unwrap_or("none"),
                "tail": d.connector_end_arrow.as_deref().unwrap_or("none"),
            })
        })
        .collect();
    let shadow: Vec<Value> = takes(&["shape", "line", "picture"])
        .iter()
        .map(shadow_of)
        .collect();
    let text: Vec<Value> = takes(&["shape"])
        .iter()
        .filter_map(|(_, d)| {
            let t = d.text_body_layout.as_ref()?;
            let (color, _) = paint(d.text_color.as_deref());
            Some(json!({
                "color": color,
                "anchor": match t.v_align {
                    TextBodyVAlign::Top => "top",
                    TextBodyVAlign::Middle => "middle",
                    TextBodyVAlign::Bottom => "bottom",
                },
                "direction": match t.vert {
                    None => "horizontal",
                    Some(TextVert::Rotate90) => "rotate-90",
                    Some(TextVert::Rotate270) => "rotate-270",
                    Some(TextVert::Stacked) => "stacked",
                },
                "autofit": match d.auto_fit_mode {
                    Some(TextAutoFitMode::Shrink) => "resize-shape",
                    Some(TextAutoFitMode::Normal) => "shrink-text",
                    _ => "none",
                },
                "wrap": !t.wrap_none,
                "left": inches(t.inset_left_px),
                "right": inches(t.inset_right_px),
                "top": inches(t.inset_top_px),
                "bottom": inches(t.inset_bottom_px),
                "columns": t.column_count.max(1),
            }))
        })
        .collect();
    let picture: Vec<Value> = takes(&["picture"])
        .iter()
        .map(|(el, _)| {
            let a = el.picture_adjust.unwrap_or_default();
            let pct = |v: i32| round2(f64::from(v) / 1000.0);
            json!({
                "brightness": pct(a.bright),
                "contrast": pct(a.contrast),
                "transparency": round2(100.0 - pct(a.alpha.unwrap_or(100_000))),
            })
        })
        .collect();
    let mut kinds: Vec<&str> = shapes.iter().map(|(el, _)| kind(el)).collect();
    kinds.dedup();
    json!({
        "schema": 1,
        "count": shapes.len(),
        "kind": match kinds.as_slice() {
            [] => "none",
            [one] => one,
            _ => "mixed",
        },
        "slideWidth": inches(slide_px.0),
        "slideHeight": inches(slide_px.1),
        "x": same(shapes, |(el, _)| json!(inches(el.x))),
        "y": same(shapes, |(el, _)| json!(inches(el.y))),
        "width": same(shapes, |(el, _)| json!(inches(el.width))),
        "height": same(shapes, |(el, _)| json!(inches(el.height))),
        "rotation": same(shapes, |(el, _)| json!(round2(el.rotation.rem_euclid(360.0)))),
        "locked": same(shapes, |(el, _)| json!(el.aspect_locked())),
        // A table is sized by its rows and columns.
        "sizable": shapes.iter().any(|(el, _)| el.type_ != "table"),
        "alt": same(shapes, |(el, _)| json!(el.alt_text.as_deref().unwrap_or_default())),
        "fill": group(&fill),
        "line": group(&line),
        "shadow": group(&shadow_rows(shadow)),
        "text": group(&text),
        "picture": group(&picture),
    })
}

/// Shadows of different kinds have different fields: give each row every field, so `group` compares like with like.
fn shadow_rows(rows: Vec<Value>) -> Vec<Value> {
    const KEYS: [&str; 9] = [
        "preset",
        "type",
        "blur",
        "distance",
        "angle",
        "size",
        "transparency",
        "color",
        "scheme",
    ];
    rows.into_iter()
        .map(|row| {
            Value::Object(
                KEYS.iter()
                    .map(|k| ((*k).to_owned(), row[*k].clone()))
                    .collect(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_a_painted_colour_or_its_transparency_misread() {
        // Catches: the pane showing 60% for a colour painted at 40%, or losing the colour of a shadow.
        assert_eq!(css_colour("#4472c4"), Some(("4472C4".to_owned(), 0.0)));
        assert_eq!(
            css_colour("rgba(68, 114, 196, 0.6)"),
            Some(("4472C4".to_owned(), 40.0))
        );
        assert_eq!(css_colour("transparent"), None);
        assert_eq!(
            shadow_colour("3px 3px 5px rgba(192, 0, 0, 0.4)"),
            Some("C00000".to_owned())
        );
        assert_eq!(
            shadow_colour("3px 3px 5px #00B050"),
            Some("00B050".to_owned())
        );
        assert_eq!(
            scheme_args(Some(&encode_scheme("accent2", Some(75_000), None))),
            json!({ "scheme": "accent2", "lumMod": 75_000 })
        );
        assert_eq!(scheme_args(Some("C00000")), Value::Null);
    }
}
