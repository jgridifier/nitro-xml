// SPDX-License-Identifier: MIT
//! `word/_rels/document.xml.rels` edited in memory during a save and written once.

use indexmap::IndexMap;

use nitro_xml_opc::opc::{relationships_part_for, Package, RelMode, Relationship};
use nitro_xml_opc::write::PackageWriter;

const CT_RELS: &str = "application/vnd.openxmlformats-package.relationships+xml";
const DOCUMENT_PART: &str = "word/document.xml";

pub struct DocumentRels {
    map: IndexMap<String, Relationship>,
    dirty: bool,
    has_part: bool,
}

impl DocumentRels {
    pub fn load(original: &[u8]) -> Result<Self, String> {
        let mut pkg = Package::open(original).map_err(|e| e.to_string())?;
        let map = pkg.rels(DOCUMENT_PART).map_err(|e| e.to_string())?.clone();
        let has_part = pkg.has(&relationships_part_for(DOCUMENT_PART));
        Ok(Self {
            map,
            dirty: false,
            has_part,
        })
    }

    pub fn values(&self) -> impl Iterator<Item = &Relationship> {
        self.map.values()
    }

    pub fn find_external(&self, type_: &str, target: &str) -> Option<&str> {
        self.map
            .values()
            .find(|r| r.mode == RelMode::External && r.type_ == type_ && r.target == target)
            .map(|r| r.id.as_str())
    }

    pub fn add(&mut self, type_: &str, target: String, mode: RelMode) -> String {
        let mut next = 1u32;
        for id in self.map.keys() {
            if let Some(n) = id.strip_prefix("rId").and_then(|n| n.parse::<u32>().ok()) {
                next = next.max(n + 1);
            }
        }
        let id = format!("rId{next}");
        self.map.insert(
            id.clone(),
            Relationship {
                id: id.clone(),
                type_: type_.to_owned(),
                target,
                mode,
            },
        );
        self.dirty = true;
        id
    }

    pub fn flush(&self, writer: &mut PackageWriter<'_>) {
        if !self.dirty {
            return;
        }
        let part = relationships_part_for(DOCUMENT_PART);
        if self.has_part {
            writer.replace(&part, rels_xml(&self.map).into_bytes());
        } else {
            writer.add_text(&part, rels_xml(&self.map), Some(CT_RELS));
        }
    }
}

fn xml_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}

fn rels_xml(rels: &IndexMap<String, Relationship>) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for rel in rels.values() {
        out.push_str("<Relationship Id=\"");
        out.push_str(&xml_attr(&rel.id));
        out.push_str("\" Type=\"");
        out.push_str(&xml_attr(&rel.type_));
        out.push_str("\" Target=\"");
        out.push_str(&xml_attr(&rel.target));
        out.push('"');
        if rel.mode == RelMode::External {
            out.push_str(" TargetMode=\"External\"");
        }
        out.push_str("/>");
    }
    out.push_str("</Relationships>");
    out
}
