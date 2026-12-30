// SPDX-License-Identifier: MIT
//! Three-way merge of two edited copies of one PowerPoint deck (#698).
//!
//! `base` is the revision both sides started from, `mine` is this side's save and `theirs` is the
//! newer revision found in storage (a colleague in PowerPoint or OneDrive, an agent, another tab).
//! The result is `theirs` with this side's changes applied on top, so every part of `theirs` the
//! merge does not touch is written byte for byte.
//!
//! Slides are matched by their slide id (`p:sldId/@id`, which PowerPoint keeps for the life of a
//! slide) and shapes on a slide by their shape id (`p:cNvPr/@id`, unique on a slide and kept
//! through a save). What merges:
//! - shapes changed, added or deleted here, on slides both copies still have; a new shape whose id
//!   the other side took gets a fresh id;
//! - slides added here (with their pictures and links), slides deleted here, and the slide order
//!   when only this side reordered;
//! - any other part (speaker notes, a layout, the theme) changed only here.
//!
//! A shape or slide both sides changed differently is a conflict: [`Prefer`] picks the side that
//! wins (the stored copy by default) and the report lists each conflict with each side's text.
//! What the merge cannot place (a shape whose chart or media the stored copy lacks, slide-level
//! settings such as transitions, a part both sides changed) stays as the stored copy has it and
//! is listed under `unmerged`. Nothing is dropped silently.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use nitro_xml_opc::opc::rel_types::{
    COMMENTS, HYPERLINK, IMAGE, NOTES_SLIDE, OFFICE_DOCUMENT, SLIDE, SLIDE_LAYOUT,
};
use nitro_xml_opc::opc::{
    content_type_for_part, relationships_part_for, resolve_part_path, Package, RelMode,
    Relationship,
};
use nitro_xml_opc::write::{PackageWriter, PartWrite};
use nitro_xml_opc::xml::{ns, parse_xml_str, Element, Node};
use serde_json::{json, Value};

const SLIDE_CT: &str = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
/// Conflicts listed in full before the rest are only counted.
const MAX_LISTED: usize = 500;
/// Characters of a shape's text quoted in the report.
const EXCERPT: usize = 160;

/// Which side wins a shape or slide both sides changed differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Prefer {
    /// Keep the stored revision; this side's text is reported in the conflict.
    #[default]
    Theirs,
    /// Apply this side's change over the stored one; theirs is reported in the conflict.
    Mine,
}

impl Prefer {
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "theirs" => Ok(Self::Theirs),
            "mine" => Ok(Self::Mine),
            other => Err(format!(
                "prefer must be \"theirs\" or \"mine\", not {other:?}"
            )),
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Theirs => "theirs",
            Self::Mine => "mine",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MergeOptions {
    pub prefer: Prefer,
}

/// Merged package bytes and what happened, as JSON (see [`merge3`]).
#[derive(Debug, Clone)]
pub struct MergeOutcome {
    pub bytes: Vec<u8>,
    pub report: Value,
}

/// Merge `mine` and `theirs`, both edited from `base`. See the module docs.
pub fn merge3(
    base: &[u8],
    mine: &[u8],
    theirs: &[u8],
    opts: &MergeOptions,
) -> Result<MergeOutcome, String> {
    let report = Report::new(opts.prefer);
    if mine == base || mine == theirs {
        return Ok(report.finish(theirs.to_vec(), "theirs"));
    }
    if theirs == base {
        return Ok(report.finish(mine.to_vec(), "mine"));
    }
    let mut ctx = Ctx {
        prefer: opts.prefer,
        report,
        b: Side::open(base)?,
        m: Side::open(mine)?,
        t: Side::open(theirs)?,
        plan: Plan::default(),
    };
    ctx.run()?;
    if ctx.plan.is_empty() {
        return Ok(ctx.report.finish(theirs.to_vec(), "merged"));
    }
    let bytes = ctx.plan.write(theirs)?;
    Ok(ctx.report.finish(bytes, "merged"))
}

// ---------------------------------------------------------------- one copy

struct SlideRef {
    sid: String,
    rid: String,
    part: String,
}

struct Side<'a> {
    pkg: Package<'a>,
    pres: String,
    pres_xml: String,
    pres_rels: IndexMap<String, Relationship>,
    slides: Vec<SlideRef>,
}

impl<'a> Side<'a> {
    fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let mut pkg = Package::open(bytes).map_err(|e| e.to_string())?;
        let pres = pkg
            .target_of_type("", OFFICE_DOCUMENT)
            .map_err(|e| e.to_string())?
            .unwrap_or_else(|| "ppt/presentation.xml".into());
        let pres_xml = pkg
            .text(&pres)
            .map_err(|e| e.to_string())?
            .ok_or("not a PowerPoint deck: the presentation part is missing")?
            .to_owned();
        let pres_rels = pkg.rels(&pres).map_err(|e| e.to_string())?.clone();
        let doc = parse_xml_str(&pres_xml).map_err(|e| e.to_string())?;
        let mut slides = Vec::new();
        if let Some(list) = child(&doc.root, ns::P, "sldIdLst") {
            for s in elems(list).filter(|e| is(e, ns::P, "sldId")) {
                let sid = attr_ns(s, None, "id").unwrap_or_default();
                let rid = attr_ns(s, Some(ns::R), "id").unwrap_or_default();
                let Some(rel) = pres_rels.get(&rid) else {
                    continue;
                };
                let Some(part) = pkg.target(&pres, rel) else {
                    continue;
                };
                slides.push(SlideRef { sid, rid, part });
            }
        }
        Ok(Self {
            pkg,
            pres,
            pres_xml,
            pres_rels,
            slides,
        })
    }

    fn slide(&self, sid: &str) -> Option<&SlideRef> {
        self.slides.iter().find(|s| s.sid == sid)
    }

    fn index(&self, sid: &str) -> Option<usize> {
        self.slides.iter().position(|s| s.sid == sid)
    }

    fn read(&mut self, part: &str) -> Result<Option<Vec<u8>>, String> {
        self.pkg.read(part).map_err(|e| e.to_string())
    }
}

/// One shape (or other child) of a slide's shape tree.
struct Shape {
    key: String,
    span: (usize, usize),
    canon: String,
    text: String,
    id: Option<u32>,
}

struct Slide {
    part: String,
    xml: String,
    /// Byte position of the `>` that ends the root's opening tag.
    root_gt: usize,
    decls: Vec<(String, String)>,
    /// Shape tree: the bytes between its opening and closing tags, and its children.
    tree: Option<((usize, usize), Vec<Shape>)>,
    canon: String,
    /// The slide without its shapes: background, transition, timing and the like.
    rest: String,
    rels: IndexMap<String, Relationship>,
}

impl Slide {
    fn load(side: &mut Side<'_>, part: &str) -> Result<Self, String> {
        let xml = side
            .pkg
            .text(part)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("{part} is missing"))?
            .to_owned();
        let rels = side.pkg.rels(part).map_err(|e| e.to_string())?.clone();
        let doc = parse_xml_str(&xml).map_err(|e| e.to_string())?;
        let tags = scan(&xml)?;
        let root = tags.first().ok_or("empty slide")?;
        let root_gt = root.open_end - 1;
        let decls = decls(&xml[root.start..root.open_end]);
        let p = prefix_for(&decls, ns::P);
        let tree = p.and_then(|p| {
            let q = |l: &str| qname(&p, l);
            let csld = tags
                .iter()
                .position(|t| t.parent == Some(0) && t.qname == q("cSld"))?;
            let sp_tree = tags
                .iter()
                .position(|t| t.parent == Some(csld) && t.qname == q("spTree"))?;
            let kids: Vec<&Tag> = tags.iter().filter(|t| t.parent == Some(sp_tree)).collect();
            let el = child(child(&doc.root, ns::P, "cSld")?, ns::P, "spTree")?;
            let els: Vec<&Element> = elems(el).collect();
            if els.len() != kids.len() {
                return None;
            }
            let mut seen = HashSet::new();
            let mut shapes = Vec::new();
            for (tag, el) in kids.iter().zip(els) {
                let key = shape_key(el);
                if !seen.insert(key.clone()) {
                    return None;
                }
                shapes.push(Shape {
                    id: key.strip_prefix("id:").and_then(|n| n.parse().ok()),
                    key,
                    span: (tag.start, tag.end),
                    canon: canon(el),
                    text: excerpt(el),
                });
            }
            let t = &tags[sp_tree];
            let close = xml[..t.end].rfind("</")?;
            Some(((t.open_end, close), shapes))
        });
        let mut rest = String::new();
        canon_into(&doc.root, &mut rest, true);
        Ok(Self {
            part: part.to_owned(),
            canon: canon(&doc.root),
            xml,
            root_gt,
            decls,
            tree,
            rest,
            rels,
        })
    }

    /// Content plus what its relationships point at, so a swapped picture counts as a change.
    fn sig(&self) -> String {
        let mut rels: Vec<String> = self
            .rels
            .values()
            .map(|r| format!("{}|{}|{}|{}", r.id, r.type_, r.target, r.mode.as_str()))
            .collect();
        rels.small_sort();
        format!("{}{}", self.canon, rels.join(";"))
    }

    fn shape(&self, key: &str) -> Option<&Shape> {
        self.tree
            .as_ref()
            .and_then(|(_, s)| s.iter().find(|x| x.key == key))
    }
}

fn shape_key(el: &Element) -> String {
    if matches!(el.local.as_str(), "nvGrpSpPr" | "grpSpPr" | "extLst") {
        return format!("el:{}", el.local);
    }
    let mut stack = vec![el];
    while let Some(e) = stack.pop() {
        if e.local == "cNvPr" {
            if let Some(id) = attr_ns(e, None, "id") {
                return format!("id:{id}");
            }
        }
        let mut kids: Vec<&Element> = elems(e).collect();
        kids.reverse();
        stack.extend(kids);
    }
    format!("el:{}", el.local)
}

// ---------------------------------------------------------------- the merge

/// Everything the merge writes over `theirs`.
#[derive(Default)]
struct Plan {
    replace: IndexMap<String, Vec<u8>>,
    add: IndexMap<String, (Vec<u8>, Option<String>)>,
    remove: Vec<String>,
}

impl Plan {
    fn is_empty(&self) -> bool {
        self.replace.is_empty() && self.add.is_empty() && self.remove.is_empty()
    }

    fn taken(&self, name: &str) -> bool {
        self.add.contains_key(name) || self.replace.contains_key(name)
    }

    fn write(self, theirs: &[u8]) -> Result<Vec<u8>, String> {
        let mut w = PackageWriter::open(theirs).map_err(|e| e.to_string())?;
        for name in &self.remove {
            w.remove(name);
            let key = format!("/{name}");
            if w.content_types_mut().overrides.remove(&key).is_some() {
                w.touch_content_types();
            }
        }
        for (name, bytes) in self.replace {
            w.replace(&name, bytes);
        }
        for (name, (bytes, ct)) in self.add {
            let mut part = PartWrite::bytes(bytes);
            if let Some(ct) = ct {
                part = part.with_content_type(ct);
            }
            w.add(name, part);
        }
        w.finish().map_err(|e| e.to_string())
    }
}

struct Ctx<'a> {
    prefer: Prefer,
    report: Report,
    b: Side<'a>,
    m: Side<'a>,
    t: Side<'a>,
    plan: Plan,
}

/// A slide in the merged order: its id, its relationship from the presentation, and the id this
/// side knows it by (when this side has it).
#[derive(Clone)]
struct Entry {
    sid: String,
    rid: String,
    mine: Option<String>,
}

/// A shape tree child in the merged slide: a span of the stored copy's slide, or new markup.
enum Src {
    Theirs((usize, usize)),
    New(String),
}

impl<'a> Ctx<'a> {
    fn run(&mut self) -> Result<(), String> {
        let mut order: Vec<Entry> = self
            .t
            .slides
            .iter()
            .map(|s| Entry {
                sid: s.sid.clone(),
                rid: s.rid.clone(),
                mine: None,
            })
            .collect();
        let mut handled: HashSet<String> = HashSet::new();
        let mut removed_slides: Vec<String> = Vec::new();
        let mut readd: Vec<String> = Vec::new();

        let base_sids: Vec<String> = self.b.slides.iter().map(|s| s.sid.clone()).collect();
        for sid in &base_sids {
            let bp = self
                .b
                .slide(sid)
                .map(|s| s.part.clone())
                .unwrap_or_default();
            let mp = self.m.slide(sid).map(|s| s.part.clone());
            let tp = self.t.slide(sid).map(|s| s.part.clone());
            let bs = Slide::load(&mut self.b, &bp)?;
            match (mp, tp) {
                (Some(mp), Some(tp)) => {
                    let ms = Slide::load(&mut self.m, &mp)?;
                    if let Some(e) = order.iter_mut().find(|e| e.sid == *sid) {
                        e.mine = Some(sid.clone());
                    }
                    handled.extend([mp.clone(), tp.clone()]);
                    if ms.sig() == bs.sig() {
                        continue;
                    }
                    let ts = Slide::load(&mut self.t, &tp)?;
                    self.merge_slide(sid, &bs, &ms, &ts)?;
                }
                (None, Some(tp)) => {
                    let ts = Slide::load(&mut self.t, &tp)?;
                    handled.insert(tp.clone());
                    if ts.sig() != bs.sig() {
                        self.slide_conflict("slideDeletedHereChangedThere", sid, &bs, None);
                        if self.prefer == Prefer::Theirs {
                            continue;
                        }
                    }
                    removed_slides.push(sid.clone());
                }
                (Some(mp), None) => {
                    let ms = Slide::load(&mut self.m, &mp)?;
                    handled.insert(mp.clone());
                    if ms.sig() != bs.sig() {
                        self.slide_conflict("slideDeletedThereChangedHere", sid, &bs, Some(&ms));
                        if self.prefer == Prefer::Mine {
                            readd.push(sid.clone());
                        }
                    }
                }
                (None, None) => {}
            }
        }

        // Slides deleted here.
        for sid in &removed_slides {
            let Some(pos) = order.iter().position(|e| e.sid == *sid) else {
                continue;
            };
            let e = order.remove(pos);
            self.remove_slide(&e.rid)?;
            self.report.slides_deleted += 1;
        }

        // Slides added here (and ones the other side deleted that this side changed, when this
        // side wins).
        let mine_sids: Vec<String> = self.m.slides.iter().map(|s| s.sid.clone()).collect();
        let mut new_rels: Vec<Relationship> = Vec::new();
        for (mi, sid) in mine_sids.iter().enumerate() {
            let known = base_sids.contains(sid);
            if known && !readd.contains(sid) {
                continue;
            }
            let mp = self.m.slides[mi].part.clone();
            handled.insert(mp.clone());
            let ms = Slide::load(&mut self.m, &mp)?;
            if !known {
                if let Some(tp) = self.t.slide(sid).map(|s| s.part.clone()) {
                    let ts = Slide::load(&mut self.t, &tp)?;
                    if ts.sig() == ms.sig() {
                        if let Some(e) = order.iter_mut().find(|e| e.sid == *sid) {
                            e.mine = Some(sid.clone());
                        }
                        continue;
                    }
                }
            }
            let (part, rid) = match self.carry_slide(sid, &ms, &mut new_rels) {
                Ok(x) => x,
                Err(why) => {
                    self.report.unmerged(json!({
                        "what": "slide",
                        "slide": sid,
                        "change": "added",
                        "reason": why,
                    }));
                    continue;
                }
            };
            handled.insert(part);
            let new_sid = self.fresh_sid(sid, &order);
            // After the nearest slide before it here that the merged deck has.
            let at = mine_sids[..mi]
                .iter()
                .rev()
                .find_map(|p| order.iter().position(|e| e.mine.as_deref() == Some(p)))
                .map_or(0, |i| i + 1);
            order.insert(
                at,
                Entry {
                    sid: new_sid,
                    rid,
                    mine: Some(sid.clone()),
                },
            );
            self.report.slides_inserted += 1;
        }

        self.apply_order(&mut order, &base_sids);
        self.write_presentation(&order, &new_rels)?;
        self.other_parts(&handled)?;
        Ok(())
    }

    fn fresh_sid(&self, want: &str, order: &[Entry]) -> String {
        let taken = |s: &str| order.iter().any(|e| e.sid == s) || self.t.slide(s).is_some();
        if !taken(want) {
            return want.to_owned();
        }
        let mut n = order
            .iter()
            .map(|e| e.sid.as_str())
            .chain(self.t.slides.iter().map(|s| s.sid.as_str()))
            .filter_map(|s| s.parse::<u64>().ok())
            .max()
            .map_or(256, |n| n + 1)
            .max(256);
        while taken(&n.to_string()) {
            n += 1;
        }
        n.to_string()
    }

    /// When only this side reordered the slides both still have, follow its order.
    fn apply_order(&mut self, order: &mut [Entry], base_sids: &[String]) {
        let common: Vec<&String> = base_sids
            .iter()
            .filter(|s| self.m.slide(s).is_some() && self.t.slide(s).is_some())
            .collect();
        let rank = |side: &Side<'_>| -> Vec<usize> {
            let mut v: Vec<(usize, usize)> = common
                .iter()
                .enumerate()
                .map(|(i, s)| (side.index(s).unwrap_or(usize::MAX), i))
                .collect();
            v.small_sort();
            v.into_iter().map(|(_, i)| i).collect()
        };
        let (b, m, t) = (rank(&self.b), rank(&self.m), rank(&self.t));
        if m == b {
            return;
        }
        if t != b && t != m {
            self.report.conflict(json!({
                "kind": "slideOrderChangedBothSides",
                "kept": self.prefer.label(),
            }));
            if self.prefer == Prefer::Theirs {
                return;
            }
        }
        let slots: Vec<usize> = (0..order.len())
            .filter(|&i| order[i].mine.is_some())
            .collect();
        let mut picked: Vec<Entry> = slots.iter().map(|&i| order[i].clone()).collect();
        picked.small_sort_by_key(|e| {
            e.mine
                .as_deref()
                .and_then(|s| self.m.index(s))
                .unwrap_or(usize::MAX)
        });
        let mut moved = 0;
        for (slot, e) in slots.into_iter().zip(picked) {
            if order[slot].sid != e.sid {
                moved += 1;
            }
            order[slot] = e;
        }
        self.report.slides_moved += moved;
    }

    fn slide_conflict(&mut self, kind: &str, sid: &str, b: &Slide, m: Option<&Slide>) {
        let title = |s: &Slide| {
            s.tree
                .as_ref()
                .and_then(|(_, shapes)| shapes.iter().find(|x| !x.text.is_empty()))
                .map(|x| x.text.clone())
        };
        self.report.conflict(json!({
            "kind": kind,
            "slide": sid,
            "base": title(b),
            "mine": m.and_then(title),
            "kept": self.prefer.label(),
        }));
    }

    // ------------------------------------------------------------ one slide both copies have

    fn merge_slide(&mut self, sid: &str, b: &Slide, m: &Slide, t: &Slide) -> Result<(), String> {
        if m.rest != b.rest {
            self.report.unmerged(json!({
                "what": "slide",
                "slide": sid,
                "change": "settings",
            }));
        }
        let (Some((_, bsh)), Some((_, msh)), Some((inner, tsh))) =
            (b.tree.as_ref(), m.tree.as_ref(), t.tree.as_ref())
        else {
            if m.canon != b.canon {
                self.report.unmerged(json!({
                    "what": "slide",
                    "slide": sid,
                    "change": "edited",
                }));
            }
            return Ok(());
        };
        let mut out: Vec<(String, Src)> = tsh
            .iter()
            .map(|s| (s.key.clone(), Src::Theirs(s.span)))
            .collect();
        let mut new_rels: Vec<Relationship> = Vec::new();
        let mut new_decls: Vec<(String, String)> = Vec::new();
        let mut taken: HashSet<u32> = tsh.iter().filter_map(|s| s.id).collect();
        let mut readd: HashSet<String> = HashSet::new();
        let mut touched = false;

        for bs in bsh {
            let (ms, ts) = (m.shape(&bs.key), t.shape(&bs.key));
            match (ms, ts) {
                (Some(ms), Some(ts)) if ms.canon != bs.canon => {
                    if ts.canon == ms.canon {
                        continue;
                    }
                    if ts.canon != bs.canon {
                        self.shape_conflict("shapeChangedBothSides", sid, bs, Some(ms), Some(ts));
                        if self.prefer == Prefer::Theirs {
                            continue;
                        }
                    }
                    match self.carry_shape(m, t, ms, None, &mut new_rels, &mut new_decls) {
                        Ok(frag) => {
                            if let Some(slot) = out.iter_mut().find(|(k, _)| *k == bs.key) {
                                slot.1 = Src::New(frag);
                            }
                            self.report.shapes_changed += 1;
                            touched = true;
                        }
                        Err(why) => self.not_carried(sid, ms, "edited", &why),
                    }
                }
                (None, Some(ts)) => {
                    if ts.canon != bs.canon {
                        self.shape_conflict(
                            "shapeDeletedHereChangedThere",
                            sid,
                            bs,
                            None,
                            Some(ts),
                        );
                        if self.prefer == Prefer::Theirs {
                            continue;
                        }
                    }
                    out.retain(|(k, _)| *k != bs.key);
                    self.report.shapes_deleted += 1;
                    touched = true;
                }
                (Some(ms), None) if ms.canon != bs.canon => {
                    self.shape_conflict("shapeDeletedThereChangedHere", sid, bs, Some(ms), None);
                    if self.prefer == Prefer::Mine {
                        readd.insert(bs.key.clone());
                    }
                }
                _ => {}
            }
        }

        // Shapes added here, each after the nearest shape before it here that the merged slide
        // has (the shape tree order is the stacking order).
        let mut placed: HashMap<String, String> = HashMap::new();
        for (i, ms) in msh.iter().enumerate() {
            let is_base = bsh.iter().any(|s| s.key == ms.key);
            if is_base && !readd.contains(&ms.key) {
                placed.insert(ms.key.clone(), ms.key.clone());
                continue;
            }
            if let Some(ts) = t.shape(&ms.key) {
                if ts.canon == ms.canon {
                    placed.insert(ms.key.clone(), ms.key.clone());
                    continue;
                }
            }
            let mut key = ms.key.clone();
            let mut rename = None;
            if let Some(id) = ms.id {
                if taken.contains(&id) {
                    let mut n = taken.iter().max().map_or(2, |n| n + 1);
                    while taken.contains(&n) {
                        n += 1;
                    }
                    rename = Some((id, n));
                    key = format!("id:{n}");
                }
            } else if out.iter().any(|(k, _)| *k == key) {
                continue;
            }
            match self.carry_shape(m, t, ms, rename, &mut new_rels, &mut new_decls) {
                Ok(frag) => {
                    let at = msh[..i]
                        .iter()
                        .rev()
                        .filter_map(|p| placed.get(&p.key))
                        .find_map(|k| out.iter().position(|(o, _)| o == k))
                        .map(|p| p + 1)
                        .unwrap_or_else(|| {
                            out.iter()
                                .rposition(|(k, _)| k == "el:nvGrpSpPr" || k == "el:grpSpPr")
                                .map_or(0, |p| p + 1)
                        });
                    out.insert(at, (key.clone(), Src::New(frag)));
                    if let Some((_, n)) = rename {
                        taken.insert(n);
                    } else if let Some(id) = ms.id {
                        taken.insert(id);
                    }
                    placed.insert(ms.key.clone(), key);
                    self.report.shapes_inserted += 1;
                    touched = true;
                }
                Err(why) => self.not_carried(sid, ms, "added", &why),
            }
        }

        // Stacking order changed here among shapes all three have: not carried.
        let common: Vec<&String> = bsh
            .iter()
            .map(|s| &s.key)
            .filter(|k| m.shape(k).is_some() && t.shape(k).is_some())
            .collect();
        let order_in = |sh: &[Shape]| -> Vec<String> {
            sh.iter()
                .map(|s| s.key.clone())
                .filter(|k| common.contains(&k))
                .collect()
        };
        if order_in(msh) != order_in(bsh) {
            self.report
                .unmerged(json!({ "what": "shapeOrder", "slide": sid }));
        }

        if !touched {
            return Ok(());
        }
        let mut xml = String::with_capacity(t.xml.len() + 1024);
        xml.push_str(&t.xml[..inner.0]);
        for (_, src) in &out {
            match src {
                Src::Theirs((a, b)) => xml.push_str(&t.xml[*a..*b]),
                Src::New(s) => xml.push_str(s),
            }
        }
        xml.push_str(&t.xml[inner.1..]);
        let mut extra = String::new();
        for (p, uri) in &new_decls {
            extra.push_str(&format!(" xmlns:{p}=\"{uri}\""));
        }
        xml.insert_str(t.root_gt, &extra);
        self.plan.replace.insert(t.part.clone(), xml.into_bytes());
        if !new_rels.is_empty() {
            let mut rels = t.rels.clone();
            for r in new_rels {
                rels.insert(r.id.clone(), r);
            }
            self.plan.replace.insert(
                relationships_part_for(&t.part),
                rels_xml(&rels).into_bytes(),
            );
        }
        self.report.slides_changed += 1;
        Ok(())
    }

    fn shape_conflict(
        &mut self,
        kind: &str,
        sid: &str,
        b: &Shape,
        m: Option<&Shape>,
        t: Option<&Shape>,
    ) {
        self.report.conflict(json!({
            "kind": kind,
            "slide": sid,
            "shapeId": b.id,
            "base": b.text,
            "mine": m.map(|s| s.text.clone()),
            "theirs": t.map(|s| s.text.clone()),
            "kept": self.prefer.label(),
        }));
    }

    fn not_carried(&mut self, sid: &str, s: &Shape, change: &str, why: &str) {
        self.report.unmerged(json!({
            "what": "shape",
            "slide": sid,
            "shapeId": s.id,
            "change": change,
            "text": s.text,
            "reason": why,
        }));
    }

    /// This side's shape as markup for the stored copy's slide: relationships it refers to are
    /// found or added there, namespace prefixes it needs are declared, and its id renamed when
    /// asked.
    fn carry_shape(
        &mut self,
        m: &Slide,
        t: &Slide,
        s: &Shape,
        rename: Option<(u32, u32)>,
        new_rels: &mut Vec<Relationship>,
        new_decls: &mut Vec<(String, String)>,
    ) -> Result<String, String> {
        let mut frag = m.xml[s.span.0..s.span.1].to_owned();
        let tags = scan(&frag)?;
        // Prefixes declared inside the fragment are its own.
        let mut local: HashSet<String> = HashSet::new();
        let mut used: HashSet<String> = HashSet::new();
        let mut rids: Vec<String> = Vec::new();
        let rp = prefix_for(&m.decls, ns::R);
        for tag in &tags {
            let open = &frag[tag.start..tag.open_end];
            used.insert(prefix(&tag.qname).to_owned());
            for (name, value) in attrs_of(open) {
                if let Some(p) = name.strip_prefix("xmlns:") {
                    local.insert(p.to_owned());
                    continue;
                }
                if name == "xmlns" {
                    local.insert(String::new());
                    continue;
                }
                let p = prefix(&name);
                if p.is_empty() || p == "xml" {
                    continue;
                }
                used.insert(p.to_owned());
                if Some(p) == rp.as_deref() && !value.is_empty() && !rids.contains(&value) {
                    rids.push(value);
                }
            }
        }
        for p in used {
            if local.contains(&p) || p == "xml" {
                continue;
            }
            let mu = decl(&m.decls, &p).ok_or("namespace")?;
            match decl(&t.decls, &p).or_else(|| decl(new_decls, &p)) {
                Some(tu) if tu == mu => {}
                Some(_) => return Err("namespace".into()),
                None if p.is_empty() => return Err("namespace".into()),
                None => new_decls.push((p, mu.to_owned())),
            }
        }
        let mut map: HashMap<String, String> = HashMap::new();
        for rid in rids {
            let nid = self.resolve_rel(m, t, &rid, new_rels)?;
            if nid != rid {
                map.insert(rid, nid);
            }
        }
        if let Some(rp) = rp.filter(|_| !map.is_empty()) {
            frag = rewrite_attrs(&frag, |name, value| {
                (prefix(name) == rp)
                    .then(|| map.get(value).cloned())
                    .flatten()
            });
        }
        if let Some((old, new)) = rename {
            let mut done = false;
            let (old, new) = (old.to_string(), new.to_string());
            frag = rewrite_attrs_in(&frag, "cNvPr", |name, value| {
                if !done && name == "id" && value == old {
                    done = true;
                    return Some(new.clone());
                }
                None
            });
        }
        Ok(frag)
    }

    /// The stored slide's relationship id for this side's relationship `rid`, adding it (and a
    /// picture) when needed.
    fn resolve_rel(
        &mut self,
        m: &Slide,
        t: &Slide,
        rid: &str,
        new_rels: &mut Vec<Relationship>,
    ) -> Result<String, String> {
        let mr = m.rels.get(rid).ok_or("relationship")?.clone();
        let same =
            |r: &Relationship| r.type_ == mr.type_ && r.target == mr.target && r.mode == mr.mode;
        let short = mr.type_.rsplit('/').next().unwrap_or("").to_owned();
        if mr.mode == RelMode::External {
            if mr.type_ != HYPERLINK {
                return Err(format!("relationship:{short}"));
            }
            if let Some(r) = t.rels.values().chain(new_rels.iter()).find(|r| same(r)) {
                return Ok(r.id.clone());
            }
            let id = fresh_rel(&t.rels, new_rels);
            new_rels.push(Relationship {
                id: id.clone(),
                ..mr
            });
            self.report.relationships += 1;
            return Ok(id);
        }
        if mr.type_ != IMAGE {
            return Err(format!("relationship:{short}"));
        }
        let m_part = resolve_part_path(&m.part, &mr.target);
        let bytes = self.m.read(&m_part)?.ok_or("picture missing")?;
        for r in t.rels.values().chain(new_rels.iter()) {
            if r.type_ == IMAGE && r.mode == RelMode::Internal {
                let p = resolve_part_path(&t.part, &r.target);
                let theirs = match self.plan.add.get(&p) {
                    Some((b, _)) => Some(b.clone()),
                    None => self.t.read(&p)?,
                };
                if theirs.as_deref() == Some(bytes.as_slice()) {
                    return Ok(r.id.clone());
                }
            }
        }
        let name = self.media_name(&m_part, &bytes)?;
        let id = fresh_rel(&t.rels, new_rels);
        new_rels.push(Relationship {
            id: id.clone(),
            type_: mr.type_.clone(),
            target: relative_target(&t.part, &name),
            mode: RelMode::Internal,
        });
        self.report.relationships += 1;
        Ok(id)
    }

    /// A part name for this side's picture `m_part` in the merged package, adding the picture
    /// unless the stored copy already has these bytes under that name.
    fn media_name(&mut self, m_part: &str, bytes: &[u8]) -> Result<String, String> {
        if self.t.pkg.has(m_part) {
            if self.t.read(m_part)?.as_deref() == Some(bytes) {
                return Ok(m_part.to_owned());
            }
        } else if let Some((b, _)) = self.plan.add.get(m_part) {
            if b == bytes {
                return Ok(m_part.to_owned());
            }
        } else {
            self.add_media(m_part, m_part, bytes);
            return Ok(m_part.to_owned());
        }
        let (dir, file) = m_part.rsplit_once('/').unwrap_or(("", m_part));
        let (stem, ext) = file.rsplit_once('.').unwrap_or((file, ""));
        let stem = stem.trim_end_matches(|c: char| c.is_ascii_digit());
        let mut n = 1;
        let name = loop {
            let cand = if ext.is_empty() {
                format!("{dir}/{stem}{n}")
            } else {
                format!("{dir}/{stem}{n}.{ext}")
            };
            if !self.t.pkg.has(&cand) && !self.plan.taken(&cand) {
                break cand;
            }
            n += 1;
        };
        self.add_media(m_part, &name, bytes);
        Ok(name)
    }

    fn add_media(&mut self, m_part: &str, name: &str, bytes: &[u8]) {
        let ct = if content_type_for_part(self.t.pkg.content_types(), name).is_some() {
            None
        } else {
            self.m.pkg.content_type(m_part).map(str::to_owned)
        };
        self.plan.add.insert(name.to_owned(), (bytes.to_vec(), ct));
        self.report.media += 1;
    }

    // ------------------------------------------------------------ slides added or removed

    /// Copy this side's slide into the stored copy under a free part name. Returns the part and
    /// the presentation's relationship id for it.
    fn carry_slide(
        &mut self,
        sid: &str,
        s: &Slide,
        pres_rels: &mut Vec<Relationship>,
    ) -> Result<(String, String), String> {
        let dir = s.part.rsplit_once('/').map_or("", |(d, _)| d).to_owned();
        let mut rels: IndexMap<String, Relationship> = IndexMap::new();
        for r in s.rels.values() {
            let short = r.type_.rsplit('/').next().unwrap_or("").to_owned();
            match (r.type_.as_str(), r.mode) {
                (SLIDE_LAYOUT, RelMode::Internal) => {
                    let p = resolve_part_path(&s.part, &r.target);
                    let mine = self.m.read(&p)?;
                    let theirs = self.t.read(&p)?;
                    let same = match (&mine, &theirs) {
                        (Some(a), Some(b)) => a == b || same_xml(a, b),
                        _ => false,
                    };
                    if !same {
                        return Err("layout".into());
                    }
                    rels.insert(r.id.clone(), r.clone());
                }
                (IMAGE, RelMode::Internal) => {
                    let p = resolve_part_path(&s.part, &r.target);
                    let bytes = self.m.read(&p)?.ok_or("picture missing")?;
                    let name = self.media_name(&p, &bytes)?;
                    let mut r = r.clone();
                    r.target = relative_target(&format!("{dir}/x.xml"), &name);
                    rels.insert(r.id.clone(), r);
                    self.report.relationships += 1;
                }
                (HYPERLINK, RelMode::External) => {
                    rels.insert(r.id.clone(), r.clone());
                }
                (NOTES_SLIDE, _) => {
                    self.report
                        .unmerged(json!({ "what": "notes", "slide": sid, "change": "added" }));
                }
                _ => return Err(format!("relationship:{short}")),
            }
        }
        // Every relationship the slide's markup refers to must have come along.
        if let Some(rp) = prefix_for(&s.decls, ns::R) {
            for tag in scan(&s.xml)? {
                for (name, value) in attrs_of(&s.xml[tag.start..tag.open_end]) {
                    if prefix(&name) == rp && !rels.contains_key(&value) {
                        return Err("relationship".into());
                    }
                }
            }
        }
        let file = s.part.rsplit('/').next().unwrap_or("slide.xml");
        let mut name = format!("{dir}/{file}");
        let mut n = 1;
        while self.t.pkg.has(&name) || self.plan.taken(&name) {
            name = format!("{dir}/slide{n}.xml");
            n += 1;
        }
        let ct = self
            .m
            .pkg
            .content_type(&s.part)
            .unwrap_or(SLIDE_CT)
            .to_owned();
        self.plan
            .add
            .insert(name.clone(), (s.xml.clone().into_bytes(), Some(ct)));
        if !rels.is_empty() {
            self.plan.add.insert(
                relationships_part_for(&name),
                (rels_xml(&rels).into_bytes(), None),
            );
        }
        let id = fresh_rel(&self.t.pres_rels, pres_rels);
        pres_rels.push(Relationship {
            id: id.clone(),
            type_: SLIDE.to_owned(),
            target: relative_target(&self.t.pres, &name),
            mode: RelMode::Internal,
        });
        Ok((name, id))
    }

    /// Drop the stored copy's slide with presentation relationship `rid`, with its notes and
    /// comments.
    fn remove_slide(&mut self, rid: &str) -> Result<(), String> {
        let Some(rel) = self.t.pres_rels.get(rid).cloned() else {
            return Ok(());
        };
        let Some(part) = self.t.pkg.target(&self.t.pres, &rel) else {
            return Ok(());
        };
        let rels = self.t.pkg.rels(&part).map_err(|e| e.to_string())?.clone();
        for r in rels.values() {
            if r.type_ == NOTES_SLIDE || r.type_ == COMMENTS {
                if let Some(p) = self.t.pkg.target(&part, r) {
                    self.plan.remove.push(relationships_part_for(&p));
                    self.plan.remove.push(p);
                }
            }
        }
        self.plan.remove.push(relationships_part_for(&part));
        self.plan.remove.push(part);
        Ok(())
    }

    /// Rewrite the slide list and the presentation's relationships when they changed.
    fn write_presentation(
        &mut self,
        order: &[Entry],
        added: &[Relationship],
    ) -> Result<(), String> {
        let before: Vec<(&str, &str)> = self
            .t
            .slides
            .iter()
            .map(|s| (s.sid.as_str(), s.rid.as_str()))
            .collect();
        let after: Vec<(&str, &str)> = order
            .iter()
            .map(|e| (e.sid.as_str(), e.rid.as_str()))
            .collect();
        if before == after {
            return Ok(());
        }
        let xml = &self.t.pres_xml;
        let tags = scan(xml)?;
        let root = tags.first().ok_or("empty presentation")?;
        let d = decls(&xml[root.start..root.open_end]);
        let p = prefix_for(&d, ns::P).ok_or("namespace")?;
        let r = prefix_for(&d, ns::R).ok_or("namespace")?;
        let list = tags
            .iter()
            .position(|t| t.parent == Some(0) && t.qname == qname(&p, "sldIdLst"))
            .ok_or("the stored copy has no slide list")?;
        let mut spans: HashMap<String, (usize, usize)> = HashMap::new();
        for t in tags.iter().filter(|t| t.parent == Some(list)) {
            if let Some(id) = attrs_of(&xml[t.start..t.open_end])
                .into_iter()
                .find(|(n, _)| n == "id")
                .map(|(_, v)| v)
            {
                spans.insert(id, (t.start, t.end));
            }
        }
        let mut inner = String::new();
        for e in order {
            match spans.get(&e.sid) {
                Some(&(a, b)) if self.t.slide(&e.sid).is_some_and(|s| s.rid == e.rid) => {
                    inner.push_str(&xml[a..b])
                }
                _ => inner.push_str(&format!(
                    "<{}sldId id=\"{}\" {r}:id=\"{}\"/>",
                    if p.is_empty() {
                        String::new()
                    } else {
                        format!("{p}:")
                    },
                    e.sid,
                    e.rid
                )),
            }
        }
        let lt = &tags[list];
        let new_xml = if lt.end == lt.open_end {
            // `<p:sldIdLst/>`
            format!(
                "{}>{inner}</{}>{}",
                &xml[..lt.open_end - 2],
                lt.qname,
                &xml[lt.end..]
            )
        } else {
            let close = xml[..lt.end].rfind("</").ok_or("bad slide list")?;
            format!("{}{inner}{}", &xml[..lt.open_end], &xml[close..])
        };
        self.plan
            .replace
            .insert(self.t.pres.clone(), new_xml.into_bytes());
        let kept: HashSet<&str> = order.iter().map(|e| e.rid.as_str()).collect();
        let gone: HashSet<&str> = self
            .t
            .slides
            .iter()
            .map(|s| s.rid.as_str())
            .filter(|r| !kept.contains(r))
            .collect();
        let mut rels: IndexMap<String, Relationship> = self
            .t
            .pres_rels
            .iter()
            .filter(|(id, _)| !gone.contains(id.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for r in added {
            if kept.contains(r.id.as_str()) {
                rels.insert(r.id.clone(), r.clone());
            }
        }
        if rels != self.t.pres_rels {
            self.plan.replace.insert(
                relationships_part_for(&self.t.pres),
                rels_xml(&rels).into_bytes(),
            );
        }
        Ok(())
    }

    // ------------------------------------------------------------ everything else

    /// Parts outside the slides changed here (notes, layouts, masters, theme): taken when the
    /// stored copy did not change them and their relationships are the same, else reported.
    fn other_parts(&mut self, handled: &HashSet<String>) -> Result<(), String> {
        let mut skip: HashSet<String> = handled.clone();
        for side in [&self.b, &self.m, &self.t] {
            skip.insert(side.pres.clone());
            for s in &side.slides {
                skip.insert(s.part.clone());
            }
        }
        for name in self.plan.remove.iter().chain(self.plan.add.keys()) {
            skip.insert(name.clone());
        }
        // Notes of a slide added here belong to it.
        let added: Vec<String> = self
            .m
            .slides
            .iter()
            .filter(|s| self.b.slide(&s.sid).is_none())
            .map(|s| s.part.clone())
            .collect();
        for part in added {
            let rels = self.m.pkg.rels(&part).map_err(|e| e.to_string())?.clone();
            for r in rels.values() {
                if r.type_ == NOTES_SLIDE || r.type_ == COMMENTS {
                    if let Some(p) = self.m.pkg.target(&part, r) {
                        skip.insert(p);
                    }
                }
            }
        }
        let mut names: Vec<String> = self.b.pkg.part_names().map(str::to_owned).collect();
        for n in self.m.pkg.part_names() {
            if !names.iter().any(|x| x == n) {
                names.push(n.to_owned());
            }
        }
        names.small_sort();
        for name in names {
            let owner_skipped = name
                .strip_suffix(".rels")
                .map(|_| skip.iter().any(|s| relationships_part_for(s) == name))
                .unwrap_or(false);
            if skip.contains(&name)
                || owner_skipped
                || name == "[Content_Types].xml"
                || name == "_rels/.rels"
                || name.starts_with("docProps/")
                || name.contains("/media/")
            {
                continue;
            }
            let bb = self.b.read(&name)?;
            let mb = self.m.read(&name)?;
            if same_bytes(&bb, &mb) {
                continue;
            }
            let tb = self.t.read(&name)?;
            let kind = part_kind(&name);
            let is_rels = name.ends_with(".rels");
            let change = match (&bb, &mb, &tb) {
                (Some(_), Some(m), Some(_)) if !is_rels && same_bytes(&bb, &tb) => {
                    let rp = relationships_part_for(&name);
                    let (brs, mrs) = (self.b.read(&rp)?, self.m.read(&rp)?);
                    if same_bytes(&brs, &mrs) {
                        self.plan.replace.insert(name.clone(), m.clone());
                        self.report.parts += 1;
                        continue;
                    }
                    "relationships"
                }
                (Some(_), Some(_), Some(_)) if same_bytes(&mb, &tb) => continue,
                (Some(_), Some(_), Some(_)) => "changedBothSides",
                (None, Some(_), _) => "added",
                (Some(_), None, _) => "deleted",
                _ => "changed",
            };
            self.report
                .unmerged(json!({ "what": kind, "part": name, "change": change }));
        }
        Ok(())
    }
}

fn fresh_rel(existing: &IndexMap<String, Relationship>, new: &[Relationship]) -> String {
    let n = existing
        .keys()
        .map(String::as_str)
        .chain(new.iter().map(|r| r.id.as_str()))
        .filter_map(|id| id.strip_prefix("rId").and_then(|n| n.parse::<u32>().ok()))
        .max()
        .map_or(1, |n| n + 1);
    format!("rId{n}")
}

/// `ppt/media/image3.png` seen from `ppt/slides/slide2.xml` → `../media/image3.png`.
fn relative_target(from_part: &str, to_part: &str) -> String {
    let from: Vec<&str> = from_part.split('/').collect();
    let to: Vec<&str> = to_part.split('/').collect();
    let from_dir = &from[..from.len().saturating_sub(1)];
    let common = from_dir.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut out: Vec<&str> = vec![".."; from_dir.len() - common];
    out.extend(&to[common..]);
    out.join("/")
}

fn same_bytes(a: &Option<Vec<u8>>, b: &Option<Vec<u8>>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x == y || same_xml(x, y),
        (None, None) => true,
        _ => false,
    }
}

fn same_xml(a: &[u8], b: &[u8]) -> bool {
    let (Ok(a), Ok(b)) = (std::str::from_utf8(a), std::str::from_utf8(b)) else {
        return false;
    };
    match (parse_xml_str(a), parse_xml_str(b)) {
        (Ok(x), Ok(y)) => canon(&x.root) == canon(&y.root),
        _ => false,
    }
}

/// `ppt/notesSlides/notesSlide2.xml` → `notesSlide`.
fn part_kind(name: &str) -> String {
    let file = name.rsplit('/').next().unwrap_or(name);
    let stem = file.split('.').next().unwrap_or(file);
    let kind = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    if name.ends_with(".rels") {
        "relationships".into()
    } else if kind.is_empty() {
        "part".into()
    } else {
        kind.into()
    }
}

fn rels_xml(rels: &IndexMap<String, Relationship>) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for rel in rels.values() {
        out.push_str(&format!(
            "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"",
            esc(&rel.id),
            esc(&rel.type_),
            esc(&rel.target)
        ));
        if rel.mode == RelMode::External {
            out.push_str(" TargetMode=\"External\"");
        }
        out.push_str("/>");
    }
    out.push_str("</Relationships>");
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

// ---------------------------------------------------------------- element helpers

fn elems(el: &Element) -> impl Iterator<Item = &Element> {
    el.children.iter().filter_map(|n| match n {
        Node::Element(e) => Some(e),
        Node::Text(_) => None,
    })
}

fn is(el: &Element, uri: &str, local: &str) -> bool {
    el.ns.as_deref() == Some(uri) && el.local == local
}

fn child<'e>(el: &'e Element, uri: &str, local: &str) -> Option<&'e Element> {
    elems(el).find(|e| is(e, uri, local))
}

fn attr_ns(el: &Element, uri: Option<&str>, local: &str) -> Option<String> {
    el.attrs
        .iter()
        .find(|a| a.ns.as_deref() == uri && a.local == local)
        .map(|a| a.value.clone())
}

/// A form of `el` that two copies share exactly when their content is the same.
fn canon(el: &Element) -> String {
    let mut out = String::new();
    canon_into(el, &mut out, false);
    out
}

/// With `skip_shapes`, the shape tree's children are left out.
fn canon_into(el: &Element, out: &mut String, skip_shapes: bool) {
    out.push('<');
    if let Some(ns) = &el.ns {
        out.push('{');
        out.push_str(ns);
        out.push('}');
    }
    out.push_str(&el.local);
    let mut attrs: Vec<&nitro_xml_opc::xml::Attr> = el.attrs.iter().collect();
    attrs.small_sort_by(|x, y| (x.ns.as_deref(), &x.local).cmp(&(y.ns.as_deref(), &y.local)));
    for a in attrs {
        out.push(' ');
        if let Some(ns) = &a.ns {
            out.push('{');
            out.push_str(ns);
            out.push('}');
        }
        out.push_str(&a.local);
        out.push_str("=\"");
        out.push_str(&a.value.replace('"', "&quot;"));
        out.push('"');
    }
    out.push('>');
    if skip_shapes && is(el, ns::P, "spTree") {
        out.push_str("</>");
        return;
    }
    let keep_space = el.local == "t";
    for c in &el.children {
        match c {
            Node::Text(s) => {
                if keep_space || !s.trim().is_empty() {
                    out.push_str(&s.replace('<', "&lt;"));
                }
            }
            Node::Element(e) => canon_into(e, out, skip_shapes),
        }
    }
    out.push_str("</>");
}

/// A shape's text for the report, shortened.
fn excerpt(el: &Element) -> String {
    let mut text = String::new();
    let mut stack = vec![el];
    while let Some(e) = stack.pop() {
        if e.local == "t" {
            text.push_str(&e.text_content());
            continue;
        }
        if e.local == "p" && !text.is_empty() && !text.ends_with(' ') {
            text.push(' ');
        }
        let mut kids: Vec<&Element> = elems(e).collect();
        kids.reverse();
        stack.extend(kids);
    }
    let text = text.trim();
    let mut out: String = text.chars().take(EXCERPT).collect();
    if text.chars().count() > EXCERPT {
        out.push('…');
    }
    out
}

// ---------------------------------------------------------------- raw markup

/// An element's place in the markup.
struct Tag {
    start: usize,
    open_end: usize,
    end: usize,
    qname: String,
    parent: Option<usize>,
}

/// Every element of `xml` in document order, with byte spans.
fn scan(xml: &str) -> Result<Vec<Tag>, String> {
    let b = xml.as_bytes();
    let bad = || "malformed XML".to_owned();
    let mut tags: Vec<Tag> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut i = 0;
    while let Some(off) = xml[i..].find('<') {
        let s = i + off;
        let rest = &xml[s..];
        let skip_to = |pat: &str| rest.find(pat).map(|k| s + k + pat.len()).ok_or_else(bad);
        if rest.starts_with("<?") {
            i = skip_to("?>")?;
            continue;
        }
        if rest.starts_with("<!--") {
            i = skip_to("-->")?;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            i = skip_to("]]>")?;
            continue;
        }
        if rest.starts_with("<!") {
            i = skip_to(">")?;
            continue;
        }
        if rest.starts_with("</") {
            let e = skip_to(">")?;
            let top = stack.pop().ok_or_else(bad)?;
            tags[top].end = e;
            i = e;
            continue;
        }
        let mut j = s + 1;
        let mut quote = 0u8;
        while j < b.len() {
            let c = b[j];
            if quote != 0 {
                if c == quote {
                    quote = 0;
                }
            } else if c == b'"' || c == b'\'' {
                quote = c;
            } else if c == b'>' {
                break;
            }
            j += 1;
        }
        if j >= b.len() {
            return Err(bad());
        }
        let self_closing = b[j - 1] == b'/';
        let name_end = xml[s + 1..j]
            .find(|c: char| c.is_whitespace() || c == '/')
            .map_or(j, |k| s + 1 + k);
        tags.push(Tag {
            start: s,
            open_end: j + 1,
            end: if self_closing { j + 1 } else { 0 },
            qname: xml[s + 1..name_end].to_owned(),
            parent: stack.last().copied(),
        });
        if !self_closing {
            stack.push(tags.len() - 1);
        }
        i = j + 1;
    }
    if !stack.is_empty() {
        return Err(bad());
    }
    Ok(tags)
}

/// Attribute names and raw values of an opening tag.
fn attrs_of(open: &str) -> Vec<(String, String)> {
    attr_spans(open)
        .into_iter()
        .map(|(n, v, _)| (n, v))
        .collect()
}

/// Attribute names, raw values and where each value starts in the opening tag.
fn attr_spans(open: &str) -> Vec<(String, String, usize)> {
    let b = open.as_bytes();
    let mut out = Vec::new();
    let mut i = open.find(|c: char| c.is_whitespace()).unwrap_or(open.len());
    loop {
        while i < b.len() && (b[i] as char).is_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] == b'/' || b[i] == b'>' {
            break;
        }
        let ns = i;
        while i < b.len() && b[i] != b'=' && !(b[i] as char).is_whitespace() {
            i += 1;
        }
        let name = &open[ns..i];
        while i < b.len() && b[i] != b'"' && b[i] != b'\'' {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let q = b[i];
        let vs = i + 1;
        let Some(len) = open[vs..].find(q as char) else {
            break;
        };
        out.push((name.to_owned(), open[vs..vs + len].to_owned(), vs));
        i = vs + len + 1;
    }
    out
}

/// Rewrite attribute values in every opening tag: `f(name, value)` returns the new value.
fn rewrite_attrs(xml: &str, f: impl FnMut(&str, &str) -> Option<String>) -> String {
    rewrite_attrs_where(xml, |_| true, f)
}

/// As [`rewrite_attrs`], only in elements whose local name is `local`.
fn rewrite_attrs_in(xml: &str, local: &str, f: impl FnMut(&str, &str) -> Option<String>) -> String {
    rewrite_attrs_where(xml, |q| q.rsplit(':').next() == Some(local), f)
}

fn rewrite_attrs_where(
    xml: &str,
    pick: impl Fn(&str) -> bool,
    mut f: impl FnMut(&str, &str) -> Option<String>,
) -> String {
    let Ok(tags) = scan(xml) else {
        return xml.to_owned();
    };
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for t in tags.iter().filter(|t| pick(&t.qname)) {
        for (name, value, at) in attr_spans(&xml[t.start..t.open_end]) {
            if let Some(new) = f(&name, &value) {
                edits.push((t.start + at, t.start + at + value.len(), esc(&new)));
            }
        }
    }
    let mut out = xml.to_owned();
    edits.small_sort_by_key(|e| std::cmp::Reverse(e.0));
    for (a, b, s) in edits {
        out.replace_range(a..b, &s);
    }
    out
}

/// Namespace declarations of an opening tag (`""` for the default namespace).
fn decls(open: &str) -> Vec<(String, String)> {
    attrs_of(open)
        .into_iter()
        .filter_map(|(n, v)| {
            if n == "xmlns" {
                Some((String::new(), v))
            } else {
                n.strip_prefix("xmlns:").map(|p| (p.to_owned(), v))
            }
        })
        .collect()
}

fn decl<'d>(decls: &'d [(String, String)], prefix: &str) -> Option<&'d str> {
    decls
        .iter()
        .find(|(p, _)| p == prefix)
        .map(|(_, u)| u.as_str())
}

fn prefix_for(decls: &[(String, String)], uri: &str) -> Option<String> {
    decls.iter().find(|(_, u)| u == uri).map(|(p, _)| p.clone())
}

fn prefix(qname: &str) -> &str {
    qname.split_once(':').map_or("", |(p, _)| p)
}

fn qname(prefix: &str, local: &str) -> String {
    if prefix.is_empty() {
        local.to_owned()
    } else {
        format!("{prefix}:{local}")
    }
}

// ---------------------------------------------------------------- report

struct Report {
    prefer: Prefer,
    conflicts: Vec<Value>,
    conflict_count: usize,
    unmerged: Vec<Value>,
    slides_changed: usize,
    slides_inserted: usize,
    slides_deleted: usize,
    slides_moved: usize,
    shapes_changed: usize,
    shapes_inserted: usize,
    shapes_deleted: usize,
    relationships: usize,
    media: usize,
    parts: usize,
}

impl Report {
    fn new(prefer: Prefer) -> Self {
        Self {
            prefer,
            conflicts: Vec::new(),
            conflict_count: 0,
            unmerged: Vec::new(),
            slides_changed: 0,
            slides_inserted: 0,
            slides_deleted: 0,
            slides_moved: 0,
            shapes_changed: 0,
            shapes_inserted: 0,
            shapes_deleted: 0,
            relationships: 0,
            media: 0,
            parts: 0,
        }
    }

    fn conflict(&mut self, c: Value) {
        self.conflict_count += 1;
        if self.conflicts.len() < MAX_LISTED {
            self.conflicts.push(c);
        }
    }

    fn unmerged(&mut self, entry: Value) {
        if self.unmerged.len() < MAX_LISTED && !self.unmerged.contains(&entry) {
            self.unmerged.push(entry);
        }
    }

    fn finish(self, bytes: Vec<u8>, result: &str) -> MergeOutcome {
        let report = json!({
            "result": result,
            "prefer": self.prefer.label(),
            "applied": {
                "slidesChanged": self.slides_changed,
                "slidesInserted": self.slides_inserted,
                "slidesDeleted": self.slides_deleted,
                "slidesMoved": self.slides_moved,
                "shapesChanged": self.shapes_changed,
                "shapesInserted": self.shapes_inserted,
                "shapesDeleted": self.shapes_deleted,
                "relationships": self.relationships,
                "media": self.media,
                "parts": self.parts,
            },
            "conflictCount": self.conflict_count,
            "conflicts": self.conflicts,
            "unmerged": self.unmerged,
            "warnings": [],
        });
        MergeOutcome { bytes, report }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_targets_climb_out_of_the_slide_folder() {
        // Catches: a carried picture or slide pointing at `ppt/slides/ppt/media/...` instead of
        // `../media/...`, so PowerPoint shows a red X.
        assert_eq!(
            relative_target("ppt/slides/slide2.xml", "ppt/media/image3.png"),
            "../media/image3.png"
        );
        assert_eq!(
            relative_target("ppt/presentation.xml", "ppt/slides/slide11.xml"),
            "slides/slide11.xml"
        );
    }

    #[test]
    fn attribute_rewrites_touch_values_not_text() {
        // Catches: a relationship id rename that also rewrites slide text or a lookalike
        // attribute (`r:id` vs `id`).
        let xml = r#"<p:pic><p:cNvPr id="4" name="rId2"/><a:blip r:embed="rId2"/><a:t>rId2</a:t></p:pic>"#;
        let out = rewrite_attrs(xml, |n, v| {
            (n == "r:embed" && v == "rId2").then(|| "rId9".into())
        });
        assert_eq!(
            out,
            r#"<p:pic><p:cNvPr id="4" name="rId2"/><a:blip r:embed="rId9"/><a:t>rId2</a:t></p:pic>"#
        );
    }
}
