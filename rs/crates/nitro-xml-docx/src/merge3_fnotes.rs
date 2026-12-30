// SPDX-License-Identifier: MIT
//! Footnotes and endnotes for the Word three-way merge (#698).
//!
//! A note lives in `footnotes.xml` / `endnotes.xml` and its body paragraph points at it by
//! `w:id`. The merge treats each note like a comment:
//!
//! - A note added here arrives with its paragraph, under an id the stored copy does not use.
//! - A note's text edited here, or the note deleted here (its reference gone from the merged
//!   body), carries when the stored copy left it as it was; when both sides changed it, the
//!   preferred side wins and the report lists the conflict.
//!
//! The parts are patched as text, so notes the merge does not touch keep their bytes. A note
//! holding a picture or a link (a relationship) is not copied: the paragraph that needs it stays
//! as stored and the report says why.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use nitro_xml_opc::xml::ns;
use serde_json::{json, Value};

use crate::merge3_notes::{needed_ns, open_tag, set_open_attr, PartOut, Work, XmlPart};
use crate::write::comment_parts::{attr, prefix_of, spans};

/// Footnotes or endnotes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoteKind {
    Foot,
    End,
}

impl NoteKind {
    pub fn local(self) -> &'static str {
        match self {
            Self::Foot => "footnote",
            Self::End => "endnote",
        }
    }
}

/// `w:id` → outer span of each note in a notes part.
pub(crate) fn note_spans(p: Option<&XmlPart>, kind: NoteKind) -> IndexMap<String, (usize, usize)> {
    let mut out = IndexMap::new();
    let Some(p) = p else { return out };
    let Some(wp) = prefix_of(&p.xml, ns::W) else {
        return out;
    };
    for (a, b) in spans(&p.xml, &format!("{wp}:{}", kind.local())) {
        if let Some(id) = attr(open_tag(&p.xml[a..b]), &format!("{wp}:id")) {
            out.insert(id, (a, b));
        }
    }
    out
}

/// Ids for notes added here: kept when the stored copy (and the base) do not use them, else the
/// next free number.
pub(crate) struct NotePlanner {
    pub kind: NoteKind,
    taken: HashSet<String>,
    next: i64,
    /// This side's id → the merged copy's id.
    pub map: IndexMap<String, String>,
}

impl NotePlanner {
    pub fn new(
        kind: NoteKind,
        base: Option<&XmlPart>,
        theirs: Option<&XmlPart>,
        mine: Option<&XmlPart>,
    ) -> Self {
        let mut taken: HashSet<String> = HashSet::new();
        let mut next = 1;
        let mut bump = |id: &str| {
            if let Ok(n) = id.parse::<i64>() {
                next = next.max(n + 1);
            }
        };
        for p in [base, theirs] {
            for id in note_spans(p, kind).into_keys() {
                bump(&id);
                taken.insert(id);
            }
        }
        for id in note_spans(mine, kind).into_keys() {
            bump(&id);
        }
        Self {
            kind,
            taken,
            next,
            map: IndexMap::new(),
        }
    }

    /// Whether this side's note `id` can be copied into the stored copy as it is.
    pub fn check(&self, m: Option<&XmlPart>, t: Option<&XmlPart>, id: &str) -> bool {
        let Some(mp) = m else { return false };
        let Some(&(a, b)) = note_spans(m, self.kind).get(id) else {
            return false;
        };
        let frag = &mp.xml[a..b];
        let dst = t.map_or(mp.xml.as_str(), |t| t.xml.as_str());
        needed_ns(frag, &mp.xml, dst).is_ok()
    }

    pub fn assign(&mut self, id: &str) -> String {
        if let Some(n) = self.map.get(id) {
            return n.clone();
        }
        let used = |x: &str, s: &Self| s.taken.contains(x) || s.map.values().any(|v| v == x);
        let new = if used(id, self) {
            loop {
                let c = self.next.to_string();
                self.next += 1;
                if !used(&c, self) {
                    break c;
                }
            }
        } else {
            id.to_owned()
        };
        self.map.insert(id.to_owned(), new.clone());
        new
    }
}

/// What one notes part's merge did.
#[derive(Default)]
pub(crate) struct NotesMerged {
    pub part: Option<PartOut>,
    pub added: usize,
    pub changed: usize,
    pub deleted: usize,
    pub conflicts: Vec<Value>,
    pub unmerged: Vec<Value>,
}

/// The three copies' notes of one kind, with their canonical forms (`w:id` → canon).
pub(crate) struct NoteInputs<'a> {
    pub b: Option<&'a XmlPart>,
    pub m: Option<&'a XmlPart>,
    pub t: Option<&'a XmlPart>,
    pub bc: &'a HashMap<String, String>,
    pub mc: &'a HashMap<String, String>,
    pub tc: &'a HashMap<String, String>,
}

/// Merge one notes part once the body is merged. `referenced` holds the note ids the merged body
/// points at.
pub(crate) fn merge_note_part(
    inp: &NoteInputs<'_>,
    planner: &NotePlanner,
    referenced: &HashSet<String>,
    prefer_mine: bool,
) -> NotesMerged {
    let kind = planner.kind;
    let what = kind.local();
    let mut out = NotesMerged::default();
    let added: Vec<(&String, &String)> = planner
        .map
        .iter()
        .filter(|(_, n)| referenced.contains(*n))
        .collect();
    let mspans = note_spans(inp.m, kind);
    let tspans = note_spans(inp.t, kind);
    // The stored copy's part, or this side's with every ordinary note taken out (separators,
    // which carry a `w:type`, stay) when the stored copy has none.
    let mut work = match (inp.t, inp.m) {
        (Some(t), _) => match Work::from(Some(t), None, &[]) {
            Some(w) => w,
            None => return out,
        },
        (None, Some(m)) => {
            if added.is_empty() {
                return out;
            }
            let Some(mut w) = Work::from(None, Some(m), &[]) else {
                return out;
            };
            let wp = prefix_of(&m.xml, ns::W).unwrap_or_else(|| "w".into());
            let mut cut: Vec<(usize, usize)> = mspans
                .values()
                .copied()
                .filter(|&(a, b)| attr(open_tag(&m.xml[a..b]), &format!("{wp}:type")).is_none())
                .collect();
            cut.sort_unstable();
            for (a, b) in cut.into_iter().rev() {
                w.xml.replace_range(a..b, "");
            }
            w
        }
        (None, None) => return out,
    };
    let creating = inp.t.is_none();
    let mxml = inp.m.map_or("", |m| m.xml.as_str());
    let mwp = prefix_of(mxml, ns::W).unwrap_or_else(|| "w".into());
    let copy = |id: &str, work: &mut Work| -> Option<String> {
        let &(a, b) = mspans.get(id)?;
        let frag = &mxml[a..b];
        if !creating {
            let decls = needed_ns(frag, mxml, &work.xml).ok()?;
            work.need(decls);
        }
        Some(frag.to_owned())
    };
    // Notes both copies started from.
    let mut ids: Vec<&String> = inp.bc.keys().collect();
    ids.small_sort();
    for id in ids {
        let base = &inp.bc[id];
        let mine = inp.mc.get(id);
        let theirs = inp.tc.get(id);
        if mine == Some(base) {
            continue;
        }
        let conflict = |k: &str| json!({ "kind": k, "note": what, "id": id, "kept": if prefer_mine { "mine" } else { "theirs" } });
        match (mine, theirs) {
            (Some(mc), Some(tc)) => {
                if tc == mc {
                    continue;
                }
                let theirs_changed = tc != base;
                if theirs_changed {
                    out.conflicts.push(conflict("noteChangedBothSides"));
                    if !prefer_mine {
                        continue;
                    }
                }
                if creating {
                    continue;
                }
                let Some(&(a, b)) = tspans.get(id) else {
                    continue;
                };
                match copy(id, &mut work) {
                    Some(frag) => {
                        work.edits.push((a, b, frag));
                        out.changed += 1;
                    }
                    None => out.unmerged.push(
                        json!({ "what": what, "id": id, "change": "edited", "reason": "relationship" }),
                    ),
                }
            }
            (Some(_), None) => {
                // Deleted in the stored copy, edited here.
                out.conflicts.push(conflict("noteDeletedThereChangedHere"));
                if prefer_mine && referenced.contains(id) {
                    match copy(id, &mut work) {
                        Some(frag) => {
                            work.adds.push_str(&frag);
                            out.changed += 1;
                        }
                        None => out.unmerged.push(
                            json!({ "what": what, "id": id, "change": "edited", "reason": "relationship" }),
                        ),
                    }
                }
            }
            (None, Some(tc)) => {
                if referenced.contains(id) {
                    continue;
                }
                if tc != base {
                    out.conflicts.push(conflict("noteDeletedHereChangedThere"));
                    if !prefer_mine {
                        continue;
                    }
                }
                if let Some(&(a, b)) = tspans.get(id) {
                    work.edits.push((a, b, String::new()));
                    out.deleted += 1;
                }
            }
            (None, None) => {}
        }
    }
    // Notes added here that a carried paragraph points at.
    for (mid, nid) in added {
        let Some(frag) = copy(mid, &mut work) else {
            out.unmerged.push(
                json!({ "what": what, "id": mid, "change": "added", "reason": "relationship" }),
            );
            continue;
        };
        let frag = if mid == nid {
            frag
        } else {
            set_open_attr(&frag, &format!("{mwp}:id"), mid, nid)
        };
        work.adds.push_str(&frag);
        out.added += 1;
    }
    out.part = work.finish();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(xml: &str) -> XmlPart {
        XmlPart {
            name: "word/footnotes.xml".into(),
            xml: xml.into(),
            rel_type: "",
            rel_target: "footnotes.xml".into(),
            content_type: None,
        }
    }

    #[test]
    fn planner_keeps_free_ids_and_renumbers_taken_ones() {
        // Catches: a note added here reusing an id the stored copy already gave its own note.
        let w = format!("xmlns:w=\"{}\"", ns::W);
        let theirs = part(&format!(
            "<w:footnotes {w}><w:footnote w:id=\"1\"/><w:footnote w:id=\"2\"/></w:footnotes>"
        ));
        let mine = part(&format!(
            "<w:footnotes {w}><w:footnote w:id=\"1\"/><w:footnote w:id=\"2\"/><w:footnote w:id=\"3\"/></w:footnotes>"
        ));
        let base = part(&format!(
            "<w:footnotes {w}><w:footnote w:id=\"1\"/></w:footnotes>"
        ));
        let mut p = NotePlanner::new(NoteKind::Foot, Some(&base), Some(&theirs), Some(&mine));
        assert_eq!(p.assign("3"), "3");
        assert_eq!(p.assign("2"), "4");
        assert_eq!(p.assign("2"), "4");
    }
}
