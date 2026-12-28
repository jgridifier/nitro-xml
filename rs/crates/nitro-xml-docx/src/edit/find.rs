// SPDX-License-Identifier: MIT
//! Find and Replace over the body text, table cells included, in reading order. A replacement keeps the look of the
//! first character it replaces and leaves every other run of the paragraph alone. Text a tracked change has struck is
//! not searched, and neither are the marks of notes, pictures and breaks: a match never spans one. Headers, footers and
//! notes are not searched.

use serde_json::Value;

use super::host::{table_cells, DocxHost};
use super::text::{delete_text, insert_text, is_atom_run};
use nitro_xml_opc::edit::EditError;

#[derive(Debug, Clone, Default)]
pub struct TextQuery {
    pub query: String,
    pub match_case: bool,
    pub whole_word: bool,
}

/// A match inside one paragraph. `index` is the paragraph's `blockIndex` (see [`DocxHost::cell_path`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextHit {
    pub index: usize,
    /// UTF-8 byte range of the paragraph's plain text (its runs joined).
    pub start: usize,
    pub end: usize,
}

/// A character no typed query can hold, standing in for text that is not searched.
const WALL: char = '\u{0}';

/// Upper and lower case count as one unless `match_case`; a straight quote finds the curly ones, as in Word.
fn fold(c: char, match_case: bool) -> char {
    let c = match c {
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{201c}' | '\u{201d}' => '"',
        c => c,
    };
    if match_case {
        return c;
    }
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether Find looks at this run's text.
fn searched(run: &Value) -> bool {
    let kind = run
        .get("revision")
        .and_then(|r| r.get("kind"))
        .and_then(Value::as_str);
    !matches!(kind, Some("delete" | "moveFrom")) && !is_atom_run(run)
}

/// Every match in one paragraph, as byte ranges, left to right and never overlapping.
fn find_in_paragraph(paragraph: &Value, needle: &[char], q: &TextQuery) -> Vec<(usize, usize)> {
    let Some(runs) = paragraph.get("runs").and_then(Value::as_array) else {
        return Vec::new();
    };
    // (byte offset, character as written, character as compared)
    let mut hay: Vec<(usize, char, char)> = Vec::new();
    let mut base = 0usize;
    for run in runs {
        let text = run.get("text").and_then(Value::as_str).unwrap_or("");
        if searched(run) {
            hay.extend(
                text.char_indices()
                    .map(|(i, c)| (base + i, c, fold(c, q.match_case))),
            );
        } else {
            // Also for a picture or a break, which has no text of its own.
            hay.push((base, WALL, WALL));
        }
        base += text.len();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        let end = i + needle.len();
        let same = hay[i..end].iter().zip(needle).all(|(h, n)| h.2 == *n);
        let whole = !q.whole_word
            || ((i == 0 || !is_word(hay[i - 1].1))
                && hay.get(end).is_none_or(|after| !is_word(after.1)));
        if same && whole {
            let (last, c, _) = hay[end - 1];
            out.push((hay[i].0, last + c.len_utf8()));
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// Every match in the body, in reading order: a table's cells come where the table stands.
pub fn find_text(host: &DocxHost, q: &TextQuery) -> Vec<TextHit> {
    let needle: Vec<char> = q.query.chars().map(|c| fold(c, q.match_case)).collect();
    let mut out = Vec::new();
    if needle.is_empty() || needle.contains(&WALL) {
        return out;
    }
    let mut push = |index: usize, paragraph: &Value| {
        out.extend(
            find_in_paragraph(paragraph, &needle, q)
                .into_iter()
                .map(|(start, end)| TextHit { index, start, end }),
        );
    };
    let mut cell = host.blocks.len();
    for (i, block) in host.blocks.iter().enumerate() {
        if block.get("type").and_then(Value::as_str) == Some("paragraph") {
            push(i, block);
        }
        for (row, col, count) in table_cells(block) {
            let paragraphs = block["rows"][row][col]["paragraphs"].as_array();
            for (n, p) in paragraphs.into_iter().flatten().enumerate() {
                push(cell + n, p);
            }
            cell += count;
        }
    }
    out
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReplaceReport {
    pub replaced: usize,
    /// Matches left alone because their paragraph refuses the edit (another reviewer's insertion while tracking, a
    /// redlined paragraph that could not be saved).
    pub refused: usize,
}

/// Replace `hits` (as [`find_text`] gave them, on this very text) with `with`. A paragraph that refuses the edit keeps
/// its text and is counted; the others are still replaced. `caret` (paragraph and byte offset) stays beside the text it
/// was beside; one inside a match goes after the new text.
pub fn replace_hits(
    host: &mut DocxHost,
    hits: &[TextHit],
    with: &str,
    caret: &mut (usize, usize),
) -> ReplaceReport {
    let mut report = ReplaceReport::default();
    // Numbering a tracked change reads every revision of the document: count on from one reading instead.
    let counting = host.tracking.is_some() && host.revision_seq.is_none();
    if counting {
        host.revision_seq = host.next_revision_id().parse::<u64>().ok().map(|n| n - 1);
    }
    for hit in hits.iter().rev() {
        let Ok(before) = host.paragraph(hit.index).cloned() else {
            report.refused += 1;
            continue;
        };
        let len = text_len(host, hit.index);
        if replace_one(host, hit, with).is_ok() {
            report.replaced += 1;
            if caret.0 == hit.index && caret.1 > hit.start {
                caret.1 = (caret.1.max(hit.end) + text_len(host, hit.index)).saturating_sub(len);
            }
        } else {
            if let Ok(p) = host.paragraph_mut(hit.index) {
                *p = before;
            }
            report.refused += 1;
        }
    }
    if counting {
        host.revision_seq = None;
    }
    report
}

fn text_len(host: &DocxHost, index: usize) -> usize {
    host.paragraph(index)
        .ok()
        .and_then(|p| p.get("runs"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| r.get("text").and_then(Value::as_str))
        .map(str::len)
        .sum()
}

fn replace_one(host: &mut DocxHost, hit: &TextHit, with: &str) -> Result<(), EditError> {
    let (index, start, end) = (hit.index, hit.start, hit.end);
    if host.tracking.is_some() {
        // Struck text stays where it was and the new text follows it; the author's own insertion is simply gone.
        let before = text_len(host, index);
        delete_text(host, index, start, end)?;
        let gone = before.saturating_sub(text_len(host, index));
        // The deletion numbers each run it struck: the insertion comes after all of them.
        let struck = host
            .paragraph(index)
            .ok()
            .and_then(|p| p["runs"].as_array())
            .map_or(0, Vec::len);
        if let Some(n) = host.revision_seq.as_mut() {
            *n += struck as u64;
        }
        if with.is_empty() {
            return Ok(());
        }
        insert_text(host, index, end - gone, with)?;
        if let Some(n) = host.revision_seq.as_mut() {
            *n += 1;
        }
        return Ok(());
    }
    if with.is_empty() {
        return delete_text(host, index, start, end);
    }
    // Typed right after the first replaced character, the new text joins its run and so takes its look.
    let first = host
        .paragraph(index)
        .ok()
        .and_then(|p| char_len_at(p, start))
        .ok_or_else(|| EditError::Other {
            message: "the match is no longer in the paragraph".into(),
        })?;
    insert_text(host, index, start + first, with)?;
    delete_text(host, index, start + first + with.len(), end + with.len())?;
    delete_text(host, index, start, start + first)
}

/// UTF-8 length of the character at byte `at` of the paragraph's plain text.
fn char_len_at(paragraph: &Value, at: usize) -> Option<usize> {
    let mut base = 0usize;
    for run in paragraph.get("runs")?.as_array()? {
        let text = run.get("text").and_then(Value::as_str).unwrap_or("");
        if at < base + text.len() {
            return text.get(at - base..)?.chars().next().map(char::len_utf8);
        }
        base += text.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::host::Tracking;
    use serde_json::json;

    fn q(query: &str) -> TextQuery {
        TextQuery {
            query: query.into(),
            ..TextQuery::default()
        }
    }

    fn para(id: &str, runs: Value) -> Value {
        json!({ "type": "paragraph", "id": id, "runs": runs })
    }

    fn texts(host: &DocxHost, i: usize) -> Vec<(String, bool)> {
        host.paragraph(i).unwrap()["runs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["text"].as_str().unwrap_or("").to_owned(),
                    r["bold"] == json!(true),
                )
            })
            .collect()
    }

    #[test]
    fn finds_cells_in_reading_order_and_never_across_a_wall() {
        // Catches: Replace missing the text in tables, or taking a match whose middle is struck or a picture.
        let host = DocxHost::stub(vec![
            para("p0", json!([{ "text": "Fee fee" }])),
            json!({ "type": "table", "id": "t", "rows": [[
                { "paragraphs": [para("c0", json!([{ "text": "fees" }]))] },
                { "paragraphs": [para("c1", json!([{ "text": "a" }])), para("c2", json!([{ "text": "a FEE" }]))] },
            ]] }),
            para(
                "p1",
                json!([
                    { "text": "fe" }, { "text": "x", "revision": { "kind": "delete", "author": "A", "id": "1" } }, { "text": "e fe" },
                    { "text": "", "image": {} }, { "text": "e" },
                    { "text": "fee", "revision": { "kind": "delete", "author": "A", "id": "2" } },
                ]),
            ),
        ]);
        let at = |q: &TextQuery| -> Vec<_> {
            find_text(&host, q)
                .iter()
                .map(|h| (h.index, h.start, h.end))
                .collect()
        };
        assert_eq!(at(&q("fee")), [(0, 0, 3), (0, 4, 7), (3, 0, 3), (5, 2, 5)]);
        let whole = TextQuery {
            whole_word: true,
            ..q("fee")
        };
        assert_eq!(at(&whole), [(0, 0, 3), (0, 4, 7), (5, 2, 5)]);
        let cased = TextQuery {
            match_case: true,
            ..q("FEE")
        };
        assert_eq!(at(&cased), [(5, 2, 5)]);
    }

    #[test]
    fn replace_keeps_the_first_characters_look_and_the_other_runs() {
        // Catches: Replace All flattening a paragraph to one look, or breaking on text outside ASCII (it once panicked).
        let mut host = DocxHost::stub(vec![para(
            "p0",
            json!([{ "text": "Été à l\u{2019}é" }, { "text": "té ", "bold": true }, { "text": "ÉTÉ" }]),
        )]);
        let hits = find_text(&host, &q("été"));
        assert_eq!(hits.len(), 3);
        let mut caret = (0, "Été à l\u{2019}été ".len());
        let r = replace_hits(&mut host, &hits, "summer", &mut caret);
        assert_eq!(caret.1, "summer à l\u{2019}summer ".len());
        assert_eq!((r.replaced, r.refused), (3, 0));
        assert_eq!(
            texts(&host, 0),
            [
                ("summer à l\u{2019}summer".into(), false),
                (" ".into(), true),
                ("summer".into(), false)
            ]
        );
        // A straight quote finds the curly one.
        assert_eq!(find_text(&host, &q("l'su")).len(), 1);
        let hits = find_text(&host, &q("summer"));
        assert_eq!(replace_hits(&mut host, &hits, "", &mut (0, 0)).replaced, 3);
        assert_eq!(texts(&host, 0)[0].0, " à l\u{2019}");
    }

    #[test]
    fn a_tracked_replace_strikes_the_old_text_and_inserts_the_new_after_it() {
        // Catches: Replace with Track Changes on losing the old text, or giving two changes the same id.
        let mut host = DocxHost::stub(vec![para(
            "p0",
            json!([{ "text": "a " }, { "text": "fee", "bold": true }, { "text": " and a fee" }]),
        )]);
        host.base_blocks_ready = true;
        host.base_blocks = host.blocks.clone().into();
        host.tracking = Some(Tracking {
            author: "Ada".into(),
            date: "2026-01-01T00:00:00Z".into(),
        });
        let hits = find_text(&host, &q("fee"));
        let r = replace_hits(&mut host, &hits, "charge", &mut (0, 0));
        assert_eq!((r.replaced, r.refused), (2, 0));
        let runs = host.paragraph(0).unwrap()["runs"].as_array().unwrap();
        let row: Vec<_> = runs
            .iter()
            .map(|r| {
                (
                    r["text"].as_str().unwrap(),
                    r["revision"]["kind"].as_str().unwrap_or(""),
                    r["bold"] == json!(true),
                )
            })
            .collect();
        assert_eq!(
            row,
            [
                ("a ", "", false),
                ("fee", "delete", true),
                ("charge", "insert", true),
                (" and a ", "", false),
                ("fee", "delete", false),
                ("charge", "insert", false),
            ]
        );
        let ids: std::collections::BTreeSet<_> = runs
            .iter()
            .filter_map(|r| r["revision"]["id"].as_str())
            .collect();
        assert_eq!(ids.len(), 4);
        // The struck text is not found again.
        assert!(find_text(&host, &q("fee")).is_empty());
        // Cutting into the author's own insertion leaves its two halves one change; every deletion has an id of its own.
        let hits = find_text(&host, &q("a"));
        assert_eq!(replace_hits(&mut host, &hits, "", &mut (0, 0)).refused, 0);
        let runs = host.paragraph(0).unwrap()["runs"].as_array().unwrap();
        let ids: Vec<_> = runs
            .iter()
            .filter_map(|r| r["revision"]["id"].as_str())
            .collect();
        let once: std::collections::BTreeSet<_> = ids.iter().collect();
        assert_eq!((ids.len(), once.len()), (9, 7), "{runs:?}");
    }
}
