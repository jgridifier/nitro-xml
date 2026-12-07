// SPDX-License-Identifier: MIT
//! Word's Ctrl+Left / Ctrl+Right stops inside one paragraph.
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
}

fn classify(segment: &str) -> Class {
    if segment.chars().all(char::is_whitespace) {
        Class::Space
    } else if segment.chars().any(char::is_alphanumeric) {
        Class::Word
    } else {
        Class::Punct
    }
}

/// Byte offsets where a word begins: every letter/digit segment, the first segment of a punctuation
/// run, and a leading run of spaces.
fn word_starts(text: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut prev: Option<Class> = None;
    for (i, segment) in text.split_word_bound_indices() {
        let class = classify(segment);
        let starts_word = match class {
            Class::Word => true,
            Class::Punct => prev != Some(Class::Punct),
            Class::Space => prev.is_none(),
        };
        if starts_word {
            starts.push(i);
        }
        prev = Some(class);
    }
    starts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visible(text: &str) -> VisibleText {
        VisibleText::new([(text, false)])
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
}
