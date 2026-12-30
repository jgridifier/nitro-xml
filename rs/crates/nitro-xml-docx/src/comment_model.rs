// SPDX-License-Identifier: MIT
//! Word comments as the host and the comments pane see them: every comment with its anchored
//! range and excerpt, grouped into threads and listed in document order.
//!
//! The parsed comments (`comments.rs`) carry only what `word/comments.xml` and
//! `commentsExtended.xml` hold; where a comment sits comes from the `commentIds` on the body runs.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::HashMap;

use serde_json::{json, Map, Value};

use crate::layout::review_markup::{author_color, paragraph_refs};

/// Longest excerpt of the commented text kept per comment (characters).
pub const EXCERPT_MAX_CHARS: usize = 160;

/// Where a comment's range starts and ends: paragraph index in document order plus byte offsets.
#[derive(Debug, Clone, PartialEq)]
pub struct Anchor {
    pub start_para: usize,
    pub start_byte: usize,
    pub end_para: usize,
    pub end_byte: usize,
    pub excerpt: String,
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("")
}

/// Anchors by comment id, from the `commentIds` carried by the runs.
pub fn anchors(blocks: &[Value]) -> HashMap<String, Anchor> {
    let mut out: HashMap<String, Anchor> = HashMap::new();
    for (pi, p) in paragraph_refs(blocks).into_iter().enumerate() {
        let mut off = 0usize;
        for run in p
            .get("runs")
            .and_then(|r| r.as_array())
            .into_iter()
            .flatten()
        {
            let text = run.get("text").and_then(|t| t.as_str());
            let len = text.map_or(0, str::len);
            let ids = run.get("commentIds").and_then(|v| v.as_array());
            for id in ids.into_iter().flatten().filter_map(|v| v.as_str()) {
                let a = out.entry(id.to_owned()).or_insert_with(|| Anchor {
                    start_para: pi,
                    start_byte: off,
                    end_para: pi,
                    end_byte: off,
                    excerpt: String::new(),
                });
                a.end_para = pi;
                a.end_byte = off + len;
                if let Some(t) = text {
                    if a.excerpt.chars().count() < EXCERPT_MAX_CHARS + 1 {
                        if !a.excerpt.is_empty() && a.end_para != a.start_para && off == 0 {
                            a.excerpt.push(' ');
                        }
                        a.excerpt.push_str(t);
                    }
                }
            }
            off += len;
        }
    }
    for a in out.values_mut() {
        a.excerpt = clip(a.excerpt.trim());
    }
    out
}

fn clip(s: &str) -> String {
    if s.chars().count() <= EXCERPT_MAX_CHARS {
        return s.to_owned();
    }
    let mut t: String = s.chars().take(EXCERPT_MAX_CHARS).collect();
    t.push('…');
    t
}

fn chars_before(text: &str, byte: usize) -> usize {
    let mut b = byte.min(text.len());
    while !text.is_char_boundary(b) {
        b -= 1;
    }
    text[..b].chars().count()
}

fn paragraph_plain(p: &Value) -> String {
    p.get("runs")
        .and_then(|r| r.as_array())
        .into_iter()
        .flatten()
        .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
        .collect()
}

/// The thread root of `id`: follows `parentId` up (a reply to a reply is part of the same thread).
pub fn root_of<'a>(comments: &'a [Value], id: &'a str) -> &'a str {
    let mut cur = id;
    for _ in 0..comments.len() {
        let Some(parent) = comments
            .iter()
            .find(|c| str_of(c, "id") == cur)
            .and_then(|c| c.get("parentId"))
            .and_then(|v| v.as_str())
            .filter(|p| comments.iter().any(|c| str_of(c, "id") == *p))
        else {
            break;
        };
        cur = parent;
    }
    cur
}

fn row(c: &Value) -> Map<String, Value> {
    let mut o = Map::new();
    o.insert("id".into(), json!(str_of(c, "id")));
    o.insert("author".into(), json!(str_of(c, "author")));
    for key in ["initials", "date"] {
        if let Some(v) = c
            .get(key)
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            o.insert(key.into(), json!(v));
        }
    }
    o.insert("text".into(), json!(str_of(c, "text")));
    o.insert(
        "resolved".into(),
        json!(c.get("resolved").and_then(|v| v.as_bool()).unwrap_or(false)),
    );
    o.insert("color".into(), json!(author_color(str_of(c, "author"))));
    o
}

/// Comment threads in document order: one entry per top-level comment with its `replies`.
/// `anchor` is `null` when no text carries the comment (its range was deleted or never had one).
pub fn list_threads(blocks: &[Value], comments: &[Value]) -> Vec<Value> {
    let anchors = anchors(blocks);
    let paras = paragraph_refs(blocks);
    let ids: Vec<&str> = comments.iter().map(|c| str_of(c, "id")).collect();
    let is_root = |c: &Value| {
        c.get("parentId")
            .and_then(|v| v.as_str())
            .is_none_or(|p| !ids.contains(&p))
    };
    let mut roots: Vec<&Value> = comments.iter().filter(|c| is_root(c)).collect();
    // Anchored comments in reading order; the rest keep file order after them.
    roots.small_sort_by_key(|c| match anchors.get(str_of(c, "id")) {
        Some(a) => (0u8, a.start_para, a.start_byte),
        None => (1u8, 0, 0),
    });
    roots
        .into_iter()
        .map(|root| {
            let id = str_of(root, "id");
            let mut o = row(root);
            let anchor = anchors.get(id);
            o.insert(
                "anchor".into(),
                anchor.map_or(Value::Null, |a| {
                    let pos = |pi: usize, byte: usize| {
                        let p = paras[pi];
                        json!({
                            "paragraph": str_of(p, "id"),
                            "offset": chars_before(&paragraph_plain(p), byte),
                        })
                    };
                    json!({
                        "start": pos(a.start_para, a.start_byte),
                        "end": pos(a.end_para, a.end_byte),
                    })
                }),
            );
            o.insert(
                "excerpt".into(),
                json!(anchor.map_or("", |a| a.excerpt.as_str())),
            );
            let replies: Vec<Value> = comments
                .iter()
                .filter(|c| !std::ptr::eq(*c, root) && root_of(comments, str_of(c, "id")) == id)
                .map(|c| Value::Object(row(c)))
                .collect();
            o.insert("replies".into(), Value::Array(replies));
            Value::Object(o)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_threads_listed_by_file_order_or_reply_split_from_its_parent() {
        // Catches: the pane listing comments in comments.xml order instead of reading order,
        // and a reply (which shares its parent's range) appearing as its own top-level card.
        let blocks = vec![
            json!({"type":"paragraph","id":"p1","runs":[
                {"text":"alpha "},{"text":"beta","commentIds":["7","9"]}]}),
            json!({"type":"paragraph","id":"p2","runs":[
                {"text":"gamma","commentIds":["3"]}]}),
        ];
        let comments = vec![
            json!({"id":"3","author":"Ann","text":"second"}),
            json!({"id":"7","author":"Bo","text":"first"}),
            json!({"id":"9","author":"Ann","text":"reply","parentId":"7"}),
        ];
        let t = list_threads(&blocks, &comments);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0]["id"], "7");
        assert_eq!(t[0]["replies"][0]["id"], "9");
        assert_eq!(t[0]["excerpt"], "beta");
        assert_eq!(t[0]["anchor"]["start"]["offset"], 6);
        assert_eq!(t[1]["id"], "3");
    }
}
