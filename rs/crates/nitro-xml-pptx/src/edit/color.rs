// SPDX-License-Identifier: MIT
//! Arguments of the Home colour commands (`home.font-color`, `home.shape-fill`, `home.shape-outline`,
//! `home.shape-dash`) and the way a chosen colour is carried on the editor model (#1172).
//!
//! A colour travels as one string on `fill_color`, `stroke_color` and `TextStyleSnap::color`:
//!   * `RRGGBB` is an sRGB colour, saved as `a:srgbClr`;
//!   * `scheme:accent1;lumMod=75000;lumOff=25000` is a theme colour, saved as `a:schemeClr` with `a:lumMod` and
//!     `a:lumOff` children the way PowerPoint writes it, so it follows the deck's theme (not flattened to RGB);
//!   * [`NO_LINE`] on `stroke_color` is "No Outline" (`a:ln/a:noFill`).
//!
//! Bad input is refused with an `EditError`; nothing is clamped or defaulted.

use nitro_xml_opc::edit::EditError;
use serde_json::Value;

use super::line_end::LineEnd;

/// `stroke_color` value for "No Outline".
pub const NO_LINE: &str = "none";
const SCHEME_PREFIX: &str = "scheme:";

/// Colour names a scheme reference may use: the theme slots and the aliases PowerPoint writes for them.
pub const SCHEME_NAMES: &[&str] = &[
    "bg1", "tx1", "bg2", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
    "hlink", "folHlink", "dk1", "lt1", "dk2", "lt2",
];

/// Preset dashes the renderer draws (`render/stroke_dash.rs`) and `a:prstDash` allows for them.
pub const DASH_PRESETS: &[&str] = &[
    "solid",
    "dot",
    "dash",
    "lgDash",
    "dashDot",
    "lgDashDot",
    "lgDashDotDot",
    "sysDash",
    "sysDot",
    "sysDashDot",
    "sysDashDotDot",
];

/// PowerPoint's widest line, in points.
pub const MAX_LINE_PT: f64 = 1584.0;
/// `a:lumMod` / `a:lumOff` are written in thousandths of a percent; the picker never leaves 0..=100%.
pub const MAX_LUM: u64 = 100_000;

/// What the colour argument asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    /// "No Fill" / "No Outline".
    None,
    /// An encoded colour (see the module docs).
    Color(String),
}

/// The parsed arguments of one colour command. Every field is `None` when the argument was absent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ColorArgs {
    pub paint: Option<Paint>,
    /// Outline weight in CSS px (the editor's unit; 1 pt = 4/3 px).
    pub weight_px: Option<f64>,
    pub dash: Option<String>,
    /// Shape Outline > Arrows: the start (`head`) and end (`tail`) of a line.
    pub head_end: Option<LineEnd>,
    pub tail_end: Option<LineEnd>,
}

/// Which arguments a command takes.
#[derive(Clone, Copy)]
pub struct Accepts {
    pub none: bool,
    pub weight: bool,
    pub dash: bool,
    pub paint: bool,
    pub arrows: bool,
}

pub const FONT_COLOR: Accepts = Accepts {
    none: false,
    weight: false,
    dash: false,
    paint: true,
    arrows: false,
};
/// Text Highlight Color: a colour or "No Highlight" (the editor refuses a theme colour itself).
pub const HIGHLIGHT: Accepts = Accepts {
    none: true,
    weight: false,
    dash: false,
    paint: true,
    arrows: false,
};
pub const SHAPE_FILL: Accepts = Accepts {
    none: true,
    weight: false,
    dash: false,
    paint: true,
    arrows: false,
};
pub const SHAPE_OUTLINE: Accepts = Accepts {
    none: true,
    weight: true,
    dash: true,
    paint: true,
    arrows: true,
};
pub const SHAPE_DASH: Accepts = Accepts {
    none: false,
    weight: false,
    dash: true,
    paint: false,
    arrows: false,
};

fn refuse(cmd: &str, what: &str) -> EditError {
    EditError::Other {
        message: format!("{cmd}: {what}"),
    }
}

/// `RRGGBB` (a leading `#` is allowed), upper-cased.
fn parse_hex(cmd: &str, v: &Value) -> Result<String, EditError> {
    let s = v
        .as_str()
        .ok_or_else(|| refuse(cmd, "color must be a string of six hex digits"))?
        .trim();
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.len() != 6 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(refuse(
            cmd,
            &format!("color `{s}` is not six hex digits (RRGGBB)"),
        ));
    }
    Ok(s.to_ascii_uppercase())
}

fn parse_lum(cmd: &str, key: &str, v: &Value) -> Result<u64, EditError> {
    v.as_u64().filter(|n| *n <= MAX_LUM).ok_or_else(|| {
        refuse(
            cmd,
            &format!("{key} must be a whole number from 0 to {MAX_LUM}"),
        )
    })
}

/// Encode a scheme colour. `lum_mod` / `lum_off` are thousandths of a percent, as in `a:lumMod/@val`.
pub fn encode_scheme(name: &str, lum_mod: Option<u64>, lum_off: Option<u64>) -> String {
    let mut out = format!("{SCHEME_PREFIX}{name}");
    if let Some(m) = lum_mod {
        out.push_str(&format!(";lumMod={m}"));
    }
    if let Some(o) = lum_off {
        out.push_str(&format!(";lumOff={o}"));
    }
    out
}

/// A scheme colour's name and transforms, or `None` for an sRGB colour.
pub fn scheme_parts(encoded: &str) -> Option<(&str, Option<u64>, Option<u64>)> {
    let rest = encoded.strip_prefix(SCHEME_PREFIX)?;
    let mut parts = rest.split(';');
    let name = parts.next()?;
    let (mut lum_mod, mut lum_off) = (None, None);
    for p in parts {
        if let Some(v) = p.strip_prefix("lumMod=") {
            lum_mod = v.parse().ok();
        } else if let Some(v) = p.strip_prefix("lumOff=") {
            lum_off = v.parse().ok();
        }
    }
    Some((name, lum_mod, lum_off))
}

/// Parse the arguments of a colour command. `Ok(None)` is the argument-less form (the embedded toolbar's button and
/// host commands still send it); anything else is checked in full.
pub fn parse(cmd: &str, args: &Value, accepts: Accepts) -> Result<Option<ColorArgs>, EditError> {
    let obj = match args {
        Value::Null => return Ok(None),
        Value::Object(m) if m.is_empty() => return Ok(None),
        Value::Object(m) => m,
        _ => return Err(refuse(cmd, "arguments must be an object")),
    };
    for key in obj.keys() {
        let known = match key.as_str() {
            "color" | "scheme" | "lumMod" | "lumOff" => accepts.paint,
            "none" => accepts.paint && accepts.none,
            "weight" => accepts.weight,
            "dash" => accepts.dash,
            "arrows" => accepts.arrows,
            _ => false,
        };
        if !known {
            return Err(refuse(cmd, &format!("argument `{key}` is not accepted")));
        }
    }
    let mut out = ColorArgs::default();
    let forms = ["color", "scheme", "none"]
        .iter()
        .filter(|k| obj.contains_key(**k))
        .count();
    if forms > 1 {
        return Err(refuse(cmd, "give one of color, scheme or none"));
    }
    if (obj.contains_key("lumMod") || obj.contains_key("lumOff")) && !obj.contains_key("scheme") {
        return Err(refuse(cmd, "lumMod and lumOff need a scheme colour"));
    }
    if let Some(v) = obj.get("color") {
        out.paint = Some(Paint::Color(parse_hex(cmd, v)?));
    }
    if let Some(v) = obj.get("scheme") {
        let name = v
            .as_str()
            .filter(|n| SCHEME_NAMES.contains(n))
            .ok_or_else(|| refuse(cmd, "scheme is not a theme colour name"))?;
        let lum_mod = obj
            .get("lumMod")
            .map(|v| parse_lum(cmd, "lumMod", v))
            .transpose()?;
        let lum_off = obj
            .get("lumOff")
            .map(|v| parse_lum(cmd, "lumOff", v))
            .transpose()?;
        out.paint = Some(Paint::Color(encode_scheme(name, lum_mod, lum_off)));
    }
    if let Some(v) = obj.get("none") {
        if v.as_bool() != Some(true) {
            return Err(refuse(cmd, "none must be true"));
        }
        out.paint = Some(Paint::None);
    }
    if let Some(v) = obj.get("weight") {
        let pt = v
            .as_f64()
            .filter(|n| n.is_finite())
            .ok_or_else(|| refuse(cmd, "weight must be a finite number of points"))?;
        if pt <= 0.0 || pt > MAX_LINE_PT {
            return Err(refuse(
                cmd,
                &format!("weight must be above 0 and at most {MAX_LINE_PT} points"),
            ));
        }
        // `a:ln/@w` is whole EMU (12700 per point): a finer weight would not survive a save.
        if (pt * 12700.0 - (pt * 12700.0).round()).abs() > 1e-6 {
            return Err(refuse(cmd, "weight is finer than one EMU"));
        }
        out.weight_px = Some(pt * (96.0 / 72.0));
    }
    if let Some(v) = obj.get("dash") {
        let dash = v
            .as_str()
            .filter(|d| DASH_PRESETS.contains(d))
            .ok_or_else(|| refuse(cmd, "dash is not a preset dash type"))?;
        out.dash = Some(dash.to_owned());
    }
    if let Some(v) = obj.get("arrows") {
        let ends = v
            .as_object()
            .filter(|m| !m.is_empty() && m.keys().all(|k| k == "head" || k == "tail"))
            .ok_or_else(|| refuse(cmd, "arrows must give a head and/or tail arrowhead"))?;
        for (key, slot) in [("head", &mut out.head_end), ("tail", &mut out.tail_end)] {
            if let Some(end) = ends.get(key) {
                *slot = Some(LineEnd::parse(&format!("arrows.{key}"), end)?);
            }
        }
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catches_scheme_transforms_lost_between_the_model_string_and_the_writer() {
        // Catches: a theme colour's lumMod/lumOff dropped or swapped when carried as one model string, so the saved
        // a:schemeClr no longer matches what the picker chose.
        let enc = encode_scheme("accent1", Some(75_000), Some(25_000));
        assert_eq!(
            scheme_parts(&enc),
            Some(("accent1", Some(75_000), Some(25_000)))
        );
        let enc = encode_scheme("tx1", None, Some(5_000));
        assert_eq!(scheme_parts(&enc), Some(("tx1", None, Some(5_000))));
        assert_eq!(scheme_parts("C00000"), None);
    }

    #[test]
    fn catches_bad_color_arguments_being_clamped_or_defaulted() {
        // Catches: a bad hex, scheme name, luminance, weight or dash being repaired or replaced by a default
        // instead of refused, so the deck would change to something the user did not choose.
        for args in [
            json!({"color": "C0000"}),
            json!({"color": "C00000F"}),
            json!({"color": "GG0000"}),
            json!({"color": 12}),
            json!({"scheme": "accent9"}),
            json!({"scheme": "Accent1"}),
            json!({"scheme": "accent1", "lumMod": 100_001}),
            json!({"scheme": "accent1", "lumMod": -1}),
            json!({"scheme": "accent1", "lumOff": 0.5}),
            json!({"lumMod": 50_000}),
            json!({"color": "C00000", "scheme": "accent1"}),
            json!({"none": false}),
            json!({"colour": "C00000"}),
            json!(7),
        ] {
            assert!(
                parse("home.shape-fill", &args, SHAPE_FILL).is_err(),
                "{args}"
            );
        }
        for args in [
            json!({"weight": 0}),
            json!({"weight": -1}),
            json!({"weight": 1584.5}),
            json!({"weight": "2"}),
            json!({"weight": 0.123456}),
            json!({"dash": "wavy"}),
            json!({"dash": "Dash"}),
        ] {
            assert!(
                parse("home.shape-outline", &args, SHAPE_OUTLINE).is_err(),
                "{args}"
            );
        }
        // Each command takes only its own arguments.
        assert!(parse("home.font-color", &json!({"none": true}), FONT_COLOR).is_err());
        assert!(parse("home.shape-fill", &json!({"weight": 1}), SHAPE_FILL).is_err());
        assert!(parse("home.shape-dash", &json!({"color": "C00000"}), SHAPE_DASH).is_err());
        assert_eq!(
            parse("home.shape-fill", &Value::Null, SHAPE_FILL).unwrap(),
            None
        );
    }

    #[test]
    fn catches_quarter_point_weight_saved_off_by_an_emu() {
        // Catches: the Weight list's 1/4 and 3/4 pt rounding through px so a:ln/@w saves one EMU off the point value.
        for (pt, emu) in [
            (0.25, 3175.0),
            (0.75, 9525.0),
            (1.5, 19050.0),
            (6.0, 76200.0),
        ] {
            let a = parse(
                "home.shape-outline",
                &json!({ "weight": pt }),
                SHAPE_OUTLINE,
            )
            .unwrap()
            .unwrap();
            assert_eq!((a.weight_px.unwrap() * 9525.0).round(), emu, "{pt} pt");
        }
    }
}
