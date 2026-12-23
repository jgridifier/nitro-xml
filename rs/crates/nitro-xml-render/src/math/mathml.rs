// SPDX-License-Identifier: MIT
//! [`Expr`] to MathML Core, which the browser lays out: how an equation is painted in both formats.

use super::{FracKind, Node};

/// MathML for `expr`. `display` lays it out as a displayed equation (full-size fractions and limits under ∑), the way
/// an equation on its own line (`m:oMathPara`) shows in Office.
pub fn to_mathml(expr: &[Node], display: bool) -> String {
    let mut out = String::from(r#"<math xmlns="http://www.w3.org/1998/Math/MathML""#);
    if display {
        out.push_str(r#" displaystyle="true""#);
    }
    out.push('>');
    write_row(expr, &mut out);
    out.push_str("</math>");
    out
}

fn escape(c: char, out: &mut String) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        _ => out.push(c),
    }
}

fn escaped(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        escape(c, &mut out);
    }
    out
}

/// One `mrow` (left out when the content is a single element).
fn write_row(expr: &[Node], out: &mut String) {
    let mut inner = String::new();
    let mut count = 0;
    for node in expr {
        count += write_node(node, &mut inner);
    }
    if count == 1 {
        out.push_str(&inner);
    } else {
        out.push_str("<mrow>");
        out.push_str(&inner);
        out.push_str("</mrow>");
    }
}

/// Token elements for typed math: numbers as `mn`, each letter as an italic `mi`, the rest as `mo`. Returns how many
/// elements it wrote.
fn write_text(text: &str, normal: bool, out: &mut String) -> usize {
    if normal {
        out.push_str("<mtext>");
        out.push_str(&escaped(text));
        out.push_str("</mtext>");
        return 1;
    }
    let chars: Vec<char> = text.chars().collect();
    let mut count = 0;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_digit()
                    || (chars[i] == '.' && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit())))
            {
                i += 1;
            }
            out.push_str("<mn>");
            out.extend(&chars[start..i]);
            out.push_str("</mn>");
        } else if c.is_alphabetic() || matches!(c, '∞' | '∂' | '∇' | 'ℏ' | 'ℓ' | 'ℵ') {
            out.push_str("<mi>");
            escape(c, out);
            out.push_str("</mi>");
            i += 1;
        } else {
            out.push_str("<mo>");
            escape(c, out);
            out.push_str("</mo>");
            i += 1;
        }
        count += 1;
    }
    count
}

/// A spacing character for an accent typed as a combining one.
pub(super) fn accent_mark(chr: char) -> char {
    match chr {
        '\u{300}' => '`',
        '\u{301}' => '´',
        '\u{302}' => '^',
        '\u{303}' => '~',
        '\u{304}' | '\u{305}' => '‾',
        '\u{306}' => '˘',
        '\u{307}' => '˙',
        '\u{308}' => '¨',
        '\u{30A}' => '˚',
        '\u{30C}' => 'ˇ',
        '\u{20D6}' => '←',
        '\u{20D7}' => '→',
        '\u{20E1}' => '↔',
        other => other,
    }
}

fn wrap(tag: &str, attrs: &str, parts: &[&[Node]], out: &mut String) {
    out.push('<');
    out.push_str(tag);
    out.push_str(attrs);
    out.push('>');
    for part in parts {
        write_row(part, out);
    }
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
}

fn write_node(node: &Node, out: &mut String) -> usize {
    match node {
        Node::Text { text, normal } => return write_text(text, *normal, out),
        Node::Frac { kind, num, den } => match kind {
            FracKind::Bar => wrap("mfrac", "", &[num, den], out),
            FracKind::NoBar => wrap("mfrac", r#" linethickness="0""#, &[num, den], out),
            FracKind::Skewed => wrap("mfrac", r#" bevelled="true""#, &[num, den], out),
            FracKind::Linear => {
                out.push_str("<mrow>");
                write_row(num, out);
                out.push_str("<mo>/</mo>");
                write_row(den, out);
                out.push_str("</mrow>");
            }
        },
        Node::Script { base, sub, sup } => match (sub, sup) {
            (Some(b), Some(p)) => wrap("msubsup", "", &[base, b, p], out),
            (Some(b), None) => wrap("msub", "", &[base, b], out),
            (None, Some(p)) => wrap("msup", "", &[base, p], out),
            (None, None) => write_row(base, out),
        },
        Node::Rad { deg, body } => match deg {
            Some(d) => wrap("mroot", "", &[body, d], out),
            None => wrap("msqrt", "", &[body], out),
        },
        Node::Nary {
            chr,
            under_over,
            sub,
            sup,
            body,
        } => {
            out.push_str("<mrow>");
            let op = format!(r#"<mo largeop="true">{}</mo>"#, escaped(&chr.to_string()));
            let (both, low, high) = if *under_over {
                ("munderover", "munder", "mover")
            } else {
                ("msubsup", "msub", "msup")
            };
            match (sub, sup) {
                (Some(b), Some(p)) => {
                    out.push_str(&format!("<{both}>{op}"));
                    write_row(b, out);
                    write_row(p, out);
                    out.push_str(&format!("</{both}>"));
                }
                (Some(b), None) => {
                    out.push_str(&format!("<{low}>{op}"));
                    write_row(b, out);
                    out.push_str(&format!("</{low}>"));
                }
                (None, Some(p)) => {
                    out.push_str(&format!("<{high}>{op}"));
                    write_row(p, out);
                    out.push_str(&format!("</{high}>"));
                }
                (None, None) => out.push_str(&op),
            }
            write_row(body, out);
            out.push_str("</mrow>");
        }
        Node::Delim { open, close, items } => {
            out.push_str("<mrow>");
            if !open.is_empty() {
                out.push_str(&format!(r#"<mo fence="true">{}</mo>"#, escaped(open)));
            }
            for (k, item) in items.iter().enumerate() {
                if k > 0 {
                    out.push_str(r#"<mo fence="true">│</mo>"#);
                }
                write_row(item, out);
            }
            if !close.is_empty() {
                out.push_str(&format!(r#"<mo fence="true">{}</mo>"#, escaped(close)));
            }
            out.push_str("</mrow>");
        }
        Node::Matrix { rows } => {
            out.push_str("<mtable>");
            for row in rows {
                out.push_str("<mtr>");
                for cell in row {
                    out.push_str("<mtd>");
                    write_row(cell, out);
                    out.push_str("</mtd>");
                }
                out.push_str("</mtr>");
            }
            out.push_str("</mtable>");
        }
        Node::EqArray { rows } => {
            out.push_str(r#"<mtable columnalign="left">"#);
            for row in rows {
                out.push_str("<mtr><mtd>");
                // `&` marks the alignment point in Office; the browser aligns the rows left instead.
                let cleaned: Vec<Node> = row
                    .iter()
                    .map(|n| match n {
                        Node::Text {
                            text,
                            normal: false,
                        } => Node::Text {
                            text: text.replace('&', ""),
                            normal: false,
                        },
                        other => other.clone(),
                    })
                    .collect();
                write_row(&cleaned, out);
                out.push_str("</mtd></mtr>");
            }
            out.push_str("</mtable>");
        }
        Node::Accent { chr, body } => {
            out.push_str(r#"<mover accent="true">"#);
            write_row(body, out);
            out.push_str(&format!(
                "<mo>{}</mo></mover>",
                escaped(&accent_mark(*chr).to_string())
            ));
        }
        Node::Bar { top, body } => {
            let tag = if *top { "mover" } else { "munder" };
            let attr = if *top { "accent" } else { "accentunder" };
            out.push_str(&format!(r#"<{tag} {attr}="true">"#));
            write_row(body, out);
            out.push_str(&format!(r#"<mo stretchy="true">‾</mo></{tag}>"#));
        }
        Node::Func { name, body } => {
            out.push_str("<mrow>");
            write_func_name(name, out);
            out.push_str("<mo>\u{2061}</mo>");
            write_row(body, out);
            out.push_str("</mrow>");
        }
        Node::Limit { upper, base, lim } => {
            let tag = if *upper { "mover" } else { "munder" };
            out.push_str(&format!("<{tag}>"));
            write_func_name(base, out);
            write_row(lim, out);
            out.push_str(&format!("</{tag}>"));
        }
        Node::BorderBox { body } => wrap("menclose", r#" notation="box""#, &[body], out),
        Node::GroupChr { chr, top, body } => {
            let tag = if *top { "mover" } else { "munder" };
            out.push_str(&format!("<{tag}>"));
            write_row(body, out);
            out.push_str(&format!(
                r#"<mo stretchy="true">{}</mo></{tag}>"#,
                escaped(&chr.to_string())
            ));
        }
    }
    1
}

/// A function name upright, as one `mi` (sin, lim), whatever structure is around it.
fn write_func_name(name: &[Node], out: &mut String) {
    if let [Node::Text {
        text,
        normal: false,
    }] = name
    {
        if text.chars().all(char::is_alphabetic) && text.chars().count() > 1 {
            out.push_str("<mi>");
            out.push_str(&escaped(text));
            out.push_str("</mi>");
            return;
        }
    }
    if let [Node::Limit { upper, base, lim }] = name {
        let tag = if *upper { "mover" } else { "munder" };
        out.push_str(&format!("<{tag}>"));
        write_func_name(base, out);
        write_row(lim, out);
        out.push_str(&format!("</{tag}>"));
        return;
    }
    write_row(name, out);
}
