// SPDX-License-Identifier: MIT
//! Slide add / duplicate / delete / reorder on the package.
//!
//! Shape saves only replace dirty `ppt/slides/slideN.xml` bytes. A slide-list
//! edit also rewrites `ppt/presentation.xml` `p:sldIdLst`, the presentation
//! relationships, `[Content_Types].xml` overrides, and the new or removed parts.

use crate::edit::sections::DeckSection;
use std::collections::{BTreeSet, HashMap};

use nitro_xml_opc::opc::rel_types::{NOTES_SLIDE, SLIDE};
use nitro_xml_opc::opc::{parse_relationships, Package, RelMode, Relationship};
use nitro_xml_opc::write::PackageWriter;

use crate::edit::host::{EditableSlide, PptxHost};

use super::clones::CloneSources;
use super::notes::NotesWriter;
use super::pictures::{
    add_link_rels, attach_pictures, keep_slide_targets, plan_pictures,
    rels_xml as relationships_xml, retarget_slide_layout,
};
use super::slide_xml::{max_numeric_id, rewrite_slide_with_clones};

const SLIDE_CT: &str = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";

const BLANK_SLIDE: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#;

const LAYOUT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/></Relationships>"#;

pub fn save_with_structure(
    host: &PptxHost,
    original: &[u8],
    sources: &[u8],
) -> Result<Vec<u8>, String> {
    let mut source_pkg = Package::open(sources).map_err(|e| e.to_string())?;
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

    let mut next_id = max_id + 1;
    let mut writer = PackageWriter::open(original).map_err(|e| e.to_string())?;
    let kept: BTreeSet<&str> = assigned.iter().map(String::as_str).collect();
    // A slide was deleted: another may link to it.
    let lost = part_xml.keys().any(|part| !kept.contains(part.as_str()));
    let mut used_parts: BTreeSet<String> = pkg.part_names().map(str::to_owned).collect();
    let mut notes = NotesWriter::new(pres.clone(), rels.clone(), used_parts.clone());

    for (slide, path) in host.slides.iter().zip(assigned.iter()) {
        let is_new = !part_xml.contains_key(path);
        let dirty = host.dirty_parts.contains(&slide.path) || is_new;
        // A new or duplicated slide gets its own notes part only when it has notes;
        // an existing slide only when its notes were edited.
        let notes_text = slide.notes.as_deref().unwrap_or("");
        let notes_edit = if is_new {
            !notes_text.trim().is_empty()
        } else {
            host.notes_dirty.contains(&slide.path)
        };
        if !dirty {
            if slide.layout_target.is_none() && !notes_edit && !lost {
                continue;
            }
            let rels_src = part_rels
                .get(path.as_str())
                .map(String::as_str)
                .unwrap_or("");
            let mut rels = parse_relationships((!rels_src.is_empty()).then_some(rels_src))
                .map_err(|e| e.to_string())?;
            let mut changed = false;
            if let Some(target) = slide.layout_target.as_deref() {
                if let Some(next) = retarget_slide_layout(&rels, target) {
                    rels = next;
                    changed = true;
                }
            }
            if notes_edit {
                changed |= notes.apply(&mut pkg, path, &mut rels, notes_text)?;
            }
            changed |= lost && keep_slide_targets(path, &mut rels, &kept);
            if changed {
                writer.add_text(slide_rels_name(path), relationships_xml(&rels), None);
            }
            continue;
        }
        let source_xml = source_xml(slide, &part_xml);
        let rels_xml = if is_new {
            part_rels
                .get(slide.source_slide_id.as_deref().unwrap_or(""))
                .map(String::as_str)
                .unwrap_or(LAYOUT_RELS)
        } else {
            part_rels
                .get(path.as_str())
                .map(String::as_str)
                .unwrap_or("")
        };
        let mut rels = parse_relationships((!rels_xml.is_empty()).then_some(rels_xml))
            .map_err(|e| e.to_string())?;
        let mut layout_changed = false;
        if is_new {
            // A copied notes relationship would share the source slide's notes part.
            let before = rels.len();
            rels.retain(|_, rel| rel.type_ != NOTES_SLIDE);
            layout_changed |= rels.len() != before;
        }
        if let Some(target) = slide.layout_target.as_deref() {
            if let Some(next) = retarget_slide_layout(&rels, target) {
                rels = next;
                layout_changed = true;
            }
        }
        if notes_edit {
            layout_changed |= notes.apply(&mut pkg, path, &mut rels, notes_text)?;
        }
        let (clone_sources, added) = CloneSources::prepare(slide, &mut rels, &mut |part| {
            super::clones::load_part(&mut source_pkg, part)
        })?;
        layout_changed |= added;
        layout_changed |= add_link_rels(slide, path, &mut rels, &|id| {
            let at = host.slides.iter().position(|s| s.id == id)?;
            Some(assigned[at].clone())
        });
        layout_changed |= lost && keep_slide_targets(path, &mut rels, &kept);
        let (mut pic_rels, mut planned) =
            plan_pictures(slide, &rels, &mut used_parts, &host.media_store);
        for (part, bytes) in super::charts_xml::plan(
            host,
            slide,
            &rels,
            &mut pkg,
            &mut used_parts,
            &mut pic_rels,
            &mut planned,
        )? {
            writer.replace(&part, bytes);
        }
        // SmartArt from the file whose outline, layout or frame changed (#1442).
        // A duplicated slide still shows the original's diagram part, so only the slide the file has writes it.
        if !is_new {
            for (part, bytes) in super::smartart_xml::rewrites(slide, &source_xml, &rels, &mut pkg)?
            {
                writer.replace(&part, bytes);
            }
        }
        let rewritten =
            rewrite_slide_with_clones(&source_xml, slide, &mut next_id, &pic_rels, &clone_sources)?;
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
        // Drop the deleted slide's notes part so it is not left orphaned.
        if let Some(src) = part_rels.get(old) {
            let old_rels = parse_relationships(Some(src)).map_err(|e| e.to_string())?;
            for rel in old_rels.values().filter(|r| r.type_ == NOTES_SLIDE) {
                if let Some(notes_part) = pkg.target(old, rel) {
                    writer.remove(&notes_part);
                    writer.remove(&notes_rels_name(&notes_part));
                    writer
                        .content_types_mut()
                        .overrides
                        .remove(&format!("/{notes_part}"));
                }
            }
        }
        writer.remove(old);
        writer.remove(&slide_rels_name(old));
        writer
            .content_types_mut()
            .overrides
            .remove(&format!("/{old}"));
    }

    notes.commit(&mut writer);
    // Sections edited this session (#1433) are written from the host; otherwise the file's own follow the slides.
    let of = host.slide_sections();
    let sections = host
        .sections_dirty
        .then_some((host.sections.as_slice(), of.as_slice()));
    let (pres_out, rels_out) =
        rewrite_presentation(notes.pres_xml(), notes.pres_rels(), &assigned, sections)?;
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

fn notes_rels_name(part: &str) -> String {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    format!("{dir}/_rels/{file}.rels")
}

fn slide_number(part: &str) -> Option<u32> {
    let file = part.rsplit('/').next()?;
    let n = file.strip_prefix("slide")?.strip_suffix(".xml")?;
    n.parse().ok()
}

/// The host's sections and each slide's section, when the save writes them.
type SectionsOut<'a> = (&'a [DeckSection], &'a [Option<usize>]);

fn rewrite_presentation(
    pres: &str,
    rels: &indexmap::IndexMap<String, Relationship>,
    slides: &[String],
    sections: Option<SectionsOut<'_>>,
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
    let order: Vec<u32> = sld_entries.iter().map(|(id, _)| *id).collect();
    let pres_out = match sections {
        Some((list, of)) => write_sections(&pres_out, &order, list, of),
        None => sync_sections(&pres_out, &order),
    };
    let rels_out = write_rels(rels, &slide_rels);
    Ok((pres_out, rels_out))
}

const SECTION_EXT: &str = "{521415D9-36F7-43E2-AB2F-B90AF26B5E84}";
const P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";

fn esc_attr(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The sections the user edited (#1433), written as PowerPoint writes them: `p14:sectionLst` in its own `p:ext` of the
/// presentation's extension list, each section listing its slides by `sldId`. No sections removes the extension.
fn write_sections(pres: &str, order: &[u32], list: &[DeckSection], of: &[Option<usize>]) -> String {
    // The presentation root's prefix (`p:`), for the extension list and extension we may add.
    let root_prefix = pres
        .find("presentation ")
        .and_then(|i| {
            let lt = pres[..i].rfind('<')?;
            Some(pres[lt + 1..i].to_owned())
        })
        .unwrap_or_else(|| "p:".to_owned());
    // The existing section list, if any: its p:ext from `<…ext` to `</…ext>`.
    let existing = pres.find("sectionLst").and_then(|at| {
        let ext_open = format!("<{root_prefix}ext ");
        let ext_close = format!("</{root_prefix}ext>");
        let start = pres[..at].rfind(&ext_open)?;
        let end = at + pres[at..].find(&ext_close)? + ext_close.len();
        Some((start, end))
    });
    let body = if list.is_empty() {
        String::new()
    } else {
        let mut b =
            format!("<{root_prefix}ext uri=\"{SECTION_EXT}\"><p14:sectionLst xmlns:p14=\"{P14}\">");
        for (i, s) in list.iter().enumerate() {
            b.push_str(&format!(
                "<p14:section name=\"{}\" id=\"{}\">",
                esc_attr(&s.name),
                esc_attr(&s.id)
            ));
            let ids: Vec<u32> = order
                .iter()
                .zip(of)
                .filter(|(_, sec)| **sec == Some(i))
                .map(|(id, _)| *id)
                .collect();
            if ids.is_empty() {
                b.push_str("<p14:sldIdLst/>");
            } else {
                b.push_str("<p14:sldIdLst>");
                for id in ids {
                    b.push_str(&format!("<p14:sldId id=\"{id}\"/>"));
                }
                b.push_str("</p14:sldIdLst>");
            }
            b.push_str("</p14:section>");
        }
        b.push_str(&format!("</p14:sectionLst></{root_prefix}ext>"));
        b
    };
    if let Some((start, end)) = existing {
        let mut out = format!("{}{body}{}", &pres[..start], &pres[end..]);
        // An extension list left empty goes too.
        let empty = format!("<{root_prefix}extLst></{root_prefix}extLst>");
        if let Some(i) = out.find(&empty) {
            out.replace_range(i..i + empty.len(), "");
        }
        return out;
    }
    if body.is_empty() {
        return pres.to_owned();
    }
    let lst_close = format!("</{root_prefix}extLst>");
    if let Some(i) = pres.rfind(&lst_close) {
        return format!("{}{body}{}", &pres[..i], &pres[i..]);
    }
    let root_close = format!("</{root_prefix}presentation>");
    match pres.rfind(&root_close) {
        Some(i) => format!(
            "{}<{root_prefix}extLst>{body}</{root_prefix}extLst>{}",
            &pres[..i],
            &pres[i..]
        ),
        None => pres.to_owned(),
    }
}

/// Keep PowerPoint's sections (`p14:sectionLst` in the presentation's extension list) in step with the slide list
/// (#1433): a deleted slide leaves its section, a new slide joins the section of the slide before it (the first
/// section when it comes first), and each section lists its slides in deck order. PowerPoint repairs a deck whose
/// sections name a slide it does not have or leave one out. Without sections the XML is returned as it is.
pub(crate) fn sync_sections(pres: &str, order: &[u32]) -> String {
    let Some(open) = pres.find("sectionLst") else {
        return pres.to_owned();
    };
    let Some(lt) = pres[..open].rfind('<') else {
        return pres.to_owned();
    };
    let prefix = &pres[lt + 1..open]; // `p14:`
    let close_tag = format!("</{prefix}sectionLst>");
    let Some(end) = pres[lt..]
        .find(&close_tag)
        .map(|e| lt + e + close_tag.len())
    else {
        return pres.to_owned();
    };
    let list = &pres[lt..end];
    let section_open = format!("<{prefix}section ");
    let section_close = format!("</{prefix}section>");
    // (text before the slide list, slide ids, text after it) for each section.
    let mut sections: Vec<(String, Vec<u32>, String)> = Vec::new();
    let mut rest = list;
    let head_end = match rest.find(&section_open) {
        Some(i) => i,
        None => return pres.to_owned(),
    };
    let head = rest[..head_end].to_owned();
    rest = &rest[head_end..];
    while let Some(start) = rest.find(&section_open) {
        let Some(stop) = rest[start..].find(&section_close) else {
            return pres.to_owned();
        };
        let section = &rest[start..start + stop + section_close.len()];
        let lst_open = format!("<{prefix}sldIdLst");
        let (before, ids, after) = match section.find(&lst_open) {
            Some(a) => {
                let tag_end = a + section[a..].find('>').unwrap_or(0) + 1;
                let lst_close = format!("</{prefix}sldIdLst>");
                let b = if section[..tag_end].ends_with("/>") {
                    tag_end
                } else {
                    match section[tag_end..].find(&lst_close) {
                        Some(i) => tag_end + i + lst_close.len(),
                        None => return pres.to_owned(),
                    }
                };
                let ids = section[a..b]
                    .split("id=\"")
                    .skip(1)
                    .filter_map(|v| v.split('"').next()?.parse().ok())
                    .collect();
                (section[..a].to_owned(), ids, section[b..].to_owned())
            }
            None => {
                let at = section.len() - section_close.len();
                (
                    section[..at].to_owned(),
                    Vec::new(),
                    section[at..].to_owned(),
                )
            }
        };
        sections.push((before, ids, after));
        rest = &rest[start + stop + section_close.len()..];
    }
    let tail = rest.to_owned();
    let mut owner: HashMap<u32, usize> = HashMap::new();
    for (i, (_, ids, _)) in sections.iter().enumerate() {
        for id in ids {
            owner.entry(*id).or_insert(i);
        }
    }
    // Slides that kept their place (the longest run still in the old order) keep their section; a moved or new slide
    // joins the section of the slide before it, or of the slide after it when it comes first, as PowerPoint does.
    let old_pos: HashMap<u32, usize> = sections
        .iter()
        .flat_map(|(_, ids, _)| ids.iter().copied())
        .enumerate()
        .map(|(i, id)| (id, i))
        .collect();
    let stayed = longest_in_order(order, &old_pos);
    let mut section_of: Vec<Option<usize>> = order
        .iter()
        .zip(&stayed)
        .map(|(id, kept)| if *kept { owner.get(id).copied() } else { None })
        .collect();
    // With no slide left in place, new slides go to the section that held the deck's first slide.
    let first_held = sections
        .iter()
        .position(|(_, ids, _)| !ids.is_empty())
        .unwrap_or(0);
    let first = section_of
        .iter()
        .flatten()
        .next()
        .copied()
        .unwrap_or(first_held);
    let mut current = first;
    for slot in &mut section_of {
        match slot {
            Some(i) => current = *i,
            None => *slot = Some(current),
        }
    }
    let mut lists: Vec<Vec<u32>> = vec![Vec::new(); sections.len()];
    for (id, slot) in order.iter().zip(&section_of) {
        lists[slot.unwrap_or(first).min(sections.len() - 1)].push(*id);
    }
    let unchanged = sections
        .iter()
        .zip(&lists)
        .all(|((_, old, _), new)| old == new);
    if unchanged {
        return pres.to_owned();
    }
    let mut out = String::with_capacity(pres.len());
    out.push_str(&pres[..lt]);
    out.push_str(&head);
    for ((before, _, after), ids) in sections.iter().zip(&lists) {
        out.push_str(before);
        if ids.is_empty() {
            out.push_str(&format!("<{prefix}sldIdLst/>"));
        } else {
            out.push_str(&format!("<{prefix}sldIdLst>"));
            for id in ids {
                out.push_str(&format!("<{prefix}sldId id=\"{id}\"/>"));
            }
            out.push_str(&format!("</{prefix}sldIdLst>"));
        }
        out.push_str(after);
    }
    out.push_str(&tail);
    out.push_str(&pres[end..]);
    out
}

/// Marks the slides of `order` that form the longest run still in their old order (`old_pos`); slides the sections
/// never listed are not part of it.
fn longest_in_order(order: &[u32], old_pos: &HashMap<u32, usize>) -> Vec<bool> {
    let pos: Vec<Option<usize>> = order.iter().map(|id| old_pos.get(id).copied()).collect();
    // tails[k] = index into `order` of the smallest old position ending a run of length k + 1.
    let mut tails: Vec<usize> = Vec::new();
    let mut prev: Vec<Option<usize>> = vec![None; order.len()];
    for (i, p) in pos.iter().enumerate() {
        let Some(p) = *p else { continue };
        let k = tails.partition_point(|&t| pos[t].unwrap_or(0) < p);
        prev[i] = k.checked_sub(1).map(|k| tails[k]);
        if k == tails.len() {
            tails.push(i);
        } else {
            tails[k] = i;
        }
    }
    let mut kept = vec![false; order.len()];
    let mut at = tails.last().copied();
    while let Some(i) = at {
        kept[i] = true;
        at = prev[i];
    }
    kept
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
