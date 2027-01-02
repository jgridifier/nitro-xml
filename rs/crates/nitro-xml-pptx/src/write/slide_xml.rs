// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec
// src/core/pptx/core/core/runtime/PptxHandlerRuntimeSaveElementWriter.ts (processSlideElement),
// src/core/pptx/core/core/builders/PptxElementTransformUpdater.ts (applyTransform),
// src/core/pptx/core/builders/factories/TextShapeXmlFactory.ts (createXmlElement),
// src/core/pptx/core/core/runtime/PptxHandlerRuntimeSaveRunProperties.ts (sz/b/i),
// src/core/pptx/core/core/builders/PptxShapeIdValidator.ts (repairShapeIds, two passes
// because a shared rawXml node is repaired again after the first renumber);
// changes listed in PROVENANCE.md.

//! Rewrite one `ppt/slides/slideN.xml` from the editable host.
//!
//! Untouched axes go through [`resolve_xfrm_emu`]. The first run's underline
//! (`a:rPr/@u`), the first paragraph's align (`a:pPr/@algn`), and a list marker
//! (`a:buChar` / `a:buAutoNum` / `a:buNone`) are written.
//! Rich multi-run splits, autofit and notes parts are TODO(#85) / TODO(#86).
//! An authored table (`table_authored`) is written as `p:graphicFrame` / `a:tbl`.
//! A picture inserted this session (`image`) is a fresh `p:pic` whose
//! `a:blip/@r:embed` is the id in `pic_rels`.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::{HashMap, HashSet};

use nitro_xml_opc::drawingml::{resolve_xfrm_emu, EMU_PER_PIXEL};
use nitro_xml_opc::xml::ns;
use nitro_xml_opc::xml::{parse_xml_str, Attr, Document, Element, Node};

use crate::edit::host::{EditableElement, EditableSlide};
use crate::edit::line_end::LineEnd;
use crate::edit::shapes::{BulletInfoSnap, EffectsSnap, TextStyleSnap};
use crate::edit::text::run_props_at_end;

use super::clones::CloneSources;

const XML_HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";

const SHAPE_LOCALS: &[&str] = &["sp", "pic", "cxnSp", "graphicFrame", "grpSp", "contentPart"];

/// Largest numeric `@_id` in a slide part (upstream `findMaxElementId` over slide raw XML).
pub fn max_numeric_id(xml: &str) -> Result<i64, String> {
    let doc = parse_xml_str(xml).map_err(|e| e.to_string())?;
    let mut max = 0i64;
    walk(&doc.root, &mut |el| {
        for attr in &el.attrs {
            if attr.local == "id" {
                if let Some(id) = parse_shape_id(&attr.value) {
                    max = max.max(id);
                }
            }
        }
    });
    Ok(max)
}

/// Apply `slide` onto `xml` and return the rewritten part, including the XML declaration.
/// Rewrite `slide` onto `xml`. `pic_rels` maps an inserted picture's element id to its `rId`.
#[cfg(test)]
pub fn rewrite_slide_with_pics(
    xml: &str,
    slide: &EditableSlide,
    next_id: &mut i64,
    pic_rels: &HashMap<String, String>,
) -> Result<String, String> {
    rewrite_slide_with_clones(xml, slide, next_id, pic_rels, &CloneSources::default())
}

/// [`rewrite_slide_with_pics`] where pasted and duplicated shapes are written from the pristine
/// source nodes in `clones` instead of being rebuilt from the edit model.
pub fn rewrite_slide_with_clones(
    xml: &str,
    slide: &EditableSlide,
    next_id: &mut i64,
    pic_rels: &HashMap<String, String>,
    clones: &CloneSources,
) -> Result<String, String> {
    let mut doc = parse_xml_str(xml).map_err(|e| e.to_string())?;
    rewrite_document(&mut doc, slide, next_id, pic_rels, clones)?;
    Ok(format!("{XML_HEADER}{}", write_xml(&doc.root)))
}

/// Top-level shapes of a slide part in `p:spTree` order: the index space of
/// `EditableElement::source_sp_index`.
pub(crate) fn source_nodes(xml: &str) -> Result<Vec<Element>, String> {
    let mut doc = parse_xml_str(xml).map_err(|e| e.to_string())?;
    let sp_tree = sp_tree_mut(&mut doc.root).ok_or_else(|| "p:spTree missing".to_string())?;
    Ok(split_shapes(sp_tree).1)
}

fn rewrite_document(
    doc: &mut Document,
    slide: &EditableSlide,
    next_id: &mut i64,
    pic_rels: &HashMap<String, String>,
    clones: &CloneSources,
) -> Result<(), String> {
    apply_slide_show_flag(&mut doc.root, slide.hidden);
    apply_background(&mut doc.root, slide, pic_rels);
    apply_transition(&mut doc.root, slide);
    let sp_tree = sp_tree_mut(&mut doc.root).ok_or_else(|| "p:spTree missing".to_string())?;
    let (prefix, mut nodes, suffix, wrappers) = split_shapes_wrapped(sp_tree);
    // Group cNvPr stays on the tree so id repair can renumber it.
    sp_tree.children = prefix;
    let mut id_to_node: HashMap<String, usize> = HashMap::new();
    for el in &slide.elements {
        index_source_nodes(el, nodes.len(), &mut id_to_node);
    }

    let mut order: Vec<usize> = Vec::new();
    for el in &slide.elements {
        // A copy keeps its source's XML verbatim, group or not; only the position is the model's.
        if let (true, Some(origin)) = (el.clone_xml, el.clone_origin.as_ref()) {
            let mut shape = clones
                .node(origin)
                .ok_or_else(|| format!("source XML of {} is not available", el.id))?;
            if shape.local == "grpSp" {
                // Its members' edits as well; only the frame when they no longer line up with the source.
                match source_group_xml(&shape, el, pic_rels, true)? {
                    Some(group) => shape = group,
                    None => move_group(&mut shape, el),
                }
            } else {
                if shape.local != "graphicFrame" {
                    ensure_own_xfrm(&mut shape);
                }
                apply_element(&mut shape, el)?;
                retarget_blip(&mut shape, el, pic_rels);
            }
            nodes.push(shape);
            order.push(nodes.len() - 1);
            continue;
        }
        // A group read from the file keeps its authored XML (fills, styles, names, ids, effects of every child); only
        // what the model changed is written into it. Rebuilding it from the model loses all of that.
        if el.type_ == "group" {
            if let Some(idx) = el.source_sp_index.filter(|&i| i < nodes.len()) {
                if nodes[idx].local == "grpSp" {
                    if let Some(group) = source_group_xml(&nodes[idx], el, pic_rels, true)? {
                        nodes[idx] = group;
                        order.push(idx);
                        continue;
                    }
                }
            }
            let id = *next_id;
            *next_id += 1;
            let sources = GroupSources {
                nodes: &nodes,
                id_to_node: &id_to_node,
                pic_rels,
                clones,
            };
            let group = new_group_xml(&sources, el, id, next_id)?;
            nodes.push(group);
            order.push(nodes.len() - 1);
            continue;
        }
        if el.clone_xml {
            if let Some(share) = el.xml_share_of.as_deref() {
                if let Some(&idx) = id_to_node.get(share) {
                    if idx < nodes.len() {
                        let mut shape = nodes[idx].clone();
                        ensure_own_xfrm(&mut shape);
                        apply_element(&mut shape, el)?;
                        retarget_blip(&mut shape, el, pic_rels);
                        nodes.push(shape);
                        order.push(nodes.len() - 1);
                        continue;
                    }
                }
            }
            push_fresh(&mut nodes, &mut order, el, next_id, pic_rels)?;
            continue;
        }
        if let Some(share) = el.xml_share_of.as_deref() {
            let Some(&idx) = id_to_node.get(share) else {
                push_fresh(&mut nodes, &mut order, el, next_id, pic_rels)?;
                continue;
            };
            apply_element(&mut nodes[idx], el)?;
            retarget_blip(&mut nodes[idx], el, pic_rels);
            order.push(idx);
            continue;
        }
        if let Some(idx) = el.source_sp_index {
            // A shape with a source node is never rebuilt: that drops its verbatim XML.
            if idx >= nodes.len() {
                return Err(format!(
                    "shape {} points at source node {idx}, but the slide part has {} shapes",
                    el.id,
                    nodes.len()
                ));
            }
            apply_element(&mut nodes[idx], el)?;
            retarget_blip(&mut nodes[idx], el, pic_rels);
            order.push(idx);
            continue;
        }
        push_fresh(&mut nodes, &mut order, el, next_id, pic_rels)?;
    }

    // Two passes live inside `repair_shape_ids_mut`: a shared rawXml node is one
    // object, so the first renumber updates every alias, and the structural-id
    // gate renumbers that new duplicate again (upstream save of `duplicateShape`).
    // Per top-level shape: its copy group and the cNvPr id of the XML node it was copied from.
    let copy_info: Vec<(Option<u64>, Option<i64>)> = slide
        .elements
        .iter()
        .map(|el| {
            let idx = el
                .source_sp_index
                .or_else(|| {
                    el.xml_share_of
                        .as_deref()
                        .and_then(|s| id_to_node.get(s).copied())
                })
                .filter(|&i| i < nodes.len());
            let src = idx
                .and_then(|i| cnv_pr_ref(&nodes[i]))
                .and_then(|c| attr(c, "id"))
                .and_then(parse_shape_id);
            (el.copy_group, src)
        })
        .collect();
    let mut renames = repair_shape_ids_mut(sp_tree, &mut nodes, &order);

    // The repair above only sees top-level shapes. A duplicated or pasted group copies its
    // children's ids, so walk every nested shape too, then point copied connectors at the copies.
    let mut units: Vec<Element> = order.iter().map(|&idx| nodes[idx].clone()).collect();
    // A scripted `duplicateShape` aliases the source node (upstream `cloneElement` shares `rawXml`);
    // upstream's save leaves that pair on one id and the edit-parity gate pins it, so aliases are
    // left to the top-level repair above. Editor duplicates and pastes clone the node instead.
    let aliased: Vec<bool> = slide
        .elements
        .iter()
        .map(|el| el.xml_share_of.is_some() && !el.clone_xml && el.source_sp_index.is_none())
        .collect();
    dedupe_nested_ids(sp_tree, &mut units, &mut renames, &aliased);
    remap_copied_connectors(&mut units, &renames, &copy_info);
    write_glue(&mut units, &slide.elements);
    // Animations name shapes by their final cNvPr id, so map each element to the id it is written with.
    let targets: HashMap<String, super::animation_xml::Target> = if slide.animations_dirty {
        slide
            .elements
            .iter()
            .zip(&units)
            .filter_map(|(el, unit)| {
                let spid = cnv_pr_ref(unit)
                    .and_then(|c| attr(c, "id"))?
                    .trim()
                    .to_owned();
                let target = super::animation_xml::Target {
                    spid,
                    has_text: unit.local == "sp" && has_child(unit, "txBody", ns::P),
                    picture: unit.local != "sp",
                };
                Some((el.id.clone(), target))
            })
            .collect()
    } else {
        HashMap::new()
    };
    for (unit, el) in units.iter_mut().zip(&slide.elements) {
        wrap_grouped_equations(unit, el);
    }
    // A shape that came out of `mc:AlternateContent` goes back in it; an equation is written in one (#1441).
    let units: Vec<Element> = units
        .into_iter()
        .zip(&order)
        .zip(&slide.elements)
        .map(|((unit, idx), el)| {
            let unit = match el.equation.as_ref().filter(|q| q.dirty) {
                Some(q) => return super::equation_xml::equation_shape(unit, q),
                None => unit,
            };
            match wrappers.get(idx) {
                Some(alt) if el.clone_origin.is_none() => rewrap(unit, alt.clone()),
                _ if el.equation.is_some() => super::equation_xml::wrap_equation_shape(unit, el),
                _ => unit,
            }
        })
        .collect();
    sp_tree
        .children
        .extend(units.into_iter().map(Node::Element));
    sp_tree.children.extend(suffix);
    super::animation_xml::apply_animations(&mut doc.root, slide, &targets);
    Ok(())
}

/// `p:sld/@show`: `0` hides the slide from the show. Only a difference from the part's own value is written, so a
/// slide the user never hid or showed keeps its attribute bytes (`show="1"` stays, an absent one stays absent).
fn apply_slide_show_flag(root: &mut Element, hidden: bool) {
    if root.local != "sld" {
        return;
    }
    let in_file = matches!(attr(root, "show"), Some(v) if matches!(v.trim().to_lowercase().as_str(), "0" | "false"));
    if in_file == hidden {
        return;
    }
    if hidden {
        set_attr(root, "show", "0");
    } else {
        remove_attr(root, "show");
    }
}

/// Format Background (#1429): the slide's own `p:bg` and `@showMasterSp`, written only when the user changed them, so
/// an untouched slide keeps its bytes. `p:bg` is the first child of `p:cSld`.
fn apply_background(root: &mut Element, slide: &EditableSlide, pic_rels: &HashMap<String, String>) {
    if root.local != "sld" {
        return;
    }
    match slide.hide_master_shapes {
        Some(true) => set_attr(root, "showMasterSp", "0"),
        Some(false) => remove_attr(root, "showMasterSp"),
        None => {}
    }
    let Some(background) = &slide.background else {
        return;
    };
    let Some(c_sld) = child_mut(root, "cSld", ns::P) else {
        return;
    };
    c_sld.children.retain(
        |c| !matches!(c, Node::Element(e) if e.local == "bg" && e.ns.as_deref() == Some(ns::P)),
    );
    use crate::edit::host::SlideBackground;
    let fill = match background {
        SlideBackground::Solid(color) => solid_fill_of(color),
        SlideBackground::Gradient { color, preset } => {
            let Some(preset) = crate::edit::effects::gradient_preset(preset) else {
                return;
            };
            let mut base = color_node(color);
            remove_children(&mut base, ns::A, &["tint", "shade", "satMod", "alpha"]);
            gradient_fill_of(&base, preset)
        }
        SlideBackground::Picture(_) => {
            let Some(rel) = pic_rels.get(crate::write::pictures::BACKGROUND_REL_KEY) else {
                return;
            };
            picture_fill_of(rel)
        }
        SlideBackground::Inherit => return,
    };
    let mut bg_pr = elem(ns::P, "bgPr");
    bg_pr.children.push(Node::Element(fill));
    bg_pr.children.push(Node::Element(elem(ns::A, "effectLst")));
    let mut bg = elem(ns::P, "bg");
    bg.children.push(Node::Element(bg_pr));
    c_sld.children.insert(0, Node::Element(bg));
}

const P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";

/// Whether `node` is the slide's transition: `p:transition`, or the `mc:AlternateContent` that holds one.
fn is_transition_node(node: &Node) -> bool {
    let Node::Element(e) = node else {
        return false;
    };
    if e.local == "transition" && e.ns.as_deref() == Some(ns::P) {
        return true;
    }
    e.local == "AlternateContent"
        && e.ns.as_deref() == Some(ns::MC)
        && e.children.iter().any(|b| match b {
            Node::Element(b) => b.children.iter().any(
                |t| matches!(t, Node::Element(t) if t.local == "transition" && t.ns.as_deref() == Some(ns::P)),
            ),
            Node::Text(_) => false,
        })
}

/// The effect element (first child that is not a sound or extension) of the old transition in `branch`
/// (`Choice`, `Fallback`, or `None` for a bare `p:transition`).
fn old_effect(old: &[Element], branch: Option<&str>) -> Option<Element> {
    old.iter().find_map(|node| {
        let t = if node.local == "transition" {
            branch.is_none().then_some(node)?
        } else {
            let b = node.children.iter().find_map(|c| match c {
                Node::Element(b) if Some(b.local.as_str()) == branch => Some(b),
                _ => None,
            })?;
            b.children.iter().find_map(|c| match c {
                Node::Element(t) if t.local == "transition" => Some(t),
                _ => None,
            })?
        };
        t.children.iter().find_map(|c| match c {
            Node::Element(fx) if !matches!(fx.local.as_str(), "sndAc" | "extLst") => {
                Some(fx.clone())
            }
            _ => None,
        })
    })
}

/// Transitions tab (#1431): rewrite the slide's transition from the model when it was edited. PowerPoint's form is
/// written: `mc:AlternateContent` with a `p14:dur` transition for PowerPoint 2010 and later and a plain fallback. An
/// effect the tab offers is written fresh; one it does not (a `p14` effect read from the file) keeps its elements.
fn apply_transition(root: &mut Element, slide: &EditableSlide) {
    if root.local != "sld" || !slide.transition_dirty {
        return;
    }
    let at = root.children.iter().position(is_transition_node);
    let old: Vec<Element> = root
        .children
        .iter()
        .filter(|c| is_transition_node(c))
        .filter_map(|c| match c {
            Node::Element(e) => Some(e.clone()),
            Node::Text(_) => None,
        })
        .collect();
    root.children.retain(|c| !is_transition_node(c));
    let Some(t) = slide.transition.as_ref() else {
        return;
    };
    if t.effect == "none" && t.on_click && t.after_ms.is_none() {
        return;
    }
    let offered = crate::edit::transition::EFFECTS
        .iter()
        .any(|(e, _)| *e == t.effect);
    let fresh = || {
        let mut fx = elem(ns::P, &t.effect);
        if let Some(d) = &t.dir {
            set_attr(&mut fx, "dir", d);
        }
        if let Some(o) = &t.orient {
            set_attr(&mut fx, "orient", o);
        }
        fx
    };
    let (choice_fx, fallback_fx) = if t.effect == "none" {
        (None, None)
    } else if offered {
        (Some(fresh()), Some(fresh()))
    } else {
        let choice = old_effect(&old, Some("Choice")).or_else(|| old_effect(&old, None));
        let fallback = old_effect(&old, Some("Fallback"))
            .or_else(|| old_effect(&old, None))
            .filter(|fx| fx.ns.as_deref() == Some(ns::P))
            .unwrap_or_else(|| elem(ns::P, "fade"));
        (choice, Some(fallback))
    };
    let spd = match t.duration_ms {
        0..=500 => "fast",
        501..=750 => "med",
        _ => "slow",
    };
    let transition = |p14: bool, fx: Option<Element>| {
        let mut tr = elem(ns::P, "transition");
        set_attr(&mut tr, "spd", spd);
        if p14 {
            tr.attrs.push(Attr {
                ns: Some(P14.into()),
                local: "dur".into(),
                value: t.duration_ms.to_string(),
            });
        }
        if !t.on_click {
            set_attr(&mut tr, "advClick", "0");
        }
        if let Some(ms) = t.after_ms {
            set_attr(&mut tr, "advTm", &ms.to_string());
        }
        if let Some(fx) = fx {
            tr.children.push(Node::Element(fx));
        }
        tr
    };
    let mut choice = elem(ns::MC, "Choice");
    set_attr(&mut choice, "Requires", "p14");
    choice
        .children
        .push(Node::Element(transition(true, choice_fx)));
    let mut fallback = elem(ns::MC, "Fallback");
    fallback
        .children
        .push(Node::Element(transition(false, fallback_fx)));
    let mut alt = elem(ns::MC, "AlternateContent");
    alt.children.push(Node::Element(choice));
    alt.children.push(Node::Element(fallback));
    // Schema order: cSld, clrMapOvr, transition, timing, extLst.
    let at = at.unwrap_or_else(|| {
        root.children
            .iter()
            .position(|c| matches!(c, Node::Element(e) if e.ns.as_deref() == Some(ns::P) && matches!(e.local.as_str(), "timing" | "extLst")))
            .unwrap_or(root.children.len())
    });
    root.children.insert(at, Node::Element(alt));
}

/// A `p:grpSp` from the file with the model's edits written into it: the group's own frame (`top` only; a nested group
/// keeps its frame, which is in its parent's child space), each child's text, format, picture and pane properties.
/// Child boxes in the model are in slide space while the file's are in the group's child space, so a child's
/// `a:xfrm` is left as authored. `None` when the children no longer line up with the source (rebuild instead).
fn source_group_xml(
    node: &Element,
    el: &EditableElement,
    pic_rels: &HashMap<String, String>,
    top: bool,
) -> Result<Option<Element>, String> {
    let mut grp = node.clone();
    let kids: Vec<usize> = grp
        .children
        .iter()
        .enumerate()
        .filter(|(_, c)| matches!(c, Node::Element(e) if is_shape(e)))
        .map(|(i, _)| i)
        .collect();
    // Members line up by their place in the file, so one that was deleted leaves the others as they were.
    let mut places = Vec::with_capacity(el.children.len());
    for (k, child) in el.children.iter().enumerate() {
        let slot = match child.group_slot {
            Some((slot, of)) if of == kids.len() => slot,
            None if el.children.len() == kids.len() => k,
            _ => return Ok(None),
        };
        if slot >= kids.len() || places.last().is_some_and(|&last| last >= slot) {
            return Ok(None);
        }
        places.push(slot);
    }
    for (&slot, child) in places.iter().zip(&el.children) {
        let at = kids[slot];
        let Node::Element(shape) = &grp.children[at] else {
            continue;
        };
        let replaced = if shape.local == "grpSp" {
            if child.type_ != "group" {
                return Ok(None);
            }
            match source_group_xml(shape, child, pic_rels, false)? {
                Some(g) => g,
                None => return Ok(None),
            }
        } else {
            let mut shape = shape.clone();
            apply_keeping_frame(&mut shape, child)?;
            retarget_blip(&mut shape, child, pic_rels);
            shape
        };
        grp.children[at] = Node::Element(replaced);
    }
    for (slot, &at) in kids.iter().enumerate().rev() {
        if !places.contains(&slot) {
            grp.children.remove(at);
        }
    }
    if top {
        set_group_frame(&mut grp, el);
    }
    apply_alt_text(&mut grp, el);
    apply_pane_props(&mut grp, el);
    Ok(Some(grp))
}

/// [`apply_element`] with the shape's authored frame (`a:xfrm` in `p:spPr`, or `p:xfrm` on a frame) put back after.
fn apply_keeping_frame(shape: &mut Element, el: &EditableElement) -> Result<(), String> {
    let holder_is_sppr = shape.local != "graphicFrame";
    let take = |shape: &mut Element| -> Option<(usize, Node)> {
        let holder = if holder_is_sppr {
            child_mut(shape, "spPr", ns::P)?
        } else {
            shape
        };
        let xfrm_ns = if holder_is_sppr { ns::A } else { ns::P };
        let at = child_index(holder, "xfrm", xfrm_ns)?;
        Some((at, holder.children.remove(at)))
    };
    let saved = take(shape);
    let mut el = el.clone();
    el.geometry_dirty = false;
    el.inherit_geometry = false;
    let result = apply_element(shape, &el);
    if let Some((at, xfrm)) = saved {
        let holder = if holder_is_sppr {
            child_mut(shape, "spPr", ns::P)
        } else {
            Some(&mut *shape)
        };
        if let Some(holder) = holder {
            if holder_is_sppr {
                // apply_element may have added an empty a:xfrm; the authored one wins.
                if let Some(i) = child_index(holder, "xfrm", ns::A) {
                    holder.children.remove(i);
                }
            }
            let at = at.min(holder.children.len());
            holder.children.insert(at, xfrm);
        }
    }
    result
}

/// The group's own `a:off` / `a:ext` (and rotation, flips) from the model, written only when they changed. `chOff` and
/// `chExt` stay, so a resized group scales its children as PowerPoint does.
fn set_group_frame(group: &mut Element, el: &EditableElement) {
    let Some(xfrm) = child_mut(group, "grpSpPr", ns::P).and_then(|p| child_mut(p, "xfrm", ns::A))
    else {
        return;
    };
    let emu = EMU_PER_PIXEL as f64;
    let x = resolve_xfrm_emu(el.x, el.x_emu, emu);
    let y = resolve_xfrm_emu(el.y, el.y_emu, emu);
    let cx = resolve_xfrm_emu(el.width, el.width_emu, emu);
    let cy = resolve_xfrm_emu(el.height, el.height_emu, emu);
    let rot = (el.rotation * 60_000.0).round() as i64;
    if axis_is(xfrm, "off", "x", x)
        && axis_is(xfrm, "off", "y", y)
        && axis_is(xfrm, "ext", "cx", cx)
        && axis_is(xfrm, "ext", "cy", cy)
        && rot_is(xfrm, rot)
        && flip_is(xfrm, "flipH", el.flip_horizontal)
        && flip_is(xfrm, "flipV", el.flip_vertical)
    {
        return;
    }
    set_axis(xfrm, "off", "x", x);
    set_axis(xfrm, "off", "y", y);
    if cx > 0 && cy > 0 {
        set_axis(xfrm, "ext", "cx", cx);
        set_axis(xfrm, "ext", "cy", cy);
    }
    if rot == 0 {
        remove_attr(xfrm, "rot");
    } else {
        set_attr(xfrm, "rot", &rot.to_string());
    }
    set_flip(xfrm, "flipH", el.flip_horizontal);
    set_flip(xfrm, "flipV", el.flip_vertical);
}

/// Point a cloned `p:grpSp` at the model's position; its children stay as authored.
fn move_group(group: &mut Element, el: &EditableElement) {
    let emu = EMU_PER_PIXEL as f64;
    let x = resolve_xfrm_emu(el.x, el.x_emu, emu);
    let y = resolve_xfrm_emu(el.y, el.y_emu, emu);
    if let Some(xfrm) = child_mut(group, "grpSpPr", ns::P).and_then(|p| child_mut(p, "xfrm", ns::A))
    {
        set_axis(xfrm, "off", "x", x);
        set_axis(xfrm, "off", "y", y);
    }
}

fn index_source_nodes(el: &EditableElement, nodes_len: usize, map: &mut HashMap<String, usize>) {
    if let Some(idx) = el.source_sp_index {
        if idx < nodes_len {
            map.insert(el.id.clone(), idx);
        }
    }
    for child in &el.children {
        index_source_nodes(child, nodes_len, map);
    }
}

/// `p:grpSp` for a grouped shape. Child coordinates are group-local: `chOff` is
/// the origin and `chExt` matches the group box, which is how `group_elements` stores them.
fn new_group_xml(
    sources: &GroupSources<'_>,
    el: &EditableElement,
    id: i64,
    next_id: &mut i64,
) -> Result<Element, String> {
    let emu = EMU_PER_PIXEL as f64;
    let x = resolve_xfrm_emu(el.x, el.x_emu, emu);
    let y = resolve_xfrm_emu(el.y, el.y_emu, emu);
    let cx = resolve_xfrm_emu(el.width, el.width_emu, emu).max(0);
    let cy = resolve_xfrm_emu(el.height, el.height_emu, emu).max(0);

    let mut c_nv_pr = elem(ns::P, "cNvPr");
    set_attr(&mut c_nv_pr, "id", &id.to_string());
    set_attr(&mut c_nv_pr, "name", &format!("Group {id}"));
    let mut nv = elem(ns::P, "nvGrpSpPr");
    nv.children.push(Node::Element(c_nv_pr));
    nv.children.push(Node::Element(elem(ns::P, "cNvGrpSpPr")));
    nv.children.push(Node::Element(elem(ns::P, "nvPr")));

    let mut off = elem(ns::A, "off");
    set_attr(&mut off, "x", &x.to_string());
    set_attr(&mut off, "y", &y.to_string());
    let mut ext = elem(ns::A, "ext");
    set_attr(&mut ext, "cx", &cx.to_string());
    set_attr(&mut ext, "cy", &cy.to_string());
    let mut ch_off = elem(ns::A, "chOff");
    set_attr(&mut ch_off, "x", "0");
    set_attr(&mut ch_off, "y", "0");
    let mut ch_ext = elem(ns::A, "chExt");
    set_attr(&mut ch_ext, "cx", &cx.to_string());
    set_attr(&mut ch_ext, "cy", &cy.to_string());
    let mut xfrm = elem(ns::A, "xfrm");
    xfrm.children.push(Node::Element(off));
    xfrm.children.push(Node::Element(ext));
    xfrm.children.push(Node::Element(ch_off));
    xfrm.children.push(Node::Element(ch_ext));
    let mut grp_sp_pr = elem(ns::P, "grpSpPr");
    grp_sp_pr.children.push(Node::Element(xfrm));

    let mut grp = elem(ns::P, "grpSp");
    grp.children.push(Node::Element(nv));
    grp.children.push(Node::Element(grp_sp_pr));
    for child in &el.children {
        grp.children
            .push(Node::Element(grouped_child(sources, child, next_id)?));
    }
    Ok(grp)
}

/// Where the members of a group made this session come from.
struct GroupSources<'a> {
    nodes: &'a [Element],
    id_to_node: &'a HashMap<String, usize>,
    pic_rels: &'a HashMap<String, String>,
    clones: &'a CloneSources,
}

fn grouped_child(
    sources: &GroupSources<'_>,
    child: &EditableElement,
    next_id: &mut i64,
) -> Result<Element, String> {
    let GroupSources {
        nodes,
        id_to_node,
        pic_rels,
        clones,
    } = *sources;
    // A copy, or a shape taken out of a group from the file: its source XML, wherever that is.
    if let (true, Some(origin)) = (child.clone_xml, child.clone_origin.as_ref()) {
        if let Some(mut shape) = clones.node(origin) {
            if shape.local != "grpSp" {
                if shape.local != "graphicFrame" {
                    ensure_own_xfrm(&mut shape);
                }
                apply_element(&mut shape, child)?;
                retarget_blip(&mut shape, child, pic_rels);
                return Ok(shape);
            }
            if let Some(group) = source_group_xml(&shape, child, pic_rels, true)? {
                return Ok(group);
            }
        }
    }
    if child.type_ == "group" {
        // A group from the file grouped again keeps its XML; its frame takes the model's (group-local) box.
        if let Some(idx) = child.source_sp_index.filter(|&i| i < nodes.len()) {
            if nodes[idx].local == "grpSp" {
                if let Some(group) = source_group_xml(&nodes[idx], child, pic_rels, true)? {
                    return Ok(group);
                }
            }
        }
        let id = *next_id;
        *next_id += 1;
        return new_group_xml(sources, child, id, next_id);
    }
    let idx = child.source_sp_index.or_else(|| {
        child
            .xml_share_of
            .as_deref()
            .and_then(|share| id_to_node.get(share).copied())
    });
    if let Some(idx) = idx {
        if idx < nodes.len() && nodes[idx].local != "grpSp" {
            let mut shape = nodes[idx].clone();
            apply_element(&mut shape, child)?;
            retarget_blip(&mut shape, child, pic_rels);
            return Ok(shape);
        }
    }
    fresh_shape(child, next_id, pic_rels)
}

/// The shapes of a `p:grpSp`, in order.
pub(super) fn group_shapes(group: &Element) -> Vec<&Element> {
    group
        .children
        .iter()
        .filter_map(|c| match c {
            Node::Element(e) if is_shape(e) => Some(e),
            _ => None,
        })
        .collect()
}

const FILLS: &[&str] = &["noFill", "solidFill", "gradFill", "blipFill", "pattFill"];

/// The fill a group gives its `a:grpFill` members.
pub(super) fn group_fill(group: &Element) -> Option<Element> {
    let props = child_ref(group, "grpSpPr", ns::P)?;
    FILLS
        .iter()
        .find_map(|f| child_ref(props, f, ns::A))
        .cloned()
}

/// A shape that leaves its group keeps the fill the group gave it.
pub(super) fn take_group_fill(shape: &mut Element, fill: Option<Element>) {
    let Some(sp_pr) = child_mut(shape, "spPr", ns::P) else {
        return;
    };
    if let (Some(at), Some(fill)) = (child_index(sp_pr, "grpFill", ns::A), fill) {
        sp_pr.children[at] = Node::Element(fill);
    }
}

/// An equation inserted this session that was grouped before its save is written in `mc:AlternateContent` there too.
fn wrap_grouped_equations(unit: &mut Element, el: &EditableElement) {
    if unit.local != "grpSp" || el.children.is_empty() {
        return;
    }
    let slots: Vec<usize> = unit
        .children
        .iter()
        .enumerate()
        .filter(|(_, c)| matches!(c, Node::Element(e) if is_shape(e)))
        .map(|(i, _)| i)
        .collect();
    if slots.len() != el.children.len() {
        return;
    }
    for (at, child) in slots.into_iter().zip(&el.children) {
        let Node::Element(shape) = &mut unit.children[at] else {
            continue;
        };
        if child.children.is_empty() {
            if child.equation.is_none() {
                continue;
            }
            let own = std::mem::replace(shape, elem(ns::P, "sp"));
            *shape = match child.equation.as_ref().filter(|q| q.dirty) {
                Some(q) => super::equation_xml::equation_shape(own, q),
                None => super::equation_xml::wrap_equation_shape(own, child),
            };
        } else {
            wrap_grouped_equations(shape, child);
        }
    }
}

/// A shape made this session, with every property the editor set on it.
fn fresh_shape(
    el: &EditableElement,
    next_id: &mut i64,
    pic_rels: &HashMap<String, String>,
) -> Result<Element, String> {
    let id = *next_id;
    *next_id += 1;
    let el = &without_baseline(el);
    let mut shape = new_shape_xml(el, id, pic_rels)?;
    apply_element(&mut shape, el)?;
    retarget_blip(&mut shape, el, pic_rels);
    Ok(shape)
}

fn push_fresh(
    nodes: &mut Vec<Element>,
    order: &mut Vec<usize>,
    el: &EditableElement,
    next_id: &mut i64,
    pic_rels: &HashMap<String, String>,
) -> Result<(), String> {
    nodes.push(fresh_shape(el, next_id, pic_rels)?);
    order.push(nodes.len() - 1);
    Ok(())
}

fn sp_tree_mut(root: &mut Element) -> Option<&mut Element> {
    // A layout's shapes are copied too (Header & Footer, #1428).
    let sld = if root.local == "sld" || root.local == "sldLayout" {
        root
    } else {
        child_mut(root, "sld", ns::P)?
    };
    let c_sld = child_mut(sld, "cSld", ns::P)?;
    child_mut(c_sld, "spTree", ns::P)
}

/// Split spTree children into non-shapes before the first shape, shape elements,
/// and non-shapes that followed (for example `p:extLst`).
fn split_shapes(sp_tree: &mut Element) -> (Vec<Node>, Vec<Element>, Vec<Node>) {
    let (prefix, nodes, suffix, _) = split_shapes_wrapped(sp_tree);
    (prefix, nodes, suffix)
}

/// [`split_shapes`], also giving the `mc:AlternateContent` each shape came out of, by its index in the shapes.
///
/// PowerPoint saves a shape that needs a newer feature (an equation, `a14:m`) inside `mc:AlternateContent`: the
/// Choice holds the shape, the Fallback a copy older apps show. The reader takes the branch out (see
/// `slide::unwrap_alternate_content_deep`), so the shape is one of the slide's elements and its `source_sp_index`
/// counts it. The writer takes the same branch out here, so the indexes agree, and [`rewrap`] puts it back.
fn split_shapes_wrapped(
    sp_tree: &mut Element,
) -> (Vec<Node>, Vec<Element>, Vec<Node>, HashMap<usize, Element>) {
    let mut prefix = Vec::new();
    let mut nodes = Vec::new();
    let mut suffix = Vec::new();
    let mut wrappers = HashMap::new();
    let mut seen_shape = false;
    for child in std::mem::take(&mut sp_tree.children) {
        match child {
            Node::Element(el) if is_shape(&el) => {
                seen_shape = true;
                nodes.push(el);
            }
            Node::Element(el) if !alternate_shapes(&el).is_empty() => {
                seen_shape = true;
                let shapes = alternate_shapes(&el);
                if shapes.len() == 1 {
                    nodes.push(shapes[0].clone());
                    wrappers.insert(nodes.len() - 1, el);
                } else {
                    // Several shapes in one branch: they stay, without the wrapper.
                    nodes.extend(shapes.into_iter().cloned());
                }
            }
            other if seen_shape => suffix.push(other),
            other => prefix.push(other),
        }
    }
    (prefix, nodes, suffix, wrappers)
}

fn is_alternate_content(el: &Element) -> bool {
    el.ns.as_deref() == Some(ns::MC) && el.local == "AlternateContent"
}

/// The branch of an `mc:AlternateContent` the reader takes: the Fallback that holds an OLE object (its Choice has
/// only a VML copy), else the first Choice, else the Fallback.
fn read_branch_index(alt: &Element) -> Option<usize> {
    let branches: Vec<(usize, &Element)> = alt
        .children
        .iter()
        .enumerate()
        .filter_map(|(i, c)| match c {
            Node::Element(e) if e.ns.as_deref() == Some(ns::MC) => Some((i, e)),
            _ => None,
        })
        .collect();
    let fallback_ole = branches
        .iter()
        .find(|(_, b)| b.local == "Fallback" && contains_local(b, "oleObj"));
    fallback_ole
        .or_else(|| branches.iter().find(|(_, b)| b.local == "Choice"))
        .or_else(|| branches.iter().find(|(_, b)| b.local == "Fallback"))
        .map(|(i, _)| *i)
}

fn contains_local(el: &Element, local: &str) -> bool {
    let mut stack = vec![el];
    while let Some(e) = stack.pop() {
        if e.local == local {
            return true;
        }
        stack.extend(e.children.iter().filter_map(|c| match c {
            Node::Element(c) => Some(c),
            _ => None,
        }));
    }
    false
}

/// The shapes in the branch of a top-level `mc:AlternateContent` the reader takes (empty when it is not one, or its
/// branch holds no shape).
fn alternate_shapes(el: &Element) -> Vec<&Element> {
    if !is_alternate_content(el) {
        return Vec::new();
    }
    let Some(Node::Element(branch)) = read_branch_index(el).and_then(|i| el.children.get(i)) else {
        return Vec::new();
    };
    branch
        .children
        .iter()
        .filter_map(|c| match c {
            Node::Element(e) if is_shape(e) => Some(e),
            _ => None,
        })
        .collect()
}

/// `shape` (as saved, the model's edits in it) put back in the `mc:AlternateContent` it came out of. The other
/// branch's copy, when it is one shape, takes the same id and position, so an older app shows it where the shape is.
fn rewrap(shape: Element, mut alt: Element) -> Element {
    let Some(read) = read_branch_index(&alt) else {
        return shape;
    };
    let id = cnv_pr_ref(&shape)
        .and_then(|c| attr(c, "id"))
        .map(str::to_owned);
    let xfrm = child_ref(&shape, "spPr", ns::P)
        .or_else(|| child_ref(&shape, "grpSpPr", ns::P))
        .and_then(|sp_pr| child_ref(sp_pr, "xfrm", ns::A))
        .cloned();
    let mut shape = Some(shape);
    for (i, child) in alt.children.iter_mut().enumerate() {
        let Node::Element(branch) = child else {
            continue;
        };
        if branch.ns.as_deref() != Some(ns::MC) {
            continue;
        }
        let slots: Vec<usize> = branch
            .children
            .iter()
            .enumerate()
            .filter_map(|(k, c)| matches!(c, Node::Element(e) if is_shape(e)).then_some(k))
            .collect();
        if i == read {
            if let (Some(&k), Some(s)) = (slots.first(), shape.take()) {
                branch.children[k] = Node::Element(s);
            }
        } else if let [k] = slots.as_slice() {
            if let Node::Element(other) = &mut branch.children[*k] {
                if let (Some(id), Some(c)) = (id.as_deref(), cnv_pr_mut(other)) {
                    set_attr(c, "id", id);
                }
                if let Some(xfrm) = &xfrm {
                    if let Some(sp_pr) = child_mut(other, "spPr", ns::P) {
                        if let Some(old) = sp_pr.children.iter_mut().find(
                            |c| matches!(c, Node::Element(e) if e.ns.as_deref() == Some(ns::A) && e.local == "xfrm"),
                        ) {
                            *old = Node::Element(xfrm.clone());
                        }
                    }
                }
            }
        }
    }
    alt
}

fn is_shape(el: &Element) -> bool {
    el.ns.as_deref() == Some(ns::P) && SHAPE_LOCALS.contains(&el.local.as_str())
}

fn apply_element(shape: &mut Element, el: &EditableElement) -> Result<(), String> {
    // First-paragraph properties as authored in the node: only what the model changed is written,
    // so an untouched `a:pPr` keeps its children, order and values.
    let para_before = ParaProps::of_node(shape);
    let segments_before = node_segments(shape);
    if let Some(ph) = el.ph_retype.as_ref() {
        retarget_placeholder(shape, ph);
    }
    apply_xfrm(shape, el);
    apply_aspect_lock(shape, el);
    // A picture fill is written with its relationship, in `retarget_blip`.
    // The fill Office's own shape style already gives is not repeated on the shape.
    let styled_fill = el.office_style
        && el.fill_mode.as_deref() == Some("solid")
        && el.fill_color.as_deref() == Some(crate::edit::shapes::OFFICE_SHAPE_FILL);
    if let Some(mode) = el
        .fill_mode
        .as_deref()
        .filter(|m| *m != "picture" && !styled_fill)
    {
        apply_fill(shape, mode, el.fill_color.as_deref());
    }
    if el.stroke_color.is_some() || el.stroke_width.is_some() || el.stroke_dash.is_some() {
        apply_line(
            shape,
            el.stroke_color.as_deref(),
            el.stroke_width,
            el.stroke_dash.as_deref(),
        );
    }
    apply_line_ends(shape, el.head_end.as_ref(), el.tail_end.as_ref());
    if let Some(name) = el.fill_gradient.as_deref() {
        apply_gradient(shape, name);
    }
    if let Some(t) = el.fill_transparency {
        apply_fill_transparency(shape, t);
    }
    if let Some(t) = el.line_transparency {
        apply_line_transparency(shape, t);
    }
    if let Some(effects) = el.effects.as_ref() {
        apply_effects(shape, effects);
    }
    if let Some(name) = el.shadow.as_deref() {
        apply_shadow(shape, name);
    }
    // An equation's text body is the equation: the save writes it from the model's linear text when it changed
    // (`equation_xml`), never as runs.
    if el.equation.is_some() {
        apply_shape_geometry(shape, el);
        apply_alt_text(shape, el);
        apply_shape_link(shape, el);
        apply_pane_props(shape, el);
        return Ok(());
    }
    // Text and run properties are rewritten only when the edit changed them; an untouched
    // run keeps its `a:rPr` and `a:t` bytes.
    // `text` is the loader's summary, where a paragraph break and an `a:br` both read `\n`; the typed text tells them apart.
    // Paragraphs moved past each other (Alt+Shift+Up / Down) are written anew even when they read the same.
    let moved = el.para_src.windows(2).any(|w| w[0] > w[1]);
    let text_changed = el.text.is_some()
        && (moved
            || el.text != el.orig_text
            || el.orig_stored_text.as_ref().is_some_and(|orig| {
                *orig != crate::edit::shapes::stored_text_of(&el.text_segments)
            }));
    // A shape with no package baseline (pasted, duplicated or inserted) is written whole, so the
    // typeface its runs carry goes with the style: the shape-level style does not hold it.
    let mut style = el.text_style.clone();
    if el.orig_text_style.is_none() {
        if let Some(style) = style.as_mut().filter(|s| s.typeface.is_none()) {
            style.typeface = el
                .text_segments
                .iter()
                .filter(|seg| !is_separator(seg))
                .find_map(|seg| seg.typeface.clone());
        }
    }
    // The AutoFit choice is the shape's (`apply_body_props`), not its runs'.
    let of_runs = |style: &Option<TextStyleSnap>| {
        style.clone().map(|s| TextStyleSnap {
            auto_fit: None,
            auto_fit_mode: None,
            fit_scale: None,
            ..s
        })
    };
    let style_changed = of_runs(&style) != of_runs(&el.orig_text_style);
    let authored = style.as_ref().is_some_and(style_authored);
    // Style first: a paragraph the text edit adds copies the first run's `a:rPr`. A shape
    // that had no run yet gets its style once the text has created one.
    let mut styled = false;
    if style_changed && authored {
        if let Some(style) = style.as_ref() {
            styled = style_first_run(shape, style, el.orig_text_style.as_ref());
        }
    }
    if text_changed {
        write_text(shape, el)?;
        if !styled && style_changed && authored {
            if let Some(style) = style.as_ref() {
                style_first_run(shape, style, el.orig_text_style.as_ref());
            }
        }
    }
    // A format on part of a run split it in two (the text is the same, the runs are not): the paragraph is
    // rebuilt from its segments, each new run starting from the `a:rPr` of the run it was cut from, and the
    // style the model gives it is then written on top.
    if !text_changed && run_count(&segments_before) != run_count(&el.text_segments) {
        write_text(shape, el)?;
        let rebuilt = node_segments(shape);
        // A list marker is a segment of the model but never a run of the file.
        let wanted = el
            .text_segments
            .iter()
            .filter(|s| !s.is_list_marker)
            .count();
        if rebuilt.len() != wanted {
            return Err(format!(
                "shape {}: {} runs were written for {} text segments, so their formatting cannot be placed",
                el.id,
                rebuilt.len(),
                wanted
            ));
        }
        apply_run_styles(shape, el, &rebuilt);
    } else if moved {
        // Each run is where the text writer put it, not where it was in the file.
        let rebuilt = node_segments(shape);
        apply_run_styles(shape, el, &rebuilt);
    } else {
        apply_run_styles(shape, el, &segments_before);
    }
    apply_end_mark_styles(shape, el);
    let now = ParaProps::of_segments(&el.text_segments);
    if !apply_paragraph_bullets(shape, el) && now.bullet != para_before.bullet {
        apply_paragraph_bullet(shape, el);
    }
    if now.indent != para_before.indent {
        apply_paragraph_indent(shape, el);
    }
    apply_later_paragraph_indents(shape, el);
    // Spacing is compared with the node as the text write left it, not with the file as opened: an earlier edit of the
    // same save may have added paragraphs, and every one the model gives a value must carry it.
    if now.spacing.iter().any(Option::is_some) {
        apply_paragraph_spacing(shape, &ParaProps::of_node(shape).spacing, &now.spacing)?;
    }
    apply_paragraph_spaces(shape, el)?;
    apply_paragraph_levels(shape, el);
    apply_paragraph_aligns(shape, el)?;
    apply_painted_paragraphs(shape, el)?;
    apply_text_effects(shape, el);
    apply_body_props(shape, el)?;
    apply_crop(shape, el);
    apply_picture_adjust(shape, el);
    apply_shape_geometry(shape, el);
    apply_alt_text(shape, el);
    apply_shape_link(shape, el);
    apply_pane_props(shape, el);
    apply_table(shape, el)?;
    apply_table_look(shape, el);
    Ok(())
}

/// Thousandths of a percent, as `a:srcRect` counts.
fn crop_units(v: f64) -> i64 {
    (v * 100_000.0).round() as i64
}

/// A picture's crop (#1424) as `p:blipFill/a:srcRect`, written only when an edit changed it. A side with no crop has no
/// attribute; no crop at all leaves an empty `a:srcRect`, as PowerPoint writes it.
/// Change Shape (#1430): a loaded `p:sp` whose preset changed gets `a:prstGeom prst=` the new preset with an empty
/// `a:avLst` (the old shape's adjustments do not fit the new one), in place of its `a:prstGeom` or `a:custGeom`.
/// Text, fill, outline and the frame stay as they are.
fn apply_shape_geometry(shape: &mut Element, el: &EditableElement) {
    let (Some(orig), Some(prst)) = (el.orig_shape_type.as_deref(), el.shape_type.as_deref()) else {
        return;
    };
    if orig == prst || prst.is_empty() || shape.local != "sp" {
        return;
    }
    let sp_pr = ensure_child(shape, "spPr", ns::P);
    let at = sp_pr.children.iter().position(|c| {
        matches!(c, Node::Element(e) if e.ns.as_deref() == Some(ns::A) && matches!(e.local.as_str(), "prstGeom" | "custGeom"))
    });
    let mut geom = elem(ns::A, "prstGeom");
    set_attr(&mut geom, "prst", prst);
    geom.children.push(Node::Element(elem(ns::A, "avLst")));
    match at {
        Some(i) => sp_pr.children[i] = Node::Element(geom),
        None => {
            // After a:xfrm, before any fill or line (schema order).
            let after = sp_pr
                .children
                .iter()
                .position(|c| matches!(c, Node::Element(e) if e.ns.as_deref() == Some(ns::A) && e.local == "xfrm"))
                .map_or(0, |i| i + 1);
            sp_pr.children.insert(after, Node::Element(geom));
        }
    }
}

/// Picture Format > Adjust on `p:blipFill/a:blip`, written only when an edit changed it.
fn apply_picture_adjust(shape: &mut Element, el: &EditableElement) {
    if el.picture_adjust == el.orig_picture_adjust || shape.local != "pic" {
        return;
    }
    let Some(blip) = child_mut(shape, "blipFill", ns::P).and_then(|f| child_mut(f, "blip", ns::A))
    else {
        return;
    };
    el.picture_adjust.unwrap_or_default().write(blip);
}

fn apply_crop(shape: &mut Element, el: &EditableElement) {
    let units = |c: Option<[f64; 4]>| c.unwrap_or_default().map(crop_units);
    if units(el.crop) == units(el.orig_crop) || shape.local != "pic" {
        return;
    }
    let Some(fill) = child_mut(shape, "blipFill", ns::P) else {
        return;
    };
    if child_index(fill, "srcRect", ns::A).is_none() {
        let at = child_index(fill, "blip", ns::A).map_or(0, |i| i + 1);
        fill.children
            .insert(at, Node::Element(elem(ns::A, "srcRect")));
    }
    let Some(rect) = child_mut(fill, "srcRect", ns::A) else {
        return;
    };
    for (name, v) in ["l", "t", "r", "b"].into_iter().zip(units(el.crop)) {
        if v == 0 {
            remove_attr(rect, name);
        } else {
            set_attr(rect, name, &v.to_string());
        }
    }
}

/// Alt Text (#1424) as `p:cNvPr/@descr`, written only when an edit changed it; empty text removes it.
fn apply_alt_text(shape: &mut Element, el: &EditableElement) {
    let Some(text) = el.alt_text.as_deref() else {
        return;
    };
    if el.alt_text == el.orig_alt_text {
        return;
    }
    let nv = match shape.local.as_str() {
        "sp" => "nvSpPr",
        "pic" => "nvPicPr",
        "cxnSp" => "nvCxnSpPr",
        "graphicFrame" => "nvGraphicFramePr",
        "grpSp" => "nvGrpSpPr",
        _ => return,
    };
    let Some(c_nv) = child_mut(shape, nv, ns::P).and_then(|n| child_mut(n, "cNvPr", ns::P)) else {
        return;
    };
    if text.is_empty() {
        remove_attr(c_nv, "descr");
    } else {
        set_attr(c_nv, "descr", text);
    }
}

/// Selection Pane: Hide / Show (`p:cNvPr/@hidden`) and rename (`p:cNvPr/@name`), each only when it changed.
fn apply_pane_props(shape: &mut Element, el: &EditableElement) {
    let renamed = el
        .name
        .as_deref()
        .filter(|n| !n.is_empty() && el.name != el.orig_name);
    if el.hidden == el.orig_hidden && renamed.is_none() {
        return;
    }
    let nv = match shape.local.as_str() {
        "sp" => "nvSpPr",
        "pic" => "nvPicPr",
        "cxnSp" => "nvCxnSpPr",
        "graphicFrame" => "nvGraphicFramePr",
        "grpSp" => "nvGrpSpPr",
        _ => return,
    };
    let Some(c_nv) = child_mut(shape, nv, ns::P).and_then(|n| child_mut(n, "cNvPr", ns::P)) else {
        return;
    };
    if el.hidden != el.orig_hidden {
        if el.hidden {
            set_attr(c_nv, "hidden", "1");
        } else {
            remove_attr(c_nv, "hidden");
        }
    }
    if let Some(name) = renamed {
        set_attr(c_nv, "name", name);
    }
}

/// Insert > Link on a whole shape (#558): `p:cNvPr/a:hlinkClick`, first among cNvPr's children, naming the slide rel
/// `add_link_rels` writes for the address; `""` removes it.
fn apply_shape_link(shape: &mut Element, el: &EditableElement) {
    let Some(url) = el.shape_link.as_deref() else {
        return;
    };
    let nv = match shape.local.as_str() {
        "sp" => "nvSpPr",
        "pic" => "nvPicPr",
        "cxnSp" => "nvCxnSpPr",
        "graphicFrame" => "nvGraphicFramePr",
        "grpSp" => "nvGrpSpPr",
        _ => return,
    };
    let Some(c_nv) = child_mut(shape, nv, ns::P).and_then(|n| child_mut(n, "cNvPr", ns::P)) else {
        return;
    };
    remove_children(c_nv, ns::A, &["hlinkClick"]);
    if !url.is_empty() {
        c_nv.children.insert(0, Node::Element(link_click(url)));
    }
}

/// The `a:hlinkClick` of a link to `url`. One to the next, previous, first or last slide has an action and no target.
fn link_click(url: &str) -> Element {
    use crate::edit::slide_link::{action_of, SLIDE_JUMP};
    let action = action_of(url);
    let mut link = elem(ns::A, "hlinkClick");
    link.attrs.push(Attr {
        ns: Some(ns::R.into()),
        local: "id".to_owned(),
        value: match action.as_deref() {
            None | Some(SLIDE_JUMP) => link_rel_id(url),
            Some(_) => String::new(),
        },
    });
    if let Some(action) = action {
        set_attr(&mut link, "action", &action);
    }
    link
}

/// Change Picture (#1424): a picture loaded from the file whose image was replaced points its `a:blip` at the new
/// image's relationship.
fn retarget_blip(shape: &mut Element, el: &EditableElement, pic_rels: &HashMap<String, String>) {
    // A changed chart whose part another chart shows too gets a part of its own (`charts_xml`).
    if el.file_chart.is_some() && shape.local == "graphicFrame" {
        if let Some(rel) = pic_rels.get(&el.id) {
            retarget_chart(shape, rel);
        }
        return;
    }
    if el.image.is_some() && shape.local == "sp" && el.fill_mode.as_deref() == Some("picture") {
        if let Some(rel) = pic_rels.get(&el.id) {
            apply_picture_fill(shape, rel);
        }
        return;
    }
    if el.image.is_none() || shape.local != "pic" {
        return;
    }
    let Some(rel) = pic_rels.get(&el.id) else {
        return;
    };
    let Some(blip) = child_mut(shape, "blipFill", ns::P).and_then(|f| child_mut(f, "blip", ns::A))
    else {
        return;
    };
    match blip
        .attrs
        .iter_mut()
        .find(|a| a.local == "embed" && a.ns.as_deref() == Some(ns::R))
    {
        Some(a) => a.value = rel.clone(),
        None => blip.attrs.push(Attr {
            ns: Some(ns::R.into()),
            local: "embed".to_owned(),
            value: rel.clone(),
        }),
    }
}

/// Point the frame's `c:chart` at another chart part.
fn retarget_chart(el: &mut Element, rel: &str) {
    if el.local == "chart" {
        if let Some(id) = el
            .attrs
            .iter_mut()
            .find(|a| a.local == "id" && a.ns.as_deref() == Some(ns::R))
        {
            id.value = rel.to_owned();
        }
        return;
    }
    for child in &mut el.children {
        if let Node::Element(child) = child {
            retarget_chart(child, rel);
        }
    }
}

/// Shape Fill > Picture (#1285): `a:blipFill` naming the image by `rel`, stretched to the shape, in place of any other
/// fill, as PowerPoint writes it.
fn apply_picture_fill(shape: &mut Element, rel: &str) {
    let sp_pr = ensure_child(shape, "spPr", ns::P);
    remove_children(
        sp_pr,
        ns::A,
        &[
            "solidFill",
            "noFill",
            "gradFill",
            "pattFill",
            "blipFill",
            "grpFill",
        ],
    );
    insert_before_line(sp_pr, picture_fill_of(rel));
}

/// `a:blipFill` naming the image part `rel`, stretched to fill the shape or the slide.
fn picture_fill_of(rel: &str) -> Element {
    let mut fill = elem(ns::A, "blipFill");
    set_attr(&mut fill, "dpi", "0");
    set_attr(&mut fill, "rotWithShape", "1");
    let mut blip = elem(ns::A, "blip");
    blip.attrs.push(Attr {
        ns: Some(ns::R.into()),
        local: "embed".to_owned(),
        value: rel.to_owned(),
    });
    fill.children.push(Node::Element(blip));
    fill.children.push(Node::Element(elem(ns::A, "srcRect")));
    let mut stretch = elem(ns::A, "stretch");
    stretch
        .children
        .push(Node::Element(elem(ns::A, "fillRect")));
    fill.children.push(Node::Element(stretch));
    fill
}

/// Write the `a:bodyPr` settings an edit changed (#1423): Align Text (`@anchor`), Text Direction (`@vert`), Wrap text in
/// shape (`@wrap`), the internal margins (`@lIns` ..), Columns (`@numCol`, `@spcCol`) and the AutoFit choice (`a:noAutofit` / `a:normAutofit` /
/// `a:spAutoFit`). A setting the edit did not touch keeps its bytes; one set back to `None` is removed so the shape
/// inherits again.
fn apply_body_props(shape: &mut Element, el: &EditableElement) -> Result<(), String> {
    let (now, was) = (&el.body, &el.orig_body);
    let fit_now = el
        .text_style
        .as_ref()
        .and_then(|s| s.auto_fit_mode.as_deref());
    let fit_was = el
        .orig_text_style
        .as_ref()
        .and_then(|s| s.auto_fit_mode.as_deref());
    let scale =
        |s: &Option<crate::edit::shapes::TextStyleSnap>| s.as_ref().and_then(|s| s.fit_scale);
    let (scale_now, scale_was) = (scale(&el.text_style), scale(&el.orig_text_style));
    if now == was && fit_now == fit_was && scale_now == scale_was {
        return Ok(());
    }
    ensure_text_body(shape, el)?;
    let tx = child_mut(shape, "txBody", ns::P).ok_or("txBody")?;
    if child_index(tx, "bodyPr", ns::A).is_none() {
        tx.children.insert(0, Node::Element(elem(ns::A, "bodyPr")));
    }
    let body = child_mut(tx, "bodyPr", ns::A).ok_or("bodyPr")?;
    let wrap = |w: &Option<bool>| w.map(|on| if on { "square" } else { "none" }.to_owned());
    let emu = |v: &Option<i64>| v.map(|n| n.to_string());
    let count = |v: &Option<u32>| v.map(|n| n.to_string());
    let pairs: [(&str, Option<String>, Option<String>); 9] = [
        ("anchor", now.anchor.clone(), was.anchor.clone()),
        ("vert", now.vert.clone(), was.vert.clone()),
        ("wrap", wrap(&now.wrap), wrap(&was.wrap)),
        ("lIns", emu(&now.inset_left), emu(&was.inset_left)),
        ("tIns", emu(&now.inset_top), emu(&was.inset_top)),
        ("rIns", emu(&now.inset_right), emu(&was.inset_right)),
        ("bIns", emu(&now.inset_bottom), emu(&was.inset_bottom)),
        ("numCol", count(&now.columns), count(&was.columns)),
        ("spcCol", emu(&now.column_gap), emu(&was.column_gap)),
    ];
    for (name, want, had) in pairs {
        if want == had {
            continue;
        }
        match want {
            Some(v) => set_attr(body, name, &v),
            None => remove_attr(body, name),
        }
    }
    if fit_now != fit_was || scale_now != scale_was {
        remove_children(body, ns::A, &["noAutofit", "normAutofit", "spAutoFit"]);
        let node = match fit_now {
            Some("none") => Some("noAutofit"),
            Some("normal") => Some("normAutofit"),
            Some("shrink") => Some("spAutoFit"),
            _ => None,
        };
        if let Some(local) = node {
            // The AutoFit choice follows `a:prstTxWarp` and comes before `a:scene3d`, `a:sp3d`, `a:flatTx` and `a:extLst`.
            let at = child_index(body, "prstTxWarp", ns::A).map_or(0, |i| i + 1);
            let mut choice = elem(ns::A, local);
            if let Some((font, line)) = scale_now.filter(|_| local == "normAutofit") {
                set_attr(&mut choice, "fontScale", &font.to_string());
                if line > 0 {
                    set_attr(&mut choice, "lnSpcReduction", &line.to_string());
                }
            }
            body.children.insert(at, Node::Element(choice));
        }
    }
    Ok(())
}

/// How many runs a list of segments holds: text, line breaks and fields, not the paragraph separators or the empty
/// placeholder of an empty paragraph.
fn run_count(segments: &[crate::edit::shapes::TextSegmentSnap]) -> usize {
    segments
        .iter()
        .filter(|s| {
            !is_separator(s)
                && !s.is_list_marker
                && (s.is_line_break || s.field.is_some() || !s.text.is_empty())
        })
        .count()
}

/// Each paragraph's alignment (`a:pPr/@algn`). Only a paragraph whose alignment differs from the file's is written, so
/// Center on the second paragraph does not touch the first.
fn apply_paragraph_aligns(shape: &mut Element, el: &EditableElement) -> Result<(), String> {
    let mut wanted: Vec<Option<&'static str>> = vec![None];
    let mut at_start = true;
    for seg in &el.text_segments {
        if is_separator(seg) {
            wanted.push(None);
            at_start = true;
        } else if at_start {
            if let Some(last) = wanted.last_mut() {
                *last = match seg.align.as_deref() {
                    None => None,
                    Some(align) => Some(ooxml_algn_token(align).ok_or_else(|| {
                        format!("shape {}: `{align}` is not a paragraph alignment", el.id)
                    })?),
                };
            }
            at_start = false;
        }
    }
    if wanted.iter().all(Option::is_none) {
        return Ok(());
    }
    let Some(tx) = child_mut(shape, "txBody", ns::P) else {
        return Err(format!(
            "shape {}: paragraph alignment was set but the shape has no p:txBody to write it to",
            el.id
        ));
    };
    let paras: Vec<&mut Element> = tx
        .children
        .iter_mut()
        .filter_map(|n| match n {
            Node::Element(p) if is_a(p, "p") => Some(p),
            _ => None,
        })
        .collect();
    if paras.len() != wanted.len() {
        return Err(format!(
            "shape {}: the model has {} paragraphs but the file has {}, so their alignment cannot be placed",
            el.id,
            wanted.len(),
            paras.len()
        ));
    }
    for (p, want) in paras.into_iter().zip(wanted) {
        let Some(want) = want else { continue };
        let have = child_ref(p, "pPr", ns::A).and_then(|pp| attr(pp, "algn"));
        if have == Some(want) {
            continue;
        }
        if child_index(p, "pPr", ns::A).is_none() {
            p.children.insert(0, Node::Element(elem(ns::A, "pPr")));
        }
        if let Some(p_pr) = child_mut(p, "pPr", ns::A) {
            set_attr(p_pr, "algn", want);
        }
    }
    Ok(())
}

/// Each paragraph's list level (`a:pPr/@lvl`). Only a paragraph whose level differs from the file's is written. As in
/// PowerPoint, the level then sets the indent (from the shape's or placeholder's list style), so an explicit `marL` /
/// `indent` on that paragraph, which would fight it, is dropped, except the hanging indent of a text box's own list,
/// which moved with the level in the model; level 0 removes the attribute.
fn apply_paragraph_levels(shape: &mut Element, el: &EditableElement) {
    let hangs = crate::edit::text::hanging_paragraphs(el);
    let mut wanted: Vec<Option<u8>> = vec![None];
    let mut at_start = true;
    for seg in &el.text_segments {
        if is_separator(seg) {
            wanted.push(None);
            at_start = true;
        } else if at_start {
            if let Some(last) = wanted.last_mut() {
                *last = seg.level;
            }
            at_start = false;
        }
    }
    let Some(tx) = child_mut(shape, "txBody", ns::P) else {
        return;
    };
    let paras: Vec<&mut Element> = tx
        .children
        .iter_mut()
        .filter_map(|n| match n {
            Node::Element(p) if is_a(p, "p") => Some(p),
            _ => None,
        })
        .collect();
    if paras.len() != wanted.len() {
        return;
    }
    for (n, (p, want)) in paras.into_iter().zip(wanted).enumerate() {
        let Some(want) = want else { continue };
        let have = child_ref(p, "pPr", ns::A)
            .and_then(|pp| attr(pp, "lvl"))
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(0);
        if want == have {
            continue;
        }
        if child_index(p, "pPr", ns::A).is_none() {
            p.children.insert(0, Node::Element(elem(ns::A, "pPr")));
        }
        if let Some(p_pr) = child_mut(p, "pPr", ns::A) {
            if want == 0 {
                remove_attr(p_pr, "lvl");
            } else {
                set_attr(p_pr, "lvl", &want.to_string());
            }
            if !hangs.get(n).copied().unwrap_or(false) {
                remove_attr(p_pr, "marL");
                remove_attr(p_pr, "indent");
            }
        }
    }
}

/// Another layout was applied (#1172): point the shape's `p:ph` at the placeholder of the new layout it matched.
fn retarget_placeholder(shape: &mut Element, ph: &crate::edit::host::PlaceholderSnap) {
    for node in &mut shape.children {
        let Node::Element(nv) = node else { continue };
        if !nv.local.starts_with("nv") {
            continue;
        }
        let Some(nv_pr) = child_mut(nv, "nvPr", ns::P) else {
            continue;
        };
        let Some(ph_el) = child_mut(nv_pr, "ph", ns::P) else {
            continue;
        };
        set_attr(ph_el, "type", &ph.type_);
        match ph.idx.as_deref() {
            Some(idx) => set_attr(ph_el, "idx", idx),
            None => remove_attr(ph_el, "idx"),
        }
        return;
    }
}

/// Write `a:off` / `a:ext` with [`resolve_xfrm_emu`]. An explicit geometry edit
/// materializes a missing transform; unrelated edits preserve inherited geometry.
fn apply_xfrm(shape: &mut Element, el: &EditableElement) {
    // A table or chart frame keeps its transform as `p:xfrm` with no `p:spPr`: a move, or a table whose rows or
    // columns were resized, writes its offset and size there (frames take no rotation or flip).
    if shape.local == "graphicFrame" {
        let Some(xfrm) = child_mut(shape, "xfrm", ns::P) else {
            return;
        };
        let emu = EMU_PER_PIXEL as f64;
        let x = resolve_xfrm_emu(el.x, el.x_emu, emu);
        let y = resolve_xfrm_emu(el.y, el.y_emu, emu);
        let cx = resolve_xfrm_emu(el.width, el.width_emu, emu);
        let cy = resolve_xfrm_emu(el.height, el.height_emu, emu);
        if !(axis_is(xfrm, "off", "x", x)
            && axis_is(xfrm, "off", "y", y)
            && axis_is(xfrm, "ext", "cx", cx)
            && axis_is(xfrm, "ext", "cy", cy))
        {
            set_axis(xfrm, "off", "x", x);
            set_axis(xfrm, "off", "y", y);
            set_axis(xfrm, "ext", "cx", cx);
            set_axis(xfrm, "ext", "cy", cy);
        }
        return;
    }
    let Some(sp_pr) = child_mut(shape, "spPr", ns::P) else {
        return;
    };
    if el.inherit_geometry {
        // A layout was applied: the placeholder takes the layout's position and size.
        if let Some(at) = child_index(sp_pr, "xfrm", ns::A) {
            sp_pr.children.remove(at);
        }
        return;
    }
    if child_index(sp_pr, "xfrm", ns::A).is_none() {
        if !el.geometry_dirty {
            return;
        }
        let mut xfrm_el = elem(ns::A, "xfrm");
        xfrm_el.children.push(Node::Element(elem(ns::A, "off")));
        xfrm_el.children.push(Node::Element(elem(ns::A, "ext")));
        sp_pr.children.insert(0, Node::Element(xfrm_el));
    }
    let Some(xfrm) = child_mut(sp_pr, "xfrm", ns::A) else {
        return;
    };
    let emu = EMU_PER_PIXEL as f64;
    let x = resolve_xfrm_emu(el.x, el.x_emu, emu);
    let y = resolve_xfrm_emu(el.y, el.y_emu, emu);
    let cx = resolve_xfrm_emu(el.width, el.width_emu, emu);
    let cy = resolve_xfrm_emu(el.height, el.height_emu, emu);
    let rot = (el.rotation * 60_000.0).round() as i64;
    if axis_is(xfrm, "off", "x", x)
        && axis_is(xfrm, "off", "y", y)
        && axis_is(xfrm, "ext", "cx", cx)
        && axis_is(xfrm, "ext", "cy", cy)
        && rot_is(xfrm, rot)
        && flip_is(xfrm, "flipH", el.flip_horizontal)
        && flip_is(xfrm, "flipV", el.flip_vertical)
    {
        return;
    }
    set_axis(xfrm, "off", "x", x);
    set_axis(xfrm, "off", "y", y);
    set_axis(xfrm, "ext", "cx", cx);
    set_axis(xfrm, "ext", "cy", cy);
    set_attr(xfrm, "rot", &rot.to_string());
    set_flip(xfrm, "flipH", el.flip_horizontal);
    set_flip(xfrm, "flipV", el.flip_vertical);
}

/// `noChangeAspect` on the shape's locks element (`a:spLocks` under `p:cNvSpPr`, `a:picLocks`, `a:cxnSpLocks`,
/// `a:graphicFrameLocks`), as PowerPoint writes Lock aspect ratio. Only a difference from the node is written, so an
/// untouched shape keeps its bytes. Locked is `1`. Unlocked removes the attribute, except on a picture, where an absent
/// attribute reads as locked in the editor, so it is written as `0`.
fn apply_aspect_lock(shape: &mut Element, el: &EditableElement) {
    let Some(want) = el.lock_aspect else {
        return;
    };
    let (nv, c_nv, locks) = match shape.local.as_str() {
        "sp" => ("nvSpPr", "cNvSpPr", "spLocks"),
        "pic" => ("nvPicPr", "cNvPicPr", "picLocks"),
        "cxnSp" => ("nvCxnSpPr", "cNvCxnSpPr", "cxnSpLocks"),
        "graphicFrame" => ("nvGraphicFramePr", "cNvGraphicFramePr", "graphicFrameLocks"),
        _ => return,
    };
    let is_picture = shape.local == "pic";
    let Some(c_nv_el) = child_mut(shape, nv, ns::P).and_then(|n| child_mut(n, c_nv, ns::P)) else {
        return;
    };
    let have = child_ref(c_nv_el, locks, ns::A)
        .and_then(|l| attr(l, "noChangeAspect"))
        .map(str::to_owned);
    let have_on = matches!(have.as_deref(), Some("1") | Some("true"));
    let have_off = matches!(have.as_deref(), Some("0") | Some("false"));
    if want == have_on && (want || have_off || (have.is_none() && !is_picture)) {
        return;
    }
    if child_index(c_nv_el, locks, ns::A).is_none() {
        c_nv_el
            .children
            .insert(0, Node::Element(elem(ns::A, locks)));
    }
    let Some(lock_el) = child_mut(c_nv_el, locks, ns::A) else {
        return;
    };
    if want {
        set_attr(lock_el, "noChangeAspect", "1");
    } else if is_picture {
        set_attr(lock_el, "noChangeAspect", "0");
    } else {
        remove_attr(lock_el, "noChangeAspect");
    }
}

/// Whether `a:xfrm/@flipH` or `@flipV` reads as `want` (`1` and `true` are set; absent or `0` is not).
fn flip_is(xfrm: &Element, name: &str, want: bool) -> bool {
    let set = matches!(attr(xfrm, name), Some("1") | Some("true"));
    set == want
}

/// Write a flip attribute only when it is on; an unflipped frame carries none, as PowerPoint writes it.
fn set_flip(xfrm: &mut Element, name: &str, on: bool) {
    if on {
        set_attr(xfrm, name, "1");
    } else if attr(xfrm, name).is_some() {
        remove_attr(xfrm, name);
    }
}

fn axis_is(xfrm: &Element, child: &str, attr_name: &str, want: i64) -> bool {
    child_ref(xfrm, child, ns::A)
        .and_then(|el| attr(el, attr_name))
        .and_then(|v| v.parse::<i64>().ok())
        == Some(want)
}

fn set_axis(xfrm: &mut Element, child: &str, attr_name: &str, value: i64) {
    let node = ensure_child(xfrm, child, ns::A);
    set_attr(node, attr_name, &value.to_string());
}

fn rot_is(xfrm: &Element, rot: i64) -> bool {
    match attr(xfrm, "rot") {
        None => rot == 0,
        Some(v) => v == rot.to_string(),
    }
}

fn apply_fill(shape: &mut Element, mode: &str, color: Option<&str>) {
    let sp_pr = ensure_child(shape, "spPr", ns::P);
    remove_children(
        sp_pr,
        ns::A,
        &[
            "solidFill",
            "noFill",
            "gradFill",
            "pattFill",
            "blipFill",
            "grpFill",
        ],
    );
    let node = if mode == "none" {
        elem(ns::A, "noFill")
    } else {
        let mut fill = elem(ns::A, "solidFill");
        let clr = color.map_or_else(|| elem(ns::A, "srgbClr"), color_node);
        fill.children.push(Node::Element(clr));
        fill
    };
    insert_before_line(sp_pr, node);
}

/// Shape Fill > Transparency: `a:alpha` on the colour of the shape's solid fill. A shape filled only by its style gets
/// a solid fill of the style's colour first, so the transparency has a colour to sit on, as PowerPoint does.
fn apply_fill_transparency(shape: &mut Element, transparency: u8) {
    let style_colour = child_ref(shape, "style", ns::P)
        .and_then(|st| child_ref(st, "fillRef", ns::A))
        .and_then(|r| {
            r.children.iter().find_map(|c| match c {
                Node::Element(e) if e.ns.as_deref() == Some(ns::A) => Some(e.clone()),
                _ => None,
            })
        });
    let sp_pr = ensure_child(shape, "spPr", ns::P);
    // A gradient takes the transparency on every stop.
    if let Some(grad) = child_mut(sp_pr, "gradFill", ns::A) {
        if let Some(lst) = child_mut(grad, "gsLst", ns::A) {
            for gs in lst.children.iter_mut() {
                if let Node::Element(gs) = gs {
                    if let Some(colour) = first_element_mut(gs) {
                        set_alpha(colour, transparency);
                    }
                }
            }
        }
        return;
    }
    if child_index(sp_pr, "solidFill", ns::A).is_none() {
        let has_other = ["noFill", "gradFill", "pattFill", "blipFill", "grpFill"]
            .iter()
            .any(|k| child_index(sp_pr, k, ns::A).is_some());
        let Some(colour) = style_colour.filter(|_| !has_other) else {
            return;
        };
        let mut fill = elem(ns::A, "solidFill");
        fill.children.push(Node::Element(colour));
        insert_before_line(sp_pr, fill);
    }
    let Some(fill) = child_mut(sp_pr, "solidFill", ns::A) else {
        return;
    };
    let Some(colour) = fill.children.iter_mut().find_map(|c| match c {
        Node::Element(e) if e.ns.as_deref() == Some(ns::A) => Some(e),
        _ => None,
    }) else {
        return;
    };
    set_alpha(colour, transparency);
}

/// Format Shape > Line > Transparency: `a:alpha` on the colour of the shape's solid line. A line that only the shape's
/// style draws gets a solid fill of the style's colour first; one with no line at all is left without.
fn apply_line_transparency(shape: &mut Element, transparency: u8) {
    let style_colour = child_ref(shape, "style", ns::P)
        .and_then(|st| child_ref(st, "lnRef", ns::A))
        .filter(|r| attr(r, "idx") != Some("0"))
        .and_then(|r| {
            r.children.iter().find_map(|c| match c {
                Node::Element(e) if e.ns.as_deref() == Some(ns::A) => Some(e.clone()),
                _ => None,
            })
        });
    let own = child_ref(shape, "spPr", ns::P).is_some_and(|p| child_ref(p, "ln", ns::A).is_some());
    if !own && style_colour.is_none() {
        return;
    }
    let Some(ln) = ensure_ln(shape) else {
        return;
    };
    let filled = ["noFill", "solidFill", "gradFill", "pattFill"]
        .iter()
        .any(|k| child_index(ln, k, ns::A).is_some());
    if !filled {
        let Some(colour) = style_colour else {
            return;
        };
        let mut fill = elem(ns::A, "solidFill");
        fill.children.push(Node::Element(colour));
        ln.children.insert(0, Node::Element(fill));
    }
    if let Some(colour) = child_mut(ln, "solidFill", ns::A).and_then(first_element_mut) {
        set_alpha(colour, transparency);
    }
}

/// The first element child of `el` (a fill's or a stop's colour).
fn first_element_mut(el: &mut Element) -> Option<&mut Element> {
    el.children.iter_mut().find_map(|c| match c {
        Node::Element(e) if e.ns.as_deref() == Some(ns::A) => Some(e),
        _ => None,
    })
}

/// Replace `colour`'s `a:alpha` with the opacity for `transparency` percent (none at 0%).
fn set_alpha(colour: &mut Element, transparency: u8) {
    remove_children(colour, ns::A, &["alpha"]);
    if transparency > 0 {
        let mut alpha = elem(ns::A, "alpha");
        let opacity = (100 - i64::from(transparency.min(100))) * 1000;
        set_attr(&mut alpha, "val", &opacity.to_string());
        colour.children.push(Node::Element(alpha));
    }
}

/// Shape Fill > Gradient: a light or dark variation of the shape's fill colour (its solid fill, the first stop of a
/// gradient it has, or its style's fill), written as PowerPoint writes the preset; `none` turns a gradient back into a
/// solid fill of its colour. A shape with no colour to vary, such as one with No Fill, is left as it is.
fn apply_gradient(shape: &mut Element, name: &str) {
    let preset = crate::edit::effects::gradient_preset(name);
    if preset.is_none() && name != "none" {
        return;
    }
    let style_colour = child_ref(shape, "style", ns::P)
        .and_then(|st| child_ref(st, "fillRef", ns::A))
        .and_then(|r| {
            r.children.iter().find_map(|c| match c {
                Node::Element(e) if e.ns.as_deref() == Some(ns::A) => Some(e.clone()),
                _ => None,
            })
        });
    let sp_pr = ensure_child(shape, "spPr", ns::P);
    let own = child_mut(sp_pr, "solidFill", ns::A)
        .and_then(|f| first_element_mut(f).map(|e| e.clone()))
        .or_else(|| {
            child_mut(sp_pr, "gradFill", ns::A)
                .and_then(|g| child_mut(g, "gsLst", ns::A))
                .and_then(|l| {
                    l.children.iter_mut().find_map(|c| match c {
                        Node::Element(gs) => first_element_mut(gs).map(|e| e.clone()),
                        _ => None,
                    })
                })
        });
    // No Gradient on a shape without one changes nothing.
    if preset.is_none() && child_index(sp_pr, "gradFill", ns::A).is_none() {
        return;
    }
    let has_none = child_index(sp_pr, "noFill", ns::A).is_some();
    let Some(mut base) = own.or(if has_none { None } else { style_colour }) else {
        return;
    };
    // The variation's own transforms replace those of an earlier gradient; alpha is put back by Transparency.
    remove_children(&mut base, ns::A, &["tint", "shade", "satMod", "alpha"]);
    remove_children(
        sp_pr,
        ns::A,
        &[
            "solidFill",
            "noFill",
            "gradFill",
            "pattFill",
            "blipFill",
            "grpFill",
        ],
    );
    let Some(preset) = preset else {
        let mut fill = elem(ns::A, "solidFill");
        fill.children.push(Node::Element(base));
        insert_before_line(sp_pr, fill);
        return;
    };
    insert_before_line(sp_pr, gradient_fill_of(&base, preset));
}

/// `a:gradFill` for a Gradient variation of `base` (a colour element with no tint, shade, satMod or alpha).
fn gradient_fill_of(base: &Element, preset: crate::edit::effects::GradientPreset) -> Element {
    let mut grad = elem(ns::A, "gradFill");
    set_attr(&mut grad, "flip", "none");
    set_attr(&mut grad, "rotWithShape", "1");
    let mut lst = elem(ns::A, "gsLst");
    for (pos, op, val, sat) in crate::edit::effects::gradient_stops(preset.dark) {
        let mut gs = elem(ns::A, "gs");
        set_attr(&mut gs, "pos", &pos.to_string());
        let mut colour = base.clone();
        for (local, v) in [(op, val), ("satMod", sat)] {
            let mut t = elem(ns::A, local);
            set_attr(&mut t, "val", &v.to_string());
            colour.children.push(Node::Element(t));
        }
        gs.children.push(Node::Element(colour));
        lst.children.push(Node::Element(gs));
    }
    grad.children.push(Node::Element(lst));
    match preset.angle {
        Some(ang) => {
            let mut lin = elem(ns::A, "lin");
            set_attr(&mut lin, "ang", &ang.to_string());
            set_attr(&mut lin, "scaled", "1");
            grad.children.push(Node::Element(lin));
        }
        None => {
            let mut path = elem(ns::A, "path");
            set_attr(&mut path, "path", "circle");
            let mut rect = elem(ns::A, "fillToRect");
            for side in ["l", "t", "r", "b"] {
                set_attr(&mut rect, side, "50000");
            }
            path.children.push(Node::Element(rect));
            grad.children.push(Node::Element(path));
        }
    }
    grad.children.push(Node::Element(elem(ns::A, "tileRect")));
    grad
}

/// Format Painter: the shape's own `a:effectLst` becomes the painted one, or goes and the theme effects the source's
/// `a:effectRef` names (or none) show.
fn apply_effects(shape: &mut Element, effects: &EffectsSnap) {
    match effects {
        EffectsSnap::Theme(reference) => set_effect_ref(shape, reference.to_element()),
        EffectsSnap::Absent if has_child(shape, "style", ns::P) => {
            let mut none = elem(ns::A, "effectRef");
            set_attr(&mut none, "idx", "0");
            set_effect_ref(shape, none);
        }
        _ => {}
    }
    let list = match effects {
        EffectsSnap::Set(list) => Some(list.to_element()),
        EffectsSnap::Absent | EffectsSnap::Theme(_) => None,
        EffectsSnap::Unsupported => return,
    };
    if list.is_none() && child_ref(shape, "spPr", ns::P).is_none() {
        return;
    }
    let sp_pr = ensure_child(shape, "spPr", ns::P);
    remove_children(sp_pr, ns::A, &["effectLst", "effectDag"]);
    let Some(list) = list else {
        return;
    };
    let at = sp_pr
        .children
        .iter()
        .position(|c| {
            matches!(c, Node::Element(e) if e.ns.as_deref() == Some(ns::A)
                && matches!(e.local.as_str(), "scene3d" | "sp3d" | "extLst"))
        })
        .unwrap_or(sp_pr.children.len());
    sp_pr.children.insert(at, Node::Element(list));
}

/// Point the shape's `p:style` at the theme effects `reference` names. A shape without a style gets one that names
/// nothing else, so its fill, outline and text stay as they are.
fn set_effect_ref(shape: &mut Element, reference: Element) {
    if !has_child(shape, "style", ns::P) {
        let named = |name: &str, idx: &str| {
            let mut el = elem(ns::A, name);
            set_attr(&mut el, "idx", idx);
            Node::Element(el)
        };
        let mut style = elem(ns::P, "style");
        style.children = vec![
            named("lnRef", "0"),
            named("fillRef", "0"),
            named("effectRef", "0"),
            named("fontRef", "minor"),
        ];
        let at = child_index(shape, "spPr", ns::P).map_or(shape.children.len(), |i| i + 1);
        shape.children.insert(at, Node::Element(style));
    }
    if let Some(style) = child_mut(shape, "style", ns::P) {
        match child_index(style, "effectRef", ns::A) {
            Some(i) => style.children[i] = Node::Element(reference),
            None => style.children.push(Node::Element(reference)),
        }
    }
}

/// Shape Effects > Shadow: replace the shadow in the shape's `a:effectLst` (other effects such as glow stay), or for
/// `none` leave the list without one. An empty list is kept, since it is what turns off a shadow the style gives.
fn apply_shadow(shape: &mut Element, name: &str) {
    let spec = crate::edit::effects::shadow_spec(name);
    let sp_pr = ensure_child(shape, "spPr", ns::P);
    if let Some(at) = child_index(sp_pr, "effectDag", ns::A) {
        sp_pr.children.remove(at);
    }
    if child_index(sp_pr, "effectLst", ns::A).is_none() {
        let at = sp_pr
            .children
            .iter()
            .position(|c| match c {
                Node::Element(el) => {
                    el.ns.as_deref() == Some(ns::A)
                        && matches!(el.local.as_str(), "scene3d" | "sp3d" | "extLst")
                }
                _ => false,
            })
            .unwrap_or(sp_pr.children.len());
        sp_pr
            .children
            .insert(at, Node::Element(elem(ns::A, "effectLst")));
    }
    let Some(lst) = child_mut(sp_pr, "effectLst", ns::A) else {
        return;
    };
    remove_children(lst, ns::A, &["outerShdw", "innerShdw", "prstShdw"]);
    let Some(p) = spec else {
        return;
    };
    let shdw = shadow_element(&p);
    // CT_EffectList order: blur, fillOverlay, glow, innerShdw, outerShdw, prstShdw, reflection, softEdge.
    let rank = |local: &str| match local {
        "blur" => 0,
        "fillOverlay" => 1,
        "glow" => 2,
        "innerShdw" => 3,
        "outerShdw" => 4,
        "prstShdw" => 5,
        "reflection" => 6,
        "softEdge" => 7,
        _ => 8,
    };
    let mine = rank(&shdw.local);
    let at = lst
        .children
        .iter()
        .position(|c| matches!(c, Node::Element(e) if rank(&e.local) > mine))
        .unwrap_or(lst.children.len());
    lst.children.insert(at, Node::Element(shdw));
}

/// The `a:outerShdw` / `a:innerShdw` of a shadow: in black unless a colour was picked for it.
fn shadow_element(p: &crate::edit::effects::ShadowSpec) -> Element {
    let mut shdw = elem(ns::A, if p.outer { "outerShdw" } else { "innerShdw" });
    set_attr(&mut shdw, "blurRad", &p.blur.to_string());
    set_attr(&mut shdw, "dist", &p.dist.to_string());
    set_attr(&mut shdw, "dir", &p.dir.to_string());
    if p.outer {
        if p.size != 100000 {
            set_attr(&mut shdw, "sx", &p.size.to_string());
            set_attr(&mut shdw, "sy", &p.size.to_string());
        }
        set_attr(&mut shdw, "algn", p.algn);
        set_attr(&mut shdw, "rotWithShape", "0");
    }
    let mut clr = match p.color.as_deref() {
        Some(colour) => color_node(colour),
        None => {
            let mut black = elem(ns::A, "prstClr");
            set_attr(&mut black, "val", "black");
            black
        }
    };
    let mut alpha = elem(ns::A, "alpha");
    set_attr(&mut alpha, "val", &p.alpha.to_string());
    clr.children.push(Node::Element(alpha));
    shdw.children.push(Node::Element(clr));
    shdw
}

/// The `a:ln` and `a:effectLst` of the WordArt outline and shadow an edit set on the shape's whole text.
pub(crate) fn text_effect_elements(el: &EditableElement) -> (Option<Element>, Option<Element>) {
    let outline = el.text_outline.as_deref().map(|o| {
        let mut ln = elem(ns::A, "ln");
        match o.split_once(':') {
            Some((w, colour)) if o != "none" => {
                set_attr(&mut ln, "w", w);
                ln.children.push(Node::Element(solid_fill_of(colour)));
            }
            _ => ln.children.push(Node::Element(elem(ns::A, "noFill"))),
        }
        ln
    });
    let shadow = el.text_shadow.as_deref().map(|name| {
        let mut lst = elem(ns::A, "effectLst");
        if let Some(p) = crate::edit::effects::shadow_spec(name) {
            lst.children.push(Node::Element(shadow_element(&p)));
        }
        lst
    });
    (outline, shadow)
}

/// WordArt Styles (#1434): the text outline (`a:ln` first in `a:rPr`) and text shadow (`a:effectLst` after the fill) on
/// every run, field and paragraph end of the shape's text, so text typed later takes them too.
fn apply_text_effects(shape: &mut Element, el: &EditableElement) {
    if el.text_outline.is_none() && el.text_shadow.is_none() {
        return;
    }
    let Some(body) = child_mut(shape, "txBody", ns::P) else {
        return;
    };
    let (outline, shadow) = text_effect_elements(el);
    for para in body.children.iter_mut() {
        let Node::Element(para) = para else { continue };
        if para.local != "p" || para.ns.as_deref() != Some(ns::A) {
            continue;
        }
        for child in para.children.iter_mut() {
            let Node::Element(run) = child else { continue };
            if run.ns.as_deref() != Some(ns::A) {
                continue;
            }
            let props = match run.local.as_str() {
                "r" | "fld" => {
                    if child_index(run, "rPr", ns::A).is_none() {
                        let mut rpr = elem(ns::A, "rPr");
                        set_attr(&mut rpr, "lang", "en-US");
                        set_attr(&mut rpr, "dirty", "0");
                        run.children.insert(0, Node::Element(rpr));
                    }
                    child_mut(run, "rPr", ns::A)
                }
                "endParaRPr" => Some(run),
                _ => None,
            };
            let Some(rpr) = props else { continue };
            if let Some(ln) = &outline {
                remove_children(rpr, ns::A, &["ln"]);
                rpr.children.insert(0, Node::Element(ln.clone()));
            }
            if let Some(lst) = &shadow {
                remove_children(rpr, ns::A, &["effectLst", "effectDag"]);
                // CT_TextCharacterProperties: ln, a fill, then the effects.
                let at = rpr
                    .children
                    .iter()
                    .position(|c| {
                        matches!(c, Node::Element(e) if e.ns.as_deref() == Some(ns::A)
                            && !matches!(e.local.as_str(), "ln" | "noFill" | "solidFill" | "gradFill" | "blipFill" | "pattFill" | "grpFill"))
                    })
                    .unwrap_or(rpr.children.len());
                rpr.children.insert(at, Node::Element(lst.clone()));
            }
        }
    }
}

/// `a:srgbClr` for a plain hex colour, or `a:schemeClr` with its `a:lumMod` / `a:lumOff` children for a theme colour
/// (see `edit::color`): a theme choice is saved the way PowerPoint writes it, not flattened to RGB.
fn color_node(color: &str) -> Element {
    if let Some((name, lum_mod, lum_off)) = crate::edit::color::scheme_parts(color) {
        let mut clr = elem(ns::A, "schemeClr");
        set_attr(&mut clr, "val", name);
        for (local, v) in [("lumMod", lum_mod), ("lumOff", lum_off)] {
            if let Some(v) = v {
                let mut m = elem(ns::A, local);
                set_attr(&mut m, "val", &v.to_string());
                clr.children.push(Node::Element(m));
            }
        }
        return clr;
    }
    let mut clr = elem(ns::A, "srgbClr");
    set_attr(&mut clr, "val", &hex_val(color));
    clr
}

pub(super) fn solid_fill_of(color: &str) -> Element {
    let mut fill = elem(ns::A, "solidFill");
    fill.children.push(Node::Element(color_node(color)));
    fill
}

/// The shape's own `a:ln`, added in schema order (before effects and the extension list) when it has none.
fn ensure_ln(shape: &mut Element) -> Option<&mut Element> {
    let sp_pr = ensure_child(shape, "spPr", ns::P);
    if child_index(sp_pr, "ln", ns::A).is_none() {
        let at = sp_pr
            .children
            .iter()
            .position(|c| match c {
                Node::Element(el) => {
                    el.ns.as_deref() == Some(ns::A)
                        && matches!(
                            el.local.as_str(),
                            "effectLst" | "effectDag" | "scene3d" | "sp3d" | "extLst"
                        )
                }
                _ => false,
            })
            .unwrap_or(sp_pr.children.len());
        sp_pr.children.insert(at, Node::Element(elem(ns::A, "ln")));
    }
    child_mut(sp_pr, "ln", ns::A)
}

/// Write the arrowheads the model carries onto the shape's `a:ln`: `a:headEnd` then `a:tailEnd`, after the dash and join
/// and before any extension list. An end the file already has keeps its position and any attribute the edit did not set.
fn apply_line_ends(shape: &mut Element, head: Option<&LineEnd>, tail: Option<&LineEnd>) {
    if head.is_none() && tail.is_none() {
        return;
    }
    let Some(ln) = ensure_ln(shape) else {
        return;
    };
    for (local, end, before) in [
        ("headEnd", head, &["tailEnd", "extLst"][..]),
        ("tailEnd", tail, &["extLst"][..]),
    ] {
        let Some(end) = end else { continue };
        if child_index(ln, local, ns::A).is_none() {
            let at = ln
                .children
                .iter()
                .position(|c| match c {
                    Node::Element(el) => {
                        el.ns.as_deref() == Some(ns::A) && before.contains(&el.local.as_str())
                    }
                    _ => false,
                })
                .unwrap_or(ln.children.len());
            ln.children.insert(at, Node::Element(elem(ns::A, local)));
        }
        let Some(node) = child_mut(ln, local, ns::A) else {
            continue;
        };
        for (name, value) in [
            ("type", end.type_.as_deref()),
            ("w", end.w.as_deref()),
            ("len", end.len.as_deref()),
        ] {
            if let Some(value) = value {
                set_attr(node, name, value);
            }
        }
    }
}

/// Write the outline the model carries onto the shape's own `a:ln`, keeping what the edit did not touch (cap, join,
/// arrowheads, an authored width when only the colour changed). `NO_LINE` is `a:noFill`; the dash `solid` removes
/// the authored `a:prstDash` (a solid line is the default).
/// Whether a child of `a:ln` says how the line is filled.
fn is_line_fill(node: &Node) -> bool {
    matches!(node, Node::Element(e) if e.ns.as_deref() == Some(ns::A)
        && matches!(e.local.as_str(), "noFill" | "solidFill" | "gradFill" | "pattFill"))
}

fn apply_line(shape: &mut Element, color: Option<&str>, width: Option<f64>, dash: Option<&str>) {
    let has_line_style =
        child_ref(shape, "style", ns::P).is_some_and(|st| child_ref(st, "lnRef", ns::A).is_some());
    // A placeholder can take its line from the layout.
    let may_inherit = ["nvSpPr", "nvPicPr"].iter().any(|nv| {
        child_ref(shape, nv, ns::P)
            .and_then(|nv| child_ref(nv, "nvPr", ns::P))
            .is_some_and(|nv| child_ref(nv, "ph", ns::P).is_some())
    });
    let Some(ln) = ensure_ln(shape) else {
        return;
    };
    let had_width = attr(ln, "w").is_some();
    if let Some(width) = width {
        let w = (width * EMU_PER_PIXEL as f64).round() as i64;
        set_attr(ln, "w", &w.to_string());
    }
    if let Some(color) = color {
        remove_children(ln, ns::A, &["noFill", "solidFill", "gradFill", "pattFill"]);
        let fill = if color == crate::edit::color::NO_LINE {
            elem(ns::A, "noFill")
        } else {
            solid_fill_of(color)
        };
        ln.children.insert(0, Node::Element(fill));
        // A line with no width and no theme line style behind it has none to draw with: PowerPoint gives a new
        // outline its default 1 pt.
        if color != crate::edit::color::NO_LINE && width.is_none() && !had_width && !has_line_style
        {
            set_attr(ln, "w", "12700");
        }
    } else if (width.is_some() || dash.is_some_and(|d| !d.trim().is_empty()))
        && !has_line_style
        && !may_inherit
        && !ln.children.iter().any(is_line_fill)
    {
        // A weight or a dash picked where there is no line yet draws one, in the theme's first accent.
        ln.children
            .insert(0, Node::Element(solid_fill_of("scheme:accent1")));
        if !had_width && width.is_none() {
            set_attr(ln, "w", "12700");
        }
    }
    if let Some(dash) = dash.map(str::trim).filter(|d| !d.is_empty()) {
        remove_children(ln, ns::A, &["prstDash", "custDash"]);
        if !dash.eq_ignore_ascii_case("solid") {
            let mut node = elem(ns::A, "prstDash");
            set_attr(&mut node, "val", dash);
            // Schema order: fill, dash, join, head and tail ends.
            let at = ln
                .children
                .iter()
                .position(|c| match c {
                    Node::Element(el) => {
                        el.ns.as_deref() == Some(ns::A)
                            && !matches!(
                                el.local.as_str(),
                                "noFill" | "solidFill" | "gradFill" | "pattFill"
                            )
                    }
                    _ => false,
                })
                .unwrap_or(ln.children.len());
            ln.children.insert(at, Node::Element(node));
        }
    }
}

fn node_segments(shape: &Element) -> Vec<crate::edit::shapes::TextSegmentSnap> {
    child_ref(shape, "txBody", ns::P)
        .map(|tx| crate::edit::text::parse_editor_text(tx).segments)
        .unwrap_or_default()
}

fn segment_style(seg: &crate::edit::shapes::TextSegmentSnap) -> TextStyleSnap {
    TextStyleSnap {
        bold: seg.bold,
        italic: seg.italic,
        not_bold: seg.not_bold,
        not_italic: seg.not_italic,
        font_size: seg.font_size,
        color: seg.color.clone(),
        underline: Some(seg.underline),
        strike: Some(seg.strike),
        double_strike: Some(seg.double_strike),
        small_caps: Some(seg.small_caps),
        all_caps: Some(seg.all_caps),
        baseline: seg.baseline,
        typeface: seg.typeface.clone(),
        spacing: seg.spacing,
        highlight: seg.highlight.clone(),
        link: seg.link.clone(),
        ext: seg.ext.for_color(seg.color.as_deref()),
        ..TextStyleSnap::default()
    }
}

/// Relationship id for an Insert > Link address (#558): derived from the address so the run's `a:hlinkClick` and the
/// slide's rels agree without threading the rels map through the run writer. FNV-1a over the address bytes.
pub fn link_rel_id(url: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("rIdL{h:016x}")
}

/// Clear All Formatting on one run: drop its direct `a:rPr` formatting, keeping the language and spell-check tags
/// (`lang`, `dirty`, `err`) and a hyperlink, which is a link and not a format.
pub(super) fn strip_rpr(run: &mut Element) {
    let Some(rpr) = child_mut(run, "rPr", ns::A) else {
        return;
    };
    rpr.attrs
        .retain(|a| a.ns.is_none() && matches!(a.local.as_str(), "lang" | "dirty" | "err"));
    rpr.children.retain(|n| match n {
        Node::Element(e) => is_a(e, "hlinkClick") || is_a(e, "hlinkMouseOver"),
        Node::Text(_) => false,
    });
}

/// The run-level style an `a:rPr` carries, read the way the editor model reads a run.
fn rpr_style(rpr: &Element) -> TextStyleSnap {
    let mut run = elem(ns::A, "r");
    run.children.push(Node::Element(rpr.clone()));
    let mut text = elem(ns::A, "t");
    set_text(&mut text, "x");
    run.children.push(Node::Element(text));
    let mut paragraph = elem(ns::A, "p");
    paragraph.children.push(Node::Element(run));
    let mut body = elem(ns::P, "txBody");
    body.children.push(Node::Element(paragraph));
    crate::edit::text::parse_editor_text(&body)
        .segments
        .first()
        .map(segment_style)
        .unwrap_or_default()
}

/// The format of the text to come in an empty paragraph (picked for an empty box, or left by text that was deleted) is
/// kept on the paragraph's end mark, as PowerPoint does. A mark that already says it keeps its bytes.
fn apply_end_mark_styles(shape: &mut Element, el: &EditableElement) {
    if !el
        .text_segments
        .iter()
        .any(crate::edit::range::is_text_to_come)
    {
        return;
    }
    let ranges = crate::edit::text::paragraph_ranges(&el.text_segments);
    let Some(tx) = child_mut(shape, "txBody", ns::P) else {
        return;
    };
    let mut paragraphs: Vec<&mut Element> = tx
        .children
        .iter_mut()
        .filter_map(|n| match n {
            Node::Element(p) if is_a(p, "p") => Some(p),
            _ => None,
        })
        .collect();
    if paragraphs.len() != ranges.len() {
        return;
    }
    for (p, range) in paragraphs.iter_mut().zip(ranges) {
        let mut segs = el.text_segments[range].iter().filter(|s| !s.is_list_marker);
        let (Some(seg), None) = (segs.next(), segs.next()) else {
            continue;
        };
        let has_content = p
            .children
            .iter()
            .any(|n| matches!(n, Node::Element(e) if is_content_run(e)));
        if has_content || !crate::edit::range::is_text_to_come(seg) {
            continue;
        }
        let at = p
            .children
            .iter()
            .position(|n| matches!(n, Node::Element(e) if is_a(e, "endParaRPr")));
        let mut mark = match at.map(|i| &p.children[i]) {
            Some(Node::Element(end)) => end.clone(),
            _ => elem(ns::A, "endParaRPr"),
        };
        mark.local = "rPr".to_owned();
        let held = TextStyleSnap {
            link: None,
            ..rpr_style(&mark)
        };
        let wanted = TextStyleSnap {
            link: None,
            ..segment_style(seg)
        };
        if wanted == held {
            continue;
        }
        let mut run = elem(ns::A, "r");
        run.children.push(Node::Element(mark));
        upsert_rpr(&mut run, &wanted, Some(&held));
        let Some(Node::Element(mut mark)) = run.children.drain(..).next() else {
            continue;
        };
        mark.local = "endParaRPr".to_owned();
        match at {
            Some(i) => p.children[i] = Node::Element(mark),
            None => p.children.push(Node::Element(mark)),
        }
    }
}

/// Per-run style edits (`setShapeRunStyle`): a segment whose style differs from what the node
/// had when the shape was opened or copied is written onto that run's `a:rPr` in place. Runs the
/// edit did not touch keep their bytes. Skipped when the run structure no longer lines up with
/// the model (a text edit that added or removed runs), where the text writer has already copied
/// the neighbouring run's properties.
fn apply_run_styles(
    shape: &mut Element,
    el: &EditableElement,
    before: &[crate::edit::shapes::TextSegmentSnap],
) {
    // The file has no run for a list marker segment, so the segments are lined up with the file's without them.
    let segs: Vec<&crate::edit::shapes::TextSegmentSnap> = el
        .text_segments
        .iter()
        .filter(|s| !s.is_list_marker)
        .collect();
    if before.len() != segs.len() {
        return;
    }
    let changed: Vec<usize> = (0..segs.len())
        .filter(|&i| {
            !segs[i].is_paragraph_break
                && !segs[i].is_line_break
                && (segs[i].format_cleared || segment_style(segs[i]) != segment_style(&before[i]))
        })
        .collect();
    if changed.is_empty() {
        return;
    }
    let after = node_segments(shape);
    let Some(tx) = child_mut(shape, "txBody", ns::P) else {
        return;
    };
    // Segment order: paragraphs separated by a break segment, one segment per run (or one
    // placeholder for a paragraph without runs).
    let mut slots: Vec<Option<(usize, usize)>> = Vec::new();
    let mut para = 0usize;
    for (ci, child) in tx.children.iter().enumerate() {
        let Node::Element(p) = child else { continue };
        if !is_a(p, "p") {
            continue;
        }
        if para > 0 {
            slots.push(None);
        }
        para += 1;
        let runs: Vec<usize> = p
            .children
            .iter()
            .enumerate()
            .filter(|(_, n)| matches!(n, Node::Element(r) if matches!(r.local.as_str(), "r" | "fld" | "br") && r.ns.as_deref() == Some(ns::A)))
            .map(|(ri, _)| ri)
            .collect();
        if runs.is_empty() {
            slots.push(None);
        }
        slots.extend(runs.into_iter().map(|ri| Some((ci, ri))));
    }
    if slots.len() != segs.len() || after.len() != segs.len() {
        return;
    }
    for i in changed {
        let Some((ci, ri)) = slots[i] else { continue };
        if let Node::Element(p) = &mut tx.children[ci] {
            if let Node::Element(run) = &mut p.children[ri] {
                if run.local != "br" {
                    // Cleared runs are rebuilt from nothing: the style the model holds is what is written.
                    let base = if segs[i].format_cleared {
                        strip_rpr(run);
                        TextStyleSnap::default()
                    } else {
                        segment_style(&before[i])
                    };
                    upsert_rpr(run, &segment_style(segs[i]), Some(&base));
                }
            }
        }
    }
}

/// The first-paragraph properties the writer can change, as the editor model carries them.
struct ParaProps {
    bullet: Option<BulletInfoSnap>,
    indent: Option<i64>,
    /// `a:lnSpc/a:spcPct` of every paragraph, in order.
    spacing: Vec<Option<i32>>,
}

impl ParaProps {
    fn of_segments(segments: &[crate::edit::shapes::TextSegmentSnap]) -> Self {
        let first = segments
            .iter()
            .find(|s| !s.is_paragraph_break && !s.is_line_break);
        Self {
            bullet: segments.iter().find_map(|s| s.bullet_info.clone()),
            indent: first.and_then(|s| s.indent_left_emu),
            spacing: crate::edit::text::paragraph_line_spacings(segments),
        }
    }

    fn of_node(shape: &Element) -> Self {
        match child_ref(shape, "txBody", ns::P) {
            Some(tx) => Self::of_segments(&crate::edit::text::parse_editor_text(tx).segments),
            None => Self::of_segments(&[]),
        }
    }
}

/// The first paragraph's `a:pPr`, created as its first child when missing.
fn first_ppr(shape: &mut Element) -> Option<&mut Element> {
    nth_ppr(shape, 0)
}

/// The `a:pPr` of paragraph `n`, created as its first child when missing.
fn nth_ppr(shape: &mut Element, n: usize) -> Option<&mut Element> {
    let tx = child_mut(shape, "txBody", ns::P)?;
    let p = tx
        .children
        .iter_mut()
        .filter_map(|c| match c {
            Node::Element(p) if is_a(p, "p") => Some(p),
            _ => None,
        })
        .nth(n)?;
    if child_index(p, "pPr", ns::A).is_none() {
        p.children.insert(0, Node::Element(elem(ns::A, "pPr")));
    }
    child_mut(p, "pPr", ns::A)
}

/// First paragraph list marker. Skipped when the model has no bullet info, so an
/// unrelated edit does not strip a `buFont` the parser did not load.
fn apply_paragraph_bullet(shape: &mut Element, el: &EditableElement) {
    let Some(info) = el.text_segments.iter().find_map(|s| s.bullet_info.as_ref()) else {
        return;
    };
    let Some(p_pr) = first_ppr(shape) else {
        return;
    };
    set_bullet_in_ppr(p_pr, info);
}

/// Every paragraph's list marker, from the model's per-paragraph bullet info. Writes only the paragraphs whose marker
/// differs from the node's (after the text was written), so an untouched paragraph keeps its `a:pPr` as authored.
/// Returns false, writing nothing, when the model and the node disagree on how many paragraphs there are.
fn apply_paragraph_bullets(shape: &mut Element, el: &EditableElement) -> bool {
    let mut groups: Vec<Option<&BulletInfoSnap>> = vec![None];
    for seg in &el.text_segments {
        if is_separator(seg) {
            groups.push(None);
        } else if let Some(last) = groups.last_mut() {
            if last.is_none() {
                *last = seg.bullet_info.as_ref();
            }
        }
    }
    let Some(tx) = child_mut(shape, "txBody", ns::P) else {
        return false;
    };
    let paragraphs: Vec<usize> = tx
        .children
        .iter()
        .enumerate()
        .filter_map(|(i, n)| matches!(n, Node::Element(p) if is_a(p, "p")).then_some(i))
        .collect();
    if paragraphs.len() != groups.len() {
        return false;
    }
    for (at, want) in paragraphs.into_iter().zip(groups) {
        let Some(want) = want else { continue };
        let Node::Element(p) = &mut tx.children[at] else {
            continue;
        };
        let have = crate::edit::text::bullet_from_ppr(child_ref(p, "pPr", ns::A));
        if have.as_ref().is_some_and(|h| same_bullet(h, want)) {
            continue;
        }
        if child_index(p, "pPr", ns::A).is_none() {
            p.children.insert(0, Node::Element(elem(ns::A, "pPr")));
        }
        if let Some(p_pr) = child_mut(p, "pPr", ns::A) {
            set_bullet_in_ppr(p_pr, want);
        }
    }
    true
}

/// Two bullets write the same `a:bu*` element (the ordinal an auto-number was shown with is not written).
fn same_bullet(a: &BulletInfoSnap, b: &BulletInfoSnap) -> bool {
    if a.none || b.none {
        return a.none == b.none;
    }
    a.char == b.char
        && a.auto_num_type == b.auto_num_type
        && a.auto_num_start_at.unwrap_or(1) == b.auto_num_start_at.unwrap_or(1)
        // A size or colour the dialog set is written; none set leaves the file's.
        && (b.size_pct.is_none() || a.size_pct == b.size_pct)
        && (b.color.is_none() || a.color == b.color)
}

fn set_bullet_in_ppr(p_pr: &mut Element, info: &BulletInfoSnap) {
    // The marker sits after buClr/buSz/buFont and before tabLst/defRPr/extLst.
    let at = p_pr
        .children
        .iter()
        .position(|c| matches!(c, Node::Element(e) if e.ns.as_deref() == Some(ns::A) && matches!(e.local.as_str(), "buNone" | "buAutoNum" | "buChar" | "buBlip")))
        .or_else(|| {
            p_pr.children.iter().position(|c| matches!(c, Node::Element(e) if e.ns.as_deref() == Some(ns::A) && matches!(e.local.as_str(), "tabLst" | "defRPr" | "extLst")))
        })
        .unwrap_or(p_pr.children.len());
    remove_children(p_pr, ns::A, &["buNone", "buChar", "buAutoNum", "buBlip"]);
    let at = at.min(p_pr.children.len());
    p_pr.children.insert(at, Node::Element(bullet_marker(info)));
    if info.none {
        return;
    }
    // The Bullets and Numbering dialog's Size and Color, in schema order: buClr*, buSz*, buFont*, then the marker.
    if let Some(pct) = info.size_pct {
        let mut sz = elem(ns::A, "buSzPct");
        set_attr(&mut sz, "val", &(u64::from(pct) * 1000).to_string());
        put_ppr_child(p_pr, &["buSzTx", "buSzPct", "buSzPts"], sz, BU_AFTER_SIZE);
    }
    if let Some(color) = info.color.as_deref() {
        let node = if color == crate::edit::shapes::BULLET_COLOR_AUTO {
            elem(ns::A, "buClrTx")
        } else {
            let mut clr = elem(ns::A, "buClr");
            clr.children.push(Node::Element(color_node(color)));
            clr
        };
        put_ppr_child(p_pr, &["buClrTx", "buClr"], node, BU_AFTER_COLOR);
    }
}

/// `a:pPr` children that follow the bullet size.
const BU_AFTER_SIZE: &[&str] = &[
    "buFontTx",
    "buFont",
    "buNone",
    "buAutoNum",
    "buChar",
    "buBlip",
    "tabLst",
    "defRPr",
    "extLst",
];
/// `a:pPr` children that follow the bullet colour.
const BU_AFTER_COLOR: &[&str] = &[
    "buSzTx",
    "buSzPct",
    "buSzPts",
    "buFontTx",
    "buFont",
    "buNone",
    "buAutoNum",
    "buChar",
    "buBlip",
    "tabLst",
    "defRPr",
    "extLst",
];

/// Replace the `a:pPr` children named `replace` with `node`, put before the first child named in `before`.
fn put_ppr_child(p_pr: &mut Element, replace: &[&str], node: Element, before: &[&str]) {
    remove_children(p_pr, ns::A, replace);
    let at = p_pr
        .children
        .iter()
        .position(|c| matches!(c, Node::Element(e) if e.ns.as_deref() == Some(ns::A) && before.contains(&e.local.as_str())))
        .unwrap_or(p_pr.children.len());
    p_pr.children.insert(at, Node::Element(node));
}

/// First paragraph `marL`. An absent value leaves the file's alone.
fn apply_paragraph_indent(shape: &mut Element, el: &EditableElement) {
    let first = el
        .text_segments
        .iter()
        .find(|s| !s.is_paragraph_break && !s.is_line_break);
    let Some(emu) = first.and_then(|s| s.indent_left_emu) else {
        return;
    };
    let Some(p_pr) = first_ppr(shape) else {
        return;
    };
    if emu <= 0 {
        remove_attr(p_pr, "marL");
    } else {
        set_attr(p_pr, "marL", &emu.to_string());
    }
}

/// `marL` of every paragraph after the first (Format Painter paints a paragraph's indent onto any paragraph): written
/// where the model gives a value that differs from the node's. A paragraph the model has no value for keeps the file's.
fn apply_later_paragraph_indents(shape: &mut Element, el: &EditableElement) {
    let mut wanted: Vec<Option<i64>> = vec![None];
    let mut at_start = true;
    for seg in &el.text_segments {
        if is_separator(seg) {
            wanted.push(None);
            at_start = true;
        } else if at_start && !seg.is_line_break {
            if let Some(last) = wanted.last_mut() {
                *last = seg.indent_left_emu;
            }
            at_start = false;
        }
    }
    let Some(tx) = child_mut(shape, "txBody", ns::P) else {
        return;
    };
    let paras: Vec<&mut Element> = tx
        .children
        .iter_mut()
        .filter_map(|n| match n {
            Node::Element(p) if is_a(p, "p") => Some(p),
            _ => None,
        })
        .collect();
    if paras.len() != wanted.len() {
        return;
    }
    for (p, want) in paras.into_iter().zip(wanted).skip(1) {
        let Some(want) = want else { continue };
        let have = child_ref(p, "pPr", ns::A)
            .and_then(|pp| attr(pp, "marL"))
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        if want.max(0) == have {
            continue;
        }
        if child_index(p, "pPr", ns::A).is_none() {
            p.children.insert(0, Node::Element(elem(ns::A, "pPr")));
        }
        if let Some(p_pr) = child_mut(p, "pPr", ns::A) {
            if want <= 0 {
                remove_attr(p_pr, "marL");
            } else {
                set_attr(p_pr, "marL", &want.to_string());
            }
        }
    }
}

/// `a:lnSpc/a:spcPct` of each paragraph whose value in the model differs from the node's (`in_node`). A paragraph the
/// model has no value for leaves the file's alone.
fn apply_paragraph_spacing(
    shape: &mut Element,
    in_node: &[Option<i32>],
    now: &[Option<i32>],
) -> Result<(), String> {
    for (n, pct) in now.iter().enumerate() {
        let Some(pct) = *pct else { continue };
        if in_node.get(n) == Some(&Some(pct)) {
            continue;
        }
        let Some(p_pr) = nth_ppr(shape, n) else {
            return Err(format!("paragraph {n} has no a:p to hold its line spacing"));
        };
        remove_children(p_pr, ns::A, &["lnSpc"]);
        let mut spc_pct = elem(ns::A, "spcPct");
        set_attr(&mut spc_pct, "val", &pct.to_string());
        let mut ln = elem(ns::A, "lnSpc");
        ln.children.push(Node::Element(spc_pct));
        // `a:lnSpc` is the first child of `a:pPr`.
        p_pr.children.insert(0, Node::Element(ln));
    }
    Ok(())
}

/// The Paragraph dialog's settings (#1426): each paragraph's `a:spcBef`, `a:spcAft`, `a:lnSpc/a:spcPts` and
/// `@indent`, written where the model has a value that differs from the node (as the text write left it). A value the
/// model does not have leaves the file's alone.
fn apply_paragraph_spaces(shape: &mut Element, el: &EditableElement) -> Result<(), String> {
    let now = crate::edit::text::paragraph_spaces(&el.text_segments);
    if now.iter().all(crate::edit::shapes::ParaSpace::is_empty) {
        return Ok(());
    }
    let in_node = match child_ref(shape, "txBody", ns::P) {
        Some(tx) => {
            crate::edit::text::paragraph_spaces(&crate::edit::text::parse_editor_text(tx).segments)
        }
        None => Vec::new(),
    };
    for (n, want) in now.iter().enumerate() {
        let have = in_node.get(n).copied().unwrap_or_default();
        let changed = |w: Option<i32>, h: Option<i32>| w.is_some() && w != h;
        let before = changed(want.before, have.before);
        let after = changed(want.after, have.after);
        let line = changed(want.line_exact, have.line_exact);
        let first = want.first_line.is_some() && want.first_line != have.first_line;
        if !(before || after || line || first) {
            continue;
        }
        let Some(p_pr) = nth_ppr(shape, n) else {
            return Err(format!("paragraph {n} has no a:p to hold its spacing"));
        };
        // Schema order inside a:pPr: lnSpc, spcBef, spcAft, then the bullet elements.
        let pts = |name: &str, val: i32| {
            let mut spc = elem(ns::A, "spcPts");
            set_attr(&mut spc, "val", &val.to_string());
            let mut e = elem(ns::A, name);
            e.children.push(Node::Element(spc));
            e
        };
        if line {
            remove_children(p_pr, ns::A, &["lnSpc"]);
            let v = want.line_exact.unwrap_or_default();
            p_pr.children.insert(0, Node::Element(pts("lnSpc", v)));
        }
        if before {
            remove_children(p_pr, ns::A, &["spcBef"]);
            let at = child_index(p_pr, "lnSpc", ns::A).map_or(0, |i| i + 1);
            let v = want.before.unwrap_or_default();
            p_pr.children.insert(at, Node::Element(pts("spcBef", v)));
        }
        if after {
            remove_children(p_pr, ns::A, &["spcAft"]);
            let at = child_index(p_pr, "spcBef", ns::A)
                .or_else(|| child_index(p_pr, "lnSpc", ns::A))
                .map_or(0, |i| i + 1);
            let v = want.after.unwrap_or_default();
            p_pr.children.insert(at, Node::Element(pts("spcAft", v)));
        }
        if first {
            match want.first_line {
                Some(0) => remove_attr(p_pr, "indent"),
                Some(v) => set_attr(p_pr, "indent", &v.to_string()),
                None => {}
            }
        }
    }
    Ok(())
}

/// Position of a child of `a:pPr` in the CT_TextParagraphProperties sequence.
fn ppr_child_rank(el: &Element) -> u8 {
    match el.local.as_str() {
        "lnSpc" => 0,
        "spcBef" => 1,
        "spcAft" => 2,
        "buClrTx" | "buClr" => 3,
        "buSzTx" | "buSzPct" | "buSzPts" => 4,
        "buFontTx" | "buFont" => 5,
        "buNone" | "buAutoNum" | "buChar" | "buBlip" => 6,
        "tabLst" => 7,
        "defRPr" => 8,
        _ => 9,
    }
}

/// Write the character properties only Format Painter carries onto a run, over what it has.
pub(super) fn write_run_ext(run: &mut Element, ext: crate::edit::shapes::RunExt) {
    let style = TextStyleSnap {
        underline: ext.underline_style.is_some().then_some(true),
        ext,
        ..TextStyleSnap::default()
    };
    upsert_rpr(run, &style, None);
}

/// Make the `a:pPr` of a table cell's paragraph read exactly as Format Painter's `para` states: what it does not state
/// goes, so the cell's own list style shows again. Tabs and the default run properties stay.
pub(super) fn write_painted_ppr(p: &mut Element, para: &crate::edit::painter::ParaFormat) {
    if child_index(p, "pPr", ns::A).is_none() {
        p.children.insert(0, Node::Element(elem(ns::A, "pPr")));
    }
    let Some(p_pr) = child_mut(p, "pPr", ns::A) else {
        return;
    };
    for (name, value) in [
        (
            "algn",
            para.align
                .as_deref()
                .and_then(ooxml_algn_token)
                .map(str::to_owned),
        ),
        ("marL", para.indent_left_emu.map(|v| v.to_string())),
        ("indent", para.first_line.map(|v| v.to_string())),
        ("lvl", para.level.filter(|l| *l > 0).map(|l| l.to_string())),
    ] {
        match value {
            Some(v) => set_attr(p_pr, name, &v),
            None => remove_attr(p_pr, name),
        }
    }
    p_pr.children
        .retain(|n| matches!(n, Node::Element(e) if ppr_child_rank(e) > 6));
    let spacing = |name: &str, attr: i32| {
        let mut val = elem(ns::A, name);
        set_attr(&mut val, "val", &attr.to_string());
        let mut line = elem(ns::A, "lnSpc");
        line.children.push(Node::Element(val));
        line
    };
    let line = match (para.line_exact, para.line_spacing_pct) {
        (Some(pts), _) => Some(spacing("spcPts", pts)),
        (None, Some(pct)) => Some(spacing("spcPct", pct)),
        (None, None) => None,
    };
    let snap = |x: &Option<crate::edit::shapes::XmlSnap>| x.as_ref().map(|x| x.to_element());
    let marker = match para.bullet.as_deref() {
        Some("none") => Some(elem(ns::A, "buNone")),
        Some("bullet") => Some(bullet_marker(&BulletInfoSnap {
            char: Some(
                para.bullet_char
                    .clone()
                    .unwrap_or_else(|| "\u{2022}".into()),
            ),
            ..BulletInfoSnap::default()
        })),
        Some("numbered") => {
            let (scheme, start) = para
                .bullet_number
                .clone()
                .unwrap_or_else(|| ("arabicPeriod".to_owned(), 1));
            Some(bullet_marker(&BulletInfoSnap {
                auto_num_type: Some(scheme),
                auto_num_start_at: Some(start),
                ..BulletInfoSnap::default()
            }))
        }
        _ => snap(&para.bullet_picture),
    };
    let fresh = [
        line,
        snap(&para.space_before),
        snap(&para.space_after),
        snap(&para.bullet_color),
        snap(&para.bullet_size),
        snap(&para.bullet_font),
        marker,
    ];
    p_pr.children
        .extend(fresh.into_iter().flatten().map(Node::Element));
    p_pr.children.small_sort_by_key(|c| match c {
        Node::Element(e) => ppr_child_rank(e),
        Node::Text(_) => 0,
    });
}

/// Paragraphs Format Painter painted: what the model holds no value for is taken off their `a:pPr`, so it is inherited
/// again, and the properties only the painter carries are written.
fn apply_painted_paragraphs(shape: &mut Element, el: &EditableElement) -> Result<(), String> {
    let mut groups: Vec<Vec<&crate::edit::shapes::TextSegmentSnap>> = vec![Vec::new()];
    for seg in &el.text_segments {
        if is_separator(seg) {
            groups.push(Vec::new());
        } else if let Some(last) = groups.last_mut() {
            last.push(seg);
        }
    }
    for (n, group) in groups.iter().enumerate() {
        let Some(seg) = group.iter().find(|s| !s.is_line_break) else {
            continue;
        };
        if !seg.para_ext.painted {
            continue;
        }
        let ext = &seg.para_ext;
        let bullet = group.iter().find_map(|s| s.bullet_info.as_ref());
        let Some(p_pr) = nth_ppr(shape, n) else {
            return Err(format!("paragraph {n} has no a:p to hold its formatting"));
        };
        if seg.align.is_none() {
            remove_attr(p_pr, "algn");
        }
        match seg.indent_left_emu.filter(|v| *v > 0) {
            Some(v) => set_attr(p_pr, "marL", &v.to_string()),
            None => remove_attr(p_pr, "marL"),
        }
        match seg.para_space.first_line {
            Some(v) => set_attr(p_pr, "indent", &v.to_string()),
            None => remove_attr(p_pr, "indent"),
        }
        if seg.line_spacing_pct.is_none() && seg.para_space.line_exact.is_none() {
            remove_children(p_pr, ns::A, &["lnSpc"]);
        }
        // Each entry: the elements it replaces, whether the model's own value (written above) stands, and the carried one.
        let carried = [
            (
                &["spcBef"][..],
                seg.para_space.before.is_some(),
                &ext.space_before,
            ),
            (
                &["spcAft"][..],
                seg.para_space.after.is_some(),
                &ext.space_after,
            ),
            (
                &["buClrTx", "buClr"][..],
                bullet.is_some_and(|b| b.color.is_some()),
                &ext.bullet_color,
            ),
            (
                &["buSzTx", "buSzPct", "buSzPts"][..],
                bullet.is_some_and(|b| b.size_pct.is_some()),
                &ext.bullet_size,
            ),
            (&["buFontTx", "buFont"][..], false, &ext.bullet_font),
        ];
        for (names, held, value) in carried {
            if held {
                continue;
            }
            remove_children(p_pr, ns::A, names);
            if let Some(value) = value {
                p_pr.children.push(Node::Element(value.to_element()));
            }
        }
        if bullet.is_none() {
            remove_children(p_pr, ns::A, &["buNone", "buAutoNum", "buChar", "buBlip"]);
            if let Some(picture) = &ext.bullet_picture {
                p_pr.children.push(Node::Element(picture.to_element()));
            }
        }
        p_pr.children.small_sort_by_key(|c| match c {
            Node::Element(e) => ppr_child_rank(e),
            Node::Text(_) => 0,
        });
    }
    Ok(())
}

fn bullet_marker(info: &BulletInfoSnap) -> Element {
    if info.none {
        return elem(ns::A, "buNone");
    }
    if let Some(kind) = info.auto_num_type.as_deref() {
        let mut bu = elem(ns::A, "buAutoNum");
        set_attr(&mut bu, "type", kind);
        let start = info.auto_num_start_at.unwrap_or(1);
        set_attr(&mut bu, "startAt", &start.to_string());
        return bu;
    }
    let mut bu = elem(ns::A, "buChar");
    set_attr(&mut bu, "char", info.char.as_deref().unwrap_or("•"));
    bu
}

fn ooxml_algn_token(align: &str) -> Option<&'static str> {
    Some(match align {
        "left" | "l" => "l",
        "center" | "ctr" => "ctr",
        "right" | "r" => "r",
        "justify" | "just" => "just",
        "justLow" => "justLow",
        "dist" => "dist",
        "thaiDist" => "thaiDist",
        _ => return None,
    })
}

fn insert_before_line(sp_pr: &mut Element, node: Element) {
    let idx = sp_pr.children.iter().position(|c| match c {
        Node::Element(el) => {
            el.ns.as_deref() == Some(ns::A)
                && matches!(
                    el.local.as_str(),
                    "ln" | "effectLst" | "effectDag" | "scene3d" | "sp3d" | "extLst"
                )
        }
        _ => false,
    });
    match idx {
        Some(i) => sp_pr.children.insert(i, Node::Element(node)),
        None => sp_pr.children.push(Node::Element(node)),
    }
}

pub(super) fn is_a(el: &Element, local: &str) -> bool {
    el.ns.as_deref() == Some(ns::A) && el.local == local
}

fn is_content_run(el: &Element) -> bool {
    is_a(el, "r") || is_a(el, "fld") || is_a(el, "br")
}

pub(super) fn run_text(run: &Element) -> String {
    let Some(t) = child_ref(run, "t", ns::A) else {
        return String::new();
    };
    t.children
        .iter()
        .filter_map(|n| match n {
            Node::Text(s) => Some(s.as_str()),
            Node::Element(_) => None,
        })
        .collect()
}

/// Segments that stand for a paragraph break (the parser emits one `\n` segment between paragraphs).
fn is_separator(seg: &crate::edit::shapes::TextSegmentSnap) -> bool {
    seg.is_paragraph_break || (seg.text == "\n" && !seg.is_line_break)
}

/// A `p:sp` may have no `p:txBody` (it is optional); typing into it creates one, as PowerPoint
/// does: an empty `a:bodyPr` (a placeholder keeps inheriting its layout's), an empty `a:lstStyle`
/// and one paragraph, placed after `p:spPr` / `p:style` and before `p:extLst`. Other kinds of
/// shape (picture, table, chart, group, connector) cannot hold text.
fn ensure_text_body(shape: &mut Element, el: &EditableElement) -> Result<(), String> {
    if has_child(shape, "txBody", ns::P) {
        return Ok(());
    }
    if !(shape.ns.as_deref() == Some(ns::P) && shape.local == "sp") {
        return Err(format!(
            "{}: shape {} cannot hold text",
            crate::edit::host::TEXT_BODY_MISSING,
            el.id
        ));
    }
    let mut tx = elem(ns::P, "txBody");
    tx.children.push(Node::Element(elem(ns::A, "bodyPr")));
    tx.children.push(Node::Element(elem(ns::A, "lstStyle")));
    tx.children.push(Node::Element(elem(ns::A, "p")));
    let at = shape
        .children
        .iter()
        .position(|n| matches!(n, Node::Element(e) if e.ns.as_deref() == Some(ns::P) && e.local == "extLst"))
        .unwrap_or(shape.children.len());
    shape.children.insert(at, Node::Element(tx));
    Ok(())
}

/// Write the edited text into the shape's `p:txBody`, one `a:p` per text group (the model
/// separates paragraphs with a break segment).
///
/// A paragraph whose segments line up one to one with the file's runs only has the changed
/// runs' text rewritten, so every run keeps its bytes. Any other paragraph is rebuilt from its
/// segments: each new run carries the `a:rPr` of the run at the same position (the last run of
/// the paragraph when there are more segments than runs), and the paragraph keeps its `a:pPr`
/// and `a:endParaRPr`. A paragraph the edit added is built from the last existing paragraph.
/// No run is dropped unless its text was edited away.
fn write_text(shape: &mut Element, el: &EditableElement) -> Result<(), String> {
    ensure_text_body(shape, el)?;
    let Some(tx) = child_mut(shape, "txBody", ns::P) else {
        return Err(format!(
            "{}: shape {} has no p:txBody to hold the edited text",
            crate::edit::host::TEXT_BODY_MISSING,
            el.id
        ));
    };
    let mut groups: Vec<Vec<&crate::edit::shapes::TextSegmentSnap>> = vec![Vec::new()];
    for seg in &el.text_segments {
        if is_separator(seg) {
            groups.push(Vec::new());
        } else if seg.is_list_marker {
            // The Bullets / Numbering toggle's marker is drawn from `a:buChar` / `a:buAutoNum`, never written as text.
        } else if let Some(last) = groups.last_mut() {
            last.push(seg);
        }
    }
    let existing: Vec<Element> = tx
        .children
        .iter()
        .filter_map(|n| match n {
            Node::Element(p) if is_a(p, "p") => Some(p.clone()),
            _ => None,
        })
        .collect();
    let first_p = tx
        .children
        .iter()
        .position(|n| matches!(n, Node::Element(p) if is_a(p, "p")))
        .unwrap_or(tx.children.len());
    // Paste records which opened paragraph each one keeps the `a:pPr` of; without it (or when the
    // count no longer matches) a paragraph keeps the one at its own position.
    let para_src = (el.para_src.len() == groups.len()).then_some(el.para_src.as_slice());
    // Every `a:fld` of the body in document order: a field segment names its element by ordinal.
    let fields: Vec<&Element> = existing
        .iter()
        .flat_map(|p| p.children.iter())
        .filter_map(|n| match n {
            Node::Element(r) if is_a(r, "fld") => Some(r),
            _ => None,
        })
        .collect();
    // `apply_run_styles` places a changed format by position, so it can't once the edit added or removed runs or paragraphs:
    // then the runs kept in place take their format here, over what the file gives them (by paragraph, then run).
    let before = crate::edit::text::parse_editor_text(tx).segments;
    let counts_differ = before.len()
        != el
            .text_segments
            .iter()
            .filter(|s| !s.is_list_marker)
            .count();
    let mut file_styles: Vec<Vec<TextStyleSnap>> = Vec::new();
    if counts_differ {
        file_styles.push(Vec::new());
        for seg in &before {
            if is_separator(seg) {
                file_styles.push(Vec::new());
            } else if let Some(last) = file_styles.last_mut() {
                last.push(segment_style(seg));
            }
        }
    }
    let rebuilt: Vec<Node> = groups
        .iter()
        .enumerate()
        .map(|(gi, group)| {
            let at = para_src.map_or(gi, |m| m[gi]);
            let template = existing
                .get(at)
                .or(existing.last())
                .cloned()
                .unwrap_or_else(|| elem(ns::A, "p"));
            let styles = if existing.get(at).is_some() {
                file_styles.get(at)
            } else {
                file_styles.last()
            };
            let styles = styles.map(Vec::as_slice).unwrap_or_default();
            rewrite_paragraph(template, at, &existing, group, &fields, styles).map(Node::Element)
        })
        .collect::<Result<_, _>>()?;
    tx.children
        .retain(|n| !matches!(n, Node::Element(p) if is_a(p, "p")));
    let at = first_p.min(tx.children.len());
    tx.children.splice(at..at, rebuilt);
    Ok(())
}

/// The `a:rPr` of the content run `at` of `p` (the last run when `at` is past the end), if any.
fn rpr_at(p: &Element, at: usize) -> Option<Element> {
    let runs: Vec<&Element> = p
        .children
        .iter()
        .filter_map(|n| match n {
            Node::Element(r) if is_content_run(r) => Some(r),
            _ => None,
        })
        .collect();
    let run = runs.get(at).or(runs.last())?;
    child_ref(run, "rPr", ns::A).cloned()
}

fn rewrite_paragraph(
    mut p: Element,
    template_at: usize,
    existing: &[Element],
    group: &[&crate::edit::shapes::TextSegmentSnap],
    fields: &[&Element],
    file_styles: &[TextStyleSnap],
) -> Result<Element, String> {
    let runs: Vec<usize> = p
        .children
        .iter()
        .enumerate()
        .filter_map(|(i, n)| match n {
            Node::Element(r) if is_content_run(r) => Some(i),
            _ => None,
        })
        .collect();
    // A segment pasted from another run (or paragraph) is not "the run at this position".
    let aligned = runs.len() == group.len()
        && runs.iter().zip(group).enumerate().all(|(k, (&i, seg))| {
            seg.src.is_none_or(|s| s == (template_at, k))
                && match &p.children[i] {
                    Node::Element(r) => {
                        is_a(r, "br") == seg.is_line_break
                            && (seg.field.is_none() || is_a(r, "fld"))
                    }
                    Node::Text(_) => false,
                }
        });
    if aligned {
        for (k, (&i, seg)) in runs.iter().zip(group).enumerate() {
            if let Node::Element(r) = &mut p.children[i] {
                if !is_a(r, "br") && run_text(r) != seg.text {
                    if let Some(t) = child_mut(r, "t", ns::A) {
                        set_text(t, &seg.text);
                    }
                }
                let Some(had) = file_styles.get(k).filter(|_| !is_a(r, "br")) else {
                    continue;
                };
                let now = segment_style(seg);
                if seg.format_cleared {
                    strip_rpr(r);
                    upsert_rpr(r, &now, Some(&TextStyleSnap::default()));
                } else if now != *had {
                    upsert_rpr(r, &now, Some(had));
                }
            }
        }
        return Ok(p);
    }
    if runs.is_empty() && group.iter().all(|s| s.text.is_empty() && !s.is_line_break) {
        return Ok(p);
    }
    let rpr_of = |want_br: bool, n: usize| -> Option<Element> {
        let of_kind: Vec<&Element> = runs
            .iter()
            .filter_map(|&i| match &p.children[i] {
                Node::Element(r) if is_a(r, "br") == want_br => Some(r),
                _ => None,
            })
            .collect();
        let other: Vec<&Element> = runs
            .iter()
            .filter_map(|&i| match &p.children[i] {
                Node::Element(r) if is_a(r, "br") != want_br => Some(r),
                _ => None,
            })
            .collect();
        let src = of_kind
            .get(n)
            .or(of_kind.last())
            .or(other.last())
            .copied()?;
        child_ref(src, "rPr", ns::A).cloned()
    };
    let (mut text_n, mut br_n) = (0usize, 0usize);
    let mut fresh: Vec<Node> = Vec::new();
    for seg in group {
        // The run this segment came from, when paste recorded it.
        let from_src = seg
            .src
            .and_then(|(pi, ri)| existing.get(pi).or(existing.last()).map(|e| (e, ri)))
            .and_then(|(e, ri)| rpr_at(e, ri));
        if seg.is_line_break {
            let mut br = elem(ns::A, "br");
            if let Some(rpr) = from_src.or_else(|| rpr_of(true, br_n)) {
                br.children.push(Node::Element(rpr));
            }
            br_n += 1;
            fresh.push(Node::Element(br));
            continue;
        }
        let n = text_n;
        text_n += 1;
        if let Some(ordinal) = seg.field {
            // The field keeps its element, attributes and run properties; only its place moves.
            let field = fields.get(ordinal as usize).ok_or_else(|| {
                format!("text field {ordinal} has no a:fld element in the text body to write back")
            })?;
            fresh.push(Node::Element((*field).clone()));
            continue;
        }
        if seg.text.is_empty() {
            continue;
        }
        let mut r = elem(ns::A, "r");
        // What the copied `a:rPr` says, to write only what the segment has on top of it (text typed with a character
        // format held, a run split by a format and then edited).
        let mut copied_style = None;
        if let Some(rpr) = from_src.or_else(|| rpr_of(false, n)) {
            copied_style = Some(rpr_style(&rpr));
            r.children.push(Node::Element(rpr));
        } else if runs.is_empty() {
            // First text in an empty paragraph: it takes the format its end mark holds, as in PowerPoint.
            let end = child_ref(&p, "endParaRPr", ns::A);
            let mut rpr = end.map_or_else(|| elem(ns::A, "rPr"), run_props_at_end);
            if end.is_none() {
                set_attr(&mut rpr, "lang", "en-US");
            }
            // What the end mark does not say is written only for the formats a caret can hold (bold, italic, ...), not
            // for the size or colour the model carries from the paragraph.
            let own = segment_style(seg);
            let held = rpr_style(&rpr);
            copied_style = Some(TextStyleSnap {
                font_size: held.font_size.or(own.font_size),
                color: match held.ext.fill {
                    Some(_) => None,
                    None => held.color.clone().or(own.color),
                },
                typeface: held.typeface.clone().or(own.typeface),
                ..held
            });
            r.children.push(Node::Element(rpr));
        }
        if seg.format_cleared {
            strip_rpr(&mut r);
            copied_style = Some(TextStyleSnap::default());
        }
        let mut t = elem(ns::A, "t");
        set_text(&mut t, &seg.text);
        r.children.push(Node::Element(t));
        if let Some(copied) = copied_style {
            upsert_rpr(&mut r, &segment_style(seg), Some(&copied));
        }
        fresh.push(Node::Element(r));
    }
    let at = runs.first().copied().unwrap_or_else(|| {
        p.children
            .iter()
            .position(|n| matches!(n, Node::Element(e) if is_a(e, "endParaRPr")))
            .unwrap_or(p.children.len())
    });
    let mut kept: Vec<Node> = Vec::new();
    for (i, n) in p.children.drain(..).enumerate() {
        if i == at {
            kept.append(&mut fresh);
        }
        if matches!(&n, Node::Element(e) if is_content_run(e)) {
            continue;
        }
        kept.push(n);
    }
    kept.append(&mut fresh);
    p.children = kept;
    Ok(p)
}

/// Apply the style edit to the first run with text (the style is that run's).
fn style_first_run(
    node: &mut Element,
    style: &TextStyleSnap,
    orig: Option<&TextStyleSnap>,
) -> bool {
    if is_a(node, "r") && has_child(node, "t", ns::A) {
        upsert_rpr(node, style, orig);
        return true;
    }
    for child in &mut node.children {
        if let Node::Element(el) = child {
            if style_first_run(el, style, orig) {
                return true;
            }
        }
    }
    false
}

fn style_authored(style: &TextStyleSnap) -> bool {
    style.bold
        || style.italic
        || style.not_bold
        || style.not_italic
        || style.underline.is_some()
        || style.strike.is_some()
        || style.double_strike.is_some()
        || style.small_caps.is_some()
        || style.all_caps.is_some()
        || style.baseline.is_some()
        || style.typeface.is_some()
        || style.spacing.is_some()
        || style.highlight.is_some()
        || style.link.as_deref().is_some_and(|l| !l.is_empty())
        || style.font_size.is_some()
        || style.color.is_some()
        || !style.ext.is_empty()
}

/// Position of a child of `a:rPr` in the CT_TextCharacterProperties sequence.
fn rpr_child_rank(el: &Element) -> u8 {
    if el.ns.as_deref() != Some(ns::A) {
        return 12;
    }
    match el.local.as_str() {
        "ln" => 0,
        "noFill" | "solidFill" | "gradFill" | "blipFill" | "pattFill" | "grpFill" => 1,
        "effectLst" | "effectDag" => 2,
        "highlight" => 3,
        "uLnTx" | "uLn" => 4,
        "uFillTx" | "uFill" => 5,
        "latin" => 6,
        "ea" => 7,
        "cs" => 8,
        "sym" => 9,
        "hlinkClick" => 10,
        "hlinkMouseOver" => 11,
        "rtl" => 12,
        "extLst" => 13,
        _ => 12,
    }
}

pub(super) fn set_rpr_child(rpr: &mut Element, replaces: &[&str], node: Element) {
    remove_children(rpr, ns::A, replaces);
    rpr.children.push(Node::Element(node));
    rpr.children.small_sort_by_key(|n| match n {
        Node::Element(e) => rpr_child_rank(e),
        Node::Text(_) => 0,
    });
}

/// Apply the style fields that differ from `orig` onto the run's existing `a:rPr` in place.
/// Attributes and children the edit did not touch (`lang`, `dirty`, `kern`, `spc`, `ln`,
/// `hlinkClick`, ...) stay as authored. A run with no `a:rPr` gets one.
fn upsert_rpr(run: &mut Element, style: &TextStyleSnap, orig: Option<&TextStyleSnap>) {
    let base = orig.cloned().unwrap_or_default();
    if child_index(run, "rPr", ns::A).is_none() {
        let at = run
            .children
            .iter()
            .position(|c| matches!(c, Node::Element(el) if is_a(el, "t")))
            .unwrap_or(0);
        run.children.insert(at, Node::Element(elem(ns::A, "rPr")));
    }
    let Some(rpr) = child_mut(run, "rPr", ns::A) else {
        return;
    };
    if style.font_size != base.font_size {
        match style.font_size {
            // CSS px -> hundredths of a point. `Math.round(fontSize * (72/96) * 100)`.
            Some(size) => {
                let sz = (size * (72.0 / 96.0) * 100.0).round() as i64;
                set_attr(rpr, "sz", &sz.to_string());
            }
            None => remove_attr(rpr, "sz"),
        }
    }
    if (style.bold, style.not_bold) != (base.bold, base.not_bold) {
        set_attr(rpr, "b", if style.bold { "1" } else { "0" });
    }
    if (style.italic, style.not_italic) != (base.italic, base.not_italic) {
        set_attr(rpr, "i", if style.italic { "1" } else { "0" });
    }
    // A run whose style is unknown (typed text) keeps the line style it copied; a named one replaces it.
    let line_style = style.ext.underline_style.as_deref();
    if style.underline != base.underline
        || (line_style.is_some() && style.ext.underline_style != base.ext.underline_style)
    {
        match style.underline {
            Some(true) => set_attr(rpr, "u", line_style.unwrap_or("sng")),
            Some(false) => remove_attr(rpr, "u"),
            None => {}
        }
    }
    if style.ext.kern != base.ext.kern {
        match style.ext.kern {
            Some(n) => set_attr(rpr, "kern", &n.to_string()),
            None => remove_attr(rpr, "kern"),
        }
    }
    if let Some(line) = style.ext.underline_line.as_ref() {
        if style.ext.underline_line != base.ext.underline_line {
            set_rpr_child(rpr, &["uLnTx", "uLn"], line.to_element());
        }
    }
    if let Some(colour) = style.ext.underline_color.as_ref() {
        if style.ext.underline_color != base.ext.underline_color {
            let mut solid = elem(ns::A, "solidFill");
            solid.children.push(Node::Element(colour.to_element()));
            let mut fill = elem(ns::A, "uFill");
            fill.children.push(Node::Element(solid));
            set_rpr_child(rpr, &["uFillTx", "uFill"], fill);
        }
    }
    if let Some(outline) = style.ext.outline.as_ref() {
        if style.ext.outline != base.ext.outline {
            set_rpr_child(rpr, &["ln"], outline.to_element());
        }
    }
    if let Some(effects) = style.ext.effects.as_ref() {
        if style.ext.effects != base.ext.effects {
            set_rpr_child(rpr, &["effectLst", "effectDag"], effects.to_element());
        }
    }
    // One `@strike`. Double strikethrough wins when both are authored on;
    // either `Some(false)` drops the attribute unless the other flag is `Some(true)`.
    if (style.double_strike, style.strike) != (base.double_strike, base.strike) {
        match (style.double_strike, style.strike) {
            (Some(true), _) => set_attr(rpr, "strike", "dblStrike"),
            (_, Some(true)) => set_attr(rpr, "strike", "sngStrike"),
            (Some(false), _) | (_, Some(false)) => remove_attr(rpr, "strike"),
            (None, None) => {}
        }
    }
    // One `@cap`. All caps wins when both are authored on.
    if (style.all_caps, style.small_caps) != (base.all_caps, base.small_caps) {
        match (style.all_caps, style.small_caps) {
            (Some(true), _) => set_attr(rpr, "cap", "all"),
            (_, Some(true)) => set_attr(rpr, "cap", "small"),
            (Some(false), _) | (_, Some(false)) => remove_attr(rpr, "cap"),
            (None, None) => {}
        }
    }
    if style.baseline != base.baseline {
        match style.baseline {
            Some(0) => remove_attr(rpr, "baseline"),
            Some(n) => set_attr(rpr, "baseline", &n.to_string()),
            None => {}
        }
    }
    if style.spacing != base.spacing {
        match style.spacing {
            Some(n) => set_attr(rpr, "spc", &n.to_string()),
            None => remove_attr(rpr, "spc"),
        }
    }
    if style.highlight != base.highlight {
        match style.highlight.as_deref().filter(|h| !h.is_empty()) {
            Some(hex) => {
                let mut hl = elem(ns::A, "highlight");
                let mut clr = elem(ns::A, "srgbClr");
                set_attr(&mut clr, "val", &hex_val(hex));
                hl.children.push(Node::Element(clr));
                set_rpr_child(rpr, &["highlight"], hl);
            }
            None => remove_children(rpr, ns::A, &["highlight"]),
        }
    }
    if style.link != base.link {
        match style.link.as_deref() {
            Some("") => remove_children(rpr, ns::A, &["hlinkClick"]),
            Some(url) => set_rpr_child(rpr, &["hlinkClick"], link_click(url)),
            None => {}
        }
    }
    if (&style.color, &style.ext.fill) != (&base.color, &base.ext.fill) {
        // A carried colour element says more than `color` does, so it wins.
        let fill = match (style.ext.fill.as_ref(), style.color.as_deref()) {
            (Some(colour), _) => {
                let mut fill = elem(ns::A, "solidFill");
                fill.children.push(Node::Element(colour.to_element()));
                Some(fill)
            }
            (None, Some(color)) => Some(solid_fill_of(color)),
            (None, None) => None,
        };
        if let Some(fill) = fill {
            set_rpr_child(
                rpr,
                &[
                    "noFill",
                    "solidFill",
                    "gradFill",
                    "blipFill",
                    "pattFill",
                    "grpFill",
                ],
                fill,
            );
        }
    }
    if style.typeface != base.typeface {
        if let Some(face) = style.typeface.as_deref().filter(|s| !s.is_empty()) {
            let mut latin = elem(ns::A, "latin");
            set_attr(&mut latin, "typeface", face);
            set_rpr_child(rpr, &["latin"], latin);
        }
    }
}

/// A shape written as fresh XML has no package text or run properties to preserve, so the whole
/// model is written: drop the baseline a pasted or duplicated copy carries from its source.
fn without_baseline(el: &EditableElement) -> EditableElement {
    let mut fresh = el.clone();
    fresh.orig_text = None;
    fresh.orig_stored_text = None;
    fresh.orig_text_style = None;
    fresh.orig_body = Default::default();
    fresh.orig_crop = None;
    fresh.orig_picture_adjust = None;
    fresh.orig_alt_text = None;
    fresh.orig_table_look = None;
    fresh.orig_hidden = false;
    fresh
}

fn new_shape_xml(
    el: &EditableElement,
    id: i64,
    pic_rels: &HashMap<String, String>,
) -> Result<Element, String> {
    let el = &without_baseline(el);
    if el.type_ == "picture" {
        let rel = pic_rels.get(&el.id).map(String::as_str).unwrap_or("");
        let mut pic = new_picture_xml(el, id, rel);
        if let Some(svg_rel) = pic_rels.get(&super::pictures::svg_rel_key(&el.id)) {
            add_svg_blip(&mut pic, svg_rel);
        }
        let (link_key, embed_key) = super::pictures::media_rel_keys(&el.id);
        if let (Some(media), Some(link), Some(embed)) = (
            el.image.as_ref().and_then(|i| i.media.as_ref()),
            pic_rels.get(&link_key),
            pic_rels.get(&embed_key),
        ) {
            add_media_refs(&mut pic, media.kind, link, embed);
        }
        apply_element(&mut pic, el)?;
        return Ok(pic);
    }
    if el.type_ == "table" {
        let mut frame = new_table_frame(el, id);
        apply_element(&mut frame, el)?;
        return Ok(frame);
    }
    if el.type_ == "chart" && el.new_chart.is_some() {
        let rel = pic_rels.get(&el.id).map(String::as_str).unwrap_or("");
        return Ok(new_chart_frame(el, id, rel));
    }
    if el.type_ == "smartArt" && el.smartart.is_some() {
        let rels = pic_rels
            .get(&super::pictures::smartart_rel_key(&el.id))
            .map(String::as_str)
            .unwrap_or("");
        return Ok(new_diagram_frame(el, id, rels));
    }
    let emu = EMU_PER_PIXEL as f64;
    let x = resolve_xfrm_emu(el.x, el.x_emu, emu);
    let y = resolve_xfrm_emu(el.y, el.y_emu, emu);
    let cx = resolve_xfrm_emu(el.width, el.width_emu, emu);
    let cy = resolve_xfrm_emu(el.height, el.height_emu, emu);
    let rot = (el.rotation * 60_000.0).round() as i64;
    let prst = el
        .shape_type
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("rect");
    // A layout placeholder (`p:ph`, #528) is not a text box: PowerPoint writes
    // no `txBox` on its `p:cNvSpPr`, and the prompt comes from the
    // placeholder type, not the shape.
    let ph = el.placeholder.as_ref();
    let tx_box = if ph.is_some() {
        None
    } else if el.type_ == "text" {
        Some("1")
    } else {
        Some("0")
    };

    let mut c_nv_pr = elem(ns::P, "cNvPr");
    set_attr(&mut c_nv_pr, "id", &id.to_string());
    let name = ph.and_then(|p| p.name.clone()).unwrap_or_else(|| {
        // The Selection Pane lists shapes by these names, which are PowerPoint's: TextBox, Oval, Arrow: Right.
        let kind = match tx_box {
            Some("1") => "TextBox",
            _ if prst == "line" => "Straight Connector",
            _ if prst == "straightConnector1" => "Straight Arrow Connector",
            _ => crate::edit::shape_gallery::preset_label(prst).unwrap_or("Shape"),
        };
        format!("{kind} {id}")
    });
    set_attr(&mut c_nv_pr, "name", &name);
    let mut c_nv_sp_pr = elem(ns::P, "cNvSpPr");
    if let Some(tx_box) = tx_box {
        set_attr(&mut c_nv_sp_pr, "txBox", tx_box);
    }
    let mut nv = elem(ns::P, "nvSpPr");
    nv.children.push(Node::Element(c_nv_pr));
    nv.children.push(Node::Element(c_nv_sp_pr));
    let mut nv_pr = elem(ns::P, "nvPr");
    if let Some(ph) = ph {
        let mut ph_el = elem(ns::P, "ph");
        set_attr(&mut ph_el, "type", &ph.type_);
        if let Some(idx) = ph.idx.as_deref() {
            set_attr(&mut ph_el, "idx", idx);
        }
        nv_pr.children.push(Node::Element(ph_el));
    }
    nv.children.push(Node::Element(nv_pr));

    let mut off = elem(ns::A, "off");
    set_attr(&mut off, "x", &x.to_string());
    set_attr(&mut off, "y", &y.to_string());
    let mut ext = elem(ns::A, "ext");
    set_attr(&mut ext, "cx", &cx.to_string());
    set_attr(&mut ext, "cy", &cy.to_string());
    let mut xfrm = elem(ns::A, "xfrm");
    set_attr(&mut xfrm, "rot", &rot.to_string());
    set_flip(&mut xfrm, "flipH", el.flip_horizontal);
    set_flip(&mut xfrm, "flipV", el.flip_vertical);
    xfrm.children.push(Node::Element(off));
    xfrm.children.push(Node::Element(ext));

    let mut geom = elem(ns::A, "prstGeom");
    set_attr(&mut geom, "prst", prst);
    geom.children.push(Node::Element(elem(ns::A, "avLst")));

    let mut sp_pr = elem(ns::P, "spPr");
    sp_pr.children.push(Node::Element(xfrm));
    sp_pr.children.push(Node::Element(geom));
    // Fill and line are applied by `apply_element` so solid vs none share one path.

    let mut body_pr = elem(ns::A, "bodyPr");
    if el.office_style {
        // Its `anchor` is the model's (`apply_body_props`).
        set_attr(&mut body_pr, "rtlCol", "0");
    } else {
        set_attr(&mut body_pr, "wrap", "square");
    }
    let mut rpr = elem(ns::A, "rPr");
    set_attr(&mut rpr, "lang", "en-US");
    let mut t = elem(ns::A, "t");
    if let Some(text) = el.text.as_deref() {
        if !text.is_empty() {
            set_text(&mut t, text);
        }
    }
    let mut r = elem(ns::A, "r");
    r.children.push(Node::Element(rpr));
    r.children.push(Node::Element(t));
    let mut p = elem(ns::A, "p");
    if el.office_style {
        // Every paragraph the text gets is made from this one.
        let mut p_pr = elem(ns::A, "pPr");
        set_attr(&mut p_pr, "algn", "ctr");
        p.children.push(Node::Element(p_pr));
    }
    p.children.push(Node::Element(r));
    let mut tx = elem(ns::P, "txBody");
    tx.children.push(Node::Element(body_pr));
    tx.children.push(Node::Element(elem(ns::A, "lstStyle")));
    tx.children.push(Node::Element(p));

    let mut sp = elem(ns::P, "sp");
    sp.children.push(Node::Element(nv));
    sp.children.push(Node::Element(sp_pr));
    if el.office_style {
        sp.children.push(Node::Element(office_shape_style()));
    }
    sp.children.push(Node::Element(tx));
    if ph.is_none() && el.type_ != "text" && is_line_preset(prst) && !has_text(el) {
        sp = connector_xml(sp);
    }
    apply_element(&mut sp, el)?;
    // apply_element may rewrite xfrm rot again; new shapes already carry it.
    // A second apply_fill runs when fill_mode is set — new shapes from addShape are.
    Ok(sp)
}

fn is_line_preset(prst: &str) -> bool {
    matches!(prst, "line" | "straightConnector1")
}

fn has_text(el: &EditableElement) -> bool {
    el.text.as_deref().is_some_and(|t| !t.is_empty())
        || el.text_segments.iter().any(|s| !s.text.is_empty())
}

/// The new line `sp` as PowerPoint writes one: a `p:cxnSp`, which holds no text.
fn connector_xml(mut sp: Element) -> Element {
    sp.local = "cxnSp".to_owned();
    sp.children
        .retain(|c| !matches!(c, Node::Element(e) if e.local == "txBody"));
    for child in &mut sp.children {
        let Node::Element(nv) = child else { continue };
        if nv.local != "nvSpPr" {
            continue;
        }
        nv.local = "nvCxnSpPr".to_owned();
        for part in &mut nv.children {
            if let Node::Element(part) = part {
                if part.local == "cNvSpPr" {
                    *part = elem(ns::P, "cNvCxnSpPr");
                }
            }
        }
    }
    sp
}

/// The `p:style` Office puts on a shape it inserts: accent 1 fill, an outline of a darker accent 1, no effect, and text in
/// the theme's body font and light colour.
fn office_shape_style() -> Element {
    let reference = |name: &str, idx: &str, colour: &str, shade: Option<&str>| {
        let mut clr = elem(ns::A, "schemeClr");
        set_attr(&mut clr, "val", colour);
        if let Some(val) = shade {
            let mut shade = elem(ns::A, "shade");
            set_attr(&mut shade, "val", val);
            clr.children.push(Node::Element(shade));
        }
        let mut el = elem(ns::A, name);
        set_attr(&mut el, "idx", idx);
        el.children.push(Node::Element(clr));
        Node::Element(el)
    };
    let mut style = elem(ns::P, "style");
    style.children = vec![
        reference("lnRef", "2", "accent1", Some("15000")),
        reference("fillRef", "1", "accent1", None),
        reference("effectRef", "0", "accent1", None),
        reference("fontRef", "minor", "lt1", None),
    ];
    style
}

fn new_picture_xml(el: &EditableElement, id: i64, rel_id: &str) -> Element {
    let emu = EMU_PER_PIXEL as f64;
    let x = resolve_xfrm_emu(el.x, el.x_emu, emu);
    let y = resolve_xfrm_emu(el.y, el.y_emu, emu);
    let cx = resolve_xfrm_emu(el.width, el.width_emu, emu).max(1);
    let cy = resolve_xfrm_emu(el.height, el.height_emu, emu).max(1);

    let mut c_nv_pr = elem(ns::P, "cNvPr");
    set_attr(&mut c_nv_pr, "id", &id.to_string());
    set_attr(&mut c_nv_pr, "name", &format!("Picture {id}"));
    let mut nv = elem(ns::P, "nvPicPr");
    nv.children.push(Node::Element(c_nv_pr));
    nv.children.push(Node::Element(elem(ns::P, "cNvPicPr")));
    nv.children.push(Node::Element(elem(ns::P, "nvPr")));

    let mut blip = elem(ns::A, "blip");
    blip.attrs.push(Attr {
        ns: Some(ns::R.into()),
        local: "embed".to_owned(),
        value: rel_id.to_owned(),
    });
    let mut stretch = elem(ns::A, "stretch");
    stretch
        .children
        .push(Node::Element(elem(ns::A, "fillRect")));
    let mut blip_fill = elem(ns::P, "blipFill");
    blip_fill.children.push(Node::Element(blip));
    blip_fill.children.push(Node::Element(stretch));

    let mut off = elem(ns::A, "off");
    set_attr(&mut off, "x", &x.to_string());
    set_attr(&mut off, "y", &y.to_string());
    let mut ext = elem(ns::A, "ext");
    set_attr(&mut ext, "cx", &cx.to_string());
    set_attr(&mut ext, "cy", &cy.to_string());
    let mut xfrm = elem(ns::A, "xfrm");
    xfrm.children.push(Node::Element(off));
    xfrm.children.push(Node::Element(ext));
    let mut geom = elem(ns::A, "prstGeom");
    set_attr(&mut geom, "prst", "rect");
    geom.children.push(Node::Element(elem(ns::A, "avLst")));
    let mut sp_pr = elem(ns::P, "spPr");
    sp_pr.children.push(Node::Element(xfrm));
    sp_pr.children.push(Node::Element(geom));

    let mut pic = elem(ns::P, "pic");
    pic.children.push(Node::Element(nv));
    pic.children.push(Node::Element(blip_fill));
    pic.children.push(Node::Element(sp_pr));
    pic
}

const TABLE_URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/table";

fn new_table_frame(el: &EditableElement, id: i64) -> Element {
    let emu = EMU_PER_PIXEL as f64;
    let x = resolve_xfrm_emu(el.x, el.x_emu, emu);
    let y = resolve_xfrm_emu(el.y, el.y_emu, emu);
    let cx = resolve_xfrm_emu(el.width, el.width_emu, emu).max(1);
    let cy = resolve_xfrm_emu(el.height, el.height_emu, emu).max(1);

    let mut c_nv_pr = elem(ns::P, "cNvPr");
    set_attr(&mut c_nv_pr, "id", &id.to_string());
    set_attr(&mut c_nv_pr, "name", &format!("Table {id}"));
    let mut locks = elem(ns::A, "graphicFrameLocks");
    set_attr(&mut locks, "noGrp", "1");
    let mut c_nv_gf = elem(ns::P, "cNvGraphicFramePr");
    c_nv_gf.children.push(Node::Element(locks));
    let mut nv = elem(ns::P, "nvGraphicFramePr");
    nv.children.push(Node::Element(c_nv_pr));
    nv.children.push(Node::Element(c_nv_gf));
    nv.children.push(Node::Element(elem(ns::P, "nvPr")));

    let mut off = elem(ns::A, "off");
    set_attr(&mut off, "x", &x.to_string());
    set_attr(&mut off, "y", &y.to_string());
    let mut ext = elem(ns::A, "ext");
    set_attr(&mut ext, "cx", &cx.to_string());
    set_attr(&mut ext, "cy", &cy.to_string());
    let mut xfrm = elem(ns::P, "xfrm");
    xfrm.children.push(Node::Element(off));
    xfrm.children.push(Node::Element(ext));

    let tbl = elem(ns::A, "tbl");
    let mut data = elem(ns::A, "graphicData");
    set_attr(&mut data, "uri", TABLE_URI);
    data.children.push(Node::Element(tbl));
    let mut graphic = elem(ns::A, "graphic");
    graphic.children.push(Node::Element(data));

    let mut frame = elem(ns::P, "graphicFrame");
    frame.children.push(Node::Element(nv));
    frame.children.push(Node::Element(xfrm));
    frame.children.push(Node::Element(graphic));
    frame
}

/// PowerPoint's SVG picture: `a:blip/a:extLst/a:ext[@uri=SVG_EXT]/asvg:svgBlip/@r:embed` names the `.svg` part; the
/// blip's own `r:embed` is the PNG copy, left out when there is none.
fn add_svg_blip(pic: &mut Element, svg_rel: &str) {
    let Some(blip) = child_mut(pic, "blipFill", ns::P).and_then(|f| child_mut(f, "blip", ns::A))
    else {
        return;
    };
    blip.attrs
        .retain(|a| !(a.local == "embed" && a.ns.as_deref() == Some(ns::R) && a.value.is_empty()));
    let mut svg_blip = elem(SVG_NS, "svgBlip");
    svg_blip.attrs.push(Attr {
        ns: Some(ns::R.into()),
        local: "embed".to_owned(),
        value: svg_rel.to_owned(),
    });
    let mut ext = elem(ns::A, "ext");
    set_attr(&mut ext, "uri", SVG_EXT_URI);
    ext.children.push(Node::Element(svg_blip));
    let mut ext_lst = elem(ns::A, "extLst");
    ext_lst.children.push(Node::Element(ext));
    blip.children.push(Node::Element(ext_lst));
}

/// A video's or sound's picture (#1434), as PowerPoint writes one: `p:cNvPr/a:hlinkClick[@action=ppaction://media]`,
/// then `p:nvPr/a:videoFile|a:audioFile/@r:link` and `p:nvPr/p:extLst/p:ext/p14:media/@r:embed`, both naming the media
/// part.
fn add_media_refs(
    pic: &mut Element,
    kind: crate::edit::picture::MediaKind,
    link: &str,
    embed: &str,
) {
    let r_attr = |local: &str, value: &str| Attr {
        ns: Some(ns::R.into()),
        local: local.to_owned(),
        value: value.to_owned(),
    };
    let Some(nv) = child_mut(pic, "nvPicPr", ns::P) else {
        return;
    };
    if let Some(c_nv_pr) = child_mut(nv, "cNvPr", ns::P) {
        let mut click = elem(ns::A, "hlinkClick");
        click.attrs.push(r_attr("id", ""));
        set_attr(&mut click, "action", "ppaction://media");
        c_nv_pr.children.push(Node::Element(click));
    }
    let Some(nv_pr) = child_mut(nv, "nvPr", ns::P) else {
        return;
    };
    let file = match kind {
        crate::edit::picture::MediaKind::Video => "videoFile",
        crate::edit::picture::MediaKind::Audio => "audioFile",
    };
    let mut file_el = elem(ns::A, file);
    file_el.attrs.push(r_attr("link", link));
    nv_pr.children.push(Node::Element(file_el));
    let mut media = elem(P14, "media");
    media.attrs.push(r_attr("embed", embed));
    let mut ext = elem(ns::P, "ext");
    set_attr(&mut ext, "uri", P14_MEDIA_EXT_URI);
    ext.children.push(Node::Element(media));
    let mut ext_lst = elem(ns::P, "extLst");
    ext_lst.children.push(Node::Element(ext));
    nv_pr.children.push(Node::Element(ext_lst));
}

const P14_MEDIA_EXT_URI: &str = "{DAA4B4D4-6D71-4841-9C94-3DE7FCFB9230}";

const SVG_NS: &str = "http://schemas.microsoft.com/office/drawing/2016/SVG/main";
const SVG_EXT_URI: &str = "{96DAC541-7B7A-43D3-8B79-37D633B846F1}";

/// A `p:graphicFrame` holding a chart inserted this session (#1434): `c:chart/@r:id` names the
/// chart part `pic_rels` planned for it.
fn new_chart_frame(el: &EditableElement, id: i64, rel: &str) -> Element {
    let mut frame = new_table_frame(el, id);
    if let Some(Node::Element(nv)) = frame.children.first_mut() {
        if let Some(Node::Element(c_nv_pr)) = nv.children.first_mut() {
            set_attr(c_nv_pr, "name", &format!("Chart {id}"));
        }
    }
    let mut chart = elem(crate::edit::chart::CHART_URI, "chart");
    chart.attrs.push(Attr {
        ns: Some(ns::R.into()),
        local: "id".to_owned(),
        value: rel.to_owned(),
    });
    if let Some(Node::Element(graphic)) = frame.children.last_mut() {
        if let Some(Node::Element(data)) = graphic.children.first_mut() {
            set_attr(data, "uri", crate::edit::chart::CHART_URI);
            data.children.clear();
            data.children.push(Node::Element(chart));
        }
    }
    frame
}

/// A new SmartArt's graphic frame (#1442): `dgm:relIds` naming its data, layout, style and colour parts by the
/// space-separated relationship ids `rels` (`dm lo qs cs`).
fn new_diagram_frame(el: &EditableElement, id: i64, rels: &str) -> Element {
    const DGM: &str = "http://schemas.openxmlformats.org/drawingml/2006/diagram";
    let mut frame = new_table_frame(el, id);
    if let Some(Node::Element(nv)) = frame.children.first_mut() {
        if let Some(Node::Element(c_nv_pr)) = nv.children.first_mut() {
            set_attr(c_nv_pr, "name", el.name.as_deref().unwrap_or("Diagram"));
        }
    }
    let mut rel_ids = elem(DGM, "relIds");
    for (local, value) in ["dm", "lo", "qs", "cs"].into_iter().zip(rels.split(' ')) {
        rel_ids.attrs.push(Attr {
            ns: Some(ns::R.into()),
            local: local.to_owned(),
            value: value.to_owned(),
        });
    }
    if let Some(Node::Element(graphic)) = frame.children.last_mut() {
        if let Some(Node::Element(data)) = graphic.children.first_mut() {
            set_attr(data, "uri", DGM);
            data.children.clear();
            data.children.push(Node::Element(rel_ids));
        }
    }
    frame
}

/// Replace `a:tbl` grid and rows from the edited model. `a:tblPr` already on the
/// frame is kept so an existing table style id survives a row or column edit.
fn apply_table(shape: &mut Element, el: &EditableElement) -> Result<(), String> {
    if !el.table_authored {
        return Ok(());
    }
    let Some(model) = el.table.as_ref() else {
        return Ok(());
    };
    if shape.local != "graphicFrame" || shape.ns.as_deref() != Some(ns::P) {
        return Ok(());
    }
    let Some(data) =
        child_mut(shape, "graphic", ns::A).and_then(|g| child_mut(g, "graphicData", ns::A))
    else {
        return Ok(());
    };
    let tbl = ensure_child(data, "tbl", ns::A);
    let kept_pr = child_index(tbl, "tblPr", ns::A).and_then(|i| match &tbl.children[i] {
        Node::Element(pr) => Some(pr.clone()),
        Node::Text(_) => None,
    });
    let opened_rows = super::table_cells::source_rows(tbl);
    let opened_columns = super::table_cells::source_columns(tbl);
    tbl.children.clear();
    tbl.children
        .push(Node::Element(kept_pr.unwrap_or_else(default_tbl_pr)));
    tbl.children
        .push(Node::Element(table_grid(el, model, &opened_columns)));
    let mut row_ids = super::table_cells::FreshIds::for_rows(&opened_rows);
    for row in &model.rows {
        let mut tr = super::table_cells::table_row(row, &opened_rows)?;
        if row.fresh_row_id {
            row_ids.renew(&mut tr);
        }
        tbl.children.push(Node::Element(tr));
    }
    Ok(())
}

/// Table Style Options and the table style (#1427) on `a:tblPr`, written only when an edit changed them. An option
/// that is on is written `="1"` and one that is off is removed (off is the default); a style id replaces the
/// `a:tableStyleId` (or an inline `a:tableStyle`), and the rest of `a:tblPr` (fills, effects, extensions) stays.
fn apply_table_look(shape: &mut Element, el: &EditableElement) {
    let Some(look) = el.table_look.as_ref() else {
        return;
    };
    if el.table_look == el.orig_table_look {
        return;
    }
    if shape.local != "graphicFrame" || shape.ns.as_deref() != Some(ns::P) {
        return;
    }
    let Some(tbl) = child_mut(shape, "graphic", ns::A)
        .and_then(|g| child_mut(g, "graphicData", ns::A))
        .and_then(|d| child_mut(d, "tbl", ns::A))
    else {
        return;
    };
    if child_index(tbl, "tblPr", ns::A).is_none() {
        tbl.children.insert(0, Node::Element(elem(ns::A, "tblPr")));
    }
    let pr = child_mut(tbl, "tblPr", ns::A).expect("tblPr just inserted");
    for (name, on) in [
        ("firstRow", look.first_row),
        ("lastRow", look.last_row),
        ("firstCol", look.first_col),
        ("lastCol", look.last_col),
        ("bandRow", look.band_row),
        ("bandCol", look.band_col),
    ] {
        if on {
            set_attr(pr, name, "1");
        } else {
            remove_attr(pr, name);
        }
    }
    let orig_style = el
        .orig_table_look
        .as_ref()
        .and_then(|l| l.style_id.as_ref());
    if look.style_id.as_ref() == orig_style {
        return;
    }
    remove_children(pr, ns::A, &["tableStyleId", "tableStyle"]);
    if let Some(id) = look.style_id.as_deref() {
        let mut style = elem(ns::A, "tableStyleId");
        style.children.push(Node::Text(id.to_owned()));
        let at = child_index(pr, "extLst", ns::A).unwrap_or(pr.children.len());
        pr.children.insert(at, Node::Element(style));
    }
}

fn default_tbl_pr() -> Element {
    let mut pr = elem(ns::A, "tblPr");
    set_attr(&mut pr, "firstRow", "1");
    set_attr(&mut pr, "bandRow", "1");
    pr
}

/// The `a:tblGrid`. A column that came from the opened file is that `a:gridCol` (its extension list with `a16:colId`
/// stays), with the width the model gives it; one made by copying a column takes a new `a16:colId` in place of the
/// copied one, and a made-up column has none.
fn table_grid(
    el: &EditableElement,
    model: &crate::edit::table::TableModel,
    opened: &[Element],
) -> Element {
    let mut grid = elem(ns::A, "tblGrid");
    let mut col_ids = super::table_cells::FreshIds::for_columns(opened);
    for (i, width) in column_emus(el, model).into_iter().enumerate() {
        let column = model.columns.get(i);
        let mut col = column
            .and_then(|c| c.source_col)
            .and_then(|s| opened.get(s))
            .cloned()
            .unwrap_or_else(|| elem(ns::A, "gridCol"));
        set_attr(&mut col, "w", &width.to_string());
        if column.is_some_and(|c| c.fresh_col_id) {
            col_ids.renew(&mut col);
        }
        grid.children.push(Node::Element(col));
    }
    grid
}

fn column_emus(el: &EditableElement, model: &crate::edit::table::TableModel) -> Vec<i64> {
    let width = resolve_xfrm_emu(el.width, el.width_emu, EMU_PER_PIXEL as f64).max(1);
    let mut fracs = model.column_widths.clone();
    if fracs.is_empty() {
        let n = model
            .rows
            .iter()
            .map(|row| row.cells.len())
            .max()
            .unwrap_or(1)
            .max(1);
        fracs = vec![1.0 / n as f64; n];
    }
    let sum: f64 = fracs.iter().copied().sum();
    let sum = if sum > 0.0 { sum } else { 1.0 };
    let mut used = 0i64;
    let last = fracs.len().saturating_sub(1);
    fracs
        .iter()
        .enumerate()
        .map(|(i, frac)| {
            if i == last {
                (width - used).max(1)
            } else {
                let w = ((frac / sum) * width as f64).round() as i64;
                let w = w.max(1).min(width - used - (last - i) as i64);
                let w = w.max(1);
                used += w;
                w
            }
        })
        .collect()
}

#[derive(Clone, Copy)]
enum IdTarget {
    Group,
    Shape(usize),
}

/// Shape-id repair that can mutate the spTree group id and the extracted shapes.
///
/// Two passes: the first renumber writes through a shared node (every alias sees
/// the new id); the second pass treats that repeated id as a duplicate again.
fn repair_shape_ids_mut(
    sp_tree: &mut Element,
    nodes: &mut [Element],
    order: &[usize],
) -> Vec<IdRename> {
    let mut renames = Vec::new();
    for _ in 0..2 {
        let reads = collect_ids(sp_tree, nodes, order);
        let assignments = plan_repairs(&reads);
        for (entry, target, id) in assignments {
            let text = id.to_string();
            if let (Some(unit), Some(old)) = (entry.checked_sub(1), reads[entry].id) {
                renames.push(IdRename { unit, old, new: id });
            }
            match target {
                IdTarget::Group => {
                    if let Some(c) = grp_cnv_mut(sp_tree) {
                        set_attr(c, "id", &text);
                    }
                }
                IdTarget::Shape(idx) => {
                    if let Some(c) = cnv_pr_mut(&mut nodes[idx]) {
                        set_attr(c, "id", &text);
                    }
                }
            }
        }
    }
    renames
}

/// A shape id changed on save: `unit` is the top-level shape (index into the saved order).
struct IdRename {
    unit: usize,
    old: i64,
    new: i64,
}

/// Renumber any `p:cNvPr/@id` (nested group children included) that is missing, zero or
/// already used earlier in document order. Fresh ids continue from the largest id on the slide.
fn dedupe_nested_ids(
    sp_tree: &Element,
    units: &mut [Element],
    renames: &mut Vec<IdRename>,
    aliased: &[bool],
) {
    fn visit(
        el: &mut Element,
        unit: usize,
        used: &mut HashSet<i64>,
        max_id: &mut i64,
        renames: &mut Vec<IdRename>,
        alias: bool,
    ) {
        if let Some(c) = cnv_pr_mut(el) {
            let id = attr(c, "id").and_then(parse_shape_id);
            match id {
                Some(id) if id != 0 && used.insert(id) => {}
                Some(id) if id != 0 && alias => {}
                other => {
                    *max_id += 1;
                    used.insert(*max_id);
                    set_attr(c, "id", &max_id.to_string());
                    if let Some(old) = other {
                        renames.push(IdRename {
                            unit,
                            old,
                            new: *max_id,
                        });
                    }
                }
            }
        }
        if el.local == "grpSp" {
            for child in &mut el.children {
                if let Node::Element(c) = child {
                    visit(c, unit, used, max_id, renames, alias);
                }
            }
        }
    }
    fn max_of(el: &Element, max_id: &mut i64) {
        if let Some(id) = cnv_pr_ref(el)
            .and_then(|c| attr(c, "id"))
            .and_then(parse_shape_id)
        {
            *max_id = (*max_id).max(id);
        }
        if el.local == "grpSp" {
            for child in &el.children {
                if let Node::Element(c) = child {
                    max_of(c, max_id);
                }
            }
        }
    }
    let mut used: HashSet<i64> = HashSet::new();
    let mut max_id = 0i64;
    if let Some(id) = child_ref(sp_tree, "nvGrpSpPr", ns::P)
        .and_then(|nv| child_ref(nv, "cNvPr", ns::P))
        .and_then(|c| attr(c, "id"))
        .and_then(parse_shape_id)
    {
        used.insert(id);
        max_id = id;
    }
    for unit in units.iter() {
        max_of(unit, &mut max_id);
    }
    for (i, unit) in units.iter_mut().enumerate() {
        let alias = aliased.get(i).copied().unwrap_or(false);
        visit(unit, i, &mut used, &mut max_id, renames, alias);
    }
}

/// A copied connector keeps `a:stCxn` / `a:endCxn` on the shapes it was glued to. Point a reference
/// at the copy of that shape only when both were copied by the same duplicate or paste (same copy
/// group at the top level; the same group copy for connectors nested in a copied group). A shape that
/// was not copied alongside keeps the original reference.
fn remap_copied_connectors(
    units: &mut [Element],
    renames: &[IdRename],
    copy_info: &[(Option<u64>, Option<i64>)],
) {
    fn set_refs(el: &mut Element, mut resolve: impl FnMut(i64) -> Option<i64>) {
        let Some(nv) = child_mut(el, "nvCxnSpPr", ns::P) else {
            return;
        };
        let Some(c_cxn) = child_mut(nv, "cNvCxnSpPr", ns::P) else {
            return;
        };
        for tag in ["stCxn", "endCxn"] {
            let Some(r) = child_mut(c_cxn, tag, ns::A) else {
                continue;
            };
            let Some(target) = attr(r, "id").and_then(parse_shape_id) else {
                continue;
            };
            if let Some(new) = resolve(target) {
                set_attr(r, "id", &new.to_string());
            }
        }
    }
    /// Connectors inside a copied group: the group is one copy set, so a rename of X in this
    /// unit is the copy of X.
    fn nested(el: &mut Element, unit: usize, renames: &[IdRename]) {
        if el.local == "grpSp" {
            for child in &mut el.children {
                if let Node::Element(c) = child {
                    nested(c, unit, renames);
                }
            }
            return;
        }
        if el.local != "cxnSp" {
            return;
        }
        let own = cnv_pr_ref(el)
            .and_then(|c| attr(c, "id"))
            .and_then(parse_shape_id);
        if !own.is_some_and(|id| renames.iter().any(|rn| rn.unit == unit && rn.new == id)) {
            return;
        }
        set_refs(el, |x| {
            renames
                .iter()
                .find(|rn| rn.unit == unit && rn.old == x)
                .map(|rn| rn.new)
        });
    }
    let finals: Vec<Option<i64>> = units
        .iter()
        .map(|u| {
            cnv_pr_ref(u)
                .and_then(|c| attr(c, "id"))
                .and_then(parse_shape_id)
        })
        .collect();
    for (i, unit) in units.iter_mut().enumerate() {
        if unit.local == "grpSp" {
            nested(unit, i, renames);
        } else if unit.local == "cxnSp" {
            let Some((Some(group), _)) = copy_info.get(i).copied() else {
                continue;
            };
            set_refs(unit, |x| {
                copy_info
                    .iter()
                    .enumerate()
                    .find(|(j, (g, src))| *j != i && *g == Some(group) && *src == Some(x))
                    .and_then(|(j, _)| finals.get(j).copied().flatten())
            });
        }
    }
}

/// Write what each line is attached to where an edit changed it: `a:stCxn` / `a:endCxn` with the id the shape is saved
/// with. The members of a group are written too, when they line up with the model's.
fn write_glue(units: &mut [Element], elements: &[EditableElement]) {
    fn changed(el: &EditableElement) -> bool {
        (0..2).any(|k| wanted(el, k) != file_ref(el, k)) || el.children.iter().any(changed)
    }
    fn wanted(el: &EditableElement, k: usize) -> Option<(&str, u32)> {
        el.glue[k].as_ref().map(|g| (g.to.as_str(), g.site))
    }
    fn file_ref(el: &EditableElement, k: usize) -> Option<(&str, u32)> {
        el.file_glue[k].as_ref().map(|(to, i)| (to.as_str(), *i))
    }
    /// How many shapes of its own the group `node` has.
    fn members(node: &Element) -> usize {
        let shape =
            |c: &&Node| matches!(c, Node::Element(e) if SHAPE_LOCALS.contains(&e.local.as_str()));
        node.children.iter().filter(shape).count()
    }
    fn ids<'a>(unit: &Element, el: &'a EditableElement, out: &mut HashMap<&'a str, String>) {
        if let Some(id) = cnv_pr_ref(unit).and_then(|c| attr(c, "id")) {
            out.insert(&el.id, id.to_owned());
        }
        if unit.local == "grpSp" && members(unit) == el.children.len() {
            let shapes = unit.children.iter().filter_map(|c| match c {
                Node::Element(e) if SHAPE_LOCALS.contains(&e.local.as_str()) => Some(e),
                _ => None,
            });
            for (node, child) in shapes.zip(&el.children) {
                ids(node, child, out);
            }
        }
    }
    fn write(unit: &mut Element, el: &EditableElement, ids: &HashMap<&str, String>) {
        if unit.local == "grpSp" {
            if members(unit) == el.children.len() {
                let shapes = unit.children.iter_mut().filter_map(|c| match c {
                    Node::Element(e) if SHAPE_LOCALS.contains(&e.local.as_str()) => Some(e),
                    _ => None,
                });
                for (node, child) in shapes.zip(&el.children) {
                    write(node, child, ids);
                }
            }
            return;
        }
        let Some(nv) =
            child_mut(unit, "nvCxnSpPr", ns::P).and_then(|nv| child_mut(nv, "cNvCxnSpPr", ns::P))
        else {
            return;
        };
        for (k, tag) in ["stCxn", "endCxn"].into_iter().enumerate() {
            let want = wanted(el, k);
            if want == file_ref(el, k) {
                continue;
            }
            remove_children(nv, ns::A, &[tag]);
            let Some((id, site)) = want.and_then(|(to, site)| Some((ids.get(to)?, site))) else {
                continue;
            };
            let mut end = elem(ns::A, tag);
            set_attr(&mut end, "id", id);
            set_attr(&mut end, "idx", &site.to_string());
            // After the locks, the start before the end.
            let before = |c: &Node| matches!(c, Node::Element(e) if e.local == "cxnSpLocks" || (k == 1 && e.local == "stCxn"));
            let at = nv.children.iter().rposition(before).map_or(0, |i| i + 1);
            nv.children.insert(at, Node::Element(end));
        }
    }
    if !elements.iter().any(changed) {
        return;
    }
    let mut final_ids = HashMap::new();
    for (unit, el) in units.iter().zip(elements) {
        ids(unit, el, &mut final_ids);
    }
    for (unit, el) in units.iter_mut().zip(elements) {
        write(unit, el, &final_ids);
    }
}

struct IdRead {
    target: IdTarget,
    id: Option<i64>,
}

fn collect_ids(sp_tree: &Element, nodes: &[Element], order: &[usize]) -> Vec<IdRead> {
    let mut out = Vec::new();
    let grp = child_ref(sp_tree, "nvGrpSpPr", ns::P)
        .and_then(|nv| child_ref(nv, "cNvPr", ns::P))
        .and_then(|c| attr(c, "id"))
        .and_then(parse_shape_id);
    out.push(IdRead {
        target: IdTarget::Group,
        id: grp,
    });
    for &idx in order {
        let id = cnv_pr_ref(&nodes[idx]).and_then(|c| attr(c, "id").and_then(parse_shape_id));
        out.push(IdRead {
            target: IdTarget::Shape(idx),
            id,
        });
    }
    out
}

fn plan_repairs(entries: &[IdRead]) -> Vec<(usize, IdTarget, i64)> {
    let mut used: HashSet<i64> = HashSet::new();
    let mut max_id = 0i64;
    let mut invalid: Vec<usize> = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        match entry.id {
            Some(id) if id != 0 && used.insert(id) => {
                max_id = max_id.max(id);
            }
            _ => invalid.push(i),
        }
    }
    let mut assigned = Vec::new();
    for i in invalid {
        max_id += 1;
        used.insert(max_id);
        assigned.push((i, entries[i].target, max_id));
    }
    assigned
}

fn parse_shape_id(value: &str) -> Option<i64> {
    let text = value.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let id: i64 = text.parse().ok()?;
    if (0..=u32::MAX as i64).contains(&id) {
        Some(id)
    } else {
        None
    }
}

fn cnv_pr_ref(shape: &Element) -> Option<&Element> {
    for nv_local in [
        "nvSpPr",
        "nvPicPr",
        "nvCxnSpPr",
        "nvGraphicFramePr",
        "nvGrpSpPr",
    ] {
        if let Some(nv) = child_ref(shape, nv_local, ns::P) {
            if let Some(c) = child_ref(nv, "cNvPr", ns::P) {
                return Some(c);
            }
        }
    }
    None
}

fn cnv_pr_mut(shape: &mut Element) -> Option<&mut Element> {
    let nv_local = [
        "nvSpPr",
        "nvPicPr",
        "nvCxnSpPr",
        "nvGraphicFramePr",
        "nvGrpSpPr",
    ]
    .into_iter()
    .find(|local| child_index(shape, local, ns::P).is_some())?;
    let nv_i = child_index(shape, nv_local, ns::P)?;
    let nv = match &mut shape.children[nv_i] {
        Node::Element(el) => el,
        Node::Text(_) => return None,
    };
    let c_i = child_index(nv, "cNvPr", ns::P)?;
    match &mut nv.children[c_i] {
        Node::Element(el) => Some(el),
        Node::Text(_) => None,
    }
}

fn grp_cnv_mut(sp_tree: &mut Element) -> Option<&mut Element> {
    let nv = child_mut(sp_tree, "nvGrpSpPr", ns::P)?;
    child_mut(nv, "cNvPr", ns::P)
}

pub(super) fn elem(uri: &str, local: &str) -> Element {
    Element {
        ns: Some(uri.into()),
        local: local.to_owned(),
        attrs: Vec::new(),
        children: Vec::new(),
    }
}

fn child_index(el: &Element, local: &str, uri: &str) -> Option<usize> {
    el.children.iter().position(|n| match n {
        Node::Element(e) => e.local == local && e.ns.as_deref() == Some(uri),
        _ => false,
    })
}

pub(super) fn child_ref<'a>(el: &'a Element, local: &str, uri: &str) -> Option<&'a Element> {
    let i = child_index(el, local, uri)?;
    match &el.children[i] {
        Node::Element(e) => Some(e),
        _ => None,
    }
}

pub(super) fn child_mut<'a>(
    el: &'a mut Element,
    local: &str,
    uri: &str,
) -> Option<&'a mut Element> {
    let i = child_index(el, local, uri)?;
    match &mut el.children[i] {
        Node::Element(e) => Some(e),
        _ => None,
    }
}

/// A placeholder often has no `a:xfrm`. Paste needs one so the copy's box is written
/// without changing the source shape.
fn ensure_own_xfrm(shape: &mut Element) {
    ensure_child(shape, "spPr", ns::P);
    {
        let sp_pr = child_mut(shape, "spPr", ns::P).expect("spPr");
        ensure_child(sp_pr, "xfrm", ns::A);
    }
    let sp_pr = child_mut(shape, "spPr", ns::P).expect("spPr");
    let xfrm = child_mut(sp_pr, "xfrm", ns::A).expect("xfrm");
    let _ = ensure_child(xfrm, "off", ns::A);
    let _ = ensure_child(xfrm, "ext", ns::A);
}

fn ensure_child<'a>(el: &'a mut Element, local: &str, uri: &str) -> &'a mut Element {
    if child_index(el, local, uri).is_none() {
        el.children.push(Node::Element(elem(uri, local)));
    }
    child_mut(el, local, uri).expect("child just inserted")
}

fn has_child(el: &Element, local: &str, uri: &str) -> bool {
    child_index(el, local, uri).is_some()
}

pub(super) fn remove_children(el: &mut Element, uri: &str, locals: &[&str]) {
    el.children.retain(|n| match n {
        Node::Element(e) => !(e.ns.as_deref() == Some(uri) && locals.contains(&e.local.as_str())),
        _ => true,
    });
}

pub(super) fn attr<'a>(el: &'a Element, local: &str) -> Option<&'a str> {
    el.attrs
        .iter()
        .find(|a| a.ns.is_none() && a.local == local)
        .map(|a| a.value.as_str())
}

pub(super) fn remove_attr(el: &mut Element, local: &str) {
    el.attrs.retain(|a| !(a.ns.is_none() && a.local == local));
}

pub(super) fn set_attr(el: &mut Element, local: &str, value: &str) {
    if let Some(a) = el
        .attrs
        .iter_mut()
        .find(|a| a.ns.is_none() && a.local == local)
    {
        a.value = value.to_owned();
        return;
    }
    el.attrs.push(Attr {
        ns: None,
        local: local.to_owned(),
        value: value.to_owned(),
    });
}

pub(super) fn set_text(el: &mut Element, text: &str) {
    el.children.retain(|n| !matches!(n, Node::Text(_)));
    if !text.is_empty() {
        el.children.push(Node::Text(text.to_owned()));
    }
}

fn hex_val(color: &str) -> String {
    color.trim().trim_start_matches('#').to_owned()
}

fn walk(el: &Element, f: &mut impl FnMut(&Element)) {
    f(el);
    for child in &el.children {
        if let Node::Element(e) = child {
            walk(e, f);
        }
    }
}

pub(super) fn write_xml(root: &Element) -> String {
    let mut out = String::new();
    write_el(root, &mut out, true, &mut Vec::new());
    out
}

fn write_el(el: &Element, out: &mut String, is_root: bool, scope: &mut Vec<String>) {
    let mark = scope.len();
    let mut decls = String::new();
    let pfx = prefix(el.ns.as_deref(), scope, &mut decls);
    out.push('<');
    out.push_str(&pfx);
    out.push_str(&el.local);
    if is_root {
        out.push_str(" xmlns:a=\"");
        out.push_str(ns::A);
        out.push_str("\" xmlns:r=\"");
        out.push_str(ns::R);
        out.push_str("\" xmlns:p=\"");
        out.push_str(ns::P);
        out.push('"');
    }
    let attr_prefixes: Vec<String> = el
        .attrs
        .iter()
        .map(|attr| prefix(attr.ns.as_deref(), scope, &mut decls))
        .collect();
    // Markup compatibility names namespaces by prefix inside attribute values (`mc:Choice Requires="p14"`,
    // `mc:Ignorable="p14 v"`): each must be declared where it is named, or PowerPoint reports the part as corrupt.
    for attr in &el.attrs {
        let named =
            (el.ns.as_deref() == Some(ns::MC) && attr.local == "Requires" && attr.ns.is_none())
                || (attr.ns.as_deref() == Some(ns::MC) && attr.local == "Ignorable");
        if named {
            for p in attr.value.split_whitespace() {
                if let Some(uri) = known_prefix_uri(p) {
                    prefix(Some(uri), scope, &mut decls);
                }
            }
        }
    }
    out.push_str(&decls);
    for (attr, apfx) in el.attrs.iter().zip(&attr_prefixes) {
        if attr.local.starts_with("xmlns") {
            continue;
        }
        out.push(' ');
        out.push_str(apfx);
        out.push_str(&attr.local);
        out.push_str("=\"");
        push_escaped(&attr.value, out, true);
        out.push('"');
    }
    let has_child = el.children.iter().any(|c| match c {
        Node::Text(t) => !t.is_empty(),
        Node::Element(_) => true,
    });
    if !has_child {
        out.push_str("/>");
        scope.truncate(mark);
        return;
    }
    out.push('>');
    for child in &el.children {
        match child {
            Node::Text(t) => push_escaped(t, out, false),
            Node::Element(e) => write_el(e, out, false, scope),
        }
    }
    out.push_str("</");
    out.push_str(&pfx);
    out.push_str(&el.local);
    out.push('>');
    scope.truncate(mark);
}

/// Prefix (with its colon) for a namespace. The slide root declares `a`, `r` and `p`; any other
/// namespace (`a16:creationId`, `p14:`, `a14:` extension content) is declared on the first element
/// that uses it, so a verbatim copy of a shape keeps its extension elements in their namespace.
fn prefix(uri: Option<&str>, scope: &mut Vec<String>, decls: &mut String) -> String {
    let uri = match uri {
        None => return String::new(),
        Some(ns::P) => return "p:".into(),
        Some(ns::A) => return "a:".into(),
        Some(ns::R) => return "r:".into(),
        Some("http://www.w3.org/XML/1998/namespace") => return "xml:".into(),
        Some(uri) => uri,
    };
    let name = match uri {
        ns::MC => "mc",
        ns::M => "m",
        "http://schemas.microsoft.com/office/drawing/2014/main" => "a16",
        "http://schemas.microsoft.com/office/drawing/2010/main" => "a14",
        "http://schemas.microsoft.com/office/drawing/2012/main" => "a15",
        "http://schemas.microsoft.com/office/powerpoint/2010/main" => "p14",
        "http://schemas.microsoft.com/office/powerpoint/2012/main" => "p15",
        "http://schemas.microsoft.com/office/powerpoint/2015/main" => "p153",
        "http://schemas.microsoft.com/office/powerpoint/2017/10/main" => "p1710",
        "http://schemas.microsoft.com/office/drawing/2018/sketchyshapes" => "ask",
        "http://schemas.openxmlformats.org/drawingml/2006/diagram" => "dgm",
        "http://schemas.openxmlformats.org/drawingml/2006/chart" => "c",
        "http://schemas.microsoft.com/office/drawing/2016/SVG/main" => "asvg",
        "http://schemas.openxmlformats.org/drawingml/2006/picture" => "pic",
        "urn:schemas-microsoft-com:vml" => "v",
        "urn:schemas-microsoft-com:office:office" => "o",
        _ => "",
    };
    let name = if name.is_empty() {
        // FNV-1a keeps the generated prefix stable for a given uri.
        let hash = uri.bytes().fold(0x811c_9dc5u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
        });
        format!("n{:06x}", hash & 0x00ff_ffff)
    } else {
        name.to_owned()
    };
    if !scope.contains(&name) {
        decls.push_str(&format!(" xmlns:{name}=\"{uri}\""));
        scope.push(name.clone());
    }
    format!("{name}:")
}

/// The namespace `prefix` stands for in [`prefix`]'s table, for the prefixes markup compatibility names by value.
fn known_prefix_uri(prefix: &str) -> Option<&'static str> {
    Some(match prefix {
        "a16" => "http://schemas.microsoft.com/office/drawing/2014/main",
        "m" => ns::M,
        "a14" => "http://schemas.microsoft.com/office/drawing/2010/main",
        "a15" => "http://schemas.microsoft.com/office/drawing/2012/main",
        "p14" => "http://schemas.microsoft.com/office/powerpoint/2010/main",
        "p15" => "http://schemas.microsoft.com/office/powerpoint/2012/main",
        "p153" => "http://schemas.microsoft.com/office/powerpoint/2015/main",
        "p1710" => "http://schemas.microsoft.com/office/powerpoint/2017/10/main",
        "ask" => "http://schemas.microsoft.com/office/drawing/2018/sketchyshapes",
        "v" => "urn:schemas-microsoft-com:vml",
        "o" => "urn:schemas-microsoft-com:office:office",
        _ => return None,
    })
}

fn push_escaped(text: &str, out: &mut String, attr: bool) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::host::{EditableElement, EditableSlide};

    // Catches: a paragraph alignment the user set being dropped silently on save when the model and the file disagree
    // on the paragraph count (or the shape has no text body), instead of refusing the save.
    #[test]
    fn catches_paragraph_alignment_dropped_when_paragraph_counts_differ() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
<p:cSld><p:spTree>
<p:sp><p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:t>one</a:t></a:r></a:p></p:txBody></p:sp>
<p:sp><p:spPr/></p:sp>
</p:spTree></p:cSld>
</p:sld>"#;
        let mut nodes = source_nodes(xml).expect("parse");
        let mut el = EditableElement::blank("shape-7", "shape");
        let mut first = crate::edit::shapes::TextSegmentSnap {
            text: "one".into(),
            align: Some("center".into()),
            ..Default::default()
        };
        let sep = crate::edit::shapes::TextSegmentSnap {
            text: "\n".into(),
            is_paragraph_break: true,
            ..Default::default()
        };
        let second = crate::edit::shapes::TextSegmentSnap {
            text: "two".into(),
            ..Default::default()
        };
        el.text_segments = vec![first.clone(), sep, second];
        let err = apply_paragraph_aligns(&mut nodes[0], &el).expect_err("2 vs 1 paragraphs");
        assert!(
            err.contains("shape-7") && err.contains('2') && err.contains('1'),
            "{err}"
        );
        let err = apply_paragraph_aligns(&mut nodes[1], &el).expect_err("no txBody");
        assert!(err.contains("shape-7") && err.contains("p:txBody"), "{err}");
        first.align = Some("sideways".into());
        el.text_segments = vec![first];
        let err = apply_paragraph_aligns(&mut nodes[0], &el).expect_err("unknown token");
        assert!(err.contains("sideways"), "{err}");
    }

    // Catches: patchShapeGeometry lost when shape has empty <p:spPr/> (no <a:xfrm>).
    #[test]
    fn apply_xfrm_creates_xfrm_when_absent() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
<p:cSld><p:spTree>
<p:sp><p:spPr/><p:txBody><a:bodyPr/><a:p/></p:txBody></p:sp>
</p:spTree></p:cSld>
</p:sld>"#;
        let mut el = EditableElement::blank("test-id", "shape");
        el.x = 40.0;
        el.y = 60.0;
        el.width = 280.0;
        el.height = 90.0;
        el.source_sp_index = Some(0);
        el.set_box(el.x, el.y, el.width, el.height, el.rotation);
        let slide = EditableSlide {
            id: "ppt/slides/slide1.xml".into(),
            path: "ppt/slides/slide1.xml".into(),
            notes: None,
            elements: vec![el],
            source_slide_id: None,
            layout_target: None,
            hidden: false,
            background: None,
            hide_master_shapes: None,
            transition: None,
            transition_dirty: false,
            animations: Vec::new(),
            animations_dirty: false,
            section: None,
            comments: Vec::new(),
            comments_dirty: false,
        };
        let mut next_id = 100i64;
        let result = rewrite_slide_with_pics(xml, &slide, &mut next_id, &Default::default())
            .expect("rewrite");
        // x=40px * 9525 EMU/px = 381000; y=60px * 9525 = 571500
        assert!(
            result.contains("<a:off x=\"381000\" y=\"571500\""),
            "{result}"
        );
        assert!(
            result.contains("<a:ext cx=\"2667000\" cy=\"857250\""),
            "{result}"
        );
    }

    /// The text of the `a:r` / `a:fld` runs of the shape's one paragraph, a field as `[cached]`.
    fn run_texts(shape: &Element) -> Vec<String> {
        let tx = child_ref(shape, "txBody", ns::P).expect("txBody");
        let p = child_ref(tx, "p", ns::A).expect("p");
        p.children
            .iter()
            .filter_map(|n| match n {
                Node::Element(r) if is_a(r, "r") => Some(run_text(r)),
                Node::Element(r) if is_a(r, "fld") => Some(format!("[{}]", run_text(r))),
                _ => None,
            })
            .collect()
    }

    // Catches: typing next to a slide-number field landing in its cached text, or the save turning
    // the `a:fld` into a plain run (losing its id and type) when the paragraph is rebuilt.
    #[test]
    fn text_next_to_a_field_never_enters_it_and_the_field_survives_a_rebuild() {
        use crate::edit::shapes::{remap_text_to_segments, stored_text_of, FIELD_CHAR};
        let xml = r#"<p:sp xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:txBody><a:bodyPr/><a:p><a:r><a:t>one </a:t></a:r><a:fld id="{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}" type="slidenum"><a:rPr lang="en-US"/><a:t>12</a:t></a:fld><a:r><a:t> two</a:t></a:r></a:p></p:txBody></p:sp>"#;
        let shape = parse_xml_str(xml).expect("xml").root;
        let segments = crate::edit::text::parse_editor_text(
            child_ref(&shape, "txBody", ns::P).expect("txBody"),
        )
        .segments;
        let written = |new_text: &str| {
            let mut shape = shape.clone();
            let mut el = EditableElement::blank("t", "shape");
            el.text_body = true;
            el.text_segments = remap_text_to_segments(new_text, &segments, None);
            el.text = Some(stored_text_of(&el.text_segments));
            write_text(&mut shape, &el).expect("write");
            let tx = child_ref(&shape, "txBody", ns::P).expect("txBody");
            let fld = child_ref(child_ref(tx, "p", ns::A).expect("p"), "fld", ns::A).map(|f| {
                (
                    attr(f, "id").map(str::to_owned),
                    attr(f, "type").map(str::to_owned),
                )
            });
            (run_texts(&shape), fld)
        };
        let f = FIELD_CHAR;
        // After the field: the field text stays "12", the text lands in the run after it.
        let (runs, fld) = written(&format!("one {f}Q two"));
        assert_eq!(runs, ["one ", "[12]", "Q two"]);
        let (id, ty) = fld.expect("fld kept");
        assert_eq!(
            id.as_deref(),
            Some("{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}")
        );
        assert_eq!(ty.as_deref(), Some("slidenum"));
        // Before the field.
        assert_eq!(
            written(&format!("one Q{f} two")).0,
            ["one Q", "[12]", " two"]
        );
        // Removing the run after the field changes the run count: the paragraph is rebuilt and the
        // field element still comes back whole.
        let (runs, fld) = written(&format!("one {f}"));
        assert_eq!(runs, ["one ", "[12]"]);
        assert_eq!(fld.expect("fld kept").1.as_deref(), Some("slidenum"));
        // Deleting the field itself removes it.
        assert_eq!(written("one  two").0, ["one ", " two"]);
    }

    #[test]
    fn a_level_change_writes_lvl_on_that_paragraph_only_and_drops_its_indent() {
        // Catches: Tab with the caret in paragraph 3 rewriting paragraph 1, or a demoted paragraph keeping an
        // explicit marL / indent that overrides the level's list style (a text box has none: its list moves in whole).
        use crate::edit::text::{parse_editor_text, plan_level_change, set_paragraph_level};
        let xml = r#"<p:sp xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:txBody><a:bodyPr/><a:p><a:pPr marL="342900" indent="-342900"/><a:r><a:t>one</a:t></a:r></a:p><a:p><a:r><a:t>two</a:t></a:r></a:p><a:p><a:pPr marL="342900" indent="-342900"><a:buChar char="x"/></a:pPr><a:r><a:t>three</a:t></a:r></a:p></p:txBody></p:sp>"#;
        let mut shape = parse_xml_str(xml).expect("xml").root;
        let mut el = EditableElement::blank("t", "shape");
        el.text_body = true;
        el.loaded_ph = Some(crate::edit::host::LoadedPh {
            type_: Some("body".to_owned()),
            idx: None,
        });
        el.text_segments =
            parse_editor_text(child_ref(&shape, "txBody", ns::P).expect("txBody")).segments;
        for (p, level) in plan_level_change(&el, Some(2), Some(2), 1).expect("plan") {
            set_paragraph_level(&mut el, p, level).expect("set");
        }
        apply_paragraph_levels(&mut shape, &el);
        let out = write_xml(&shape);
        assert!(
            out.contains(r#"<a:p><a:pPr indent="-342900" marL="342900"/><a:r><a:t>one</a:t>"#),
            "paragraph 1 changed: {out}"
        );
        assert!(
            out.contains(r#"<a:pPr lvl="1"><a:buChar char="x"/></a:pPr><a:r><a:t>three"#),
            "paragraph 3 not demoted without its marL / indent: {out}"
        );
        assert!(
            out.contains("<a:p><a:r><a:t>two</a:t>"),
            "paragraph 2 changed: {out}"
        );
        // The same paragraph in a text box keeps the space between its marker and its text, one level in.
        let mut el = EditableElement::blank("t", "shape");
        el.text_body = true;
        let mut shape = parse_xml_str(xml).expect("xml").root;
        el.text_segments =
            parse_editor_text(child_ref(&shape, "txBody", ns::P).expect("txBody")).segments;
        set_paragraph_level(&mut el, 2, 1).expect("set");
        apply_later_paragraph_indents(&mut shape, &el);
        apply_paragraph_levels(&mut shape, &el);
        let out = write_xml(&shape);
        assert!(
            out.contains(r#"<a:pPr indent="-342900" marL="800100" lvl="1"><a:buChar"#),
            "{out}"
        );
    }
}
