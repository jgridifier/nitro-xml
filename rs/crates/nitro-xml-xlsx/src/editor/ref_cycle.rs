// SPDX-License-Identifier: MIT
//! F4 while a formula is edited: cycle the cell reference under or just before the caret through
//! Excel's four states, `A1` -> `$A$1` -> `A$1` -> `$A1` -> `A1`. A range moves both ends together (the
//! state comes from its first cell), a whole column or row (`A:A`, `1:1`) toggles between relative and
//! absolute, and a selected span cycles every reference it touches to one state.

use super::formula_refs::{ref_tokens, Band, RefToken};

/// The buffer after a cycle: the new text and the caret / selection ends in it (UTF-8 byte offsets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cycled {
    pub text: String,
    pub anchor: usize,
    pub focus: usize,
}

/// Which parts of a cell reference are absolute, as `(column, row)`.
type Pins = (bool, bool);

/// `$?LETTERS$?DIGITS`, split into its pieces.
fn split_cell(part: &str) -> Option<(Pins, &str, &str)> {
    let (col_abs, rest) = match part.strip_prefix('$') {
        Some(r) => (true, r),
        None => (false, part),
    };
    let letters = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
    let (col, rest) = rest.split_at(letters);
    let (row_abs, row) = match rest.strip_prefix('$') {
        Some(r) => (true, r),
        None => (false, rest),
    };
    (!col.is_empty() && !row.is_empty()).then_some(((col_abs, row_abs), col, row))
}

/// Excel's order: relative, both absolute, row absolute, column absolute, relative again.
fn next_pins((col, row): Pins) -> Pins {
    match (col, row) {
        (false, false) => (true, true),
        (true, true) => (false, true),
        (false, true) => (true, false),
        (true, false) => (false, false),
    }
}

/// The address part of a reference token (the text after any `Sheet!` qualifier), as an offset.
fn address_start(token: &str) -> usize {
    token.rfind('!').map_or(0, |bang| bang + 1)
}

/// The state a token is in now: the pins of its first cell, or the `$` of a whole column or row.
fn pins_of(token: &RefToken, text: &str) -> Option<Pins> {
    let full = &text[token.start..token.end];
    let address = &full[address_start(full)..];
    let first = address.split(':').next()?;
    match token.band {
        Band::Cells => split_cell(first).map(|(pins, _, _)| pins),
        Band::Columns | Band::Rows => {
            let on = first.starts_with('$');
            Some((on, on))
        }
    }
}

/// `address` with every part set to `pins`.
fn with_pins(address: &str, band: Band, pins: Pins) -> Option<String> {
    let mut out = Vec::new();
    for part in address.split(':') {
        out.push(match band {
            Band::Cells => {
                let (_, col, row) = split_cell(part)?;
                format!(
                    "{}{col}{}{row}",
                    if pins.0 { "$" } else { "" },
                    if pins.1 { "$" } else { "" }
                )
            }
            Band::Columns | Band::Rows => {
                let bare = part.strip_prefix('$').unwrap_or(part);
                format!("{}{bare}", if pins.0 { "$" } else { "" })
            }
        });
    }
    Some(out.join(":"))
}

/// The tokens F4 acts on: those a selection touches, or the one under the caret (a caret at the end of
/// a reference counts as on it, as does one at its start).
fn targets(tokens: &[RefToken], lo: usize, hi: usize) -> Vec<&RefToken> {
    if lo != hi {
        return tokens
            .iter()
            .filter(|t| t.start < hi && t.end > lo)
            .collect();
    }
    tokens
        .iter()
        .find(|t| t.start < lo && lo <= t.end)
        .or_else(|| tokens.iter().find(|t| t.start == lo))
        .into_iter()
        .collect()
}

/// Cycle the references at the caret or selection (`anchor`, `focus`) of `text`. `None` when `text` is not a
/// formula or no reference is under the caret or selected: F4 then changes nothing. A caret ends up after the
/// reference it cycled; a selection grows or shrinks to still cover the cycled text.
pub fn cycle_references(text: &str, anchor: usize, focus: usize) -> Option<Cycled> {
    if !text.starts_with('=') || anchor > text.len() || focus > text.len() {
        return None;
    }
    let (lo, hi) = (anchor.min(focus), anchor.max(focus));
    let tokens = ref_tokens(text);
    let hit = targets(&tokens, lo, hi);
    let next = next_pins(pins_of(hit.first()?, text)?);
    let mut out = String::with_capacity(text.len() + 8);
    let mut at = 0;
    // Where `lo` and `hi` land once earlier tokens have grown, and the first / last cycled token's new span.
    let (mut new_lo, mut new_hi) = (lo, hi);
    let mut last_end = 0;
    for (i, token) in hit.iter().enumerate() {
        let full = &text[token.start..token.end];
        let split = address_start(full);
        let address = with_pins(&full[split..], token.band, next)?;
        out.push_str(&text[at..token.start]);
        let new_start = out.len();
        out.push_str(&full[..split]);
        out.push_str(&address);
        last_end = out.len();
        at = token.end;
        let grown = (out.len() - new_start) as isize - full.len() as isize;
        if i == 0 {
            new_lo = lo.min(token.start);
        }
        if token.end <= hi {
            new_hi = (new_hi as isize + grown) as usize;
        }
    }
    out.push_str(&text[at..]);
    // A selection that ended inside the last token, or a caret, ends at that token's new end.
    if lo == hi || hi < hit.last()?.end {
        new_hi = last_end;
    }
    if lo == hi {
        new_lo = new_hi;
    }
    let (a, f) = if anchor <= focus {
        (new_lo, new_hi)
    } else {
        (new_hi, new_lo)
    };
    Some(Cycled {
        text: out,
        anchor: a,
        focus: f,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One F4 with a collapsed caret at `caret`.
    fn f4(text: &str, caret: usize) -> Option<(String, usize)> {
        cycle_references(text, caret, caret).map(|c| {
            assert_eq!(c.anchor, c.focus, "a caret stays a caret");
            (c.text, c.focus)
        })
    }

    #[test]
    fn catches_the_four_states_not_cycling_in_excels_order() {
        // Catches: F4 going A1 -> $A$1 -> $A1 -> A$1 (the wrong middle order), or never returning to A1.
        let mut text = "=A1+1".to_owned();
        let mut caret = 3;
        for want in ["=$A$1+1", "=A$1+1", "=$A1+1", "=A1+1"] {
            (text, caret) = f4(&text, caret).expect("a reference under the caret");
            assert_eq!(text, want);
            assert_eq!(
                caret,
                want.find('+').unwrap(),
                "the caret stays after the reference"
            );
        }
    }

    #[test]
    fn catches_the_caret_position_picking_the_wrong_reference_or_none() {
        // Catches: F4 ignoring a caret inside, right after or right before a reference, or hitting the neighbour.
        let text = "=A1+B2";
        assert_eq!(f4(text, 2).unwrap().0, "=$A$1+B2", "inside A1");
        assert_eq!(
            f4(text, 3).unwrap().0,
            "=$A$1+B2",
            "just after A1, before the +"
        );
        assert_eq!(f4(text, 1).unwrap().0, "=$A$1+B2", "just before A1");
        assert_eq!(
            f4(text, 6).unwrap().0,
            "=A1+$B$2",
            "after the last reference"
        );
        assert_eq!(f4(text, 4).unwrap().0, "=A1+$B$2", "just before B2");
        assert_eq!(
            f4("=SUM(A1,", 8),
            None,
            "nothing at the caret after a comma"
        );
        assert_eq!(f4("=SUM(A1)", 8), None, "a caret past the closing paren");
    }

    #[test]
    fn catches_a_range_cycling_one_end_only_or_each_end_alone() {
        // Catches: A1:B2 turning into $A$1:B2, or the ends drifting apart because each was cycled on its own.
        let text = "=SUM(A1:B2)";
        let mut t = text.to_owned();
        for want in [
            "=SUM($A$1:$B$2)",
            "=SUM(A$1:B$2)",
            "=SUM($A1:$B2)",
            "=SUM(A1:B2)",
        ] {
            t = f4(&t, 8).unwrap().0;
            assert_eq!(t, want);
        }
        // The state comes from the first cell, so a mixed range is evened out.
        assert_eq!(f4("=SUM(A1:$B$2)", 8).unwrap().0, "=SUM($A$1:$B$2)");
        assert_eq!(f4("=SUM($A$1:B2)", 8).unwrap().0, "=SUM(A$1:B$2)");
    }

    #[test]
    fn catches_a_sheet_prefix_being_lost_or_cycled_as_a_reference() {
        // Catches: Sheet2!A1 losing its qualifier, a quoted name's text read as a cell, or 'a!b'!A1 split at the wrong "!".
        assert_eq!(f4("=Sheet2!A1", 10).unwrap().0, "=Sheet2!$A$1");
        assert_eq!(
            f4("='My Sheet'!A1:B2+1", 3).unwrap().0,
            "='My Sheet'!$A$1:$B$2+1"
        );
        assert_eq!(f4("='a!b'!C3", 9).unwrap().0, "='a!b'!$C$3");
        assert_eq!(
            f4("='A1'!B2", 8).unwrap().0,
            "='A1'!$B$2",
            "a sheet called A1 is not the cell"
        );
        assert_eq!(f4("=\"A1\"&B2", 4), None, "A1 in a string is text");
    }

    #[test]
    fn catches_whole_columns_and_rows_taking_the_four_cell_states() {
        // Catches: A:A growing a row's $ or 1:1 cycling through four states; they only toggle absolute.
        assert_eq!(f4("=SUM(A:A)", 6).unwrap().0, "=SUM($A:$A)");
        assert_eq!(f4("=SUM($A:$A)", 7).unwrap().0, "=SUM(A:A)");
        assert_eq!(f4("=SUM(B:D)", 7).unwrap().0, "=SUM($B:$D)");
        assert_eq!(f4("=SUM(1:1)", 6).unwrap().0, "=SUM($1:$1)");
        assert_eq!(f4("=SUM($2:$4)", 7).unwrap().0, "=SUM(2:4)");
        assert_eq!(f4("=SUM(Sheet2!A:A)", 15).unwrap().0, "=SUM(Sheet2!$A:$A)");
    }

    #[test]
    fn catches_plain_text_and_function_names_being_treated_as_references() {
        // Catches: F4 rewriting text that is not a formula, or LOG10( as if it were the cell LOG10.
        assert_eq!(cycle_references("A1", 2, 2), None, "not a formula");
        assert_eq!(f4("=LOG10(2)", 6), None);
        assert_eq!(f4("=1+2", 4), None);
    }

    #[test]
    fn catches_a_selection_cycling_only_part_of_it_or_losing_the_selection() {
        // Catches: a selected span cycling one reference only, each to its own state, or collapsing the selection.
        let text = "=A1+B2+C3";
        let c = cycle_references(text, 1, 6).unwrap();
        assert_eq!(c.text, "=$A$1+$B$2+C3", "A1 and B2 are inside, C3 is not");
        assert_eq!(
            (c.anchor, c.focus),
            (1, 10),
            "still selects what it selected, longer"
        );
        // The first reference decides: a mixed selection goes to one state.
        let c = cycle_references("=$A$1+B2", 1, 8).unwrap();
        assert_eq!(c.text, "=A$1+B$2");
        // A backwards selection keeps its direction.
        let c = cycle_references(text, 6, 1).unwrap();
        assert_eq!((c.anchor, c.focus), (10, 1));
        // A selection that touches no reference changes nothing.
        assert_eq!(cycle_references("=A1+2+B2", 3, 6), None);
    }
}
