// SPDX-License-Identifier: MIT
//! Design > Variants > Colors and Fonts at save time (#1429): the theme every slide master uses
//! takes the chosen colour scheme and font scheme before the writer overlays the edits (see
//! `edit::theme_variant`). Only `a:clrScheme` and the Latin faces of `a:fontScheme` change; the
//! format scheme, the East Asian and complex-script faces and everything else in the part stay
//! byte for byte.

use std::collections::BTreeSet;

use nitro_xml_opc::opc::Package;
use nitro_xml_opc::write::PackageWriter;

use super::page_size::{attrs, tag_end};
use crate::edit::theme_variant::{ThemeVariant, COLOR_SLOTS};

/// The theme parts the deck's slide masters point at.
fn master_themes(pkg: &mut Package<'_>) -> Result<BTreeSet<String>, String> {
    let masters: Vec<String> = pkg
        .part_names()
        .map(|n| n.trim_start_matches('/'))
        .filter(|n| {
            n.strip_prefix("ppt/slideMasters/")
                .is_some_and(|rest| !rest.contains('/') && rest.ends_with(".xml"))
        })
        .map(str::to_owned)
        .collect();
    let mut out = BTreeSet::new();
    for master in masters {
        let rels: Vec<_> = pkg
            .rels(&master)
            .map_err(|e| e.to_string())?
            .values()
            .cloned()
            .collect();
        for rel in rels {
            if rel.type_.ends_with("/theme") {
                if let Some(target) = pkg.target(&master, &rel) {
                    out.insert(target.trim_start_matches('/').to_owned());
                }
            }
        }
    }
    Ok(out)
}

/// `bytes` with every master theme rewritten to `variant`.
pub fn apply_theme_variant(bytes: &[u8], variant: &ThemeVariant) -> Result<Vec<u8>, String> {
    let mut pkg = Package::open(bytes).map_err(|e| e.to_string())?;
    let themes = master_themes(&mut pkg)?;
    let mut writer = PackageWriter::open(bytes).map_err(|e| e.to_string())?;
    for name in themes {
        let Some(xml) = pkg.text(&name).map_err(|e| e.to_string())? else {
            continue;
        };
        let out = rewrite_theme(xml, variant);
        if out != xml {
            writer.replace(&name, out.into_bytes());
        }
    }
    writer.finish().map_err(|e| e.to_string())
}

/// One element found by [`find`]: where its start tag begins and ends, where the element ends,
/// and its qualified name.
struct Found {
    start: usize,
    open_end: usize,
    end: usize,
    self_closing: bool,
    qname: String,
}

impl Found {
    fn prefix(&self) -> &str {
        self.qname
            .rfind(':')
            .map(|at| &self.qname[..=at])
            .unwrap_or("")
    }
}

/// The first element named `local` (any prefix) in `xml[from..to]`.
fn find(xml: &str, from: usize, to: usize, local: &str) -> Option<Found> {
    let mut at = from;
    while at < to {
        let lt = at + xml[at..to].find('<')?;
        let rest = &xml[lt..to];
        if rest.starts_with("<!--") {
            at = lt + rest.find("-->").map(|e| e + 3).unwrap_or(rest.len());
            continue;
        }
        let len = tag_end(rest);
        let tag = &rest[..len];
        at = lt + len;
        if tag.starts_with("</") || tag.starts_with("<?") || tag.starts_with("<!") {
            continue;
        }
        let qname: String = tag[1..]
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '/' && *c != '>')
            .collect();
        if qname.rsplit(':').next() != Some(local) {
            continue;
        }
        let self_closing = tag.ends_with("/>");
        let end = if self_closing {
            lt + len
        } else {
            let close = format!("</{qname}>");
            lt + len + xml[lt + len..to].find(&close)? + close.len()
        };
        return Some(Found {
            start: lt,
            open_end: lt + len,
            end,
            self_closing,
            qname,
        });
    }
    None
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `tag` with attribute `name` set to `value` (added when missing).
fn with_attr(tag: &str, name: &str, value: &str) -> String {
    let value = escape(value);
    if let Some((_, range)) = attrs(tag).into_iter().find(|(n, _)| *n == name) {
        let mut out = tag.to_owned();
        out.replace_range(range, &value);
        return out;
    }
    let close = if tag.ends_with("/>") { 2 } else { 1 };
    let at = tag.len() - close;
    format!("{} {name}=\"{value}\"{}", tag[..at].trim_end(), &tag[at..])
}

/// A theme part's XML with `variant` applied.
pub fn rewrite_theme(xml: &str, variant: &ThemeVariant) -> String {
    let mut out = xml.to_owned();
    if let Some(scheme) = &variant.colors {
        if let Some(cs) = find(&out, 0, out.len(), "clrScheme").filter(|f| !f.self_closing) {
            let mut inner = out[cs.open_end..cs.end - cs.qname.len() - 3].to_owned();
            for slot in COLOR_SLOTS {
                let Some(hex) = scheme.colors.get(slot) else {
                    continue;
                };
                let Some(el) = find(&inner, 0, inner.len(), slot) else {
                    continue;
                };
                let p = el.prefix().to_owned();
                // PowerPoint keeps black and white text slots on the system colours.
                let colour = match (slot, hex.as_str()) {
                    ("dk1", "000000") => {
                        format!("<{p}sysClr val=\"windowText\" lastClr=\"000000\"/>")
                    }
                    ("lt1", "FFFFFF") => format!("<{p}sysClr val=\"window\" lastClr=\"FFFFFF\"/>"),
                    _ => format!("<{p}srgbClr val=\"{}\"/>", escape(hex)),
                };
                let replacement = format!("<{q}>{colour}</{q}>", q = el.qname);
                inner.replace_range(el.start..el.end, &replacement);
            }
            let open = with_attr(&out[cs.start..cs.open_end], "name", &scheme.name);
            let close = format!("</{}>", cs.qname);
            out.replace_range(cs.start..cs.end, &format!("{open}{inner}{close}"));
        }
    }
    if let Some(fonts) = &variant.fonts {
        if let Some(fs) = find(&out, 0, out.len(), "fontScheme").filter(|f| !f.self_closing) {
            let mut inner = out[fs.open_end..fs.end - fs.qname.len() - 3].to_owned();
            for (group, face) in [("majorFont", &fonts.major), ("minorFont", &fonts.minor)] {
                let Some(g) = find(&inner, 0, inner.len(), group) else {
                    continue;
                };
                let Some(latin) = find(&inner, g.open_end, g.end, "latin") else {
                    continue;
                };
                // The panose and charset described the old face.
                let tag = format!(
                    "<{} typeface=\"{}\"{}",
                    latin.qname,
                    escape(face),
                    if latin.self_closing { "/>" } else { ">" }
                );
                inner.replace_range(latin.start..latin.open_end, &tag);
            }
            let open = with_attr(&out[fs.start..fs.open_end], "name", &fonts.name);
            let close = format!("</{}>", fs.qname);
            out.replace_range(fs.start..fs.end, &format!("{open}{inner}{close}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::theme_variant::{builtin_colors, FontScheme};

    const THEME: &str = r#"<?xml version="1.0"?><a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="T"><a:themeElements><a:clrScheme name="Old"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="1F497D"/></a:dk2><a:lt2><a:srgbClr val="EEECE1"/></a:lt2><a:accent1><a:srgbClr val="4F81BD"/></a:accent1><a:accent2><a:srgbClr val="C0504D"/></a:accent2><a:accent3><a:srgbClr val="9BBB59"/></a:accent3><a:accent4><a:srgbClr val="8064A2"/></a:accent4><a:accent5><a:srgbClr val="4BACC6"/></a:accent5><a:accent6><a:srgbClr val="F79646"/></a:accent6><a:hlink><a:srgbClr val="0000FF"/></a:hlink><a:folHlink><a:srgbClr val="800080"/></a:folHlink></a:clrScheme><a:fontScheme name="Old"><a:majorFont><a:latin typeface="Cambria" panose="02040503050406030204"/><a:ea typeface=""/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/><a:ea typeface=""/></a:minorFont></a:fontScheme><a:fmtScheme name="F"/></a:themeElements></a:theme>"#;

    // Catches: a colour or font change that loses a slot, keeps the old panose, or touches the
    // format scheme.
    #[test]
    fn catches_theme_scheme_rewrite() {
        let variant = ThemeVariant {
            colors: builtin_colors("Blue Warm"),
            fonts: Some(FontScheme {
                name: "A&B".into(),
                major: "Georgia".into(),
                minor: "Verdana".into(),
            }),
        };
        let out = rewrite_theme(THEME, &variant);
        assert!(out.contains(r#"<a:clrScheme name="Blue Warm">"#), "{out}");
        assert!(out.contains(r#"<a:dk2><a:srgbClr val="242852"/></a:dk2>"#));
        assert!(out.contains(r#"<a:accent1><a:srgbClr val="4A66AC"/></a:accent1>"#));
        assert!(out.contains(r#"<a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1>"#));
        assert!(out.contains(r#"<a:folHlink><a:srgbClr val="3EBBF0"/></a:folHlink>"#));
        assert!(out.contains(r#"<a:fontScheme name="A&amp;B">"#));
        assert!(out.contains(r#"<a:majorFont><a:latin typeface="Georgia"/><a:ea typeface=""/>"#));
        assert!(out.contains(r#"<a:minorFont><a:latin typeface="Verdana"/>"#));
        assert!(out.contains(r#"<a:fmtScheme name="F"/>"#));
        assert!(!out.contains("panose"));
        // A colour-only change leaves the fonts alone.
        let only = rewrite_theme(
            THEME,
            &ThemeVariant {
                colors: builtin_colors("Grayscale"),
                fonts: None,
            },
        );
        assert!(only.contains(r#"typeface="Cambria" panose"#));
    }
}
