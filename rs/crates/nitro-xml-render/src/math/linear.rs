// SPDX-License-Identifier: MIT
//! Linear text to [`Expr`]: the build-up Office's equation editor does as you type.
//!
//! An operand is a run of letters and digits, a bracketed group, or a structure (`√x`, `∑…`, `■(…)`); `^` `_` `┬` `┴`
//! and accents attach to the operand before them, and `/` makes a fraction of the operands either side of it. The outer
//! parentheses of a fraction part, a script or a root are dropped (`(a+b)/2` stacks `a+b` over 2), as in Office.
//! `〖…〗` groups without drawing brackets; `"…"` is plain text; `\name` is a symbol (`\alpha`, `\pm`) and `\` before
//! any other character takes it as typed.

use super::{control_word, is_nary, nary_under_over, Expr, FracKind, Node, FUNCTIONS};

/// Nesting deeper than this stays as typed text (a guard for the WASM stack).
const MAX_DEPTH: usize = 48;

/// Build `text` into an equation.
pub fn parse_linear(text: &str) -> Expr {
    let mut p = Parser {
        s: expand_control_words(text),
        i: 0,
        depth: 0,
    };
    let mut out = Vec::new();
    loop {
        out.extend(p.expr(&[]));
        // A closer with nothing open is typed text.
        if p.i < p.s.len() {
            out.push(Node::Text {
                text: p.s[p.i].to_string(),
                normal: false,
            });
            p.i += 1;
        } else {
            break;
        }
    }
    merge_text(out)
}

/// `\name` to its symbol (one space after it, which Office takes as the build-up key, is dropped); `\` before another
/// character is an escape and stays, for the parser to read.
fn expand_control_words(text: &str) -> Vec<char> {
    let s: Vec<char> = text.chars().collect();
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == '\\' && i + 1 < s.len() && s[i + 1].is_ascii_alphabetic() {
            let start = i + 1;
            let mut end = start;
            while end < s.len() && s[end].is_ascii_alphabetic() {
                end += 1;
            }
            let name: String = s[start..end].iter().collect();
            if let Some(sym) = control_word(&name) {
                out.extend(sym.chars());
                i = end;
                if i < s.len() && s[i] == ' ' {
                    i += 1;
                }
                continue;
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

/// Join neighbouring text of the same kind, as Office keeps one run per stretch of text.
fn merge_text(expr: Expr) -> Expr {
    let mut out: Expr = Vec::with_capacity(expr.len());
    for node in expr {
        if let Node::Text { text, normal } = &node {
            if let Some(Node::Text {
                text: prev,
                normal: pn,
            }) = out.last_mut()
            {
                if pn == normal {
                    prev.push_str(text);
                    continue;
                }
            }
        }
        out.push(node);
    }
    out
}

fn is_combining(c: char) -> bool {
    matches!(c as u32, 0x300..=0x36F | 0x20D0..=0x20FF)
}

fn closer_for(open: char) -> char {
    match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '⟨' => '⟩',
        '〈' => '〉',
        '⌊' => '⌋',
        '⌈' => '⌉',
        '〖' => '〗',
        '├' => '┤',
        '|' => '|',
        '‖' => '‖',
        _ => ')',
    }
}

fn is_opener(c: char) -> bool {
    matches!(
        c,
        '(' | '[' | '{' | '⟨' | '〈' | '⌊' | '⌈' | '〖' | '├' | '|' | '‖'
    )
}

/// `├` and `┤` are brackets that are not drawn: `{■(…)┤` is a brace with nothing on the right, as in cases.
const CLOSERS: &[char] = &[')', ']', '}', '⟩', '〉', '⌋', '⌉', '〗', '┤'];

fn is_word_char(c: char) -> bool {
    (c.is_alphanumeric() && !is_combining(c)) || matches!(c, '∞' | '∂' | '∇' | 'ℏ' | 'ℓ' | 'ℵ')
}

/// The node an argument is when its outer brackets are dropped: `(a+b)` gives `a+b`; `〖…〗` always drops.
fn strip(expr: Expr) -> Expr {
    if expr.len() == 1 {
        if let Node::Delim { open, close, items } = &expr[0] {
            let plain = (open == "(" && close == ")") || (open.is_empty() && close.is_empty());
            if plain && items.len() == 1 {
                let Some(Node::Delim { mut items, .. }) = expr.into_iter().next() else {
                    unreachable!()
                };
                return items.pop().unwrap_or_default();
            }
        }
    }
    expr
}

/// Drop only `〖…〗` (an n-ary or function body keeps its visible brackets).
fn strip_hidden(expr: Expr) -> Expr {
    if expr.len() == 1 {
        if let Node::Delim { open, close, items } = &expr[0] {
            if open.is_empty() && close.is_empty() && items.len() == 1 {
                let Some(Node::Delim { mut items, .. }) = expr.into_iter().next() else {
                    unreachable!()
                };
                return items.pop().unwrap_or_default();
            }
        }
    }
    expr
}

struct Parser {
    s: Vec<char>,
    i: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    /// The rest of the text, as typed (past the depth guard).
    fn rest_as_text(&mut self, stops: &[char]) -> Expr {
        let start = self.i;
        while self.i < self.s.len() && !stops.contains(&self.s[self.i]) {
            self.i += 1;
        }
        let text: String = self.s[start..self.i].iter().collect();
        if text.is_empty() {
            Vec::new()
        } else {
            vec![Node::Text {
                text,
                normal: false,
            }]
        }
    }

    /// Nodes up to one of `stops` (not consumed) or the end.
    fn expr(&mut self, stops: &[char]) -> Expr {
        if self.depth >= MAX_DEPTH {
            return self.rest_as_text(stops);
        }
        self.depth += 1;
        let mut out: Expr = Vec::new();
        // Whether the last node is an operand a script, fraction or accent can take.
        let mut operand = false;
        // Fractions chained onto the same operand (`a/b/c`), capped like nesting.
        let mut chain = 0usize;
        while let Some(c) = self.peek() {
            if stops.contains(&c) {
                break;
            }
            match c {
                ' ' | '\u{2061}' | '▒' => self.i += 1,
                '/' | '¦' | '∕' | '⊘' if operand && chain < MAX_DEPTH => {
                    self.i += 1;
                    chain += 1;
                    let kind = match c {
                        '/' => FracKind::Bar,
                        '¦' => FracKind::NoBar,
                        '∕' => FracKind::Linear,
                        _ => FracKind::Skewed,
                    };
                    let num = strip(vec![out.pop().expect("an operand")]);
                    let den = self.arg(stops);
                    out.push(Node::Frac { kind, num, den });
                }
                _ => {
                    let before = self.i;
                    match self.operand(stops) {
                        Some(node) => {
                            let node = self.postfix(node, stops);
                            out.push(node);
                            operand = true;
                            chain = 0;
                        }
                        None => {
                            // An operator or a stray character, as typed.
                            if self.i == before {
                                self.i += 1;
                            }
                            let ch = self.s[before];
                            let text = if ch == '\\'
                                && before + 1 < self.s.len()
                                && !self.s[before + 1].is_ascii_alphabetic()
                            {
                                self.i = before + 2;
                                self.s[before + 1].to_string()
                            } else {
                                ch.to_string()
                            };
                            out.push(Node::Text {
                                text,
                                normal: false,
                            });
                            operand = false;
                        }
                    }
                }
            }
        }
        self.depth -= 1;
        merge_text_keep_operands(out)
    }

    /// One operand at the cursor, or `None` (cursor unchanged) when the character there is an operator.
    fn operand(&mut self, stops: &[char]) -> Option<Node> {
        let c = self.peek()?;
        if is_word_char(c) {
            let start = self.i;
            while let Some(c) = self.peek() {
                let decimal = c == '.'
                    && self.i > start
                    && self.s[self.i - 1].is_ascii_digit()
                    && self.s.get(self.i + 1).is_some_and(|d| d.is_ascii_digit());
                if is_word_char(c) || decimal {
                    self.i += 1;
                } else {
                    break;
                }
            }
            let word: String = self.s[start..self.i].iter().collect();
            if FUNCTIONS.contains(&word.as_str()) {
                return Some(self.function(word, stops));
            }
            return Some(Node::Text {
                text: word,
                normal: false,
            });
        }
        if c == '"' {
            let start = self.i + 1;
            let end = self.s[start..]
                .iter()
                .position(|&c| c == '"')
                .map(|p| start + p);
            let text: String = self.s[start..end.unwrap_or(self.s.len())].iter().collect();
            self.i = end.map(|e| e + 1).unwrap_or(self.s.len());
            return Some(Node::Text { text, normal: true });
        }
        if is_opener(c) {
            // `|` inside a `|…|` closes it rather than opening another.
            if (c == '|' || c == '‖') && stops.contains(&c) {
                return None;
            }
            return Some(self.delim());
        }
        if (c == '■' || c == '█') && self.s.get(self.i + 1) == Some(&'(') {
            self.i += 2;
            let mut rows: Vec<Vec<Expr>> = vec![vec![]];
            loop {
                let cell = self.expr(&['&', '@', ')']);
                rows.last_mut().expect("a row").push(cell);
                match self.peek() {
                    Some('&') => self.i += 1,
                    Some('@') => {
                        self.i += 1;
                        rows.push(vec![]);
                    }
                    Some(')') => {
                        self.i += 1;
                        break;
                    }
                    _ => break,
                }
            }
            return Some(if c == '■' {
                Node::Matrix { rows }
            } else {
                Node::EqArray {
                    rows: rows
                        .into_iter()
                        .map(|cells| {
                            let mut row = Vec::new();
                            for (k, cell) in cells.into_iter().enumerate() {
                                if k > 0 {
                                    row.push(Node::Text {
                                        text: "&".into(),
                                        normal: false,
                                    });
                                }
                                row.extend(cell);
                            }
                            merge_text(row)
                        })
                        .collect(),
                }
            });
        }
        if matches!(c, '√' | '∛' | '∜') {
            self.i += 1;
            let deg = match c {
                '∛' => Some(vec![Node::Text {
                    text: "3".into(),
                    normal: false,
                }]),
                '∜' => Some(vec![Node::Text {
                    text: "4".into(),
                    normal: false,
                }]),
                _ => None,
            };
            // `√(n&x)`: a root of degree n.
            if deg.is_none() && self.peek() == Some('(') && self.has_top_level(&'&') {
                self.i += 1;
                let d = self.expr(&['&', ')']);
                if self.peek() == Some('&') {
                    self.i += 1;
                }
                let body = self.expr(&[')']);
                if self.peek() == Some(')') {
                    self.i += 1;
                }
                return Some(Node::Rad { deg: Some(d), body });
            }
            let body = self.arg(stops);
            return Some(Node::Rad { deg, body });
        }
        if is_nary(c) {
            self.i += 1;
            let (mut sub, mut sup) = (None, None);
            loop {
                match self.peek() {
                    Some('_') if sub.is_none() => {
                        self.i += 1;
                        sub = Some(self.arg_with(stops, false));
                    }
                    Some('^') if sup.is_none() => {
                        self.i += 1;
                        sup = Some(self.arg_with(stops, false));
                    }
                    _ => break,
                }
            }
            while self.peek() == Some(' ') {
                self.i += 1;
            }
            if self.peek() == Some('▒') {
                self.i += 1;
            }
            let body = self.body(stops);
            return Some(Node::Nary {
                chr: c,
                under_over: nary_under_over(c),
                sub,
                sup,
                body,
            });
        }
        if matches!(c, '▭' | '⏟' | '⏞' | '⏜' | '⏝') {
            self.i += 1;
            let body = self.arg(stops);
            return Some(match c {
                '▭' => Node::BorderBox { body },
                '⏞' | '⏜' => Node::GroupChr {
                    chr: c,
                    top: true,
                    body,
                },
                _ => Node::GroupChr {
                    chr: c,
                    top: false,
                    body,
                },
            });
        }
        None
    }

    /// Whether the bracket group starting at the cursor holds `c` outside any nested group.
    fn has_top_level(&self, c: &char) -> bool {
        let mut depth = 0i32;
        for &ch in &self.s[self.i..] {
            if is_opener(ch) && ch != '|' {
                depth += 1;
            } else if CLOSERS.contains(&ch) {
                depth -= 1;
                if depth == 0 {
                    return false;
                }
            } else if ch == *c && depth == 1 {
                return true;
            }
        }
        false
    }

    fn delim(&mut self) -> Node {
        let open = self.s[self.i];
        self.i += 1;
        let close = closer_for(open);
        let mut stops: Vec<char> = CLOSERS.to_vec();
        stops.push('│');
        if close == '|' || close == '‖' {
            stops.push(close);
        }
        let mut items = vec![self.expr(&stops)];
        let mut end = String::new();
        loop {
            match self.peek() {
                Some('│') => {
                    self.i += 1;
                    items.push(self.expr(&stops));
                }
                Some(ch) if stops.contains(&ch) => {
                    self.i += 1;
                    if ch != '〗' && ch != '┤' {
                        end.push(ch);
                    }
                    break;
                }
                _ => {
                    // Not closed yet: show the bracket that matches, as Office does while you type.
                    if close != '〗' && close != '┤' {
                        end.push(close);
                    }
                    break;
                }
            }
        }
        Node::Delim {
            open: if open == '〖' || open == '├' {
                String::new()
            } else {
                open.to_string()
            },
            close: end,
            items,
        }
    }

    /// A function name and what it applies to; `lim_(n→∞)` puts the limit under the name.
    fn function(&mut self, word: String, stops: &[char]) -> Node {
        let name_text = vec![Node::Text {
            text: word,
            normal: false,
        }];
        let name = match self.peek() {
            Some('_') | Some('┬') => {
                self.i += 1;
                let lim = self.arg_with(stops, false);
                vec![Node::Limit {
                    upper: false,
                    base: name_text,
                    lim,
                }]
            }
            Some('┴') => {
                self.i += 1;
                let lim = self.arg_with(stops, false);
                vec![Node::Limit {
                    upper: true,
                    base: name_text,
                    lim,
                }]
            }
            _ => name_text,
        };
        while matches!(self.peek(), Some(' ' | '\u{2061}')) {
            self.i += 1;
        }
        let body = self.body(stops);
        Node::Func { name, body }
    }

    /// What an n-ary operator or a function applies to: the next operand with its scripts; brackets stay.
    fn body(&mut self, stops: &[char]) -> Expr {
        if self.depth >= MAX_DEPTH {
            return self.rest_as_text(stops);
        }
        match self.peek() {
            Some(c) if stops.contains(&c) => Vec::new(),
            Some(_) => match self.operand(stops) {
                Some(node) => strip_hidden(vec![self.postfix(node, stops)]),
                None => Vec::new(),
            },
            None => Vec::new(),
        }
    }

    /// A fraction part, script or root argument: the next operand with its scripts (a leading sign included), outer
    /// parentheses dropped.
    fn arg(&mut self, stops: &[char]) -> Expr {
        self.arg_with(stops, true)
    }

    /// [`Self::arg`]; `scripts` false leaves `^` and `_` for the structure the argument belongs to (`∑_(k=0)^n`).
    fn arg_with(&mut self, stops: &[char], scripts: bool) -> Expr {
        if self.depth >= MAX_DEPTH {
            return self.rest_as_text(stops);
        }
        self.depth += 1;
        let r = self.arg_inner(stops, scripts);
        self.depth -= 1;
        r
    }

    fn arg_inner(&mut self, stops: &[char], scripts: bool) -> Expr {
        let mut out = Vec::new();
        if let Some(c @ ('-' | '+' | '−' | '±' | '∓')) = self.peek() {
            self.i += 1;
            out.push(Node::Text {
                text: c.to_string(),
                normal: false,
            });
        }
        match self.peek() {
            Some(c) if stops.contains(&c) => {}
            Some(_) => {
                if let Some(node) = self.operand(stops) {
                    let node = self.postfix_with(node, stops, scripts);
                    if out.is_empty() {
                        return strip(vec![node]);
                    }
                    out.push(node);
                }
            }
            None => {}
        }
        merge_text(out)
    }

    /// Scripts, limits and accents after an operand.
    fn postfix(&mut self, node: Node, stops: &[char]) -> Node {
        self.postfix_with(node, stops, true)
    }

    fn postfix_with(&mut self, mut node: Node, stops: &[char], scripts: bool) -> Node {
        // Each script or accent wraps the node once more; past the cap the rest is read as typed.
        for _ in 0..MAX_DEPTH {
            match self.peek() {
                Some('^') | Some('_') if scripts => {
                    let is_sup = self.peek() == Some('^');
                    self.i += 1;
                    let a = self.arg_with(stops, false);
                    node = match node {
                        Node::Script {
                            base,
                            sub,
                            sup: None,
                        } if is_sup => Node::Script {
                            base,
                            sub,
                            sup: Some(a),
                        },
                        Node::Script {
                            base,
                            sub: None,
                            sup,
                        } if !is_sup => Node::Script {
                            base,
                            sub: Some(a),
                            sup,
                        },
                        other => Node::Script {
                            base: strip_hidden(vec![other]),
                            sub: (!is_sup).then(|| a.clone()),
                            sup: is_sup.then_some(a),
                        },
                    };
                }
                Some(c @ ('┬' | '┴')) if scripts => {
                    self.i += 1;
                    let lim = self.arg_with(stops, false);
                    node = Node::Limit {
                        upper: c == '┴',
                        base: strip_hidden(vec![node]),
                        lim,
                    };
                }
                Some(c) if is_combining(c) => {
                    self.i += 1;
                    let body = strip_hidden(vec![node]);
                    node = match c {
                        '\u{305}' => Node::Bar { top: true, body },
                        '\u{332}' => Node::Bar { top: false, body },
                        _ => Node::Accent { chr: c, body },
                    };
                }
                _ => return node,
            }
        }
        node
    }
}

/// [`merge_text`] for a sequence where an operand's text (a word the parser built) must not join the operator before
/// it in the model; joined only at the end, so a fraction still finds its numerator. Here the merge runs after the
/// sequence is complete, so joining is safe.
fn merge_text_keep_operands(expr: Expr) -> Expr {
    merge_text(expr)
}
