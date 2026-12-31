// SPDX-License-Identifier: MIT
//! A header or footer edited as a document of its own.
//!
//! [`open`] makes a small package whose body is the header's text, with the document's styles, lists, theme and settings, so
//! everything that edits a body edits a header. [`change`] reads that package, saved, back into one op:
//!
//! `{"op":"story","part":<name>,"header":bool,"xml":<the whole part>,"rels":[{id,type,target,external}],"media":[<name>],
//! "styles":<w:styles with the new ones>,"numbering":<w:numbering with the new ones>,"create":<slot>}`
//!
//! The part is written whole. `create` says the document had no such part: the first section gets a reference to it, which
//! every later section without its own shows too.

use std::collections::HashSet;

use indexmap::IndexMap;
use serde_json::{json, Value};

use nitro_xml_opc::opc::rel_types::{HYPERLINK, NUMBERING};
use nitro_xml_opc::opc::{relationships_part_for, Package, RelMode, Relationship};
use nitro_xml_opc::write::PackageWriter;
use nitro_xml_opc::xml::{ns, parse_xml_str, Attr, Element, Node};

use super::super::document_xml::build_document_xml_from;
use super::super::element::{first_w_mut, make_w, set_w_attr};
use super::super::picture::rels_xml;
use super::super::xml_escape::XML_HEADER;
use super::header_footer::add_reference;
use super::package::{PackageEdit, DOCUMENT};
use super::styles;
use crate::edit::host::DocxHost;
use crate::fields::is_page_field;
use crate::xml_util::{get_w, named_w, ElementExt};

const STYLES: &str = "word/styles.xml";
const NUMBERING_PART: &str = "word/numbering.xml";
const CT_NUMBERING: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml";
/// Parts of the document the story needs beside its own, by the end of their relationship type.
const SHARED: &[&str] = &["/styles", "/numbering", "/theme", "/settings", "/fontTable"];

/// Where a header or footer is, and what the pages around it are like.
pub struct StoryAt<'a> {
    /// Its part; `None` when the document has none yet.
    pub part: Option<&'a str>,
    pub header: bool,
    /// The section of the page it is opened on, as in the model.
    pub section: &'a Value,
}

fn is_shared(type_: &str) -> bool {
    SHARED.iter().any(|end| type_.ends_with(end))
}

/// The part a relationship of `part` points at.
fn target_part(package: &Package<'_>, part: &str, rel: &Relationship) -> Option<String> {
    (rel.mode != RelMode::External)
        .then(|| package.target(part, rel))
        .flatten()
}

/// The target of a relationship of `part`, as `to` writes it.
fn target_for(package: &Package<'_>, part: &str, rel: &Relationship, to: &str) -> String {
    let folder = |p: &str| p.rsplit_once('/').map_or("", |(f, _)| f).to_owned();
    match target_part(package, part, rel) {
        Some(name) if folder(part) != folder(to) => format!("/{name}"),
        _ => rel.target.clone(),
    }
}

/// The package that edits the story `at` of the document `saved`. `shown` gives the text a page field of the instruction
/// it is called with shows on the page being edited, so that the text edited is the text seen.
pub fn open(
    saved: &[u8],
    at: &StoryAt<'_>,
    shown: &dyn Fn(&str) -> Option<String>,
) -> Result<Vec<u8>, String> {
    let mut package = Package::open(saved).map_err(|e| e.to_string())?;
    let style = if at.header { "Header" } else { "Footer" };
    let source = match at.part {
        Some(part) => package
            .text(part)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("{part} missing"))?
            .to_owned(),
        None => format!(
            r#"<w:hdr xmlns:w="{}" xmlns:r="{}"><w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr></w:p></w:hdr>"#,
            ns::W,
            ns::R
        ),
    };
    let mut story = parse_xml_str(&source).map_err(|e| e.to_string())?.root;
    let mut body = make_w("body");
    body.children = std::mem::take(&mut story.children);
    split_field_runs(&mut body);
    show_fields(&mut body, shown);
    if !crate::body_blocks::blocks(&body)
        .iter()
        .any(|e| named_w(e, "p"))
    {
        body.children.push(Node::Element(make_w("p")));
    }
    body.children.push(Node::Element(page_setup(at.section)));
    let mut document = make_w("document");
    document.attrs = std::mem::take(&mut story.attrs);
    document.children = vec![Node::Element(body)];
    let xml = format!(
        "{XML_HEADER}{}",
        build_document_xml_from(&document, &source)
    );

    let own = match at.part {
        Some(part) => package.rels(part).map_err(|e| e.to_string())?.clone(),
        None => IndexMap::new(),
    };
    let mut rels: IndexMap<String, Relationship> = IndexMap::new();
    let mut keep: HashSet<String> = HashSet::new();
    for rel in own.values() {
        let part = at.part.unwrap_or(DOCUMENT);
        let target = target_for(&package, part, rel, DOCUMENT);
        keep.extend(target_part(&package, part, rel));
        rels.insert(
            rel.id.clone(),
            Relationship {
                target,
                ..rel.clone()
            },
        );
    }
    let of_document = package.rels(DOCUMENT).map_err(|e| e.to_string())?.clone();
    for rel in of_document.values().filter(|r| is_shared(&r.type_)) {
        keep.extend(target_part(&package, DOCUMENT, rel));
        let id = (1..)
            .map(|n| format!("rIdDoc{n}"))
            .find(|id| !rels.contains_key(id))
            .unwrap_or_default();
        rels.insert(id.clone(), Relationship { id, ..rel.clone() });
    }

    let mut writer = PackageWriter::open(saved).map_err(|e| e.to_string())?;
    let document_rels = relationships_part_for(DOCUMENT);
    let names: Vec<String> = package.part_names().map(str::to_owned).collect();
    for name in &names {
        let lower = name.trim_start_matches('/');
        if ![DOCUMENT, "[Content_Types].xml", "_rels/.rels"].contains(&lower)
            && !keep.contains(lower)
        {
            writer.remove(name);
        }
    }
    writer.content_types_mut().overrides.retain(|name, _| {
        let name = name.trim_start_matches('/');
        name.eq_ignore_ascii_case(DOCUMENT) || keep.iter().any(|k| k.eq_ignore_ascii_case(name))
    });
    writer.replace(DOCUMENT, xml.into_bytes());
    writer.add_text(document_rels, rels_xml(&rels), Some(CT_RELS));
    if at.part.is_none() {
        // The built-in style the new text is in, when the document does not use it yet.
        let styles = package.text(STYLES).map_err(|e| e.to_string())?;
        if let Some(styles) = styles {
            if !styles.contains(&format!("w:styleId=\"{style}\"")) {
                if let Some(end) = styles.rfind("</w:styles>") {
                    let mut with = styles.to_owned();
                    with.insert_str(end, &crate::default_styles::header_style_xml(style));
                    writer.replace(STYLES, with.into_bytes());
                }
            }
        }
    }
    writer.finish().map_err(|e| e.to_string())
}

const CT_RELS: &str = "application/vnd.openxmlformats-package.relationships+xml";

/// A `w:sectPr` with the paper, margins and columns the story's text is laid out in.
fn page_setup(section: &Value) -> Element {
    let n = |key: &str, or: i64| {
        section
            .get(key)
            .and_then(Value::as_i64)
            .unwrap_or(or)
            .to_string()
    };
    let mut size = make_w("pgSz");
    set_w_attr(&mut size, "w", &n("pageWidthTwips", 12240));
    set_w_attr(&mut size, "h", &n("pageHeightTwips", 15840));
    let mut margins = make_w("pgMar");
    for (name, key, or) in [
        ("top", "marginTopTwips", 1440),
        ("right", "marginRightTwips", 1440),
        ("bottom", "marginBottomTwips", 1440),
        ("left", "marginLeftTwips", 1440),
        ("header", "headerDistanceTwips", 720),
        ("footer", "footerDistanceTwips", 720),
    ] {
        set_w_attr(&mut margins, name, &n(key, or));
    }
    set_w_attr(&mut margins, "gutter", "0");
    let mut setup = make_w("sectPr");
    setup.children = vec![Node::Element(size), Node::Element(margins)];
    setup
}

/// Some programs write a whole field in one run. A run for each piece says the same, and text can be typed beside it.
fn split_field_runs(parent: &mut Element) {
    let mut at = 0;
    while at < parent.children.len() {
        let Node::Element(e) = &mut parent.children[at] else {
            at += 1;
            continue;
        };
        let pieces = |e: &Element| {
            let own = |n: &&Node| matches!(n, Node::Element(c) if c.local != "rPr");
            e.children.iter().filter(own).count()
        };
        let field = |n: &Node| matches!(n, Node::Element(c) if matches!(c.local.as_str(), "fldChar" | "instrText"));
        if named_w(e, "r") && pieces(e) > 1 && e.children.iter().any(field) {
            let children = std::mem::take(&mut e.children);
            let (look, pieces): (Vec<Node>, Vec<Node>) = children
                .into_iter()
                .filter(|n| matches!(n, Node::Element(_)))
                .partition(|n| matches!(n, Node::Element(c) if c.local == "rPr"));
            let runs: Vec<Node> = pieces
                .into_iter()
                .map(|piece| {
                    let mut run = e.clone();
                    run.children = look.clone();
                    run.children.push(piece);
                    Node::Element(run)
                })
                .collect();
            let n = runs.len();
            parent.children.splice(at..=at, runs);
            at += n;
            continue;
        }
        split_field_runs(e);
        at += 1;
    }
}

/// Give every page field the text it shows. A `w:fldSimple` becomes the runs of a field, as Word writes it once touched.
fn show_fields(parent: &mut Element, shown: &dyn Fn(&str) -> Option<String>) {
    // Per open field: its instruction, whether its result has begun, and whether that shows its text already.
    let mut open: Vec<(String, bool, bool)> = Vec::new();
    walk_fields(parent, shown, &mut open);
}

fn walk_fields(
    parent: &mut Element,
    shown: &dyn Fn(&str) -> Option<String>,
    open: &mut Vec<(String, bool, bool)>,
) {
    let mut at = 0;
    while at < parent.children.len() {
        let Node::Element(e) = &mut parent.children[at] else {
            at += 1;
            continue;
        };
        match e.local.as_str() {
            "fldSimple" => {
                let instr = get_w(Some(e), "instr").unwrap_or_default();
                if let Some(text) = is_page_field(&instr).then(|| shown(&instr)).flatten() {
                    let runs = field_runs(e, &instr, &text);
                    let n = runs.len();
                    parent.children.splice(at..=at, runs);
                    at += n;
                    continue;
                }
            }
            "fldChar" => match get_w(Some(e), "fldCharType").as_deref() {
                Some("begin") => {
                    // A locked field keeps the text it has.
                    let locked = matches!(
                        get_w(Some(e), "fldLock").as_deref(),
                        Some("1" | "true" | "on")
                    );
                    let code = if locked { "LOCKED " } else { "" };
                    open.push((code.to_owned(), false, false));
                }
                Some("separate") => {
                    if let Some(field) = open.last_mut() {
                        field.1 = true;
                    }
                }
                Some("end") => {
                    open.pop();
                }
                _ => {}
            },
            "instrText" => {
                let code = e.text_content();
                if let Some(field) = open.last_mut() {
                    field.0.push_str(&code);
                }
            }
            "t" => {
                if let Some((instr, true, done)) = open.last_mut() {
                    if let Some(text) = is_page_field(instr).then(|| shown(instr)).flatten() {
                        let text = if std::mem::replace(done, true) {
                            String::new()
                        } else {
                            text
                        };
                        e.children = vec![Node::Text(text)];
                    }
                }
            }
            _ => walk_fields(e, shown, open),
        }
        at += 1;
    }
}

fn field_runs(simple: &Element, instr: &str, text: &str) -> Vec<Node> {
    // The look of the result Word saved.
    let look = crate::xml_util::by_name_w(simple, "rPr")
        .first()
        .map(|e| (*e).clone());
    let run = |content: Element| {
        let mut r = make_w("r");
        r.children.extend(look.iter().cloned().map(Node::Element));
        r.children.push(Node::Element(content));
        Node::Element(r)
    };
    let mark = |kind: &str| {
        let mut e = make_w("fldChar");
        set_w_attr(&mut e, "fldCharType", kind);
        e
    };
    let with_text = |local: &str, text: &str| {
        let mut e = make_w(local);
        e.attrs.push(Attr {
            ns: Some(ns::XML.into()),
            local: "space".to_owned(),
            value: "preserve".to_owned(),
        });
        e.children.push(Node::Text(text.to_owned()));
        e
    };
    vec![
        run(mark("begin")),
        run(with_text("instrText", instr)),
        run(mark("separate")),
        run(with_text("t", text)),
        run(mark("end")),
    ]
}

/// What the story package `now` (saved) changed since [`open`] made it as `opened`: the op for the document, and the blocks
/// its view shows for the part. `create` is the slot of a header the document does not have yet.
pub fn change(
    opened: &[u8],
    now: &[u8],
    part: &str,
    header: bool,
    create: Option<&str>,
) -> Result<(Value, Vec<Value>), String> {
    let mut before = Package::open(opened).map_err(|e| e.to_string())?;
    let mut package = Package::open(now).map_err(|e| e.to_string())?;
    let source = package
        .text(DOCUMENT)
        .map_err(|e| e.to_string())?
        .ok_or("word/document.xml missing")?
        .to_owned();
    let mut document = parse_xml_str(&source).map_err(|e| e.to_string())?.root;
    let body = first_w_mut(&mut document, "body").ok_or("w:body not found")?;
    if let Some(Node::Element(last)) = body.children.last() {
        if named_w(last, "sectPr") {
            body.children.pop();
        }
    }
    let children = std::mem::take(&mut body.children);
    let mut root = make_w(if header { "hdr" } else { "ftr" });
    root.attrs = std::mem::take(&mut document.attrs);
    root.children = children;

    let mut rels = Vec::new();
    let mut media = Vec::new();
    for rel in package
        .rels(DOCUMENT)
        .map_err(|e| e.to_string())?
        .clone()
        .values()
    {
        if is_shared(&rel.type_) {
            continue;
        }
        let target = target_for(&package, DOCUMENT, rel, part);
        let external = rel.mode == RelMode::External;
        media.extend(
            target_part(&package, DOCUMENT, rel)
                .filter(|name| rel.type_ != HYPERLINK && !before.has(name)),
        );
        rels.push(
            json!({ "id": rel.id, "type": rel.type_, "target": target, "external": external }),
        );
    }
    let context = crate::body::story_context(&mut package).map_err(|e| e.to_string())?;
    let blocks = crate::body::parse_blocks_from_container(
        &root,
        &crate::body::story_id_prefix(part),
        Some(&context),
    );
    let mut op = json!({
        "op": "story", "part": part, "header": header,
        "xml": build_document_xml_from(&root, &source), "rels": rels,
    });
    if !media.is_empty() {
        op["media"] = json!(media);
    }
    if let Some(slot) = create {
        op["create"] = json!(slot);
    }
    for (key, name, id) in [
        ("styles", STYLES, "styleId"),
        ("numbering", NUMBERING_PART, "numId"),
    ] {
        if let Some(added) = added_definitions(&mut before, &mut package, name, id)? {
            op[key] = json!(added);
        }
    }
    Ok((op, blocks))
}

/// The package [`open`] made, with the story as `op` has it: what an undo or redo goes back to. `media` gives the bytes of a
/// picture the op brings.
pub fn with(
    opened: &[u8],
    op: &Value,
    media: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<Vec<u8>, String> {
    let mut package = PackageEdit::open(opened)?;
    let source = op.get("xml").and_then(Value::as_str).unwrap_or("");
    let mut story = parse_xml_str(source).map_err(|e| e.to_string())?.root;
    let part = op.get("part").and_then(Value::as_str).unwrap_or("");
    for name in names(op, "media") {
        if !package.has(name) {
            let bytes = media(name).ok_or_else(|| format!("picture {name} has no image data"))?;
            package.put_bytes(name, bytes, crate::write::refs::content_type(name));
        }
    }
    add_definitions(&mut package, op)?;
    let folder = part.rsplit_once('/').map_or("", |(f, _)| f);
    let own = relationships_of(op).into_iter().map(|(id, mut rel)| {
        let relative = rel.mode == RelMode::Internal && !rel.target.starts_with('/');
        if relative && folder != "word" {
            rel.target = format!("/{folder}/{}", rel.target);
        }
        (id, rel)
    });
    let rels = package.relationships(DOCUMENT)?;
    rels.retain(|_, r| is_shared(&r.type_));
    rels.extend(own);
    let setup = first_w_mut(package.document()?, "body")
        .and_then(|b| b.children.pop())
        .ok_or("w:body not found")?;
    let mut body = make_w("body");
    body.children = std::mem::take(&mut story.children);
    body.children.push(setup);
    let mut document = make_w("document");
    document.attrs = std::mem::take(&mut story.attrs);
    document.children = vec![Node::Element(body)];
    package.put_part(
        DOCUMENT,
        &build_document_xml_from(&document, source),
        CT_DOCUMENT,
    )?;
    package.finish()
}

const CT_DOCUMENT: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";

/// The children of part `name` that `now` has and `before` lacks, in a part of their own.
fn added_definitions(
    before: &mut Package<'_>,
    now: &mut Package<'_>,
    name: &str,
    id: &str,
) -> Result<Option<String>, String> {
    let Some(text) = now
        .text(name)
        .map_err(|e| e.to_string())?
        .map(str::to_owned)
    else {
        return Ok(None);
    };
    // A part the document lacks is made here: `opened` has none, so all of it is new.
    let old = before.text(name).map_err(|e| e.to_string())?.unwrap_or("");
    if old == text {
        return Ok(None);
    }
    let had: HashSet<(String, String)> = if old.is_empty() {
        HashSet::new()
    } else {
        definition_ids(&parse_xml_str(old).map_err(|e| e.to_string())?.root, id)
            .into_iter()
            .collect()
    };
    let mut root = parse_xml_str(&text).map_err(|e| e.to_string())?.root;
    root.children.retain(|n| match n {
        Node::Element(e) => definition_id(e, id).is_some_and(|key| !had.contains(&key)),
        Node::Text(_) => false,
    });
    Ok((!root.children.is_empty()).then(|| build_document_xml_from(&root, &text)))
}

fn definition_id(e: &Element, id: &str) -> Option<(String, String)> {
    let key = if e.local == "abstractNum" {
        "abstractNumId"
    } else {
        id
    };
    Some((e.local.clone(), get_w(Some(e), key)?))
}

fn definition_ids(root: &Element, id: &str) -> Vec<(String, String)> {
    root.element_children()
        .iter()
        .filter_map(|e| definition_id(e, id))
        .collect()
}

fn names<'a>(op: &'a Value, key: &str) -> impl Iterator<Item = &'a str> {
    op.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

fn add_definitions(package: &mut PackageEdit<'_>, op: &Value) -> Result<(), String> {
    let text = |key: &str| op.get(key).and_then(Value::as_str);
    if let Some(added) = text("styles") {
        let added = parse_xml_str(added).map_err(|e| e.to_string())?.root;
        styles::add_all(styles::root(package)?, added);
    }
    if let Some(added) = text("numbering") {
        add_lists(package, added)?;
    }
    Ok(())
}

fn relationships_of(op: &Value) -> IndexMap<String, Relationship> {
    let rels = op.get("rels").and_then(Value::as_array);
    rels.into_iter()
        .flatten()
        .filter_map(|r| {
            let s = |key: &str| r.get(key).and_then(Value::as_str).map(str::to_owned);
            let id = s("id")?;
            Some((
                id.clone(),
                Relationship {
                    id,
                    type_: s("type")?,
                    target: s("target")?,
                    mode: if r.get("external").and_then(Value::as_bool) == Some(true) {
                        RelMode::External
                    } else {
                        RelMode::Internal
                    },
                },
            ))
        })
        .collect()
}

pub(super) fn apply(
    package: &mut PackageEdit<'_>,
    host: &DocxHost,
    op: &Value,
) -> Result<(), String> {
    let text = |key: &str| op.get(key).and_then(Value::as_str);
    let part = text("part").ok_or("a story op needs its part")?;
    let header = op.get("header").and_then(Value::as_bool).unwrap_or(true);
    for name in names(op, "media") {
        if !package.has(name) {
            let bytes = host
                .media
                .get(name)
                .ok_or_else(|| format!("picture {name} has no image data"))?;
            package.put_bytes(name, bytes.to_vec(), crate::write::refs::content_type(name));
        }
    }
    add_definitions(package, op)?;
    if let Some(slot) = text("create") {
        add_reference(package, header, part, slot)?;
    }
    package.put_part(
        part,
        text("xml").unwrap_or(""),
        super::header_footer::content_type(header),
    )?;
    *package.relationships(part)? = relationships_of(op);
    Ok(())
}

/// Put the `w:abstractNum`s and `w:num`s of `added` in `word/numbering.xml`, those it lacks.
pub(super) fn add_lists(package: &mut PackageEdit<'_>, added: &str) -> Result<(), String> {
    if !package.has(NUMBERING_PART) {
        package.put_part(NUMBERING_PART, added, CT_NUMBERING)?;
        package.relate(DOCUMENT, NUMBERING, "numbering.xml", false)?;
        return Ok(());
    }
    let mut added = parse_xml_str(added).map_err(|e| e.to_string())?.root;
    let root = package
        .part(NUMBERING_PART)?
        .ok_or("word/numbering.xml missing")?;
    let had: HashSet<(String, String)> = definition_ids(root, "numId").into_iter().collect();
    for node in std::mem::take(&mut added.children) {
        let Node::Element(e) = &node else { continue };
        if definition_id(e, "numId").is_none_or(|key| had.contains(&key)) {
            continue;
        }
        // The schema has every `w:abstractNum` before the first `w:num`.
        let after = |local: &str| {
            root.children
                .iter()
                .rposition(|n| matches!(n, Node::Element(o) if o.local == local))
        };
        let at = if e.local == "abstractNum" {
            let first = root
                .children
                .iter()
                .position(|n| matches!(n, Node::Element(o) if o.local == "num"));
            after("abstractNum").map(|i| i + 1).or(first)
        } else {
            after("num").or_else(|| after("abstractNum")).map(|i| i + 1)
        };
        let at = at.unwrap_or(root.children.len());
        root.children.insert(at, node);
    }
    Ok(())
}
