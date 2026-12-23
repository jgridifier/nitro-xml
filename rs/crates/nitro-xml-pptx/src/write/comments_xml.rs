// SPDX-License-Identifier: MIT
//! Comments (#1432): write the comment threads of each slide whose comments changed, over the package a save
//! produced. The slide's comment parts (modern or legacy) are replaced by one modern part
//! (`ppt/comments/modernComment_<sldId>_<hex>.xml`, as PowerPoint names them), its relationship and the slide's
//! `p188:commentRel` extension; the authors go into `ppt/authors.xml`. Running over the saved package (not inside the
//! slide rewrite) keeps it the same for in-place saves and for saves that rebuild the slide list: slides are matched
//! by their place in `p:sldIdLst`.

use std::collections::{BTreeMap, HashMap, HashSet};

use indexmap::IndexMap;

use nitro_xml_opc::opc::{rel_types, Package, RelMode, Relationship};
use nitro_xml_opc::write::PackageWriter;
use nitro_xml_opc::xml::{parse_xml_str, Node};

use super::pictures::rels_xml;
use crate::edit::comments::{guid_from, SlideComment};
use crate::edit::host::PptxHost;
use crate::presentation::{AUTHORS_REL, MODERN_COMMENTS_REL};

const P188: &str = "http://schemas.microsoft.com/office/powerpoint/2018/8/main";
const PC: &str = "http://schemas.microsoft.com/office/powerpoint/2013/main/command";
const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const COMMENTS_CT: &str = "application/vnd.ms-powerpoint.comments+xml";
const AUTHORS_CT: &str = "application/vnd.ms-powerpoint.authors+xml";
/// The slide extension that points at its modern comment part.
const COMMENT_REL_EXT: &str = "{6950BFC3-D8DA-4A85-94F7-54DA5524770B}";
const XML_DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(super) fn resolve(owner: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_owned();
    }
    let mut parts: Vec<&str> = owner.split('/').collect();
    parts.pop();
    for seg in target.split('/') {
        match seg {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn rels_name(part: &str) -> String {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    format!("{dir}/_rels/{file}.rels")
}

/// `(slide part, sldId)` in deck order, from the saved presentation.
fn slide_order(pkg: &mut Package<'_>) -> Result<Vec<(String, u32)>, String> {
    let xml = pkg
        .text("ppt/presentation.xml")
        .map_err(|e| e.to_string())?
        .ok_or("missing ppt/presentation.xml")?
        .to_owned();
    let rels = pkg
        .rels("ppt/presentation.xml")
        .map_err(|e| e.to_string())?
        .clone();
    let doc = parse_xml_str(&xml).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for lst in doc.root.children.iter().filter_map(|n| match n {
        Node::Element(e) if e.local == "sldIdLst" => Some(e),
        _ => None,
    }) {
        for sld in lst.children.iter().filter_map(|n| match n {
            Node::Element(e) if e.local == "sldId" => Some(e),
            _ => None,
        }) {
            let id = sld
                .attrs
                .iter()
                .find(|a| a.local == "id" && a.ns.is_none())
                .and_then(|a| a.value.parse::<u32>().ok())
                .unwrap_or(0);
            let rid = sld
                .attrs
                .iter()
                .find(|a| a.local == "id" && a.ns.as_deref() == Some(NS_R))
                .map(|a| a.value.clone())
                .unwrap_or_default();
            let rel = rels
                .get(&rid)
                .ok_or_else(|| format!("slide relationship {rid} missing"))?;
            out.push((resolve("ppt/presentation.xml", &rel.target), id));
        }
    }
    Ok(out)
}

/// The deck's modern authors: their XML elements as written, and each one's id by name.
struct Authors {
    part: Option<String>,
    elements: Vec<String>,
    by_name: HashMap<String, String>,
    ids: HashSet<String>,
    changed: bool,
}

impl Authors {
    fn read(pkg: &mut Package<'_>) -> Result<Self, String> {
        let rel = pkg
            .rels("ppt/presentation.xml")
            .map_err(|e| e.to_string())?
            .values()
            .find(|r| r.type_ == AUTHORS_REL)
            .cloned();
        let mut out = Authors {
            part: None,
            elements: Vec::new(),
            by_name: HashMap::new(),
            ids: HashSet::new(),
            changed: false,
        };
        let Some(rel) = rel else {
            return Ok(out);
        };
        let part = resolve("ppt/presentation.xml", &rel.target);
        let xml = pkg
            .text(&part)
            .map_err(|e| e.to_string())?
            .unwrap_or_default()
            .to_owned();
        out.part = Some(part);
        if let Ok(doc) = parse_xml_str(&xml) {
            for a in doc.root.children.iter().filter_map(|n| match n {
                Node::Element(e) if e.local == "author" => Some(e),
                _ => None,
            }) {
                let get = |k: &str| {
                    a.attrs
                        .iter()
                        .find(|x| x.local == k && x.ns.is_none())
                        .map(|x| x.value.clone())
                        .unwrap_or_default()
                };
                let id = get("id");
                out.by_name.entry(get("name")).or_insert_with(|| id.clone());
                out.elements.push(format!(
                    "<p188:author id=\"{}\" name=\"{}\" initials=\"{}\" userId=\"{}\" providerId=\"{}\"/>",
                    esc(&id),
                    esc(&get("name")),
                    esc(&get("initials")),
                    esc(&get("userId")),
                    esc(&get("providerId"))
                ));
                out.ids.insert(id);
            }
        }
        Ok(out)
    }

    /// The id to write for an author: the one the comment came with when the deck still lists it, else the deck's
    /// author of that name, else a new author.
    fn id_for(&mut self, given: Option<&str>, name: &str, initials: &str) -> String {
        if let Some(id) = given.filter(|id| self.ids.contains(*id)) {
            return id.to_owned();
        }
        if let Some(id) = self.by_name.get(name) {
            return id.clone();
        }
        let ids = self.ids.clone();
        let id = guid_from(&format!("author|{name}"), |id| ids.contains(id));
        self.elements.push(format!(
            "<p188:author id=\"{}\" name=\"{}\" initials=\"{}\" userId=\"{}\" providerId=\"None\"/>",
            esc(&id),
            esc(name),
            esc(initials),
            esc(name)
        ));
        self.by_name.insert(name.to_owned(), id.clone());
        self.ids.insert(id.clone());
        self.changed = true;
        id
    }

    fn xml(&self) -> String {
        format!(
            "{XML_DECL}<p188:authorLst xmlns:a=\"{NS_A}\" xmlns:r=\"{NS_R}\" xmlns:p188=\"{P188}\">{}</p188:authorLst>",
            self.elements.concat()
        )
    }
}

/// A text body: one paragraph per line.
fn tx_body(text: &str) -> String {
    let mut out = String::from("<p188:txBody><a:bodyPr/><a:lstStyle/>");
    for line in text.split('\n') {
        if line.is_empty() {
            out.push_str("<a:p><a:endParaRPr lang=\"en-US\"/></a:p>");
        } else {
            out.push_str(&format!(
                "<a:p><a:r><a:rPr lang=\"en-US\"/><a:t>{}</a:t></a:r></a:p>",
                esc(line)
            ));
        }
    }
    out.push_str("</p188:txBody>");
    out
}

/// `xmlns:…` declarations by prefix: ours first, then any a kept anchor may need.
fn ns_decls(comments: &[SlideComment]) -> String {
    let mut by_prefix: BTreeMap<String, String> = BTreeMap::new();
    for (p, uri) in [("a", NS_A), ("r", NS_R), ("p188", P188)] {
        by_prefix.insert(p.to_owned(), format!("xmlns:{p}=\"{uri}\""));
    }
    for c in comments {
        for decl in c.ns_decls.as_deref().unwrap_or("").split_whitespace() {
            let Some(prefix) = decl
                .strip_prefix("xmlns:")
                .and_then(|d| d.split_once('='))
                .map(|(p, _)| p.to_owned())
            else {
                continue;
            };
            by_prefix.entry(prefix).or_insert_with(|| decl.to_owned());
        }
    }
    by_prefix.into_values().collect::<Vec<_>>().join(" ")
}

fn comment_part_xml(
    comments: &[SlideComment],
    sld_id: u32,
    creation_id: &str,
    authors: &mut Authors,
) -> String {
    let mut out = format!("{XML_DECL}<p188:cmLst {}>", ns_decls(comments));
    for c in comments {
        let author = authors.id_for(c.author_id.as_deref(), &c.author, &c.initials);
        out.push_str(&format!(
            "<p188:cm id=\"{}\" authorId=\"{}\" created=\"{}\"{}>",
            esc(&c.id),
            esc(&author),
            esc(&c.created),
            if c.resolved {
                " status=\"resolved\""
            } else {
                ""
            }
        ));
        match c.anchor_xml.as_deref() {
            Some(anchor) => out.push_str(anchor),
            None => {
                out.push_str(&format!(
                    "<pc:sldMkLst xmlns:pc=\"{PC}\"><pc:docMk/><pc:sldMk cId=\"{creation_id}\" sldId=\"{sld_id}\"/></pc:sldMkLst>"
                ));
                if let Some((x, y)) = c.pos {
                    out.push_str(&format!("<p188:pos x=\"{x}\" y=\"{y}\"/>"));
                }
            }
        }
        if !c.replies.is_empty() {
            out.push_str("<p188:replyLst>");
            for r in &c.replies {
                let author = authors.id_for(r.author_id.as_deref(), &r.author, &r.initials);
                out.push_str(&format!(
                    "<p188:reply id=\"{}\" authorId=\"{}\" created=\"{}\">{}</p188:reply>",
                    esc(&r.id),
                    esc(&author),
                    esc(&r.created),
                    tx_body(&r.text)
                ));
            }
            out.push_str("</p188:replyLst>");
        }
        out.push_str(&tx_body(&c.text));
        if let Some(tail) = c.tail_xml.as_deref() {
            out.push_str(tail);
        }
        out.push_str("</p188:cm>");
    }
    out.push_str("</p188:cmLst>");
    out
}

/// The root prefix of a slide part (`p:`).
fn root_prefix(xml: &str) -> String {
    xml.find("sld ")
        .or_else(|| xml.find("sld>"))
        .and_then(|i| {
            let lt = xml[..i].rfind('<')?;
            Some(xml[lt + 1..i].to_owned())
        })
        .unwrap_or_else(|| "p:".to_owned())
}

/// The slide's `p14:creationId`, which PowerPoint's slide marker names; `0` when it has none.
fn creation_id(xml: &str) -> String {
    xml.find("creationId")
        .and_then(|i| {
            let tag = &xml[i..i + xml[i..].find('>')?];
            let at = tag.find("val=\"")? + 5;
            Some(tag[at..at + tag[at..].find('"')?].to_owned())
        })
        .filter(|v| v.chars().all(|c| c.is_ascii_digit()))
        .unwrap_or_else(|| "0".to_owned())
}

/// Point the slide's `p188:commentRel` extension at `rid`, or remove it (`None`).
fn set_comment_rel(xml: &str, rid: Option<&str>) -> String {
    let p = root_prefix(xml);
    let mut out = xml.to_owned();
    // Drop the old extension.
    if let Some(at) = out.find(COMMENT_REL_EXT) {
        let open = format!("<{p}ext ");
        let close = format!("</{p}ext>");
        if let (Some(start), Some(end)) = (
            out[..at].rfind(&open),
            out[at..].find(&close).map(|j| at + j + close.len()),
        ) {
            out.replace_range(start..end, "");
        }
    }
    let sld_close = format!("</{p}sld>");
    let lst_close = format!("</{p}extLst>");
    let empty = format!("<{p}extLst></{p}extLst>");
    let Some(end) = out.rfind(&sld_close) else {
        return out;
    };
    // The slide's own extension list is its last child.
    let own_lst = out[..end].trim_end().ends_with(&lst_close);
    if let Some(rid) = rid {
        let ext = format!(
            "<{p}ext uri=\"{COMMENT_REL_EXT}\"><p188:commentRel xmlns:p188=\"{P188}\" r:id=\"{}\"/></{p}ext>",
            esc(rid)
        );
        if own_lst {
            let at = out[..end].rfind(&lst_close).unwrap_or(end);
            out.insert_str(at, &ext);
        } else {
            out.insert_str(end, &format!("<{p}extLst>{ext}</{p}extLst>"));
        }
    } else if own_lst {
        let trimmed = out[..end].trim_end();
        if trimmed.ends_with(&empty) {
            let start = trimmed.len() - empty.len();
            out.replace_range(start..trimmed.len(), "");
        }
    }
    out
}

/// A `ppt/comments/modernComment_<sldId>_<hex>.xml` name the package does not use.
fn comment_part_name(sld_id: u32, seed: &str, taken: &HashSet<String>) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in seed.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    loop {
        let name = format!("ppt/comments/modernComment_{sld_id}_{h:08X}.xml");
        if !taken.contains(&name) {
            return name;
        }
        h = h.wrapping_add(1);
    }
}

/// A relationship id the part's relationships do not use.
pub(super) fn fresh_rid(rels: &IndexMap<String, Relationship>) -> String {
    let mut n = rels.len() + 1;
    while rels.contains_key(&format!("rId{n}")) {
        n += 1;
    }
    format!("rId{n}")
}

/// Write the comments of every slide whose comments changed over the saved package `bytes`.
pub(super) fn apply_comments(bytes: Vec<u8>, host: &PptxHost) -> Result<Vec<u8>, String> {
    if !host.slides.iter().any(|s| s.comments_dirty) {
        return Ok(bytes);
    }
    let mut pkg = Package::open(&bytes).map_err(|e| e.to_string())?;
    let order = slide_order(&mut pkg)?;
    if order.len() != host.slides.len() {
        return Err(format!(
            "comments: the saved deck has {} slides, the editor {}",
            order.len(),
            host.slides.len()
        ));
    }
    let mut taken: HashSet<String> = pkg.part_names().map(str::to_owned).collect();
    // Which slides point at each comment part, to know when a replaced part is no longer used.
    let mut users: HashMap<String, HashSet<String>> = HashMap::new();
    for (path, _) in &order {
        let rels = pkg.rels(path).map_err(|e| e.to_string())?.clone();
        for r in rels.values() {
            if r.type_ == MODERN_COMMENTS_REL || r.type_ == rel_types::COMMENTS {
                users
                    .entry(resolve(path, &r.target))
                    .or_default()
                    .insert(path.clone());
            }
        }
    }
    let mut authors = Authors::read(&mut pkg)?;
    let mut writer = PackageWriter::open(&bytes).map_err(|e| e.to_string())?;
    for (slide, (path, sld_id)) in host.slides.iter().zip(&order) {
        if !slide.comments_dirty {
            continue;
        }
        let mut rels = pkg.rels(path).map_err(|e| e.to_string())?.clone();
        let old: Vec<String> = rels
            .values()
            .filter(|r| r.type_ == MODERN_COMMENTS_REL || r.type_ == rel_types::COMMENTS)
            .map(|r| resolve(path, &r.target))
            .collect();
        rels.retain(|_, r| r.type_ != MODERN_COMMENTS_REL && r.type_ != rel_types::COMMENTS);
        for part in old {
            if let Some(set) = users.get_mut(&part) {
                set.remove(path);
                if set.is_empty() {
                    writer.remove(&part);
                    writer
                        .content_types_mut()
                        .overrides
                        .remove(&format!("/{part}"));
                    taken.remove(&part);
                }
            }
        }
        let slide_xml = pkg
            .text(path)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("missing part {path}"))?
            .to_owned();
        let rid = if slide.comments.is_empty() {
            None
        } else {
            let name = comment_part_name(*sld_id, path, &taken);
            taken.insert(name.clone());
            let xml = comment_part_xml(
                &slide.comments,
                *sld_id,
                &creation_id(&slide_xml),
                &mut authors,
            );
            writer.add_text(name.clone(), xml, Some(COMMENTS_CT));
            let rid = fresh_rid(&rels);
            let file = name.rsplit_once('/').map_or(name.as_str(), |(_, f)| f);
            rels.insert(
                rid.clone(),
                Relationship {
                    id: rid.clone(),
                    type_: MODERN_COMMENTS_REL.to_owned(),
                    target: format!("../comments/{file}"),
                    mode: RelMode::Internal,
                },
            );
            Some(rid)
        };
        writer.replace(
            path,
            set_comment_rel(&slide_xml, rid.as_deref()).into_bytes(),
        );
        writer.add_text(rels_name(path), rels_xml(&rels), None);
    }
    if authors.changed {
        let part = match authors.part.clone() {
            Some(p) => p,
            None => {
                let mut pres_rels = pkg
                    .rels("ppt/presentation.xml")
                    .map_err(|e| e.to_string())?
                    .clone();
                let rid = fresh_rid(&pres_rels);
                pres_rels.insert(
                    rid.clone(),
                    Relationship {
                        id: rid,
                        type_: AUTHORS_REL.to_owned(),
                        target: "authors.xml".to_owned(),
                        mode: RelMode::Internal,
                    },
                );
                writer.add_text(
                    "ppt/_rels/presentation.xml.rels",
                    rels_xml(&pres_rels),
                    None,
                );
                "ppt/authors.xml".to_owned()
            }
        };
        writer.add_text(part, authors.xml(), Some(AUTHORS_CT));
    }
    writer.finish().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_comment_rel_extension_misplaced() {
        // Catches: the comment extension added inside `p:cSld`'s extension list (PowerPoint ignores it there) instead
        // of the slide's own, or an empty extension list left behind after the last comment goes.
        let xml = r#"<p:sld xmlns:p="p" xmlns:r="r"><p:cSld><p:spTree/><p:extLst><p:ext uri="{BB}"/></p:extLst></p:cSld><p:clrMapOvr/></p:sld>"#;
        let with = set_comment_rel(xml, Some("rId5"));
        assert!(with.ends_with(r#"<p:clrMapOvr/><p:extLst><p:ext uri="{6950BFC3-D8DA-4A85-94F7-54DA5524770B}"><p188:commentRel xmlns:p188="http://schemas.microsoft.com/office/powerpoint/2018/8/main" r:id="rId5"/></p:ext></p:extLst></p:sld>"#), "{with}");
        assert_eq!(set_comment_rel(&with, None), xml);
        let again = set_comment_rel(&with, Some("rId6"));
        assert_eq!(again.matches(COMMENT_REL_EXT).count(), 1, "{again}");
        assert!(again.contains("r:id=\"rId6\""));
    }
}
