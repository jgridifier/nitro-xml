// SPDX-License-Identifier: MIT
//! Built-in PivotTable styles (`PivotStyleLight1..28`, `PivotStyleMedium1..28`,
//! `PivotStyleDark1..28`) as per-cell look.
//!
//! The ECMA-376 preset table-style definitions are not in the repo, so the families are modelled
//! from how Excel draws them: which parts of a pivot (header band, row labels, subheadings,
//! subtotals, grand total row and column, stripes) take which fill, bold and line, in the
//! style's colour (`dk1`, or `accent1..6` by the number's position in its group of seven).
//! `PivotStyleLight16`, the style Excel gives a new pivot, is the reference look; the other
//! families follow the same structure and are an approximation of the preset colours.

use crate::model::{Border, BorderEdge, Color, DifferentialStyle, Fill, Font};
use crate::pivot::{ItemKind, PivotCellRole, PivotTable};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Layer {
    bold: bool,
    text: Option<ThemeColor>,
    fill: Option<ThemeColor>,
    top: bool,
    bottom: bool,
}

/// A theme colour with a tint, so the look follows the workbook's theme.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ThemeColor {
    theme: u8,
    tint: f64,
}

impl ThemeColor {
    fn color(self) -> Color {
        Color {
            rgb: None,
            theme: Some(f64::from(self.theme)),
            tint: (self.tint != 0.0).then_some(self.tint),
            indexed: None,
            auto: None,
        }
    }
}

const WHITE: ThemeColor = ThemeColor {
    theme: 0,
    tint: 0.0,
};

/// The resolved look of one built-in pivot style.
#[derive(Debug, Clone, PartialEq)]
pub struct PivotLook {
    line: ThemeColor,
    /// Outer edges of the whole table: top, bottom, left, right.
    outline: [bool; 4],
    whole_fill: Option<ThemeColor>,
    header: Layer,
    first_col: Layer,
    last_col: Layer,
    subheading: Layer,
    subtotal: Layer,
    total: Layer,
    row_stripe: Layer,
    col_stripe: Layer,
}

/// Colour of a style number's position in its group of seven: 0 is `dk1`, 1..6 are accents.
fn palette(n: u32) -> (ThemeColor, ThemeColor, ThemeColor) {
    let k = (n - 1) % 7;
    let theme = if k == 0 { 1 } else { 3 + k as u8 };
    let solid = ThemeColor { theme, tint: 0.0 };
    // Excel's light tints: 80% for the accents, a lighter grey for dk1.
    let pale = ThemeColor {
        theme,
        tint: if k == 0 { 0.85 } else { 0.7999816888943144 },
    };
    let mid = ThemeColor {
        theme,
        tint: if k == 0 { 0.65 } else { 0.5999938962981048 },
    };
    (solid, pale, mid)
}

/// The look of a built-in pivot style name, or `None` for any other name.
pub fn look_for_style(name: &str) -> Option<PivotLook> {
    let (family, number) = [
        ("light", "PivotStyleLight"),
        ("medium", "PivotStyleMedium"),
        ("dark", "PivotStyleDark"),
    ]
    .iter()
    .find_map(|(family, prefix)| name.strip_prefix(prefix).map(|n| (*family, n)))?;
    let n: u32 = number.parse().ok().filter(|n| (1..=28).contains(n))?;
    let group = (n - 1) / 7;
    let (solid, pale, mid) = palette(n);
    let none = Layer::default();
    let bold = Layer { bold: true, ..none };
    let look = match family {
        "light" => {
            let header_fill = |fill: Option<ThemeColor>, text: Option<ThemeColor>| Layer {
                bold: true,
                fill,
                text,
                bottom: true,
                ..none
            };
            let (outline, header) = match group {
                // Light 1..7: rules above and below the table, bold header over a rule.
                0 => ([true, true, false, false], header_fill(None, None)),
                // Light 8..14: solid coloured header, boxed table.
                1 => (
                    [true, true, true, true],
                    header_fill(Some(solid), Some(WHITE)),
                ),
                // Light 15..21: tinted header (16 is Excel's default pivot style).
                2 => ([false, false, false, false], header_fill(Some(pale), None)),
                // Light 22..28: boxed table, ruled header.
                _ => ([true, true, true, true], header_fill(None, None)),
            };
            PivotLook {
                line: solid,
                outline,
                whole_fill: None,
                header,
                first_col: none,
                last_col: bold,
                subheading: bold,
                subtotal: Layer { top: true, ..bold },
                total: Layer { top: true, ..bold },
                row_stripe: Layer {
                    fill: Some(pale),
                    ..none
                },
                col_stripe: Layer {
                    fill: Some(pale),
                    ..none
                },
            }
        }
        "medium" => PivotLook {
            line: solid,
            outline: [true, true, false, false],
            whole_fill: None,
            header: Layer {
                bold: true,
                fill: Some(solid),
                text: Some(WHITE),
                ..none
            },
            first_col: bold,
            last_col: bold,
            subheading: Layer {
                fill: Some(pale),
                ..bold
            },
            subtotal: Layer {
                fill: Some(pale),
                top: true,
                ..bold
            },
            total: Layer {
                fill: Some(pale),
                top: true,
                ..bold
            },
            row_stripe: Layer {
                fill: Some(pale),
                ..none
            },
            col_stripe: Layer {
                fill: Some(pale),
                ..none
            },
        },
        _ => PivotLook {
            line: solid,
            outline: [false, false, false, false],
            whole_fill: Some(mid),
            header: Layer {
                bold: true,
                fill: Some(solid),
                text: Some(WHITE),
                ..none
            },
            first_col: bold,
            last_col: bold,
            subheading: Layer {
                fill: Some(solid),
                text: Some(WHITE),
                ..bold
            },
            subtotal: Layer { top: true, ..bold },
            total: Layer {
                fill: Some(solid),
                text: Some(WHITE),
                top: true,
                ..bold
            },
            row_stripe: Layer {
                fill: Some(pale),
                ..none
            },
            col_stripe: Layer {
                fill: Some(pale),
                ..none
            },
        },
    };
    Some(look)
}

impl PivotLook {
    /// The look of one cell of `pivot`, from the layers its role selects, lowest first.
    pub fn style_at(&self, pivot: &PivotTable, role: &PivotCellRole) -> Option<DifferentialStyle> {
        let info = &pivot.style;
        let mut layers: Vec<Layer> = Vec::with_capacity(6);
        let is_data_cell = !role.header;
        if is_data_cell && info.show_row_stripes && role.data_row.is_some_and(|r| r % 2 == 0) {
            layers.push(self.row_stripe);
        }
        if is_data_cell && info.show_col_stripes && role.data_col.is_some_and(|c| c % 2 == 0) {
            layers.push(self.col_stripe);
        }
        if is_data_cell && role.label_col && info.show_row_headers {
            layers.push(self.first_col);
        }
        let row_kind = role.row_item.map(|i| pivot.row_items[i].kind);
        if is_data_cell && info.show_row_headers {
            if let Some(i) = role.row_item {
                if row_kind == Some(ItemKind::Data) && pivot.has_children(i) {
                    layers.push(self.subheading);
                }
            }
        }
        if is_data_cell && row_kind == Some(ItemKind::Subtotal) {
            layers.push(self.subtotal);
        }
        let grand_col = role
            .col_item
            .is_some_and(|i| pivot.col_items[i].kind == ItemKind::Grand);
        if is_data_cell && grand_col && info.show_last_column {
            layers.push(self.last_col);
        }
        if is_data_cell && row_kind == Some(ItemKind::Grand) {
            layers.push(self.total);
        }
        if role.header && info.show_col_headers {
            let mut header = self.header;
            // The rule sits under the last header row only.
            header.bottom = header.bottom && role.last_header_row;
            layers.push(header);
        }

        let mut bold = false;
        let mut text = None;
        let mut fill = self.whole_fill;
        let (mut top, mut bottom) = (false, false);
        for l in &layers {
            bold |= l.bold;
            text = l.text.or(text);
            fill = l.fill.or(fill);
            top |= l.top;
            bottom |= l.bottom;
        }
        let edge = || {
            Some(BorderEdge {
                style: "thin".into(),
                color: Some(self.line.color()),
            })
        };
        let border = Border {
            top: (top || (self.outline[0] && role.on_top_edge))
                .then(edge)
                .flatten(),
            bottom: (bottom || (self.outline[1] && role.on_bottom_edge))
                .then(edge)
                .flatten(),
            left: (self.outline[2] && role.on_left_edge).then(edge).flatten(),
            right: (self.outline[3] && role.on_right_edge).then(edge).flatten(),
            ..Border::default()
        };
        let has_border = border.top.is_some()
            || border.bottom.is_some()
            || border.left.is_some()
            || border.right.is_some();
        let font = (bold || text.is_some()).then(|| Font {
            name: None,
            size: None,
            bold: bold.then_some(true),
            italic: None,
            underline: None,
            strike: None,
            color: text.map(ThemeColor::color),
            vert_align: None,
            family: None,
            scheme: None,
        });
        let fill = fill.map(|c| Fill::Pattern {
            pattern: "solid".into(),
            fg_color: Some(c.color()),
            bg_color: None,
        });
        if font.is_none() && fill.is_none() && !has_border {
            return None;
        }
        Some(DifferentialStyle {
            font,
            fill,
            border: has_border.then_some(border),
            num_fmt: None,
        })
    }
}

/// A report of two outer items with an inner one each, and a grand total.
const SAMPLE: &str = r#"<pivotTableDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" name="Sample" cacheId="1"><location ref="A1:C6" firstHeaderRow="1" firstDataRow="1" firstDataCol="1"/><pivotFields count="2"><pivotField axis="axisRow"/><pivotField axis="axisRow"/></pivotFields><rowFields count="2"><field x="0"/><field x="1"/></rowFields><rowItems count="5"><i><x/></i><i r="1"><x/></i><i><x v="1"/></i><i r="1"><x/></i><i t="grand"><x/></i></rowItems><colItems count="2"><i><x/></i><i><x v="1"/></i></colItems><pivotTableStyleInfo showRowHeaders="1" showColHeaders="1" showRowStripes="0" showColStripes="0" showLastColumn="1"/></pivotTableDefinition>"#;

/// The built-in styles for the PivotTable Styles gallery, in the shape of [`crate::table_style::gallery_json`]: each as
/// the look of a small sample report in the workbook's theme.
pub fn gallery_json(theme: &crate::model::ThemePalette) -> serde_json::Value {
    use serde_json::{json, Value};

    let names = ["a".to_owned(), "b".to_owned()];
    let Ok(sample) = crate::pivot::parse_pivot_table(SAMPLE, &names, &mut |_| {}) else {
        return json!({ "rows": 0, "cols": 0, "styles": [] });
    };
    let (rows, cols) = (sample.location.end.row + 1, sample.location.end.col + 1);
    let families = ["Light", "Medium", "Dark"].into_iter();
    let styles: Vec<Value> = families
        .flat_map(|family| (1..=28).map(move |index| (family, index)))
        .filter_map(|(family, index)| {
            let name = format!("PivotStyle{family}{index}");
            let look = look_for_style(&name)?;
            let cell = |row: u32, col: u32| {
                let role = sample.role(row, col)?;
                let style = look.style_at(&sample, &role)?;
                Some(crate::table_style::drawn_cell(&style, theme))
            };
            let cells: Vec<Vec<Value>> = (0..rows)
                .map(|r| {
                    (0..cols)
                        .map(|c| cell(r, c).unwrap_or_else(|| json!({})))
                        .collect()
                })
                .collect();
            Some(json!({ "name": name, "family": family, "index": index, "cells": cells }))
        })
        .collect();
    json!({ "rows": rows, "cols": cols, "styles": styles })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gallery_draws_every_style_and_no_two_neighbours_alike() {
        // Catches: a gallery short of styles, or thumbnails that don't show what sets one style apart from the next.
        let theme = crate::workbook::default_theme();
        let all = gallery_json(&theme);
        let styles = all["styles"].as_array().expect("styles");
        assert_eq!(
            (styles.len(), &all["rows"], &all["cols"]),
            (84, &6.into(), &3.into())
        );
        for pair in styles.windows(2) {
            assert_ne!(
                pair[0]["cells"], pair[1]["cells"],
                "{} and {}",
                pair[0]["name"], pair[1]["name"]
            );
        }
        let default = styles
            .iter()
            .find(|s| s["name"] == "PivotStyleLight16")
            .expect("default");
        assert_eq!(default["cells"][0][0]["bold"], true);
        assert_eq!(default["cells"][5][0]["bold"], true);
    }

    #[test]
    fn only_built_in_pivot_style_names_resolve() {
        // Catches: a table-style name or an out-of-range number being treated as a pivot style.
        assert!(look_for_style("PivotStyleLight16").is_some());
        assert!(look_for_style("PivotStyleMedium28").is_some());
        assert!(look_for_style("PivotStyleDark1").is_some());
        assert!(look_for_style("PivotStyleLight29").is_none());
        assert!(look_for_style("PivotStyleLight0").is_none());
        assert!(look_for_style("TableStyleMedium2").is_none());
        assert!(look_for_style("PivotStyleLightx").is_none());
    }
}
