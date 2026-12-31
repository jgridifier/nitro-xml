// SPDX-License-Identifier: MIT
//! Built-in dictionary checker for the red-squiggle overlay (#685).
//!
//! The word list (SCOWL en_US, see `packages/nitro-xml/dict/`) is fetched lazily by the loader
//! after the first edit and handed in through [`SpellChecker::load_words`]; nothing here is
//! linked to the document, so squiggles never touch the saved file, undo or dirty state.
//! Tokenising and the skip rules (ALL-CAPS, words with digits, URLs, e-mail) live here so the
//! built-in dictionary and a host-supplied `spellchecker.check(words, lang)` see the same words.

use nitro_xml::opc::small_sort::SmallSort;
use std::collections::HashSet;

/// A word candidate with UTF-16 offsets into its paragraph (what DOM ranges use).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub start: usize,
    pub end: usize,
    pub word: String,
}

#[derive(Default)]
pub struct SpellChecker {
    words: HashSet<String>,
    /// Lower-cased words ignored for this session or added by the user.
    extra: HashSet<String>,
    user_added: Vec<String>,
    /// Cached `docDefaults` language (outer None = not read yet).
    pub default_lang: Option<Option<String>>,
}

fn is_word_char(c: char) -> bool {
    c.is_alphabetic() || c.is_ascii_digit()
}

fn is_apos(c: char) -> bool {
    c == '\'' || c == '\u{2019}'
}

/// Split `text` into checkable words. Skips ALL-CAPS (2+ letters), words containing digits,
/// URLs and e-mail addresses, and single letters, as Word does.
pub fn tokenize(text: &str) -> Vec<Token> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = Vec::new();
    let mut u16_at = Vec::with_capacity(chars.len() + 1);
    let mut acc = 0usize;
    for &(_, c) in &chars {
        u16_at.push(acc);
        acc += c.len_utf16();
    }
    u16_at.push(acc);
    let mut i = 0;
    while i < chars.len() {
        if !is_word_char(chars[i].1) {
            i += 1;
            continue;
        }
        // A "chunk" is a maximal run of non-space characters; URLs and e-mails are skipped whole.
        let mut j = i;
        while j < chars.len() {
            if is_word_char(chars[j].1)
                || (j > i
                    && is_apos(chars[j].1)
                    && j + 1 < chars.len()
                    && is_word_char(chars[j + 1].1))
            {
                j += 1;
            } else {
                break;
            }
        }
        let word_end = j;
        let mut k = i;
        while k < chars.len() && !chars[k].1.is_whitespace() {
            k += 1;
        }
        let chunk: String = chars[i..k].iter().map(|c| c.1).collect();
        let lc = chunk.to_lowercase();
        let host = lc
            .split('/')
            .next()
            .unwrap_or("")
            .trim_end_matches(['.', ',', ';', ')']);
        let looks_url = lc.contains("://")
            || lc.starts_with("www.")
            || (lc.contains('@') && lc.contains('.'))
            || [".com", ".org", ".net", ".io", ".edu", ".gov"]
                .iter()
                .any(|t| host.ends_with(t));
        if looks_url {
            i = k.max(word_end);
            continue;
        }
        let w: String = chars[i..word_end].iter().map(|c| c.1).collect();
        let letters = w.chars().filter(|c| c.is_alphabetic()).count();
        let has_digit = w.chars().any(|c| c.is_ascii_digit());
        let all_caps = letters >= 2
            && w.chars()
                .filter(|c| c.is_alphabetic())
                .all(|c| c.is_uppercase());
        if letters >= 2 && !has_digit && !all_caps {
            out.push(Token {
                start: u16_at[i],
                end: u16_at[word_end],
                word: w,
            });
        }
        i = word_end.max(i + 1);
    }
    out
}

fn norm(w: &str) -> String {
    w.replace('\u{2019}', "'")
}

impl SpellChecker {
    pub fn loaded(&self) -> bool {
        !self.words.is_empty()
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.words.len()
    }

    /// Replace the dictionary with one word per line. After a first line `#packed` a line can start with a character
    /// `'0' + n`: the word starts with the first `n` letters of the word before it (`scripts/dict/build_en_us.py`).
    pub fn load_words(&mut self, list: &str) -> usize {
        let words = list.lines().map(str::trim).filter(|l| !l.is_empty());
        self.words = match list.strip_prefix("#packed") {
            None => words.map(str::to_owned).collect(),
            Some(_) => {
                let mut word = String::new();
                words
                    .skip(1)
                    .map(|line| {
                        let shared = line.bytes().next().filter(|b| (b'0'..=b'@').contains(b));
                        let kept = shared.map_or(0, |b| usize::from(b - b'0'));
                        let end = word.char_indices().nth(kept).map_or(word.len(), |c| c.0);
                        word.truncate(end);
                        word.push_str(&line[usize::from(shared.is_some())..]);
                        word.clone()
                    })
                    .collect()
            }
        };
        self.words.len()
    }

    /// Hunspell-style lookup: exact, or lower-case when the word is Capitalised (sentence start).
    pub fn is_correct(&self, word: &str) -> bool {
        let w = norm(word);
        if self.extra.contains(&w.to_lowercase()) || self.words.contains(&w) {
            return true;
        }
        let mut cs = w.chars();
        match cs.next() {
            Some(f) if f.is_uppercase() => {
                let rest: String = cs.collect();
                // "Report" -> "report", but "rEport" is not a word.
                !rest.chars().any(|c| c.is_uppercase())
                    && self
                        .words
                        .contains(&format!("{}{}", f.to_lowercase(), rest))
            }
            _ => false,
        }
    }

    /// Misspelled tokens of one paragraph (empty while no dictionary is loaded).
    pub fn check(&self, text: &str) -> Vec<Token> {
        if !self.loaded() {
            return Vec::new();
        }
        tokenize(text)
            .into_iter()
            .filter(|t| !self.is_correct(&t.word))
            .collect()
    }

    pub fn ignore(&mut self, word: &str) {
        self.extra.insert(norm(word).to_lowercase());
    }

    pub fn add_user_word(&mut self, word: &str) {
        let w = norm(word);
        self.extra.insert(w.to_lowercase());
        if !self.user_added.contains(&w) {
            self.user_added.push(w);
        }
    }

    pub fn user_words(&self) -> &[String] {
        &self.user_added
    }

    /// Up to `max` suggestions: dictionary words one edit away (transposition, substitution,
    /// deletion, insertion), then a few two edits away, keeping the original capitalisation.
    pub fn suggest(&self, word: &str, max: usize) -> Vec<String> {
        let w = norm(word);
        let lower = w.to_lowercase();
        let cap = w.chars().next().is_some_and(char::is_uppercase);
        let mut out: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut push = |cand: String, out: &mut Vec<String>| {
            let hit = if self.words.contains(&cand) {
                Some(cand)
            } else {
                None
            };
            if let Some(h) = hit {
                if seen.insert(h.clone()) {
                    out.push(h);
                }
            }
        };
        let e1 = edits1(&lower);
        for c in &e1 {
            push(c.clone(), &mut out);
        }
        if out.len() < max {
            'outer: for c in &e1 {
                for d in edits1(c) {
                    push(d, &mut out);
                    if out.len() >= max * 3 {
                        break 'outer;
                    }
                }
            }
        }
        // Rank: fewer edits first (already in order), then closer length, then alphabetical.
        let n = lower.chars().count() as isize;
        let one_edit: HashSet<&String> = e1.iter().collect();
        out.small_sort_by_key(|c| {
            (
                !one_edit.contains(c),
                (c.chars().count() as isize - n).abs(),
                c.clone(),
            )
        });
        out.truncate(max);
        if cap {
            for s in &mut out {
                let mut cs = s.chars();
                if let Some(f) = cs.next() {
                    *s = f.to_uppercase().chain(cs).collect();
                }
            }
        }
        out
    }
}

fn edits1(w: &str) -> Vec<String> {
    const ALPHA: &str = "abcdefghijklmnopqrstuvwxyz'";
    let cs: Vec<char> = w.chars().collect();
    let mut out = Vec::new();
    for i in 0..=cs.len() {
        if i < cs.len() {
            let mut d = cs.clone();
            d.remove(i);
            out.push(d.iter().collect());
        }
        if i + 1 < cs.len() {
            let mut t = cs.clone();
            t.swap(i, i + 1);
            out.push(t.iter().collect());
        }
        for a in ALPHA.chars() {
            if i < cs.len() {
                let mut r = cs.clone();
                r[i] = a;
                out.push(r.iter().collect());
            }
            let mut ins = cs.clone();
            ins.insert(i, a);
            out.push(ins.iter().collect());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict() -> SpellChecker {
        let mut s = SpellChecker::default();
        s.load_words(
            "the\nreport\nreceived\nquarterly\non\ntime\nwas\nParis\nrapport\nrepot\ndon't\n",
        );
        s
    }

    #[test]
    fn flags_typos_with_utf16_offsets() {
        // Catches: squiggles landing on the wrong characters after a non-BMP char shifts UTF-16 offsets
        let bad = dict().check("😀 Teh reprot was received");
        let words: Vec<_> = bad
            .iter()
            .map(|t| (t.word.as_str(), t.start, t.end))
            .collect();
        assert_eq!(words, vec![("Teh", 3, 6), ("reprot", 7, 13)]);
    }

    #[test]
    fn skips_caps_digits_urls_and_single_letters() {
        // Catches: false positives on acronyms, versions, links and e-mail that Word never flags
        let bad = dict().check("NASA abc123 https://exampel.com/pgae me@exampel.org a Report");
        assert!(bad.is_empty(), "{bad:?}");
    }

    #[test]
    fn capitalised_word_matches_lowercase_entry_but_not_mixed_case() {
        // Catches: sentence-initial words flagged, or rEport accepted
        let d = dict();
        assert!(d.is_correct("Report"));
        assert!(!d.is_correct("rEport"));
        assert!(!d.is_correct("paris"));
        assert!(d.is_correct("Paris"));
    }

    #[test]
    fn curly_apostrophe_is_one_word() {
        // Catches: "don’t" split into "don" and "t" and flagged
        assert!(dict().check("don\u{2019}t").is_empty());
    }

    #[test]
    fn suggests_transposition_and_keeps_case() {
        // Catches: suggestions dropping the typed capital or missing a swapped-letter fix
        let s = dict().suggest("Reprot", 5);
        assert_eq!(s.first().map(String::as_str), Some("Report"), "{s:?}");
    }

    #[test]
    fn ignore_and_add_stop_flagging() {
        // Catches: Ignore All / Add to Dictionary not clearing the squiggle
        let mut d = dict();
        d.ignore("Teh");
        d.add_user_word("quartrely");
        assert!(d.check("teh Quartrely").is_empty());
        assert_eq!(d.user_words(), ["quartrely"]);
    }

    #[test]
    fn unloaded_dictionary_flags_nothing() {
        // Catches: every word underlined before the lazy dictionary arrives
        assert!(SpellChecker::default().check("zzzz qqqq").is_empty());
    }
}

#[cfg(test)]
mod perf_tests {
    use super::*;
    use std::time::Instant;

    fn real_dictionary() -> SpellChecker {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../packages/nitro-xml/loader/lazy/dict/en-US.txt"
        );
        let mut s = SpellChecker::default();
        s.load_words(&std::fs::read_to_string(path).expect("en-US word list"));
        s
    }

    #[test]
    fn the_packed_list_holds_every_word_and_a_plain_one_still_loads() {
        // Catches: words lost or joined wrong when the list is unpacked, and a list of the host's own read as packed.
        let d = real_dictionary();
        assert_eq!(d.len(), 120_782);
        for word in [
            "A's",
            "Aachen",
            "abandonment's",
            "zygote's",
            "internationalization",
        ] {
            assert!(d.words.contains(word), "{word}");
        }
        assert!(!d
            .words
            .iter()
            .any(|w| w.contains(|c: char| c.is_ascii_digit() || c == '#')));
        let mut own = SpellChecker::default();
        assert_eq!(own.load_words("Nitro\r\n3D\n\nxml\n"), 3);
        assert!(own.words.contains("3D") && own.words.contains("Nitro"));
    }

    #[test]
    fn check_pass_over_twenty_pages_stays_under_budget() {
        // Catches: a quadratic or allocation-heavy check pass making typing sluggish on a 20-page document
        let d = real_dictionary();
        let para =
            "The quarterly report was received on time but the recieved figures were not final. ";
        let page: String = para.repeat(40); // ~3400 chars, ~600 words per page
        let pages: Vec<String> = (0..20).map(|_| page.clone()).collect();
        let t = Instant::now();
        let n: usize = pages.iter().map(|p| d.check(p).len()).sum();
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(n, 20 * 40, "one typo per sentence");
        // 30 ms is the issue's budget (release build); the debug test build gets 5x headroom
        // because it is unoptimised, so this still fails on an accidental O(n^2) pass.
        let budget = if cfg!(debug_assertions) { 150.0 } else { 30.0 };
        assert!(
            ms < budget,
            "20-page check pass took {ms:.1} ms (budget {budget} ms)"
        );
        eprintln!("20-page check pass: {ms:.2} ms");
    }
}
