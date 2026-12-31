// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/read/package.ts (SourceIndex) and
// src/core/opc/package.ts (findOfficeDocumentPart); changes listed in PROVENANCE.md.
//! OPC `Package::open`: content types, cached relationships, part resolution, format allow-list.

use crate::small_sort::SmallSort;
use std::collections::HashMap;

use indexmap::IndexMap;

use crate::opc::content_types::{content_type_for_part, parse_content_types, ContentTypes};
use crate::opc::error::OpcError;
use crate::opc::format::{format_from_package, sniff_unsupported_container, AllowedFormat};
use crate::opc::relationship_types;
use crate::opc::relationships::{
    parse_relationships, relationships_part_for, resolve_part_path, RelMode, Relationship,
};
use crate::opc::signature::{detect_digital_signatures, is_signature_part};
use crate::zip::{RangeSource, ZipLimits, ZipPackage};

/// Property part paths discovered from package relationships (listed only; XML not parsed here).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PropertyParts {
    pub core: Option<String>,
    pub app: Option<String>,
    pub custom: Option<String>,
}

/// Options for [`Package::open_with_options`]. Defaults match upstream absolute zip caps plus the
/// safer compression-ratio-with-floor policy (see [`ZipLimits::default`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct PackageOpenOptions {
    pub zip: ZipLimits,
}

impl PackageOpenOptions {
    /// Absolute zip caps only — same as upstream `readZipParts` defaults (no ratio guard).
    pub const fn upstream_parity() -> Self {
        Self {
            zip: ZipLimits::upstream_parity(),
        }
    }
}

/// An opened OPC package with cached content types and relationships.
pub struct Package<'a> {
    zip: ZipPackage<'a>,
    content_types: ContentTypes,
    rels_cache: HashMap<String, IndexMap<String, Relationship>>,
    text_cache: HashMap<String, String>,
    format: AllowedFormat,
}

impl<'a> Package<'a> {
    /// Open bytes as an allow-listed Office Open XML package with default limits.
    pub fn open(bytes: &'a [u8]) -> Result<Self, OpcError> {
        Self::open_with_options(bytes, PackageOpenOptions::default())
    }

    /// Open with explicit zip / security limits.
    pub fn open_with_options(
        bytes: &'a [u8],
        options: PackageOpenOptions,
    ) -> Result<Self, OpcError> {
        if let Some(detected) = sniff_unsupported_container(bytes) {
            return Err(OpcError::unsupported(detected));
        }
        let zip = ZipPackage::open_with_limits(bytes, options.zip)?;
        Self::from_zip(zip)
    }

    /// Open from a random-access source: only the end-of-central-directory record, the central
    /// directory and the parts a caller reads are fetched (no whole-file read).
    pub fn open_range(
        source: &'a dyn RangeSource,
        options: PackageOpenOptions,
    ) -> Result<Self, OpcError> {
        let zip = ZipPackage::open_range(source, options.zip)?;
        Self::from_zip(zip)
    }

    fn from_zip(mut zip: ZipPackage<'a>) -> Result<Self, OpcError> {
        let ct_xml = Self::read_text_uncached(&mut zip, "[Content_Types].xml")?;
        let content_types = parse_content_types(ct_xml.as_deref())?;

        let mut pkg = Self {
            zip,
            content_types,
            rels_cache: HashMap::new(),
            text_cache: HashMap::new(),
            format: AllowedFormat::Xlsx, // replaced below
        };
        if let Some(xml) = ct_xml {
            pkg.text_cache.insert("[Content_Types].xml".to_owned(), xml);
        }

        let main = pkg
            .target_of_type("", relationship_types::OFFICE_DOCUMENT)?
            .or_else(|| {
                // Fallbacks matching upstream workbookPart / common layouts when rels are odd.
                for candidate in [
                    "xl/workbook.xml",
                    "word/document.xml",
                    "ppt/presentation.xml",
                ] {
                    if pkg.has(candidate) {
                        return Some(candidate.to_owned());
                    }
                }
                None
            });
        pkg.format = format_from_package(&pkg.content_types, main.as_deref())?;
        Ok(pkg)
    }

    /// Detected allow-listed format (main-part content type).
    pub fn format(&self) -> AllowedFormat {
        self.format
    }

    /// Parsed content types.
    pub fn content_types(&self) -> &ContentTypes {
        &self.content_types
    }

    /// Content type of a part (override or default extension).
    pub fn content_type(&self, part_name: &str) -> Option<&str> {
        content_type_for_part(&self.content_types, part_name)
    }

    /// Normalised part names in archive order.
    pub fn part_names(&self) -> impl Iterator<Item = &str> {
        self.zip.part_names()
    }

    /// Whether a part exists (case-insensitive OPC lookup).
    pub fn has(&self, part_name: &str) -> bool {
        self.zip.actual(part_name).is_some()
    }

    /// Stored name of a part (exact then case-insensitive).
    pub fn actual(&self, part_name: &str) -> Option<&str> {
        self.zip.actual(part_name)
    }

    /// Size and CRC-32 of a part, to compare parts of two packages without inflating them.
    pub fn fingerprint(&self, part_name: &str) -> Option<(u64, u32)> {
        self.zip.fingerprint(part_name)
    }

    /// Inflate a part's bytes. A full read is recorded on [`Self::parts_read`].
    pub fn read(&mut self, part_name: &str) -> Result<Option<Vec<u8>>, OpcError> {
        Ok(self.zip.read(part_name)?)
    }

    /// Parts fully inflated via [`Self::read`] / [`Self::text`] (and streams that ran to EOF).
    pub fn parts_read(&self) -> &[String] {
        self.zip.parts_read()
    }

    /// Parts whose inflate started, including [`Self::stream_part`] calls that stopped early.
    pub fn touched_parts(&self) -> &[String] {
        self.zip.touched_parts()
    }

    /// Stream-inflate a part. `on_chunk` returns `false` to stop before EOF so the rest of the
    /// deflate stream is not read. `Ok(Some(true))` is a full read; `Ok(Some(false))` stopped
    /// early; `Ok(None)` means the part is absent (and is not recorded).
    pub fn stream_part<F>(&mut self, part_name: &str, on_chunk: F) -> Result<Option<bool>, OpcError>
    where
        F: FnMut(&[u8]) -> bool,
    {
        let mut on_chunk = on_chunk;
        let mut aborted = false;
        let streamed = self.zip.stream_part(part_name, |chunk| {
            if super::cancel::checkpoint().is_err() {
                aborted = true;
                return false;
            }
            on_chunk(chunk)
        })?;
        if aborted {
            return Err(OpcError::Aborted);
        }
        Ok(streamed)
    }

    fn read_text_uncached(
        zip: &mut ZipPackage<'_>,
        part_name: &str,
    ) -> Result<Option<String>, OpcError> {
        super::cancel::checkpoint()?;
        let xml = super::repair::is_xml_part(part_name);
        // A damaged XML part keeps what could be inflated; a safety limit still refuses the file.
        let (bytes, stream_error) = match zip.read(part_name) {
            Ok(Some(bytes)) => (bytes, None),
            Ok(None) => return Ok(None),
            Err(e) if xml && super::repair::is_damage(&e) => {
                let (bytes, reason) = super::repair::salvage(zip, part_name, &e);
                (bytes, Some(reason))
            }
            Err(e) => return Err(e.into()),
        };
        // `from_utf8` adopts the inflated buffer: `from_utf8_lossy(..).into_owned()` copied it, so a
        // 83 MB worksheet part was resident twice at the peak of the load.
        let mut text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        };
        if text.starts_with('\u{feff}') {
            text.drain(..'\u{feff}'.len_utf8());
        }
        if xml {
            // Truncated, garbled or DTD-carrying XML is repaired here, once, for every format
            // (and noted), instead of each loader failing or defaulting on its own.
            return Ok(super::repair::vet_text(part_name, text, stream_error));
        }
        Ok(Some(text))
    }

    /// A part decoded as UTF-8 text (BOM stripped), or `None` when absent.
    pub fn text(&mut self, part_name: &str) -> Result<Option<&str>, OpcError> {
        if self.text_cache.contains_key(part_name) {
            return Ok(self.text_cache.get(part_name).map(String::as_str));
        }
        let Some(text) = Self::read_text_uncached(&mut self.zip, part_name)? else {
            return Ok(None);
        };
        self.text_cache.insert(part_name.to_owned(), text);
        Ok(self.text_cache.get(part_name).map(String::as_str))
    }

    /// Like [`Self::text`], but takes ownership and does **not** retain the part in the text cache.
    ///
    /// Use for large one-shot parses (worksheet `sheetData`) so the inflated XML is not held
    /// alongside the cloned shell / cell slices and the Element tree.
    pub fn take_text(&mut self, part_name: &str) -> Result<Option<String>, OpcError> {
        if let Some(text) = self.text_cache.remove(part_name) {
            return Ok(Some(text));
        }
        Self::read_text_uncached(&mut self.zip, part_name)
    }

    /// Whether UTF-8 text for `part_name` is still retained in the in-memory cache.
    pub fn text_is_cached(&self, part_name: &str) -> bool {
        self.text_cache.contains_key(part_name)
    }

    /// Relationships declared by `part_name` (`""` for the package root).
    pub fn rels(&mut self, part_name: &str) -> Result<&IndexMap<String, Relationship>, OpcError> {
        let rels_part = if part_name.is_empty() {
            "_rels/.rels".to_owned()
        } else {
            relationships_part_for(part_name)
        };
        if !self.rels_cache.contains_key(&rels_part) {
            let xml = self.text(&rels_part)?.map(str::to_owned);
            let mut map = parse_relationships(xml.as_deref())?;
            self.drop_dangling(part_name, &mut map);
            self.rels_cache.insert(rels_part.clone(), map);
        }
        Ok(self.rels_cache.get(&rels_part).expect("just inserted"))
    }

    /// Remove internal relationships whose target part is not in the package, and say so.
    fn drop_dangling(&self, part_name: &str, map: &mut IndexMap<String, Relationship>) {
        let dangling: Vec<(String, String)> = map
            .values()
            .filter(|rel| {
                rel.mode != RelMode::External
                    && super::repair::names_a_part(rel)
                    && !super::repair::is_ignorable_rel(&rel.type_)
            })
            .filter_map(|rel| {
                let base = if part_name.is_empty() { "/" } else { part_name };
                let resolved = resolve_part_path(base, &rel.target);
                (self.zip.actual(&resolved).is_none()).then(|| (rel.id.clone(), resolved))
            })
            .collect();
        for (id, target) in dangling {
            if map.shift_remove(&id).is_some() {
                super::repair::note(
                    if part_name.is_empty() {
                        "package"
                    } else {
                        part_name
                    },
                    super::repair::What::Dropped,
                    format!("relationship {id} to {target} was removed: the part is missing"),
                );
            }
        }
    }

    /// The part a relationship points at, or `None` for external targets.
    pub fn target(&self, part_name: &str, rel: &Relationship) -> Option<String> {
        if rel.mode == RelMode::External {
            return None;
        }
        let base = if part_name.is_empty() { "/" } else { part_name };
        let resolved = resolve_part_path(base, &rel.target);
        Some(
            self.zip
                .actual(&resolved)
                .unwrap_or(resolved.as_str())
                .to_owned(),
        )
    }

    /// The first internal target of a relationship type declared by `part_name`.
    pub fn target_of_type(
        &mut self,
        part_name: &str,
        type_: &str,
    ) -> Result<Option<String>, OpcError> {
        let rels: Vec<Relationship> = self.rels(part_name)?.values().cloned().collect();
        for rel in rels {
            if rel.type_ == type_ {
                return Ok(self.target(part_name, &rel));
            }
        }
        Ok(None)
    }

    /// Signature XML part paths (`_xmlsignatures/*.xml`), listed only.
    pub fn signature_parts(&self) -> Vec<&str> {
        detect_digital_signatures(self.zip.part_names())
    }

    /// All signature-related entry paths (including `.sigs` / `.rels`).
    pub fn signature_related_parts(&self) -> Vec<&str> {
        self.zip
            .part_names()
            .filter(|p| is_signature_part(p))
            .collect()
    }

    /// Core / app / custom property part paths from package relationships.
    pub fn property_parts(&mut self) -> Result<PropertyParts, OpcError> {
        Ok(PropertyParts {
            core: self.target_of_type("", relationship_types::CORE_PROPERTIES)?,
            app: self.target_of_type("", relationship_types::EXTENDED_PROPERTIES)?,
            custom: self.target_of_type("", relationship_types::CUSTOM_PROPERTIES)?,
        })
    }

    /// Diagnostic JSON for the part graph (`inspectPackage` / opc_dump).
    pub fn inspect_json(&mut self) -> Result<String, OpcError> {
        use serde_json::{json, Map, Value};

        let mut parts: Vec<String> = self.part_names().map(str::to_owned).collect();
        parts.small_sort();
        let defaults: Map<String, Value> = self
            .content_types
            .defaults
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        let overrides: Map<String, Value> = self
            .content_types
            .overrides
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();

        // Collect every part that has a sibling `.rels` (plus package root).
        let mut rel_owners: Vec<String> = vec![String::new()];
        for name in &parts {
            if name.ends_with(".rels") {
                continue;
            }
            let rels_name = relationships_part_for(name);
            if self.has(&rels_name) {
                rel_owners.push(name.clone());
            }
        }
        rel_owners.small_sort();
        rel_owners.dedup();

        let mut rels_out = Map::new();
        let mut targets_out = Map::new();
        for owner in &rel_owners {
            let key = if owner.is_empty() {
                "".to_owned()
            } else {
                owner.clone()
            };
            let rels = self.rels(owner)?.clone();
            let mut rel_map = Map::new();
            let mut type_targets = Map::new();
            for (id, rel) in &rels {
                rel_map.insert(
                    id.clone(),
                    json!({
                        "id": rel.id,
                        "type": rel.type_,
                        "target": rel.target,
                        "mode": rel.mode.as_str(),
                    }),
                );
                if let Some(resolved) = self.target(owner, rel) {
                    // First target wins per type (target_of_type semantics).
                    type_targets
                        .entry(rel.type_.clone())
                        .or_insert(Value::String(resolved));
                }
            }
            rels_out.insert(key.clone(), Value::Object(rel_map));
            targets_out.insert(key, Value::Object(type_targets));
        }

        let mut signatures: Vec<String> = self
            .signature_parts()
            .into_iter()
            .map(str::to_owned)
            .collect();
        signatures.small_sort();
        let props = self.property_parts()?;

        Ok(json!({
            "format": self.format.as_str(),
            "parts": parts,
            "defaults": defaults,
            "overrides": overrides,
            "rels": rels_out,
            "targets": targets_out,
            "signatures": signatures,
            "properties": {
                "core": props.core,
                "app": props.app,
                "custom": props.custom,
            },
        })
        .to_string())
    }
}

#[cfg(test)]
mod tests {
    use crate::opc::relationships::resolve_part_path;

    // Catches: absolute package targets keeping the leading slash, or `..` failing to leave the
    // declaring folder (zip-slip / wrong part wiring).
    #[test]
    fn resolve_part_path_absolute_and_parent_segments() {
        assert_eq!(
            resolve_part_path("word/document.xml", "/docProps/core.xml"),
            "docProps/core.xml"
        );
        assert_eq!(
            resolve_part_path("word/document.xml", "../customXml/item1.xml"),
            "customXml/item1.xml"
        );
        assert_eq!(
            resolve_part_path("ppt/slides/slide1.xml", "../../evil.xml"),
            "evil.xml"
        );
        // More `..` than depth collapses to a root-relative name (upstream pops until empty).
        assert_eq!(
            resolve_part_path("a/b/c.xml", "../../../../outside.txt"),
            "outside.txt"
        );
    }
}
