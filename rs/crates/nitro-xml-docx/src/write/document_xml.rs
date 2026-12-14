// SPDX-License-Identifier: MIT
//! `word/document.xml` serialization with required namespace declarations (#80).
//!
//! The pull-parser resolves every name to its namespace URI and drops `xmlns:*`, so the writer
//! has to choose prefixes again. It keeps the original part's own prefixes (so `mc:Ignorable`,
//! whose value lists prefixes, stays valid), declares them all on the root, and gives any other
//! namespace a well-known prefix or a generated one. Before this, a dirty save wrote
//! `Ignorable="w14 …"`, `paraId=` and bare `<wsp>`/`<shape>` for every namespace outside a short
//! list, which loses paragraph ids and drops shapes into no namespace.

use std::collections::{HashMap, HashSet};

use nitro_xml_opc::xml::{ns, Attr, Element, Node};

use super::xml_escape::{escape_attr, escape_text};

/// Serialize the document root with Word's own prefixes and no original part to copy from.
pub fn build_document_xml(root: &Element) -> String {
    build_document_xml_from(root, "")
}

/// Serialize the document root, reusing the namespace prefixes declared in `source` (the part
/// the tree was parsed from).
pub fn build_document_xml_from(root: &Element, source: &str) -> String {
    let prefixes = Prefixes::plan(root, source);
    let mut out = String::with_capacity(source.len().max(256));
    write_element(root, &prefixes, &mut out);
    out
}

/// Prefix for each namespace URI, plus the declarations the root carries (in order).
struct Prefixes {
    by_uri: HashMap<String, String>,
    decls: Vec<(String, String)>,
}

impl Prefixes {
    fn plan(root: &Element, source: &str) -> Self {
        let mut p = Prefixes {
            by_uri: HashMap::new(),
            decls: Vec::new(),
        };
        let mut taken: HashSet<String> = HashSet::new();
        // 1. Everything the original root declared, unused ones included: `mc:Ignorable` names
        //    prefixes that must stay bound even when nothing in the body uses them now.
        for (prefix, uri) in xmlns_decls(root_start_tag(source)) {
            if prefix == "xml" || taken.contains(&prefix) || p.by_uri.contains_key(&uri) {
                continue;
            }
            p.bind(&mut taken, prefix, uri);
        }
        // 2. Word's two core namespaces, always declared (the reader and Word expect them).
        for (prefix, uri) in [("w", ns::W), ("r", ns::R)] {
            if !p.by_uri.contains_key(uri) {
                let prefix = free_prefix(&taken, prefix);
                p.bind(&mut taken, prefix, uri.to_owned());
            }
        }
        // 3. Any other namespace the tree uses: the prefix a nested declaration in the source gave
        //    it, else Office's usual one, else a generated `ns1`, `ns2`, ….
        let nested: HashMap<String, String> = xmlns_decls(source)
            .into_iter()
            .map(|(prefix, uri)| (uri, prefix))
            .collect();
        let mut used = Vec::new();
        collect_used(root, &mut used);
        for uri in used {
            if p.by_uri.contains_key(uri) || uri == ns::XML {
                continue;
            }
            let wanted = nested
                .get(uri)
                .map(String::as_str)
                .or_else(|| well_known_prefix(uri))
                .unwrap_or("ns");
            let prefix = free_prefix(&taken, wanted);
            p.bind(&mut taken, prefix, uri.to_owned());
        }
        p
    }

    fn bind(&mut self, taken: &mut HashSet<String>, prefix: String, uri: String) {
        taken.insert(prefix.clone());
        self.by_uri.insert(uri.clone(), prefix.clone());
        self.decls.push((prefix, uri));
    }

    fn element(&self, uri: Option<&str>, out: &mut String) {
        if let Some(prefix) = uri.and_then(|u| self.by_uri.get(u)) {
            out.push_str(prefix);
            out.push(':');
        }
    }

    fn attr(&self, uri: Option<&str>, out: &mut String) {
        match uri {
            Some(ns::XML) => out.push_str("xml:"),
            other => self.element(other, out),
        }
    }
}

fn free_prefix(taken: &HashSet<String>, wanted: &str) -> String {
    if wanted != "ns" && !taken.contains(wanted) {
        return wanted.to_owned();
    }
    (1..)
        .map(|n| format!("{wanted}{n}"))
        .find(|p| !taken.contains(p))
        .expect("an unused prefix exists")
}

/// Namespace URIs used by elements and attributes, in document order, each once.
fn collect_used<'a>(root: &'a Element, out: &mut Vec<&'a str>) {
    let mut seen: HashSet<&'a str> = HashSet::new();
    let mut stack = vec![root];
    while let Some(el) = stack.pop() {
        let names = el
            .ns
            .as_deref()
            .into_iter()
            .chain(el.attrs.iter().filter_map(|a| a.ns.as_deref()));
        for uri in names {
            if seen.insert(uri) {
                out.push(uri);
            }
        }
        for child in el.children.iter().rev() {
            if let Node::Element(e) = child {
                stack.push(e);
            }
        }
    }
}

/// The first element start tag in `xml` (past the declaration, comments and doctype).
fn root_start_tag(xml: &str) -> &str {
    let mut rest = xml;
    loop {
        let Some(at) = rest.find('<') else {
            return "";
        };
        rest = &rest[at..];
        if rest.starts_with("<?") || rest.starts_with("<!") {
            match rest.find('>') {
                Some(end) => rest = &rest[end + 1..],
                None => return "",
            }
            continue;
        }
        return &rest[..tag_end(rest)];
    }
}

/// Index just past the `>` that closes the tag starting at `tag[0]`, skipping quoted values.
fn tag_end(tag: &str) -> usize {
    let mut quote = None;
    for (i, c) in tag.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return i + 1,
            _ => {}
        }
    }
    tag.len()
}

/// Every `xmlns:prefix="uri"` in `xml`, in order.
fn xmlns_decls(xml: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(at) = rest.find("xmlns:") {
        let after = &rest[at + 6..];
        rest = after;
        // Must follow whitespace, so `axmlns:` or text content is not a declaration.
        let prefix_len = after
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-' || c == '.'))
            .unwrap_or(after.len());
        let prefix = &after[..prefix_len];
        let tail = after[prefix_len..].trim_start();
        let Some(tail) = tail.strip_prefix('=') else {
            continue;
        };
        let tail = tail.trim_start();
        let Some(q) = tail.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            continue;
        };
        let Some(end) = tail[1..].find(q) else {
            continue;
        };
        if prefix.is_empty() {
            continue;
        }
        out.push((prefix.to_owned(), unescape_attr(&tail[1..1 + end])));
    }
    out
}

fn unescape_attr(v: &str) -> String {
    if !v.contains('&') {
        return v.to_owned();
    }
    v.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Office's usual prefix for a namespace (what Word itself writes).
fn well_known_prefix(uri: &str) -> Option<&'static str> {
    Some(match uri {
        ns::W => "w",
        ns::R => "r",
        ns::M => "m",
        ns::WP => "wp",
        ns::A => "a",
        ns::PIC => "pic",
        ns::MC => "mc",
        ns::WPS => "wps",
        ns::V => "v",
        ns::O => "o",
        ns::W10 => "w10",
        ns::C => "c",
        ns::DGM => "dgm",
        "http://schemas.microsoft.com/office/word/2010/wordml" => "w14",
        "http://schemas.microsoft.com/office/word/2012/wordml" => "w15",
        "http://schemas.microsoft.com/office/word/2018/wordml" => "w16",
        "http://schemas.microsoft.com/office/word/2018/wordml/cex" => "w16cex",
        "http://schemas.microsoft.com/office/word/2016/wordml/cid" => "w16cid",
        "http://schemas.microsoft.com/office/word/2015/wordml/symex" => "w16se",
        "http://schemas.microsoft.com/office/word/2020/wordml/sdtdatahash" => "w16sdtdh",
        "http://schemas.microsoft.com/office/word/2010/wordprocessingDrawing" => "wp14",
        "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" => "wpg",
        "http://schemas.microsoft.com/office/word/2010/wordprocessingCanvas" => "wpc",
        "http://schemas.microsoft.com/office/word/2010/wordprocessingInk" => "wpi",
        "http://schemas.microsoft.com/office/word/2006/wordml" => "wne",
        "http://schemas.microsoft.com/office/drawing/2010/main" => "a14",
        "http://schemas.microsoft.com/office/drawing/2014/main" => "a16",
        "http://schemas.microsoft.com/office/drawing/2016/ink" => "aink",
        "http://schemas.microsoft.com/office/drawing/2017/model3d" => "am3d",
        "http://schemas.microsoft.com/office/2019/extlst" => "oel",
        _ => return None,
    })
}

struct Frame<'a> {
    el: &'a Element,
    child_idx: usize,
    opened: bool,
}

fn write_element(root: &Element, prefixes: &Prefixes, out: &mut String) {
    let mut stack = vec![Frame {
        el: root,
        child_idx: 0,
        opened: false,
    }];
    let mut first = true;
    while let Some(frame) = stack.last_mut() {
        if !frame.opened {
            out.push('<');
            prefixes.element(frame.el.ns.as_deref(), out);
            out.push_str(&frame.el.local);
            for attr in &frame.el.attrs {
                if attr.ns.is_none() && attr.local.starts_with("xmlns") {
                    continue;
                }
                out.push(' ');
                write_attr(attr, prefixes, out);
            }
            if std::mem::take(&mut first) {
                for (prefix, uri) in &prefixes.decls {
                    out.push_str(" xmlns:");
                    out.push_str(prefix);
                    out.push_str("=\"");
                    out.push_str(&escape_attr(uri));
                    out.push('"');
                }
            }
            let has_content = frame.el.children.iter().any(|c| match c {
                Node::Element(_) => true,
                Node::Text(s) => !s.is_empty(),
            });
            if !has_content {
                out.push_str("/>");
                stack.pop();
                continue;
            }
            out.push('>');
            frame.opened = true;
            continue;
        }
        if frame.child_idx < frame.el.children.len() {
            let child = &frame.el.children[frame.child_idx];
            frame.child_idx += 1;
            match child {
                Node::Text(t) => out.push_str(&escape_text(t)),
                Node::Element(e) => stack.push(Frame {
                    el: e,
                    child_idx: 0,
                    opened: false,
                }),
            }
            continue;
        }
        out.push_str("</");
        prefixes.element(frame.el.ns.as_deref(), out);
        out.push_str(&frame.el.local);
        out.push('>');
        stack.pop();
    }
}

fn write_attr(attr: &Attr, prefixes: &Prefixes, out: &mut String) {
    prefixes.attr(attr.ns.as_deref(), out);
    out.push_str(&attr.local);
    out.push_str("=\"");
    out.push_str(&escape_attr(&attr.value));
    out.push('"');
}

#[cfg(test)]
mod tests {
    // Catches: a dirty Word save dropping prefixes for w14/wps/v and `mc:Ignorable`, which lost
    // paragraph ids and moved shapes into no namespace.
    use super::*;
    use nitro_xml_opc::xml::parse_xml_str;

    const SRC: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:wpc="http://schemas.microsoft.com/office/word/2010/wordprocessingCanvas" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:v="urn:schemas-microsoft-com:vml" mc:Ignorable="w14 wp14"><w:body><w:p w14:paraId="1A2B3C4D" w14:textId="77777777"><w:r><mc:AlternateContent><mc:Choice Requires="wps"><wps:wsp><wps:bodyPr/></wps:wsp></mc:Choice><mc:Fallback><v:shape xml:space="preserve" id="s1"/></mc:Fallback></mc:AlternateContent></w:r><w:r><w:t xml:space="preserve"> x </w:t></w:r></w:p><x:custom xmlns:x="urn:example:custom" x:a="1"/></w:body></w:document>"#;

    #[test]
    fn keeps_source_prefixes_and_ignorable() {
        let doc = parse_xml_str(SRC).unwrap();
        let xml = build_document_xml_from(&doc.root, SRC);
        assert!(xml.contains(r#"mc:Ignorable="w14 wp14""#), "{xml}");
        assert!(xml.contains(r#"w14:paraId="1A2B3C4D""#), "{xml}");
        assert!(xml.contains("<wps:wsp>"), "{xml}");
        assert!(xml.contains("<v:shape "), "{xml}");
        assert!(xml.contains(
            r#"xmlns:wpc="http://schemas.microsoft.com/office/word/2010/wordprocessingCanvas""#
        ));
        assert!(xml.contains(r#"<x:custom x:a="1"/>"#), "{xml}");
        assert!(xml.contains(r#"xmlns:x="urn:example:custom""#), "{xml}");
        assert!(xml.contains(
            r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#
        ));
        // Parses back to the same tree.
        let back = parse_xml_str(&xml).unwrap();
        assert_eq!(back.root, doc.root);
    }

    #[test]
    fn without_source_uses_office_prefixes_and_generates_the_rest() {
        let doc = parse_xml_str(SRC).unwrap();
        let xml = build_document_xml(&doc.root);
        assert!(xml.contains(r#"mc:Ignorable="w14 wp14""#), "{xml}");
        assert!(xml.contains(r#"w14:paraId="#), "{xml}");
        assert!(xml.contains("<wps:wsp>"), "{xml}");
        assert!(xml.contains(r#"xmlns:ns1="urn:example:custom""#), "{xml}");
        assert_eq!(parse_xml_str(&xml).unwrap().root, doc.root);
    }

    #[test]
    fn prefix_clash_gets_a_fresh_prefix() {
        let src = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:a="urn:not-drawingml"><w:body><a:x/><b:y xmlns:b="http://schemas.openxmlformats.org/drawingml/2006/main"/></w:body></w:document>"#;
        let doc = parse_xml_str(src).unwrap();
        let xml = build_document_xml_from(&doc.root, src);
        assert_eq!(parse_xml_str(&xml).unwrap().root, doc.root, "{xml}");
    }
}
