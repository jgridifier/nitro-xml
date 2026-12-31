// SPDX-License-Identifier: MIT
//! Three-way merge of two edited copies of one Word document (#698).
//!
//! `base` is the revision both sides started from, `mine` is this side's save and `theirs` is the
//! newer revision found in storage (a colleague in Word or OneDrive, an agent, another tab). The
//! result is `theirs` with this side's changes applied on top, so every part of `theirs` the merge
//! does not touch is written byte for byte.
//!
//! The body is merged block by block. Paragraphs are matched across the three copies by their
//! Word paragraph id (`w14:paraId`, which Word and nitro xml keep through a save), then by content
//! for blocks without one, so an edit follows its paragraph when the other side inserted or
//! deleted paragraphs around it. What merges:
//! - paragraphs changed, inserted or deleted here;
//! - tables: a table changed here is taken whole; when both sides changed the same table and its
//!   rows and cells still line up, the merge goes cell by cell;
//! - paragraphs and tables moved here: the block goes to its new place with whatever the other
//!   side changed in it;
//! - section properties (page size, margins, columns) changed here;
//! - hyperlinks and pictures in carried paragraphs (their relationships and image parts are added
//!   to the stored copy), and paragraph styles this side added;
//! - list definitions, styles, document settings and theme colors and fonts changed here, setting
//!   by setting, so one side's new number format and the other's new indent both stay;
//! - footnotes and endnotes added here (under a fresh id when the stored copy took the same one)
//!   or edited here;
//! - headers and footers edited here, and new ones added with a section (under a fresh part name
//!   when the stored copy has a part of the same name).
//!
//! A block both sides changed differently is a conflict: [`Prefer`] picks the side that wins
//! (the stored copy by default) and the report lists every conflict with each side's text. A
//! note or header both sides edited is a conflict too, and so is a list, style or setting both
//! changed differently, or a block both moved to different places. A carried block that refers to
//! something the stored copy cannot take in the same form (a comment that is gone there, a chart)
//! stays as the stored copy has it and is listed under `unmerged`, as are changes in parts the
//! merge does not know. Nothing is dropped silently.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use nitro_xml_opc::merge_xml::{
    longest_run, merge_part, Carry, NoRels, Outcome, Rules, ThemeRules,
};
use nitro_xml_opc::opc::rel_types::{
    COMMENTS, ENDNOTES, FONT_TABLE, FOOTER, FOOTNOTES, HEADER, HYPERLINK, IMAGE, NUMBERING,
    SETTINGS, STYLES, THEME,
};
use nitro_xml_opc::opc::{relationships_part_for, Package, RelMode, Relationship};
use nitro_xml_opc::write::{PackageWriter, PartWrite};
use nitro_xml_opc::xml::{ns, parse_xml_str, Attr, Element, Node};
use serde_json::{json, Value};

use crate::merge3_fnotes::{merge_note_part, NoteInputs, NoteKind, NotePlanner};
use crate::merge3_notes::{
    merge_comments, reply_parents, CommentCanon, CommentPlanner, ListPlanner, NoteParts, NotesOut,
    PartOut, XmlPart,
};
use crate::merge3_parts::{report, WordRules};
use crate::para_ids::{format_para_id, parse_para_id, W14};
use crate::write::apply::mark_w14_ignorable;
use crate::write::document_xml::build_document_xml_from;
use crate::write::picture::rels_xml;

const DOCUMENT: &str = "word/document.xml";
const XML_HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";
const CT_RELS: &str = "application/vnd.openxmlformats-package.relationships+xml";
/// Conflicts listed in full before the rest are only counted.
const MAX_LISTED: usize = 500;
/// Gaps up to this many block pairs are aligned by content; larger ones only at their ends.
const MAX_LCS_CELLS: usize = 250_000;
/// Characters of a block's text quoted in the report.
const EXCERPT: usize = 160;

/// Which side wins a block both sides changed differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Prefer {
    /// Keep the stored revision; this side's text is reported in the conflict.
    #[default]
    Theirs,
    /// Apply this side's block over the stored one; theirs is reported in the conflict.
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
    let mut report = Report::new(opts.prefer);
    if mine == base || mine == theirs {
        return Ok(report.finish(theirs.to_vec(), "theirs"));
    }
    if theirs == base {
        return Ok(report.finish(mine.to_vec(), "mine"));
    }
    let mut b = Side::open(base)?;
    let mut m = Side::open(mine)?;
    let mut t = Side::open(theirs)?;
    let notes = Notes {
        b: NoteParts::load(&mut b.pkg)?,
        m: NoteParts::load(&mut m.pkg)?,
        t: NoteParts::load(&mut t.pkg)?,
    };
    let mut skip: Vec<String> = Vec::new();
    for n in notes.b.names().into_iter().chain(notes.m.names()) {
        skip.push(n.to_owned());
    }
    for type_ in [THEME, SETTINGS, FONT_TABLE] {
        for side in [&mut b, &mut m] {
            let part = side.pkg.target_of_type(DOCUMENT, type_);
            skip.extend(part.map_err(|e| e.to_string())?);
        }
    }
    for entry in other_part_changes(&mut b, &mut m, &skip)? {
        report.unmerged(entry);
    }
    let base_body = std::mem::take(&mut b.body);
    let mut ctx = Ctx::new(m, t, notes, &b, opts.prefer, report);
    let mine_body = std::mem::take(&mut ctx.m.body);
    let mut marked = HashMap::new();
    for el in &mine_body {
        comment_marks(el, &mut marked);
    }
    ctx.mine_marked = marked.into_keys().collect();
    let theirs_body = std::mem::take(&mut ctx.t.body);
    let base_refs: Vec<&Element> = base_body.iter().collect();
    let mut merged = ctx.merge_seq(&base_refs, mine_body, theirs_body);
    ctx.merge_background(&b);
    ctx.merge_styles(&mut b)?;
    ctx.merge_headers(&mut b)?;
    ctx.merge_part(&mut b, SETTINGS, "settings", &WordRules::default())?;
    ctx.merge_part(&mut b, THEME, "theme", &ThemeRules)?;
    ctx.merge_part(&mut b, FONT_TABLE, "fontTable", &WordRules::default())?;
    let parts = ctx.merge_notes(&mut merged, &b);
    if !ctx.dirty && parts.is_empty() {
        return Ok(ctx.report.finish(theirs.to_vec(), "merged"));
    }
    let bytes = ctx.write(theirs, merged, parts)?;
    Ok(ctx.report.finish(bytes, "merged"))
}

/// The comment and list parts of the three copies.
struct Notes {
    b: NoteParts,
    m: NoteParts,
    t: NoteParts,
}

// ---------------------------------------------------------------- one copy

/// One of the three copies: its package, body blocks and the definitions blocks refer to.
struct Side<'a> {
    pkg: Package<'a>,
    /// `word/document.xml` as stored, for namespace prefixes on write.
    source: String,
    /// The document root with an empty body; the merged blocks go back into it.
    root: Element,
    body: Vec<Element>,
    rels: IndexMap<String, Relationship>,
    /// What each relationship id stands for, the same in every copy: Word renumbers the ids and
    /// the picture files when it saves.
    names: HashMap<String, String>,
    /// `w:id` → canonical form, per notes part.
    comments: HashMap<String, String>,
    footnotes: HashMap<String, String>,
    endnotes: HashMap<String, String>,
    /// Every `w:numId` defined.
    nums: HashSet<String>,
    styles: IndexMap<String, Element>,
    styles_part: Option<String>,
}

impl<'a> Side<'a> {
    fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let mut pkg = Package::open(bytes).map_err(|e| e.to_string())?;
        let source = pkg
            .text(DOCUMENT)
            .map_err(|e| e.to_string())?
            .ok_or("not a Word document: word/document.xml is missing")?
            .to_owned();
        let mut root = parse_xml_str(&source).map_err(|e| e.to_string())?.root;
        let body_el = body_mut(&mut root).ok_or("word/document.xml has no body")?;
        let body = std::mem::take(&mut body_el.children)
            .into_iter()
            .filter_map(|n| match n {
                Node::Element(e) => Some(e),
                Node::Text(_) => None,
            })
            .collect();
        let rels = pkg.rels(DOCUMENT).map_err(|e| e.to_string())?.clone();
        let names = rels
            .values()
            .map(|r| {
                let part = pkg.target(DOCUMENT, r);
                let bytes = part
                    .as_deref()
                    .filter(|_| r.type_ == IMAGE)
                    .and_then(|p| pkg.fingerprint(p));
                let to = match (bytes, part) {
                    (Some((size, crc)), _) => format!("{size}:{crc}"),
                    (None, Some(p)) => p,
                    (None, None) => r.target.clone(),
                };
                (r.id.clone(), format!("{}|{to}", r.type_))
            })
            .collect();
        let comments = notes_by_id(&mut pkg, COMMENTS, "comment")?;
        let footnotes = notes_by_id(&mut pkg, FOOTNOTES, "footnote")?;
        let endnotes = notes_by_id(&mut pkg, ENDNOTES, "endnote")?;
        let nums = list_ids(&mut pkg)?;
        let styles_part = pkg
            .target_of_type(DOCUMENT, STYLES)
            .map_err(|e| e.to_string())?;
        let mut styles = IndexMap::new();
        if let Some(part) = &styles_part {
            if let Some(xml) = pkg.text(part).map_err(|e| e.to_string())? {
                let mut doc = parse_xml_str(xml).map_err(|e| e.to_string())?;
                for node in std::mem::take(&mut doc.root.children) {
                    if let Node::Element(e) = node {
                        if is_w(&e, "style") {
                            if let Some(id) = w_attr(&e, "styleId") {
                                styles.insert(id, e);
                            }
                        }
                    }
                }
            }
        }
        Ok(Self {
            pkg,
            source,
            root,
            body,
            rels,
            names,
            comments,
            footnotes,
            endnotes,
            nums,
            styles,
            styles_part,
        })
    }
}

fn body_mut(root: &mut Element) -> Option<&mut Element> {
    root.children.iter_mut().find_map(|n| match n {
        Node::Element(e) if is_w(e, "body") => Some(e),
        _ => None,
    })
}

fn notes_by_id(
    pkg: &mut Package<'_>,
    rel_type: &str,
    local: &str,
) -> Result<HashMap<String, String>, String> {
    let mut out = HashMap::new();
    let Some(part) = pkg
        .target_of_type(DOCUMENT, rel_type)
        .map_err(|e| e.to_string())?
    else {
        return Ok(out);
    };
    let Some(xml) = pkg.text(&part).map_err(|e| e.to_string())? else {
        return Ok(out);
    };
    let doc = parse_xml_str(xml).map_err(|e| e.to_string())?;
    for e in elems(&doc.root) {
        if is_w(e, local) {
            if let Some(id) = w_attr(e, "id") {
                out.insert(id, canon(e));
            }
        }
    }
    Ok(out)
}

fn list_ids(pkg: &mut Package<'_>) -> Result<HashSet<String>, String> {
    let Some(part) = pkg
        .target_of_type(DOCUMENT, NUMBERING)
        .map_err(|e| e.to_string())?
    else {
        return Ok(HashSet::new());
    };
    let Some(xml) = pkg.text(&part).map_err(|e| e.to_string())? else {
        return Ok(HashSet::new());
    };
    let doc = parse_xml_str(xml).map_err(|e| e.to_string())?;
    Ok(elems(&doc.root)
        .filter(|e| is_w(e, "num"))
        .filter_map(|e| w_attr(e, "numId"))
        .collect())
}

/// Parts this side changed that the merge does not carry: web settings, custom XML and any other
/// part added or removed. The body, its relationships, styles, comments, notes, lists, settings,
/// theme, headers and footers (merged separately), pictures (carried with their paragraphs) and document properties
/// are left out.
fn other_part_changes(
    b: &mut Side<'_>,
    m: &mut Side<'_>,
    skip_parts: &[String],
) -> Result<Vec<Value>, String> {
    let rels_part = relationships_part_for(DOCUMENT);
    let mut names: Vec<String> = b.pkg.part_names().map(str::to_owned).collect();
    for n in m.pkg.part_names() {
        if !names.iter().any(|x| x == n) {
            names.push(n.to_owned());
        }
    }
    names.small_sort();
    let mut out = Vec::new();
    for name in names {
        let skip = name == DOCUMENT
            || name == rels_part
            || name == "[Content_Types].xml"
            || name.starts_with("docProps/")
            || name.starts_with("word/media/")
            || Some(&name) == b.styles_part.as_ref()
            || matches!(part_kind(&name).as_str(), "header" | "footer")
            || skip_parts.contains(&name);
        if skip {
            continue;
        }
        let bb = b.pkg.read(&name).map_err(|e| e.to_string())?;
        let mb = m.pkg.read(&name).map_err(|e| e.to_string())?;
        if bb == mb {
            continue;
        }
        if let (Some(x), Some(y)) = (&bb, &mb) {
            if same_xml(x, y) {
                continue;
            }
        }
        out.push(json!({ "part": name, "what": part_kind(&name) }));
    }
    Ok(out)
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

fn split_ext(part: &str) -> (&str, &str) {
    match part.rfind('.') {
        Some(dot) if dot > part.rfind('/').unwrap_or(0) => (&part[..dot], &part[dot..]),
        _ => (part, ""),
    }
}

fn same_part(a: &Option<Vec<u8>>, b: &Option<Vec<u8>>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x == y || same_xml(x, y),
        (None, None) => true,
        _ => false,
    }
}

/// Short text of a header or footer, for the report.
fn part_text(bytes: &Option<Vec<u8>>) -> Option<String> {
    let xml = std::str::from_utf8(bytes.as_ref()?).ok()?;
    let doc = parse_xml_str(xml).ok()?;
    Some(excerpt(&doc.root))
}

/// `word/header2.xml` → `header`.
fn part_kind(name: &str) -> String {
    let file = name.rsplit('/').next().unwrap_or(name);
    let stem = file.split('.').next().unwrap_or(file);
    let kind = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    if kind.is_empty() {
        "part".into()
    } else {
        kind.into()
    }
}

// ---------------------------------------------------------------- block identity

fn is_w(el: &Element, local: &str) -> bool {
    el.local == local && el.ns.as_deref() == Some(ns::W)
}

fn w_attr(el: &Element, local: &str) -> Option<String> {
    el.attrs
        .iter()
        .find(|a| a.local == local && a.ns.as_deref() == Some(ns::W))
        .map(|a| a.value.clone())
}

fn elems(el: &Element) -> impl Iterator<Item = &Element> {
    el.children.iter().filter_map(|n| match n {
        Node::Element(e) => Some(e),
        Node::Text(_) => None,
    })
}

fn take_elems(el: &mut Element) -> Vec<Element> {
    std::mem::take(&mut el.children)
        .into_iter()
        .filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
        .collect()
}

fn para_id(el: &Element) -> Option<String> {
    let v = el
        .attrs
        .iter()
        .find(|a| a.local == "paraId" && a.ns.as_deref() == Some(W14))?;
    parse_para_id(&v.value).map(format_para_id)
}

/// The first paragraph id inside `el`, depth first.
fn first_para_id(el: &Element) -> Option<String> {
    let mut stack: Vec<&Element> = vec![el];
    while let Some(e) = stack.pop() {
        if is_w(e, "p") {
            if let Some(id) = para_id(e) {
                return Some(id);
            }
        }
        let kids: Vec<&Element> = elems(e).collect();
        stack.extend(kids.into_iter().rev());
    }
    None
}

/// Drop a paragraph id used earlier in the body: a paragraph moved into a table on one side and
/// kept on the other is there twice, and an id names one paragraph.
fn unique_para_ids(el: &mut Element, seen: &mut HashSet<String>) {
    let mut stack = vec![el];
    while let Some(e) = stack.pop() {
        if let Some(id) = is_w(e, "p").then(|| para_id(e)).flatten() {
            if !seen.insert(id) {
                e.attrs
                    .retain(|a| !(a.local == "paraId" && a.ns.as_deref() == Some(W14)));
            }
        }
        stack.extend(e.children.iter_mut().rev().filter_map(|n| match n {
            Node::Element(c) => Some(c),
            Node::Text(_) => None,
        }));
    }
}

/// What identifies a block across copies: properties by name (there is one of each), paragraphs
/// by their own id, tables and content controls by the first paragraph id inside them.
fn block_id(el: &Element) -> Option<String> {
    if el.local.ends_with("Pr") {
        return Some(format!("pr:{}", el.local));
    }
    if is_w(el, "p") {
        return para_id(el).map(|id| format!("p:{id}"));
    }
    first_para_id(el).map(|id| format!("{}:{id}", el.local))
}

/// Attributes that change without the content changing: revision-session ids and Word's own
/// paragraph and text ids.
fn ignored_attr(a: &nitro_xml_opc::xml::Attr) -> bool {
    match a.ns.as_deref() {
        Some(ns::W) => a.local.starts_with("rsid"),
        Some(W14) => a.local == "paraId" || a.local == "textId",
        _ => false,
    }
}

/// A form of `el` that two copies share exactly when their content is the same.
fn canon(el: &Element) -> String {
    canon_named(el, &HashMap::new())
}

/// [`canon`] with relationship ids replaced by what they stand for.
fn canon_named(el: &Element, names: &HashMap<String, String>) -> String {
    let mut out = String::new();
    canon_into(el, names, &mut out);
    out
}

fn canon_into(el: &Element, names: &HashMap<String, String>, out: &mut String) {
    out.push('<');
    if let Some(ns) = &el.ns {
        out.push('{');
        out.push_str(ns);
        out.push('}');
    }
    out.push_str(&el.local);
    let mut attrs: Vec<&nitro_xml_opc::xml::Attr> =
        el.attrs.iter().filter(|a| !ignored_attr(a)).collect();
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
        let value = match a.ns.as_deref() {
            Some(ns::R) => names.get(&a.value).unwrap_or(&a.value),
            _ => &a.value,
        };
        out.push_str(&value.replace('"', "&quot;"));
        out.push('"');
    }
    out.push('>');
    let keep_space = matches!(el.local.as_str(), "t" | "delText" | "instrText");
    for child in &el.children {
        match child {
            Node::Text(s) => {
                if keep_space || !s.trim().is_empty() {
                    out.push_str(&s.replace('<', "&lt;"));
                }
            }
            Node::Element(e) => canon_into(e, names, out),
        }
    }
    out.push_str("</>");
}

/// Text of a block for the report, shortened.
fn excerpt(el: &Element) -> String {
    let text = el.text_content();
    let mut out: String = text.chars().take(EXCERPT).collect();
    if text.chars().count() > EXCERPT {
        out.push('…');
    }
    out
}

/// Pair each block of `o` with the block of `b` it came from: by id first, then by content
/// between the id matches, then in order where a gap holds as many blocks on each side.
fn match_blocks(b: &[&Element], bc: &[String], o: &[Element], oc: &[String]) -> Vec<Option<usize>> {
    let mut out = vec![None; o.len()];
    let mut used = vec![false; b.len()];
    let mut by_id: HashMap<String, usize> = HashMap::new();
    for (i, e) in b.iter().enumerate() {
        if let Some(id) = block_id(e) {
            by_id.entry(id).or_insert(i);
        }
    }
    for (j, e) in o.iter().enumerate() {
        if let Some(i) = block_id(e).and_then(|id| by_id.get(&id).copied()) {
            if !used[i] && b[i].local == e.local {
                used[i] = true;
                out[j] = Some(i);
            }
        }
    }
    // A block cut and pasted in Word comes back with a new id: the same text once on each side is
    // the same block, wherever it went.
    let bi: Vec<usize> = (0..b.len())
        .filter(|&i| !used[i] && has_text(b[i]))
        .collect();
    let oj: Vec<usize> = (0..o.len())
        .filter(|&j| out[j].is_none() && has_text(&o[j]))
        .collect();
    for (x, y) in once_each(&bi, &oj, bc, oc) {
        if b[bi[x]].local == o[oj[y]].local {
            out[oj[y]] = Some(bi[x]);
            used[bi[x]] = true;
        }
    }
    // Gaps between matches that keep their order.
    let pairs: Vec<(usize, usize)> = out
        .iter()
        .enumerate()
        .filter_map(|(j, m)| m.map(|i| (i, j)))
        .collect();
    let mut anchors: Vec<(usize, usize)> =
        longest_run(&pairs).into_iter().map(|k| pairs[k]).collect();
    anchors.push((b.len(), o.len()));
    let (mut bs, mut os) = (0usize, 0usize);
    for (ba, oa) in anchors {
        let bi: Vec<usize> = (bs..ba).filter(|&i| !used[i]).collect();
        let oj: Vec<usize> = (os..oa).filter(|&j| out[j].is_none()).collect();
        match_gap(&bi, &oj, b, bc, o, oc, &mut out, &mut used);
        bs = ba + 1;
        os = oa + 1;
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn match_gap(
    bi: &[usize],
    oj: &[usize],
    b: &[&Element],
    bc: &[String],
    o: &[Element],
    oc: &[String],
    out: &mut [Option<usize>],
    used: &mut [bool],
) {
    if bi.is_empty() || oj.is_empty() {
        return;
    }
    let same = |x: usize, y: usize| bc[bi[x]] == oc[oj[y]];
    // Equal blocks: the whole LCS when the gap is small; in a large gap, blocks that occur once
    // on each side (then the gaps between them again), or failing that the common ends.
    let small = bi.len() * oj.len() <= MAX_LCS_CELLS;
    let mut pairs = if small {
        lcs(bi.len(), oj.len(), &same)
    } else {
        unique_pairs(bi, oj, bc, oc)
    };
    if !small && pairs.is_empty() {
        let mut k = 0;
        while k < bi.len() && k < oj.len() && same(k, k) {
            pairs.push((k, k));
            k += 1;
        }
        let mut tail = Vec::new();
        let (mut x, mut y) = (bi.len(), oj.len());
        while x > k && y > k && same(x - 1, y - 1) {
            tail.push((x - 1, y - 1));
            x -= 1;
            y -= 1;
        }
        pairs.extend(tail.into_iter().rev());
    }
    let progress = !pairs.is_empty();
    pairs.push((bi.len(), oj.len()));
    let (mut px, mut py) = (0usize, 0usize);
    for (x, y) in pairs {
        let (sb, so) = (&bi[px..x], &oj[py..y]);
        if !small && progress && !sb.is_empty() && !so.is_empty() {
            match_gap(sb, so, b, bc, o, oc, out, used);
        } else if sb.len() == so.len() {
            // Unequal blocks between equal ones: edited in place when the counts agree.
            for (&i, &j) in sb.iter().zip(so) {
                if b[i].local == o[j].local {
                    out[j] = Some(i);
                    used[i] = true;
                }
            }
        }
        if x < bi.len() && y < oj.len() {
            out[oj[y]] = Some(bi[x]);
            used[bi[x]] = true;
        }
        px = x + 1;
        py = y + 1;
    }
}

fn has_text(el: &Element) -> bool {
    let mut stack = vec![el];
    while let Some(e) = stack.pop() {
        for n in &e.children {
            match n {
                Node::Text(s) if !s.trim().is_empty() => return true,
                Node::Element(c) => stack.push(c),
                Node::Text(_) => {}
            }
        }
    }
    false
}

/// Pairs of blocks whose content occurs exactly once on each side, kept in order.
fn unique_pairs(bi: &[usize], oj: &[usize], bc: &[String], oc: &[String]) -> Vec<(usize, usize)> {
    let pairs = once_each(bi, oj, bc, oc);
    longest_run(&pairs).into_iter().map(|k| pairs[k]).collect()
}

/// Pairs of blocks whose content occurs exactly once on each side.
fn once_each(bi: &[usize], oj: &[usize], bc: &[String], oc: &[String]) -> Vec<(usize, usize)> {
    let mut seen: HashMap<&str, (u32, usize, u32, usize)> = HashMap::new();
    for (x, &i) in bi.iter().enumerate() {
        let e = seen.entry(bc[i].as_str()).or_insert((0, 0, 0, 0));
        e.0 += 1;
        e.1 = x;
    }
    for (y, &j) in oj.iter().enumerate() {
        if let Some(e) = seen.get_mut(oc[j].as_str()) {
            e.2 += 1;
            e.3 = y;
        }
    }
    let mut pairs: Vec<(usize, usize)> = seen
        .values()
        .filter(|e| e.0 == 1 && e.2 == 1)
        .map(|e| (e.1, e.3))
        .collect();
    pairs.small_sort_by_key(|p| p.1);
    pairs
}

/// Longest common subsequence of two index ranges under `same`, as index pairs in order.
fn lcs(n: usize, m: usize, same: &dyn Fn(usize, usize) -> bool) -> Vec<(usize, usize)> {
    let w = m + 1;
    let mut dp = vec![0u32; (n + 1) * w];
    for x in (0..n).rev() {
        for y in (0..m).rev() {
            dp[x * w + y] = if same(x, y) {
                dp[(x + 1) * w + y + 1] + 1
            } else {
                dp[(x + 1) * w + y].max(dp[x * w + y + 1])
            };
        }
    }
    let (mut x, mut y) = (0, 0);
    let mut out = Vec::new();
    while x < n && y < m {
        if same(x, y) {
            out.push((x, y));
            x += 1;
            y += 1;
        } else if dp[(x + 1) * w + y] >= dp[x * w + y + 1] {
            x += 1;
        } else {
            y += 1;
        }
    }
    out
}

// ---------------------------------------------------------------- merge

struct Ctx<'a> {
    m: Side<'a>,
    t: Side<'a>,
    prefer: Prefer,
    report: Report,
    /// Something of this side's went into the stored copy.
    dirty: bool,
    new_rels: Vec<Relationship>,
    new_parts: Vec<(String, Vec<u8>, String)>,
    added_styles: Vec<String>,
    /// The stored styles part with this side's changes to existing styles in.
    styles_xml: Option<String>,
    /// [`Side::names`] of the copy both sides started from.
    base_names: HashMap<String, String>,
    next_rel: u32,
    notes: Notes,
    /// Comment and list ids of the copy both sides started from: anything else is new here.
    base_comments: HashSet<String>,
    base_nums: HashSet<String>,
    comments: CommentPlanner,
    lists: ListPlanner,
    /// Comment ids this side's body marks; a new comment it does not mark is a reply.
    mine_marked: HashSet<String>,
    base_footnotes: HashSet<String>,
    base_endnotes: HashSet<String>,
    footnotes: NotePlanner,
    endnotes: NotePlanner,
}

/// What a carried block refers to outside itself.
#[derive(Default)]
struct Refs {
    rels: Vec<String>,
    comments: Vec<String>,
    footnotes: Vec<String>,
    endnotes: Vec<String>,
    nums: Vec<String>,
    styles: Vec<String>,
}

fn collect_refs(el: &Element, refs: &mut Refs) {
    let mut stack = vec![el];
    while let Some(e) = stack.pop() {
        for a in &e.attrs {
            if a.ns.as_deref() == Some(ns::R) && !refs.rels.contains(&a.value) {
                refs.rels.push(a.value.clone());
            }
        }
        if e.ns.as_deref() == Some(ns::W) {
            let list = match e.local.as_str() {
                "commentReference" | "commentRangeStart" | "commentRangeEnd" => {
                    Some(&mut refs.comments)
                }
                "footnoteReference" => Some(&mut refs.footnotes),
                "endnoteReference" => Some(&mut refs.endnotes),
                _ => None,
            };
            if let (Some(list), Some(id)) = (list, w_attr(e, "id")) {
                list.push(id);
            }
            let val = match e.local.as_str() {
                "numId" => w_attr(e, "val").map(|v| (true, v)),
                "pStyle" | "rStyle" | "tblStyle" => w_attr(e, "val").map(|v| (false, v)),
                _ => None,
            };
            match val {
                Some((true, v)) => refs.nums.push(v),
                Some((false, v)) => refs.styles.push(v),
                None => {}
            }
        }
        stack.extend(elems(e));
    }
}

fn rewrite_rels(el: &mut Element, map: &HashMap<String, String>) {
    let mut stack = vec![el];
    while let Some(e) = stack.pop() {
        for a in &mut e.attrs {
            if a.ns.as_deref() == Some(ns::R) {
                if let Some(new) = map.get(&a.value) {
                    a.value = new.clone();
                }
            }
        }
        for n in &mut e.children {
            if let Node::Element(c) = n {
                stack.push(c);
            }
        }
    }
}

/// Point a carried block's comment markers and list references at the merged copy's ids.
fn rewrite_note_ids(
    el: &mut Element,
    comments: &IndexMap<String, String>,
    nums: &IndexMap<String, String>,
    footnotes: &IndexMap<String, String>,
    endnotes: &IndexMap<String, String>,
) {
    let mut stack = vec![el];
    while let Some(e) = stack.pop() {
        if e.ns.as_deref() == Some(ns::W) {
            let (map, key) = match e.local.as_str() {
                "commentReference" | "commentRangeStart" | "commentRangeEnd" => (comments, "id"),
                "numId" => (nums, "val"),
                "footnoteReference" => (footnotes, "id"),
                "endnoteReference" => (endnotes, "id"),
                _ => (comments, ""),
            };
            if !key.is_empty() {
                for a in &mut e.attrs {
                    if a.local == key && a.ns.as_deref() == Some(ns::W) {
                        if let Some(new) = map.get(&a.value) {
                            a.value = new.clone();
                        }
                    }
                }
            }
        }
        for n in &mut e.children {
            if let Node::Element(c) = n {
                stack.push(c);
            }
        }
    }
}

const COMMENT_MARKS: [&str; 3] = ["commentRangeStart", "commentRangeEnd", "commentReference"];

/// Which comment markers (range start, range end, reference) each comment id has.
fn comment_marks(el: &Element, out: &mut HashMap<String, [bool; 3]>) {
    let mut stack = vec![el];
    while let Some(e) = stack.pop() {
        if e.ns.as_deref() == Some(ns::W) {
            if let Some(k) = COMMENT_MARKS.iter().position(|l| *l == e.local) {
                if let Some(id) = w_attr(e, "id") {
                    out.entry(id).or_default()[k] = true;
                }
            }
        }
        stack.extend(elems(e));
    }
}

fn is_dropped_mark(e: &Element, all: &HashSet<String>, ranges: &HashSet<String>) -> bool {
    if e.ns.as_deref() != Some(ns::W) {
        return false;
    }
    let Some(k) = COMMENT_MARKS.iter().position(|l| *l == e.local) else {
        return false;
    };
    let id = w_attr(e, "id").unwrap_or_default();
    all.contains(&id) || (k < 2 && ranges.contains(&id))
}

/// Remove every marker of the `all` comments and the range markers of the `ranges` ones.
fn drop_comment_marks(el: &mut Element, all: &HashSet<String>, ranges: &HashSet<String>) {
    el.children.retain(|n| match n {
        Node::Element(c) => !is_dropped_mark(c, all, ranges),
        _ => true,
    });
    for n in &mut el.children {
        if let Node::Element(c) = n {
            drop_comment_marks(c, all, ranges);
        }
    }
}

/// Only w: elements and plain or w: attributes, so the style serializes with the w prefix.
fn w_only(el: &Element) -> bool {
    let mut stack = vec![el];
    while let Some(e) = stack.pop() {
        if e.ns.as_deref() != Some(ns::W) {
            return false;
        }
        if e.attrs
            .iter()
            .any(|a| a.ns.is_some() && a.ns.as_deref() != Some(ns::W))
        {
            return false;
        }
        stack.extend(elems(e));
    }
    true
}

/// Child element names, with each row's cell names, so tables line up cell for cell.
fn shape(el: &Element) -> String {
    let mut out = String::new();
    for c in elems(el) {
        out.push_str(&c.local);
        if is_w(c, "tr") {
            out.push('(');
            for cell in elems(c) {
                out.push_str(&cell.local);
                out.push(',');
            }
            out.push(')');
        }
        out.push(',');
    }
    out
}

struct Slot {
    el: Element,
    base: Option<usize>,
}

/// Base blocks each side moved: the ones outside the longest run that kept its order.
struct Moves {
    mine: HashSet<usize>,
    theirs: HashSet<usize>,
}

impl Moves {
    fn find(
        m2b: &[Option<usize>],
        t2b: &[Option<usize>],
        b2m: &[Option<usize>],
        b2t: &[Option<usize>],
    ) -> Self {
        // Blocks the other side still has decide first which ones count as moved: a block that is
        // gone there has no place to compare.
        let find = |s2b: &[Option<usize>], other: &[Option<usize>]| {
            let pairs: Vec<(usize, usize)> = s2b
                .iter()
                .enumerate()
                .filter_map(|(j, i)| i.map(|i| (i, j)))
                .collect();
            let shared: Vec<(usize, usize)> = pairs
                .iter()
                .copied()
                .filter(|(i, _)| other[*i].is_some())
                .collect();
            let mut moved: HashSet<usize> = shared.iter().map(|p| p.0).collect();
            for k in longest_run(&shared) {
                moved.remove(&shared[k].0);
            }
            let rest: Vec<(usize, usize)> = pairs
                .iter()
                .copied()
                .filter(|(i, _)| !moved.contains(i))
                .collect();
            let kept: HashSet<usize> = longest_run(&rest).into_iter().map(|k| rest[k].0).collect();
            for (i, _) in &rest {
                if !kept.contains(i) && other[*i].is_none() {
                    moved.insert(*i);
                }
            }
            moved
        };
        Self {
            mine: find(m2b, b2t),
            theirs: find(t2b, b2m),
        }
    }

    /// Whether base block `i`, moved on both sides, follows the same block in each.
    fn same_place(
        &self,
        i: usize,
        m2b: &[Option<usize>],
        t2b: &[Option<usize>],
        mj: usize,
        tj: Option<usize>,
    ) -> bool {
        let before = |s2b: &[Option<usize>], j: usize| {
            s2b[..j]
                .iter()
                .rev()
                .flatten()
                .copied()
                .find(|b| *b != i && !self.mine.contains(b) && !self.theirs.contains(b))
        };
        tj.is_some_and(|tj| before(m2b, mj) == before(t2b, tj))
    }
}

impl<'a> Ctx<'a> {
    fn new(
        m: Side<'a>,
        t: Side<'a>,
        notes: Notes,
        b: &Side<'_>,
        prefer: Prefer,
        report: Report,
    ) -> Self {
        let next_rel = t
            .rels
            .keys()
            .filter_map(|id| id.strip_prefix("rId").and_then(|n| n.parse::<u32>().ok()))
            .max()
            .map_or(1, |n| n + 1);
        Self {
            m,
            t,
            prefer,
            report,
            dirty: false,
            new_rels: Vec::new(),
            new_parts: Vec::new(),
            added_styles: Vec::new(),
            styles_xml: None,
            base_names: b.names.clone(),
            next_rel,
            base_comments: b.comments.keys().cloned().collect(),
            base_nums: b.nums.clone(),
            comments: CommentPlanner::new(&notes.m, &notes.t),
            lists: ListPlanner::new(&notes.b, &notes.m, &notes.t),
            base_footnotes: b.footnotes.keys().cloned().collect(),
            base_endnotes: b.endnotes.keys().cloned().collect(),
            footnotes: NotePlanner::new(
                NoteKind::Foot,
                notes.b.footnotes.as_ref(),
                notes.t.footnotes.as_ref(),
                notes.m.footnotes.as_ref(),
            ),
            endnotes: NotePlanner::new(
                NoteKind::End,
                notes.b.endnotes.as_ref(),
                notes.t.endnotes.as_ref(),
                notes.m.endnotes.as_ref(),
            ),
            notes,
            mine_marked: HashSet::new(),
        }
    }

    /// Merge one run of blocks (the body, or a table cell's content).
    fn merge_seq(&mut self, b: &[&Element], m: Vec<Element>, t: Vec<Element>) -> Vec<Element> {
        let bc: Vec<String> = b.iter().map(|e| canon_named(e, &self.base_names)).collect();
        let mc: Vec<String> = m.iter().map(|e| canon_named(e, &self.m.names)).collect();
        let tc: Vec<String> = t.iter().map(|e| canon_named(e, &self.t.names)).collect();
        let m2b = match_blocks(b, &bc, &m, &mc);
        let t2b = match_blocks(b, &bc, &t, &tc);
        let mut b2m = vec![None; b.len()];
        for (j, i) in m2b.iter().enumerate() {
            if let Some(i) = i {
                b2m[*i] = Some(j);
            }
        }
        let mut b2t = vec![None; b.len()];
        for (j, i) in t2b.iter().enumerate() {
            if let Some(i) = i {
                b2t[*i] = Some(j);
            }
        }
        let moves = Moves::find(&m2b, &t2b, &b2m, &b2t);

        let mut slots: Vec<Slot> = t
            .into_iter()
            .enumerate()
            .map(|(j, el)| Slot { el, base: t2b[j] })
            .collect();
        let slot_of: HashMap<usize, usize> = slots
            .iter()
            .enumerate()
            .filter_map(|(k, s)| s.base.map(|i| (i, k)))
            .collect();
        let mut mine: Vec<Option<Element>> = m.into_iter().map(Some).collect();
        let mut insert: Vec<bool> = m2b.iter().map(Option::is_none).collect();
        let mut remove: HashSet<usize> = HashSet::new();
        // This side's blocks (by their place here) that take the stored block with them.
        let mut moved: HashSet<usize> = HashSet::new();

        for i in 0..b.len() {
            if let (true, Some(mj)) = (moves.mine.contains(&i), b2m[i]) {
                let both = moves.theirs.contains(&i);
                if both && moves.same_place(i, &m2b, &t2b, mj, b2t[i]) {
                    // Moved to the same place there already.
                } else if both {
                    self.conflict(
                        "movedBothSides",
                        b[i],
                        mine[mj].as_ref(),
                        slot_of.get(&i).map(|&k| &slots[k].el),
                    );
                    if self.prefer == Prefer::Mine {
                        moved.insert(mj);
                    }
                } else if b2t[i].is_some() {
                    moved.insert(mj);
                } else if mc[mj] == bc[i] {
                    self.conflict("deletedThereMovedHere", b[i], mine[mj].as_ref(), None);
                    if self.prefer == Prefer::Mine {
                        insert[mj] = true;
                    }
                }
            }
            match (b2m[i], b2t[i]) {
                (Some(mj), Some(tj)) => {
                    if mc[mj] == bc[i] || mc[mj] == tc[tj] {
                        continue;
                    }
                    let k = slot_of[&i];
                    let Some(m_el) = mine[mj].take() else {
                        continue;
                    };
                    if tc[tj] == bc[i] {
                        self.place(&mut slots[k].el, m_el, "changed");
                        continue;
                    }
                    let tables =
                        is_w(b[i], "tbl") && is_w(&m_el, "tbl") && is_w(&slots[k].el, "tbl");
                    if tables && shape(b[i]) == shape(&m_el) && shape(b[i]) == shape(&slots[k].el) {
                        let t_el = std::mem::replace(
                            &mut slots[k].el,
                            Element {
                                ns: None,
                                local: String::new(),
                                attrs: Vec::new(),
                                children: Vec::new(),
                            },
                        );
                        slots[k].el = self.merge_container(b[i], m_el, t_el);
                        self.report.tables += 1;
                        continue;
                    }
                    self.conflict("changedBothSides", b[i], Some(&m_el), Some(&slots[k].el));
                    if self.prefer == Prefer::Mine {
                        self.place(&mut slots[k].el, m_el, "changed");
                    }
                }
                (Some(mj), None) => {
                    if mc[mj] != bc[i] {
                        self.conflict("deletedThereChangedHere", b[i], mine[mj].as_ref(), None);
                        if self.prefer == Prefer::Mine {
                            insert[mj] = true;
                        }
                    }
                }
                (None, Some(tj)) => {
                    let moved_there = moves.theirs.contains(&i);
                    let changed_there = tc[tj] != bc[i] || moved_there;
                    if changed_there {
                        let kind = if tc[tj] != bc[i] {
                            "deletedHereChangedThere"
                        } else {
                            "deletedHereMovedThere"
                        };
                        let k = slot_of[&i];
                        self.conflict(kind, b[i], None, Some(&slots[k].el));
                    }
                    if !changed_there || self.prefer == Prefer::Mine {
                        remove.insert(i);
                        self.report.deleted += 1;
                        self.dirty = true;
                    }
                }
                (None, None) => {}
            }
        }

        // This side's new and moved blocks go after the block they follow here.
        let mut front: Vec<Element> = Vec::new();
        let mut after: HashMap<usize, Vec<Element>> = HashMap::new();
        let mut cursor: Option<usize> = None;
        let mut slots: Vec<Option<Slot>> = slots.into_iter().map(Some).collect();
        for j in 0..mine.len() {
            let from = m2b[j].and_then(|i| slot_of.get(&i).copied());
            if let (true, Some(k)) = (moved.contains(&j), from) {
                if let Some(slot) = slots[k].take() {
                    self.report.moved += 1;
                    self.dirty = true;
                    match cursor {
                        Some(c) => after.entry(c).or_default().push(slot.el),
                        None => front.push(slot.el),
                    }
                }
            } else if insert[j] {
                if let Some(mut el) = mine[j].take() {
                    match self.carry(&mut el) {
                        Ok(()) => {
                            self.report.inserted += 1;
                            self.dirty = true;
                            match cursor {
                                Some(k) => after.entry(k).or_default().push(el),
                                None => front.push(el),
                            }
                        }
                        Err(why) => self.not_carried(&why, &el, "inserted"),
                    }
                }
            } else if from.is_some() {
                cursor = from;
            }
        }
        let mut out = front;
        for (k, slot) in slots.into_iter().enumerate() {
            if let Some(slot) = slot {
                if !slot.base.is_some_and(|i| remove.contains(&i)) {
                    out.push(slot.el);
                }
            }
            if let Some(list) = after.remove(&k) {
                out.extend(list);
            }
        }
        out
    }

    /// A table (or row) both sides changed, with the same rows and cells: merge child by child.
    fn merge_container(&mut self, b: &Element, mut m: Element, mut t: Element) -> Element {
        let bk: Vec<&Element> = elems(b).collect();
        let mk = take_elems(&mut m);
        let tk = take_elems(&mut t);
        let mut out = Vec::with_capacity(tk.len());
        for ((bx, mx), tx) in bk.into_iter().zip(mk).zip(tk) {
            let merged = if is_w(bx, "tr") {
                self.merge_container(bx, mx, tx)
            } else if is_w(bx, "tc") {
                self.merge_cell(bx, mx, tx)
            } else {
                self.pick(bx, mx, tx)
            };
            out.push(Node::Element(merged));
        }
        t.children = out;
        t
    }

    fn merge_cell(&mut self, b: &Element, mut m: Element, mut t: Element) -> Element {
        let bk: Vec<&Element> = elems(b).collect();
        let mk = take_elems(&mut m);
        let tk = take_elems(&mut t);
        t.children = self
            .merge_seq(&bk, mk, tk)
            .into_iter()
            .map(Node::Element)
            .collect();
        t
    }

    /// Three-way pick for a single element (table, row or cell properties).
    fn pick(&mut self, b: &Element, m: Element, mut t: Element) -> Element {
        let (bc, mc, tc) = (
            canon_named(b, &self.base_names),
            canon_named(&m, &self.m.names),
            canon_named(&t, &self.t.names),
        );
        if mc == bc || mc == tc {
            return t;
        }
        if tc != bc {
            self.conflict("changedBothSides", b, Some(&m), Some(&t));
            if self.prefer == Prefer::Theirs {
                return t;
            }
        }
        self.place(&mut t, m, "changed");
        t
    }

    /// Put this side's block in place of `target`, or report why it stays as stored.
    fn place(&mut self, target: &mut Element, mut el: Element, what: &str) {
        match self.carry(&mut el) {
            Ok(()) => {
                *target = el;
                self.report.changed += 1;
                self.dirty = true;
            }
            Err(why) => self.not_carried(&why, &el, what),
        }
    }

    fn not_carried(&mut self, why: &str, el: &Element, what: &str) {
        self.report.unmerged(json!({
            "what": why,
            "block": what,
            "paraId": first_para_id(el),
            "text": excerpt(el),
        }));
    }

    fn conflict(&mut self, kind: &str, b: &Element, m: Option<&Element>, t: Option<&Element>) {
        self.report.conflict(json!({
            "kind": kind,
            "block": b.local,
            "paraId": first_para_id(b),
            "base": excerpt(b),
            "mine": m.map(excerpt),
            "theirs": t.map(excerpt),
            "kept": self.prefer.label(),
        }));
    }

    /// Make a block of this side's valid in the stored copy: every comment, note and list it
    /// refers to must be there in the same form; links and pictures are added; styles it uses
    /// that only this side has are added. On error nothing changes.
    fn carry(&mut self, el: &mut Element) -> Result<(), String> {
        let mut refs = Refs::default();
        collect_refs(el, &mut refs);
        // Comments: one both started with must still be in the stored copy (edits to its text
        // merge with the comment parts); one added here must copy over as it is.
        let mut new_comments: Vec<String> = Vec::new();
        for id in &refs.comments {
            if self.base_comments.contains(id) {
                if !self.t.comments.contains_key(id) {
                    return Err("comment".into());
                }
            } else if !self.comments.map.contains_key(id) && !new_comments.contains(id) {
                if !self.comments.check(&self.notes.m, &self.notes.t, id) {
                    return Err("comment".into());
                }
                new_comments.push(id.clone());
            }
        }
        // Notes: one both started with must still be in the stored copy (edits to its text merge
        // with the notes part); one added here must copy over as it is.
        let mut new_notes: [Vec<String>; 2] = [Vec::new(), Vec::new()];
        for (k, ids) in [&refs.footnotes, &refs.endnotes].into_iter().enumerate() {
            let (base, theirs, planner, mp, tp) = if k == 0 {
                (
                    &self.base_footnotes,
                    &self.t.footnotes,
                    &self.footnotes,
                    self.notes.m.footnotes.as_ref(),
                    self.notes.t.footnotes.as_ref(),
                )
            } else {
                (
                    &self.base_endnotes,
                    &self.t.endnotes,
                    &self.endnotes,
                    self.notes.m.endnotes.as_ref(),
                    self.notes.t.endnotes.as_ref(),
                )
            };
            for id in ids {
                if base.contains(id) {
                    if !theirs.contains_key(id) {
                        return Err(planner.kind.local().into());
                    }
                } else if !planner.map.contains_key(id) && !new_notes[k].contains(id) {
                    if !planner.check(mp, tp, id) {
                        return Err(planner.kind.local().into());
                    }
                    new_notes[k].push(id.clone());
                }
            }
        }
        let mut new_nums: Vec<String> = Vec::new();
        for id in &refs.nums {
            if !self.list_ok(id, &mut new_nums) {
                return Err("numbering".into());
            }
        }
        let mut styles = Vec::new();
        for s in &refs.styles {
            if self.t.styles.contains_key(s) || self.added_styles.contains(s) || styles.contains(s)
            {
                continue;
            }
            match self.m.styles.get(s) {
                Some(st) if w_only(st) && self.style_lists_ok(st, &mut new_nums) => {
                    styles.push(s.clone())
                }
                _ => self
                    .report
                    .warn(format!("style {s} is not in the stored copy")),
            }
        }
        let mut plan_rels: Vec<Relationship> = Vec::new();
        let mut plan_parts: Vec<(String, Vec<u8>, String)> = Vec::new();
        let mut map = HashMap::new();
        for id in &refs.rels {
            let new = self.resolve_rel(id, &mut plan_rels, &mut plan_parts)?;
            if &new != id {
                map.insert(id.clone(), new);
            }
        }
        self.report.relationships += plan_rels.len();
        self.new_rels.extend(plan_rels);
        self.new_parts.extend(plan_parts);
        self.added_styles.extend(styles);
        if !map.is_empty() {
            rewrite_rels(el, &map);
        }
        for id in new_comments {
            self.comments.assign(&id);
        }
        for id in new_nums {
            self.lists.assign(&self.notes.m, &self.notes.t, &id);
        }
        let [new_foot, new_end] = new_notes;
        for id in new_foot {
            self.footnotes.assign(&id);
        }
        for id in new_end {
            self.endnotes.assign(&id);
        }
        rewrite_note_ids(
            el,
            &self.comments.map,
            &self.lists.map,
            &self.footnotes.map,
            &self.endnotes.map,
        );
        Ok(())
    }

    /// Whether list `id` (a `w:numId` value) holds in the stored copy: one both started with must
    /// still be there; one added here must copy over (it is added to `new`).
    fn list_ok(&self, id: &String, new: &mut Vec<String>) -> bool {
        if id == "0" || self.lists.map.contains_key(id) || new.contains(id) {
            return true;
        }
        if self.base_nums.contains(id) {
            return self.t.nums.contains(id);
        }
        if self.lists.check(&self.notes.m, &self.notes.t, id) {
            new.push(id.clone());
            true
        } else {
            false
        }
    }

    /// Lists a style added here refers to (a list style, a numbered heading).
    fn style_lists_ok(&self, st: &Element, new: &mut Vec<String>) -> bool {
        let mut refs = Refs::default();
        collect_refs(st, &mut refs);
        let before = new.len();
        let ok = refs.nums.iter().all(|id| self.list_ok(id, new));
        if !ok {
            new.truncate(before);
        }
        ok
    }

    /// Comment and list parts, once the body is merged: comments added here that are still
    /// anchored, edits and deletions of existing comments, and lists added here.
    fn merge_notes(&mut self, body: &mut Vec<Element>, b: &Side<'_>) -> Vec<PartOut> {
        // A comment added here needs its reference in the merged body (a paragraph holding only
        // its start can be carried while the one with the reference lost a conflict).
        let mut marks: HashMap<String, [bool; 3]> = HashMap::new();
        for el in body.iter() {
            comment_marks(el, &mut marks);
        }
        let mut added: Vec<(String, String)> = Vec::new();
        let mut drop_all: HashSet<String> = HashSet::new();
        let mut drop_ranges: HashSet<String> = HashSet::new();
        for (mine_id, new_id) in &self.comments.map {
            let [start, end, reference] = marks.get(new_id).copied().unwrap_or_default();
            if !reference {
                if start || end {
                    drop_all.insert(new_id.clone());
                    self.report.unmerged(
                        json!({ "what": "comment", "comment": mine_id, "change": "added" }),
                    );
                }
                continue;
            }
            if start != end {
                drop_ranges.insert(new_id.clone());
            }
            added.push((mine_id.clone(), new_id.clone()));
        }
        if !drop_all.is_empty() || !drop_ranges.is_empty() {
            body.retain(|el| !is_dropped_mark(el, &drop_all, &drop_ranges));
            for el in body.iter_mut() {
                drop_comment_marks(el, &drop_all, &drop_ranges);
            }
            marks.retain(|id, _| !drop_all.contains(id));
        }
        let mut referenced: HashSet<String> = marks.into_keys().collect();
        self.carry_replies(&mut added, &mut referenced);
        let mut out = NotesOut::default();
        merge_comments(
            &self.notes.b,
            &self.notes.m,
            &self.notes.t,
            &CommentCanon {
                base: &b.comments,
                mine: &self.m.comments,
                theirs: &self.t.comments,
            },
            &added,
            &referenced,
            self.prefer == Prefer::Mine,
            &mut out,
        );
        let numbering = self.lists.merge_changed(
            &self.notes.b,
            &self.notes.m,
            &self.notes.t,
            self.prefer == Prefer::Mine,
            &mut out,
        );
        self.lists
            .write(&self.notes.m, &self.notes.t, numbering, &mut out);
        let mut refs = Refs::default();
        for el in body.iter() {
            collect_refs(el, &mut refs);
        }
        for kind in [NoteKind::Foot, NoteKind::End] {
            let (ids, planner) = match kind {
                NoteKind::Foot => (&refs.footnotes, &self.footnotes),
                NoteKind::End => (&refs.endnotes, &self.endnotes),
            };
            let referenced: HashSet<String> = ids.iter().cloned().collect();
            fn pick(p: &NoteParts, kind: NoteKind) -> Option<&XmlPart> {
                match kind {
                    NoteKind::Foot => p.footnotes.as_ref(),
                    NoteKind::End => p.endnotes.as_ref(),
                }
            }
            let inp = NoteInputs {
                b: pick(&self.notes.b, kind),
                m: pick(&self.notes.m, kind),
                t: pick(&self.notes.t, kind),
                bc: match kind {
                    NoteKind::Foot => &b.footnotes,
                    NoteKind::End => &b.endnotes,
                },
                mc: match kind {
                    NoteKind::Foot => &self.m.footnotes,
                    NoteKind::End => &self.m.endnotes,
                },
                tc: match kind {
                    NoteKind::Foot => &self.t.footnotes,
                    NoteKind::End => &self.t.endnotes,
                },
            };
            let done = merge_note_part(&inp, planner, &referenced, self.prefer == Prefer::Mine);
            out.conflicts.extend(done.conflicts);
            out.unmerged.extend(done.unmerged);
            self.report.notes += done.added + done.changed + done.deleted;
            out.parts.extend(done.part);
        }
        for c in std::mem::take(&mut out.conflicts) {
            self.report.conflict(c);
        }
        for u in std::mem::take(&mut out.unmerged) {
            self.report.unmerged(u);
        }
        self.report.comments_added += out.added;
        self.report.comments_changed += out.changed;
        self.report.comments_deleted += out.deleted;
        self.report.lists += out.lists;
        self.report.lists_changed += out.lists_changed;
        out.parts
    }

    /// Replies added here with no marker in the body (as this editor and agents add them) go in
    /// with their thread: when the comment they answer is carried, or is one the stored copy still
    /// has and points at. Others are reported.
    fn carry_replies(
        &mut self,
        added: &mut Vec<(String, String)>,
        referenced: &mut HashSet<String>,
    ) {
        let parents = reply_parents(&self.notes.m);
        let candidates: Vec<String> = self
            .comments
            .ids()
            .filter(|id| {
                !self.base_comments.contains(*id)
                    && !self.mine_marked.contains(*id)
                    && !self.comments.map.contains_key(*id)
            })
            .cloned()
            .collect();
        let mut pending: Vec<String> = candidates
            .iter()
            .filter(|id| parents.contains_key(*id))
            .cloned()
            .collect();
        loop {
            let mut progressed = false;
            pending.retain(|id| {
                let parent = &parents[id];
                let in_thread = added.iter().any(|(m, _)| m == parent)
                    || (self.base_comments.contains(parent)
                        && self.t.comments.contains_key(parent)
                        && referenced.contains(parent));
                if !in_thread {
                    return true;
                }
                if self.comments.check(&self.notes.m, &self.notes.t, id) {
                    let nid = self.comments.assign(id);
                    referenced.insert(nid.clone());
                    added.push((id.clone(), nid));
                } else {
                    self.report
                        .unmerged(json!({ "what": "comment", "comment": id, "change": "added" }));
                }
                progressed = true;
                false
            });
            if !progressed {
                break;
            }
        }
        for id in pending {
            self.report
                .unmerged(json!({ "what": "comment", "comment": id, "change": "added" }));
        }
    }

    /// The stored copy's relationship id for this side's relationship `id`, adding it (and an
    /// image part) when needed.
    fn resolve_rel(
        &mut self,
        id: &str,
        plan_rels: &mut Vec<Relationship>,
        plan_parts: &mut Vec<(String, Vec<u8>, String)>,
    ) -> Result<String, String> {
        let Some(mr) = self.m.rels.get(id).cloned() else {
            return Err("relationship".into());
        };
        let same =
            |r: &Relationship| r.type_ == mr.type_ && r.target == mr.target && r.mode == mr.mode;
        // A picture is only the same when its bytes are: the target name alone can be reused for
        // a different image.
        let picture = mr.type_ == IMAGE && mr.mode == RelMode::Internal;
        let same_bytes = !picture || {
            let part = self.m.pkg.target(DOCUMENT, &mr);
            match part {
                Some(part) => {
                    let mine = self.m.pkg.read(&part).map_err(|e| e.to_string())?;
                    let theirs = self.t.pkg.read(&part).map_err(|e| e.to_string())?;
                    mine.is_some() && mine == theirs
                }
                None => false,
            }
        };
        if same_bytes {
            if self.t.rels.get(id).is_some_and(same) {
                return Ok(id.to_owned());
            }
            if let Some(r) = self.t.rels.values().find(|r| same(r)) {
                return Ok(r.id.clone());
            }
        }
        if let Some(r) = self
            .new_rels
            .iter()
            .chain(plan_rels.iter())
            .find(|r| !picture && same(r))
        {
            return Ok(r.id.clone());
        }
        let short = mr.type_.rsplit('/').next().unwrap_or("").to_owned();
        if mr.mode == RelMode::External {
            if mr.type_ != HYPERLINK {
                return Err(format!("relationship:{short}"));
            }
            let nid = self.fresh_rel();
            plan_rels.push(Relationship {
                id: nid.clone(),
                ..mr
            });
            return Ok(nid);
        }
        if mr.type_ == HEADER || mr.type_ == FOOTER {
            // A header or footer added here (a section this side gave one): copied whole, under a
            // name the stored copy does not use.
            let src = self
                .m
                .pkg
                .target(DOCUMENT, &mr)
                .ok_or(format!("relationship:{short}"))?;
            let (stem, ext) = split_ext(&src);
            let root = stem
                .trim_end_matches(|c: char| c.is_ascii_digit())
                .to_owned();
            let mut name = src.clone();
            let mut n = 1;
            while self.t.pkg.has(&name)
                || self
                    .new_parts
                    .iter()
                    .chain(plan_parts.iter())
                    .any(|(p, _, _)| *p == name)
            {
                name = format!("{root}{n}{ext}");
                n += 1;
            }
            self.copy_part(&src, &name, plan_parts)?;
            let target = name
                .strip_prefix("word/")
                .ok_or(format!("relationship:{short}"))?
                .to_owned();
            let nid = self.fresh_rel();
            plan_rels.push(Relationship {
                id: nid.clone(),
                target,
                ..mr
            });
            return Ok(nid);
        }
        if mr.type_ != IMAGE {
            return Err(format!("relationship:{short}"));
        }
        let part = self
            .m
            .pkg
            .target(DOCUMENT, &mr)
            .ok_or("relationship:image")?;
        let name = self.place_media(&part, plan_parts)?;
        let target = name
            .strip_prefix("word/")
            .ok_or("relationship:image")?
            .to_owned();
        if let Some(r) = self
            .new_rels
            .iter()
            .chain(plan_rels.iter())
            .find(|r| r.type_ == IMAGE && r.target == target)
        {
            return Ok(r.id.clone());
        }
        let nid = self.fresh_rel();
        plan_rels.push(Relationship {
            id: nid.clone(),
            type_: IMAGE.to_owned(),
            target,
            mode: RelMode::Internal,
        });
        Ok(nid)
    }

    /// This side's picture `part` in the merged copy: its name there (renamed when the stored
    /// copy holds other bytes under it), planned for writing when the stored copy lacks it.
    fn place_media(
        &mut self,
        part: &str,
        plan_parts: &mut Vec<(String, Vec<u8>, String)>,
    ) -> Result<String, String> {
        let bytes = self
            .m
            .pkg
            .read(part)
            .map_err(|e| e.to_string())?
            .ok_or("relationship:image")?;
        let ct = self
            .m
            .pkg
            .content_type(part)
            .ok_or("relationship:image")?
            .to_owned();
        let (stem, ext) = split_ext(part);
        let mut name = part.to_owned();
        let mut n = 1;
        loop {
            let planned = self
                .new_parts
                .iter()
                .chain(plan_parts.iter())
                .find(|(p, _, _)| *p == name)
                .map(|(_, b, _)| b.clone());
            let existing = match planned {
                Some(b) => Some(b),
                None => self.t.pkg.read(&name).map_err(|e| e.to_string())?,
            };
            match existing {
                Some(b) if b == bytes => break,
                Some(_) => {
                    name = format!("{stem}-{n}{ext}");
                    n += 1;
                }
                None => {
                    plan_parts.push((name.clone(), bytes, ct));
                    break;
                }
            }
        }
        Ok(name)
    }

    /// Copy this side's header or footer `src` to `dst` in the merged copy, with its own
    /// relationships: pictures (copied) and web links. Anything else refuses the copy.
    fn copy_part(
        &mut self,
        src: &str,
        dst: &str,
        plan_parts: &mut Vec<(String, Vec<u8>, String)>,
    ) -> Result<(), String> {
        let bytes = self
            .m
            .pkg
            .read(src)
            .map_err(|e| e.to_string())?
            .ok_or("missing")?;
        let ct = self
            .m
            .pkg
            .content_type(src)
            .ok_or("content type")?
            .to_owned();
        let rels = self.m.pkg.rels(src).map_err(|e| e.to_string())?.clone();
        let dir = dst.rfind('/').map_or("", |i| &dst[..=i]).to_owned();
        let mut out: IndexMap<String, Relationship> = IndexMap::new();
        for (id, r) in rels {
            let short = r.type_.rsplit('/').next().unwrap_or("").to_owned();
            if r.mode == RelMode::External {
                if r.type_ != HYPERLINK {
                    return Err(format!("relationship:{short}"));
                }
                out.insert(id, r);
                continue;
            }
            if r.type_ != IMAGE {
                return Err(format!("relationship:{short}"));
            }
            let media = self.m.pkg.target(src, &r).ok_or("relationship:image")?;
            let name = self.place_media(&media, plan_parts)?;
            let target = name
                .strip_prefix(&dir)
                .ok_or("relationship:image")?
                .to_owned();
            out.insert(id, Relationship { target, ..r });
        }
        plan_parts.push((dst.to_owned(), bytes, ct));
        let rels_name = relationships_part_for(dst);
        if !out.is_empty() || self.t.pkg.has(&rels_name) {
            plan_parts.push((rels_name, rels_xml(&out).into_bytes(), CT_RELS.to_owned()));
        }
        Ok(())
    }

    /// Headers and footers both copies started with: one changed only here is taken whole; one
    /// both sides changed is a conflict the preferred side wins. New ones arrive with the
    /// section that points at them (`resolve_rel`).
    fn merge_headers(&mut self, b: &mut Side<'_>) -> Result<(), String> {
        let mut parts: Vec<String> = Vec::new();
        let rels: Vec<Relationship> = b.rels.values().cloned().collect();
        for r in rels {
            if (r.type_ == HEADER || r.type_ == FOOTER) && r.mode == RelMode::Internal {
                if let Some(p) = b.pkg.target(DOCUMENT, &r) {
                    if !parts.contains(&p) {
                        parts.push(p);
                    }
                }
            }
        }
        for part in parts {
            let rels_name = relationships_part_for(&part);
            let read = |pkg: &mut Package<'_>, n: &str| pkg.read(n).map_err(|e| e.to_string());
            let (bb, br) = (read(&mut b.pkg, &part)?, read(&mut b.pkg, &rels_name)?);
            let (mb, mr) = (
                read(&mut self.m.pkg, &part)?,
                read(&mut self.m.pkg, &rels_name)?,
            );
            let (tb, tr) = (
                read(&mut self.t.pkg, &part)?,
                read(&mut self.t.pkg, &rels_name)?,
            );
            if mb.is_none() || (same_part(&bb, &mb) && br == mr) {
                continue;
            }
            let kind = part_kind(&part);
            if tb.is_none() {
                self.report.unmerged(json!({
                    "what": kind, "part": part, "change": "edited",
                    "reason": "deleted in the stored copy",
                }));
                continue;
            }
            if !(same_part(&bb, &tb) && br == tr) {
                if same_part(&mb, &tb) && mr == tr {
                    continue;
                }
                self.report.conflict(json!({
                    "kind": format!("{kind}ChangedBothSides"),
                    "part": part,
                    "base": part_text(&bb),
                    "mine": part_text(&mb),
                    "theirs": part_text(&tb),
                    "kept": self.prefer.label(),
                }));
                if self.prefer == Prefer::Theirs {
                    continue;
                }
            }
            let mut plan = Vec::new();
            match self.copy_part(&part, &part, &mut plan) {
                Ok(()) => {
                    self.new_parts.extend(plan);
                    self.dirty = true;
                }
                Err(why) => self.report.unmerged(json!({
                    "what": kind, "part": part, "change": "edited", "reason": why,
                })),
            }
        }
        Ok(())
    }

    fn fresh_rel(&mut self) -> String {
        loop {
            let id = format!("rId{}", self.next_rel);
            self.next_rel += 1;
            if !self.t.rels.contains_key(&id) {
                return id;
            }
        }
    }

    /// The page color (`w:background`), which sits beside the body.
    fn merge_background(&mut self, b: &Side<'_>) {
        let of = |root: &Element| elems(root).find(|e| is_w(e, "background")).cloned();
        let (bg, mg, tg) = (of(&b.root), of(&self.m.root), of(&self.t.root));
        let c = |e: &Option<Element>| e.as_ref().map(canon);
        if c(&mg) == c(&bg) || c(&mg) == c(&tg) {
            return;
        }
        if c(&tg) != c(&bg) {
            let color = |e: &Option<Element>| e.as_ref().and_then(|e| w_attr(e, "color"));
            self.report.conflict(json!({
                "kind": "settingsChangedBothSides",
                "settings": ["background"],
                "base": color(&bg),
                "mine": color(&mg),
                "theirs": color(&tg),
                "kept": self.prefer.label(),
            }));
            if self.prefer == Prefer::Theirs {
                return;
            }
        }
        let mut refs = Refs::default();
        if let Some(e) = &mg {
            collect_refs(e, &mut refs);
        }
        if !refs.rels.is_empty() {
            self.report
                .unmerged(json!({ "what": "background", "reason": "relationship" }));
            return;
        }
        let root = &mut self.t.root;
        root.children
            .retain(|n| !matches!(n, Node::Element(e) if is_w(e, "background")));
        if let Some(e) = mg {
            root.children.insert(0, Node::Element(e));
        }
        self.report.parts += 1;
        self.dirty = true;
    }

    /// Conflicts and refusals of one part for the report; how many things went in.
    fn note(
        &mut self,
        done: &Outcome,
        (kind, what): (&str, &str),
        name: crate::merge3_parts::Name<'_>,
    ) -> usize {
        let (mut conflicts, mut unmerged) = (Vec::new(), Vec::new());
        let kept = self.prefer.label();
        let n = report(done, kind, what, kept, name, &mut conflicts, &mut unmerged);
        for c in conflicts {
            self.report.conflict(c);
        }
        for u in unmerged {
            self.report.unmerged(u);
        }
        n
    }

    /// A part beside the document that all copies have one of (settings, theme, fonts), merged
    /// setting by setting.
    fn merge_part(
        &mut self,
        b: &mut Side<'_>,
        type_: &str,
        what: &str,
        rules: &dyn Rules,
    ) -> Result<(), String> {
        fn get(pkg: &mut Package<'_>, type_: &str) -> Result<Option<(String, String)>, String> {
            let Some(part) = pkg
                .target_of_type(DOCUMENT, type_)
                .map_err(|e| e.to_string())?
            else {
                return Ok(None);
            };
            let xml = pkg.text(&part).map_err(|e| e.to_string())?;
            Ok(xml.map(|x| (part.clone(), x.to_owned())))
        }
        let bp = get(&mut b.pkg, type_)?;
        let Some((m_part, mx)) = get(&mut self.m.pkg, type_)? else {
            return Ok(());
        };
        if bp.as_ref().is_some_and(|(_, bx)| *bx == mx) {
            return Ok(());
        }
        let Some((part, tx)) = get(&mut self.t.pkg, type_)? else {
            // Neither had one, and this side's stands on its own: it goes in as it is.
            let alone = bp.is_none()
                && self
                    .m
                    .pkg
                    .rels(&m_part)
                    .map_err(|e| e.to_string())?
                    .is_empty()
                && !self.t.pkg.has(&m_part);
            let ct = self.m.pkg.content_type(&m_part).map(str::to_owned);
            match (alone, ct, m_part.strip_prefix("word/")) {
                (true, Some(ct), Some(target)) => {
                    let id = self.fresh_rel();
                    self.new_rels.push(Relationship {
                        id,
                        type_: type_.to_owned(),
                        target: target.to_owned(),
                        mode: RelMode::Internal,
                    });
                    self.new_parts.push((m_part, mx.into_bytes(), ct));
                    self.report.parts += 1;
                    self.dirty = true;
                }
                _ => self
                    .report
                    .unmerged(json!({ "what": what, "part": m_part })),
            }
            return Ok(());
        };
        // A part base lacked: compare against an empty one.
        let bx = match bp {
            Some((_, bx)) => bx,
            None => {
                let root = parse_xml_str(&mx).map_err(|e| e.to_string())?.root;
                let ns = root.ns.as_deref().unwrap_or_default();
                format!("<x:{0} xmlns:x=\"{ns}\"/>", root.local)
            }
        };
        let mine = self.prefer == Prefer::Mine;
        let (xml, mut done) = match merge_part(&bx, &mx, &tx, rules, mine, &mut NoRels) {
            Ok(x) => x,
            Err(why) => {
                self.report
                    .unmerged(json!({ "what": what, "part": m_part, "reason": why }));
                return Ok(());
            }
        };
        // Each entry is the thing itself, so its key goes with the settings.
        for c in &mut done.clashes {
            c.path.insert(0, String::new());
        }
        for c in &mut done.refused {
            c.path.insert(0, String::new());
        }
        if type_ != FONT_TABLE {
            let kind = format!("{what}ChangedBothSides");
            self.note(&done, (&kind, what), &|_| vec![("part", json!(part))]);
        }
        if let Some(xml) = xml {
            let ct = self
                .t
                .pkg
                .content_type(&part)
                .unwrap_or_default()
                .to_owned();
            self.new_parts.push((part, xml.into_bytes(), ct));
            self.report.parts += usize::from(type_ != FONT_TABLE);
            self.dirty = true;
        }
        Ok(())
    }

    /// Existing styles this side changed merge setting by setting. Styles this side added and the
    /// stored copy lacks are added even when no carried block uses them yet.
    fn merge_styles(&mut self, b: &mut Side<'_>) -> Result<(), String> {
        let text = |s: &mut Side<'_>| -> Result<Option<String>, String> {
            let Some(part) = s.styles_part.clone() else {
                return Ok(None);
            };
            let xml = s.pkg.text(&part).map_err(|e| e.to_string())?;
            Ok(xml.map(str::to_owned))
        };
        let (bx, mx, tx) = (text(b)?, text(&mut self.m)?, text(&mut self.t)?);
        if let (Some(bx), Some(mx)) = (bx, mx) {
            if bx != mx {
                self.merge_changed_styles(&bx, &mx, tx.as_deref());
            }
        }
        for id in b.styles.keys() {
            if !self.m.styles.contains_key(id) && self.t.styles.contains_key(id) {
                self.report
                    .unmerged(json!({ "what": "style", "style": id, "change": "deleted" }));
            }
        }
        let ids: Vec<String> = self.m.styles.keys().cloned().collect();
        for id in ids {
            let Some(st) = self.m.styles.get(&id) else {
                continue;
            };
            if !b.styles.contains_key(&id)
                && !self.t.styles.contains_key(&id)
                && !self.added_styles.contains(&id)
            {
                let mut nums = Vec::new();
                if w_only(st) && self.style_lists_ok(st, &mut nums) {
                    for n in nums {
                        self.lists.assign(&self.notes.m, &self.notes.t, &n);
                    }
                    self.added_styles.push(id);
                } else {
                    self.report
                        .unmerged(json!({ "what": "style", "style": id }));
                }
            }
        }
        if !self.added_styles.is_empty() {
            self.dirty = true;
        }
        Ok(())
    }

    fn merge_changed_styles(&mut self, bx: &str, mx: &str, tx: Option<&str>) {
        let Some(tx) = tx else {
            self.report
                .unmerged(json!({ "what": "styles", "reason": "missing" }));
            return;
        };
        /// A style's list: one added here gets its id in the stored copy.
        struct Styles<'c, 'a>(&'c mut Ctx<'a>);
        impl Carry for Styles<'_, '_> {
            fn value(&mut self, el: &Element, a: &Attr) -> Result<Option<String>, String> {
                if a.ns.as_deref() == Some(ns::R) {
                    return Err("relationship".into());
                }
                if !is_w(el, "numId") {
                    return Ok(None);
                }
                let mut new = Vec::new();
                if !self.0.list_ok(&a.value, &mut new) {
                    return Err("numbering".into());
                }
                for id in new {
                    self.0.lists.assign(&self.0.notes.m, &self.0.notes.t, &id);
                }
                Ok(self.0.lists.map.get(&a.value).cloned())
            }
        }
        let mine = self.prefer == Prefer::Mine;
        let rules = WordRules::default();
        let (xml, done) = match merge_part(bx, mx, tx, &rules, mine, &mut Styles(self)) {
            Ok(x) => x,
            Err(why) => {
                self.report
                    .unmerged(json!({ "what": "styles", "reason": why }));
                return;
            }
        };
        let names: HashMap<String, Option<String>> = self
            .m
            .styles
            .iter()
            .chain(self.t.styles.iter())
            .map(|(id, st)| {
                let name = elems(st)
                    .find(|e| is_w(e, "name"))
                    .and_then(|e| w_attr(e, "val"));
                (id.clone(), name)
            })
            .collect();
        let n = self.note(&done, ("styleChangedBothSides", "style"), &|key| {
            let id = key.strip_prefix("style:").unwrap_or(key);
            vec![
                ("style", json!(id)),
                ("name", json!(names.get(id).cloned().flatten())),
            ]
        });
        self.report.styles_changed += n;
        if xml.is_some() {
            self.styles_xml = xml;
            self.dirty = true;
        }
    }

    fn write(
        &mut self,
        theirs: &[u8],
        body: Vec<Element>,
        parts: Vec<PartOut>,
    ) -> Result<Vec<u8>, String> {
        let mut writer = PackageWriter::open(theirs).map_err(|e| e.to_string())?;
        for part in parts {
            match part.create {
                None => writer.replace(&part.name, part.xml.into_bytes()),
                Some((type_, target, ct)) => {
                    if self.t.pkg.has(&part.name) {
                        self.report.warn(format!(
                            "{} is in the stored copy but not linked",
                            part.name
                        ));
                        continue;
                    }
                    writer.add_text(&part.name, part.xml, ct.as_deref());
                    let id = self.fresh_rel();
                    self.new_rels.push(Relationship {
                        id,
                        type_,
                        target,
                        mode: RelMode::Internal,
                    });
                }
            }
        }
        let mut body = body;
        let mut seen = HashSet::new();
        for el in &mut body {
            unique_para_ids(el, &mut seen);
        }
        let uses_w14 = body.iter().any(|e| first_para_id(e).is_some());
        let root = &mut self.t.root;
        body_mut(root)
            .ok_or("word/document.xml has no body")?
            .children = body.into_iter().map(Node::Element).collect();
        if uses_w14 {
            mark_w14_ignorable(root, &self.t.source);
        }
        let xml = format!(
            "{XML_HEADER}{}",
            build_document_xml_from(root, &self.t.source)
        );
        writer.replace(DOCUMENT, xml.into_bytes());

        if !self.new_rels.is_empty() {
            let mut map = self.t.rels.clone();
            for r in &self.new_rels {
                map.insert(r.id.clone(), r.clone());
            }
            let rels_part = relationships_part_for(DOCUMENT);
            if self.t.pkg.has(&rels_part) {
                writer.replace(&rels_part, rels_xml(&map).into_bytes());
            } else {
                writer.add_text(&rels_part, rels_xml(&map), Some(CT_RELS));
            }
        }
        for (name, bytes, ct) in &self.new_parts {
            if self.t.pkg.has(name) {
                writer.replace(name, bytes.clone());
            } else {
                writer.add(
                    name.as_str(),
                    PartWrite::bytes(bytes.clone()).with_content_type(ct.as_str()),
                );
            }
            if name.contains("/media/") {
                self.report.media += 1;
            } else if !name.ends_with(".rels")
                && matches!(part_kind(name).as_str(), "header" | "footer")
            {
                self.report.headers += 1;
            }
        }
        if !self.added_styles.is_empty() || self.styles_xml.is_some() {
            self.write_styles(&mut writer)?;
        }
        writer.finish().map_err(|e| e.to_string())
    }

    fn write_styles(&mut self, writer: &mut PackageWriter<'_>) -> Result<(), String> {
        let added = std::mem::take(&mut self.added_styles);
        let Some(part) = self.t.styles_part.clone() else {
            for id in added {
                self.report
                    .unmerged(json!({ "what": "style", "style": id }));
            }
            return Ok(());
        };
        let stored = self.t.pkg.text(&part).map_err(|e| e.to_string())?;
        let stored = stored.map(str::to_owned);
        let Some(mut xml) = self.styles_xml.take().or(stored) else {
            return Ok(());
        };
        if added.is_empty() {
            writer.replace(&part, xml.into_bytes());
            return Ok(());
        }
        let at = xml.rfind("</w:styles>");
        let w_bound = xml.contains(&format!("xmlns:w=\"{}\"", ns::W));
        let Some(at) = at.filter(|_| w_bound) else {
            for id in added {
                self.report
                    .unmerged(json!({ "what": "style", "style": id }));
            }
            writer.replace(&part, xml.into_bytes());
            return Ok(());
        };
        let mut fragment = String::new();
        for id in &added {
            if let Some(st) = self.m.styles.get(id) {
                let mut xml = crate::xml_util::serialize_element(st);
                for (old, new) in self.lists.map.iter().filter(|(o, n)| o != n) {
                    xml = xml.replace(
                        &format!("<w:numId w:val=\"{old}\"/>"),
                        &format!("<w:numId w:val=\"{new}\"/>"),
                    );
                }
                fragment.push_str(&xml);
                self.report.styles += 1;
            }
        }
        xml.insert_str(at, &fragment);
        writer.replace(&part, xml.into_bytes());
        Ok(())
    }
}

// ---------------------------------------------------------------- report

struct Report {
    prefer: Prefer,
    conflicts: Vec<Value>,
    conflict_count: usize,
    unmerged: Vec<Value>,
    warnings: Vec<String>,
    changed: usize,
    inserted: usize,
    deleted: usize,
    moved: usize,
    tables: usize,
    relationships: usize,
    media: usize,
    styles: usize,
    styles_changed: usize,
    comments_added: usize,
    comments_changed: usize,
    comments_deleted: usize,
    lists: usize,
    lists_changed: usize,
    notes: usize,
    headers: usize,
    parts: usize,
}

impl Report {
    fn new(prefer: Prefer) -> Self {
        Self {
            prefer,
            conflicts: Vec::new(),
            conflict_count: 0,
            unmerged: Vec::new(),
            warnings: Vec::new(),
            changed: 0,
            inserted: 0,
            deleted: 0,
            moved: 0,
            tables: 0,
            relationships: 0,
            media: 0,
            styles: 0,
            styles_changed: 0,
            comments_added: 0,
            comments_changed: 0,
            comments_deleted: 0,
            lists: 0,
            lists_changed: 0,
            notes: 0,
            headers: 0,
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

    fn warn(&mut self, w: String) {
        if !self.warnings.contains(&w) {
            self.warnings.push(w);
        }
    }

    fn finish(self, bytes: Vec<u8>, result: &str) -> MergeOutcome {
        let report = json!({
            "result": result,
            "prefer": self.prefer.label(),
            "applied": {
                "blocksChanged": self.changed,
                "blocksInserted": self.inserted,
                "blocksDeleted": self.deleted,
                "blocksMoved": self.moved,
                "tablesMergedByCell": self.tables,
                "relationships": self.relationships,
                "media": self.media,
                "styles": self.styles,
                "stylesChanged": self.styles_changed,
                "comments": self.comments_added,
                "commentsChanged": self.comments_changed,
                "commentsDeleted": self.comments_deleted,
                "lists": self.lists,
                "listsChanged": self.lists_changed,
                "notes": self.notes,
                "headers": self.headers,
                "parts": self.parts,
            },
            "conflictCount": self.conflict_count,
            "conflicts": self.conflicts,
            "unmerged": self.unmerged,
            "warnings": self.warnings,
        });
        MergeOutcome { bytes, report }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: block alignment pairing an edited paragraph with the wrong one, or treating an
    // in-place edit as a delete plus an insert, when ids are missing.
    #[test]
    fn match_gap_pairs_equal_then_in_place() {
        let w = |t: &str| {
            parse_xml_str(&format!(
                "<w:p xmlns:w=\"{}\"><w:r><w:t>{t}</w:t></w:r></w:p>",
                ns::W
            ))
            .unwrap()
            .root
        };
        let b: Vec<Element> = ["a", "b", "c", "d"].iter().map(|t| w(t)).collect();
        let o: Vec<Element> = ["a", "B!", "c", "new", "d"].iter().map(|t| w(t)).collect();
        let br: Vec<&Element> = b.iter().collect();
        let bc: Vec<String> = b.iter().map(canon).collect();
        let oc: Vec<String> = o.iter().map(canon).collect();
        let got = match_blocks(&br, &bc, &o, &oc);
        assert_eq!(got, vec![Some(0), Some(1), Some(2), None, Some(3)]);
    }

    // Catches: canonical form treating Word's revision-session ids as a content change.
    #[test]
    fn canon_ignores_rsid_and_para_ids() {
        let a = parse_xml_str(&format!(
            "<w:p xmlns:w=\"{}\" xmlns:w14=\"{W14}\" w14:paraId=\"1A2B3C4D\" w:rsidR=\"00AA\"><w:r><w:t xml:space=\"preserve\"> x </w:t></w:r></w:p>",
            ns::W
        ))
        .unwrap()
        .root;
        let b = parse_xml_str(&format!(
            "<w:p xmlns:w=\"{}\" xmlns:w14=\"{W14}\" w14:paraId=\"0000BEEF\" w:rsidR=\"00BB\">\n  <w:r><w:t xml:space=\"preserve\"> x </w:t></w:r></w:p>",
            ns::W
        ))
        .unwrap()
        .root;
        assert_eq!(canon(&a), canon(&b));
    }
}
