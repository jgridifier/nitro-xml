// SPDX-License-Identifier: MIT
//! Header and footer stories (#579): rewrite edited story parts and wire new ones
//! (part, content type, relationship, `w:headerReference` / `w:footerReference`).
//!
//! Only slots whose blocks differ from the open-time snapshot are written, so a
//! file that already has headers is carried byte-for-byte unless one is edited.

use indexmap::IndexMap;
use serde_json::Value;

use nitro_xml_opc::opc::rel_types::{FOOTER, HEADER};
use nitro_xml_opc::opc::{Package, RelMode, Relationship};
use nitro_xml_opc::write::PackageWriter;
use nitro_xml_opc::xml::{ns, Attr, Document, Element, Node};

use super::document_xml::build_document_xml;
use super::element::{make_w, set_w_attr};
use super::paragraph::create_paragraph;
use super::table::create_table;
use super::xml_escape::XML_HEADER;
use crate::edit::host::DocxHost;

const DOCUMENT_PART: &str = "word/document.xml";
const CT_HEADER: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml";
const CT_FOOTER: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml";
const SLOTS: [&str; 3] = ["default", "even", "first"];

struct Job {
    section: usize,
    footer: bool,
    slot: &'static str,
    blocks: Vec<Value>,
    /// Existing part this slot owns exclusively; `None` allocates a new part.
    reuse_part: Option<String>,
}

fn slot_blocks<'a>(
    sections: Option<&'a Value>,
    si: usize,
    key: &str,
    slot: &str,
) -> Option<&'a Value> {
    sections?.get(si)?.get(key)?.get(slot)
}

fn jobs(host: &DocxHost) -> Vec<Job> {
    let Some(sections) = host.sections.as_ref().and_then(|s| s.as_array()) else {
        return Vec::new();
    };
    let base = host.base_sections.as_ref();
    let mut refs: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    if let Some(base_sections) = base.and_then(|b| b.as_array()) {
        for section in base_sections {
            for key in ["headers", "footers"] {
                for slot in SLOTS {
                    if let Some(p) = section
                        .get(key)
                        .and_then(|m| m.get(slot))
                        .and_then(|s| s.get("partName"))
                        .and_then(|v| v.as_str())
                    {
                        *refs.entry(p).or_default() += 1;
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for si in 0..sections.len() {
        for (key, footer) in [("headers", false), ("footers", true)] {
            for slot in SLOTS {
                let Some(cur) = slot_blocks(host.sections.as_ref(), si, key, slot) else {
                    continue;
                };
                let old = slot_blocks(base, si, key, slot);
                if old.and_then(|o| o.get("blocks")) == cur.get("blocks") {
                    continue;
                }
                let reuse_part = old
                    .and_then(|o| o.get("partName"))
                    .and_then(|v| v.as_str())
                    .filter(|p| refs.get(p).copied() == Some(1))
                    .map(str::to_owned);
                out.push(Job {
                    section: si,
                    footer,
                    slot,
                    blocks: cur
                        .get("blocks")
                        .and_then(|b| b.as_array())
                        .cloned()
                        .unwrap_or_default(),
                    reuse_part,
                });
            }
        }
    }
    out
}

fn story_xml(blocks: &[Value], footer: bool) -> Result<String, String> {
    let mut root = make_w(if footer { "ftr" } else { "hdr" });
    for block in blocks {
        let element = match block
            .get("type")
            .and_then(|t| t.as_str())
            .unwrap_or("paragraph")
        {
            "table" => create_table(block)?,
            _ => create_paragraph(block)?,
        };
        root.children.push(Node::Element(element));
    }
    if blocks.is_empty() {
        root.children.push(Node::Element(make_w("p")));
    }
    Ok(format!("{}{}", XML_HEADER, build_document_xml(&root)))
}

fn next_part_name(used: &std::collections::BTreeSet<String>, stem: &str) -> String {
    let mut n = 1u32;
    loop {
        let name = format!("word/{stem}{n}.xml");
        if !used.contains(&name) {
            return name;
        }
        n += 1;
    }
}

fn nth_sect_pr_mut(body: &mut Element, n: usize) -> Option<&mut Element> {
    let mut seen = 0usize;
    for child in &mut body.children {
        let Node::Element(el) = child else { continue };
        if el.ns.as_deref() != Some(ns::W) {
            continue;
        }
        let hit = if el.local == "sectPr" {
            Some(el)
        } else if el.local == "p" {
            el.children.iter_mut().find_map(|c| match c {
                Node::Element(p_pr) if p_pr.local == "pPr" => {
                    p_pr.children.iter_mut().find_map(|c| match c {
                        Node::Element(s) if s.local == "sectPr" => Some(s),
                        _ => None,
                    })
                }
                _ => None,
            })
        } else {
            None
        };
        if let Some(sect) = hit {
            if seen == n {
                return Some(sect);
            }
            seen += 1;
        }
    }
    None
}

fn set_reference(sect: &mut Element, footer: bool, slot: &str, rel_id: &str) {
    let local = if footer {
        "footerReference"
    } else {
        "headerReference"
    };
    let is_same = |n: &Node| {
        matches!(n, Node::Element(e) if e.local == local
            && e.attrs.iter().any(|a| a.local == "type" && a.value == slot))
    };
    sect.children.retain(|n| !is_same(n));
    let mut reference = make_w(local);
    set_w_attr(&mut reference, "type", slot);
    reference.attrs.push(Attr {
        ns: Some(ns::R.into()),
        local: "id".into(),
        value: rel_id.to_owned(),
    });
    // Schema order: header/footer references lead `w:sectPr`; headers before footers.
    let at = sect
        .children
        .iter()
        .rposition(|n| {
            matches!(n, Node::Element(e) if e.local == "headerReference"
                || (footer && e.local == "footerReference"))
        })
        .map_or(0, |i| i + 1);
    sect.children.insert(at, Node::Element(reference));
}

/// Write edited stories. Returns the updated document relationships when any were added.
pub fn write_header_footer(
    doc: &mut Document,
    writer: &mut PackageWriter<'_>,
    original: &[u8],
    host: &DocxHost,
) -> Result<Option<IndexMap<String, Relationship>>, String> {
    let jobs = jobs(host);
    if jobs.is_empty() {
        return Ok(None);
    }
    let mut pkg = Package::open(original).map_err(|e| e.to_string())?;
    let mut rels = pkg.rels(DOCUMENT_PART).map_err(|e| e.to_string())?.clone();
    let mut used: std::collections::BTreeSet<String> =
        pkg.part_names().map(str::to_owned).collect();
    let mut next_rid = rels
        .keys()
        .filter_map(|id| id.strip_prefix("rId").and_then(|n| n.parse::<u32>().ok()))
        .max()
        .unwrap_or(0)
        + 1;
    let body = doc
        .root
        .children
        .iter_mut()
        .find_map(|n| match n {
            Node::Element(e) if e.local == "body" => Some(e),
            _ => None,
        })
        .ok_or_else(|| "document body missing".to_string())?;
    let mut rels_changed = false;
    for job in jobs {
        let xml = story_xml(&job.blocks, job.footer)?;
        let content_type = if job.footer { CT_FOOTER } else { CT_HEADER };
        if let Some(part) = &job.reuse_part {
            writer.add_text(part.as_str(), xml, Some(content_type));
            continue;
        }
        let part = next_part_name(&used, if job.footer { "footer" } else { "header" });
        used.insert(part.clone());
        writer.add_text(part.as_str(), xml, Some(content_type));
        let rel_id = format!("rId{next_rid}");
        next_rid += 1;
        rels.insert(
            rel_id.clone(),
            Relationship {
                id: rel_id.clone(),
                type_: if job.footer { FOOTER } else { HEADER }.to_owned(),
                target: part.trim_start_matches("word/").to_owned(),
                mode: RelMode::Internal,
            },
        );
        rels_changed = true;
        let sect = nth_sect_pr_mut(body, job.section)
            .ok_or_else(|| format!("section {} has no w:sectPr", job.section))?;
        set_reference(sect, job.footer, job.slot, &rel_id);
    }
    Ok(rels_changed.then_some(rels))
}

#[cfg(test)]
mod tests {
    use super::super::save_docx;
    use crate::edit::header_footer::{
        header_footer_blocks, insert_page_number, set_story_text, HeaderFooterKind,
        HeaderFooterSlot,
    };
    use crate::edit::host::DocxHost;
    use nitro_xml_opc::opc::Package;

    fn slot(host: &DocxHost, kind: HeaderFooterKind) -> Vec<serde_json::Value> {
        header_footer_blocks(host, 0, kind, HeaderFooterSlot::Default)
    }

    // Catches: a saved page number coming back as plain "1" (no PAGE field) or without a
    // footer part/reference, so Word shows 1 on every page or opens with a repair prompt.
    #[test]
    fn page_number_field_survives_save_and_reopen() {
        let bytes = include_bytes!("../../../../../fixtures/generated/docx/pages_10.docx");
        let mut host = DocxHost::open(bytes.as_slice()).expect("open");
        insert_page_number(&mut host, 0, HeaderFooterKind::Footer, "center").unwrap();
        host.ensure_base_blocks();
        let out = save_docx(&host, bytes.as_slice()).expect("save");
        let reopened = DocxHost::open(&out).expect("reopen");
        let blocks = slot(&reopened, HeaderFooterKind::Footer);
        assert_eq!(blocks[0]["align"], "center");
        assert_eq!(blocks[0]["runs"][0]["field"]["instr"], "PAGE");
        let mut pkg = Package::open(&out).expect("package");
        let ct = pkg.content_type("word/footer1.xml").map(str::to_owned);
        assert!(ct.unwrap().ends_with("footer+xml"));
        let rels = pkg
            .text("word/_rels/document.xml.rels")
            .unwrap()
            .unwrap()
            .to_owned();
        assert!(rels.contains("footer1.xml") && rels.contains("/relationships/footer"));
    }

    // Catches: editing one header slot rewriting or dropping the unedited footer part of a
    // file that already has stories.
    #[test]
    fn editing_header_keeps_footer_part_bytes() {
        let bytes = include_bytes!(
            "../../../../../fixtures/real/docx/python-docx-blk-paras-and-tables.docx"
        );
        let mut host = DocxHost::open(bytes.as_slice()).expect("open");
        let before = Package::open(bytes.as_slice())
            .unwrap()
            .part_names()
            .filter(|n| n.starts_with("word/footer"))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        set_story_text(&mut host, 0, HeaderFooterKind::Header, "Edited").unwrap();
        let out = save_docx(&host, bytes.as_slice()).expect("save");
        let reopened = DocxHost::open(&out).expect("reopen");
        let header = slot(&reopened, HeaderFooterKind::Header);
        let edited = header
            .iter()
            .find(|b| b["type"] == "paragraph")
            .expect("paragraph");
        assert_eq!(edited["runs"][0]["text"], "Edited");
        let mut a = Package::open(bytes.as_slice()).unwrap();
        let mut b = Package::open(&out).unwrap();
        for name in before {
            assert_eq!(a.read(&name).unwrap(), b.read(&name).unwrap(), "{name}");
        }
    }

    // Catches: a saved header the editor view never paints, because the viewer's first-view
    // loader (not DocxHost::open) did not resolve the new header reference.
    #[test]
    fn saved_header_reaches_the_print_view_model() {
        let bytes = include_bytes!("../../../../../fixtures/generated/docx/pages_10.docx");
        let mut host = DocxHost::open(bytes.as_slice()).expect("open");
        set_story_text(&mut host, 0, HeaderFooterKind::Header, "Painted").unwrap();
        let out = save_docx(&host, bytes.as_slice()).expect("save");
        let session = crate::render::print::PrintSession::open(&out).expect("view");
        let header = &session.model.sections.as_ref().expect("sections")[0]["headers"]["default"];
        assert_eq!(header["blocks"][0]["runs"][0]["text"], "Painted");
    }
}
