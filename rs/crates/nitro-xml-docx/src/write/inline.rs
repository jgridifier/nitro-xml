// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/write-inline.ts (collectInlineSlots subset); changes listed in PROVENANCE.md.

use nitro_xml_opc::xml::{ns, Element, Node};

use crate::xml_util::ElementExt;

pub struct InlineSlot {
    pub element: Option<Element>,
    /// The `w:hyperlink` the run sat in (children removed), so a rewrite can put it back.
    pub link_wrapper: Option<Element>,
    /// A run the writer cannot rebuild from the model (a field character, a footnote
    /// reference, a picture, a `w:fldSimple`): it is written back unchanged, or the paragraph is
    /// refused.
    pub opaque: bool,
    /// Model runs this slot stands for: 1 for a run, the wrapper's run count for the first slot
    /// of a content control / smart tag / custom XML wrapper (whose `element` is the whole
    /// wrapper), 0 for the wrapper's later runs (no element; written with the first).
    pub group_len: usize,
}

fn run_is_safe(run: &Element) -> bool {
    // `w:lastRenderedPageBreak` is Word's layout cache; the reader skips it and Word rebuilds it.
    let content: Vec<&Element> = run
        .element_children()
        .into_iter()
        .filter(|e| e.local != "rPr" && !crate::breaks::is_cached_page_break(e))
        .collect();
    if content.len() == 1 {
        let only = content[0];
        if only.local == "t" || only.local == "delText" || only.local == "tab" || only.local == "br"
        {
            return true;
        }
    }
    // Several pieces in one run (`text<tab/>text`, `text<br/>text`): the reader joins them into
    // one string with `\t` / `\n`, which the writer splits back into the same elements. A page or
    // column break, or a break that clears floats, would come back as a plain line break.
    content.iter().all(|e| match e.local.as_str() {
        "t" | "delText" | "tab" => true,
        "br" => plain_line_break(e),
        _ => false,
    })
}

fn plain_line_break(br: &Element) -> bool {
    br.attrs.iter().all(|a| {
        a.ns.as_deref() == Some("http://www.w3.org/2000/xmlns/")
            || (a.local == "type" && a.value == "textWrapping")
    })
}

/// Run content the model keeps as a marker and the writer copies back as it was.
fn run_is_opaque(run: &Element) -> bool {
    let content: Vec<&Element> = run
        .element_children()
        .into_iter()
        .filter(|e| e.local != "rPr" && !crate::breaks::is_cached_page_break(e))
        .collect();
    if !content.is_empty() && content.iter().all(|e| e.local == "instrText") {
        return true;
    }
    match content.as_slice() {
        [only] => matches!(
            only.local.as_str(),
            "fldChar"
                | "footnoteReference"
                | "endnoteReference"
                | "footnoteRef"
                | "endnoteRef"
                | "sym"
                | "drawing"
                | "pict"
                | "object"
                | "AlternateContent"
        ),
        _ => false,
    }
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
            // Spelling and grammar marks: Word recomputes them on open.
            | "proofErr"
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
                    let opaque = !run_is_safe(e);
                    if opaque && !run_is_opaque(e) {
                        return None;
                    }
                    slots.push(InlineSlot {
                        element: Some(e.clone()),
                        link_wrapper: None,
                        opaque,
                        group_len: 1,
                    });
                } else if e.local == "hyperlink" {
                    let mut wrapper = e.clone();
                    wrapper.children.clear();
                    for inner in &e.children {
                        match inner {
                            Node::Element(r)
                                if r.ns.as_deref() == Some(ns::W) && r.local == "r" =>
                            {
                                if crate::revisions::is_comment_reference_run(r) || !run_is_safe(r)
                                {
                                    return None;
                                }
                                slots.push(InlineSlot {
                                    element: Some(r.clone()),
                                    link_wrapper: Some(wrapper.clone()),
                                    opaque: false,
                                    group_len: 1,
                                });
                            }
                            Node::Element(m)
                                if m.ns.as_deref() == Some(ns::W) && m.local == "proofErr" => {}
                            Node::Text(t) if t.trim().is_empty() => {}
                            _ => return None,
                        }
                    }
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
                                    link_wrapper: None,
                                    opaque: false,
                                    group_len: 1,
                                });
                            }
                            // A spelling mark inside a tracked insertion: dropped on rewrite,
                            // as Word rechecks spelling on open.
                            Node::Element(m)
                                if m.ns.as_deref() == Some(ns::W) && m.local == "proofErr" => {}
                            Node::Text(t) if t.trim().is_empty() => {}
                            _ => return None,
                        }
                    }
                } else if e.local == "fldSimple" {
                    // The reader models a simple field as one placeholder run; the writer copies
                    // the field back as it was.
                    slots.push(InlineSlot {
                        element: Some(e.clone()),
                        link_wrapper: None,
                        opaque: true,
                        group_len: 1,
                    });
                } else if crate::revisions::inline_wrapper_content(e).is_some() {
                    // A content control, smart tag or custom XML wrapper: the reader shows its
                    // runs; the writer copies the whole wrapper back when they are unchanged.
                    let n = wrapper_run_count(e)?;
                    if n > 0 {
                        slots.push(InlineSlot {
                            element: Some(e.clone()),
                            link_wrapper: None,
                            opaque: true,
                            group_len: n,
                        });
                        for _ in 1..n {
                            slots.push(InlineSlot {
                                element: None,
                                link_wrapper: None,
                                opaque: true,
                                group_len: 0,
                            });
                        }
                    }
                } else {
                    return None;
                }
            }
            // An equation (#1441): the reader models it as one run; the writer copies it back as it was, or writes the
            // run's OMML when it changed.
            Node::Element(e) if crate::equation::is_equation_element(e) => {
                slots.push(InlineSlot {
                    element: Some(e.clone()),
                    link_wrapper: None,
                    opaque: true,
                    group_len: 1,
                });
            }
            Node::Text(t) if !t.trim().is_empty() => return None,
            _ => {}
        }
    }
    Some(slots)
}

/// Model runs the reader makes from an inline wrapper (`w:sdt`, `w:smartTag`, `w:customXml`), or
/// `None` when it holds anything but plain runs, marks and nested wrappers (the writer then
/// refuses an edit to the paragraph rather than guess).
pub fn wrapper_run_count(wrapper: &Element) -> Option<usize> {
    let content = crate::revisions::inline_wrapper_content(wrapper)?;
    let mut n = 0;
    for child in &content.children {
        match child {
            Node::Element(e) if e.ns.as_deref() == Some(ns::W) => {
                if e.local == "r" {
                    if !crate::revisions::is_comment_reference_run(e) {
                        n += 1;
                    }
                } else if is_passthrough(&e.local)
                    || matches!(e.local.as_str(), "smartTagPr" | "customXmlPr")
                {
                } else if crate::revisions::inline_wrapper_content(e).is_some() {
                    n += wrapper_run_count(e)?;
                } else {
                    return None;
                }
            }
            Node::Text(t) if t.trim().is_empty() => {}
            _ => return None,
        }
    }
    Some(n)
}

pub fn replaceable_inline_indices(paragraph: &Element) -> Vec<usize> {
    paragraph
        .children
        .iter()
        .enumerate()
        .filter_map(|(i, n)| {
            if let Node::Element(e) = n {
                if crate::equation::is_equation_element(e) {
                    return Some(i);
                }
                if e.ns.as_deref() == Some(ns::W)
                    && ((e.local == "r" && !crate::revisions::is_comment_reference_run(e))
                        || e.local == "hyperlink"
                        || e.local == "fldSimple"
                        || is_revision_wrapper(e)
                        || wrapper_run_count(e).is_some_and(|n| n > 0))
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
