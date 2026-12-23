// SPDX-License-Identifier: MIT
//! Pasted and duplicated shapes keep their source `p:sp` subtree (PowerPoint copies the shape XML
//! verbatim). This module finds that pristine subtree in the opened package and copies the
//! relationships it references (`a:hlinkClick/@r:id`, `a:blip/@r:embed`, ...) into the destination
//! slide with fresh ids, so a paste onto another slide resolves them.

use std::collections::HashMap;

use indexmap::IndexMap;

use nitro_xml_opc::opc::rel_types::{HYPERLINK, IMAGE, SLIDE};
use nitro_xml_opc::opc::{RelMode, Relationship};
use nitro_xml_opc::xml::ns;
use nitro_xml_opc::xml::{Element, Node};

use crate::edit::host::{CloneOrigin, EditableElement, EditableSlide};

use super::slide_xml::source_nodes;

type Rels = IndexMap<String, Relationship>;

const MEDIA_TYPES: &[&str] = &[
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/video",
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/audio",
    "http://schemas.microsoft.com/office/2007/relationships/media",
];

/// A slide part loaded for cloning: its top-level shapes as parsed at open, and its relationships.
pub struct SourcePart {
    pub nodes: Vec<Element>,
    pub rels: Rels,
}

/// Loads a slide part's `(xml, rels)` from the package; `None` when the part is missing.
pub type PartLoader<'a> = dyn FnMut(&str) -> Result<Option<(String, Rels)>, String> + 'a;

/// Pristine source nodes for the cloned shapes of one slide, plus the relationship ids their
/// copies use on that slide.
#[derive(Default)]
pub struct CloneSources {
    parts: HashMap<String, SourcePart>,
    /// (source part, source `rId`) -> `rId` on the destination slide. Empty for same-slide copies.
    rid_map: HashMap<(String, String), String>,
}

/// Elements of `slide` written from a pristine source node, those in a group made this session included.
fn cloned(slide: &EditableSlide) -> impl Iterator<Item = (&EditableElement, &CloneOrigin)> {
    crate::edit::host::walk_elements(&slide.elements)
        .into_iter()
        .filter_map(|el| {
            el.clone_origin
                .as_ref()
                .filter(|_| el.clone_xml)
                .map(|origin| (el, origin))
        })
}

/// The shape `origin` names among its part's `nodes`: a top-level one, or a member of a group.
fn node_at(nodes: &[Element], origin: &CloneOrigin) -> Option<Element> {
    let mut node = nodes.get(origin.index)?;
    let mut group_fill = None;
    for &(slot, of) in &origin.path {
        // The group's own fill, which a member with `a:grpFill` shows.
        if let Some(fill) = super::slide_xml::group_fill(node) {
            group_fill = Some(fill);
        }
        let kids = super::slide_xml::group_shapes(node);
        if kids.len() != of {
            return None;
        }
        node = kids.get(slot)?;
    }
    let mut copy = node.clone();
    if !origin.path.is_empty() {
        super::slide_xml::take_group_fill(&mut copy, group_fill);
    }
    Some(copy)
}

impl CloneSources {
    /// Load every part `slide`'s cloned shapes come from and copy the relationships they use into
    /// `dest_rels`. Returns whether `dest_rels` grew. Fails (no degraded copy) when a source node
    /// or a relationship it references cannot be resolved, or cannot be shared across slides.
    pub fn prepare(
        slide: &EditableSlide,
        dest_rels: &mut Rels,
        load: &mut PartLoader<'_>,
    ) -> Result<(Self, bool), String> {
        let mut out = Self::default();
        let own = slide.origin_part();
        let mut added = false;
        for (el, origin) in cloned(slide) {
            if !out.parts.contains_key(&origin.part) {
                let (xml, rels) = load(&origin.part)?.ok_or_else(|| {
                    format!(
                        "cannot copy {}: its source slide {} is missing",
                        el.id, origin.part
                    )
                })?;
                out.parts.insert(
                    origin.part.clone(),
                    SourcePart {
                        nodes: source_nodes(&xml)?,
                        rels,
                    },
                );
            }
            let part = &out.parts[&origin.part];
            let node = node_at(&part.nodes, origin).ok_or_else(|| {
                format!(
                    "cannot copy {}: shape {} of {} is missing",
                    el.id, origin.index, origin.part
                )
            })?;
            if own == Some(origin.part.as_str()) {
                continue;
            }
            let mut ids = Vec::new();
            collect_rel_ids(&node, &mut ids);
            for rid in ids {
                let key = (origin.part.clone(), rid.clone());
                if out.rid_map.contains_key(&key) {
                    continue;
                }
                let src = part.rels.get(&rid).ok_or_else(|| {
                    format!(
                        "cannot copy {}: relationship {rid} of {} does not resolve",
                        el.id, origin.part
                    )
                })?;
                if !shareable(src) {
                    return Err(format!(
                        "cannot copy {} to another slide: it references a {} part",
                        el.id,
                        src.type_.rsplit('/').next().unwrap_or(&src.type_)
                    ));
                }
                let (id, new) = dest_rel_for(dest_rels, src);
                added |= new;
                out.rid_map.insert(key, id);
            }
        }
        Ok((out, added))
    }

    /// A copy of the pristine source node, with its relationship ids remapped for the slide.
    pub fn node(&self, origin: &CloneOrigin) -> Option<Element> {
        let mut copy = node_at(&self.parts.get(&origin.part)?.nodes, origin)?;
        if !self.rid_map.is_empty() {
            remap_rel_ids(&mut copy, &origin.part, &self.rid_map);
        }
        Some(copy)
    }
}

/// Refuse a paste of `clip` onto `dest` whose copies could not be written verbatim: a source slide
/// or shape that is gone, or a relationship that does not resolve or cannot be shared.
pub fn check_paste(
    package: &[u8],
    dest: &EditableSlide,
    clip: &[EditableElement],
) -> Result<(), String> {
    let mut probe = EditableSlide {
        id: dest.id.clone(),
        path: dest.path.clone(),
        notes: None,
        elements: clip.to_vec(),
        source_slide_id: dest.source_slide_id.clone(),
        layout_target: None,
        hidden: dest.hidden,
        background: None,
        hide_master_shapes: None,
        transition: None,
        transition_dirty: false,
        animations: Vec::new(),
        animations_dirty: false,
        section: None,
        comments: Vec::new(),
        comments_dirty: false,
    };
    for el in &mut probe.elements {
        el.clone_xml = el.clone_origin.is_some();
    }
    let mut pkg = nitro_xml_opc::opc::Package::open(package).map_err(|e| e.to_string())?;
    CloneSources::prepare(&probe, &mut Rels::new(), &mut |part| {
        load_part(&mut pkg, part)
    })
    .map(|_| ())
}

/// A slide part's text and relationships from the package its `clone_origin` indexes into: the
/// package as opened, never the live or re-saved one.
pub fn load_part(
    pkg: &mut nitro_xml_opc::opc::Package,
    part: &str,
) -> Result<Option<(String, Rels)>, String> {
    let Some(xml) = pkg
        .text(part)
        .map_err(|e| e.to_string())?
        .map(str::to_owned)
    else {
        return Ok(None);
    };
    let rels = pkg.rels(part).map_err(|e| e.to_string())?.clone();
    Ok(Some((xml, rels)))
}

/// Relationships a copy can share with its source: the part behind them is not owned by one slide.
fn shareable(rel: &Relationship) -> bool {
    rel.mode == RelMode::External
        || matches!(rel.type_.as_str(), IMAGE | HYPERLINK | SLIDE)
        || MEDIA_TYPES.contains(&rel.type_.as_str())
}

/// The destination relationship equal to `src`, or a new one with the next free `rIdN`.
fn dest_rel_for(dest: &mut Rels, src: &Relationship) -> (String, bool) {
    if let Some(found) = dest
        .values()
        .find(|r| r.type_ == src.type_ && r.target == src.target && r.mode == src.mode)
    {
        return (found.id.clone(), false);
    }
    let mut next = 1u32;
    for id in dest.keys() {
        if let Some(n) = id.strip_prefix("rId").and_then(|n| n.parse::<u32>().ok()) {
            next = next.max(n + 1);
        }
    }
    let id = format!("rId{next}");
    dest.insert(
        id.clone(),
        Relationship {
            id: id.clone(),
            type_: src.type_.clone(),
            target: src.target.clone(),
            mode: src.mode,
        },
    );
    (id, true)
}

fn rel_attrs(el: &mut Element) -> impl Iterator<Item = &mut nitro_xml_opc::xml::Attr> {
    el.attrs
        .iter_mut()
        .filter(|a| a.ns.as_deref() == Some(ns::R) && !a.value.is_empty())
}

fn collect_rel_ids(el: &Element, out: &mut Vec<String>) {
    walk(el, &mut |e| {
        for a in &e.attrs {
            if a.ns.as_deref() == Some(ns::R) && !a.value.is_empty() && !out.contains(&a.value) {
                out.push(a.value.clone());
            }
        }
    });
}

fn walk(el: &Element, f: &mut impl FnMut(&Element)) {
    f(el);
    for child in &el.children {
        if let Node::Element(e) = child {
            walk(e, f);
        }
    }
}

fn remap_rel_ids(el: &mut Element, part: &str, map: &HashMap<(String, String), String>) {
    for a in rel_attrs(el) {
        if let Some(new) = map.get(&(part.to_owned(), a.value.clone())) {
            a.value = new.clone();
        }
    }
    for child in &mut el.children {
        if let Node::Element(e) = child {
            remap_rel_ids(e, part, map);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use nitro_xml_opc::opc::Package;

    use crate::edit::host::CloneOrigin;
    use crate::edit::host::TextStylePatch;
    use crate::editor::PptxEditor;
    use crate::write::save_pptx;

    const NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;

    const RUN_ONE: &str = r#"<a:r><a:rPr b="1" dirty="0" err="1" kern="1200" lang="en-US" noProof="1" smtClean="0" spc="20" sz="2400"><a:ln w="9525"><a:solidFill><a:schemeClr val="accent2"><a:lumMod val="75000"/></a:schemeClr></a:solidFill></a:ln><a:gradFill><a:gsLst><a:gs pos="0"><a:schemeClr val="accent1"><a:alpha val="50000"/></a:schemeClr></a:gs><a:gs pos="100000"><a:srgbClr val="FF0000"/></a:gs></a:gsLst><a:lin ang="5400000" scaled="0"/></a:gradFill><a:effectLst><a:outerShdw blurRad="38100" dir="5400000" dist="25400"><a:srgbClr val="000000"><a:alpha val="40000"/></a:srgbClr></a:outerShdw></a:effectLst><a:highlight><a:srgbClr val="FFFF00"/></a:highlight><a:uLnTx/><a:uFillTx/><a:latin charset="0" panose="020B0004020202020204" pitchFamily="34" typeface="Aptos"/><a:ea typeface="Meiryo"/><a:cs typeface="Arial"/><a:sym typeface="Wingdings"/><a:hlinkClick r:id="rId2"/><a:hlinkMouseOver r:id="rId2"/><a:rtl/></a:rPr><a:t>Alpha </a:t></a:r>"#;
    const RUN_TWO: &str = r#"<a:r><a:rPr lang="fr-FR" sz="1800"><a:solidFill><a:schemeClr val="tx1"><a:lumMod val="65000"/><a:lumOff val="35000"/></a:schemeClr></a:solidFill></a:rPr><a:t>beta</a:t></a:r>"#;
    const EXT: &str = r#"<a:extLst><a:ext uri="{FF2B5EF4-FFF2-40B4-BE49-F238E27FC236}"><a16:creationId xmlns:a16="http://schemas.microsoft.com/office/drawing/2014/main" id="{11111111-2222-3333-4444-555555555555}"/></a:ext></a:extLst>"#;

    fn tx_body() -> String {
        format!(
            r#"<p:txBody><a:bodyPr anchor="ctr" lIns="91440" rtlCol="0" wrap="square"><a:normAutofit fontScale="92500"/></a:bodyPr><a:lstStyle><a:lvl1pPr marL="0"><a:defRPr sz="3200"/></a:lvl1pPr></a:lstStyle><a:p><a:pPr algn="ctr" indent="-285750" marL="285750"><a:lnSpc><a:spcPct val="90000"/></a:lnSpc><a:spcBef><a:spcPts val="600"/></a:spcBef><a:buFont typeface="Arial"/><a:buChar char="•"/></a:pPr>{RUN_ONE}{RUN_TWO}<a:endParaRPr lang="fr-FR" sz="1800"/></a:p></p:txBody>"#
        )
    }

    fn sp_pr() -> &'static str {
        r#"<p:spPr><a:xfrm><a:off x="952500" y="952500"/><a:ext cx="2857500" cy="952500"/></a:xfrm><a:prstGeom prst="roundRect"><a:avLst/></a:prstGeom><a:gradFill><a:gsLst><a:gs pos="0"><a:schemeClr val="accent3"><a:tint val="60000"/></a:schemeClr></a:gs><a:gs pos="100000"><a:schemeClr val="accent3"/></a:gs></a:gsLst><a:lin ang="0"/></a:gradFill><a:ln w="19050"><a:solidFill><a:schemeClr val="accent3"><a:shade val="50000"/></a:schemeClr></a:solidFill></a:ln><a:effectLst><a:glow rad="63500"><a:schemeClr val="accent1"><a:alpha val="40000"/></a:schemeClr></a:glow></a:effectLst></p:spPr>"#
    }

    const STYLE: &str = r#"<p:style><a:lnRef idx="2"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="0"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></p:style>"#;

    fn rich_sp() -> String {
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Rich">{EXT}</p:cNvPr><p:cNvSpPr/><p:nvPr/></p:nvSpPr>{}{STYLE}{}</p:sp>"#,
            sp_pr(),
            tx_body()
        )
    }

    const PIC: &str = r#"<p:pic><p:nvPicPr><p:cNvPr id="3" name="Logo"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId3"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="5000000" y="952500"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#;

    fn slide(shapes: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld {NS}><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree></p:cSld></p:sld>"#
        )
    }

    fn rels(items: &[(&str, &str, &str, bool)]) -> String {
        let mut out = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
        );
        for (id, ty, target, external) in items {
            let mode = if *external {
                r#" TargetMode="External""#
            } else {
                ""
            };
            out.push_str(&format!(
                r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{ty}" Target="{target}"{mode}/>"#
            ));
        }
        out.push_str("</Relationships>");
        out
    }

    /// Two slides. Slide 1 holds the rich shape and a picture; slide 2 reuses `rId2` and `rId3`
    /// for different targets, so a paste onto it must allocate fresh ids.
    fn deck() -> Vec<u8> {
        let pres = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:presentation {NS}><p:sldIdLst><p:sldId id="256" r:id="rId2"/><p:sldId id="257" r:id="rId3"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#
        );
        let pres_rels = rels(&[
            ("rId2", "slide", "slides/slide1.xml", false),
            ("rId3", "slide", "slides/slide2.xml", false),
        ]);
        let root_rels = rels(&[("rId1", "officeDocument", "ppt/presentation.xml", false)]);
        let types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/><Override PartName="/ppt/slides/slide2.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/></Types>"#;
        let s1 = slide(&format!("{}{PIC}", rich_sp()));
        let s2 = slide(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Other"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:sp><p:pic><p:nvPicPr><p:cNvPr id="3" name="Other pic"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId3"/></p:blipFill><p:spPr><a:xfrm><a:off x="0" y="3000000"/><a:ext cx="952500" cy="952500"/></a:xfrm></p:spPr></p:pic>"#,
        );
        let r1 = rels(&[
            ("rId2", "hyperlink", "https://example.com/a", true),
            ("rId3", "image", "../media/one.png", false),
        ]);
        let r2 = rels(&[
            ("rId2", "hyperlink", "https://example.com/other", true),
            ("rId3", "image", "../media/two.png", false),
        ]);
        let parts: Vec<(&str, Vec<u8>)> = vec![
            ("[Content_Types].xml", types.as_bytes().to_vec()),
            ("_rels/.rels", root_rels.into_bytes()),
            ("ppt/presentation.xml", pres.into_bytes()),
            ("ppt/_rels/presentation.xml.rels", pres_rels.into_bytes()),
            ("ppt/slides/slide1.xml", s1.into_bytes()),
            ("ppt/slides/_rels/slide1.xml.rels", r1.into_bytes()),
            ("ppt/slides/slide2.xml", s2.into_bytes()),
            ("ppt/slides/_rels/slide2.xml.rels", r2.into_bytes()),
            ("ppt/media/one.png", vec![1, 2, 3]),
            ("ppt/media/two.png", vec![4, 5, 6]),
        ];
        let mut cursor = Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in &parts {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        cursor.into_inner()
    }

    fn part(bytes: &[u8], name: &str) -> String {
        Package::open(bytes)
            .expect("open")
            .text(name)
            .expect("read")
            .unwrap_or_default()
            .to_owned()
    }

    /// Every `<tag ...>...</tag>` span of `xml`, in order.
    fn spans<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        let mut out = Vec::new();
        let mut rest = xml;
        while let Some(i) = rest.find(&open) {
            let j = rest[i..].find(&close).expect("close") + close.len();
            out.push(&rest[i..i + j]);
            rest = &rest[i + j..];
        }
        out
    }

    /// Paste `source` (element `index` of slide 0) onto `dest`, optionally cutting it first.
    fn paste(dest: u32, index: usize, cut: bool) -> (Vec<u8>, PptxEditor) {
        let bytes = deck();
        let mut editor = PptxEditor::open(&bytes).expect("open");
        let clip = {
            let slide = &editor.session.host.slides[0];
            vec![slide.clip_copy(&slide.elements[index])]
        };
        if cut {
            let id = clip[0].id.clone();
            editor
                .session
                .host
                .delete_shape(0, Some(&id), None)
                .expect("cut");
        }
        editor.set_slide(dest).expect("slide");
        editor.paste_clipboard_shapes(&clip, 9.6).expect("paste");
        let saved = save_pptx(&editor.session.host, &bytes).expect("save");
        (saved, editor)
    }

    #[test]
    fn pasted_shape_keeps_source_xml_on_the_same_slide_and_after_a_cut() {
        // Catches: a pasted shape rebuilt from the edit model, losing rPr children (ea/cs/sym/ln/effectLst/highlight/uLn/uFill/rtl), scheme and gradient fills, pPr, bodyPr, lstStyle, spPr effects and p:style.
        for cut in [false, true] {
            let (saved, _) = paste(0, 0, cut);
            let xml = part(&saved, "ppt/slides/slide1.xml");
            let sps = spans(&xml, "p:sp");
            let pasted = sps.last().expect("pasted shape");
            assert_eq!(sps.len(), if cut { 1 } else { 2 }, "{xml}");
            assert_eq!(spans(pasted, "p:txBody"), [tx_body().as_str()], "cut={cut}");
            assert!(pasted.contains(STYLE), "cut={cut}: {pasted}");
            // spPr equal but for the 0.1in nudge of the transform.
            let want = sp_pr()
                .replace(
                    r#"<a:off x="952500" y="952500"/>"#,
                    r#"<a:off x="1043940" y="1043940"/>"#,
                )
                .replace("<a:xfrm>", r#"<a:xfrm rot="0">"#);
            assert_eq!(spans(pasted, "p:spPr"), [want.as_str()], "cut={cut}");
            assert!(pasted.contains(EXT), "extLst namespace kept: {pasted}");
        }
    }

    #[test]
    fn duplicated_shape_keeps_source_xml() {
        // Catches: the editor's Duplicate rebuilding the copy from the edit model instead of cloning the source p:sp.
        let bytes = deck();
        let mut editor = PptxEditor::open(&bytes).expect("open");
        let id = editor.session.host.slides[0].elements[0].id.clone();
        editor.select_elements([id]);
        editor
            .dispatch_command("home.duplicate", &serde_json::json!({}))
            .expect("duplicate");
        let saved = save_pptx(&editor.session.host, &bytes).expect("save");
        let xml = part(&saved, "ppt/slides/slide1.xml");
        let sps = spans(&xml, "p:sp");
        assert_eq!(sps.len(), 2, "{xml}");
        assert_eq!(spans(sps[1], "p:txBody"), [tx_body().as_str()]);
        assert!(sps[1].contains(STYLE) && sps[1].contains(EXT), "{}", sps[1]);
    }

    #[test]
    fn cross_slide_paste_copies_hyperlink_and_picture_rels_with_new_ids() {
        // Catches: a paste onto another slide leaving r:id/r:embed pointing at the destination's unrelated rId2/rId3, or rebuilding the shape without its hyperlinks.
        let (saved, _) = paste(1, 0, false);
        let xml = part(&saved, "ppt/slides/slide2.xml");
        let rels_xml = part(&saved, "ppt/slides/_rels/slide2.xml.rels");
        let sps = spans(&xml, "p:sp");
        let pasted = sps.last().expect("pasted");
        let link = pasted
            .split(r#"<a:hlinkClick r:id=""#)
            .nth(1)
            .and_then(|r| r.split('"').next())
            .expect("hlinkClick");
        assert_ne!(link, "rId2", "{pasted}");
        assert!(
            rels_xml.contains(&format!(r#"Id="{link}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/a" TargetMode="External""#)),
            "{rels_xml}"
        );
        // The hover link shared the source's rId2, so it follows to the same copy.
        assert!(
            pasted.contains(&format!(r#"<a:hlinkMouseOver r:id="{link}"/>"#)),
            "{pasted}"
        );
        assert_eq!(
            spans(pasted, "p:txBody"),
            [tx_body()
                .replace(r#"r:id="rId2""#, &format!(r#"r:id="{link}""#))
                .as_str()]
        );
        // The destination's own rels are untouched.
        assert!(rels_xml.contains(r#"Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/other""#));
        // A picture copies its image rel the same way.
        let (saved, _) = paste(1, 1, false);
        let xml = part(&saved, "ppt/slides/slide2.xml");
        let rels_xml = part(&saved, "ppt/slides/_rels/slide2.xml.rels");
        let embed = xml
            .rsplit(r#"<a:blip r:embed=""#)
            .next()
            .and_then(|r| r.split('"').next())
            .expect("embed");
        assert!(
            rels_xml.contains(&format!(r#"Id="{embed}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/one.png""#)),
            "embed={embed} {rels_xml}"
        );
    }

    #[test]
    fn editing_a_pasted_shape_changes_only_the_edited_run() {
        // Catches: an edit after paste rebuilding the pasted shape's a:rPr from the model and dropping what the model does not carry.
        let bytes = deck();
        let mut editor = PptxEditor::open(&bytes).expect("open");
        let clip = {
            let slide = &editor.session.host.slides[0];
            vec![slide.clip_copy(&slide.elements[0])]
        };
        editor.paste_clipboard_shapes(&clip, 9.6).expect("paste");
        let id = editor.session.host.slides[0]
            .elements
            .last()
            .expect("copy")
            .id
            .clone();
        editor
            .session
            .host
            .set_text_style(
                0,
                Some(&id),
                None,
                TextStylePatch {
                    italic: Some(true),
                    ..TextStylePatch::default()
                },
            )
            .expect("style");
        let saved = save_pptx(&editor.session.host, &bytes).expect("save");
        let xml = part(&saved, "ppt/slides/slide1.xml");
        let sps = spans(&xml, "p:sp");
        let (source, pasted) = (sps[0], sps[1]);
        assert_eq!(
            source,
            spans(&part(&bytes, "ppt/slides/slide1.xml"), "p:sp")[0]
        );
        let want = tx_body().replacen(r#"b="1" kern"#, r#"b="1" i="1" kern"#, 1);
        let got = spans(pasted, "p:txBody")[0];
        assert_eq!(
            got.replace(r#" i="1""#, ""),
            tx_body(),
            "only italic differs: {got}"
        );
        assert!(got.contains(r#" i="1""#), "{got} vs {want}");
        assert!(got.contains(RUN_TWO), "second run untouched: {got}");
    }

    #[test]
    fn paste_that_cannot_carry_its_relationships_is_refused() {
        // Catches: an unresolvable relationship silently pasted as a dangling r:id (a degraded copy).
        let bytes = deck();
        let broken = {
            let mut text = part(&bytes, "ppt/slides/_rels/slide1.xml.rels");
            text = text.replace(r#"Id="rId2""#, r#"Id="rId9""#);
            text
        };
        // Rebuild the deck with slide 1's rels missing rId2.
        let mut pkg = nitro_xml_opc::write::PackageWriter::open(&bytes).expect("writer");
        pkg.replace("ppt/slides/_rels/slide1.xml.rels", broken.into_bytes());
        let bytes = pkg.finish().expect("finish");
        let mut editor = PptxEditor::open(&bytes).expect("open");
        let clip = {
            let slide = &editor.session.host.slides[0];
            vec![slide.clip_copy(&slide.elements[0])]
        };
        editor.set_slide(1).expect("slide");
        let err = editor
            .paste_clipboard_shapes(&clip, 9.6)
            .expect_err("refused");
        assert!(format!("{err:?}").contains("rId2"), "{err:?}");
        assert_eq!(
            editor.session.host.slides[1].elements.len(),
            2,
            "nothing pasted"
        );
    }

    const BOLD_BETA: &str = r#"<a:r><a:rPr lang="fr-FR" sz="1800" b="1"><a:solidFill><a:schemeClr val="tx1"><a:lumMod val="65000"/><a:lumOff val="35000"/></a:schemeClr></a:solidFill></a:rPr><a:t>delta</a:t></a:r>"#;
    const SLIDE1: &str = "ppt/slides/slide1.xml";
    const SLIDE2: &str = "ppt/slides/slide2.xml";

    /// Edit source shape A on slide 1 the way the editor does, before it is copied.
    fn edit_source(editor: &mut PptxEditor) -> String {
        use crate::edit::host::GeometryPatch;
        use crate::edit::text::RunStylePatch;
        let host = &mut editor.session.host;
        let id = host.slides[0].elements[0].id.clone();
        host.set_fill(
            0,
            Some(&id),
            None,
            Some(Some("#00FF00".to_owned())),
            Some("solid"),
        )
        .expect("fill");
        host.set_run_style(
            0,
            Some(&id),
            None,
            0,
            1,
            &RunStylePatch {
                bold: Some(true),
                italic: None,
                underline: None,
                strike: None,
                font_size: None,
                color: None,
            },
        )
        .expect("bold one word");
        host.set_shape_text(0, Some(&id), None, "Alpha delta")
            .expect("text");
        host.patch_geometry(
            0,
            Some(&id),
            None,
            GeometryPatch {
                width: Some(400.0),
                ..GeometryPatch::default()
            },
        )
        .expect("resize");
        id
    }

    /// `sp` is a saved copy of shape A with every pre-copy edit and nothing else changed.
    fn assert_edited_copy(sp: &str, link: &str) {
        let want = tx_body()
            .replace(RUN_TWO, BOLD_BETA)
            .replace(r#"r:id="rId2""#, &format!(r#"r:id="{link}""#));
        assert_eq!(spans(sp, "p:txBody"), [want.as_str()], "{sp}");
        let sp_pr = spans(sp, "p:spPr")[0];
        assert!(
            sp_pr.contains(r#"<a:solidFill><a:srgbClr val="00FF00"/></a:solidFill>"#),
            "{sp_pr}"
        );
        assert!(!sp_pr.contains("gradFill"), "{sp_pr}");
        assert!(
            sp_pr.contains(r#"<a:ext cx="3810000" cy="952500"/>"#),
            "{sp_pr}"
        );
        assert!(sp_pr.contains("<a:effectLst><a:glow") && sp_pr.contains("<a:ln w=\"19050\">"));
        assert!(sp.contains(STYLE) && sp.contains(EXT), "{sp}");
    }

    #[test]
    fn run_style_bold_is_saved_on_an_existing_shape() {
        // Catches: set_run_style on one word of an existing shape updating only the model, so the save silently drops the bold.
        let bytes = deck();
        let mut editor = PptxEditor::open(&bytes).expect("open");
        edit_source(&mut editor);
        let saved = save_pptx(&editor.session.host, &bytes).expect("save");
        let sps_xml = part(&saved, SLIDE1);
        let sps = spans(&sps_xml, "p:sp");
        assert_eq!(
            spans(sps[0], "p:txBody"),
            [tx_body().replace(RUN_TWO, BOLD_BETA).as_str()]
        );
    }

    #[test]
    fn edits_made_before_the_copy_survive_paste_and_duplicate() {
        // Catches: a copy taken from the pristine source node dropping the fill, bold word, text and size the user changed before copying.
        let bytes = deck();
        let mut editor = PptxEditor::open(&bytes).expect("open");
        edit_source(&mut editor);
        let clip = {
            let slide = &editor.session.host.slides[0];
            vec![slide.clip_copy(&slide.elements[0])]
        };
        editor.set_slide(1).expect("slide");
        editor.paste_clipboard_shapes(&clip, 9.6).expect("paste");
        editor.set_slide(0).expect("slide");
        let id = editor.session.host.slides[0].elements[0].id.clone();
        editor.select_elements([id]);
        editor
            .dispatch_command("home.duplicate", &serde_json::json!({}))
            .expect("duplicate");
        let saved = save_pptx(&editor.session.host, &bytes).expect("save");
        let (x1, x2) = (part(&saved, SLIDE1), part(&saved, SLIDE2));
        let dup = spans(&x1, "p:sp");
        assert_eq!(dup.len(), 2);
        assert_edited_copy(dup[1], "rId2");
        let rels_xml = part(&saved, "ppt/slides/_rels/slide2.xml.rels");
        let pasted = *spans(&x2, "p:sp").last().expect("pasted");
        let link = pasted
            .split(r#"<a:hlinkClick r:id=""#)
            .nth(1)
            .and_then(|r| r.split('"').next())
            .expect("link");
        assert_ne!(link, "rId2");
        assert!(rels_xml.contains(&format!(r#"Id="{link}""#)), "{rels_xml}");
        assert_edited_copy(pasted, link);
    }

    #[test]
    fn origin_is_stable_when_the_source_slide_changes_before_the_paste() {
        // Catches: clone_origin indexing the live slide instead of the opened package, so a delete, Bring to Front, slide reorder or mid-session save makes a paste copy another shape's XML.
        use crate::edit::shapes::ZOrder;
        let bytes = deck();
        let mut editor = PptxEditor::open(&bytes).expect("open");
        let clip = {
            let slide = &editor.session.host.slides[0];
            vec![slide.clip_copy(&slide.elements[0])]
        };
        assert_eq!(
            clip[0].clone_origin,
            Some(CloneOrigin {
                part: SLIDE1.into(),
                index: 0,
                path: Vec::new(),
            })
        );
        let (rich, pic) = {
            let els = &editor.session.host.slides[0].elements;
            (els[0].id.clone(), els[1].id.clone())
        };
        editor
            .session
            .host
            .reorder(0, Some(&rich), None, ZOrder::BringToFront)
            .expect("front");
        editor
            .session
            .host
            .delete_shape(0, Some(&pic), None)
            .expect("delete");
        editor.save().expect("mid-session save");
        editor.session.host.reorder_slide(0, 1).expect("reorder");
        editor.set_slide(0).expect("slide");
        editor.paste_clipboard_shapes(&clip, 9.6).expect("paste");
        let saved = editor.save().expect("save");
        let x2 = part(&saved, SLIDE2);
        let pasted = *spans(&x2, "p:sp").last().expect("pasted");
        let link = pasted
            .split(r#"<a:hlinkClick r:id=""#)
            .nth(1)
            .and_then(|r| r.split('"').next())
            .expect("link");
        assert_eq!(
            spans(pasted, "p:txBody"),
            [tx_body()
                .replace(r#"r:id="rId2""#, &format!(r#"r:id="{link}""#))
                .as_str()]
        );
        assert!(pasted.contains(r#"name="Rich""#), "{pasted}");
    }

    #[test]
    fn paste_after_the_source_slide_is_deleted_copies_from_the_opened_part() {
        // Catches: deleting the source slide before the paste giving another slide's shape, a dangling rel or a degraded copy.
        let bytes = deck();
        let mut editor = PptxEditor::open(&bytes).expect("open");
        let clip = {
            let slide = &editor.session.host.slides[0];
            vec![slide.clip_copy(&slide.elements[0])]
        };
        editor.session.host.delete_slide(0).expect("delete slide");
        editor.set_slide(0).expect("slide");
        editor.paste_clipboard_shapes(&clip, 9.6).expect("paste");
        let saved = editor.save().expect("save");
        let x2 = part(&saved, SLIDE2);
        let rels_xml = part(&saved, "ppt/slides/_rels/slide2.xml.rels");
        let pasted = *spans(&x2, "p:sp").last().expect("pasted");
        let link = pasted
            .split(r#"<a:hlinkClick r:id=""#)
            .nth(1)
            .and_then(|r| r.split('"').next())
            .expect("link");
        assert!(rels_xml.contains(&format!(r#"Id="{link}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/a""#)), "{rels_xml}");
        assert_eq!(
            spans(pasted, "p:txBody"),
            [tx_body()
                .replace(r#"r:id="rId2""#, &format!(r#"r:id="{link}""#))
                .as_str()]
        );
    }

    #[test]
    fn a_paste_of_a_paste_chains_to_the_true_source_with_its_own_edits() {
        // Catches: copying a pasted shape re-stamping its origin from the copy, or reading the copy's rel ids against the source slide.
        let bytes = deck();
        let mut editor = PptxEditor::open(&bytes).expect("open");
        let clip = {
            let slide = &editor.session.host.slides[0];
            vec![slide.clip_copy(&slide.elements[0])]
        };
        editor.set_slide(1).expect("slide");
        editor.paste_clipboard_shapes(&clip, 9.6).expect("paste");
        let copy_id = editor.session.host.slides[1]
            .elements
            .last()
            .expect("copy")
            .id
            .clone();
        editor
            .session
            .host
            .set_fill(
                1,
                Some(&copy_id),
                None,
                Some(Some("#FF0000".to_owned())),
                Some("solid"),
            )
            .expect("fill");
        let clip2 = {
            let slide = &editor.session.host.slides[1];
            vec![slide.clip_copy(slide.elements.last().expect("copy"))]
        };
        assert_eq!(clip2[0].clone_origin, clip[0].clone_origin);
        editor.set_slide(0).expect("slide");
        editor.paste_clipboard_shapes(&clip2, 19.2).expect("paste");
        let saved = save_pptx(&editor.session.host, &bytes).expect("save");
        let x1 = part(&saved, SLIDE1);
        let again = *spans(&x1, "p:sp").last().expect("second paste");
        assert_eq!(spans(again, "p:txBody"), [tx_body().as_str()]);
        assert!(
            spans(again, "p:spPr")[0]
                .contains(r#"<a:solidFill><a:srgbClr val="FF0000"/></a:solidFill>"#),
            "{again}"
        );
        // Pasting back onto the source slide reuses its own rels.
        let rels_xml = part(&saved, "ppt/slides/_rels/slide1.xml.rels");
        assert_eq!(rels_xml.matches("<Relationship ").count(), 2, "{rels_xml}");
    }

    #[test]
    fn undo_and_redo_of_a_cross_slide_paste_leave_one_set_of_rels() {
        // Catches: a paste's copied relationships duplicated or orphaned when the paste is undone and redone.
        let rel_count = |saved: &[u8]| {
            part(saved, "ppt/slides/_rels/slide2.xml.rels")
                .matches("<Relationship ")
                .count()
        };
        let (single, _) = paste(1, 0, false);
        let bytes = deck();
        let mut editor = PptxEditor::open(&bytes).expect("open");
        let clip = {
            let slide = &editor.session.host.slides[0];
            vec![slide.clip_copy(&slide.elements[0])]
        };
        editor.set_slide(1).expect("slide");
        editor.paste_clipboard_shapes(&clip, 9.6).expect("paste");
        editor.session.undo().expect("undo");
        let undone = save_pptx(&editor.session.host, &bytes).expect("save undone");
        assert_eq!(
            rel_count(&undone),
            2,
            "undo leaves the destination rels alone"
        );
        editor.session.redo().expect("redo");
        let redone = save_pptx(&editor.session.host, &bytes).expect("save redone");
        assert_eq!(rel_count(&redone), rel_count(&single));
        assert_eq!(rel_count(&single), 3);
        assert_eq!(
            spans(&part(&redone, SLIDE2), "p:sp").len(),
            spans(&part(&single, SLIDE2), "p:sp").len()
        );
    }

    // Mid-session save tests: every save after the first must still find each element's source
    // node, however the previous saves moved the slide parts and shapes around.

    const BETA_BOLD: &str = r#"<a:r><a:rPr lang="fr-FR" sz="1800" b="1"><a:solidFill><a:schemeClr val="tx1"><a:lumMod val="65000"/><a:lumOff val="35000"/></a:schemeClr></a:solidFill></a:rPr><a:t>beta</a:t></a:r>"#;

    fn ids(editor: &PptxEditor, slide: usize) -> (String, String) {
        let els = &editor.session.host.slides[slide].elements;
        (els[0].id.clone(), els[1].id.clone())
    }

    fn move_pic(editor: &mut PptxEditor, slide: u32, pic: &str, x: f64) {
        use crate::edit::host::GeometryPatch;
        editor
            .session
            .host
            .patch_geometry(
                slide,
                Some(pic),
                None,
                GeometryPatch {
                    x: Some(x),
                    ..GeometryPatch::default()
                },
            )
            .expect("move");
    }

    fn bold_beta(editor: &mut PptxEditor, slide: u32, rich: &str) {
        use crate::edit::text::RunStylePatch;
        editor
            .session
            .host
            .set_run_style(
                slide,
                Some(rich),
                None,
                0,
                1,
                &RunStylePatch {
                    bold: Some(true),
                    italic: None,
                    underline: None,
                    strike: None,
                    font_size: None,
                    color: None,
                },
            )
            .expect("bold");
    }

    /// The saved picture keeps its image relationship and name and sits at `x` px.
    fn assert_pic_intact(slide_xml: &str, x_emu: i64) {
        let pics = spans(slide_xml, "p:pic");
        assert_eq!(pics.len(), 1, "{slide_xml}");
        assert!(
            pics[0].contains(r#"<a:blip r:embed="rId3"/>"#),
            "{}",
            pics[0]
        );
        assert!(pics[0].contains(r#"name="Logo""#), "{}", pics[0]);
        assert!(
            pics[0].contains(&format!(r#"<a:off x="{x_emu}" y="952500"/>"#)),
            "{}",
            pics[0]
        );
    }

    fn assert_rich_bold(slide_xml: &str) {
        let sps = spans(slide_xml, "p:sp");
        assert_eq!(sps.len(), 1, "{slide_xml}");
        assert_eq!(
            spans(sps[0], "p:txBody"),
            [tx_body().replace(RUN_TWO, BETA_BOLD).as_str()]
        );
        assert!(
            sps[0].contains(r#"name="Rich""#) && sps[0].contains(STYLE) && sps[0].contains(EXT)
        );
    }

    #[test]
    fn edits_after_a_save_that_deleted_a_shape_stay_in_place() {
        // Catches: a mid-session save re-basing source indexes on the re-saved spTree, so the next edit of the picture is written fresh and loses its r:embed and name.
        let bytes = deck();
        let mut editor = PptxEditor::open(&bytes).expect("open");
        let (rich, pic) = ids(&editor, 0);
        editor
            .session
            .host
            .delete_shape(0, Some(&rich), None)
            .expect("delete");
        editor.save().expect("first save");
        move_pic(&mut editor, 0, &pic, 600.0);
        let saved = editor.save().expect("second save");
        assert_pic_intact(&part(&saved, SLIDE1), 5_715_000);
        move_pic(&mut editor, 0, &pic, 400.0);
        let third = editor.save().expect("third save");
        assert_pic_intact(&part(&third, SLIDE1), 3_810_000);
    }

    #[test]
    fn edits_after_a_save_that_reordered_shapes_stay_in_place() {
        // Catches: a mid-session save leaving the old spTree order in source_sp_index, so a text edit lands on the picture's node or is rebuilt without the rich run properties.
        use crate::edit::shapes::ZOrder;
        let bytes = deck();
        let mut editor = PptxEditor::open(&bytes).expect("open");
        let (rich, pic) = ids(&editor, 0);
        editor
            .session
            .host
            .reorder(0, Some(&rich), None, ZOrder::BringToFront)
            .expect("front");
        editor.save().expect("first save");
        bold_beta(&mut editor, 0, &rich);
        move_pic(&mut editor, 0, &pic, 600.0);
        let saved = editor.save().expect("second save");
        let x1 = part(&saved, SLIDE1);
        assert_rich_bold(&x1);
        assert_pic_intact(&x1, 5_715_000);
        assert!(x1.find("<p:pic>").unwrap() < x1.find("<p:sp>").unwrap());
    }

    #[test]
    fn a_duplicated_slide_is_edited_in_its_own_part_after_a_save() {
        // Catches: the duplicate keeping its placeholder dup-slide path after a save, so the next save errors, edits the source slide, or writes the copy a second time.
        let bytes = deck();
        let mut editor = PptxEditor::open(&bytes).expect("open");
        editor.session.host.duplicate_slide(0).expect("duplicate");
        let first = editor.save().expect("first save");
        let (rich, pic) = ids(&editor, 1);
        bold_beta(&mut editor, 1, &rich);
        move_pic(&mut editor, 1, &pic, 600.0);
        let saved = editor.save().expect("second save");
        let pkg = nitro_xml_opc::opc::Package::open(&saved).expect("reopen");
        let slide_parts = pkg
            .part_names()
            .filter(|n| n.starts_with("ppt/slides/slide") && !n.contains("_rels"))
            .count();
        assert_eq!(slide_parts, 3);
        let reopened = crate::edit::host::PptxHost::open(&saved).expect("host");
        let paths: Vec<&str> = reopened.slides.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(paths[0], SLIDE1);
        assert_eq!(paths[2], SLIDE2);
        assert_ne!(paths[1], SLIDE1);
        let dup = part(&saved, paths[1]);
        assert_rich_bold(&dup);
        assert_pic_intact(&dup, 5_715_000);
        assert_eq!(part(&saved, SLIDE1), part(&first, SLIDE1));
        assert_eq!(part(&saved, SLIDE2), part(&first, SLIDE2));
        assert!(part(&saved, SLIDE1).contains(r#"<a:off x="5000000" y="952500"/>"#));
    }

    #[test]
    fn text_added_to_a_new_slide_after_a_save_lands_on_that_slide() {
        // Catches: a new slide keeping its added-slide path after a save, so the following save fails or writes a second blank slide.
        let bytes = deck();
        let mut editor = PptxEditor::open(&bytes).expect("open");
        editor.session.host.add_slide(None).expect("add");
        editor.save().expect("first save");
        editor
            .session
            .host
            .add_text_box(2, "box", 10.0, 10.0, 200.0, 40.0)
            .expect("text box");
        editor
            .session
            .host
            .set_shape_text(2, Some("box"), None, "hello")
            .expect("text");
        let saved = editor.save().expect("second save");
        let pkg = nitro_xml_opc::opc::Package::open(&saved).expect("reopen");
        let slide_parts = pkg
            .part_names()
            .filter(|n| n.starts_with("ppt/slides/slide") && !n.contains("_rels"))
            .count();
        assert_eq!(slide_parts, 3);
        assert!(part(&saved, "ppt/slides/slide3.xml").contains("hello"));
    }

    #[test]
    fn undo_across_a_save_keeps_every_shape_writable_in_place() {
        // Catches: undo restoring pre-save source indexes against the re-saved package, so the restored shape or its neighbour is rebuilt without its verbatim XML.
        let bytes = deck();
        let mut editor = PptxEditor::open(&bytes).expect("open");
        let (rich, pic) = ids(&editor, 0);
        editor
            .session
            .run(
                "delete",
                nitro_xml_opc::edit::ChangeKind::Other,
                vec![nitro_xml_opc::edit::EditScope::Workbook],
                |h: &mut crate::edit::host::PptxHost| {
                    h.delete_shape(0, Some(&rich), None)
                        .map_err(|message| nitro_xml_opc::edit::EditError::Other { message })
                },
            )
            .expect("delete");
        editor.save().expect("save");
        editor.session.undo().expect("undo");
        bold_beta(&mut editor, 0, &rich);
        move_pic(&mut editor, 0, &pic, 600.0);
        let saved = editor.save().expect("second save");
        let x1 = part(&saved, SLIDE1);
        assert_rich_bold(&x1);
        assert_pic_intact(&x1, 5_715_000);
    }
}
