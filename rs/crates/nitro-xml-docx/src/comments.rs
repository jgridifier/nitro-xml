// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/comments.ts; changes listed in PROVENANCE.md.

use serde_json::{json, Value};

use nitro_xml_opc::xml::Element;

use crate::json_util::insert_str;
use crate::xml_util::{by_name_w, get_w, text_content, ElementExt};

const W14_NS: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const W15_NS: &str = "http://schemas.microsoft.com/office/word/2012/wordml";

pub fn parse_comments(comments_xml: &str, extended_xml: Option<&str>) -> Vec<Value> {
    let doc = crate::xml_util::parse_part(comments_xml, "word/comments.xml");
    let comment_elements = by_name_w(&doc.root, "comment");
    let mut last_to_comment = std::collections::HashMap::new();
    let mut first_to_comment = std::collections::HashMap::new();
    let mut comments: Vec<Value> = comment_elements
        .iter()
        .map(|element| {
            let id = get_w(Some(element), "id").unwrap_or_else(|| "0".to_string());
            let text = by_name_w(element, "p")
                .iter()
                .map(|p| paragraph_text(p))
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string();
            let mut obj = serde_json::Map::new();
            obj.insert("id".into(), json!(id));
            let author = get_w(Some(element), "author").filter(|s| !s.is_empty());
            obj.insert(
                "author".into(),
                json!(author.unwrap_or_else(|| "Unknown".to_string())),
            );
            obj.insert("text".into(), json!(text));
            insert_str(&mut obj, "initials", get_w(Some(element), "initials"));
            insert_str(&mut obj, "date", get_w(Some(element), "date"));
            // The paraIds that can link a `commentsExtended.xml` entry to this comment. Word keys
            // the entry on the LAST paragraph of the comment's content (MS-DOCX `commentEx`), so
            // that is the primary key. Entries keyed on the FIRST paragraph (older tools, upstream)
            // are accepted only as a fallback when no entry is keyed on the last paragraph; see
            // the linking below. For a single-paragraph comment the two are the same paragraph.
            let paragraphs = by_name_w(element, "p");
            let first_para = paragraphs
                .first()
                .and_then(|p| attr_ns_any(p, W14_NS, "paraId"));
            let last_para = paragraphs
                .last()
                .and_then(|p| attr_ns_any(p, W14_NS, "paraId"));
            if let Some(pid) = &last_para {
                last_to_comment.insert(pid.clone(), id.clone());
            }
            if let Some(pid) = &first_para {
                first_to_comment.insert(pid.clone(), id.clone());
            }
            // Write-side bookkeeping: the paraId an entry for this comment is keyed by (the last
            // paragraph's; the first paragraph's only when the last has none).
            insert_str(&mut obj, "paraId", last_para.or(first_para));
            Value::Object(obj)
        })
        .collect();

    if let Some(ext_xml) = extended_xml {
        let extended = crate::xml_util::parse_part(ext_xml, "word/commentsExtended.xml");
        let entries = elements_by_ns_local(&extended.root, W15_NS, "commentEx");
        // Comments that have an entry keyed on their last paragraph: the fallback must not
        // override those.
        let keyed_on_last: std::collections::HashSet<&String> = entries
            .iter()
            .filter_map(|e| attr_ns_any(e, W15_NS, "paraId"))
            .filter_map(|pid| last_to_comment.get(&pid))
            .collect();
        // Last paragraph first; the first paragraph only for a comment with no last-paragraph entry.
        let link = |pid: &str| -> Option<String> {
            last_to_comment.get(pid).cloned().or_else(|| {
                first_to_comment
                    .get(pid)
                    .filter(|cid| !keyed_on_last.contains(cid))
                    .cloned()
            })
        };
        for entry in entries {
            let comment = attr_ns_any(entry, W15_NS, "paraId")
                .and_then(|pid| link(&pid))
                .and_then(|cid| {
                    comments
                        .iter_mut()
                        .find(|c| c.get("id") == Some(&json!(cid)))
                });
            if let Some(comment) = comment {
                if let Some(obj) = comment.as_object_mut() {
                    let done = attr_ns_any(entry, W15_NS, "done");
                    let resolved = done.as_deref() == Some("1") || done.as_deref() == Some("true");
                    obj.insert("resolved".into(), json!(resolved));
                    let parent_para = attr_ns_any(entry, W15_NS, "paraIdParent");
                    if let Some(pp) = parent_para {
                        if let Some(parent_id) = link(&pp) {
                            obj.insert("parentId".into(), json!(parent_id));
                        }
                    }
                }
            }
        }
    }
    comments
}

fn paragraph_text(paragraph: &Element) -> String {
    by_name_w(paragraph, "t")
        .iter()
        .map(|t| text_content(t))
        .collect::<Vec<_>>()
        .join("")
}

fn attr_ns_any(el: &Element, namespace: &str, local: &str) -> Option<String> {
    el.attrs
        .iter()
        .find(|a| a.local == local && a.ns.as_deref() == Some(namespace))
        .map(|a| a.value.clone())
}

fn elements_by_ns_local<'a>(root: &'a Element, namespace: &str, local: &str) -> Vec<&'a Element> {
    let mut out = Vec::new();
    collect_ns_local(root, namespace, local, &mut out);
    out
}

fn collect_ns_local<'a>(el: &'a Element, namespace: &str, local: &str, out: &mut Vec<&'a Element>) {
    if el.local == local && el.ns.as_deref() == Some(namespace) {
        out.push(el);
    }
    for child in el.element_children() {
        collect_ns_local(child, namespace, local, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_entries_keyed_on_the_last_paragraph_not_linking_or_the_first_key_overriding_it() {
        // Catches: a Word-authored multi-paragraph comment losing its resolved flag and its
        // replies (entries are keyed on the LAST paragraph), and the legacy first-paragraph key
        // winning over a last-paragraph entry for the same comment.
        let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let comments = format!(
            "<w:comments xmlns:w=\"{w}\" xmlns:w14=\"{W14_NS}\"><w:comment w:id=\"0\" w:author=\"A\">\
             <w:p w14:paraId=\"0000000A\"><w:r><w:t>one</w:t></w:r></w:p>\
             <w:p w14:paraId=\"0000000B\"><w:r><w:t>two</w:t></w:r></w:p></w:comment>\
             <w:comment w:id=\"1\" w:author=\"B\"><w:p w14:paraId=\"0000000C\"><w:r><w:t>r</w:t></w:r></w:p></w:comment>\
             <w:comment w:id=\"2\" w:author=\"C\">\
             <w:p w14:paraId=\"0000000D\"><w:r><w:t>x</w:t></w:r></w:p>\
             <w:p w14:paraId=\"0000000E\"><w:r><w:t>y</w:t></w:r></w:p></w:comment></w:comments>"
        );
        let ext = format!(
            "<w15:commentsEx xmlns:w15=\"{W15_NS}\">\
             <w15:commentEx w15:paraId=\"0000000B\" w15:done=\"1\"/>\
             <w15:commentEx w15:paraId=\"0000000C\" w15:paraIdParent=\"0000000B\" w15:done=\"0\"/>\
             <w15:commentEx w15:paraId=\"0000000D\" w15:done=\"1\"/>\
             <w15:commentEx w15:paraId=\"0000000E\" w15:done=\"0\"/></w15:commentsEx>"
        );
        let out = parse_comments(&comments, Some(&ext));
        assert_eq!(out[0]["resolved"], true, "last-paragraph key links");
        assert_eq!(
            out[1]["parentId"], "0",
            "parent keyed on the last paragraph"
        );
        assert_eq!(out[0]["paraId"], "0000000B");
        assert_eq!(
            out[2]["resolved"], false,
            "last-paragraph entry wins over first"
        );

        // Legacy: only a first-paragraph entry exists, so it is accepted.
        let legacy = format!(
            "<w15:commentsEx xmlns:w15=\"{W15_NS}\">\
             <w15:commentEx w15:paraId=\"0000000A\" w15:done=\"1\"/>\
             <w15:commentEx w15:paraId=\"0000000C\" w15:paraIdParent=\"0000000A\"/></w15:commentsEx>"
        );
        let out = parse_comments(&comments, Some(&legacy));
        assert_eq!(out[0]["resolved"], true);
        assert_eq!(out[1]["parentId"], "0");
    }
}
