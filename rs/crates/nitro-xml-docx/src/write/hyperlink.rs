// SPDX-License-Identifier: MIT
//! `w:hyperlink` wrappers for linked runs (#558) and the external relationships behind them.
//!
//! The paragraph writer emits `r:id="nitroLink<hex of href>"`; [`resolve_link_tokens`] swaps each
//! token for the id of an existing `TargetMode="External"` relationship to the same address, or
//! allocates a new one. A link removed in the model leaves no wrapper, so no stale target stays
//! referenced by new content.

use serde_json::Value;

use nitro_xml_opc::opc::rel_types::HYPERLINK;
use nitro_xml_opc::opc::RelMode;
use nitro_xml_opc::xml::{ns, Attr, Element};

use super::element::{make_w, set_w_attr};
use super::rels::DocumentRels;

const TOKEN: &str = "nitroLink";

fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

fn unhex(h: &str) -> Option<String> {
    if h.len() % 2 != 0 {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..h.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&h[i..i + 2], 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

/// Same destination (and tooltip): consecutive runs share one `w:hyperlink`.
pub fn same_link(a: &Value, b: &Value) -> bool {
    ["href", "anchor", "tooltip"]
        .iter()
        .all(|k| a.get(*k) == b.get(*k))
}

/// Empty `w:hyperlink` for a run `link` object, or `None` when it has no destination.
pub fn hyperlink_shell(link: &Value) -> Option<Element> {
    let href = link
        .get("href")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    let anchor = link
        .get("anchor")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    if href.is_none() && anchor.is_none() {
        return None;
    }
    let mut el = make_w("hyperlink");
    if let Some(h) = href {
        el.attrs.push(Attr {
            ns: Some(ns::R.into()),
            local: "id".to_owned(),
            value: format!("{TOKEN}{}", hex(h)),
        });
    }
    if let Some(a) = anchor {
        set_w_attr(&mut el, "anchor", a);
    }
    if let Some(t) = link
        .get("tooltip")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        set_w_attr(&mut el, "tooltip", t);
    }
    el.attrs.push(Attr {
        ns: Some(ns::W.into()),
        local: "history".to_owned(),
        value: "1".to_owned(),
    });
    Some(el)
}

/// Replace every link token in `document_xml` with a relationship id.
pub fn resolve_link_tokens(
    document_xml: &mut String,
    rels: &mut DocumentRels,
) -> Result<(), String> {
    let needle = format!("r:id=\"{TOKEN}");
    let mut out = String::with_capacity(document_xml.len());
    let mut rest = document_xml.as_str();
    while let Some(at) = rest.find(&needle) {
        out.push_str(&rest[..at]);
        let after = &rest[at + needle.len()..];
        let end = after
            .find('"')
            .ok_or_else(|| "unterminated hyperlink token".to_string())?;
        let href = unhex(&after[..end]).ok_or_else(|| "bad hyperlink token".to_string())?;
        // The token is hex of the original text; entities were never applied to it.
        let id = match rels.find_external(HYPERLINK, &href) {
            Some(id) => id.to_owned(),
            None => rels.add(HYPERLINK, href, RelMode::External),
        };
        out.push_str(&format!("r:id=\"{id}\""));
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    *document_xml = out;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: a linked run saved with an unresolved nitroLink token (Word reports a corrupt file).
    #[test]
    fn catches_unresolved_link_token_in_saved_xml() {
        let bytes = include_bytes!("../../../../../fixtures/generated/docx/pages_10.docx");
        let mut rels = DocumentRels::load(bytes.as_slice()).unwrap();
        let shell = hyperlink_shell(&serde_json::json!({"href": "https://a.io/?x=1&y=2"})).unwrap();
        let token = shell.attrs[0].value.clone();
        let mut xml = format!("<w:hyperlink r:id=\"{token}\"/><w:hyperlink r:id=\"{token}\"/>");
        resolve_link_tokens(&mut xml, &mut rels).unwrap();
        assert!(!xml.contains(TOKEN), "{xml}");
        assert!(rels
            .values()
            .any(|r| r.mode == RelMode::External && r.target == "https://a.io/?x=1&y=2"));
        assert_eq!(xml.matches("rId").count(), 2);
    }
}
