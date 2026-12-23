// SPDX-License-Identifier: MIT
//! Equations (#1441): one model shared by PowerPoint and Word.
//!
//! People type an equation as linear text, the format Office's own equation editor takes (close to UnicodeMath:
//! `x=(-b±√(b^2-4ac))/2a`). [`parse_linear`] builds it into an [`Expr`]; [`to_omml`] writes it as Office Math (OMML),
//! the form both formats save; [`from_omml`] reads an equation from a file back into the model; [`to_linear`] gives the
//! text to edit it as; [`to_mathml`] paints it in the browser; [`typeset`] lays it out for painters that place it
//! themselves (Word's pages), and [`to_svg`] draws that layout.
//!
//! Anything the linear parser cannot build stays as typed text rather than becoming a wrong equation, and an OMML
//! structure the model does not cover is read as its text with [`OmmlRead::lossless`] false, so an editor can refuse to
//! rewrite it.

mod linear;
mod linear_out;
mod mathml;
mod omml;
mod symbols;
mod typeset;

pub use linear::parse_linear;
pub use linear_out::to_linear;
pub use mathml::to_mathml;
pub use omml::{from_omml, omml_to_mathml, to_omml, OmmlRead, OmmlRunProps};
pub use symbols::{control_word, CONTROL_WORDS};
pub use typeset::{to_svg, typeset, MathItem, MathLayout};

/// A sequence of math nodes: one equation, or one argument of a structure.
pub type Expr = Vec<Node>;

/// How a fraction is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FracKind {
    /// Stacked with a bar (`a/b`).
    Bar,
    /// Skewed (`a⊘b`).
    Skewed,
    /// Linear, on one line (`a∕b`).
    Linear,
    /// Stacked with no bar, as in a binomial coefficient (`a¦b`).
    NoBar,
}

/// One piece of an equation. Each structure maps to one OMML element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    /// `m:r`: characters as typed. `normal` is plain text (`m:nor`, typed in quotes), not math.
    Text { text: String, normal: bool },
    /// `m:f`.
    Frac {
        kind: FracKind,
        num: Expr,
        den: Expr,
    },
    /// `m:sSup`, `m:sSub`, `m:sSubSup`.
    Script {
        base: Expr,
        sub: Option<Expr>,
        sup: Option<Expr>,
    },
    /// `m:rad`; no degree is a square root.
    Rad { deg: Option<Expr>, body: Expr },
    /// `m:nary`: ∑, ∫ and the rest, with their limits below and above (`under_over`) or beside.
    Nary {
        chr: char,
        under_over: bool,
        sub: Option<Expr>,
        sup: Option<Expr>,
        body: Expr,
    },
    /// `m:d`: brackets around items split by `│`. An empty `open` or `close` is not drawn.
    Delim {
        open: String,
        close: String,
        items: Vec<Expr>,
    },
    /// `m:m`.
    Matrix { rows: Vec<Vec<Expr>> },
    /// `m:eqArr`: equations stacked one per row.
    EqArray { rows: Vec<Expr> },
    /// `m:acc`: an accent over the body (a combining character such as U+0302 for a hat).
    Accent { chr: char, body: Expr },
    /// `m:bar`: a bar above (`top`) or below.
    Bar { top: bool, body: Expr },
    /// `m:func`: a function name (sin, lim) applied to the body.
    Func { name: Expr, body: Expr },
    /// `m:limLow` / `m:limUpp`: a limit under or over the base.
    Limit { upper: bool, base: Expr, lim: Expr },
    /// `m:borderBox`.
    BorderBox { body: Expr },
    /// `m:groupChr`: a brace or arrow under (`top` false) or over the body.
    GroupChr { chr: char, top: bool, body: Expr },
}

/// N-ary operators whose limits go under and over them by default (Office's own default; integrals take theirs beside).
pub fn nary_under_over(chr: char) -> bool {
    !matches!(
        chr,
        '∫' | '∬' | '∭' | '∮' | '∯' | '∰' | '∱' | '∲' | '∳' | '⨌'
    )
}

/// Whether `c` starts an n-ary operator in linear text.
pub fn is_nary(c: char) -> bool {
    matches!(
        c,
        '∑' | '∏'
            | '∐'
            | '∫'
            | '∬'
            | '∭'
            | '∮'
            | '∯'
            | '∰'
            | '∱'
            | '∲'
            | '∳'
            | '⋃'
            | '⋂'
            | '⋁'
            | '⋀'
            | '⨁'
            | '⨂'
            | '⨀'
            | '⨄'
            | '⨌'
    )
}

/// Function names that build up as functions (upright, applied to what follows).
pub const FUNCTIONS: &[&str] = &[
    "arccos", "arcsin", "arctan", "arg", "cos", "cosh", "cot", "coth", "csc", "csch", "deg", "det",
    "dim", "exp", "gcd", "inf", "ker", "lg", "lim", "liminf", "limsup", "ln", "log", "max", "min",
    "mod", "Pr", "sec", "sech", "sin", "sinh", "sup", "tan", "tanh",
];

/// The equations Insert > Equation offers, as Office's gallery names them, in linear text.
pub const BUILT_IN: &[(&str, &str)] = &[
    ("Area of Circle", "A=πr^2"),
    ("Binomial Theorem", "(x+a)^n=∑_(k=0)^n▒(n¦k) x^k a^(n-k)"),
    ("Expansion of a Sum", "(1+x)^n=1+nx/1!+(n(n-1) x^2)/2!+⋯"),
    (
        "Fourier Series",
        "f(x)=a_0+∑_(n=1)^∞▒(a_n cos⁡〖nπx/L〗+b_n sin⁡〖nπx/L〗)",
    ),
    ("Pythagorean Theorem", "a^2+b^2=c^2"),
    ("Quadratic Formula", "x=(-b±√(b^2-4ac))/2a"),
    ("Taylor Expansion", "e^x=1+x/1!+x^2/2!+x^3/3!+⋯,  -∞<x<∞"),
    (
        "Trig Identity 1",
        "sin⁡α±sin⁡β=2 sin⁡〖1/2(α±β)〗 cos⁡〖1/2(α∓β)〗",
    ),
    (
        "Trig Identity 2",
        "cos⁡α+cos⁡β=2 cos⁡〖1/2(α+β)〗 cos⁡〖1/2(α-β)〗",
    ),
];

#[cfg(test)]
mod tests;
