// SPDX-License-Identifier: MIT
//! Minimal inline OMML → MathML for visual parity on simple `m:t` equations (#27).

use nitro_xml_opc::xml::{ns, Element, Node};

/// MathML for an equation in a text body: `m:oMath`, `m:oMathPara`, or PowerPoint's `a14:m` wrapper around one
/// (#1441). An equation that is only text keeps the single-token form painted before the equation engine.
pub fn equation_mathml(el: &Element) -> Option<String> {
    let read = nitro_xml_render::math::from_omml(el);
    match read.expr.as_slice() {
        [] => None,
        [nitro_xml_render::math::Node::Text { .. }] => simple_omml_to_mathml(el),
        expr => Some(nitro_xml_render::math::to_mathml(expr, read.display)),
    }
}

/// Whether `el` is an equation in a paragraph: `m:oMath` / `m:oMathPara`, or PowerPoint's `a14:m` that holds one.
pub fn is_equation(el: &Element) -> bool {
    if el.ns.as_deref() == Some(ns::M) {
        return matches!(el.local.as_str(), "oMath" | "oMathPara");
    }
    el.local == "m"
        && el
            .ns
            .as_deref()
            .is_some_and(|u| u.contains("drawing/2010/main"))
}

/// A text body that is one equation (Insert > Equation's text box), as its linear text (#1441).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DumpEquation {
    pub linear: String,
    /// On its own line (`m:oMathPara`).
    pub display: bool,
    /// False when the equation has something the model does not cover: it is shown but not rewritten.
    pub lossless: bool,
}

/// The equation `tx_body` holds when it holds nothing else: one paragraph whose only content is an equation.
pub fn sole_equation(tx_body: &Element) -> Option<DumpEquation> {
    let mut found: Option<&Element> = None;
    for p in tx_body.children.iter().filter_map(|c| match c {
        Node::Element(e) if e.ns.as_deref() == Some(ns::A) && e.local == "p" => Some(e),
        _ => None,
    }) {
        for c in &p.children {
            let Node::Element(e) = c else { continue };
            if is_equation(e) {
                if found.is_some() {
                    return None;
                }
                found = Some(e);
            } else {
                // Paragraph properties and empty runs go with an equation; anything else is more text.
                let a = e.ns.as_deref() == Some(ns::A);
                let props = a && matches!(e.local.as_str(), "pPr" | "endParaRPr");
                let empty_run = a && e.local == "r" && e.text_content().trim().is_empty();
                if !props && !empty_run {
                    return None;
                }
            }
        }
    }
    let read = nitro_xml_render::math::from_omml(found?);
    if read.expr.is_empty() {
        return None;
    }
    Some(DumpEquation {
        linear: nitro_xml_render::math::to_linear(&read.expr),
        display: read.display,
        lossless: read.lossless,
    })
}

/// Build MathML for a simple inline `m:oMath` tree (single-variable fixtures).
pub fn simple_omml_to_mathml(omml: &Element) -> Option<String> {
    let text = collect_omml_plain_text(omml);
    if text.is_empty() {
        return None;
    }
    let escaped = escape_xml_text(&text);
    Some(format!(
        r#"<math xmlns="http://www.w3.org/1998/Math/MathML"><mi>{escaped}</mi></math>"#
    ))
}

fn collect_omml_plain_text(el: &Element) -> String {
    let mut out = String::new();
    walk_omml(el, &mut out);
    out
}

fn walk_omml(el: &Element, out: &mut String) {
    if el.ns.as_deref() == Some(ns::M) && el.local == "t" {
        out.push_str(&el.text_content());
    }
    for child in &el.children {
        if let Node::Element(e) = child {
            walk_omml(e, out);
        }
    }
}

fn escape_xml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use nitro_xml_opc::xml::parse_xml_str;

    // Catches: an equation PowerPoint saved (inside `a14:m`) painted as flat text, or not at all, instead of built up
    // (the fraction stacked, the root drawn), and a one-letter equation changing from how it painted before.
    #[test]
    fn catches_powerpoint_equation_painted_flat() {
        let omml = nitro_xml_render::math::to_omml(
            &nitro_xml_render::math::parse_linear("x=(-b±√(b^2-4ac))/2a"),
            true,
            &|_| {
                r#"<a:rPr lang="en-US" i="1"><a:latin typeface="Cambria Math"/></a:rPr>"#.to_owned()
            },
        );
        let xml = format!(
            r#"<a:p xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><a14:m>{omml}</a14:m></a:p>"#
        );
        let doc = parse_xml_str(&xml).expect("parses");
        let m = doc
            .root
            .children
            .iter()
            .find_map(|c| match c {
                Node::Element(e) => Some(e),
                _ => None,
            })
            .expect("a14:m");
        assert!(is_equation(m));
        let mathml = equation_mathml(m).expect("painted");
        assert!(
            mathml.contains("<mfrac>") && mathml.contains("<msqrt>"),
            "{mathml}"
        );
        assert!(mathml.contains(r#"displaystyle="true""#));

        let one = parse_xml_str(
            r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x</m:t></m:r></m:oMath>"#,
        )
        .expect("parses");
        assert_eq!(
            equation_mathml(&one.root).as_deref(),
            Some(r#"<math xmlns="http://www.w3.org/1998/Math/MathML"><mi>x</mi></math>"#)
        );
    }
}
