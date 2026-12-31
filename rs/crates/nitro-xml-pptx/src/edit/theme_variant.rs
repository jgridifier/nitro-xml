// SPDX-License-Identifier: MIT
//! Design > Variants > Colors and Fonts (#1429): swap the deck theme's colour scheme or font
//! scheme for one of PowerPoint's built-in ones, or for a custom set.
//!
//! The choice is kept on the host as a [`ThemeVariant`] (part of the undo snapshot). The writer
//! rewrites `a:clrScheme` / `a:fontScheme` in every theme a slide master uses before it overlays
//! the edits (`write::theme_scheme`), so everything drawn with a theme colour or a theme font
//! (`+mj-lt`, `+mn-lt`) follows, the way it does in PowerPoint. Colours chosen as plain RGB and
//! faces chosen by name keep what they are.

use std::collections::BTreeMap;

use nitro_xml_opc::edit::EditError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The twelve colour scheme slots, in the order `a:clrScheme` stores them.
pub const COLOR_SLOTS: [&str; 12] = [
    "dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
    "hlink", "folHlink",
];

/// A colour scheme: its name and slot -> `RRGGBB`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorScheme {
    pub name: String,
    /// Only the slots to change; the rest keep the theme's own colour.
    pub colors: BTreeMap<String, String>,
}

/// A font scheme: its name and the Latin Headings (major) and Body (minor) faces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontScheme {
    pub name: String,
    pub major: String,
    pub minor: String,
}

/// The theme changes made since open.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeVariant {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colors: Option<ColorScheme>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fonts: Option<FontScheme>,
}

/// PowerPoint's built-in colour schemes (Design > Variants > Colors), slots in [`COLOR_SLOTS`]
/// order.
pub const BUILTIN_COLORS: &[(&str, [&str; 12])] = &[
    (
        "Office",
        [
            "000000", "FFFFFF", "0E2841", "E8E8E8", "156082", "E97132", "196B24", "0F9ED5",
            "A02B93", "4EA72E", "467886", "96607D",
        ],
    ),
    (
        "Office 2013 - 2022",
        [
            "000000", "FFFFFF", "44546A", "E7E6E6", "4472C4", "ED7D31", "A5A5A5", "FFC000",
            "5B9BD5", "70AD47", "0563C1", "954F72",
        ],
    ),
    (
        "Office 2007 - 2010",
        [
            "000000", "FFFFFF", "1F497D", "EEECE1", "4F81BD", "C0504D", "9BBB59", "8064A2",
            "4BACC6", "F79646", "0000FF", "800080",
        ],
    ),
    (
        "Grayscale",
        [
            "000000", "FFFFFF", "000000", "F8F8F8", "DDDDDD", "B2B2B2", "969696", "808080",
            "5F5F5F", "4D4D4D", "5F5F5F", "919191",
        ],
    ),
    (
        "Blue Warm",
        [
            "000000", "FFFFFF", "242852", "ACCBF9", "4A66AC", "629DD1", "297FD5", "7F8FA9",
            "5AA2AE", "9D90A0", "9454C3", "3EBBF0",
        ],
    ),
    (
        "Blue",
        [
            "000000", "FFFFFF", "17406D", "DBEFF9", "0F6FC6", "009DD9", "0BD0D9", "10CF9B",
            "7CCA62", "A5C249", "F49100", "85DFD0",
        ],
    ),
    (
        "Blue II",
        [
            "000000", "FFFFFF", "335B74", "DFE3E5", "1CADE4", "2683C6", "27CED7", "42BA97",
            "3E8853", "62A39F", "6B9F25", "B26B02",
        ],
    ),
    (
        "Blue Green",
        [
            "000000", "FFFFFF", "373545", "CEDBE6", "3494BA", "58B6C0", "75BDA7", "7A8C8E",
            "84ACB6", "2683C6", "6B9F25", "9F6715",
        ],
    ),
    (
        "Green",
        [
            "000000", "FFFFFF", "455F51", "E3DED1", "549E39", "8AB833", "C0CF3A", "029676",
            "4AB5C4", "0989B1", "6B9F25", "BA6906",
        ],
    ),
    (
        "Green Yellow",
        [
            "000000", "FFFFFF", "455F51", "E3DED1", "99CB38", "63A537", "37A76F", "44C1A3",
            "4EB3CF", "51C3F9", "EE7B08", "977B2D",
        ],
    ),
    (
        "Yellow",
        [
            "000000", "FFFFFF", "39302A", "E5DEDB", "FFCA08", "F8931D", "CE8D3E", "EC7016",
            "E64823", "9C6A6A", "2998E3", "7F723D",
        ],
    ),
    (
        "Yellow Orange",
        [
            "000000", "FFFFFF", "4E3B30", "FBEEC9", "F0A22E", "A5644E", "B58B80", "C3986D",
            "A19574", "C17529", "AD1F1F", "FFC42F",
        ],
    ),
    (
        "Orange",
        [
            "000000", "FFFFFF", "637052", "CCDDEA", "E48312", "BD582C", "865640", "9B8357",
            "C2BC80", "94A088", "2998E3", "8C8C8C",
        ],
    ),
    (
        "Orange Red",
        [
            "000000", "FFFFFF", "696464", "E9E5DC", "D34817", "9B2D1F", "A28E6A", "956251",
            "918485", "855D5D", "CC9900", "96A9A9",
        ],
    ),
    (
        "Red Orange",
        [
            "000000", "FFFFFF", "505046", "EEECE1", "E84C22", "FFBD47", "B64926", "FF8427",
            "CC9900", "B22600", "CC9900", "666699",
        ],
    ),
    (
        "Red",
        [
            "000000", "FFFFFF", "323232", "E5C243", "A5300F", "D55816", "E19825", "B19C7D",
            "7F5F52", "B27D49", "6B9F25", "B26B02",
        ],
    ),
    (
        "Red Violet",
        [
            "000000", "FFFFFF", "454551", "D8D9DC", "E32D91", "C830CC", "4EA6DC", "4775E7",
            "8971E1", "D54773", "6B9F25", "8C8C8C",
        ],
    ),
    (
        "Violet",
        [
            "000000", "FFFFFF", "373545", "DCD8DC", "AD84C6", "8784C7", "5D739A", "6997AF",
            "84ACB6", "6F8183", "69A020", "8C8C8C",
        ],
    ),
    (
        "Violet II",
        [
            "000000", "FFFFFF", "632E62", "EAE5EB", "92278F", "9B57D3", "755DD9", "665EB8",
            "45A5ED", "5982DB", "0066FF", "666699",
        ],
    ),
    (
        "Median",
        [
            "000000", "FFFFFF", "775F55", "EBDDC3", "94B6D2", "DD8047", "A5AB81", "D8B25C",
            "7BA79D", "968C8C", "F7B615", "704404",
        ],
    ),
    (
        "Paper",
        [
            "000000", "FFFFFF", "444D26", "FEFAC9", "A5B592", "F3A447", "E7BC29", "D092A7",
            "9C85C0", "809EC2", "8E58B6", "7F6F6F",
        ],
    ),
    (
        "Marquee",
        [
            "000000", "FFFFFF", "5E5E5E", "DDDDDD", "418AB3", "A6B727", "F69200", "838383",
            "FEC306", "DF5327", "F59E00", "B2B2B2",
        ],
    ),
    (
        "Slipstream",
        [
            "000000", "FFFFFF", "212745", "B4DCFA", "4E67C8", "5ECCF3", "A7EA52", "5DCEAF",
            "FF8021", "F14124", "56C7AA", "59A8D1",
        ],
    ),
    (
        "Aspect",
        [
            "000000", "FFFFFF", "323232", "E3DED1", "F07F09", "9F2936", "1B587C", "4E8542",
            "604878", "C19859", "6B9F25", "B26B02",
        ],
    ),
];

/// PowerPoint's built-in font schemes (Design > Variants > Fonts): name, Headings, Body.
pub const BUILTIN_FONTS: &[(&str, &str, &str)] = &[
    ("Office", "Aptos Display", "Aptos"),
    ("Office 2013 - 2022", "Calibri Light", "Calibri"),
    ("Office 2007 - 2010", "Cambria", "Calibri"),
    ("Calibri", "Calibri", "Calibri"),
    ("Arial", "Arial", "Arial"),
    ("Corbel", "Corbel", "Corbel"),
    ("Candara", "Candara", "Candara"),
    (
        "Franklin Gothic",
        "Franklin Gothic Medium",
        "Franklin Gothic Book",
    ),
    ("Century Gothic", "Century Gothic", "Century Gothic"),
    ("Tw Cen MT", "Tw Cen MT", "Tw Cen MT"),
    ("Cambria", "Cambria", "Cambria"),
    ("Garamond", "Garamond", "Garamond"),
    ("Georgia", "Georgia", "Georgia"),
    ("Gill Sans MT", "Gill Sans MT", "Gill Sans MT"),
    ("Trebuchet MS", "Trebuchet MS", "Trebuchet MS"),
    ("Verdana", "Verdana", "Verdana"),
    ("Times New Roman-Arial", "Times New Roman", "Arial"),
    ("Arial-Times New Roman", "Arial", "Times New Roman"),
];

/// Design > Themes (#1429): each theme pairs a built-in colour set with a built-in font set, applied together. The
/// first three are Office's own pairings; the rest are this package's.
pub const BUILTIN_THEMES: &[(&str, &str, &str)] = &[
    ("Office", "Office", "Office"),
    (
        "Office 2013 - 2022",
        "Office 2013 - 2022",
        "Office 2013 - 2022",
    ),
    (
        "Office 2007 - 2010",
        "Office 2007 - 2010",
        "Office 2007 - 2010",
    ),
    ("Slate", "Grayscale", "Arial"),
    ("Ocean", "Blue", "Century Gothic"),
    ("Harbor", "Blue Green", "Tw Cen MT"),
    ("Forest", "Green", "Gill Sans MT"),
    ("Meadow", "Green Yellow", "Candara"),
    ("Sunset", "Orange Red", "Trebuchet MS"),
    ("Berry", "Red Violet", "Georgia"),
    ("Dusk", "Violet II", "Corbel"),
    ("Median", "Median", "Tw Cen MT"),
    ("Paper", "Paper", "Garamond"),
    ("Marquee", "Marquee", "Franklin Gothic"),
    ("Slipstream", "Slipstream", "Verdana"),
    ("Aspect", "Aspect", "Cambria"),
];

/// A built-in theme's colour and font sets, by name (any case).
pub fn builtin_theme(name: &str) -> Option<(&'static str, ColorScheme, FontScheme)> {
    let want = fold(name);
    BUILTIN_THEMES.iter().find_map(|(n, c, f)| {
        (fold(n) == want).then(|| Some((*n, builtin_colors(c)?, builtin_fonts(f)?)))?
    })
}

fn fold(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase()
}

/// A built-in colour scheme by name (case, spaces and dashes ignored).
pub fn builtin_colors(name: &str) -> Option<ColorScheme> {
    let key = fold(name);
    BUILTIN_COLORS
        .iter()
        .find(|(n, _)| fold(n) == key)
        .map(|(n, hex)| ColorScheme {
            name: (*n).to_owned(),
            colors: COLOR_SLOTS
                .iter()
                .zip(hex.iter())
                .map(|(slot, hex)| ((*slot).to_owned(), (*hex).to_owned()))
                .collect(),
        })
}

/// A built-in font scheme by name (case, spaces and dashes ignored).
pub fn builtin_fonts(name: &str) -> Option<FontScheme> {
    let key = fold(name);
    BUILTIN_FONTS
        .iter()
        .find(|(n, _, _)| fold(n) == key)
        .map(|(n, major, minor)| FontScheme {
            name: (*n).to_owned(),
            major: (*major).to_owned(),
            minor: (*minor).to_owned(),
        })
}

/// A colour slot name as PowerPoint's Customize Colors dialog or the XML spells it.
pub fn color_slot(name: &str) -> Option<&'static str> {
    let key = fold(name);
    let alias = match key.as_str() {
        "text1" | "dark1" | "tx1" => "dk1",
        "background1" | "light1" | "bg1" => "lt1",
        "text2" | "dark2" | "tx2" => "dk2",
        "background2" | "light2" | "bg2" => "lt2",
        "hyperlink" => "hlink",
        "followedhyperlink" => "folhlink",
        other => other,
    };
    COLOR_SLOTS
        .iter()
        .find(|s| s.to_ascii_lowercase() == alias)
        .copied()
}

/// `RRGGBB` from `#rgb`, `#rrggbb` or `rrggbb`.
pub fn hex_color(value: &str) -> Option<String> {
    let v = value.trim().trim_start_matches('#');
    let full = match v.len() {
        3 => v.chars().flat_map(|c| [c, c]).collect::<String>(),
        6 => v.to_owned(),
        _ => return None,
    };
    full.chars()
        .all(|c| c.is_ascii_hexdigit())
        .then(|| full.to_ascii_uppercase())
}

/// What `design.theme`, `design.colors` or `design.fonts` asks for, on top of `next`, the changes made so far.
pub fn variant_from_args(
    id: &str,
    args: &Value,
    mut next: ThemeVariant,
) -> Result<ThemeVariant, EditError> {
    if id == "design.theme" {
        let name = args
            .get("theme")
            .or_else(|| args.get("value"))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                EditError::refused("theme_args", format!("{id}: give a `theme` name"))
            })?;
        let (_, colors, fonts) = builtin_theme(name).ok_or_else(|| {
            EditError::refused(
                "theme_unknown",
                format!("{id}: `{name}` is not a built-in theme"),
            )
        })?;
        next.colors = Some(colors);
        next.fonts = Some(fonts);
        return Ok(next);
    }
    let refuse = |code: &'static str, message: String| EditError::refused(code, message);
    let obj = args.as_object().cloned().unwrap_or_default();
    let fonts = id == "design.fonts";
    let accepted: &[&str] = if fonts {
        &["scheme", "heading", "body", "name"]
    } else {
        &["scheme", "colors", "name"]
    };
    if let Some(key) = obj.keys().find(|k| !accepted.contains(&k.as_str())) {
        return Err(refuse(
            "theme_variant_args",
            format!("{id}: argument `{key}` is not accepted"),
        ));
    }
    let scheme = obj.get("scheme").and_then(Value::as_str);
    let custom_name = obj
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned);
    if fonts {
        let chosen = match scheme {
            Some(name) => builtin_fonts(name).ok_or_else(|| {
                refuse(
                    "theme_font_scheme",
                    format!("{id}: `{name}` is not a built-in font scheme"),
                )
            })?,
            None => {
                let face = |key: &str| {
                    obj.get(key)
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|f| !f.is_empty() && f.len() <= 31)
                        .map(str::to_owned)
                };
                let (Some(major), Some(minor)) = (face("heading"), face("body")) else {
                    return Err(refuse(
                        "theme_variant_args",
                        format!("{id}: give a `scheme`, or `heading` and `body` font names (up to 31 characters)"),
                    ));
                };
                FontScheme {
                    name: custom_name.unwrap_or_else(|| "Custom".to_owned()),
                    major,
                    minor,
                }
            }
        };
        next.fonts = Some(chosen);
    } else {
        let chosen = match (scheme, obj.get("colors")) {
            (Some(name), None) => builtin_colors(name).ok_or_else(|| {
                refuse(
                    "theme_color_scheme",
                    format!("{id}: `{name}` is not a built-in colour scheme"),
                )
            })?,
            (None, Some(Value::Object(map))) if !map.is_empty() => {
                let mut colors = std::collections::BTreeMap::new();
                for (key, value) in map {
                    let slot = color_slot(key).ok_or_else(|| {
                        refuse(
                            "theme_color_slot",
                            format!("{id}: `{key}` is not a theme colour (dk1, lt1, dk2, lt2, accent1..accent6, hlink, folHlink)"),
                        )
                    })?;
                    let hex = value.as_str().and_then(hex_color).ok_or_else(|| {
                        refuse(
                            "theme_color_value",
                            format!("{id}: `{key}` needs a colour like #4472C4"),
                        )
                    })?;
                    colors.insert(slot.to_owned(), hex);
                }
                // A custom set starts from the colours chosen so far.
                if let Some(prev) = &next.colors {
                    for (slot, hex) in &prev.colors {
                        colors.entry(slot.clone()).or_insert_with(|| hex.clone());
                    }
                }
                ColorScheme {
                    name: custom_name.unwrap_or_else(|| "Custom".to_owned()),
                    colors,
                }
            }
            _ => {
                return Err(refuse(
                    "theme_variant_args",
                    format!("{id}: give a `scheme` name or a `colors` object, not both"),
                ))
            }
        };
        next.colors = Some(chosen);
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: a built-in scheme missing a slot, or a lookup that needs the exact spelling.
    #[test]
    fn catches_builtin_scheme_lookup() {
        let office = builtin_colors("office 2013-2022").expect("listed");
        assert_eq!(office.colors.len(), 12);
        assert_eq!(office.colors["accent1"], "4472C4");
        assert_eq!(
            builtin_fonts("franklin gothic").unwrap().minor,
            "Franklin Gothic Book"
        );
        assert_eq!(color_slot("Text/Background - Dark 2"), None);
        assert_eq!(color_slot("Accent 3"), Some("accent3"));
        assert_eq!(color_slot("Followed Hyperlink"), Some("folHlink"));
        assert_eq!(hex_color("#0af").as_deref(), Some("00AAFF"));
        assert_eq!(hex_color("zzzzzz"), None);
    }
}
