// SPDX-License-Identifier: MIT
//! Repair-on-open XML tools: a cheap well-formedness scan, prefix recovery for truncated parts,
//! and a streaming rewrite that drops elements and invalid enum attributes.
//!
//! Office, asked to open a package with a damaged part, keeps what it can read. The scan finds the
//! last point at which the part was still well formed; [`recover_prefix`] closes the elements open
//! there so the result parses. Nothing here decides *whether* to repair: callers record a repair
//! note for every part they change.

use std::collections::HashSet;

use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;
use quick_xml::reader::{NsReader, Reader};
use quick_xml::writer::Writer;
use quick_xml::XmlVersion;

use super::parse::contains_dtd_or_entity;
use super::{parse_xml_str, MAX_XML_DEPTH};

/// Parts at most this long are also run through the real tree parser, so entity and depth
/// errors count as damage (the scan alone cannot see them).
const FULL_PARSE_BYTES: usize = 1 << 20;

/// Namespace of `r:id`, `r:embed`, `r:link` and the other relationship-id attributes.
pub const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// What the scan found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scan {
    /// First problem, or `None` when the part is well formed.
    pub error: Option<String>,
    /// Byte offset just after the last complete token that was still valid.
    pub good_end: usize,
    /// Qualified names of the elements still open at `good_end`, outermost first.
    pub open: Vec<String>,
    /// Whether a root element start was seen.
    pub saw_root: bool,
}

/// Scan `xml` (already BOM-free text) for well-formedness.
pub fn scan(xml: &str) -> Scan {
    let mut reader = Reader::from_str(xml);
    let config = reader.config_mut();
    config.trim_text(false);
    config.check_end_names = true;
    let mut out = Scan {
        error: None,
        good_end: 0,
        open: Vec::new(),
        saw_root: false,
    };
    let mut root_closed = false;
    loop {
        let event = match reader.read_event() {
            Ok(e) => e,
            Err(e) => {
                out.error = Some(e.to_string());
                break;
            }
        };
        let pos = usize::try_from(reader.buffer_position()).unwrap_or(xml.len());
        match event {
            Event::Start(e) => {
                if root_closed {
                    out.error = Some("only one root element allowed".into());
                    break;
                }
                if out.open.len() >= MAX_XML_DEPTH {
                    out.error = Some("XML nesting exceeds the depth limit".into());
                    break;
                }
                out.saw_root = true;
                out.open
                    .push(String::from_utf8_lossy(e.name().as_ref()).into_owned());
                out.good_end = pos;
            }
            Event::Empty(_) => {
                if out.open.is_empty() {
                    if root_closed {
                        out.error = Some("only one root element allowed".into());
                        break;
                    }
                    out.saw_root = true;
                    root_closed = true;
                }
                out.good_end = pos;
            }
            Event::End(_) => {
                out.open.pop();
                if out.open.is_empty() {
                    root_closed = true;
                }
                out.good_end = pos;
            }
            Event::Text(t) => {
                if out.open.is_empty() {
                    if t.iter().any(|b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r')) {
                        out.error = Some("text outside the root element".into());
                        break;
                    }
                } else {
                    out.good_end = pos;
                }
            }
            Event::GeneralRef(_) | Event::CData(_) => {
                if out.open.is_empty() {
                    out.error = Some("content outside the root element".into());
                    break;
                }
                out.good_end = pos;
            }
            Event::Comment(_) | Event::PI(_) | Event::Decl(_) | Event::DocType(_) => {
                if out.open.is_empty() && !root_closed {
                    out.good_end = pos;
                }
            }
            Event::Eof => {
                if !out.open.is_empty() {
                    out.error = Some("unclosed element".into());
                } else if !out.saw_root {
                    out.error = Some("missing root element".into());
                }
                break;
            }
        }
    }
    out
}

/// Why a part is not usable as it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Damage {
    pub reason: String,
    /// A DTD, entity declaration or nesting bomb: a refusal under the hostile-file policy, not
    /// accidental damage. The parser still refuses it; repair only drops it when saving.
    pub hostile: bool,
}

/// Why a part is not usable as it stands, or `None` when it parses. Small parts take the real
/// tree parser (one pass, so entity and depth errors count); large ones take the allocation-free
/// scan plus the DTD check.
pub fn damage_of(xml: &str) -> Option<Damage> {
    let xml = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    if xml.len() <= FULL_PARSE_BYTES {
        return parse_xml_str(xml).err().map(|e| Damage {
            hostile: matches!(e.kind(), "dtd" | "depth"),
            reason: e.to_string(),
        });
    }
    if contains_dtd_or_entity(xml) {
        return Some(Damage {
            reason: "it declares a DTD or entity, which is not supported".into(),
            hostile: true,
        });
    }
    scan(xml).error.map(|reason| Damage {
        hostile: reason.contains("depth limit"),
        reason,
    })
}

/// [`damage_of`] as the reason only.
pub fn damage(xml: &str) -> Option<String> {
    damage_of(xml).map(|d| d.reason)
}

/// A well-formed prefix of a damaged part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovered {
    pub text: String,
    /// Bytes of the original that were kept.
    pub kept: usize,
}

/// The longest well-formed prefix of `xml`, with the elements open at the cut closed. `None` when
/// the part has no root element (nothing to keep) or the prefix still does not parse (for example
/// a DTD in the first bytes).
pub fn recover_prefix(xml: &str) -> Option<Recovered> {
    let xml = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    if contains_dtd_or_entity(xml) {
        return None;
    }
    let found = scan(xml);
    if !found.saw_root {
        return None;
    }
    let mut text = xml.get(..found.good_end)?.to_owned();
    for name in found.open.iter().rev() {
        text.push_str("</");
        text.push_str(name);
        text.push('>');
    }
    if damage(&text).is_some() {
        return None;
    }
    Some(Recovered {
        text,
        kept: found.good_end,
    })
}

/// An attribute whose value must come from a closed set. A value outside the set is removed so the
/// consumer's default applies.
#[derive(Debug, Clone, Copy)]
pub struct EnumRule {
    pub ns: &'static str,
    pub element: &'static str,
    pub attr: &'static str,
    pub allowed: &'static [&'static str],
}

/// What a rewrite changed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Rewrite {
    pub text: String,
    /// Elements removed because they pointed at a relationship id that no longer exists.
    pub dropped_elements: Vec<String>,
    /// Attributes removed for an invalid value, as `element@attr="value"`.
    pub defaulted_attrs: Vec<String>,
}

impl Rewrite {
    pub fn changed(&self) -> bool {
        !self.dropped_elements.is_empty() || !self.defaulted_attrs.is_empty()
    }
}

fn is_rel_attr(local: &[u8]) -> bool {
    matches!(
        local,
        b"id" | b"embed" | b"link" | b"pict" | b"dm" | b"lo" | b"qs" | b"cs" | b"href"
    )
}

enum Action {
    Keep,
    Drop(String),
    Replace(BytesStart<'static>, Vec<String>),
}

fn examine(
    reader: &mut NsReader<&[u8]>,
    e: &BytesStart<'_>,
    drop_ids: &HashSet<String>,
    rules: &[EnumRule],
) -> Result<Action, String> {
    let local = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
    let (element_res, _) = reader.resolver_mut().resolve_element(e.name());
    let element_ns: Vec<u8> = match &element_res {
        ResolveResult::Bound(n) => n.as_ref().to_vec(),
        _ => Vec::new(),
    };
    let is_relationship = local == "Relationship";
    let mut keep: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let mut removed: Vec<String> = Vec::new();
    for attr in e.attributes() {
        let attr = attr.map_err(|e| e.to_string())?;
        let (attr_ns, attr_local) = reader.resolver_mut().resolve_attribute(attr.key);
        let attr_local_bytes = attr_local.as_ref();
        if let ResolveResult::Bound(n) = attr_ns {
            if n.as_ref() == REL_NS.as_bytes() && is_rel_attr(attr_local_bytes) {
                let value = attr
                    .normalized_value(XmlVersion::Implicit1_0)
                    .map_err(|e| e.to_string())?;
                if drop_ids.contains(value.as_ref()) {
                    return Ok(Action::Drop(format!("<{local}> {value}")));
                }
            }
        }
        if is_relationship
            && attr_local_bytes == b"Id"
            && !matches!(attr_ns, ResolveResult::Bound(_))
        {
            let value = attr
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|e| e.to_string())?;
            if drop_ids.contains(value.as_ref()) {
                return Ok(Action::Drop(format!("relationship {value}")));
            }
        }
        let rule = rules.iter().find(|r| {
            r.element.as_bytes() == local.as_bytes()
                && r.ns.as_bytes() == element_ns.as_slice()
                && r.attr.as_bytes() == attr_local_bytes
        });
        if let Some(rule) = rule {
            let value = attr
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|e| e.to_string())?;
            if !rule.allowed.contains(&value.as_ref()) {
                removed.push(format!("{local}@{}=\"{value}\"", rule.attr));
                continue;
            }
        }
        keep.push((attr.key.as_ref().to_vec(), attr.value.as_ref().to_vec()));
    }
    if removed.is_empty() {
        return Ok(Action::Keep);
    }
    let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
    let mut fresh = BytesStart::new(name);
    for (k, v) in &keep {
        let key = std::str::from_utf8(k).map_err(|e| e.to_string())?;
        fresh.extend_attributes(std::iter::once(quick_xml::events::attributes::Attribute {
            key: quick_xml::name::QName(key.as_bytes()),
            value: std::borrow::Cow::Borrowed(v.as_slice()),
        }));
    }
    Ok(Action::Replace(fresh.into_owned(), removed))
}

/// Rewrite `xml`, removing every element that carries a relationship-id attribute naming one of
/// `drop_ids`, and every attribute that breaks an [`EnumRule`]. Errors when `xml` is not well
/// formed (recover it first).
pub fn rewrite(
    xml: &str,
    drop_ids: &HashSet<String>,
    rules: &[EnumRule],
) -> Result<Rewrite, String> {
    let mut reader = NsReader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut writer = Writer::new(Vec::with_capacity(xml.len()));
    let mut out = Rewrite::default();
    let mut skip_depth = 0usize;
    loop {
        let event = reader.read_event().map_err(|e| e.to_string())?;
        if skip_depth > 0 {
            match event {
                Event::Start(_) => skip_depth += 1,
                Event::End(_) => skip_depth -= 1,
                Event::Eof => return Err("unclosed element".into()),
                _ => {}
            }
            continue;
        }
        match event {
            Event::Eof => break,
            Event::Start(e) => match examine(&mut reader, &e, drop_ids, rules)? {
                Action::Keep => writer.write_event(Event::Start(e)),
                Action::Drop(what) => {
                    out.dropped_elements.push(what);
                    skip_depth = 1;
                    Ok(())
                }
                Action::Replace(fresh, removed) => {
                    out.defaulted_attrs.extend(removed);
                    writer.write_event(Event::Start(fresh))
                }
            },
            Event::Empty(e) => match examine(&mut reader, &e, drop_ids, rules)? {
                Action::Keep => writer.write_event(Event::Empty(e)),
                Action::Drop(what) => {
                    out.dropped_elements.push(what);
                    Ok(())
                }
                Action::Replace(fresh, removed) => {
                    out.defaulted_attrs.extend(removed);
                    writer.write_event(Event::Empty(fresh))
                }
            },
            other => writer.write_event(other),
        }
        .map_err(|e| e.to_string())?;
    }
    out.text = String::from_utf8(writer.into_inner()).map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_cut_inside_a_tag_keeps_the_complete_elements_before_it() {
        // Catches: a part cut in the middle of an attribute value being dropped whole (or kept with
        // a dangling half tag) instead of recovering the elements before the cut.
        let xml = r#"<a xmlns="urn:x"><b><c n="1"/><c n="2"/></b><c n="3" v="cut o"#;
        let rec = recover_prefix(xml).expect("recoverable");
        assert_eq!(
            rec.text,
            r#"<a xmlns="urn:x"><b><c n="1"/><c n="2"/></b></a>"#
        );
        assert!(damage(&rec.text).is_none());
    }

    #[test]
    fn rewrite_follows_the_namespace_not_the_prefix() {
        // Catches: a relationship attribute written with a prefix other than `r:` escaping the
        // removal of its dangling relationship, and an unrelated `id` attribute being removed.
        let xml = r#"<d xmlns:q="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p id="rId9"/><pic q:embed="rId9"/><pic q:embed="rId1"/></d>"#;
        let drop: HashSet<String> = ["rId9".to_owned()].into();
        let out = rewrite(xml, &drop, &[]).expect("well formed");
        assert_eq!(out.dropped_elements.len(), 1);
        assert!(out.text.contains(r#"<p id="rId9"/>"#));
        assert!(out.text.contains(r#"q:embed="rId1""#));
        assert!(!out.text.contains(r#"q:embed="rId9""#));
    }
}
