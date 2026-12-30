// SPDX-License-Identifier: MIT
//! `w:trackRevisions` in `word/settings.xml` on save (#1073).
//!
//! The part is patched as text so every other setting keeps its bytes. The element goes where
//! the ECMA-376 `CT_Settings` sequence puts it: after `revisionView` and the elements before it,
//! ahead of `doNotTrackMoves` and everything later. A package without a settings part gets a
//! minimal one with its relationship and content-type override, the way Word writes it.

use nitro_xml_opc::opc::rel_types::SETTINGS;
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::write::PackageWriter;

use super::comment_parts::{prefix_of, tag_end, RelWant};
use super::package_ops::PackageEdit;
use crate::edit::host::DocxHost;

const SETTINGS_PART: &str = "word/settings.xml";
const CT_SETTINGS: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// `CT_Settings` children that precede `trackRevisions` in the schema sequence.
const BEFORE: &[&str] = &[
    "writeProtection",
    "view",
    "zoom",
    "removePersonalInformation",
    "removeDateAndTime",
    "doNotDisplayPageBoundaries",
    "displayBackgroundShape",
    "printPostScriptOverText",
    "printFractionalCharacterWidth",
    "printFormsData",
    "embedTrueTypeFonts",
    "embedSystemFonts",
    "saveSubsetFonts",
    "saveFormsData",
    "mirrorMargins",
    "alignBordersAndEdges",
    "bordersDoNotSurroundHeader",
    "bordersDoNotSurroundFooter",
    "gutterAtTop",
    "hideSpellingErrors",
    "hideGrammaticalErrors",
    "activeWritingStyle",
    "proofState",
    "formsDesign",
    "attachedTemplate",
    "linkStyles",
    "stylePaneFormatFilter",
    "stylePaneSortMethod",
    "documentType",
    "mailMerge",
    "revisionView",
];

/// More of them, up to `evenAndOddHeaders`.
const BEFORE_EVEN_ODD: &[&str] = &[
    "trackRevisions",
    "doNotTrackMoves",
    "doNotTrackFormatting",
    "documentProtection",
    "autoFormatOverride",
    "styleLockTheme",
    "styleLockQFSet",
    "defaultTabStop",
    "autoHyphenation",
    "consecutiveHyphenLimit",
    "hyphenationZone",
    "doNotHyphenateCaps",
    "showEnvelope",
    "summaryLength",
    "clickAndTypeStyle",
    "defaultTableStyle",
];

/// A top-level child of `w:settings`: byte range and local name.
struct Child {
    start: usize,
    end: usize,
    local: String,
    open_tag: String,
}

/// Top-level children of the root element, and the offset of the root's closing tag.
/// `None` when the part is not a plain `settings` document.
fn scan(xml: &str) -> Option<(Vec<Child>, usize)> {
    let b = xml.as_bytes();
    let mut i = 0;
    let mut depth = 0usize;
    let mut kids = Vec::new();
    let mut open: Option<(usize, String, String)> = None;
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &xml[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->")? + 3;
        } else if rest.starts_with("<![CDATA[") {
            i += rest.find("]]>")? + 3;
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            i = tag_end(xml, i)? + 1;
        } else if rest.starts_with("</") {
            let gt = tag_end(xml, i)?;
            if depth == 1 {
                return Some((kids, i));
            }
            depth -= 1;
            if depth == 1 {
                if let Some((start, local, open_tag)) = open.take() {
                    kids.push(Child {
                        start,
                        end: gt + 1,
                        local,
                        open_tag,
                    });
                }
            }
            i = gt + 1;
        } else {
            let gt = tag_end(xml, i)?;
            let self_closing = b[gt - 1] == b'/';
            let name_end = xml[i + 1..gt]
                .find(|c: char| c.is_whitespace() || c == '/')
                .map_or(gt, |n| i + 1 + n);
            let qname = &xml[i + 1..name_end];
            let local = qname.rsplit(':').next().unwrap_or(qname).to_owned();
            if depth == 0 {
                if self_closing || local != "settings" {
                    return None;
                }
                depth = 1;
            } else if depth == 1 {
                let tag = xml[i..=gt].to_owned();
                if self_closing {
                    kids.push(Child {
                        start: i,
                        end: gt + 1,
                        local,
                        open_tag: tag,
                    });
                } else {
                    open = Some((i, local, tag));
                    depth = 2;
                }
            } else if !self_closing {
                depth += 1;
            }
            i = gt + 1;
        }
    }
    None
}

fn val_is_off(open_tag: &str) -> bool {
    ["w:val=\"", "val=\""].iter().any(|k| {
        open_tag.find(k).is_some_and(|at| {
            let v = &open_tag[at + k.len()..];
            let v = &v[..v.find('"').unwrap_or(v.len())];
            matches!(v, "false" | "0" | "off")
        })
    })
}

fn patch_flag(xml: &str, name: &str, before: &dyn Fn(&str) -> bool, on: bool) -> Option<String> {
    let (kids, close) = scan(xml)?;
    let prefix = prefix_of(xml, W).map_or_else(String::new, |p| format!("{p}:"));
    let found = kids.iter().find(|c| c.local == name);
    let element = format!("<{prefix}{name}/>");
    match (found, on) {
        (Some(c), true) if val_is_off(&c.open_tag) => {
            Some(format!("{}{element}{}", &xml[..c.start], &xml[c.end..]))
        }
        (Some(_), true) | (None, false) => None,
        (Some(c), false) => Some(format!("{}{}", &xml[..c.start], &xml[c.end..])),
        (None, true) => {
            let at = kids
                .iter()
                .find(|c| !before(&c.local))
                .map_or(close, |c| c.start);
            Some(format!("{}{element}{}", &xml[..at], &xml[at..]))
        }
    }
}

/// `xml` with `w:trackRevisions` set on or removed; `None` when nothing needs to change. The
/// non-standard `w:trackChanges` (which the reader accepts as an alias) is dropped on any change,
/// else it would keep tracking on after an "off".
pub fn patch(xml: &str, on: bool) -> Option<String> {
    let (kids, _) = scan(xml)?;
    let mut cur = xml.to_owned();
    let mut changed = false;
    for c in kids.iter().rev().filter(|c| c.local == "trackChanges") {
        cur.replace_range(c.start..c.end, "");
        changed = true;
    }
    match patch_flag(&cur, "trackRevisions", &|c| BEFORE.contains(&c), on) {
        Some(x) => Some(x),
        None => changed.then_some(cur),
    }
}

/// `xml` with `w:evenAndOddHeaders` set on or removed; `None` when nothing needs to change.
fn patch_even_odd(xml: &str, on: bool) -> Option<String> {
    let before = |c: &str| BEFORE.contains(&c) || BEFORE_EVEN_ODD.contains(&c);
    patch_flag(xml, "evenAndOddHeaders", &before, on)
}

/// `{"op":"evenOdd","on":bool}`: Word's Different Odd & Even Pages.
pub(crate) fn even_odd_op(package: &mut PackageEdit<'_>, on: bool) -> Result<(), String> {
    match package.text(SETTINGS_PART)? {
        Some(xml) => {
            if let Some(patched) = patch_even_odd(&xml, on) {
                package.put_part(SETTINGS_PART, &patched, CT_SETTINGS)?;
            }
        }
        None if on => {
            package.put_part(SETTINGS_PART, &minimal("evenAndOddHeaders"), CT_SETTINGS)?;
            package.relate("word/document.xml", SETTINGS, "settings.xml", false)?;
        }
        None => {}
    }
    Ok(())
}

fn minimal(flag: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:settings xmlns:w=\"{W}\"><w:{flag}/></w:settings>"
    )
}

/// Write the Track Changes toggle into the settings part when the user changed it this session.
/// A relationship the document part still needs is pushed onto `wants`.
pub fn write_track_setting(
    writer: &mut PackageWriter<'_>,
    original: &[u8],
    host: &DocxHost,
    wants: &mut Vec<RelWant>,
) -> Result<(), String> {
    let Some(on) = host.track_revisions else {
        return Ok(());
    };
    if on == host.base_track_revisions {
        return Ok(());
    }
    let mut pkg = Package::open(original).map_err(|e| e.to_string())?;
    match pkg.text(SETTINGS_PART).map_err(|e| e.to_string())? {
        Some(existing) => {
            if let Some(patched) = patch(existing, on) {
                writer.replace(SETTINGS_PART, patched.into_bytes());
            }
        }
        None if on => {
            writer.add_text(SETTINGS_PART, minimal("trackRevisions"), Some(CT_SETTINGS));
            wants.push(RelWant {
                type_: SETTINGS.to_owned(),
                target: "settings.xml".to_owned(),
                ..RelWant::default()
            });
        }
        None => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{patch, patch_even_odd};

    const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#;

    #[test]
    fn different_odd_and_even_pages_goes_where_the_schema_puts_it() {
        // Catches: Word refusing a file whose w:evenAndOddHeaders stands before w:defaultTabStop, or an off that stays on.
        let xml = format!(
            "{HEAD}<w:zoom/><w:trackRevisions/><w:defaultTabStop w:val=\"720\"/><w:footnotePr/></w:settings>"
        );
        let on = patch_even_odd(&xml, true).expect("added");
        assert!(
            on.contains("<w:defaultTabStop w:val=\"720\"/><w:evenAndOddHeaders/><w:footnotePr/>")
        );
        assert_eq!(patch_even_odd(&on, false).as_deref(), Some(xml.as_str()));
    }

    #[test]
    fn catches_track_revisions_written_out_of_schema_order_or_disturbing_neighbours() {
        // Catches: w:trackRevisions appended at the end (Word rejects settings out of CT_Settings order) or other settings re-serialised.
        let xml = format!(
            "{HEAD}<w:zoom w:percent=\"100\"/><w:revisionView w:markup=\"0\"/><w:doNotTrackMoves/><w:defaultTabStop w:val=\"720\"/></w:settings>"
        );
        let on = patch(&xml, true).expect("added");
        assert_eq!(
            on,
            format!(
                "{HEAD}<w:zoom w:percent=\"100\"/><w:revisionView w:markup=\"0\"/><w:trackRevisions/><w:doNotTrackMoves/><w:defaultTabStop w:val=\"720\"/></w:settings>"
            )
        );
        assert_eq!(patch(&on, false).as_deref(), Some(xml.as_str()));
        assert_eq!(patch(&on, true), None);
        let off = on.replace("<w:trackRevisions/>", "<w:trackRevisions w:val=\"0\"/>");
        assert_eq!(patch(&off, true).as_deref(), Some(on.as_str()));
        let tail = format!("{HEAD}<w:compat><w:x/></w:compat></w:settings>");
        let legacy = format!("{HEAD}<w:trackChanges/><w:compat/></w:settings>");
        assert_eq!(
            patch(&legacy, false).as_deref(),
            Some(format!("{HEAD}<w:compat/></w:settings>").as_str())
        );
        assert!(patch(&tail, true)
            .unwrap()
            .contains("<w:trackRevisions/><w:compat>"));
    }
}
