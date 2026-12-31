// SPDX-License-Identifier: MIT
//! Styles an edit adds to `word/styles.xml`.

use nitro_xml_opc::xml::{parse_xml_str, Element, Node};
use serde_json::Value;

use super::package::{PackageEdit, DOCUMENT};
use crate::edit::multilevel::heading_style;
use crate::edit::numbering::MAX_LEVEL;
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

/// `{"op":"headingList","numId","numbering":<w:numbering with the list>}`: the headings are numbered by that list; with a
/// null `numId` by none.
pub(super) fn heading_list(package: &mut PackageEdit<'_>, op: &Value) -> Result<(), String> {
    let num = op.get("numId").and_then(Value::as_i64);
    if let Some(xml) = op.get("numbering").and_then(Value::as_str) {
        super::story::add_lists(package, xml)?;
    }
    let root = root(package)?;
    for level in 0..=MAX_LEVEL {
        let id = heading_style(level);
        if let (Some(_), Some(xml)) = (num, crate::default_styles::builtin_paragraph_style_xml(&id))
        {
            add(root, &id, &xml)?;
        }
        if let Some(style) = style_of(root, &id) {
            number_style(style, num.map(|num| (num, level)))?;
        }
    }
    // The title of the contents looks like a heading and is none: list 0 keeps it out.
    if let Some(style) = style_of(root, "TOCHeading") {
        number_style(style, num.map(|_| (0, 0)))?;
    }
    Ok(())
}

fn style_of<'a>(root: &'a mut Element, id: &str) -> Option<&'a mut Element> {
    root.children.iter_mut().find_map(|n| match n {
        Node::Element(e)
            if named_w(e, "style") && get_w(Some(e), "styleId").as_deref() == Some(id) =>
        {
            Some(e)
        }
        _ => None,
    })
}

/// Give the style `w:numPr` for `list` (`numId` and level), or take away the one it has.
fn number_style(style: &mut Element, list: Option<(i64, i64)>) -> Result<(), String> {
    let place = |children: &[Node], before: &[&str]| {
        let stands = |n: &Node| matches!(n, Node::Element(e) if before.contains(&&*e.local));
        children.iter().rposition(stands).map_or(0, |i| i + 1)
    };
    let props = |n: &Node| matches!(n, Node::Element(e) if named_w(e, "pPr"));
    if !style.children.iter().any(props) {
        // It stands ahead of what a style says about its text and its tables.
        let after = ["rPr", "tblPr", "trPr", "tcPr", "tblStylePr"];
        let at = style
            .children
            .iter()
            .position(|n| matches!(n, Node::Element(e) if after.contains(&&*e.local)));
        let at = at.unwrap_or(style.children.len());
        let empty = parse_xml_str(&format!(r#"<w:pPr xmlns:w="{W}"/>"#));
        let empty = empty.map_err(|e| e.to_string())?.root;
        style.children.insert(at, Node::Element(empty));
    }
    let Some(Node::Element(props)) = style.children.iter_mut().find(|n| props(n)) else {
        return Ok(());
    };
    props
        .children
        .retain(|n| !matches!(n, Node::Element(e) if named_w(e, "numPr")));
    if let Some((num, level)) = list {
        let xml = format!(
            r#"<w:numPr xmlns:w="{W}"><w:ilvl w:val="{level}"/><w:numId w:val="{num}"/></w:numPr>"#
        );
        let list = parse_xml_str(&xml).map_err(|e| e.to_string())?.root;
        let ahead = [
            "pStyle",
            "keepNext",
            "keepLines",
            "pageBreakBefore",
            "framePr",
            "widowControl",
        ];
        let at = place(&props.children, &ahead);
        props.children.insert(at, Node::Element(list));
    }
    Ok(())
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
