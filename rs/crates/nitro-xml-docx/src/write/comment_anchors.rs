// SPDX-License-Identifier: MIT
//! Comment range markers in `word/document.xml` on save.
//!
//! Comments are modeled per run (`commentIds`), so the markers around a changed paragraph are
//! rebuilt from the model instead of trusting their old positions: typing inside a commented
//! word, splitting a run, adding, replying to or deleting a comment all keep every marker next
//! to the text it belongs to. Paragraphs and comments the edit did not touch keep their original
//! markers byte for byte.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;

use nitro_xml_opc::xml::{ns, Element, Node};

use super::element::{make_w, set_w_attr};
use super::inline::replaceable_inline_indices;
use crate::body_blocks::kid_paths;
use crate::edit::host::DocxHost;
use crate::layout::review_markup::paragraph_refs;

fn is_w(el: &Element, local: &str) -> bool {
    el.local == local && el.ns.as_deref() == Some(ns::W)
}

fn w_id(el: &Element) -> Option<&str> {
    el.attrs
        .iter()
        .find(|a| a.local == "id" && a.ns.as_deref() == Some(ns::W))
        .map(|a| a.value.as_str())
}

fn reference_id(run: &Element) -> Option<&str> {
    if !is_w(run, "r") {
        return None;
    }
    run.children.iter().find_map(|n| match n {
        Node::Element(e) if is_w(e, "commentReference") => w_id(e),
        _ => None,
    })
}

fn run_ids(run: &Value) -> impl Iterator<Item = &str> {
    run.get("commentIds")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
}

/// Ids whose markers must be rebuilt: new comments, and every comment on a paragraph (or table)
/// the edit changed, before or after.
pub fn ids_to_refresh(host: &DocxHost, new_ids: &HashSet<String>) -> HashSet<String> {
    let mut out: HashSet<String> = new_ids.clone();
    // Before the first edit the live blocks are the open snapshot.
    let base_src = if host.base_blocks_ready {
        &host.base_blocks
    } else {
        &host.blocks
    };
    let bases: HashMap<&str, &Value> = base_src
        .iter()
        .filter_map(|b| Some((b.get("id")?.as_str()?, b)))
        .collect();
    let collect = |block: &Value, out: &mut HashSet<String>| {
        for p in paragraph_refs(std::slice::from_ref(block)) {
            for run in p
                .get("runs")
                .and_then(|r| r.as_array())
                .into_iter()
                .flatten()
            {
                out.extend(run_ids(run).map(str::to_owned));
            }
        }
    };
    for block in &host.blocks {
        let base = block
            .get("id")
            .and_then(|v| v.as_str())
            .and_then(|id| bases.get(id));
        if base.is_none_or(|b| *b != block) {
            collect(block, &mut out);
            if let Some(b) = base {
                collect(b, &mut out);
            }
        }
    }
    out
}

/// Take every marker of `ids` out of the tree; returns the reference runs removed, by id.
fn strip(el: &mut Element, ids: &HashSet<String>, refs: &mut HashMap<String, Element>) {
    let mut kept: Vec<Node> = Vec::with_capacity(el.children.len());
    for child in std::mem::take(&mut el.children) {
        match child {
            Node::Element(mut e) => {
                let marker = (is_w(&e, "commentRangeStart") || is_w(&e, "commentRangeEnd"))
                    && w_id(&e).is_some_and(|id| ids.contains(id));
                if marker {
                    continue;
                }
                if let Some(id) = reference_id(&e).map(str::to_owned) {
                    if ids.contains(&id) {
                        refs.insert(id, e);
                        continue;
                    }
                }
                strip(&mut e, ids, refs);
                kept.push(Node::Element(e));
            }
            other => kept.push(other),
        }
    }
    el.children = kept;
}

fn marker(local: &str, id: &str) -> Element {
    let mut e = make_w(local);
    set_w_attr(&mut e, "id", id);
    e
}

fn reference_run(id: &str) -> Element {
    let mut r = make_w("r");
    r.children
        .push(Node::Element(marker("commentReference", id)));
    r
}

/// Element paths (child indices from `body`) of every paragraph, in the order of
/// [`paragraph_refs`] over `blocks`.
fn paragraph_paths(body: &Element, blocks: &[Value]) -> Result<Vec<Vec<usize>>, String> {
    // Blocks inside block-level content controls and custom XML too, as the reader numbers them.
    let kids = crate::body_blocks::block_paths(body);
    if kids.len() != blocks.len() {
        return Err("comment anchors: body blocks do not match the model".into());
    }
    let mut out = Vec::new();
    for (block, bi) in blocks.iter().zip(&kids) {
        match block.get("type").and_then(|t| t.as_str()) {
            Some("paragraph") => out.push(bi.clone()),
            Some("table") => {
                let Some(tbl) = crate::body_blocks::at_path(body, bi) else {
                    return Err("comment anchors: table element missing".into());
                };
                let rows = kid_paths(tbl, "tr");
                let model_rows = block.get("rows").and_then(|r| r.as_array());
                let model_rows = model_rows.map_or(&[][..], Vec::as_slice);
                if rows.len() != model_rows.len() {
                    return Err("comment anchors: table rows do not match the model".into());
                }
                for (row, row_path) in model_rows.iter().zip(&rows) {
                    let Some(tr) = crate::body_blocks::at_path(tbl, row_path) else {
                        continue;
                    };
                    let cells = kid_paths(tr, "tc");
                    let model_cells = row.as_array().map_or(&[][..], Vec::as_slice);
                    if cells.len() != model_cells.len() {
                        return Err("comment anchors: table cells do not match the model".into());
                    }
                    for (cell, cell_path) in model_cells.iter().zip(&cells) {
                        let Some(tc) = crate::body_blocks::at_path(tr, cell_path) else {
                            continue;
                        };
                        let paras = kid_paths(tc, "p");
                        let model_paras = cell
                            .get("paragraphs")
                            .and_then(|p| p.as_array())
                            .map_or(&[][..], Vec::as_slice);
                        if paras.len() != model_paras.len() {
                            return Err(
                                "comment anchors: cell paragraphs do not match the model".into()
                            );
                        }
                        for path in &paras {
                            out.push(
                                [bi, row_path, cell_path, path]
                                    .into_iter()
                                    .flatten()
                                    .copied()
                                    .collect(),
                            );
                        }
                    }
                }
            }
            _ => return Err("comment anchors: unsupported block".into()),
        }
    }
    Ok(out)
}

fn at_path<'a>(body: &'a mut Element, path: &[usize]) -> Option<&'a mut Element> {
    let mut cur = body;
    for &i in path {
        match cur.children.get_mut(i)? {
            Node::Element(e) => cur = e,
            Node::Text(_) => return None,
        }
    }
    Some(cur)
}

/// (paragraph ordinal, run ordinal) of a carrying run.
type RunAt = (usize, usize);
/// A marker insertion: (position among the paragraph's children, 0 = end / 1 = start, id order, nodes).
type Insert = (usize, u8, u64, Vec<Node>);

/// Rebuild the markers of `refresh` ids; strip those of `deleted` ids.
///
/// `xml_id` maps a model id to the id written in the file (new comments get numbers).
pub fn reanchor(
    root: &mut Element,
    host: &DocxHost,
    refresh: &HashSet<String>,
    deleted: &HashSet<String>,
    xml_id: &dyn Fn(&str) -> String,
) -> Result<(), String> {
    reanchor_blocks(root, &host.blocks, refresh, deleted, xml_id)
}

/// [`reanchor`] for the body blocks `blocks` (the model of exactly the blocks under `root`'s body).
pub(crate) fn reanchor_blocks(
    root: &mut Element,
    blocks: &[Value],
    refresh: &HashSet<String>,
    deleted: &HashSet<String>,
    xml_id: &dyn Fn(&str) -> String,
) -> Result<(), String> {
    if refresh.is_empty() && deleted.is_empty() {
        return Ok(());
    }
    let body = find_body(root).ok_or("w:body not found")?;
    let mut strip_ids: HashSet<String> = refresh.iter().map(|i| xml_id(i)).collect();
    strip_ids.extend(deleted.iter().cloned());
    let mut refs: HashMap<String, Element> = HashMap::new();
    strip(body, &strip_ids, &mut refs);

    // First and last carrying run of each refreshed id: (paragraph ordinal, run ordinal).
    let paras = paragraph_refs(blocks);
    let mut span: BTreeMap<String, (RunAt, RunAt)> = BTreeMap::new();
    for (pi, p) in paras.iter().enumerate() {
        for (ri, run) in p
            .get("runs")
            .and_then(|r| r.as_array())
            .into_iter()
            .flatten()
            .enumerate()
        {
            for id in run_ids(run).filter(|id| refresh.contains(*id)) {
                span.entry(id.to_owned())
                    .and_modify(|s| s.1 = (pi, ri))
                    .or_insert(((pi, ri), (pi, ri)));
            }
        }
    }
    if span.is_empty() {
        return Ok(());
    }
    let paths = paragraph_paths(body, blocks)?;
    // (position among the paragraph's children, 0 = end / 1 = start, id order, node)
    let mut inserts: HashMap<usize, Vec<Insert>> = HashMap::new();
    let order = |id: &str| xml_id(id).parse::<u64>().unwrap_or(u64::MAX);
    for (id, ((sp, sr), (ep, er))) in &span {
        let file_id = xml_id(id);
        for (pi, ri, is_start) in [(*sp, *sr, true), (*ep, *er, false)] {
            let path = paths.get(pi).ok_or("comment anchors: paragraph missing")?;
            let p = at_path(body, path).ok_or("comment anchors: paragraph element missing")?;
            let slots = replaceable_inline_indices(p);
            let model_runs = paras[pi]
                .get("runs")
                .and_then(|r| r.as_array())
                .map_or(0, Vec::len);
            let at = (slots.len() == model_runs)
                .then(|| slots.get(ri).copied())
                .flatten()
                .ok_or_else(|| {
                format!(
                    "Cannot place comment {id}: paragraph {} has inline content the writer cannot anchor in",
                    paras[pi].get("id").and_then(|v| v.as_str()).unwrap_or("?")
                )
                })?;
            if is_start {
                inserts.entry(pi).or_default().push((
                    at,
                    1,
                    order(id),
                    vec![Node::Element(marker("commentRangeStart", &file_id))],
                ));
            } else {
                let mut r = refs
                    .remove(&file_id)
                    .unwrap_or_else(|| reference_run(&file_id));
                for a in r.children.iter_mut() {
                    if let Node::Element(e) = a {
                        if is_w(e, "commentReference") {
                            set_w_attr(e, "id", &file_id);
                        }
                    }
                }
                inserts.entry(pi).or_default().push((
                    at + 1,
                    0,
                    order(id),
                    vec![
                        Node::Element(marker("commentRangeEnd", &file_id)),
                        Node::Element(r),
                    ],
                ));
            }
        }
    }
    for (pi, mut list) in inserts {
        list.small_sort_by_key(|(pos, kind, ord, _)| (*pos, *kind, *ord));
        let p = at_path(body, &paths[pi]).ok_or("comment anchors: paragraph element missing")?;
        let old = std::mem::take(&mut p.children);
        let mut next = list.into_iter().peekable();
        let mut out: Vec<Node> = Vec::with_capacity(old.len() + 4);
        for (i, child) in old.into_iter().enumerate() {
            while next.peek().is_some_and(|(pos, ..)| *pos <= i) {
                out.extend(next.next().expect("peeked").3);
            }
            out.push(child);
        }
        for (.., nodes) in next {
            out.extend(nodes);
        }
        p.children = out;
    }
    Ok(())
}

fn find_body(root: &mut Element) -> Option<&mut Element> {
    if is_w(root, "body") {
        return Some(root);
    }
    for child in &mut root.children {
        if let Node::Element(e) = child {
            if let Some(found) = find_body(e) {
                return Some(found);
            }
        }
    }
    None
}
