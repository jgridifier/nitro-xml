// SPDX-License-Identifier: MIT
//! ISO/IEC 29500 Strict packages ("Strict Open XML Spreadsheet" and friends in Office's Save As).
//!
//! Strict differs from Transitional mostly in names: every namespace and relationship type
//! lives under `http://purl.oclc.org/ooxml/` instead of `http://schemas.openxmlformats.org/`,
//! and DrawingML percentages are written as `"75%"` instead of `"75000"`. The format crates read
//! Transitional only, so a Strict package is rewritten to Transitional once, at open, and
//! everything after that (view, edit, save) works on the Transitional bytes. Office opens the
//! saved Transitional file as usual. Transitional packages are left alone at no cost beyond
//! reading `_rels/.rels`.

use crate::opc::limits;
use crate::write::PackageWriter;
use crate::zip::ZipPackage;

const STRICT_ROOT: &str = "http://purl.oclc.org/ooxml/";

/// Strict → Transitional URI rewrites, most specific first. Applied as plain substring
/// replacements, so each also covers relationship types that start with the namespace.
const URI_MAP: &[(&str, &str)] = &[
    (
        "http://purl.oclc.org/ooxml/officeDocument/relationships/extendedProperties",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties",
    ),
    (
        "http://purl.oclc.org/ooxml/officeDocument/relationships/customProperties",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/custom-properties",
    ),
    (
        "http://purl.oclc.org/ooxml/officeDocument/relationships",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    ),
    (
        "http://purl.oclc.org/ooxml/officeDocument/extendedProperties",
        "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties",
    ),
    (
        "http://purl.oclc.org/ooxml/officeDocument/customProperties",
        "http://schemas.openxmlformats.org/officeDocument/2006/custom-properties",
    ),
    (
        "http://purl.oclc.org/ooxml/officeDocument/",
        "http://schemas.openxmlformats.org/officeDocument/2006/",
    ),
    (
        "http://purl.oclc.org/ooxml/drawingml/",
        "http://schemas.openxmlformats.org/drawingml/2006/",
    ),
    (
        "http://purl.oclc.org/ooxml/spreadsheetml/main",
        "http://schemas.openxmlformats.org/spreadsheetml/2006/main",
    ),
    (
        "http://purl.oclc.org/ooxml/wordprocessingml/main",
        "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    ),
    (
        "http://purl.oclc.org/ooxml/presentationml/main",
        "http://schemas.openxmlformats.org/presentationml/2006/main",
    ),
    (
        "http://purl.oclc.org/ooxml/schemaLibrary/main",
        "http://schemas.openxmlformats.org/schemaLibrary/2006/main",
    ),
];

/// Is this a Strict package? Read from the package relationships, which name the main part
/// with a Strict relationship type.
pub fn is_strict(bytes: &[u8]) -> bool {
    let Ok(mut zip) = ZipPackage::open_with_limits(bytes, limits::current().zip) else {
        return false;
    };
    matches!(zip.read("_rels/.rels"), Ok(Some(rels)) if contains(&rels, STRICT_ROOT.as_bytes()))
}

/// The package rewritten as Transitional, or `None` when it is not Strict (nothing to do).
pub fn strict_to_transitional(bytes: &[u8]) -> Result<Option<Vec<u8>>, String> {
    if !is_strict(bytes) {
        return Ok(None);
    }
    let mut zip =
        ZipPackage::open_with_limits(bytes, limits::current().zip).map_err(|e| e.to_string())?;
    let names: Vec<String> = zip.part_names().map(str::to_owned).collect();
    let mut writer = PackageWriter::open(bytes).map_err(|e| e.to_string())?;
    for name in names {
        if !is_xml_like(&name) {
            continue;
        }
        let Some(data) = zip.read(&name).map_err(|e| e.to_string())? else {
            continue;
        };
        if !contains(&data, STRICT_ROOT.as_bytes()) && !has_percent_value(&data) {
            continue;
        }
        let Ok(text) = String::from_utf8(data) else {
            continue; // not UTF-8 text: carried as it is
        };
        let converted = convert_part(&name, &text);
        if converted != text {
            writer.replace(&name, converted.into_bytes());
        }
    }
    writer.finish().map(Some).map_err(|e| e.to_string())
}

/// One part's text as Transitional.
pub fn convert_part(name: &str, text: &str) -> String {
    let mut out = text.to_owned();
    for (strict, transitional) in URI_MAP {
        if out.contains(strict) {
            out = out.replace(strict, transitional);
        }
    }
    if percentages_are_drawingml(name) {
        out = percent_values_to_thousandths(&out);
    }
    out
}

fn is_xml_like(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".xml") || lower.ends_with(".rels")
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn has_percent_value(data: &[u8]) -> bool {
    contains(data, b"%\"")
}

/// Parts whose `"N%"` attribute values are all DrawingML percentages (`ST_Percentage` and
/// kin): themes, charts, drawings, diagrams and PowerPoint's slide parts. WordprocessingML
/// writes its own `"50%"` widths with another unit, so Word body parts are left alone.
fn percentages_are_drawingml(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if !lower.ends_with(".xml") {
        return false;
    }
    [
        "/theme/",
        "/charts/",
        "/drawings/",
        "/diagrams/",
        "ppt/slides/",
        "ppt/slidelayouts/",
        "ppt/slidemasters/",
        "ppt/notesslides/",
        "ppt/notesmasters/",
        "ppt/handoutmasters/",
    ]
    .iter()
    .any(|dir| lower.contains(dir))
}

/// `val="75%"` → `val="75000"`, `x="12.5%"` → `x="12500"`: Strict percentages as Transitional's
/// thousandths of a percent. Only whole attribute values of the form `-?digits[.digits]%` change.
fn percent_values_to_thousandths(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut i = 0;
    while i < bytes.len() {
        let quote = bytes[i];
        if (quote == b'"' || quote == b'\'') && i > 0 && bytes[i - 1] == b'=' {
            let start = i + 1;
            if let Some(len) = text[start..].find(quote as char) {
                let value = &text[start..start + len];
                if let Some(converted) = percent_to_thousandths(value) {
                    out.push_str(&text[last..start]);
                    out.push_str(&converted);
                    last = start + len;
                }
                i = start + len + 1;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[last..]);
    out
}

fn percent_to_thousandths(value: &str) -> Option<String> {
    let number = value.strip_suffix('%')?;
    let digits = number.strip_prefix('-').unwrap_or(number);
    let (whole, frac) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let parsed: f64 = number.parse().ok()?;
    let thousandths = (parsed * 1000.0).round();
    if !thousandths.is_finite() || thousandths.abs() > i64::MAX as f64 {
        return None;
    }
    Some(format!("{}", thousandths as i64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_names_and_percentages_become_transitional() {
        // Catches: a Strict theme keeping purl.oclc.org names or "75%" values, which the theme reader skips, so theme colours and fonts fall back to defaults.
        let theme = r#"<a:theme xmlns:a="http://purl.oclc.org/ooxml/drawingml/main"><a:lumMod val="75%"/><a:alpha val="12.5%"/><a:off x="-5%" name="50%x"/></a:theme>"#;
        let out = convert_part("xl/theme/theme1.xml", theme);
        assert_eq!(
            out,
            r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:lumMod val="75000"/><a:alpha val="12500"/><a:off x="-5000" name="50%x"/></a:theme>"#
        );
    }

    #[test]
    fn relationship_types_with_new_names_map_to_their_transitional_names() {
        // Catches: Strict's extendedProperties relationship mapped by prefix only, giving a type no reader knows (Transitional spells it extended-properties).
        let rels = r#"<Relationship Type="http://purl.oclc.org/ooxml/officeDocument/relationships/extendedProperties"/><Relationship Type="http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument"/>"#;
        let out = convert_part("_rels/.rels", rels);
        assert!(out.contains("http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties"));
        assert!(out.contains(
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument"
        ));
        assert!(!out.contains("purl.oclc.org"));
    }

    #[test]
    fn word_body_percentages_are_left_alone() {
        // Catches: a Strict Word table width "50%" turned into DrawingML thousandths (50000), when WordprocessingML counts fiftieths of a percent.
        let body = r#"<w:tblW w:w="50%" w:type="pct"/>"#;
        assert_eq!(convert_part("word/document.xml", body), body);
    }
}
