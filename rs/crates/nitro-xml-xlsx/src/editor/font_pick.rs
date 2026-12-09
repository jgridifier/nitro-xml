// SPDX-License-Identifier: MIT
//! Home's Font and Font Size boxes (#1189): `home.font-name=<face>` and `home.font-size=<pt>` carry the typed or picked
//! value in the id, as the colour menus do. A size that is not a plain number from 1 to 409, or a name that is empty or
//! longer than Excel's 31 characters, is refused with an [`EditError::Refused`]; nothing is defaulted or clamped.

use serde_json::{json, Value};

use super::commands::SelectionTarget;
use crate::edit::host::XlsxHost;
use crate::styles::style_at;
use nitro_xml_opc::edit::EditError;

pub const FONT_NAME: &str = "home.font-name";
pub const FONT_SIZE: &str = "home.font-size";

/// Excel's largest font size, in points.
pub const MAX_SIZE: f64 = 409.0;
/// Excel's longest font name, in characters.
pub const MAX_NAME_CHARS: usize = 31;

/// `home.font-name=Arial` -> `("home.font-name", "Arial")`; `None` for any other id.
pub fn split_font_id(id: &str) -> Option<(&'static str, &str)> {
    let (command, value) = id.split_once('=')?;
    match command {
        FONT_NAME => Some((FONT_NAME, value)),
        FONT_SIZE => Some((FONT_SIZE, value)),
        _ => None,
    }
}

/// The active cell's font name and size, as Home's boxes show them (`None`: the style does not say).
pub fn active_font(host: &XlsxHost, target: &SelectionTarget) -> (Option<String>, Option<f64>) {
    let style_id = host.sheet(target.sheet).ok().and_then(|sheet| {
        sheet
            .cells
            .iter()
            .find(|c| c.row == target.row && c.col == target.col)
            .and_then(|c| c.style_id)
    });
    let font = &style_at(&host.workbook.styles, style_id).font;
    (font.name.clone(), font.size)
}

/// The `applyStyle` patch for a pick, or the refusal that says what was wrong.
pub fn font_choice_patch(command: &str, value: &str) -> Result<Value, EditError> {
    let value = value.trim();
    if command == FONT_NAME {
        let chars = value.chars().count();
        if chars == 0 || chars > MAX_NAME_CHARS {
            return Err(EditError::refused(
                "font_name_invalid",
                format!("A font name is 1 to {MAX_NAME_CHARS} characters"),
            ));
        }
        // The file's theme-font link (`scheme`) would override the name, so a picked name drops it, as Excel does.
        return Ok(json!({ "font": { "name": value, "scheme": null } }));
    }
    let digits_only = !value.is_empty()
        && value.chars().all(|c| c.is_ascii_digit() || c == '.')
        && value.matches('.').count() <= 1;
    let size = if digits_only {
        value.parse::<f64>().ok()
    } else {
        None
    };
    match size {
        Some(n) if (1.0..=MAX_SIZE).contains(&n) => Ok(json!({ "font": { "size": n } })),
        _ => Err(EditError::refused(
            "font_size_invalid",
            format!("The font size must be a number from 1 to {MAX_SIZE}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_font_size_that_is_not_one_to_409_being_applied() {
        // Catches: a typed size of 0, 410, "abc" or "1e2" reaching the cells (or being clamped) instead of refusing.
        for bad in [
            "", "abc", "0", "0.5", "410", "1e2", "-3", "12pt", "1.2.3", "NaN", "inf",
        ] {
            let e = font_choice_patch(FONT_SIZE, bad).expect_err(bad);
            assert_eq!(e.kind(), "font_size_invalid", "{bad}");
        }
        for good in ["1", "8", "10.5", " 11 ", "409"] {
            font_choice_patch(FONT_SIZE, good).expect(good);
        }
    }

    #[test]
    fn catches_font_name_keeping_the_theme_link_that_overrides_it() {
        // Catches: a picked name written next to the old `scheme="minor"`, so Excel still shows the theme font.
        let patch = font_choice_patch(FONT_NAME, "Arial").unwrap();
        assert_eq!(patch["font"]["name"], "Arial");
        assert!(patch["font"]["scheme"].is_null() && patch["font"].get("scheme").is_some());
        assert!(font_choice_patch(FONT_NAME, "   ").is_err());
    }
}
