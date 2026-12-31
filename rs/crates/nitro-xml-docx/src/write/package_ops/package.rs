// SPDX-License-Identifier: MIT
//! A saved package opened for the package ops: parts as text or XML, relationships and content types.

use std::collections::BTreeMap;

use indexmap::IndexMap;

use nitro_xml_opc::opc::{relationships_part_for, Package, RelMode, Relationship};
use nitro_xml_opc::write::{PackageWriter, PartWrite};
use nitro_xml_opc::xml::{parse_xml_str, Element};

use super::super::document_xml::build_document_xml_from;
use super::super::picture::rels_xml;
use super::super::xml_escape::XML_HEADER;

pub(crate) const DOCUMENT: &str = "word/document.xml";
const CT_RELS: &str = "application/vnd.openxmlformats-package.relationships+xml";

/// A part read as XML, with the text it was parsed from (its namespace prefixes are kept on the way out).
struct Tree {
    root: Element,
    source: String,
    content_type: Option<String>,
}

pub(crate) struct PackageEdit<'a> {
    package: Package<'a>,
    writer: PackageWriter<'a>,
    trees: BTreeMap<String, Tree>,
    rels: BTreeMap<String, IndexMap<String, Relationship>>,
}

impl<'a> PackageEdit<'a> {
    pub(crate) fn open(bytes: &'a [u8]) -> Result<Self, String> {
        Ok(Self {
            package: Package::open(bytes).map_err(|e| e.to_string())?,
            writer: PackageWriter::open(bytes).map_err(|e| e.to_string())?,
            trees: BTreeMap::new(),
            rels: BTreeMap::new(),
        })
    }

    /// Whether the package has this part, or an op before this one made it.
    pub(crate) fn has(&self, part: &str) -> bool {
        self.trees.contains_key(part) || self.package.has(part)
    }

    /// The part as text, with what the ops before this one did to it.
    pub(crate) fn text(&mut self, name: &str) -> Result<Option<String>, String> {
        if let Some(tree) = self.trees.get(name) {
            return Ok(Some(format!(
                "{XML_HEADER}{}",
                build_document_xml_from(&tree.root, &tree.source)
            )));
        }
        let text = self.package.text(name).map_err(|e| e.to_string())?;
        Ok(text.map(str::to_owned))
    }

    /// The part's root element, to read or change. `None` when the package has no such part.
    pub(crate) fn part(&mut self, name: &str) -> Result<Option<&mut Element>, String> {
        if !self.trees.contains_key(name) {
            let Some(source) = self
                .package
                .text(name)
                .map_err(|e| e.to_string())?
                .map(str::to_owned)
            else {
                return Ok(None);
            };
            let root = parse_xml_str(&source).map_err(|e| e.to_string())?.root;
            self.trees.insert(
                name.to_owned(),
                Tree {
                    root,
                    source,
                    content_type: None,
                },
            );
        }
        Ok(self.trees.get_mut(name).map(|t| &mut t.root))
    }

    /// The body, styles, headers, notes and other Word parts that take a colour from the theme, and those ops already opened.
    pub(crate) fn theme_colored_parts(&mut self) -> Vec<String> {
        let names: Vec<String> = self
            .package
            .part_names()
            .filter(|n| n.starts_with("word/") && n.ends_with(".xml"))
            .filter(|n| !n.starts_with("word/theme/") && !self.trees.contains_key(*n))
            .map(str::to_owned)
            .collect();
        let mut found: Vec<String> = self.trees.keys().cloned().collect();
        for name in names {
            // A part that is no text has no colours to change.
            if let Ok(Some(text)) = self.package.text(&name) {
                if text.contains(":themeColor=") || text.contains(":themeFill=") {
                    found.push(name);
                }
            }
        }
        found
    }

    /// `word/document.xml`'s root.
    pub(crate) fn document(&mut self) -> Result<&mut Element, String> {
        self.part(DOCUMENT)?
            .ok_or_else(|| "word/document.xml missing".to_owned())
    }

    /// Add a part from its XML text (or replace the one of that name).
    pub(crate) fn put_part(
        &mut self,
        name: &str,
        xml: &str,
        content_type: &str,
    ) -> Result<(), String> {
        let root = parse_xml_str(xml).map_err(|e| e.to_string())?.root;
        self.trees.insert(
            name.to_owned(),
            Tree {
                root,
                source: xml.to_owned(),
                content_type: Some(content_type.to_owned()),
            },
        );
        Ok(())
    }

    /// Add a binary part (an image).
    pub(crate) fn put_bytes(&mut self, name: &str, bytes: Vec<u8>, content_type: &str) {
        self.writer.add(
            name,
            PartWrite::bytes(bytes).with_content_type(content_type),
        );
    }

    /// `<stem>N.<ext>` for the first N the package does not use.
    pub(crate) fn free_name(&self, stem: &str, ext: &str) -> String {
        (1u32..)
            .map(|n| format!("{stem}{n}.{ext}"))
            .find(|name| !self.has(name))
            .unwrap_or_default()
    }

    /// The relationships of `part`.
    pub(crate) fn relationships(
        &mut self,
        part: &str,
    ) -> Result<&mut IndexMap<String, Relationship>, String> {
        if !self.rels.contains_key(part) {
            let map = if self.package.has(part) {
                self.package.rels(part).map_err(|e| e.to_string())?.clone()
            } else {
                IndexMap::new()
            };
            self.rels.insert(part.to_owned(), map);
        }
        self.rels
            .get_mut(part)
            .ok_or_else(|| "relationships lost".to_owned())
    }

    /// The id of a relationship from `part` to `target`, made when there is none.
    pub(crate) fn relate(
        &mut self,
        part: &str,
        type_: &str,
        target: &str,
        external: bool,
    ) -> Result<String, String> {
        let map = self.relationships(part)?;
        if let Some(r) = map
            .values()
            .find(|r| r.type_ == type_ && r.target == target)
        {
            return Ok(r.id.clone());
        }
        let next = map
            .keys()
            .filter_map(|id| id.strip_prefix("rId")?.parse::<u32>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        let id = format!("rId{next}");
        map.insert(
            id.clone(),
            Relationship {
                id: id.clone(),
                type_: type_.to_owned(),
                target: target.to_owned(),
                mode: if external {
                    RelMode::External
                } else {
                    RelMode::Internal
                },
            },
        );
        Ok(id)
    }

    /// The part a relationship of `part` points at, by relationship type.
    pub(crate) fn related_part(
        &mut self,
        part: &str,
        type_: &str,
    ) -> Result<Option<String>, String> {
        let Some(rel) = self
            .relationships(part)?
            .values()
            .find(|r| r.type_ == type_)
            .cloned()
        else {
            return Ok(None);
        };
        Ok(self.package.target(part, &rel))
    }

    pub(crate) fn finish(mut self) -> Result<Vec<u8>, String> {
        for (name, tree) in &self.trees {
            let xml = format!(
                "{XML_HEADER}{}",
                build_document_xml_from(&tree.root, &tree.source)
            );
            match (&tree.content_type, self.package.has(name)) {
                (None, true) => self.writer.replace(name, xml.into_bytes()),
                (ct, _) => self.writer.add_text(name.as_str(), xml, ct.as_deref()),
            }
        }
        for (part, map) in &self.rels {
            if map.is_empty() {
                continue;
            }
            let rels_part = relationships_part_for(part);
            let xml = rels_xml(map);
            if self.package.has(&rels_part) {
                self.writer.replace(&rels_part, xml.into_bytes());
            } else {
                self.writer.add_text(rels_part.as_str(), xml, Some(CT_RELS));
            }
        }
        self.writer.finish().map_err(|e| e.to_string())
    }
}
