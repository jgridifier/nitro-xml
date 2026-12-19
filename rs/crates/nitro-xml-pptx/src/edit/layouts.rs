// SPDX-License-Identifier: MIT
//! Slide layouts as the New Slide and Layout galleries use them (#1172): picking a layout by index or name,
//! adding a slide with it, applying it to a slide (placeholders follow PowerPoint), and the preview deck the
//! galleries render their thumbnails from.
//!
//! A layout is addressed by its place in the deck's layout list (the masters' `sldLayoutIdLst` order,
//! 0-based) or by its `p:cSld/@name`. Anything else is refused and the deck is left as it was.

use std::collections::BTreeSet;

use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::write::PackageWriter;
use serde_json::Value;

use super::host::{EditableElement, LoadedPh, PlaceholderSnap, PptxHost};
use crate::presentation::{LayoutChoice, NewSlidePlaceholder};

/// Grey of an unfilled placeholder's prompt and dashed outline in a layout preview (PowerPoint draws both light).
const PREVIEW_TEXT: &str = "888888";
const PREVIEW_OUTLINE: &str = "B8B8B8";

/// Which layout a command names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutPick {
    Index(usize),
    Name(String),
}

/// The layout a command's arguments name. `Ok(None)` is the argument-less form (the embedded toolbar, shortcuts),
/// which keeps its old behaviour. `{"layout": <index>}` and `{"layout": "<name>"}` pick one; an empty name, a negative
/// or fractional number, or any other type is refused here, before anything runs.
pub fn layout_pick(id: &str, args: &Value) -> Result<Option<LayoutPick>, EditError> {
    let Some(v) = args.get("layout") else {
        return Ok(None);
    };
    let bad = |why: &str| EditError::refused("bad_layout", format!("{id}: {why}"));
    match v {
        Value::Number(n) => n
            .as_u64()
            .map(|i| Some(LayoutPick::Index(i as usize)))
            .ok_or_else(|| bad("layout index must be a whole number, 0 or more")),
        Value::String(s) => {
            let name = s.trim();
            if name.is_empty() {
                Err(bad("layout is empty"))
            } else {
                Ok(Some(LayoutPick::Name(name.to_owned())))
            }
        }
        _ => Err(bad("layout must be an index or a name")),
    }
}

/// Placeholder type with the family PowerPoint matches on: a title is a title whether or not it is a centred one, and
/// a subtitle, an untyped content placeholder and a body all take text.
fn family(type_: Option<&str>) -> String {
    match type_.map(str::to_ascii_lowercase).as_deref() {
        None | Some("body" | "obj" | "subtitle") => "content".to_owned(),
        Some("title" | "ctrtitle") => "title".to_owned(),
        Some(other) => other.to_owned(),
    }
}

fn same_idx(a: Option<&str>, b: Option<&str>) -> bool {
    a.unwrap_or("0") == b.unwrap_or("0")
}

/// The placeholder an element holds: one it was created as, else the `p:ph` it was loaded with.
fn ph_of(el: &EditableElement) -> Option<(Option<String>, Option<String>)> {
    if let Some(p) = &el.placeholder {
        return Some((Some(p.type_.clone()), p.idx.clone()));
    }
    el.loaded_ph
        .as_ref()
        .map(|p| (p.type_.clone(), p.idx.clone()))
}

fn placeholder_element(id: String, ph: &NewSlidePlaceholder) -> EditableElement {
    let mut el = EditableElement::blank(id, "text");
    el.set_box(ph.x, ph.y, ph.width, ph.height, 0.0);
    el.placeholder = Some(PlaceholderSnap {
        type_: ph.type_.clone(),
        idx: ph.idx.clone(),
        name: Some(ph.name.clone()),
    });
    el
}

impl PptxHost {
    /// The deck's layouts, in gallery order.
    pub fn layouts(&self) -> &[LayoutChoice] {
        &self.catalog.layouts
    }

    /// The layout New Slide gives the slide after `slide_index`: the same one, except that a Title Slide is followed by
    /// Title and Content (the deck's first `obj` layout), as in PowerPoint. `None` when the slide's layout is unknown.
    pub fn next_slide_layout(&self, slide_index: u32) -> Option<usize> {
        let current = self.layout_index_of(slide_index)?;
        if self.catalog.layouts[current].type_.as_deref() == Some("title") {
            if let Some(obj) = self
                .catalog
                .layouts
                .iter()
                .position(|l| l.type_.as_deref() == Some("obj"))
            {
                return Some(obj);
            }
        }
        Some(current)
    }

    /// Place of the layout `slide_index` uses in [`Self::layouts`]; `None` when it is not one of them.
    pub fn layout_index_of(&self, slide_index: u32) -> Option<usize> {
        let slide = self.slides.get(slide_index as usize)?;
        let file = match slide.layout_target.as_deref() {
            Some(target) => target.rsplit(['/', '\\']).next().map(str::to_owned),
            None => self
                .catalog
                .authored
                .get(&slide.path)
                .or_else(|| {
                    slide
                        .source_slide_id
                        .as_ref()
                        .and_then(|src| self.catalog.authored.get(src))
                })
                .cloned(),
        }?;
        self.catalog.layouts.iter().position(|l| l.file == file)
    }

    /// Resolve a pick against the deck's layouts. A name matches ignoring case.
    pub fn resolve_layout(&self, pick: &LayoutPick) -> Result<usize, EditError> {
        let layouts = self.layouts();
        match pick {
            LayoutPick::Index(i) if *i < layouts.len() => Ok(*i),
            LayoutPick::Index(i) => Err(EditError::refused(
                "bad_layout",
                format!(
                    "layout index {i} is out of range: the deck has {} layouts",
                    layouts.len()
                ),
            )),
            LayoutPick::Name(name) => layouts
                .iter()
                .position(|l| l.name.eq_ignore_ascii_case(name))
                .ok_or_else(|| {
                    EditError::refused(
                        "bad_layout",
                        format!("the deck has no layout named {name:?}"),
                    )
                }),
        }
    }

    fn target_of(layout: &LayoutChoice) -> String {
        format!("../slideLayouts/{}", layout.file)
    }

    /// Insert a slide at `at` (append when `None`) with the placeholders of layout `layout`, empty, as PowerPoint's
    /// New Slide does. Returns the new index.
    pub fn add_slide_with_layout(&mut self, at: Option<u32>, layout: usize) -> Result<u32, String> {
        let choice = self
            .catalog
            .layouts
            .get(layout)
            .ok_or_else(|| format!("layout index {layout} out of range"))?
            .clone();
        let index = self.add_slide(at)?;
        let slide = &mut self.slides[index as usize];
        let prefix = slide.id.clone();
        slide.elements = choice
            .placeholders
            .iter()
            .enumerate()
            .map(|(n, ph)| placeholder_element(format!("{prefix}-{}-{n}", ph.type_), ph))
            .collect();
        slide.layout_target = Some(Self::target_of(&choice));
        Ok(index)
    }

    /// Point `slide_index` at layout `layout` and bring its placeholders along the way PowerPoint does. A slide's
    /// placeholder is matched to one of the new layout's, by type and index first, then by kind (title with title, text
    /// with text), and keeps its text and formatting; a matched one is retyped to the layout's placeholder, so it
    /// inherits that layout's position and style. One with no match keeps its content as it is, and is dropped only
    /// when empty. A layout placeholder nothing matched is added, empty.
    pub fn apply_layout(&mut self, slide_index: u32, layout: usize) -> Result<(), String> {
        let choice = self
            .catalog
            .layouts
            .get(layout)
            .ok_or_else(|| format!("layout index {layout} out of range"))?
            .clone();
        let slide = self.slide(slide_index)?;
        let targets = &choice.placeholders;
        let mut claimed = vec![false; targets.len()];
        let mut matched: Vec<Option<usize>> = vec![None; slide.elements.len()];
        for pass in 0..3 {
            for (e, el) in slide.elements.iter().enumerate() {
                if matched[e].is_some() {
                    continue;
                }
                let Some((type_, idx)) = ph_of(el) else {
                    continue;
                };
                let found = targets.iter().enumerate().position(|(j, t)| {
                    if claimed[j] {
                        return false;
                    }
                    let same_type = type_
                        .as_deref()
                        .unwrap_or("body")
                        .eq_ignore_ascii_case(&t.type_);
                    let same_family = family(type_.as_deref()) == family(Some(&t.type_));
                    match pass {
                        0 => same_type && same_idx(idx.as_deref(), t.idx.as_deref()),
                        1 => same_family && same_idx(idx.as_deref(), t.idx.as_deref()),
                        _ => same_family,
                    }
                });
                if let Some(j) = found {
                    claimed[j] = true;
                    matched[e] = Some(j);
                }
            }
        }
        let target = Self::target_of(&choice);
        let slide = self.slide_mut(slide_index)?;
        let mut changed = false;
        let mut keep = Vec::with_capacity(slide.elements.len());
        for (e, mut el) in std::mem::take(&mut slide.elements).into_iter().enumerate() {
            match (ph_of(&el), matched[e]) {
                (Some(_), Some(j)) => {
                    let t = &targets[j];
                    let (cur_type, cur_idx) = ph_of(&el).unwrap_or((None, None));
                    let retype = !cur_type
                        .as_deref()
                        .unwrap_or("body")
                        .eq_ignore_ascii_case(&t.type_)
                        || !same_idx(cur_idx.as_deref(), t.idx.as_deref());
                    if retype {
                        let snap = PlaceholderSnap {
                            type_: t.type_.clone(),
                            idx: t.idx.clone(),
                            name: None,
                        };
                        if el.placeholder.is_some() {
                            el.placeholder = Some(PlaceholderSnap {
                                name: el.placeholder.as_ref().and_then(|p| p.name.clone()),
                                ..snap
                            });
                        } else {
                            el.loaded_ph = Some(LoadedPh {
                                type_: Some(snap.type_.clone()),
                                idx: snap.idx.clone(),
                            });
                            el.ph_retype = Some(snap);
                        }
                        changed = true;
                    }
                    // Plain Layout (not only Reset) re-inherits the geometry: a matched placeholder the user had
                    // moved or resized goes back to the new layout's box.
                    let moved = [
                        (el.x, t.x),
                        (el.y, t.y),
                        (el.width, t.width),
                        (el.height, t.height),
                    ]
                    .iter()
                    .any(|(have, want)| (have - want).abs() > 0.5);
                    if el.placeholder.is_some() {
                        if moved {
                            el.set_box(t.x, t.y, t.width, t.height, 0.0);
                            changed = true;
                        }
                    } else {
                        el.x = t.x;
                        el.y = t.y;
                        el.width = t.width;
                        el.height = t.height;
                        el.rotation = 0.0;
                        el.x_emu = None;
                        el.y_emu = None;
                        el.width_emu = None;
                        el.height_emu = None;
                        el.sync_emus();
                        el.geometry_dirty = false;
                        el.inherit_geometry = true;
                        changed |= moved;
                    }
                    keep.push(el);
                }
                (Some(_), None) if is_empty_text(&el) => changed = true,
                // A placeholder with content and no match on the new layout stays where it was, as in PowerPoint:
                // its box is written out, because the layout it inherited it from no longer has that placeholder (it
                // would otherwise fall back to the master's body box, on top of the new layout's content).
                (Some(_), None) => {
                    if !el.inherit_geometry && el.width > 0.0 && el.height > 0.0 {
                        el.geometry_dirty = true;
                        changed = true;
                    }
                    keep.push(el);
                }
                _ => keep.push(el),
            }
        }
        for (j, t) in targets.iter().enumerate() {
            if claimed[j] {
                continue;
            }
            let mut n = j;
            let mut id = format!("{}-layout-{}-{n}", slide.id, t.type_);
            while keep.iter().any(|el| el.id == id) {
                n += targets.len();
                id = format!("{}-layout-{}-{n}", slide.id, t.type_);
            }
            keep.push(placeholder_element(id, t));
            changed = true;
        }
        slide.elements = keep;
        // Always an explicit target, even the one the slide opened with: the writer leaves a matching relationship alone,
        // and the view rebuilds the slide rather than assume nothing changed.
        slide.layout_target = Some(target);
        if changed {
            self.touch(slide_index)?;
        }
        Ok(())
    }
}

impl PptxHost {
    /// Home > Reset: the slide's placeholders go back to its layout's position and size and lose their direct
    /// character formatting (the text, links and paragraph layout stay); a layout placeholder the slide has lost is
    /// put back, empty, as PowerPoint does. Shapes that are not placeholders are left alone. `Err` when the slide's
    /// layout is not one the deck lists.
    pub fn reset_slide(&mut self, slide_index: u32) -> Result<(), String> {
        let layout = self.layout_index_of(slide_index).ok_or_else(|| {
            "this slide's layout is not in the deck, so there is nothing to reset to".to_owned()
        })?;
        self.apply_layout(slide_index, layout)?;
        let clear = super::host::TextStylePatch {
            clear: true,
            ..Default::default()
        };
        let slide = self.slide_mut(slide_index)?;
        for el in slide.elements.iter_mut().filter(|el| ph_of(el).is_some()) {
            let len = super::range::text_len(el);
            if super::range::every_run(el, |_| true).is_some() {
                super::range::style_range(el, 0, len, &clear, None)?;
            }
        }
        self.touch(slide_index)
    }
}

/// A text placeholder with nothing typed in it: PowerPoint drops these when a layout has nowhere for them.
fn is_empty_text(el: &EditableElement) -> bool {
    matches!(el.type_.as_str(), "text" | "shape")
        && el.children.is_empty()
        && el.text.as_deref().unwrap_or("").trim().is_empty()
}

/// A deck of one slide per layout of `original`, each showing that layout with its placeholders as empty boxes: a
/// dashed outline and the prompt PowerPoint shows ("Click to add title"), on the layout's own background and master. The
/// galleries render their thumbnails from it with the same renderer as the slide rail.
pub fn layout_preview_deck(original: &[u8]) -> Result<Vec<u8>, String> {
    let mut host = PptxHost::open(original)?;
    let layouts = host.catalog.layouts.clone();
    if layouts.is_empty() {
        return Err("the deck has no slide layouts".into());
    }
    let originals = host.slides.len();
    for (i, layout) in layouts.iter().enumerate() {
        let at = host.add_slide_with_layout(None, i)?;
        let slide = &mut host.slides[at as usize];
        for (el, ph) in slide.elements.iter_mut().zip(&layout.placeholders) {
            let prompt = crate::render::placeholder_prompt::default_prompt(Some(
                &ph.type_.to_ascii_lowercase(),
            ))
            .unwrap_or("");
            el.text = Some(prompt.to_owned());
            el.text_segments = vec![crate::edit::shapes::TextSegmentSnap {
                text: prompt.to_owned(),
                ..Default::default()
            }];
            el.text_style = Some(super::shapes::TextStyleSnap {
                color: Some(PREVIEW_TEXT.to_owned()),
                ..Default::default()
            });
            el.patch_line(
                Some(Some(PREVIEW_OUTLINE.to_owned())),
                Some(1.0),
                Some(Some("dash".to_owned())),
            );
        }
        host.touch(at)?;
    }
    for _ in 0..originals {
        host.delete_slide(0)?;
    }
    let saved = crate::write::save_pptx(&host, original)?;
    prune_unreachable(&saved)
}

/// [`layout_preview_deck`] as base64, for a caller that can only pass text across.
pub fn layout_preview_deck_base64(original: &[u8]) -> Result<String, String> {
    layout_preview_deck(original).map(|b| crate::presentation::base64_encode(&b))
}

/// `bytes` without the parts no relationship leads to (the slides dropped from the preview leave their pictures and
/// notes behind): the preview deck carries the masters, layouts and theme and what they use, not the deck's content.
fn prune_unreachable(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut pkg = Package::open(bytes).map_err(|e| e.to_string())?;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut queue = vec![String::new()];
    while let Some(part) = queue.pop() {
        let rels: Vec<_> = pkg
            .rels(&part)
            .map_err(|e| e.to_string())?
            .values()
            .cloned()
            .collect();
        for rel in rels {
            if let Some(target) = pkg.target(&part, &rel) {
                let target = target.trim_start_matches('/').to_owned();
                if seen.insert(target.clone()) {
                    queue.push(target);
                }
            }
        }
    }
    let names: Vec<String> = pkg.part_names().map(str::to_owned).collect();
    let mut writer = PackageWriter::open(bytes).map_err(|e| e.to_string())?;
    for name in names {
        let bare = name.trim_start_matches('/');
        if bare == "[Content_Types].xml" || seen.contains(bare) {
            continue;
        }
        // A part's relationships live and die with it.
        if let Some(owner) = bare
            .strip_suffix(".rels")
            .and_then(|r| r.rsplit_once("_rels/"))
        {
            let owner = format!("{}{}", owner.0, owner.1);
            if owner.is_empty() || seen.contains(&owner) {
                continue;
            }
        }
        writer.remove(bare);
        writer
            .content_types_mut()
            .overrides
            .remove(&format!("/{bare}"));
    }
    writer.finish().map_err(|e| e.to_string())
}
