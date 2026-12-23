// SPDX-License-Identifier: MIT
//! Manual page breaks (`<rowBreaks>`, `<colBreaks>`) that follow inserted and deleted rows and columns.

use crate::edit::shift::{Axis, AxisShift, BandedShift};

/// The value of the attribute `name` of the first tag in `xml`.
fn attr_of<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let at = xml.find(&key)? + key.len();
    xml[at..].find('"').map(|n| &xml[at..at + n])
}

fn with_attr(tag: &str, name: &str, was: impl ToString, now: impl ToString) -> String {
    let pair = |v: String| format!(" {name}=\"{v}\"");
    tag.replacen(&pair(was.to_string()), &pair(now.to_string()), 1)
}

/// The break over line `line` after `shift`: it stays over the row it stood over, and goes with it.
fn moved(line: u32, shift: &AxisShift) -> Option<u32> {
    let n = shift.count.unsigned_abs();
    if line < shift.at {
        Some(line)
    } else if shift.count > 0 {
        Some(line + n)
    } else {
        (line >= shift.at + n).then(|| line - n)
    }
}

/// The element after whole rows (or columns) were inserted or deleted. `None` when no break is left.
pub(super) fn shift_breaks(xml: &str, axis: Axis, shifts: &[BandedShift]) -> Option<String> {
    let mut whole = shifts
        .iter()
        .filter(|b| b.band.is_none() && b.rect.is_none() && b.shift.axis == axis)
        .map(|b| &b.shift)
        .peekable();
    let (Some(_), Some(first)) = (whole.peek(), xml.find("<brk ")) else {
        return Some(xml.to_owned());
    };
    let whole: Vec<&AxisShift> = whole.collect();
    let mut kept: Vec<(u32, bool, String)> = Vec::new();
    let mut end = first;
    while let Some(at) = xml[end..].find("<brk ").map(|i| i + end) {
        let Some(close) = xml[at..].find("/>").map(|i| i + at + 2) else {
            return Some(xml.to_owned());
        };
        end = close;
        let tag = &xml[at..close];
        let Some(id) = attr_of(tag, "id").and_then(|v| v.parse::<u32>().ok()) else {
            continue;
        };
        // `id` rows are before the break, so it stands over the row with that index.
        let next = whole.iter().try_fold(id, |line, s| moved(line, s));
        if let Some(next) = next.filter(|n| *n > 0 && kept.iter().all(|(k, ..)| k != n)) {
            let manual = matches!(attr_of(tag, "man"), Some("1" | "true"));
            kept.push((next, manual, with_attr(tag, "id", id, next)));
        }
    }
    if kept.is_empty() {
        return None;
    }
    let mut head = xml[..first].to_owned();
    let manual = kept.iter().filter(|k| k.1).count();
    for (name, n) in [("count", kept.len()), ("manualBreakCount", manual)] {
        if let Some(was) = attr_of(&head, name).map(str::to_owned) {
            head = with_attr(&head, name, was, n);
        }
    }
    let tags: String = kept.into_iter().map(|(.., tag)| tag).collect();
    Some(format!("{head}{tags}{}", &xml[end..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_page_breaks_left_on_their_old_rows() {
        // Catches: a manual page break that stays at its old row number after rows were inserted or deleted, one kept over
        // a row that is gone, and counts Excel would call damage.
        let xml = r#"<rowBreaks count="3" manualBreakCount="3"><brk id="5" max="16383" man="1"/><brk id="20" max="16383" man="1"/><brk id="31" max="16383" man="1"/></rowBreaks>"#;
        let row = |at, count| BandedShift {
            shift: AxisShift {
                axis: Axis::Row,
                at,
                count,
            },
            band: None,
            rect: None,
        };
        let out = shift_breaks(xml, Axis::Row, &[row(5, 2), row(19, -5)]).expect("breaks");
        assert_eq!(
            out,
            r#"<rowBreaks count="2" manualBreakCount="2"><brk id="7" max="16383" man="1"/><brk id="28" max="16383" man="1"/></rowBreaks>"#
        );
        assert_eq!(
            shift_breaks(xml, Axis::Col, &[row(5, 2)]).as_deref(),
            Some(xml)
        );
        assert_eq!(shift_breaks(xml, Axis::Row, &[row(0, -40)]), None);
    }
}
