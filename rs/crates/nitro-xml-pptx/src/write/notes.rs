// SPDX-License-Identifier: MIT
//! Speaker-notes parts (#541): rewrite an existing `notesSlide` body, or create
//! the notes slide (plus a notes master and its theme when the deck has none)
//! with its relationships and content types.

use std::collections::BTreeSet;

use indexmap::IndexMap;

use nitro_xml_opc::opc::rel_types::{NOTES_SLIDE, THEME};
use nitro_xml_opc::opc::{Package, RelMode, Relationship};
use nitro_xml_opc::write::PackageWriter;

const NOTES_MASTER_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesMaster";
const SLIDE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";
const NOTES_SLIDE_CT: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml";
const NOTES_MASTER_CT: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml";
const THEME_CT: &str = "application/vnd.openxmlformats-officedocument.theme+xml";

const NS_DECL: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
const XML_DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;

/// One part the notes pass wants in the output package.
struct PartOut {
    name: String,
    xml: String,
    content_type: Option<&'static str>,
}

/// Package-level notes state: the notes master (existing or created once), the
/// presentation XML and relationships it may change, and the parts to write.
pub(super) struct NotesWriter {
    pres_xml: String,
    pres_rels: IndexMap<String, Relationship>,
    pres_changed: bool,
    /// Notes master part name (existing, or created by this save).
    master_part: Option<String>,
    used_parts: BTreeSet<String>,
    outs: Vec<PartOut>,
}

impl NotesWriter {
    pub(super) fn new(
        pres_xml: String,
        pres_rels: IndexMap<String, Relationship>,
        used_parts: BTreeSet<String>,
    ) -> Self {
        let master_part = pres_rels
            .values()
            .find(|r| r.type_ == NOTES_MASTER_REL)
            .map(|r| resolve("ppt/presentation.xml", &r.target));
        Self {
            pres_xml,
            pres_rels,
            pres_changed: false,
            master_part,
            used_parts,
            outs: Vec::new(),
        }
    }

    pub(super) fn pres_xml(&self) -> &str {
        &self.pres_xml
    }

    pub(super) fn pres_rels(&self) -> &IndexMap<String, Relationship> {
        &self.pres_rels
    }

    pub(super) fn pres_changed(&self) -> bool {
        self.pres_changed
    }

    /// Apply `text` as the notes of the slide stored at `slide_part` whose
    /// relationships are `rels`. Returns true when `rels` gained a notes slide
    /// relationship and so must be written back.
    pub(super) fn apply(
        &mut self,
        pkg: &mut Package<'_>,
        slide_part: &str,
        rels: &mut IndexMap<String, Relationship>,
        text: &str,
    ) -> Result<bool, String> {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if let Some(rel) = rels.values().find(|r| r.type_ == NOTES_SLIDE) {
            let notes_part = resolve(slide_part, &rel.target);
            let xml = pkg
                .take_text(&notes_part)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("missing notes part {notes_part}"))?;
            let next = rewrite_notes_xml(&xml, &text)?;
            self.outs.push(PartOut {
                name: notes_part,
                xml: next,
                content_type: None,
            });
            return Ok(false);
        }
        if text.trim().is_empty() {
            // Nothing to say and no notes part to clear.
            return Ok(false);
        }
        let master = self.ensure_master(pkg)?;
        let notes_part = alloc_numbered(&mut self.used_parts, "ppt/notesSlides/notesSlide", ".xml");
        let slide_file = file_name(slide_part);
        let master_file = file_name(&master);
        let notes_rels = format!(
            "{XML_DECL}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"{NOTES_MASTER_REL}\" Target=\"../notesMasters/{master_file}\"/>\
<Relationship Id=\"rId2\" Type=\"{SLIDE_REL}\" Target=\"../slides/{slide_file}\"/></Relationships>"
        );
        self.outs.push(PartOut {
            name: notes_part.clone(),
            xml: new_notes_slide_xml(&text),
            content_type: Some(NOTES_SLIDE_CT),
        });
        self.outs.push(PartOut {
            name: rels_name(&notes_part),
            xml: notes_rels,
            content_type: None,
        });
        let rid = next_rid(rels);
        rels.insert(
            rid.clone(),
            Relationship {
                id: rid,
                type_: NOTES_SLIDE.to_owned(),
                target: format!("../notesSlides/{}", file_name(&notes_part)),
                mode: RelMode::Internal,
            },
        );
        Ok(true)
    }

    /// Part name of the notes master, creating it (and its theme) when the deck has none.
    fn ensure_master(&mut self, pkg: &mut Package<'_>) -> Result<String, String> {
        if let Some(existing) = self.master_part.clone() {
            self.ensure_master_id_list()?;
            return Ok(existing);
        }
        let theme_rel = self
            .pres_rels
            .values()
            .find(|r| r.type_ == THEME)
            .ok_or_else(|| {
                "cannot add speaker notes: the presentation has no theme to base a notes master on"
                    .to_owned()
            })?;
        let theme_src = resolve("ppt/presentation.xml", &theme_rel.target);
        let theme_xml = pkg
            .take_text(&theme_src)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("missing theme part {theme_src}"))?;
        let theme_part = alloc_numbered(&mut self.used_parts, "ppt/theme/theme", ".xml");
        let master_part =
            alloc_numbered(&mut self.used_parts, "ppt/notesMasters/notesMaster", ".xml");
        let (cx, cy) = notes_size(&self.pres_xml);
        self.outs.push(PartOut {
            name: master_part.clone(),
            xml: new_notes_master_xml(cx, cy),
            content_type: Some(NOTES_MASTER_CT),
        });
        self.outs.push(PartOut {
            name: rels_name(&master_part),
            xml: format!(
                "{XML_DECL}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"{THEME}\" Target=\"../theme/{}\"/></Relationships>",
                file_name(&theme_part)
            ),
            content_type: None,
        });
        self.outs.push(PartOut {
            name: theme_part,
            xml: theme_xml,
            content_type: Some(THEME_CT),
        });
        let rid = next_rid(&self.pres_rels);
        self.pres_rels.insert(
            rid.clone(),
            Relationship {
                id: rid,
                type_: NOTES_MASTER_REL.to_owned(),
                target: format!("notesMasters/{}", file_name(&master_part)),
                mode: RelMode::Internal,
            },
        );
        self.pres_changed = true;
        self.master_part = Some(master_part.clone());
        self.ensure_master_id_list()?;
        Ok(master_part)
    }

    /// `p:notesMasterIdLst` must reference the notes master or PowerPoint repairs the file.
    fn ensure_master_id_list(&mut self) -> Result<(), String> {
        if self.pres_xml.contains("<p:notesMasterIdLst") {
            return Ok(());
        }
        let rid = self
            .pres_rels
            .values()
            .find(|r| r.type_ == NOTES_MASTER_REL)
            .map(|r| r.id.clone())
            .ok_or_else(|| "notes master relationship missing".to_owned())?;
        let entry = format!(
            "<p:notesMasterIdLst><p:notesMasterId r:id=\"{}\"/></p:notesMasterIdLst>",
            xml_escape(&rid)
        );
        // Schema order: sldMasterIdLst, notesMasterIdLst, handoutMasterIdLst, sldIdLst.
        let at = self
            .pres_xml
            .find("</p:sldMasterIdLst>")
            .map(|i| i + "</p:sldMasterIdLst>".len())
            .or_else(|| self.pres_xml.find("<p:sldMasterIdLst/>").map(|i| i + 19))
            .ok_or_else(|| "presentation has no sldMasterIdLst".to_owned())?;
        self.pres_xml.insert_str(at, &entry);
        self.pres_changed = true;
        Ok(())
    }

    /// Queue the notes parts (and content types) on `writer`.
    pub(super) fn commit(&mut self, writer: &mut PackageWriter<'_>) {
        for out in self.outs.drain(..) {
            writer.add_text(out.name, out.xml, out.content_type);
        }
    }
}

fn next_rid(rels: &IndexMap<String, Relationship>) -> String {
    let mut next = 1u32;
    for id in rels.keys() {
        if let Some(n) = id.strip_prefix("rId").and_then(|n| n.parse::<u32>().ok()) {
            next = next.max(n + 1);
        }
    }
    format!("rId{next}")
}

fn alloc_numbered(used: &mut BTreeSet<String>, prefix: &str, suffix: &str) -> String {
    let mut n = 1u32;
    loop {
        let name = format!("{prefix}{n}{suffix}");
        if used.insert(name.clone()) {
            return name;
        }
        n += 1;
    }
}

fn file_name(part: &str) -> &str {
    part.rsplit('/').next().unwrap_or(part)
}

fn rels_name(part: &str) -> String {
    let dir = &part[..part.len() - file_name(part).len()];
    format!("{dir}_rels/{}.rels", file_name(part))
}

/// Resolve a relationship `target` against the part that owns it.
fn resolve(owner: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_owned();
    }
    let mut parts: Vec<&str> = owner.split('/').collect();
    parts.pop();
    for seg in target.split('/') {
        match seg {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn notes_size(pres_xml: &str) -> (i64, i64) {
    let read = |name: &str| -> Option<i64> {
        let at = pres_xml.find("<p:notesSz")?;
        let tag = &pres_xml[at..at + pres_xml[at..].find('>')?];
        let key = format!("{name}=\"");
        let i = tag.find(&key)? + key.len();
        tag[i..tag[i..].find('"')? + i].parse().ok()
    };
    (
        read("cx").unwrap_or(6_858_000),
        read("cy").unwrap_or(9_144_000),
    )
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if (c as u32) < 0x20 && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// `a:p` list for `text` (one paragraph per line).
fn paragraphs_xml(text: &str) -> String {
    let mut out = String::new();
    for line in text.split('\n') {
        if line.is_empty() {
            out.push_str("<a:p><a:endParaRPr lang=\"en-US\"/></a:p>");
        } else {
            out.push_str("<a:p><a:r><a:rPr lang=\"en-US\" dirty=\"0\"/><a:t>");
            out.push_str(&xml_escape(line));
            out.push_str("</a:t></a:r></a:p>");
        }
    }
    out
}

fn body_shape_xml(id: u32, text: &str) -> String {
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Notes Placeholder {n}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr>\
<p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/>\
<p:txBody><a:bodyPr/><a:lstStyle/>{}</p:txBody></p:sp>",
        paragraphs_xml(text),
        n = id - 1
    )
}

fn new_notes_slide_xml(text: &str) -> String {
    format!(
        "{XML_DECL}<p:notes {NS_DECL}><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
<p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>\
<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Slide Image Placeholder 1\"/><p:cNvSpPr><a:spLocks noGrp=\"1\" noRot=\"1\" noChangeAspect=\"1\"/></p:cNvSpPr>\
<p:nvPr><p:ph type=\"sldImg\"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp>{}</p:spTree></p:cSld>\
<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>",
        body_shape_xml(3, text)
    )
}

fn new_notes_master_xml(cx: i64, cy: i64) -> String {
    // PowerPoint's own proportions for a 6858000 x 9144000 notes page.
    let sx = |v: i64| v * cx / 6_858_000;
    let sy = |v: i64| v * cy / 9_144_000;
    format!(
        "{XML_DECL}<p:notesMaster {NS_DECL}><p:cSld><p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg><p:spTree>\
<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
<p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>\
<p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"Slide Image Placeholder 1\"/><p:cNvSpPr><a:spLocks noGrp=\"1\" noRot=\"1\" noChangeAspect=\"1\"/></p:cNvSpPr>\
<p:nvPr><p:ph type=\"sldImg\" idx=\"2\"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm>\
<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/><a:ln w=\"12700\"><a:solidFill><a:prstClr val=\"black\"/></a:solidFill></a:ln></p:spPr></p:sp>\
<p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"Notes Placeholder 2\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr>\
<p:nvPr><p:ph type=\"body\" sz=\"quarter\" idx=\"3\"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm>\
<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr>\
<p:txBody><a:bodyPr vert=\"horz\" lIns=\"91440\" tIns=\"45720\" rIns=\"91440\" bIns=\"45720\" rtlCol=\"0\"/><a:lstStyle/>\
<a:p><a:pPr lvl=\"0\"/><a:r><a:rPr lang=\"en-US\"/><a:t>Click to edit Master text styles</a:t></a:r></a:p></p:txBody></p:sp>\
</p:spTree></p:cSld>\
<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>\
</p:notesMaster>",
        sx(685_800),
        sy(1_143_000),
        sx(5_486_400),
        sy(3_086_100),
        sx(685_800),
        sy(4_400_550),
        sx(5_486_400),
        sy(3_600_450),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Body,
    Field,
    Other,
}

/// `(start, end)` byte ranges of every `<p:sp ...>...</p:sp>` in `xml`.
fn shape_ranges(xml: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(rel) = xml[from..].find("<p:sp") {
        let start = from + rel;
        let after = xml.as_bytes().get(start + 5).copied();
        if !matches!(after, Some(b'>') | Some(b' ') | Some(b'\n') | Some(b'\t')) {
            from = start + 5;
            continue;
        }
        let Some(end_rel) = xml[start..].find("</p:sp>") else {
            break;
        };
        let end = start + end_rel + "</p:sp>".len();
        out.push((start, end));
        from = end;
    }
    out
}

fn shape_role(sp: &str) -> Role {
    let Some(at) = sp.find("<p:ph") else {
        return Role::Other;
    };
    let tag_end = sp[at..].find('>').map_or(sp.len(), |i| at + i);
    let tag = &sp[at..tag_end];
    let ty = tag
        .find("type=\"")
        .and_then(|i| {
            let rest = &tag[i + 6..];
            rest.find('"')
                .map(|e| rest[..e].trim().to_ascii_lowercase())
        })
        .unwrap_or_default();
    if ty.is_empty() || ty == "body" {
        Role::Body
    } else if matches!(ty.as_str(), "sldimg" | "sldnum" | "dt" | "hdr" | "ftr") {
        Role::Field
    } else {
        Role::Other
    }
}

/// End offset of the first element named `name` (`a:lstStyle`, `a:bodyPr`) inside `s`.
fn element_end(s: &str, name: &str) -> Option<usize> {
    let open = format!("<{name}");
    let mut from = 0;
    loop {
        let at = from + s[from..].find(&open)?;
        match s.as_bytes().get(at + open.len()) {
            Some(b'>') | Some(b'/') | Some(b' ') => {
                let gt = at + s[at..].find('>')?;
                if s.as_bytes()[gt - 1] == b'/' {
                    return Some(gt + 1);
                }
                let close = format!("</{name}>");
                return Some(at + s[at..].find(&close)? + close.len());
            }
            _ => from = at + open.len(),
        }
    }
}

/// Replace the paragraphs of one `<p:sp>` slice, keeping `bodyPr` and `lstStyle`.
fn replace_shape_text(sp: &str, text: &str) -> Result<String, String> {
    let paras = paragraphs_xml(text);
    let Some(tx_at) = sp.find("<p:txBody") else {
        let end = sp.rfind("</p:sp>").ok_or("malformed notes shape")?;
        return Ok(format!(
            "{}<p:txBody><a:bodyPr/><a:lstStyle/>{paras}</p:txBody>{}",
            &sp[..end],
            &sp[end..]
        ));
    };
    let tx_open_end = tx_at + sp[tx_at..].find('>').ok_or("malformed txBody")? + 1;
    let tx_close = sp.rfind("</p:txBody>").ok_or("malformed txBody")?;
    let inner = &sp[tx_open_end..tx_close];
    let keep = element_end(inner, "a:lstStyle")
        .or_else(|| element_end(inner, "a:bodyPr"))
        .unwrap_or(0);
    let head = if keep == 0 {
        "<a:bodyPr/><a:lstStyle/>"
    } else {
        &inner[..keep]
    };
    Ok(format!(
        "{}{head}{paras}{}",
        &sp[..tx_open_end],
        &sp[tx_close..]
    ))
}

/// Start of the next `<name ...>` or `<name/>` at or after `from` (tag name must end at `>`, `/` or space).
fn tag_start(s: &str, name: &str, from: usize) -> Option<usize> {
    let open = format!("<{name}");
    let mut at = from;
    loop {
        let i = at + s.get(at..)?.find(&open)?;
        match s.as_bytes().get(i + open.len()) {
            Some(b'>') | Some(b'/') | Some(b' ') | Some(b'\n') | Some(b'\t') => return Some(i),
            _ => at = i + open.len(),
        }
    }
}

/// `(start, end)` of the first element `name` in `s`, self-closing or with a close tag.
fn element_span(s: &str, name: &str) -> Option<(usize, usize)> {
    let at = tag_start(s, name, 0)?;
    let end = element_end(&s[at..], name)? + at;
    Some((at, end))
}

fn unescape(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(semi) = rest.find(';') else { break };
        let ent = &rest[1..semi];
        let ch = match ent {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Paragraph text the way the reader sees it: run/field text, then one `\n` per `a:br`.
fn para_text(p: &str) -> String {
    let mut out = String::new();
    let mut from = 0;
    while let Some(i) = tag_start(p, "a:t", from) {
        let gt = i + p[i..].find('>').unwrap_or(0);
        from = gt + 1;
        if p.as_bytes().get(gt.wrapping_sub(1)) == Some(&b'/') {
            continue;
        }
        let Some(close) = p[from..].find("</a:t>") else {
            break;
        };
        out.push_str(&unescape(&p[from..from + close]));
        from += close;
    }
    let mut from = 0;
    while let Some(i) = tag_start(p, "a:br", from) {
        out.push('\n');
        from = i + 5;
    }
    out
}

/// `(a:pPr xml, rPr xml)` a replacement paragraph inherits from `p`: its `a:pPr` and its
/// first run's `a:rPr` (or its `a:endParaRPr` when it has no run).
fn para_format(p: &str) -> (String, Option<String>) {
    let ppr = element_span(p, "a:pPr")
        .map(|(s, e)| p[s..e].to_owned())
        .unwrap_or_default();
    let run_rpr = tag_start(p, "a:r", 0).and_then(|r| {
        let end = p[r..].find("</a:r>").map_or(p.len(), |e| r + e);
        element_span(&p[r..end], "a:rPr").map(|(s, e)| p[r + s..r + e].to_owned())
    });
    let rpr = run_rpr.or_else(|| {
        element_span(p, "a:endParaRPr").map(|(s, e)| {
            p[s..e]
                .replacen("<a:endParaRPr", "<a:rPr", 1)
                .replace("</a:endParaRPr>", "</a:rPr>")
        })
    });
    (ppr, rpr)
}

fn para_xml(line: &str, fmt: &(String, Option<String>)) -> String {
    let (ppr, rpr) = fmt;
    if line.is_empty() {
        let end = match rpr {
            Some(r) => r
                .replacen("<a:rPr", "<a:endParaRPr", 1)
                .replace("</a:rPr>", "</a:endParaRPr>"),
            None => "<a:endParaRPr lang=\"en-US\"/>".to_owned(),
        };
        return format!("<a:p>{ppr}{end}</a:p>");
    }
    let rpr = rpr
        .clone()
        .unwrap_or_else(|| "<a:rPr lang=\"en-US\" dirty=\"0\"/>".to_owned());
    format!(
        "<a:p>{ppr}<a:r>{rpr}<a:t>{}</a:t></a:r></a:p>",
        xml_escape(line)
    )
}

struct Para {
    shape: usize,
    s: usize,
    e: usize,
    lines: Vec<String>,
    fmt: (String, Option<String>),
}

/// Byte ranges of the `a:p` children of the text body of `xml[sp.0..sp.1]` (absolute offsets).
fn para_ranges(xml: &str, sp: (usize, usize)) -> Vec<(usize, usize)> {
    let body = &xml[sp.0..sp.1];
    let Some(tx_at) = body.find("<p:txBody") else {
        return Vec::new();
    };
    let tx_end = body.rfind("</p:txBody>").unwrap_or(body.len());
    let mut from = tx_at;
    let head_end = body[tx_at..tx_end]
        .find('>')
        .map_or(tx_at, |i| tx_at + i + 1);
    let inner = &body[head_end..tx_end];
    let keep = element_end(inner, "a:lstStyle")
        .or_else(|| element_end(inner, "a:bodyPr"))
        .unwrap_or(0);
    from = from.max(head_end + keep);
    let mut out = Vec::new();
    while let Some(i) = tag_start(&body[..tx_end], "a:p", from) {
        let Some(gt) = body[i..].find('>') else { break };
        let end = if body.as_bytes()[i + gt - 1] == b'/' {
            i + gt + 1
        } else {
            match body[i..].find("</a:p>") {
                Some(c) => i + c + "</a:p>".len(),
                None => break,
            }
        };
        out.push((sp.0 + i, sp.0 + end));
        from = end;
    }
    out
}

/// Longest-common-subsequence match of `old` to `new` lines (compared trimmed):
/// `m[i] = Some(j)` when old line `i` is kept as new line `j`.
fn match_lines(old: &[String], new: &[String]) -> Result<Vec<Option<usize>>, String> {
    let eq = |a: &String, b: &String| a.trim() == b.trim();
    let mut m = vec![None; old.len()];
    let mut lo = 0;
    while lo < old.len() && lo < new.len() && eq(&old[lo], &new[lo]) {
        m[lo] = Some(lo);
        lo += 1;
    }
    let (mut oh, mut nh) = (old.len(), new.len());
    while oh > lo && nh > lo && eq(&old[oh - 1], &new[nh - 1]) {
        m[oh - 1] = Some(nh - 1);
        oh -= 1;
        nh -= 1;
    }
    let (n, k) = (oh - lo, nh - lo);
    if n == 0 || k == 0 {
        return Ok(m);
    }
    if n.saturating_mul(k) > 4_000_000 {
        return Err("notes too long to edit paragraph by paragraph".into());
    }
    let w = k + 1;
    let mut t = vec![0u32; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..k).rev() {
            t[i * w + j] = if eq(&old[lo + i], &new[lo + j]) {
                t[(i + 1) * w + j + 1] + 1
            } else {
                t[(i + 1) * w + j].max(t[i * w + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n && j < k {
        if eq(&old[lo + i], &new[lo + j]) {
            m[lo + i] = Some(lo + j);
            i += 1;
            j += 1;
        } else if t[(i + 1) * w + j] >= t[i * w + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    Ok(m)
}

/// Rewrite the speaker-notes body of an existing `p:notes` part.
///
/// Only body placeholders (`p:ph type="body"`) are touched; every other shape is
/// kept byte for byte. The reader merges the text of all body shapes, so the
/// edit is diffed against that merged text line by line and mapped back: a
/// paragraph whose lines are unchanged keeps its XML, a changed paragraph is
/// rewritten with the `a:pPr` and first-run `a:rPr` of the paragraph it replaces,
/// and a shape never ends up without a paragraph. A page with no body placeholder
/// edits the plain text shapes the reader falls back to; one with neither gets a new
/// body placeholder.
#[allow(unused_assignments)]
fn rewrite_notes_xml(xml: &str, text: &str) -> Result<String, String> {
    if !xml.contains("<p:cSld") || !xml.contains("</p:spTree>") {
        return Err("notes slide uses unexpected markup (no p:cSld/p:spTree)".into());
    }
    let ranges = shape_ranges(xml);
    // The shapes the reader shows as the notes: body placeholders, else (a page with none)
    // its plain text shapes. Nothing else is ever touched.
    let roles: Vec<Role> = ranges
        .iter()
        .map(|&(s, e)| shape_role(&xml[s..e]))
        .collect();
    let want = if roles.contains(&Role::Body) {
        Role::Body
    } else {
        Role::Other
    };
    let bodies: Vec<(usize, usize)> = ranges
        .iter()
        .zip(&roles)
        .filter(|(_, r)| **r == want)
        .map(|(range, _)| *range)
        .collect();
    if bodies.is_empty() {
        let at = xml
            .rfind("</p:spTree>")
            .ok_or("notes slide has no spTree")?;
        let max_id = xml
            .match_indices("<p:cNvPr id=\"")
            .filter_map(|(i, m)| {
                let rest = &xml[i + m.len()..];
                rest[..rest.find('"')?].parse::<u32>().ok()
            })
            .max()
            .unwrap_or(1);
        return Ok(format!(
            "{}{}{}",
            &xml[..at],
            body_shape_xml(max_id + 1, text),
            &xml[at..]
        ));
    }

    // Paragraphs the reader sees: per shape, from the first to the last non-blank one.
    let mut paras: Vec<Para> = Vec::new();
    for (si, &sp) in bodies.iter().enumerate() {
        let all: Vec<Para> = para_ranges(xml, sp)
            .into_iter()
            .map(|(s, e)| Para {
                shape: si,
                s,
                e,
                lines: para_text(&xml[s..e])
                    .split('\n')
                    .map(str::to_owned)
                    .collect(),
                fmt: para_format(&xml[s..e]),
            })
            .collect();
        let blank = |p: &Para| p.lines.iter().all(|l| l.trim().is_empty());
        let Some(first) = all.iter().position(|p| !blank(p)) else {
            continue;
        };
        let last = all.iter().rposition(|p| !blank(p)).unwrap_or(first);
        paras.extend(all.into_iter().skip(first).take(last - first + 1));
    }
    let trimmed = text.trim();
    let new_lines: Vec<String> = if trimmed.is_empty() {
        Vec::new()
    } else {
        trimmed.split('\n').map(str::to_owned).collect()
    };
    if paras.is_empty() {
        // Every body shape is blank: the first one takes the text, the rest are untouched.
        let (s, e) = bodies[0];
        return Ok(format!(
            "{}{}{}",
            &xml[..s],
            replace_shape_text(&xml[s..e], text)?,
            &xml[e..]
        ));
    }
    let mut old: Vec<String> = Vec::new();
    let mut owner: Vec<usize> = Vec::new();
    for (pi, p) in paras.iter().enumerate() {
        for l in &p.lines {
            old.push(l.clone());
            owner.push(pi);
        }
    }
    let m = match_lines(&old, &new_lines)?;
    if old.len() == new_lines.len() && m.iter().enumerate().all(|(i, j)| *j == Some(i)) {
        return Ok(xml.to_owned());
    }
    // A paragraph is kept as is only when all its lines match, in order and adjacent.
    let clean: Vec<bool> = (0..paras.len())
        .map(|pi| {
            let idx: Vec<usize> = (0..old.len()).filter(|&i| owner[i] == pi).collect();
            idx.iter().all(|&i| m[i].is_some())
                && idx
                    .windows(2)
                    .all(|w| m[w[1]].unwrap_or(0) == m[w[0]].unwrap_or(0) + 1)
        })
        .collect();

    let mut repl: Vec<Option<String>> = vec![None; paras.len()];
    let mut after: Vec<String> = vec![String::new(); paras.len()];
    let mut before_first = String::new();
    let mut g_old: Vec<usize> = Vec::new();
    let mut g_new: Vec<String> = Vec::new();
    let mut last: Option<usize> = None;
    let mut kept_emitted = vec![false; paras.len()];

    macro_rules! flush {
        () => {
            if !g_old.is_empty() {
                let n = g_old.len();
                let mut pieces: Vec<String> = vec![String::new(); n];
                for (i, line) in g_new.iter().enumerate() {
                    pieces[i.min(n - 1)].push_str(&para_xml(line, &paras[g_old[i.min(n - 1)]].fmt));
                }
                for (i, &p) in g_old.iter().enumerate() {
                    repl[p] = Some(std::mem::take(&mut pieces[i]));
                }
                last = g_old.last().copied();
            } else if !g_new.is_empty() {
                match last {
                    Some(p) => {
                        for line in &g_new {
                            after[p].push_str(&para_xml(line, &paras[p].fmt));
                        }
                    }
                    None => {
                        for line in &g_new {
                            before_first.push_str(&para_xml(line, &paras[0].fmt));
                        }
                    }
                }
            }
            g_old.clear();
            g_new.clear();
        };
    }
    let add_old = |g: &mut Vec<usize>, p: usize| {
        if g.last() != Some(&p) {
            g.push(p);
        }
    };
    let mut j = 0;
    for i in 0..old.len() {
        match m[i] {
            Some(nj) => {
                while j < nj {
                    g_new.push(new_lines[j].clone());
                    j += 1;
                }
                let p = owner[i];
                if clean[p] {
                    if !kept_emitted[p] {
                        flush!();
                        kept_emitted[p] = true;
                        last = Some(p);
                    }
                } else {
                    add_old(&mut g_old, p);
                    g_new.push(new_lines[nj].clone());
                }
                j = nj + 1;
            }
            None => add_old(&mut g_old, owner[i]),
        }
    }
    while j < new_lines.len() {
        g_new.push(new_lines[j].clone());
        j += 1;
    }
    flush!();

    // A shape never loses its last paragraph.
    for (si, &sp) in bodies.iter().enumerate() {
        let mine: Vec<usize> = (0..paras.len()).filter(|&p| paras[p].shape == si).collect();
        let Some(&first) = mine.first() else { continue };
        let all_gone = mine
            .iter()
            .all(|&p| matches!(&repl[p], Some(r) if r.is_empty()) && after[p].is_empty());
        let has_outside = para_ranges(xml, sp).len() > mine.len();
        if all_gone
            && !has_outside
            && !(paras[first].shape == paras[0].shape && !before_first.is_empty())
        {
            repl[first] = Some(para_xml("", &paras[first].fmt));
        }
    }

    let mut out = String::with_capacity(xml.len() + text.len());
    let mut cursor = 0;
    for (pi, p) in paras.iter().enumerate() {
        if repl[pi].is_none() && after[pi].is_empty() && !(pi == 0 && !before_first.is_empty()) {
            continue;
        }
        out.push_str(&xml[cursor..p.s]);
        if pi == 0 {
            out.push_str(&before_first);
        }
        match &repl[pi] {
            Some(r) => out.push_str(r),
            None => out.push_str(&xml[p.s..p.e]),
        }
        out.push_str(&after[pi]);
        cursor = p.e;
    }
    out.push_str(&xml[cursor..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::host::PptxHost;
    use crate::presentation::Presentation;
    use crate::write::save_pptx;
    use nitro_xml_opc::opc::parse_relationships;
    use nitro_xml_opc::write::PackageWriter;
    use nitro_xml_opc::xml::parse_xml_str;

    const WITH_MASTER: &[u8] =
        include_bytes!("../../../../../fixtures/generated/pptx/painter_notes_print.pptx");
    const NO_MASTER: &[u8] =
        include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");

    fn text_of(pkg: &[u8], name: &str) -> String {
        Package::open(pkg)
            .expect("open")
            .text(name)
            .expect("read")
            .unwrap_or_else(|| panic!("missing part {name}"))
            .to_owned()
    }

    fn notes_after_reopen(pkg: &[u8]) -> Vec<Option<String>> {
        PptxHost::open(pkg)
            .expect("reopen")
            .slides
            .iter()
            .map(|s| s.notes.clone())
            .collect()
    }

    /// Package-level validity PowerPoint enforces before it stops asking to repair:
    /// well-formed XML, a content type for every part, every internal relationship
    /// resolving, and notes pages linked to both their slide and a notes master that
    /// `p:notesMasterIdLst` lists.
    fn assert_package_valid(bytes: &[u8]) {
        let mut pkg = Package::open(bytes).expect("open saved");
        let names: Vec<String> = pkg.part_names().map(str::to_owned).collect();
        let types = pkg.content_types().clone();
        for name in &names {
            if name == "[Content_Types].xml" {
                continue;
            }
            let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            assert!(
                types.overrides.contains_key(&format!("/{name}"))
                    || types.defaults.contains_key(&ext),
                "no content type for {name}"
            );
            if name.ends_with(".xml") || name.ends_with(".rels") {
                let xml = pkg.text(name).expect("read").expect("present").to_owned();
                parse_xml_str(&xml).unwrap_or_else(|e| panic!("{name} not well-formed: {e}"));
            }
            if let Some(rels_src) = name.strip_suffix(".rels") {
                let owner = rels_owner(rels_src);
                assert!(
                    names.contains(&owner) || owner.is_empty(),
                    "{name} has no owner"
                );
                let xml = pkg.text(name).expect("read").expect("present").to_owned();
                let rels = parse_relationships(Some(&xml)).expect("rels");
                for rel in rels.values().filter(|r| r.mode == RelMode::Internal) {
                    let target = resolve(&owner, &rel.target);
                    assert!(names.contains(&target), "{name}: dangling target {target}");
                }
            }
        }
        for name in names
            .iter()
            .filter(|n| n.starts_with("ppt/notesSlides/") && n.ends_with(".xml"))
        {
            let rels_xml = pkg
                .text(&rels_name(name))
                .expect("read")
                .expect("rels")
                .to_owned();
            let rels = parse_relationships(Some(&rels_xml)).expect("rels");
            assert!(
                rels.values().any(|r| r.type_ == NOTES_MASTER_REL),
                "{name}: no master"
            );
            assert!(
                rels.values().any(|r| r.type_ == SLIDE_REL),
                "{name}: no slide"
            );
            assert_eq!(
                types.overrides.get(&format!("/{name}")).map(String::as_str),
                Some(NOTES_SLIDE_CT)
            );
        }
        let pres = pkg
            .text("ppt/presentation.xml")
            .expect("read")
            .expect("pres")
            .to_owned();
        let pres_rels = pkg.rels("ppt/presentation.xml").expect("rels").clone();
        let has_master = pres_rels.values().any(|r| r.type_ == NOTES_MASTER_REL);
        if has_master {
            let rid = &pres_rels
                .values()
                .find(|r| r.type_ == NOTES_MASTER_REL)
                .expect("master rel")
                .id;
            assert!(
                pres.contains(&format!("<p:notesMasterId r:id=\"{rid}\"/>")),
                "notesMasterIdLst does not reference {rid}: {pres}"
            );
            let master_at = pres.find("<p:notesMasterIdLst").expect("idlst");
            assert!(
                master_at < pres.find("<p:sldIdLst").expect("sldIdLst"),
                "idlst order"
            );
        }
    }

    /// `WITH_MASTER` plus what PowerPoint writes: a presentation relationship to the
    /// notes master and, when `id_list`, `p:notesMasterIdLst`.
    fn deck_with_master(id_list: bool) -> Vec<u8> {
        let rels = text_of(WITH_MASTER, "ppt/_rels/presentation.xml.rels").replace(
            "</Relationships>",
            &format!("<Relationship Id=\"rId4\" Type=\"{NOTES_MASTER_REL}\" Target=\"notesMasters/notesMaster1.xml\"/></Relationships>"),
        );
        let mut pres = text_of(WITH_MASTER, "ppt/presentation.xml");
        if id_list {
            pres = pres.replace(
                "</p:sldMasterIdLst>",
                "</p:sldMasterIdLst><p:notesMasterIdLst><p:notesMasterId r:id=\"rId4\"/></p:notesMasterIdLst>",
            );
        }
        let mut writer = PackageWriter::open(WITH_MASTER).expect("writer");
        writer.replace("ppt/_rels/presentation.xml.rels", rels.into_bytes());
        writer.replace("ppt/presentation.xml", pres.into_bytes());
        writer.finish().expect("finish")
    }

    fn rels_owner(rels_part: &str) -> String {
        // ppt/slides/_rels/slide1.xml -> ppt/slides/slide1.xml ("_rels/.rels" has no owner).
        let Some((dir, file)) = rels_part.rsplit_once('/') else {
            return String::new();
        };
        let Some(dir) = dir.strip_suffix("_rels") else {
            return String::new();
        };
        if file.is_empty() {
            return String::new();
        }
        format!("{dir}{file}")
    }

    fn set_and_save(bytes: &[u8], slide: u32, text: &str) -> Vec<u8> {
        let mut host = PptxHost::open(bytes).expect("open");
        host.set_notes_text(slide, text).expect("set");
        save_pptx(&host, bytes).expect("save")
    }

    #[test]
    fn catches_edited_existing_notes_not_written_back() {
        // Catches: set_notes_text only changing memory so a saved deck reopens with the old script.
        let saved = set_and_save(&deck_with_master(true), 0, "New script\nsecond & <line>");
        assert_package_valid(&saved);
        assert_eq!(
            notes_after_reopen(&saved),
            vec![Some("New script\nsecond & <line>".to_owned())]
        );
        let notes = text_of(&saved, "ppt/notesSlides/notesSlide1.xml");
        assert!(!notes.contains("Speaker notes"), "{notes}");
        assert_eq!(
            notes.matches("<p:sp>").count(),
            1,
            "no extra shapes: {notes}"
        );
        assert_eq!(
            Package::open(&saved)
                .unwrap()
                .part_names()
                .filter(|n| n.contains("notesSlide"))
                .count(),
            2,
            "edit must reuse the notes part and its rels"
        );
    }

    #[test]
    fn catches_unedited_notes_rewritten() {
        // Catches: a save of an unrelated edit touching notes parts (lossless-save regression).
        let mut host = PptxHost::open(WITH_MASTER).expect("open");
        host.set_shape_text(0, None, Some(0), "x").ok();
        let saved = save_pptx(&host, WITH_MASTER).expect("save");
        assert_eq!(
            text_of(&saved, "ppt/notesSlides/notesSlide1.xml"),
            text_of(WITH_MASTER, "ppt/notesSlides/notesSlide1.xml")
        );
    }

    #[test]
    fn catches_new_notes_on_slide_without_notes_in_deck_with_master() {
        // Catches: notes for a slide with no notesSlide being dropped or given a second notes master.
        let base = deck_with_master(true);
        let mut host = PptxHost::open(&base).expect("open");
        host.add_slide(None).expect("add");
        let with_two = save_pptx(&host, &base).expect("save two slides");
        assert_package_valid(&with_two);
        assert_eq!(
            notes_after_reopen(&with_two),
            vec![Some("Speaker notes".into()), None]
        );

        let saved = set_and_save(&with_two, 1, "Second slide script");
        assert_package_valid(&saved);
        assert_eq!(
            notes_after_reopen(&saved),
            vec![
                Some("Speaker notes".into()),
                Some("Second slide script".into())
            ]
        );
        let pkg = Package::open(&saved).unwrap();
        let masters = pkg
            .part_names()
            .filter(|n| n.starts_with("ppt/notesMasters/") && !n.contains("_rels"))
            .count();
        assert_eq!(masters, 1, "must reuse the existing notes master");
        assert_eq!(
            text_of(&saved, "ppt/notesSlides/notesSlide1.xml"),
            text_of(WITH_MASTER, "ppt/notesSlides/notesSlide1.xml"),
            "first slide's notes are untouched"
        );
    }

    #[test]
    fn catches_master_without_id_list_left_unreferenced() {
        // Catches: reusing a notes master that p:notesMasterIdLst does not list, which PowerPoint repairs.
        let base = deck_with_master(false);
        let mut host = PptxHost::open(&base).expect("open");
        host.add_slide(None).expect("add");
        let two = save_pptx(&host, &base).expect("two");
        let saved = set_and_save(&two, 1, "Needs a master list");
        assert_package_valid(&saved);
        assert_eq!(
            notes_after_reopen(&saved)[1].as_deref(),
            Some("Needs a master list")
        );
    }

    #[test]
    fn catches_new_notes_in_deck_without_notes_master() {
        // Catches: notes added to a deck with no notes master producing a package PowerPoint must repair.
        let saved = set_and_save(NO_MASTER, 2, "Opening remarks");
        assert_package_valid(&saved);
        let notes = notes_after_reopen(&saved);
        assert_eq!(notes[2].as_deref(), Some("Opening remarks"));
        assert!(notes.iter().enumerate().all(|(i, n)| i == 2 || n.is_none()));
        let pkg = Package::open(&saved).unwrap();
        let names: Vec<&str> = pkg.part_names().collect();
        for want in [
            "ppt/notesMasters/notesMaster1.xml",
            "ppt/notesMasters/_rels/notesMaster1.xml.rels",
            "ppt/notesSlides/notesSlide1.xml",
            "ppt/notesSlides/_rels/notesSlide1.xml.rels",
        ] {
            assert!(names.contains(&want), "missing {want}");
        }
        let types = pkg.content_types();
        assert_eq!(
            types
                .overrides
                .get("/ppt/notesMasters/notesMaster1.xml")
                .map(String::as_str),
            Some(NOTES_MASTER_CT)
        );
        let theme_parts: Vec<&&str> = names
            .iter()
            .filter(|n| n.starts_with("ppt/theme/theme") && n.ends_with(".xml"))
            .collect();
        assert!(
            theme_parts.len() >= 2,
            "notes master needs its own theme part: {theme_parts:?}"
        );
        // Slide and the rest of the deck still open.
        let mut pres = Presentation::open(&saved).expect("presentation");
        assert_eq!(pres.slide_count(), 10);
        assert!(pres.slide(2).expect("slide").has_notes);
    }

    #[test]
    fn catches_notes_on_added_and_duplicated_slides() {
        // Catches: duplicated slides sharing the source notes part, or new slides losing their notes.
        let base = deck_with_master(true);
        let mut host = PptxHost::open(&base).expect("open");
        let dup = host.duplicate_slide(0).expect("dup");
        host.set_notes_text(dup, "Duplicate's own notes")
            .expect("set");
        let added = host.add_slide(None).expect("add");
        host.set_notes_text(added, "Brand new").expect("set");
        let saved = save_pptx(&host, &base).expect("save");
        assert_package_valid(&saved);
        assert_eq!(
            notes_after_reopen(&saved),
            vec![
                Some("Speaker notes".into()),
                Some("Duplicate's own notes".into()),
                Some("Brand new".into())
            ]
        );
    }

    #[test]
    fn catches_deleted_slide_leaving_orphan_notes() {
        // Catches: deleting a slide that has notes leaving an unreferenced notesSlide part behind.
        let base = deck_with_master(true);
        let mut host = PptxHost::open(&base).expect("open");
        host.add_slide(None).expect("add");
        host.delete_slide(0).expect("delete");
        let saved = save_pptx(&host, &base).expect("save");
        assert_package_valid(&saved);
        let pkg = Package::open(&saved).unwrap();
        assert!(!pkg.part_names().any(|n| n.starts_with("ppt/notesSlides/")));
    }

    #[test]
    fn catches_notes_edit_text_shape_corruption() {
        // Catches: rewrite_notes_xml mangling a real notes page (placeholders, lstStyle, sldImg) on edit.
        let xml = "<p:notes><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"i\"/><p:nvPr><p:ph type=\"sldImg\"/></p:nvPr></p:nvSpPr></p:sp>\
<p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"n\"/><p:nvPr><p:ph type=\"body\" idx=\"1\"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr><a:normAutofit/></a:bodyPr><a:lstStyle><a:lvl1pPr/></a:lstStyle><a:p><a:r><a:t>old</a:t></a:r></a:p></p:txBody></p:sp>\
<p:sp><p:nvSpPr><p:cNvPr id=\"4\" name=\"d\"/><p:nvPr><p:ph type=\"sldNum\" idx=\"10\"/></p:nvPr></p:nvSpPr><p:txBody><a:bodyPr/><a:p><a:fld><a:t>7</a:t></a:fld></a:p></p:txBody></p:sp>\
</p:spTree></p:cSld></p:notes>";
        let out = rewrite_notes_xml(xml, "a\n\nb").expect("rewrite");
        assert!(out.contains("<a:bodyPr><a:normAutofit/></a:bodyPr><a:lstStyle><a:lvl1pPr/></a:lstStyle><a:p><a:r>"), "{out}");
        assert!(
            out.contains("<a:t>7</a:t>"),
            "slide number field kept: {out}"
        );
        assert!(out.contains("<p:ph type=\"sldImg\"/>"));
        assert!(!out.contains(">old<"));
        assert_eq!(out.matches("<a:endParaRPr").count(), 1);
    }

    #[test]
    fn catches_empty_notes_on_slide_without_notes_creating_parts() {
        // Catches: clearing/never typing notes on a slide with none still adding a notes master and part.
        let saved = set_and_save(NO_MASTER, 0, "  \n ");
        assert!(!Package::open(&saved)
            .unwrap()
            .part_names()
            .any(|n| n.contains("notes")));
    }

    #[test]
    fn catches_real_deck_notes_not_found_on_reopen() {
        // Catches: notes written into a real PowerPoint-authored deck that the reader cannot find again.
        const DECK: &[u8] = include_bytes!("../../../../../demo/samples/deck.pptx");
        let mut host = PptxHost::open(DECK).expect("open");
        host.set_notes_text(0, "Opening remarks").expect("set");
        host.set_notes_text(1, "Second slide").expect("set");
        let saved = save_pptx(&host, DECK).expect("save");
        assert_package_valid(&saved);
        let notes = notes_after_reopen(&saved);
        assert_eq!(notes[0].as_deref(), Some("Opening remarks"));
        assert_eq!(notes[1].as_deref(), Some("Second slide"));
        let mut pres = Presentation::open(&saved).expect("presentation");
        assert_eq!(
            pres.slide(0).expect("slide").notes_text.as_deref(),
            Some("Opening remarks")
        );
    }

    fn notes_page(shapes: &str) -> String {
        format!(
            "<p:notes><p:cSld><p:spTree><p:sp><p:nvSpPr><p:cNvPr id=\"2\" name=\"i\"/><p:nvPr><p:ph type=\"sldImg\"/></p:nvPr></p:nvSpPr></p:sp>{shapes}</p:spTree></p:cSld></p:notes>"
        )
    }

    fn body_sp(id: u32, idx: u32, paras: &str) -> String {
        format!(
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"n{id}\"/><p:nvPr><p:ph type=\"body\" idx=\"{idx}\"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{paras}</p:txBody></p:sp>"
        )
    }

    #[test]
    fn catches_second_body_shape_emptied_on_notes_edit() {
        // Catches: editing merged multi-shape notes emptying or rewriting a body shape whose text did not change.
        let second = body_sp(
            4,
            2,
            "<a:p><a:pPr algn=\"r\"/><a:r><a:rPr b=\"1\" lang=\"fr-FR\"/><a:t>beta</a:t></a:r></a:p>",
        );
        let first = body_sp(3, 1, "<a:p><a:r><a:t>alpha</a:t></a:r></a:p>");
        let xml = notes_page(&format!("{first}{second}"));
        let out = rewrite_notes_xml(&xml, "alpha fixed\nbeta").expect("rewrite");
        assert!(
            out.contains(&second),
            "second shape not byte-identical: {out}"
        );
        assert!(
            out.contains("alpha fixed") && !out.contains(">alpha<"),
            "{out}"
        );
        // Edit that lands in the second shape leaves the first one alone.
        let out = rewrite_notes_xml(&xml, "alpha\nbeta!").expect("rewrite");
        assert!(
            out.contains(&first),
            "first shape not byte-identical: {out}"
        );
        assert!(
            out.contains("<a:pPr algn=\"r\"/><a:r><a:rPr b=\"1\" lang=\"fr-FR\"/><a:t>beta!</a:t>"),
            "{out}"
        );
        // Clearing the notes never leaves a shape without a paragraph.
        let out = rewrite_notes_xml(&xml, "").expect("rewrite");
        for sp in out.split("<p:sp>").skip(2) {
            assert!(sp.contains("<a:p>"), "shape lost its paragraph: {sp}");
            assert!(!sp.contains("<a:t>"), "{sp}");
        }
    }

    #[test]
    fn catches_formatted_unedited_paragraph_rewritten() {
        // Catches: a typo fix in one paragraph flattening the bold run of an untouched neighbour.
        let bold = "<a:p><a:pPr marL=\"171450\" indent=\"-171450\"/><a:r><a:rPr lang=\"en-US\" b=\"1\"><a:solidFill><a:srgbClr val=\"C00000\"/></a:solidFill></a:rPr><a:t>Key point</a:t></a:r><a:r><a:rPr lang=\"en-US\"/><a:t> and more</a:t></a:r></a:p>";
        let xml = notes_page(&body_sp(
            3,
            1,
            &format!("{bold}<a:p><a:r><a:t>teh word</a:t></a:r></a:p>"),
        ));
        let out = rewrite_notes_xml(&xml, "Key point and more\nthe word").expect("rewrite");
        assert!(out.contains(bold), "unedited bold paragraph changed: {out}");
        assert!(
            out.contains("<a:t>the word</a:t>") && !out.contains("teh"),
            "{out}"
        );
        // Inserting a paragraph between two kept ones leaves both byte-identical.
        let two = format!("{bold}<a:p><a:r><a:rPr b=\"1\"/><a:t>tail</a:t></a:r></a:p>");
        let xml = notes_page(&body_sp(3, 1, &two));
        let out = rewrite_notes_xml(&xml, "Key point and more\nmiddle\ntail").expect("rewrite");
        assert!(out.contains(&format!("{bold}<a:p>")), "{out}");
        assert!(
            out.contains("<a:p><a:r><a:rPr b=\"1\"/><a:t>tail</a:t></a:r></a:p>"),
            "{out}"
        );
        assert!(out.contains("<a:t>middle</a:t>"), "{out}");
    }

    #[test]
    fn catches_edited_paragraph_losing_first_run_format() {
        // Catches: an edited paragraph falling back to default formatting instead of the first run's rPr and the pPr.
        let xml = notes_page(&body_sp(
            3,
            1,
            "<a:p><a:pPr lvl=\"1\"/><a:r><a:rPr lang=\"en-GB\" i=\"1\"/><a:t>old</a:t></a:r><a:r><a:rPr b=\"1\"/><a:t> tail</a:t></a:r></a:p>",
        ));
        let out = rewrite_notes_xml(&xml, "new & improved").expect("rewrite");
        assert!(
            out.contains("<a:p><a:pPr lvl=\"1\"/><a:r><a:rPr lang=\"en-GB\" i=\"1\"/><a:t>new &amp; improved</a:t></a:r></a:p>"),
            "{out}"
        );
        assert!(!out.contains("tail"), "{out}");
    }
}
