// SPDX-License-Identifier: MIT
//! [`Expr`] laid out as boxes, the way Office builds an equation up: for painters that place an equation themselves
//! and so need its size before the browser draws it (Word's page layout puts it on a line like a picture).
//!
//! Widths come from a table of typical math-font advances, not from the font, and [`to_svg`] stretches each run of
//! glyphs to its measured width (`textLength`), so what is painted is always the size the layout reserved.

use super::{FracKind, Node};

/// One mark of a laid-out equation. Coordinates are px from the equation's left end on its baseline, y down.
#[derive(Debug, Clone, PartialEq)]
pub enum MathItem {
    /// Glyphs on one baseline, `width` px wide.
    Glyphs {
        x: f64,
        y: f64,
        text: String,
        size: f64,
        italic: bool,
        width: f64,
    },
    /// A filled rectangle (a fraction bar, an overbar).
    Rule { x: f64, y: f64, w: f64, h: f64 },
    /// A stroked path (a radical sign, a tall bracket, a box).
    Path { d: String, stroke: f64 },
}

/// A laid-out equation: `width` px, reaching `ascent` px above its baseline and `descent` px below.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MathLayout {
    pub width: f64,
    pub ascent: f64,
    pub descent: f64,
    pub items: Vec<MathItem>,
}

/// Lay out `expr` at `font_px`. `display` is an equation on its own line: full-size fractions and limits under ∑.
pub fn typeset(expr: &[Node], display: bool, font_px: f64) -> MathLayout {
    let size = if font_px.is_finite() && font_px > 0.0 {
        font_px
    } else {
        16.0
    };
    let b = row(
        expr,
        Style {
            size,
            base: size,
            display,
        },
        0,
    );
    MathLayout {
        width: b.w,
        ascent: b.asc,
        descent: b.desc,
        items: b.items,
    }
}

/// `layout` as an SVG fragment `width` by `ascent + descent` px, its baseline `ascent` px from the top, drawn in
/// `color` (any CSS colour).
pub fn to_svg(layout: &MathLayout, color: &str) -> String {
    let w = num(layout.width.max(1.0));
    let h = num((layout.ascent + layout.descent).max(1.0));
    let mut out = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 {} {w} {h}" style="overflow:visible" fill="{c}" stroke="{c}" font-family="'Cambria Math','STIX Two Math','Latin Modern Math','Times New Roman',serif">"#,
        num(-layout.ascent),
        c = attr(color),
    );
    for item in &layout.items {
        match item {
            MathItem::Glyphs {
                x,
                y,
                text,
                size,
                italic,
                width,
            } => {
                out.push_str(&format!(
                    r#"<text x="{}" y="{}" font-size="{}" stroke="none"{} textLength="{}" lengthAdjust="spacingAndGlyphs">{}</text>"#,
                    num(*x),
                    num(*y),
                    num(*size),
                    if *italic { r#" font-style="italic""# } else { "" },
                    num(*width),
                    text_escape(text)
                ));
            }
            MathItem::Rule { x, y, w, h } => out.push_str(&format!(
                r#"<rect x="{}" y="{}" width="{}" height="{}" stroke="none"/>"#,
                num(*x),
                num(*y),
                num(*w),
                num(*h)
            )),
            MathItem::Path { d, stroke } => out.push_str(&format!(
                r#"<path d="{d}" fill="none" stroke-width="{}" stroke-linejoin="round" stroke-linecap="round"/>"#,
                num(*stroke)
            )),
        }
    }
    out.push_str("</svg>");
    out
}

fn num(n: f64) -> String {
    let r = (n * 100.0).round() / 100.0;
    if r == r.trunc() {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

fn attr(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '"' | '<' | '>' | '&'))
        .collect()
}

fn text_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

#[derive(Clone, Copy)]
struct Style {
    size: f64,
    /// The equation's own size: scripts shrink from it, never below half of it.
    base: f64,
    display: bool,
}

impl Style {
    /// Sub- and superscripts, limits.
    fn script(self) -> Style {
        Style {
            size: (self.size * 0.73).max(self.base * 0.5),
            display: false,
            ..self
        }
    }
    /// A fraction's parts: full size in a displayed equation, smaller in a line of text.
    fn frac(self) -> Style {
        if self.display {
            Style {
                display: false,
                ..self
            }
        } else {
            self.script()
        }
    }
    /// The math axis, where fraction bars and the middle of brackets sit.
    fn axis(self) -> f64 {
        self.size * 0.25
    }
    fn rule(self) -> f64 {
        (self.size * 0.055).max(0.8)
    }
}

/// A laid-out piece, origin at its left end on its baseline (y down in `items`).
#[derive(Default)]
struct Bx {
    w: f64,
    asc: f64,
    desc: f64,
    items: Vec<MathItem>,
}

impl Bx {
    fn empty(st: Style) -> Bx {
        Bx {
            w: 0.0,
            asc: st.size * 0.7,
            desc: st.size * 0.2,
            items: Vec::new(),
        }
    }

    /// Place `other` with its origin at (`dx`, `dy`) of this box (`dy` down).
    fn put(&mut self, other: Bx, dx: f64, dy: f64) {
        for item in other.items {
            self.items.push(shifted(item, dx, dy));
        }
        self.asc = self.asc.max(other.asc - dy);
        self.desc = self.desc.max(other.desc + dy);
        self.w = self.w.max(dx + other.w);
    }

    /// Append `other` on the same baseline.
    fn append(&mut self, other: Bx) {
        let x = self.w;
        self.put(other, x, 0.0);
    }
}

fn shifted(item: MathItem, dx: f64, dy: f64) -> MathItem {
    match item {
        MathItem::Glyphs {
            x,
            y,
            text,
            size,
            italic,
            width,
        } => MathItem::Glyphs {
            x: x + dx,
            y: y + dy,
            text,
            size,
            italic,
            width,
        },
        MathItem::Rule { x, y, w, h } => MathItem::Rule {
            x: x + dx,
            y: y + dy,
            w,
            h,
        },
        MathItem::Path { d, stroke } => MathItem::Path {
            d: shift_path(&d, dx, dy),
            stroke,
        },
    }
}

/// Paths are written as `M x y L x y …` with absolute coordinates only, so a shift moves every pair.
fn shift_path(d: &str, dx: f64, dy: f64) -> String {
    let mut out = Vec::new();
    let mut pair: Vec<f64> = Vec::new();
    for tok in d.split_whitespace() {
        match tok.parse::<f64>() {
            Ok(n) => {
                pair.push(n);
                if pair.len() == 2 {
                    out.push(num(pair[0] + dx));
                    out.push(num(pair[1] + dy));
                    pair.clear();
                }
            }
            Err(_) => out.push(tok.to_owned()),
        }
    }
    out.join(" ")
}

/// Deeper nesting is laid out as nothing more (the parsers cap depth lower; this guards the stack).
const MAX_DEPTH: usize = 80;

fn row(expr: &[Node], st: Style, depth: usize) -> Bx {
    let mut b = Bx::empty(st);
    if depth > MAX_DEPTH {
        return b;
    }
    for (i, node) in expr.iter().enumerate() {
        let leading = i == 0;
        b.append(node_box(node, st, depth + 1, leading));
    }
    b
}

/// How a character is set.
#[derive(Clone, Copy, PartialEq)]
enum Class {
    Number,
    Letter,
    /// `=`, `<`, `→`: thick space on each side.
    Relation,
    /// `+`, `−`, `×`: medium space on each side.
    Binary,
    /// `,`, `;`: thin space after.
    Punct,
    Other,
}

fn class(c: char) -> Class {
    if c.is_ascii_digit() {
        Class::Number
    } else if c.is_alphabetic() || matches!(c, '∞' | '∂' | '∇' | 'ℏ' | 'ℓ' | 'ℵ') {
        Class::Letter
    } else if matches!(
        c,
        '=' | '<'
            | '>'
            | '≤'
            | '≥'
            | '≠'
            | '≈'
            | '≡'
            | '∼'
            | '≅'
            | '∝'
            | '→'
            | '←'
            | '↔'
            | '⇒'
            | '⇐'
            | '⇔'
            | '∈'
            | '∉'
            | '⊂'
            | '⊃'
            | '⊆'
            | '⊇'
            | '≪'
            | '≫'
            | '∣'
            | '≔'
            | '↦'
    ) {
        Class::Relation
    } else if matches!(
        c,
        '+' | '-'
            | '−'
            | '±'
            | '∓'
            | '×'
            | '÷'
            | '·'
            | '⋅'
            | '∙'
            | '∘'
            | '∪'
            | '∩'
            | '⊕'
            | '⊗'
            | '∧'
            | '∨'
            | '∖'
            | '*'
    ) {
        Class::Binary
    } else if matches!(c, ',' | ';') {
        Class::Punct
    } else {
        Class::Other
    }
}

/// Typical advance of `c` in a math font, in ems.
fn advance(c: char) -> f64 {
    match c {
        '0'..='9' => 0.5,
        'i' | 'j' | 'l' | 'ı' => 0.32,
        'f' | 't' | 'r' => 0.4,
        'm' | 'w' => 0.75,
        'a'..='z' => 0.52,
        'I' | 'J' => 0.42,
        'M' | 'W' => 0.88,
        'A'..='Z' => 0.68,
        'α'..='ω' => 0.56,
        'Α'..='Ω' => 0.68,
        '(' | ')' | '[' | ']' | '{' | '}' | '|' | '‖' | '⟨' | '⟩' | '⌊' | '⌋' | '⌈' | '⌉' => {
            0.36
        }
        ',' | ';' | '.' | ':' | '!' | '\'' | '′' => 0.27,
        ' ' => 0.25,
        '∞' => 0.75,
        _ if class(c) == Class::Relation || class(c) == Class::Binary => 0.62,
        _ => 0.6,
    }
}

/// Text: numbers upright, each letter italic, operators upright with Office's spacing. `normal` text is upright as
/// typed. `leading` drops the space before a sign that starts an argument (`-1` stays tight).
fn text_box(text: &str, normal: bool, st: Style, leading: bool) -> Bx {
    let mut b = Bx::empty(st);
    let s = st.size;
    let chars: Vec<char> = text.chars().collect();
    let mut run = String::new();
    let mut run_w = 0.0;
    let mut run_italic = false;
    let flush = |b: &mut Bx, run: &mut String, run_w: &mut f64, italic: bool| {
        if run.is_empty() {
            return;
        }
        b.items.push(MathItem::Glyphs {
            x: b.w,
            y: 0.0,
            text: std::mem::take(run),
            size: s,
            italic,
            width: *run_w,
        });
        b.w += *run_w;
        *run_w = 0.0;
    };
    for (i, &c) in chars.iter().enumerate() {
        if !normal && c.is_whitespace() {
            continue;
        }
        let k = if normal { Class::Other } else { class(c) };
        // Office sets Latin letters and lowercase Greek italic, capital Greek and symbols upright.
        let italic = k == Class::Letter && c.is_alphabetic() && !('Α'..='Ω').contains(&c);
        // Scripts and limits are set tight, as Office does.
        let full = st.size >= st.base * 0.9;
        let (before, after) = match k {
            Class::Relation if full => (0.28, 0.28),
            Class::Relation => (0.08, 0.08),
            Class::Binary if !(leading && i == 0) && full => (0.22, 0.22),
            Class::Punct if full => (0.0, 0.17),
            _ => (0.0, 0.0),
        };
        if before > 0.0 || italic != run_italic {
            flush(&mut b, &mut run, &mut run_w, run_italic);
        }
        b.w += before * s;
        run_italic = italic;
        run.push(if c == '-' && !normal { '−' } else { c });
        run_w += advance(c) * s;
        if after > 0.0 {
            flush(&mut b, &mut run, &mut run_w, run_italic);
            b.w += after * s;
        }
    }
    flush(&mut b, &mut run, &mut run_w, run_italic);
    b.asc = s * 0.72;
    b.desc = s * 0.22;
    b
}

/// One glyph, upright, at `size`, its box centred on the math axis when `centred`.
fn glyph(c: char, size: f64, st: Style, centred: bool) -> Bx {
    let w = advance(c) * size;
    let dy = if centred {
        // A glyph's ink runs about 0.75 em above its baseline to 0.25 below: lift its middle onto the axis.
        -(st.axis() - 0.25 * size)
    } else {
        0.0
    };
    Bx {
        w,
        asc: size * 0.78 - dy,
        desc: size * 0.26 + dy,
        items: vec![MathItem::Glyphs {
            x: 0.0,
            y: dy,
            text: c.to_string(),
            size,
            italic: false,
            width: w,
        }],
    }
}

fn node_box(node: &Node, st: Style, depth: usize, leading: bool) -> Bx {
    let s = st.size;
    match node {
        Node::Text { text, normal } => text_box(text, *normal, st, leading),
        Node::Frac { kind, num, den } => frac_box(*kind, num, den, st, depth),
        Node::Script { base, sub, sup } => {
            let b = row(base, st, depth);
            scripts(b, sub.as_deref(), sup.as_deref(), st, depth)
        }
        Node::Rad { deg, body } => rad_box(deg.as_deref(), body, st, depth),
        Node::Nary {
            chr,
            under_over,
            sub,
            sup,
            body,
        } => {
            let big = if st.display { 1.55 } else { 1.15 };
            let op = glyph(*chr, s * big, st, true);
            let mut b = if *under_over && st.display {
                stack(op, sub.as_deref(), sup.as_deref(), st, depth)
            } else {
                scripts(op, sub.as_deref(), sup.as_deref(), st, depth)
            };
            b.w += s * 0.12;
            b.append(row(body, st, depth));
            b
        }
        Node::Delim { open, close, items } => delim_box(open, close, items, st, depth),
        Node::Matrix { rows } => {
            let grid: Vec<Vec<Bx>> = rows
                .iter()
                .map(|r| r.iter().map(|cell| row(cell, st, depth)).collect())
                .collect();
            table(grid, st, s * 0.8)
        }
        Node::EqArray { rows } => {
            let grid: Vec<Vec<Bx>> = rows.iter().map(|r| vec![row(r, st, depth)]).collect();
            table(grid, st, 0.0)
        }
        Node::Accent { chr, body } => {
            let mut b = row(body, st, depth);
            let w = b.w;
            let top = b.asc;
            match *chr {
                '\u{304}' | '\u{305}' | '\u{33F}' => {
                    b.items.push(MathItem::Rule {
                        x: 0.0,
                        y: -(top + s * 0.08),
                        w,
                        h: st.rule(),
                    });
                    b.asc = top + s * 0.08 + st.rule();
                }
                '\u{20D6}' | '\u{20D7}' | '\u{20E1}' => {
                    let mark = match *chr {
                        '\u{20D6}' => '←',
                        '\u{20D7}' => '→',
                        _ => '↔',
                    };
                    let size = s * 0.6;
                    let gw = (advance(mark) * size).max(w);
                    b.items.push(MathItem::Glyphs {
                        x: (w - gw) / 2.0,
                        y: -(top + s * 0.02),
                        text: mark.to_string(),
                        size,
                        italic: false,
                        width: gw,
                    });
                    b.asc = top + size * 0.55;
                }
                other => {
                    let mark = super::mathml::accent_mark(other);
                    let gw = advance(mark) * s * 0.8;
                    // A spacing accent's ink sits high in its em box: its baseline goes below the body's top.
                    b.items.push(MathItem::Glyphs {
                        x: (w - gw) / 2.0 + s * 0.06,
                        y: -(top - s * 0.42),
                        text: mark.to_string(),
                        size: s,
                        italic: false,
                        width: gw,
                    });
                    b.asc = top + s * 0.3;
                }
            }
            b
        }
        Node::Bar { top, body } => {
            let mut b = row(body, st, depth);
            let t = st.rule();
            if *top {
                let y = b.asc + s * 0.1;
                b.items.push(MathItem::Rule {
                    x: 0.0,
                    y: -(y + t),
                    w: b.w,
                    h: t,
                });
                b.asc = y + t;
            } else {
                let y = b.desc + s * 0.1;
                b.items.push(MathItem::Rule {
                    x: 0.0,
                    y,
                    w: b.w,
                    h: t,
                });
                b.desc = y + t;
            }
            b
        }
        Node::Func { name, body } => {
            let mut b = upright(name, st, depth);
            b.w += s * 0.17;
            b.append(row(body, st, depth));
            b
        }
        Node::Limit { upper, base, lim } => {
            let b = upright(base, st, depth);
            if *upper {
                stack(b, None, Some(lim), st, depth)
            } else {
                stack(b, Some(lim), None, st, depth)
            }
        }
        Node::BorderBox { body } => {
            let inner = row(body, st, depth);
            let pad = s * 0.12;
            let mut b = Bx {
                w: inner.w + pad * 2.0,
                asc: inner.asc + pad,
                desc: inner.desc + pad,
                items: Vec::new(),
            };
            let (x0, y0, x1, y1) = (
                0.0,
                -(inner.asc + pad),
                inner.w + pad * 2.0,
                inner.desc + pad,
            );
            b.items.push(MathItem::Path {
                d: format!(
                    "M {} {} L {} {} L {} {} L {} {} Z",
                    num(x0),
                    num(y0),
                    num(x1),
                    num(y0),
                    num(x1),
                    num(y1),
                    num(x0),
                    num(y1)
                ),
                stroke: st.rule(),
            });
            b.put(inner, pad, 0.0);
            b
        }
        Node::GroupChr { chr, top, body } => {
            let mut b = row(body, st, depth);
            let w = b.w;
            let t = st.rule();
            let h = s * 0.22;
            if matches!(chr, '⏟' | '⏞' | '}' | '{') {
                // A horizontal brace: two arcs meeting at a point in the middle.
                let (y_edge, y_mid, grow) = if *top {
                    let base = -(b.asc + s * 0.08);
                    (base, base - h, b.asc + s * 0.08 + h)
                } else {
                    let base = b.desc + s * 0.08;
                    (base, base + h, b.desc + s * 0.08 + h)
                };
                let mid_rise = (y_mid + y_edge) / 2.0;
                b.items.push(MathItem::Path {
                    d: format!(
                        "M {} {} L {} {} L {} {} L {} {} L {} {} L {} {}",
                        num(0.0),
                        num(y_edge),
                        num(s * 0.1),
                        num(mid_rise),
                        num(w / 2.0 - s * 0.1),
                        num(mid_rise),
                        num(w / 2.0),
                        num(y_mid),
                        num(w / 2.0 + s * 0.1),
                        num(mid_rise),
                        num(w - s * 0.1),
                        num(mid_rise),
                    ) + &format!(" L {} {}", num(w), num(y_edge)),
                    stroke: t,
                });
                if *top {
                    b.asc = grow;
                } else {
                    b.desc = grow;
                }
            } else {
                let size = s * 0.7;
                let gw = (advance(*chr) * size).max(w);
                let y = if *top {
                    -(b.asc + s * 0.05)
                } else {
                    b.desc + size * 0.7
                };
                b.items.push(MathItem::Glyphs {
                    x: (w - gw) / 2.0,
                    y,
                    text: chr.to_string(),
                    size,
                    italic: false,
                    width: gw,
                });
                if *top {
                    b.asc += size * 0.6;
                } else {
                    b.desc += size * 0.75;
                }
            }
            b
        }
    }
}

/// A function name or limit base: upright, whatever its letters.
fn upright(expr: &[Node], st: Style, depth: usize) -> Bx {
    let plain: Vec<Node> = expr
        .iter()
        .map(|n| match n {
            Node::Text { text, .. } => Node::Text {
                text: text.clone(),
                normal: true,
            },
            other => other.clone(),
        })
        .collect();
    row(&plain, st, depth)
}

fn frac_box(kind: FracKind, num_e: &[Node], den_e: &[Node], st: Style, depth: usize) -> Bx {
    let s = st.size;
    if matches!(kind, FracKind::Linear | FracKind::Skewed) {
        let mut b = row(num_e, st, depth);
        b.append(glyph('/', s, st, false));
        b.append(row(den_e, st, depth));
        return b;
    }
    let inner = st.frac();
    let n = row(num_e, inner, depth);
    let d = row(den_e, inner, depth);
    let t = if kind == FracKind::Bar {
        st.rule()
    } else {
        0.0
    };
    let gap = s * if st.display { 0.14 } else { 0.1 };
    let pad = s * 0.08;
    let w = n.w.max(d.w) + pad * 2.0;
    let axis = st.axis();
    let num_shift = axis + t / 2.0 + gap + n.desc;
    let den_shift = d.asc + gap + t / 2.0 - axis;
    let mut b = Bx {
        w,
        asc: 0.0,
        desc: 0.0,
        items: Vec::new(),
    };
    let (nw, dw) = (n.w, d.w);
    b.put(n, (w - nw) / 2.0, -num_shift);
    b.put(d, (w - dw) / 2.0, den_shift);
    if t > 0.0 {
        b.items.push(MathItem::Rule {
            x: pad / 2.0,
            y: -(axis + t / 2.0),
            w: w - pad,
            h: t,
        });
    }
    b.w = w + s * 0.06;
    b
}

/// Scripts beside `base`: the superscript raised, the subscript lowered, both after it.
fn scripts(
    mut base: Bx,
    sub: Option<&[Node]>,
    sup: Option<&[Node]>,
    st: Style,
    depth: usize,
) -> Bx {
    let s = st.size;
    let small = st.script();
    let x = base.w + s * 0.04;
    let sup_box = sup.map(|e| row(e, small, depth));
    let sub_box = sub.map(|e| row(e, small, depth));
    let mut up = (base.asc - small.size * 0.38).max(s * 0.38);
    let mut down = (base.desc + small.size * 0.05).max(s * 0.18);
    if let (Some(p), Some(b)) = (&sup_box, &sub_box) {
        // Keep the two apart.
        let clash = (b.asc - down) - (up - p.desc) + s * 0.1;
        if clash > 0.0 {
            up += clash / 2.0;
            down += clash / 2.0;
        }
    }
    let mut end = base.w;
    if let Some(p) = sup_box {
        end = end.max(x + p.w);
        base.put(p, x, -up);
    }
    if let Some(b) = sub_box {
        end = end.max(x + b.w);
        base.put(b, x, down);
    }
    base.w = end + s * 0.04;
    base
}

/// Limits under and over `base`, centred.
fn stack(base: Bx, under: Option<&[Node]>, over: Option<&[Node]>, st: Style, depth: usize) -> Bx {
    let s = st.size;
    let small = st.script();
    let gap = s * 0.08;
    let under = under.map(|e| row(e, small, depth));
    let over = over.map(|e| row(e, small, depth));
    let w = base
        .w
        .max(under.as_ref().map_or(0.0, |b| b.w))
        .max(over.as_ref().map_or(0.0, |b| b.w));
    let (base_asc, base_desc, base_w) = (base.asc, base.desc, base.w);
    let mut b = Bx {
        w,
        asc: 0.0,
        desc: 0.0,
        items: Vec::new(),
    };
    b.put(base, (w - base_w) / 2.0, 0.0);
    if let Some(o) = over {
        let dy = -(base_asc + gap + o.desc);
        let ow = o.w;
        b.put(o, (w - ow) / 2.0, dy);
    }
    if let Some(u) = under {
        let dy = base_desc + gap + u.asc;
        let uw = u.w;
        b.put(u, (w - uw) / 2.0, dy);
    }
    b
}

fn rad_box(deg: Option<&[Node]>, body: &[Node], st: Style, depth: usize) -> Bx {
    let s = st.size;
    let t = st.rule();
    let inner = row(body, st, depth);
    let clear = s * 0.12;
    let top = inner.asc + clear + t;
    let bottom = inner.desc;
    let sign_w = s * 0.55;
    let degree = deg.filter(|d| !d.is_empty()).map(|d| {
        row(
            d,
            Style {
                size: (s * 0.55).max(st.base * 0.45),
                display: false,
                ..st
            },
            depth,
        )
    });
    // The degree sits over the sign's short stroke; a wide one pushes the sign right.
    let lead = degree
        .as_ref()
        .map_or(0.0, |d| (d.w - sign_w * 0.45).max(0.0));
    let x0 = lead;
    let mid = -(top - (top + bottom) * 0.55);
    let body_x = x0 + sign_w + s * 0.04;
    let end = body_x + inner.w + s * 0.06;
    let mut b = Bx {
        w: end + s * 0.04,
        asc: top,
        desc: bottom + t,
        items: Vec::new(),
    };
    b.items.push(MathItem::Path {
        d: format!(
            "M {} {} L {} {} L {} {} L {} {} L {} {}",
            num(x0),
            num(mid + s * 0.06),
            num(x0 + sign_w * 0.22),
            num(mid),
            num(x0 + sign_w * 0.5),
            num(bottom),
            num(x0 + sign_w),
            num(-(top - t / 2.0)),
            num(end),
            num(-(top - t / 2.0))
        ),
        stroke: t,
    });
    if let Some(d) = degree {
        let dy = mid - s * 0.12 - d.desc;
        let dw = d.w;
        b.put(d, (x0 + sign_w * 0.45 - dw).max(0.0), dy);
    }
    b.put(inner, body_x, 0.0);
    b
}

fn delim_box(open: &str, close: &str, items: &[Vec<Node>], st: Style, depth: usize) -> Bx {
    let s = st.size;
    let mut inner = Bx::empty(st);
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            inner.w += s * 0.1;
            let bar = glyph('│', s, st, false);
            inner.append(bar);
            inner.w += s * 0.1;
        }
        inner.append(row(item, st, depth));
    }
    let axis = st.axis();
    // Brackets are symmetric about the axis and reach past the content.
    let half = (inner.asc - axis).max(inner.desc + axis) + s * 0.08;
    let tall = half * 2.0 > s * 1.25;
    let mut b = Bx {
        w: 0.0,
        asc: inner.asc,
        desc: inner.desc,
        items: Vec::new(),
    };
    // `├` and `┤` are linear text's way to say "no bracket on this side".
    let drawn = |side: &str| side.chars().next().filter(|c| !matches!(c, '├' | '┤'));
    if let Some(c) = drawn(open) {
        b.append(fence(c, half, tall, st));
    }
    b.w += s * 0.03;
    b.append(inner);
    b.w += s * 0.03;
    if let Some(c) = drawn(close) {
        b.append(fence(c, half, tall, st));
    }
    b
}

/// A bracket reaching `half` above and below the axis: a glyph when short, drawn as a path when tall.
fn fence(c: char, half: f64, tall: bool, st: Style) -> Bx {
    let s = st.size;
    if !tall
        || !matches!(
            c,
            '(' | ')' | '[' | ']' | '{' | '}' | '|' | '‖' | '⟨' | '⟩' | '⌊' | '⌋' | '⌈' | '⌉'
        )
    {
        let mut g = glyph(c, s, st, false);
        if tall {
            // Another character: scale it up as a glyph.
            let k = (half * 2.0 / s).min(4.0);
            g = glyph(c, s * k, st, true);
        }
        return g;
    }
    let axis = st.axis();
    let (top, bot) = (-(axis + half), half - axis);
    let w = (s * 0.32).max(half * 0.18);
    let t = st.rule() * 1.2;
    let (inner_x, outer_x) = if matches!(c, '(' | '[' | '{' | '⟨' | '⌊' | '⌈') {
        (w * 0.85, w * 0.2)
    } else {
        (w * 0.15, w * 0.8)
    };
    let mid = (top + bot) / 2.0;
    let d = match c {
        '(' | ')' => {
            // A bow, as a polyline over a quarter of an ellipse each way.
            let mut pts = Vec::new();
            for k in 0..=12 {
                let a = std::f64::consts::PI * (k as f64 / 12.0 - 0.5);
                let y = mid + (bot - top) / 2.0 * a.sin();
                let bow = a.cos();
                let x = inner_x + (outer_x - inner_x) * bow;
                pts.push((x, y));
            }
            poly(&pts)
        }
        '[' | ']' | '⌊' | '⌋' | '⌈' | '⌉' => {
            let mut pts = Vec::new();
            if !matches!(c, '⌊' | '⌋') {
                pts.push((inner_x, top));
            }
            pts.push((outer_x, top));
            pts.push((outer_x, bot));
            if !matches!(c, '⌈' | '⌉') {
                pts.push((inner_x, bot));
            }
            poly(&pts)
        }
        '{' | '}' => {
            let tip = if c == '{' {
                outer_x - w * 0.15
            } else {
                outer_x + w * 0.15
            };
            let body_x = (inner_x + outer_x) / 2.0;
            poly(&[
                (inner_x, top),
                (body_x, top + (bot - top) * 0.06),
                (body_x, mid - (bot - top) * 0.06),
                (tip, mid),
                (body_x, mid + (bot - top) * 0.06),
                (body_x, bot - (bot - top) * 0.06),
                (inner_x, bot),
            ])
        }
        '⟨' | '⟩' => poly(&[(inner_x, top), (outer_x, mid), (inner_x, bot)]),
        '‖' => format!(
            "{} {}",
            poly(&[(w * 0.35, top), (w * 0.35, bot)]),
            poly(&[(w * 0.65, top), (w * 0.65, bot)])
        ),
        _ => poly(&[(w / 2.0, top), (w / 2.0, bot)]),
    };
    Bx {
        w,
        asc: -top,
        desc: bot,
        items: vec![MathItem::Path { d, stroke: t }],
    }
}

fn poly(pts: &[(f64, f64)]) -> String {
    let mut out = String::new();
    for (i, (x, y)) in pts.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(if i == 0 { "M " } else { "L " });
        out.push_str(&num(*x));
        out.push(' ');
        out.push_str(&num(*y));
    }
    out
}

fn table(grid: Vec<Vec<Bx>>, st: Style, col_gap: f64) -> Bx {
    let s = st.size;
    let cols = grid.iter().map(Vec::len).max().unwrap_or(0);
    let mut widths = vec![0.0f64; cols];
    for r in &grid {
        for (j, cell) in r.iter().enumerate() {
            widths[j] = widths[j].max(cell.w);
        }
    }
    let row_gap = s * 0.25;
    let heights: Vec<(f64, f64)> = grid
        .iter()
        .map(|r| {
            r.iter().fold((s * 0.7, s * 0.2), |(a, d), c| {
                (a.max(c.asc), d.max(c.desc))
            })
        })
        .collect();
    let total: f64 = heights.iter().map(|(a, d)| a + d).sum::<f64>()
        + row_gap * heights.len().saturating_sub(1) as f64;
    // Centre the table on the axis.
    let mut y = -(total / 2.0 + st.axis());
    let width: f64 = widths.iter().sum::<f64>() + col_gap * cols.saturating_sub(1) as f64;
    let mut b = Bx {
        w: width,
        asc: 0.0,
        desc: 0.0,
        items: Vec::new(),
    };
    for (r, (a, d)) in grid.into_iter().zip(heights) {
        let baseline = y + a;
        let mut x = 0.0;
        for (j, cell) in r.into_iter().enumerate() {
            let cw = cell.w;
            b.put(cell, x + (widths[j] - cw) / 2.0, baseline);
            x += widths[j] + col_gap;
        }
        y = baseline + d + row_gap;
    }
    b.asc = b.asc.max(total / 2.0 + st.axis());
    b.desc = b.desc.max(total / 2.0 - st.axis());
    b
}
