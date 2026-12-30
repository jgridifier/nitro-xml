// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/theme-color.ts; changes listed in PROVENANCE.md.

use serde_json::{json, Value};

pub fn resolve_theme_color_reference(color_theme: &Value, theme: &Value) -> Option<String> {
    let token = color_theme.get("token").and_then(|v| v.as_str())?;
    let colors = theme.get("colors").and_then(|c| c.as_object())?;
    let mapping = theme.get("colorMapping").and_then(|m| m.as_object());
    let slot = match token {
        "background1" | "text1" | "background2" | "text2" => {
            let key = match token {
                "background1" => "bg1",
                "text1" => "tx1",
                "background2" => "bg2",
                "text2" => "tx2",
                _ => return None,
            };
            let mapped = mapping
                .and_then(|m| m.get(key))
                .and_then(|v| v.as_str())
                .unwrap_or(match key {
                    "bg1" => "lt1",
                    "tx1" => "dk1",
                    "bg2" => "lt2",
                    "tx2" => "dk2",
                    _ => "dk1",
                });
            mapped
        }
        "dark1" => "dk1",
        "light1" => "lt1",
        "dark2" => "dk2",
        "light2" => "lt2",
        other => other,
    };
    let hex = colors.get(slot).and_then(|v| v.as_str())?;
    let mut out = format!("#{}", hex.trim_start_matches('#'));
    if let Some(shade) = color_theme.get("shade").and_then(|v| v.as_f64()) {
        out = apply_shade(&out, shade);
    }
    if let Some(tint) = color_theme.get("tint").and_then(|v| v.as_f64()) {
        out = apply_tint(&out, tint);
    }
    Some(out)
}

/// The colour Word writes beside a reference to the theme (`w:val` next to `w:themeColor`): a shade or tint changes the
/// colour's lightness, not each of its channels.
pub fn theme_color_as_written(reference: &Value, theme: &Value) -> Option<String> {
    let base = json!({ "token": reference.get("token")? });
    let base = resolve_theme_color_reference(&base, theme)?;
    let (r, g, b) = parse_hex(&base)?;
    let part = |key: &str| reference.get(key).and_then(Value::as_f64);
    if part("shade").is_none() && part("tint").is_none() {
        return Some(base);
    }
    let [r, g, b] = [r, g, b].map(|c| c as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (sum, spread) = (max + min, max - min);
    let saturation = if spread == 0.0 {
        0.0
    } else {
        spread / if sum <= 1.0 { sum } else { 2.0 - sum }
    };
    let mut lightness = sum / 2.0;
    if let Some(shade) = part("shade") {
        lightness *= shade;
    }
    if let Some(tint) = part("tint") {
        lightness = lightness * tint + 1.0 - tint;
    }
    let half = saturation * lightness.min(1.0 - lightness);
    // Where each channel stands between the least and the most of them does not change.
    let channel = |c: f64| {
        let at = if spread == 0.0 {
            0.0
        } else {
            (c - min) / spread * 2.0 - 1.0
        };
        ((lightness + half * at) * 255.0 + 1e-6) as u8
    };
    Some(format!(
        "#{:02X}{:02X}{:02X}",
        channel(r),
        channel(g),
        channel(b)
    ))
}

fn apply_shade(hex: &str, fraction: f64) -> String {
    mix(hex, fraction)
}

fn apply_tint(hex: &str, fraction: f64) -> String {
    mix_toward_white(hex, fraction)
}

fn mix(hex: &str, fraction: f64) -> String {
    let rgb = match parse_hex(hex) {
        Some(rgb) => rgb,
        None => return hex.to_string(),
    };
    format!(
        "#{:02x}{:02x}{:02x}",
        (rgb.0 as f64 * fraction) as u8,
        (rgb.1 as f64 * fraction) as u8,
        (rgb.2 as f64 * fraction) as u8
    )
}

fn mix_toward_white(hex: &str, fraction: f64) -> String {
    let rgb = match parse_hex(hex) {
        Some(rgb) => rgb,
        None => return hex.to_string(),
    };
    format!(
        "#{:02x}{:02x}{:02x}",
        (255.0 - (255.0 - rgb.0 as f64) * fraction) as u8,
        (255.0 - (255.0 - rgb.1 as f64) * fraction) as u8,
        (255.0 - (255.0 - rgb.2 as f64) * fraction) as u8
    )
}

fn parse_hex(hex: &str) -> Option<(u8, u8, u8)> {
    let normalized = hex.trim_start_matches('#');
    if normalized.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&normalized[0..2], 16).ok()?;
    let g = u8::from_str_radix(&normalized[2..4], 16).ok()?;
    let b = u8::from_str_radix(&normalized[4..6], 16).ok()?;
    Some((r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_a_theme_color_written_unlike_word_writes_it() {
        // Catches: tints and shades mixed channel by channel, so headings and table bands came out duller than Word's.
        let theme = json!({ "colors": { "dk2": "1F497D", "accent1": "4F81BD" } });
        let written = |v: Value| theme_color_as_written(&v, &theme).expect("color");
        // The values Word itself wrote for these in demo/samples/notes.docx, to one step in 255.
        for (reference, word) in [
            (json!({"token":"text2","shade":191.0/255.0}), 0x17365D),
            (json!({"token":"accent1","shade":191.0/255.0}), 0x365F91),
            (json!({"token":"accent1","tint":63.0/255.0}), 0xD3DFEE),
            (json!({"token":"accent1"}), 0x4F81BD),
        ] {
            let got = i64::from_str_radix(&written(reference)[1..], 16).expect("hex");
            for shift in [16, 8, 0] {
                let (a, b) = ((got >> shift) & 255, (word >> shift) & 255);
                assert!((a - b).abs() <= 1, "{got:06X} for {word:06X}");
            }
        }
    }
}
