// SPDX-License-Identifier: MIT
//! Word's AutoCorrect and AutoFormat As You Type: what the key just typed changes around it. The rules are the ones
//! PowerPoint's typing uses (`nitro_xml_pptx::autocorrect`), on one paragraph at a time; an address that becomes a link,
//! `1st`, and a row of hyphens that becomes a line are Word's own here. A correction is an undo step of its own, so one Ctrl+Z takes it
//! back and keeps what was typed.

use nitro_xml_docx::edit::delete_range::delete_range;
use nitro_xml_docx::edit::find::{replace_hits, TextHit};
use nitro_xml_docx::edit::home::{Command, Span};
use nitro_xml_docx::edit::host::DocxHost;
use nitro_xml_docx::edit::insert::{link_at, set_link};
use nitro_xml_docx::edit::numbering::{paragraph_list, start_list, ListStyle};
use nitro_xml_docx::edit::text::delete_text;
use nitro_xml_docx::edit::EditError;
use nitro_xml_pptx::autocorrect::{
    address_before, correct, correct_at_end, ends_word, list_start, ordinal_before, Marker, Options,
};
use serde_json::{json, Value};

use crate::docx::DocxState;
use crate::docx_edit::KeyOutcome;

/// Stands in for what is not prose: a picture, a note mark, struck text. No rule reaches over one.
const WALL: char = '\u{0}';

/// A paragraph's text as the rules read it, and the byte offset of each character in the model.
struct Prose {
    chars: Vec<char>,
    at: Vec<usize>,
}

impl Prose {
    fn of(paragraph: &Value) -> Self {
        let (mut chars, mut at, mut base) = (Vec::new(), Vec::new(), 0);
        let runs = paragraph.get("runs").and_then(Value::as_array);
        for run in runs.into_iter().flatten() {
            let text = run.get("text").and_then(Value::as_str).unwrap_or("");
            let set = |key: &str| run.get(key).is_some_and(|v| !v.is_null());
            let struck = matches!(
                run.pointer("/revision/kind").and_then(Value::as_str),
                Some("delete" | "moveFrom")
            );
            let atom = [
                "image",
                "fieldChar",
                "fieldCode",
                "noteReference",
                "equation",
            ];
            if set("break") || text == "\n" {
                chars.push('\u{b}');
                at.push(base);
            } else if struck || atom.into_iter().any(set) {
                chars.push(WALL);
                at.push(base);
            } else {
                for (i, c) in text.char_indices() {
                    chars.push(if c == '\n' { '\u{b}' } else { c });
                    at.push(base + i);
                }
            }
            base += text.len();
        }
        at.push(base);
        Self { chars, at }
    }

    /// How many characters stand before byte `offset`.
    fn before(&self, offset: usize) -> usize {
        self.at[..self.chars.len()].partition_point(|&b| b < offset)
    }

    /// The bytes of the characters `from..to`, unless something that is not prose stands among them.
    fn bytes(&self, from: usize, to: usize) -> Option<(usize, usize)> {
        let clean = from < to && !self.chars[from..to].contains(&WALL);
        clean.then(|| (self.at[from], self.at[to]))
    }
}

/// The list a typed marker starts, in the words of the Bullets and Numbering galleries.
fn list_style(marker: Marker) -> Option<ListStyle> {
    let (fmt, text) = match marker {
        Marker::Bullet(glyph) => ("bullet", glyph),
        Marker::Number("arabicPeriod") => ("decimal", "%1."),
        Marker::Number("arabicParenR") => ("decimal", "%1)"),
        Marker::Number("arabicParenBoth") => ("decimal", "(%1)"),
        Marker::Number("alphaLcPeriod") => ("lowerLetter", "%1."),
        Marker::Number("alphaLcParenR") => ("lowerLetter", "%1)"),
        Marker::Number("alphaLcParenBoth") => ("lowerLetter", "(%1)"),
        Marker::Number("alphaUcPeriod") => ("upperLetter", "%1."),
        Marker::Number("alphaUcParenR") => ("upperLetter", "%1)"),
        Marker::Number("romanLcPeriod") => ("lowerRoman", "%1."),
        Marker::Number("romanLcParenR") => ("lowerRoman", "%1)"),
        Marker::Number("romanUcPeriod") => ("upperRoman", "%1."),
        Marker::Number(_) => return None,
    };
    Some(ListStyle {
        fmt,
        text: text.to_owned(),
    })
}

/// Three or more of one of the characters Word turns into a line, and nothing else.
fn is_rule(text: &[char]) -> bool {
    text.len() >= 3 && "-_=*#~".contains(text[0]) && text.iter().all(|c| *c == text[0])
}

impl DocxState {
    /// One key, corrected as it is typed when AutoCorrect is on.
    pub fn type_key(
        &mut self,
        key: &str,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
    ) -> Result<KeyOutcome, String> {
        let options = self.autocorrect.clone();
        if let Some(story) = self.story_mut() {
            story.autocorrect = options;
            return story.type_key(key, ctrl, meta, alt, shift);
        }
        let plain = !(ctrl || meta || alt);
        if plain && key == "Tab" && options.is_some() {
            self.correct_cell_end()?;
        }
        let outcome = self.type_plain_key(key, ctrl, meta, alt, shift)?;
        if plain && matches!(outcome, KeyOutcome::Edited) {
            self.autocorrect_typed(key)?;
        }
        Ok(outcome)
    }

    /// Correct what `key`, just typed at the caret, ended. Returns whether something was corrected.
    pub(crate) fn autocorrect_typed(&mut self, key: &str) -> Result<bool, String> {
        let Some(opts) = self.autocorrect.clone() else {
            return Ok(false);
        };
        let Some((block, offset, _)) = self.caret_paragraph() else {
            return Ok(false);
        };
        if key == "Enter" {
            return match self.before_in_story(block) {
                Some(above) => self.correct_ended_paragraph(above, block, &opts),
                None => Ok(false),
            };
        }
        let typed = match (key.chars().next(), key.chars().count()) {
            (Some(c), 1) => c,
            _ => return Ok(false),
        };
        // Most keys end nothing: leave before the paragraph is read.
        if !(ends_word(typed) || "\"'.>-".contains(typed)) {
            return Ok(false);
        }
        let Some(prose) = self.prose(block) else {
            return Ok(false);
        };
        let caret = prose.before(offset);
        if caret == 0 || prose.chars.get(caret - 1) != Some(&typed) {
            return Ok(false);
        }
        if let Some(list) = list_start(&prose.chars, caret, &opts) {
            if list.at == 0 && self.begin_list(block, prose.at[caret], list.marker)? {
                return Ok(true);
            }
        }
        if let Some(fix) = correct(&prose.chars, caret, &opts) {
            return self.make_fix(&prose, block, offset, (fix.from, fix.to), &fix.with);
        }
        if !typed.is_whitespace() {
            return Ok(false);
        }
        self.format_word(&prose, block, offset, caret - 1, &opts)
    }

    /// The paragraph Enter just ended: its last word, an address, or a row of hyphens that is a line.
    fn correct_ended_paragraph(
        &mut self,
        above: usize,
        block: usize,
        opts: &Options,
    ) -> Result<bool, String> {
        let Some(prose) = self.prose(above) else {
            return Ok(false);
        };
        if opts.borders && is_rule(&prose.chars) {
            return self.draw_rule(above, block, prose.at[prose.chars.len()]);
        }
        let end = prose.chars.len();
        let corrected = match correct_at_end(&prose.chars, end, opts) {
            Some(fix) => self.make_fix(&prose, above, usize::MAX, (fix.from, fix.to), &fix.with)?,
            None => self.format_word(&prose, above, usize::MAX, end, opts)?,
        };
        if corrected {
            self.set_caret(block, 0);
        }
        Ok(corrected)
    }

    /// Tab leaves a table cell: the word at its caret is done, though nothing was typed after it.
    fn correct_cell_end(&mut self) -> Result<(), String> {
        let (Some(opts), Some((block, offset, _))) =
            (self.autocorrect.clone(), self.caret_paragraph())
        else {
            return Ok(());
        };
        let in_cell = self
            .edit
            .as_ref()
            .is_some_and(|e| e.session.host.cell_path(block).is_some());
        // Only the text just typed: Tab through a finished table corrects nothing.
        if !in_cell || !self.just_typed(block, offset) {
            return Ok(());
        }
        let Some(prose) = self.prose(block) else {
            return Ok(());
        };
        if let Some(fix) = correct_at_end(&prose.chars, prose.before(offset), &opts) {
            self.make_fix(&prose, block, offset, (fix.from, fix.to), &fix.with)?;
        }
        Ok(())
    }

    /// An address becomes a link, and the letters of `1st` are raised.
    fn format_word(
        &mut self,
        prose: &Prose,
        block: usize,
        offset: usize,
        end: usize,
        opts: &Options,
    ) -> Result<bool, String> {
        if opts.links {
            if let Some((from, to, href)) = address_before(&prose.chars, end) {
                let Some((a, b)) = prose.bytes(from, to) else {
                    return Ok(false);
                };
                let linked = self
                    .edit
                    .as_ref()
                    .is_some_and(|e| link_at(&e.session.host, block, b).is_some());
                if linked {
                    return Ok(false);
                }
                let link = json!({ "href": href });
                return self.correction("AutoFormat", (block, offset), |host| {
                    let span = Span::between(host, (block, a), (block, b));
                    set_link(host, &span, Some(&link))
                });
            }
        }
        if opts.ordinals && opts.english {
            if let Some((from, to)) = ordinal_before(&prose.chars, end) {
                let Some((a, b)) = prose.bytes(from, to) else {
                    return Ok(false);
                };
                let Some(Ok(raise)) = Command::parse("home.superscript", None, None) else {
                    return Ok(false);
                };
                return self.correction("AutoFormat", (block, offset), |host| {
                    let span = Span::between(host, (block, a), (block, b));
                    raise.apply(host, span)
                });
            }
        }
        Ok(false)
    }

    fn make_fix(
        &mut self,
        prose: &Prose,
        block: usize,
        offset: usize,
        (from, to): (usize, usize),
        with: &str,
    ) -> Result<bool, String> {
        let Some((start, end)) = prose.bytes(from, to) else {
            return Ok(false);
        };
        let hit = TextHit {
            index: block,
            start,
            end,
        };
        let mut caret = (block, offset);
        let made = self.correction("AutoCorrect", caret, |host| {
            // The fix may be in the paragraph above the caret's.
            caret = (block, if offset == usize::MAX { 0 } else { offset });
            let report = replace_hits(host, std::slice::from_ref(&hit), with, &mut caret);
            if report.replaced == 1 {
                Ok(())
            } else {
                Err(EditError::Other {
                    message: "the word cannot be changed here".into(),
                })
            }
        })?;
        if made && offset != usize::MAX {
            self.set_caret(caret.0, caret.1);
        }
        Ok(made)
    }

    /// `* ` or `1. ` at the start of a paragraph: the characters go and the paragraph starts a list. Not in a list, and not
    /// in a heading, whose numbers come from its style.
    fn begin_list(&mut self, block: usize, prefix: usize, marker: Marker) -> Result<bool, String> {
        let Some(edit) = self.edit.as_ref() else {
            return Ok(false);
        };
        let host = &edit.session.host;
        let style = host
            .paragraph(block)
            .ok()
            .and_then(|p| p.get("style")?.as_str().map(str::to_ascii_lowercase))
            .unwrap_or_default();
        if paragraph_list(host, block).is_some()
            || style.starts_with("heading")
            || style.contains("title")
        {
            return Ok(false);
        }
        let Some(list) = list_style(marker) else {
            return Ok(false);
        };
        self.correction("AutoFormat", (block, 0), |host| {
            let length = |host: &DocxHost| {
                let p = host.paragraph(block).ok();
                p.map_or(0, |p| crate::docx_edit::paragraph_text(p).len())
            };
            let before = length(host);
            delete_text(host, block, 0, prefix)?;
            if before - length(host) != prefix {
                // Another reviewer's text is struck, not gone.
                return Err(EditError::Other {
                    message: "the marker cannot be taken out here".into(),
                });
            }
            start_list(host, block, &list)
        })
    }

    /// `---` and Enter: the paragraph above gets a line under it and the hyphens go (Word). With nothing above, the
    /// line goes under the paragraph they were typed in.
    fn draw_rule(&mut self, typed: usize, block: usize, length: usize) -> Result<bool, String> {
        let above = self.before_in_story(typed);
        let Some(Ok(line)) = Command::parse("home.borders", Some("bottom"), None) else {
            return Ok(false);
        };
        let caret = if above.is_some() { typed } else { block };
        self.correction("AutoFormat", (caret, 0), |host| {
            let under = match above {
                Some(above) => {
                    let end = host
                        .paragraph(above)
                        .map_or(0, |p| crate::docx_edit::paragraph_text(p).len());
                    delete_range(host, (above, end), (typed, length))?;
                    above
                }
                None => {
                    delete_text(host, typed, 0, length)?;
                    typed
                }
            };
            line.apply(host, Span::paragraph(host, under))
        })
    }

    /// Make one correction as an undo step named `label` and leave the caret at `caret`. A change the paragraph refuses
    /// is taken back whole: the typed text stays as it is.
    fn correction(
        &mut self,
        label: &str,
        caret: (usize, usize),
        change: impl FnMut(&mut DocxHost) -> Result<(), EditError>,
    ) -> Result<bool, String> {
        let Some(edit) = self.edit.as_mut() else {
            return Ok(false);
        };
        if edit.session.batch(label, change).is_err() {
            return Ok(false);
        }
        self.typing = None;
        if caret.1 != usize::MAX {
            self.set_caret(caret.0, caret.1);
        }
        Ok(true)
    }

    fn prose(&self, block: usize) -> Option<Prose> {
        let host = &self.edit.as_ref()?.session.host;
        host.block_at(block).map(Prose::of)
    }

    /// The paragraph right above `block` in the same cell, or in the text.
    fn before_in_story(&self, block: usize) -> Option<usize> {
        let above = block.checked_sub(1)?;
        let host = &self.edit.as_ref()?.session.host;
        let kind = host.block_at(above)?.get("type").and_then(Value::as_str);
        let cell = |p: usize| host.cell_path(p).map(|c| (c.block, c.row, c.col));
        (kind == Some("paragraph") && cell(above) == cell(block)).then_some(above)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BYTES: &[u8] = include_bytes!("../../../../fixtures/generated/docx/pages_10.docx");

    /// A document that starts with an empty paragraph, AutoCorrect on, the caret in it.
    fn blank() -> DocxState {
        let mut s = DocxState::open(BYTES).expect("open");
        s.ensure_edit(BYTES).expect("edit");
        s.set_caret(0, 0);
        type_out(&mut s, "\n");
        s.autocorrect = Some(Options::default());
        s.set_caret(0, 0);
        s
    }

    fn type_out(s: &mut DocxState, text: &str) {
        for c in text.chars() {
            let key = match c {
                '\n' => "Enter".to_owned(),
                '\t' => "Tab".to_owned(),
                c => c.to_string(),
            };
            s.type_key(&key, false, false, false, false).expect("key");
            // As on the page, where a rebuilt view must not forget the options.
            s.refresh_view(BYTES).expect("refresh");
        }
    }

    fn texts(s: &DocxState) -> Vec<String> {
        let host = &s.edit.as_ref().expect("edit").session.host;
        host.blocks
            .iter()
            .filter(|b| b["type"] == "paragraph")
            .map(crate::docx_edit::paragraph_text)
            .collect()
    }

    fn block(s: &DocxState, i: usize) -> Value {
        s.edit.as_ref().expect("edit").session.host.blocks[i].clone()
    }

    #[test]
    fn typing_is_corrected_and_one_undo_keeps_what_was_typed() {
        // Catches: Word typing left uncorrected, the caret off after a fix changed the length, or undo losing the typing.
        let mut s = blank();
        type_out(&mut s, "teh plan (c) isnt \"ready\". next\nmonday");
        assert_eq!(
            texts(&s)[..2],
            ["The plan © isn’t “ready”. Next".to_owned(), "monday".into()]
        );
        type_out(&mut s, " ");
        assert_eq!(texts(&s)[1], "Monday ");
        s.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(texts(&s)[1], "monday ");
        type_out(&mut s, "x");
        assert_eq!(texts(&s)[1], "monday x", "the caret is after the space");
    }

    #[test]
    fn a_marker_starts_a_list_that_starts_at_one() {
        // Catches: "* " and "1. " kept as text, a list inside a list or a heading, or "1." counting on from another list.
        let mut s = blank();
        type_out(&mut s, "* milk\neggs\n\n1. first\nsecond");
        assert_eq!(texts(&s)[..4], ["Milk", "Eggs", "First", "second"]);
        let num = |i: usize| block(&s, i)["numbering"]["numId"].clone();
        assert_eq!(num(0), num(1));
        assert_eq!(num(2), num(3));
        assert_ne!(num(1), num(2));
        let mut s = blank();
        type_out(&mut s, "- ");
        assert!(!block(&s, 0)["numbering"].is_null());
        s.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(texts(&s)[0], "- ");
        assert!(block(&s, 0)["numbering"].is_null());
    }

    #[test]
    fn addresses_ordinals_and_lines_are_formatted() {
        // Catches: an address that is not a link, a link that takes in the full stop, or "---" left as text.
        let mut s = blank();
        type_out(
            &mut s,
            "see www.example.com/a. now me@site.org\nthe 1st day\n---\nafter",
        );
        let first = block(&s, 0);
        let links: Vec<(&str, &str)> = first["runs"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| Some((r["text"].as_str()?, r["link"]["href"].as_str()?)))
            .collect();
        assert_eq!(
            links,
            [
                ("www.example.com/a", "http://www.example.com/a"),
                ("me@site.org", "mailto:me@site.org")
            ]
        );
        let second = block(&s, 1);
        let raised = second["runs"].as_array().unwrap().iter();
        let raised: Vec<_> = raised
            .filter(|r| r["verticalAlign"] == "superscript")
            .map(|r| r["text"].clone())
            .collect();
        assert_eq!(raised, ["st"]);
        assert!(!second["borders"]["bottom"].is_null(), "{second}");
        assert_eq!(texts(&s)[2], "after");
    }

    #[test]
    fn off_changes_nothing() {
        // Catches: a host that never turned AutoCorrect on getting its text changed.
        let mut s = blank();
        s.autocorrect = None;
        type_out(&mut s, "teh \"x\" www.a.com \n* ");
        assert_eq!(texts(&s)[..2], ["teh \"x\" www.a.com ", "* "]);
    }
}
