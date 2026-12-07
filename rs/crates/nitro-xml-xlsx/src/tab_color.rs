// SPDX-License-Identifier: MIT
//! `sheetPr/tabColor` for the sheet tab strip. `sheetPr` is the first child of `worksheet`, so
//! only the head of each part is inflated (the stream stops before `sheetData`).

use std::collections::HashMap;

use nitro_xml_opc::opc::Package;

use crate::model::{Color, ThemePalette, WorkbookSlice};
use crate::view::colors::resolve_color;

/// Upper bound on bytes inspected per worksheet; `sheetPr` precedes `dimension` and `sheetData`.
const HEAD_LIMIT: usize = 16 * 1024;

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!(" {name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let len = tag[start..].find('"')?;
    Some(&tag[start..start + len])
}

/// Colour of a `<tabColor …/>` element in `head`, as `#RRGGBB`; `None` when absent or `auto`.
fn parse_tab_color(head: &str, theme: &ThemePalette, palette: &[&str]) -> Option<String> {
    let sheet_pr_end = head.find("<sheetData").unwrap_or(head.len());
    let head = &head[..sheet_pr_end];
    let at = head.find("<tabColor")?;
    let tag = &head[at..at + head[at..].find('>')?];
    let color = Color {
        rgb: attr(tag, "rgb").map(str::to_owned),
        theme: attr(tag, "theme").and_then(|v| v.parse().ok()),
        tint: attr(tag, "tint").and_then(|v| v.parse().ok()),
        indexed: attr(tag, "indexed").and_then(|v| v.parse().ok()),
        auto: None,
    };
    let rgb = color.rgb.as_deref().map(|v| {
        // ARGB: drop the alpha byte so the value is a plain RGB hex.
        if v.len() == 8 {
            v[2..].to_owned()
        } else {
            v.to_owned()
        }
    });
    let color = Color { rgb, ..color };
    resolve_color(Some(&color), theme, None, palette)
}

/// Tab colours by `sheetId` (stable across structural edits). Sheets without a colour are absent.
pub fn read_tab_colors(
    bytes: &[u8],
    workbook: &WorkbookSlice,
) -> Result<HashMap<u32, String>, String> {
    let mut pkg = Package::open(bytes).map_err(|e| e.to_string())?;
    let palette: Vec<&str> = workbook
        .palette
        .as_deref()
        .map(|p| p.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let mut out = HashMap::new();
    for stub in &workbook.sheets {
        let Some(part) = stub.part_name.as_deref() else {
            continue;
        };
        let mut head: Vec<u8> = Vec::new();
        match pkg.stream_part(part, |chunk| {
            head.extend_from_slice(chunk);
            let text = String::from_utf8_lossy(&head);
            head.len() < HEAD_LIMIT && !text.contains("<sheetData") && !text.contains("</sheetPr>")
        }) {
            Ok(_) => {}
            // The sheet loader reports damage in the part itself; here only the tab colour is lost.
            Err(e) if nitro_xml_opc::opc::repair::is_damaged(&e) => {
                nitro_xml_opc::opc::repair::note(
                    part,
                    nitro_xml_opc::opc::repair::What::Defaulted,
                    format!("the sheet is damaged ({e}); the tab colour was not read"),
                );
            }
            Err(e) => return Err(e.to_string()),
        }
        let text = String::from_utf8_lossy(&head);
        if let Some(color) = parse_tab_color(&text, &workbook.theme, &palette) {
            out.insert(stub.sheet_id, color);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_drops_alpha_and_auto_is_none() {
        // Catches: ARGB `FFFF0000` rendered as a wrong colour, or `auto` tabs coloured.
        let wb = ThemePalette {
            colors: vec![],
            major_font: String::new(),
            minor_font: String::new(),
        };
        let head = r#"<worksheet><sheetPr><tabColor rgb="FFFF0000"/></sheetPr><sheetData>"#;
        assert_eq!(parse_tab_color(head, &wb, &[]).as_deref(), Some("#FF0000"));
        let auto = r#"<worksheet><sheetPr><tabColor auto="1"/></sheetPr>"#;
        assert_eq!(parse_tab_color(auto, &wb, &[]), None);
        let stray = r#"<worksheet><sheetData><c><tabColor rgb="FF00FF00"/></c>"#;
        assert_eq!(parse_tab_color(stray, &wb, &[]), None);
    }
}
