// SPDX-License-Identifier: MIT
//! The story's blocks as Word shows them (#1390): `w:p` and `w:tbl` children of a body, header,
//! footer or note, including those inside a block-level content control (`w:sdt` ->
//! `w:sdtContent`, ECMA-376 Part 1 §17.5.2.30 sdt (Block-Level Structured Document Tag)) or a
//! block-level custom XML element (`w:customXml`, §17.5.1.6). Word draws their paragraphs and
//! tables in place. The reader numbers blocks in this order, and every writer path that maps
//! model blocks onto XML uses the same walk, so a wrapper stays where it is on save.

use nitro_xml_opc::small_sort::SmallSort;
use nitro_xml_opc::xml::{ns, Element, Node};

fn is_w(e: &Element, local: &str) -> bool {
    e.local == local && e.ns.as_deref() == Some(ns::W)
}

/// A `w:p` or `w:tbl`.
pub fn is_block(e: &Element) -> bool {
    is_w(e, "p") || is_w(e, "tbl")
}

/// A block-level wrapper whose content is more blocks.
pub fn is_block_wrapper(e: &Element) -> bool {
    is_w(e, "sdt") || is_w(e, "customXml")
}

/// Does the container hold a block-level wrapper (at any depth of wrappers)?
pub fn has_block_wrappers(container: &Element) -> bool {
    container
        .children
        .iter()
        .any(|n| matches!(n, Node::Element(e) if is_block_wrapper(e)))
}

/// Child indices from `container` to each block, in reading order.
pub fn block_paths(container: &Element) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    let mut prefix = Vec::new();
    collect_paths(container, &mut prefix, &mut out);
    out
}

fn collect_paths(el: &Element, prefix: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
    for (i, node) in el.children.iter().enumerate() {
        let Node::Element(e) = node else { continue };
        prefix.push(i);
        if is_block(e) {
            out.push(prefix.clone());
        } else if is_w(e, "sdt") {
            for (j, c) in e.children.iter().enumerate() {
                if let Node::Element(content) = c {
                    if is_w(content, "sdtContent") {
                        prefix.push(j);
                        collect_paths(content, prefix, out);
                        prefix.pop();
                    }
                }
            }
        } else if is_w(e, "customXml") {
            collect_paths(e, prefix, out);
        }
        prefix.pop();
    }
}

/// The blocks, in reading order.
pub fn blocks(container: &Element) -> Vec<&Element> {
    let mut out = Vec::new();
    collect(container, &mut out);
    out
}

fn collect<'a>(el: &'a Element, out: &mut Vec<&'a Element>) {
    for node in &el.children {
        let Node::Element(e) = node else { continue };
        if is_block(e) {
            out.push(e);
        } else if is_w(e, "sdt") {
            for c in &e.children {
                if let Node::Element(content) = c {
                    if is_w(content, "sdtContent") {
                        collect(content, out);
                    }
                }
            }
        } else if is_w(e, "customXml") {
            collect(e, out);
        }
    }
}

/// The blocks, in reading order, for in-place changes.
pub fn blocks_mut(container: &mut Element) -> Vec<&mut Element> {
    let mut out = Vec::new();
    collect_mut(container, &mut out);
    out
}

fn collect_mut<'a>(el: &'a mut Element, out: &mut Vec<&'a mut Element>) {
    for node in el.children.iter_mut() {
        let Node::Element(e) = node else { continue };
        if is_block(e) {
            out.push(e);
        } else if is_w(e, "sdt") {
            for c in e.children.iter_mut() {
                if let Node::Element(content) = c {
                    if is_w(content, "sdtContent") {
                        collect_mut(content, out);
                    }
                }
            }
        } else if is_w(e, "customXml") {
            collect_mut(e, out);
        }
    }
}

/// Child indices from `parent` to each `local` child (a table's `tr`, a row's `tc`, a cell's `p`), in
/// reading order: Word also wraps a row, a cell or a cell's paragraphs in a content control or custom
/// XML (§17.5.2.32 row-level, §17.5.2.33 cell-level) and draws what it holds in place.
pub fn kid_paths(parent: &Element, local: &str) -> Vec<Vec<usize>> {
    fn walk(el: &Element, local: &str, prefix: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        for (i, node) in el.children.iter().enumerate() {
            let Node::Element(e) = node else { continue };
            prefix.push(i);
            if is_w(e, local) {
                out.push(prefix.clone());
            } else if is_block_wrapper(e) || is_w(e, "sdtContent") && is_w(el, "sdt") {
                walk(e, local, prefix, out);
            }
            prefix.pop();
        }
    }
    let mut out = Vec::new();
    walk(parent, local, &mut Vec::new(), &mut out);
    out
}

/// The elements at [`kid_paths`].
pub fn kids<'a>(parent: &'a Element, local: &str) -> Vec<&'a Element> {
    kid_paths(parent, local)
        .iter()
        .filter_map(|path| at_path(parent, path))
        .collect()
}

/// Put `outputs` where the `local` children of `parent` stand, inside the wrappers that hold them.
/// `false`, with nothing changed, when their number differs: which wrapper a new one belongs in is
/// not known.
pub fn replace_kids(parent: &mut Element, local: &str, outputs: &[Element]) -> bool {
    let paths = kid_paths(parent, local);
    if paths.len() != outputs.len() {
        return false;
    }
    for (path, new) in paths.iter().zip(outputs) {
        if let Some(slot) = at_path_mut(parent, path) {
            *slot = new.clone();
        }
    }
    true
}

/// The element at `path` (child indices from `container`).
pub fn at_path<'a>(container: &'a Element, path: &[usize]) -> Option<&'a Element> {
    let mut el = container;
    for &i in path {
        match el.children.get(i)? {
            Node::Element(e) => el = e,
            Node::Text(_) => return None,
        }
    }
    Some(el)
}

pub fn at_path_mut<'a>(container: &'a mut Element, path: &[usize]) -> Option<&'a mut Element> {
    let mut el = container;
    for &i in path {
        match el.children.get_mut(i)? {
            Node::Element(e) => el = e,
            Node::Text(_) => return None,
        }
    }
    Some(el)
}

/// Write the model's blocks over a container that holds block-level wrappers, keeping each
/// wrapper around the blocks it held.
///
/// `slot_ids[k]` is the model id of the k-th original block ([`blocks`] order) and `outputs` the
/// new blocks with their ids. A block whose id matches a later original slot replaces that slot;
/// a new block, or one moved before an earlier one, goes right after the previous output, in the
/// same parent. Original slots no output claims are removed, and a wrapper left with no blocks
/// with them. `w:sectPr` stays last in the container.
pub fn replace_blocks_keeping_wrappers(
    container: &mut Element,
    slot_ids: &[Option<String>],
    outputs: &[(Option<String>, Element)],
) {
    let paths = block_paths(container);
    let slot_of: std::collections::HashMap<&str, usize> = slot_ids
        .iter()
        .enumerate()
        .take(paths.len())
        .filter_map(|(k, id)| id.as_deref().map(|id| (id, k)))
        .collect();
    // Decide where each output goes: in place over a slot, or after a placed block.
    enum Place {
        Slot(usize),
        After(Option<usize>), // after the slot of the previous placed output (None: container start)
    }
    // Keep in place the most outputs whose slots are already in order (a longest increasing run
    // of slot numbers), so an insert, delete or move touches only the blocks that changed.
    let mut claimed = vec![false; paths.len()];
    let cand: Vec<Option<usize>> = outputs
        .iter()
        .map(|(id, _)| {
            let k = id.as_deref().and_then(|id| slot_of.get(id).copied())?;
            (!std::mem::replace(&mut claimed[k], true)).then_some(k)
        })
        .collect();
    let keep = longest_increasing(&cand);
    let mut used = vec![false; paths.len()];
    let mut last_slot: Option<usize> = None;
    let mut plan: Vec<Place> = Vec::with_capacity(outputs.len());
    for (i, k) in cand.iter().enumerate() {
        match k {
            Some(k) if keep[i] => {
                used[*k] = true;
                last_slot = Some(*k);
                plan.push(Place::Slot(*k));
            }
            _ => plan.push(Place::After(last_slot)),
        }
    }
    // Replace slots in place first: paths stay valid while no child list changes length.
    for (p, (_, block)) in plan.iter().zip(outputs) {
        if let Place::Slot(k) = p {
            if let Some(el) = at_path_mut(container, &paths[*k]) {
                *el = block.clone();
            }
        }
    }
    // Inserts, grouped by the slot they follow, then removals, from the deepest and last
    // positions first so earlier paths stay valid.
    let mut inserts: Vec<(Option<usize>, Vec<Element>)> = Vec::new();
    for (p, (_, block)) in plan.iter().zip(outputs) {
        if let Place::After(after) = p {
            match inserts.last_mut() {
                Some((a, list)) if *a == *after => list.push(block.clone()),
                _ => inserts.push((*after, vec![block.clone()])),
            }
        }
    }
    enum Op {
        Insert(Vec<usize>, Vec<Element>), // parent path, index, blocks (index is last of the vec)
        Remove(Vec<usize>),
    }
    let mut ops: Vec<(Vec<usize>, Op)> = Vec::new();
    for (after, list) in inserts {
        let at = match after {
            Some(k) => {
                let mut p = paths[k].clone();
                *p.last_mut().unwrap() += 1;
                p
            }
            None => match paths.first() {
                Some(first) => first.clone(),
                None => vec![first_tail_index(container)],
            },
        };
        ops.push((at.clone(), Op::Insert(at, list)));
    }
    for (k, path) in paths.iter().enumerate() {
        if !used[k] {
            ops.push((path.clone(), Op::Remove(path.clone())));
        }
    }
    // Highest position first; at the same position, remove the old block before inserting
    // (the insert of "after slot k-1" lands where slot k was).
    ops.small_sort_by(|a, b| {
        b.0.cmp(&a.0).then_with(|| match (&a.1, &b.1) {
            (Op::Remove(_), Op::Insert(..)) => std::cmp::Ordering::Less,
            (Op::Insert(..), Op::Remove(_)) => std::cmp::Ordering::Greater,
            _ => std::cmp::Ordering::Equal,
        })
    });
    for (_, op) in ops {
        match op {
            Op::Remove(path) => {
                let (last, parent) = path.split_last().unwrap();
                if let Some(parent) = at_path_mut(container, parent) {
                    if *last < parent.children.len() {
                        parent.children.remove(*last);
                    }
                }
            }
            Op::Insert(path, list) => {
                let (last, parent) = path.split_last().unwrap();
                if let Some(parent) = at_path_mut(container, parent) {
                    let at = (*last).min(parent.children.len());
                    for (o, block) in list.into_iter().enumerate() {
                        parent.children.insert(at + o, Node::Element(block));
                    }
                }
            }
        }
    }
    drop_empty_wrappers(container);
    move_sect_pr_last(container);
}

/// Which entries of `seq` form a longest strictly increasing subsequence (entries that are `None`
/// take no part). O(n log n).
fn longest_increasing(seq: &[Option<usize>]) -> Vec<bool> {
    let mut tails: Vec<usize> = Vec::new(); // index into seq of the smallest tail per length
    let mut prev: Vec<Option<usize>> = vec![None; seq.len()];
    for (i, v) in seq.iter().enumerate() {
        let Some(v) = *v else { continue };
        let at = tails.partition_point(|&t| seq[t].unwrap() < v);
        if at > 0 {
            prev[i] = Some(tails[at - 1]);
        }
        if at == tails.len() {
            tails.push(i);
        } else {
            tails[at] = i;
        }
    }
    let mut keep = vec![false; seq.len()];
    let mut cur = tails.last().copied();
    while let Some(i) = cur {
        keep[i] = true;
        cur = prev[i];
    }
    keep
}

/// Where blocks go in a container with none: before a trailing `w:sectPr`.
fn first_tail_index(container: &Element) -> usize {
    container
        .children
        .iter()
        .position(|n| matches!(n, Node::Element(e) if is_w(e, "sectPr")))
        .unwrap_or(container.children.len())
}

/// Remove block-level wrappers left with no blocks: every block a control held was deleted, as
/// when the whole control is selected and deleted in Word. Keeps the model and the file the same
/// length (an empty `w:sdtContent` is not valid block content).
fn drop_empty_wrappers(el: &mut Element) {
    for node in el.children.iter_mut() {
        if let Node::Element(e) = node {
            if is_w(e, "sdt") {
                for c in e.children.iter_mut() {
                    if let Node::Element(content) = c {
                        if is_w(content, "sdtContent") {
                            drop_empty_wrappers(content);
                        }
                    }
                }
            } else if is_w(e, "customXml") {
                drop_empty_wrappers(e);
            }
        }
    }
    el.children
        .retain(|n| !matches!(n, Node::Element(e) if is_block_wrapper(e) && wrapper_is_empty(e)));
}

fn wrapper_is_empty(e: &Element) -> bool {
    if is_w(e, "sdt") {
        return e.children.iter().all(|c| match c {
            Node::Element(content) if is_w(content, "sdtContent") => blocks(content).is_empty(),
            _ => true,
        });
    }
    blocks(e).is_empty()
}

fn move_sect_pr_last(container: &mut Element) {
    if let Some(i) = container
        .children
        .iter()
        .position(|n| matches!(n, Node::Element(e) if is_w(e, "sectPr")))
    {
        let sp = container.children.remove(i);
        container.children.push(sp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nitro_xml_opc::xml::parse_xml_str;

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

    fn body(inner: &str) -> Element {
        let xml = format!(r#"<w:body xmlns:w="{W}">{inner}</w:body>"#);
        parse_xml_str(&xml).unwrap().root
    }

    fn p(text: &str) -> Element {
        blocks(&body(&format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")))[0].clone()
    }

    fn texts(el: &Element) -> Vec<String> {
        blocks(el)
            .iter()
            .map(|b| {
                let mut s = String::new();
                fn walk(e: &Element, s: &mut String) {
                    for n in &e.children {
                        match n {
                            Node::Element(c) => walk(c, s),
                            Node::Text(t) => s.push_str(t),
                        }
                    }
                }
                walk(b, &mut s);
                s
            })
            .collect()
    }

    fn sdt_texts(el: &Element) -> Vec<String> {
        let sdt = el
            .children
            .iter()
            .find_map(|n| match n {
                Node::Element(e) if is_w(e, "sdt") => Some(e),
                _ => None,
            })
            .expect("the content control is kept");
        texts(
            sdt.children
                .iter()
                .find_map(|n| match n {
                    Node::Element(e) if is_w(e, "sdtContent") => Some(e),
                    _ => None,
                })
                .unwrap(),
        )
    }

    const DOC: &str = r#"<w:p><w:r><w:t>A</w:t></w:r></w:p><w:sdt><w:sdtPr><w:alias w:val="Box"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>B</w:t></w:r></w:p><w:customXml w:element="x"><w:p><w:r><w:t>C</w:t></w:r></w:p></w:customXml></w:sdtContent></w:sdt><w:p><w:r><w:t>D</w:t></w:r></w:p><w:sectPr/>"#;

    #[test]
    fn catches_blocks_inside_content_controls_skipped_or_out_of_order() {
        // Catches: a paragraph inside a block-level content control or custom XML element missing
        // from the walk, or listed out of reading order. Negative control: a plain body has no
        // wrappers and the same order.
        let b = body(DOC);
        assert!(has_block_wrappers(&b));
        assert_eq!(texts(&b), ["A", "B", "C", "D"]);
        assert_eq!(
            block_paths(&b),
            vec![vec![0], vec![1, 1, 0], vec![1, 1, 1, 0], vec![2]]
        );
        let plain = body("<w:p><w:r><w:t>A</w:t></w:r></w:p><w:tbl/>");
        assert!(!has_block_wrappers(&plain));
        assert_eq!(blocks(&plain).len(), 2);
    }

    fn ids(n: &[&str]) -> Vec<Option<String>> {
        n.iter().map(|s| Some((*s).to_owned())).collect()
    }

    #[test]
    fn catches_edits_moving_text_into_or_out_of_a_content_control() {
        // Catches: a positional write that shifts a paragraph across a content control's edge
        // when a paragraph is inserted before it or deleted, a control dropped on save, and
        // sectPr not last.
        let slots = ids(&["p0", "p1", "p2", "p3"]);
        // Edit B in place.
        let mut b = body(DOC);
        replace_blocks_keeping_wrappers(
            &mut b,
            &slots,
            &[
                (Some("p0".into()), p("A")),
                (Some("p1".into()), p("B2")),
                (Some("p2".into()), p("C")),
                (Some("p3".into()), p("D")),
            ],
        );
        assert_eq!(texts(&b), ["A", "B2", "C", "D"]);
        assert_eq!(sdt_texts(&b), ["B2", "C"]);
        // Insert after A: the new paragraph stays outside the control.
        let mut b = body(DOC);
        replace_blocks_keeping_wrappers(
            &mut b,
            &slots,
            &[
                (Some("p0".into()), p("A")),
                (None, p("new")),
                (Some("p1".into()), p("B")),
                (Some("p2".into()), p("C")),
                (Some("p3".into()), p("D")),
            ],
        );
        assert_eq!(texts(&b), ["A", "new", "B", "C", "D"]);
        assert_eq!(sdt_texts(&b), ["B", "C"]);
        // Insert after B: inside the control. Delete A and D.
        let mut b = body(DOC);
        replace_blocks_keeping_wrappers(
            &mut b,
            &slots,
            &[
                (Some("p1".into()), p("B")),
                (None, p("B+")),
                (Some("p2".into()), p("C")),
            ],
        );
        assert_eq!(texts(&b), ["B", "B+", "C"]);
        assert_eq!(sdt_texts(&b), ["B", "B+", "C"]);
        assert!(matches!(b.children.last(), Some(Node::Element(e)) if is_w(e, "sectPr")));
        // Delete everything in the control: the control goes too, and the file has the model's
        // blocks only.
        let mut b = body(DOC);
        replace_blocks_keeping_wrappers(
            &mut b,
            &slots,
            &[(Some("p0".into()), p("A")), (Some("p3".into()), p("D"))],
        );
        assert_eq!(texts(&b), ["A", "D"]);
        assert!(!has_block_wrappers(&b));
        // A block moved before an earlier one is written at its new place.
        let mut b = body(DOC);
        replace_blocks_keeping_wrappers(
            &mut b,
            &slots,
            &[
                (Some("p3".into()), p("D")),
                (Some("p0".into()), p("A")),
                (Some("p1".into()), p("B")),
                (Some("p2".into()), p("C")),
            ],
        );
        assert_eq!(texts(&b), ["D", "A", "B", "C"]);
    }
}
