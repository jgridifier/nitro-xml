// SPDX-License-Identifier: MIT
//! Pictures and links put in this session: their relationships and media parts.
//!
//! The run writer does not know the package, so it names what a run points at in the attribute itself:
//! `r:embed="nitro-media:word/media/image-1a2b.png"`, `r:id="nitro-link:https://..."`. One pass over the finished
//! `document.xml` gives each target a relationship id.

use std::collections::HashMap;

use nitro_xml_opc::opc::rel_types::{HYPERLINK, IMAGE};
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::write::{PackageWriter, PartWrite};

use super::comment_parts::RelWant;
use crate::edit::host::DocxHost;

pub(crate) const MEDIA: &str = "nitro-media:";
pub(crate) const LINK: &str = "nitro-link:";
const DOCUMENT_PART: &str = "word/document.xml";
/// Ids of our own, so they never meet the `rIdN` the other parts take.
const ID: &str = "rIdNx";

/// Swap every target named in `xml` for a relationship id, add the media parts, and return the relationships.
pub(crate) fn resolve(
    writer: &mut PackageWriter<'_>,
    original: &[u8],
    host: &DocxHost,
    xml: &mut String,
) -> Result<Vec<RelWant>, String> {
    const MARK: &str = "=\"nitro-";
    if !xml.contains(MARK) {
        return Ok(Vec::new());
    }
    let mut package = Package::open(original).map_err(|e| e.to_string())?;
    let mut next = package
        .rels(DOCUMENT_PART)
        .map_err(|e| e.to_string())?
        .keys()
        .filter_map(|id| id.strip_prefix(ID)?.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    let mut ids: HashMap<String, String> = HashMap::new();
    let mut wants = Vec::new();
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml.as_str();
    while let Some(at) = rest.find(MARK) {
        let value = at + 2;
        let Some(len) = rest[value..].find('"') else {
            break;
        };
        let raw = &rest[value..value + len];
        out.push_str(&rest[..value]);
        rest = &rest[value + len..];
        let (type_, target, external) = if let Some(part) = raw.strip_prefix(MEDIA) {
            (IMAGE, part, false)
        } else if let Some(href) = raw.strip_prefix(LINK) {
            (HYPERLINK, href, true)
        } else {
            out.push_str(raw);
            continue;
        };
        if let Some(id) = ids.get(raw) {
            out.push_str(id);
            continue;
        }
        let id = format!("{ID}{next}");
        next += 1;
        let target = unescape(target);
        if !external && !package.has(&target) {
            let bytes = host
                .media
                .get(&target)
                .ok_or_else(|| format!("picture {target} has no image data"))?;
            writer.add(
                target.as_str(),
                PartWrite::bytes(bytes.to_vec()).with_content_type(content_type(&target)),
            );
        }
        wants.push(RelWant {
            type_: type_.to_owned(),
            target: if external {
                target
            } else {
                target.trim_start_matches("word/").to_owned()
            },
            id: Some(id.clone()),
            external,
        });
        out.push_str(&id);
        ids.insert(raw.to_owned(), id);
    }
    out.push_str(rest);
    *xml = out;
    Ok(wants)
}

/// The content type of a media part, by its extension.
pub(crate) fn content_type(part: &str) -> &'static str {
    match part.rsplit('.').next().unwrap_or("") {
        "jpeg" | "jpg" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        _ => "image/png",
    }
}

fn unescape(value: &str) -> String {
    value
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}
