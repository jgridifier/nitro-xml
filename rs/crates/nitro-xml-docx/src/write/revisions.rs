// SPDX-License-Identifier: MIT
//! Accept / Reject at the XML level (#628). Word resolves tracked changes by editing
//! `w:ins` / `w:del` / `w:moveFrom` / `w:moveTo` / `w:rPrChange` / `w:pPrChange` in place;
//! doing the same here keeps every untouched revision byte-identical and writes what Word would.

use std::collections::HashMap;

use nitro_xml_opc::xml::{ns, Element, Node};

use crate::xml_util::get_w;

/// Deepest element nesting searched for revision markup (body > tbl > tr > tc > p > ins > r ...).
const MAX_DEPTH: usize = 96;

fn is_w(el: &Element, local: &str) -> bool {
    el.local == local && el.ns.as_deref() == Some(ns::W)
}

/// Op id that means "every revision still in the XML" (Accept All / Reject All also reach
/// markup the model does not list, such as a paragraph mark's `w:rPrChange`).
pub const ALL_REVISIONS: &str = "*";

fn decision(el: &Element, ops: &HashMap<String, bool>) -> Option<bool> {
    get_w(Some(el), "id")
        .and_then(|id| ops.get(&id))
        .or_else(|| ops.get(ALL_REVISIONS))
        .copied()
}

/// Turn a rejected deletion back into live text.
fn revive_deleted(el: &mut Element) {
    if el.ns.as_deref() == Some(ns::W) {
        if el.local == "delText" {
            el.local = "t".into();
        } else if el.local == "delInstrText" {
            el.local = "instrText".into();
        }
    }
    for child in &mut el.children {
        if let Node::Element(e) = child {
            revive_deleted(e);
        }
    }
}

/// Apply `ops` (revision id -> accept?) to every matching revision under `root`.
/// Errors when a paragraph-mark change would need two paragraphs merged.
pub fn apply_revision_ops(root: &mut Element, ops: &HashMap<String, bool>) -> Result<(), String> {
    if ops.is_empty() {
        return Ok(());
    }
    walk(root, ops, 0)
}

/// Does resolving this paragraph's mark revision merge it into the next paragraph?
/// Accepting a deleted mark or rejecting an inserted one does; the opposite outcomes just
/// drop the marker.
fn mark_merges(p: &Element, ops: &HashMap<String, bool>) -> bool {
    let Some(ppr) = p.children.iter().find_map(|n| match n {
        Node::Element(e) if is_w(e, "pPr") => Some(e),
        _ => None,
    }) else {
        return false;
    };
    let Some(rpr) = ppr.children.iter().find_map(|n| match n {
        Node::Element(e) if is_w(e, "rPr") => Some(e),
        _ => None,
    }) else {
        return false;
    };
    rpr.children.iter().any(|n| match n {
        Node::Element(e) if is_w(e, "ins") || is_w(e, "del") => {
            decision(e, ops).is_some_and(|accept| is_w(e, "ins") != accept)
        }
        _ => false,
    })
}

fn walk(parent: &mut Element, ops: &HashMap<String, bool>, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Ok(());
    }
    let in_mark_props = is_w(parent, "rPr");
    let old = std::mem::take(&mut parent.children);
    let mut out: Vec<Node> = Vec::with_capacity(old.len());
    // Content of a paragraph whose mark was resolved away, waiting for the next paragraph.
    let mut carried: Option<Vec<Node>> = None;
    for node in old {
        let Node::Element(mut el) = node else {
            out.push(node);
            continue;
        };
        let wrapper = ["ins", "del", "moveFrom", "moveTo"]
            .iter()
            .any(|n| is_w(&el, n));
        if wrapper {
            if let Some(accept) = decision(&el, ops) {
                let inserted = is_w(&el, "ins") || is_w(&el, "moveTo");
                if in_mark_props {
                    // Paragraph-mark marker: the merge itself is done by the paragraph's parent.
                    continue;
                }
                if inserted != accept {
                    // Rejected insertion / accepted deletion: the content goes.
                    continue;
                }
                // Accepted insertion / rejected deletion: the content stays, unwrapped.
                if !inserted {
                    revive_deleted(&mut el);
                }
                walk(&mut el, ops, depth + 1)?;
                out.append(&mut el.children);
                continue;
            }
        }
        let merges = is_w(&el, "p") && mark_merges(&el, ops);
        walk(&mut el, ops, depth + 1)?;
        if is_w(&el, "p") {
            if let Some(mut head) = carried.take() {
                // The surviving mark is this paragraph's: its properties stay, the carried
                // content goes in front of its own.
                let at = el
                    .children
                    .iter()
                    .position(|n| !matches!(n, Node::Element(e) if is_w(e, "pPr")))
                    .unwrap_or(el.children.len());
                head.append(&mut el.children.split_off(at));
                el.children.append(&mut head);
            }
            if merges {
                let at = el
                    .children
                    .iter()
                    .position(|n| !matches!(n, Node::Element(e) if is_w(e, "pPr")))
                    .unwrap_or(el.children.len());
                carried = Some(el.children.split_off(at));
                continue;
            }
        }
        out.push(Node::Element(el));
    }
    if carried.is_some() {
        parent.children = out;
        return Err(
            "Cannot resolve the paragraph mark change: there is no following paragraph to merge with"
                .into(),
        );
    }
    parent.children = out;
    resolve_property_changes(parent, ops);
    Ok(())
}

/// `w:rPrChange` / `w:pPrChange` / `w:tblPrChange`-style children: accept drops the record,
/// reject restores the previous properties it carries.
fn resolve_property_changes(props: &mut Element, ops: &HashMap<String, bool>) {
    let is_rpr = is_w(props, "rPr");
    let is_ppr = is_w(props, "pPr");
    if !is_rpr && !is_ppr {
        return;
    }
    let change_name = if is_rpr { "rPrChange" } else { "pPrChange" };
    let Some(pos) = props.children.iter().position(
        |n| matches!(n, Node::Element(e) if is_w(e, change_name) && decision(e, ops).is_some()),
    ) else {
        return;
    };
    let Node::Element(mut change) = props.children.remove(pos) else {
        return;
    };
    let accept = decision(&change, ops).unwrap_or(true);
    if accept {
        return;
    }
    // Reject: the previous properties are the change's own `w:rPr` / `w:pPr` child.
    let previous = std::mem::take(&mut change.children)
        .into_iter()
        .find_map(|n| match n {
            Node::Element(e) if is_w(&e, if is_rpr { "rPr" } else { "pPr" }) => Some(e),
            _ => None,
        });
    let Some(mut previous) = previous else { return };
    // A paragraph's pPr also owns the mark's rPr and the section's sectPr: keep those.
    let keep =
        |n: &Node| is_ppr && matches!(n, Node::Element(e) if is_w(e, "rPr") || is_w(e, "sectPr"));
    let kept: Vec<Node> = std::mem::take(&mut props.children)
        .into_iter()
        .filter(keep)
        .collect();
    props.children = std::mem::take(&mut previous.children);
    props.children.extend(kept);
}

#[cfg(test)]
mod tests {
    use super::*;
    use nitro_xml_opc::xml::parse_xml_str;

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

    fn run(xml_body: &str, ops: &[(&str, bool)]) -> Result<String, String> {
        let xml = format!(r#"<w:body xmlns:w="{W}">{xml_body}</w:body>"#);
        let mut doc = parse_xml_str(&xml).unwrap();
        let ops: HashMap<String, bool> = ops.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        apply_revision_ops(&mut doc.root, &ops)?;
        Ok(crate::write::build_document_xml_for_tests(&doc.root))
    }

    #[test]
    fn catches_rejected_deletion_staying_deleted_or_keeping_deltext() {
        // Catches: Reject on a w:del leaving w:delText (hidden text) instead of live w:t, or dropping the text.
        let out = run(
            r#"<w:p><w:del w:id="1" w:author="a"><w:r><w:delText>old</w:delText></w:r></w:del><w:ins w:id="2" w:author="a"><w:r><w:t>new</w:t></w:r></w:ins></w:p>"#,
            &[("1", false), ("2", false)],
        )
        .unwrap();
        assert!(out.contains("<w:t>old</w:t>"), "{out}");
        assert!(
            !out.contains("delText") && !out.contains("new") && !out.contains("w:ins"),
            "{out}"
        );
    }

    #[test]
    fn catches_accept_touching_other_revisions() {
        // Catches: resolving one change rewriting or dropping a neighbouring change (must stay as the plain serialization).
        let body = r#"<w:p><w:ins w:id="1" w:author="a"><w:r><w:t>A</w:t></w:r></w:ins><w:ins w:id="2" w:author="b" w:date="2020-01-01T00:00:00Z"><w:r><w:t>B</w:t></w:r></w:ins></w:p>"#;
        let untouched = run(body, &[("99", true)]).unwrap();
        let out = run(body, &[("1", true)]).unwrap();
        let neighbour = &untouched[untouched.find("<w:ins w:author=\"b\"").unwrap()..];
        assert!(out.ends_with(neighbour), "{out}");
        assert!(out.contains("<w:r><w:t>A</w:t></w:r><w:ins"), "{out}");
    }

    #[test]
    fn catches_reject_format_change_not_restoring_previous_run_properties() {
        // Catches: Reject on w:rPrChange keeping the new formatting instead of the recorded previous one.
        let out = run(
            r#"<w:p><w:r><w:rPr><w:b/><w:rPrChange w:id="3" w:author="a"><w:rPr><w:i/></w:rPr></w:rPrChange></w:rPr><w:t>x</w:t></w:r></w:p>"#,
            &[("3", false)],
        )
        .unwrap();
        assert!(
            out.contains("<w:rPr><w:i/></w:rPr>")
                && !out.contains("w:b/")
                && !out.contains("rPrChange"),
            "{out}"
        );
    }

    #[test]
    fn catches_accepted_paragraph_deletion_not_joining_into_the_next_paragraph() {
        // Catches: Accept on a deleted paragraph mark leaving two paragraphs (or losing the next paragraph's properties).
        let body = r#"<w:p><w:pPr><w:pStyle w:val="A"/><w:rPr><w:del w:id="4" w:author="a"/></w:rPr></w:pPr><w:r><w:t>one </w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="B"/></w:pPr><w:r><w:t>two</w:t></w:r></w:p>"#;
        let out = run(body, &[("4", true)]).unwrap();
        assert_eq!(out.matches("<w:p>").count(), 1, "{out}");
        assert!(
            out.contains(r#"<w:pStyle w:val="B"/>"#) && !out.contains(r#"w:val="A""#),
            "{out}"
        );
        assert!(out.contains("one </w:t></w:r><w:r><w:t>two"), "{out}");
        let kept = run(body, &[("4", false)]).unwrap();
        assert_eq!(kept.matches("<w:p>").count(), 2, "{kept}");
        assert!(!kept.contains("w:del"), "{kept}");
        // The last paragraph has nothing to merge into.
        assert!(run(
            r#"<w:p><w:pPr><w:rPr><w:del w:id="4" w:author="a"/></w:rPr></w:pPr></w:p>"#,
            &[("4", true)]
        )
        .is_err());
    }
}
