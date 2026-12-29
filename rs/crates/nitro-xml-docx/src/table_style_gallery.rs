// SPDX-License-Identifier: MIT
//! Word's built-in table styles for the Table Styles gallery: their definitions for `word/styles.xml`, written when a table first
//! uses one, and small sample tables of them for the gallery's pictures.

use serde_json::{json, Value};

use crate::table_visuals::{resolve_cell_visuals, CellPlacement};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// The Office theme's palette (Background 1, Text 1, Background 2, Text 2, Accent 1 to 6), for a document without a theme.
const OFFICE: [&str; 10] = [
    "FFFFFF", "000000", "E7E6E6", "44546A", "4472C4", "ED7D31", "A5A5A5", "FFC000", "5B9BD5",
    "70AD47",
];

/// Styles that come once, and families that come in black and in the six accents.
const PLAIN: [(&str, &str); 5] = [
    ("TableGrid", "Table Grid"),
    ("TableGridLight", "Grid Table Light"),
    ("PlainTable1", "Plain Table 1"),
    ("PlainTable2", "Plain Table 2"),
    ("PlainTable4", "Plain Table 4"),
];
const FAMILIES: [(&str, &str); 5] = [
    ("GridTable1Light", "Grid Table 1 Light"),
    ("GridTable4", "Grid Table 4"),
    ("GridTable5Dark", "Grid Table 5 Dark"),
    ("ListTable3", "List Table 3"),
    ("ListTable4", "List Table 4"),
];

/// Every style of the gallery: `(styleId, name in styles.xml)`, in the gallery's order.
pub fn built_in() -> Vec<(String, String)> {
    let plain = PLAIN.map(|(id, name)| (id.to_owned(), name.to_owned()));
    let mut out = plain.to_vec();
    for (id, name) in FAMILIES {
        out.push((id.to_owned(), name.to_owned()));
        for n in 1..=6 {
            out.push((format!("{id}-Accent{n}"), format!("{name} Accent {n}")));
        }
    }
    out
}

/// A theme colour as Word writes it: the resolved `RRGGBB` and the `w:theme*` attributes behind it.
struct Ink {
    hex: String,
    token: String,
    /// Tint (lighter) or shade (darker), 0 to 255.
    tint: Option<u8>,
    shade: Option<u8>,
}

impl Ink {
    fn new(palette: &[String], slot: usize, tint: Option<u8>, shade: Option<u8>) -> Self {
        let base = palette
            .get(slot)
            .map(String::as_str)
            .filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            .unwrap_or(OFFICE[slot]);
        let mut hex = String::new();
        for i in [0, 2, 4] {
            let c = f64::from(u8::from_str_radix(&base[i..i + 2], 16).unwrap_or(0));
            let c = match (tint, shade) {
                (Some(t), _) => 255.0 - (255.0 - c) * f64::from(t) / 255.0,
                (_, Some(s)) => c * f64::from(s) / 255.0,
                _ => c,
            };
            hex.push_str(&format!("{:02X}", c.round() as u8));
        }
        let token = ["background1", "text1", "background2", "text2"]
            .get(slot)
            .map_or_else(|| format!("accent{}", slot - 3), |t| (*t).to_owned());
        Self {
            hex,
            token,
            tint,
            shade,
        }
    }

    fn attrs(&self, value: &str, theme: &str) -> String {
        let mut out = format!(r#" w:{value}="{}" w:{theme}="{}""#, self.hex, self.token);
        // `w:themeFillTint` on a fill, `w:themeTint` on a line or text.
        let prefix = if theme == "themeFill" {
            "themeFill"
        } else {
            "theme"
        };
        if let Some(t) = self.tint {
            out.push_str(&format!(r#" w:{prefix}Tint="{t:02X}""#));
        }
        if let Some(s) = self.shade {
            out.push_str(&format!(r#" w:{prefix}Shade="{s:02X}""#));
        }
        out
    }

    fn line(&self, side: &str, style: &str, size: u32) -> String {
        format!(
            r#"<w:{side} w:val="{style}" w:sz="{size}" w:space="0"{}/>"#,
            self.attrs("color", "themeColor")
        )
    }

    fn fill(&self) -> String {
        format!(
            r#"<w:shd w:val="clear" w:color="auto"{}/>"#,
            self.attrs("fill", "themeFill")
        )
    }
}

fn region(kind: &str, run: &str, cell: &str) -> String {
    let run = if run.is_empty() {
        String::new()
    } else {
        format!("<w:rPr>{run}</w:rPr>")
    };
    format!(
        r#"<w:tblStylePr w:type="{kind}">{run}<w:tblPr/><w:tcPr>{cell}</w:tcPr></w:tblStylePr>"#
    )
}

fn sides(ink: &Ink, names: &[&str]) -> String {
    names.iter().map(|s| ink.line(s, "single", 4)).collect()
}

fn cell_borders(lines: &str) -> String {
    format!("<w:tcBorders>{lines}</w:tcBorders>")
}

const ALL: &[&str] = &["top", "left", "bottom", "right", "insideH", "insideV"];
const BOLD: &str = "<w:b/><w:bCs/>";

/// The `w:style` element of a gallery style in the colours `palette` (ten `RRGGBB`, the theme's). `None` for another id.
pub fn style_xml(id: &str, palette: &[String]) -> Option<String> {
    let (_, name) = built_in().into_iter().find(|(i, _)| i == id)?;
    let (family, accent) = match id.split_once("-Accent") {
        Some((family, n)) => (family, n.parse::<usize>().ok()?),
        None => (id, 0),
    };
    // Black is Text 1; the accents follow Text 2.
    let slot = if accent == 0 { 1 } else { accent + 3 };
    let ink = |tint, shade| Ink::new(palette, slot, tint, shade);
    let white = Ink::new(palette, 0, None, None);
    let on_dark = format!(r#"{BOLD}<w:color{}/>"#, white.attrs("val", "themeColor"));
    let bold = |kinds: &[&str]| -> String { kinds.iter().map(|k| region(k, BOLD, "")).collect() };
    let banded = |cell: &str| -> String {
        ["band1Vert", "band1Horz"]
            .iter()
            .map(|k| region(k, "", cell))
            .collect()
    };
    let grey = Ink::new(palette, 0, None, Some(0xBF));
    let light = Ink::new(palette, 0, None, Some(0xF2));
    let (lines, regions) = match family {
        "TableGrid" => {
            let plain = ALL
                .iter()
                .map(|s| format!(r#"<w:{s} w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#))
                .collect();
            (plain, String::new())
        }
        "TableGridLight" => (sides(&grey, ALL), String::new()),
        "PlainTable1" => (
            sides(&grey, ALL),
            [
                bold(&["firstRow"]),
                region(
                    "lastRow",
                    BOLD,
                    &cell_borders(&grey.line("top", "double", 4)),
                ),
                bold(&["firstCol", "lastCol"]),
                banded(&light.fill()),
            ]
            .concat(),
        ),
        "PlainTable2" => {
            let mid = Ink::new(palette, 1, Some(0x80), None);
            let edge = |k: &str, names: &[&str]| region(k, "", &cell_borders(&sides(&mid, names)));
            (
                sides(&mid, &["top", "bottom"]),
                [
                    region(
                        "firstRow",
                        BOLD,
                        &cell_borders(&mid.line("bottom", "single", 4)),
                    ),
                    region(
                        "lastRow",
                        BOLD,
                        &cell_borders(&mid.line("top", "single", 4)),
                    ),
                    bold(&["firstCol", "lastCol"]),
                    edge("band1Vert", &["left", "right"]),
                    edge("band1Horz", &["top", "bottom"]),
                ]
                .concat(),
            )
        }
        "PlainTable4" => (
            String::new(),
            [
                bold(&["firstRow", "lastRow", "firstCol", "lastCol"]),
                banded(&light.fill()),
            ]
            .concat(),
        ),
        "GridTable1Light" => {
            let strong = ink(Some(0x99), None);
            (
                sides(&ink(Some(0x66), None), ALL),
                [
                    region(
                        "firstRow",
                        BOLD,
                        &cell_borders(&strong.line("bottom", "single", 12)),
                    ),
                    region(
                        "lastRow",
                        BOLD,
                        &cell_borders(&strong.line("top", "double", 2)),
                    ),
                    bold(&["firstCol", "lastCol"]),
                ]
                .concat(),
            )
        }
        "GridTable4" => {
            let full = ink(None, None);
            (
                sides(&ink(Some(0x99), None), ALL),
                [
                    region(
                        "firstRow",
                        &on_dark,
                        &(cell_borders(&sides(&full, &["top", "left", "bottom", "right"]))
                            + &full.fill()),
                    ),
                    region(
                        "lastRow",
                        BOLD,
                        &cell_borders(&full.line("top", "double", 4)),
                    ),
                    bold(&["firstCol", "lastCol"]),
                    banded(&ink(Some(0x33), None).fill()),
                ]
                .concat(),
            )
        }
        "GridTable5Dark" => {
            let full = ink(None, None).fill();
            let dark: String = ["firstRow", "lastRow", "firstCol", "lastCol"]
                .iter()
                .map(|k| region(k, &on_dark, &full))
                .collect();
            (
                sides(&white, ALL),
                dark + &banded(&ink(Some(0x66), None).fill()),
            )
        }
        "ListTable3" => {
            let full = ink(None, None);
            (
                sides(&full, &["top", "left", "bottom", "right"]),
                [
                    region("firstRow", &on_dark, &full.fill()),
                    region(
                        "lastRow",
                        BOLD,
                        &cell_borders(&full.line("top", "double", 4)),
                    ),
                    bold(&["firstCol", "lastCol"]),
                    region(
                        "band1Vert",
                        "",
                        &cell_borders(&sides(&full, &["left", "right"])),
                    ),
                    region(
                        "band1Horz",
                        "",
                        &cell_borders(&sides(&full, &["top", "bottom"])),
                    ),
                ]
                .concat(),
            )
        }
        "ListTable4" => {
            let full = ink(None, None);
            (
                sides(
                    &ink(Some(0x99), None),
                    &["top", "left", "bottom", "right", "insideH"],
                ),
                [
                    region("firstRow", &on_dark, &full.fill()),
                    region(
                        "lastRow",
                        BOLD,
                        &cell_borders(&ink(Some(0x99), None).line("top", "double", 4)),
                    ),
                    bold(&["firstCol", "lastCol"]),
                    banded(&ink(Some(0x33), None).fill()),
                ]
                .concat(),
            )
        }
        _ => return None,
    };
    let shade = if family == "GridTable5Dark" {
        ink(Some(0x33), None).fill()
    } else {
        String::new()
    };
    let borders = if lines.is_empty() {
        String::new()
    } else {
        format!("<w:tblBorders>{lines}</w:tblBorders>")
    };
    let whole = if shade.is_empty() {
        String::new()
    } else {
        format!("<w:tcPr>{shade}</w:tcPr>")
    };
    Some(format!(
        r#"<w:style w:type="table" w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="TableNormal"/><w:uiPriority w:val="49"/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:tblPr><w:tblStyleRowBandSize w:val="1"/><w:tblStyleColBandSize w:val="1"/>{borders}</w:tblPr>{whole}{regions}</w:style>"#
    ))
}

/// `TableNormal`, which every table style is based on.
pub(crate) const TABLE_NORMAL: &str = r#"<w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:uiPriority w:val="99"/><w:semiHidden/><w:unhideWhenUsed/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style>"#;

const ROWS: usize = 5;
const COLS: usize = 5;

/// The gallery's pictures: each style on a sample table with a header row, a first column and banded rows. `rows`, `cols`, and
/// for each style its name, title and cells (`fill`, `text`, `bold`, and the lines `top`, `bottom`, `left`, `right`).
pub fn gallery_json(palette: &[String]) -> Value {
    let all = built_in();
    let xml: String = all
        .iter()
        .filter_map(|(id, _)| style_xml(id, palette))
        .collect();
    let catalog =
        crate::parse_table_style_catalog(&format!(r#"<w:styles xmlns:w="{W}">{xml}</w:styles>"#));
    let look = json!({ "firstRow": true, "lastRow": false, "firstColumn": true, "lastColumn": false,
        "noHBand": false, "noVBand": true });
    let hex = |v: Option<&Value>| {
        v.and_then(Value::as_str)
            .map(|s| format!("#{}", s.trim_start_matches('#')))
            .filter(|s| s.len() == 7)
    };
    let line = |v: &Value, side: &str| {
        let l = v.get("borders")?.get(side)?;
        let style = l.get("style")?.as_str()?;
        (!matches!(style, "none" | "nil")).then(|| {
            json!({
                "color": hex(l.get("color")).unwrap_or_else(|| "#000000".into()),
                "medium": l.get("sizeEighthPoints").and_then(Value::as_f64).unwrap_or(4.0) >= 12.0,
            })
        })
    };
    let styles: Vec<Value> = all
        .iter()
        .map(|(id, name)| {
            let table = json!({ "style": id, "look": look });
            let cells: Vec<Vec<Value>> = (0..ROWS)
                .map(|row| {
                    (0..COLS)
                        .map(|column| {
                            let at = CellPlacement {
                                row,
                                last_row: row,
                                column,
                                last_column: column,
                                row_count: ROWS,
                                column_count: COLS,
                            };
                            let v = resolve_cell_visuals(&table, &json!({}), &at, Some(&catalog));
                            let run = v.get("run");
                            json!({
                                "fill": hex(v.get("shadingFill")),
                                "text": hex(run.and_then(|r| r.get("color"))),
                                "bold": run.and_then(|r| r.get("bold")).is_some(),
                                "top": line(&v, "top"),
                                "bottom": line(&v, "bottom"),
                                "left": line(&v, "left"),
                                "right": line(&v, "right"),
                            })
                        })
                        .collect()
                })
                .collect();
            let title = match name.rsplit_once(" Accent ") {
                Some((family, n)) => format!("{family} - Accent {n}"),
                None if name == "Grid Table Light" => "Table Grid Light".to_owned(),
                None => name.clone(),
            };
            json!({ "name": id, "title": title, "cells": cells })
        })
        .collect();
    json!({ "schema": 1, "rows": ROWS, "cols": COLS, "styles": styles })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_a_table_style_without_its_definition_or_drawn_blank() {
        // Catches: a gallery style whose XML is not well formed, that is missing from the pictures, or a coloured style drawn without its header fill, white text and bands.
        let palette: Vec<String> = OFFICE.iter().map(|s| (*s).to_owned()).collect();
        let gallery = gallery_json(&palette);
        let styles = gallery["styles"].as_array().unwrap();
        assert_eq!(styles.len(), built_in().len());
        let grid4 = styles
            .iter()
            .find(|s| s["name"] == "GridTable4-Accent1")
            .unwrap();
        assert_eq!(grid4["cells"][0][0]["fill"], "#4472C4");
        assert_eq!(grid4["cells"][0][0]["text"], "#FFFFFF");
        // Bands start under the header row, as Word counts them.
        assert_eq!(grid4["cells"][1][1]["fill"], "#DAE3F3");
        assert_eq!(grid4["cells"][2][1]["fill"], Value::Null);
        assert_eq!(grid4["cells"][2][0]["bold"], true);
        // The header row's thick line runs under every cell of the row.
        let light = styles
            .iter()
            .find(|s| s["name"] == "GridTable1Light")
            .unwrap();
        assert_eq!(light["cells"][0][2]["bottom"]["medium"], true);
        for (id, _) in built_in() {
            let xml = style_xml(&id, &palette).unwrap();
            let doc = format!(r#"<w:styles xmlns:w="{W}">{xml}</w:styles>"#);
            nitro_xml_opc::xml::parse_xml_str(&doc).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        assert!(style_xml("Nope", &palette).is_none());
    }
}
