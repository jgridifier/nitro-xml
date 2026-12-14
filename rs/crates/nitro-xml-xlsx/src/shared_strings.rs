// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/read/shared-strings.ts; changes listed in
// PROVENANCE.md.
//! Shared string table (`xl/sharedStrings.xml`).

use nitro_xml_opc::xml::{ns, parse_xml_str};

use crate::model::{RichTextRun, SharedString};
use crate::style_parts::parse_font;
use crate::xml_util::{x_children, x_first, x_text};

/**
 * Reads a `CT_Rst` (`<si>` or `<is>`): plain `<t>` or rich `<r>` runs. Phonetic runs (`rPh`)
 * are ignored.
 */
pub fn parse_rich_string(
    element: &nitro_xml_opc::xml::Element,
    palette: Option<&[String]>,
) -> SharedString {
    let runs = x_children(element, "r");
    if runs.is_empty() {
        return SharedString {
            text: x_text(x_first(Some(element), "t")),
            runs: None,
        };
    }
    let parsed: Vec<RichTextRun> = runs
        .into_iter()
        .map(|run| {
            let mut out = RichTextRun {
                text: x_text(x_first(Some(run), "t")),
                font: None,
            };
            if let Some(r_pr) = x_first(Some(run), "rPr") {
                let font = parse_font(Some(r_pr), palette, false);
                if font
                    .to_json()
                    .as_object()
                    .map(|o| !o.is_empty())
                    .unwrap_or(false)
                {
                    out.font = Some(font);
                }
            }
            out
        })
        .collect();
    let text = parsed.iter().map(|r| r.text.as_str()).collect::<String>();
    SharedString {
        text,
        runs: Some(parsed),
    }
}

pub fn parse_shared_strings(xml: Option<&str>, palette: Option<&[String]>) -> Vec<SharedString> {
    let Some(xml) = xml else {
        return Vec::new();
    };
    if let Some(plain) = plain_shared_strings(xml) {
        return plain;
    }
    dom_shared_strings(xml, palette)
}

fn dom_shared_strings(xml: &str, palette: Option<&[String]>) -> Vec<SharedString> {
    let doc = match parse_xml_str(xml) {
        Ok(doc) => doc,
        Err(e) => {
            nitro_xml_opc::opc::repair::note(
                "shared strings",
                nitro_xml_opc::opc::repair::What::Dropped,
                format!("the shared strings could not be parsed ({e}); they were dropped"),
            );
            return Vec::new();
        }
    };
    x_children(&doc.root, "si")
        .into_iter()
        .map(|si| parse_rich_string(si, palette))
        .collect()
}

/// The shared string table without a DOM, for the common shape: `<sst>` in the SpreadsheetML
/// namespace holding only `<si>` items of one plain `<t>` each. `None` (read it with the DOM) for
/// anything else: rich runs, phonetic text, comments, CDATA, prefixes, extra
/// attributes or elements. The DOM read of a 6 MB table was about 7% of opening a 17 MB workbook
/// (#1358).
pub(crate) fn plain_shared_strings(xml: &str) -> Option<Vec<SharedString>> {
    let xml = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    let b = xml.as_bytes();
    if memchr::memmem::find(b, b"<!").is_some() {
        return None;
    }
    let ws = |i: &mut usize| {
        while *i < b.len() && matches!(b[*i], b' ' | b'\t' | b'\n' | b'\r') {
            *i += 1;
        }
    };
    let mut i = 0;
    ws(&mut i);
    if b[i..].starts_with(b"<?xml") {
        i += memchr::memmem::find(&b[i..], b"?>")? + 2;
        ws(&mut i);
    }
    if !b[i..].starts_with(b"<sst") || !matches!(b.get(i + 4), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        return None;
    }
    let root_end = i + memchr::memchr(b'>', &b[i..])?;
    let root_tag = &xml[i..root_end];
    if root_tag.ends_with('/')
        || root_tag[1..].contains('<')
        || !root_tag.contains(&format!(" xmlns=\"{}\"", ns::X))
    {
        return None;
    }
    i = root_end + 1;
    let mut out = Vec::new();
    loop {
        ws(&mut i);
        let rest = &b[i..];
        if rest.starts_with(b"</sst>") {
            i += 6;
            ws(&mut i);
            return (i == b.len()).then_some(out);
        }
        if rest.starts_with(b"<si/>") {
            i += 5;
            out.push(SharedString {
                text: String::new(),
                runs: None,
            });
            continue;
        }
        if !rest.starts_with(b"<si>") {
            return None;
        }
        i += 4;
        ws(&mut i);
        let text = if b[i..].starts_with(b"</si>") {
            String::new()
        } else {
            if !b[i..].starts_with(b"<t") {
                return None;
            }
            let tag_end = i + memchr::memchr(b'>', &b[i..])?;
            let (attrs, empty) = match xml[i + 2..tag_end].strip_suffix('/') {
                Some(a) => (a, true),
                None => (&xml[i + 2..tag_end], false),
            };
            let attrs = attrs.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r'));
            if !(attrs.is_empty()
                || attrs == "xml:space=\"preserve\""
                || attrs == "xml:space='preserve'")
                || (!attrs.is_empty() && !matches!(b[i + 2], b' ' | b'\t' | b'\n' | b'\r'))
            {
                return None;
            }
            i = tag_end + 1;
            if empty {
                String::new()
            } else {
                let end = i + memchr::memchr(b'<', &b[i..])?;
                if !b[end..].starts_with(b"</t>") {
                    return None;
                }
                let text = nitro_xml_opc::xml::normalize_line_endings(&xml[i..end]);
                let raw = nitro_xml_opc::xml::decode_entities(&text)?;
                i = end + 4;
                crate::xml_util::decode_escapes(&raw)
            }
        };
        ws(&mut i);
        if !b[i..].starts_with(b"</si>") {
            return None;
        }
        i += 5;
        out.push(SharedString { text, runs: None });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;

    fn sst(items: &str) -> String {
        format!(
            r#"{HEAD}<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="9" uniqueCount="9">{items}</sst>"#
        )
    }

    /// Every `sharedStrings.xml` in `fixtures/`.
    fn fixture_tables() -> Vec<String> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures");
        let mut out = Vec::new();
        let mut dirs = vec![root];
        while let Some(dir) = dirs.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if !path.ends_with("fuzz") {
                        dirs.push(path);
                    }
                    continue;
                }
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                if !matches!(ext, "xlsx" | "xlsm")
                    || entry.metadata().map_or(0, |m| m.len()) > 8 << 20
                {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&path) else {
                    continue;
                };
                let Ok(mut zip) = nitro_xml_opc::zip::ZipPackage::open(&bytes) else {
                    continue;
                };
                if let Ok(Some(raw)) = zip.read("xl/sharedStrings.xml") {
                    if let Ok(text) = String::from_utf8(raw) {
                        out.push(text);
                    }
                }
            }
        }
        out
    }

    #[test]
    fn plain_read_matches_the_dom_read_or_declines() {
        // Catches: the DOM-free shared string read returning different text than the DOM read
        // (entities, `_xHHHH_` escapes, whitespace, empty items, preserve attribute) instead of
        // handing the table back to the DOM.
        let mut cases: Vec<String> = [
            "<si><t>plain</t></si><si><t/></si><si/><si><t></t></si>",
            "<si>\n  <t xml:space=\"preserve\"> lead and trail </t>\n</si>",
            "<si><t>a &amp; b &lt;c&gt; &quot;d&quot; &apos;e&apos; &#x41;&#66;</t></si>",
            "<si><t>caf\u{e9}_x000D_line_x005F_x0041_ tail</t></si>",
            "<si><t>\u{1F600}_x0041_\u{e9}</t></si>",
            "<si><r><t>rich</t></r></si>",
            "<si><t>a</t><rPh sb=\"0\" eb=\"1\"><t>b</t></rPh></si>",
            "<si><t>x</t><t>second</t></si>",
            "<si a=\"1\"><t>attr on si</t></si>",
            "<si><t foo=\"1\">attr on t</t></si>",
            "<si><x:t xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">p</x:t></si>",
            "<si><t>cr\r\nlf</t></si>",
            "<si><t><![CDATA[c]]></t></si>",
            "<!-- c --><si><t>after comment</t></si>",
            "<si><t>tail</t></si><extLst/>",
            "<si><t>a\tb\nc</t></si>",
            "<si><t>nel\u{85}ls\u{2028}ps\u{2029}cr\rcrlf\r\nend</t></si>\r\n",
        ]
        .iter()
        .map(|items| sst(items))
        .collect();
        cases.push(format!("{HEAD}<sst><si><t>no namespace</t></si></sst>"));
        cases.push(format!(
            "{HEAD}<x:sst xmlns:x=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><x:si><x:t>p</x:t></x:si></x:sst>"
        ));
        let fixtures = fixture_tables();
        assert!(
            fixtures.len() > 20,
            "found {} fixture tables",
            fixtures.len()
        );
        cases.extend(fixtures);
        let mut fast = 0;
        for xml in &cases {
            if let Some(plain) = plain_shared_strings(xml) {
                fast += 1;
                assert_eq!(
                    plain,
                    dom_shared_strings(xml, None),
                    "differs on {xml:.300}"
                );
            }
        }
        assert!(
            fast * 2 > cases.len(),
            "plain read taken on only {fast} of {}",
            cases.len()
        );
    }

    #[test]
    fn escapes_keep_non_ascii_text_whole() {
        // Catches: `_xHHHH_` decoding copied text byte by byte, so "café_x000D_" came back as
        // "cafÃ©\r" (every non-ASCII character split into Latin-1 characters).
        assert_eq!(
            crate::xml_util::decode_escapes("caf\u{e9}_x000D_"),
            "caf\u{e9}\r"
        );
        assert_eq!(
            crate::xml_util::decode_escapes("\u{1F600}_x0041_"),
            "\u{1F600}A"
        );
    }
}
