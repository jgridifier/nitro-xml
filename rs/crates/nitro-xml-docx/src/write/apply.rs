// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/write.ts; changes listed in PROVENANCE.md.

use serde_json::Value;

use nitro_xml_opc::xml::{ns, Document, Element, Node};

use super::element::{first_w_mut, make_w, replace_body_blocks, set_w_attr};
use super::paragraph::{create_paragraph, write_paragraph};
use super::table::{create_table, write_table};
use crate::edit::host::DocxHost;

fn twips(pixels: f64) -> String {
    (pixels * 15.0).round().to_string()
}

fn block_id(block: &Value) -> Option<&str> {
    block.get("id").and_then(|v| v.as_str())
}

fn original_block_nodes(body: &Element) -> Vec<Element> {
    // Blocks inside block-level content controls and custom XML too, as the reader numbers them.
    crate::body_blocks::blocks(body)
        .into_iter()
        .cloned()
        .collect()
}

pub fn apply_model(doc: &mut Document, host: &DocxHost) -> Result<(), String> {
    let body_mut = find_body_mut(&mut doc.root)?;
    let old_nodes = original_block_nodes(body_mut);
    let mut old_by_id: std::collections::HashMap<String, Element> =
        std::collections::HashMap::new();
    for (block, node) in host.base_blocks.iter().zip(old_nodes.iter()) {
        if let Some(id) = block_id(block) {
            old_by_id.insert(id.to_owned(), node.clone());
        }
    }
    let bases: std::collections::HashMap<String, &Value> = host
        .base_blocks
        .iter()
        .filter_map(|b| block_id(b).map(|id| (id.to_owned(), b)))
        .collect();

    // Every paragraph leaves with a unique `paraId` (#698), even when an edit bypassed the session
    // that normally assigns them.
    let normalized;
    let blocks = if crate::para_ids::needs_para_ids(&host.blocks) {
        let mut b = host.blocks.clone();
        let owners = crate::para_ids::para_id_owners(&host.base_blocks);
        crate::para_ids::ensure_para_ids_owned(&mut b, Some(&owners));
        normalized = b;
        &normalized
    } else {
        &host.blocks
    };
    let mut outputs: Vec<Element> = Vec::new();
    let mut output_ids: Vec<Option<String>> = Vec::new();
    for block in blocks {
        let id = block_id(block).ok_or_else(|| "block missing id".to_string())?;
        let ty = block
            .get("type")
            .and_then(|t| t.as_str())
            .unwrap_or("paragraph");
        let base = bases.get(id);
        let old = old_by_id.get(id);
        output_ids.push(old.is_some().then(|| id.to_owned()));
        if ty == "paragraph" {
            let node = if let Some(old) = old {
                write_paragraph(block, old, base.copied())?
            } else {
                create_paragraph(block)?
            };
            outputs.push(node);
        } else if ty == "table" {
            let node = if let Some(old) = old {
                write_table(block, old, base.copied())?
            } else {
                create_table(block)?
            };
            outputs.push(node);
        } else {
            return Err(format!("unsupported block type {ty}"));
        }
    }

    if crate::body_blocks::has_block_wrappers(body_mut) {
        // A content control or custom XML around blocks stays around the blocks it held (#1390).
        let slot_ids: Vec<Option<String>> = host
            .base_blocks
            .iter()
            .map(|b| block_id(b).map(str::to_owned))
            .collect();
        let outputs: Vec<(Option<String>, Element)> = output_ids.into_iter().zip(outputs).collect();
        crate::body_blocks::replace_blocks_keeping_wrappers(body_mut, &slot_ids, &outputs);
    } else {
        replace_body_blocks(body_mut, &outputs);
    }

    if let Some(page) = host.page.as_ref() {
        patch_page_section(body_mut, page)?;
    }
    mark_w14_ignorable(&mut doc.root, &host.source_document_xml);

    Ok(())
}

/// The saved paragraphs carry `w14:paraId`; when the original part never bound `w14`, list it in
/// `mc:Ignorable` so readers older than Word 2010 skip it instead of rejecting the file.
pub(crate) fn mark_w14_ignorable(root: &mut Element, source: &str) {
    let head = &source[..source
        .find("<w:body")
        .or_else(|| source.find(":body"))
        .unwrap_or(0)];
    if head.contains(crate::para_ids::W14) || head.contains("xmlns:w14=") {
        return;
    }
    let mc = Some(std::sync::Arc::<str>::from(ns::MC));
    match root
        .attrs
        .iter_mut()
        .find(|a| a.local == "Ignorable" && a.ns == mc)
    {
        Some(a) if a.value.split_whitespace().any(|t| t == "w14") => {}
        Some(a) => {
            a.value = if a.value.trim().is_empty() {
                "w14".into()
            } else {
                format!("{} w14", a.value.trim())
            };
        }
        None => root.attrs.push(nitro_xml_opc::xml::Attr {
            ns: mc,
            local: "Ignorable".into(),
            value: "w14".into(),
        }),
    }
}

fn find_body_mut(root: &mut Element) -> Result<&mut Element, String> {
    if root.local == "body" && root.ns.as_deref() == Some(ns::W) {
        return Ok(root);
    }
    for child in &mut root.children {
        if let Node::Element(e) = child {
            if let Ok(found) = find_body_mut(e) {
                return Ok(found);
            }
        }
    }
    Err("w:body not found".into())
}

fn set_page_size(sz: &mut Element, page: &Value, width: f64, height: f64) {
    set_w_attr(sz, "w", &twips(width));
    set_w_attr(sz, "h", &twips(height));
    if page.get("orientation").and_then(|v| v.as_str()) == Some("landscape") {
        set_w_attr(sz, "orient", "landscape");
    }
}

fn patch_page_section(body: &mut Element, page: &Value) -> Result<(), String> {
    let width = page.get("width").and_then(|v| v.as_f64()).unwrap_or(612.0);
    let height = page.get("height").and_then(|v| v.as_f64()).unwrap_or(792.0);
    let margin_left = page
        .get("marginLeft")
        .and_then(|v| v.as_f64())
        .unwrap_or(72.0);
    let margin_right = page
        .get("marginRight")
        .and_then(|v| v.as_f64())
        .unwrap_or(72.0);
    let margin_top = page
        .get("marginTop")
        .and_then(|v| v.as_f64())
        .unwrap_or(72.0);
    let margin_bottom = page
        .get("marginBottom")
        .and_then(|v| v.as_f64())
        .unwrap_or(72.0);

    let sect_idx = body.children.iter().position(
        |n| matches!(n, Node::Element(e) if e.local == "sectPr" && e.ns.as_deref() == Some(ns::W)),
    );
    if sect_idx.is_none() {
        body.children.push(Node::Element(make_w("sectPr")));
    }
    let sect_idx = body
        .children
        .iter()
        .position(|n| matches!(n, Node::Element(e) if e.local == "sectPr"))
        .expect("sectPr");

    let Node::Element(section) = &mut body.children[sect_idx] else {
        return Err("sectPr missing".into());
    };

    if let Some(sz) = first_w_mut(section, "pgSz") {
        set_page_size(sz, page, width, height);
    } else {
        let mut size = make_w("pgSz");
        set_page_size(&mut size, page, width, height);
        section.children.push(Node::Element(size));
    }

    if let Some(margins) = first_w_mut(section, "pgMar") {
        set_w_attr(margins, "left", &twips(margin_left));
        set_w_attr(margins, "right", &twips(margin_right));
        set_w_attr(margins, "top", &twips(margin_top));
        set_w_attr(margins, "bottom", &twips(margin_bottom));
        for (name, fallback) in [("header", "720"), ("footer", "720"), ("gutter", "0")] {
            if !margins
                .attrs
                .iter()
                .any(|a| a.local == name && a.ns.as_deref() == Some(ns::W))
            {
                set_w_attr(margins, name, fallback);
            }
        }
    } else {
        let mut margins = make_w("pgMar");
        set_w_attr(&mut margins, "left", &twips(margin_left));
        set_w_attr(&mut margins, "right", &twips(margin_right));
        set_w_attr(&mut margins, "top", &twips(margin_top));
        set_w_attr(&mut margins, "bottom", &twips(margin_bottom));
        for (name, fallback) in [("header", "720"), ("footer", "720"), ("gutter", "0")] {
            set_w_attr(&mut margins, name, fallback);
        }
        section.children.push(Node::Element(margins));
    }
    Ok(())
}
