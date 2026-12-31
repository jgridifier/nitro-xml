// SPDX-License-Identifier: MIT
//! `getDocumentTheme()`: the file's own Office theme (colour slots and the heading/body fonts), so a
//! host can dress the viewer chrome in the document's brand. Read-only: opens the original bytes,
//! follows the main part's theme relationship, and never touches the parsed model.

use nitro_xml::opc::drawingml::{parse_theme_xml, DrawingColor, DrawingColorKind};
use nitro_xml::opc::opc::Package;
use nitro_xml::opc::small_sort::SmallSort;
use serde_json::{json, Map, Value};

/// Slot order as Office lists them in Design > Colors.
const SLOTS: [&str; 12] = [
    "dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
    "hlink", "folHlink",
];

fn rel_is(type_: &str, last: &str) -> bool {
    // Transitional and Strict relationship namespaces both end in the same segment.
    type_.rsplit('/').next() == Some(last)
}

/// The theme part the main document points at, else the first `theme/theme*.xml` in the package.
fn theme_part(pkg: &mut Package) -> Option<String> {
    let rels: Vec<_> = pkg.rels("").ok()?.values().cloned().collect();
    let main = rels
        .iter()
        .find(|r| rel_is(&r.type_, "officeDocument"))
        .and_then(|r| pkg.target("", r));
    if let Some(main) = main {
        if let Ok(rels) = pkg.rels(&main) {
            let rels: Vec<_> = rels.values().cloned().collect();
            if let Some(t) = rels
                .iter()
                .find(|r| rel_is(&r.type_, "theme"))
                .and_then(|r| pkg.target(&main, r))
            {
                if pkg.has(&t) {
                    return Some(t);
                }
            }
        }
    }
    let mut names: Vec<String> = pkg
        .part_names()
        .filter(|n| {
            let l = n.to_ascii_lowercase();
            l.contains("/theme/theme") && l.ends_with(".xml")
        })
        .map(str::to_owned)
        .collect();
    names.small_sort();
    names.into_iter().next()
}

/// `#RRGGBB` for a scheme colour: sRGB as written, a system colour by its last-known value.
fn hex(c: &DrawingColor) -> Option<String> {
    let v = match c.kind {
        DrawingColorKind::Srgb => Some(c.value.as_str()),
        DrawingColorKind::System => c.fallback.as_deref(),
        _ => None,
    }?;
    (v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("#{}", v.to_ascii_uppercase()))
}

/// `{ name, colors: { dk1.., accent1.., hlink, folHlink }, fonts: { heading, body } }`, or `null`
/// when the package has no theme part (a theme-less docx is common).
pub fn document_theme(bytes: &[u8]) -> Result<Value, String> {
    let mut pkg = Package::open(bytes).map_err(|e| e.to_string())?;
    let Some(part) = theme_part(&mut pkg) else {
        return Ok(Value::Null);
    };
    let Some(xml) = pkg.text(&part).map_err(|e| e.to_string())? else {
        return Ok(Value::Null);
    };
    let theme = parse_theme_xml(xml, &part);
    let mut colors = Map::new();
    for slot in SLOTS {
        if let Some(h) = theme.color_scheme.colors.get(slot).and_then(hex) {
            colors.insert(slot.into(), Value::String(h));
        }
    }
    Ok(json!({
        "name": theme.name.or(theme.color_scheme.name),
        "colors": colors,
        "fonts": {
            "heading": theme.font_scheme.major.latin,
            "body": theme.font_scheme.minor.latin,
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_document_theme_wrong_or_missing() {
        // Catches: getDocumentTheme() missing a system colour (dk1 written as windowText), losing the fonts, reading a secondary theme, or failing on a theme-less docx.
        let deck = document_theme(include_bytes!("../../../../demo/samples/deck.pptx")).unwrap();
        assert_eq!(deck["colors"]["accent1"], "#4F81BD");
        assert_eq!(deck["colors"]["dk1"], "#000000");
        assert_eq!(deck["fonts"]["body"], "Calibri");
        assert_eq!(deck["colors"].as_object().unwrap().len(), 12);
        let four = document_theme(include_bytes!("../../../../demo/samples/4x3.pptx")).unwrap();
        assert_eq!(four["colors"]["accent1"], "#BBE0E3");
        assert_eq!(four["fonts"]["body"], "Verdana");
        let notes = document_theme(include_bytes!("../../../../demo/samples/notes.docx")).unwrap();
        assert!(notes["colors"]["accent1"].as_str().is_some());
        let bare = document_theme(include_bytes!("../../../../demo/samples/sample.docx")).unwrap();
        assert!(bare.is_null());
    }
}
