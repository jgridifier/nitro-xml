// SPDX-License-Identifier: MIT
//! Formula entry helpers that read the text being typed: the cell references Excel colours
//! (one colour per distinct reference, cycling through its palette) and the closing parentheses
//! Excel adds when the formula is committed.

use crate::address::parse_address;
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
        let (Some(a), Some(z)) = (
            parse_address(first),
            second.map_or_else(|| parse_address(first), parse_address),
        ) else {
            continue;
        };
        let range = CellRange {
            start: CellAddress {
                row: a.row.min(z.row),
                col: a.col.min(z.col),
            },
            end: CellAddress {
                row: a.row.max(z.row),
                col: a.col.max(z.col),
            },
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
        });
    }
    out
}

/// `text[lo..hi]` cut into runs at the reference boundaries: `(start, end, colour)`, colour
/// `None` for text outside a reference.
pub fn runs(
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
        let before = runs(text, &t, 0, 7);
        let after = runs(text, &t, 7, text.len());
        assert_eq!(
            before,
            vec![(0, 5, None), (5, 7, Some(0))],
            "text before the caret"
        );
        assert_eq!(after, vec![(7, 10, Some(0)), (10, 11, None)]);
    }
}
