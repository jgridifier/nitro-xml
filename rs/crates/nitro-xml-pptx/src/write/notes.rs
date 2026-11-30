// SPDX-License-Identifier: MIT
//! Speaker notes overlays. Byte ranges preserve unrelated notes-page content and namespaces.

use std::ops::Range;

use indexmap::IndexMap;
use nitro_xml_opc::opc::{relationships_part_for, Package, RelMode, Relationship};
use nitro_xml_opc::write::PackageWriter;
use nitro_xml_opc::xml::{ns, parse_xml_str, Element, Node};
use quick_xml::{events::Event, name::ResolveResult, reader::NsReader};

use super::pictures::rels_xml;
use crate::edit::host::PptxHost;

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
const NOTES_CT: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml";
const MASTER_CT: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml";
const TREE: &str =
    "<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>";
const MAP: &str = "<p:clrMap accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" bg1=\"lt1\" bg2=\"lt2\" folHlink=\"folHlink\" hlink=\"hlink\" tx1=\"dk1\" tx2=\"dk2\"/>";

fn wrap(local: &str, body: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><p:{local} xmlns:p=\"{}\" xmlns:a=\"{}\" xmlns:r=\"{}\">{body}</p:{local}>", ns::P, ns::A, ns::R)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn body(text: &str) -> String {
    let paragraphs: String = text
        .split('\n')
        .map(|line| format!("<a:p><a:r><a:t>{}</a:t></a:r></a:p>", escape(line)))
        .collect();
    // Local declarations also work when the original notes use different namespace prefixes.
    format!(
        "<p:txBody xmlns:p=\"{}\" xmlns:a=\"{}\"><a:bodyPr/><a:lstStyle/>{paragraphs}</p:txBody>",
        ns::P,
        ns::A
    )
}

fn shape(text: &str, id: i64) -> String {
    format!("<p:sp xmlns:p=\"{}\"><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Notes\"/><p:cNvSpPr/><p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/>{}</p:sp>", ns::P, body(text))
}

/// Namespace-aware element spans, retaining all original bytes outside replacements.
fn spans(xml: &str, uri: &str, local: &[u8]) -> Result<Vec<Range<usize>>, String> {
    let mut reader = NsReader::from_str(xml);
    let mut stack = Vec::new();
    let mut found = Vec::new();
    loop {
        let start = reader.buffer_position() as usize;
        let (resolved, event) = reader.read_resolved_event().map_err(|e| e.to_string())?;
        let matching_ns =
            matches!(resolved, ResolveResult::Bound(n) if n.as_ref() == uri.as_bytes());
        match event {
            Event::Start(e) => stack.push((start, matching_ns && e.local_name().as_ref() == local)),
            Event::Empty(e) if matching_ns && e.local_name().as_ref() == local => {
                found.push(start..reader.buffer_position() as usize)
            }
            Event::End(_) => {
                let (begin, matching) = stack.pop().ok_or("unbalanced XML")?;
                if matching {
                    found.push(begin..reader.buffer_position() as usize);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    found.sort_by_key(|s| s.start);
    Ok(found)
}

fn child<'a>(el: &'a Element, name: &str) -> Option<&'a Element> {
    el.children.iter().find_map(|n| match n {
        Node::Element(e) if e.ns.as_deref() == Some(ns::P) && e.local == name => Some(e),
        _ => None,
    })
}

fn rewrite(xml: &str, text: &str) -> Result<String, String> {
    let doc = parse_xml_str(xml).map_err(|e| e.to_string())?;
    let tree = child(&doc.root, "cSld")
        .and_then(|s| child(s, "spTree"))
        .ok_or("notes spTree missing")?;
    let shapes: Vec<_> = tree
        .children
        .iter()
        .filter_map(|n| match n {
            Node::Element(e) if e.local == "sp" && e.ns.as_deref() == Some(ns::P) => Some(e),
            _ => None,
        })
        .collect();
    let ranges = spans(xml, ns::P, b"sp")?;
    if shapes.len() != ranges.len() {
        return Err("nested notes shapes are not supported for editing".into());
    }
    let roles: Vec<_> = shapes
        .iter()
        .map(|s| {
            let ph = child(s, "nvSpPr")
                .and_then(|n| child(n, "nvPr"))
                .and_then(|n| child(n, "ph"));
            match ph {
                None => "other",
                Some(ph) => match ph
                    .attrs
                    .iter()
                    .find(|a| a.local == "type")
                    .map(|a| a.value.as_str())
                    .unwrap_or("body")
                {
                    "body" => "body",
                    "dt" | "ftr" | "hdr" | "sldNum" | "sldImg" => "field",
                    _ => "other",
                },
            }
        })
        .collect();
    let chosen = if roles.contains(&"body") {
        "body"
    } else {
        "other"
    };
    let mut edits = Vec::new();
    let mut first = true;
    for (range, role) in ranges.iter().zip(&roles) {
        if *role != chosen {
            continue;
        }
        let fragment = &xml[range.clone()];
        // Parse in the original namespace context by selecting global txBody spans.
        let tx = spans(xml, ns::P, b"txBody")?
            .into_iter()
            .find(|r| r.start >= range.start && r.end <= range.end);
        if let Some(tx) = tx {
            edits.push((tx, body(if first { text } else { "" })));
        } else {
            let end = range.start + fragment.rfind("</").ok_or("notes shape end missing")?;
            edits.push((end..end, body(if first { text } else { "" })));
        }
        first = false;
    }
    if first {
        let range = spans(xml, ns::P, b"spTree")?
            .into_iter()
            .next()
            .ok_or("notes spTree missing")?;
        let end = range.start
            + xml[range.clone()]
                .rfind("</")
                .ok_or("notes spTree end missing")?;
        edits.push((
            end..end,
            shape(text, super::slide_xml::max_numeric_id(xml)? + 1),
        ));
    }
    let mut out = xml.to_owned();
    for (range, replacement) in edits.into_iter().rev() {
        out.replace_range(range, &replacement);
    }
    Ok(out)
}

fn add_rel(rels: &mut IndexMap<String, Relationship>, kind: &str, target: &str) -> String {
    let mut n = 1;
    while rels.contains_key(&format!("rId{n}")) {
        n += 1;
    }
    let id = format!("rId{n}");
    rels.insert(
        id.clone(),
        Relationship {
            id: id.clone(),
            type_: format!("{REL}{kind}"),
            target: target.into(),
            mode: RelMode::Internal,
        },
    );
    id
}

fn allocate(used: &mut std::collections::BTreeSet<String>, folder: &str, stem: &str) -> String {
    for n in 1.. {
        let name = format!("ppt/{folder}/{stem}{n}.xml");
        if used.insert(name.clone()) {
            return name;
        }
    }
    unreachable!()
}

pub(super) fn save_notes(host: &PptxHost, original: &[u8]) -> Result<Vec<u8>, String> {
    if host.dirty_notes.is_empty()
        && !host
            .slides
            .iter()
            .any(|s| s.source_slide_id.is_some() && s.notes.is_some())
    {
        return Ok(original.to_vec());
    }
    let mut pkg = Package::open(original).map_err(|e| e.to_string())?;
    let mut writer = PackageWriter::open(original).map_err(|e| e.to_string())?;
    let mut used = pkg.part_names().map(str::to_owned).collect();
    let pres = pkg
        .text("ppt/presentation.xml")
        .map_err(|e| e.to_string())?
        .ok_or("presentation missing")?
        .to_owned();
    let pres_doc = parse_xml_str(&pres).map_err(|e| e.to_string())?;
    let mut pres_rels = pkg
        .rels("ppt/presentation.xml")
        .map_err(|e| e.to_string())?
        .clone();
    let slide_ids = child(&pres_doc.root, "sldIdLst").ok_or("slide list missing")?;
    let paths: Vec<_> = slide_ids
        .children
        .iter()
        .filter_map(|n| {
            let Node::Element(e) = n else {
                return None;
            };
            let rid = e
                .attrs
                .iter()
                .find(|a| a.local == "id" && a.ns.as_deref() == Some(ns::R))?;
            pkg.target("ppt/presentation.xml", pres_rels.get(&rid.value)?)
        })
        .collect();
    let mut master = pres_rels
        .values()
        .find(|r| r.type_ == format!("{REL}notesMaster"))
        .and_then(|r| pkg.target("ppt/presentation.xml", r));
    for (slide, path) in host.slides.iter().zip(paths) {
        let duplicate = slide.source_slide_id.is_some();
        if !host.dirty_notes.contains(&slide.path) && !(duplicate && slide.notes.is_some()) {
            continue;
        }
        let mut rels = pkg.rels(&path).map_err(|e| e.to_string())?.clone();
        let existing = rels
            .values()
            .find(|r| r.type_ == format!("{REL}notesSlide"))
            .and_then(|r| pkg.target(&path, r));
        let text = slide.notes.as_deref().unwrap_or_default();
        if let Some(existing) = existing.as_ref().filter(|_| !duplicate) {
            let xml = pkg
                .text(existing)
                .map_err(|e| e.to_string())?
                .ok_or("notes relationship target missing")?;
            writer.replace(existing, rewrite(xml, text)?.into_bytes());
            continue;
        }
        if master.is_none() {
            let name = allocate(&mut used, "notesMasters", "notesMaster");
            writer.add_text(
                &name,
                wrap(
                    "notesMaster",
                    &format!("<p:cSld><p:spTree>{TREE}</p:spTree></p:cSld>{MAP}<p:notesStyle/>"),
                ),
                Some(MASTER_CT),
            );
            let theme = pkg
                .part_names()
                .find(|n| n.starts_with("ppt/theme/") && n.ends_with(".xml"))
                .map(str::to_owned)
                .ok_or("cannot create notes master: presentation theme missing")?;
            let mut master_rels = IndexMap::new();
            add_rel(&mut master_rels, "theme", &format!("/{theme}"));
            writer.add_text(relationships_part_for(&name), rels_xml(&master_rels), None);
            let id = add_rel(&mut pres_rels, "notesMaster", &format!("/{name}"));
            let list = format!("<p:notesMasterIdLst xmlns:p=\"{}\" xmlns:r=\"{}\"><p:notesMasterId r:id=\"{id}\"/></p:notesMasterIdLst>", ns::P, ns::R);
            let mut updated = pres.clone();
            if let Some(range) = spans(&pres, ns::P, b"notesMasterIdLst")?.first() {
                updated.replace_range(range.clone(), &list);
            } else {
                // Schema order: slideMasterIdLst, notesMasterIdLst, handoutMasterIdLst, sldIdLst.
                let at = spans(&pres, ns::P, b"handoutMasterIdLst")?
                    .first()
                    .map(|r| r.start)
                    .or_else(|| {
                        spans(&pres, ns::P, b"sldIdLst")
                            .ok()?
                            .first()
                            .map(|r| r.start)
                    })
                    .ok_or("presentation slide list missing")?;
                updated.insert_str(at, &list);
            }
            writer.replace("ppt/presentation.xml", updated.into_bytes());
            writer.add_text(
                relationships_part_for("ppt/presentation.xml"),
                rels_xml(&pres_rels),
                None,
            );
            master = Some(name);
        }
        let name = allocate(&mut used, "notesSlides", "notesSlide");
        let xml = if let Some(source) = existing {
            rewrite(
                pkg.text(&source)
                    .map_err(|e| e.to_string())?
                    .ok_or("source notes missing")?,
                text,
            )?
        } else {
            wrap("notes", &format!("<p:cSld><p:spTree>{TREE}{}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>", shape(text, 2)))
        };
        writer.add_text(&name, xml, Some(NOTES_CT));
        rels.retain(|_, r| r.type_ != format!("{REL}notesSlide"));
        add_rel(&mut rels, "notesSlide", &format!("/{name}"));
        writer.add_text(relationships_part_for(&path), rels_xml(&rels), None);
        let mut notes_rels = IndexMap::new();
        add_rel(&mut notes_rels, "slide", &format!("/{path}"));
        add_rel(
            &mut notes_rels,
            "notesMaster",
            &format!("/{}", master.as_deref().ok_or("notes master missing")?),
        );
        writer.add_text(relationships_part_for(&name), rels_xml(&notes_rels), None);
    }
    writer.finish().map_err(|e| e.to_string())
}
