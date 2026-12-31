// SPDX-License-Identifier: MIT
//! One copy of a deck as the three-way merge reads it (#698): its slides, masters and layouts,
//! what each relationship stands for, and what the elements of a slide mean to the merge.

use std::borrow::Cow;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use indexmap::IndexMap;
use nitro_xml_opc::merge_xml::{attr_spans, canon, prefix, scan, Rules, Side, Tree, View};
use nitro_xml_opc::opc::rel_types::{
    COMMENTS, NOTES_SLIDE, OFFICE_DOCUMENT, SLIDE, SLIDE_LAYOUT, SLIDE_MASTER,
};
use nitro_xml_opc::opc::{Package, RelMode, Relationship};
use nitro_xml_opc::small_sort::SmallSort;
use nitro_xml_opc::xml::{ns, parse_xml_str, Attr, Element, Node};

use crate::presentation::MODERN_COMMENTS_REL;

pub(crate) const NOTES_MASTER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesMaster";

/// Characters of a shape's text quoted in the report.
const EXCERPT: usize = 160;

pub(crate) struct SlideRef {
    pub sid: String,
    pub rid: String,
    pub part: String,
}

pub(crate) struct LayoutRef {
    pub id: String,
    pub part: String,
    pub name: String,
}

pub(crate) struct MasterRef {
    pub id: String,
    pub part: String,
    pub layouts: Vec<LayoutRef>,
}

pub(crate) struct Deck<'a> {
    pub pkg: Package<'a>,
    pub pres: String,
    pub slides: Vec<SlideRef>,
    pub masters: Vec<MasterRef>,
    /// Content of parts already compared, by name.
    sigs: HashMap<String, String>,
}

/// Relationships that tie the deck's own pages together. The merge follows them itself, so what
/// they point at is not part of a page's content.
fn structural(type_: &str) -> bool {
    [
        SLIDE_LAYOUT,
        SLIDE_MASTER,
        NOTES_SLIDE,
        NOTES_MASTER,
        COMMENTS,
        MODERN_COMMENTS_REL,
    ]
    .contains(&type_)
}

pub(crate) fn is_xml(part: &str) -> bool {
    part.ends_with(".xml") || part.ends_with(".vml")
}

impl<'a> Deck<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let mut pkg = Package::open(bytes).map_err(|e| e.to_string())?;
        let pres = pkg
            .target_of_type("", OFFICE_DOCUMENT)
            .map_err(|e| e.to_string())?
            .unwrap_or_else(|| "ppt/presentation.xml".into());
        let xml = pkg
            .text(&pres)
            .map_err(|e| e.to_string())?
            .ok_or("not a PowerPoint deck: the presentation part is missing")?
            .to_owned();
        let root = parse_xml_str(&xml).map_err(|e| e.to_string())?.root;
        let slides = listed(&mut pkg, &pres, &root, "sldIdLst")?
            .into_iter()
            .map(|(sid, rid, part)| SlideRef { sid, rid, part })
            .collect();
        let mut masters = Vec::new();
        for (id, _, part) in listed(&mut pkg, &pres, &root, "sldMasterIdLst")? {
            let Some(xml) = pkg.text(&part).map_err(|e| e.to_string())? else {
                continue;
            };
            let xml = xml.to_owned();
            let mroot = parse_xml_str(&xml).map_err(|e| e.to_string())?.root;
            let mut layouts = Vec::new();
            for (id, _, part) in listed(&mut pkg, &part, &mroot, "sldLayoutIdLst")? {
                let name = pkg
                    .text(&part)
                    .map_err(|e| e.to_string())?
                    .and_then(page_name)
                    .unwrap_or_default();
                layouts.push(LayoutRef { id, part, name });
            }
            masters.push(MasterRef { id, part, layouts });
        }
        Ok(Self {
            pkg,
            pres,
            slides,
            masters,
            sigs: HashMap::new(),
        })
    }

    pub fn slide(&self, sid: &str) -> Option<&SlideRef> {
        self.slides.iter().find(|s| s.sid == sid)
    }

    pub fn index(&self, sid: &str) -> Option<usize> {
        self.slides.iter().position(|s| s.sid == sid)
    }

    pub fn text(&mut self, part: &str) -> Result<String, String> {
        self.pkg
            .text(part)
            .map_err(|e| e.to_string())?
            .map(str::to_owned)
            .ok_or_else(|| format!("{part} is missing"))
    }

    pub fn rels(&mut self, part: &str) -> Result<IndexMap<String, Relationship>, String> {
        Ok(self.pkg.rels(part).map_err(|e| e.to_string())?.clone())
    }

    /// The part `part` points at with a relationship of `type_`.
    pub fn related(&mut self, part: &str, type_: &str) -> Result<Option<String>, String> {
        self.pkg
            .target_of_type(part, type_)
            .map_err(|e| e.to_string())
    }

    /// What each relationship id of `part` stands for, the same in every copy that has the same
    /// content: PowerPoint renumbers ids and part names when it saves.
    pub fn names(&mut self, part: &str) -> Result<HashMap<String, String>, String> {
        let mut out = HashMap::new();
        for r in self.rels(part)?.into_values() {
            let to = match self.pkg.target(part, &r).filter(|_| !structural(&r.type_)) {
                _ if r.mode == RelMode::External => r.target.clone(),
                None => String::new(),
                Some(p) if r.type_ == SLIDE => self
                    .slides
                    .iter()
                    .find(|s| s.part == p)
                    .map_or(p, |s| s.sid.clone()),
                Some(p) => self.sig(&p)?,
            };
            out.insert(r.id, format!("{}|{to}", r.type_));
        }
        Ok(out)
    }

    /// The content of `part` with everything it refers to, shortened: equal for equal content.
    pub fn sig(&mut self, part: &str) -> Result<String, String> {
        if let Some(s) = self.sigs.get(part) {
            return Ok(s.clone());
        }
        // Parts that point back at each other end here.
        self.sigs.insert(part.to_owned(), String::new());
        let sig = if part.ends_with(".xml") {
            let names = self.names(part)?;
            let xml = self.text(part)?;
            let root = parse_xml_str(&xml).map_err(|e| e.to_string())?.root;
            let mut h = DefaultHasher::new();
            canon(&root, Side::Base, &PageRules::one(&names)).hash(&mut h);
            format!("x{:016x}", h.finish())
        } else {
            match self.pkg.fingerprint(part) {
                Some((size, crc)) => format!("b{size}:{crc:08x}"),
                None => String::new(),
            }
        };
        self.sigs.insert(part.to_owned(), sig.clone());
        Ok(sig)
    }

    /// Every part reached from the slides, masters and notes master, which the merge follows by
    /// relationship. Comments of the older kind are left to the merge of whole parts.
    pub fn pages(&mut self) -> Result<HashSet<String>, String> {
        let mut stack: Vec<String> = self.slides.iter().map(|s| s.part.clone()).collect();
        stack.extend(self.masters.iter().map(|m| m.part.clone()));
        let pres = self.pres.clone();
        stack.extend(self.related(&pres, NOTES_MASTER)?);
        let mut seen: HashSet<String> = HashSet::new();
        while let Some(p) = stack.pop() {
            if !seen.insert(p.clone()) {
                continue;
            }
            for r in self.rels(&p)?.values() {
                if r.type_ != COMMENTS {
                    stack.extend(self.pkg.target(&p, r));
                }
            }
        }
        Ok(seen)
    }
}

/// `(id, relationship id, part)` of each entry of an id list of `part`.
fn listed(
    pkg: &mut Package<'_>,
    part: &str,
    root: &Element,
    list: &str,
) -> Result<Vec<(String, String, String)>, String> {
    let rels = pkg.rels(part).map_err(|e| e.to_string())?.clone();
    let mut out = Vec::new();
    for l in elems(root).filter(|e| e.local == list && e.ns.as_deref() == Some(ns::P)) {
        for e in elems(l) {
            let rid = attr_ns(e, Some(ns::R), "id").unwrap_or_default();
            let id = attr_ns(e, None, "id").unwrap_or_default();
            if let Some(p) = rels.get(&rid).and_then(|r| pkg.target(part, r)) {
                out.push((id, rid, p));
            }
        }
    }
    Ok(out)
}

/// `p:cSld/@name`, which is a layout's name.
fn page_name(xml: &str) -> Option<String> {
    let at = xml.find("cSld")?;
    let start = xml[..at].rfind('<')?;
    let end = start + xml[start..].find('>')? + 1;
    let raw = attr_spans(&xml[start..end])
        .into_iter()
        .find(|(n, _, _)| n == "name")?
        .1;
    Some(nitro_xml_opc::xml::decode_entities(&raw)?.into_owned())
}

/// Which master is which across two copies: by id, then by part name.
pub(crate) fn match_masters(b: &[MasterRef], o: &[MasterRef]) -> Vec<(usize, usize)> {
    pair_up(b, o, &[&|x, y| x.id == y.id, &|x, y| x.part == y.part])
}

/// Which layout is which across two copies of a master: by id and name together, then by a name
/// only one layout has, then by id, then by part.
pub(crate) fn match_layouts(b: &[LayoutRef], o: &[LayoutRef]) -> Vec<(usize, usize)> {
    let once = |l: &[LayoutRef], n: &str| l.iter().filter(|x| x.name == n).count() == 1;
    pair_up(
        b,
        o,
        &[
            &|x, y| x.id == y.id && x.name == y.name,
            &|x, y| !x.name.is_empty() && x.name == y.name && once(b, &x.name) && once(o, &y.name),
            &|x, y| x.id == y.id,
            &|x, y| x.part == y.part,
        ],
    )
}

type Same<'f, T> = &'f dyn Fn(&T, &T) -> bool;

fn pair_up<T>(b: &[T], o: &[T], passes: &[Same<'_, T>]) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for same in passes {
        for (i, x) in b.iter().enumerate() {
            if out.iter().any(|p| p.0 == i) {
                continue;
            }
            let free = |j: &usize| !out.iter().any(|p| p.1 == *j);
            if let Some(j) = (0..o.len()).filter(free).find(|&j| same(x, &o[j])) {
                out.push((i, j));
            }
        }
    }
    out
}

// ---------------------------------------------------------------- pages

/// One shape (or other child) of a page's shape tree.
pub(crate) struct Shape {
    pub key: String,
    /// Its place in the page's [`View`].
    pub item: usize,
    pub canon: String,
    pub text: String,
    pub id: Option<u32>,
}

/// A slide, layout, master or notes page.
pub(crate) struct Page {
    pub part: String,
    pub tree: Tree,
    pub names: HashMap<String, String>,
    /// The shape tree's place in the view, and its children.
    pub sp_tree: Option<usize>,
    pub shapes: Vec<Shape>,
    /// The page without its shapes: background, transition, text styles and the like.
    rest: String,
}

impl Page {
    pub fn load(deck: &mut Deck<'_>, part: &str) -> Result<Self, String> {
        let names = deck.names(part)?;
        let tree = Tree::parse(&deck.text(part)?)?;
        let rules = PageRules::one(&names);
        let (mut sp_tree, mut shapes) = (None, Vec::new());
        {
            let view = tree.view()?;
            if let Some(t) = view.child(0, "cSld").and_then(|c| view.child(c, "spTree")) {
                sp_tree = Some(t);
                for &k in &view.items[t].kids {
                    let el = view.items[k].el;
                    let base = shape_key(el);
                    // Two shapes with one id (some tools write them) are told apart by order.
                    let mut key = base.clone();
                    let mut n = 2;
                    while shapes.iter().any(|s: &Shape| s.key == key) {
                        key = format!("{base}#{n}");
                        n += 1;
                    }
                    shapes.push(Shape {
                        id: base.strip_prefix("id:").and_then(|n| n.parse().ok()),
                        key,
                        item: k,
                        canon: canon(el, Side::Base, &rules),
                        text: excerpt(el),
                    });
                }
            }
        }
        let rest = canon(&tree.root, Side::Base, &rules);
        Ok(Self {
            part: part.to_owned(),
            tree,
            names,
            sp_tree,
            shapes,
            rest,
        })
    }

    pub fn same(&self, o: &Page) -> bool {
        self.rest == o.rest
            && self.shapes.len() == o.shapes.len()
            && self
                .shapes
                .iter()
                .zip(&o.shapes)
                .all(|(a, b)| a.key == b.key && a.canon == b.canon)
    }

    pub fn shape(&self, key: &str) -> Option<&Shape> {
        self.shapes.iter().find(|x| x.key == key)
    }

    /// First text on the page, to name it in the report.
    pub fn title(&self) -> Option<String> {
        self.shapes
            .iter()
            .find(|x| !x.text.is_empty())
            .map(|x| x.text.clone())
    }
}

/// Every shape id (`p:cNvPr/@id`) at or under item `i`.
pub(crate) fn shape_ids(v: &View<'_>, i: usize) -> Vec<String> {
    let end = v.items[i].end;
    v.items[i..]
        .iter()
        .take_while(|x| x.start < end)
        .filter(|x| x.el.local == "cNvPr")
        .filter_map(|x| attr_ns(x.el, None, "id"))
        .collect()
}

/// Relationship ids the elements at or under item `i` refer to.
pub(crate) fn rel_refs(v: &View<'_>, i: usize) -> Vec<String> {
    let end = v.items[i].end;
    v.items[i..]
        .iter()
        .take_while(|x| x.start < end)
        .flat_map(|x| &x.el.attrs)
        .filter(|a| a.ns.as_deref() == Some(ns::R))
        .map(|a| a.value.clone())
        .collect()
}

/// Relationship ids a part's markup refers to.
pub(crate) fn refs_in(xml: &str) -> Result<HashSet<String>, String> {
    let tags = scan(xml)?;
    let mut prefixes: HashSet<String> = HashSet::new();
    let mut out = HashSet::new();
    for t in tags {
        let attrs = attr_spans(&xml[t.start..t.open_end]);
        for (n, v, _) in &attrs {
            if let Some(p) = n.strip_prefix("xmlns:").filter(|_| v == ns::R) {
                prefixes.insert(p.to_owned());
            }
        }
        for (n, v, _) in attrs {
            if prefixes.contains(prefix(&n)) {
                out.insert(v);
            }
        }
    }
    Ok(out)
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

// ---------------------------------------------------------------- what the elements mean

/// [`Rules`] for a page or the presentation part.
pub(crate) struct PageRules<'n> {
    /// What the relationship ids of base, mine and theirs stand for.
    names: [&'n HashMap<String, String>; 3],
    /// Settings the stored copy keeps whatever this side did.
    pub hold: Vec<&'static str>,
}

/// The slide extension that points at its comments.
pub(crate) const COMMENT_REL_EXT: &str = "ext:{6950BFC3-D8DA-4A85-94F7-54DA5524770B}";

const FILLS: &[&str] = &[
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
];

impl<'n> PageRules<'n> {
    pub fn new(
        b: &'n HashMap<String, String>,
        m: &'n HashMap<String, String>,
        t: &'n HashMap<String, String>,
    ) -> Self {
        Self {
            names: [b, m, t],
            hold: Vec::new(),
        }
    }

    pub fn one(n: &'n HashMap<String, String>) -> Self {
        Self::new(n, n, n)
    }
}

/// An `mc:AlternateContent` goes by what it holds.
fn inner_local(el: &Element) -> &str {
    if el.local != "AlternateContent" {
        return &el.local;
    }
    elems(el)
        .next()
        .and_then(|c| elems(c).next())
        .map_or("AlternateContent", |e| e.local.as_str())
}

impl Rules for PageRules<'_> {
    fn key(&self, _side: Side, parent: &Element, el: &Element) -> String {
        let local = inner_local(el);
        match parent.local.as_str() {
            _ if local == "ext" => format!("ext:{}", attr_ns(el, None, "uri").unwrap_or_default()),
            "spPr" | "defRPr" if FILLS.contains(&local) => "fill".into(),
            "spPr" if matches!(local, "custGeom" | "prstGeom") => "geometry".into(),
            "spPr" | "defRPr" if matches!(local, "effectLst" | "effectDag") => "effect".into(),
            // One choice each: which bullet, its color, its size and its font.
            _ if matches!(local, "buNone" | "buAutoNum" | "buChar" | "buBlip") => "bullet".into(),
            _ if local.starts_with("buClr") => "buClr".into(),
            _ if local.starts_with("buSz") => "buSz".into(),
            _ if local.starts_with("buFont") => "buFont".into(),
            _ => local.to_owned(),
        }
    }

    fn skip(&self, el: &Element) -> bool {
        matches!(
            el.local.as_str(),
            // Shapes and the deck's lists of pages are merged on their own; PowerPoint changes
            // the revision mark at every save.
            "spTree"
                | "sldIdLst"
                | "sldLayoutIdLst"
                | "sldMasterIdLst"
                | "notesMasterIdLst"
                | "handoutMasterIdLst"
                | "modId"
        )
    }

    fn takes(&self, _parent: &Element, key: &str, _in: (bool, bool, bool)) -> bool {
        !self.hold.contains(&key)
    }

    fn split(&self, el: &Element) -> bool {
        let l = el.local.as_str();
        matches!(
            l,
            "presentation"
                | "sld"
                | "sldLayout"
                | "sldMaster"
                | "notes"
                | "notesMaster"
                | "cSld"
                | "txStyles"
                | "titleStyle"
                | "bodyStyle"
                | "otherStyle"
                | "notesStyle"
                | "defaultTextStyle"
                | "defPPr"
                | "defRPr"
                | "extLst"
                | "sp"
                | "pic"
                | "cxnSp"
                | "graphicFrame"
                | "nvSpPr"
                | "nvPicPr"
                | "nvCxnSpPr"
                | "nvGraphicFramePr"
                | "cNvPr"
                | "spPr"
                | "txBody"
        ) || (l.starts_with("lvl") && l.ends_with("pPr"))
    }

    fn rank(&self, parent: &Element, el: &Element) -> Option<usize> {
        let order: &[&str] = match parent.local.as_str() {
            "sld" | "sldLayout" => &["cSld", "clrMapOvr", "transition", "timing", "hf", "extLst"],
            "sldMaster" => &[
                "cSld",
                "clrMap",
                "sldLayoutIdLst",
                "transition",
                "timing",
                "hf",
                "txStyles",
                "extLst",
            ],
            "notes" => &["cSld", "clrMapOvr", "extLst"],
            "notesMaster" => &["cSld", "clrMap", "hf", "notesStyle", "extLst"],
            "cSld" => &["bg", "spTree", "custDataLst", "controls", "extLst"],
            "sp" => &["nvSpPr", "spPr", "style", "txBody", "extLst"],
            "pic" => &["nvPicPr", "blipFill", "spPr", "style", "extLst"],
            "cxnSp" => &["nvCxnSpPr", "spPr", "style", "extLst"],
            "graphicFrame" => &["nvGraphicFramePr", "xfrm", "graphic", "extLst"],
            "txBody" => &["bodyPr", "lstStyle", "p"],
            "cNvPr" => &["hlinkClick", "hlinkHover", "extLst"],
            "txStyles" => &["titleStyle", "bodyStyle", "otherStyle", "extLst"],
            "spPr" => &[
                "xfrm",
                "custGeom",
                "prstGeom",
                "noFill",
                "solidFill",
                "gradFill",
                "blipFill",
                "pattFill",
                "grpFill",
                "ln",
                "effectLst",
                "effectDag",
                "scene3d",
                "sp3d",
                "extLst",
            ],
            "defRPr" => &[
                "ln",
                "noFill",
                "solidFill",
                "gradFill",
                "blipFill",
                "pattFill",
                "grpFill",
                "effectLst",
                "effectDag",
                "highlight",
                "uLnTx",
                "uLn",
                "uFillTx",
                "uFill",
                "latin",
                "ea",
                "cs",
                "sym",
                "hlinkClick",
                "hlinkMouseOver",
                "rtl",
                "extLst",
            ],
            "presentation" => &[
                "sldMasterIdLst",
                "notesMasterIdLst",
                "handoutMasterIdLst",
                "sldIdLst",
                "sldSz",
                "notesSz",
                "smartTags",
                "embeddedFontLst",
                "custShowLst",
                "photoAlbum",
                "custDataLst",
                "kinsoku",
                "defaultTextStyle",
                "modifyVerifier",
                "extLst",
            ],
            p if p.starts_with("lvl") || p == "defPPr" => &[
                "lnSpc",
                "spcBef",
                "spcAft",
                "buClrTx",
                "buClr",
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
            ],
            _ => return None,
        };
        let local = inner_local(el);
        order.iter().position(|x| *x == local)
    }

    fn attr<'a>(&self, side: Side, _el: &Element, a: &'a Attr) -> Option<Cow<'a, str>> {
        if a.ns.as_deref() == Some(ns::R) {
            let names = self.names[match side {
                Side::Base => 0,
                Side::Mine => 1,
                Side::Theirs => 2,
            }];
            return Some(match names.get(&a.value) {
                Some(n) => Cow::Owned(n.clone()),
                None => Cow::Borrowed(&a.value),
            });
        }
        // A SmartArt's data names its drawing by the slide's relationship id.
        (a.local != "relId").then_some(Cow::Borrowed(&a.value))
    }
}

/// [`Rules`] for a flat list whose entries have an id (comments, their authors, table styles).
pub(crate) struct ListRules(pub &'static str);

impl Rules for ListRules {
    fn key(&self, _side: Side, _parent: &Element, el: &Element) -> String {
        match attr_ns(el, None, self.0) {
            Some(id) => format!("{}:{id}", el.local),
            None => el.local.clone(),
        }
    }
    fn split(&self, el: &Element) -> bool {
        matches!(
            el.local.as_str(),
            "cmLst" | "cm" | "replyLst" | "authorLst" | "tblStyleLst"
        )
    }
}

// ---------------------------------------------------------------- elements

pub(crate) fn elems(el: &Element) -> impl Iterator<Item = &Element> {
    el.children.iter().filter_map(|n| match n {
        Node::Element(e) => Some(e),
        Node::Text(_) => None,
    })
}

pub(crate) fn attr_ns(el: &Element, uri: Option<&str>, local: &str) -> Option<String> {
    el.attrs
        .iter()
        .find(|a| a.ns.as_deref() == uri && a.local == local)
        .map(|a| a.value.clone())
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

/// Rank of each base slide in a copy's order, for the slides `common` to all three.
pub(crate) fn ranks(deck: &Deck<'_>, common: &[&String]) -> Vec<usize> {
    let mut v: Vec<(usize, usize)> = common
        .iter()
        .enumerate()
        .map(|(i, s)| (deck.index(s).unwrap_or(usize::MAX), i))
        .collect();
    v.small_sort();
    v.into_iter().map(|(_, i)| i).collect()
}
