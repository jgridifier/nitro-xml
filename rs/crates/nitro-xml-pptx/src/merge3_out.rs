// SPDX-License-Identifier: MIT
//! The merged deck while it is being put together (#698): the stored copy's parts with their
//! changes, parts copied from this side with everything they refer to, and the clean-up of parts
//! nothing points at any more.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use nitro_xml_opc::merge_xml::{attr_spans, esc, prefix, scan, Outcome, Tree};
use nitro_xml_opc::opc::rel_types::{
    COMMENTS, DIAGRAM_DATA, NOTES_SLIDE, SLIDE, SLIDE_LAYOUT, SLIDE_MASTER,
};
use nitro_xml_opc::opc::{
    content_type_for_part, relationships_part_for, resolve_part_path, RelMode, Relationship,
};
use nitro_xml_opc::write::{PackageWriter, PartWrite};
use nitro_xml_opc::xml::ns;
use serde_json::json;

use crate::merge3::Report;
use crate::merge3_deck::{is_xml, refs_in, Deck, NOTES_MASTER};

/// Slide masters and layouts share one range of ids, from here up.
const FIRST_LAYOUT_ID: u64 = 2_147_483_648;

/// Relationships whose target is copied along with the markup that refers to it.
fn portable(type_: &str) -> bool {
    matches!(
        type_.rsplit('/').next().unwrap_or(""),
        "image"
            | "hyperlink"
            | "chart"
            | "chartEx"
            | "chartUserShapes"
            | "chartColorStyle"
            | "chartStyle"
            | "package"
            | "oleObject"
            | "diagramData"
            | "diagramLayout"
            | "diagramQuickStyle"
            | "diagramColors"
            | "diagramDrawing"
            | "audio"
            | "video"
            | "media"
            | "theme"
            | "themeOverride"
            | "comments"
            | "tags"
            | "vmlDrawing"
    ) && type_ != COMMENTS
}

fn short(type_: &str) -> String {
    format!("relationship:{}", type_.rsplit('/').next().unwrap_or(""))
}

pub(crate) struct Out<'a> {
    pub m: Deck<'a>,
    pub t: Deck<'a>,
    pub report: Report,
    /// Stored parts whose markup changed.
    xml: IndexMap<String, String>,
    /// Relationships of stored and new parts, where they changed.
    rels: IndexMap<String, IndexMap<String, Relationship>>,
    add: IndexMap<String, (Vec<u8>, Option<String>)>,
    /// This side's slides, layouts, masters and notes masters → the merged deck's.
    pub map: HashMap<String, String>,
    /// Other parts copied from this side → their name in the merged deck.
    copied: HashMap<String, String>,
    /// Names promised to parts that are not written yet.
    reserved: HashSet<String>,
    /// Ids of masters and layouts in use.
    page_ids: HashSet<String>,
}

impl<'a> Out<'a> {
    pub fn new(m: Deck<'a>, t: Deck<'a>, report: Report) -> Self {
        let page_ids = t
            .masters
            .iter()
            .flat_map(|x| std::iter::once(&x.id).chain(x.layouts.iter().map(|l| &l.id)))
            .cloned()
            .collect();
        Self {
            m,
            t,
            report,
            xml: IndexMap::new(),
            rels: IndexMap::new(),
            add: IndexMap::new(),
            map: HashMap::new(),
            copied: HashMap::new(),
            reserved: HashSet::new(),
            page_ids,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.xml.is_empty() && self.rels.is_empty() && self.add.is_empty()
    }

    // ------------------------------------------------------------ parts of the merged deck

    pub fn text(&mut self, part: &str) -> Result<String, String> {
        if let Some(x) = self.xml.get(part) {
            return Ok(x.clone());
        }
        if let Some((b, _)) = self.add.get(part) {
            return String::from_utf8(b.clone()).map_err(|e| e.to_string());
        }
        self.t.text(part)
    }

    pub fn set_text(&mut self, part: &str, xml: String) {
        match self.add.get_mut(part) {
            Some((b, _)) => *b = xml.into_bytes(),
            None => {
                self.xml.insert(part.to_owned(), xml);
            }
        }
    }

    pub fn rels(&mut self, part: &str) -> Result<IndexMap<String, Relationship>, String> {
        match self.rels.get(part) {
            Some(r) => Ok(r.clone()),
            None if self.add.contains_key(part) => Ok(IndexMap::new()),
            None => self.t.rels(part),
        }
    }

    pub fn set_rels(&mut self, part: &str, rels: IndexMap<String, Relationship>) {
        self.rels.insert(part.to_owned(), rels);
    }

    /// The id of `part`'s relationship to `target`, added when it has none.
    pub fn link(
        &mut self,
        part: &str,
        type_: &str,
        target: &str,
        mode: RelMode,
    ) -> Result<String, String> {
        let mut rels = self.rels(part)?;
        let there = |r: &Relationship| {
            r.type_ == type_
                && r.mode == mode
                && match mode {
                    RelMode::External => r.target == target,
                    RelMode::Internal => resolve_part_path(part, &r.target) == target,
                }
        };
        if let Some(r) = rels.values().find(|r| there(r)) {
            return Ok(r.id.clone());
        }
        let n = rels
            .keys()
            .filter_map(|id| id.strip_prefix("rId").and_then(|n| n.parse::<u32>().ok()))
            .max()
            .map_or(1, |n| n + 1);
        let id = format!("rId{n}");
        rels.insert(
            id.clone(),
            Relationship {
                id: id.clone(),
                type_: type_.to_owned(),
                target: match mode {
                    RelMode::External => target.to_owned(),
                    RelMode::Internal => relative_target(part, target),
                },
                mode,
            },
        );
        self.rels.insert(part.to_owned(), rels);
        self.report.relationships += 1;
        Ok(id)
    }

    fn free_name(&self, want: &str) -> String {
        let taken =
            |n: &str| self.t.pkg.has(n) || self.add.contains_key(n) || self.reserved.contains(n);
        if !taken(want) {
            return want.to_owned();
        }
        let (dir, file) = want.rsplit_once('/').unwrap_or(("", want));
        let (stem, ext) = file.rsplit_once('.').unwrap_or((file, ""));
        let stem = stem.trim_end_matches(|c: char| c.is_ascii_digit());
        let mut n = 1;
        loop {
            let name = if ext.is_empty() {
                format!("{dir}/{stem}{n}")
            } else {
                format!("{dir}/{stem}{n}.{ext}")
            };
            if !taken(&name) {
                return name;
            }
            n += 1;
        }
    }

    /// Promise this side's page `part` a name in the merged deck, so pages can link to each other
    /// before they are all there.
    pub fn reserve(&mut self, part: &str) -> String {
        let name = self.free_name(part);
        self.reserved.insert(name.clone());
        self.map.insert(part.to_owned(), name.clone());
        name
    }

    // ------------------------------------------------------------ copying from this side

    /// The relationship id, on the merged deck's `t_part`, for this side's relationship `rid` of
    /// `m_part`: found there or added, with a copy of what it points at. `near` lists the ids the
    /// stored version of the same shape uses, whose chart or diagram is the one to keep.
    pub fn resolve_rel(
        &mut self,
        (m_part, rid): (&str, &str),
        t_part: &str,
        near: &[String],
    ) -> Result<String, String> {
        let m_rels = self.m.rels(m_part)?;
        let r = m_rels.get(rid).ok_or("relationship")?;
        if r.mode == RelMode::External {
            if !portable(&r.type_) {
                return Err(short(&r.type_));
            }
            return self.link(t_part, &r.type_, &r.target, RelMode::External);
        }
        let mp = self.m.pkg.target(m_part, r).ok_or("relationship")?;
        if let Some(tp) = self.page(&r.type_, &mp)? {
            return self.link(t_part, &r.type_, &tp, RelMode::Internal);
        }
        if !portable(&r.type_) {
            return Err(short(&r.type_));
        }
        let sig = self.m.sig(&mp)?;
        for t in self.rels(t_part)?.into_values() {
            if t.type_ != r.type_ || t.mode == RelMode::External {
                continue;
            }
            let tp = resolve_part_path(t_part, &t.target);
            // A picture is shared; a chart belongs to its shape.
            let same = if self.add.contains_key(&tp) {
                !is_xml(&mp) && self.copied.get(&mp) == Some(&tp)
            } else {
                (!is_xml(&mp) || near.contains(&t.id))
                    && self.t.pkg.has(&tp)
                    && self.t.sig(&tp)? == sig
            };
            if same {
                return Ok(t.id);
            }
        }
        let first = !self.copied.contains_key(&mp);
        let name = self.copy(&mp)?;
        let id = self.link(t_part, &r.type_, &name, RelMode::Internal)?;
        if first && r.type_ == DIAGRAM_DATA {
            self.point_at_drawing(m_part, t_part, &name)?;
        }
        Ok(id)
    }

    /// A SmartArt's data names its finished drawing by a relationship id of the slide.
    fn point_at_drawing(&mut self, m_part: &str, t_part: &str, data: &str) -> Result<(), String> {
        let xml = self.text(data)?;
        let Some(at) = xml.find(" relId=\"").map(|i| i + 8) else {
            return Ok(());
        };
        let end = at + xml[at..].find('"').ok_or("SmartArt data")?;
        let old = &xml[at..end];
        if !self.m.rels(m_part)?.contains_key(old) {
            return Ok(());
        }
        let new = self.resolve_rel((m_part, old), t_part, &[])?;
        self.set_text(data, format!("{}{new}{}", &xml[..at], &xml[end..]));
        Ok(())
    }

    /// The merged deck's page for this side's page `mp`, when `type_` leads to one.
    fn page(&mut self, type_: &str, mp: &str) -> Result<Option<String>, String> {
        if ![SLIDE, SLIDE_LAYOUT, SLIDE_MASTER, NOTES_SLIDE, NOTES_MASTER].contains(&type_) {
            return Ok(None);
        }
        if type_ == SLIDE_LAYOUT {
            return self.layout(mp).map(Some);
        }
        if type_ == NOTES_MASTER {
            return self.notes_master(mp).map(Some);
        }
        if let Some(p) = self.map.get(mp) {
            return Ok(Some(p.clone()));
        }
        if type_ != NOTES_SLIDE {
            return Err(short(type_));
        }
        // The speaker notes of a slide being copied.
        let name = self.reserve(mp);
        if let Err(why) = self.copy_as(mp, &name, &[]) {
            self.map.remove(mp);
            return Err(why);
        }
        self.report.notes += 1;
        Ok(Some(name))
    }

    /// Give the merged deck's slide `t_part` this side's notes page `mp`.
    pub fn link_notes(&mut self, mp: &str, t_part: &str) -> Result<(), String> {
        let name = self.page(NOTES_SLIDE, mp)?.ok_or("notes")?;
        self.link(t_part, NOTES_SLIDE, &name, RelMode::Internal)?;
        Ok(())
    }

    /// Copy this side's part `mp`, and what it refers to, under a free name. A picture or other
    /// file the stored copy already has under that name is not copied again.
    fn copy(&mut self, mp: &str) -> Result<String, String> {
        if let Some(n) = self.copied.get(mp) {
            return Ok(n.clone());
        }
        if !is_xml(mp)
            && self.t.pkg.has(mp)
            && self.t.pkg.fingerprint(mp) == self.m.pkg.fingerprint(mp)
        {
            self.copied.insert(mp.to_owned(), mp.to_owned());
            return Ok(mp.to_owned());
        }
        let name = self.free_name(mp);
        self.copied.insert(mp.to_owned(), name.clone());
        if let Err(why) = self.copy_as(mp, &name, &[]) {
            self.copied.remove(mp);
            return Err(why);
        }
        if name.contains("/media/") {
            self.report.media += 1;
        }
        Ok(name)
    }

    /// Copy this side's part `mp` as `name`. Relationships of the types in `leave` stay behind.
    pub fn copy_as(&mut self, mp: &str, name: &str, leave: &[&str]) -> Result<(), String> {
        let bytes = self
            .m
            .pkg
            .read(mp)
            .map_err(|e| e.to_string())?
            .ok_or("missing")?;
        let rels = self.m.rels(mp)?;
        let mut out: IndexMap<String, Relationship> = IndexMap::new();
        for r in rels.into_values() {
            if leave.contains(&r.type_.as_str()) {
                continue;
            }
            let target = match self.m.pkg.target(mp, &r) {
                None => r.target.clone(),
                Some(p) => {
                    let to = match self.page(&r.type_, &p)? {
                        Some(to) => to,
                        None if portable(&r.type_) => self.copy(&p)?,
                        None => return Err(short(&r.type_)),
                    };
                    relative_target(name, &to)
                }
            };
            out.insert(r.id.clone(), Relationship { target, ..r });
        }
        let ct = if content_type_for_part(self.t.pkg.content_types(), name)
            == self.m.pkg.content_type(mp)
        {
            None
        } else {
            self.m.pkg.content_type(mp).map(str::to_owned)
        };
        self.reserved.remove(name);
        self.add.insert(name.to_owned(), (bytes, ct));
        if !out.is_empty() {
            self.rels.insert(name.to_owned(), out);
        }
        Ok(())
    }

    // ------------------------------------------------------------ layouts and masters

    /// The merged deck's layout for this side's layout `mp`, copied when it is new.
    pub fn layout(&mut self, mp: &str) -> Result<String, String> {
        if let Some(p) = self.map.get(mp) {
            return Ok(p.clone());
        }
        let (i, k) = self
            .m
            .masters
            .iter()
            .enumerate()
            .find_map(|(i, x)| Some((i, x.layouts.iter().position(|l| l.part == mp)?)))
            .ok_or("layout")?;
        let master = self.m.masters[i].part.clone();
        if !self.map.contains_key(&master) {
            self.master(i)?;
            return self.map.get(mp).cloned().ok_or("layout".into());
        }
        let owner = self.map[&master].clone();
        let name = self.reserve(mp);
        if let Err(why) = self.copy_as(mp, &name, &[]) {
            self.map.remove(mp);
            return Err(why);
        }
        let want = self.m.masters[i].layouts[k].id.clone();
        let id = self.fresh_page_id(&want);
        let rid = self.link(&owner, SLIDE_LAYOUT, &name, RelMode::Internal)?;
        // After the layout it follows here.
        let mut after = None;
        for l in self.m.masters[i].layouts[..k].iter().rev() {
            if let Some(p) = self.map.get(&l.part).cloned() {
                after = Some(p);
                break;
            }
        }
        let after = match after {
            Some(p) => self
                .rels(&owner)?
                .values()
                .find(|r| r.type_ == SLIDE_LAYOUT && resolve_part_path(&owner, &r.target) == p)
                .map(|r| r.id.clone()),
            None => None,
        };
        self.list_page(
            &owner,
            ("sldLayoutIdLst", "sldLayoutId"),
            Some(&id),
            &rid,
            after,
        )?;
        self.report.layouts_added += 1;
        Ok(name)
    }

    /// Copy this side's master `i` with its theme and layouts.
    pub fn master(&mut self, i: usize) -> Result<String, String> {
        let mp = self.m.masters[i].part.clone();
        if let Some(p) = self.map.get(&mp) {
            return Ok(p.clone());
        }
        let layouts: Vec<(String, String)> = self.m.masters[i]
            .layouts
            .iter()
            .map(|l| (l.id.clone(), l.part.clone()))
            .collect();
        let name = self.reserve(&mp);
        for (_, l) in &layouts {
            self.reserve(l);
        }
        let done = (|| {
            self.copy_as(&mp, &name, &[])?;
            for (_, l) in &layouts {
                let to = self.map[l].clone();
                self.copy_as(l, &to, &[])?;
            }
            Ok::<(), String>(())
        })();
        if let Err(why) = done {
            self.map.remove(&mp);
            for (_, l) in &layouts {
                self.map.remove(l);
            }
            return Err(why);
        }
        let mut ids: HashMap<String, String> = HashMap::new();
        for (id, _) in &layouts {
            let new = self.fresh_page_id(id);
            ids.insert(id.clone(), new);
        }
        let xml = self.text(&name)?;
        let mut out = Outcome::default();
        for t in scan(&xml)? {
            if t.qname.rsplit(':').next() != Some("sldLayoutId") {
                continue;
            }
            for (n, v, at) in attr_spans(&xml[t.start..t.open_end]) {
                if let Some(new) = ids.get(&v).filter(|_| n == "id") {
                    out.edit(t.start + at, t.start + at + v.len(), new.clone());
                }
            }
        }
        if out.changed() {
            let tree = Tree::parse(&xml)?;
            self.set_text(&name, out.apply(&tree.view()?));
        }
        let want = self.m.masters[i].id.clone();
        let id = self.fresh_page_id(&want);
        let pres = self.t.pres.clone();
        let rid = self.link(&pres, SLIDE_MASTER, &name, RelMode::Internal)?;
        self.list_page(
            &pres,
            ("sldMasterIdLst", "sldMasterId"),
            Some(&id),
            &rid,
            None,
        )?;
        self.report.masters_added += 1;
        Ok(name)
    }

    /// The merged deck has at most one notes master: the stored copy's, or this side's.
    fn notes_master(&mut self, mp: &str) -> Result<String, String> {
        if let Some(p) = self.map.get(mp) {
            return Ok(p.clone());
        }
        let pres = self.t.pres.clone();
        if let Some(p) = self.t.related(&pres, NOTES_MASTER)? {
            self.map.insert(mp.to_owned(), p.clone());
            return Ok(p);
        }
        let name = self.reserve(mp);
        if let Err(why) = self.copy_as(mp, &name, &[]) {
            self.map.remove(mp);
            return Err(why);
        }
        let rid = self.link(&pres, NOTES_MASTER, &name, RelMode::Internal)?;
        self.list_page(
            &pres,
            ("notesMasterIdLst", "notesMasterId"),
            None,
            &rid,
            None,
        )?;
        Ok(name)
    }

    fn fresh_page_id(&mut self, want: &str) -> String {
        let id = if self.page_ids.contains(want) || want.is_empty() {
            let max = self.page_ids.iter().filter_map(|i| i.parse::<u64>().ok());
            let next = max.max().map_or(FIRST_LAYOUT_ID, |n| n + 1);
            next.max(FIRST_LAYOUT_ID).to_string()
        } else {
            want.to_owned()
        };
        self.page_ids.insert(id.clone());
        id
    }

    /// Add an entry to an id list of `part` (made when it has none), after the entry with
    /// relationship `after` or at the end.
    fn list_page(
        &mut self,
        part: &str,
        (list, entry): (&str, &str),
        id: Option<&str>,
        rid: &str,
        after: Option<String>,
    ) -> Result<(), String> {
        let xml = self.text(part)?;
        let (p, r) = page_prefixes(&xml)?;
        let id = id.map(|i| format!(" id=\"{i}\"")).unwrap_or_default();
        let text = format!("<{p}{entry}{id} {r}:id=\"{rid}\"/>");
        let tree = Tree::parse(&xml)?;
        let out =
            {
                let v = tree.view()?;
                let mut out = Outcome::default();
                match v.child(0, list) {
                    Some(l) if v.items[l].kids.is_empty() => out.edit(
                        v.items[l].start,
                        v.items[l].end,
                        format!("<{p}{list}>{text}</{p}{list}>"),
                    ),
                    Some(l) => {
                        let kids = &v.items[l].kids;
                        let at =
                            kids.iter()
                                .find(|&&k| {
                                    after.is_some()
                                        && v.items[k].el.attrs.iter().any(|a| {
                                            a.ns.is_some() && Some(&a.value) == after.as_ref()
                                        })
                                })
                                .or(kids.last())
                                .map_or(v.items[l].open_end, |&k| v.items[k].end);
                        out.edit(at, at, text);
                    }
                    None => {
                        // The lists stand in this order, before everything else but a master's shapes
                        // and color map.
                        let before = [
                            "cSld",
                            "clrMap",
                            "sldMasterIdLst",
                            "notesMasterIdLst",
                            "handoutMasterIdLst",
                        ];
                        let n = before.iter().position(|x| *x == list).unwrap_or(2);
                        let at = v.items[0]
                            .kids
                            .iter()
                            .rfind(|&&k| before[..n].contains(&v.items[k].el.local.as_str()))
                            .map_or(v.items[0].open_end, |&k| v.items[k].end);
                        out.edit(at, at, format!("<{p}{list}>{text}</{p}{list}>"));
                    }
                }
                out.apply(&v)
            };
        self.set_text(part, out);
        Ok(())
    }

    /// Take the entry with relationship `rid` out of an id list of `part`.
    pub fn unlist_page(&mut self, part: &str, list: &str, target: &str) -> Result<(), String> {
        let gone: Vec<String> = self
            .rels(part)?
            .values()
            .filter(|r| r.mode == RelMode::Internal && resolve_part_path(part, &r.target) == target)
            .map(|r| r.id.clone())
            .collect();
        let tree = Tree::parse(&self.text(part)?)?;
        let out = {
            let v = tree.view()?;
            let mut out = Outcome::default();
            for &k in v.child(0, list).map_or(&Vec::new(), |l| &v.items[l].kids) {
                let named = |a: &nitro_xml_opc::xml::Attr| {
                    a.ns.as_deref() == Some(ns::R) && gone.contains(&a.value)
                };
                if v.items[k].el.attrs.iter().any(named) {
                    out.edit(v.items[k].start, v.items[k].end, String::new());
                }
            }
            out.apply(&v)
        };
        self.set_text(part, out);
        Ok(())
    }

    // ------------------------------------------------------------ writing

    pub fn write(mut self, theirs: &[u8]) -> Result<(Vec<u8>, Report), String> {
        // Relationships markup no longer refers to: a deleted picture, slide or layout.
        let changed: Vec<String> = self.xml.keys().cloned().collect();
        let mut dropped = false;
        for part in changed {
            let (old, new) = (refs_in(&self.t.text(&part)?)?, refs_in(&self.xml[&part])?);
            if old.iter().all(|r| new.contains(r)) {
                continue;
            }
            let mut rels = self.rels(&part)?;
            let n = rels.len();
            rels.retain(|id, _| !old.contains(id) || new.contains(id));
            if rels.len() != n {
                dropped = true;
                self.rels.insert(part, rels);
            }
        }
        // A relationship pointed elsewhere (a slide on another layout) leaves nothing behind
        // unless the old target has gone from the deck too.
        let mut w = PackageWriter::open(theirs).map_err(|e| e.to_string())?;
        let after = self.reached(true)?;
        if dropped {
            for part in self.reached(false)? {
                if after.contains(&part) {
                    continue;
                }
                w.remove(&relationships_part_for(&part));
                w.remove(&part);
                let key = format!("/{part}");
                if w.content_types_mut().overrides.remove(&key).is_some() {
                    w.touch_content_types();
                }
            }
        }
        for (name, xml) in self.xml {
            if after.contains(&name) {
                w.replace(&name, xml.into_bytes());
            }
        }
        for (name, (bytes, ct)) in self.add {
            if !after.contains(&name) {
                continue;
            }
            let mut part = PartWrite::bytes(bytes);
            if let Some(ct) = ct {
                part = part.with_content_type(ct);
            }
            w.add(name, part);
        }
        for (owner, rels) in self.rels {
            if after.contains(&owner) {
                w.add(
                    relationships_part_for(&owner),
                    PartWrite::bytes(rels_xml(&rels).into_bytes()),
                );
            }
        }
        Ok((w.finish().map_err(|e| e.to_string())?, self.report))
    }

    /// Every part reached from the package's root, in the merged deck or the stored one.
    fn reached(&mut self, merged: bool) -> Result<HashSet<String>, String> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut stack = vec![String::new()];
        while let Some(p) = stack.pop() {
            let rels = if merged {
                self.rels(&p)?
            } else {
                self.t.rels(&p)?
            };
            for r in rels.values().filter(|r| r.mode == RelMode::Internal) {
                let base = if p.is_empty() { "/" } else { p.as_str() };
                let to = resolve_part_path(base, &r.target);
                let to = match self.t.pkg.actual(&to) {
                    Some(name) if !self.add.contains_key(&to) => name.to_owned(),
                    _ => to,
                };
                if seen.insert(to.clone()) {
                    stack.push(to);
                }
            }
        }
        // Not reached before either: not this merge's to judge.
        if merged {
            seen.extend(
                self.xml
                    .keys()
                    .filter(|k| self.t.pkg.has(k))
                    .cloned()
                    .collect::<Vec<_>>(),
            );
        }
        Ok(seen)
    }

    /// Note a page this side added that could not be copied.
    pub fn not_added(&mut self, what: &str, key: &str, id: &str, why: &str) {
        self.report.unmerged(json!({
            "what": what,
            key: id,
            "change": "added",
            "reason": why,
        }));
    }
}

/// `p:` (or nothing) for the deck's own elements and the prefix of relationship ids, as declared
/// on the root of `xml`.
pub(crate) fn page_prefixes(xml: &str) -> Result<(String, String), String> {
    let tags = scan(xml)?;
    let root = tags.first().ok_or("empty part")?;
    let own = prefix(&root.qname);
    let p = if own.is_empty() {
        String::new()
    } else {
        format!("{own}:")
    };
    let r = attr_spans(&xml[root.start..root.open_end])
        .into_iter()
        .find_map(|(n, v, _)| {
            n.strip_prefix("xmlns:")
                .filter(|_| v == ns::R)
                .map(str::to_owned)
        })
        .ok_or("namespace")?;
    Ok((p, r))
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
}
