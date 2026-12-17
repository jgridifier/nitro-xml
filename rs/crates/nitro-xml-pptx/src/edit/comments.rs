// SPDX-License-Identifier: MIT
//! Slide comments (#1432): the threads a slide carries, read from PowerPoint's modern comment parts
//! (`ppt/comments/modernComment_*.xml`, threaded, with replies and a resolved state, authors in `ppt/authors.xml`)
//! and from legacy ones (`ppt/comments/commentN.xml`, authors in `ppt/commentAuthors.xml`), and the edits the
//! Review tab makes to them. A slide whose comments changed is written back in the modern form, as PowerPoint does
//! (see `write/comments_xml.rs`); a modern comment keeps its anchor (the slide or shape it points at), its position
//! and, while its text is unchanged, its mentions.

use serde::{Deserialize, Serialize};

use nitro_xml_opc::xml::{parse_xml_str, Element, Node};

use super::host::PptxHost;

/// A reply in a comment thread.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CommentReply {
    pub id: String,
    pub author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub initials: String,
    /// The author's id in `ppt/authors.xml`, for a reply read from the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_id: Option<String>,
    /// When it was written (`2026-08-13T11:40:40.653`), as the file or the app gave it.
    #[serde(default)]
    pub created: String,
    pub text: String,
}

/// A comment thread on a slide.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SlideComment {
    pub id: String,
    pub author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub initials: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_id: Option<String>,
    #[serde(default)]
    pub created: String,
    pub text: String,
    #[serde(default)]
    pub resolved: bool,
    #[serde(default)]
    pub replies: Vec<CommentReply>,
    /// Where the comment's marker sits on the slide, in EMU from the top-left corner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos: Option<(i64, i64)>,
    /// A modern comment's anchor as the file wrote it (`pc:sldMkLst`, `ac:deMkLst`, …), kept verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_xml: Option<String>,
    /// A modern comment's mentions and extensions after its text, kept while the text is unchanged (a mention points
    /// at characters of the text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_xml: Option<String>,
    /// The namespace declarations of the part the comment came from, which `anchor_xml` and `tail_xml` may use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ns_decls: Option<String>,
}

/// Who writes a comment or reply, from the app (`reviewAuthor`) or an agent.
#[derive(Debug, Clone, Default)]
pub struct CommentAuthor {
    pub name: String,
    pub initials: String,
    pub created: String,
}

impl CommentAuthor {
    /// The initials PowerPoint shows when none are given: the first letter of each word, at most three.
    pub fn initials_or_default(&self) -> String {
        if !self.initials.trim().is_empty() {
            return self.initials.trim().to_owned();
        }
        self.name
            .split_whitespace()
            .filter_map(|w| w.chars().next())
            .take(3)
            .collect()
    }
}

/// A brace GUID (`{8-4-4-4-12}`) made from `seed`, different from every id `taken` reports. Ids only need to be
/// unique in the deck, so a hash of the seed is enough (wasm has no random source here).
pub(crate) fn guid_from(seed: &str, taken: impl Fn(&str) -> bool) -> String {
    fn mix(h: &mut u64, bytes: &[u8]) {
        for b in bytes {
            *h ^= u64::from(*b);
            *h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    mix(&mut h, seed.as_bytes());
    loop {
        let a = h;
        let b = a.rotate_left(29).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let id = format!(
            "{{{:08X}-{:04X}-4{:03X}-A{:03X}-{:012X}}}",
            a >> 32,
            (a >> 16) & 0xffff,
            a & 0xfff,
            (b >> 52) & 0xfff,
            b & 0xffff_ffff_ffff
        );
        if !taken(&id) {
            return id;
        }
        mix(&mut h, b"again");
    }
}

/// `(name, initials)` of each author by id, from `ppt/authors.xml` (modern) or `ppt/commentAuthors.xml` (legacy).
pub(crate) type AuthorMap = std::collections::HashMap<String, (String, String)>;

pub(crate) fn read_authors(xml: &str) -> AuthorMap {
    let mut out = AuthorMap::new();
    let Ok(doc) = parse_xml_str(xml) else {
        return out;
    };
    for el in kids(&doc.root) {
        if el.local == "author" || el.local == "cmAuthor" {
            if let Some(id) = attr(el, "id") {
                out.insert(
                    id.to_owned(),
                    (
                        attr(el, "name").unwrap_or("").to_owned(),
                        attr(el, "initials").unwrap_or("").to_owned(),
                    ),
                );
            }
        }
    }
    out
}

fn kids(el: &Element) -> impl Iterator<Item = &Element> {
    el.children.iter().filter_map(|n| match n {
        Node::Element(e) => Some(e),
        _ => None,
    })
}

fn attr<'a>(el: &'a Element, local: &str) -> Option<&'a str> {
    el.attrs
        .iter()
        .find(|a| a.local == local && a.ns.is_none())
        .map(|a| a.value.as_str())
}

/// The plain text of a `txBody`: its paragraphs joined by new lines.
fn body_text(body: &Element) -> String {
    kids(body)
        .filter(|p| p.local == "p")
        .map(|p| p.text_content())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The raw start tag's namespace declarations (`xmlns:a="…" …`) of the part's root.
fn root_ns_decls(xml: &str) -> String {
    let start = xml
        .find("<")
        .and_then(|i| {
            let rest = &xml[i..];
            if rest.starts_with("<?") {
                let after = i + rest.find("?>")? + 2;
                xml[after..].find('<').map(|j| after + j)
            } else {
                Some(i)
            }
        })
        .unwrap_or(0);
    let end = xml[start..].find('>').map_or(xml.len(), |j| start + j);
    let tag = &xml[start..end];
    let mut out = Vec::new();
    let mut rest = tag;
    while let Some(i) = rest.find("xmlns") {
        let tail = &rest[i..];
        let Some(q) = tail.find('"') else { break };
        let Some(q2) = tail[q + 1..].find('"') else {
            break;
        };
        out.push(tail[..q + q2 + 2].to_owned());
        rest = &tail[q + q2 + 2..];
    }
    out.join(" ")
}

/// The raw XML of each `<…cm …>…</…cm>` in a modern comment part, in order.
fn raw_comments(xml: &str, prefix: &str) -> Vec<String> {
    let open = format!("<{prefix}cm ");
    let close = format!("</{prefix}cm>");
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = xml[at..].find(&open) {
        let start = at + i;
        let Some(j) = xml[start..].find(&close) else {
            break;
        };
        let end = start + j + close.len();
        out.push(xml[start..end].to_owned());
        at = end;
    }
    out
}

/// Inside a raw `cm` element: the text between its start tag and the first child named one of `stops` (`anchor`),
/// and the text after the `txBody` up to the end tag (`tail`).
fn raw_parts(raw: &str, prefix: &str) -> (String, String) {
    let body_start = raw.find('>').map_or(0, |i| i + 1);
    let stops = [format!("<{prefix}replyLst"), format!("<{prefix}txBody")];
    let first_stop = stops
        .iter()
        .filter_map(|s| raw[body_start..].find(s.as_str()))
        .min()
        .map_or(raw.len(), |i| body_start + i);
    let anchor = raw[body_start..first_stop].to_owned();
    let body_close = format!("</{prefix}txBody>");
    let close = format!("</{prefix}cm>");
    // The thread's own text body is the last txBody directly in the cm (replies carry their own, earlier).
    let tail = raw
        .rfind(&body_close)
        .map(|i| {
            let from = i + body_close.len();
            let to = raw.rfind(&close).unwrap_or(raw.len());
            raw[from..to.max(from)].to_owned()
        })
        .unwrap_or_default();
    (anchor, tail)
}

/// The threads of a modern comment part (`p188:cmLst`).
pub(crate) fn read_modern(xml: &str, authors: &AuthorMap) -> Vec<SlideComment> {
    let Ok(doc) = parse_xml_str(xml) else {
        return Vec::new();
    };
    let prefix = xml
        .find("cmLst")
        .and_then(|i| {
            let lt = xml[..i].rfind('<')?;
            Some(xml[lt + 1..i].to_owned())
        })
        .unwrap_or_default();
    let raws = raw_comments(xml, &prefix);
    let ns_decls = root_ns_decls(xml);
    let who = |id: Option<&str>| {
        id.and_then(|id| authors.get(id))
            .cloned()
            .unwrap_or_default()
    };
    let mut out = Vec::new();
    for (n, cm) in kids(&doc.root).filter(|e| e.local == "cm").enumerate() {
        let author_id = attr(cm, "authorId").map(str::to_owned);
        let (author, initials) = who(author_id.as_deref());
        let mut c = SlideComment {
            id: attr(cm, "id").unwrap_or("").to_owned(),
            author,
            initials,
            author_id,
            created: attr(cm, "created").unwrap_or("").to_owned(),
            resolved: matches!(attr(cm, "status"), Some("resolved" | "closed")),
            ns_decls: Some(ns_decls.clone()),
            ..SlideComment::default()
        };
        for kid in kids(cm) {
            match kid.local.as_str() {
                "pos" => {
                    let n = |k| attr(kid, k).and_then(|v| v.parse::<i64>().ok());
                    if let (Some(x), Some(y)) = (n("x"), n("y")) {
                        c.pos = Some((x, y));
                    }
                }
                "txBody" => c.text = body_text(kid),
                "replyLst" => {
                    for r in kids(kid).filter(|e| e.local == "reply") {
                        let author_id = attr(r, "authorId").map(str::to_owned);
                        let (author, initials) = who(author_id.as_deref());
                        c.replies.push(CommentReply {
                            id: attr(r, "id").unwrap_or("").to_owned(),
                            author,
                            initials,
                            author_id,
                            created: attr(r, "created").unwrap_or("").to_owned(),
                            text: kids(r)
                                .find(|e| e.local == "txBody")
                                .map(body_text)
                                .unwrap_or_default(),
                        });
                    }
                }
                _ => {}
            }
        }
        if let Some(raw) = raws.get(n) {
            let (anchor, tail) = raw_parts(raw, &prefix);
            if !anchor.trim().is_empty() {
                c.anchor_xml = Some(anchor);
            }
            if !tail.trim().is_empty() {
                c.tail_xml = Some(tail);
            }
        }
        if c.id.is_empty() {
            c.id = guid_from(&format!("{}{}{n}", c.created, c.text), |_| false);
        }
        out.push(c);
    }
    out
}

/// EMU per legacy comment position unit (1/576 inch, PowerPoint's "master units").
const LEGACY_UNIT_EMU: f64 = 914_400.0 / 576.0;

/// The comments of a legacy part (`p:cmLst`): one thread each, no replies.
pub(crate) fn read_legacy(xml: &str, authors: &AuthorMap) -> Vec<SlideComment> {
    let Ok(doc) = parse_xml_str(xml) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for cm in kids(&doc.root).filter(|e| e.local == "cm") {
        let author_key = attr(cm, "authorId").unwrap_or("").to_owned();
        let (author, initials) = authors.get(&author_key).cloned().unwrap_or_default();
        let idx = attr(cm, "idx").unwrap_or("");
        let pos = kids(cm).find(|e| e.local == "pos").and_then(|p| {
            let n = |k| attr(p, k).and_then(|v| v.parse::<f64>().ok());
            Some((
                (n("x")? * LEGACY_UNIT_EMU).round() as i64,
                (n("y")? * LEGACY_UNIT_EMU).round() as i64,
            ))
        });
        out.push(SlideComment {
            id: format!("legacy-{author_key}-{idx}"),
            author,
            initials,
            created: attr(cm, "dt").unwrap_or("").to_owned(),
            text: kids(cm)
                .find(|e| e.local == "text")
                .map(|t| t.text_content())
                .unwrap_or_default(),
            pos,
            ..SlideComment::default()
        });
    }
    out
}

/// A change the Review tab makes to a slide's comments.
#[derive(Debug, Clone)]
pub enum CommentChange {
    /// A new thread on the slide, at an optional position (EMU).
    New {
        text: String,
        pos: Option<(i64, i64)>,
    },
    Reply {
        id: String,
        text: String,
    },
    /// New text for a thread or a reply.
    Edit {
        id: String,
        text: String,
    },
    Resolve {
        id: String,
        done: bool,
    },
    /// Delete a thread (with its replies) or one reply.
    Delete {
        id: String,
    },
    /// Every comment on the slide.
    DeleteSlide,
}

impl PptxHost {
    /// The comment threads on `slide`.
    pub fn comments(&self, slide: u32) -> Option<&[SlideComment]> {
        self.slides
            .get(slide as usize)
            .map(|s| s.comments.as_slice())
    }

    /// The slide holding the thread or reply `id`.
    pub fn comment_slide(&self, id: &str) -> Option<u32> {
        self.slides
            .iter()
            .position(|s| {
                s.comments
                    .iter()
                    .any(|c| c.id == id || c.replies.iter().any(|r| r.id == id))
            })
            .map(|i| i as u32)
    }

    fn comment_id_taken(&self, id: &str) -> bool {
        self.slides.iter().any(|s| {
            s.comments.iter().any(|c| {
                c.id.eq_ignore_ascii_case(id)
                    || c.replies.iter().any(|r| r.id.eq_ignore_ascii_case(id))
            })
        })
    }

    /// Apply `change` to `slide`'s comments as `who`. Returns the id of the new thread or reply (or the one changed).
    pub fn change_comments(
        &mut self,
        slide: u32,
        change: CommentChange,
        who: &CommentAuthor,
    ) -> Result<String, String> {
        let seed_base = format!("{slide}|{}|{}|", who.name, who.created);
        let count: usize = self
            .slides
            .iter()
            .map(|s| {
                s.comments
                    .iter()
                    .map(|c| 1 + c.replies.len())
                    .sum::<usize>()
            })
            .sum();
        let fresh = |host: &PptxHost, text: &str| {
            guid_from(&format!("{seed_base}{text}|{count}"), |id| {
                host.comment_id_taken(id)
            })
        };
        let need_text = |text: &str| -> Result<String, String> {
            let t = text.trim_end().to_owned();
            if t.trim().is_empty() {
                return Err("the comment text is empty".to_owned());
            }
            Ok(t)
        };
        let out = match change {
            CommentChange::New { text, pos } => {
                let text = need_text(&text)?;
                let id = fresh(self, &text);
                let s = self.slide_mut(slide)?;
                s.comments.push(SlideComment {
                    id: id.clone(),
                    author: who.name.clone(),
                    initials: who.initials_or_default(),
                    created: who.created.clone(),
                    text,
                    pos,
                    ..SlideComment::default()
                });
                id
            }
            CommentChange::Reply { id, text } => {
                let text = need_text(&text)?;
                let new_id = fresh(self, &text);
                let s = self.slide_mut(slide)?;
                let c = s
                    .comments
                    .iter_mut()
                    .find(|c| c.id == id || c.replies.iter().any(|r| r.id == id))
                    .ok_or_else(|| format!("no comment {id} on this slide"))?;
                c.replies.push(CommentReply {
                    id: new_id.clone(),
                    author: who.name.clone(),
                    initials: who.initials_or_default(),
                    author_id: None,
                    created: who.created.clone(),
                    text,
                });
                new_id
            }
            CommentChange::Edit { id, text } => {
                let text = need_text(&text)?;
                let s = self.slide_mut(slide)?;
                let mut found = false;
                for c in &mut s.comments {
                    if c.id == id {
                        if c.text == text {
                            return Err("the comment already says that".to_owned());
                        }
                        c.text = text.clone();
                        // Mentions index into the old text.
                        c.tail_xml = None;
                        found = true;
                    } else if let Some(r) = c.replies.iter_mut().find(|r| r.id == id) {
                        if r.text == text {
                            return Err("the reply already says that".to_owned());
                        }
                        r.text = text.clone();
                        found = true;
                    }
                }
                if !found {
                    return Err(format!("no comment {id} on this slide"));
                }
                id
            }
            CommentChange::Resolve { id, done } => {
                let s = self.slide_mut(slide)?;
                let c = s
                    .comments
                    .iter_mut()
                    .find(|c| c.id == id || c.replies.iter().any(|r| r.id == id))
                    .ok_or_else(|| format!("no comment {id} on this slide"))?;
                if c.resolved == done {
                    return Err(if done {
                        "the comment is already resolved".to_owned()
                    } else {
                        "the comment is already open".to_owned()
                    });
                }
                c.resolved = done;
                c.id.clone()
            }
            CommentChange::Delete { id } => {
                let s = self.slide_mut(slide)?;
                if let Some(i) = s.comments.iter().position(|c| c.id == id) {
                    s.comments.remove(i);
                } else if let Some(c) = s
                    .comments
                    .iter_mut()
                    .find(|c| c.replies.iter().any(|r| r.id == id))
                {
                    c.replies.retain(|r| r.id != id);
                } else {
                    return Err(format!("no comment {id} on this slide"));
                }
                id
            }
            CommentChange::DeleteSlide => {
                let s = self.slide_mut(slide)?;
                if s.comments.is_empty() {
                    return Err("the slide has no comments".to_owned());
                }
                s.comments.clear();
                String::new()
            }
        };
        self.slide_mut(slide)?.comments_dirty = true;
        Ok(out)
    }

    /// Delete every comment in the deck. `Err` when there are none.
    pub fn delete_all_comments(&mut self) -> Result<(), String> {
        let mut any = false;
        for s in &mut self.slides {
            if !s.comments.is_empty() {
                s.comments.clear();
                s.comments_dirty = true;
                any = true;
            }
        }
        if any {
            Ok(())
        } else {
            Err("the presentation has no comments".to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_modern_anchor_and_mentions_lost() {
        // Catches: a modern comment read without its anchor (the slide or shape it points at) or its mentions, so a
        // save after a reply moves it to nowhere and drops the @mention.
        let xml = r#"<?xml version="1.0"?><p188:cmLst xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p188="http://schemas.microsoft.com/office/powerpoint/2018/8/main"><p188:cm id="{1}" authorId="{A}" created="2026-08-13T11:40:40.653" status="resolved"><pc:sldMkLst xmlns:pc="urn:pc"><pc:docMk/><pc:sldMk cId="1" sldId="256"/></pc:sldMkLst><p188:pos x="10" y="20"/><p188:replyLst><p188:reply id="{2}" authorId="{A}" created="x"><p188:txBody><a:p><a:r><a:t>yes</a:t></a:r></a:p></p188:txBody></p188:reply></p188:replyLst><p188:txBody><a:bodyPr/><a:p><a:r><a:t>Check @Bob</a:t></a:r></a:p><a:p><a:r><a:t>second</a:t></a:r></a:p></p188:txBody><p188:mentionLst><p188:mention startIndex="6" length="4"/></p188:mentionLst></p188:cm></p188:cmLst>"#;
        let mut authors = AuthorMap::new();
        authors.insert("{A}".into(), ("Ann Lee".into(), "AL".into()));
        let list = read_modern(xml, &authors);
        assert_eq!(list.len(), 1);
        let c = &list[0];
        assert_eq!(
            (c.author.as_str(), c.text.as_str()),
            ("Ann Lee", "Check @Bob\nsecond")
        );
        assert!(c.resolved);
        assert_eq!(c.pos, Some((10, 20)));
        assert_eq!(c.replies[0].text, "yes");
        assert!(
            c.anchor_xml.as_deref().unwrap().contains("sldMk cId=\"1\""),
            "{c:?}"
        );
        assert!(c.anchor_xml.as_deref().unwrap().contains("<p188:pos"));
        assert!(
            c.tail_xml
                .as_deref()
                .unwrap()
                .starts_with("<p188:mentionLst>"),
            "{c:?}"
        );
    }
}
