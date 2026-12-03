// SPDX-License-Identifier: MIT
//! Literal text matching with byte ranges in the original (not case-folded) string.
use serde_json::Value;

pub struct TextSearch<'a> {
    pub query: &'a str,
    pub replacement: &'a str,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub index: Option<usize>,
}
impl<'a> TextSearch<'a> {
    pub fn from_args(args: &'a Value, all: bool) -> Self {
        Self {
            query: args["query"].as_str().unwrap_or(""),
            replacement: args["replacement"].as_str().unwrap_or(""),
            case_sensitive: args["caseSensitive"].as_bool().unwrap_or(false),
            whole_word: args["wholeWord"].as_bool().unwrap_or(false),
            index: (!all).then(|| args["index"].as_u64().unwrap_or(0) as usize),
        }
    }
    pub fn ranges(&self, text: &str) -> Vec<std::ops::Range<usize>> {
        text_ranges(text, self.query, self.case_sensitive, self.whole_word)
    }
}

pub fn text_ranges(text: &str, query: &str, case: bool, word: bool) -> Vec<std::ops::Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let mut hay = String::new();
    let mut boundaries = std::collections::BTreeMap::new();
    for (i, ch) in text.char_indices() {
        boundaries.insert(hay.len(), i);
        if case {
            hay.push(ch);
        } else {
            hay.extend(ch.to_lowercase());
        }
    }
    boundaries.insert(hay.len(), text.len());
    let needle = if case {
        query.to_owned()
    } else {
        query.to_lowercase()
    };
    hay.match_indices(&needle)
        .filter_map(|(start, _)| {
            let s = *boundaries.get(&start)?;
            let e = *boundaries.get(&(start + needle.len()))?;
            let is_word = |c: char| c.is_alphanumeric() || c == '_';
            (!word
                || (!text[..s].chars().next_back().is_some_and(is_word)
                    && !text[e..].chars().next().is_some_and(is_word)))
            .then_some(s..e)
        })
        .collect()
}
