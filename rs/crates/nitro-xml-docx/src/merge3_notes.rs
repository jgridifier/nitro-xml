// SPDX-License-Identifier: MIT
//! Comments and list definitions for the Word three-way merge (#698).
//!
//! A paragraph carried from this side can hold a comment or a list this side added. Those live in
//! parts beside `document.xml` (`comments.xml` with `commentsExtended.xml`, `commentsIds.xml` and
//! `commentsExtensible.xml`, and `numbering.xml`). They are patched here as text, like the
//! editor's own save (`write::comment_parts`), so entries the merge does not touch keep their
//! bytes.
//!
//! - Comments added here are appended under an id the stored copy does not use, with their
//!   replies (thread links) and resolved state.
//! - A comment's text edited here, its resolved state changed here, or the comment deleted here
//!   carries when the stored copy left it as it was; when both sides changed it, the preferred
//!   side wins and the report lists it.
//! - Lists added here (`w:num` and its `w:abstractNum`) are appended under free ids.
//! - A list both copies started with that this side changed (its numbers, bullets, indents or
//!   fonts, per level) is merged setting by setting.
//!
//! Anything that cannot be copied as is (a comment holding a picture or a link, a list with a
//! picture bullet, a namespace prefix that means something else in the stored copy) is refused
//! at planning time, so the paragraph that needs it stays as stored and the report says why.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use nitro_xml_opc::merge_xml::{merge_part, Carry};
use nitro_xml_opc::opc::rel_types::{COMMENTS, ENDNOTES, FOOTNOTES, NUMBERING};
use nitro_xml_opc::opc::{Package, RelMode};
use nitro_xml_opc::xml::{ns, Attr, Element};
use serde_json::{json, Value};

use crate::merge3_parts::{report, ListKeys, WordRules};
use crate::para_ids::W14;
use crate::write::comment_parts::{append_children, attr, ensure_ns, prefix_of, spans, tag_end};

const DOCUMENT: &str = "word/document.xml";
const W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";
const CID: &str = "http://schemas.microsoft.com/office/word/2016/wordml/cid";
const CEX: &str = "http://schemas.microsoft.com/office/word/2018/wordml/cex";
const REL_EXT: &str = "http://schemas.microsoft.com/office/2011/relationships/commentsExtended";
const REL_IDS: &str = "http://schemas.microsoft.com/office/2016/09/relationships/commentsIds";
const REL_EXTENSIBLE: &str =
    "http://schemas.microsoft.com/office/2018/08/relationships/commentsExtensible";

// ---------------------------------------------------------------- parts

/// One part beside `document.xml`, as text, with what it takes to add it to a copy that lacks it.
#[derive(Clone)]
pub(crate) struct XmlPart {
    pub name: String,
    pub xml: String,
    pub rel_type: &'static str,
    pub rel_target: String,
    pub content_type: Option<String>,
}

/// The comment and list parts of one copy.
#[derive(Default)]
pub(crate) struct NoteParts {
    pub comments: Option<XmlPart>,
    ext: Option<XmlPart>,
    ids: Option<XmlPart>,
    extensible: Option<XmlPart>,
    pub numbering: Option<XmlPart>,
    pub footnotes: Option<XmlPart>,
    pub endnotes: Option<XmlPart>,
}

impl NoteParts {
    pub fn load(pkg: &mut Package<'_>) -> Result<Self, String> {
        Ok(Self {
            comments: load(pkg, COMMENTS)?,
            ext: load(pkg, REL_EXT)?,
            ids: load(pkg, REL_IDS)?,
            extensible: load(pkg, REL_EXTENSIBLE)?,
            numbering: load(pkg, NUMBERING)?,
            footnotes: load(pkg, FOOTNOTES)?,
            endnotes: load(pkg, ENDNOTES)?,
        })
    }

    /// Names of every part held here, so the merge does not also report them as other changes.
    pub fn names(&self) -> Vec<&str> {
        [
            &self.comments,
            &self.ext,
            &self.ids,
            &self.extensible,
            &self.numbering,
            &self.footnotes,
            &self.endnotes,
        ]
        .into_iter()
        .flatten()
        .map(|p| p.name.as_str())
        .collect()
    }
}

fn load(pkg: &mut Package<'_>, rel_type: &'static str) -> Result<Option<XmlPart>, String> {
    let rel = pkg
        .rels(DOCUMENT)
        .map_err(|e| e.to_string())?
        .values()
        .find(|r| r.type_ == rel_type && r.mode == RelMode::Internal)
        .cloned();
    let Some(rel) = rel else { return Ok(None) };
    let Some(name) = pkg.target(DOCUMENT, &rel) else {
        return Ok(None);
    };
    let Some(xml) = pkg.text(&name).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    Ok(Some(XmlPart {
        xml: xml.to_owned(),
        content_type: pkg.content_type(&name).map(str::to_owned),
        name,
        rel_type,
        rel_target: rel.target,
    }))
}

/// A part the merged copy gets: replaced, or added with its relationship and content type.
pub(crate) struct PartOut {
    pub name: String,
    pub xml: String,
    /// `(relationship type, target, content type)` when the stored copy has no such part.
    pub create: Option<(String, String, Option<String>)>,
}

/// A part being patched: the stored copy's text, or this side's with its entries removed when
/// the stored copy has none.
pub(crate) struct Work {
    pub name: String,
    pub xml: String,
    pub edits: Vec<(usize, usize, String)>,
    pub adds: String,
    pub ns: Vec<(String, String)>,
    pub create: Option<(String, String, Option<String>)>,
}

impl Work {
    pub fn from(
        theirs: Option<&XmlPart>,
        mine: Option<&XmlPart>,
        strip: &[(&str, &str)],
    ) -> Option<Self> {
        if let Some(t) = theirs {
            return Some(Self {
                name: t.name.clone(),
                xml: t.xml.clone(),
                edits: Vec::new(),
                adds: String::new(),
                ns: Vec::new(),
                create: None,
            });
        }
        let m = mine?;
        let mut xml = m.xml.clone();
        let mut cut: Vec<(usize, usize)> = Vec::new();
        for (uri, local) in strip {
            if let Some(p) = prefix_of(&xml, uri) {
                cut.extend(spans(&xml, &format!("{p}:{local}")));
            }
        }
        cut.sort_unstable();
        for (a, b) in cut.into_iter().rev() {
            xml.replace_range(a..b, "");
        }
        Some(Self {
            name: m.name.clone(),
            xml,
            edits: Vec::new(),
            adds: String::new(),
            ns: Vec::new(),
            create: Some((
                m.rel_type.to_owned(),
                m.rel_target.clone(),
                m.content_type.clone(),
            )),
        })
    }

    fn touched(&self) -> bool {
        !self.edits.is_empty() || !self.adds.is_empty() || self.create.is_some()
    }

    pub fn finish(mut self) -> Option<PartOut> {
        if !self.touched() {
            return None;
        }
        self.edits.small_sort_by_key(|e| std::cmp::Reverse(e.0));
        for (a, b, text) in std::mem::take(&mut self.edits) {
            self.xml.replace_range(a..b, &text);
        }
        for (p, uri) in &self.ns {
            ensure_ns(&mut self.xml, p, uri);
        }
        if let Some(root) = root_qname(&self.xml) {
            append_children(&mut self.xml, &root, &self.adds);
        }
        Some(PartOut {
            name: self.name,
            xml: self.xml,
            create: self.create,
        })
    }

    pub fn need(&mut self, decls: Vec<(String, String)>) {
        for d in decls {
            if !self.ns.contains(&d) {
                self.ns.push(d);
            }
        }
    }
}

// ---------------------------------------------------------------- text helpers

pub(crate) fn open_tag(span: &str) -> &str {
    match tag_end(span, 0) {
        Some(e) => &span[..=e],
        None => span,
    }
}

fn root_qname(xml: &str) -> Option<String> {
    let start = xml
        .match_indices('<')
        .find(|(i, _)| !matches!(xml[i + 1..].chars().next(), Some('?' | '!')))?
        .0;
    let name: String = xml[start + 1..]
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/')
        .collect();
    (!name.is_empty()).then_some(name)
}

/// Namespace bound to `prefix` on the part's root.
fn uri_of(xml: &str, prefix: &str) -> Option<String> {
    let needle = format!("xmlns:{prefix}=\"");
    let from = xml.find(&needle)? + needle.len();
    let len = xml[from..].find('"')?;
    Some(xml[from..from + len].to_owned())
}

/// Prefixes the tags of `frag` use (element and attribute names, never text or values).
fn tag_prefixes(frag: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut at = 0;
    while let Some(rel) = frag[at..].find('<') {
        let start = at + rel;
        let Some(end) = tag_end(frag, start) else {
            break;
        };
        let tag = &frag[start + 1..end];
        at = end + 1;
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        let mut quote: Option<char> = None;
        let mut names = String::new();
        for c in tag.chars() {
            match quote {
                Some(q) if c == q => quote = None,
                Some(_) => {}
                None if c == '"' || c == '\'' => quote = Some(c),
                None => names.push(c),
            }
        }
        for tok in names.split(|c: char| c.is_whitespace() || c == '=' || c == '/') {
            if let Some((p, _)) = tok.split_once(':') {
                if !p.is_empty() && !out.iter().any(|x| x == p) {
                    out.push(p.to_owned());
                }
            }
        }
    }
    out
}

/// Declarations `dst` needs to hold `frag` copied from `src`. Every prefix the fragment uses must
/// mean the same in both. A relationship prefix is refused: its ids name `src`'s relationships.
pub(crate) fn needed_ns(frag: &str, src: &str, dst: &str) -> Result<Vec<(String, String)>, ()> {
    let mut out = Vec::new();
    for p in tag_prefixes(frag) {
        if p == "xml" || p == "xmlns" {
            continue;
        }
        let uri = uri_of(src, &p).ok_or(())?;
        if uri == ns::R {
            return Err(());
        }
        match uri_of(dst, &p) {
            Some(u) if u == uri => {}
            Some(_) => return Err(()),
            None => {
                if prefix_of(dst, &uri).is_some() {
                    return Err(());
                }
                out.push((p, uri));
            }
        }
    }
    Ok(out)
}

fn quoted_values(span: &str, qname: &str) -> Vec<String> {
    let needle = format!("{qname}=\"");
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(rel) = span[at..].find(&needle) {
        let from = at + rel + needle.len();
        let Some(len) = span[from..].find('"') else {
            break;
        };
        out.push(span[from..from + len].to_owned());
        at = from + len;
    }
    out
}

/// Replace the first `qname="old"` in the span's opening tag.
pub(crate) fn set_open_attr(span: &str, qname: &str, old: &str, new: &str) -> String {
    let tag = open_tag(span);
    let from = format!(" {qname}=\"{old}\"");
    match tag.find(&from) {
        Some(i) => format!(
            "{} {qname}=\"{new}\"{}",
            &span[..i],
            &span[i + from.len()..]
        ),
        None => span.to_owned(),
    }
}

// ---------------------------------------------------------------- comments

fn comment_spans(p: Option<&XmlPart>) -> IndexMap<String, (usize, usize)> {
    let mut out = IndexMap::new();
    let Some(p) = p else { return out };
    let Some(wp) = prefix_of(&p.xml, ns::W) else {
        return out;
    };
    for (a, b) in spans(&p.xml, &format!("{wp}:comment")) {
        if let Some(id) = attr(open_tag(&p.xml[a..b]), &format!("{wp}:id")) {
            out.insert(id, (a, b));
        }
    }
    out
}

fn span_para_ids(part: &XmlPart, span: (usize, usize)) -> Vec<String> {
    match prefix_of(&part.xml, W14) {
        Some(p) => quoted_values(&part.xml[span.0..span.1], &format!("{p}:paraId")),
        None => Vec::new(),
    }
}

/// `commentEx`: thread parent and resolved flag of the comment whose last paragraph has the id.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Ex {
    parent: Option<String>,
    done: Option<String>,
}

impl Ex {
    fn resolved(&self) -> bool {
        self.done.as_deref() == Some("1")
    }
}

fn ext_entries(p: Option<&XmlPart>) -> IndexMap<String, (Ex, (usize, usize))> {
    let mut out = IndexMap::new();
    let Some(p) = p else { return out };
    let Some(x) = prefix_of(&p.xml, W15) else {
        return out;
    };
    for (a, b) in spans(&p.xml, &format!("{x}:commentEx")) {
        let tag = open_tag(&p.xml[a..b]);
        if let Some(pid) = attr(tag, &format!("{x}:paraId")) {
            let ex = Ex {
                parent: attr(tag, &format!("{x}:paraIdParent")),
                done: attr(tag, &format!("{x}:done")),
            };
            out.insert(pid, (ex, (a, b)));
        }
    }
    out
}

fn ex_xml(p: &str, pid: &str, e: &Ex) -> String {
    let mut s = format!("<{p}:commentEx {p}:paraId=\"{pid}\"");
    if let Some(parent) = &e.parent {
        s.push_str(&format!(" {p}:paraIdParent=\"{parent}\""));
    }
    if let Some(done) = &e.done {
        s.push_str(&format!(" {p}:done=\"{done}\""));
    }
    s.push_str("/>");
    s
}

/// `commentsIds`: paragraph id → durable id.
fn id_entries(p: Option<&XmlPart>) -> IndexMap<String, (String, (usize, usize))> {
    let mut out = IndexMap::new();
    let Some(p) = p else { return out };
    let Some(x) = prefix_of(&p.xml, CID) else {
        return out;
    };
    for (a, b) in spans(&p.xml, &format!("{x}:commentId")) {
        let tag = open_tag(&p.xml[a..b]);
        if let (Some(pid), Some(d)) = (
            attr(tag, &format!("{x}:paraId")),
            attr(tag, &format!("{x}:durableId")),
        ) {
            out.insert(pid, (d, (a, b)));
        }
    }
    out
}

/// `commentsExtensible`: durable id → date.
fn extensible_entries(p: Option<&XmlPart>) -> IndexMap<String, (Option<String>, (usize, usize))> {
    let mut out = IndexMap::new();
    let Some(p) = p else { return out };
    let Some(x) = prefix_of(&p.xml, CEX) else {
        return out;
    };
    for (a, b) in spans(&p.xml, &format!("{x}:commentExtensible")) {
        let tag = open_tag(&p.xml[a..b]);
        if let Some(d) = attr(tag, &format!("{x}:durableId")) {
            out.insert(d, (attr(tag, &format!("{x}:dateUtc")), (a, b)));
        }
    }
    out
}

/// Ids for the comments this side added, decided while paragraphs are carried.
pub(crate) struct CommentPlanner {
    mine: IndexMap<String, (usize, usize)>,
    taken: HashSet<String>,
    next: u64,
    /// This side's id → the id in the merged copy.
    pub map: IndexMap<String, String>,
}

impl CommentPlanner {
    pub fn new(m: &NoteParts, t: &NoteParts) -> Self {
        let taken: HashSet<String> = comment_spans(t.comments.as_ref()).into_keys().collect();
        let next = taken
            .iter()
            .filter_map(|i| i.parse::<u64>().ok())
            .max()
            .map_or(0, |n| n + 1);
        Self {
            mine: comment_spans(m.comments.as_ref()),
            taken,
            next,
            map: IndexMap::new(),
        }
    }

    /// Ids of this side's comments, in part order.
    pub fn ids(&self) -> impl Iterator<Item = &String> {
        self.mine.keys()
    }

    /// Whether this side's comment `id` can be copied into the stored copy as it is.
    pub fn check(&self, m: &NoteParts, t: &NoteParts, id: &str) -> bool {
        let (Some(&(a, b)), Some(mp)) = (self.mine.get(id), m.comments.as_ref()) else {
            return false;
        };
        let dst = t.comments.as_ref().unwrap_or(mp);
        if prefix_of(&dst.xml, ns::W) != prefix_of(&mp.xml, ns::W) {
            return false;
        }
        needed_ns(&mp.xml[a..b], &mp.xml, &dst.xml).is_ok()
    }

    pub fn assign(&mut self, id: &str) -> String {
        if let Some(n) = self.map.get(id) {
            return n.clone();
        }
        let new = if id.parse::<u64>().is_ok() && !self.taken.contains(id) {
            id.to_owned()
        } else {
            while self.taken.contains(&self.next.to_string()) {
                self.next += 1;
            }
            self.next.to_string()
        };
        if let Ok(n) = new.parse::<u64>() {
            self.next = self.next.max(n + 1);
        }
        self.taken.insert(new.clone());
        self.map.insert(id.to_owned(), new.clone());
        new
    }
}

/// What the comment and list merge did, for the report.
#[derive(Default)]
pub(crate) struct NotesOut {
    pub parts: Vec<PartOut>,
    pub added: usize,
    pub changed: usize,
    pub deleted: usize,
    pub lists: usize,
    pub lists_changed: usize,
    pub conflicts: Vec<Value>,
    pub unmerged: Vec<Value>,
}

/// Canonical comment text per id, for each copy.
pub(crate) struct CommentCanon<'a> {
    pub base: &'a HashMap<String, String>,
    pub mine: &'a HashMap<String, String>,
    pub theirs: &'a HashMap<String, String>,
}

/// Write the comment parts: comments added here (`added`: this side's id → merged id, only those
/// still anchored in the merged body), and edits, state changes and deletions of existing ones.
/// `referenced` holds every comment id the merged body still points at.
pub(crate) fn merge_comments(
    b: &NoteParts,
    m: &NoteParts,
    t: &NoteParts,
    canon: &CommentCanon<'_>,
    added: &[(String, String)],
    referenced: &HashSet<String>,
    prefer_mine: bool,
    out: &mut NotesOut,
) {
    let kept = if prefer_mine { "mine" } else { "theirs" };
    let ts = comment_spans(t.comments.as_ref());
    let ms = comment_spans(m.comments.as_ref());
    let (b_ex, m_ex, t_ex) = (
        ext_entries(b.ext.as_ref()),
        ext_entries(m.ext.as_ref()),
        ext_entries(t.ext.as_ref()),
    );
    let (m_ids, t_ids) = (id_entries(m.ids.as_ref()), id_entries(t.ids.as_ref()));
    let (m_cex, t_cex) = (
        extensible_entries(m.extensible.as_ref()),
        extensible_entries(t.extensible.as_ref()),
    );

    let mut c = Work::from(
        t.comments.as_ref(),
        m.comments.as_ref(),
        &[(ns::W, "comment")],
    );
    let mut ext: Option<Work> = Work::from(t.ext.as_ref(), None, &[]);
    let mut ids: Option<Work> = Work::from(t.ids.as_ref(), None, &[]);
    let mut cex: Option<Work> = Work::from(t.extensible.as_ref(), None, &[]);
    let open_ext = |w: &mut Option<Work>| {
        if w.is_none() {
            *w = Work::from(None, m.ext.as_ref(), &[(W15, "commentEx")]);
        }
    };

    // Existing comments: edits, resolved state and deletions made here.
    let mut base_ids: Vec<&String> = canon.base.keys().collect();
    base_ids.small_sort_by_key(|id| (id.parse::<u64>().unwrap_or(u64::MAX), (*id).clone()));
    for id in base_ids {
        let bc = &canon.base[id];
        let (mc, tc) = (canon.mine.get(id), canon.theirs.get(id));
        let (Some(tc), Some(&tspan), Some(tp)) = (tc, ts.get(id), t.comments.as_ref()) else {
            if mc != Some(bc) {
                out.unmerged.push(json!({
                    "what": "comment",
                    "comment": id,
                    "change": if mc.is_none() { "deleted" } else { "edited" },
                }));
            }
            continue;
        };
        let t_paras = span_para_ids(tp, tspan);
        let Some(mc) = mc else {
            // Deleted here.
            if referenced.contains(id) {
                out.unmerged
                    .push(json!({ "what": "comment", "comment": id, "change": "deleted" }));
                continue;
            }
            // Resolving or threading it there counts as a change too.
            let state = |ex: &IndexMap<String, (Ex, (usize, usize))>, pid: &String| {
                ex.get(pid)
                    .map(|(e, _)| (e.parent.clone(), e.resolved()))
                    .unwrap_or((None, false))
            };
            let changed_there =
                tc != bc || t_paras.iter().any(|p| state(&t_ex, p) != state(&b_ex, p));
            if changed_there {
                out.conflicts.push(json!({
                    "kind": "commentDeletedHereChangedThere",
                    "comment": id,
                    "kept": kept,
                }));
            }
            if changed_there && !prefer_mine {
                continue;
            }
            if let Some(w) = c.as_mut() {
                w.edits.push((tspan.0, tspan.1, String::new()));
            }
            for pid in &t_paras {
                if let (Some(w), Some((_, sp))) = (ext.as_mut(), t_ex.get(pid)) {
                    w.edits.push((sp.0, sp.1, String::new()));
                }
                if let Some((d, sp)) = t_ids.get(pid) {
                    if let Some(w) = ids.as_mut() {
                        w.edits.push((sp.0, sp.1, String::new()));
                    }
                    if let (Some(w), Some((_, sp))) = (cex.as_mut(), t_cex.get(d)) {
                        w.edits.push((sp.0, sp.1, String::new()));
                    }
                }
            }
            out.deleted += 1;
            continue;
        };
        let mut changed = false;
        if mc != bc && mc != tc {
            let both = tc != bc;
            if both {
                out.conflicts.push(json!({
                    "kind": "commentChangedBothSides",
                    "comment": id,
                    "kept": kept,
                }));
            }
            if !both || prefer_mine {
                let mine_span = ms.get(id).copied();
                let portable = match (mine_span, m.comments.as_ref(), c.as_ref()) {
                    (Some(sp), Some(mp), Some(w)) => {
                        span_para_ids(mp, sp) == t_paras
                            && prefix_of(&mp.xml, ns::W) == prefix_of(&w.xml, ns::W)
                            && needed_ns(&mp.xml[sp.0..sp.1], &mp.xml, &w.xml).is_ok()
                    }
                    _ => false,
                };
                match (portable, mine_span, m.comments.as_ref(), c.as_mut()) {
                    (true, Some(sp), Some(mp), Some(w)) => {
                        let frag = &mp.xml[sp.0..sp.1];
                        if let Ok(d) = needed_ns(frag, &mp.xml, &w.xml) {
                            w.need(d);
                        }
                        w.edits.push((tspan.0, tspan.1, frag.to_owned()));
                        changed = true;
                    }
                    _ => out
                        .unmerged
                        .push(json!({ "what": "comment", "comment": id, "change": "edited" })),
                }
            }
        }
        // Resolved state and thread links, per paragraph id.
        for pid in &t_paras {
            let (be, me, te) = (
                b_ex.get(pid).map(|x| &x.0),
                m_ex.get(pid).map(|x| &x.0),
                t_ex.get(pid).map(|x| &x.0),
            );
            if me == be || me == te {
                continue;
            }
            let both = te != be;
            if both {
                out.conflicts.push(json!({
                    "kind": "commentState",
                    "comment": id,
                    "paraId": pid,
                    "mine": me.map(Ex::resolved),
                    "theirs": te.map(Ex::resolved),
                    "kept": kept,
                }));
                if !prefer_mine {
                    continue;
                }
            }
            open_ext(&mut ext);
            let Some(w) = ext.as_mut() else { continue };
            let p = prefix_of(&w.xml, W15).unwrap_or_else(|| "w15".into());
            let entry = me.map(|e| ex_xml(&p, pid, e)).unwrap_or_default();
            match t_ex.get(pid) {
                Some((_, sp)) if w.create.is_none() => w.edits.push((sp.0, sp.1, entry)),
                _ => w.adds.push_str(&entry),
            }
            w.need(vec![(p, W15.to_owned())]);
            changed = true;
        }
        if changed {
            out.changed += 1;
        }
    }

    // Comments added here.
    for (mid, nid) in added {
        let (Some(&span), Some(mp), Some(w)) = (ms.get(mid), m.comments.as_ref(), c.as_mut())
        else {
            continue;
        };
        let wp = prefix_of(&mp.xml, ns::W).unwrap_or_else(|| "w".into());
        let frag = set_open_attr(&mp.xml[span.0..span.1], &format!("{wp}:id"), mid, nid);
        let Ok(d) = needed_ns(&frag, &mp.xml, &w.xml) else {
            continue;
        };
        w.need(d);
        w.adds.push_str(&frag);
        out.added += 1;
        for pid in span_para_ids(mp, span) {
            if let Some((e, _)) = m_ex.get(&pid) {
                if !t_ex.contains_key(&pid) {
                    open_ext(&mut ext);
                    if let Some(w) = ext.as_mut() {
                        let p = prefix_of(&w.xml, W15).unwrap_or_else(|| "w15".into());
                        w.adds.push_str(&ex_xml(&p, &pid, e));
                        w.need(vec![(p, W15.to_owned())]);
                    }
                }
            }
            let Some((durable, _)) = m_ids.get(&pid) else {
                continue;
            };
            if t_ids.contains_key(&pid) || t_cex.contains_key(durable) {
                continue;
            }
            if ids.is_none() {
                ids = Work::from(None, m.ids.as_ref(), &[(CID, "commentId")]);
            }
            if let Some(w) = ids.as_mut() {
                let p = prefix_of(&w.xml, CID).unwrap_or_else(|| "w16cid".into());
                w.adds.push_str(&format!(
                    "<{p}:commentId {p}:paraId=\"{pid}\" {p}:durableId=\"{durable}\"/>"
                ));
                w.need(vec![(p, CID.to_owned())]);
            }
            if let Some((date, _)) = m_cex.get(durable) {
                if cex.is_none() {
                    cex = Work::from(None, m.extensible.as_ref(), &[(CEX, "commentExtensible")]);
                }
                if let Some(w) = cex.as_mut() {
                    let p = prefix_of(&w.xml, CEX).unwrap_or_else(|| "w16cex".into());
                    let date = date
                        .as_ref()
                        .map(|d| format!(" {p}:dateUtc=\"{d}\""))
                        .unwrap_or_default();
                    w.adds.push_str(&format!(
                        "<{p}:commentExtensible {p}:durableId=\"{durable}\"{date}/>"
                    ));
                    w.need(vec![(p, CEX.to_owned())]);
                }
            }
        }
    }

    // A part copied from this side only goes in when it gained an entry.
    for w in [c, ext, ids, cex].into_iter().flatten() {
        let created_empty = w.create.is_some() && w.adds.is_empty();
        if created_empty {
            continue;
        }
        if let Some(p) = w.finish() {
            out.parts.push(p);
        }
    }
}

/// Reply comment id → the id of the comment it answers, from `commentEx` `paraIdParent`. A
/// reply made outside Word (an editor's or an agent's) has no marker in the body, so this is the
/// only link to its thread.
pub(crate) fn reply_parents(p: &NoteParts) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(c) = p.comments.as_ref() else {
        return out;
    };
    let spans = comment_spans(Some(c));
    let mut owner: HashMap<String, String> = HashMap::new();
    let mut last: Vec<(String, String)> = Vec::new();
    for (id, span) in &spans {
        let pids = span_para_ids(c, *span);
        for pid in &pids {
            owner.insert(pid.clone(), id.clone());
        }
        if let Some(pid) = pids.last() {
            last.push((id.clone(), pid.clone()));
        }
    }
    let ex = ext_entries(p.ext.as_ref());
    for (id, pid) in last {
        let parent = ex.get(&pid).and_then(|(e, _)| e.parent.as_ref());
        if let Some(owner_id) = parent.and_then(|pp| owner.get(pp)) {
            if *owner_id != id {
                out.insert(id, owner_id.clone());
            }
        }
    }
    out
}

// ---------------------------------------------------------------- lists

/// `w:num` and `w:abstractNum` spans of a numbering part.
struct ListIndex {
    wp: Option<String>,
    /// numId → (span, abstractNumId).
    nums: HashMap<String, ((usize, usize), Option<String>)>,
    abstracts: HashMap<String, (usize, usize)>,
}

impl ListIndex {
    fn of(p: Option<&XmlPart>) -> Self {
        let mut ix = Self {
            wp: None,
            nums: HashMap::new(),
            abstracts: HashMap::new(),
        };
        let Some(p) = p else { return ix };
        let Some(wp) = prefix_of(&p.xml, ns::W) else {
            return ix;
        };
        for (a, b) in spans(&p.xml, &format!("{wp}:abstractNum")) {
            if let Some(id) = attr(open_tag(&p.xml[a..b]), &format!("{wp}:abstractNumId")) {
                ix.abstracts.insert(id, (a, b));
            }
        }
        for (a, b) in spans(&p.xml, &format!("{wp}:num")) {
            let span = &p.xml[a..b];
            if let Some(id) = attr(open_tag(span), &format!("{wp}:numId")) {
                let abs = quoted_values(span, &format!("<{wp}:abstractNumId {wp}:val"))
                    .into_iter()
                    .next();
                ix.nums.insert(id, ((a, b), abs));
            }
        }
        ix.wp = Some(wp);
        ix
    }
}

fn next_free(taken: &HashSet<String>, want: &str, next: &mut u64) -> String {
    if want.parse::<u64>().is_ok() && !taken.contains(want) {
        if let Ok(n) = want.parse::<u64>() {
            *next = (*next).max(n + 1);
        }
        return want.to_owned();
    }
    while taken.contains(&next.to_string()) {
        *next += 1;
    }
    let id = next.to_string();
    *next += 1;
    id
}

/// Ids for the lists this side added, decided while paragraphs are carried.
pub(crate) struct ListPlanner {
    mine: ListIndex,
    theirs: ListIndex,
    taken_nums: HashSet<String>,
    taken_abs: HashSet<String>,
    next_num: u64,
    next_abs: u64,
    /// This side's numId → the numId in the merged copy, in the order they were planned.
    pub map: IndexMap<String, String>,
    /// This side's abstractNumId → the merged copy's, and whether it must be copied.
    abs: IndexMap<String, (String, bool)>,
    /// Which definition is which across the copies.
    keys: ListKeys,
}

/// The definitions of `side` that base has too: their id → the base id. By `w:nsid`, which Word
/// keeps when it renumbers the ids, else by the id itself.
fn same_lists(
    (base, bx): (&ListIndex, &str),
    (side, sx): (&ListIndex, &str),
) -> HashMap<String, String> {
    fn by_nsid(ix: &ListIndex, xml: &str) -> HashMap<String, Option<String>> {
        let wp = ix.wp.as_deref().unwrap_or("w");
        let mut out: HashMap<String, Option<String>> = HashMap::new();
        for (id, &(a, b)) in &ix.abstracts {
            let nsid = quoted_values(&xml[a..b], &format!("<{wp}:nsid {wp}:val"));
            if let Some(n) = nsid.into_iter().next() {
                // One used twice names nothing.
                out.entry(n)
                    .and_modify(|x| *x = None)
                    .or_insert_with(|| Some(id.clone()));
            }
        }
        out
    }
    let (bn, sn) = (by_nsid(base, bx), by_nsid(side, sx));
    let mut out: HashMap<String, String> = HashMap::new();
    let mut used: HashSet<String> = HashSet::new();
    for (n, sid) in &sn {
        if let (Some(sid), Some(Some(bid))) = (sid, bn.get(n)) {
            out.insert(sid.clone(), bid.clone());
            used.insert(bid.clone());
        }
    }
    for sid in side.abstracts.keys() {
        if !out.contains_key(sid) && base.abstracts.contains_key(sid) && !used.contains(sid) {
            out.insert(sid.clone(), sid.clone());
        }
    }
    out
}

impl ListPlanner {
    pub fn new(b: &NoteParts, m: &NoteParts, t: &NoteParts) -> Self {
        let mine = ListIndex::of(m.numbering.as_ref());
        let theirs = ListIndex::of(t.numbering.as_ref());
        let base = ListIndex::of(b.numbering.as_ref());
        let xml = |p: &NoteParts| {
            p.numbering
                .as_ref()
                .map_or("", |p| p.xml.as_str())
                .to_owned()
        };
        let bx = xml(b);
        let keys = ListKeys {
            base: base
                .abstracts
                .keys()
                .map(|k| (k.clone(), k.clone()))
                .collect(),
            mine: same_lists((&base, &bx), (&mine, &xml(m))),
            theirs: same_lists((&base, &bx), (&theirs, &xml(t))),
        };
        let taken_nums: HashSet<String> = theirs.nums.keys().cloned().collect();
        let taken_abs: HashSet<String> = theirs.abstracts.keys().cloned().collect();
        let max = |s: &HashSet<String>| {
            s.iter()
                .filter_map(|i| i.parse::<u64>().ok())
                .max()
                .map_or(1, |n| n + 1)
        };
        Self {
            next_num: max(&taken_nums),
            next_abs: max(&taken_abs).saturating_sub(1),
            mine,
            theirs,
            taken_nums,
            taken_abs,
            map: IndexMap::new(),
            abs: IndexMap::new(),
            keys,
        }
    }

    /// Whether this side's list `num` can be copied into the stored copy as it is.
    pub fn check(&self, m: &NoteParts, t: &NoteParts, num: &str) -> bool {
        if self.map.contains_key(num) {
            return true;
        }
        let Some(mp) = m.numbering.as_ref() else {
            return false;
        };
        let Some((span, Some(abs))) = self.mine.nums.get(num) else {
            return false;
        };
        let Some(abs_span) = self.mine.abstracts.get(abs) else {
            return false;
        };
        let dst = t.numbering.as_ref().unwrap_or(mp);
        if self.theirs.wp.is_some() && self.theirs.wp != self.mine.wp {
            return false;
        }
        let frag = format!(
            "{}{}",
            &mp.xml[span.0..span.1],
            &mp.xml[abs_span.0..abs_span.1]
        );
        // A picture bullet points at a `numPicBullet` and its image: not copied.
        !frag.contains("lvlPicBulletId") && needed_ns(&frag, &mp.xml, &dst.xml).is_ok()
    }

    pub fn assign(&mut self, m: &NoteParts, t: &NoteParts, num: &str) -> String {
        if let Some(n) = self.map.get(num) {
            return n.clone();
        }
        let new = next_free(&self.taken_nums, num, &mut self.next_num);
        self.taken_nums.insert(new.clone());
        self.map.insert(num.to_owned(), new.clone());
        if let Some((_, Some(abs))) = self.mine.nums.get(num) {
            let abs = abs.clone();
            self.abs_id(m, t, &abs);
        }
        new
    }

    /// The merged copy's id for this side's definition `abs`, planned for copying when the stored
    /// copy has no such list. A definition both started with is the stored copy's own: what this
    /// side changed in it is merged into that one.
    fn abs_id(&mut self, m: &NoteParts, t: &NoteParts, abs: &str) -> String {
        if let Some((id, _)) = self.abs.get(abs) {
            return id.clone();
        }
        let shared = self.keys.mine.get(abs).and_then(|key| {
            let there = self.keys.theirs.iter().find(|(_, k)| *k == key)?;
            Some(there.0.clone())
        });
        let same_there = match (m.numbering.as_ref(), t.numbering.as_ref()) {
            (Some(mp), Some(tp)) => {
                match (self.mine.abstracts.get(abs), self.theirs.abstracts.get(abs)) {
                    (Some(a), Some(b)) => mp.xml[a.0..a.1] == tp.xml[b.0..b.1],
                    _ => false,
                }
            }
            _ => false,
        };
        let entry = if let Some(id) = shared {
            (id, false)
        } else if same_there {
            (abs.to_owned(), false)
        } else {
            let id = next_free(&self.taken_abs, abs, &mut self.next_abs);
            self.taken_abs.insert(id.clone());
            (id, true)
        };
        self.abs.insert(abs.to_owned(), entry.clone());
        entry.0
    }

    /// Merge what this side changed in the lists both copies started with. Returns the stored
    /// numbering part with the changes in, for [`Self::write`] to add the new lists to.
    pub fn merge_changed(
        &mut self,
        b: &NoteParts,
        m: &NoteParts,
        t: &NoteParts,
        prefer_mine: bool,
        out: &mut NotesOut,
    ) -> Option<XmlPart> {
        let (bp, mp) = (b.numbering.as_ref()?, m.numbering.as_ref()?);
        if bp.xml == mp.xml {
            return None;
        }
        let rules = WordRules {
            lists: self.keys.clone(),
        };
        // A list named by its first `numId`, which is what paragraphs refer to.
        let first_num = |key: &str| {
            let mut ids: Vec<&String> = self
                .mine
                .nums
                .iter()
                .filter(|(_, (_, abs))| {
                    abs.as_ref()
                        .and_then(|a| self.keys.mine.get(a))
                        .is_some_and(|k| k == key)
                })
                .map(|(id, _)| id)
                .collect();
            ids.small_sort_by_key(|id| id.parse::<u64>().unwrap_or(u64::MAX));
            ids.first().map(|s| (*s).clone())
        };
        let names: HashMap<String, Option<String>> = self
            .keys
            .base
            .keys()
            .map(|k| (k.clone(), first_num(k)))
            .collect();
        let name = |key: &str| -> Vec<(&'static str, Value)> {
            let id = match key.strip_prefix("num:") {
                Some(id) => Some(id.to_owned()),
                None => names.get(key).cloned().flatten(),
            };
            vec![("numId", json!(id))]
        };
        let Some(tp) = t.numbering.as_ref() else {
            out.unmerged
                .push(json!({ "what": "numbering", "change": "edited", "reason": "missing" }));
            return None;
        };
        struct Lists<'p> {
            planner: &'p mut ListPlanner,
            m: &'p NoteParts,
            t: &'p NoteParts,
        }
        impl Carry for Lists<'_> {
            fn value(&mut self, el: &Element, a: &Attr) -> Result<Option<String>, String> {
                match el.local.as_str() {
                    _ if a.ns.as_deref() == Some(ns::R) => Err("relationship".into()),
                    "lvlPicBulletId" => Err("picture bullet".into()),
                    "abstractNumId" => Ok(Some(self.planner.abs_id(self.m, self.t, &a.value))),
                    _ => Ok(None),
                }
            }
        }
        let merged = merge_part(
            &bp.xml,
            &mp.xml,
            &tp.xml,
            &rules,
            prefer_mine,
            &mut Lists {
                planner: self,
                m,
                t,
            },
        );
        let (xml, done) = match merged {
            Ok(x) => x,
            Err(why) => {
                out.unmerged
                    .push(json!({ "what": "numbering", "change": "edited", "reason": why }));
                return None;
            }
        };
        out.lists_changed += report(
            &done,
            "listChangedBothSides",
            "numbering",
            if prefer_mine { "mine" } else { "theirs" },
            &name,
            &mut out.conflicts,
            &mut out.unmerged,
        );
        xml.map(|xml| XmlPart { xml, ..tp.clone() })
    }

    /// Write the numbering part: `merged` (see [`Self::merge_changed`]) or the stored one, with
    /// the planned lists added.
    pub fn write(&self, m: &NoteParts, t: &NoteParts, merged: Option<XmlPart>, out: &mut NotesOut) {
        let Some(mp) = m.numbering.as_ref() else {
            return;
        };
        if self.map.is_empty() && !self.abs.values().any(|(_, copy)| *copy) {
            if let Some(p) = merged {
                out.parts.push(PartOut {
                    name: p.name,
                    xml: p.xml,
                    create: None,
                });
            }
            return;
        }
        let Some(mut w) = Work::from(
            merged.as_ref().or(t.numbering.as_ref()),
            Some(mp),
            &[
                (ns::W, "numPicBullet"),
                (ns::W, "abstractNum"),
                (ns::W, "num"),
                (ns::W, "numIdMacAtCleanup"),
            ],
        ) else {
            return;
        };
        let wp = self.mine.wp.clone().unwrap_or_else(|| "w".into());
        let mut abstracts = String::new();
        let mut nums = String::new();
        for (abs, (new_abs, copy)) in &self.abs {
            if let Some(a) = self.mine.abstracts.get(abs).filter(|_| *copy) {
                let frag = set_open_attr(
                    &mp.xml[a.0..a.1],
                    &format!("{wp}:abstractNumId"),
                    abs,
                    new_abs,
                );
                if let Ok(d) = needed_ns(&frag, &mp.xml, &w.xml) {
                    w.need(d);
                }
                abstracts.push_str(&frag);
            }
        }
        for (mine_num, new_num) in &self.map {
            let Some((span, Some(abs))) = self.mine.nums.get(mine_num) else {
                continue;
            };
            let Some((new_abs, _)) = self.abs.get(abs) else {
                continue;
            };
            let num_xml = set_open_attr(
                &mp.xml[span.0..span.1],
                &format!("{wp}:numId"),
                mine_num,
                new_num,
            )
            .replacen(
                &format!("<{wp}:abstractNumId {wp}:val=\"{abs}\""),
                &format!("<{wp}:abstractNumId {wp}:val=\"{new_abs}\""),
                1,
            );
            if let Ok(d) = needed_ns(&num_xml, &mp.xml, &w.xml) {
                w.need(d);
            }
            nums.push_str(&num_xml);
            out.lists += 1;
        }
        // Schema order: every abstractNum before the first num; nums before numIdMacAtCleanup.
        let num_spans = spans(&w.xml, &format!("{wp}:num"));
        let tail = w
            .xml
            .find(&format!("<{wp}:numIdMacAtCleanup"))
            .or_else(|| root_qname(&w.xml).and_then(|r| w.xml.rfind(&format!("</{r}>"))));
        let Some(tail) = tail else {
            return;
        };
        let abs_at = num_spans.first().map_or(tail, |s| s.0);
        let num_at = num_spans.last().map_or(tail, |s| s.1);
        w.edits.push((num_at, num_at, nums));
        w.edits.push((abs_at, abs_at, abstracts));
        // Stable order when both land at one spot: edits apply from the end, so put the nums
        // (pushed first) after the abstracts.
        w.edits.small_sort_by_key(|e| std::cmp::Reverse(e.0));
        if let Some(p) = w.finish_ordered() {
            out.parts.push(p);
        }
    }
}

impl Work {
    /// Like `finish`, for edits already in the order to apply (later offsets first; at one
    /// offset, the one that must end up last first).
    fn finish_ordered(mut self) -> Option<PartOut> {
        for (a, b, text) in std::mem::take(&mut self.edits) {
            self.xml.replace_range(a..b, &text);
        }
        for (p, uri) in &self.ns {
            ensure_ns(&mut self.xml, p, uri);
        }
        Some(PartOut {
            name: self.name,
            xml: self.xml,
            create: self.create,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: text inside a comment ("Note: see") read as a namespace prefix, refusing a
    // portable comment, or a relationship prefix let through so a picture points at nothing.
    #[test]
    fn prefixes_come_from_tags_only_and_relationships_are_refused() {
        let src = "<w:comments xmlns:w=\"W\" xmlns:a=\"A\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">";
        let frag = "<w:comment w:id=\"1\"><w:p><w:r><w:t xml:space=\"preserve\">Note: see a:b</w:t></w:r></w:p></w:comment>";
        assert_eq!(tag_prefixes(frag), vec!["w".to_owned(), "xml".to_owned()]);
        assert_eq!(
            needed_ns(frag, src, "<w:comments xmlns:w=\"W\">"),
            Ok(vec![])
        );
        let pic = "<w:comment><a:blip r:embed=\"rId3\"/></w:comment>";
        assert!(needed_ns(pic, src, src).is_err());
    }
}
