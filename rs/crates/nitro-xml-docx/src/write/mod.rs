// SPDX-License-Identifier: MIT
//! DOCX package writer (#80): identity shortcut for clean hosts; dirty saves rewrite `word/document.xml`.

pub(crate) mod apply;
mod comment_anchors;
pub(crate) mod comment_parts;
pub(crate) mod document_xml;
mod element;
mod inline;
pub(crate) mod numbering_part;
pub mod package_ops;
mod paragraph;
pub(crate) mod picture;
pub(crate) mod refs;
pub mod revisions;
mod run;
mod settings_part;
mod table;
mod table_props;
mod xml_escape;

use nitro_xml_opc::write::PackageWriter;

use crate::default_styles::builtin_paragraph_style_xml;
use crate::edit::host::DocxHost;
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::xml::parse_xml_str;

use self::apply::apply_model;
use self::document_xml::{build_document_xml, build_document_xml_from};
use self::numbering_part::write_numbering;
use self::xml_escape::XML_HEADER;

#[cfg(test)]
pub(crate) fn build_document_xml_for_tests(root: &nitro_xml_opc::xml::Element) -> String {
    build_document_xml(root)
}

/// The paragraph element the saver writes for `block`, given the original package's element for it
/// and the block it was opened as (see [`save_docx`]).
pub(crate) fn paragraph_element_for_save(
    block: &serde_json::Value,
    original: &nitro_xml_opc::xml::Element,
    base: Option<&serde_json::Value>,
) -> Result<nitro_xml_opc::xml::Element, String> {
    paragraph::write_paragraph(block, original, base)
}

/// What the session changed in the comment list, and the ids its new comments get in the file.
pub(crate) fn comment_plan(host: &DocxHost) -> comment_parts::CommentPlan {
    comment_parts::plan(host)
}

/// `element` (a saved paragraph whose model is `block`) with the markers of the comments `ids` rebuilt
/// from the model, as the saver rebuilds them around a changed paragraph. Only for comments whose
/// ranges and references all sit in this one paragraph. `plan` names the comments made in this session.
pub(crate) fn reanchor_paragraph_comments(
    element: &nitro_xml_opc::xml::Element,
    block: &serde_json::Value,
    ids: &std::collections::HashSet<String>,
    plan: &comment_parts::CommentPlan,
) -> Result<nitro_xml_opc::xml::Element, String> {
    use nitro_xml_opc::xml::{ns, Element, Node};
    let wrap = |local: &str, child: Element| Element {
        ns: Some(std::sync::Arc::from(ns::W)),
        local: local.to_owned(),
        attrs: Vec::new(),
        children: vec![Node::Element(child)],
    };
    let mut root = wrap("document", wrap("body", element.clone()));
    comment_anchors::reanchor_blocks(
        &mut root,
        std::slice::from_ref(block),
        ids,
        &std::collections::HashSet::new(),
        &|id| plan.xml_id(id),
    )?;
    let Some(Node::Element(mut body)) = root.children.pop() else {
        return Err("w:body lost".into());
    };
    std::mem::take(&mut body.children)
        .into_iter()
        .find_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(_) => None,
        })
        .ok_or_else(|| "paragraph lost".to_string())
}

/// The table element the saver writes for `block`, given the original package's element for it and
/// the block it was opened as (`None` for a table made in this session).
pub(crate) fn table_element_for_save(
    block: &serde_json::Value,
    original: Option<&nitro_xml_opc::xml::Element>,
    base: Option<&serde_json::Value>,
) -> Result<nitro_xml_opc::xml::Element, String> {
    match original {
        Some(node) => table::write_table(block, node, base),
        None => table::create_table(block),
    }
}

/// A paragraph the file never had, written as the saver writes a new block.
pub(crate) fn new_paragraph_element_for_save(
    block: &serde_json::Value,
) -> Result<nitro_xml_opc::xml::Element, String> {
    paragraph::create_paragraph(block)
}

/// `element` after the round trip a saved `word/document.xml` takes: serialized as a body child
/// with the saver's namespace declarations, then parsed back.
pub(crate) fn roundtrip_body_block(
    element: &nitro_xml_opc::xml::Element,
) -> Result<nitro_xml_opc::xml::Element, String> {
    use nitro_xml_opc::xml::{ns, Element, Node};
    let wrap = |local: &str, child: Element| Element {
        ns: Some(std::sync::Arc::from(ns::W)),
        local: local.to_owned(),
        attrs: Vec::new(),
        children: vec![Node::Element(child)],
    };
    let root = wrap("document", wrap("body", element.clone()));
    let doc = parse_xml_str(&build_document_xml(&root)).map_err(|e| e.to_string())?;
    let body = doc
        .root
        .children
        .iter()
        .find_map(|n| match n {
            Node::Element(e) if e.local == "body" => Some(e),
            _ => None,
        })
        .ok_or("w:body lost in round trip")?;
    body.children
        .iter()
        .find_map(|n| match n {
            Node::Element(e) => Some(e.clone()),
            Node::Text(_) => None,
        })
        .ok_or_else(|| "paragraph lost in round trip".to_string())
}

const CT_DOCUMENT: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";

/// Options for [`save_docx_with_options`].
#[derive(Debug, Clone, Default)]
pub struct DocxSaveOptions {
    /// Negative control (#80): skip rewriting `word/document.xml` even when the host is dirty.
    pub skip_document_rewrite: bool,
}

/// Save `host` over `original` package bytes.
pub fn save_docx(host: &DocxHost, original: &[u8]) -> Result<Vec<u8>, String> {
    save_docx_with_options(host, original, &DocxSaveOptions::default())
}

/// [`save_docx`] with explicit options (see [`DocxSaveOptions::skip_document_rewrite`]).
pub fn save_docx_with_options(
    host: &DocxHost,
    original: &[u8],
    options: &DocxSaveOptions,
) -> Result<Vec<u8>, String> {
    if !host.is_dirty() {
        let mut writer = PackageWriter::open(original).map_err(|e| e.to_string())?;
        let mut wants = Vec::new();
        settings_part::write_track_setting(&mut writer, original, host, &mut wants)?;
        if !wants.is_empty() {
            let mut p = Package::open(original).map_err(|e| e.to_string())?;
            numbering_part::add_rels(&mut writer, &mut p, &wants)?;
        }
        return writer.finish().map_err(|e| e.to_string());
    }
    if options.skip_document_rewrite {
        return PackageWriter::open(original)
            .map_err(|e| e.to_string())?
            .finish()
            .map_err(|e| e.to_string());
    }

    let mut doc = parse_xml_str(&host.source_document_xml).map_err(|e| e.to_string())?;
    if !host.revision_ops.is_empty() {
        let ops: std::collections::HashMap<String, bool> =
            host.revision_ops.iter().cloned().collect();
        revisions::apply_revision_ops(&mut doc.root, &ops)?;
    }
    apply_model(&mut doc, host)?;
    let plan = comment_parts::plan(host);
    let refresh = comment_anchors::ids_to_refresh(host, &plan.new_ids);
    comment_anchors::reanchor(&mut doc.root, host, &refresh, &plan.deleted, &|id| {
        plan.xml_id(id)
    })?;
    let mut xml = format!(
        "{}{}",
        XML_HEADER,
        build_document_xml_from(&doc.root, &host.source_document_xml)
    );
    let mut writer = PackageWriter::open(original).map_err(|e| e.to_string())?;
    let mut wants = refs::resolve(&mut writer, original, host, &mut xml)?;
    writer.add_text("word/document.xml", xml, Some(CT_DOCUMENT));
    let mut pkg = None;
    if comment_parts::changed(host, &plan) {
        let mut p = Package::open(original).map_err(|e| e.to_string())?;
        wants.extend(comment_parts::write_parts(
            &mut writer,
            &mut p,
            host,
            &plan,
        )?);
        pkg = Some(p);
    }
    settings_part::write_track_setting(&mut writer, original, host, &mut wants)?;
    if !write_numbering(&mut writer, original, host, &wants)? && !wants.is_empty() {
        let p = match pkg.as_mut() {
            Some(p) => p,
            None => pkg.insert(Package::open(original).map_err(|e| e.to_string())?),
        };
        numbering_part::add_rels(&mut writer, p, &wants)?;
    }
    ensure_gallery_styles(&mut writer, original, host)?;
    let saved = writer.finish().map_err(|e| e.to_string())?;
    package_ops::apply_all(host, saved)
}

const GALLERY_STYLES: &[&str] = &[
    "Title",
    "Heading1",
    "Heading2",
    "Heading3",
    "TOCHeading",
    "TOC1",
    "TOC2",
    "TOC3",
    "Caption",
];

/// Append the definitions of [`GALLERY_STYLES`] in use the package does not already contain.
fn ensure_gallery_styles(
    writer: &mut PackageWriter<'_>,
    original: &[u8],
    host: &DocxHost,
) -> Result<(), String> {
    let needed: Vec<&str> = GALLERY_STYLES
        .iter()
        .copied()
        .filter(|id| {
            host.blocks
                .iter()
                .any(|block| block.get("style").and_then(|v| v.as_str()) == Some(*id))
        })
        .collect();
    if needed.is_empty() {
        return Ok(());
    }
    let mut pkg = Package::open(original).map_err(|e| e.to_string())?;
    let Some(existing) = pkg.text("word/styles.xml").map_err(|e| e.to_string())? else {
        return Ok(());
    };
    let mut xml = existing.to_string();
    let mut changed = false;
    for id in needed {
        let marker = format!("w:styleId=\"{id}\"");
        if xml.contains(&marker) {
            continue;
        }
        let Some(fragment) = builtin_paragraph_style_xml(id) else {
            continue;
        };
        let Some(at) = xml.rfind("</w:styles>") else {
            return Ok(());
        };
        xml.insert_str(at, &fragment);
        changed = true;
    }
    if changed {
        writer.replace("word/styles.xml", xml.into_bytes());
    }
    Ok(())
}

/// Can the writer rewrite this paragraph's runs in place? False for paragraphs holding fields,
/// drawings or other content the run writer does not model. Used to refuse an edit *before*
/// the model changes, so nothing is left half-applied (#628).
pub fn paragraph_rewritable(host: &crate::edit::host::DocxHost, block_index: usize) -> bool {
    let id_of = |b: &serde_json::Value| b.get("id").and_then(|v| v.as_str()).map(str::to_owned);
    let Some(id) = host.blocks.get(block_index).and_then(id_of) else {
        return true;
    };
    let Some(base_at) = host
        .base_blocks
        .iter()
        .position(|b| b.get("id").and_then(|v| v.as_str()) == Some(id.as_str()))
    else {
        return true; // a new paragraph is written from the model
    };
    rewritable_flags(host).get(base_at).copied().unwrap_or(true)
}

/// Ids of the top-level paragraphs [`paragraph_rewritable`] says no to, for an edit over many paragraphs.
pub fn unrewritable_ids(host: &crate::edit::host::DocxHost) -> std::collections::HashSet<String> {
    rewritable_flags(host)
        .iter()
        .zip(host.base_blocks.iter())
        .filter(|(ok, _)| !**ok)
        .filter_map(|(_, b)| b.get("id").and_then(|v| v.as_str()).map(str::to_owned))
        .collect()
}

/// One flag per block of the open package: whether the writer can rewrite it.
fn rewritable_flags(host: &crate::edit::host::DocxHost) -> std::sync::Arc<Vec<bool>> {
    use nitro_xml_opc::xml::{ns, Element, Node};
    fn body(e: &Element) -> Option<&Element> {
        if e.local == "body" && e.ns.as_deref() == Some(ns::W) {
            return Some(e);
        }
        e.children.iter().find_map(|n| match n {
            Node::Element(c) => body(c),
            _ => None,
        })
    }
    let source = &host.source_document_xml;
    host.rewritable.get_or_build(source, || {
        let Ok(doc) = nitro_xml_opc::xml::parse_xml_str(source) else {
            return Vec::new();
        };
        let Some(body) = body(&doc.root) else {
            return Vec::new();
        };
        crate::body_blocks::blocks(body)
            .into_iter()
            .map(|n| n.local != "p" || inline::collect_inline_slots(n).is_some())
            .collect()
    })
}

/// Can the writer change this table's rows and columns without losing content? Looks at the
/// table as it is in the open package; a table made this session is always editable. A
/// horizontal merge (`gridSpan`) is fine, vertical merges and nested content are not.
pub fn table_structure_editable(host: &crate::edit::host::DocxHost, block_index: usize) -> bool {
    use nitro_xml_opc::xml::{ns, Element, Node};
    fn body(e: &Element) -> Option<&Element> {
        if e.local == "body" && e.ns.as_deref() == Some(ns::W) {
            return Some(e);
        }
        e.children.iter().find_map(|n| match n {
            Node::Element(c) => body(c),
            _ => None,
        })
    }
    let Some(id) = host
        .blocks
        .get(block_index)
        .and_then(|b| b.get("id"))
        .and_then(|v| v.as_str())
    else {
        return true;
    };
    let Some(base_at) = host
        .base_blocks
        .iter()
        .position(|b| b.get("id").and_then(|v| v.as_str()) == Some(id))
    else {
        return true;
    };
    let Ok(doc) = nitro_xml_opc::xml::parse_xml_str(&host.source_document_xml) else {
        return true;
    };
    let Some(body) = body(&doc.root) else {
        return true;
    };
    let node = crate::body_blocks::blocks(body).into_iter().nth(base_at);
    match node {
        Some(n) if n.local == "tbl" => crate::table::can_edit_table_structure_with_spans(n),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::host::DocxHost;

    // Catches: clean-host save taking the PackageWriter identity shortcut without touching document.xml.
    #[test]
    fn clean_host_returns_original_bytes() {
        let bytes =
            include_bytes!("../../../../../fixtures/generated/docx/painter_line_numbers.docx");
        let host = DocxHost::open(bytes.as_slice()).expect("open");
        let out = save_docx(&host, bytes.as_slice()).expect("save");
        assert_eq!(out.as_slice(), bytes.as_slice());
    }

    // Catches: inserting a table leaving word/document.xml without a new w:tbl, so reopen has no extra table.
    #[test]
    fn catches_inserted_table_missing_after_reopen() {
        let bytes = include_bytes!("../../../../../fixtures/generated/docx/pages_10.docx");
        let mut host = DocxHost::open(bytes.as_slice()).expect("open");
        let before = host
            .blocks
            .iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("table"))
            .count();
        crate::edit::table::insert_table(&mut host, 1, 2, 2).expect("insert");
        let saved = save_docx(&host, bytes.as_slice()).expect("save");
        assert_ne!(saved.as_slice(), bytes.as_slice());
        let again = DocxHost::open(&saved).expect("reopen");
        let after = again
            .blocks
            .iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("table"))
            .count();
        assert_eq!(after, before + 1, "reopen dropped the new table");
        let table = &again.blocks[1];
        assert_eq!(
            table["type"], "table",
            "inserted table was not the second block"
        );
        let rows = table["rows"].as_array().expect("rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].as_array().expect("row").len(), 2);
    }

    // Catches: #609 two net-new trailing blocks (Enter split + Insert Table) written in reversed order.
    #[test]
    fn catches_two_added_blocks_saved_in_reverse_order() {
        let bytes = include_bytes!("../../../../../demo/samples/notes.docx");
        let mut host = DocxHost::open(bytes.as_slice()).expect("open");
        let texts = |h: &DocxHost| -> Vec<String> {
            h.blocks
                .iter()
                .filter(|b| b["type"] == "paragraph")
                .map(|b| {
                    b["runs"]
                        .as_array()
                        .map(|rs| {
                            rs.iter()
                                .filter_map(|r| r["text"].as_str())
                                .collect::<String>()
                        })
                        .unwrap_or_default()
                })
                .collect()
        };
        let before = texts(&host);
        crate::edit::text::split_paragraph_runs(&mut host, 0, 0).expect("split");
        crate::edit::table::insert_table(&mut host, 2, 2, 2).expect("insert");
        let saved = save_docx(&host, bytes.as_slice()).expect("save");
        let again = DocxHost::open(&saved).expect("reopen");
        let after: Vec<String> = texts(&again);
        let mut expected = before.clone();
        expected.insert(1, String::new());
        let non_empty = |v: &[String]| {
            v.iter()
                .filter(|t| !t.is_empty())
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(
            non_empty(&after),
            non_empty(&expected),
            "paragraph order changed on save"
        );
    }

    #[test]
    fn catches_deleted_table_still_present_after_reopen() {
        // Catches: deleting a table leaving its w:tbl in word/document.xml.
        let bytes = include_bytes!("../../../../../fixtures/generated/docx/pages_10.docx");
        let mut host = DocxHost::open(bytes.as_slice()).expect("open");
        let before_blocks = host.blocks.len();
        let before = host
            .blocks
            .iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("table"))
            .count();
        assert!(before >= 1, "fixture has no table to delete");
        let at = host
            .blocks
            .iter()
            .position(|b| b.get("type").and_then(|t| t.as_str()) == Some("table"))
            .expect("table");
        crate::edit::table::delete_table(&mut host, at).expect("delete");
        let saved = save_docx(&host, bytes.as_slice()).expect("save");
        assert_ne!(saved.as_slice(), bytes.as_slice());
        let again = DocxHost::open(&saved).expect("reopen");
        let after = again
            .blocks
            .iter()
            .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("table"))
            .count();
        assert_eq!(after, before - 1, "reopen still has the deleted table");
        assert_eq!(again.blocks.len(), before_blocks - 1);
    }

    #[test]
    fn catches_numbering_missing_from_document_and_numbering_xml() {
        // Catches: a numbered paragraph saved without w:numPr or word/numbering.xml.
        let bytes = include_bytes!("../../../../../fixtures/generated/docx/pages_10.docx");
        let mut host = DocxHost::open(bytes.as_slice()).expect("open");
        let block = host
            .blocks
            .iter()
            .position(|b| b.get("type").and_then(|t| t.as_str()) == Some("paragraph"))
            .expect("paragraph");
        let id = crate::edit::numbering::ensure_list_definition(&mut host, "decimal").expect("def");
        crate::edit::numbering::apply_numbering(&mut host, block, id, 0).expect("apply");
        let saved = save_docx(&host, bytes.as_slice()).expect("save");
        assert_ne!(saved.as_slice(), bytes.as_slice());
        let again = DocxHost::open(&saved).expect("reopen");
        let numbering = again.blocks[block]
            .get("numbering")
            .expect("numbering missing after reopen");
        assert_eq!(numbering["numId"], id);
        assert_eq!(numbering["level"], 0);
        let fmt = again
            .numbering_catalog
            .as_ref()
            .and_then(|c| c.get("nums"))
            .and_then(|n| n.get(id.to_string()))
            .and_then(|n| n.get("abstractNumId"))
            .and_then(|v| v.as_str())
            .and_then(|abs| {
                again
                    .numbering_catalog
                    .as_ref()
                    .unwrap()
                    .get("abstractNums")
                    .and_then(|a| a.get(abs))
                    .and_then(|a| a.get("levels"))
                    .and_then(|l| l.get("0"))
                    .and_then(|l| l.get("numFmt"))
                    .and_then(|v| v.as_str())
            });
        assert_eq!(fmt, Some("decimal"));
    }

    #[test]
    fn catches_inline_picture_missing_from_document_and_media() {
        // Catches: insert picture saving without w:drawing or word/media, so reopen has no image.
        use crate::edit::drawing::{insert_picture, NewPicture};
        use nitro_xml_opc::opc::Package;
        let bytes = include_bytes!("../../../../../fixtures/generated/docx/pages_10.docx");
        let mut host = DocxHost::open(bytes.as_slice()).expect("open");
        const PNG: &[u8] = include_bytes!("../../../../../fixtures/agent-generated/sample.png");
        insert_picture(
            &mut host,
            0,
            0,
            NewPicture::new(PNG.to_vec(), "png", 64.0, 48.0),
        )
        .expect("picture");
        let saved = save_docx(&host, bytes.as_slice()).expect("save");
        assert_ne!(saved.as_slice(), bytes.as_slice());
        let again = DocxHost::open(&saved).expect("reopen");
        let image = again
            .blocks
            .iter()
            .filter_map(|b| b.get("runs")?.as_array())
            .flatten()
            .find_map(|run| run.get("image"))
            .expect("image missing after reopen");
        let part = image.get("partName").and_then(|v| v.as_str()).unwrap_or("");
        assert!(
            part.contains("word/media/"),
            "partName {part} is not a media part"
        );
        assert_eq!(
            image.get("contentType").and_then(|v| v.as_str()),
            Some("image/png")
        );
        let mut pkg = Package::open(&saved).expect("pkg");
        let png = pkg.read(part).expect("read").expect("png bytes");
        assert_eq!(png, PNG);
    }

    #[test]
    fn catches_strike_and_highlight_missing_from_saved_run() {
        // Catches: strikethrough or highlight saving without w:strike / w:highlight, so reopen drops them.
        use crate::edit::format::set_run_formatting;
        use serde_json::json;
        let bytes = include_bytes!("../../../../../fixtures/generated/docx/pages_10.docx");
        let mut host = DocxHost::open(bytes.as_slice()).expect("open");
        let block = host
            .blocks
            .iter()
            .position(|b| b.get("type").and_then(|t| t.as_str()) == Some("paragraph"))
            .expect("paragraph");
        let mut patch = serde_json::Map::new();
        patch.insert("strike".into(), json!(true));
        patch.insert("highlight".into(), json!("yellow"));
        set_run_formatting(&mut host, block, 0, &patch).expect("format");
        let saved = save_docx(&host, bytes.as_slice()).expect("save");
        let again = DocxHost::open(&saved).expect("reopen");
        let run = &again.blocks[block]["runs"][0];
        assert_eq!(run["strike"], true, "reopened run lost strike: {run}");
        assert_eq!(
            run["highlight"], "yellow",
            "reopened run lost highlight: {run}"
        );
    }

    #[test]
    fn catches_indent_spacing_script_font_and_bullets_missing_after_reopen() {
        // Catches: a paragraph save that drops w:ind, w:spacing, w:vertAlign, w:rFonts, or a bullet numPr.
        use crate::edit::format::{
            adjust_left_indent, cycle_line_spacing, set_run_formatting, INDENT_STEP_TWIPS,
        };
        use crate::edit::numbering::toggle_bullet_list;
        use serde_json::json;
        let bytes = include_bytes!("../../../../../fixtures/generated/docx/pages_10.docx");
        let mut host = DocxHost::open(bytes.as_slice()).expect("open");
        let block = host
            .blocks
            .iter()
            .position(|b| b.get("type").and_then(|t| t.as_str()) == Some("paragraph"))
            .expect("paragraph");
        assert!(adjust_left_indent(&mut host, block, INDENT_STEP_TWIPS).expect("indent"));
        cycle_line_spacing(&mut host, block).expect("spacing");
        let mut patch = serde_json::Map::new();
        patch.insert("verticalAlign".into(), json!("superscript"));
        patch.insert("fontFamily".into(), json!("Georgia"));
        set_run_formatting(&mut host, block, 0, &patch).expect("run");
        toggle_bullet_list(&mut host, block).expect("bullets");
        let saved = save_docx(&host, bytes.as_slice()).expect("save");
        assert_ne!(saved.as_slice(), bytes.as_slice());
        let again = DocxHost::open(&saved).expect("reopen");
        let para = &again.blocks[block];
        assert_eq!(para["indentLeftTwips"], 720, "indent: {para}");
        assert_eq!(para["lineSpacingTwips"], 360, "spacing: {para}");
        assert_eq!(para["lineSpacingRule"], "auto");
        assert_eq!(para["runs"][0]["verticalAlign"], "superscript");
        assert_eq!(para["runs"][0]["fontFamily"], "Georgia");
        let num_id = para["numbering"]["numId"].as_i64().expect("numId");
        let fmt = again
            .numbering_catalog
            .as_ref()
            .and_then(|c| c.get("nums"))
            .and_then(|n| n.get(num_id.to_string()))
            .and_then(|n| n.get("abstractNumId"))
            .and_then(|v| v.as_str())
            .and_then(|abs| {
                again
                    .numbering_catalog
                    .as_ref()
                    .unwrap()
                    .get("abstractNums")
                    .and_then(|a| a.get(abs))
                    .and_then(|a| a.get("levels"))
                    .and_then(|l| l.get("0"))
                    .and_then(|l| l.get("numFmt"))
                    .and_then(|v| v.as_str())
            });
        assert_eq!(fmt, Some("bullet"));

        let mut host = DocxHost::open(bytes.as_slice()).expect("open");
        let mut patch = serde_json::Map::new();
        patch.insert("verticalAlign".into(), json!("subscript"));
        set_run_formatting(&mut host, block, 0, &patch).expect("sub");
        let saved = save_docx(&host, bytes.as_slice()).expect("save sub");
        let again = DocxHost::open(&saved).expect("reopen sub");
        assert_eq!(again.blocks[block]["runs"][0]["verticalAlign"], "subscript");

        let mut host = DocxHost::open(bytes.as_slice()).expect("open");
        assert!(adjust_left_indent(&mut host, block, INDENT_STEP_TWIPS).expect("in"));
        assert!(adjust_left_indent(&mut host, block, -INDENT_STEP_TWIPS).expect("out"));
        assert!(!host.is_dirty(), "indent then outdent left the host dirty");
        assert_eq!(
            save_docx(&host, bytes.as_slice()).expect("clean"),
            bytes.as_slice()
        );
    }

    #[test]
    fn catches_heading_style_missing_from_styles_part_after_save() {
        // Catches: Heading 1 written only as w:pStyle, so word/styles.xml has no Heading1 definition.
        let bytes = include_bytes!("../../../../../fixtures/generated/docx/pages_10.docx");
        let mut host = DocxHost::open(bytes.as_slice()).expect("open");
        crate::edit::format::set_paragraph_style(&mut host, 0, "Heading1").expect("style");
        let saved = save_docx(&host, bytes.as_slice()).expect("save");
        let again = DocxHost::open(&saved).expect("reopen");
        assert_eq!(again.blocks[0]["style"].as_str(), Some("Heading1"));
        let mut pkg = Package::open(saved.as_slice()).expect("pkg");
        let styles = pkg
            .text("word/styles.xml")
            .expect("styles")
            .expect("styles part")
            .to_string();
        assert!(
            styles.contains("w:styleId=\"Heading1\""),
            "styles part missing Heading1"
        );
    }
}
