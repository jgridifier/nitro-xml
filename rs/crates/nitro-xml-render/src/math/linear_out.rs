// SPDX-License-Identifier: MIT
//! [`Expr`] to linear text, as Office's "Linear" view shows an equation: the text to edit it as. [`super::parse_linear`]
//! builds the text back into the same equation.

use super::{is_nary, nary_under_over, FracKind, Node};

/// The linear text for `expr`.
pub fn to_linear(expr: &[Node]) -> String {
    let mut out = String::new();
    write_expr(expr, &mut out);
    out
}

/// Characters the parser reads as structure; in text they are written with a `\` so they stay as typed.
fn special(c: char) -> bool {
    matches!(
        c,
        '/' | '¦'
            | '∕'
            | '⊘'
            | '^'
            | '_'
            | '┬'
            | '┴'
            | '√'
            | '∛'
            | '∜'
            | '■'
            | '█'
            | '▒'
            | '▭'
            | '⏟'
            | '⏞'
            | '⏜'
            | '⏝'
            | '"'
            | '\\'
            | '│'
            | '&'
            | '@'
            | '〖'
            | '〗'
            | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '⟨'
            | '⟩'
            | '〈'
            | '〉'
            | '⌊'
            | '⌋'
            | '⌈'
            | '⌉'
            | '|'
            | '‖'
            | '\u{2061}'
    ) || is_nary(c)
        || matches!(c as u32, 0x300..=0x36F | 0x20D0..=0x20FF)
}

fn write_text(text: &str, out: &mut String) {
    for c in text.chars() {
        if special(c) {
            out.push('\\');
        }
        out.push(c);
    }
}

fn is_word(text: &str) -> bool {
    !text.is_empty()
        && text.chars().all(|c| {
            c.is_alphanumeric() || c == '.' || matches!(c, '∞' | '∂' | '∇' | 'ℏ' | 'ℓ' | 'ℵ')
        })
        && !super::FUNCTIONS.contains(&text)
        && !text.starts_with('.')
}

fn write_expr(expr: &[Node], out: &mut String) {
    for node in expr {
        let mut piece = String::new();
        write_node(node, &mut piece);
        join(out, &piece);
    }
}

/// Append `piece`, with a space where a word would otherwise run into the word before it (`π r^2`, not `πr^2`).
fn join(out: &mut String, piece: &str) {
    let ends_word = out.chars().last().is_some_and(char::is_alphanumeric);
    if ends_word && piece.chars().next().is_some_and(char::is_alphanumeric) {
        out.push(' ');
    }
    out.push_str(piece);
}

/// An argument that drops its outer parentheses when read back: bare when it is one word, else in `(…)`.
fn write_arg(expr: &[Node], out: &mut String) {
    match expr {
        [Node::Text {
            text,
            normal: false,
        }] if is_word(text) => out.push_str(text),
        _ => {
            out.push('(');
            write_expr(expr, out);
            out.push(')');
        }
    }
}

/// A base or body that keeps what it is: one operand as it is, else in `〖…〗`.
fn write_operand(expr: &[Node], out: &mut String) {
    match expr {
        [Node::Text {
            text,
            normal: false,
        }] if is_word(text) => out.push_str(text),
        [Node::Text { normal: true, .. }] => write_expr(expr, out),
        [n] if !matches!(n, Node::Text { .. } | Node::Frac { .. }) && !is_hidden_delim(n) => {
            write_node(n, out)
        }
        [] => {}
        _ => {
            out.push('〖');
            write_expr(expr, out);
            out.push('〗');
        }
    }
}

fn is_hidden_delim(n: &Node) -> bool {
    matches!(n, Node::Delim { open, close, .. } if open.is_empty() && close.is_empty())
}

fn write_node(node: &Node, out: &mut String) {
    match node {
        Node::Text { text, normal: true } => {
            out.push('"');
            out.push_str(&text.replace('"', ""));
            out.push('"');
        }
        Node::Text {
            text,
            normal: false,
        } => write_text(text, out),
        Node::Frac { kind, num, den } => {
            write_arg(num, out);
            out.push(match kind {
                FracKind::Bar => '/',
                FracKind::NoBar => '¦',
                FracKind::Linear => '∕',
                FracKind::Skewed => '⊘',
            });
            write_arg(den, out);
        }
        Node::Script { base, sub, sup } => {
            write_operand(base, out);
            if let Some(sub) = sub {
                out.push('_');
                write_arg(sub, out);
            }
            if let Some(sup) = sup {
                out.push('^');
                write_arg(sup, out);
            }
        }
        Node::Rad { deg, body } => match deg {
            Some(d)
                if d == &[Node::Text {
                    text: "3".into(),
                    normal: false,
                }] =>
            {
                out.push('∛');
                write_arg(body, out);
            }
            Some(d)
                if d == &[Node::Text {
                    text: "4".into(),
                    normal: false,
                }] =>
            {
                out.push('∜');
                write_arg(body, out);
            }
            Some(d) => {
                out.push_str("√(");
                write_expr(d, out);
                out.push('&');
                write_expr(body, out);
                out.push(')');
            }
            None => {
                out.push('√');
                write_arg(body, out);
            }
        },
        Node::Nary {
            chr,
            under_over,
            sub,
            sup,
            body,
        } => {
            out.push(*chr);
            let _ = (under_over, nary_under_over(*chr));
            if let Some(sub) = sub {
                out.push('_');
                write_arg(sub, out);
            }
            if let Some(sup) = sup {
                out.push('^');
                write_arg(sup, out);
            }
            out.push('▒');
            write_operand(body, out);
        }
        Node::Delim { open, close, items } => {
            if open.is_empty() && close.is_empty() {
                out.push('〖');
            } else if open.is_empty() {
                out.push('├');
            } else {
                out.push_str(open);
            }
            for (k, item) in items.iter().enumerate() {
                if k > 0 {
                    out.push('│');
                }
                write_expr(item, out);
            }
            if open.is_empty() && close.is_empty() {
                out.push('〗');
            } else if close.is_empty() {
                out.push('┤');
            } else {
                out.push_str(close);
            }
        }
        Node::Matrix { rows } => {
            out.push_str("■(");
            for (r, row) in rows.iter().enumerate() {
                if r > 0 {
                    out.push('@');
                }
                for (c, cell) in row.iter().enumerate() {
                    if c > 0 {
                        out.push('&');
                    }
                    write_expr(cell, out);
                }
            }
            out.push(')');
        }
        Node::EqArray { rows } => {
            out.push_str("█(");
            for (r, row) in rows.iter().enumerate() {
                if r > 0 {
                    out.push('@');
                }
                // `&` aligns the rows, so it is written bare here.
                let mut line = String::new();
                for part in row {
                    let mut piece = String::new();
                    match part {
                        Node::Text {
                            text,
                            normal: false,
                        } => {
                            for c in text.chars() {
                                if special(c) && c != '&' {
                                    piece.push('\\');
                                }
                                piece.push(c);
                            }
                        }
                        other => write_node(other, &mut piece),
                    }
                    join(&mut line, &piece);
                }
                out.push_str(&line);
            }
            out.push(')');
        }
        Node::Accent { chr, body } => {
            write_operand(body, out);
            out.push(*chr);
        }
        Node::Bar { top, body } => {
            write_operand(body, out);
            out.push(if *top { '\u{305}' } else { '\u{332}' });
        }
        Node::Func { name, body } => {
            match name.as_slice() {
                [Node::Text {
                    text,
                    normal: false,
                }] if super::FUNCTIONS.contains(&text.as_str()) => out.push_str(text),
                [Node::Limit { upper, base, lim }] if matches!(base.as_slice(), [Node::Text { text, normal: false }] if super::FUNCTIONS.contains(&text.as_str())) =>
                {
                    if let [Node::Text { text, .. }] = base.as_slice() {
                        out.push_str(text);
                    }
                    out.push(if *upper { '┴' } else { '┬' });
                    write_arg(lim, out);
                }
                other => {
                    // A name that is not a known function: kept as typed, then applied.
                    out.push('〖');
                    write_expr(other, out);
                    out.push('〗');
                }
            }
            out.push('\u{2061}');
            write_operand(body, out);
        }
        Node::Limit { upper, base, lim } => {
            write_operand(base, out);
            out.push(if *upper { '┴' } else { '┬' });
            write_arg(lim, out);
        }
        Node::BorderBox { body } => {
            out.push('▭');
            out.push('(');
            write_expr(body, out);
            out.push(')');
        }
        Node::GroupChr { chr, body, .. } => {
            out.push(*chr);
            out.push('(');
            write_expr(body, out);
            out.push(')');
        }
    }
}
