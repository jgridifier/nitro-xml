// SPDX-License-Identifier: MIT
//! Three-way merge of one XML part, setting by setting (#698).
//!
//! Word's numbering, styles and settings and PowerPoint's layouts, masters and themes are lists of
//! named settings. This merges such a part the way the documents' bodies are merged: `mine` and
//! `theirs` are both edited from `base`, and the result is the text of `theirs` with this side's
//! changes put in, so everything the merge does not touch keeps its bytes.
//!
//! [`Rules`] say what the children of an element are (which one in this copy is which one in the
//! other), which elements are merged child by child rather than taken whole, and the order the
//! schema wants. A setting both sides changed differently is a [`Clash`]; the preferred side wins.
//! Markup copied from this side takes its namespace declarations along, and [`Carry`] rewrites the
//! ids in it (relationships, lists, shapes) or refuses it.

use std::borrow::Cow;
use std::collections::HashSet;

use indexmap::IndexMap;

use crate::small_sort::SmallSort;
use crate::xml::{ns, parse_xml_str, Attr, Element, Node};

const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

/// Which copy an element comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Base,
    Mine,
    Theirs,
}

/// What the elements of a part mean to the merge.
pub trait Rules {
    /// Names a child among its siblings, the same in every copy. Children that share a key are
    /// merged as one setting.
    fn key(&self, _side: Side, _parent: &Element, el: &Element) -> String {
        el.local.clone()
    }
    /// Left out of the comparison and never carried.
    fn skip(&self, _el: &Element) -> bool {
        false
    }
    /// Whether the child `key` of `parent`, found in these copies, is merged at all.
    fn takes(
        &self,
        _parent: &Element,
        _key: &str,
        (_base, _mine, _theirs): (bool, bool, bool),
    ) -> bool {
        true
    }
    /// Merged attribute by attribute and child by child when both sides changed it.
    fn split(&self, _el: &Element) -> bool {
        false
    }
    /// Place of a child in the schema's order, when it has one.
    fn rank(&self, _parent: &Element, _el: &Element) -> Option<usize> {
        None
    }
    /// An attribute's value as compared between copies; `None` leaves it out.
    fn attr<'a>(&self, _side: Side, _el: &Element, a: &'a Attr) -> Option<Cow<'a, str>> {
        Some(Cow::Borrowed(&a.value))
    }
}

/// Fixes up the ids in markup copied from this side.
pub trait Carry {
    /// The value attribute `a` of `el` has in the merged copy: `None` keeps it. An error refuses
    /// the setting, which then stays as the stored copy has it.
    fn value(&mut self, el: &Element, a: &Attr) -> Result<Option<String>, String>;
}

/// Copies markup as it is.
pub struct AsIs;
impl Carry for AsIs {
    fn value(&mut self, _el: &Element, _a: &Attr) -> Result<Option<String>, String> {
        Ok(None)
    }
}

/// Copies markup that refers to no other part.
pub struct NoRels;
impl Carry for NoRels {
    fn value(&mut self, _el: &Element, a: &Attr) -> Result<Option<String>, String> {
        if a.ns.as_deref() == Some(ns::R) {
            return Err("relationship".into());
        }
        Ok(None)
    }
}

/// Themes (`a:theme`), the same part in every format: colors and fonts merge one by one, the
/// effects as a whole.
pub struct ThemeRules;
impl Rules for ThemeRules {
    fn split(&self, el: &Element) -> bool {
        matches!(
            el.local.as_str(),
            "theme" | "themeElements" | "clrScheme" | "fontScheme"
        )
    }
    fn skip(&self, el: &Element) -> bool {
        el.local == "extLst"
    }
    fn rank(&self, parent: &Element, el: &Element) -> Option<usize> {
        let order: &[&str] = match parent.local.as_str() {
            "theme" => &["themeElements", "objectDefaults", "extraClrSchemeLst"],
            _ => return None,
        };
        order.iter().position(|x| *x == el.local)
    }
}

/// A part's text with its parsed tree.
pub struct Tree {
    pub xml: String,
    pub root: Element,
}

impl Tree {
    pub fn parse(xml: &str) -> Result<Self, String> {
        Ok(Self {
            xml: xml.to_owned(),
            root: parse_xml_str(xml).map_err(|e| e.to_string())?.root,
        })
    }

    pub fn view(&self) -> Result<View<'_>, String> {
        View::new(&self.xml, &self.root)
    }
}

/// An element with its place in the markup.
pub struct Item<'t> {
    pub el: &'t Element,
    pub start: usize,
    /// Just after the opening tag's `>`.
    pub open_end: usize,
    pub end: usize,
    pub parent: Option<usize>,
    pub kids: Vec<usize>,
}

/// Every element of a part in document order, tied to its byte span.
pub struct View<'t> {
    pub xml: &'t str,
    pub items: Vec<Item<'t>>,
}

impl<'t> View<'t> {
    pub fn new(xml: &'t str, root: &'t Element) -> Result<Self, String> {
        let mut els: Vec<&'t Element> = Vec::new();
        let mut stack = vec![root];
        while let Some(e) = stack.pop() {
            els.push(e);
            stack.extend(e.children.iter().rev().filter_map(|n| match n {
                Node::Element(c) => Some(c),
                Node::Text(_) => None,
            }));
        }
        let tags = scan(xml)?;
        if tags.len() != els.len() {
            return Err("markup and tree differ".into());
        }
        let mut items: Vec<Item<'t>> = Vec::with_capacity(tags.len());
        for (i, (tag, el)) in tags.into_iter().zip(els).enumerate() {
            if let Some(p) = tag.parent {
                items[p].kids.push(i);
            }
            items.push(Item {
                el,
                start: tag.start,
                open_end: tag.open_end,
                end: tag.end,
                parent: tag.parent,
                kids: Vec::new(),
            });
        }
        Ok(Self { xml, items })
    }

    pub fn open_tag(&self, i: usize) -> &'t str {
        &self.xml[self.items[i].start..self.items[i].open_end]
    }

    pub fn text(&self, i: usize) -> &'t str {
        &self.xml[self.items[i].start..self.items[i].end]
    }

    /// First child called `local`, whatever its namespace.
    pub fn child(&self, i: usize, local: &str) -> Option<usize> {
        self.items[i]
            .kids
            .iter()
            .copied()
            .find(|&k| self.items[k].el.local == local)
    }

    fn qname(&self, i: usize) -> &'t str {
        let tag = self.open_tag(i);
        let end = tag[1..]
            .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .map_or(tag.len(), |k| k + 1);
        &tag[1..end]
    }

    fn self_closing(&self, i: usize) -> bool {
        self.items[i].open_end == self.items[i].end
    }

    /// Namespace `prefix` stands for at element `i`.
    fn uri(&self, mut i: usize, prefix: &str) -> Option<String> {
        loop {
            for (n, v, _) in attr_spans(self.open_tag(i)) {
                let bound = if prefix.is_empty() {
                    n == "xmlns"
                } else {
                    n.strip_prefix("xmlns:") == Some(prefix)
                };
                if bound {
                    return Some(v);
                }
            }
            i = self.items[i].parent?;
        }
    }

    /// Raw name and value span of each of `Element::attrs` of `i`, which need not be in the order
    /// of the markup. Empty when the two do not line up.
    fn raw_attrs(&self, i: usize) -> Vec<(String, (usize, usize))> {
        let at = self.items[i].start;
        let raw: Vec<(String, (usize, usize))> = attr_spans(self.open_tag(i))
            .into_iter()
            .filter(|(n, _, _)| n != "xmlns" && !n.starts_with("xmlns:"))
            .map(|(n, v, s)| (n, (at + s, at + s + v.len())))
            .collect();
        let found = |a: &Attr| {
            let mut same = raw.iter().filter(|(n, _)| {
                let (p, local) = n.split_once(':').unwrap_or(("", n));
                local == a.local && p.is_empty() == a.ns.is_none()
            });
            let first = same.next()?;
            match same.next() {
                None => Some(first),
                Some(_) => raw.iter().find(|(n, _)| {
                    n.split_once(':').is_some_and(|(p, local)| {
                        local == a.local && self.uri(i, p).as_deref() == a.ns.as_deref()
                    })
                }),
            }
        };
        let all: Option<Vec<_>> = self.items[i]
            .el
            .attrs
            .iter()
            .map(|a| found(a).cloned())
            .collect();
        all.unwrap_or_default()
    }
}

/// A setting both sides changed differently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clash {
    /// Keys from the part's root down to the setting; an attribute ends it as `@name`.
    pub path: Vec<String>,
    pub mine_gone: bool,
    pub theirs_gone: bool,
}

/// A change made here that could not be copied over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub path: Vec<String>,
    pub why: String,
}

/// What a merge did: edits to the stored copy's text, and the report.
#[derive(Default)]
pub struct Outcome {
    edits: Vec<(usize, usize, String)>,
    /// Prefix, namespace and whether this side lists the prefix as ignorable.
    decls: Vec<(String, String, bool)>,
    /// Paths of the settings taken from this side.
    pub taken: Vec<Vec<String>>,
    pub clashes: Vec<Clash>,
    pub refused: Vec<Refused>,
}

impl Outcome {
    pub fn changed(&self) -> bool {
        !self.edits.is_empty()
    }

    /// Put `text` in place of the stored copy's bytes `from..to`.
    pub fn edit(&mut self, from: usize, to: usize, text: String) {
        self.edits.push((from, to, text));
    }

    /// The stored copy's bytes `from..to` with this outcome's edits in, which must all be inside.
    /// Namespaces the edits need move to `outer`, which writes the part.
    pub fn splice(mut self, xml: &str, (from, to): (usize, usize), outer: &mut Outcome) -> String {
        for d in std::mem::take(&mut self.decls) {
            if !outer.decls.contains(&d) {
                outer.decls.push(d);
            }
        }
        for e in &mut self.edits {
            e.0 -= from;
            e.1 -= from;
        }
        self.write(&xml[from..to])
    }

    /// The stored copy's text with the edits in.
    pub fn apply(mut self, t: &View<'_>) -> String {
        self.declare(t);
        self.write(t.xml)
    }

    fn write(&mut self, xml: &str) -> String {
        self.edits.small_sort_by_key(|e| (e.0, e.1));
        let mut out = String::with_capacity(xml.len() + 256);
        let mut at = 0;
        for (a, b, s) in &self.edits {
            if *a < at {
                continue;
            }
            out.push_str(&xml[at..*a]);
            out.push_str(s);
            at = *b;
        }
        out.push_str(&xml[at..]);
        out
    }

    /// Namespace declarations carried markup needs, on the root, and `mc:Ignorable` for the ones
    /// this side marks that way (an older reader stops at a prefix it does not know otherwise).
    fn declare(&mut self, t: &View<'_>) {
        if self.decls.is_empty() {
            return;
        }
        let root = &t.items[0];
        let gt = root.open_end - if t.self_closing(0) { 2 } else { 1 };
        let mut text = String::new();
        let mut ignorable: Vec<&str> = Vec::new();
        for (p, uri, ig) in &self.decls {
            text.push_str(&format!(" xmlns:{p}=\"{}\"", esc(uri)));
            if *ig {
                ignorable.push(p);
            }
        }
        if !ignorable.is_empty() {
            let listed = root
                .el
                .attrs
                .iter()
                .position(|a| a.local == "Ignorable" && a.ns.as_deref() == Some(MC))
                .and_then(|k| t.raw_attrs(0).get(k).cloned());
            let names = ignorable.join(" ");
            if let Some((_, (_, end))) = listed {
                self.edits.push((end, end, format!(" {names}")));
            } else {
                let mc = attr_spans(t.open_tag(0))
                    .into_iter()
                    .find(|(n, v, _)| n.starts_with("xmlns:") && v == MC)
                    .map(|(n, _, _)| n["xmlns:".len()..].to_owned());
                let mc = mc.unwrap_or_else(|| {
                    if !self.decls.iter().any(|d| d.1 == MC) {
                        text.push_str(&format!(" xmlns:mc=\"{MC}\""));
                    }
                    "mc".to_owned()
                });
                text.push_str(&format!(" {mc}:Ignorable=\"{names}\""));
            }
        }
        self.edits.push((gt, gt, text));
    }
}

/// The three copies of a part and how to merge them.
pub struct Merge<'x, 't> {
    pub b: &'x View<'t>,
    pub m: &'x View<'t>,
    pub t: &'x View<'t>,
    pub rules: &'x dyn Rules,
    pub prefer_mine: bool,
}

/// Children of one element by key, in order.
type Units = IndexMap<String, Vec<usize>>;

/// Merge a whole part from its three texts.
pub fn merge_part(
    b: &str,
    m: &str,
    t: &str,
    rules: &dyn Rules,
    prefer_mine: bool,
    carry: &mut dyn Carry,
) -> Result<(Option<String>, Outcome), String> {
    let (b, m, t) = (Tree::parse(b)?, Tree::parse(m)?, Tree::parse(t)?);
    let (b, m, t) = (b.view()?, m.view()?, t.view()?);
    let mut out = Merge {
        b: &b,
        m: &m,
        t: &t,
        rules,
        prefer_mine,
    }
    .run(carry);
    let report = Outcome {
        taken: std::mem::take(&mut out.taken),
        clashes: std::mem::take(&mut out.clashes),
        refused: std::mem::take(&mut out.refused),
        ..Outcome::default()
    };
    let xml = out.changed().then(|| out.apply(&t));
    Ok((xml, report))
}

impl<'x, 't> Merge<'x, 't> {
    /// Merge the whole part.
    pub fn run(&self, carry: &mut dyn Carry) -> Outcome {
        let mut out = Outcome::default();
        self.element((Some(0), 0, 0), &mut Vec::new(), carry, &mut out);
        out
    }

    /// Merge one element: `at` is its place in base (when it is there), mine and theirs.
    pub fn element(
        &self,
        at: (Option<usize>, usize, usize),
        path: &mut Vec<String>,
        carry: &mut dyn Carry,
        out: &mut Outcome,
    ) {
        self.attributes(at, path, carry, out);
        let (bi, mi, ti) = at;
        let bu = bi.map_or_else(Units::new, |i| self.units(Side::Base, i));
        let mu = self.units(Side::Mine, mi);
        let tu = self.units(Side::Theirs, ti);
        let mut inserts: Vec<(usize, String)> = Vec::new();
        let keys = mu
            .keys()
            .chain(bu.keys().filter(|k| !mu.contains_key(*k)))
            .cloned()
            .collect::<Vec<_>>();
        for key in keys {
            let none = Vec::new();
            let b = bu.get(&key).unwrap_or(&none);
            let m = mu.get(&key).unwrap_or(&none);
            let t = tu.get(&key).unwrap_or(&none);
            let parent = self.m.items[mi].el;
            let has = (!b.is_empty(), !m.is_empty(), !t.is_empty());
            if !self.rules.takes(parent, &key, has) {
                continue;
            }
            let bc = self.canon_all(Side::Base, b);
            let mc = self.canon_all(Side::Mine, m);
            if bc == mc {
                continue;
            }
            let tc = self.canon_all(Side::Theirs, t);
            if mc == tc {
                continue;
            }
            path.push(key);
            // Into the element when both sides have it, even when only this side changed it: what is
            // compared leaves out what the rules skip or rename, and that stays the stored copy's.
            let el = |v: &View<'t>, u: &[usize]| (u.len() == 1).then(|| v.items[u[0]].el);
            let both = match (el(self.m, m), el(self.t, t)) {
                (Some(x), Some(y)) => {
                    b.len() <= 1
                        && x.local == y.local
                        && el(self.b, b).is_none_or(|e| e.local == x.local)
                        && self.rules.split(x)
                }
                _ => false,
            };
            if both {
                self.element((b.first().copied(), m[0], t[0]), path, carry, out);
                path.pop();
                continue;
            }
            if bc != tc {
                out.clashes.push(Clash {
                    path: path.clone(),
                    mine_gone: m.is_empty(),
                    theirs_gone: t.is_empty(),
                });
                if !self.prefer_mine {
                    path.pop();
                    continue;
                }
            }
            match self.take((mi, ti), &mu, &tu, m, t, carry, out) {
                Ok((edits, more)) => {
                    out.edits.extend(edits);
                    inserts.extend(more);
                    out.taken.push(path.clone());
                }
                Err(why) => out.refused.push(Refused {
                    path: path.clone(),
                    why,
                }),
            }
            path.pop();
        }
        if inserts.is_empty() {
            return;
        }
        let item = &self.t.items[ti];
        if self.t.self_closing(ti) {
            let all: String = inserts.into_iter().map(|(_, s)| s).collect();
            let close = format!(">{all}</{}>", self.t.qname(ti));
            out.edits.push((item.open_end - 2, item.open_end, close));
            return;
        }
        for (pos, s) in inserts {
            let at = match pos {
                0 => item.open_end,
                p => self.t.items[item.kids[p - 1]].end,
            };
            out.edits.push((at, at, s));
        }
    }

    /// The edits that make the stored copy's setting `t` read as this side's `m`: replacements and
    /// removals, and insertions by place among the stored element's children.
    #[allow(clippy::type_complexity, clippy::too_many_arguments)]
    fn take(
        &self,
        (mi, ti): (usize, usize),
        mu: &Units,
        tu: &Units,
        m: &[usize],
        t: &[usize],
        carry: &mut dyn Carry,
        out: &mut Outcome,
    ) -> Result<(Vec<(usize, usize, String)>, Vec<(usize, String)>), String> {
        let mut edits = Vec::new();
        let mut inserts = Vec::new();
        let mut decls = Vec::new();
        // A setting can be several elements (a list level's number format and its text): each goes
        // where the schema has it.
        let mut names: Vec<&str> = Vec::new();
        let locals = m
            .iter()
            .map(|&i| self.m.items[i].el.local.as_str())
            .chain(t.iter().map(|&i| self.t.items[i].el.local.as_str()));
        for n in locals {
            if !names.contains(&n) {
                names.push(n);
            }
        }
        for name in names {
            let mine: Vec<usize> = m
                .iter()
                .copied()
                .filter(|&i| self.m.items[i].el.local == name)
                .collect();
            let theirs: Vec<usize> = t
                .iter()
                .copied()
                .filter(|&i| self.t.items[i].el.local == name)
                .collect();
            let mut text = String::new();
            for &i in &mine {
                text.push_str(&self.fragment(i, ti, carry, &mut decls, &out.decls)?);
            }
            for (k, &i) in theirs.iter().enumerate() {
                let it = &self.t.items[i];
                let s = if k == 0 {
                    std::mem::take(&mut text)
                } else {
                    String::new()
                };
                edits.push((it.start, it.end, s));
            }
            if !text.is_empty() {
                inserts.push((self.place((mi, ti), mu, tu, mine[0]), text));
            }
        }
        out.decls.extend(decls);
        Ok((edits, inserts))
    }

    /// Where a new child goes among the stored element's children: after the sibling it follows
    /// here, within what the schema allows.
    fn place(&self, (mi, ti): (usize, usize), mu: &Units, tu: &Units, child: usize) -> usize {
        let kids = &self.t.items[ti].kids;
        let parent = self.t.items[ti].el;
        let mut pos = self.m.items[mi]
            .kids
            .iter()
            .rev()
            .skip_while(|&&k| k != child)
            .skip(1)
            .find_map(|k| {
                let key = mu.iter().find(|(_, v)| v.contains(k))?.0;
                let last = tu.get(key)?.last()?;
                kids.iter().position(|x| x == last)
            })
            .map_or(0, |p| p + 1);
        if let Some(r) = self.rules.rank(parent, self.m.items[child].el) {
            let ranks: Vec<Option<usize>> = kids
                .iter()
                .map(|&k| self.rules.rank(parent, self.t.items[k].el))
                .collect();
            if let Some(k) = ranks.iter().rposition(|x| x.is_some_and(|x| x < r)) {
                pos = pos.max(k + 1);
            }
            if let Some(k) = ranks.iter().position(|x| x.is_some_and(|x| x > r)) {
                pos = pos.min(k);
            }
        }
        pos
    }

    /// This side's element `i` as markup to put inside the stored copy's element `under`.
    pub fn copy(
        &self,
        i: usize,
        under: usize,
        carry: &mut dyn Carry,
        out: &mut Outcome,
    ) -> Result<String, String> {
        let mut decls = Vec::new();
        let text = self.fragment(i, under, carry, &mut decls, &out.decls)?;
        out.decls.extend(decls);
        Ok(text)
    }

    /// This side's element `i` as markup for the stored copy, inside its element `under`.
    fn fragment(
        &self,
        i: usize,
        under: usize,
        carry: &mut dyn Carry,
        decls: &mut Vec<(String, String, bool)>,
        have: &[(String, String, bool)],
    ) -> Result<String, String> {
        let (start, end) = (self.m.items[i].start, self.m.items[i].end);
        let mut edits: Vec<(usize, usize, String)> = Vec::new();
        let mut used: Vec<String> = Vec::new();
        let mut own: HashSet<String> = HashSet::new();
        for k in i..self.m.items.len() {
            if self.m.items[k].start >= end {
                break;
            }
            let el = self.m.items[k].el;
            for (n, _, _) in attr_spans(self.m.open_tag(k)) {
                if n == "xmlns" {
                    own.insert(String::new());
                } else if let Some(p) = n.strip_prefix("xmlns:") {
                    own.insert(p.to_owned());
                }
            }
            let mut uses = vec![prefix(self.m.qname(k)).to_owned()];
            let raw = self.m.raw_attrs(k);
            if raw.len() != el.attrs.len() {
                return Err("attributes".into());
            }
            for (a, (name, (s, e))) in el.attrs.iter().zip(raw) {
                if !prefix(&name).is_empty() {
                    uses.push(prefix(&name).to_owned());
                }
                // Values that are lists of prefixes.
                if a.local == "Requires" || a.local == "Ignorable" {
                    uses.extend(a.value.split_whitespace().map(str::to_owned));
                }
                if let Some(v) = carry.value(el, a)? {
                    if v != a.value {
                        edits.push((s - start, e - start, esc(&v)));
                    }
                }
            }
            for p in uses {
                if p != "xml" && !used.contains(&p) {
                    used.push(p);
                }
            }
        }
        for p in used.into_iter().filter(|p| !own.contains(p)) {
            let here = self.m.uri(i, &p);
            let there = self.t.uri(under, &p);
            if here == there {
                continue;
            }
            let (Some(uri), None) = (here, there) else {
                return Err("namespace".into());
            };
            if p.is_empty() {
                return Err("namespace".into());
            }
            match have.iter().chain(decls.iter()).find(|d| d.0 == p) {
                Some(d) if d.1 == uri => {}
                Some(_) => return Err("namespace".into()),
                None => {
                    let ig = self.m.items[0].el.attrs.iter().any(|a| {
                        a.local == "Ignorable"
                            && a.ns.as_deref() == Some(MC)
                            && a.value.split_whitespace().any(|x| x == p)
                    });
                    decls.push((p, uri, ig));
                }
            }
        }
        let mut text = self.m.xml[start..end].to_owned();
        edits.small_sort_by_key(|e| std::cmp::Reverse(e.0));
        for (a, b, s) in edits {
            text.replace_range(a..b, &s);
        }
        Ok(text)
    }

    fn attributes(
        &self,
        (bi, mi, ti): (Option<usize>, usize, usize),
        path: &mut Vec<String>,
        carry: &mut dyn Carry,
        out: &mut Outcome,
    ) {
        let val = |side: Side, v: &View<'t>, i: Option<usize>, a: &Attr| -> Option<String> {
            let el = v.items[i?].el;
            let x = el
                .attrs
                .iter()
                .find(|x| x.local == a.local && x.ns == a.ns)?;
            self.rules.attr(side, el, x).map(Cow::into_owned)
        };
        let m_el = self.m.items[mi].el;
        let t_el = self.t.items[ti].el;
        let mut names: Vec<&Attr> = m_el.attrs.iter().collect();
        if let Some(b) = bi {
            for a in &self.b.items[b].el.attrs {
                if !names.iter().any(|x| x.local == a.local && x.ns == a.ns) {
                    names.push(a);
                }
            }
        }
        let raw = self.t.raw_attrs(ti);
        for a in names {
            let bv = val(Side::Base, self.b, bi, a);
            let mv = val(Side::Mine, self.m, Some(mi), a);
            let tv = val(Side::Theirs, self.t, Some(ti), a);
            if bv == mv || mv == tv || a.local == "Ignorable" {
                continue;
            }
            path.push(format!("@{}", a.local));
            if bv != tv {
                out.clashes.push(Clash {
                    path: path.clone(),
                    mine_gone: mv.is_none(),
                    theirs_gone: tv.is_none(),
                });
                if !self.prefer_mine {
                    path.pop();
                    continue;
                }
            }
            let k = t_el
                .attrs
                .iter()
                .position(|x| x.local == a.local && x.ns == a.ns);
            let there = k.and_then(|k| raw.get(k));
            if k.is_some() && there.is_none() {
                out.refused.push(Refused {
                    path: path.clone(),
                    why: "attributes".into(),
                });
                path.pop();
                continue;
            }
            let new = match mv {
                Some(_) => match carry.value(m_el, a) {
                    Ok(v) => Some(v.unwrap_or_else(|| a.value.clone())),
                    Err(why) => {
                        out.refused.push(Refused {
                            path: path.clone(),
                            why,
                        });
                        path.pop();
                        continue;
                    }
                },
                None => None,
            };
            match (new, there) {
                (Some(v), Some((_, (s, e)))) => out.edits.push((*s, *e, esc(&v))),
                (Some(v), None) => {
                    let name = match &a.ns {
                        None => Some(a.local.clone()),
                        Some(uri) => self
                            .t
                            .prefix_for(ti, uri)
                            .map(|p| format!("{p}:{}", a.local)),
                    };
                    let Some(name) = name else {
                        out.refused.push(Refused {
                            path: path.clone(),
                            why: "namespace".into(),
                        });
                        path.pop();
                        continue;
                    };
                    let it = &self.t.items[ti];
                    let gt = it.open_end - if self.t.self_closing(ti) { 2 } else { 1 };
                    out.edits.push((gt, gt, format!(" {name}=\"{}\"", esc(&v))));
                }
                (None, Some((name, (s, e)))) => {
                    // From the space before the name to the closing quote.
                    let from = self.t.xml[..*s].rfind(name.as_str()).unwrap_or(*s);
                    let from = self.t.xml[..from].trim_end().len();
                    out.edits.push((from, e + 1, String::new()));
                }
                (None, None) => {}
            }
            out.taken.push(path.clone());
            path.pop();
        }
    }

    fn units(&self, side: Side, i: usize) -> Units {
        let v = match side {
            Side::Base => self.b,
            Side::Mine => self.m,
            Side::Theirs => self.t,
        };
        let parent = v.items[i].el;
        let mut out = Units::new();
        for &k in &v.items[i].kids {
            let el = v.items[k].el;
            if !self.rules.skip(el) {
                out.entry(self.rules.key(side, parent, el))
                    .or_default()
                    .push(k);
            }
        }
        out
    }

    fn canon_all(&self, side: Side, items: &[usize]) -> String {
        let v = match side {
            Side::Base => self.b,
            Side::Mine => self.m,
            Side::Theirs => self.t,
        };
        let mut out = String::new();
        for &i in items {
            canon_into(v.items[i].el, side, self.rules, &mut out);
        }
        out
    }
}

impl View<'_> {
    /// A prefix bound to `uri` at element `i`.
    fn prefix_for(&self, mut i: usize, uri: &str) -> Option<String> {
        loop {
            for (n, v, _) in attr_spans(self.open_tag(i)) {
                if v == uri {
                    if let Some(p) = n.strip_prefix("xmlns:") {
                        return Some(p.to_owned());
                    }
                }
            }
            i = self.items[i].parent?;
        }
    }
}

/// A form of `el` that two copies share exactly when the rules call their content the same.
pub fn canon(el: &Element, side: Side, rules: &dyn Rules) -> String {
    let mut out = String::new();
    canon_into(el, side, rules, &mut out);
    out
}

fn canon_into(el: &Element, side: Side, rules: &dyn Rules, out: &mut String) {
    let name = |ns: &Option<std::sync::Arc<str>>, local: &str, out: &mut String| {
        if let Some(ns) = ns {
            out.push('{');
            out.push_str(ns);
            out.push('}');
        }
        out.push_str(local);
    };
    out.push('<');
    name(&el.ns, &el.local, out);
    let mut attrs: Vec<(&Attr, Cow<'_, str>)> = el
        .attrs
        .iter()
        .filter_map(|a| rules.attr(side, el, a).map(|v| (a, v)))
        .collect();
    attrs.small_sort_by(|(x, _), (y, _)| {
        (x.ns.as_deref(), &x.local).cmp(&(y.ns.as_deref(), &y.local))
    });
    for (a, v) in attrs {
        out.push(' ');
        name(&a.ns, &a.local, out);
        out.push_str("=\"");
        out.push_str(&v.replace('"', "&quot;"));
        out.push('"');
    }
    out.push('>');
    let keep_space = matches!(el.local.as_str(), "t" | "delText" | "instrText");
    for n in &el.children {
        match n {
            Node::Text(s) if keep_space || !s.trim().is_empty() => {
                out.push_str(&s.replace('<', "&lt;"));
            }
            Node::Element(e) if !rules.skip(e) => canon_into(e, side, rules, out),
            _ => {}
        }
    }
    out.push_str("</>");
}

/// Indices into `pairs` (ordered by their second value) whose first values increase: the longest
/// such run. What is not in it was moved.
pub fn longest_run(pairs: &[(usize, usize)]) -> Vec<usize> {
    let mut tails: Vec<usize> = Vec::new();
    let mut prev: Vec<Option<usize>> = vec![None; pairs.len()];
    for (k, &(i, _)) in pairs.iter().enumerate() {
        let pos = tails.partition_point(|&t| pairs[t].0 < i);
        if pos > 0 {
            prev[k] = Some(tails[pos - 1]);
        }
        if pos == tails.len() {
            tails.push(k);
        } else {
            tails[pos] = k;
        }
    }
    let mut out = Vec::new();
    let mut cur = tails.last().copied();
    while let Some(k) = cur {
        out.push(k);
        cur = prev[k];
    }
    out.reverse();
    out
}

// ---------------------------------------------------------------- raw markup

/// An element's place in the markup.
pub struct Tag {
    pub start: usize,
    pub open_end: usize,
    pub end: usize,
    pub qname: String,
    pub parent: Option<usize>,
}

/// Every element of `xml` in document order, with byte spans.
pub fn scan(xml: &str) -> Result<Vec<Tag>, String> {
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

/// Attribute names, raw values and where each value starts in the opening tag.
pub fn attr_spans(open: &str) -> Vec<(String, String, usize)> {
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

/// The prefix of a qualified name, empty when it has none.
pub fn prefix(qname: &str) -> &str {
    qname.split_once(':').map_or("", |(p, _)| p)
}

/// Text as an attribute value in double quotes.
pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\n', "&#10;")
        .replace('\t', "&#9;")
}

#[cfg(test)]
mod tests {
    use super::*;

    struct R;
    impl Rules for R {
        fn key(&self, _: Side, _: &Element, el: &Element) -> String {
            match el.attrs.iter().find(|a| a.local == "id") {
                Some(a) => format!("{}:{}", el.local, a.value),
                None => el.local.clone(),
            }
        }
        fn split(&self, el: &Element) -> bool {
            matches!(el.local.as_str(), "s" | "p")
        }
        fn skip(&self, el: &Element) -> bool {
            el.local == "apart"
        }
        fn rank(&self, parent: &Element, el: &Element) -> Option<usize> {
            (parent.local == "p")
                .then(|| ["a", "b", "c", "d"].iter().position(|x| *x == el.local))?
        }
    }

    fn go(b: &str, m: &str, t: &str, prefer_mine: bool) -> (String, Vec<String>, Vec<String>) {
        let (b, m, t) = (
            Tree::parse(b).unwrap(),
            Tree::parse(m).unwrap(),
            Tree::parse(t).unwrap(),
        );
        let (b, m, t) = (b.view().unwrap(), m.view().unwrap(), t.view().unwrap());
        let out = Merge {
            b: &b,
            m: &m,
            t: &t,
            rules: &R,
            prefer_mine,
        }
        .run(&mut AsIs);
        let clashes = out.clashes.iter().map(|c| c.path.join("/")).collect();
        let refused = out.refused.iter().map(|c| c.path.join("/")).collect();
        (out.apply(&t), clashes, refused)
    }

    #[test]
    fn settings_changed_on_each_side_all_arrive_in_schema_order() {
        // Catches: one side's setting overwriting the other's in the same style, a new setting put
        // where the schema does not allow it (Word calls the file corrupt), a value put in the wrong
        // attribute, or a self-closing element left closed around its new children.
        let base = r#"<r><s id="1"><p x="1" b="0"><a/><d/></p></s><s id="2"/></r>"#;
        let mine = r#"<r><s id="1"><p x="2" b="0"><a/><c v="new"/><d/></p></s><s id="2"><p><b/></p></s></r>"#;
        let theirs =
            r#"<r><s id="1"><p x="1" b="7" y="9"><a v="their"/><b/><d/></p></s><s id="2"/></r>"#;
        let (xml, clashes, _) = go(base, mine, theirs, false);
        assert_eq!(
            xml,
            r#"<r><s id="1"><p x="2" b="7" y="9"><a v="their"/><b/><c v="new"/><d/></p></s><s id="2"><p><b/></p></s></r>"#
        );
        assert!(clashes.is_empty(), "{clashes:?}");
    }

    #[test]
    fn what_is_merged_elsewhere_stays_the_stored_copys() {
        // Catches: a slide background changed only here replacing the whole slide element, with
        // the shapes the other side added inside it.
        let base = r#"<r><p><a/><apart/></p></r>"#;
        let mine = r#"<r><p><a v="m"/><apart/></p></r>"#;
        let theirs = r#"<r><p><a/><apart><z/></apart></p></r>"#;
        let (xml, clashes, _) = go(base, mine, theirs, false);
        assert_eq!(xml, r#"<r><p><a v="m"/><apart><z/></apart></p></r>"#);
        assert!(clashes.is_empty(), "{clashes:?}");
    }

    #[test]
    fn a_setting_both_sides_changed_goes_to_the_preferred_side() {
        // Catches: a clash merged without a word, or a removal here undoing a change there.
        let base = r#"<r><p x="1"><a v="0"/><b/></p></r>"#;
        let mine = r#"<r><p x="2"><a v="m"/></p></r>"#;
        let theirs = r#"<r><p x="3"><a v="t"/><b v="t"/></p></r>"#;
        let (xml, clashes, _) = go(base, mine, theirs, false);
        assert_eq!(xml, theirs);
        assert_eq!(clashes, ["p/@x", "p/a", "p/b"]);
        let (xml, _, _) = go(base, mine, theirs, true);
        assert_eq!(xml, mine);
    }

    #[test]
    fn carried_markup_brings_its_namespaces() {
        // Catches: a copied setting whose prefix the stored copy never declares (the part no
        // longer parses) or declares as something else, or one an older reader stops at because
        // `mc:Ignorable` does not list it.
        let mc = format!("xmlns:mc=\"{MC}\"");
        let base = "<r/>";
        let mine = format!(r#"<r xmlns:n="N" {mc} mc:Ignorable="n"><n:a/></r>"#);
        let (xml, _, refused) = go(base, &mine, r#"<r><b/></r>"#, false);
        assert_eq!(
            xml,
            format!(r#"<r xmlns:n="N" {mc} mc:Ignorable="n"><n:a/><b/></r>"#)
        );
        assert!(refused.is_empty());
        let (xml, _, refused) = go(base, &mine, r#"<r xmlns:n="other"><n:b/></r>"#, false);
        assert_eq!(xml, r#"<r xmlns:n="other"><n:b/></r>"#);
        assert_eq!(refused, ["a"]);
    }
}
