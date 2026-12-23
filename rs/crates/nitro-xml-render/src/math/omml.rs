// SPDX-License-Identifier: MIT
//! Office Math (OMML, ECMA-376 Part 1 §22.1): writing an [`Expr`] as the `m:oMath` both formats save, and reading one
//! from a file back into the model.

use nitro_xml_opc::xml::{ns, Element, Node as XmlNode};

use super::{Expr, FracKind, Node};

/// The host's own run properties inside each `m:r` (PowerPoint's `a:rPr`, Word's `w:rPr`), so the equation's font is
/// the one the app writes: given whether the run is upright (a function name or plain text) rather than italic math.
pub type OmmlRunProps<'a> = &'a dyn Fn(bool) -> String;

/// `expr` as OMML with the `m:` prefix (declared by the part it goes in). `display` wraps it in `m:oMathPara`, an
/// equation on its own line.
pub fn to_omml(expr: &[Node], display: bool, rpr: OmmlRunProps) -> String {
    let mut out = String::new();
    if display {
        out.push_str("<m:oMathPara>");
    }
    out.push_str("<m:oMath>");
    write_expr(expr, rpr, false, &mut out);
    out.push_str("</m:oMath>");
    if display {
        out.push_str("</m:oMathPara>");
    }
    out
}

fn esc(s: &str, attr: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

fn write_expr(expr: &[Node], rpr: OmmlRunProps, upright: bool, out: &mut String) {
    for node in expr {
        write_node(node, rpr, upright, out);
    }
}

fn arg(tag: &str, expr: &[Node], rpr: OmmlRunProps, upright: bool, out: &mut String) {
    if expr.is_empty() {
        out.push_str(&format!("<m:{tag}/>"));
        return;
    }
    out.push_str(&format!("<m:{tag}>"));
    write_expr(expr, rpr, upright, out);
    out.push_str(&format!("</m:{tag}>"));
}

fn val(tag: &str, v: &str) -> String {
    format!(r#"<m:{tag} m:val="{}"/>"#, esc(v, true))
}

fn write_node(node: &Node, rpr: OmmlRunProps, upright: bool, out: &mut String) {
    match node {
        Node::Text { text, normal } => {
            out.push_str("<m:r>");
            if *normal {
                out.push_str("<m:rPr><m:nor/></m:rPr>");
            } else if upright {
                out.push_str("<m:rPr><m:sty m:val=\"p\"/></m:rPr>");
            }
            out.push_str(&rpr(*normal || upright));
            let space = if text.starts_with(' ') || text.ends_with(' ') {
                r#" xml:space="preserve""#
            } else {
                ""
            };
            out.push_str(&format!("<m:t{space}>{}</m:t></m:r>", esc(text, false)));
        }
        Node::Frac { kind, num, den } => {
            out.push_str("<m:f>");
            let t = match kind {
                FracKind::Bar => None,
                FracKind::NoBar => Some("noBar"),
                FracKind::Linear => Some("lin"),
                FracKind::Skewed => Some("skw"),
            };
            if let Some(t) = t {
                out.push_str(&format!("<m:fPr>{}</m:fPr>", val("type", t)));
            }
            arg("num", num, rpr, upright, out);
            arg("den", den, rpr, upright, out);
            out.push_str("</m:f>");
        }
        Node::Script { base, sub, sup } => {
            let tag = match (sub, sup) {
                (Some(_), Some(_)) => "sSubSup",
                (Some(_), None) => "sSub",
                (None, Some(_)) => "sSup",
                (None, None) => {
                    write_expr(base, rpr, upright, out);
                    return;
                }
            };
            out.push_str(&format!("<m:{tag}>"));
            arg("e", base, rpr, upright, out);
            if let Some(s) = sub {
                arg("sub", s, rpr, upright, out);
            }
            if let Some(s) = sup {
                arg("sup", s, rpr, upright, out);
            }
            out.push_str(&format!("</m:{tag}>"));
        }
        Node::Rad { deg, body } => {
            out.push_str("<m:rad>");
            match deg {
                Some(d) => arg("deg", d, rpr, upright, out),
                None => out.push_str(&format!(
                    "<m:radPr>{}</m:radPr><m:deg/>",
                    val("degHide", "1")
                )),
            }
            arg("e", body, rpr, upright, out);
            out.push_str("</m:rad>");
        }
        Node::Nary {
            chr,
            under_over,
            sub,
            sup,
            body,
        } => {
            out.push_str("<m:nary><m:naryPr>");
            if *chr != '∫' {
                out.push_str(&val("chr", &chr.to_string()));
            }
            out.push_str(&val(
                "limLoc",
                if *under_over { "undOvr" } else { "subSup" },
            ));
            if sub.is_none() {
                out.push_str(&val("subHide", "1"));
            }
            if sup.is_none() {
                out.push_str(&val("supHide", "1"));
            }
            out.push_str("</m:naryPr>");
            arg("sub", sub.as_deref().unwrap_or(&[]), rpr, upright, out);
            arg("sup", sup.as_deref().unwrap_or(&[]), rpr, upright, out);
            arg("e", body, rpr, upright, out);
            out.push_str("</m:nary>");
        }
        Node::Delim { open, close, items } => {
            out.push_str("<m:d>");
            let mut pr = String::new();
            if open != "(" {
                pr.push_str(&val("begChr", open));
            }
            if close != ")" {
                pr.push_str(&val("endChr", close));
            }
            if !pr.is_empty() {
                out.push_str(&format!("<m:dPr>{pr}</m:dPr>"));
            }
            for item in items {
                arg("e", item, rpr, upright, out);
            }
            out.push_str("</m:d>");
        }
        Node::Matrix { rows } => {
            out.push_str("<m:m>");
            for row in rows {
                out.push_str("<m:mr>");
                for cell in row {
                    arg("e", cell, rpr, upright, out);
                }
                out.push_str("</m:mr>");
            }
            out.push_str("</m:m>");
        }
        Node::EqArray { rows } => {
            out.push_str("<m:eqArr>");
            for row in rows {
                arg("e", row, rpr, upright, out);
            }
            out.push_str("</m:eqArr>");
        }
        Node::Accent { chr, body } => {
            out.push_str("<m:acc>");
            if *chr != '\u{302}' {
                out.push_str(&format!(
                    "<m:accPr>{}</m:accPr>",
                    val("chr", &chr.to_string())
                ));
            }
            arg("e", body, rpr, upright, out);
            out.push_str("</m:acc>");
        }
        Node::Bar { top, body } => {
            out.push_str("<m:bar>");
            if *top {
                out.push_str(&format!("<m:barPr>{}</m:barPr>", val("pos", "top")));
            }
            arg("e", body, rpr, upright, out);
            out.push_str("</m:bar>");
        }
        Node::Func { name, body } => {
            out.push_str("<m:func>");
            arg("fName", name, rpr, true, out);
            arg("e", body, rpr, upright, out);
            out.push_str("</m:func>");
        }
        Node::Limit { upper, base, lim } => {
            let tag = if *upper { "limUpp" } else { "limLow" };
            out.push_str(&format!("<m:{tag}>"));
            arg("e", base, rpr, upright, out);
            arg("lim", lim, rpr, upright, out);
            out.push_str(&format!("</m:{tag}>"));
        }
        Node::BorderBox { body } => {
            out.push_str("<m:borderBox>");
            arg("e", body, rpr, upright, out);
            out.push_str("</m:borderBox>");
        }
        Node::GroupChr { chr, top, body } => {
            out.push_str("<m:groupChr><m:groupChrPr>");
            if *chr != '⏟' {
                out.push_str(&val("chr", &chr.to_string()));
            }
            if *top {
                out.push_str(&val("pos", "top"));
                out.push_str(&val("vertJc", "bot"));
            }
            out.push_str("</m:groupChrPr>");
            arg("e", body, rpr, upright, out);
            out.push_str("</m:groupChr>");
        }
    }
}

/// An equation read from a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmmlRead {
    pub expr: Expr,
    /// Whether it is laid out on its own line (`m:oMathPara`).
    pub display: bool,
    /// False when the file has something the model does not cover (it is read as its text): writing the model back
    /// would change the equation.
    pub lossless: bool,
}

/// Nesting deeper than this is read as its text (a guard for the WASM stack).
const MAX_DEPTH: usize = 64;

fn is_m(el: &Element, local: &str) -> bool {
    el.ns.as_deref() == Some(ns::M) && el.local == local
}

fn kids(el: &Element) -> impl Iterator<Item = &Element> {
    el.children.iter().filter_map(|c| match c {
        XmlNode::Element(e) => Some(e),
        _ => None,
    })
}

fn child<'a>(el: &'a Element, local: &str) -> Option<&'a Element> {
    kids(el).find(|e| is_m(e, local))
}

/// `m:val` of `pr/local` (any prefix: the attribute's local name is `val`).
fn pr_val(el: &Element, pr: &str, local: &str) -> Option<String> {
    let p = child(el, pr)?;
    let v = child(p, local)?;
    Some(
        v.attrs
            .iter()
            .find(|a| a.local == "val")
            .map(|a| a.value.clone())
            .unwrap_or_default(),
    )
}

fn on(v: Option<String>) -> bool {
    // A bare `<m:degHide/>` is on; `0`, `off` and `false` are off.
    v.is_some_and(|v| !matches!(v.as_str(), "0" | "off" | "false"))
}

/// Read `m:oMathPara` or `m:oMath` (or a wrapper that holds one, such as PowerPoint's `a14:m`).
pub fn from_omml(el: &Element) -> OmmlRead {
    let mut r = Reader { lossless: true };
    if is_m(el, "oMathPara") {
        let maths: Vec<&Element> = kids(el).filter(|e| is_m(e, "oMath")).collect();
        if maths.len() > 1 {
            r.lossless = false;
        }
        let mut expr = Vec::new();
        for (k, m) in maths.iter().enumerate() {
            if k > 0 {
                expr.push(Node::Text {
                    text: " ".into(),
                    normal: false,
                });
            }
            expr.extend(r.expr(m, 0));
        }
        return OmmlRead {
            expr: merge(expr),
            display: true,
            lossless: r.lossless,
        };
    }
    if is_m(el, "oMath") {
        let expr = r.expr(el, 0);
        return OmmlRead {
            expr,
            display: false,
            lossless: r.lossless,
        };
    }
    for k in kids(el) {
        if is_m(k, "oMathPara") || is_m(k, "oMath") {
            return from_omml(k);
        }
    }
    OmmlRead {
        expr: Vec::new(),
        display: false,
        lossless: false,
    }
}

/// MathML for an equation in a file: what the painters draw.
pub fn omml_to_mathml(el: &Element) -> Option<String> {
    let read = from_omml(el);
    if read.expr.is_empty() {
        return None;
    }
    Some(super::to_mathml(&read.expr, read.display))
}

fn merge(expr: Expr) -> Expr {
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

struct Reader {
    lossless: bool,
}

impl Reader {
    /// The math content of `el` (an `m:e`, `m:num` and the like).
    fn expr(&mut self, el: &Element, depth: usize) -> Expr {
        if depth > MAX_DEPTH {
            self.lossless = false;
            return vec![Node::Text {
                text: el.text_content(),
                normal: false,
            }];
        }
        let mut out = Vec::new();
        for k in kids(el) {
            if k.ns.as_deref() != Some(ns::M) {
                // The host's own run markup (`w:r` in a Word equation, bookmarks): read as text if it has any.
                let t = k.text_content();
                if !t.is_empty() {
                    self.lossless = false;
                    out.push(Node::Text {
                        text: t,
                        normal: true,
                    });
                }
                continue;
            }
            if k.local.ends_with("Pr") {
                continue;
            }
            if let Some(n) = self.node(k, depth + 1) {
                out.push(n);
            }
        }
        merge(out)
    }

    fn opt(&mut self, el: &Element, local: &str, depth: usize) -> Expr {
        child(el, local)
            .map(|c| self.expr(c, depth))
            .unwrap_or_default()
    }

    fn node(&mut self, el: &Element, depth: usize) -> Option<Node> {
        let n = match el.local.as_str() {
            "r" => {
                let text: String = kids(el)
                    .filter(|e| is_m(e, "t"))
                    .map(Element::text_content)
                    .collect();
                if text.is_empty() {
                    return None;
                }
                let normal = child(el, "rPr")
                    .is_some_and(|p| child(p, "nor").is_some_and(|n| on(Some(attr_val(n)))));
                Node::Text { text, normal }
            }
            "f" => {
                let kind = match pr_val(el, "fPr", "type").as_deref() {
                    Some("noBar") => FracKind::NoBar,
                    Some("lin") => FracKind::Linear,
                    Some("skw") => FracKind::Skewed,
                    _ => FracKind::Bar,
                };
                Node::Frac {
                    kind,
                    num: self.opt(el, "num", depth),
                    den: self.opt(el, "den", depth),
                }
            }
            "sSup" => Node::Script {
                base: self.opt(el, "e", depth),
                sub: None,
                sup: Some(self.opt(el, "sup", depth)),
            },
            "sSub" => Node::Script {
                base: self.opt(el, "e", depth),
                sub: Some(self.opt(el, "sub", depth)),
                sup: None,
            },
            "sSubSup" => Node::Script {
                base: self.opt(el, "e", depth),
                sub: Some(self.opt(el, "sub", depth)),
                sup: Some(self.opt(el, "sup", depth)),
            },
            "rad" => {
                let hide = on(pr_val(el, "radPr", "degHide"));
                let deg = self.opt(el, "deg", depth);
                Node::Rad {
                    deg: (!hide && !deg.is_empty()).then_some(deg),
                    body: self.opt(el, "e", depth),
                }
            }
            "nary" => {
                let chr = pr_val(el, "naryPr", "chr")
                    .and_then(|v| v.chars().next())
                    .unwrap_or('∫');
                let under_over = match pr_val(el, "naryPr", "limLoc").as_deref() {
                    Some("undOvr") => true,
                    Some("subSup") => false,
                    _ => super::nary_under_over(chr),
                };
                let sub_hide = on(pr_val(el, "naryPr", "subHide"));
                let sup_hide = on(pr_val(el, "naryPr", "supHide"));
                let sub = self.opt(el, "sub", depth);
                let sup = self.opt(el, "sup", depth);
                Node::Nary {
                    chr,
                    under_over,
                    sub: (!sub_hide && !sub.is_empty()).then_some(sub),
                    sup: (!sup_hide && !sup.is_empty()).then_some(sup),
                    body: self.opt(el, "e", depth),
                }
            }
            "d" => {
                let open = pr_val(el, "dPr", "begChr").unwrap_or_else(|| "(".into());
                let close = pr_val(el, "dPr", "endChr").unwrap_or_else(|| ")".into());
                if pr_val(el, "dPr", "sepChr").is_some_and(|s| s != "│") {
                    self.lossless = false;
                }
                let items: Vec<Expr> = kids(el)
                    .filter(|e| is_m(e, "e"))
                    .map(|e| self.expr(e, depth))
                    .collect();
                Node::Delim {
                    open,
                    close,
                    items: if items.is_empty() {
                        vec![vec![]]
                    } else {
                        items
                    },
                }
            }
            "m" => Node::Matrix {
                rows: kids(el)
                    .filter(|e| is_m(e, "mr"))
                    .map(|r| {
                        kids(r)
                            .filter(|e| is_m(e, "e"))
                            .map(|e| self.expr(e, depth))
                            .collect()
                    })
                    .collect(),
            },
            "eqArr" => Node::EqArray {
                rows: kids(el)
                    .filter(|e| is_m(e, "e"))
                    .map(|e| self.expr(e, depth))
                    .collect(),
            },
            "acc" => Node::Accent {
                chr: pr_val(el, "accPr", "chr")
                    .and_then(|v| v.chars().next())
                    .unwrap_or('\u{302}'),
                body: self.opt(el, "e", depth),
            },
            "bar" => Node::Bar {
                top: pr_val(el, "barPr", "pos").as_deref() == Some("top"),
                body: self.opt(el, "e", depth),
            },
            "func" => Node::Func {
                name: self.opt(el, "fName", depth),
                body: self.opt(el, "e", depth),
            },
            "limLow" | "limUpp" => Node::Limit {
                upper: el.local == "limUpp",
                base: self.opt(el, "e", depth),
                lim: self.opt(el, "lim", depth),
            },
            "borderBox" => Node::BorderBox {
                body: self.opt(el, "e", depth),
            },
            "groupChr" => {
                let top = pr_val(el, "groupChrPr", "pos").as_deref() == Some("top");
                Node::GroupChr {
                    chr: pr_val(el, "groupChrPr", "chr")
                        .and_then(|v| v.chars().next())
                        .unwrap_or('⏟'),
                    top,
                    body: self.opt(el, "e", depth),
                }
            }
            // An invisible box only groups: its content stands in its place.
            "box" | "phant" => {
                self.lossless = false;
                let e = self.opt(el, "e", depth);
                return Some(Node::Delim {
                    open: String::new(),
                    close: String::new(),
                    items: vec![e],
                });
            }
            "oMath" => {
                let e = self.expr(el, depth);
                return Some(Node::Delim {
                    open: String::new(),
                    close: String::new(),
                    items: vec![e],
                });
            }
            _ => {
                // `m:sPre` and anything newer: its text, so nothing is hidden.
                self.lossless = false;
                let t = el.text_content();
                if t.is_empty() {
                    return None;
                }
                Node::Text {
                    text: t,
                    normal: false,
                }
            }
        };
        Some(n)
    }
}

fn attr_val(el: &Element) -> String {
    el.attrs
        .iter()
        .find(|a| a.local == "val")
        .map(|a| a.value.clone())
        .unwrap_or_else(|| "1".into())
}
