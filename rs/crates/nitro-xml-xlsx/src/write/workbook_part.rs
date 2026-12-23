// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/write/workbook-part.ts; changes listed in PROVENANCE.md.
//! `workbook.xml`: sheets, defined names, and `calcPr fullCalcOnLoad="1"` on a dirty save.

use nitro_xml_opc::xml::ns;
use nitro_xml_opc::xml::{parse_xml_str, Element};

use crate::model::{DefinedName, SheetState, WorkbookSlice};

use super::fragments::direct_child_xml;
use super::xml_out::{attr_str, attr_u32, escape_attr, escape_text, XML_HEADER};

const KEPT_BEFORE_SHEETS: &[&str] = &["fileVersion", "fileSharing"];
const KEPT_AFTER_SHEETS: &[&str] = &["functionGroups", "externalReferences"];
const KEPT_TAIL: &[&str] = &[
    "oleSize",
    "customWorkbookViews",
    "pivotCaches",
    "smartTagPr",
    "smartTagTypes",
    "webPublishing",
    "fileRecoveryPr",
    "webPublishObjects",
    "extLst",
];

pub struct SheetRef {
    pub name: String,
    pub sheet_id: u32,
    pub state: SheetState,
    pub rel_id: String,
}

fn child<'a>(root: &'a Element, name: &str) -> Option<&'a Element> {
    root.children.iter().find_map(|node| match node {
        nitro_xml_opc::xml::Node::Element(el) if el.local == name => Some(el),
        _ => None,
    })
}

fn copy_attrs(node: Option<&Element>, skip: &[&str]) -> String {
    let Some(node) = node else {
        return String::new();
    };
    let mut out = String::new();
    for attr in &node.attrs {
        if skip.contains(&attr.local.as_str()) {
            continue;
        }
        if attr.ns.is_some() {
            continue;
        }
        out.push_str(&format!(" {}=\"{}\"", attr.local, escape_attr(&attr.value)));
    }
    out
}

fn raw_named(children: &[(String, String)], names: &[&str]) -> String {
    let mut out = String::new();
    for name in names {
        for (local, xml) in children {
            if local == name {
                out.push_str(xml);
            }
        }
    }
    out
}

/// Builds `workbook.xml`. `full_calc_on_load` is the dirty-save flag (negative control clears it).
pub fn workbook_xml(
    workbook: &WorkbookSlice,
    sheets: &[SheetRef],
    active_tab: u32,
    source_xml: Option<&str>,
    full_calc_on_load: bool,
) -> String {
    let children = source_xml.map(direct_child_xml).unwrap_or_default();
    let parsed = source_xml.and_then(|xml| parse_xml_str(xml).ok());
    let root = parsed.as_ref().map(|doc| &doc.root);
    // Carried children (`fileVersion`, `extLst`, ...) keep their source prefixes.
    let attrs = super::fragments::root_namespaces(source_xml, &[("", ns::X), ("r", ns::R)], &[]);
    let mut out = format!("{XML_HEADER}<workbook{attrs}>");
    // Never invent a fileVersion: it would claim Excel last edited a file it did not.
    out.push_str(&raw_named(&children, KEPT_BEFORE_SHEETS));
    let date = if workbook.date1904 {
        " date1904=\"1\""
    } else {
        ""
    };
    out.push_str(&format!(
        "<workbookPr{}{date}/>",
        copy_attrs(root.and_then(|r| child(r, "workbookPr")), &["date1904"])
    ));
    let view = root.and_then(|r| child(r, "bookViews")).and_then(|views| {
        views.children.iter().find_map(|node| match node {
            nitro_xml_opc::xml::Node::Element(el) if el.local == "workbookView" => Some(el),
            _ => None,
        })
    });
    let active = if active_tab > 0 {
        format!(" activeTab=\"{active_tab}\"")
    } else {
        String::new()
    };
    out.push_str(&format!(
        "<bookViews><workbookView{}{active}/></bookViews>",
        copy_attrs(view, &["activeTab", "firstSheet"])
    ));
    out.push_str("<sheets>");
    for sheet in sheets {
        let state = match sheet.state {
            SheetState::Visible => None,
            other => Some(other.as_str()),
        };
        let rel_id = format!(" r:id=\"{}\"", escape_attr(&sheet.rel_id));
        let attrs = format!(
            "{}{}{}{rel_id}",
            attr_str("name", Some(&sheet.name)),
            attr_u32("sheetId", Some(sheet.sheet_id)),
            attr_str("state", state),
        );
        out.push_str(&format!("<sheet{attrs}/>"));
    }
    out.push_str("</sheets>");
    out.push_str(&raw_named(&children, KEPT_AFTER_SHEETS));
    if !workbook.defined_names.is_empty() {
        out.push_str("<definedNames>");
        for name in &workbook.defined_names {
            out.push_str(&defined_name_xml(name));
        }
        out.push_str("</definedNames>");
    }
    let calc = root.and_then(|r| child(r, "calcPr"));
    let mode = if workbook.calc_mode.as_deref() == Some("manual") {
        " calcMode=\"manual\""
    } else {
        ""
    };
    let iterate = if let Some((count, delta)) = workbook.iterate {
        format!(" iterate=\"1\" iterateCount=\"{count}\" iterateDelta=\"{delta}\"")
    } else {
        String::new()
    };
    let full = if full_calc_on_load {
        " fullCalcOnLoad=\"1\""
    } else {
        ""
    };
    out.push_str(&format!(
        "<calcPr{}{mode}{iterate}{full}/>",
        copy_attrs(
            calc,
            &[
                "fullCalcOnLoad",
                "calcMode",
                "iterate",
                "iterateCount",
                "iterateDelta",
            ]
        )
    ));
    out.push_str(&raw_named(&children, KEPT_TAIL));
    out.push_str("</workbook>");
    out
}

fn defined_name_xml(name: &DefinedName) -> String {
    let hidden = if name.hidden == Some(true) {
        Some("1")
    } else {
        None
    };
    let local = name.local_sheet.map(|id| id.to_string());
    format!(
        "<definedName{}{}{}{}>{}</definedName>",
        attr_str("name", Some(&name.name)),
        attr_str("comment", name.comment.as_deref()),
        attr_str("localSheetId", local.as_deref()),
        attr_str("hidden", hidden),
        escape_text(&name.formula),
    )
}

/// Elements CT_Workbook allows after `calcPr` (ECMA-376 §18.2.27); a new `calcPr` goes before the first.
const AFTER_CALC_PR: &[&str] = &[
    "oleSize",
    "customWorkbookViews",
    "pivotCaches",
    "smartTagPr",
    "smartTagTypes",
    "webPublishing",
    "fileRecoveryPr",
    "webPublishObjects",
    "extLst",
];

/// A direct child start tag of the root: byte span, qualified name, and whether it self-closes.
struct ChildTag<'a> {
    start: usize,
    tag_end: usize,
    qname: &'a str,
}

fn local_of(qname: &str) -> &str {
    qname.rsplit(':').next().unwrap_or(qname)
}

/// End (exclusive) of a start/end tag beginning at `lt`, honouring quoted attribute values.
fn tag_end(xml: &[u8], lt: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    let mut i = lt + 1;
    while i < xml.len() {
        let b = xml[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i + 1),
            None => {}
        }
        i += 1;
    }
    None
}

fn find_from(xml: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    xml.get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

fn tag_qname(src: &str, lt: usize) -> &str {
    let rest = &src[lt + 1..];
    let end = rest
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(rest.len());
    &rest[..end]
}

/// Root qualified name plus its direct child start tags and the offset of the root end tag.
fn scan_children(src: &str) -> Option<(&str, Vec<ChildTag<'_>>, usize)> {
    let xml = src.as_bytes();
    let mut i = 0;
    let mut root: Option<&str> = None;
    let mut depth = 0usize;
    let mut kids = Vec::new();
    while let Some(lt) = find_from(xml, i, b"<") {
        if xml[lt..].starts_with(b"<!--") {
            i = find_from(xml, lt + 4, b"-->")? + 3;
            continue;
        }
        if xml[lt..].starts_with(b"<![CDATA[") {
            i = find_from(xml, lt + 9, b"]]>")? + 3;
            continue;
        }
        if xml[lt..].starts_with(b"<?") {
            i = find_from(xml, lt + 2, b"?>")? + 2;
            continue;
        }
        if xml[lt..].starts_with(b"<!") {
            i = tag_end(xml, lt)?;
            continue;
        }
        let end = tag_end(xml, lt)?;
        if xml.get(lt + 1) == Some(&b'/') {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some((root?, kids, lt));
            }
            i = end;
            continue;
        }
        let self_closing = xml[end - 2] == b'/';
        let qname = tag_qname(src, lt);
        if root.is_none() {
            if self_closing {
                return None;
            }
            root = Some(qname);
        } else if depth == 1 {
            kids.push(ChildTag {
                start: lt,
                tag_end: end,
                qname,
            });
        }
        if !self_closing {
            depth += 1;
        }
        i = end;
    }
    None
}

/// Byte span `(start, end)` of attribute `name` (unprefixed), including its leading whitespace.
fn attr_span(tag: &str, name: &str) -> Option<(usize, usize, usize, usize)> {
    let bytes = tag.as_bytes();
    let mut i = 1 + tag_qname(tag, 0).len();
    loop {
        let ws = i;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'/' || bytes[i] == b'>' || i == ws {
            return None;
        }
        let name_start = i;
        while i < bytes.len() && bytes[i] != b'=' && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let attr_name = &tag[name_start..i];
        while i < bytes.len() && bytes[i] != b'"' && bytes[i] != b'\'' {
            i += 1;
        }
        let quote = *bytes.get(i)?;
        let value_start = i + 1;
        let value_end = value_start + tag[value_start..].find(quote as char)?;
        i = value_end + 1;
        if attr_name == name {
            return Some((ws, i, value_start, value_end));
        }
    }
}

/// Patches only `calcPr` in the original `workbook.xml` text: sets `fullCalcOnLoad="1"` (or removes it
/// when `full_calc_on_load` is false), creating `<calcPr fullCalcOnLoad="1"/>` in schema order when absent.
/// Every other byte is kept (#509). `None` means the source is not a well-formed workbook root.
pub fn patch_calc_pr(src: &str, full_calc_on_load: bool) -> Option<String> {
    let (root, kids, root_close) = scan_children(src)?;
    if local_of(root) != "workbook" {
        return None;
    }
    if let Some(calc) = kids.iter().find(|k| local_of(k.qname) == "calcPr") {
        let tag = &src[calc.start..calc.tag_end];
        let patched = match (attr_span(tag, "fullCalcOnLoad"), full_calc_on_load) {
            (Some((_, _, vs, ve)), true) => format!("{}1{}", &tag[..vs], &tag[ve..]),
            (Some((ws, end, _, _)), false) => format!("{}{}", &tag[..ws], &tag[end..]),
            (None, true) => {
                let close = if tag.ends_with("/>") { 2 } else { 1 };
                let body = tag[..tag.len() - close].trim_end();
                format!("{body} fullCalcOnLoad=\"1\"{}", &tag[body.len()..])
            }
            (None, false) => tag.to_owned(),
        };
        return Some(format!(
            "{}{patched}{}",
            &src[..calc.start],
            &src[calc.tag_end..]
        ));
    }
    if !full_calc_on_load {
        return Some(src.to_owned());
    }
    let at = kids
        .iter()
        .find(|k| AFTER_CALC_PR.contains(&local_of(k.qname)))
        .map_or(root_close, |k| k.start);
    let prefix = root.strip_suffix("workbook").unwrap_or("");
    Some(format!(
        "{}<{prefix}calcPr fullCalcOnLoad=\"1\"/>{}",
        &src[..at],
        &src[at..]
    ))
}

/// Sets `activeTab` on the first `workbookView` of the original `workbook.xml` text and keeps every other byte (#509),
/// so a save made after the user switched sheets opens on the sheet that was showing. Tab 0 is the attribute's default,
/// so an absent attribute stays absent for it. `None`: the source has no `workbookView` to carry a non-zero tab, or is
/// not a well-formed workbook root, and the model rebuild writes it.
pub fn patch_active_tab(src: &str, active_tab: u32) -> Option<String> {
    let (root, kids, root_close) = scan_children(src)?;
    if local_of(root) != "workbook" {
        return None;
    }
    let views = kids.iter().position(|k| local_of(k.qname) == "bookViews");
    let view = views.and_then(|at| {
        let region_end = kids.get(at + 1).map_or(root_close, |next| next.start);
        let xml = src.as_bytes();
        let mut i = kids[at].tag_end;
        while let Some(lt) = find_from(xml, i, b"<") {
            if lt >= region_end {
                break;
            }
            if xml[lt..].starts_with(b"<!--") {
                i = find_from(xml, lt + 4, b"-->")? + 3;
                continue;
            }
            let end = tag_end(xml, lt)?;
            if xml.get(lt + 1) != Some(&b'/') && local_of(tag_qname(src, lt)) == "workbookView" {
                return Some((lt, end));
            }
            i = end;
        }
        None
    });
    let Some((start, end)) = view else {
        return (active_tab == 0).then(|| src.to_owned());
    };
    let tag = &src[start..end];
    let patched = match attr_span(tag, "activeTab") {
        Some((_, _, vs, ve)) => format!("{}{active_tab}{}", &tag[..vs], &tag[ve..]),
        None if active_tab == 0 => tag.to_owned(),
        None => {
            let close = if tag.ends_with("/>") { 2 } else { 1 };
            let body = tag[..tag.len() - close].trim_end();
            format!("{body} activeTab=\"{active_tab}\"{}", &tag[body.len()..])
        }
    };
    Some(format!("{}{patched}{}", &src[..start], &src[end..]))
}

/// Elements CT_Workbook allows after `pivotCaches` (ECMA-376 §18.2.27).
const AFTER_PIVOT_CACHES: &[&str] = &[
    "smartTagPr",
    "smartTagTypes",
    "webPublishing",
    "fileRecoveryPr",
    "webPublishObjects",
    "extLst",
];

/// Adds entries (`cacheId`, relationship id) to `<pivotCaches>` and takes out the ones with the relationship ids
/// `drop`; every other byte is kept. The element is made when absent and goes when nothing is left in it. `None` means
/// the source is not a well-formed workbook root.
pub fn patch_pivot_caches(src: &str, add: &[(u32, String)], drop: &[String]) -> Option<String> {
    let (root, kids, root_close) = scan_children(src)?;
    if local_of(root) != "workbook" {
        return None;
    }
    let prefix = root.strip_suffix("workbook").unwrap_or("");
    let entries: String = add
        .iter()
        .map(|(id, rid)| {
            format!(
                "<{prefix}pivotCache cacheId=\"{id}\" xmlns:r=\"{}\" r:id=\"{}\"/>",
                ns::R,
                escape_attr(rid)
            )
        })
        .collect();
    let Some(at) = kids.iter().position(|k| local_of(k.qname) == "pivotCaches") else {
        if entries.is_empty() {
            return Some(src.to_owned());
        }
        let at = kids
            .iter()
            .find(|k| AFTER_PIVOT_CACHES.contains(&local_of(k.qname)))
            .map_or(root_close, |k| k.start);
        return Some(format!(
            "{}<{prefix}pivotCaches>{entries}</{prefix}pivotCaches>{}",
            &src[..at],
            &src[at..]
        ));
    };
    let start = kids[at].start;
    let mut end = kids[at].tag_end;
    let mut kept = String::new();
    if !src[start..end].ends_with("/>") {
        let region = kids.get(at + 1).map_or(root_close, |next| next.start);
        end = start + src[start..region].rfind("</")?;
        end += src[end..].find('>')? + 1;
        for (_, xml) in direct_child_xml(&src[start..end]) {
            let rid = xml.split_once(":id=").and_then(|(_, v)| {
                let quote = v.chars().next()?;
                v[1..].split(quote).next()
            });
            if !rid.is_some_and(|r| drop.iter().any(|d| d == r)) {
                kept.push_str(&xml);
            }
        }
    }
    let body = format!("{kept}{entries}");
    let list = if body.is_empty() {
        String::new()
    } else {
        format!("<{prefix}pivotCaches>{body}</{prefix}pivotCaches>")
    };
    Some(format!("{}{list}{}", &src[..start], &src[end..]))
}

/// A child of the root as `(start, end, qualified name)`, when there is one, and where the root ends.
type ChildSpan = (Option<(usize, usize, String)>, usize);

/// The direct child `local` of the workbook.
fn child_span(src: &str, local: &str) -> Option<ChildSpan> {
    let (root, kids, root_close) = scan_children(src)?;
    if local_of(root) != "workbook" {
        return None;
    }
    let Some(at) = kids.iter().position(|k| local_of(k.qname) == local) else {
        return Some((None, root_close));
    };
    let start = kids[at].start;
    let mut end = kids[at].tag_end;
    if !src[start..end].ends_with("/>") {
        let region = kids.get(at + 1).map_or(root_close, |next| next.start);
        end = start + src[start..region].rfind("</")?;
        end += src[end..].find('>')? + 1;
    }
    Some((Some((start, end, kids[at].qname.to_owned())), root_close))
}

/// The opening tag of an element's text, without the `/` of an empty one.
fn open_tag(xml: &str) -> Option<String> {
    let end = tag_end(xml.as_bytes(), 0)?;
    let tag = &xml[..end];
    Some(match tag.strip_suffix("/>") {
        Some(t) => format!("{t}>"),
        None => tag.to_owned(),
    })
}

/// In the workbook's extension `uri`: takes out the entries with the relationship ids `drop` and adds `entries` to its
/// list, the element `list` (its name and the namespace it needs). The extension is made when absent and goes when nothing
/// is left in it; every other byte is kept. `None` means the source is not a well-formed workbook root.
pub fn patch_ext_list(
    src: &str,
    uri: &str,
    (list, list_ns): (&str, &str),
    entries: &str,
    drop: &[&str],
) -> Option<String> {
    let (found, root_close) = child_span(src, "extLst")?;
    let is_ours = |xml: &str| {
        let open = &xml[..tag_end(xml.as_bytes(), 0).unwrap_or(0)];
        open.to_lowercase().contains(&uri.to_lowercase())
    };
    let whole = |body: &str| format!("<{list} {list_ns}>{body}</{list}>");
    let Some((start, end, name)) = found else {
        if entries.is_empty() {
            return Some(src.to_owned());
        }
        let root = scan_children(src)?.0;
        let prefix = root.strip_suffix("workbook").unwrap_or("");
        return Some(format!(
            "{}<{prefix}extLst><{prefix}ext uri=\"{uri}\">{}</{prefix}ext></{prefix}extLst>{}",
            &src[..root_close],
            whole(entries),
            &src[root_close..]
        ));
    };
    let chunk = &src[start..end];
    let prefix = name.strip_suffix("extLst").unwrap_or("");
    let mut body = String::new();
    let mut seen = false;
    for (_, xml) in direct_child_xml(chunk) {
        if !is_ours(&xml) {
            body.push_str(&xml);
            continue;
        }
        seen = true;
        let mut kept = String::new();
        for (_, inner) in direct_child_xml(&xml) {
            for (_, one) in direct_child_xml(&inner) {
                let named = |d: &str| one.contains(&format!("id=\"{d}\""));
                if !drop.iter().any(|d| named(d)) {
                    kept.push_str(&one);
                }
            }
        }
        kept.push_str(entries);
        if !kept.is_empty() {
            let open = open_tag(&xml)?;
            body.push_str(&format!("{open}{}</{prefix}ext>", whole(&kept)));
        }
    }
    if !seen && !entries.is_empty() {
        body.push_str(&format!(
            "<{prefix}ext uri=\"{uri}\">{}</{prefix}ext>",
            whole(entries)
        ));
    }
    let out = if body.is_empty() {
        String::new()
    } else {
        format!("{}{body}</{name}>", open_tag(chunk)?)
    };
    Some(format!("{}{out}{}", &src[..start], &src[end..]))
}

/// Elements CT_Workbook allows after `definedNames`.
const AFTER_DEFINED_NAMES: &[&str] = &[
    "calcPr",
    "oleSize",
    "customWorkbookViews",
    "pivotCaches",
    "smartTagPr",
    "smartTagTypes",
    "webPublishing",
    "fileRecoveryPr",
    "webPublishObjects",
    "extLst",
];

/// Adds defined names (name, formula) and takes out the ones named `drop`; every other byte is kept. `None` means the
/// source is not a well-formed workbook root.
pub fn patch_defined_names(src: &str, add: &[(&str, &str)], drop: &[&str]) -> Option<String> {
    let (found, _) = child_span(src, "definedNames")?;
    let (root, kids, root_close) = scan_children(src)?;
    let prefix = root.strip_suffix("workbook").unwrap_or("");
    let mut body = String::new();
    let (start, end) = match &found {
        Some((start, end, _)) => {
            for (_, xml) in direct_child_xml(&src[*start..*end]) {
                let is = |n: &str| xml.contains(&format!(" name=\"{}\"", escape_attr(n)));
                if !drop.iter().chain(add.iter().map(|(n, _)| n)).any(|n| is(n)) {
                    body.push_str(&xml);
                }
            }
            (*start, *end)
        }
        None => {
            let at = kids
                .iter()
                .find(|k| AFTER_DEFINED_NAMES.contains(&local_of(k.qname)))
                .map_or(root_close, |k| k.start);
            (at, at)
        }
    };
    for (name, formula) in add {
        body.push_str(&format!(
            "<{prefix}definedName name=\"{}\">{}</{prefix}definedName>",
            escape_attr(name),
            escape_text(formula)
        ));
    }
    let list = if body.is_empty() {
        String::new()
    } else {
        format!("<{prefix}definedNames>{body}</{prefix}definedNames>")
    };
    Some(format!("{}{list}{}", &src[..start], &src[end..]))
}

#[cfg(test)]
mod tests {
    use super::{
        patch_active_tab, patch_calc_pr, patch_defined_names, patch_ext_list, patch_pivot_caches,
    };

    // Catches: a first PivotTable listed after extLst (Excel calls the file damaged), one entry's removal taking its
    // neighbour, or an empty list left behind.
    #[test]
    fn pivot_caches_are_listed_in_schema_order_and_go_with_the_last_one() {
        let add = [(7, "rId9".to_owned())];
        let entry = format!(
            "<pivotCache cacheId=\"7\" xmlns:r=\"{}\" r:id=\"rId9\"/>",
            nitro_xml_opc::xml::ns::R
        );
        let bare = "<workbook><sheets/><calcPr/><extLst/></workbook>";
        let one = patch_pivot_caches(bare, &add, &[]).expect("made");
        assert_eq!(
            one,
            format!("<workbook><sheets/><calcPr/><pivotCaches>{entry}</pivotCaches><extLst/></workbook>")
        );
        assert_eq!(
            patch_pivot_caches(&one, &[], &["rId9".to_owned()]).expect("gone"),
            bare
        );
        let two = "<workbook xmlns:r=\"r\"><sheets/><pivotCaches><pivotCache cacheId=\"1\" r:id=\"rId1\"/><pivotCache cacheId=\"2\" r:id=\"rId2\"/></pivotCaches></workbook>";
        assert_eq!(
            patch_pivot_caches(two, &add, &["rId1".to_owned()]).expect("both"),
            format!("<workbook xmlns:r=\"r\"><sheets/><pivotCaches><pivotCache cacheId=\"2\" r:id=\"rId2\"/>{entry}</pivotCaches></workbook>")
        );
    }

    // Catches: a slicer cache listed in another feature's extension, one that goes taking its neighbour or the other
    // extensions with it, and an empty extension left behind (Excel calls the file damaged).
    #[test]
    fn an_extension_list_gains_and_loses_entries_and_keeps_the_rest() {
        let list = ("x15:slicerCaches", "xmlns:x15=\"N\"");
        let patch = |src: &str, add: &str, drop: &[&str]| {
            patch_ext_list(src, "{AB}", list, add, drop).expect("a workbook")
        };
        let bare = "<workbook><sheets/></workbook>";
        let one = patch(bare, "<c r:id=\"rId5\"/>", &[]);
        assert_eq!(
            one,
            "<workbook><sheets/><extLst><ext uri=\"{AB}\"><x15:slicerCaches xmlns:x15=\"N\"><c r:id=\"rId5\"/></x15:slicerCaches></ext></extLst></workbook>"
        );
        assert_eq!(patch(&one, "", &["rId5"]), bare);
        assert_eq!(patch(bare, "", &[]), bare);

        let other = "<extLst><ext uri=\"{CD}\"><k:v xmlns:k=\"K\"/></ext></extLst>";
        let two = patch(
            &format!("<workbook><sheets/>{other}</workbook>"),
            "<c r:id=\"rId5\"/><c r:id=\"rId50\"/>",
            &[],
        );
        let left = patch(&two, "", &["rId5"]);
        assert!(left.contains("<ext uri=\"{CD}\"><k:v xmlns:k=\"K\"/></ext>"));
        assert!(
            left.contains("rId50") && !left.contains("\"rId5\""),
            "{left}"
        );
        assert_eq!(
            patch(&left, "", &["rId50"]),
            format!("<workbook><sheets/>{other}</workbook>")
        );
    }

    // Catches: a slicer's name put after calcPr (out of the schema's order), written twice by a second save, or its
    // removal taking a name that only starts the same.
    #[test]
    fn defined_names_are_added_in_order_and_removed_by_their_whole_name() {
        let add = [("Slicer_A", "#N/A")];
        let one = patch_defined_names("<workbook><sheets/><calcPr/></workbook>", &add, &[]);
        let one = one.expect("a workbook");
        assert_eq!(
            one,
            "<workbook><sheets/><definedNames><definedName name=\"Slicer_A\">#N/A</definedName></definedNames><calcPr/></workbook>"
        );
        assert_eq!(patch_defined_names(&one, &add, &[]).as_ref(), Some(&one));
        let two = patch_defined_names(&one, &[("Slicer_A1", "#N/A")], &["Slicer_A"]);
        assert_eq!(two, Some(one.replace("Slicer_A", "Slicer_A1")));
        assert_eq!(
            patch_defined_names(&one, &[], &["Slicer_A"]).as_deref(),
            Some("<workbook><sheets/><calcPr/></workbook>")
        );
    }

    // Catches: a save after switching sheets keeping the opened file's activeTab (the file reopens on the wrong sheet), or the
    // rest of workbook.xml being rewritten to change it.
    #[test]
    fn active_tab_is_set_in_place_and_zero_stays_absent() {
        let src = "<workbook><bookViews><workbookView xWindow=\"1\" activeTab=\"2\"/></bookViews><sheets/></workbook>";
        assert_eq!(
            patch_active_tab(src, 0).expect("zero"),
            "<workbook><bookViews><workbookView xWindow=\"1\" activeTab=\"0\"/></bookViews><sheets/></workbook>"
        );
        let bare =
            "<workbook><bookViews><workbookView xWindow=\"1\"/></bookViews><sheets/></workbook>";
        assert_eq!(patch_active_tab(bare, 0).expect("kept"), bare);
        assert_eq!(
            patch_active_tab(bare, 1).expect("added"),
            "<workbook><bookViews><workbookView xWindow=\"1\" activeTab=\"1\"/></bookViews><sheets/></workbook>"
        );
        let none = "<workbook><sheets/></workbook>";
        assert_eq!(patch_active_tab(none, 0).expect("kept"), none);
        assert_eq!(patch_active_tab(none, 1), None);
    }

    // Catches: a missing calcPr appended after extLst (schema order) or without the root's prefix.
    #[test]
    fn absent_calc_pr_goes_before_ext_lst_with_root_prefix() {
        let src = "<?xml version=\"1.0\"?>\n<x:workbook xmlns:x=\"m\"><x:sheets><x:sheet/></x:sheets><!-- <x:extLst/> --><x:extLst><x:ext/></x:extLst></x:workbook>";
        let out = patch_calc_pr(src, true).expect("patch");
        assert_eq!(
            out,
            "<?xml version=\"1.0\"?>\n<x:workbook xmlns:x=\"m\"><x:sheets><x:sheet/></x:sheets><!-- <x:extLst/> --><x:calcPr fullCalcOnLoad=\"1\"/><x:extLst><x:ext/></x:extLst></x:workbook>"
        );
    }

    // Catches: an existing fullCalcOnLoad="0" left as is, or other calcPr bytes rewritten.
    #[test]
    fn existing_calc_pr_sets_or_clears_only_full_calc() {
        let src =
            "<workbook><sheets/><calcPr calcId='1' fullCalcOnLoad=\"0\" /><extLst/></workbook>";
        assert_eq!(
            patch_calc_pr(src, true).expect("set"),
            "<workbook><sheets/><calcPr calcId='1' fullCalcOnLoad=\"1\" /><extLst/></workbook>"
        );
        assert_eq!(
            patch_calc_pr(src, false).expect("clear"),
            "<workbook><sheets/><calcPr calcId='1' /><extLst/></workbook>"
        );
        let plain = "<workbook><calcPr calcId=\"9\"/></workbook>";
        assert_eq!(
            patch_calc_pr(plain, true).expect("add"),
            "<workbook><calcPr calcId=\"9\" fullCalcOnLoad=\"1\"/></workbook>"
        );
        assert_eq!(patch_calc_pr("<notworkbook/>", true), None);
    }
}
