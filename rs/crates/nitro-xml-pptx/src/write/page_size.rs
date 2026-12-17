// SPDX-License-Identifier: MIT
//! Design > Slide Size at save time (#1429): the package the writer overlays the edits onto is
//! first scaled to the new slide size, the way PowerPoint scales a deck when its size changes.
//!
//! Every top-level shape box on every slide, layout and master is mapped through the deck's
//! [`PageTransform`] (one scale, then a centring offset), tables in those frames scale their
//! column widths and row heights, and every font size scales by the same factor. Shapes inside a
//! group keep their group-local coordinates: the group's own box carries them. `p:sldSz` takes the
//! new size. The model (see `edit::slide_size`) is scaled with the same rounding, so an edited
//! slide written over the scaled part agrees with it.

use std::cell::RefCell;
use std::sync::Arc;

use nitro_xml_opc::opc::Package;
use nitro_xml_opc::write::PackageWriter;

use crate::edit::slide_size::PageTransform;

/// The slide parts a size change rescales.
fn is_scaled_part(name: &str) -> bool {
    let name = name.trim_start_matches('/');
    let in_dir = |dir: &str| {
        name.strip_prefix(dir)
            .is_some_and(|rest| !rest.contains('/') && rest.ends_with(".xml"))
    };
    in_dir("ppt/slides/") || in_dir("ppt/slideLayouts/") || in_dir("ppt/slideMasters/")
}

/// A scaled package: the fingerprint of the package it came from, the transform, the bytes.
type Scaled = (u64, PageTransform, Arc<[u8]>);

thread_local! {
    /// The last package scaled: a save after every edit (the view refresh) reuses it.
    static LAST: RefCell<Option<Scaled>> = const { RefCell::new(None) };
}

fn fingerprint(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.len().hash(&mut h);
    bytes.hash(&mut h);
    h.finish()
}

/// `bytes` scaled to `page`, from a one-entry cache when the same package was scaled the same way.
pub fn scaled_package(bytes: &[u8], page: &PageTransform) -> Result<Arc<[u8]>, String> {
    let key = fingerprint(bytes);
    if let Some(hit) = LAST.with(|last| {
        last.borrow()
            .as_ref()
            .filter(|(k, p, _)| *k == key && p == page)
            .map(|(_, _, out)| Arc::clone(out))
    }) {
        return Ok(hit);
    }
    let out: Arc<[u8]> = Arc::from(scale_package(bytes, page)?);
    LAST.with(|last| *last.borrow_mut() = Some((key, *page, Arc::clone(&out))));
    Ok(out)
}

/// Scale every slide, layout and master of `bytes` and set `p:sldSz` (see the module docs).
pub fn scale_package(bytes: &[u8], page: &PageTransform) -> Result<Vec<u8>, String> {
    let mut pkg = Package::open(bytes).map_err(|e| e.to_string())?;
    // Scale only a package at the size the deck opened at: a later save of this host is already
    // at the new size.
    if let Some(pres) = pkg
        .text("ppt/presentation.xml")
        .map_err(|e| e.to_string())?
    {
        if slide_size_of(pres) != Some((page.from_cx, page.from_cy)) {
            return Ok(bytes.to_vec());
        }
    }
    let names: Vec<String> = pkg
        .part_names()
        .filter(|n| is_scaled_part(n) || n.trim_start_matches('/') == "ppt/presentation.xml")
        .map(str::to_owned)
        .collect();
    let mut writer = PackageWriter::open(bytes).map_err(|e| e.to_string())?;
    for name in names {
        let Some(xml) = pkg.text(&name).map_err(|e| e.to_string())? else {
            continue;
        };
        let size =
            (name.trim_start_matches('/') == "ppt/presentation.xml").then_some((page.cx, page.cy));
        let out = scale_part(xml, page, size);
        writer.replace(name.trim_start_matches('/'), out.into_bytes());
    }
    writer.finish().map_err(|e| e.to_string())
}

/// `p:sldSz` of a `presentation.xml`.
fn slide_size_of(xml: &str) -> Option<(i64, i64)> {
    let at = xml.find(":sldSz").or_else(|| xml.find("<sldSz"))?;
    let start = xml[..at].rfind('<')?;
    let tag = &xml[start..start + tag_end(&xml[start..])];
    let mut cx = None;
    let mut cy = None;
    for (name, range) in attrs(tag) {
        match name {
            "cx" => cx = tag[range].trim().parse().ok(),
            "cy" => cy = tag[range].trim().parse().ok(),
            _ => {}
        }
    }
    Some((cx?, cy?))
}

/// Elements that only wrap the shape they hold (`mc:AlternateContent`): a shape inside one is
/// still a top-level shape.
fn transparent(local: &str) -> bool {
    matches!(local, "AlternateContent" | "Choice" | "Fallback")
}

/// The nearest ancestor of `stack[at]` that is not a markup-compatibility wrapper.
fn effective_parent(stack: &[String], at: usize) -> Option<&str> {
    stack[..at]
        .iter()
        .rev()
        .map(String::as_str)
        .find(|l| !transparent(l))
}

/// True when the element at `stack[at]` is a shape directly on the slide's `p:spTree`.
fn top_level_shape(stack: &[String], at: usize) -> bool {
    effective_parent(stack, at) == Some("spTree")
}

/// The box an `a:off`/`a:ext` (pushed last on `stack` is its parent `xfrm`) belongs to: true when
/// that box is a top-level shape's.
fn xfrm_is_top_level(stack: &[String]) -> bool {
    let Some(xfrm_at) = stack.len().checked_sub(1) else {
        return false;
    };
    if stack[xfrm_at] != "xfrm" || xfrm_at == 0 {
        return false;
    }
    let holder = xfrm_at - 1;
    let shape = if matches!(stack[holder].as_str(), "spPr" | "grpSpPr") {
        match holder.checked_sub(1) {
            Some(s) => s,
            None => return false,
        }
    } else {
        holder
    };
    matches!(
        stack[shape].as_str(),
        "sp" | "pic" | "cxnSp" | "grpSp" | "graphicFrame" | "contentPart"
    ) && top_level_shape(stack, shape)
}

/// Inside a table of a top-level `p:graphicFrame`.
fn in_top_level_table(stack: &[String]) -> bool {
    stack
        .iter()
        .rposition(|l| l == "graphicFrame")
        .is_some_and(|at| top_level_shape(stack, at))
        && stack.iter().any(|l| l == "tbl")
}

pub(crate) fn scale_len(v: f64, s: f64) -> i64 {
    (v * s).round() as i64
}

pub(crate) fn scale_pos(v: f64, s: f64, t: f64) -> i64 {
    (v * s + t).round() as i64
}

/// Font size in hundredths of a point, scaled and kept in the range the schema allows.
pub(crate) fn scale_sz(sz: f64, s: f64) -> i64 {
    ((sz * s).round() as i64).clamp(100, 400_000)
}

/// One part's XML scaled by `page`; `size` sets `p:sldSz` (in `presentation.xml`).
pub fn scale_part(xml: &str, page: &PageTransform, size: Option<(i64, i64)>) -> String {
    let (s, tx, ty) = (page.s, page.tx, page.ty);
    let mut out = String::with_capacity(xml.len() + xml.len() / 64);
    let mut stack: Vec<String> = Vec::new();
    let bytes = xml.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let Some(rel) = xml[i..].find('<') else {
            out.push_str(&xml[i..]);
            break;
        };
        out.push_str(&xml[i..i + rel]);
        i += rel;
        let rest = &xml[i..];
        // Comments, processing instructions, CDATA and doctypes are copied as they are.
        if let Some((_, close)) = [
            ("<!--", "-->"),
            ("<![CDATA[", "]]>"),
            ("<?", "?>"),
            ("<!", ">"),
        ]
        .into_iter()
        .find(|(open, _)| rest.starts_with(open))
        {
            let end = rest
                .find(close)
                .map(|e| e + close.len())
                .unwrap_or(rest.len());
            out.push_str(&rest[..end]);
            i += end;
            continue;
        }
        let rest = &xml[i..];
        let end = tag_end(rest);
        let tag = &rest[..end];
        i += end;
        if tag.starts_with("</") {
            stack.pop();
            out.push_str(tag);
            continue;
        }
        let name_end = tag[1..]
            .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .map(|e| e + 1)
            .unwrap_or(tag.len());
        let qname = &tag[1..name_end];
        let local = qname.rsplit(':').next().unwrap_or(qname).to_owned();
        let self_closing = tag.ends_with("/>");
        let parent = stack.last().map(String::as_str);
        let rewritten = match (local.as_str(), parent) {
            ("off", Some("xfrm")) if xfrm_is_top_level(&stack) => map_attrs(tag, |n, v| match n {
                "x" => Some(scale_pos(v, s, tx).to_string()),
                "y" => Some(scale_pos(v, s, ty).to_string()),
                _ => None,
            }),
            ("ext", Some("xfrm")) if xfrm_is_top_level(&stack) => map_attrs(tag, |n, v| match n {
                "cx" | "cy" => Some(scale_len(v, s).to_string()),
                _ => None,
            }),
            ("gridCol", _) if in_top_level_table(&stack) => {
                map_attrs(tag, |n, v| (n == "w").then(|| scale_len(v, s).to_string()))
            }
            ("tr", _) if in_top_level_table(&stack) => {
                map_attrs(tag, |n, v| (n == "h").then(|| scale_len(v, s).to_string()))
            }
            ("rPr" | "defRPr" | "endParaRPr", _) => {
                map_attrs(tag, |n, v| (n == "sz").then(|| scale_sz(v, s).to_string()))
            }
            ("sldSz", _) if size.is_some() => {
                let (cx, cy) = size.unwrap_or_default();
                set_slide_size_attrs(tag, cx, cy)
            }
            _ => None,
        };
        out.push_str(rewritten.as_deref().unwrap_or(tag));
        if !self_closing {
            stack.push(local);
        }
    }
    out
}

/// Length of the tag at the start of `s` (through its `>`), skipping `>` inside quoted values.
fn tag_end(s: &str) -> usize {
    let mut quote: Option<u8> = None;
    for (at, b) in s.bytes().enumerate() {
        match (quote, b) {
            (Some(q), _) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'>') => return at + 1,
            _ => {}
        }
    }
    s.len()
}

/// The attributes of `tag` as (name, value range).
fn attrs(tag: &str) -> Vec<(&str, std::ops::Range<usize>)> {
    let b = tag.as_bytes();
    let mut at = tag[1..]
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .map(|e| e + 1)
        .unwrap_or(tag.len());
    let mut found = Vec::new();
    loop {
        while at < b.len() && b[at].is_ascii_whitespace() {
            at += 1;
        }
        if at >= b.len() || b[at] == b'/' || b[at] == b'>' {
            break;
        }
        let name_start = at;
        while at < b.len() && b[at] != b'=' && !b[at].is_ascii_whitespace() && b[at] != b'>' {
            at += 1;
        }
        let name = &tag[name_start..at];
        while at < b.len() && (b[at].is_ascii_whitespace() || b[at] == b'=') {
            at += 1;
        }
        if at >= b.len() || (b[at] != b'"' && b[at] != b'\'') {
            break;
        }
        let q = b[at];
        let value_start = at + 1;
        let Some(len) = tag[value_start..].find(q as char) else {
            break;
        };
        found.push((name, value_start..value_start + len));
        at = value_start + len + 1;
    }
    found
}

/// `tag` with the numeric attributes `f` maps replaced; `None` when nothing changed.
fn map_attrs(tag: &str, f: impl Fn(&str, f64) -> Option<String>) -> Option<String> {
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for (name, range) in attrs(tag) {
        let local = name.rsplit(':').next().unwrap_or(name);
        let Ok(v) = tag[range.clone()].trim().parse::<f64>() else {
            continue;
        };
        if let Some(next) = f(local, v) {
            edits.push((range, next));
        }
    }
    if edits.is_empty() {
        return None;
    }
    let mut out = tag.to_owned();
    for (range, next) in edits.into_iter().rev() {
        out.replace_range(range, &next);
    }
    Some(out)
}

/// `p:sldSz` for `cx` x `cy`: PowerPoint marks a 4:3 deck `screen4x3`; any other size carries no
/// preset name (a stale one would make a reader assume the old size).
fn set_slide_size_attrs(tag: &str, cx: i64, cy: i64) -> Option<String> {
    let qname_end = tag[1..]
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .map(|e| e + 1)
        .unwrap_or(tag.len());
    let qname = &tag[1..qname_end];
    let mut out = format!("<{qname} cx=\"{cx}\" cy=\"{cy}\"");
    if (cx, cy) == (9_144_000, 6_858_000) {
        out.push_str(" type=\"screen4x3\"");
    }
    for (name, range) in attrs(tag) {
        if !matches!(name, "cx" | "cy" | "type") {
            out.push_str(&format!(" {name}=\"{}\"", &tag[range]));
        }
    }
    out.push_str(if tag.ends_with("/>") { "/>" } else { ">" });
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(s: f64, tx: f64, ty: f64) -> PageTransform {
        PageTransform {
            from_cx: 9_144_000,
            from_cy: 6_858_000,
            cx: 12_192_000,
            cy: 6_858_000,
            s,
            tx,
            ty,
        }
    }

    #[test]
    fn catches_group_children_or_extlst_scaled_like_slide_shapes() {
        // Catches: a group's children moved twice (their own box and the group's), or an `p:ext` in an extLst
        // taken for a shape size.
        let xml = r#"<p:sld xmlns:p="p" xmlns:a="a"><p:cSld><p:spTree><p:grpSp><p:grpSpPr><a:xfrm><a:off x="100" y="200"/><a:ext cx="1000" cy="2000"/><a:chOff x="100" y="200"/><a:chExt cx="1000" cy="2000"/></a:xfrm></p:grpSpPr><p:sp><p:spPr><a:xfrm><a:off x="100" y="200"/><a:ext cx="10" cy="20"/></a:xfrm></p:spPr><p:txBody><a:p><a:r><a:rPr lang="en-US" sz="1800"/><a:t>x &gt; y</a:t></a:r></a:p></p:txBody></p:sp></p:grpSp><mc:AlternateContent xmlns:mc="mc"><mc:Choice Requires="p14"><p:sp><p:spPr><a:xfrm rot="5"><a:off x="10" y="10"/><a:ext cx="10" cy="10"/></a:xfrm></p:spPr></p:sp></mc:Choice></mc:AlternateContent></p:spTree></p:cSld><p:extLst><p:ext uri="{X}"/></p:extLst></p:sld>"#;
        let out = scale_part(xml, &page(2.0, 5.0, 7.0), None);
        assert!(out.contains(r#"<a:off x="205" y="407"/><a:ext cx="2000" cy="4000"/><a:chOff x="100" y="200"/><a:chExt cx="1000" cy="2000"/>"#), "{out}");
        assert!(
            out.contains(r#"<a:off x="100" y="200"/><a:ext cx="10" cy="20"/>"#),
            "{out}"
        );
        assert!(out.contains(r#"sz="3600""#), "{out}");
        assert!(
            out.contains(r#"<a:off x="25" y="27"/><a:ext cx="20" cy="20"/>"#),
            "{out}"
        );
        assert!(
            out.contains(r#"<p:ext uri="{X}"/>"#) && out.contains("x &gt; y"),
            "{out}"
        );
    }

    #[test]
    fn catches_tables_keeping_old_columns_or_slide_size_keeping_old_preset() {
        // Catches: a table frame scaled while its grid keeps the old widths, and a resized deck still marked 4:3.
        let xml = r#"<p:sld xmlns:p="p" xmlns:a="a"><p:cSld><p:spTree><p:graphicFrame><p:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="50"/></p:xfrm><a:graphic><a:graphicData><a:tbl><a:tblGrid><a:gridCol w="60"/><a:gridCol w="40"/></a:tblGrid><a:tr h="50"><a:tc/></a:tr></a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree></p:cSld></p:sld>"#;
        let out = scale_part(xml, &page(0.5, 0.0, 0.0), None);
        assert!(
            out.contains(r#"<a:gridCol w="30"/><a:gridCol w="20"/>"#)
                && out.contains(r#"<a:tr h="25">"#),
            "{out}"
        );
        let pres = r#"<p:presentation xmlns:p="p"><p:sldSz cx="9144000" cy="6858000" type="screen4x3"/></p:presentation>"#;
        let out = scale_part(pres, &page(1.0, 0.0, 0.0), Some((12_192_000, 6_858_000)));
        assert!(
            out.contains(r#"<p:sldSz cx="12192000" cy="6858000"/>"#),
            "{out}"
        );
    }
}
