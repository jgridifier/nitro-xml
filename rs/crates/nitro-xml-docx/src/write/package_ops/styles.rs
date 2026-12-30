// SPDX-License-Identifier: MIT
//! Styles an edit adds to `word/styles.xml`.

use nitro_xml_opc::xml::{parse_xml_str, Element, Node};
use serde_json::Value;

use super::package::{PackageEdit, DOCUMENT};
use crate::table_style_gallery::{style_xml, TABLE_NORMAL};
use crate::xml_util::{get_w, named_w, ElementExt};

const STYLES: &str = "word/styles.xml";
const STYLES_CT: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml";
const STYLES_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// The root of `word/styles.xml`, made with Word's defaults when the package has none.
pub(super) fn root<'p>(package: &'p mut PackageEdit<'_>) -> Result<&'p mut Element, String> {
    if !package.has(STYLES) {
        package.put_part(
            STYLES,
            &crate::default_styles::default_styles_xml(),
            STYLES_CT,
        )?;
        package.relate(DOCUMENT, STYLES_REL, "styles.xml", false)?;
    }
    package
        .part(STYLES)?
        .ok_or_else(|| "word/styles.xml missing".to_owned())
}

/// Add the `w:style` element `xml` unless the document has a style of that id.
pub(super) fn add(root: &mut Element, id: &str, xml: &str) -> Result<(), String> {
    let has = root
        .element_children()
        .iter()
        .any(|s| named_w(s, "style") && get_w(Some(s), "styleId").as_deref() == Some(id));
    if has {
        return Ok(());
    }
    let mut doc = parse_xml_str(&format!(r#"<w:styles xmlns:w="{W}">{xml}</w:styles>"#))
        .map_err(|e| e.to_string())?;
    root.children.append(&mut doc.root.children);
    Ok(())
}

/// Add the styles of the `w:styles` element `added` that `root` does not have.
pub(super) fn add_all(root: &mut Element, mut added: Element) {
    let id = |n: &Node| match n {
        Node::Element(e) if named_w(e, "style") => get_w(Some(e), "styleId"),
        _ => None,
    };
    let had: std::collections::HashSet<String> = root.children.iter().filter_map(id).collect();
    root.children.extend(
        std::mem::take(&mut added.children)
            .into_iter()
            .filter(|n| id(n).is_some_and(|id| !had.contains(&id))),
    );
}

/// `{"op":"tableStyle","id","colors"}`: a built-in table style in the theme colours `colors`.
pub(super) fn table_style(package: &mut PackageEdit<'_>, op: &Value) -> Result<(), String> {
    let id = op.get("id").and_then(Value::as_str).unwrap_or("");
    let colors: Vec<String> = op
        .get("colors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| Some(c.as_str()?.to_owned()))
        .collect();
    let xml = style_xml(id, &colors).ok_or_else(|| format!("unknown table style {id:?}"))?;
    let root = root(package)?;
    add(root, "TableNormal", TABLE_NORMAL)?;
    add(root, id, &xml)
}
