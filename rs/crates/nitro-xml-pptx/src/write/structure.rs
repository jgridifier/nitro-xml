// SPDX-License-Identifier: MIT
//! Slide add / duplicate / delete / reorder on the package.
//!
//! Shape saves only replace dirty `ppt/slides/slideN.xml` bytes. A slide-list
//! edit also rewrites `ppt/presentation.xml` `p:sldIdLst`, the presentation
//! relationships, `[Content_Types].xml` overrides, and the new or removed parts.

use std::collections::{BTreeSet, HashMap};

use nitro_xml_opc::opc::rel_types::{SLIDE, SLIDE_LAYOUT};
use nitro_xml_opc::opc::{parse_relationships, Package, RelMode, Relationship};
use nitro_xml_opc::write::PackageWriter;

use crate::edit::host::{EditableSlide, PptxHost};

use super::pictures::{
    attach_pictures, plan_pictures, rels_xml as relationships_xml, retarget_slide_layout,
};
use super::slide_xml::{max_numeric_id, rewrite_slide_with_pics};

const SLIDE_CT: &str = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";

const BLANK_SLIDE: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#;

const LAYOUT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/></Relationships>"#;

pub fn save_with_structure(host: &PptxHost, original: &[u8]) -> Result<Vec<u8>, String> {
    let mut pkg = Package::open(original).map_err(|e| e.to_string())?;
    let pres = pkg
        .text("ppt/presentation.xml")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "missing ppt/presentation.xml".to_string())?
        .to_owned();
    let rels_xml = pkg
        .text("ppt/_rels/presentation.xml.rels")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "missing presentation relationships".to_string())?
        .to_owned();
    let rels = parse_relationships(Some(&rels_xml)).map_err(|e| e.to_string())?;

    let names: Vec<String> = pkg
        .part_names()
        .filter(|name| {
            name.starts_with("ppt/slides/slide")
                && name.ends_with(".xml")
                && !name.contains("_rels")
        })
        .map(str::to_owned)
        .collect();
    let mut part_xml: HashMap<String, String> = HashMap::new();
    let mut part_rels: HashMap<String, String> = HashMap::new();
    let mut max_id = 1i64;
    for name in &names {
        if let Some(xml) = pkg.text(name).map_err(|e| e.to_string())? {
            max_id = max_id.max(max_numeric_id(xml)?);
            part_xml.insert(name.clone(), xml.to_owned());
        }
        let rels_name = slide_rels_name(name);
        if let Some(xml) = pkg.text(&rels_name).map_err(|e| e.to_string())? {
            part_rels.insert(name.clone(), xml.to_owned());
        }
    }

    let mut used_numbers: BTreeSet<u32> = part_xml.keys().filter_map(|n| slide_number(n)).collect();
    let mut next_number = used_numbers.iter().next_back().copied().unwrap_or(0) + 1;

    let mut assigned: Vec<String> = Vec::with_capacity(host.slides.len());
    for slide in &host.slides {
        if part_xml.contains_key(&slide.path) {
            assigned.push(slide.path.clone());
        } else {
            while used_numbers.contains(&next_number) {
                next_number += 1;
            }
            let path = format!("ppt/slides/slide{next_number}.xml");
            used_numbers.insert(next_number);
            next_number += 1;
            assigned.push(path);
        }
    }

    // A blank new slide uses the first layout that has a title and body
    // placeholder (PowerPoint's "Title and Content"), else the blank layout.
    let blank_rels = match pick_content_layout(&mut pkg)? {
        Some(file) => LAYOUT_RELS.replace("slideLayout1.xml", &file),
        None => LAYOUT_RELS.to_owned(),
    };
    let mut next_id = max_id + 1;
    let mut writer = PackageWriter::open(original).map_err(|e| e.to_string())?;
    let kept: BTreeSet<&str> = assigned.iter().map(String::as_str).collect();
    let mut used_parts: BTreeSet<String> = pkg.part_names().map(str::to_owned).collect();

    for (slide, path) in host.slides.iter().zip(assigned.iter()) {
        let is_new = !part_xml.contains_key(path);
        let dirty = host.dirty_parts.contains(&slide.path) || is_new;
        if !dirty && !is_new {
            if let Some(target) = slide.layout_target.as_deref() {
                let rels_src = part_rels
                    .get(path.as_str())
                    .map(String::as_str)
                    .unwrap_or("");
                let rels = parse_relationships((!rels_src.is_empty()).then_some(rels_src))
                    .map_err(|e| e.to_string())?;
                if let Some(next) = retarget_slide_layout(&rels, target) {
                    writer.add_text(slide_rels_name(path), relationships_xml(&next), None);
                }
            }
            continue;
        }
        let source_xml = source_xml(slide, &part_xml);
        let rels_xml = if is_new {
            match slide.source_slide_id.as_deref() {
                Some(src) => part_rels
                    .get(src)
                    .map(String::as_str)
                    .unwrap_or(LAYOUT_RELS),
                None => blank_rels.as_str(),
            }
        } else {
            part_rels
                .get(path.as_str())
                .map(String::as_str)
                .unwrap_or("")
        };
        let mut rels = parse_relationships((!rels_xml.is_empty()).then_some(rels_xml))
            .map_err(|e| e.to_string())?;
        let mut layout_changed = false;
        if let Some(target) = slide.layout_target.as_deref() {
            if let Some(next) = retarget_slide_layout(&rels, target) {
                rels = next;
                layout_changed = true;
            }
        }
        let (pic_rels, planned) = plan_pictures(slide, &rels, &mut used_parts);
        let mut rewritten = rewrite_slide_with_pics(&source_xml, slide, &mut next_id, &pic_rels)?;
        if is_new && slide.source_slide_id.is_none() {
            // A blank new slide gets the layout's placeholders ("Click to add title").
            let layout = layout_part(&rels, &pkg);
            let layout_xml = match layout.as_deref() {
                Some(name) => pkg.text(name).map_err(|e| e.to_string())?,
                None => None,
            };
            if let Some(layout_xml) = layout_xml {
                rewritten = add_layout_placeholders(&rewritten, layout_xml, &mut next_id)?;
            }
        }
        if is_new {
            writer.add_text(path, rewritten, Some(SLIDE_CT));
            if planned.is_empty() {
                let xml = if layout_changed {
                    relationships_xml(&rels)
                } else {
                    rels_xml.to_owned()
                };
                writer.add_text(slide_rels_name(path), xml, None);
            }
        } else {
            writer.replace(path, rewritten.into_bytes());
            if layout_changed && planned.is_empty() {
                writer.add_text(slide_rels_name(path), relationships_xml(&rels), None);
            }
        }
        if !planned.is_empty() {
            attach_pictures(&mut writer, path, &rels, &planned)?;
        }
    }

    for old in part_xml.keys() {
        if kept.contains(old.as_str()) {
            continue;
        }
        writer.remove(old);
        writer.remove(&slide_rels_name(old));
        writer
            .content_types_mut()
            .overrides
            .remove(&format!("/{old}"));
    }

    let (pres_out, rels_out) = rewrite_presentation(&pres, &rels, &assigned)?;
    writer.replace("ppt/presentation.xml", pres_out.into_bytes());
    // Reordering slides changes sldIdLst, but not the relationship set. Carry
    // the source XML when all relationships still resolve to the same targets.
    let next_rels = parse_relationships(Some(&rels_out)).map_err(|e| e.to_string())?;
    if next_rels.len() != rels.len() || next_rels.iter().any(|(id, rel)| rels.get(id) != Some(rel))
    {
        writer.replace("ppt/_rels/presentation.xml.rels", rels_out.into_bytes());
    }
    writer.finish().map_err(|e| e.to_string())
}

/// File name of the layout best suited to a new slide: `type="obj"` first,
/// else the lowest-numbered layout declaring both a title and a body placeholder.
fn pick_content_layout(pkg: &mut Package) -> Result<Option<String>, String> {
    let mut layouts: Vec<(u32, String)> = pkg
        .part_names()
        .filter_map(|name| {
            let file = name.strip_prefix("ppt/slideLayouts/")?;
            let n = file
                .strip_prefix("slideLayout")?
                .strip_suffix(".xml")?
                .parse()
                .ok()?;
            Some((n, file.to_owned()))
        })
        .collect();
    layouts.sort();
    let mut fallback = None;
    for (_, file) in layouts {
        let Some(xml) = pkg
            .text(&format!("ppt/slideLayouts/{file}"))
            .map_err(|e| e.to_string())?
        else {
            continue;
        };
        let head = xml.split("<p:cSld").next().unwrap_or("");
        if attr_value(head, "type").as_deref() == Some("obj") {
            return Ok(Some(file));
        }
        let has_title = xml.contains("<p:ph type=\"title\"");
        let has_body = xml.contains("<p:ph idx=\"1\"") || xml.contains("type=\"body\"");
        if fallback.is_none() && has_title && has_body {
            fallback = Some(file);
        }
    }
    Ok(fallback)
}

/// Package part name of the slide layout a slide's relationships point at.
fn layout_part(rels: &indexmap::IndexMap<String, Relationship>, pkg: &Package) -> Option<String> {
    let rel = rels.values().find(|r| r.type_ == SLIDE_LAYOUT)?;
    let file = rel.target.rsplit('/').next()?;
    let name = format!("ppt/slideLayouts/{file}");
    pkg.part_names().any(|n| n == name).then_some(name)
}

/// Placeholder shapes (title, body, ...) the layout declares, as empty slide
/// shapes that inherit geometry and text style from the layout. Date, footer
/// and slide-number placeholders are skipped, as PowerPoint does for new slides.
fn add_layout_placeholders(
    slide_xml: &str,
    layout_xml: &str,
    next_id: &mut i64,
) -> Result<String, String> {
    let mut shapes = String::new();
    let mut rest = layout_xml;
    while let Some(at) = rest.find("<p:ph") {
        let tail = &rest[at..];
        let end = tail.find('>').ok_or("unterminated p:ph in layout")?;
        let tag = &tail[..=end];
        rest = &tail[end..];
        let ty = attr_value(tag, "type");
        if matches!(ty.as_deref(), Some("dt" | "ftr" | "sldNum")) {
            continue;
        }
        let name = match ty.as_deref() {
            Some("title" | "ctrTitle") => "Title",
            Some("subTitle") => "Subtitle",
            Some("body") | None => "Content Placeholder",
            Some(_) => "Placeholder",
        };
        let id = *next_id;
        *next_id += 1;
        let tag = if tag.ends_with("/>") {
            tag.to_owned()
        } else {
            format!("{}/>", tag.trim_end_matches('>'))
        };
        shapes.push_str(&format!(
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name} {id}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr>{tag}</p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang=\"en-US\"/></a:p></p:txBody></p:sp>"
        ));
    }
    let close = slide_xml
        .rfind("</p:spTree>")
        .ok_or("p:spTree missing in new slide")?;
    let mut out = String::with_capacity(slide_xml.len() + shapes.len());
    out.push_str(&slide_xml[..close]);
    out.push_str(&shapes);
    out.push_str(&slide_xml[close..]);
    Ok(out)
}

fn source_xml(slide: &EditableSlide, parts: &HashMap<String, String>) -> String {
    if let Some(xml) = parts.get(&slide.path) {
        return xml.clone();
    }
    if let Some(src) = slide.source_slide_id.as_deref() {
        if let Some(xml) = parts.get(src) {
            return xml.clone();
        }
    }
    BLANK_SLIDE.to_owned()
}

fn slide_rels_name(slide_part: &str) -> String {
    let file = slide_part.rsplit('/').next().unwrap_or(slide_part);
    format!("ppt/slides/_rels/{file}.rels")
}

fn slide_number(part: &str) -> Option<u32> {
    let file = part.rsplit('/').next()?;
    let n = file.strip_prefix("slide")?.strip_suffix(".xml")?;
    n.parse().ok()
}

fn rewrite_presentation(
    pres: &str,
    rels: &indexmap::IndexMap<String, Relationship>,
    slides: &[String],
) -> Result<(String, String), String> {
    let mut target_to_rid: HashMap<String, String> = HashMap::new();
    let mut rid_to_sld = sld_id_by_rid(pres);
    let mut max_sld = rid_to_sld.values().copied().max().unwrap_or(255);
    let mut max_rid = 0u32;
    for id in rels.keys() {
        if let Some(n) = id.strip_prefix("rId").and_then(|n| n.parse().ok()) {
            max_rid = max_rid.max(n);
        }
    }
    for rel in rels.values() {
        if rel.type_ == SLIDE {
            let part = if rel.target.starts_with("ppt/") {
                rel.target.clone()
            } else {
                format!("ppt/{}", rel.target.trim_start_matches('/'))
            };
            target_to_rid.insert(part, rel.id.clone());
        }
    }

    let mut slide_rels = Vec::new();
    let mut sld_entries = Vec::new();
    for part in slides {
        let rid = if let Some(rid) = target_to_rid.get(part) {
            rid.clone()
        } else {
            max_rid += 1;
            let rid = format!("rId{max_rid}");
            rid
        };
        let sld = if let Some(id) = rid_to_sld.get(&rid).copied() {
            id
        } else {
            max_sld += 1;
            max_sld
        };
        rid_to_sld.insert(rid.clone(), sld);
        let target = part.trim_start_matches("ppt/");
        slide_rels.push(Relationship {
            id: rid.clone(),
            type_: SLIDE.to_owned(),
            target: target.to_owned(),
            mode: RelMode::Internal,
        });
        sld_entries.push((sld, rid));
    }

    let pres_out = replace_sld_id_list(pres, &sld_entries)?;
    let rels_out = write_rels(rels, &slide_rels);
    Ok((pres_out, rels_out))
}

fn sld_id_by_rid(pres: &str) -> HashMap<String, u32> {
    let mut out = HashMap::new();
    let Some(start) = pres.find("<p:sldIdLst>") else {
        return out;
    };
    let Some(end) = pres.find("</p:sldIdLst>") else {
        return out;
    };
    let body = &pres[start..end];
    for tag in body.split("<p:sldId").skip(1) {
        let id = attr_value(tag, "id").and_then(|v| v.parse().ok());
        let rid = attr_value(tag, "r:id");
        if let (Some(id), Some(rid)) = (id, rid) {
            out.insert(rid, id);
        }
    }
    out
}

fn attr_value(tag: &str, name: &str) -> Option<String> {
    let key = format!("{name}=\"");
    let i = tag.find(&key)? + key.len();
    let rest = &tag[i..];
    let end = rest.find('"')?;
    Some(rest[..end].to_owned())
}

fn replace_sld_id_list(pres: &str, entries: &[(u32, String)]) -> Result<String, String> {
    let start = pres
        .find("<p:sldIdLst>")
        .ok_or_else(|| "presentation has no sldIdLst".to_string())?;
    let end = pres
        .find("</p:sldIdLst>")
        .ok_or_else(|| "presentation has no sldIdLst end".to_string())?
        + "</p:sldIdLst>".len();
    let mut body = String::from("<p:sldIdLst>");
    for (id, rid) in entries {
        body.push_str(&format!(r#"<p:sldId id="{id}" r:id="{rid}"/>"#));
    }
    body.push_str("</p:sldIdLst>");
    let mut out = String::new();
    out.push_str(&pres[..start]);
    out.push_str(&body);
    out.push_str(&pres[end..]);
    Ok(out)
}

fn write_rels(
    existing: &indexmap::IndexMap<String, Relationship>,
    slides: &[Relationship],
) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for rel in existing.values() {
        if rel.type_ == SLIDE {
            continue;
        }
        push_rel(&mut out, rel);
    }
    for rel in slides {
        push_rel(&mut out, rel);
    }
    out.push_str("</Relationships>");
    out
}

fn push_rel(out: &mut String, rel: &Relationship) {
    out.push_str("<Relationship Id=\"");
    out.push_str(&rel.id);
    out.push_str("\" Type=\"");
    out.push_str(&rel.type_);
    out.push_str("\" Target=\"");
    out.push_str(&rel.target);
    out.push('"');
    if rel.mode == RelMode::External {
        out.push_str(" TargetMode=\"External\"");
    }
    out.push_str("/>");
}
