// SPDX-License-Identifier: MIT
//! Find and Replace over a deck's shape text. Matching is on the flat text of each top-level shape
//! (paragraphs joined by `\n`, the same offsets the text caret uses). A replacement edits the run
//! segments in place: the new text takes the formatting of the first run the match touched, and the
//! text around it keeps its own runs. A slide's speaker notes are searched after its shapes (a hit whose shape id is
//! [`NOTES_TARGET`]). Tables and grouped shapes are not searched yet.

use super::host::{EditableElement, PptxHost};
use super::shapes::{flat_text_of, remap_text_to_segments, summary_text_of, TextSegmentSnap};

#[derive(Debug, Clone)]
pub struct TextQuery {
    pub query: String,
    pub match_case: bool,
    pub whole_word: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextHit {
    pub slide: u32,
    /// Position of the shape in the slide's element list (document order within the slide).
    pub element: u32,
    pub shape_id: String,
    /// Match range in code points of the shape's flat text.
    pub start: usize,
    pub end: usize,
    /// The paragraph holding the match, for a result list.
    pub context: String,
}

/// Where one replacement goes: a slide, a shape and the start offset of the match inside it.
pub type MatchAt<'a> = (u32, &'a str, usize);

/// The `shape_id` of a hit in a slide's speaker notes (no shape id starts with `#`).
pub const NOTES_TARGET: &str = "#notes";

fn fold(c: char, match_case: bool) -> char {
    if match_case {
        return c;
    }
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Match ranges `(start, end)` in code points, non-overlapping, left to right.
pub fn find_in_text(text: &str, q: &TextQuery) -> Vec<(usize, usize)> {
    let needle: Vec<char> = q.query.chars().map(|c| fold(c, q.match_case)).collect();
    let chars: Vec<char> = text.chars().collect();
    let hay: Vec<char> = chars.iter().map(|c| fold(*c, q.match_case)).collect();
    let mut out = Vec::new();
    if needle.is_empty() || hay.len() < needle.len() {
        return out;
    }
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        let end = i + needle.len();
        let word_ok = !q.whole_word
            || ((i == 0 || !is_word(chars[i - 1])) && (end == chars.len() || !is_word(chars[end])));
        if hay[i..end] == *needle && word_ok {
            out.push((i, end));
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// The text Find searches: the caret's flat text. The shape's stored `text` also spells out the list markers the
/// list style draws ("• " before each line), which the caret never counts, so a match found in it would be selected
/// one or two code points off; the segments hold what is painted as typed text (a list marker takes none).
fn flat_text(el: &EditableElement) -> String {
    if !el.text_segments.is_empty() {
        return flat_text_of(&el.text_segments);
    }
    el.text.clone().unwrap_or_default()
}

/// Every match in the deck, in document order (slide, shape, offset).
pub fn find_text(host: &PptxHost, q: &TextQuery) -> Vec<TextHit> {
    let mut out = Vec::new();
    for (si, slide) in host.slides.iter().enumerate() {
        for (ei, el) in slide.elements.iter().enumerate() {
            let text = flat_text(el);
            for (start, end) in find_in_text(&text, q) {
                out.push(TextHit {
                    slide: si as u32,
                    element: ei as u32,
                    shape_id: el.id.clone(),
                    start,
                    end,
                    context: paragraph_around(&text, start),
                });
            }
        }
        // The slide's speaker notes come after its shapes, as PowerPoint's Find walks a slide.
        let notes = slide.notes.as_deref().unwrap_or_default();
        for (start, end) in find_in_text(notes, q) {
            out.push(TextHit {
                slide: si as u32,
                element: slide.elements.len() as u32,
                shape_id: NOTES_TARGET.to_owned(),
                start,
                end,
                context: paragraph_around(notes, start),
            });
        }
    }
    out
}

/// The paragraph of `text` holding code point `start`, for a result list.
fn paragraph_around(text: &str, start: usize) -> String {
    let paragraph_start = text
        .chars()
        .take(start)
        .collect::<Vec<_>>()
        .iter()
        .rposition(|c| *c == '\n')
        .map_or(0, |p| p + 1);
    text.chars()
        .skip(paragraph_start)
        .take_while(|c| *c != '\n')
        .take(160)
        .collect()
}

/// Replace `[s, e)` (code points of the flat text) by `with`, in the first run the range touches.
fn splice_segments(segs: &mut Vec<TextSegmentSnap>, s: usize, e: usize, with: &str) -> bool {
    let mut at = 0;
    let mut first = None;
    for (i, seg) in segs.iter().enumerate() {
        let len = seg.text.chars().count();
        if at + len > s {
            first = Some((i, at));
            break;
        }
        at += len;
    }
    let Some((i0, a0)) = first else {
        return false;
    };
    let head: String = segs[i0].text.chars().take(s - a0).collect();
    let mut tail = String::new();
    let mut at = a0 + segs[i0].text.chars().count();
    if e < at {
        tail = segs[i0].text.chars().skip(e - a0).collect();
    }
    let mut j = i0 + 1;
    while at < e {
        let Some(seg) = segs.get_mut(j) else {
            return false;
        };
        let len = seg.text.chars().count();
        if at + len <= e {
            seg.text.clear();
        } else {
            seg.text = seg.text.chars().skip(e - at).collect();
        }
        at += len;
        j += 1;
    }
    segs[i0].text = format!("{head}{with}{tail}");
    // Only the runs the match emptied go; an empty paragraph elsewhere keeps its one segment and with it its
    // paragraph properties (a `a:buNone`), so the shape's summary still reads it as the file does (#1382).
    let mut idx = 0;
    segs.retain(|seg| {
        let k = idx;
        idx += 1;
        k <= i0 || k >= j || !seg.text.is_empty() || seg.is_paragraph_break
    });
    true
}

/// Replace every match (or only the one at `only`) with `with`. One caller-side undo step covers the
/// whole call. Returns how many replacements were made.
pub fn replace_text(
    host: &mut PptxHost,
    q: &TextQuery,
    with: &str,
    only: Option<MatchAt<'_>>,
) -> Result<usize, String> {
    let mut total = 0;
    for si in 0..host.slides.len() {
        let mut changed = false;
        for ei in 0..host.slides[si].elements.len() {
            let el = &host.slides[si].elements[ei];
            if only.is_some_and(|(s, id, _)| s as usize != si || id != el.id) {
                continue;
            }
            let text = flat_text(el);
            let mut ranges = find_in_text(&text, q);
            if let Some((_, _, start)) = only {
                ranges.retain(|r| r.0 == start);
            }
            if ranges.is_empty() {
                continue;
            }
            let el = &mut host.slides[si].elements[ei];
            let seg_text: String = el.text_segments.iter().map(|s| s.text.as_str()).collect();
            let mut segs = el.text_segments.clone();
            let has_field = segs.iter().any(|s| s.field.is_some());
            let in_place = !segs.is_empty()
                && !has_field
                && seg_text == text
                && ranges
                    .iter()
                    .rev()
                    .all(|&(s, e)| splice_segments(&mut segs, s, e, with));
            let chars: Vec<char> = text.chars().collect();
            let mut next = String::new();
            let mut from = 0;
            for &(s, e) in &ranges {
                next.extend(&chars[from..s]);
                next.push_str(with);
                from = e;
            }
            next.extend(&chars[from..]);
            el.text_segments = if in_place {
                segs
            } else {
                remap_text_to_segments(&next, &el.text_segments, el.text_style.as_ref())
            };
            let _ = (has_field, next);
            el.text = Some(summary_text_of(&el.text_segments, &el.level_bullet_info));
            total += ranges.len();
            changed = true;
        }
        if changed {
            host.touch(si as u32)?;
        }
        if only.is_none_or(|(s, id, _)| s as usize == si && id == NOTES_TARGET) {
            let notes = host.slides[si].notes.clone().unwrap_or_default();
            let mut ranges = find_in_text(&notes, q);
            if let Some((_, _, start)) = only {
                ranges.retain(|r| r.0 == start);
            }
            if !ranges.is_empty() {
                let chars: Vec<char> = notes.chars().collect();
                let mut next = String::new();
                let mut from = 0;
                for &(s, e) in &ranges {
                    next.extend(&chars[from..s]);
                    next.push_str(with);
                    from = e;
                }
                next.extend(&chars[from..]);
                host.set_notes_text(si as u32, &next)?;
                total += ranges.len();
            }
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(s: &str, case: bool, word: bool) -> TextQuery {
        TextQuery {
            query: s.into(),
            match_case: case,
            whole_word: word,
        }
    }

    #[test]
    fn whole_word_and_case_decide_what_matches() {
        // Catches: Whole word matching inside longer words ("cat" in "concatenate") or Match case being ignored.
        let t = "Cat cat concatenate cat_x\ncat.";
        assert_eq!(find_in_text(t, &q("cat", false, true)).len(), 3);
        assert_eq!(find_in_text(t, &q("cat", true, true)).len(), 2);
        assert_eq!(find_in_text(t, &q("cat", false, false)).len(), 5);
    }

    #[test]
    fn splice_keeps_the_first_run_format_and_the_runs_around_it() {
        // Catches: Replace flattening a bold run, or the replaced text taking the neighbouring run's format.
        let seg = |t: &str, bold: bool| TextSegmentSnap {
            text: t.into(),
            bold,
            ..TextSegmentSnap::default()
        };
        let mut s = vec![seg("Hello ", false), seg("wor", true), seg("ld!", false)];
        assert!(splice_segments(&mut s, 6, 11, "there"));
        let got: Vec<(&str, bool)> = s.iter().map(|x| (x.text.as_str(), x.bold)).collect();
        assert_eq!(got, [("Hello ", false), ("there", true), ("!", false)]);
        let mut s = vec![seg("ab", true), seg("cd", false)];
        assert!(splice_segments(&mut s, 1, 3, "X"));
        let got: Vec<(&str, bool)> = s.iter().map(|x| (x.text.as_str(), x.bold)).collect();
        assert_eq!(got, [("aX", true), ("d", false)]);
    }

    #[test]
    fn find_offsets_ignore_the_list_markers_the_stored_text_spells_out() {
        // Catches: Find searching the shape's stored text, which spells out the drawn list markers ("• "), so the
        // match range it selects is one or two code points to the right of the word.
        let seg = |t: &str, marker: bool| TextSegmentSnap {
            text: t.into(),
            is_list_marker: marker,
            ..TextSegmentSnap::default()
        };
        let mut el = EditableElement::blank("b", "shape");
        el.text = Some("• one\n• two".into());
        el.text_segments = vec![
            seg("• ", true),
            seg("one", false),
            seg("\n", false),
            seg("• ", true),
            seg("two", false),
        ];
        assert_eq!(flat_text(&el), "one\ntwo");
        assert_eq!(
            find_in_text(&flat_text(&el), &q("two", true, true)),
            [(4, 7)]
        );
    }
}
