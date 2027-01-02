// SPDX-License-Identifier: MIT
//! Media parts and slide relationships for pictures inserted this session.

use std::collections::{BTreeSet, HashMap};

use indexmap::IndexMap;

use nitro_xml_opc::opc::rel_types::{HYPERLINK, IMAGE, SLIDE, SLIDE_LAYOUT};
use nitro_xml_opc::opc::{relationships_part_for, RelMode, Relationship};
use nitro_xml_opc::write::{PackageWriter, PartWrite};

use crate::edit::chart::{CHART_CT, CHART_REL, PACKAGE_REL, XLSX_CT};
use crate::edit::host::EditableSlide;

pub struct PlannedPicture {
    pub rel_id: String,
    pub part_name: String,
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
    /// The slide's relationship type to the part: an image, or a chart (#1434).
    pub rel_type: &'static str,
    /// Parts that come with it: a chart's own `.rels` and its embedded workbook (name, bytes, content type).
    pub extra: Vec<(String, Vec<u8>, Option<&'static str>)>,
    /// More relationships from the slide to the same part (`rId`, type): a video's or sound's `p14:media` one (#1434).
    pub also: Vec<(String, &'static str)>,
}

/// The slide's relationship types to an inserted video or sound (#1434): `a:videoFile` / `a:audioFile` name the part
/// by the first two, `p14:media` by the last.
pub const VIDEO_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/video";
pub const AUDIO_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/audio";
pub const MEDIA_REL: &str = "http://schemas.microsoft.com/office/2007/relationships/media";

/// The `pic_rels` keys of an inserted video's or sound's two relationships (`a:videoFile` link, `p14:media` embed).
pub fn media_rel_keys(element_id: &str) -> (String, String) {
    (
        format!("{element_id}#media-link"),
        format!("{element_id}#media-embed"),
    )
}

/// The `pic_rels` key of the slide's picture background (Format Background, #1429).
pub const BACKGROUND_REL_KEY: &str = "#background";

/// Insert > Link (#558): a relationship for every link put on the slide `part` this session that its rels don't name
/// yet: an external one to a web or mail address, one to the slide part for a link to a slide (`part_of` is a slide's
/// part by its id). The id comes from the address (`link_rel_id`), so the run's `a:hlinkClick` names it without a rels
/// lookup. Returns whether a rel was added.
pub fn add_link_rels(
    slide: &EditableSlide,
    part: &str,
    rels: &mut IndexMap<String, Relationship>,
    part_of: &dyn Fn(&str) -> Option<String>,
) -> bool {
    let before = rels.len();
    for url in crate::edit::slide_link::new_links(slide) {
        let id = super::slide_xml::link_rel_id(url);
        if rels.contains_key(&id) {
            continue;
        }
        let (type_, target, mode) = if let Some(to) = crate::edit::slide_link::slide_id(url) {
            // The slide was deleted since: the link stays valid by leading to its own slide.
            let to = part_of(to).unwrap_or_else(|| part.to_owned());
            (SLIDE, file_name(&to).to_owned(), RelMode::Internal)
        } else if url.starts_with('#') {
            continue;
        } else {
            (HYPERLINK, url.to_owned(), RelMode::External)
        };
        rels.insert(
            id.clone(),
            Relationship {
                id,
                type_: type_.to_owned(),
                target,
                mode,
            },
        );
    }
    rels.len() != before
}

/// Links of slide `part` to slides that are no longer in the deck (`kept` are the parts that are) lead to `part`
/// itself: PowerPoint repairs a file whose relationship names a missing part. Returns whether one did.
pub fn keep_slide_targets(
    part: &str,
    rels: &mut IndexMap<String, Relationship>,
    kept: &BTreeSet<&str>,
) -> bool {
    let mut changed = false;
    for rel in rels.values_mut().filter(|r| r.type_ == SLIDE) {
        let to = nitro_xml_opc::opc::resolve_part_path(part, &rel.target);
        if !kept.contains(to.trim_start_matches('/')) {
            rel.target = file_name(part).to_owned();
            changed = true;
        }
    }
    changed
}

fn file_name(part: &str) -> &str {
    part.rsplit('/').next().unwrap_or(part)
}

/// Assign a fresh `rId` and `ppt/media/imageN.<ext>` for each element that carries image bytes.
pub fn plan_pictures(
    slide: &EditableSlide,
    rels: &IndexMap<String, Relationship>,
    used_parts: &mut BTreeSet<String>,
    media_store: &std::collections::BTreeMap<String, std::sync::Arc<Vec<u8>>>,
) -> (HashMap<String, String>, Vec<PlannedPicture>) {
    let mut next = 1u32;
    for id in rels.keys() {
        if let Some(n) = id.strip_prefix("rId").and_then(|n| n.parse::<u32>().ok()) {
            next = next.max(n + 1);
        }
    }
    let mut map = HashMap::new();
    let mut planned = Vec::new();
    // Members of a group too: a picture, chart, video or diagram can be grouped before its first save.
    let all = crate::edit::host::walk_elements(&slide.elements);
    for &el in &all {
        let Some(image) = el.image.as_ref() else {
            continue;
        };
        // An SVG picture saved without a PNG copy has no raster part: its blip names only the SVG.
        if !image.bytes.is_empty() {
            let rel_id = format!("rId{next}");
            next += 1;
            let part_name = alloc_media(used_parts, image.format.ext());
            map.insert(el.id.clone(), rel_id.clone());
            planned.push(PlannedPicture {
                rel_id,
                part_name,
                bytes: image.bytes.clone(),
                content_type: image.format.content_type(),
                rel_type: IMAGE,
                extra: Vec::new(),
                also: Vec::new(),
            });
        }
        if let Some(svg) = image.svg.as_ref() {
            let rel_id = format!("rId{next}");
            next += 1;
            let part_name = alloc_media(used_parts, "svg");
            map.insert(svg_rel_key(&el.id), rel_id.clone());
            planned.push(PlannedPicture {
                rel_id,
                part_name,
                bytes: svg.as_bytes().to_vec(),
                content_type: "image/svg+xml",
                rel_type: IMAGE,
                extra: Vec::new(),
                also: Vec::new(),
            });
        }
    }
    // A picture background set this session (Format Background, #1429).
    if let Some(crate::edit::host::SlideBackground::Picture(image)) = &slide.background {
        let rel_id = format!("rId{next}");
        next += 1;
        let part_name = alloc_media(used_parts, image.format.ext());
        map.insert(BACKGROUND_REL_KEY.to_owned(), rel_id.clone());
        planned.push(PlannedPicture {
            rel_id,
            part_name,
            bytes: image.bytes.clone(),
            content_type: image.format.content_type(),
            rel_type: IMAGE,
            extra: Vec::new(),
            also: Vec::new(),
        });
    }
    // Videos and sounds inserted this session (#1434): `ppt/media/mediaN.<ext>`, named by two relationships. One whose
    // file is not in the store (pasted from another deck) is saved as its poster alone.
    for &el in &all {
        let Some(media) = el.image.as_ref().and_then(|i| i.media.as_ref()) else {
            continue;
        };
        let Some(bytes) = media_store.get(&media.key) else {
            continue;
        };
        let link = format!("rId{next}");
        let embed = format!("rId{}", next + 1);
        next += 2;
        let part_name = alloc_numbered(used_parts, "ppt/media/media", &format!(".{}", media.ext));
        let (link_key, embed_key) = media_rel_keys(&el.id);
        map.insert(link_key, link.clone());
        map.insert(embed_key, embed.clone());
        planned.push(PlannedPicture {
            rel_id: link,
            part_name,
            bytes: bytes.as_ref().clone(),
            content_type: if media.content_type == "video/quicktime" {
                "video/quicktime"
            } else {
                match media.ext.as_str() {
                    "mp3" => "audio/mpeg",
                    "m4a" => "audio/mp4",
                    "wav" => "audio/wav",
                    _ => "video/mp4",
                }
            },
            rel_type: match media.kind {
                crate::edit::picture::MediaKind::Video => VIDEO_REL,
                crate::edit::picture::MediaKind::Audio => AUDIO_REL,
            },
            extra: Vec::new(),
            also: vec![(embed, MEDIA_REL)],
        });
    }
    // Charts inserted this session (#1434): `ppt/charts/chartN.xml`, its `.rels` and its embedded workbook.
    for &el in &all {
        let Some(chart) = el.new_chart.as_ref() else {
            continue;
        };
        let Ok(workbook) = chart.workbook() else {
            continue;
        };
        let rel_id = format!("rId{next}");
        next += 1;
        let part_name = alloc_numbered(used_parts, "ppt/charts/chart", ".xml");
        let book = alloc_numbered(
            used_parts,
            "ppt/embeddings/Microsoft_Excel_Worksheet",
            ".xlsx",
        );
        let book_file = book.rsplit('/').next().unwrap_or(book.as_str()).to_owned();
        let chart_rels = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{PACKAGE_REL}" Target="../embeddings/{book_file}"/></Relationships>"#
        );
        map.insert(el.id.clone(), rel_id.clone());
        planned.push(PlannedPicture {
            rel_id,
            bytes: chart.chart_xml("rId1").into_bytes(),
            extra: vec![
                (
                    relationships_part_for(&part_name),
                    chart_rels.into_bytes(),
                    None,
                ),
                (book, workbook, Some(XLSX_CT)),
            ],
            part_name,
            content_type: CHART_CT,
            rel_type: CHART_REL,
            also: Vec::new(),
        });
    }
    // SmartArt inserted this session (#1442): its data, layout, style, colours and drawing parts, one number for all.
    for &el in &all {
        let Some(snap) = el.smartart.as_ref().filter(|s| s.dirty) else {
            continue;
        };
        if el.source_sp_index.is_some() || el.xml_share_of.is_some() || el.clone_xml {
            continue;
        }
        let mut n = 1u32;
        let stems = ["data", "layout", "quickStyle", "colors", "drawing"];
        while stems
            .iter()
            .any(|stem| used_parts.contains(&format!("ppt/diagrams/{stem}{n}.xml")))
        {
            n += 1;
        }
        let ids: Vec<String> = (0..5).map(|k| format!("rId{}", next + k)).collect();
        next += 5;
        let w = crate::edit::smartart::emu(el.width);
        let h = crate::edit::smartart::emu(el.height);
        let seed = format!("ppt/diagrams/data{n}.xml");
        let parts: [(&str, Vec<u8>, &'static str, &'static str); 5] = [
            (
                "data",
                crate::edit::smartart::data_xml(snap, &seed, &ids[4]).into_bytes(),
                DIAGRAM_DATA_CT,
                DIAGRAM_DATA_REL,
            ),
            (
                "layout",
                snap.layout.definition().as_bytes().to_vec(),
                DIAGRAM_LAYOUT_CT,
                DIAGRAM_LAYOUT_REL,
            ),
            (
                "quickStyle",
                crate::edit::smartart::QUICK_STYLE_DEF.as_bytes().to_vec(),
                DIAGRAM_STYLE_CT,
                DIAGRAM_STYLE_REL,
            ),
            (
                "colors",
                crate::edit::smartart::COLORS_DEF.as_bytes().to_vec(),
                DIAGRAM_COLORS_CT,
                DIAGRAM_COLORS_REL,
            ),
            (
                "drawing",
                crate::edit::smartart::drawing_xml(snap, &seed, w, h).into_bytes(),
                DIAGRAM_DRAWING_CT,
                DIAGRAM_DRAWING_REL,
            ),
        ];
        for ((stem, bytes, content_type, rel_type), rel_id) in parts.into_iter().zip(&ids) {
            let part_name = format!("ppt/diagrams/{stem}{n}.xml");
            used_parts.insert(part_name.clone());
            planned.push(PlannedPicture {
                rel_id: rel_id.clone(),
                part_name,
                bytes,
                content_type,
                rel_type,
                extra: Vec::new(),
                also: Vec::new(),
            });
        }
        map.insert(smartart_rel_key(&el.id), ids[..4].join(" "));
    }
    (map, planned)
}

pub const DIAGRAM_DATA_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramData";
pub const DIAGRAM_LAYOUT_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramLayout";
pub const DIAGRAM_STYLE_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramQuickStyle";
pub const DIAGRAM_COLORS_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramColors";
pub const DIAGRAM_DRAWING_REL: &str =
    "http://schemas.microsoft.com/office/2007/relationships/diagramDrawing";
const DIAGRAM_DATA_CT: &str =
    "application/vnd.openxmlformats-officedocument.drawingml.diagramData+xml";
const DIAGRAM_LAYOUT_CT: &str =
    "application/vnd.openxmlformats-officedocument.drawingml.diagramLayout+xml";
const DIAGRAM_STYLE_CT: &str =
    "application/vnd.openxmlformats-officedocument.drawingml.diagramStyle+xml";
const DIAGRAM_COLORS_CT: &str =
    "application/vnd.openxmlformats-officedocument.drawingml.diagramColors+xml";
const DIAGRAM_DRAWING_CT: &str = "application/vnd.ms-office.drawingml.diagramDrawing+xml";

/// The `pic_rels` key of a new diagram's relationship ids (`dm lo qs cs`, space-separated).
pub fn smartart_rel_key(element_id: &str) -> String {
    format!("{element_id}#dgm")
}

/// The `pic_rels` key of an SVG picture's `.svg` part (the element's own id names its PNG copy).
pub fn svg_rel_key(element_id: &str) -> String {
    format!("{element_id}#svg")
}

/// `{stem}N{ext}` with the lowest `N` (from 1) no part uses.
pub(super) fn alloc_numbered(used: &mut BTreeSet<String>, stem: &str, ext: &str) -> String {
    let mut n = 1u32;
    loop {
        let name = format!("{stem}{n}{ext}");
        if used.insert(name.clone()) {
            return name;
        }
        n += 1;
    }
}

/// `ppt/media/imageN.<ext>` with the lowest `N` no media part uses, whatever its extension (the
/// way PowerPoint numbers them).
fn alloc_media(used: &mut BTreeSet<String>, ext: &str) -> String {
    let taken = |used: &BTreeSet<String>, n: u32| {
        let stem = format!("ppt/media/image{n}.");
        used.iter().any(|p| p.starts_with(&stem))
    };
    let mut n = 1u32;
    while taken(used, n) {
        n += 1;
    }
    let name = format!("ppt/media/image{n}.{ext}");
    used.insert(name.clone());
    name
}

/// Add the PNG parts and merge image relationships into the slide `.rels`.
/// No-op when `planned` is empty, so an edit that is not a picture leaves rels untouched.
pub fn attach_pictures(
    writer: &mut PackageWriter<'_>,
    slide_path: &str,
    rels: &IndexMap<String, Relationship>,
    planned: &[PlannedPicture],
) -> Result<(), String> {
    if planned.is_empty() {
        return Ok(());
    }
    let mut map = rels.clone();
    for pic in planned {
        let file = pic
            .part_name
            .rsplit('/')
            .next()
            .unwrap_or(pic.part_name.as_str());
        let folder = pic
            .part_name
            .strip_prefix("ppt/")
            .and_then(|p| p.rsplit_once('/'))
            .map_or("media", |(dir, _)| dir);
        map.insert(
            pic.rel_id.clone(),
            Relationship {
                id: pic.rel_id.clone(),
                type_: pic.rel_type.to_owned(),
                target: format!("../{folder}/{file}"),
                mode: RelMode::Internal,
            },
        );
        for (id, type_) in &pic.also {
            map.insert(
                id.clone(),
                Relationship {
                    id: id.clone(),
                    type_: (*type_).to_owned(),
                    target: format!("../{folder}/{file}"),
                    mode: RelMode::Internal,
                },
            );
        }
        if pic.rel_type == CHART_REL {
            // A chart part is named by an Override, as PowerPoint writes it; its workbook by the `xlsx` Default.
            writer.add(
                pic.part_name.as_str(),
                PartWrite::bytes(pic.bytes.clone()).with_content_type(pic.content_type),
            );
            for (name, bytes, ct) in &pic.extra {
                if let Some(ct) = ct {
                    let ext = name
                        .rsplit('.')
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let mut part = PartWrite::bytes(bytes.clone());
                    match writer
                        .content_types()
                        .defaults
                        .get(&ext)
                        .cloned()
                        .as_deref()
                    {
                        Some(have) if have == *ct => {}
                        Some(_) => part = part.with_content_type(*ct),
                        None => {
                            writer
                                .content_types_mut()
                                .defaults
                                .insert(ext, (*ct).to_owned());
                        }
                    }
                    writer.add(name.as_str(), part);
                } else {
                    writer.add(name.as_str(), PartWrite::bytes(bytes.clone()));
                }
            }
            continue;
        }
        // A Default for the extension covers every part of that kind (what PowerPoint writes). Only a
        // package whose Default for it names another type gets an Override for this part.
        let ext = file
            .rsplit('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let default = writer.content_types().defaults.get(&ext).cloned();
        let mut part = PartWrite::bytes(pic.bytes.clone());
        match default.as_deref() {
            Some(ct) if ct == pic.content_type => {}
            Some(_) => part = part.with_content_type(pic.content_type),
            None => {
                writer
                    .content_types_mut()
                    .defaults
                    .insert(ext, pic.content_type.to_owned());
            }
        }
        writer.add(pic.part_name.as_str(), part);
    }
    writer.add_text(relationships_part_for(slide_path), rels_xml(&map), None);
    Ok(())
}

/// Copy `rels` with the slideLayout `Target` replaced.
/// `None` when every slideLayout relationship already uses `layout_target`.
pub(crate) fn retarget_slide_layout(
    rels: &IndexMap<String, Relationship>,
    layout_target: &str,
) -> Option<IndexMap<String, Relationship>> {
    let mut changed = false;
    let mut out = rels.clone();
    for rel in out.values_mut() {
        if rel.type_ == SLIDE_LAYOUT && rel.target != layout_target {
            rel.target = layout_target.to_owned();
            changed = true;
        }
    }
    changed.then_some(out)
}

pub(crate) fn rels_xml(rels: &IndexMap<String, Relationship>) -> String {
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

fn xml_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}
