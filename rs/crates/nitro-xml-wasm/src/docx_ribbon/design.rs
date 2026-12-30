// SPDX-License-Identifier: MIT
//! The Design tab: the theme's colours and fonts, watermark, page colour and page borders.

use nitro_xml_docx::edit::home::Color;
use nitro_xml_pptx::edit::theme_variant::{variant_from_args, BUILTIN_COLORS, BUILTIN_FONTS};
use serde_json::{json, Value};

use super::Item;
use crate::docx::DocxState;
use crate::office_edit::{esc, OfficeEffect};

pub(super) const ITEMS: &[Item] = &[
    ("design.theme", "Themes"),
    ("design.colors", "Colors"),
    ("design.fonts", "Fonts"),
    ("design.watermark", "Watermark"),
    ("design.page-color", "Page Color"),
    ("design.page-borders", "Page Borders"),
];

/// Line styles of a page border the page shows, by Word's names.
const BORDERS: &[&str] = &["single", "double", "dashed", "dotted", "thick"];

impl DocxState {
    pub(super) fn design_command(
        &mut self,
        name: &str,
        arg: Option<&str>,
    ) -> Option<Result<OfficeEffect, String>> {
        let arg = arg.unwrap_or("");
        Some(match name {
            "design.theme" | "design.colors" | "design.fonts" => self.theme(name, arg),
            "design.watermark" => self.watermark(arg),
            "design.page-color" => self.page_color(arg),
            "design.page-borders" => self.page_borders(arg),
            _ => return None,
        })
    }

    /// The argument PowerPoint's Design tab sends for the same menus.
    fn theme(&mut self, id: &str, arg: &str) -> Result<OfficeEffect, String> {
        if self.session.model.theme.is_none() {
            return Err(
                "theme_missing: This document has no theme, so its colors and fonts are set on the text itself"
                    .into(),
            );
        }
        let args = match serde_json::from_str::<Value>(arg) {
            Ok(v @ Value::Object(_)) => v,
            _ if id == "design.theme" => json!({ "theme": arg }),
            _ => json!({ "scheme": arg }),
        };
        let chosen =
            variant_from_args(id, &args, Default::default()).map_err(crate::docx_edit::edit_err)?;
        let mut op = json!({ "op": "theme" });
        if let Some(colors) = chosen.colors {
            op["colors"] = json!({ "name": colors.name, "colors": colors.colors });
        }
        if let Some(fonts) = chosen.fonts {
            op["fonts"] = json!({ "name": fonts.name, "major": fonts.major, "minor": fonts.minor });
        }
        self.push_package_op("theme", op)
    }

    /// `{"text","diagonal"?,"faint"?,"color"?}`, the text alone, or `none`.
    fn watermark(&mut self, arg: &str) -> Result<OfficeEffect, String> {
        let spec = match serde_json::from_str::<Value>(arg) {
            Ok(v @ Value::Object(_)) => v,
            _ if arg == "none" => json!({ "text": "" }),
            _ => json!({ "text": arg }),
        };
        let text = spec
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if text.is_empty() && arg != "none" {
            return Err("watermark_invalid: Type the watermark's text".into());
        }
        if text.chars().count() > 60 {
            return Err("watermark_invalid: a watermark has 60 letters at most".into());
        }
        let color = spec
            .get("color")
            .and_then(Value::as_str)
            .unwrap_or("silver");
        if !matches!(color, "silver" | "gray" | "red" | "blue" | "black") {
            return Err("watermark_invalid: the color is silver, gray, red, blue or black".into());
        }
        let flag = |key: &str| spec.get(key).and_then(Value::as_bool).unwrap_or(true);
        self.push_package_op(
            "watermark",
            json!({ "op": "watermark", "text": text, "color": color, "diagonal": flag("diagonal"), "faint": flag("faint") }),
        )
    }

    fn page_color(&mut self, arg: &str) -> Result<OfficeEffect, String> {
        let hex = match arg {
            "none" | "" => String::new(),
            color => Color::parse(color, self.session.model.theme.as_ref())?.hex,
        };
        self.push_package_op("page color", json!({ "op": "pageColor", "color": hex }))
    }

    /// `none`, or a line style and its width in points: `double:1.5`. Every section gets it.
    fn page_borders(&mut self, arg: &str) -> Result<OfficeEffect, String> {
        let (style, width) = arg.split_once(':').unwrap_or((arg, "0.5"));
        let borders = if style == "none" {
            json!({})
        } else {
            let width: f64 = width.parse().unwrap_or(0.0);
            if !BORDERS.contains(&style) || !(0.25..=6.0).contains(&width) {
                return Err(
                    "page_borders_invalid: single, double, dashed, dotted, thick or none, then a width of 0.25 to 6 points"
                        .into(),
                );
            }
            json!({ "style": style, "size": (width * 8.0).round() as i64, "color": "auto" })
        };
        self.push_package_op(
            "page borders",
            json!({ "op": "section", "at": "*", "borders": borders }),
        )
    }

    /// `data-pthc` / `data-pthf`: the names of the theme's colour and font sets when they are Office's, for the menus'
    /// checks (PowerPoint's chrome has the same names). `data-wpgb`: the page border's line. `data-wmark`: the watermark's words.
    pub(super) fn design_state(&self) -> String {
        if self.edit.is_none() {
            return String::new();
        }
        let model = &self.session.model;
        let theme = model.theme.as_ref();
        let color = |slot: &str| theme.and_then(|t| t["colors"][slot].as_str());
        // dk1 and lt1 are black and white in every set.
        let slots = [
            "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
        ];
        let colors = BUILTIN_COLORS.iter().find(|(_, set)| {
            slots.iter().zip(&set[2..10]).all(|(slot, hex)| {
                color(slot).is_some_and(|c| c.trim_start_matches('#').eq_ignore_ascii_case(hex))
            })
        });
        let face = |set: &str| theme.and_then(|t| t["fonts"][set]["latin"].as_str());
        let fonts = BUILTIN_FONTS
            .iter()
            .find(|(_, major, minor)| face("major") == Some(major) && face("minor") == Some(minor));
        let section = model.sections.as_ref().and_then(|s| s.first());
        let border = section.and_then(|s| {
            let top = s.get("pageBorders")?.get("top")?;
            Some(format!(
                "{}:{}",
                top.get("style")?.as_str()?,
                top.get("sizeEighthPoints")?.as_f64()? / 8.0
            ))
        });
        let mark = section.and_then(|s| watermark_in(s.get("headers")?));
        format!(
            "<span hidden data-pthc=\"{}\" data-pthf=\"{}\" data-wpgb=\"{}\" data-wmark=\"{}\"></span>",
            esc(colors.map_or("", |c| c.0)),
            esc(fonts.map_or("", |f| f.0)),
            esc(border.as_deref().unwrap_or("none")),
            esc(mark.unwrap_or("none")),
        )
    }
}

/// The words of the watermark a header holds.
pub(super) fn watermark_in(v: &Value) -> Option<&str> {
    match v {
        Value::Object(o) => match o.get("watermark") {
            Some(mark) => mark.get("text").and_then(Value::as_str),
            None => o.values().find_map(watermark_in),
        },
        Value::Array(a) => a.iter().find_map(watermark_in),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::docx::DocxState;

    const NOTES: &[u8] = include_bytes!("../../../../../demo/samples/notes.docx");

    #[test]
    fn design_changes_reach_the_page_and_the_menus_and_undo_takes_them_back() {
        // Catches: a theme that changes the file and not the page, a menu that ticks nothing after a pick, or undo leaving a watermark.
        let mut s = DocxState::open(NOTES).expect("open");
        s.ensure_edit(NOTES).expect("edit");
        for id in [
            r#"design.colors={"scheme":"Red"}"#,
            r#"design.fonts={"scheme":"Georgia"}"#,
            "design.watermark=DRAFT",
            "design.page-color=scheme:accent1:20000:80000",
            "design.page-borders=double:1.5",
        ] {
            s.dispatch_chrome(id)
                .unwrap_or_else(|e| panic!("{id}: {e}"));
            s.refresh_view(NOTES).expect("refresh");
        }
        let state = s.design_state();
        for part in [
            "data-pthc=\"Red\"",
            "data-pthf=\"Georgia\"",
            "data-wpgb=\"double:1.5\"",
            "data-wmark=\"DRAFT\"",
        ] {
            assert!(state.contains(part), "{part} not in {state}");
        }
        assert!(s.session.model.page_background.is_some());
        assert_eq!(s.session.page_borders.len(), 1);
        for _ in 0..5 {
            s.dispatch_chrome("edit.undo").expect("undo");
            s.refresh_view(NOTES).expect("refresh");
        }
        assert_eq!(s.save_bytes(NOTES).expect("save"), NOTES);
        assert!(s.dispatch_chrome("design.watermark=").is_err());
    }
}
