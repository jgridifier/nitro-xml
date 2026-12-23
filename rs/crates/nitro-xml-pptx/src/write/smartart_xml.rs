// SPDX-License-Identifier: MIT
//! SmartArt edited this session (#1442), at save time: a diagram from the file whose outline, layout or frame changed
//! gets its data part (and layout part, for a new layout) and its drawing part rewritten in place. New diagrams are
//! added with the pictures (`pictures::plan_pictures`).

use indexmap::IndexMap;
use nitro_xml_opc::opc::{Package, Relationship};
use nitro_xml_opc::xml::{parse_xml_str, Element, Node};

use super::comments_xml::resolve;
use super::pictures::DIAGRAM_DRAWING_REL;
use crate::edit::host::EditableSlide;
use crate::edit::smartart::{data_xml, drawing_xml, emu};

fn find<'a>(el: &'a Element, local: &str) -> Option<&'a Element> {
    let mut stack = vec![el];
    while let Some(e) = stack.pop() {
        if e.local == local {
            return Some(e);
        }
        stack.extend(e.children.iter().rev().filter_map(|c| match c {
            Node::Element(c) => Some(c),
            _ => None,
        }));
    }
    None
}

fn attr<'a>(el: &'a Element, local: &str) -> Option<&'a str> {
    el.attrs
        .iter()
        .find(|a| a.local == local)
        .map(|a| a.value.as_str())
}

/// The parts to replace for the diagrams of `slide` (as saved from `src`, with relationships `rels`) that changed.
pub(super) fn rewrites(
    slide: &EditableSlide,
    src: &str,
    rels: &IndexMap<String, Relationship>,
    pkg: &mut Package<'_>,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = Vec::new();
    let mut nodes: Option<Vec<Element>> = None;
    for el in crate::edit::host::walk_elements(&slide.elements) {
        let Some(snap) = el.smartart.as_ref() else {
            continue;
        };
        if !snap.dirty && !el.geometry_dirty {
            continue;
        }
        let Some(idx) = el.source_sp_index else {
            continue;
        };
        if el.clone_xml || el.xml_share_of.is_some() {
            continue;
        }
        if nodes.is_none() {
            nodes = Some(super::slide_xml::source_nodes(src)?);
        }
        let Some(frame) = nodes.as_ref().and_then(|n| n.get(idx)) else {
            continue;
        };
        let Some(ids) = find(frame, "relIds") else {
            continue;
        };
        let target = |rid: &str| rels.get(rid).map(|r| resolve(&slide.path, &r.target));
        let Some(dm_path) = attr(ids, "dm").and_then(target) else {
            continue;
        };
        let old_data = pkg
            .text(&dm_path)
            .map_err(|e| e.to_string())?
            .map(str::to_owned);
        // The drawing: the relationship the data names, else the slide's diagram drawing with the data part's number.
        let named = old_data
            .as_deref()
            .and_then(|x| parse_xml_str(x).ok())
            .and_then(|d| {
                find(&d.root, "dataModelExt")
                    .and_then(|e| attr(e, "relId"))
                    .map(str::to_owned)
            });
        let number: String = dm_path.chars().filter(char::is_ascii_digit).collect();
        let drawing_rel = named.filter(|r| rels.contains_key(r)).or_else(|| {
            let drawings: Vec<&Relationship> = rels
                .values()
                .filter(|r| r.type_ == DIAGRAM_DRAWING_REL)
                .collect();
            drawings
                .iter()
                .find(|r| {
                    r.target
                        .chars()
                        .filter(char::is_ascii_digit)
                        .collect::<String>()
                        == number
                })
                .or(drawings.first())
                .map(|r| r.id.clone())
        });
        let w = emu(el.width);
        let h = emu(el.height);
        if snap.dirty {
            out.push((
                dm_path.clone(),
                data_xml(snap, &dm_path, drawing_rel.as_deref().unwrap_or("")).into_bytes(),
            ));
            if let Some(lo_path) = attr(ids, "lo").and_then(target) {
                let old = pkg
                    .text(&lo_path)
                    .map_err(|e| e.to_string())?
                    .unwrap_or_default();
                if !old.contains(&format!("uniqueId=\"{}\"", snap.layout.unique_id())) {
                    out.push((lo_path, snap.layout.definition().as_bytes().to_vec()));
                }
            }
        }
        if let Some(dr) = drawing_rel.as_deref().and_then(target) {
            out.push((dr, drawing_xml(snap, &dm_path, w, h).into_bytes()));
        }
    }
    Ok(out)
}
