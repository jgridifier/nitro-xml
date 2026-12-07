// SPDX-License-Identifier: MIT
//! Patch recalculated cached values into a worksheet part no edit rewrote (#1077).
//!
//! A formula on an untouched sheet can read a cell edited on another sheet. The session
//! recalculates it, but the part is carried byte for byte, so its `<v>` would stay stale for any
//! reader that does not calculate. Only the `<v>` (and `t=`) of the cells whose value changed are
//! rewritten; every other byte of the part stays. Anything the patch cannot do with certainty
//! (a cell missing from the part, an inline string, a spill that changed shape) reports
//! [`Patched::Unpatchable`] and the caller renders the sheet from the model instead.

use std::collections::{BTreeSet, HashMap};

use crate::address::{format_address, format_range, parse_address};
use crate::model::{ActiveWorksheet, CellAddress, CellRange, DumpCell, DumpCellValue};
use crate::number_format::js_number_string;

use super::sheet_data::{spill_extents, stored_error, Spills, MAX_CELL_TEXT};
use super::xml_out::{encode_escapes, escape_text};

pub(super) enum Patched {
    /// Every changed cell already holds its value in the part.
    Same,
    Xml(String),
    Unpatchable,
}

pub(super) fn patch_cached_values(
    xml: &str,
    sheet: &ActiveWorksheet,
    wanted: &BTreeSet<(u32, u32)>,
) -> Patched {
    let cells: HashMap<(u32, u32), &DumpCell> = sheet
        .cells
        .iter()
        .filter(|c| wanted.contains(&(c.row, c.col)))
        .map(|c| ((c.row, c.col), c))
        .collect();
    if cells.is_empty() {
        return Patched::Same;
    }
    let spills = spill_extents(sheet);
    let Some(start) = xml.find("<sheetData") else {
        return Patched::Unpatchable;
    };
    let Some(end) = xml.rfind("</sheetData>") else {
        return Patched::Unpatchable;
    };
    let mut out = String::new();
    let mut copied = 0;
    let mut at = start;
    let mut left = cells.len();
    while left > 0 {
        let Some(found) = xml[at..end].find("<c") else {
            break;
        };
        let pos = at + found;
        at = pos + 2;
        if !matches!(xml.as_bytes().get(pos + 2), Some(b' ' | b'>' | b'/')) {
            continue;
        }
        let Some(open_end) = tag_end(xml, pos) else {
            return Patched::Unpatchable;
        };
        let open = &xml[pos..open_end];
        let Some(addr) = attr(open, "r").and_then(parse_address) else {
            return Patched::Unpatchable;
        };
        let Some(cell) = cells.get(&(addr.row, addr.col)) else {
            at = open_end;
            continue;
        };
        let (inner, elem_end) = if open.ends_with("/>") {
            ("", open_end)
        } else {
            let Some(close) = xml[open_end..end].find("</c>") else {
                return Patched::Unpatchable;
            };
            (&xml[open_end..open_end + close], open_end + close + 4)
        };
        left -= 1;
        at = elem_end;
        match patch_cell(open, inner, cell, &spills) {
            Some(None) => {}
            Some(Some(new)) => {
                out.push_str(&xml[copied..pos]);
                out.push_str(&new);
                copied = elem_end;
            }
            None => return Patched::Unpatchable,
        }
    }
    if left > 0 {
        return Patched::Unpatchable;
    }
    if copied == 0 {
        return Patched::Same;
    }
    out.push_str(&xml[copied..]);
    Patched::Xml(out)
}

/// `None`: cannot patch. `Some(None)`: the cell already holds the value.
fn patch_cell(open: &str, inner: &str, cell: &DumpCell, spills: &Spills) -> Option<Option<String>> {
    // `<f>` is the first child; `<v>` follows it.
    let lead = inner.len() - inner.trim_start().len();
    let mut f_end = 0;
    if element_at(inner, lead, "f") {
        let f_open_end = tag_end(inner, lead)?;
        let f_open = &inner[lead..f_open_end];
        f_end = if f_open.ends_with("/>") {
            f_open_end
        } else {
            f_open_end + inner[f_open_end..].find("</f>")? + 4
        };
        if attr(f_open, "t") == Some("array") && !array_ref_holds(f_open, cell, spills) {
            return None;
        }
    } else if cell.formula.is_some() {
        return None;
    }
    let rest = &inner[f_end..];
    let rest_lead = rest.len() - rest.trim_start().len();
    let (v_range, old_v) = if element_at(rest, rest_lead, "v") {
        let v_open_end = tag_end(rest, rest_lead)?;
        if rest[rest_lead..v_open_end].ends_with("/>") {
            (Some((rest_lead, v_open_end)), None)
        } else {
            let close = rest[v_open_end..].find("</v>")?;
            (
                Some((rest_lead, v_open_end + close + 4)),
                Some(&rest[v_open_end..v_open_end + close]),
            )
        }
    } else {
        (None, None)
    };
    let after_v = v_range.map_or(rest, |(_, e)| &rest[e..]);
    let before_v = v_range.map_or("", |(s, _)| &rest[..s]);
    if after_v.contains("<is") || before_v.contains("<is") {
        return None;
    }
    let old_t = attr(open, "t");
    if holds(old_t, old_v, &cell.value) {
        return Some(None);
    }
    let (new_t, new_v) = cached(cell);
    let v_xml = new_v.map(|v| format!("<v>{v}</v>")).unwrap_or_default();
    let new_inner = match v_range {
        Some((s, e)) => format!("{}{}{}{}", &inner[..f_end], &rest[..s], v_xml, &rest[e..]),
        None => format!("{}{}{}", &inner[..f_end], v_xml, rest),
    };
    let head = open.strip_suffix("/>").or_else(|| open.strip_suffix('>'))?;
    let head = without_attr(head, "t");
    let t_attr = new_t.map(|t| format!(" t=\"{t}\"")).unwrap_or_default();
    Some(Some(format!("{head}{t_attr}>{new_inner}</c>")))
}

/// The cached value as the cell XML writer would store it: the `t=` type and the `<v>` text.
fn cached(cell: &DumpCell) -> (Option<&'static str>, Option<String>) {
    match &cell.value {
        DumpCellValue::Number(n) if n.is_finite() => (None, Some(js_number_string(*n))),
        DumpCellValue::Number(_) => (Some("e"), Some("#NUM!".into())),
        DumpCellValue::NumberRaw(raw) => (None, Some(raw.to_string())),
        DumpCellValue::Bool(b) => (Some("b"), Some(if *b { "1" } else { "0" }.into())),
        DumpCellValue::String(text) => {
            let text: String = text.chars().take(MAX_CELL_TEXT).collect();
            (Some("str"), Some(escape_text(&encode_escapes(&text))))
        }
        DumpCellValue::Error(code) => (Some("e"), Some(stored_error(code).to_owned())),
        DumpCellValue::Null => (None, None),
    }
}

/// Whether the part's cached value already means `value`.
fn holds(t: Option<&str>, v: Option<&str>, value: &DumpCellValue) -> bool {
    let number = |s: &str| s.trim().parse::<f64>().ok();
    match value {
        DumpCellValue::Null => v.is_none_or(str::is_empty) && t != Some("str"),
        DumpCellValue::Number(n) if n.is_finite() => {
            matches!(t, None | Some("n")) && v.and_then(number) == Some(*n)
        }
        DumpCellValue::Number(_) => t == Some("e") && v == Some("#NUM!"),
        DumpCellValue::NumberRaw(raw) => {
            matches!(t, None | Some("n"))
                && v.is_some_and(|v| {
                    v == &**raw || number(v).zip(number(raw)).is_some_and(|(a, b)| a == b)
                })
        }
        DumpCellValue::Bool(b) => t == Some("b") && v == Some(if *b { "1" } else { "0" }),
        DumpCellValue::String(text) => {
            t == Some("str")
                && v.is_some_and(|v| {
                    unescape(v) == encode_escapes(text) || v == escape_text(&encode_escapes(text))
                })
        }
        DumpCellValue::Error(code) => t == Some("e") && v == Some(stored_error(code)),
    }
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// An array formula's `ref` must still be the extent the model spills to, or the part's shape is
/// stale and the sheet is rendered instead.
fn array_ref_holds(f_open: &str, cell: &DumpCell, spills: &Spills) -> bool {
    let Some(reference) = attr(f_open, "ref") else {
        return false;
    };
    let here = CellAddress {
        row: cell.row,
        col: cell.col,
    };
    let expected = if let Some(range) = cell.array_range() {
        if range.start == range.end {
            format_address(&range.start)
        } else {
            format_range(range)
        }
    } else if let Some(corner) = spills.get(&(cell.row, cell.col)) {
        format_range(&CellRange {
            start: here,
            end: *corner,
        })
    } else {
        format_address(&here)
    };
    reference == expected
}

/// `<name` at `at`, followed by a space, `>` or `/`.
fn element_at(text: &str, at: usize, name: &str) -> bool {
    let bytes = text.as_bytes();
    text[at..].starts_with('<')
        && text[at + 1..].starts_with(name)
        && matches!(bytes.get(at + 1 + name.len()), Some(b' ' | b'>' | b'/'))
}

/// End (exclusive) of the start tag at `lt`, quote-aware.
fn tag_end(text: &str, lt: usize) -> Option<usize> {
    let mut quote = None;
    for (i, b) in text.as_bytes().iter().enumerate().skip(lt) {
        match (quote, b) {
            (Some(q), b) if *b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(*b),
            (None, b'>') => return Some(i + 1),
            _ => {}
        }
    }
    None
}

/// Value of ` name="..."` in a start tag.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let from = tag.find(&key)? + key.len();
    let len = tag[from..].find('"')?;
    Some(&tag[from..from + len])
}

fn without_attr(tag: &str, name: &str) -> String {
    let key = format!(" {name}=\"");
    let Some(start) = tag.find(&key) else {
        return tag.to_owned();
    };
    let value = start + key.len();
    match tag[value..].find('"') {
        Some(len) => format!("{}{}", &tag[..start], &tag[value + len + 1..]),
        None => tag.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patched(xml: &str, value: DumpCellValue) -> Patched {
        let mut sheet = crate::edit::structure::empty_worksheet("S".into(), 1);
        let mut cell = DumpCell::plain(0, 0, value);
        cell.formula = Some("Other!A1".into());
        sheet.cells.push(cell);
        patch_cached_values(xml, &sheet, &BTreeSet::from([(0, 0)]))
    }

    fn xml(cell: &str) -> String {
        format!("<worksheet><sheetData><row r=\"1\">{cell}</row></sheetData></worksheet>")
    }

    #[test]
    fn catches_a_value_that_appears_or_vanishes_leaving_a_stale_v_or_t() {
        // Catches: a formula result that becomes empty keeping its old `<v>`/`t=`, or one that gains a value getting no `<v>`.
        let gone = patched(
            &xml("<c r=\"A1\" s=\"2\" t=\"str\"><f>Other!A1</f><v>old</v></c>"),
            DumpCellValue::Null,
        );
        let Patched::Xml(gone) = gone else { panic!() };
        assert_eq!(gone, xml("<c r=\"A1\" s=\"2\"><f>Other!A1</f></c>"));
        let came = patched(
            &xml("<c r=\"A1\"><f>Other!A1</f></c>"),
            DumpCellValue::Number(2.5),
        );
        let Patched::Xml(came) = came else { panic!() };
        assert_eq!(came, xml("<c r=\"A1\"><f>Other!A1</f><v>2.5</v></c>"));
        // A part that lacks the cell cannot be patched: the caller renders the sheet.
        assert!(matches!(
            patched(&xml("<c r=\"B1\"/>"), DumpCellValue::Number(1.0)),
            Patched::Unpatchable
        ));
    }
}
