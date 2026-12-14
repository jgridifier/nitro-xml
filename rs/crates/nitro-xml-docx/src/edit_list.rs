// SPDX-License-Identifier: MIT
//! What changed in a Word document since it was opened, as a list of edits addressed by stable
//! paragraph ids (#698).
//!
//! Each entry names a paragraph by its `paraId` (see [`crate::para_ids`]), never by position, so
//! the list still means the same thing after a colleague inserted paragraphs above, after a save
//! and a reload, or on another copy of the file. Hosts show it as "what changed", agents read it
//! to see what a person did, and it is the input a Word merge replays onto a newer copy.
//!
//! Entries, in the order of the current document (deletions after, in their old order):
//! - `insert`: `{ op, paraId, after, text, inTable }`, `after` = paraId of the paragraph now
//!   before it (`null` at the start).
//! - `setText`: `{ op, paraId, text, was, formatChanged }`.
//! - `format`: `{ op, paraId }`: same text, other paragraph or run properties changed.
//! - `move`: `{ op, paraId, after }`: the paragraph now sits after `after`.
//! - `delete`: `{ op, paraId, text, after }`, `after` = paraId of the paragraph that was before it.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::para_ids::for_each_body_paragraph;

struct Para<'a> {
    id: &'a str,
    block: &'a Value,
    in_table: bool,
}

fn paragraphs(blocks: &[Value]) -> Vec<Para<'_>> {
    let mut out = Vec::new();
    for block in blocks {
        let in_table = block.get("type").and_then(Value::as_str) == Some("table");
        for_each_body_paragraph(std::slice::from_ref(block), &mut |p| {
            if let Some(id) = p.get("paraId").and_then(Value::as_str) {
                out.push(Para {
                    id,
                    block: p,
                    in_table,
                });
            }
        });
    }
    out
}

fn text_of(p: &Value) -> String {
    p.get("runs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| r.get("text").and_then(Value::as_str))
        .collect()
}

/// Paragraph JSON without the position-based `id` (it differs between equal paragraphs once
/// blocks move) and without `paraId`.
fn same_content(a: &Value, b: &Value) -> bool {
    match (a.as_object(), b.as_object()) {
        (Some(a), Some(b)) => {
            let keys = |o: &serde_json::Map<String, Value>| {
                o.iter()
                    .filter(|(k, _)| *k != "id" && *k != "paraId")
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<HashMap<_, _>>()
            };
            keys(a) == keys(b)
        }
        _ => a == b,
    }
}

/// Indexes (into `seq`) of a longest increasing subsequence.
fn lis(seq: &[usize]) -> HashSet<usize> {
    let mut tails: Vec<usize> = Vec::new(); // index into seq of the smallest tail per length
    let mut prev: Vec<Option<usize>> = vec![None; seq.len()];
    for (i, &v) in seq.iter().enumerate() {
        let pos = tails.partition_point(|&t| seq[t] < v);
        prev[i] = pos.checked_sub(1).map(|p| tails[p]);
        if pos == tails.len() {
            tails.push(i);
        } else {
            tails[pos] = i;
        }
    }
    let mut out = HashSet::new();
    let mut cur = tails.last().copied();
    while let Some(i) = cur {
        out.insert(i);
        cur = prev[i];
    }
    out
}

/// The edits that turn `base` into `current`. Both are body block lists whose paragraphs carry
/// `paraId`; paragraphs without one are skipped.
pub fn edit_list(base: &[Value], current: &[Value]) -> Vec<Value> {
    let old = paragraphs(base);
    let new = paragraphs(current);
    let old_at: HashMap<&str, usize> = old.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
    let new_ids: HashSet<&str> = new.iter().map(|p| p.id).collect();

    // Paragraphs present in both, in current order, by their old position; the ones outside the
    // longest run that kept its order are the ones that moved.
    let kept: Vec<(usize, usize)> = new
        .iter()
        .enumerate()
        .filter_map(|(ni, p)| old_at.get(p.id).map(|&oi| (ni, oi)))
        .collect();
    let order: Vec<usize> = kept.iter().map(|&(_, oi)| oi).collect();
    let stayed = lis(&order);
    let moved: HashSet<usize> = kept
        .iter()
        .enumerate()
        .filter(|(k, _)| !stayed.contains(k))
        .map(|(_, &(ni, _))| ni)
        .collect();

    let mut out = Vec::new();
    for (ni, p) in new.iter().enumerate() {
        let after = ni.checked_sub(1).map(|i| new[i].id);
        let Some(&oi) = old_at.get(p.id) else {
            out.push(json!({
                "op": "insert",
                "paraId": p.id,
                "after": after,
                "text": text_of(p.block),
                "inTable": p.in_table,
            }));
            continue;
        };
        if moved.contains(&ni) {
            out.push(json!({ "op": "move", "paraId": p.id, "after": after }));
        }
        let was = old[oi].block;
        if same_content(was, p.block) {
            continue;
        }
        let (text, was_text) = (text_of(p.block), text_of(was));
        if text != was_text {
            let mut a = was.clone();
            let mut b = p.block.clone();
            for v in [&mut a, &mut b] {
                if let Some(o) = v.as_object_mut() {
                    o.remove("runs");
                }
            }
            let runs_shape = |v: &Value| -> Vec<Value> {
                v.get("runs")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        let mut r = r.clone();
                        if let Some(o) = r.as_object_mut() {
                            o.remove("text");
                        }
                        r
                    })
                    .filter(|r| r.as_object().is_some_and(|o| !o.is_empty()))
                    .collect()
            };
            let format_changed = !same_content(&a, &b) || runs_shape(was) != runs_shape(p.block);
            out.push(json!({
                "op": "setText",
                "paraId": p.id,
                "text": text,
                "was": was_text,
                "formatChanged": format_changed,
            }));
        } else {
            out.push(json!({ "op": "format", "paraId": p.id }));
        }
    }
    for (oi, p) in old.iter().enumerate() {
        if !new_ids.contains(p.id) {
            out.push(json!({
                "op": "delete",
                "paraId": p.id,
                "text": text_of(p.block),
                "after": oi.checked_sub(1).map(|i| old[i].id),
            }));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    // Catches: an edit list that names paragraphs by position (wrong after an insert above), or
    // that misses a delete, a move, or a formatting-only change.
    use super::*;

    fn p(id: &str, text: &str) -> Value {
        json!({"type":"paragraph","id":format!("x{id}"),"paraId":id,"runs":[{"text":text}]})
    }

    #[test]
    fn lists_inserts_text_format_moves_and_deletes_by_id() {
        let base = vec![
            p("A", "one"),
            p("B", "two"),
            p("C", "three"),
            p("D", "four"),
        ];
        let mut bold = p("C", "three");
        bold["runs"][0]["bold"] = json!(true);
        let current = vec![
            p("N", "new"),
            p("A", "one!"),
            p("D", "four"),
            bold,
            // B deleted; D moved before C.
        ];
        let list = edit_list(&base, &current);
        let ops: Vec<(String, String)> = list
            .iter()
            .map(|e| {
                (
                    e["op"].as_str().unwrap().into(),
                    e["paraId"].as_str().unwrap().into(),
                )
            })
            .collect();
        assert_eq!(
            ops,
            vec![
                ("insert".into(), "N".into()),
                ("setText".into(), "A".into()),
                ("move".into(), "D".into()),
                ("format".into(), "C".into()),
                ("delete".into(), "B".into()),
            ],
            "{list:#?}"
        );
        assert_eq!(list[0]["after"], Value::Null);
        assert_eq!(list[1]["was"], "one");
        assert_eq!(list[1]["formatChanged"], false);
        assert_eq!(list[2]["after"], "A");
        assert_eq!(list[4]["after"], "A");
        assert!(edit_list(&base, &base).is_empty());
    }
}
