// SPDX-License-Identifier: MIT
//! How a list marker looks (its typeface, colour and size), resolved in one place for shape text and table cells.
//!
//! PowerPoint takes each part of the marker's look from the first of these that sets it: the paragraph's own
//! `a:pPr`, then the list style (a `a:lstStyle` level, then the placeholder's layout and the master), so a
//! paragraph that sets only `a:buSzPct` still takes the colour and the typeface the list style gives.

use nitro_xml_opc::drawingml::DrawingColor;
use nitro_xml_opc::xml::{ns, Element};

use crate::inheritance::child_local;
use crate::level_style::{parse_level_bullet_from_ppr, PlaceholderTextLevelStyle};

/// A marker colour: already a CSS colour, or a colour the painter still resolves against the slide's theme.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MarkerColor {
    Css(String),
    Drawing(DrawingColor),
}

/// What one layer (a paragraph's `a:pPr`, or a list style level) says about the marker. `None` is "not said here".
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct MarkerStyle {
    /// `a:buFont/@typeface` as written (a theme font token such as `+mj-lt` is the caller's to resolve).
    pub typeface: Option<String>,
    pub color: Option<MarkerColor>,
    /// `a:buSzPct` as a percentage of the text size.
    pub size_pct: Option<f64>,
}

/// Turns an `a:buClr` element into a CSS colour.
pub(crate) type CssColorOf<'a> = &'a dyn Fn(&Element) -> Option<String>;

impl MarkerStyle {
    /// The marker look an `a:pPr` (or `a:defPPr`, `a:lvlNpPr`) sets. `css_color` turns a `a:buClr` into a CSS colour
    /// where the caller can do it (a table cell, which knows its theme); without it the colour is kept for the painter.
    pub fn from_ppr(p_pr: &Element, css_color: Option<CssColorOf<'_>>) -> Self {
        let mut style = Self::from_level(&parse_level_bullet_from_ppr(p_pr));
        if let (Some(css), Some(bu_clr)) = (css_color, child_local(p_pr, "buClr", ns::A)) {
            style.color = css(bu_clr).map(MarkerColor::Css);
        }
        style
    }

    /// The marker look a merged list style level sets.
    pub fn from_level(level: &PlaceholderTextLevelStyle) -> Self {
        let color = match (&level.bullet_color_hex, &level.bullet_color) {
            (Some(hex), _) => Some(MarkerColor::Css(hex.clone())),
            (None, Some(color)) => Some(MarkerColor::Drawing(color.clone())),
            (None, None) => None,
        };
        Self {
            typeface: level.bullet_font_family.clone(),
            color,
            size_pct: level.bullet_size_pct,
        }
    }

    /// This layer over `lower`: each part this layer leaves unsaid comes from `lower`.
    pub fn over(self, lower: Self) -> Self {
        Self {
            typeface: self.typeface.or(lower.typeface),
            color: self.color.or(lower.color),
            size_pct: self.size_pct.or(lower.size_pct),
        }
    }
}

/// The marker look from `layers`, the paragraph's own first and the master's last.
pub(crate) fn resolve_marker_style(layers: impl IntoIterator<Item = MarkerStyle>) -> MarkerStyle {
    layers
        .into_iter()
        .fold(MarkerStyle::default(), |resolved, layer| {
            resolved.over(layer)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nitro_xml_opc::xml::parse_xml_str;

    fn ppr(xml: &str) -> Element {
        parse_xml_str(&format!(r#"<a:pPr xmlns:a="{}">{xml}</a:pPr>"#, ns::A))
            .expect("test xml parses")
            .root
    }

    // Catches: a paragraph that sets only the bullet size losing the colour and typeface the list style gives it (each part
    // is taken from the first layer that sets it, not the whole marker from the first layer that sets any part).
    #[test]
    fn a_paragraph_that_sets_only_the_size_keeps_the_list_styles_font_and_colour() {
        let direct = MarkerStyle::from_ppr(&ppr(r#"<a:buSzPct val="150000"/>"#), None);
        let list = MarkerStyle::from_ppr(
            &ppr(
                r#"<a:buClr><a:srgbClr val="FF0000"/></a:buClr><a:buSzPct val="80000"/><a:buFont typeface="Wingdings"/>"#,
            ),
            None,
        );
        let resolved = resolve_marker_style([direct, list]);
        assert_eq!(resolved.size_pct, Some(150.0));
        assert_eq!(resolved.typeface.as_deref(), Some("Wingdings"));
        assert_eq!(resolved.color, Some(MarkerColor::Css("#FF0000".to_owned())));
    }

    // Catches: a bullet size outside PowerPoint's 25% to 400% range (or `0`) shrinking the marker to nothing or blowing it up.
    #[test]
    fn a_bullet_size_outside_the_allowed_range_is_ignored() {
        for val in ["0", "10000", "500000", "x"] {
            let style = MarkerStyle::from_ppr(&ppr(&format!(r#"<a:buSzPct val="{val}"/>"#)), None);
            assert_eq!(style.size_pct, None, "buSzPct {val}");
        }
    }
}
