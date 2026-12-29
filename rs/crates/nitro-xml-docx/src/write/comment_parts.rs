// SPDX-License-Identifier: MIT
//! `word/comments.xml` and its companions on save.
//!
//! The comment list is patched in place as text: comments the edit did not touch keep their
//! bytes (rich formatting, extension attributes), deleted ones go, edited ones get new
//! paragraphs, new ones are appended. `commentsExtended.xml` (threads and resolved state) is
//! rebuilt from the list; `commentsIds.xml` and `commentsExtensible.xml` are kept and only gain
//! or lose the entries of added or deleted comments. Missing parts are created with their
//! relationship and content type.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use nitro_xml_opc::opc::Package;
use nitro_xml_opc::write::PackageWriter;

use crate::edit::host::DocxHost;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const CID: &str = "http://schemas.microsoft.com/office/word/2016/wordml/cid";
const CEX: &str = "http://schemas.microsoft.com/office/word/2018/wordml/cex";

pub const REL_COMMENTS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments";
pub const REL_COMMENTS_EXT: &str =
    "http://schemas.microsoft.com/office/2011/relationships/commentsExtended";
const CT_COMMENTS: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml";
const CT_COMMENTS_EXT: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtended+xml";

const COMMENTS: &str = "word/comments.xml";
const EXTENDED: &str = "word/commentsExtended.xml";
const IDS: &str = "word/commentsIds.xml";
const EXTENSIBLE: &str = "word/commentsExtensible.xml";

/// A relationship the document part must gain.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RelWant {
    pub type_: String,
    pub target: String,
    /// The id the document already names it by (a picture, a link). `None`: one relationship of the type is enough, and
    /// it gets the next free id.
    pub id: Option<String>,
    /// The target is outside the package (a web address).
    pub external: bool,
}

/// What changed in the comment list since open.
pub struct CommentPlan {
    /// Ids that did not exist at open.
    pub new_ids: HashSet<String>,
    /// File ids of comments removed since open.
    pub deleted: HashSet<String>,
    /// Model id -> id written to the file (new comments get fresh numbers).
    pub xml_ids: HashMap<String, String>,
}

impl CommentPlan {
    pub fn xml_id(&self, id: &str) -> String {
        self.xml_ids
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_owned())
    }
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("")
}

fn list(c: &Option<Vec<Value>>) -> &[Value] {
    c.as_deref().unwrap_or(&[])
}

/// Compare the comment list to the one at open.
pub fn plan(host: &DocxHost) -> CommentPlan {
    let base: HashSet<&str> = list(&host.base_comments)
        .iter()
        .map(|c| s(c, "id"))
        .collect();
    let now: HashSet<&str> = list(&host.comments).iter().map(|c| s(c, "id")).collect();
    let mut used: HashSet<String> = base.iter().map(|i| (*i).to_owned()).collect();
    let mut next = used
        .iter()
        .filter_map(|i| i.parse::<u64>().ok())
        .max()
        .map_or(0, |m| m + 1);
    let mut new_ids = HashSet::new();
    let mut xml_ids = HashMap::new();
    for c in list(&host.comments) {
        let id = s(c, "id");
        if base.contains(id) {
            continue;
        }
        new_ids.insert(id.to_owned());
        let file = if id.parse::<u64>().is_ok() && !used.contains(id) {
            id.to_owned()
        } else {
            while used.contains(&next.to_string()) {
                next += 1;
            }
            next.to_string()
        };
        used.insert(file.clone());
        if let Ok(n) = file.parse::<u64>() {
            next = next.max(n + 1);
        }
        xml_ids.insert(id.to_owned(), file);
    }
    let deleted = base
        .iter()
        .filter(|i| !now.contains(**i))
        .map(|i| (*i).to_owned())
        .collect();
    CommentPlan {
        new_ids,
        deleted,
        xml_ids,
    }
}

fn esc(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Prefix `xml` binds to `uri`, if declared.
pub(crate) fn prefix_of(xml: &str, uri: &str) -> Option<String> {
    let at = xml.find(&format!("=\"{uri}\""))?;
    let head = &xml[..at];
    let from = head.rfind("xmlns:")? + "xmlns:".len();
    let p = &head[from..];
    (!p.is_empty() && !p.contains(char::is_whitespace)).then(|| p.to_owned())
}

/// Index of the `>` closing the tag that starts at `from` (quotes respected).
pub(crate) fn tag_end(xml: &str, from: usize) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (i, c) in xml[from..].char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"') | (None, '\'') => quote = Some(c),
            (None, '>') => return Some(from + i),
            _ => {}
        }
    }
    None
}

/// Outer spans of every `<qname ...>...</qname>` (or self-closing) element, in order.
pub(crate) fn spans(xml: &str, qname: &str) -> Vec<(usize, usize)> {
    let open = format!("<{qname}");
    let close = format!("</{qname}>");
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(rel) = xml[at..].find(&open) {
        let start = at + rel;
        let after = xml[start + open.len()..].chars().next();
        if !matches!(after, Some(' ' | '>' | '/' | '\n' | '\r' | '\t')) {
            at = start + open.len();
            continue;
        }
        let Some(gt) = tag_end(xml, start) else { break };
        if xml[..gt].ends_with('/') {
            out.push((start, gt + 1));
            at = gt + 1;
        } else if let Some(c) = xml[gt..].find(&close) {
            let end = gt + c + close.len();
            out.push((start, end));
            at = end;
        } else {
            break;
        }
    }
    out
}

pub(crate) fn attr(tag: &str, qname: &str) -> Option<String> {
    let needle = format!(" {qname}=\"");
    let from = tag.find(&needle)? + needle.len();
    let len = tag[from..].find('"')?;
    Some(tag[from..from + len].to_owned())
}

/// Declare `prefix` -> `uri` on the root element when the file does not bind `uri` yet.
pub(crate) fn ensure_ns(xml: &mut String, prefix: &str, uri: &str) -> String {
    if let Some(p) = prefix_of(xml, uri) {
        return p;
    }
    let root = xml
        .match_indices('<')
        .find(|(i, _)| !matches!(xml[i + 1..].chars().next(), Some('?' | '!')))
        .map(|(i, _)| i);
    if let Some(root) = root {
        if let Some(gt) = tag_end(xml, root) {
            let at = if xml[..gt].ends_with('/') { gt - 1 } else { gt };
            xml.insert_str(at, &format!(" xmlns:{prefix}=\"{uri}\""));
        }
    }
    prefix.to_owned()
}

/// Insert `entries` as the last children of the root `qname`.
pub(crate) fn append_children(xml: &mut String, qname: &str, entries: &str) {
    if entries.is_empty() {
        return;
    }
    let close = format!("</{qname}>");
    if let Some(at) = xml.rfind(&close) {
        xml.insert_str(at, entries);
        return;
    }
    // A self-closing root: open it up.
    if let Some(start) = xml.find(&format!("<{qname}")) {
        if let Some(gt) = tag_end(xml, start) {
            if xml[..gt].ends_with('/') {
                xml.replace_range(gt - 1..=gt, &format!(">{entries}{close}"));
            }
        }
    }
}

fn durable_id(para_id: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in para_id.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    format!("{:08X}", (h & 0x7fff_ffff).max(1))
}

fn paragraphs_xml(wp: &str, w14: &str, text: &str, para_id: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        // Keyed on the last paragraph, as Word does: that is the one entries are linked through.
        let id = if i + 1 == lines.len() {
            format!(" {w14}:paraId=\"{para_id}\"")
        } else {
            String::new()
        };
        out.push_str(&format!(
            "<{wp}:p{id}><{wp}:pPr><{wp}:pStyle {wp}:val=\"CommentText\"/></{wp}:pPr>"
        ));
        if i == 0 {
            out.push_str(&format!(
                "<{wp}:r><{wp}:rPr><{wp}:rStyle {wp}:val=\"CommentReference\"/></{wp}:rPr><{wp}:annotationRef/></{wp}:r>"
            ));
        }
        out.push_str(&format!(
            "<{wp}:r><{wp}:t xml:space=\"preserve\">{}</{wp}:t></{wp}:r></{wp}:p>",
            esc(line)
        ));
    }
    out
}

fn comment_xml(wp: &str, w14: &str, file_id: &str, c: &Value, para_id: &str) -> String {
    let mut tag = format!(
        "<{wp}:comment {wp}:id=\"{}\" {wp}:author=\"{}\"",
        esc(file_id),
        esc(s(c, "author"))
    );
    if !s(c, "date").is_empty() {
        tag.push_str(&format!(" {wp}:date=\"{}\"", esc(s(c, "date"))));
    }
    if !s(c, "initials").is_empty() {
        tag.push_str(&format!(" {wp}:initials=\"{}\"", esc(s(c, "initials"))));
    }
    tag.push('>');
    tag.push_str(&paragraphs_xml(wp, w14, s(c, "text"), para_id));
    tag.push_str(&format!("</{wp}:comment>"));
    tag
}

fn skeleton() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><w:comments xmlns:w=\"{W}\" xmlns:mc=\"{MC}\" xmlns:w14=\"{W14}\" xmlns:w15=\"{W15}\" mc:Ignorable=\"w14 w15\"></w:comments>"
    )
}

/// Add `paraId` to the last paragraph of a comment element (the paragraph entries are keyed by).
fn add_para_id(span_xml: &str, wp: &str, w14: &str, para_id: &str) -> String {
    let open = format!("<{wp}:p");
    let mut last = None;
    let mut at = 0;
    while let Some(rel) = span_xml[at..].find(&open) {
        let i = at + rel;
        if matches!(
            span_xml[i + open.len()..].chars().next(),
            Some(' ' | '>' | '/')
        ) {
            last = Some(i);
        }
        at = i + open.len();
    }
    let Some(i) = last else {
        return span_xml.to_owned();
    };
    let mut out = span_xml.to_owned();
    out.insert_str(i + open.len(), &format!(" {w14}:paraId=\"{para_id}\""));
    out
}

/// True when the comment list differs from open in a way the parts must record.
pub fn changed(host: &DocxHost, plan: &CommentPlan) -> bool {
    let base_by_id: HashMap<&str, &Value> = list(&host.base_comments)
        .iter()
        .map(|c| (s(c, "id"), c))
        .collect();
    !plan.new_ids.is_empty()
        || !plan.deleted.is_empty()
        || list(&host.comments)
            .iter()
            .any(|c| match base_by_id.get(s(c, "id")) {
                Some(b) => {
                    s(b, "text") != s(c, "text")
                        || b.get("resolved").and_then(|v| v.as_bool()).unwrap_or(false)
                            != c.get("resolved").and_then(|v| v.as_bool()).unwrap_or(false)
                }
                None => false,
            })
}

/// Write the comment parts for the current list. Returns the relationships to add.
pub fn write_parts(
    writer: &mut PackageWriter<'_>,
    pkg: &mut Package,
    host: &DocxHost,
    plan: &CommentPlan,
) -> Result<Vec<RelWant>, String> {
    let now = list(&host.comments);
    let base = list(&host.base_comments);
    let base_by_id: HashMap<&str, &Value> = base.iter().map(|c| (s(c, "id"), c)).collect();
    if !changed(host, plan) {
        return Ok(Vec::new());
    }
    let orig = pkg
        .text(COMMENTS)
        .map_err(|e| e.to_string())?
        .map(str::to_owned);
    let orig_ext = pkg
        .text(EXTENDED)
        .map_err(|e| e.to_string())?
        .map(str::to_owned);
    let mut wants = Vec::new();
    let need_ext = orig_ext.is_some()
        || now.iter().any(|c| {
            c.get("parentId").and_then(|v| v.as_str()).is_some()
                || c.get("resolved").and_then(|v| v.as_bool()) == Some(true)
        });

    // Every comment needs a paraId once threads are written.
    let mut para_ids: HashMap<String, String> = HashMap::new();
    let mut taken: HashSet<String> = now
        .iter()
        .map(|c| s(c, "paraId").to_owned())
        .filter(|p| !p.is_empty())
        .collect();
    for c in now {
        let id = s(c, "id");
        let mut p = s(c, "paraId").to_owned();
        if p.is_empty() {
            let mut seed = format!("{id}|{}|{}", s(c, "author"), s(c, "text"));
            loop {
                let mut h: u32 = 0x811c_9dc5;
                for b in seed.bytes() {
                    h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
                }
                p = format!("{:08X}", (h & 0x7fff_ffff).max(1));
                if taken.insert(p.clone()) {
                    break;
                }
                seed.push('+');
            }
        }
        para_ids.insert(id.to_owned(), p);
    }

    // Every comment in `now` got a paraId above (its own, or a fresh unique one when the file
    // had none); a miss would be a bug, reported as a save error instead of a panic.
    let para_of = |c: &Value| -> Result<&str, String> {
        let id = s(c, "id");
        para_ids
            .get(id)
            .map(String::as_str)
            .ok_or_else(|| format!("comment {id}: no paraId could be assigned"))
    };

    let mut xml = orig.clone().unwrap_or_else(skeleton);
    let wp = prefix_of(&xml, W).unwrap_or_else(|| "w".into());
    let w14 = ensure_ns(&mut xml, "w14", W14);
    let now_by_id: HashMap<&str, &Value> = now.iter().map(|c| (s(c, "id"), c)).collect();
    for (a, b) in spans(&xml, &format!("{wp}:comment")).into_iter().rev() {
        let el = xml[a..b].to_owned();
        let gt = tag_end(&el, 0).unwrap_or(0);
        let Some(file_id) = attr(&el[..=gt], &format!("{wp}:id")) else {
            continue;
        };
        if plan.deleted.contains(&file_id) {
            xml.replace_range(a..b, "");
            continue;
        }
        let Some(c) = now_by_id.get(file_id.as_str()) else {
            continue;
        };
        let was_text = base_by_id.get(file_id.as_str()).map(|b| s(b, "text"));
        let last_para = para_of(c)?.to_owned();
        let mut next = el.clone();
        if was_text.is_some_and(|t| t != s(c, "text")) {
            next = format!(
                "{}{}</{wp}:comment>",
                &el[..=gt],
                paragraphs_xml(&wp, &w14, s(c, "text"), &last_para)
            );
        } else if need_ext && s(c, "paraId").is_empty() {
            next = add_para_id(&el, &wp, &w14, &last_para);
        }
        if next != el {
            xml.replace_range(a..b, &next);
        }
    }
    let mut fresh = String::new();
    for c in now.iter().filter(|c| plan.new_ids.contains(s(c, "id"))) {
        let id = s(c, "id");
        fresh.push_str(&comment_xml(&wp, &w14, &plan.xml_id(id), c, para_of(c)?));
    }
    append_children(&mut xml, &format!("{wp}:comments"), &fresh);
    writer.add_text(COMMENTS, xml.clone(), Some(CT_COMMENTS));
    if orig.is_none() {
        wants.push(RelWant {
            type_: REL_COMMENTS.into(),
            target: "comments.xml".into(),
            ..RelWant::default()
        });
    }

    if need_ext {
        let mut ext = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><w15:commentsEx xmlns:mc=\"{MC}\" xmlns:w15=\"{W15}\" mc:Ignorable=\"w15\">"
        );
        for c in now {
            let me = para_of(c)?;
            let parent = match c.get("parentId").and_then(|v| v.as_str()) {
                None => String::new(),
                Some(p) => {
                    let pp = para_ids
                        .get(p)
                        .ok_or_else(|| format!("comment {}: parent {p} not found", s(c, "id")))?;
                    format!(" w15:paraIdParent=\"{pp}\"")
                }
            };
            let done = c.get("resolved").and_then(|v| v.as_bool()).unwrap_or(false);
            ext.push_str(&format!(
                "<w15:commentEx w15:paraId=\"{me}\"{parent} w15:done=\"{}\"/>",
                u8::from(done)
            ));
        }
        // Entries of the original file that name no paragraph of any comment match no comment
        // (see `parse_comments`); keep them verbatim. Entries that name a paragraph of a comment
        // (kept, edited or deleted) are replaced by the ones written above.
        if let Some(ext_orig) = &orig_ext {
            let ep = prefix_of(ext_orig, W15).unwrap_or_else(|| "w15".into());
            let orig_comments = orig.as_deref().unwrap_or("");
            let w14p = prefix_of(orig_comments, W14).unwrap_or_else(|| "w14".into());
            for (a, b) in spans(ext_orig, &format!("{ep}:commentEx")) {
                let entry = &ext_orig[a..b];
                let Some(pid) = attr(entry, &format!("{ep}:paraId")) else {
                    continue;
                };
                let in_comments = orig_comments.contains(&format!("{w14p}:paraId=\"{pid}\""));
                if !in_comments && !para_ids.values().any(|k| *k == pid) {
                    ext.push_str(&entry.replace(&format!("{ep}:"), "w15:"));
                }
            }
        }
        ext.push_str("</w15:commentsEx>");
        writer.add_text(EXTENDED, ext, Some(CT_COMMENTS_EXT));
        if orig_ext.is_none() {
            wants.push(RelWant {
                type_: REL_COMMENTS_EXT.into(),
                target: "commentsExtended.xml".into(),
                ..RelWant::default()
            });
        }
    }

    // Durable ids: keep the 2016+ parts when present, adding and dropping entries by comment.
    let gone_paras: HashSet<String> = plan
        .deleted
        .iter()
        .filter_map(|id| {
            base_by_id
                .get(id.as_str())
                .map(|c| s(c, "paraId").to_owned())
        })
        .filter(|p| !p.is_empty())
        .collect();
    let mut gone_durable: HashSet<String> = HashSet::new();
    if let Some(mut ids) = pkg.text(IDS).map_err(|e| e.to_string())?.map(str::to_owned) {
        let p = prefix_of(&ids, CID).unwrap_or_else(|| "w16cid".into());
        for (a, b) in spans(&ids, &format!("{p}:commentId")).into_iter().rev() {
            let tag = ids[a..b].to_owned();
            // An entry without a paraId cannot belong to a deleted comment (deleted comments
            // are matched by paraId), so it is left as it is rather than matched against "".
            let Some(para) = attr(&tag, &format!("{p}:paraId")) else {
                continue;
            };
            if gone_paras.contains(&para) {
                if let Some(d) = attr(&tag, &format!("{p}:durableId")) {
                    gone_durable.insert(d);
                }
                ids.replace_range(a..b, "");
            }
        }
        let mut add = String::new();
        for c in now.iter().filter(|c| plan.new_ids.contains(s(c, "id"))) {
            let para = para_of(c)?;
            add.push_str(&format!(
                "<{p}:commentId {p}:paraId=\"{para}\" {p}:durableId=\"{}\"/>",
                durable_id(para)
            ));
        }
        append_children(&mut ids, &format!("{p}:commentsIds"), &add);
        writer.add_text(IDS, ids, None);
    }
    if let Some(mut ex) = pkg
        .text(EXTENSIBLE)
        .map_err(|e| e.to_string())?
        .map(str::to_owned)
    {
        let p = prefix_of(&ex, CEX).unwrap_or_else(|| "w16cex".into());
        for (a, b) in spans(&ex, &format!("{p}:commentExtensible"))
            .into_iter()
            .rev()
        {
            let tag = ex[a..b].to_owned();
            if attr(&tag, &format!("{p}:durableId")).is_some_and(|d| gone_durable.contains(&d)) {
                ex.replace_range(a..b, "");
            }
        }
        let mut add = String::new();
        for c in now.iter().filter(|c| plan.new_ids.contains(s(c, "id"))) {
            let para = para_of(c)?;
            let date = if s(c, "date").is_empty() {
                String::new()
            } else {
                format!(" {p}:dateUtc=\"{}\"", esc(s(c, "date")))
            };
            add.push_str(&format!(
                "<{p}:commentExtensible {p}:durableId=\"{}\"{date}/>",
                durable_id(para)
            ));
        }
        append_children(&mut ex, &format!("{p}:commentsExtensible"), &add);
        writer.add_text(EXTENSIBLE, ex, None);
    }
    Ok(wants)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_text_patching_losing_untouched_comments_or_mangling_attributes() {
        // Catches: a deleted comment taking its neighbour with it (span end found too late), and
        // an author name with `>` or `&` splitting the start tag.
        let xml = r#"<w:comments xmlns:w="x"><w:comment w:id="1" w:author="A &gt; B &amp; C"><w:p/></w:comment><w:comment w:id="2" w:author="Z"><w:p/></w:comment></w:comments>"#;
        let sp = spans(xml, "w:comment");
        assert_eq!(sp.len(), 2);
        let first = &xml[sp[0].0..sp[0].1];
        assert!(first.ends_with("</w:comment>") && first.contains("A &gt; B"));
        assert_eq!(attr(&xml[sp[1].0..], "w:id").as_deref(), Some("2"));
        let mut out = xml.to_owned();
        out.replace_range(sp[0].0..sp[0].1, "");
        assert!(out.contains(r#"w:id="2""#) && !out.contains(r#"w:id="1""#));
    }
}
