// SPDX-License-Identifier: MIT
//! Three-way merge of two edited copies of one PowerPoint deck (#698).
//!
//! `base` is the revision both sides started from, `mine` is this side's save and `theirs` is the
//! newer revision found in storage (a colleague in PowerPoint or OneDrive, an agent, another tab).
//! The result is `theirs` with this side's changes applied on top, so every part of `theirs` the
//! merge does not touch is written byte for byte.
//!
//! Slides are matched by their slide id (`p:sldId/@id`, which PowerPoint keeps for the life of a
//! slide), layouts by their id and name, and shapes on a page by their shape id (`p:cNvPr/@id`,
//! unique on a page and kept through a save). What merges:
//! - shapes changed, added, deleted or restacked here, on slides, layouts, masters and speaker
//!   notes both copies still have; a new shape whose id the other side took gets a fresh id. A
//!   shape both sides changed merges setting by setting (one moved it, the other typed in it);
//! - page settings changed here: background, transition, animation, hidden slides, a master's
//!   text styles, the slide size, the theme's colors and fonts;
//! - slides, layouts and masters added here, with their pictures, charts, SmartArt, links and
//!   speaker notes; slides and unused layouts deleted here; a slide put on another layout; and the
//!   slide order when only this side reordered;
//! - sections, comments and any other part changed only here.
//!
//! What both sides changed differently is a conflict: [`Prefer`] picks the side that wins (the
//! stored copy by default) and the report lists each conflict with each side's text. What the
//! merge cannot place (a shape with a control, a comment of the older kind on a new slide) stays
//! as the stored copy has it and is listed under `unmerged`. Nothing is dropped silently.

use std::collections::{HashMap, HashSet};

use nitro_xml_opc::merge_xml::{
    attr_spans, canon, longest_run, merge_part, scan, Carry, Merge, NoRels, Outcome, Side,
    ThemeRules, Tree,
};
use nitro_xml_opc::opc::rel_types::{COMMENTS, NOTES_SLIDE, SLIDE, SLIDE_LAYOUT, THEME};
use nitro_xml_opc::opc::{relationships_part_for, resolve_part_path, RelMode};
use nitro_xml_opc::small_sort::SmallSort;
use nitro_xml_opc::xml::{ns, parse_xml_str, Attr, Element};
use serde_json::{json, Value};

use crate::merge3_deck::{
    match_layouts, match_masters, ranks, rel_refs, shape_ids, Deck, ListRules, Page, PageRules,
    Shape, COMMENT_REL_EXT, NOTES_MASTER,
};
use crate::merge3_out::{page_prefixes, Out};
use crate::presentation::{AUTHORS_REL, MODERN_COMMENTS_REL};
use crate::write::sync_sections;

/// Conflicts listed in full before the rest are only counted.
const MAX_LISTED: usize = 500;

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
    // A new slide that cannot be copied is left out from the start, so no other slide links to it.
    let mut refused: HashMap<String, String> = HashMap::new();
    loop {
        let mut ctx = Ctx {
            prefer: opts.prefer,
            b: Deck::open(base)?,
            o: Out::new(
                Deck::open(mine)?,
                Deck::open(theirs)?,
                Report::new(opts.prefer),
            ),
            layout_of: [HashMap::new(), HashMap::new()],
        };
        if let Some((sid, why)) = ctx.run(&refused)? {
            refused.insert(sid, why);
            continue;
        }
        if ctx.o.is_empty() {
            return Ok(ctx.o.report.finish(theirs.to_vec(), "merged"));
        }
        let (bytes, report) = ctx.o.write(theirs)?;
        return Ok(report.finish(bytes, "merged"));
    }
}

/// A slide in the merged order: its id, its part, and the id this side knows it by (when this
/// side has it).
#[derive(Clone)]
struct Entry {
    sid: String,
    part: String,
    mine: Option<String>,
}

/// Which page a conflict or refusal is on, for the report.
#[derive(Clone)]
struct Place {
    /// `slide`, `layout`, `master` or `notes`.
    what: &'static str,
    /// The slide's id, or the layout's or master's name or part.
    id: String,
}

impl Place {
    fn new(what: &'static str, id: &str) -> Self {
        Self {
            what,
            id: id.to_owned(),
        }
    }

    /// `v` with where it happened.
    fn on(&self, mut v: Value) -> Value {
        match self.what {
            "notes" => {
                v["slide"] = json!(self.id);
                v["notes"] = json!(true);
            }
            what => v[what] = json!(self.id),
        }
        v
    }
}

/// Puts this side's markup on a page of the merged deck.
struct PageCarry<'c, 'a> {
    out: &'c mut Out<'a>,
    m_part: &'c str,
    t_part: &'c str,
    /// Relationship ids the stored version of the same shape uses.
    near: Vec<String>,
    /// This side's shape ids that changed on the way.
    ids: &'c HashMap<String, String>,
    /// Shape ids on the merged page, once known: an animation of another shape is refused.
    present: Option<&'c HashSet<String>>,
}

impl Carry for PageCarry<'_, '_> {
    fn value(&mut self, el: &Element, a: &Attr) -> Result<Option<String>, String> {
        if a.ns.as_deref() == Some(ns::R) {
            // `r:id=""` is a link with an action and no target.
            if a.value.is_empty() {
                return Ok(None);
            }
            return self
                .out
                .resolve_rel((self.m_part, &a.value), self.t_part, &self.near)
                .map(Some);
        }
        let shape = match (el.local.as_str(), a.local.as_str()) {
            ("cNvPr" | "stCxn" | "endCxn", "id") => true,
            // An embedded object of the older kind also lives in the slide's VML drawing.
            ("oleObj" | "control", "spid") => return Err("embedded object".into()),
            (_, "spid") => true,
            _ => false,
        };
        if !shape {
            return Ok(None);
        }
        let new = self.ids.get(&a.value);
        if a.local == "spid" {
            let id = new.unwrap_or(&a.value);
            if self.present.is_some_and(|p| !p.contains(id)) {
                return Err("shape".into());
            }
        }
        Ok(new.cloned())
    }
}

/// A shape tree child on the merged page: the stored copy's, or new markup.
enum Src {
    Theirs(usize),
    New(String),
}

struct Ctx<'a> {
    prefer: Prefer,
    b: Deck<'a>,
    o: Out<'a>,
    /// Each side's layouts → the base layout they are.
    layout_of: [HashMap<String, String>; 2],
}

impl<'a> Ctx<'a> {
    fn mine_wins(&self) -> bool {
        self.prefer == Prefer::Mine
    }

    /// Merge everything. Returns a slide that could not be added, to start again without it.
    fn run(
        &mut self,
        refused: &HashMap<String, String>,
    ) -> Result<Option<(String, String)>, String> {
        self.merge_masters()?;

        let mut order: Vec<Entry> = self
            .o
            .t
            .slides
            .iter()
            .map(|s| Entry {
                sid: s.sid.clone(),
                part: s.part.clone(),
                mine: None,
            })
            .collect();
        let base_sids: Vec<String> = self.b.slides.iter().map(|s| s.sid.clone()).collect();
        let mine_sids: Vec<String> = self.o.m.slides.iter().map(|s| s.sid.clone()).collect();
        let part = |d: &Deck<'_>, sid: &str| d.slide(sid).map(|s| s.part.clone());

        // Which slides are there on both sides, and which of this side's go in as new ones.
        let mut both: Vec<(String, String, String, String)> = Vec::new();
        let mut removed: Vec<String> = Vec::new();
        let mut readd: Vec<String> = Vec::new();
        for sid in &base_sids {
            let bp = part(&self.b, sid).unwrap_or_default();
            match (part(&self.o.m, sid), part(&self.o.t, sid)) {
                (Some(mp), Some(tp)) => {
                    if let Some(e) = order.iter_mut().find(|e| e.sid == *sid) {
                        e.mine = Some(sid.clone());
                    }
                    self.o.map.insert(mp.clone(), tp.clone());
                    both.push((sid.clone(), bp, mp, tp));
                }
                (None, Some(tp)) => {
                    let bs = Page::load(&mut self.b, &bp)?;
                    let ts = Page::load(&mut self.o.t, &tp)?;
                    if !ts.same(&bs) {
                        self.slide_conflict("slideDeletedHereChangedThere", sid, &bs, None);
                        if !self.mine_wins() {
                            continue;
                        }
                    }
                    removed.push(sid.clone());
                }
                (Some(mp), None) => {
                    let bs = Page::load(&mut self.b, &bp)?;
                    let ms = Page::load(&mut self.o.m, &mp)?;
                    if !ms.same(&bs) {
                        self.slide_conflict("slideDeletedThereChangedHere", sid, &bs, Some(&ms));
                        if self.mine_wins() {
                            readd.push(sid.clone());
                        }
                    }
                }
                (None, None) => {}
            }
        }
        for sid in &removed {
            order.retain(|e| e.sid != *sid);
            self.o.report.slides_deleted += 1;
        }

        // Slides added here (and ones the other side deleted that this side changed, when this
        // side wins). All get their names first: a slide can link to one after it.
        let mut new: Vec<(usize, String, String)> = Vec::new();
        for (mi, sid) in mine_sids.iter().enumerate() {
            let known = base_sids.contains(sid);
            if known && !readd.contains(sid) {
                continue;
            }
            let mp = self.o.m.slides[mi].part.clone();
            if let (false, Some(tp)) = (known, part(&self.o.t, sid)) {
                let ms = Page::load(&mut self.o.m, &mp)?;
                if Page::load(&mut self.o.t, &tp)?.same(&ms) {
                    if let Some(e) = order.iter_mut().find(|e| e.sid == *sid) {
                        e.mine = Some(sid.clone());
                    }
                    self.o.map.insert(mp, tp);
                    continue;
                }
            }
            if let Some(why) = refused.get(sid) {
                self.o.not_added("slide", "slide", sid, why);
                continue;
            }
            let name = self.o.reserve(&mp);
            new.push((mi, mp, name));
        }
        for (mi, mp, name) in new {
            let sid = &mine_sids[mi];
            if let Err(why) = self.o.copy_as(&mp, &name, &[COMMENTS]) {
                return Ok(Some((sid.clone(), why)));
            }
            if self.o.m.related(&mp, COMMENTS)?.is_some() {
                self.o.report.unmerged(json!({
                    "what": "comments", "slide": sid, "change": "added",
                }));
            }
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
                    part: name,
                    mine: Some(sid.clone()),
                },
            );
            self.o.report.slides_inserted += 1;
        }

        for (sid, bp, mp, tp) in &both {
            self.merge_slide(sid, bp, mp, tp)?;
        }

        self.apply_order(&mut order, &base_sids);
        self.drop_layouts(&order)?;
        self.write_presentation(&order)?;
        self.other_parts()?;
        Ok(None)
    }

    fn fresh_sid(&self, want: &str, order: &[Entry]) -> String {
        let taken = |s: &str| order.iter().any(|e| e.sid == s) || self.o.t.slide(s).is_some();
        if !taken(want) {
            return want.to_owned();
        }
        let mut n = order
            .iter()
            .map(|e| e.sid.as_str())
            .chain(self.o.t.slides.iter().map(|s| s.sid.as_str()))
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
            .filter(|s| self.o.m.slide(s).is_some() && self.o.t.slide(s).is_some())
            .collect();
        let (b, m, t) = (
            ranks(&self.b, &common),
            ranks(&self.o.m, &common),
            ranks(&self.o.t, &common),
        );
        if m == b {
            return;
        }
        if t != b && t != m {
            self.o.report.conflict(json!({
                "kind": "slideOrderChangedBothSides",
                "kept": self.prefer.label(),
            }));
            if !self.mine_wins() {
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
                .and_then(|s| self.o.m.index(s))
                .unwrap_or(usize::MAX)
        });
        let mut moved = 0;
        for (slot, e) in slots.into_iter().zip(picked) {
            if order[slot].sid != e.sid {
                moved += 1;
            }
            order[slot] = e;
        }
        self.o.report.slides_moved += moved;
    }

    fn slide_conflict(&mut self, kind: &str, sid: &str, b: &Page, m: Option<&Page>) {
        self.o.report.conflict(json!({
            "kind": kind,
            "slide": sid,
            "base": b.title(),
            "mine": m.and_then(Page::title),
            "kept": self.prefer.label(),
        }));
    }

    // ------------------------------------------------------------ masters and layouts

    /// Line up the masters and layouts of the three copies, merge the ones all have, and copy the
    /// ones this side added.
    fn merge_masters(&mut self) -> Result<(), String> {
        let m_of = match_masters(&self.b.masters, &self.o.m.masters);
        let t_of = match_masters(&self.b.masters, &self.o.t.masters);
        let at = |v: &[(usize, usize)], i: usize| v.iter().find(|p| p.0 == i).map(|p| p.1);
        let mut masters: Vec<(String, String, String)> = Vec::new();
        let mut layouts: Vec<(String, String, String, String)> = Vec::new();
        let mut unsettled: Vec<(String, String, String)> = Vec::new();
        let mut gone: Vec<(String, String)> = Vec::new();
        for i in 0..self.b.masters.len() {
            let bm = &self.b.masters[i];
            let mm = at(&m_of, i).map(|k| &self.o.m.masters[k]);
            let tm = at(&t_of, i).map(|k| &self.o.t.masters[k]);
            let ml = mm.map(|x| match_layouts(&bm.layouts, &x.layouts));
            let tl = tm.map(|x| match_layouts(&bm.layouts, &x.layouts));
            for (side, own, pairs) in [(0, mm, &ml), (1, tm, &tl)] {
                for &(k, j) in pairs.iter().flatten() {
                    if let Some(x) = own {
                        self.layout_of[side]
                            .insert(x.layouts[j].part.clone(), bm.layouts[k].part.clone());
                    }
                }
            }
            let (Some(mm), Some(tm), Some(ml), Some(tl)) = (mm, tm, ml, tl) else {
                if mm.is_none() && tm.is_some() {
                    self.o.report.unmerged(json!({
                        "what": "master", "part": bm.part, "change": "deleted",
                    }));
                } else if let (Some(mm), None) = (mm, tm) {
                    gone.push((bm.part.clone(), mm.part.clone()));
                }
                continue;
            };
            // The order of the layouts in the gallery, among the ones all three copies have.
            let order = |v: &[(usize, usize)]| {
                let mut v: Vec<(usize, usize)> = v
                    .iter()
                    .filter(|p| at(&ml, p.0).is_some() && at(&tl, p.0).is_some())
                    .copied()
                    .collect();
                v.small_sort_by_key(|p| p.1);
                v.into_iter().map(|p| p.0).collect::<Vec<_>>()
            };
            let (mo, to) = (order(&ml), order(&tl));
            if mo != to && !mo.is_sorted() {
                self.o.report.unmerged(json!({
                    "what": "master", "part": tm.part, "change": "layoutOrder",
                }));
            }
            masters.push((bm.part.clone(), mm.part.clone(), tm.part.clone()));
            for (k, l) in bm.layouts.iter().enumerate() {
                match (at(&ml, k), at(&tl, k)) {
                    (Some(j), Some(n)) => layouts.push((
                        tm.layouts[n].name.clone(),
                        l.part.clone(),
                        mm.layouts[j].part.clone(),
                        tm.layouts[n].part.clone(),
                    )),
                    (Some(j), None) => {
                        unsettled.push((l.name.clone(), l.part.clone(), mm.layouts[j].part.clone()))
                    }
                    _ => {}
                }
            }
        }
        for (_, m, t) in &masters {
            self.o.map.insert(m.clone(), t.clone());
        }
        for (_, _, m, t) in &layouts {
            self.o.map.insert(m.clone(), t.clone());
        }
        for (b, m, t) in &masters {
            self.merge_page(&Place::new("master", t), (b, m, t))?;
            self.merge_theme(b, m, t)?;
        }
        for (name, b, m, t) in &layouts {
            self.merge_page(&Place::new("layout", name), (b, m, t))?;
        }
        for (b, m) in &gone {
            if self.b.sig(b)? != self.o.m.sig(m)? {
                self.o.report.unmerged(json!({
                    "what": "master", "part": m, "change": "edited",
                    "reason": "deleted in the stored copy",
                }));
            }
        }
        // A layout the other side deleted: gone, unless this side changed it and wins. A slide
        // that still needs it brings it back.
        for (name, b, m) in &unsettled {
            if self.b.sig(b)? != self.o.m.sig(m)? {
                self.o.report.conflict(json!({
                    "kind": "layoutDeletedThereChangedHere",
                    "layout": name,
                    "kept": self.prefer.label(),
                }));
                if self.mine_wins() {
                    self.add_layout(name, m);
                }
            }
        }
        // Layouts and masters added here. One both sides added alike is one layout.
        let mut new: Vec<(String, String)> = Vec::new();
        for i in 0..self.o.m.masters.len() {
            let owner = self.o.m.masters[i].part.clone();
            let Some(t_owner) = self.o.map.get(&owner).cloned() else {
                if !m_of.iter().any(|p| p.1 == i) {
                    if let Err(why) = self.o.master(i) {
                        self.o.not_added("master", "part", &owner, &why);
                    }
                }
                continue;
            };
            let added: Vec<(String, String)> = self.o.m.masters[i]
                .layouts
                .iter()
                .filter(|l| !self.layout_of[0].contains_key(&l.part))
                .map(|l| (l.name.clone(), l.part.clone()))
                .collect();
            for (name, mp) in added {
                let twin: Vec<String> = self
                    .o
                    .t
                    .masters
                    .iter()
                    .filter(|x| x.part == t_owner)
                    .flat_map(|x| &x.layouts)
                    .filter(|l| l.name == name && !self.layout_of[1].contains_key(&l.part))
                    .map(|l| l.part.clone())
                    .collect();
                let sig = self.o.m.sig(&mp)?;
                let mut found = false;
                for tp in twin {
                    if self.o.t.sig(&tp)? == sig {
                        self.o.map.insert(mp.clone(), tp);
                        found = true;
                        break;
                    }
                }
                if !found {
                    new.push((name, mp));
                }
            }
        }
        for (name, mp) in new {
            self.add_layout(&name, &mp);
        }
        Ok(())
    }

    fn add_layout(&mut self, name: &str, mp: &str) {
        if let Err(why) = self.o.layout(mp) {
            self.o.not_added("layout", "layout", name, &why);
        }
    }

    /// A master's theme: colors and fonts merge one by one.
    fn merge_theme(&mut self, b: &str, m: &str, t: &str) -> Result<(), String> {
        let (Some(bp), Some(mp), Some(tp)) = (
            self.b.related(b, THEME)?,
            self.o.m.related(m, THEME)?,
            self.o.t.related(t, THEME)?,
        ) else {
            return Ok(());
        };
        if self.b.sig(&bp)? == self.o.m.sig(&mp)? {
            return Ok(());
        }
        let (bx, mx, tx) = (self.b.text(&bp)?, self.o.m.text(&mp)?, self.o.t.text(&tp)?);
        let mine = self.mine_wins();
        let ids = HashMap::new();
        let mut carry = PageCarry {
            out: &mut self.o,
            m_part: &mp,
            t_part: &tp,
            near: Vec::new(),
            ids: &ids,
            present: None,
        };
        let (xml, done) = merge_part(&bx, &mx, &tx, &ThemeRules, mine, &mut carry)?;
        self.part_report(&done, "theme", &tp);
        if let Some(xml) = xml {
            self.o.set_text(&tp, xml);
            self.o.report.parts += 1;
        }
        Ok(())
    }

    /// Conflicts and refusals of a part merged setting by setting.
    fn part_report(&mut self, done: &Outcome, what: &str, part: &str) {
        let settings: Vec<String> = done.clashes.iter().map(|c| c.path.join("/")).collect();
        if !settings.is_empty() {
            self.o.report.conflict(json!({
                "kind": format!("{what}ChangedBothSides"),
                "part": part,
                "settings": settings,
                "kept": self.prefer.label(),
            }));
        }
        for r in &done.refused {
            self.o.report.unmerged(json!({
                "what": what,
                "part": part,
                "change": "edited",
                "settings": [r.path.join("/")],
                "reason": r.why,
            }));
        }
    }

    /// Layouts deleted here go when nothing uses them and the other side left them alone.
    fn drop_layouts(&mut self, order: &[Entry]) -> Result<(), String> {
        let mut used: HashSet<String> = HashSet::new();
        for e in order {
            for r in self.o.rels(&e.part)?.values() {
                if r.type_ == SLIDE_LAYOUT {
                    used.insert(resolve_part_path(&e.part, &r.target));
                }
            }
        }
        let kept: HashSet<&String> = self.layout_of[0].values().collect();
        let mut gone: Vec<(String, String, String, String)> = Vec::new();
        for x in &self.o.t.masters {
            // A master this side no longer has was reported as a whole.
            if !self.o.map.values().any(|p| *p == x.part) {
                continue;
            }
            for l in &x.layouts {
                let Some(bp) = self.layout_of[1].get(&l.part) else {
                    continue;
                };
                if !kept.contains(bp) {
                    gone.push((x.part.clone(), l.part.clone(), l.name.clone(), bp.clone()));
                }
            }
        }
        for (owner, part, name, bp) in gone {
            let why = if used.contains(&part) {
                "in use"
            } else if self.o.t.sig(&part)? != self.b.sig(&bp)? {
                "changed there"
            } else {
                self.o.unlist_page(&owner, "sldLayoutIdLst", &part)?;
                self.o.report.layouts_deleted += 1;
                continue;
            };
            self.o.report.unmerged(json!({
                "what": "layout", "layout": name, "change": "deleted", "reason": why,
            }));
        }
        Ok(())
    }

    // ------------------------------------------------------------ slides both copies have

    fn merge_slide(&mut self, sid: &str, bp: &str, mp: &str, tp: &str) -> Result<(), String> {
        self.merge_page(&Place::new("slide", sid), (bp, mp, tp))?;
        self.merge_layout_choice(sid, bp, mp, tp)?;
        self.merge_notes(sid, bp, mp, tp)?;
        self.merge_comments(sid, bp, mp, tp)
    }

    /// Home > Layout: a slide this side put on another layout.
    fn merge_layout_choice(
        &mut self,
        sid: &str,
        bp: &str,
        mp: &str,
        tp: &str,
    ) -> Result<(), String> {
        let (Some(bl), Some(ml), Some(tl)) = (
            self.b.related(bp, SLIDE_LAYOUT)?,
            self.o.m.related(mp, SLIDE_LAYOUT)?,
            self.o.t.related(tp, SLIDE_LAYOUT)?,
        ) else {
            return Ok(());
        };
        if self.layout_of[0].get(&ml) == Some(&bl) || self.o.map.get(&ml) == Some(&tl) {
            return Ok(());
        }
        if self.layout_of[1].get(&tl) != Some(&bl) {
            self.o.report.conflict(json!({
                "kind": "slideLayoutChangedBothSides",
                "slide": sid,
                "kept": self.prefer.label(),
            }));
            if !self.mine_wins() {
                return Ok(());
            }
        }
        let to = match self.o.layout(&ml) {
            Ok(p) => p,
            Err(why) => {
                self.o.report.unmerged(json!({
                    "what": "slide", "slide": sid, "change": "layout", "reason": why,
                }));
                return Ok(());
            }
        };
        let id = self.o.link(tp, SLIDE_LAYOUT, &to, RelMode::Internal)?;
        let mut rels = self.o.rels(tp)?;
        rels.retain(|k, r| r.type_ != SLIDE_LAYOUT || *k == id);
        self.o.set_rels(tp, rels);
        self.o.report.settings += 1;
        Ok(())
    }

    fn merge_notes(&mut self, sid: &str, bp: &str, mp: &str, tp: &str) -> Result<(), String> {
        let bn = self.b.related(bp, NOTES_SLIDE)?;
        let mn = self.o.m.related(mp, NOTES_SLIDE)?;
        let tn = self.o.t.related(tp, NOTES_SLIDE)?;
        let Some(mn) = mn else {
            if bn.is_some() && tn.is_some() {
                self.o.report.unmerged(json!({
                    "what": "notes", "slide": sid, "change": "deleted",
                }));
            }
            return Ok(());
        };
        if let Some(tn) = &tn {
            self.o.map.insert(mn.clone(), tn.clone());
        }
        match (bn, tn) {
            (Some(bn), Some(tn)) => {
                let before = self.o.report.pages();
                self.merge_page(&Place::new("notes", sid), (&bn, &mn, &tn))?;
                self.o.report.notes += usize::from(self.o.report.pages() != before);
                return Ok(());
            }
            (Some(bn), None) if self.b.sig(&bn)? == self.o.m.sig(&mn)? => return Ok(()),
            (_, tn) => {
                let ms = Page::load(&mut self.o.m, &mn)?;
                let ts = match &tn {
                    Some(tn) => Some(Page::load(&mut self.o.t, tn)?),
                    None => None,
                };
                if ts.as_ref().is_some_and(|t| t.same(&ms)) {
                    return Ok(());
                }
                // Both wrote the slide's first notes: the text is what matters.
                if let (Some(ts), Some(tn)) = (&ts, &tn) {
                    self.o.report.conflict(json!({
                        "kind": "notesChangedBothSides",
                        "slide": sid,
                        "mine": ms.title(),
                        "theirs": ts.title(),
                        "kept": self.prefer.label(),
                    }));
                    if self.mine_wins() {
                        self.o.set_text(tn, self_contained(&ms)?);
                        self.o.report.notes += 1;
                    }
                    return Ok(());
                }
            }
        }
        if let Err(why) = self.o.link_notes(&mn, tp) {
            self.o.report.unmerged(json!({
                "what": "notes", "slide": sid, "change": "added", "reason": why,
            }));
        }
        Ok(())
    }

    /// PowerPoint's comment threads (the current kind), comment by comment. A slide's first
    /// comments arrive with the slide setting that points at them.
    fn merge_comments(&mut self, sid: &str, bp: &str, mp: &str, tp: &str) -> Result<(), String> {
        let (Some(mc), Some(tc)) = (
            self.o.m.related(mp, MODERN_COMMENTS_REL)?,
            self.o.t.related(tp, MODERN_COMMENTS_REL)?,
        ) else {
            return Ok(());
        };
        let mx = self.o.m.text(&mc)?;
        let bx = match self.b.related(bp, MODERN_COMMENTS_REL)? {
            Some(p) => self.b.text(&p)?,
            None => empty_like(&mx)?,
        };
        if bx == mx {
            return Ok(());
        }
        let tx = self.o.t.text(&tc)?;
        let mine = self.mine_wins();
        let (xml, done) = merge_part(&bx, &mx, &tx, &ListRules("id"), mine, &mut NoRels)?;
        if !done.clashes.is_empty() {
            self.o.report.conflict(json!({
                "kind": "commentsChangedBothSides",
                "slide": sid,
                "settings": done.clashes.iter().map(|c| c.path.join("/")).collect::<Vec<_>>(),
                "kept": self.prefer.label(),
            }));
        }
        if let Some(xml) = xml {
            self.o.set_text(&tc, xml);
            self.o.report.comments += 1;
        }
        Ok(())
    }

    // ------------------------------------------------------------ one page

    /// Merge a page all three copies have: its shapes, then everything else on it.
    fn merge_page(
        &mut self,
        place: &Place,
        (bp, mp, tp): (&str, &str, &str),
    ) -> Result<(), String> {
        let same = |a: &Deck<'_>, x: &str, b: &Deck<'_>, y: &str| {
            a.pkg.fingerprint(x) == b.pkg.fingerprint(y)
        };
        let (br, mr) = (relationships_part_for(bp), relationships_part_for(mp));
        // Byte for byte what it was, pictures and charts included (they keep their names then).
        if same(&self.b, bp, &self.o.m, mp) && same(&self.b, &br, &self.o.m, &mr) {
            let mut all = true;
            for r in self.o.m.rels(mp)?.into_values() {
                let p = self.o.m.pkg.target(mp, &r);
                all &= p.is_none_or(|p| {
                    self.b.pkg.has(&p)
                        && same(&self.b, &p, &self.o.m, &p)
                        && same(
                            &self.b,
                            &relationships_part_for(&p),
                            &self.o.m,
                            &relationships_part_for(&p),
                        )
                        || [SLIDE_LAYOUT, NOTES_SLIDE, NOTES_MASTER, MODERN_COMMENTS_REL]
                            .contains(&r.type_.as_str())
                });
            }
            if all {
                return Ok(());
            }
        }
        let b = Page::load(&mut self.b, bp)?;
        let m = Page::load(&mut self.o.m, mp)?;
        if m.same(&b) {
            return Ok(());
        }
        let t = Page::load(&mut self.o.t, tp)?;
        let (bv, mv, tv) = (b.tree.view()?, m.tree.view()?, t.tree.view()?);
        let mut rules = PageRules::new(&b.names, &m.names, &t.names);
        // All comments deleted here while the other side added to them: they stay.
        if place.what == "slide"
            && self.o.m.related(mp, MODERN_COMMENTS_REL)?.is_none()
            && self.o.t.related(tp, MODERN_COMMENTS_REL)?.is_some()
        {
            let text = |d: &mut Deck<'_>, p: &str| -> Result<Option<String>, String> {
                let c = d.related(p, MODERN_COMMENTS_REL)?;
                c.map(|c| d.sig(&c)).transpose()
            };
            let was = text(&mut self.b, bp)?;
            if was != text(&mut self.o.t, tp)? {
                rules.hold.push(COMMENT_REL_EXT);
                if was.is_some() {
                    self.o.report.conflict(json!({
                        "kind": "commentsChangedBothSides",
                        "slide": place.id,
                        "kept": "theirs",
                    }));
                }
            }
        }
        let merge = Merge {
            b: &bv,
            m: &mv,
            t: &tv,
            rules: &rules,
            prefer_mine: self.mine_wins(),
        };
        let mut done = Outcome::default();
        let ids = self.merge_shapes(place, (&b, &m, &t), &merge, &mut done)?;
        let present: HashSet<String> = ids.1;
        let mut carry = PageCarry {
            out: &mut self.o,
            m_part: mp,
            t_part: tp,
            near: rel_refs(&tv, 0),
            ids: &ids.0,
            present: Some(&present),
        };
        merge.element((Some(0), 0, 0), &mut Vec::new(), &mut carry, &mut done);
        let settings: Vec<String> = done.clashes.iter().map(|c| c.path.join("/")).collect();
        if !settings.is_empty() {
            self.o.report.conflict(place.on(json!({
                "kind": format!("{}ChangedBothSides", place.what),
                "settings": settings,
                "kept": self.prefer.label(),
            })));
        }
        for r in std::mem::take(&mut done.refused) {
            self.o.report.unmerged(place.on(json!({
                "what": place.what,
                "change": "settings",
                "settings": [r.path.join("/")],
                "reason": r.why,
            })));
        }
        self.o.report.settings += done.taken.len();
        if done.changed() {
            self.o.set_text(tp, done.apply(&tv));
            match place.what {
                "slide" => self.o.report.slides_changed += 1,
                "layout" => self.o.report.layouts_changed += 1,
                "master" => self.o.report.masters_changed += 1,
                _ => {}
            }
        }
        Ok(())
    }

    /// Merge the shapes of a page into `done`. Returns this side's shape ids that changed on the
    /// way, and every shape id on the merged page.
    #[allow(clippy::type_complexity)]
    fn merge_shapes(
        &mut self,
        place: &Place,
        (b, m, t): (&Page, &Page, &Page),
        merge: &Merge<'_, '_>,
        done: &mut Outcome,
    ) -> Result<(HashMap<String, String>, HashSet<String>), String> {
        let tv = merge.t;
        let mut ids: HashMap<String, String> = HashMap::new();
        let (Some(_), Some(_), Some(tree)) = (b.sp_tree, m.sp_tree, t.sp_tree) else {
            if b.shapes.len() + m.shapes.len() > 0 {
                self.o
                    .report
                    .unmerged(place.on(json!({ "what": place.what, "change": "edited" })));
            }
            return Ok((ids, shape_ids(tv, 0).into_iter().collect()));
        };
        let mine = self.mine_wins();
        let mut out: Vec<(String, Src)> = t
            .shapes
            .iter()
            .map(|s| (s.key.clone(), Src::Theirs(s.item)))
            .collect();
        let mut readd: HashSet<String> = HashSet::new();
        let mut touched = false;

        // Ids for shapes added here, before any markup is copied: a connector or an animation can
        // name a shape further on. One the other side took on this page gets a fresh id.
        let mut taken: HashSet<String> = shape_ids(tv, 0).into_iter().collect();
        for ms in &m.shapes {
            if t.shape(&ms.key).is_some_and(|ts| ts.canon == ms.canon) {
                continue;
            }
            let was: HashSet<String> = b
                .shape(&ms.key)
                .map(|s| shape_ids(merge.b, s.item).into_iter().collect())
                .unwrap_or_default();
            for id in shape_ids(merge.m, ms.item) {
                if was.contains(&id) || ids.contains_key(&id) {
                    continue;
                }
                if taken.contains(&id) {
                    let max = taken.iter().filter_map(|n| n.parse::<u32>().ok()).max();
                    let new = max.map_or(2, |n| n + 1).to_string();
                    taken.insert(new.clone());
                    ids.insert(id, new);
                } else {
                    taken.insert(id);
                }
            }
        }

        for bs in &b.shapes {
            let (ms, ts) = (m.shape(&bs.key), t.shape(&bs.key));
            match (ms, ts) {
                (Some(ms), Some(ts)) if ms.canon != bs.canon => {
                    if ts.canon == ms.canon {
                        continue;
                    }
                    let mut carry = PageCarry {
                        out: &mut self.o,
                        m_part: &m.part,
                        t_part: &t.part,
                        near: rel_refs(tv, ts.item),
                        ids: &ids,
                        present: None,
                    };
                    let el = merge.m.items[ms.item].el;
                    let parts = ts.canon != bs.canon
                        && merge.rules.split(el)
                        && el.local == merge.t.items[ts.item].el.local
                        && el.local == merge.b.items[bs.item].el.local;
                    let new = if parts {
                        // Both changed it: setting by setting.
                        let mut one = Outcome::default();
                        let at = (Some(bs.item), ms.item, ts.item);
                        merge.element(at, &mut Vec::new(), &mut carry, &mut one);
                        let clashes = std::mem::take(&mut one.clashes);
                        if !clashes.is_empty() {
                            let settings: Vec<String> =
                                clashes.iter().map(|c| c.path.join("/")).collect();
                            self.shape_conflict(
                                "shapeChangedBothSides",
                                place,
                                bs,
                                (Some(ms), Some(ts)),
                                settings,
                            );
                        }
                        for r in std::mem::take(&mut one.refused) {
                            self.not_carried(place, ms, "edited", &r.why);
                        }
                        if !one.changed() {
                            continue;
                        }
                        let it = &tv.items[ts.item];
                        Ok(one.splice(tv.xml, (it.start, it.end), done))
                    } else {
                        if ts.canon != bs.canon {
                            self.shape_conflict(
                                "shapeChangedBothSides",
                                place,
                                bs,
                                (Some(ms), Some(ts)),
                                Vec::new(),
                            );
                            if !mine {
                                continue;
                            }
                            carry = PageCarry {
                                out: &mut self.o,
                                m_part: &m.part,
                                t_part: &t.part,
                                near: rel_refs(tv, ts.item),
                                ids: &ids,
                                present: None,
                            };
                        }
                        merge.copy(ms.item, tree, &mut carry, done)
                    };
                    match new {
                        Ok(frag) => {
                            if let Some(slot) = out.iter_mut().find(|(k, _)| *k == bs.key) {
                                slot.1 = Src::New(frag);
                            }
                            self.o.report.shapes_changed += 1;
                            touched = true;
                        }
                        Err(why) => self.not_carried(place, ms, "edited", &why),
                    }
                }
                (None, Some(ts)) => {
                    if ts.canon != bs.canon {
                        self.shape_conflict(
                            "shapeDeletedHereChangedThere",
                            place,
                            bs,
                            (None, Some(ts)),
                            Vec::new(),
                        );
                        if !mine {
                            continue;
                        }
                    }
                    out.retain(|(k, _)| *k != bs.key);
                    self.o.report.shapes_deleted += 1;
                    touched = true;
                }
                (Some(ms), None) if ms.canon != bs.canon => {
                    self.shape_conflict(
                        "shapeDeletedThereChangedHere",
                        place,
                        bs,
                        (Some(ms), None),
                        Vec::new(),
                    );
                    if mine {
                        readd.insert(bs.key.clone());
                    }
                }
                _ => {}
            }
        }

        // Shapes added here, and shapes this side moved in the stacking order, each go after the
        // nearest shape before them here that the merged page has.
        let moved = self.restacked(place, b, m, t);
        let mut placed: HashMap<String, String> = HashMap::new();
        for (i, ms) in m.shapes.iter().enumerate() {
            let is_base = b.shape(&ms.key).is_some();
            let same_there = t.shape(&ms.key).is_some_and(|ts| ts.canon == ms.canon);
            let lift = moved.contains(&ms.key);
            if !lift && (same_there || (is_base && !readd.contains(&ms.key))) {
                placed.insert(ms.key.clone(), ms.key.clone());
                continue;
            }
            let mut key = ms.key.clone();
            let src = if lift {
                let Some(at) = out.iter().position(|(k, _)| *k == key) else {
                    continue;
                };
                self.o.report.shapes_moved += 1;
                out.remove(at).1
            } else {
                if let Some(new) = ms.id.and_then(|id| ids.get(&id.to_string())) {
                    key = format!("id:{new}");
                } else if out.iter().any(|(k, _)| *k == key) {
                    continue;
                }
                let mut carry = PageCarry {
                    out: &mut self.o,
                    m_part: &m.part,
                    t_part: &t.part,
                    near: Vec::new(),
                    ids: &ids,
                    present: None,
                };
                match merge.copy(ms.item, tree, &mut carry, done) {
                    Ok(frag) => {
                        self.o.report.shapes_inserted += 1;
                        Src::New(frag)
                    }
                    Err(why) => {
                        self.not_carried(place, ms, "added", &why);
                        continue;
                    }
                }
            };
            let at = m.shapes[..i]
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
            out.insert(at, (key.clone(), src));
            placed.insert(ms.key.clone(), key);
            touched = true;
        }

        if !touched {
            return Ok((ids, shape_ids(tv, 0).into_iter().collect()));
        }
        let mut inner = String::new();
        for (_, src) in &out {
            match src {
                Src::Theirs(i) => inner.push_str(tv.text(*i)),
                Src::New(s) => inner.push_str(s),
            }
        }
        let mut present = HashSet::new();
        let wrapped = format!("<x>{inner}</x>");
        for tag in scan(&wrapped)? {
            if tag.qname.rsplit(':').next() == Some("cNvPr") {
                let attrs = attr_spans(&wrapped[tag.start..tag.open_end]);
                present.extend(attrs.into_iter().find(|a| a.0 == "id").map(|a| a.1));
            }
        }
        let it = &tv.items[tree];
        if it.open_end == it.end {
            // An empty tree has no group properties either, which no page is without.
            return Err(format!("{}: the shape tree is empty", t.part));
        }
        let close = it.start + tv.xml[it.start..it.end].rfind("</").ok_or("shape tree")?;
        done.edit(it.open_end, close, inner);
        Ok((ids, present))
    }

    /// Shapes this side moved in the stacking order, less the ones the other side moved too when
    /// it wins.
    fn restacked(&mut self, place: &Place, b: &Page, m: &Page, t: &Page) -> HashSet<String> {
        let common: Vec<&Shape> = b
            .shapes
            .iter()
            .filter(|s| s.id.is_some() && m.shape(&s.key).is_some() && t.shape(&s.key).is_some())
            .collect();
        let order = |p: &Page| -> Vec<usize> {
            p.shapes
                .iter()
                .filter_map(|s| common.iter().position(|c| c.key == s.key))
                .collect()
        };
        let lifted = |o: &[usize]| -> HashSet<usize> {
            let pairs: Vec<(usize, usize)> = o.iter().enumerate().map(|(at, &i)| (i, at)).collect();
            let kept: HashSet<usize> = longest_run(&pairs)
                .into_iter()
                .map(|k| pairs[k].0)
                .collect();
            o.iter().copied().filter(|i| !kept.contains(i)).collect()
        };
        let (mo, to) = (order(m), order(t));
        if mo == to {
            return HashSet::new();
        }
        let (ml, tl) = (lifted(&mo), lifted(&to));
        let clash: Vec<usize> = ml.intersection(&tl).copied().collect();
        if !clash.is_empty() {
            self.o.report.conflict(place.on(json!({
                "kind": "shapeOrderChangedBothSides",
                "kept": self.prefer.label(),
            })));
        }
        let mine = self.mine_wins();
        ml.into_iter()
            .filter(|i| mine || !tl.contains(i))
            .map(|i| common[i].key.clone())
            .collect()
    }

    fn shape_conflict(
        &mut self,
        kind: &str,
        place: &Place,
        b: &Shape,
        (m, t): (Option<&Shape>, Option<&Shape>),
        settings: Vec<String>,
    ) {
        let mut v = place.on(json!({
            "kind": kind,
            "shapeId": b.id,
            "base": b.text,
            "mine": m.map(|s| s.text.clone()),
            "theirs": t.map(|s| s.text.clone()),
            "kept": self.prefer.label(),
        }));
        if !settings.is_empty() {
            v["settings"] = json!(settings);
        }
        self.o.report.conflict(v);
    }

    fn not_carried(&mut self, place: &Place, s: &Shape, change: &str, why: &str) {
        self.o.report.unmerged(place.on(json!({
            "what": "shape",
            "shapeId": s.id,
            "change": change,
            "text": s.text,
            "reason": why,
        })));
    }

    // ------------------------------------------------------------ the presentation part

    /// The slide list, the presentation's own settings and its sections.
    fn write_presentation(&mut self, order: &[Entry]) -> Result<(), String> {
        let (bp, mp, tp) = (
            self.b.pres.clone(),
            self.o.m.pres.clone(),
            self.o.t.pres.clone(),
        );
        // Every slide's relationship first: a custom show can name one.
        let mut entries: Vec<(String, String)> = Vec::new();
        for e in order {
            let id = match self.o.t.slide(&e.sid).filter(|s| s.part == e.part) {
                Some(s) => s.rid.clone(),
                None => self.o.link(&tp, SLIDE, &e.part, RelMode::Internal)?,
            };
            entries.push((e.sid.clone(), id));
        }
        let (bx, mx) = (self.b.text(&bp)?, self.o.m.text(&mp)?);
        if bx != mx {
            let (bn, mn, tn) = (
                self.b.names(&bp)?,
                self.o.m.names(&mp)?,
                self.o.t.names(&tp)?,
            );
            let rules = PageRules::new(&bn, &mn, &tn);
            let tx = self.o.text(&tp)?;
            let mine = self.mine_wins();
            let ids = HashMap::new();
            let mut carry = PageCarry {
                out: &mut self.o,
                m_part: &mp,
                t_part: &tp,
                near: Vec::new(),
                ids: &ids,
                present: None,
            };
            let (xml, done) = merge_part(&bx, &mx, &tx, &rules, mine, &mut carry)?;
            self.part_report(&done, "presentation", &tp);
            self.o.report.settings += done.taken.len();
            if let Some(xml) = xml {
                self.o.set_text(&tp, xml);
            }
        }

        let now: Vec<(String, String)> = self
            .o
            .t
            .slides
            .iter()
            .map(|s| (s.sid.clone(), s.rid.clone()))
            .collect();
        let mut xml = self.o.text(&tp)?;
        let before = xml.clone();
        if now != entries {
            let (p, r) = page_prefixes(&xml)?;
            let tree = Tree::parse(&xml)?;
            let v = tree.view()?;
            let list = v
                .child(0, "sldIdLst")
                .ok_or("the stored copy has no slide list")?;
            let mut inner = String::new();
            for (sid, rid) in &entries {
                let kept = v.items[list].kids.iter().find(|&&k| {
                    let has = |v: &String| v == sid || v == rid;
                    v.items[k].el.attrs.iter().filter(|a| has(&a.value)).count() == 2
                });
                match kept {
                    Some(&k) => inner.push_str(v.text(k)),
                    None => {
                        inner.push_str(&format!("<{p}sldId id=\"{sid}\" {r}:id=\"{rid}\"/>"));
                    }
                }
            }
            let mut out = Outcome::default();
            let it = &v.items[list];
            out.edit(
                it.start,
                it.end,
                format!("<{p}sldIdLst>{inner}</{p}sldIdLst>"),
            );
            xml = out.apply(&v);
        }
        let ids: Vec<u32> = entries.iter().filter_map(|e| e.0.parse().ok()).collect();
        xml = sync_sections(&xml, &ids);
        if xml != before {
            self.o.set_text(&tp, xml);
        }
        Ok(())
    }

    // ------------------------------------------------------------ everything else

    /// Parts the slides do not lead to, changed here (author lists, table styles, show settings,
    /// comments of the older kind): lists merge entry by entry, others are taken when the stored
    /// copy did not change them.
    fn other_parts(&mut self) -> Result<(), String> {
        let mut skip = self.b.pages()?;
        skip.extend(self.o.m.pages()?);
        skip.insert(self.b.pres.clone());
        skip.insert(self.o.m.pres.clone());
        let mut names: Vec<String> = self.b.pkg.part_names().map(str::to_owned).collect();
        for n in self.o.m.pkg.part_names() {
            if !self.b.pkg.has(n) {
                names.push(n.to_owned());
            }
        }
        names.small_sort();
        let owned: HashSet<String> = skip.iter().map(|s| relationships_part_for(s)).collect();
        for name in names {
            if skip.contains(&name)
                || owned.contains(&name)
                || name == "[Content_Types].xml"
                || name == "_rels/.rels"
                || name.starts_with("docProps/")
                || name.contains("/media/")
                || self.b.pkg.fingerprint(&name) == self.o.m.pkg.fingerprint(&name)
            {
                continue;
            }
            let read = |d: &mut Deck<'_>| d.pkg.read(&name).map_err(|e| e.to_string());
            let (bb, mb) = (read(&mut self.b)?, read(&mut self.o.m)?);
            if same_bytes(&bb, &mb) {
                continue;
            }
            let tb = read(&mut self.o.t)?;
            let kind = part_kind(&name);
            let is_rels = name.ends_with(".rels");
            let list = match kind.as_str() {
                "authors" => Some("id"),
                "tableStyles" => Some("styleId"),
                _ => None,
            };
            if let (Some(key), Some(mb), Some(tb)) = (list, &mb, &tb) {
                let mx = String::from_utf8_lossy(mb).into_owned();
                let tx = String::from_utf8_lossy(tb).into_owned();
                let bx = match &bb {
                    Some(b) => String::from_utf8_lossy(b).into_owned(),
                    None => empty_like(&mx)?,
                };
                let mine = self.mine_wins();
                let rules = ListRules(key);
                let (xml, done) = merge_part(&bx, &mx, &tx, &rules, mine, &mut NoRels)?;
                self.part_report(&done, &kind, &name);
                if let Some(xml) = xml {
                    self.o.set_text(&name, xml);
                    self.o.report.parts += 1;
                }
                continue;
            }
            if let (Some("id"), None, Some(_), None) = (list, &bb, &mb, &tb) {
                self.o.copy_as(&name, &name, &[])?;
                let pres = self.o.t.pres.clone();
                self.o.link(&pres, AUTHORS_REL, &name, RelMode::Internal)?;
                continue;
            }
            let change = match (&bb, &mb, &tb) {
                (Some(_), Some(_), Some(_)) if same_bytes(&mb, &tb) => continue,
                (Some(_), Some(m), Some(_)) if !is_rels && same_bytes(&bb, &tb) => {
                    let rp = relationships_part_for(&name);
                    if self.b.pkg.fingerprint(&rp) == self.o.m.pkg.fingerprint(&rp) {
                        match String::from_utf8(m.clone()) {
                            Ok(xml) => {
                                self.o.set_text(&name, xml);
                                self.o.report.parts += 1;
                                continue;
                            }
                            Err(_) => "changed",
                        }
                    } else {
                        "relationships"
                    }
                }
                (Some(_), Some(_), Some(_)) => "changedBothSides",
                (None, Some(_), _) => "added",
                (Some(_), None, _) => "deleted",
                _ => "changed",
            };
            self.o
                .report
                .unmerged(json!({ "what": kind, "part": name, "change": change }));
        }
        Ok(())
    }
}

/// A notes page's markup, when it stands without its relationships.
fn self_contained(p: &Page) -> Result<String, String> {
    if rel_refs(&p.tree.view()?, 0).is_empty() {
        Ok(p.tree.xml.clone())
    } else {
        Err(format!("{}: the notes hold a link or picture", p.part))
    }
}

/// A part like `xml` with nothing in it, to merge a part base never had.
fn empty_like(xml: &str) -> Result<String, String> {
    let root = parse_xml_str(xml).map_err(|e| e.to_string())?.root;
    let ns = root.ns.as_deref().unwrap_or_default();
    Ok(format!("<x:{0} xmlns:x=\"{ns}\"/>", root.local))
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
        (Ok(x), Ok(y)) => {
            let c = |e| canon(e, Side::Base, &ListRules("id"));
            c(&x.root) == c(&y.root)
        }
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

// ---------------------------------------------------------------- report

pub(crate) struct Report {
    prefer: Prefer,
    conflicts: Vec<Value>,
    conflict_count: usize,
    unmerged: Vec<Value>,
    pub slides_changed: usize,
    pub slides_inserted: usize,
    pub slides_deleted: usize,
    pub slides_moved: usize,
    pub shapes_changed: usize,
    pub shapes_inserted: usize,
    pub shapes_deleted: usize,
    pub shapes_moved: usize,
    pub layouts_changed: usize,
    pub layouts_added: usize,
    pub layouts_deleted: usize,
    pub masters_changed: usize,
    pub masters_added: usize,
    pub settings: usize,
    pub notes: usize,
    pub comments: usize,
    pub relationships: usize,
    pub media: usize,
    pub parts: usize,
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
            shapes_moved: 0,
            layouts_changed: 0,
            layouts_added: 0,
            layouts_deleted: 0,
            masters_changed: 0,
            masters_added: 0,
            settings: 0,
            notes: 0,
            comments: 0,
            relationships: 0,
            media: 0,
            parts: 0,
        }
    }

    /// Everything counted for a page's content, to tell whether a merge changed it.
    fn pages(&self) -> usize {
        self.shapes_changed
            + self.shapes_inserted
            + self.shapes_deleted
            + self.shapes_moved
            + self.settings
    }

    pub fn conflict(&mut self, c: Value) {
        self.conflict_count += 1;
        if self.conflicts.len() < MAX_LISTED {
            self.conflicts.push(c);
        }
    }

    pub fn unmerged(&mut self, entry: Value) {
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
                "shapesMoved": self.shapes_moved,
                "layoutsChanged": self.layouts_changed,
                "layoutsInserted": self.layouts_added,
                "layoutsDeleted": self.layouts_deleted,
                "mastersChanged": self.masters_changed,
                "mastersInserted": self.masters_added,
                "settings": self.settings,
                "notes": self.notes,
                "comments": self.comments,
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
