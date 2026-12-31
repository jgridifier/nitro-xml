// SPDX-License-Identifier: MIT
//! Headers, footers and page numbers, and the section break.
//!
//! `{"op":"headerFooter","at":<section>,"part":"header"|"footer", ...}` changes the header or footer that section shows: its
//! own, or the one it takes from the section before it. When there is none, the first section gets one and every section
//! shows it. One of:
//! - `text` `{left,center,right}`: one line in three places, replacing what was there. `{page}`, `{pages}` and `{date}` in it
//!   are fields. Three empty strings take the line away.
//! - `pageNumber` `{align,text}`: a line of its own, replacing the page number line this or Word's gallery put in before.
//!   Without `text` the page number goes.
//!
//! `{"op":"sectionBreak","at":<paraId>,"type":"nextPage"|"continuous"|"evenPage"|"oddPage"}`: the paragraph ends a section set
//! up like the one it is in; what follows starts as `type` says.

use nitro_xml_opc::small_sort::SmallSort;
use serde_json::Value;

use nitro_xml_opc::xml::{ns, parse_xml_str, Attr, Element, Node};

use super::super::element::{first_w_mut, make_w, set_w_attr};
use super::design::{put_watermark, take_watermarks};
use super::section::{body_mut, child, for_each_section};
use super::PackageEdit;
use crate::write::package_ops::package::DOCUMENT;
use crate::xml_util::{first_w, get_w};

const REL_HEADER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header";
const REL_FOOTER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer";
const CT_HEADER: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml";
const CT_FOOTER: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml";
/// What Word calls the building block a page number line comes from: Remove Page Numbers looks for it.
const GALLERY: &str = "Page Numbers";

pub(super) fn apply(package: &mut PackageEdit<'_>, op: &Value) -> Result<(), String> {
    let header = op.get("part").and_then(Value::as_str) != Some("footer");
    let at = op.get("at").and_then(Value::as_str);
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
    let number = op
        .get("pageNumber")
        .map(|n| (text(n, "align"), text(n, "text")));
    let part = match shown_part(package, header, at)? {
        Some(part) => part,
        // Nothing to take a page number from.
        None if number.as_ref().is_some_and(|(_, t)| t.is_empty()) => return Ok(()),
        None => add_part(package, header)?,
    };
    let width = text_width(package, at)?;
    let style = if header { "Header" } else { "Footer" };
    let root = package
        .part(&part)?
        .ok_or_else(|| format!("{part} missing"))?;
    // A watermark lives in the header but is no part of its text: it stays, whatever the text becomes.
    let mut watermarks = Vec::new();
    take_watermarks(root, &mut watermarks);
    if let Some((align, text)) = number {
        remove_page_numbers(root);
        if !text.is_empty() {
            let line = paragraph(&line_xml(style, &align, &text))?;
            let place = if header { "Top" } else { "Bottom" };
            let sdt = fragment(&format!(
                r#"<w:sdt><w:sdtPr><w:docPartObj><w:docPartGallery w:val="{GALLERY} ({place} of Page)"/><w:docPartUnique/></w:docPartObj></w:sdtPr><w:sdtContent/></w:sdt>"#
            ))?;
            let mut sdt = sdt;
            if let Some(content) = first_w_mut(&mut sdt, "sdtContent") {
                content.children.push(Node::Element(line));
            }
            root.children
                .retain(|n| !matches!(n, Node::Element(e) if is_blank_paragraph(e)));
            root.children.push(Node::Element(sdt));
        }
    } else if let Some(t) = op.get("text") {
        let (left, center, right) = (text(t, "left"), text(t, "center"), text(t, "right"));
        let xml = match (left.is_empty(), center.is_empty(), right.is_empty()) {
            (_, true, true) => line_xml(style, "left", &left),
            (true, false, true) => line_xml(style, "center", &center),
            (true, true, false) => line_xml(style, "right", &right),
            _ => tabbed_xml(style, width, [&left, &center, &right]),
        };
        let line = paragraph(&xml)?;
        // A page number line has its own menu: it stays, under the text.
        root.children
            .retain(|n| matches!(n, Node::Element(e) if is_page_number(e)));
        root.children.insert(0, Node::Element(line));
    }
    if !root.children.iter().any(|n| matches!(n, Node::Element(_))) {
        root.children.push(Node::Element(make_w("p")));
    }
    for run in watermarks {
        put_watermark(root, run);
    }
    Ok(())
}

/// `{"op":"clearStory","parts":[<name>]}`: headers or footers with nothing in them but an empty line, and the watermark they had.
pub(super) fn clear(package: &mut PackageEdit<'_>, op: &Value) -> Result<(), String> {
    for part in op
        .get("parts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(root) = package.part(part.as_str().unwrap_or(""))? else {
            continue;
        };
        let mut watermarks = Vec::new();
        take_watermarks(root, &mut watermarks);
        let style = if root.local == "ftr" {
            "Footer"
        } else {
            "Header"
        };
        root.children = vec![Node::Element(paragraph(&line_xml(style, "left", ""))?)];
        for run in watermarks {
            put_watermark(root, run);
        }
    }
    Ok(())
}

/// Put a section break after the paragraph `at`.
pub(super) fn section_break(package: &mut PackageEdit<'_>, op: &Value) -> Result<(), String> {
    let at = op.get("at").and_then(Value::as_str).unwrap_or("");
    let kind = op
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("nextPage")
        .to_owned();
    let root = package.document()?;
    let Some(following) = section_after(root, at)? else {
        // The paragraph is gone, or ends a section already.
        return Ok(());
    };
    let mut added = false;
    if let Some(body) = body_mut(root) {
        if let Some(p) = find_paragraph(body, at) {
            if first_w_mut(p, "pPr").is_none() {
                p.children.insert(0, Node::Element(make_w("pPr")));
            }
            if let Some(props) = first_w_mut(p, "pPr") {
                if first_w_mut(props, "sectPr").is_none() {
                    let end = props
                        .children
                        .iter()
                        .position(|n| matches!(n, Node::Element(e) if e.local == "pPrChange"))
                        .unwrap_or(props.children.len());
                    props.children.insert(end, Node::Element(following));
                    added = true;
                }
            }
        }
    }
    if !added {
        return Ok(());
    }
    // The section that follows says how it starts, and takes its headers from the one before it.
    let mut passed = false;
    let mut done = false;
    each_section_with_owner(root, &mut |sect, owner| {
        if done {
            return;
        }
        if passed {
            set_w_attr(child(sect, "type"), "val", &kind);
            sect.children.retain(|n| {
                !matches!(n, Node::Element(e) if matches!(e.local.as_str(), "headerReference" | "footerReference"))
            });
            done = true;
        } else if owner == Some(at) {
            passed = true;
        }
    });
    Ok(())
}

fn find_paragraph<'a>(parent: &'a mut Element, id: &str) -> Option<&'a mut Element> {
    for node in &mut parent.children {
        let Node::Element(e) = node else { continue };
        if e.local == "p" {
            if para_id(e).is_some_and(|p| p.eq_ignore_ascii_case(id)) {
                return Some(e);
            }
        } else if matches!(e.local.as_str(), "sdt" | "sdtContent" | "customXml") {
            if let Some(p) = find_paragraph(e, id) {
                return Some(p);
            }
        }
    }
    None
}

fn para_id(p: &Element) -> Option<&str> {
    p.attrs
        .iter()
        .find(|a| a.local == "paraId")
        .map(|a| a.value.as_str())
}

/// A copy of the `w:sectPr` that covers paragraph `at`: the first one at or after it. `None` when the paragraph is not in
/// the body or ends a section itself.
fn section_after(root: &mut Element, at: &str) -> Result<Option<Element>, String> {
    // The last section's `w:sectPr` is made when the body has none.
    for_each_section(root, None, &mut |_| Ok(()))?;
    let Some(body) = body_mut(root) else {
        return Ok(None);
    };
    let mut seen = false;
    let mut found = None;
    fn walk(e: &Element, at: &str, seen: &mut bool, found: &mut Option<Element>) {
        for n in &e.children {
            let Node::Element(c) = n else { continue };
            if found.is_some() {
                return;
            }
            match c.local.as_str() {
                "p" => {
                    let here = para_id(c).is_some_and(|p| p.eq_ignore_ascii_case(at));
                    let sect = first_w(first_w(Some(c), "pPr"), "sectPr");
                    if here && sect.is_some() {
                        return;
                    }
                    *seen |= here;
                    if *seen {
                        *found = sect.cloned();
                    }
                }
                "sectPr" if *seen => *found = Some(c.clone()),
                "sdt" | "sdtContent" | "customXml" => walk(c, at, seen, found),
                _ => {}
            }
        }
    }
    walk(body, at, &mut seen, &mut found);
    Ok(found)
}

/// Every `w:sectPr` in order, with the `paraId` of the paragraph that holds it (`None` for the body's own).
fn each_section_with_owner(root: &mut Element, f: &mut dyn FnMut(&mut Element, Option<&str>)) {
    fn walk(e: &mut Element, f: &mut dyn FnMut(&mut Element, Option<&str>)) {
        for n in &mut e.children {
            let Node::Element(c) = n else { continue };
            match c.local.as_str() {
                "p" => {
                    let id = para_id(c).map(str::to_owned);
                    if let Some(sect) = first_w_mut(c, "pPr").and_then(|p| first_w_mut(p, "sectPr"))
                    {
                        f(sect, id.as_deref());
                    }
                }
                "sectPr" => f(c, None),
                "sdt" | "sdtContent" | "customXml" => walk(c, f),
                _ => {}
            }
        }
    }
    if let Some(body) = body_mut(root) {
        walk(body, f);
    }
}

/// The part the section `at` shows on ordinary pages: its own, else the nearest earlier section's.
fn shown_part(
    package: &mut PackageEdit<'_>,
    header: bool,
    at: Option<&str>,
) -> Result<Option<String>, String> {
    let local = if header {
        "headerReference"
    } else {
        "footerReference"
    };
    let mut rel: Option<String> = None;
    let mut done = false;
    each_section_with_owner(package.document()?, &mut |sect, owner| {
        if done {
            return;
        }
        for n in &sect.children {
            let Node::Element(e) = n else { continue };
            let kind = get_w(Some(e), "type");
            if e.local == local && kind.as_deref().unwrap_or("default") == "default" {
                rel = e
                    .attrs
                    .iter()
                    .find(|a| a.local == "id")
                    .map(|a| a.value.clone());
            }
        }
        done = owner.is_some() && owner == at;
    });
    let Some(rel) = rel else { return Ok(None) };
    let target = package
        .relationships(DOCUMENT)?
        .get(&rel)
        .map(|r| r.target.clone());
    Ok(target.map(|t| match t.strip_prefix('/') {
        Some(absolute) => absolute.to_owned(),
        None => format!("word/{t}"),
    }))
}

/// Every header part the document's pages show; with `make`, one for the first section when there is none.
pub(super) fn shown_headers(
    package: &mut PackageEdit<'_>,
    make: bool,
) -> Result<Vec<String>, String> {
    let parts = |package: &mut PackageEdit<'_>| -> Result<Vec<String>, String> {
        let mut found: Vec<String> = package
            .relationships(DOCUMENT)?
            .values()
            .filter(|r| r.type_ == REL_HEADER)
            .map(|r| match r.target.strip_prefix('/') {
                Some(absolute) => absolute.to_owned(),
                None => format!("word/{}", r.target),
            })
            .collect();
        found.small_sort();
        found.dedup();
        found.retain(|part| package.has(part));
        Ok(found)
    };
    if make && shown_part(package, true, None)?.is_none() {
        add_part(package, true)?;
    }
    parts(package)
}

pub(super) fn content_type(header: bool) -> &'static str {
    if header {
        CT_HEADER
    } else {
        CT_FOOTER
    }
}

/// A new, empty header or footer on the first section, which every later one without its own shows too.
fn add_part(package: &mut PackageEdit<'_>, header: bool) -> Result<String, String> {
    let (stem, root) = if header {
        ("word/header", "hdr")
    } else {
        ("word/footer", "ftr")
    };
    let name = package.free_name(stem, "xml");
    package.put_part(
        &name,
        &format!(
            r#"<w:{root} xmlns:w="{}" xmlns:r="{}"><w:p/></w:{root}>"#,
            ns::W,
            ns::R
        ),
        content_type(header),
    )?;
    add_reference(package, header, &name, "default")?;
    Ok(name)
}

/// Have the first section show the part `name` on its `slot` pages (`first`, `even`, `default`).
pub(super) fn add_reference(
    package: &mut PackageEdit<'_>,
    header: bool,
    name: &str,
    slot: &str,
) -> Result<(), String> {
    let (local, type_) = if header {
        ("headerReference", REL_HEADER)
    } else {
        ("footerReference", REL_FOOTER)
    };
    let target = name.trim_start_matches("word/").to_owned();
    let id = package.relate(DOCUMENT, type_, &target, false)?;
    for_each_section(package.document()?, None, &mut |_| Ok(()))?;
    let mut first = true;
    each_section_with_owner(package.document()?, &mut |sect, _| {
        if std::mem::take(&mut first) {
            sect.children.retain(|n| {
                !matches!(n, Node::Element(e) if e.local == local
                    && get_w(Some(e), "type").as_deref().unwrap_or("default") == slot)
            });
            let mut reference = make_w(local);
            set_w_attr(&mut reference, "type", slot);
            reference.attrs.push(Attr {
                ns: Some(ns::R.into()),
                local: "id".to_owned(),
                value: id.clone(),
            });
            let after_headers = sect
                .children
                .iter()
                .take_while(|n| matches!(n, Node::Element(e) if e.local == "headerReference"))
                .count();
            sect.children
                .insert(after_headers, Node::Element(reference));
        }
    });
    Ok(())
}

/// The text column's width in twips on the pages of section `at`.
fn text_width(package: &mut PackageEdit<'_>, at: Option<&str>) -> Result<i64, String> {
    let mut width = 9360;
    for_each_section(package.document()?, at, &mut |sect| {
        let n = |e: &str, a: &str, or: i64| {
            get_w(first_w(Some(sect), e), a)
                .and_then(|v| v.parse().ok())
                .unwrap_or(or)
        };
        width = n("pgSz", "w", 12240) - n("pgMar", "left", 1440) - n("pgMar", "right", 1440);
        Ok(())
    })?;
    Ok(width.max(1440))
}

fn fragment(xml: &str) -> Result<Element, String> {
    // The namespace goes on the fragment's own root; the saver writes it once.
    let at = xml.find([' ', '>', '/']).unwrap_or(0);
    let xml = format!("{} xmlns:w=\"{}\"{}", &xml[..at], ns::W, &xml[at..]);
    let mut root = parse_xml_str(&xml).map_err(|e| e.to_string())?.root;
    root.attrs
        .retain(|a| a.ns.as_deref() != Some("http://www.w3.org/2000/xmlns/"));
    Ok(root)
}

fn paragraph(xml: &str) -> Result<Element, String> {
    fragment(xml)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Text with `{page}`, `{pages}` and `{date}` as runs and fields.
fn runs_xml(text: &str) -> String {
    const FIELDS: [(&str, &str, &str); 3] = [
        ("{page}", "PAGE", "1"),
        ("{pages}", "NUMPAGES", "1"),
        ("{date}", r#"DATE \@ "MMMM d, yyyy""#, ""),
    ];
    let mut out = String::new();
    let mut rest = text;
    let plain = |out: &mut String, t: &str| {
        if !t.is_empty() {
            out.push_str(&format!(
                r#"<w:r><w:t xml:space="preserve">{}</w:t></w:r>"#,
                escape(t)
            ));
        }
    };
    while let Some((at, (token, instr, shown))) = FIELDS
        .iter()
        .filter_map(|f| rest.find(f.0).map(|at| (at, *f)))
        .min_by_key(|(at, _)| *at)
    {
        plain(&mut out, &rest[..at]);
        out.push_str(&format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{shown}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            escape(instr)
        ));
        rest = &rest[at + token.len()..];
    }
    plain(&mut out, rest);
    out
}

fn line_xml(style: &str, align: &str, text: &str) -> String {
    let jc = match align {
        "center" | "right" => format!(r#"<w:jc w:val="{align}"/>"#),
        _ => String::new(),
    };
    format!(
        r#"<w:p><w:pPr><w:pStyle w:val="{style}"/>{jc}</w:pPr>{}</w:p>"#,
        runs_xml(text)
    )
}

fn tabbed_xml(style: &str, width: i64, parts: [&str; 3]) -> String {
    let tab = "<w:r><w:tab/></w:r>";
    // The built-in Header and Footer styles have stops for a 6.5 inch column.
    let clear: String = [4680, 9360]
        .iter()
        .filter(|p| **p != width / 2 && **p != width)
        .map(|p| format!(r#"<w:tab w:val="clear" w:pos="{p}"/>"#))
        .collect();
    format!(
        r#"<w:p><w:pPr><w:pStyle w:val="{style}"/><w:tabs>{clear}<w:tab w:val="center" w:pos="{}"/><w:tab w:val="right" w:pos="{width}"/></w:tabs></w:pPr>{}{tab}{}{tab}{}</w:p>"#,
        width / 2,
        runs_xml(parts[0]),
        runs_xml(parts[1]),
        runs_xml(parts[2]),
    )
}

/// The line Insert > Page Number put in, here or in Word.
fn is_page_number(e: &Element) -> bool {
    e.local == "sdt"
        && get_w(
            first_w(
                first_w(first_w(Some(e), "sdtPr"), "docPartObj"),
                "docPartGallery",
            ),
            "val",
        )
        .is_some_and(|v| v.starts_with(GALLERY))
}

fn is_blank_paragraph(e: &Element) -> bool {
    e.local == "p"
        && !e
            .children
            .iter()
            .any(|n| matches!(n, Node::Element(c) if c.local != "pPr"))
}

/// Whether a paragraph says nothing but the page number (`PAGE`, and words such as "Page 1 of 9").
fn only_a_page_number(p: &Element) -> bool {
    fn instructions(e: &Element, out: &mut Vec<String>) {
        for n in &e.children {
            let Node::Element(c) = n else { continue };
            if c.local == "instrText" {
                out.push(c.text_content());
            }
            if let Some(i) = get_w(Some(c), "instr") {
                out.push(i);
            }
            instructions(c, out);
        }
    }
    let mut fields = Vec::new();
    instructions(p, &mut fields);
    let name = |i: &String| i.trim().split(' ').next().unwrap_or("").to_uppercase();
    fields.iter().any(|i| name(i) == "PAGE")
        && fields
            .iter()
            .all(|i| matches!(name(i).as_str(), "PAGE" | "NUMPAGES" | "SECTIONPAGES"))
        && p.text_content().len() < 60
        && !p.text_content().contains('\t')
}

fn remove_page_numbers(root: &mut Element) {
    root.children.retain(|n| match n {
        Node::Element(e) if e.local == "p" => !only_a_page_number(e),
        Node::Element(e) => !is_page_number(e),
        Node::Text(_) => true,
        #[allow(unreachable_patterns)]
        _ => true,
    });
}
