// SPDX-License-Identifier: MIT
//! Formula entry helpers that read the text being typed: the cell references Excel colours
//! (one colour per distinct reference, cycling through its palette) and the closing parentheses
//! Excel adds when the formula is committed.

use crate::address::{column_index, parse_address, MAX_COL, MAX_ROW};
use crate::model::{CellAddress, CellRange};

/// Excel's reference colours, in the order references first appear in the formula.
pub const PALETTE: [&str; 6] = [
    "#0000FF", "#FF0000", "#7030A0", "#00B050", "#ED7D31", "#00B0F0",
];

/// One cell or range reference found in a formula being edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefToken {
    /// Byte offsets of the reference text, sheet prefix included.
    pub start: usize,
    pub end: usize,
    pub range: CellRange,
    /// Index into [`PALETTE`].
    pub colour: u8,
    /// Names a sheet (`Sheet2!A1`): painted in the text, but not outlined on the grid, which
    /// shows one sheet.
    pub qualified: bool,
    /// What `range` stands for.
    pub band: Band,
}

/// Whether a reference names cells or whole columns / rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Band {
    /// `A1`, `B2:C3`.
    Cells,
    /// `A:A`, `$B:$D`: `range` spans every row.
    Columns,
    /// `1:1`, `3:5`: `range` spans every column.
    Rows,
}

/// The most references a formula coloured at once; a pasted formula past this keeps its text plain.
pub const MAX_TOKENS: usize = 64;

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'.' | b':' | b'!')
}

/// End (exclusive) of the quoted run starting at `at` (`"..."` or `'...'`, a doubled quote
/// inside is a literal one); `None` when it never closes.
fn quoted_end(b: &[u8], at: usize) -> Option<usize> {
    let quote = b[at];
    let mut i = at + 1;
    while i < b.len() {
        if b[i] == quote {
            if b.get(i + 1) == Some(&quote) {
                i += 2;
                continue;
            }
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

/// The cell and range references in a formula (`text` starting with `=`), in text order.
/// Function names, strings, numbers, whole-row and whole-column references are not references here.
pub fn ref_tokens(text: &str) -> Vec<RefToken> {
    let b = text.as_bytes();
    let mut out: Vec<RefToken> = Vec::new();
    if b.first() != Some(&b'=') {
        return out;
    }
    let mut seen: Vec<(String, CellRange)> = Vec::new();
    let mut i = 1;
    while i < b.len() && out.len() < MAX_TOKENS {
        let c = b[i];
        if c == b'"' {
            match quoted_end(b, i) {
                Some(end) => i = end,
                None => break,
            }
            continue;
        }
        let tok_start = i;
        let mut qualified = false;
        let mut sheet = String::new();
        if c == b'\'' {
            let Some(end) = quoted_end(b, i) else { break };
            if b.get(end) != Some(&b'!') {
                i = end;
                continue;
            }
            sheet = text[i..end].to_ascii_lowercase();
            qualified = true;
            i = end + 1;
        } else if !is_word(c) {
            i += 1;
            continue;
        }
        let word_start = i;
        while i < b.len() && is_word(b[i]) {
            i += 1;
        }
        let mut word = &text[word_start..i];
        if let Some(bang) = word.rfind('!') {
            qualified = true;
            sheet = word[..bang].to_ascii_lowercase();
            word = &word[bang + 1..];
        }
        // `LOG10(` is a call, not the cell LOG10.
        if b.get(i) == Some(&b'(') {
            continue;
        }
        let mut parts = word.split(':');
        let (Some(first), second, None) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let Some((range, band)) = parse_span(first, second) else {
            continue;
        };
        let slot = match seen.iter().position(|(s, r)| *s == sheet && *r == range) {
            Some(p) => p,
            None => {
                seen.push((sheet.clone(), range.clone()));
                seen.len() - 1
            }
        };
        out.push(RefToken {
            start: tok_start,
            end: i,
            range,
            colour: (slot % PALETTE.len()) as u8,
            qualified,
            band,
        });
    }
    out
}

/// `A` or `$A` as a column index.
fn parse_column(s: &str) -> Option<u32> {
    let col = column_index(s.strip_prefix('$').unwrap_or(s))?;
    (col <= MAX_COL).then_some(col)
}

/// `3` or `$3` as a zero-based row index.
fn parse_row(s: &str) -> Option<u32> {
    let digits = s.strip_prefix('$').unwrap_or(s);
    if digits.is_empty() || digits.len() > 7 || !digits.bytes().all(|d| d.is_ascii_digit()) {
        return None;
    }
    let row = digits.parse::<u32>().ok()?.checked_sub(1)?;
    (row <= MAX_ROW).then_some(row)
}

/// The cells, columns or rows named by `first` or `first:second`.
fn parse_span(first: &str, second: Option<&str>) -> Option<(CellRange, Band)> {
    let span = |lo: CellAddress, hi: CellAddress, band| {
        (
            CellRange {
                start: CellAddress {
                    row: lo.row.min(hi.row),
                    col: lo.col.min(hi.col),
                },
                end: CellAddress {
                    row: lo.row.max(hi.row),
                    col: lo.col.max(hi.col),
                },
            },
            band,
        )
    };
    let Some(second) = second else {
        let a = parse_address(first)?;
        return Some(span(a, a, Band::Cells));
    };
    if let (Some(a), Some(z)) = (parse_address(first), parse_address(second)) {
        return Some(span(a, z, Band::Cells));
    }
    if let (Some(a), Some(z)) = (parse_column(first), parse_column(second)) {
        let top = CellAddress { row: 0, col: a };
        let bottom = CellAddress {
            row: MAX_ROW,
            col: z,
        };
        return Some(span(top, bottom, Band::Columns));
    }
    let (a, z) = (parse_row(first)?, parse_row(second)?);
    let left = CellAddress { row: a, col: 0 };
    let right = CellAddress {
        row: z,
        col: MAX_COL,
    };
    Some(span(left, right, Band::Rows))
}

/// Byte offsets of the bracket pair the caret is next to (the bracket before the caret wins,
/// as in Excel), for bolding. `None` when the caret touches no bracket, the bracket has no
/// partner, or the text is not a formula. Brackets in strings and quoted sheet names are not
/// brackets, as in [`complete_parens`].
pub fn paren_pair(text: &str, caret: usize) -> Option<(usize, usize)> {
    let b = text.as_bytes();
    if b.first() != Some(&b'=') {
        return None;
    }
    let mut open: Vec<usize> = Vec::new();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let mut i = 1;
    while i < b.len() {
        match b[i] {
            b'"' | b'\'' => match quoted_end(b, i) {
                Some(end) => i = end,
                // Nothing after an unterminated string is formula text.
                None => break,
            },
            b'(' => {
                open.push(i);
                i += 1;
            }
            b')' => {
                if let Some(o) = open.pop() {
                    pairs.push((o, i));
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    let partner = |at: usize| pairs.iter().find(|(o, c)| *o == at || *c == at).copied();
    caret
        .checked_sub(1)
        .and_then(partner)
        .or_else(|| partner(caret))
}

/// One piece of formula text with the same look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    pub start: usize,
    pub end: usize,
    /// Index into [`PALETTE`]; `None` for text outside a reference.
    pub colour: Option<u8>,
    /// One of the matching brackets next to the caret.
    pub bold: bool,
}

/// `text[lo..hi]` cut into runs at the reference boundaries and around the bracket pair
/// `bold` (see [`paren_pair`]), so each run has one colour and one weight.
pub fn runs(
    text: &str,
    tokens: &[RefToken],
    bold: Option<(usize, usize)>,
    lo: usize,
    hi: usize,
) -> Vec<Run> {
    let mut out = Vec::new();
    for (start, end, colour) in colour_runs(text, tokens, lo, hi) {
        let mut at = start;
        let mut cuts: Vec<usize> = bold
            .into_iter()
            .flat_map(|(o, c)| [o, o + 1, c, c + 1])
            .filter(|p| *p > start && *p < end)
            .collect();
        cuts.sort_unstable();
        cuts.dedup();
        cuts.push(end);
        for cut in cuts {
            let is_bold = bold.is_some_and(|(o, c)| at == o || at == c);
            out.push(Run {
                start: at,
                end: cut,
                colour,
                bold: is_bold,
            });
            at = cut;
        }
    }
    out
}

/// `text[lo..hi]` cut into runs at the reference boundaries: `(start, end, colour)`, colour
/// `None` for text outside a reference.
fn colour_runs(
    text: &str,
    tokens: &[RefToken],
    lo: usize,
    hi: usize,
) -> Vec<(usize, usize, Option<u8>)> {
    let hi = hi.min(text.len());
    let mut out = Vec::new();
    let mut at = lo;
    for t in tokens {
        if t.end <= at || t.start >= hi {
            continue;
        }
        if t.start > at {
            out.push((at, t.start, None));
            at = t.start;
        }
        let end = t.end.min(hi);
        out.push((at, end, Some(t.colour)));
        at = end;
    }
    if at < hi {
        out.push((at, hi, None));
    }
    out
}

/// The formula with the closing parentheses it is missing, as Excel completes `=SUM(A1:A3`
/// when Enter is pressed. `None` when the text is not a formula, nothing is missing, or a
/// string never closes (Excel refuses that formula; it is not guessed at).
pub fn complete_parens(text: &str) -> Option<String> {
    let b = text.as_bytes();
    if b.first() != Some(&b'=') {
        return None;
    }
    let mut depth: usize = 0;
    let mut i = 1;
    while i < b.len() {
        match b[i] {
            b'"' | b'\'' => i = quoted_end(b, i)?,
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            _ => i += 1,
        }
    }
    (depth > 0).then(|| format!("{text}{}", ")".repeat(depth)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_parens_inside_strings_and_sheet_names_being_counted() {
        // Catches: a ")" typed inside text, or a "(" inside a quoted sheet name, changing how many parens are added.
        assert_eq!(
            complete_parens("=IF(A1=\"(\",SUM(B1:B2").as_deref(),
            Some("=IF(A1=\"(\",SUM(B1:B2))")
        );
        assert_eq!(
            complete_parens("=SUM('a(b'!A1:A3").as_deref(),
            Some("=SUM('a(b'!A1:A3)")
        );
        assert_eq!(complete_parens("=SUM(A1)"), None);
        assert_eq!(complete_parens("(1+2"), None, "plain text is not completed");
        assert_eq!(
            complete_parens("=\"abc"),
            None,
            "an open string is refused, not patched"
        );
    }

    #[test]
    fn catches_function_names_and_repeats_taking_wrong_reference_colours() {
        // Catches: LOG10( read as the cell LOG10, and a repeated reference getting a new colour.
        let t = ref_tokens("=LOG10(A1)+B2+A1+Sheet2!C3:D4");
        let cols: Vec<_> = t.iter().map(|t| t.colour).collect();
        assert_eq!(cols, vec![0, 1, 0, 2]);
        assert_eq!(
            &"=LOG10(A1)+B2+A1+Sheet2!C3:D4"[t[3].start..t[3].end],
            "Sheet2!C3:D4"
        );
        assert!(t[3].qualified && !t[0].qualified);
        assert_eq!(ref_tokens("=\"A1\"&1.5E5").len(), 0);
        assert_eq!(ref_tokens("A1").len(), 0);
    }

    #[test]
    fn catches_runs_losing_text_when_a_reference_straddles_the_caret() {
        // Catches: the caret inside a reference dropping or doubling characters of the coloured text.
        let text = "=SUM(A1:B2)";
        let t = ref_tokens(text);
        let flat = |r: Vec<Run>| -> Vec<(usize, usize, Option<u8>)> {
            r.into_iter().map(|r| (r.start, r.end, r.colour)).collect()
        };
        let before = flat(runs(text, &t, None, 0, 7));
        let after = flat(runs(text, &t, None, 7, text.len()));
        assert_eq!(
            before,
            vec![(0, 5, None), (5, 7, Some(0))],
            "text before the caret"
        );
        assert_eq!(after, vec![(7, 10, Some(0)), (10, 11, None)]);
    }

    #[test]
    fn catches_whole_column_and_row_refs_missed_or_read_from_text_and_names() {
        // Catches: A:A / 1:1 left uncoloured, read inside a string or a function name, or coloured as a different band.
        let text = "=SUM(A:A,$B:$D,1:1,$3:5,Sheet2!C:C)+\"A:A\"+COUNT(A:A)";
        let t = ref_tokens(text);
        let texts: Vec<_> = t.iter().map(|t| &text[t.start..t.end]).collect();
        assert_eq!(
            texts,
            ["A:A", "$B:$D", "1:1", "$3:5", "Sheet2!C:C", "A:A"],
            "the string's A:A is skipped"
        );
        let bands: Vec<_> = t.iter().map(|t| t.band).collect();
        assert_eq!(
            bands,
            [
                Band::Columns,
                Band::Columns,
                Band::Rows,
                Band::Rows,
                Band::Columns,
                Band::Columns
            ]
        );
        assert_eq!(t[0].colour, t[5].colour, "a repeated A:A shares its colour");
        assert!(t[4].qualified && !t[0].qualified);
        assert_eq!((t[1].range.start.col, t[1].range.end.col), (1, 3));
        assert_eq!(t[1].range.end.row, MAX_ROW);
        assert_eq!((t[3].range.start.row, t[3].range.end.row), (2, 4));
        assert_eq!(t[3].range.end.col, MAX_COL);
        // Not references: a bare number, a column past XFD, a column-to-row mix, row 0.
        assert!(ref_tokens("=1+2").is_empty());
        assert!(ref_tokens("=SUM(AAAA:AAAA,ZZZ:ZZZ,A:1,0:0)").is_empty());
    }

    #[test]
    fn catches_paren_highlight_on_wrong_pair_string_parens_or_unmatched_brackets() {
        // Catches: the bold pair taken from a bracket in a string or quoted sheet name, the wrong nesting level, or an unmatched bracket bolded.
        let nested = "=IF(A1,SUM(B1:B2),0)";
        assert_eq!(paren_pair(nested, 11), Some((10, 16)), "just after (");
        assert_eq!(paren_pair(nested, 17), Some((10, 16)), "just after )");
        assert_eq!(paren_pair(nested, 10), Some((10, 16)), "just before (");
        assert_eq!(paren_pair(nested, 20), Some((3, 19)), "after the last )");
        assert_eq!(paren_pair(nested, 6), None, "no bracket beside the caret");
        let quoted = "=IF(A=\")\",'a)b'!A1,0)";
        assert_eq!(
            paren_pair(quoted, 4),
            Some((3, 20)),
            "quoted brackets skipped"
        );
        assert_eq!(paren_pair("=SUM(A1", 5), None, "unmatched (");
        assert_eq!(paren_pair("=SUM)A1", 5), None, "unmatched )");
        assert_eq!(paren_pair("(1+2)", 1), None, "plain text");
        assert_eq!(paren_pair("=)(", 2), None, "a ) before a ( does not pair");
        let t = ref_tokens(nested);
        let r = runs(nested, &t, paren_pair(nested, 11), 0, nested.len());
        let bold: Vec<_> = r
            .iter()
            .filter(|r| r.bold)
            .map(|r| (r.start, r.end))
            .collect();
        assert_eq!(bold, [(10, 11), (16, 17)]);
        assert_eq!(
            r.iter().map(|r| r.end - r.start).sum::<usize>(),
            nested.len()
        );
    }
}
