// SPDX-License-Identifier: MIT
//! Fill Color and Font Color choices (#1193): `home.fill-color=<v>` and `home.font-color=<v>` carry the pick in the id.
//! `<v>` is `RRGGBB` (saved as `rgb="FFRRGGBB"`), `theme:<N>[:<tint>]` (saved as `theme="N" tint="..."`, N the
//! SpreadsheetML theme index: 0 lt1, 1 dk1, 2 lt2, 3 dk2, 4..=9 accents), `none` (Fill: no pattern) or `auto` (Font:
//! no `<color>`, which is what Excel writes: the real corpus has no cell font with `<color auto="1"/>`). Anything else
//! is refused; nothing is defaulted.

use serde_json::{json, Value};

pub const FILL_COLOR: &str = "home.fill-color";
pub const FONT_COLOR: &str = "home.font-color";

/// The `applyStyle` patch for a choice, or the reason it is refused.
pub fn color_choice_patch(command: &str, value: &str) -> Result<Value, String> {
    let fill = match command {
        FILL_COLOR => true,
        FONT_COLOR => false,
        other => return Err(format!("{other} is not a colour command")),
    };
    let what = if fill { "Fill Color" } else { "Font Color" };
    if value == "none" {
        return if fill {
            Ok(json!({ "fill": { "type": "pattern", "pattern": "none" } }))
        } else {
            Err("Font Color has no `none`; use `auto` for Automatic".to_owned())
        };
    }
    if value == "auto" {
        return if fill {
            Err("Fill Color has no `auto`; use `none` for No Fill".to_owned())
        } else {
            Ok(json!({ "font": { "color": null } }))
        };
    }
    let color = color_json(what, value)?;
    Ok(if fill {
        json!({ "fill": { "type": "pattern", "pattern": "solid", "fgColor": color } })
    } else {
        json!({ "font": { "color": color } })
    })
}

/// The colour object (`{rgb}` or `{theme, tint?}`) for `RRGGBB` or `theme:<N>[:<tint>]`, or the reason it is refused.
/// `what` names the picker in the refusal.
pub fn color_json(what: &str, value: &str) -> Result<Value, String> {
    if let Some(rest) = value.strip_prefix("theme:") {
        let (index, tint) = match rest.split_once(':') {
            Some((i, t)) => (i, Some(t)),
            None => (rest, None),
        };
        let index: u8 = index
            .parse()
            .ok()
            .filter(|n| *n <= 11)
            .ok_or_else(|| format!("{what}: theme colour must be a number from 0 to 11"))?;
        let mut color = json!({ "theme": index });
        if let Some(t) = tint {
            let t: f64 = t
                .parse()
                .ok()
                .filter(|t: &f64| t.is_finite() && (-1.0..=1.0).contains(t))
                .ok_or_else(|| format!("{what}: tint must be a number from -1 to 1"))?;
            if t != 0.0 {
                color["tint"] = json!(t);
            }
        }
        return Ok(color);
    }
    let hex = value.strip_prefix('#').unwrap_or(value);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "{what}: a colour is 6 hex digits (RRGGBB) or a theme colour, not \"{value}\""
        ));
    }
    Ok(json!({ "rgb": format!("FF{}", hex.to_ascii_uppercase()) }))
}

pub const BORDER_COLOR: &str = "home.border-color";
pub const BORDER_LINE_STYLE: &str = "home.border-line-style";

/// The pen colour for `home.border-color=<v>`: `None` is Automatic (`auto`), else the colour object.
pub fn border_color_choice(value: &str) -> Result<Option<Value>, String> {
    if value == "auto" {
        return Ok(None);
    }
    color_json("Line Color", value).map(Some)
}

/// The value of `home.border-color=<v>`.
pub fn split_border_color_id(id: &str) -> Option<&str> {
    id.strip_prefix(BORDER_COLOR)?.strip_prefix('=')
}

/// The value of `home.border-line-style=<style>`.
pub fn split_border_line_style_id(id: &str) -> Option<&str> {
    id.strip_prefix(BORDER_LINE_STYLE)?.strip_prefix('=')
}

/// `(command, value)` when `id` is `home.fill-color=<v>` or `home.font-color=<v>`.
pub fn split_color_id(id: &str) -> Option<(&'static str, &str)> {
    let (base, value) = id.split_once('=')?;
    [FILL_COLOR, FONT_COLOR]
        .into_iter()
        .find(|b| *b == base)
        .map(|b| (b, value))
}
