// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/write-inline.ts (collectInlineSlots subset); changes listed in PROVENANCE.md.

use nitro_xml_opc::xml::{ns, Element, Node};

use crate::xml_util::ElementExt;

pub struct InlineSlot {
    pub element: Option<Element>,
}

fn run_is_safe(run: &Element) -> bool {
    let content: Vec<&Element> = run
        .element_children()
        .into_iter()
        .filter(|e| e.local != "rPr")
        .collect();
    if content.len() == 1 {
        let only = content[0];
        if only.local == "t" || only.local == "delText" || only.local == "tab" || only.local == "br"
        {
            return true;
        }
    }
    content.is_empty()
}

/// Revision wrappers whose runs are modeled as ordinary runs carrying a `revision`.
pub fn is_revision_wrapper(e: &Element) -> bool {
    e.ns.as_deref() == Some(ns::W)
        && matches!(e.local.as_str(), "ins" | "del" | "moveFrom" | "moveTo")
}

/// Non-run siblings that sit between runs and stay where they are.
fn is_passthrough(local: &str) -> bool {
    matches!(
        local,
        "pPr"
            | "bookmarkStart"
            | "bookmarkEnd"
            | "moveFromRangeStart"
            | "moveFromRangeEnd"
            | "moveToRangeStart"
            | "moveToRangeEnd"
            | "commentRangeStart"
            | "commentRangeEnd"
    )
}

/// Collect modeled `w:r` slots in document order (runs inside `w:ins` / `w:del` / `w:moveFrom` /
/// `w:moveTo` included); returns `None` when inline content is unsafe.
pub fn collect_inline_slots(paragraph: &Element) -> Option<Vec<InlineSlot>> {
    let mut slots = Vec::new();
    for child in &paragraph.children {
        match child {
            Node::Element(e) if e.ns.as_deref() == Some(ns::W) => {
                if is_passthrough(&e.local) {
                    continue;
                }
                if e.local == "r" {
                    // The reference run beside a comment's end is not a modeled run.
                    if crate::revisions::is_comment_reference_run(e) {
                        continue;
                    }
                    if !run_is_safe(e) {
                        return None;
                    }
                    slots.push(InlineSlot {
                        element: Some(e.clone()),
                    });
                } else if is_revision_wrapper(e) {
                    for inner in &e.children {
                        match inner {
                            Node::Element(r)
                                if r.ns.as_deref() == Some(ns::W) && r.local == "r" =>
                            {
                                if !run_is_safe(r) {
                                    return None;
                                }
                                slots.push(InlineSlot {
                                    element: Some(r.clone()),
                                });
                            }
                            Node::Text(t) if t.trim().is_empty() => {}
                            _ => return None,
                        }
                    }
                } else {
                    return None;
                }
            }
            Node::Text(t) if !t.trim().is_empty() => return None,
            _ => {}
        }
    }
    Some(slots)
}

pub fn replaceable_inline_indices(paragraph: &Element) -> Vec<usize> {
    paragraph
        .children
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            if let Node::Element(e) = n {
                if e.ns.as_deref() == Some(ns::W)
                    && ((e.local == "r" && !crate::revisions::is_comment_reference_run(e))
                        || is_revision_wrapper(e))
                {
                    Some(i)
                } else {
                    None
                }
            } else {
                None
            }
        })
        .collect()
}
