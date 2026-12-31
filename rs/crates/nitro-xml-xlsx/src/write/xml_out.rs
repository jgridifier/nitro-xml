// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/write/xml-out.ts; changes listed in PROVENANCE.md.
//! SpreadsheetML text escapes and element helpers.

pub const XML_HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

/// Characters XML 1.0 cannot carry (`xml-out.ts` `CONTROL`, without CR).
fn is_xml_invalid(ch: char) -> bool {
    let u = ch as u32;
    u <= 0x08 || u == 0x0B || u == 0x0C || (0x0E..=0x1F).contains(&u) || u == 0xFFFE || u == 0xFFFF
}

fn is_control_or_cr(ch: char) -> bool {
    ch == '\r' || is_xml_invalid(ch)
}

fn looks_like_hex_escape(rest: &[char]) -> bool {
    rest.len() >= 6
        && (rest[0] == 'x' || rest[0] == 'X')
        && rest[1..5].iter().all(|c| c.is_ascii_hexdigit())
        && rest[5] == '_'
}

fn needs_escape(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for (i, ch) in chars.iter().copied().enumerate() {
        if is_control_or_cr(ch) {
            return true;
        }
        if ch == '_' && looks_like_hex_escape(&chars[i + 1..]) {
            return true;
        }
    }
    false
}

/// Encodes control characters (and `\r`) as `_xHHHH_`, and escapes a leading underscore of `_xHHHH_`.
pub fn encode_escapes(text: &str) -> String {
    if !needs_escape(text) {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if is_control_or_cr(ch) {
            out.push_str(&format!("_x{ch:04X}_", ch = ch as u32));
            i += 1;
            continue;
        }
        if ch == '_' && looks_like_hex_escape(&chars[i + 1..]) {
            out.push_str("_x005F_");
            i += 1;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

/// Escapes element text; characters XML cannot carry are dropped.
pub fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    push_escaped_text(&mut out, text);
    out
}

/// [`escape_text`] onto the end of `out`.
pub fn push_escaped_text(out: &mut String, text: &str) {
    // Most text has nothing to escape. U+FFFE and U+FFFF start with 0xEF.
    let plain = |b: &u8| *b >= 0x20 && !matches!(b, b'&' | b'<' | b'>' | 0xEF);
    if text.as_bytes().iter().all(plain) {
        out.push_str(text);
        return;
    }
    for ch in text.chars() {
        if is_xml_invalid(ch) {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
}

/// Escapes an attribute value, including newlines and tabs.
pub fn escape_attr(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if is_xml_invalid(ch) {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#9;"),
            _ => out.push(ch),
        }
    }
    out
}

/// A whole number in decimal onto the end of `out`.
pub fn push_integer(out: &mut String, mut n: u64) {
    let mut digits = [0u8; 20];
    let mut at = digits.len();
    loop {
        at -= 1;
        digits[at] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.extend(digits[at..].iter().map(|d| char::from(*d)));
}

/// A finite number as [`js_number_string`](crate::number_format::js_number_string) writes it, onto the end of `out`.
pub fn push_number(out: &mut String, n: f64) {
    // Whole numbers below this are written digit by digit whichever way they are formatted.
    const WHOLE: f64 = 1e15;
    if n.fract() == 0.0 && n.abs() < WHOLE && (n != 0.0 || n.is_sign_positive()) {
        if n < 0.0 {
            out.push('-');
        }
        push_integer(out, n.abs() as u64);
    } else if n.fract() == 0.0 {
        out.push_str(&crate::number_format::js_number_string(n));
    } else {
        out.push_str(ryu::Buffer::new().format_finite(n));
    }
}

/// A number as SpreadsheetML writes it (`String(n)` in JS, `-0` → `0`).
pub fn num(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    crate::number_format::js_number_string(value)
}

pub fn attr_str(name: &str, value: Option<&str>) -> String {
    match value {
        Some(v) => format!(" {name}=\"{}\"", escape_attr(v)),
        None => String::new(),
    }
}

pub fn attr_f64(name: &str, value: Option<f64>) -> String {
    match value {
        Some(v) => format!(" {name}=\"{}\"", num(v)),
        None => String::new(),
    }
}

pub fn attr_u32(name: &str, value: Option<u32>) -> String {
    match value {
        Some(v) => format!(" {name}=\"{v}\""),
        None => String::new(),
    }
}

/// `None` omits the attribute; `Some(false)` writes `0`.
pub fn attr_bool(name: &str, value: Option<bool>) -> String {
    match value {
        Some(true) => format!(" {name}=\"1\""),
        Some(false) => format!(" {name}=\"0\""),
        None => String::new(),
    }
}

/// An element; self-closing when `content` is empty.
pub fn el(name: &str, attrs: &str, content: &str) -> String {
    if content.is_empty() {
        format!("<{name}{attrs}/>")
    } else {
        format!("<{name}{attrs}>{content}</{name}>")
    }
}

/// `<t>` text with `xml:space="preserve"` when whitespace would otherwise be trimmed.
pub fn t_element(text: &str) -> String {
    let encoded = escape_text(&encode_escapes(text));
    let preserve = text.chars().next().is_some_and(char::is_whitespace)
        || text.chars().next_back().is_some_and(char::is_whitespace)
        || text.contains('\n')
        || text.contains('\t');
    if preserve {
        format!("<t xml:space=\"preserve\">{encoded}</t>")
    } else {
        format!("<t>{encoded}</t>")
    }
}

/// `xl/workbook.xml` → `worksheets/sheet1.xml` style relative target (upstream `relativeTarget`).
pub fn relative_target(from_part: &str, to_part: &str) -> String {
    let from_parts: Vec<&str> = from_part.split('/').collect();
    let from = if from_parts.len() > 1 {
        &from_parts[..from_parts.len() - 1]
    } else {
        &[]
    };
    let to: Vec<&str> = to_part.split('/').collect();
    let mut common = 0;
    while common < from.len() && common + 1 < to.len() && from[common] == to[common] {
        common += 1;
    }
    let mut parts = vec![".."; from.len() - common];
    parts.extend(to[common..].iter().copied());
    parts.join("/")
}

#[cfg(test)]
mod escape_tests {
    use super::{encode_escapes, escape_text, push_number};
    use crate::xml_util::decode_escapes;

    #[test]
    fn a_carriage_return_survives_encode_then_decode() {
        // Catches: `_x000D` written without its closing underscore, so a cell's "\r\n" reads
        // back (here and in Excel) as the literal text "_x000D" followed by a line feed.
        let text = "line one\r\nline two";
        assert_eq!(encode_escapes(text), "line one_x000D_\nline two");
        assert_eq!(decode_escapes(&encode_escapes(text)), text);
        // Negative control: plain text passes through untouched.
        assert_eq!(encode_escapes("plain_text"), "plain_text");
    }

    #[test]
    fn numbers_are_written_as_they_always_were() {
        // Catches: the short way for whole numbers changing how some number is stored in a saved cell.
        for n in [
            0.0,
            -0.0,
            1.0,
            -1.0,
            45_438.0,
            1511.68,
            -0.1,
            1e-7,
            1.5e-9,
            999_999_999_999_999.0,
            1e15,
            1e16,
            -1e20,
            1e21,
            1.7e308,
            f64::MIN_POSITIVE,
            0.1 + 0.2,
            1_048_576.5,
        ] {
            let mut out = String::new();
            push_number(&mut out, n);
            assert_eq!(out, crate::number_format::js_number_string(n));
        }
    }

    #[test]
    fn text_with_nothing_to_escape_takes_the_short_way_and_the_rest_does_not() {
        // Catches: a character XML cannot carry slipping through into a part (Excel refuses the file).
        assert_eq!(escape_text("a & b < c > d"), "a &amp; b &lt; c &gt; d");
        assert_eq!(escape_text("x\u{1}y\u{ffff}z\u{fffd}é\n"), "xyz\u{fffd}é\n");
        assert_eq!(escape_text("plain é 日本"), "plain é 日本");
    }
}
