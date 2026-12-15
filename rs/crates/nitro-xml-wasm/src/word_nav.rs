// SPDX-License-Identifier: MIT
//! Word's and PowerPoint's Ctrl+Left / Ctrl+Right stops inside one paragraph (shared by docx and pptx).
//!
//! A "word" here is what Word treats as one caret stop: a run of letters and digits (UAX #29, so
//! `don't` and `3.14` stay whole), or a run of punctuation, plus the spaces that follow it. Ctrl+Right
//! lands on the start of the next word (after the trailing spaces); Ctrl+Left on the start of the
//! current word, or of the previous one when already at a start. Every CJK ideograph is its own
//! word, as UAX #29 breaks between them.
//!
//! Text hidden by the review display mode (tracked deletions in Simple Markup / Final) takes no
//! part in the walk: the caret never stops in it, as in Word.

use unicode_segmentation::UnicodeSegmentation;

/// A paragraph's visible text with the model byte offset of every visible byte, so a stop found in
/// the visible text maps back to a caret offset in the full model text.
pub(crate) struct VisibleText {
    text: String,
    /// `model[i]` is the model offset of visible byte `i`; the last entry is the model length.
    model: Vec<usize>,
    starts: Vec<usize>,
}

impl VisibleText {
    /// Build from the paragraph's text pieces in order; `true` marks a piece the display hides.
    pub(crate) fn new<'a>(pieces: impl IntoIterator<Item = (&'a str, bool)>) -> Self {
        let mut text = String::new();
        let mut model = Vec::new();
        let mut at = 0usize;
        for (piece, hidden) in pieces {
            if !hidden {
                for (i, ch) in piece.char_indices() {
                    for b in 0..ch.len_utf8() {
                        model.push(at + i + b);
                    }
                }
                text.push_str(piece);
            }
            at += piece.len();
        }
        model.push(at);
        let starts = word_starts(&text);
        Self {
            text,
            model,
            starts,
        }
    }

    fn visible_pos(&self, model_off: usize) -> usize {
        self.model[..self.text.len()].partition_point(|&m| m < model_off)
    }

    /// Where Ctrl+Right goes inside the paragraph, or `None` when the caret is already at its end.
    pub(crate) fn right(&self, model_off: usize) -> Option<usize> {
        let pos = self.visible_pos(model_off);
        if pos >= self.text.len() {
            return None;
        }
        let at = self.starts.iter().copied().find(|&s| s > pos);
        Some(self.model[at.unwrap_or(self.text.len())])
    }

    /// Where Ctrl+Left goes inside the paragraph, or `None` when the caret is already at its start.
    pub(crate) fn left(&self, model_off: usize) -> Option<usize> {
        let pos = self.visible_pos(model_off);
        self.starts
            .iter()
            .rev()
            .copied()
            .find(|&s| s < pos)
            .map(|s| self.model[s])
    }

    /// The model offset of the paragraph's last word start (0 for an empty paragraph).
    pub(crate) fn last_start(&self) -> usize {
        self.model[self.starts.last().copied().unwrap_or(0)]
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Class {
    Space,
    Word,
    Punct,
    /// A pptx field (`U+FFFC`): one stop of its own, never merged with its neighbours.
    Field,
}

fn classify(segment: &str) -> Class {
    if segment == "\u{fffc}" {
        Class::Field
    } else if segment.chars().all(char::is_whitespace) {
        Class::Space
    } else if segment.chars().any(char::is_alphanumeric) {
        Class::Word
    } else {
        Class::Punct
    }
}

/// The caret-stop units of `text` as `(start, end, class)`: each letter/digit segment, each run of
/// punctuation, each run of spaces. Ctrl+Arrow stops and double-click both read this one list.
fn runs(text: &str) -> Vec<(usize, usize, Class)> {
    let mut out: Vec<(usize, usize, Class)> = Vec::new();
    for (i, segment) in text.split_word_bound_indices() {
        let class = classify(segment);
        let end = i + segment.len();
        match out.last_mut() {
            Some(last) if !matches!(class, Class::Word | Class::Field) && last.2 == class => {
                last.1 = end
            }
            _ => out.push((i, end, class)),
        }
    }
    out
}

/// Byte offsets where a word begins: every run except spaces after the first run (they trail the
/// word before them).
fn word_starts(text: &str) -> Vec<usize> {
    runs(text)
        .into_iter()
        .enumerate()
        .filter(|&(n, (_, _, class))| class != Class::Space || n == 0)
        .map(|(_, (start, _, _))| start)
        .collect()
}

/// Double-click: the word (without its trailing spaces) around code point `at`, as code point
/// offsets. `at` is a boundary between two characters, so the run on either side may be meant: a
/// word wins over punctuation, punctuation over spaces, and the run after `at` wins a tie.
pub(crate) fn word_range(text: &str, at: usize) -> (usize, usize) {
    let to_byte = |n: usize| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
    let runs = runs(text);
    let run_at = |byte: usize| runs.iter().find(|&&(s, e, _)| s <= byte && byte < e);
    let after = run_at(to_byte(at));
    let before = at.checked_sub(1).and_then(|p| run_at(to_byte(p)));
    let rank = |class: Class| match class {
        Class::Word | Class::Field => 0,
        Class::Punct => 1,
        Class::Space => 2,
    };
    let hit = match (after, before) {
        (Some(a), Some(b)) => Some(if rank(b.2) < rank(a.2) { b } else { a }),
        (a, b) => a.or(b),
    };
    let Some(&(s, e, _)) = hit else {
        return (0, 0);
    };
    (text[..s].chars().count(), text[..e].chars().count())
}

/// The word a caret at code point `at` sits strictly inside, as code point offsets: a letter or digit run with part of
/// it on each side of the caret. `None` at a word's edge, between spaces or punctuation, or in an empty paragraph,
/// where a character format has no word to act on and waits for the next typed text instead.
pub(crate) fn word_around_caret(text: &str, at: usize) -> Option<(usize, usize)> {
    let byte = text.char_indices().nth(at).map_or(text.len(), |(i, _)| i);
    runs(text)
        .into_iter()
        .find(|&(s, e, class)| class == Class::Word && s < byte && byte < e)
        .map(|(s, e, _)| (text[..s].chars().count(), text[..e].chars().count()))
}

/// The word a Format Painter click lands on: the word the caret is strictly inside, else the word that starts at the
/// caret, else the one that ends there (a click on a word's edge still means that word). `None` between spaces or
/// punctuation, or in an empty paragraph.
pub(crate) fn word_under_click(text: &str, at: usize) -> Option<(usize, usize)> {
    if let Some(w) = word_around_caret(text, at) {
        return Some(w);
    }
    let byte = text.char_indices().nth(at).map_or(text.len(), |(i, _)| i);
    let words = runs(text);
    let hit = words
        .iter()
        .find(|&&(s, _, class)| class == Class::Word && s == byte)
        .or_else(|| {
            words
                .iter()
                .find(|&&(_, e, class)| class == Class::Word && e == byte)
        })?;
    Some((text[..hit.0].chars().count(), text[..hit.1].chars().count()))
}

/// The `docx-word-at` shell op: `{"text": "...", "at": <code points>}` in, `{"w": [start, end]}` out.
pub(crate) fn word_at_json(arg: &str) -> Result<String, String> {
    let v: serde_json::Value =
        serde_json::from_str(arg).map_err(|e| format!("docx-word-at: {e}"))?;
    let text = v
        .get("text")
        .and_then(|t| t.as_str())
        .ok_or("docx-word-at: text must be a string")?;
    let at = v
        .get("at")
        .and_then(|t| t.as_u64())
        .ok_or("docx-word-at: at must be a non-negative integer")? as usize;
    let (start, end) = word_range(text, at);
    Ok(serde_json::json!({ "w": [start, end] }).to_string())
}

/// PowerPoint's caret targets in a text body: `text` is the flat shape text (`\n` between paragraphs)
/// and `at` a code point offset. Word steps reuse the docx stops; they cross paragraph edges but
/// never leave the body (the end of the text stays put). `wl` / `wr` / `pu` / `pd` move the caret;
/// `dl` / `dr` give the far end of what Ctrl+Backspace / Ctrl+Delete remove (a bare paragraph break
/// when the caret sits at a paragraph edge).
pub(crate) fn pptx_target(text: &str, at: usize, kind: &str) -> Result<usize, String> {
    let to_byte = |n: usize| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
    let to_cp = |b: usize| text[..b].chars().count();
    let pos = to_byte(at);
    let mut starts = vec![0usize];
    starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    let n = starts.partition_point(|&s| s <= pos) - 1;
    let end_of = |i: usize| starts.get(i + 1).map_or(text.len(), |&s| s - 1);
    let vis = |i: usize| VisibleText::new([(&text[starts[i]..end_of(i)], false)]);
    let local = pos - starts[n];
    let byte = match kind {
        "wr" | "dr" => match vis(n).right(local) {
            _ if kind == "dr" && pos == end_of(n) && pos < text.len() => pos + 1,
            Some(o) => starts[n] + o,
            None => starts.get(n + 1).copied().unwrap_or(pos),
        },
        "wl" | "dl" => match vis(n).left(local) {
            _ if kind == "dl" && local == 0 && n > 0 => pos - 1,
            Some(o) => starts[n] + o,
            None if n > 0 => starts[n - 1] + vis(n - 1).last_start(),
            None => 0,
        },
        "pd" => starts.get(n + 1).copied().unwrap_or(text.len()),
        "pu" if local > 0 => starts[n],
        "pu" => starts[n.saturating_sub(1)],
        other => return Err(format!("pptx-word-nav: unknown kind {other:?}")),
    };
    Ok(to_cp(byte))
}

/// The `pptx-word-nav` shell op: `{"text", "at", "k"}` in, `{"o": <code points>}` out.
pub(crate) fn pptx_nav_json(arg: &str) -> Result<String, String> {
    let v: serde_json::Value =
        serde_json::from_str(arg).map_err(|e| format!("pptx-word-nav: {e}"))?;
    let text = v.get("text").and_then(|t| t.as_str());
    let at = v.get("at").and_then(|t| t.as_u64());
    let kind = v.get("k").and_then(|t| t.as_str());
    let (Some(text), Some(at), Some(kind)) = (text, at, kind) else {
        return Err("pptx-word-nav: text, at and k are required".into());
    };
    let o = pptx_target(text, at as usize, kind)?;
    Ok(serde_json::json!({ "o": o }).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visible(text: &str) -> VisibleText {
        VisibleText::new([(text, false)])
    }

    #[test]
    fn a_brush_click_on_a_words_edge_still_means_that_word() {
        // Catches: a Format Painter click that lands on a word's edge (the caret maps to the nearest boundary) painting
        // nothing, or a click between two spaces painting a neighbouring word.
        let t = "Open Office  files";
        assert_eq!(word_under_click(t, 0), Some((0, 4)));
        assert_eq!(word_under_click(t, 2), Some((0, 4)));
        assert_eq!(word_under_click(t, 4), Some((0, 4)));
        assert_eq!(word_under_click(t, 5), Some((5, 11)));
        assert_eq!(word_under_click(t, 12), None);
    }

    /// Every stop Ctrl+Right makes, from the start to the end of the paragraph.
    fn rights(v: &VisibleText) -> Vec<usize> {
        let mut out = vec![];
        let mut at = 0;
        while let Some(n) = v.right(at) {
            out.push(n);
            at = n;
        }
        out
    }

    #[test]
    fn catches_trailing_spaces_not_belonging_to_the_word_they_follow() {
        // Catches: Ctrl+Right stopping before the spaces (end-of-word, the textarea rule) instead
        // of after them at the next word, and Ctrl+Left stopping inside a run of spaces.
        let v = visible("one  two three");
        assert_eq!(rights(&v), vec![5, 9, 14]);
        assert_eq!(v.left(9), Some(5));
        assert_eq!(v.left(7), Some(5));
        assert_eq!(v.left(5), Some(0));
        assert_eq!(v.left(0), None);
    }

    #[test]
    fn catches_punctuation_runs_splitting_or_apostrophes_breaking_a_word() {
        // Catches: "don't" splitting at the apostrophe, or "!!" taking two stops, or a comma
        // gluing to the word before it.
        let v = visible("don't stop!! ok, \u{201c}hi\u{201d}");
        assert_eq!(rights(&v)[..5], [6, 10, 13, 15, 17]);
        assert_eq!(v.left(10), Some(6));
        assert_eq!(v.left(12), Some(10));
    }

    #[test]
    fn catches_cjk_text_taking_one_stop_for_the_whole_run() {
        // Catches: a CJK run being skipped in one go, or a multi-byte offset landing mid-char.
        let v = visible("日本語 ok");
        let stops = rights(&v);
        assert!(stops.iter().all(|&s| v.text.is_char_boundary(s)));
        assert_eq!(stops, vec![3, 6, 10, 12]);
    }

    #[test]
    fn catches_paragraph_edges_returning_a_stop_instead_of_leaving() {
        // Catches: Ctrl+Right at the end (or Ctrl+Left at the start) staying put, so the caller
        // cannot cross into the neighbouring paragraph; an empty paragraph has no stops either.
        let v = visible("ab cd");
        assert_eq!(v.right(5), None);
        assert_eq!(v.right(3), Some(5));
        assert_eq!(v.left(0), None);
        assert_eq!(v.last_start(), 3);
        let e = visible("");
        assert_eq!((e.right(0), e.left(0), e.last_start()), (None, None, 0));
    }

    #[test]
    fn catches_hidden_deletions_being_a_caret_stop() {
        // Catches: Simple Markup / Final stopping the caret inside text it does not draw. Offsets
        // are model bytes: "keep " 0..5, hidden "gone words " 5..16, "next" 16..20.
        let v = VisibleText::new([("keep ", false), ("gone words ", true), ("next", false)]);
        assert_eq!(rights(&v), vec![16, 20]);
        assert_eq!(v.left(16), Some(0));
        assert_eq!(v.left(20), Some(16));
        // Original / All Markup shows the struck text, so it is walked like any other.
        let all = VisibleText::new([("keep ", false), ("gone words ", false), ("next", false)]);
        assert_eq!(rights(&all), vec![5, 10, 16, 20]);
    }

    #[test]
    fn catches_double_click_and_ctrl_arrow_disagreeing_on_a_word() {
        // Catches: double-click using an ASCII `\w` class, so "café" / "Straße" / Cyrillic words
        // were cut short, or taking the trailing spaces Ctrl+Arrow keeps with the word.
        let text = "café, naïve Привет  don't ok!? 日本";
        let v = visible(text);
        let chars: Vec<char> = text.chars().collect();
        for (at, c) in chars.iter().enumerate() {
            let (s, e) = word_range(text, at);
            let byte = |n: usize| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
            let picked: String = chars[s..e].iter().collect();
            assert!(s <= at && at <= e, "{c:?} at {at} outside {s}..{e}");
            if !c.is_whitespace() {
                assert_eq!(picked, picked.trim_end(), "no trailing spaces at {at}");
                // Ctrl+Left lands on the picked word's start and Ctrl+Right past it on the next.
                assert_eq!(v.left(byte(e)), Some(byte(s)), "word {picked:?}");
            }
        }
        assert_eq!(word_range(text, 2), (0, 4));
        assert_eq!(word_range("a, b", 2), (1, 2));
        assert_eq!(word_range("a, b", 1), (0, 1), "a word wins at a boundary");
        assert_eq!(word_range("Straße x", 3), (0, 6));
    }

    /// Every stop `kind` makes over `text`, from offset 0 until it stops moving.
    fn pptx_walk(text: &str, kind: &str, from: usize) -> Vec<usize> {
        let mut out = vec![];
        let mut at = from;
        loop {
            let n = pptx_target(text, at, kind).unwrap();
            if n == at {
                return out;
            }
            out.push(n);
            at = n;
        }
    }

    #[test]
    fn catches_pptx_word_steps_leaking_or_sticking_at_paragraph_and_body_edges() {
        // Catches: a pptx caret that stops at a paragraph end for good, skips an empty paragraph,
        // or runs past the body; the flat text has `\n` between paragraphs and one `a:r` per rPr,
        // so run splits ("bo" + "ld", "two" bold) never show up and must not become stops.
        let t = "bold  two\n\nlast one";
        assert_eq!(pptx_walk(t, "wr", 0), vec![6, 9, 10, 11, 16, 19]);
        assert_eq!(pptx_walk(t, "wl", 19), vec![16, 11, 10, 6, 0]);
        assert_eq!(pptx_target("", 0, "wr"), Ok(0));
        assert_eq!(pptx_target("ab", 2, "wr"), Ok(2));
        assert_eq!(pptx_target("ab", 0, "wl"), Ok(0));
    }

    #[test]
    fn catches_pptx_paragraph_steps_and_word_deletes_crossing_wrongly() {
        // Catches: Ctrl+Down leaving the body, Ctrl+Up skipping the current paragraph's start, and
        // Ctrl+Backspace at a paragraph start swallowing the previous paragraph's last word.
        let t = "one two\nthree\n\nfour";
        assert_eq!(pptx_walk(t, "pd", 0), vec![8, 14, 15, 19]);
        assert_eq!(pptx_walk(t, "pu", 18), vec![15, 14, 8, 0]);
        assert_eq!(pptx_target(t, 11, "pu"), Ok(8));
        assert_eq!(pptx_target(t, 8, "dl"), Ok(7));
        assert_eq!(pptx_target(t, 7, "dr"), Ok(8));
        assert_eq!(pptx_target(t, 4, "dl"), Ok(0));
        assert_eq!(pptx_target(t, 4, "dr"), Ok(7));
        assert_eq!(pptx_target(t, 19, "dr"), Ok(19));
        assert!(pptx_target(t, 0, "zz").is_err());
    }

    #[test]
    fn catches_pptx_punctuation_and_multibyte_offsets_in_code_points() {
        // Catches: byte offsets leaking out of the op (the loader counts code points) and a
        // punctuation run taking more than one stop.
        let t = "caf\u{e9}, \u{1f600}x... y";
        assert_eq!(pptx_walk(t, "wr", 0), vec![4, 6, 7, 8, 12, 13]);
    }

    #[test]
    fn catches_a_soft_line_break_acting_as_a_paragraph_edge() {
        // Catches: an `a:br` (U+000B in the flat text) treated like the `\n` between paragraphs, so
        // Ctrl+Down stopped on the second line of a split title and Ctrl+Up on its first line start.
        let t = "ab cd\u{b}ef gh\nnext";
        assert_eq!(pptx_walk(t, "pd", 0), vec![12, 16]);
        assert_eq!(pptx_walk(t, "pu", 14), vec![12, 0]);
        // The break is a gap between words: Ctrl+Right lands after it, Ctrl+Left before the word.
        assert_eq!(pptx_walk(t, "wr", 0), vec![3, 6, 9, 11, 12, 16]);
        assert_eq!(pptx_target(t, 6, "wl"), Ok(3));
        assert_eq!(pptx_target(t, 6, "dl"), Ok(3));
    }

    #[test]
    fn catches_a_field_merging_with_the_punctuation_or_word_beside_it() {
        // Catches: a pptx field (U+FFFC in the flat text) joining the punctuation run next to it, or
        // Ctrl+Right running through it, so the field was not one stop.
        let t = "see,\u{fffc}\u{fffc} ab\u{fffc}";
        assert_eq!(pptx_walk(t, "wr", 0), vec![3, 4, 5, 7, 9, 10]);
    }
}
