// SPDX-License-Identifier: MIT
//! Paragraph ids that survive a save (#698).
//!
//! Every body paragraph, table cells included, carries `paraId`: Word's own `w14:paraId` when the
//! file has a usable one, otherwise a fresh one. Ids are unique in the body, stay with a paragraph
//! through edits and undo, and are written back on every dirty save, so an agent, a server and a
//! colleague's copy can all point at the same paragraph by id instead of by position.
//!
//! Fresh ids are deterministic (a hash of the paragraph's position-based block id, stepped past
//! any id already taken), so two sessions that open the same file and make the same edits agree.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

/// `w14` (Word 2010) namespace, where `paraId` and `textId` live.
pub const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";

/// Word requires paraId < 0x80000000 and written as 8 hex digits.
const LIMIT: u32 = 0x8000_0000;

/// Parse a `paraId` value; `None` when Word would not accept it.
pub fn parse_para_id(s: &str) -> Option<u32> {
    if s.len() != 8 {
        return None;
    }
    u32::from_str_radix(s, 16)
        .ok()
        .filter(|v| *v != 0 && *v < LIMIT)
}

pub fn format_para_id(v: u32) -> String {
    format!("{v:08X}")
}

/// Visit every paragraph of a body in document order: top-level ones and those in table cells.
pub fn for_each_body_paragraph_mut(blocks: &mut [Value], f: &mut dyn FnMut(&mut Value)) {
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("paragraph") => f(block),
            Some("table") => {
                let Some(rows) = block.get_mut("rows").and_then(Value::as_array_mut) else {
                    continue;
                };
                for row in rows {
                    let Some(cells) = row.as_array_mut() else {
                        continue;
                    };
                    for cell in cells {
                        if let Some(ps) = cell.get_mut("paragraphs").and_then(Value::as_array_mut) {
                            for p in ps {
                                f(p);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Same walk, read-only.
pub fn for_each_body_paragraph<'a>(blocks: &'a [Value], f: &mut dyn FnMut(&'a Value)) {
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("paragraph") => f(block),
            Some("table") => {
                let rows = block.get("rows").and_then(Value::as_array);
                for row in rows.into_iter().flatten() {
                    for cell in row.as_array().into_iter().flatten() {
                        let ps = cell.get("paragraphs").and_then(Value::as_array);
                        for p in ps.into_iter().flatten() {
                            f(p);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn own_id(p: &Value) -> Option<u32> {
    p.get("paraId")
        .and_then(Value::as_str)
        .and_then(parse_para_id)
}

/// True when some paragraph has no usable id or repeats an earlier one.
pub fn needs_para_ids(blocks: &[Value]) -> bool {
    let mut seen = HashSet::new();
    let mut needs = false;
    for_each_body_paragraph(blocks, &mut |p| {
        if !needs {
            needs = !own_id(p).is_some_and(|id| seen.insert(id));
        }
    });
    needs
}

/// Give every body paragraph a unique, valid `paraId`, then return whether anything changed.
///
/// When two paragraphs share an id, the one that had it when the document was opened keeps it
/// (`owners`: paraId → that paragraph's block id, from the opened blocks), so a paste or a
/// split before the original does not take its id away; without an owner the first in document
/// order keeps it. Every other paragraph without a usable id gets a fresh one.
pub fn ensure_para_ids_owned(blocks: &mut [Value], owners: Option<&HashMap<u32, String>>) -> bool {
    if !needs_para_ids(blocks) {
        return false;
    }
    let mut keeper: HashMap<u32, usize> = HashMap::new();
    let mut taken = HashSet::new();
    let mut n = 0usize;
    for_each_body_paragraph(blocks, &mut |p| {
        if let Some(id) = own_id(p) {
            taken.insert(id);
            let owned = owners
                .and_then(|o| o.get(&id))
                .is_some_and(|owner| p.get("id").and_then(Value::as_str) == Some(owner));
            if owned {
                keeper.insert(id, n);
            } else {
                keeper.entry(id).or_insert(n);
            }
        }
        n += 1;
    });
    let mut n = 0usize;
    for_each_body_paragraph_mut(blocks, &mut |p| {
        let idx = n;
        n += 1;
        if own_id(p).is_some_and(|id| keeper.get(&id) == Some(&idx)) {
            return;
        }
        let seed = p.get("id").and_then(Value::as_str).unwrap_or("");
        let mut v = fnv1a(seed) % LIMIT;
        while v == 0 || taken.contains(&v) {
            v = (v + 1) % LIMIT;
        }
        taken.insert(v);
        if let Some(o) = p.as_object_mut() {
            o.insert("paraId".into(), Value::String(format_para_id(v)));
        }
    });
    true
}

/// [`ensure_para_ids_owned`] with no record of who had each id first.
pub fn ensure_para_ids(blocks: &mut [Value]) -> bool {
    ensure_para_ids_owned(blocks, None)
}

/// paraId → block id of the paragraph that carries it, for [`ensure_para_ids_owned`].
pub fn para_id_owners(blocks: &[Value]) -> HashMap<u32, String> {
    let mut out = HashMap::new();
    for_each_body_paragraph(blocks, &mut |p| {
        if let (Some(id), Some(block)) = (own_id(p), p.get("id").and_then(Value::as_str)) {
            out.entry(id).or_insert_with(|| block.to_owned());
        }
    });
    out
}

fn fnv1a(s: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in s.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

#[cfg(test)]
mod tests {
    // Catches: paragraphs without Word ids, or with repeated ones (a split copies its block),
    // leaving two paragraphs an agent cannot tell apart after a save.
    use super::*;
    use serde_json::json;

    #[test]
    fn fills_missing_and_repeated_ids_keeping_the_first() {
        let mut blocks = vec![
            json!({"type":"paragraph","id":"p0","paraId":"1A2B3C4D","runs":[]}),
            json!({"type":"paragraph","id":"p0-s1","paraId":"1A2B3C4D","runs":[]}),
            json!({"type":"paragraph","id":"p1","runs":[]}),
            json!({"type":"paragraph","id":"p2","paraId":"FFFFFFFF","runs":[]}),
            json!({"type":"table","id":"t3","rows":[[{"paragraphs":[
                {"type":"paragraph","id":"t3r0c0p0","runs":[]}
            ]}]]}),
        ];
        assert!(ensure_para_ids(&mut blocks));
        let mut ids = Vec::new();
        for_each_body_paragraph(&blocks, &mut |p| {
            ids.push(p["paraId"].as_str().unwrap().to_owned())
        });
        assert_eq!(ids[0], "1A2B3C4D");
        assert_eq!(ids.len(), 5);
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 5, "{ids:?}");
        assert!(ids.iter().all(|s| parse_para_id(s).is_some()), "{ids:?}");
        assert!(!needs_para_ids(&blocks));
        assert!(!ensure_para_ids(&mut blocks), "second pass changes nothing");
        // Deterministic: the same input gets the same ids.
        let mut again = vec![json!({"type":"paragraph","id":"p1","runs":[]})];
        ensure_para_ids(&mut again);
        let mut alone = vec![json!({"type":"paragraph","id":"p1","runs":[]})];
        ensure_para_ids(&mut alone);
        assert_eq!(again, alone);
    }

    #[test]
    fn the_paragraph_that_had_the_id_keeps_it_when_a_copy_lands_before_it() {
        let opened = vec![json!({"type":"paragraph","id":"p0","paraId":"0000ABCD","runs":[]})];
        let owners = para_id_owners(&opened);
        let mut blocks = vec![
            json!({"type":"paragraph","id":"paste-1","paraId":"0000ABCD","runs":[]}),
            json!({"type":"paragraph","id":"p0","paraId":"0000ABCD","runs":[]}),
        ];
        assert!(ensure_para_ids_owned(&mut blocks, Some(&owners)));
        assert_eq!(blocks[1]["paraId"], "0000ABCD");
        assert_ne!(blocks[0]["paraId"], "0000ABCD");
    }
}
