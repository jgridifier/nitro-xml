// SPDX-License-Identifier: MIT
//! Equation shapes at save time (#1441): the text body becomes one paragraph holding the equation as Office Math, and
//! the shape goes in an `mc:AlternateContent` as PowerPoint saves one: the Choice (`Requires="a14"`) holds it, the
//! Fallback a copy with the equation's linear text for apps that have no equations.

use nitro_xml_opc::xml::{ns, parse_xml_str, Element, Node};

use super::slide_xml::{child_mut, set_attr};
use crate::edit::equation::EquationSnap;
use crate::edit::host::EditableElement;

const A14: &str = "http://schemas.microsoft.com/office/drawing/2010/main";

fn parse(xml: &str) -> Option<Element> {
    parse_xml_str(xml).ok().map(|d| d.root)
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The run properties PowerPoint puts in an equation's runs: Cambria Math, italic for math, upright for names and text.
fn run_props(upright: bool) -> String {
    format!(
        r#"<a:rPr lang="en-US" i="{}"><a:latin typeface="Cambria Math" panose="02040503050406030204" pitchFamily="18" charset="0"/></a:rPr>"#,
        if upright { 0 } else { 1 }
    )
}

/// `shape`'s text body with its paragraphs replaced by `p`.
fn replace_paragraphs(shape: &mut Element, p: Element) {
    let Some(tx) = child_mut(shape, "txBody", ns::P) else {
        return;
    };
    tx.children.retain(
        |c| !matches!(c, Node::Element(e) if e.ns.as_deref() == Some(ns::A) && e.local == "p"),
    );
    tx.children.push(Node::Element(p));
}

/// `shape` (an equation text box as the model wrote it) with its text body set to `q` and wrapped for the save.
pub(super) fn equation_shape(mut shape: Element, q: &EquationSnap) -> Element {
    let expr = nitro_xml_render::math::parse_linear(&q.linear);
    if expr.is_empty() {
        return shape;
    }
    let omml = nitro_xml_render::math::to_omml(&expr, q.display, &run_props);
    let p = parse(&format!(
        r#"<a:p xmlns:a="{}" xmlns:a14="{A14}" xmlns:m="{}"><a14:m>{omml}</a14:m></a:p>"#,
        ns::A,
        ns::M
    ));
    let Some(p) = p else {
        return shape;
    };
    replace_paragraphs(&mut shape, p);
    // The box grows with the equation instead of wrapping it.
    if let Some(body_pr) =
        child_mut(&mut shape, "txBody", ns::P).and_then(|tx| child_mut(tx, "bodyPr", ns::A))
    {
        set_attr(body_pr, "wrap", "none");
        let fits = body_pr.children.iter().any(
            |c| matches!(c, Node::Element(e) if matches!(e.local.as_str(), "spAutoFit" | "normAutofit" | "noAutofit")),
        );
        if !fits {
            if let Some(fit) = parse(&format!(r#"<a:spAutoFit xmlns:a="{}"/>"#, ns::A)) {
                body_pr.children.push(Node::Element(fit));
            }
        }
    }
    wrap(shape, &q.linear)
}

/// An equation shape the model did not change but that is not in an `mc:AlternateContent` (a copy of one), wrapped. One whose
/// paragraph has its own keeps it as it is: two of them, one in the other, say nothing more.
pub(super) fn wrap_equation_shape(shape: Element, el: &EditableElement) -> Element {
    fn holds_alternate(el: &Element) -> bool {
        el.children.iter().any(|c| match c {
            Node::Element(e) => e.local == "AlternateContent" || holds_alternate(e),
            _ => false,
        })
    }
    match &el.equation {
        Some(_) if holds_alternate(&shape) => shape,
        Some(q) => wrap(shape, &q.linear),
        None => shape,
    }
}

fn wrap(shape: Element, linear: &str) -> Element {
    let mut fallback = shape.clone();
    if let Some(p) = parse(&format!(
        r#"<a:p xmlns:a="{}"><a:r><a:rPr lang="en-US"/><a:t>{}</a:t></a:r></a:p>"#,
        ns::A,
        esc(linear)
    )) {
        replace_paragraphs(&mut fallback, p);
    }
    let Some(mut alt) = parse(&format!(
        r#"<mc:AlternateContent xmlns:mc="{}"><mc:Choice Requires="a14"/><mc:Fallback/></mc:AlternateContent>"#,
        ns::MC
    )) else {
        return shape;
    };
    let mut shape = Some(shape);
    let mut fallback = Some(fallback);
    for c in &mut alt.children {
        if let Node::Element(b) = c {
            match b.local.as_str() {
                "Choice" => b.children.extend(shape.take().map(Node::Element)),
                "Fallback" => b.children.extend(fallback.take().map(Node::Element)),
                _ => {}
            }
        }
    }
    alt
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: an equation shape saved without the Choice/Fallback PowerPoint writes, its runs without Cambria Math, or
    // the linear text missing from the Fallback older apps show.
    #[test]
    fn catches_equation_shape_saved_unlike_powerpoint() {
        let shape = parse(&format!(
            r#"<p:sp xmlns:p="{}" xmlns:a="{}"><p:nvSpPr><p:cNvPr id="5" name="TextBox 4"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr wrap="square"/><a:lstStyle/><a:p><a:r><a:t>a/b</a:t></a:r></a:p></p:txBody></p:sp>"#,
            ns::P,
            ns::A
        ))
        .expect("shape");
        let q = EquationSnap {
            linear: "a/b".into(),
            display: true,
            dirty: true,
        };
        let alt = equation_shape(shape, &q);
        assert_eq!(alt.local, "AlternateContent");
        let xml = super::super::slide_xml::write_xml(&alt);
        assert!(xml.contains(r#"Requires="a14""#), "{xml}");
        assert!(xml.contains("<a14:m><m:oMathPara"), "{xml}");
        assert!(
            xml.contains("<m:f><m:num><m:r><a:rPr i=\"1\" lang=\"en-US\"><a:latin "),
            "{xml}"
        );
        assert!(xml.contains(r#"typeface="Cambria Math""#), "{xml}");
        assert!(
            xml.contains(r#"<a:bodyPr wrap="none"><a:spAutoFit/></a:bodyPr>"#),
            "{xml}"
        );
        assert!(
            xml.contains("<mc:Fallback><p:sp>") && xml.contains("<a:t>a/b</a:t>"),
            "{xml}"
        );
    }
}
