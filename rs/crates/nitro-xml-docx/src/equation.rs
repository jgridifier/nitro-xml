// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/equation.ts; changes listed in PROVENANCE.md.

use serde_json::{json, Value};

use nitro_xml_opc::xml::Element;

use crate::xml_util::serialize_element;

const MATH_NS: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/math",
    "http://purl.oclc.org/ooxml/officeDocument/math",
];

pub fn is_equation_element(element: &Element) -> bool {
    let ns = element.ns.as_deref().unwrap_or("");
    MATH_NS.contains(&ns) && (element.local == "oMath" || element.local == "oMathPara")
}

pub fn parse_equation(element: &Element) -> Option<Value> {
    if !is_equation_element(element) {
        return None;
    }
    let display = element.local == "oMathPara";
    Some(json!({
        "text": "",
        "equation": {
            "omml": serialize_element(element),
            "display": display,
        }
    }))
}

/// Namespaces a run's saved OMML uses ([`serialize_element`] writes these prefixes without declaring them).
const OMML_WRAP_OPEN: &str = concat!(
    r#"<w:r xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
    r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" "#,
    r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math" "#,
    r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">"#
);

/// The `m:oMath` / `m:oMathPara` element an equation run's `omml` holds, `None` when it is not one.
pub fn omml_element(omml: &str) -> Option<Element> {
    let doc = nitro_xml_opc::xml::parse_xml_str(&format!("{OMML_WRAP_OPEN}{omml}</w:r>")).ok()?;
    doc.root
        .children
        .iter()
        .find_map(|n| match n {
            nitro_xml_opc::xml::Node::Element(e) => Some(e.clone()),
            _ => None,
        })
        .filter(is_equation_element)
}
