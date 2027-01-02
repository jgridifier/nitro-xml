// SPDX-License-Identifier: MIT
//! AutoCorrect and AutoFormat As You Type for PowerPoint and Word text: what the character just typed should change around
//! it, as they do it. Pure text in, fixes out: the caller types the character first, then makes the fix an undo step of
//! its own, so one Ctrl+Z takes back the correction and keeps what was typed.

use serde::Deserialize;

/// What is corrected (the AutoCorrect Options dialog). `Default` is PowerPoint's own setting: everything on.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    /// "Capitalize first letter of sentences" (and of table cells).
    pub sentences: bool,
    /// "Correct TWo INitial CApitals".
    pub initials: bool,
    /// "Capitalize names of days".
    pub days: bool,
    /// "\"Straight quotes\" with “smart quotes”".
    pub quotes: bool,
    /// "Fractions (1/2) with fraction character (½)", "Hyphens (--) with dash (—)".
    pub symbols: bool,
    /// "Replace text as you type": (c), (tm), ... and common typing slips.
    pub replace: bool,
    /// "Automatic bulleted and numbered lists".
    pub lists: bool,
    /// "Internet and network paths with hyperlinks" (Word).
    pub links: bool,
    /// "Ordinals (1st) with superscript" (Word).
    pub ordinals: bool,
    /// "Border lines": `---` and Enter draw one (Word).
    pub borders: bool,
    /// The text is English: days, "i" and the typing slips are English words, and are left alone in other languages.
    pub english: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            sentences: true,
            initials: true,
            days: true,
            quotes: true,
            symbols: true,
            replace: true,
            lists: true,
            links: true,
            ordinals: true,
            borders: true,
            english: true,
        }
    }
}

/// Replace the characters `from..to` with `with`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub from: usize,
    pub to: usize,
    pub with: String,
}

/// A paragraph that starts like a list becomes one: its first `prefix` characters go and it gets this marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListStart {
    /// Where the paragraph starts.
    pub at: usize,
    pub prefix: usize,
    pub marker: Marker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Bullet(&'static str),
    /// `a:buAutoNum/@type`.
    Number(&'static str),
}

/// A paragraph ends at `\n` and a line at U+000B; both end a word.
const BREAKS: [char; 2] = ['\n', '\u{b}'];

fn is_word(c: char) -> bool {
    c.is_alphabetic() || c == '\'' || c == '’'
}

/// Where the paragraph holding `at` starts.
fn paragraph_start(text: &[char], at: usize) -> usize {
    text[..at]
        .iter()
        .rposition(|c| *c == '\n')
        .map_or(0, |i| i + 1)
}

/// Whether a character ends the word before it as it is typed. A period or a colon does not: it may be the middle of an
/// address, a file name or a time, so the word waits for the space after it.
pub fn ends_word(c: char) -> bool {
    c.is_whitespace() || ",;!?)]}".contains(c)
}

/// What can stand between a word and the space that ends it.
const TRAILING: &str = ".:…\"”'’";

/// Words that end in a period in the middle of a sentence, lower case, without it.
const ABBREVIATIONS: &[&str] = &[
    "a.m", "abbr", "acct", "adj", "admin", "adv", "approx", "appt", "apr", "apt", "assn", "assoc",
    "asst", "aug", "ave", "avg", "bldg", "blvd", "ca", "calc", "cert", "cf", "ch", "co", "comm",
    "conf", "cont", "corp", "ct", "dec", "dept", "dev", "dir", "div", "doc", "dr", "e.g", "ed",
    "eg", "encl", "eng", "equiv", "esp", "esq", "est", "etc", "excl", "exp", "ext", "feb", "ff",
    "fig", "figs", "freq", "fri", "fwd", "gen", "gov", "govt", "hr", "hrs", "i.e", "ie", "inc",
    "incl", "info", "int", "intl", "jan", "jr", "jul", "jun", "lb", "lbs", "ltd", "mar", "max",
    "mfg", "mgmt", "mgr", "min", "misc", "mon", "mr", "mrs", "ms", "mt", "mtg", "nat", "no", "nos",
    "nov", "oct", "org", "oz", "p", "p.m", "pg", "ph", "pkg", "pl", "pp", "pt", "qtr", "ref",
    "rep", "reps", "rev", "rm", "sat", "sci", "sec", "sect", "sep", "sept", "sr", "st", "sun",
    "supp", "tech", "tel", "temp", "thu", "thur", "thurs", "tue", "tues", "u.k", "u.s", "univ",
    "vol", "vs", "wed", "wk", "wt", "yr",
];

const DAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// Common slips, as typed (lower case) and as meant. A capital first letter is kept.
const SLIPS: &[(&str, &str)] = &[
    ("abbout", "about"),
    ("abotu", "about"),
    ("acheive", "achieve"),
    ("accross", "across"),
    ("adn", "and"),
    ("agian", "again"),
    ("ahve", "have"),
    ("alot", "a lot"),
    ("alreayd", "already"),
    ("alwasy", "always"),
    ("anbd", "and"),
    ("arent", "aren't"),
    ("becasue", "because"),
    ("becuase", "because"),
    ("beleive", "believe"),
    ("buisness", "business"),
    ("cant", "can't"),
    ("changable", "changeable"),
    ("comapny", "company"),
    ("couldnt", "couldn't"),
    ("definately", "definitely"),
    ("didnt", "didn't"),
    ("doesnt", "doesn't"),
    ("dont", "don't"),
    ("ect", "etc"),
    ("embarass", "embarrass"),
    ("enviroment", "environment"),
    ("esle", "else"),
    ("finacial", "financial"),
    ("foriegn", "foreign"),
    ("goverment", "government"),
    ("gaurantee", "guarantee"),
    ("hadnt", "hadn't"),
    ("hasnt", "hasn't"),
    ("havent", "haven't"),
    ("hte", "the"),
    ("i", "I"),
    ("i'd", "I'd"),
    ("i'll", "I'll"),
    ("i'm", "I'm"),
    ("i've", "I've"),
    ("immediatly", "immediately"),
    ("independant", "independent"),
    ("isnt", "isn't"),
    ("knwo", "know"),
    ("liek", "like"),
    ("managment", "management"),
    ("mkae", "make"),
    ("neccessary", "necessary"),
    ("necesary", "necessary"),
    ("nto", "not"),
    ("occured", "occurred"),
    ("occurence", "occurrence"),
    ("oppertunity", "opportunity"),
    ("peice", "piece"),
    ("poeple", "people"),
    ("porject", "project"),
    ("probelm", "problem"),
    ("recieve", "receive"),
    ("recieved", "received"),
    ("reccommend", "recommend"),
    ("recomend", "recommend"),
    ("seperate", "separate"),
    ("shoudl", "should"),
    ("shouldnt", "shouldn't"),
    ("statment", "statement"),
    ("succesful", "successful"),
    ("succesfully", "successfully"),
    ("taht", "that"),
    ("teh", "the"),
    ("tehy", "they"),
    ("thier", "their"),
    ("thsi", "this"),
    ("tihs", "this"),
    ("tomorow", "tomorrow"),
    ("truely", "truly"),
    ("untill", "until"),
    ("waht", "what"),
    ("wasnt", "wasn't"),
    ("whcih", "which"),
    ("wich", "which"),
    ("wierd", "weird"),
    ("wiht", "with"),
    ("wont", "won't"),
    ("woudl", "would"),
    ("wouldnt", "wouldn't"),
    ("yera", "year"),
    ("yoru", "your"),
];

/// Signs written out, replaced as soon as their last character is typed.
const SIGNS: &[(&str, &str)] = &[
    ("(c)", "©"),
    ("(C)", "©"),
    ("(r)", "®"),
    ("(R)", "®"),
    ("(tm)", "™"),
    ("(TM)", "™"),
    ("...", "…"),
    ("-->", "→"),
    ("<--", "←"),
];

/// Two capitals and then small letters that are right as they are.
const TWO_CAPITALS: &[&str] = &["MHz", "GHz", "THz", "OKed", "OKs", "PhDs", "QoS", "DDoS"];

/// The fix for the character that ends at `caret` (it is in `text` already), or `None`. `text` is the shape's flat text.
pub fn correct(text: &[char], caret: usize, opts: &Options) -> Option<Fix> {
    if caret == 0 || caret > text.len() {
        return None;
    }
    let typed = text[caret - 1];
    if opts.replace {
        if let Some(fix) = sign(text, caret) {
            return Some(fix);
        }
    }
    if opts.quotes && (typed == '"' || typed == '\'') {
        // The word a quote ends is still corrected by what is typed after the quote.
        return Some(quote(text, caret));
    }
    if !ends_word(typed) {
        return None;
    }
    word_before(text, caret - 1, typed, opts)
}

/// The fix for the word before the space (or other end) at `at`, past a period or closing quote.
fn word_before(text: &[char], at: usize, typed: char, opts: &Options) -> Option<Fix> {
    let trailing = if typed.is_whitespace() {
        text[..at]
            .iter()
            .rev()
            .take_while(|c| TRAILING.contains(**c))
            .count()
    } else {
        0
    };
    let after = if trailing > 0 {
        text[at - trailing]
    } else {
        typed
    };
    word(text, at - trailing, after, opts)
}

/// The fix for the word that ends at `end` when the text is left there (Tab out of a table cell).
pub fn correct_at_end(text: &[char], end: usize, opts: &Options) -> Option<Fix> {
    (end <= text.len())
        .then(|| word_before(text, end, '\n', opts))
        .flatten()
}

fn sign(text: &[char], caret: usize) -> Option<Fix> {
    for (from, to) in SIGNS {
        let n = from.chars().count();
        if caret >= n && text[caret - n..caret].iter().copied().eq(from.chars()) {
            return Some(Fix {
                from: caret - n,
                to: caret,
                with: (*to).to_owned(),
            });
        }
    }
    None
}

fn quote(text: &[char], caret: usize) -> Fix {
    let double = text[caret - 1] == '"';
    // It opens after a space, a bracket, a dash or another opening quote, and at the start of the text.
    let opens = caret < 2 || {
        let before = text[caret - 2];
        before.is_whitespace() || BREAKS.contains(&before) || "([{<-–—“‘/=".contains(before)
    };
    let with = match (double, opens) {
        (true, true) => "“",
        (true, false) => "”",
        (false, true) => "‘",
        (false, false) => "’",
    };
    Fix {
        from: caret - 1,
        to: caret,
        with: with.to_owned(),
    }
}

/// The word (and what is around it) that ends at `end`, followed by `after`.
fn word(text: &[char], end: usize, after: char, opts: &Options) -> Option<Fix> {
    if end == 0 {
        return None;
    }
    let para = paragraph_start(text, end);
    // The run without spaces: an address, a path or a file name in it is not a word of prose.
    let token = text[para..end]
        .iter()
        .rposition(|c| c.is_whitespace() || BREAKS.contains(c))
        .map_or(para, |i| para + i + 1);
    if opts.symbols {
        if let Some(fix) = fraction(text, token, end).or_else(|| dash(text, para, token, end)) {
            return Some(fix);
        }
    }
    let start = text[token..end]
        .iter()
        .rposition(|c| !is_word(*c))
        .map_or(token, |i| token + i + 1);
    // A quote in front is not part of the word.
    let start = start
        + text[start..end]
            .iter()
            .take_while(|c| matches!(c, '\'' | '’'))
            .count();
    if start >= end {
        return None;
    }
    let lead = &text[token..start];
    if lead
        .iter()
        .any(|c| c.is_alphanumeric() || "@/\\.:_#&=~".contains(*c))
    {
        return None;
    }
    // "a." and "i)" are the markers of a list, not words.
    if end - start == 1 && matches!(after, '.' | ')') {
        return None;
    }
    let word: String = text[start..end].iter().collect();
    let mut fixed = word.clone();
    if opts.replace && opts.english {
        if let Some(meant) = slip(&fixed, after, opts.quotes) {
            fixed = meant;
        }
    }
    if opts.initials {
        if let Some(w) = two_capitals(&fixed) {
            fixed = w;
        }
    }
    if opts.days && opts.english && DAYS.contains(&fixed.as_str()) {
        fixed = capital(&fixed);
    }
    if opts.sentences && starts_sentence(text, para, token, start) && plain_lower(&fixed) {
        fixed = capital(&fixed);
    }
    (fixed != word).then_some(Fix {
        from: start,
        to: end,
        with: fixed,
    })
}

/// A capital first letter; German ß and the like, whose capital is two letters, stay.
fn capital(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) if first.to_uppercase().count() == 1 => {
            first.to_uppercase().chain(chars).collect()
        }
        _ => word.to_owned(),
    }
}

/// All small letters: "iPhone" and "eBay" are written as they are meant.
fn plain_lower(word: &str) -> bool {
    word.chars().next().is_some_and(char::is_lowercase) && word.chars().all(|c| !c.is_uppercase())
}

fn two_capitals(word: &str) -> Option<String> {
    let c: Vec<char> = word.chars().collect();
    let shape = c.len() > 2
        && c[0].is_uppercase()
        && c[1].is_uppercase()
        && c[2..].iter().all(|c| c.is_lowercase());
    // "PCs", "IDs": a plural of two capitals.
    if !shape || (c.len() == 3 && c[2] == 's') || TWO_CAPITALS.contains(&word) {
        return None;
    }
    Some(
        c[..1]
            .iter()
            .copied()
            .chain(c[1].to_lowercase())
            .chain(c[2..].iter().copied())
            .collect(),
    )
}

fn slip(word: &str, after: char, curly: bool) -> Option<String> {
    // "i." and "i)" number a list; "i" alone is a word only before a space.
    if word == "i" && !after.is_whitespace() {
        return None;
    }
    let straight = word.replace('’', "'");
    let lower = straight.to_lowercase();
    let rest_is_lower = straight.chars().skip(1).all(|c| !c.is_uppercase());
    let (_, meant) = SLIPS.iter().find(|(typed, _)| *typed == lower)?;
    if !rest_is_lower {
        return None;
    }
    let meant = if straight.chars().next().is_some_and(char::is_uppercase) {
        capital(meant)
    } else {
        (*meant).to_owned()
    };
    // The apostrophe a word already has stays the kind it is; one that is added is the kind the text gets.
    let has = word.contains(['\'', '’']);
    let meant = if (has && word.contains('’')) || (!has && curly) {
        meant.replace('\'', "’")
    } else {
        meant
    };
    (meant != word).then_some(meant)
}

/// Whether the word at `start` (its run starting at `token`) begins a sentence of the paragraph from `para` on.
fn starts_sentence(text: &[char], para: usize, token: usize, start: usize) -> bool {
    // Only an opening quote or bracket may stand between the space and the word.
    if text[token..start]
        .iter()
        .any(|c| !"\"'“‘([{¿¡".contains(*c))
    {
        return false;
    }
    let mut at = token;
    while at > para && text[at - 1].is_whitespace() && !BREAKS.contains(&text[at - 1]) {
        at -= 1;
    }
    if at == para {
        return true;
    }
    while at > para && "\"'”’)]}".contains(text[at - 1]) {
        at -= 1;
    }
    if at == para {
        return false;
    }
    match text[at - 1] {
        '!' | '?' => true,
        '.' => {
            let word_from = text[para..at - 1]
                .iter()
                .rposition(|c| c.is_whitespace() || BREAKS.contains(c) || "([{\"“‘".contains(*c))
                .map_or(para, |i| para + i + 1);
            let before: String = text[word_from..at - 1]
                .iter()
                .collect::<String>()
                .to_lowercase();
            // "1." starts no sentence of its own, an initial ("J.") and an ellipsis ("...") end none.
            let initial = before.chars().count() == 1 && before.chars().all(char::is_alphabetic);
            let number = !before.is_empty() && before.chars().all(|c| c.is_ascii_digit());
            let list = number && word_from == para;
            !(before.is_empty()
                || before.ends_with('.')
                || initial
                || list
                || ABBREVIATIONS.contains(&before.as_str()))
        }
        _ => false,
    }
}

/// `1/2`, `1/4` and `3/4` standing alone.
fn fraction(text: &[char], token: usize, end: usize) -> Option<Fix> {
    let with = match text[token..end] {
        ['1', '/', '2'] => "½",
        ['1', '/', '4'] => "¼",
        ['3', '/', '4'] => "¾",
        _ => return None,
    };
    Some(Fix {
        from: token,
        to: end,
        with: with.to_owned(),
    })
}

/// `word--word` as an em dash, `word -- word` as an en dash; made when the word after the hyphens ends.
fn dash(text: &[char], para: usize, token: usize, end: usize) -> Option<Fix> {
    let run = &text[token..end];
    if let Some(i) = run.windows(2).position(|w| w == ['-', '-']) {
        let one = run.iter().filter(|c| **c == '-').count() == 2;
        let around = i > 0 && i + 2 < run.len();
        if one && around && run[i - 1].is_alphanumeric() && run[i + 2].is_alphanumeric() {
            return Some(Fix {
                from: token + i,
                to: token + i + 2,
                with: "—".to_owned(),
            });
        }
        return None;
    }
    let spaced = token >= para + 4
        && text[token - 1] == ' '
        && text[token - 3..token - 1] == ['-', '-']
        && text[token - 4] == ' '
        && run.first().is_some_and(|c| c.is_alphanumeric());
    spaced.then(|| Fix {
        from: token - 3,
        to: token - 1,
        with: "–".to_owned(),
    })
}

/// The list a paragraph starts when the space at `caret - 1` was typed after its first characters: `*`, `-`, `>`, or the
/// first number or letter of a list (`1.`, `1)`, `(1)`, `a.`, `a)`, `A.`, `i.`, `I.`).
pub fn list_start(text: &[char], caret: usize, opts: &Options) -> Option<ListStart> {
    if !opts.lists || caret == 0 || caret > text.len() || !matches!(text[caret - 1], ' ' | '\t') {
        return None;
    }
    let at = paragraph_start(text, caret - 1);
    let lead: String = text[at..caret - 1].iter().collect();
    let marker = match lead.as_str() {
        "*" | "•" => Marker::Bullet("•"),
        "-" | "–" => Marker::Bullet("–"),
        ">" => Marker::Bullet("➢"),
        "1." => Marker::Number("arabicPeriod"),
        "1)" => Marker::Number("arabicParenR"),
        "(1)" => Marker::Number("arabicParenBoth"),
        "a." => Marker::Number("alphaLcPeriod"),
        "a)" => Marker::Number("alphaLcParenR"),
        "(a)" => Marker::Number("alphaLcParenBoth"),
        "A." => Marker::Number("alphaUcPeriod"),
        "A)" => Marker::Number("alphaUcParenR"),
        "i." => Marker::Number("romanLcPeriod"),
        "i)" => Marker::Number("romanLcParenR"),
        "I." => Marker::Number("romanUcPeriod"),
        _ => return None,
    };
    Some(ListStart {
        at,
        prefix: caret - at,
        marker,
    })
}

/// The web or mail address that ends at `end`, past the punctuation of its sentence: its characters, and what it opens.
pub fn address_before(text: &[char], end: usize) -> Option<(usize, usize, String)> {
    let end = end.min(text.len());
    let breaks = |c: &char| c.is_whitespace() || BREAKS.contains(c) || *c == '\u{0}';
    let token = text[..end].iter().rposition(breaks).map_or(0, |i| i + 1);
    let from = token
        + text[token..end]
            .iter()
            .take_while(|c| "([{<\"'“‘".contains(**c))
            .count();
    let mut to = end;
    while to > from {
        let last = text[to - 1];
        // A bracket the address opened itself belongs to it: /wiki/Rust_(film).
        let own = last == ')' && text[from..to].contains(&'(');
        if own || !".,:;!?)]}>\"'”’…".contains(last) {
            break;
        }
        to -= 1;
    }
    let address: String = text[from..to].iter().collect();
    let lower = address.to_ascii_lowercase();
    let host_of = |rest: &str| {
        let host = rest.split(['/', '?', '#', ':']).next().unwrap_or("");
        let mut labels = host.split('.');
        labels.clone().count() > 1 && labels.all(|l| !l.is_empty())
    };
    let href = if let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    {
        (!rest.is_empty()).then(|| address.clone())?
    } else if lower.strip_prefix("www.").is_some_and(host_of) {
        format!("http://{address}")
    } else {
        let (name, host) = address.split_once('@')?;
        let plain = |c: char| c.is_alphanumeric() || "._%+-".contains(c);
        let named = !name.is_empty() && name.chars().all(plain);
        let hosted = host_of(host)
            && host
                .chars()
                .all(|c| c.is_alphanumeric() || ".-".contains(c));
        (named && hosted).then(|| format!("mailto:{address}"))?
    };
    Some((from, to, href))
}

/// The letters of an ordinal that ends at `end`: `st` of `1st`, `th` of `12th`. Not of `1th` or of `A1st`.
pub fn ordinal_before(text: &[char], end: usize) -> Option<(usize, usize)> {
    let mut end = end.min(text.len());
    while end > 0 && ".,:;!?)".contains(text[end - 1]) {
        end -= 1;
    }
    let letters = end.checked_sub(2)?;
    let digits = text[..letters]
        .iter()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .count();
    let start = letters - digits;
    let alone = start == 0 || text[start - 1].is_whitespace() || "([“\"".contains(text[start - 1]);
    let last = text[letters.checked_sub(1)?];
    let teen = digits > 1 && text[letters - 2] == '1';
    let want = match last {
        '1' if !teen => ['s', 't'],
        '2' if !teen => ['n', 'd'],
        '3' if !teen => ['r', 'd'],
        _ => ['t', 'h'],
    };
    (digits > 0 && alone && text[letters..end] == want).then_some((letters, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_addresses_and_ordinals_found_in_ordinary_text() {
        // Catches: "e.g." or "3@5" made into a link, the full stop of the sentence taken into one, or "1th" raised.
        let address = |t: &str| {
            let c: Vec<char> = t.chars().collect();
            address_before(&c, c.len())
                .map(|(a, b, href)| (c[a..b].iter().collect::<String>(), href))
        };
        for (typed, shown, href) in [
            ("see www.a.com.", "www.a.com", "http://www.a.com"),
            (
                "(https://a.com/x?y=1)",
                "https://a.com/x?y=1",
                "https://a.com/x?y=1",
            ),
            (
                "to me.too@a.co.uk,",
                "me.too@a.co.uk",
                "mailto:me.too@a.co.uk",
            ),
            (
                "http://a.com/b_(c)",
                "http://a.com/b_(c)",
                "http://a.com/b_(c)",
            ),
        ] {
            assert_eq!(address(typed), Some((shown.into(), href.into())), "{typed}");
        }
        for no in [
            "e.g.", "www.", "www", "3@5", "a@b", "@team.x", "https://", "x.y", "",
        ] {
            assert_eq!(address(no), None, "{no}");
        }
        let ordinal = |t: &str| {
            let c: Vec<char> = t.chars().collect();
            ordinal_before(&c, c.len())
        };
        for yes in [
            "1st", "the 2nd", "3rd,", "4th", "11th", "12th", "21st", "112th",
        ] {
            assert!(ordinal(yes).is_some(), "{yes}");
        }
        for no in ["1th", "11st", "A1st", "st", "first", "2", "x 13rd"] {
            assert_eq!(ordinal(no), None, "{no}");
        }
    }

    /// `typed` typed one character at a time with every fix made as it comes.
    fn type_out(typed: &str, opts: &Options) -> String {
        let mut text: Vec<char> = Vec::new();
        for c in typed.chars() {
            text.push(c);
            if let Some(f) = correct(&text, text.len(), opts) {
                text.splice(f.from..f.to, f.with.chars());
            }
        }
        text.into_iter().collect()
    }

    fn all(typed: &str) -> String {
        type_out(typed, &Options::default())
    }

    #[test]
    fn catches_a_sentence_left_small_or_a_capital_where_no_sentence_starts() {
        // Catches: the first word of a paragraph or sentence left in small letters, or a capital after an abbreviation,
        // an initial, a number that starts a list, an ellipsis or a colon, or put on a name written small on purpose.
        for (typed, want) in [
            ("hello world. next one ", "Hello world. Next one "),
            ("one\ntwo ", "One\nTwo "),
            ("done! now what? go ", "Done! Now what? Go "),
            ("he said (yes.) then ", "He said (yes.) Then "),
            ("costs, e.g. rent ", "Costs, e.g. rent "),
            ("see fig. two ", "See fig. two "),
            ("J. smith ", "J. smith "),
            ("wait... what ", "Wait… what "),
            ("note: small ", "Note: small "),
            ("iPhone sales ", "iPhone sales "),
            ("1. first ", "1. first "),
            ("up 5. next ", "Up 5. Next "),
            ("example.com is ", "example.com is "),
            ("at 9:30 ", "At 9:30 "),
            ("\"hello,\" he said. \"next\" ", "“Hello,” he said. “Next” "),
            ("see example.com/path now ", "See example.com/path now "),
            ("me@site.org wrote ", "me@site.org wrote "),
            ("über alles ", "Über alles "),
            ("half ", "Half "),
            ("line\u{b}more ", "Line\u{b}more "),
            ("über", "über"),
        ] {
            assert_eq!(all(typed), want, "{typed:?}");
        }
    }

    #[test]
    fn catches_two_capitals_kept_or_a_plural_like_pcs_changed() {
        // Catches: "THe" left as it is, or an acronym, its plural or a unit taken for a slip.
        for (typed, want) in [
            ("THe ", "The "),
            ("WEek one ", "Week one "),
            ("PCs and IDs ", "PCs and IDs "),
            ("USA ", "USA "),
            ("At 5 GHz ", "At 5 GHz "),
            ("McDonald ", "McDonald "),
        ] {
            assert_eq!(all(typed), want, "{typed:?}");
        }
    }

    #[test]
    fn catches_quotes_curling_the_wrong_way() {
        // Catches: an opening quote after a letter, a closing one after a space or bracket, or an apostrophe that opens.
        for (typed, want) in [
            ("She said \"hi\" (\"yes\") ", "She said “hi” (“yes”) "),
            ("It's Bob's 'one' ", "It’s Bob’s ‘one’ "),
            ("\"'Tis\" ", "“‘Tis” "),
            ("A\n\"B\" ", "A\n“B” "),
        ] {
            assert_eq!(all(typed), want, "{typed:?}");
        }
        let straight = Options {
            quotes: false,
            ..Options::default()
        };
        assert_eq!(
            type_out("It's \"so\" and i'm dont ", &straight),
            "It's \"so\" and I'm don't "
        );
    }

    #[test]
    fn catches_slips_signs_and_days_not_replaced_or_replaced_in_other_languages() {
        // Catches: "teh" left, a capital lost ("Teh" to "the"), "i" capitalized in Italian, "(c)" waiting for a space,
        // or a slip inside an address changed.
        for (typed, want) in [
            ("Teh plan and teh team ", "The plan and the team "),
            ("So i think i'm in ", "So I think I’m in "),
            ("We dont ", "We don’t "),
            ("On monday, or friday ", "On Monday, or Friday "),
            ("Acme(c) (tm) ", "Acme© ™ "),
            ("A --> B ", "A → B "),
            ("Well... ", "Well… "),
            ("Item (i) and i. ", "Item (i) and i. "),
            ("Go to www.teh/adn ", "Go to www.teh/adn "),
        ] {
            assert_eq!(all(typed), want, "{typed:?}");
        }
        let other = Options {
            english: false,
            ..Options::default()
        };
        assert_eq!(
            type_out("Uomini i teh monday ", &other),
            "Uomini i teh monday "
        );
    }

    #[test]
    fn catches_dashes_and_fractions_made_from_dates_ranges_or_command_options() {
        // Catches: a date read as a fraction, or two hyphens turned into a dash where nothing stands before them.
        for (typed, want) in [
            ("Up 1/2 and 3/4, ", "Up ½ and ¾, "),
            ("On 1/2/27 ", "On 1/2/27 "),
            ("Fast--very fast ", "Fast—very fast "),
            ("Now -- then ", "Now – then "),
            ("Use --help ", "Use --help "),
            ("A---b ", "A---b "),
        ] {
            assert_eq!(all(typed), want, "{typed:?}");
        }
    }

    #[test]
    fn catches_a_correction_with_its_option_off() {
        // Catches: a box cleared in AutoCorrect Options that still corrects.
        let off = Options {
            sentences: false,
            initials: false,
            days: false,
            quotes: false,
            symbols: false,
            replace: false,
            lists: false,
            links: false,
            ordinals: false,
            borders: false,
            english: true,
        };
        let typed = "teh \"THe\" monday 1/2 (c) i ";
        assert_eq!(type_out(typed, &off), typed);
        assert_eq!(list_start(&['*', ' '], 2, &off), None);
        assert!(serde_json::from_str::<Options>(r#"{"quotes":false}"#)
            .is_ok_and(|o| !o.quotes && o.sentences && o.lists));
    }

    #[test]
    fn catches_a_list_started_in_the_middle_of_text_or_by_an_ordinary_number() {
        // Catches: "Costs - " or "2027. " made into a list, or the marker left in the text.
        let start = |t: &str| {
            let c: Vec<char> = t.chars().collect();
            list_start(&c, c.len(), &Options::default())
        };
        let l = start("One\n* ").expect("a bullet");
        assert_eq!((l.at, l.prefix, l.marker), (4, 2, Marker::Bullet("•")));
        assert_eq!(start("- ").map(|l| l.marker), Some(Marker::Bullet("–")));
        assert_eq!(
            start("(1) ").map(|l| (l.prefix, l.marker)),
            Some((4, Marker::Number("arabicParenBoth")))
        );
        for no in ["Costs - ", "2027. ", "3. ", "*bold ", "*", "b) "] {
            assert_eq!(start(no), None, "{no:?}");
        }
    }

    #[test]
    fn catches_a_table_cell_left_with_tab_not_capitalized() {
        // Catches: the last word of a cell never corrected, since Tab types nothing after it.
        let c: Vec<char> = "revenue".chars().collect();
        let f = correct_at_end(&c, 7, &Options::default()).expect("a fix");
        assert_eq!((f.from, f.to, f.with.as_str()), (0, 7, "Revenue"));
    }
}
