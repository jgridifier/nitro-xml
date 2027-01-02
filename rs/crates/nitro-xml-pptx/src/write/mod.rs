// SPDX-License-Identifier: MIT
//! PPTX package writer (#87): identity shortcut for clean hosts; dirty saves
//! rewrite only the slide parts marked by shape commands.

mod animation_xml;
mod cell_format_xml;
mod charts_xml;
pub(crate) mod clones;
mod comments_xml;
mod equation_xml;
mod master_hf_xml;
mod notes;
pub(crate) mod page_size;
mod pictures;
mod prepass;
mod show_setup_xml;
pub(crate) mod slide_xml;
mod smartart_xml;
use nitro_xml_opc::small_sort::SmallSort;
pub use prepass::prepared_package;
pub use slide_xml::link_rel_id;
mod structure;
pub(crate) use structure::sync_sections;
mod table_cells;
mod theme_scheme;

use std::collections::{BTreeSet, HashMap};

use indexmap::IndexMap;

use nitro_xml_opc::opc::rel_types::SLIDE_LAYOUT;
use nitro_xml_opc::opc::{relationships_part_for, Package, Relationship};
use nitro_xml_opc::write::PackageWriter;

use crate::edit::host::{EditableSlide, PptxHost};

use self::clones::CloneSources;
use self::notes::NotesWriter;
use self::pictures::{
    add_link_rels, attach_pictures, plan_pictures, rels_xml, retarget_slide_layout,
};
use self::slide_xml::{max_numeric_id, rewrite_slide_with_clones};

/// Options for [`save_pptx_with_options`].
#[derive(Debug, Clone, Default)]
pub struct PptxSaveOptions {
    /// Negative control (#87): skip rewriting dirty `ppt/slides/slideN.xml` parts.
    pub skip_slide_rewrite: bool,
}

/// Save `host` over `original` package bytes.
pub fn save_pptx(host: &PptxHost, original: &[u8]) -> Result<Vec<u8>, String> {
    save_pptx_with_options(host, original, &PptxSaveOptions::default())
}

/// How a save numbered new shapes: from one past the largest id of the opened package, across the
/// rewritten slides in slide order. Only a save that rewrites slide parts in place has one.
#[derive(Debug, Clone, Default)]
pub struct SaveIds {
    /// The largest numeric shape id in the opened package's slide parts.
    pub max_id: i64,
    /// `(slide part, first id handed out, next free id)` of each rewritten slide.
    pub slides: Vec<(String, i64, i64)>,
}

/// [`save_pptx`], also reporting how it numbered new shapes: `None` for a save that is the
/// opened package itself or that rebuilds the slide list.
pub fn save_pptx_reporting(
    host: &PptxHost,
    original: &[u8],
) -> Result<(Vec<u8>, Option<SaveIds>), String> {
    let mut ids = None;
    let bytes = save_impl(
        host,
        original,
        &PptxSaveOptions::default(),
        original,
        Some(&mut ids),
    )?;
    Ok((bytes, ids))
}

/// [`save_pptx`] with explicit options (see [`PptxSaveOptions::skip_slide_rewrite`]).
///
/// A clean host, or `skip_slide_rewrite`, returns the original bytes through
/// [`PackageWriter`]'s identity shortcut. A slide-list edit rebuilds
/// `p:sldIdLst`, relationships and slide parts. Otherwise only
/// `host.dirty_parts` slide XML is replaced. A layout override rewrites only
/// that slide's `slideLayout` relationship, leaving other relationships in
/// place. Edited speaker notes rewrite the slide's `notesSlide` part, or create
/// it (and a notes master) when the slide had none (#541). Rich
/// runs and autofit are TODO(#85) / TODO(#86). List markers (`a:buChar`,
/// `a:buAutoNum`, `a:buNone`), authored tables (`a:tbl`), and inserted
/// pictures (`p:pic` plus `ppt/media`) are written inside the dirty slide.
pub fn save_pptx_with_options(
    host: &PptxHost,
    original: &[u8],
    options: &PptxSaveOptions,
) -> Result<Vec<u8>, String> {
    save_impl(host, original, options, original, None)
}

/// [`save_pptx`] for a session that already saved once: `original` is the latest saved package
/// the slides are rewritten over, `sources` the package as first opened. Pasted and duplicated
/// shapes are copied from `sources`, which their `clone_origin` indexes into.
pub fn save_pptx_with_sources(
    host: &PptxHost,
    original: &[u8],
    sources: &[u8],
) -> Result<Vec<u8>, String> {
    save_impl(host, original, &PptxSaveOptions::default(), sources, None)
}

fn save_impl(
    host: &PptxHost,
    original: &[u8],
    options: &PptxSaveOptions,
    sources: &[u8],
    report: Option<&mut Option<SaveIds>>,
) -> Result<Vec<u8>, String> {
    let bytes = save_slides(host, original, options, sources, report)?;
    if options.skip_slide_rewrite {
        return Ok(bytes);
    }
    // Comments (#1432) are written over the saved package, whichever way the slides were saved.
    let bytes = comments_xml::apply_comments(bytes, host)?;
    let bytes = show_setup_xml::apply_show_setup(bytes, host)?;
    master_hf_xml::apply_master_hf(bytes, host)
}

fn save_slides(
    host: &PptxHost,
    original: &[u8],
    options: &PptxSaveOptions,
    sources: &[u8],
    report: Option<&mut Option<SaveIds>>,
) -> Result<Vec<u8>, String> {
    // Design > Slide Size and Variants: the edits go over the package scaled to the new size and
    // with the chosen theme colours and fonts.
    let prepared_original;
    let prepared_sources;
    let (original, sources): (&[u8], &[u8]) = if host.page.is_some() || host.theme_variant.is_some()
    {
        prepared_original = prepass::prepared_package(original, host)?;
        prepared_sources = if std::ptr::eq(original, sources) {
            None
        } else {
            Some(prepass::prepare(sources, host)?)
        };
        let sources = prepared_sources.as_deref().unwrap_or(&prepared_original);
        (&prepared_original, sources)
    } else {
        (original, sources)
    };
    if !host.is_dirty() || options.skip_slide_rewrite {
        return PackageWriter::open(original)
            .map_err(|e| e.to_string())?
            .finish()
            .map_err(|e| e.to_string());
    }
    if host.structure_dirty {
        return structure::save_with_structure(host, original, sources);
    }

    let mut pkg = Package::open(original).map_err(|e| e.to_string())?;
    let mut source_pkg = Package::open(sources).map_err(|e| e.to_string())?;
    let mut used_parts: BTreeSet<String> = pkg.part_names().map(str::to_owned).collect();
    let mut max_id = 0i64;
    let mut sources: HashMap<String, String> = HashMap::new();
    let mut pic_plans = HashMap::new();
    // Chart parts and embedded workbooks changed this session.
    let mut replaced: Vec<(String, Vec<u8>)> = Vec::new();
    // Slide relationships that must be written back: a layout override or a new notes slide.
    let mut layout_rels: HashMap<String, IndexMap<String, Relationship>> = HashMap::new();
    let mut notes = if host.notes_dirty.is_empty() {
        None
    } else {
        let pres_xml = pkg
            .text("ppt/presentation.xml")
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "missing ppt/presentation.xml".to_string())?
            .to_owned();
        let pres_rels = pkg
            .rels("ppt/presentation.xml")
            .map_err(|e| e.to_string())?
            .clone();
        Some(NotesWriter::new(pres_xml, pres_rels, used_parts.clone()))
    };
    for slide in &host.slides {
        let xml = {
            let text = pkg.text(&slide.path).map_err(|e| e.to_string())?;
            text.map(str::to_owned)
        };
        let content_dirty = host.dirty_parts.contains(&slide.path);
        let notes_dirty = host.notes_dirty.contains(&slide.path);
        if let Some(xml) = xml.as_ref() {
            max_id = max_id.max(max_numeric_id(xml)?);
        }
        if !content_dirty && slide.layout_target.is_none() && !notes_dirty {
            continue;
        }
        let Some(xml) = xml else {
            if content_dirty || notes_dirty {
                return Err(format!("missing part {}", slide.path));
            }
            continue;
        };
        let rels = pkg.rels(&slide.path).map_err(|e| e.to_string())?.clone();
        let mut current = rels;
        let mut rels_changed = false;
        if let Some(target) = slide.layout_target.as_deref() {
            if let Some(next) = retarget_slide_layout(&current, target) {
                current = next;
                rels_changed = true;
            }
        }
        if notes_dirty {
            if let Some(writer) = notes.as_mut() {
                let text = slide.notes.clone().unwrap_or_default();
                rels_changed |= writer.apply(&mut pkg, &slide.path, &mut current, &text)?;
            }
        }
        if content_dirty {
            let (clone_sources, added) = CloneSources::prepare(slide, &mut current, &mut |part| {
                clones::load_part(&mut source_pkg, part)
            })?;
            rels_changed |= added;
            rels_changed |= add_link_rels(slide, &slide.path, &mut current, &|id| {
                let to = host.slides.iter().find(|s| s.id == id)?;
                Some(to.path.clone())
            });
            let (mut map, mut planned) =
                plan_pictures(slide, &current, &mut used_parts, &host.media_store);
            replaced.extend(charts_xml::plan(
                host,
                slide,
                &current,
                &mut pkg,
                &mut used_parts,
                &mut map,
                &mut planned,
            )?);
            pic_plans.insert(
                slide.path.clone(),
                (current.clone(), map, planned, clone_sources),
            );
            sources.insert(slide.path.clone(), xml);
        }
        if rels_changed {
            layout_rels.insert(slide.path.clone(), current);
        }
    }

    // Upstream `PptxElementXmlBuilder.nextId` is one past the max `@_id` across
    // every slide part, then incremented as new shapes are serialized.
    let mut next_id = max_id + 1;
    let mut ids = SaveIds {
        max_id,
        slides: Vec::new(),
    };
    let mut writer = PackageWriter::open(original).map_err(|e| e.to_string())?;
    for (part, bytes) in replaced {
        writer.replace(&part, bytes);
    }
    for slide in &host.slides {
        let content_dirty = host.dirty_parts.contains(&slide.path);
        if content_dirty {
            let src = sources
                .get(&slide.path)
                .ok_or_else(|| format!("missing dirty part {}", slide.path))?;
            let (rels, map, planned, clone_sources) = pic_plans
                .get(&slide.path)
                .ok_or_else(|| format!("missing picture plan {}", slide.path))?;
            let first_id = next_id;
            let rewritten =
                rewrite_slide_with_clones(src, slide, &mut next_id, map, clone_sources)?;
            ids.slides.push((slide.path.clone(), first_id, next_id));
            // `replace` keeps content types. Picture saves also add media and a slide rel.
            writer.replace(&slide.path, rewritten.into_bytes());
            let rels_out = layout_rels.get(&slide.path).unwrap_or(rels);
            // SmartArt from the file whose outline, layout or frame changed (#1442).
            for (part, bytes) in smartart_xml::rewrites(slide, src, rels_out, &mut pkg)? {
                writer.replace(&part, bytes);
            }
            attach_pictures(&mut writer, &slide.path, rels_out, planned)?;
            if layout_rels.contains_key(&slide.path) && planned.is_empty() {
                writer.add_text(
                    relationships_part_for(&slide.path),
                    rels_xml(rels_out),
                    None,
                );
            }
        } else if let Some(next) = layout_rels.get(&slide.path) {
            writer.add_text(relationships_part_for(&slide.path), rels_xml(next), None);
        }
    }
    if let Some(mut notes) = notes {
        notes.commit(&mut writer);
        if notes.pres_changed() {
            writer.replace("ppt/presentation.xml", notes.pres_xml().as_bytes().to_vec());
            writer.add_text(
                "ppt/_rels/presentation.xml.rels",
                self::pictures::rels_xml(notes.pres_rels()),
                None,
            );
        }
    }
    let bytes = writer.finish().map_err(|e| e.to_string())?;
    if let Some(report) = report {
        *report = Some(ids);
    }
    Ok(bytes)
}

/// True when saving `slide` leaves its relationships and every other part alone: only the slide
/// part itself is rewritten. That is the case for the view refresh to rebuild just this slide
/// (see [`rewrite_plain_slide`]): no layout override, no inserted picture (a new media part and
/// relationship), and no copy of a shape of another slide (its relationships are copied across).
pub fn slide_rewrite_is_plain(slide: &EditableSlide) -> bool {
    let all = crate::edit::host::walk_elements(&slide.elements);
    if slide.layout_target.is_some()
        || all.iter().any(|el| {
            el.image.is_some()
                || el.new_chart.is_some()
                || el.file_chart.as_ref().is_some_and(|c| c.is_changed())
                || el.smartart.as_ref().is_some_and(|s| s.dirty)
                || (el.smartart.is_some() && el.geometry_dirty)
        })
    {
        return false;
    }
    let own = slide.origin_part();
    all.iter()
        .filter(|el| el.clone_xml)
        .filter_map(|el| el.clone_origin.as_ref())
        .all(|origin| own == Some(origin.part.as_str()))
}

/// The largest numeric shape id over the slide parts of `original` that `host` lists: one less
/// than the first id a save hands to a new shape.
pub fn original_max_shape_id(host: &PptxHost, original: &[u8]) -> Result<i64, String> {
    let mut pkg = Package::open(original).map_err(|e| e.to_string())?;
    let mut max_id = 0i64;
    for slide in &host.slides {
        if let Some(xml) = pkg.text(&slide.path).map_err(|e| e.to_string())? {
            max_id = max_id.max(max_numeric_id(xml)?);
        }
    }
    Ok(max_id)
}

/// The text of slide part `path` in `original`.
pub fn original_slide_text(original: &[u8], path: &str) -> Result<String, String> {
    let mut pkg = Package::open(original).map_err(|e| e.to_string())?;
    pkg.text(path)
        .map_err(|e| e.to_string())?
        .map(str::to_owned)
        .ok_or_else(|| format!("missing part {path}"))
}

/// The slide part [`save_pptx`] writes for a dirty `slide` with [`slide_rewrite_is_plain`]
/// (`src_xml` is its part in `original`), without writing the package: the XML, and the next free
/// shape id after it. `first_id` is the id the save hands to the slide's first new shape, which
/// depends on the dirty slides before it. `Err` when the slide is not plain or cannot be written.
pub fn rewrite_plain_slide(
    original: &[u8],
    slide: &EditableSlide,
    src_xml: &str,
    first_id: i64,
) -> Result<(String, i64), String> {
    if !slide_rewrite_is_plain(slide) {
        return Err(format!("{} is not a plain slide rewrite", slide.path));
    }
    let clones = if crate::edit::host::walk_elements(&slide.elements)
        .iter()
        .any(|el| el.clone_xml)
    {
        let mut source_pkg = Package::open(original).map_err(|e| e.to_string())?;
        // Same-slide copies only: nothing is added to the relationships.
        let mut rels = IndexMap::new();
        let (clones, added) = CloneSources::prepare(slide, &mut rels, &mut |part| {
            clones::load_part(&mut source_pkg, part)
        })?;
        if added {
            return Err(format!("{} copies relationships", slide.path));
        }
        clones
    } else {
        CloneSources::default()
    };
    let mut next_id = first_id;
    let xml = rewrite_slide_with_clones(src_xml, slide, &mut next_id, &HashMap::new(), &clones)?;
    Ok((xml, next_id))
}

/// Next layout override for `slide_index`.
///
/// `Ok(None)` means the click changes nothing (one layout, or the next target
/// is already current). `Ok(Some(None))` clears an override that cycled back to
/// the package target. `Ok(Some(Some(target)))` stores a relative relationship
/// target such as `../slideLayouts/slideLayout2.xml`.
pub(crate) fn next_layout_override(
    package: &[u8],
    host: &PptxHost,
    slide_index: u32,
) -> Result<Option<Option<String>>, String> {
    let slide = host.slide(slide_index)?;
    let mut pkg = Package::open(package).map_err(|e| e.to_string())?;
    let mut layouts: Vec<(u32, String)> = pkg
        .part_names()
        .filter_map(|name| {
            let name = name.trim_start_matches('/');
            let file = name.rsplit('/').next()?;
            if !name.starts_with("ppt/slideLayouts/slideLayout")
                || !file.ends_with(".xml")
                || name.contains("_rels")
            {
                return None;
            }
            let num = file
                .strip_prefix("slideLayout")?
                .strip_suffix(".xml")?
                .parse::<u32>()
                .ok()?;
            Some((num, file.to_owned()))
        })
        .collect();
    layouts.small_sort_by_key(|(n, _)| *n);
    layouts.dedup_by(|a, b| a.1 == b.1);
    if layouts.len() < 2 {
        return Ok(None);
    }
    let rels = match pkg.rels(&slide.path) {
        Ok(rels) => rels.clone(),
        Err(_) => return Ok(None),
    };
    let authored = rels
        .values()
        .find(|rel| rel.type_ == SLIDE_LAYOUT)
        .map(|rel| rel.target.clone());
    let Some(authored) = authored else {
        return Ok(None);
    };
    let current = slide
        .layout_target
        .clone()
        .unwrap_or_else(|| authored.clone());
    let current_file = layout_file(&current);
    let pos = layouts
        .iter()
        .position(|(_, file)| file == current_file)
        .unwrap_or(0);
    let next_file = &layouts[(pos + 1) % layouts.len()].1;
    if next_file == current_file {
        return Ok(None);
    }
    let authored_file = layout_file(&authored);
    if next_file == authored_file {
        if slide.layout_target.is_none() {
            return Ok(None);
        }
        return Ok(Some(None));
    }
    Ok(Some(Some(format!("../slideLayouts/{next_file}"))))
}

fn layout_file(target: &str) -> &str {
    target.rsplit(['/', '\\']).next().unwrap_or(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::host::{GeometryPatch, PptxHost};

    // Catches: clean-host save taking the PackageWriter identity shortcut without touching slide XML.
    #[test]
    fn clean_host_returns_original_bytes() {
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let host = PptxHost::open(bytes.as_slice()).expect("open");
        assert!(!host.is_dirty());
        let out = save_pptx(&host, bytes.as_slice()).expect("save");
        assert_eq!(out.as_slice(), bytes.as_slice());
    }

    // Catches: --skip-slide-rewrite still rewriting a dirty slide.
    #[test]
    fn skip_slide_rewrite_leaves_original_bytes() {
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_shape_text(0, None, Some(0), "Rewritten title")
            .expect("text");
        assert!(host.is_dirty());
        let skipped = save_pptx_with_options(
            &host,
            bytes.as_slice(),
            &PptxSaveOptions {
                skip_slide_rewrite: true,
            },
        )
        .expect("skip");
        assert_eq!(skipped.as_slice(), bytes.as_slice());
        let dirty = save_pptx(&host, bytes.as_slice()).expect("dirty");
        assert_ne!(dirty.as_slice(), bytes.as_slice());
        let xml = slide_xml(&dirty, "ppt/slides/slide1.xml");
        assert!(xml.contains("Rewritten title"), "{xml}");
        assert!(!slide_xml(&dirty, "ppt/slides/slide2.xml").contains("Rewritten title"));
    }

    #[test]
    fn catches_underline_and_align_dropped_on_slide_save() {
        // Catches: a slide save that drops a:rPr/@u and a:pPr/@algn, so reopen loses underline and center.
        use crate::edit::host::TextStylePatch;
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_text_style(
            0,
            None,
            Some(0),
            TextStylePatch {
                underline: Some(true),
                ..TextStylePatch::default()
            },
        )
        .expect("underline");
        host.set_paragraph_align(0, None, Some(0), 0, "center")
            .expect("align");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        let again = PptxHost::open(&saved).expect("reopen");
        let el = &again.slides[0].elements[0];
        assert!(
            el.text_segments.iter().any(|s| s.underline),
            "reopened shape lost underline"
        );
        assert!(
            el.text_segments
                .iter()
                .any(|s| s.align.as_deref() == Some("center")),
            "reopened shape lost center align: {:?}",
            el.text_segments
        );
    }

    #[test]
    fn catches_strikethrough_dropped_on_slide_save() {
        // Catches: a slide save that omits a:rPr/@strike, so reopen loses strikethrough.
        use crate::edit::host::TextStylePatch;
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_text_style(
            0,
            None,
            Some(0),
            TextStylePatch {
                strike: Some(true),
                ..TextStylePatch::default()
            },
        )
        .expect("strike");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        let again = PptxHost::open(&saved).expect("reopen");
        let el = &again.slides[0].elements[0];
        assert!(
            el.text_segments.iter().any(|s| s.strike),
            "reopened shape lost strikethrough"
        );
    }

    #[test]
    fn catches_double_strike_dropped_on_slide_save() {
        // Catches: a slide save that omits a:rPr/@strike="dblStrike", so reopen draws one line.
        use crate::edit::host::TextStylePatch;
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_text_style(
            0,
            None,
            Some(0),
            TextStylePatch {
                double_strike: Some(true),
                ..TextStylePatch::default()
            },
        )
        .expect("double strike");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        let xml = slide_xml(&saved, "ppt/slides/slide1.xml");
        assert!(
            xml.contains("strike=\"dblStrike\""),
            "saved slide dropped dblStrike: {xml}"
        );
        let again = PptxHost::open(&saved).expect("reopen");
        let el = &again.slides[0].elements[0];
        assert!(
            el.text_segments.iter().any(|s| s.double_strike),
            "reopened shape lost double strikethrough"
        );
    }

    #[test]
    fn catches_double_strike_and_single_strike_both_written_on_one_attr() {
        // Catches: double strikethrough and single strikethrough both surviving on one a:rPr/@strike.
        use crate::edit::host::TextStylePatch;
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_text_style(
            0,
            None,
            Some(0),
            TextStylePatch {
                double_strike: Some(true),
                strike: Some(false),
                ..TextStylePatch::default()
            },
        )
        .expect("double");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        let xml = slide_xml(&saved, "ppt/slides/slide1.xml");
        assert!(
            xml.contains("strike=\"dblStrike\""),
            "missing dblStrike: {xml}"
        );
        assert!(
            !xml.contains("strike=\"sngStrike\""),
            "kept sngStrike: {xml}"
        );

        host.set_text_style(
            0,
            None,
            Some(0),
            TextStylePatch {
                double_strike: Some(false),
                strike: Some(true),
                ..TextStylePatch::default()
            },
        )
        .expect("single");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save single");
        let xml = slide_xml(&saved, "ppt/slides/slide1.xml");
        assert!(
            xml.contains("strike=\"sngStrike\""),
            "missing sngStrike: {xml}"
        );
        assert!(
            !xml.contains("strike=\"dblStrike\""),
            "kept dblStrike: {xml}"
        );
    }

    #[test]
    fn catches_small_caps_dropped_on_slide_save() {
        // Catches: a slide save that omits a:rPr/@cap="small", so reopen draws the run at full cap height.
        use crate::edit::host::TextStylePatch;
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_text_style(
            0,
            None,
            Some(0),
            TextStylePatch {
                small_caps: Some(true),
                ..TextStylePatch::default()
            },
        )
        .expect("small caps");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        let xml = slide_xml(&saved, "ppt/slides/slide1.xml");
        assert!(
            xml.contains("cap=\"small\""),
            "saved slide dropped cap=small: {xml}"
        );
        let again = PptxHost::open(&saved).expect("reopen");
        let el = &again.slides[0].elements[0];
        assert!(
            el.text_segments.iter().any(|s| s.small_caps),
            "reopened shape lost small caps"
        );
    }

    #[test]
    fn catches_all_caps_dropped_on_slide_save() {
        // Catches: a slide save that omits a:rPr/@cap="all", so reopen leaves the run in sentence case.
        use crate::edit::host::TextStylePatch;
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_text_style(
            0,
            None,
            Some(0),
            TextStylePatch {
                all_caps: Some(true),
                ..TextStylePatch::default()
            },
        )
        .expect("all caps");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        let xml = slide_xml(&saved, "ppt/slides/slide1.xml");
        assert!(
            xml.contains("cap=\"all\""),
            "saved slide dropped cap=all: {xml}"
        );
        let again = PptxHost::open(&saved).expect("reopen");
        let el = &again.slides[0].elements[0];
        assert!(
            el.text_segments.iter().any(|s| s.all_caps),
            "reopened shape lost all caps"
        );
    }

    #[test]
    fn catches_all_caps_and_small_caps_both_written_on_one_cap_attr() {
        // Catches: all caps and small caps both surviving on one a:rPr/@cap, or cap="small" winning over cap="all".
        use crate::edit::host::TextStylePatch;
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_text_style(
            0,
            None,
            Some(0),
            TextStylePatch {
                all_caps: Some(true),
                small_caps: Some(false),
                ..TextStylePatch::default()
            },
        )
        .expect("all caps");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        let xml = slide_xml(&saved, "ppt/slides/slide1.xml");
        assert!(xml.contains("cap=\"all\""), "missing cap=all: {xml}");
        assert!(!xml.contains("cap=\"small\""), "kept cap=small: {xml}");

        host.set_text_style(
            0,
            None,
            Some(0),
            TextStylePatch {
                all_caps: Some(false),
                small_caps: Some(true),
                ..TextStylePatch::default()
            },
        )
        .expect("small caps");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save small");
        let xml = slide_xml(&saved, "ppt/slides/slide1.xml");
        assert!(xml.contains("cap=\"small\""), "missing cap=small: {xml}");
        assert!(!xml.contains("cap=\"all\""), "kept cap=all: {xml}");
    }

    #[test]
    fn catches_indent_spacing_baseline_and_typeface_dropped_on_slide_save() {
        // Catches: a slide save that omits a:pPr/@marL, a:lnSpc/a:spcPct, a:rPr/@baseline, or a:latin/@typeface.
        use crate::edit::host::TextStylePatch;
        use crate::edit::text::{INDENT_STEP_EMU, LINE_ONE_HALF_PCT};
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        assert!(host
            .adjust_indent(0, None, Some(0), INDENT_STEP_EMU)
            .expect("indent"));
        host.cycle_line_spacing(0, None, Some(0)).expect("spacing");
        host.set_text_style(
            0,
            None,
            Some(0),
            TextStylePatch {
                baseline: Some(30_000),
                typeface: Some("Georgia"),
                ..TextStylePatch::default()
            },
        )
        .expect("style");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        let again = PptxHost::open(&saved).expect("reopen");
        let el = &again.slides[0].elements[0];
        let seg = el
            .text_segments
            .iter()
            .find(|s| s.typeface.as_deref() == Some("Georgia"))
            .expect("typeface missing after reopen");
        assert_eq!(
            seg.indent_left_emu,
            Some(INDENT_STEP_EMU),
            "{:?}",
            el.text_segments
        );
        assert_eq!(seg.line_spacing_pct, Some(LINE_ONE_HALF_PCT));
        assert_eq!(seg.baseline, Some(30_000));

        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_text_style(
            0,
            None,
            Some(0),
            TextStylePatch {
                baseline: Some(-25_000),
                ..TextStylePatch::default()
            },
        )
        .expect("sub");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save sub");
        let again = PptxHost::open(&saved).expect("reopen sub");
        assert!(
            again.slides[0].elements[0]
                .text_segments
                .iter()
                .any(|s| s.baseline == Some(-25_000)),
            "subscript baseline missing"
        );
    }

    #[test]
    fn catches_justify_and_list_markers_dropped_on_slide_save() {
        // Catches: a slide save that omits a:pPr/@algn="just", a:buChar, or a:buAutoNum.
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_paragraph_align(0, None, Some(0), 0, "justify")
            .expect("justify");
        host.set_bullets(0, None, Some(0), "bullet", None, None)
            .expect("bullets");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save bullets");
        let again = PptxHost::open(&saved).expect("reopen bullets");
        let el = &again.slides[0].elements[0];
        let info = el
            .text_segments
            .iter()
            .find_map(|s| s.bullet_info.as_ref())
            .expect("bullet marker missing after reopen");
        assert_eq!(info.char.as_deref(), Some("•"));
        assert!(
            el.text_segments
                .iter()
                .any(|s| s.align.as_deref() == Some("justify")),
            "justify missing after reopen: {:?}",
            el.text_segments
        );

        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_bullets(0, None, Some(0), "numbered", None, None)
            .expect("numbering");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save numbering");
        let again = PptxHost::open(&saved).expect("reopen numbering");
        let info = again.slides[0].elements[0]
            .text_segments
            .iter()
            .find_map(|s| s.bullet_info.as_ref())
            .expect("numbering missing after reopen");
        assert_eq!(info.auto_num_type.as_deref(), Some("arabicPeriod"));
    }

    // Catches: new, duplicated and deleted slides never landing in the package, and a text box saved without txBox.
    #[test]
    fn catches_slide_structure_and_text_box_missing_after_reopen() {
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let opened = PptxHost::open(bytes.as_slice()).expect("open");
        let before = opened.slides.len();
        let original_text = slide_plain(&opened.slides[0]);
        assert!(
            !original_text.is_empty(),
            "fixture slide has no text to duplicate"
        );

        let mut host = opened.clone();
        host.add_slide(None).expect("add");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save add");
        assert_ne!(saved.as_slice(), bytes.as_slice());
        let again = PptxHost::open(&saved).expect("reopen add");
        assert_eq!(
            again.slides.len(),
            before + 1,
            "new slide missing after reopen"
        );

        let mut host = opened.clone();
        host.duplicate_slide(0).expect("dup");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save dup");
        let again = PptxHost::open(&saved).expect("reopen dup");
        assert_eq!(again.slides.len(), before + 1);
        assert_eq!(
            slide_plain(&again.slides[1]),
            original_text,
            "duplicated slide text diverged"
        );

        let mut host = opened.clone();
        let removed = host.slides[before - 1].path.clone();
        host.delete_slide((before - 1) as u32).expect("delete");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save delete");
        let again = PptxHost::open(&saved).expect("reopen delete");
        assert_eq!(
            again.slides.len(),
            before - 1,
            "deleted slide still in the package"
        );
        assert!(
            Package::open(saved.as_slice())
                .expect("pkg")
                .text(&removed)
                .expect("read")
                .is_none(),
            "deleted slide part {removed} was left in the package"
        );

        let mut host = opened;
        let count = host.slides[0].elements.len();
        host.add_text_box(0, "text-box-0", 80.0, 80.0, 240.0, 80.0)
            .expect("text box");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save text box");
        let xml = slide_xml(&saved, "ppt/slides/slide1.xml");
        assert!(
            xml.contains("txBox=\"1\""),
            "text box was not written: {xml}"
        );
        let again = PptxHost::open(&saved).expect("reopen text box");
        assert!(
            again.slides[0].elements.len() > count,
            "text box missing after reopen"
        );
    }

    // Catches: saving a moved shape re-quantizes an untouched non-multiple EMU axis.
    #[test]
    fn untouched_emu_axis_survives_partial_move() {
        let bytes = emu_package();
        let mut host = PptxHost::open(&bytes).expect("open");
        let before = host.slide(0).expect("slide").elements[0].x_emu;
        assert_eq!(before, Some(10_000), "parser dropped the stored x EMU");
        host.patch_geometry(
            0,
            None,
            Some(0),
            GeometryPatch {
                y: Some(40.0),
                ..GeometryPatch::default()
            },
        )
        .expect("move");
        let saved = save_pptx(&host, &bytes).expect("save");
        let xml = slide_xml(&saved, "ppt/slides/slide1.xml");
        assert!(
            xml.contains("x=\"10000\""),
            "untouched axis was re-quantized: {xml}"
        );
        assert!(
            xml.contains("y=\"381000\""),
            "moved axis was not re-quantized: {xml}"
        );
    }

    #[test]
    fn catches_reordered_slides_restored_to_the_open_order() {
        // Catches: reorder writing the slide list in the original order, so reopen shows slide 1 first.
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        let first = host.slides[0].path.clone();
        let second = host.slides[1].path.clone();
        host.reorder_slide(0, 1).expect("reorder");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        let again = PptxHost::open(&saved).expect("reopen");
        assert_eq!(again.slides[0].path, second);
        assert_eq!(again.slides[1].path, first);
    }

    #[test]
    fn catches_inserted_slide_table_missing_rows_after_reopen() {
        // Catches: insert table / row / column edits not writing a:tbl, so reopen has no extra grid.
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.add_table(0, "table-0", 80.0, 80.0, 360.0, 120.0)
            .expect("table");
        host.insert_slide_row(0, Some("table-0"), None, 1, "below", false)
            .expect("row");
        host.insert_slide_column(0, Some("table-0"), None, 1, "right")
            .expect("col");
        host.set_slide_cell_text(0, Some("table-0"), None, 2, 2, "tail")
            .expect("cell");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        assert_ne!(saved.as_slice(), bytes.as_slice());
        let again = PptxHost::open(&saved).expect("reopen");
        let table = again.slides[0]
            .elements
            .iter()
            .find(|el| el.type_ == "table")
            .expect("table missing after reopen");
        let model = table.table.as_ref().expect("table model");
        assert_eq!(model.rows.len(), 3, "inserted row missing");
        assert_eq!(model.column_widths.len(), 3, "inserted column missing");
        assert_eq!(model.rows[2].cells[2].text, "tail");
        host.delete_slide_row(0, Some("table-0"), None, 2)
            .expect("delete row");
        host.delete_slide_column(0, Some("table-0"), None, 2)
            .expect("delete col");
        let trimmed = save_pptx(&host, bytes.as_slice()).expect("save trim");
        let trimmed_host = PptxHost::open(&trimmed).expect("reopen trim");
        let trimmed_table = trimmed_host.slides[0]
            .elements
            .iter()
            .find(|el| el.type_ == "table")
            .expect("table missing after delete");
        let trimmed_model = trimmed_table.table.as_ref().expect("model");
        assert_eq!(trimmed_model.rows.len(), 2);
        assert_eq!(trimmed_model.column_widths.len(), 2);
    }

    #[test]
    fn catches_pasted_shape_overwriting_the_original() {
        // Catches: Paste of a shape appending its text, or moving the original onto the copy.
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        let original = host.slides[0].elements[0].clone();
        let text = original.text.clone().unwrap_or_else(|| {
            original
                .text_segments
                .iter()
                .map(|seg| seg.text.clone())
                .collect()
        });
        assert!(!text.is_empty(), "fixture shape has no text");
        let before = host.slides[0].elements.len();
        host.paste_shape(0, &original, crate::edit::shapes::DUPLICATE_OFFSET_PX)
            .expect("paste");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        let again = PptxHost::open(&saved).expect("reopen");
        assert_eq!(again.slides[0].elements.len(), before + 1);
        let label = |el: &crate::edit::host::EditableElement| {
            el.text.clone().unwrap_or_else(|| {
                el.text_segments
                    .iter()
                    .map(|seg| seg.text.clone())
                    .collect()
            })
        };
        let kept = again.slides[0].elements.iter().any(|el| {
            label(el).contains(&text)
                && (el.x - original.x).abs() < 1.0
                && (el.y - original.y).abs() < 1.0
        });
        assert!(kept, "paste moved the original shape");
        let copied = again.slides[0].elements.iter().any(|el| {
            label(el).contains(&text)
                && (el.x - (original.x + 20.0)).abs() < 1.0
                && (el.y - (original.y + 20.0)).abs() < 1.0
        });
        assert!(
            copied,
            "paste did not insert the shape 20 px down and right from {},{} text {:?}: {:?}",
            original.x,
            original.y,
            text,
            again.slides[0]
                .elements
                .iter()
                .map(|el| (el.type_.clone(), el.x, el.y, label(el)))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn catches_inserted_picture_missing_from_slide_and_media() {
        // Catches: a picture save that omits p:pic or the PNG part, so reopen has no picture.
        use crate::edit::picture::INSERTED_PNG;
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        let before = host.slides[0].elements.len();
        host.add_picture(0, "picture-test", INSERTED_PNG, None)
            .expect("picture");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        assert_ne!(saved.as_slice(), bytes.as_slice());
        let again = PptxHost::open(&saved).expect("reopen");
        let pictures = again.slides[0]
            .elements
            .iter()
            .filter(|el| el.type_ == "picture")
            .count();
        assert_eq!(pictures, 1, "reopen dropped the picture");
        assert_eq!(again.slides[0].elements.len(), before + 1);
        let mut pkg = Package::open(&saved).expect("pkg");
        let media = pkg
            .part_names()
            .find(|n| n.starts_with("ppt/media/image") && n.ends_with(".png"))
            .expect("media part")
            .to_owned();
        let png = pkg.read(&media).expect("read").expect("bytes");
        assert_eq!(png, INSERTED_PNG);
    }

    #[test]
    fn catches_picture_media_without_a_content_type_default_or_slide_relationship() {
        // Catches: a saved picture whose extension has no content type (PowerPoint reports a repair), an Override added per image
        // instead of the extension Default, or a slide that does not relate to its media part.
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x0B, 8, 0x00, 0x64, 0x00, 0xC8, 1, 1, 0x11, 0, 0xFF,
            0xD9,
        ];
        host.add_picture(0, "jpeg-test", &jpeg, None).expect("jpeg");
        host.add_picture(0, "png-test", crate::edit::picture::INSERTED_PNG, None)
            .expect("png");
        let slide_path = host.slides[0].path.clone();
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        let mut pkg = Package::open(&saved).expect("pkg");
        let names: Vec<String> = pkg.part_names().map(str::to_owned).collect();
        assert!(
            names.iter().any(|n| n == "ppt/media/image1.jpeg"),
            "{names:?}"
        );
        assert!(
            names.iter().any(|n| n == "ppt/media/image2.png"),
            "{names:?}"
        );
        let types = pkg
            .text("[Content_Types].xml")
            .expect("types")
            .expect("present")
            .to_owned();
        assert!(
            types.contains(r#"Extension="jpeg" ContentType="image/jpeg""#),
            "{types}"
        );
        assert!(
            !types.contains("/ppt/media/image"),
            "an Override per image: {types}"
        );
        let rels_path = nitro_xml_opc::opc::relationships_part_for(&slide_path);
        let rels = pkg
            .text(&rels_path)
            .expect("rels")
            .expect("present")
            .to_owned();
        assert!(rels.contains(r#"Target="../media/image1.jpeg""#), "{rels}");
        assert!(rels.contains(r#"Target="../media/image2.png""#), "{rels}");
        assert!(rels.contains("relationships/image\""), "{rels}");
    }

    // Catches: shape fill and outline staying off the saved slide, or a second click
    // rewriting the package, or undo saving the painted bytes.
    #[test]
    fn shape_fill_and_outline_round_trip_and_undo() {
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        let id = editor.session.host.slides[0].elements[0].id.clone();
        editor.select_elements(std::iter::once(id));
        editor
            .dispatch_command("home.shape-fill", &serde_json::Value::Null)
            .expect("fill");
        let filled = save_pptx(&editor.session.host, bytes.as_slice()).expect("save fill");
        assert_ne!(filled.as_slice(), bytes.as_slice());
        let fill_xml = part_text(&filled, "ppt/slides/slide1.xml");
        assert!(
            fill_xml.contains("val=\"5B2C6F\""),
            "reopen lost the shape fill: {fill_xml}"
        );
        assert!(
            fill_xml.contains("Slide 1"),
            "fill rewrite dropped the title"
        );
        let reopened = PptxHost::open(&filled).expect("reopen fill");
        assert!(!reopened.is_dirty());
        assert_eq!(
            save_pptx(&reopened, &filled).expect("identity").as_slice(),
            filled.as_slice()
        );
        editor
            .dispatch_command("home.shape-fill", &serde_json::Value::Null)
            .expect("fill again");
        assert_eq!(
            save_pptx(&editor.session.host, bytes.as_slice())
                .expect("second fill")
                .as_slice(),
            filled.as_slice()
        );
        editor
            .dispatch_command("edit.undo", &serde_json::Value::Null)
            .expect("undo fill");
        assert_eq!(
            save_pptx(&editor.session.host, bytes.as_slice())
                .expect("undone fill")
                .as_slice(),
            bytes.as_slice()
        );

        editor
            .dispatch_command("home.shape-outline", &serde_json::Value::Null)
            .expect("outline");
        let outlined = save_pptx(&editor.session.host, bytes.as_slice()).expect("save outline");
        assert_ne!(outlined.as_slice(), bytes.as_slice());
        let line_xml = part_text(&outlined, "ppt/slides/slide1.xml");
        assert!(
            line_xml.contains("val=\"00B050\""),
            "reopen lost the outline: {line_xml}"
        );
        editor
            .dispatch_command("home.shape-outline", &serde_json::Value::Null)
            .expect("outline again");
        assert_eq!(
            save_pptx(&editor.session.host, bytes.as_slice())
                .expect("second outline")
                .as_slice(),
            outlined.as_slice()
        );
        editor
            .dispatch_command("edit.undo", &serde_json::Value::Null)
            .expect("undo outline");
        assert_eq!(
            save_pptx(&editor.session.host, bytes.as_slice())
                .expect("undone outline")
                .as_slice(),
            bytes.as_slice()
        );
    }

    #[test]
    fn catches_dashed_outline_painting_a_solid_line() {
        // Catches: Dashed outline leaving a:prstDash off the saved slide, so reopen paints a solid stroke.
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        let id = editor.session.host.slides[0].elements[0].id.clone();
        editor.select_elements(std::iter::once(id));
        editor
            .dispatch_command("home.shape-dash", &serde_json::Value::Null)
            .expect("dash");
        let dashed = save_pptx(&editor.session.host, bytes.as_slice()).expect("save dash");
        assert_ne!(dashed.as_slice(), bytes.as_slice());
        let dash_xml = part_text(&dashed, "ppt/slides/slide1.xml");
        assert!(
            dash_xml.contains("<a:prstDash") && dash_xml.contains("val=\"dash\""),
            "saved slide has no dashed outline: {dash_xml}"
        );
        assert_eq!(reopened_dash(&dashed).as_deref(), Some("dash"));
        editor
            .dispatch_command("home.shape-dash", &serde_json::Value::Null)
            .expect("solid");
        let solid = save_pptx(&editor.session.host, bytes.as_slice()).expect("save solid");
        let solid_xml = part_text(&solid, "ppt/slides/slide1.xml");
        assert!(
            !solid_xml.contains("prstDash"),
            "toggling dashed outline left the dash on the slide: {solid_xml}"
        );
        assert!(
            solid_xml.contains("val=\"00B050\""),
            "solid toggle dropped the outline: {solid_xml}"
        );
        assert_eq!(reopened_dash(&solid), None);
        editor
            .dispatch_command("edit.undo", &serde_json::Value::Null)
            .expect("undo solid");
        assert_eq!(
            save_pptx(&editor.session.host, bytes.as_slice())
                .expect("dashed again")
                .as_slice(),
            dashed.as_slice()
        );
        editor
            .dispatch_command("home.shape-outline", &serde_json::Value::Null)
            .expect("outline clears dash");
        let outlined = save_pptx(&editor.session.host, bytes.as_slice()).expect("outline");
        let outlined_xml = part_text(&outlined, "ppt/slides/slide1.xml");
        assert!(
            !outlined_xml.contains("prstDash") && outlined_xml.contains("val=\"00B050\""),
            "outline left the dash in place: {outlined_xml}"
        );
        editor
            .dispatch_command("edit.undo", &serde_json::Value::Null)
            .expect("undo outline");
        editor
            .dispatch_command("edit.undo", &serde_json::Value::Null)
            .expect("undo dash");
        assert_eq!(
            save_pptx(&editor.session.host, bytes.as_slice())
                .expect("undone")
                .as_slice(),
            bytes.as_slice()
        );
    }

    fn reopened_dash(bytes: &[u8]) -> Option<String> {
        let mut pres = crate::Presentation::open(bytes).expect("reopen");
        let slide = pres.slide(0).expect("slide");
        let path = slide.path.clone();
        slide
            .elements
            .iter()
            .find(|el| el.id.starts_with(&path))
            .and_then(|el| el.stroke_dash.clone())
    }

    // Catches: Layout dirtying a one-layout deck, or a multi-layout change dropping
    // the other slide relationships, or undo failing to restore the original bytes.
    #[test]
    fn slide_layout_round_trip_preserves_other_rels_and_undo() {
        let one = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut editor = crate::editor::PptxEditor::open(one.as_slice()).expect("open one");
        editor
            .dispatch_command("home.layout", &serde_json::Value::Null)
            .expect("layout one");
        assert_eq!(
            save_pptx(&editor.session.host, one.as_slice())
                .expect("one save")
                .as_slice(),
            one.as_slice()
        );

        let bytes =
            include_bytes!("../../../../../fixtures/upstream/pptx/51edb06a949d_text-layout.pptx");
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        editor
            .dispatch_command("home.layout", &serde_json::Value::Null)
            .expect("layout");
        let saved = save_pptx(&editor.session.host, bytes.as_slice()).expect("save");
        assert_ne!(saved.as_slice(), bytes.as_slice());
        let rels = part_text(&saved, "ppt/slides/_rels/slide1.xml.rels");
        assert!(
            rels.contains("../slideLayouts/slideLayout2.xml"),
            "layout target unchanged: {rels}"
        );
        assert!(
            rels.contains("https://example.com/docs"),
            "layout rewrite dropped the hyperlink: {rels}"
        );
        assert!(rels.contains("TargetMode=\"External\""));
        let mut pres = crate::Presentation::open(&saved).expect("reopen");
        let slide = pres.slide(0).expect("slide");
        assert_eq!(
            slide.layout_path.as_deref(),
            Some("ppt/slideLayouts/slideLayout2.xml")
        );
        let reopened = PptxHost::open(&saved).expect("host");
        assert!(!reopened.is_dirty());
        assert_eq!(
            save_pptx(&reopened, &saved).expect("identity").as_slice(),
            saved.as_slice()
        );
        editor
            .dispatch_command("insert.slide", &serde_json::Value::Null)
            .expect("insert");
        let with_slide = save_pptx(&editor.session.host, bytes.as_slice()).expect("structure");
        let rels = part_text(&with_slide, "ppt/slides/_rels/slide1.xml.rels");
        assert!(
            rels.contains("../slideLayouts/slideLayout2.xml"),
            "insert slide dropped the layout override: {rels}"
        );
        editor
            .dispatch_command("edit.undo", &serde_json::Value::Null)
            .expect("undo insert");
        editor
            .dispatch_command("edit.undo", &serde_json::Value::Null)
            .expect("undo layout");
        assert_eq!(
            save_pptx(&editor.session.host, bytes.as_slice())
                .expect("undone")
                .as_slice(),
            bytes.as_slice()
        );
    }

    // Catches: New Slide creating a blank slide with no layout placeholders (#528).
    #[test]
    fn new_slide_uses_title_and_content_placeholders() {
        let bytes = include_bytes!("../../../../../fixtures/agent-generated/python-pptx.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        let at = host.add_slide(None).expect("add");
        assert_eq!(at, 2);
        let slide = &host.slides[2];
        assert_eq!(
            slide.layout_target.as_deref(),
            Some("../slideLayouts/slideLayout2.xml"),
            "new slide must point at the Title and Content layout"
        );
        let kinds: Vec<&str> = slide
            .elements
            .iter()
            .filter_map(|el| el.placeholder.as_ref().map(|ph| ph.type_.as_str()))
            .collect();
        assert_eq!(
            kinds,
            ["title", "body"],
            "new slide needs title + body placeholders"
        );
        let title = &slide.elements[0];
        let body = &slide.elements[1];
        assert!(
            title.y + title.height <= body.y,
            "title must sit above body"
        );
        assert!(title.width > 0.0 && body.width > 0.0);
        assert!(title.x >= 0.0 && body.x >= 0.0);

        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        let xml = slide_xml(&saved, "ppt/slides/slide3.xml");
        assert!(
            xml.contains("<p:ph type=\"title\""),
            "saved slide lacks a title placeholder: {xml}"
        );
        assert!(
            xml.contains("<p:ph type=\"body\" idx=\"1\""),
            "saved slide lacks a body placeholder: {xml}"
        );
        let rels = slide_xml(&saved, "ppt/slides/_rels/slide3.xml.rels");
        assert!(
            rels.contains("slideLayout2.xml"),
            "new slide rels must target slideLayout2: {rels}"
        );
        let again = PptxHost::open(&saved).expect("reopen");
        assert_eq!(again.slides.len(), 3);
        assert_eq!(
            again.slides[2].elements.len(),
            2,
            "placeholders lost on reopen"
        );
    }

    // Catches: New Slide on a deck with only a Blank layout gaining placeholders
    // from a layout it does not have (#528).
    #[test]
    fn new_slide_stays_blank_without_title_and_content_layout() {
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        let at = host.add_slide(None).expect("add");
        assert!(host.slides[at as usize].layout_target.is_none());
        assert!(host.slides[at as usize].elements.is_empty());
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        let xml = slide_xml(&saved, "ppt/slides/slide11.xml");
        assert!(
            !xml.contains("<p:ph"),
            "blank-layout deck must not gain placeholders: {xml}"
        );
    }

    #[test]
    fn catches_grouped_shapes_omitted_from_slide_save() {
        // Catches: Group leaving the two shapes out of the saved slide because p:grpSp was skipped.
        use crate::edit::host::NewShape;
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.add_shape(
            0,
            NewShape {
                shape_type: "rect",
                x: 320.0,
                y: 180.0,
                width: 160.0,
                height: 80.0,
                id: Some("rect-b"),
                flip_horizontal: false,
                flip_vertical: false,
                head_end: None,
                tail_end: None,
                office_style: false,
            },
        )
        .expect("shape");
        let before: Vec<(String, f64, f64, String)> = host.slides[0]
            .elements
            .iter()
            .map(|el| {
                let text = el.text.clone().unwrap_or_else(|| {
                    el.text_segments
                        .iter()
                        .map(|seg| seg.text.clone())
                        .collect()
                });
                (el.id.clone(), el.x, el.y, text)
            })
            .collect();
        assert!(before.len() >= 2, "slide has {}", before.len());
        let ids: Vec<String> = before
            .iter()
            .take(2)
            .map(|(id, _, _, _)| id.clone())
            .collect();
        let before: Vec<_> = before.into_iter().take(2).collect();
        assert!(
            before
                .iter()
                .any(|(_, _, _, text)| text.contains("Slide 1")),
            "title text missing: {before:?}"
        );
        host.group_shapes(0, &ids, "group-editor").expect("group");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save group");
        assert_ne!(saved.as_slice(), bytes.as_slice());
        let xml = slide_xml(&saved, "ppt/slides/slide1.xml");
        let start = xml.find("<p:grpSp>").expect("saved slide has no p:grpSp");
        let end = xml[start..]
            .find("</p:grpSp>")
            .map(|n| start + n)
            .expect("unclosed p:grpSp");
        let body = &xml[start..end];
        for (_, _, _, text) in &before {
            assert!(body.contains(text), "{text} is not inside p:grpSp");
        }
        let again = PptxHost::open(&saved).expect("reopen");
        let groups: Vec<_> = again.slides[0]
            .elements
            .iter()
            .filter(|el| el.type_ == "group")
            .collect();
        assert_eq!(groups.len(), 1, "reopen did not keep one group");
        assert_eq!(groups[0].children.len(), 2);
        for (i, child) in groups[0].children.iter().enumerate() {
            let (_, x, y, text) = &before[i];
            if !text.is_empty() {
                let child_text = child.text.clone().unwrap_or_else(|| {
                    child
                        .text_segments
                        .iter()
                        .map(|seg| seg.text.clone())
                        .collect()
                });
                assert!(
                    child_text.contains(text),
                    "child {i} lost {text}, has {child_text}"
                );
            }
            let slide_x = groups[0].x + child.x;
            let slide_y = groups[0].y + child.y;
            assert!(
                (slide_x - x).abs() < 1.0 && (slide_y - y).abs() < 1.0,
                "child {i} moved to {slide_x},{slide_y} from {x},{y}"
            );
        }

        host.ungroup_shapes(0, "group-editor", &[])
            .expect("ungroup");
        let flat = save_pptx(&host, bytes.as_slice()).expect("save ungroup");
        let flat_xml = slide_xml(&flat, "ppt/slides/slide1.xml");
        assert!(
            !flat_xml.contains("<p:grpSp>"),
            "ungroup still wrote a group"
        );
        let flat_host = PptxHost::open(&flat).expect("reopen flat");
        assert!(flat_host.slides[0]
            .elements
            .iter()
            .all(|el| el.type_ != "group"));
        for (_, x, y, text) in &before {
            let found = flat_host.slides[0].elements.iter().any(|el| {
                let label = el.text.clone().unwrap_or_else(|| {
                    el.text_segments
                        .iter()
                        .map(|seg| seg.text.clone())
                        .collect()
                });
                (text.is_empty() || label.contains(text))
                    && (el.x - x).abs() < 1.0
                    && (el.y - y).abs() < 1.0
            });
            assert!(found, "ungroup lost {text} at {x},{y}");
        }
    }

    fn part_text(bytes: &[u8], name: &str) -> String {
        let mut pkg = Package::open(bytes).expect("pkg");
        pkg.text(name).expect("text").expect("part").to_owned()
    }

    fn slide_plain(slide: &crate::edit::host::EditableSlide) -> String {
        let mut out = String::new();
        for el in &slide.elements {
            if let Some(text) = &el.text {
                out.push_str(text);
            }
        }
        out
    }

    fn slide_xml(pkg: &[u8], name: &str) -> String {
        let mut package = Package::open(pkg).expect("reopen");
        package
            .text(name)
            .expect("read")
            .unwrap_or_default()
            .to_owned()
    }

    fn emu_package() -> Vec<u8> {
        package_with_slide(EMU_SLIDE)
    }

    const EMU_SLIDE: &[u8] = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
    <p:grpSpPr/>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="2" name="Box"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="10000" y="20000"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
      <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Box</a:t></a:r></a:p></p:txBody>
    </p:sp>
  </p:spTree></p:cSld>
</p:sld>"#;

    pub(super) fn package_with_slide(slide: &[u8]) -> Vec<u8> {
        use std::io::{Cursor, Write};
        let pres = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst>
  <p:sldSz cx="9144000" cy="5143500"/>
</p:presentation>"#;
        let pres_rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/>
</Relationships>"#;
        let root_rels = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>"#;
        let types = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
  <Override PartName="/ppt/slides/slide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>
</Types>"#;
        let parts: &[(&str, &[u8])] = &[
            ("[Content_Types].xml", types),
            ("_rels/.rels", root_rels),
            ("ppt/presentation.xml", pres),
            ("ppt/_rels/presentation.xml.rels", pres_rels),
            ("ppt/slides/slide1.xml", slide),
        ];
        let mut cursor = Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, bytes) in parts {
            zip.start_file(*name, opts).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        cursor.into_inner()
    }

    fn sp_xml(id: u32, name: &str, x: u32) -> String {
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="100000"/><a:ext cx="500000" cy="500000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:sp>"#
        )
    }

    #[test]
    fn moved_paragraphs_take_their_own_properties_along_and_undo_in_one_step() {
        // Catches: Alt+Shift+Up / Down moving only the words, so the bullet, level, colour or the properties the model
        // does not know stay behind with the paragraph's old place, or two paragraphs that read the same not trading
        // their formatting at all.
        const ONE: &str = r#"<a:p><a:pPr algn="ctr"/><a:r><a:rPr lang="en-US" sz="1800"/><a:t>One</a:t></a:r></a:p>"#;
        const TWO: &str = r#"<a:p><a:pPr fontAlgn="base" indent="-342900" lvl="1" marL="342900"><a:buChar char="-"/></a:pPr><a:r><a:rPr b="1" kern="1200" lang="fr-FR"><a:solidFill><a:schemeClr val="accent2"/></a:solidFill></a:rPr><a:t>Same</a:t></a:r><a:r><a:rPr i="1" lang="en-US"/><a:t> text</a:t></a:r></a:p>"#;
        const THREE: &str = r#"<a:p><a:r><a:rPr lang="de-DE" sz="900"/><a:t>Same</a:t></a:r><a:r><a:rPr lang="de-DE" sz="900"/><a:t> text</a:t></a:r></a:p>"#;
        let slide = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Box"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="10000" y="20000"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/>{ONE}{TWO}{THREE}</p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
        );
        let bytes = package_with_slide(slide.as_bytes());
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        let id = editor.session.host.slides[0].elements[0].id.clone();
        editor.select_elements([id]);
        let run = |editor: &mut crate::editor::PptxEditor, dir: &str, from: u32, to: u32| {
            editor
                .dispatch_command(
                    &format!("home.move-paragraph-{dir}"),
                    &serde_json::json!({ "fromParagraph": from, "toParagraph": to }),
                )
                .expect("move");
        };
        let body = |editor: &crate::editor::PptxEditor| {
            let saved = save_pptx(&editor.session.host, bytes.as_slice()).expect("save");
            let xml = part_text(&saved, "ppt/slides/slide1.xml");
            let from = xml.find("<a:p>").expect("paragraph");
            let to = xml.find("</p:txBody>").expect("body end");
            xml[from..to].to_owned()
        };
        // The second and third read the same: only their properties show that they moved.
        run(&mut editor, "down", 1, 1);
        assert_eq!(body(&editor), format!("{ONE}{THREE}{TWO}"));
        // Two at once, past the first.
        run(&mut editor, "up", 1, 2);
        assert_eq!(body(&editor), format!("{THREE}{TWO}{ONE}"));
        // At the top there is nothing to pass.
        run(&mut editor, "up", 0, 1);
        assert_eq!(editor.session.history.done().len(), 2, "and no step");
        assert_eq!(body(&editor), format!("{THREE}{TWO}{ONE}"));
        for _ in 0..2 {
            editor
                .dispatch_command("edit.undo", &serde_json::Value::Null)
                .expect("undo");
        }
        assert_eq!(body(&editor), format!("{ONE}{TWO}{THREE}"));
    }

    /// Slide with two shapes (2, 3), a connector (4) glued to both, and a group (5) of two shapes (6, 7).
    fn connector_group_package() -> Vec<u8> {
        let cxn = r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="4" name="Link"/><p:cNvCxnSpPr><a:stCxn id="2" idx="3"/><a:endCxn id="3" idx="1"/></p:cNvCxnSpPr><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm><a:off x="600000" y="300000"/><a:ext cx="1000000" cy="0"/></a:xfrm><a:prstGeom prst="line"><a:avLst/></a:prstGeom></p:spPr></p:cxnSp>"#;
        let grp = format!(
            r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="5" name="Group"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="900000"/><a:ext cx="1200000" cy="500000"/><a:chOff x="0" y="900000"/><a:chExt cx="1200000" cy="500000"/></a:xfrm></p:grpSpPr>{}{}</p:grpSp>"#,
            sp_xml(6, "G1", 0),
            sp_xml(7, "G2", 600000)
        );
        let slide = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{}{}{cxn}{grp}</p:spTree></p:cSld></p:sld>"#,
            sp_xml(2, "A", 0),
            sp_xml(3, "B", 1_000_000)
        );
        package_with_slide(slide.as_bytes())
    }

    fn cnv_pr_ids(xml: &str) -> Vec<String> {
        xml.match_indices("<p:cNvPr id=\"")
            .map(|(i, m)| {
                let rest = &xml[i + m.len()..];
                rest[..rest.find('"').unwrap()].to_owned()
            })
            .collect()
    }

    fn cxn_refs(xml: &str, tag: &str) -> Vec<String> {
        xml.match_indices(&format!("<a:{tag} id=\""))
            .map(|(i, m)| {
                let rest = &xml[i + m.len()..];
                rest[..rest.find('"').unwrap()].to_owned()
            })
            .collect()
    }

    fn duplicate_and_save(select: &[&str]) -> String {
        let bytes = connector_group_package();
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        editor.select_elements(select.iter().map(|s| (*s).to_owned()));
        editor
            .dispatch_command("home.duplicate", &serde_json::Value::Null)
            .expect("duplicate");
        let saved = save_pptx(&editor.session.host, bytes.as_slice()).expect("save");
        part_text(&saved, "ppt/slides/slide1.xml")
    }

    fn assert_unique(xml: &str) {
        let ids = cnv_pr_ids(xml);
        let unique: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "saved cNvPr ids repeat: {ids:?}");
    }

    #[test]
    fn duplicated_shapes_groups_and_connectors_save_with_unique_ids() {
        // Catches: a duplicated shape or a duplicated group (whose children copy the source
        // children's cNvPr ids) saving repeated p:cNvPr ids, and a duplicated connector still
        // gluing to the original shapes instead of the copies.
        let probe = {
            let bytes = connector_group_package();
            let editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
            editor.session.host.slides[0]
                .elements
                .iter()
                .map(|e| (e.id.clone(), e.type_.clone()))
                .collect::<Vec<_>>()
        };
        let id_of = |ty: &str, n: usize| {
            probe
                .iter()
                .filter(|(_, t)| t == ty)
                .nth(n)
                .unwrap_or_else(|| panic!("no {ty} {n} in {probe:?}"))
                .0
                .clone()
        };
        let (a, b) = (id_of("shape", 0), id_of("shape", 1));
        let xml = duplicate_and_save(&[a.as_str()]);
        assert_unique(&xml);
        assert_eq!(cnv_pr_ids(&xml).len(), 8, "one new shape: {xml}");

        let group = id_of("group", 0);
        let xml = duplicate_and_save(&[group.as_str()]);
        assert_unique(&xml);
        assert_eq!(cnv_pr_ids(&xml).len(), 10, "group plus two children: {xml}");

        let conn = probe
            .iter()
            .find(|(id, _)| id.contains("conn"))
            .unwrap_or_else(|| panic!("no connector in {probe:?}"))
            .0
            .clone();
        let xml = duplicate_and_save(&[a.as_str(), b.as_str(), conn.as_str()]);
        assert_unique(&xml);
        let ids = cnv_pr_ids(&xml);
        let starts = cxn_refs(&xml, "stCxn");
        let ends = cxn_refs(&xml, "endCxn");
        assert_eq!(starts.len(), 2, "{xml}");
        assert_eq!(starts[0], "2");
        assert_eq!(ends[0], "3");
        // The copy's connector glues to the copies (ids created by the duplicate), not to 2 and 3.
        assert!(!["2", "3"].contains(&starts[1].as_str()), "{xml}");
        assert!(!["2", "3"].contains(&ends[1].as_str()), "{xml}");
        assert!(ids.contains(&starts[1]) && ids.contains(&ends[1]), "{xml}");
        assert_ne!(starts[1], ends[1]);

        // A host-supplied id that is already on the slide (a group child counts) is refused.
        let bytes = connector_group_package();
        let mut host = PptxHost::open(&bytes).expect("open");
        let child = host.slides[0]
            .elements
            .iter()
            .find(|e| e.type_ == "group")
            .and_then(|g| g.children.first())
            .map(|c| c.id.clone())
            .expect("group child");
        let err = host
            .duplicate_shape(0, Some(a.as_str()), None, Some(child.as_str()))
            .expect_err("colliding newId");
        assert!(err.starts_with("duplicate_shape_id_in_use"), "{err}");
        assert_eq!(host.slides[0].elements.len(), 4, "nothing was added");
    }

    fn ids_of_kinds(editor: &crate::editor::PptxEditor) -> (String, String, String) {
        let els = &editor.session.host.slides[0].elements;
        let shapes: Vec<_> = els.iter().filter(|e| e.type_ == "shape").collect();
        let conn = els
            .iter()
            .find(|e| e.id.contains("conn"))
            .expect("connector");
        (shapes[0].id.clone(), shapes[1].id.clone(), conn.id.clone())
    }

    #[test]
    fn catches_a_group_that_cannot_be_resized_or_leaves_its_members_behind() {
        // Catches: Shape Format > Size refusing a group (#1450), its members keeping their size and place while the
        // frame grows, and the saved file showing the members elsewhere than the editor did.
        let close = |a: f64, b: f64| (a - b).abs() < 0.51;
        let boxes = |host: &PptxHost, id: Option<&str>| -> Vec<[f64; 4]> {
            let mut els = host.slides[0].elements.iter();
            let g = els
                .find(|e| e.type_ == "group" && id.is_none_or(|id| e.id == id))
                .expect("group");
            std::iter::once(g)
                .chain(&g.children)
                .map(|e| [e.x, e.y, e.width, e.height])
                .collect()
        };
        for from_file in [true, false] {
            let bytes = connector_group_package();
            let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
            let (a, b, _) = ids_of_kinds(&editor);
            let id = if from_file {
                let els = &editor.session.host.slides[0].elements;
                let group = els.iter().find(|e| e.type_ == "group").expect("group");
                group.id.clone()
            } else {
                let host = &mut editor.session.host;
                host.group_shapes(0, &[a, b], "made-here").expect("group");
                "made-here".to_owned()
            };
            let before = boxes(&editor.session.host, Some(&id));
            editor.select_elements([id.clone()]);
            let wide = serde_json::json!({ "value": "4 in" });
            editor
                .dispatch_command("format.width", &wide)
                .expect("width");
            let after = boxes(&editor.session.host, Some(&id));
            let f = 384.0 / before[0][2];
            assert!(close(after[0][2], 384.0), "{after:?}");
            for (was, is) in before.iter().zip(&after).skip(1) {
                assert!(close(is[0], was[0] * f) && close(is[2], was[2] * f));
                assert!(close(is[1], was[1]) && close(is[3], was[3]));
            }
            let saved = save_pptx(&editor.session.host, bytes.as_slice()).expect("save");
            let again = PptxHost::open(&saved).expect("reopen");
            let reopened = again.slides[0]
                .elements
                .iter()
                .filter(|e| e.type_ == "group");
            let found = reopened.map(|g| g.id.clone()).any(|gid| {
                let read = boxes(&again, Some(&gid));
                read.iter()
                    .zip(&after)
                    .all(|(r, a)| r.iter().zip(a).all(|(r, a)| close(*r, *a)))
            });
            assert!(found, "from_file {from_file}: the saved group is elsewhere");
            editor
                .dispatch_command("edit.undo", &serde_json::Value::Null)
                .expect("undo");
            assert_eq!(boxes(&editor.session.host, Some(&id)), before);
        }
    }

    #[test]
    fn copied_connector_glues_only_to_ends_copied_in_the_same_operation() {
        // Catches: a copied connector re-gluing to an unrelated earlier copy of its end (PowerPoint
        // keeps it on the original), or a connector copied with both ends staying on the originals.
        let bytes = connector_group_package();
        let dup = |editor: &mut crate::editor::PptxEditor, ids: &[&str]| {
            editor.select_elements(ids.iter().map(|s| (*s).to_owned()));
            editor
                .dispatch_command("home.duplicate", &serde_json::Value::Null)
                .expect("duplicate");
        };
        let saved_refs = |editor: &crate::editor::PptxEditor| {
            let saved = save_pptx(&editor.session.host, bytes.as_slice()).expect("save");
            let xml = part_text(&saved, "ppt/slides/slide1.xml");
            assert_unique(&xml);
            (
                cnv_pr_ids(&xml),
                cxn_refs(&xml, "stCxn"),
                cxn_refs(&xml, "endCxn"),
            )
        };

        // Only the connector: the copy stays glued to the originals 2 and 3.
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        let (a, b, conn) = ids_of_kinds(&editor);
        dup(&mut editor, &[conn.as_str()]);
        let (_, st, en) = saved_refs(&editor);
        assert_eq!((st, en), (vec!["2".into(); 2], vec!["3".into(); 2]));

        // Connector with both ends: glued to the copies.
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        dup(&mut editor, &[a.as_str(), b.as_str(), conn.as_str()]);
        let (ids, st, en) = saved_refs(&editor);
        assert_eq!(st[0], "2");
        assert!(ids.contains(&st[1]) && st[1] != "2", "{st:?} in {ids:?}");
        assert!(ids.contains(&en[1]) && en[1] != "3", "{en:?} in {ids:?}");

        // A is duplicated first, then only the connector: the connector copy keeps the original A.
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        dup(&mut editor, &[a.as_str()]);
        dup(&mut editor, &[conn.as_str()]);
        let (_, st, en) = saved_refs(&editor);
        assert_eq!((st, en), (vec!["2".into(); 2], vec!["3".into(); 2]));

        // Pasting a clip of connector + both ends glues the pasted connector to the pasted ends.
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        let clip: Vec<_> = editor.session.host.slides[0]
            .elements
            .iter()
            .filter(|e| e.type_ == "shape" || e.id.contains("conn"))
            .cloned()
            .collect();
        editor.paste_clipboard_shapes(&clip, 9.6).expect("paste");
        let (ids, st, en) = saved_refs(&editor);
        assert!(st[1] != "2" && ids.contains(&st[1]), "{st:?} in {ids:?}");
        assert!(en[1] != "3" && ids.contains(&en[1]), "{en:?} in {ids:?}");
    }

    /// Start and end of the line `id` on the first slide, to a tenth of a pixel.
    fn line_ends(editor: &crate::editor::PptxEditor, id: &str) -> [(f64, f64); 2] {
        let els = &editor.session.host.slides[0].elements;
        let el = els.iter().find(|e| e.id == id).expect("line");
        let b = crate::edit::connect::frame_of(el);
        let tenth = |n: f64| (n * 10.0).round() / 10.0;
        b.ends().map(|(x, y)| (tenth(x), tenth(y)))
    }

    fn run(editor: &mut crate::editor::PptxEditor, id: &str, args: serde_json::Value) {
        editor.dispatch_command(id, &args).expect(id);
    }

    #[test]
    fn catches_a_connector_from_the_file_staying_behind_when_its_shape_moves() {
        // Catches: moving, aligning or resizing a shape leaving its connector where it was, the connector's other end
        // moving too, the follow taking a second undo step, and a connector dragged away or whose shape is deleted
        // still saved as attached.
        let bytes = connector_group_package();
        let open = || crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        let saved = |editor: &crate::editor::PptxEditor| {
            let saved = save_pptx(&editor.session.host, bytes.as_slice()).expect("save");
            let xml = part_text(&saved, "ppt/slides/slide1.xml");
            (cxn_refs(&xml, "stCxn"), cxn_refs(&xml, "endCxn"))
        };
        let refs = |st: &[&str], en: &[&str]| {
            let own = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
            (own(st), own(en))
        };
        let mut editor = open();
        let (a, _, conn) = ids_of_kinds(&editor);
        let was = line_ends(&editor, &conn);
        let x = editor.session.host.slides[0].elements[0].x;
        let at = |id: &str, x: f64, y: f64| serde_json::json!({ "slideIndex": 0, "elementId": id, "x": x, "y": y });
        run(&mut editor, "patchShapeGeometry", at(&a, x + 40.0, 210.0));
        let now = line_ends(&editor, &conn);
        assert_eq!(now[1], was[1], "the other end stays");
        assert!((now[0].0 - was[0].0 - 40.0).abs() < 0.11, "{was:?} {now:?}");
        assert!(now[0].1 > was[0].1 + 150.0, "{was:?} {now:?}");
        assert_eq!(saved(&editor), refs(&["2"], &["3"]));
        run(&mut editor, "edit.undo", serde_json::Value::Null);
        assert_eq!(line_ends(&editor, &conn), was);
        assert_eq!(editor.session.host.slides[0].elements[0].x, x);

        // The connector dragged off on its own lets go of both shapes, and no longer follows.
        run(&mut editor, "patchShapeGeometry", at(&conn, 300.0, 300.0));
        assert_eq!(saved(&editor), refs(&[], &[]));
        let off = line_ends(&editor, &conn);
        run(&mut editor, "patchShapeGeometry", at(&a, x + 40.0, 210.0));
        assert_eq!(line_ends(&editor, &conn), off);

        // A deleted shape takes its attachment with it; undo brings both back.
        let mut editor = open();
        editor.select_elements([a.clone()]);
        run(&mut editor, "home.delete", serde_json::Value::Null);
        assert_eq!(saved(&editor), refs(&[], &["3"]));
        run(&mut editor, "edit.undo", serde_json::Value::Null);
        run(&mut editor, "patchShapeGeometry", at(&a, x + 40.0, 210.0));
        assert_ne!(line_ends(&editor, &conn)[0], was[0]);
        assert_eq!(saved(&editor), refs(&["2"], &["3"]));
    }

    #[test]
    fn catches_a_drawn_line_not_attached_in_the_saved_file() {
        // Catches: a line drawn from one shape to another saved without `a:stCxn` / `a:endCxn`, with the ids the shapes
        // had before the save numbered them, or attached where the user never asked; and one end dragged to another
        // point leaving the old point in the file.
        let bytes = connector_group_package();
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        for (id, x) in [("one", 100.0), ("two", 400.0)] {
            let args = serde_json::json!({ "shapeType": "rect", "id": id, "x": x, "y": 300.0, "width": 100.0, "height": 60.0 });
            run(&mut editor, "insert.shape", args);
        }
        // A few pixels short of the right of one and the left of two.
        let line = serde_json::json!({
            "shapeType": "straightConnector1", "id": "line", "x": 203.0, "y": 328.0, "width": 194.0, "height": 0.0,
            "attach": "both",
        });
        run(&mut editor, "insert.shape", line);
        assert_eq!(line_ends(&editor, "line"), [(200.0, 330.0), (400.0, 330.0)]);
        let xml_of = |editor: &crate::editor::PptxEditor| {
            let saved = save_pptx(&editor.session.host, bytes.as_slice()).expect("save");
            part_text(&saved, "ppt/slides/slide1.xml")
        };
        let xml = xml_of(&editor);
        let ids = cnv_pr_ids(&xml);
        let (one, two) = (&ids[ids.len() - 3], &ids[ids.len() - 2]);
        let ends = format!(
            r#"<p:cNvCxnSpPr><a:stCxn id="{one}" idx="3"/><a:endCxn id="{two}" idx="1"/></p:cNvCxnSpPr>"#
        );
        assert!(xml.contains(&ends), "{ends} not in {xml}");

        // The end goes to the bottom of two; the start keeps its point.
        let drag = serde_json::json!({
            "slideIndex": 0, "elementId": "line", "x": 200.0, "y": 330.0, "width": 250.0, "height": 30.0, "attach": "end",
        });
        run(&mut editor, "patchShapeGeometry", drag);
        let xml = xml_of(&editor);
        assert!(xml.contains(&format!(r#"<a:stCxn id="{one}" idx="3"/>"#)));
        assert!(
            xml.contains(&format!(r#"<a:endCxn id="{two}" idx="2"/>"#)),
            "{xml}"
        );

        // Turned a quarter, two's bottom faces left.
        let turn = serde_json::json!({ "slideIndex": 0, "elementId": "two", "rotation": 90.0 });
        run(&mut editor, "patchShapeGeometry", turn);
        assert_eq!(line_ends(&editor, "line")[1], (420.0, 330.0));

        // Without `attach` a line that happens to touch a shape is only a line.
        let plain = serde_json::json!({ "shapeType": "line", "id": "plain", "x": 200.0, "y": 330.0, "width": 50.0, "height": 0.0 });
        run(&mut editor, "insert.shape", plain);
        assert_eq!(cxn_refs(&xml_of(&editor), "stCxn").len(), 2);
    }

    fn timing_package() -> Vec<u8> {
        let slide = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{}{}</p:spTree></p:cSld><p:timing><p:tnLst><p:par><p:cTn id="1"><p:childTnLst><p:set><p:cBhvr><p:tgtEl><p:spTgt spid="3"/></p:tgtEl></p:cBhvr></p:set></p:childTnLst></p:cTn></p:par></p:tnLst><p:bldLst><p:bldP spid="3" grpId="0"/></p:bldLst></p:timing></p:sld>"#,
            sp_xml(2, "A", 0),
            sp_xml(3, "Animated", 1_000_000)
        );
        package_with_slide(slide.as_bytes())
    }

    #[test]
    fn copy_never_renumbers_the_animated_original() {
        // Catches: a duplicate taking over (or renumbering) the id that p:timing spTgt/bldP spid
        // points at, so the animation plays on the copy or on nothing.
        let bytes = timing_package();
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        let animated = editor.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.text.is_none() && e.x > 50.0)
            .or_else(|| editor.session.host.slides[0].elements.get(1))
            .expect("second shape")
            .id
            .clone();
        editor.select_elements([animated]);
        editor
            .dispatch_command("home.duplicate", &serde_json::Value::Null)
            .expect("duplicate");
        let saved = save_pptx(&editor.session.host, bytes.as_slice()).expect("save");
        let xml = part_text(&saved, "ppt/slides/slide1.xml");
        assert_unique(&xml);
        assert!(xml.contains(r#"<p:spTgt spid="3"/>"#), "{xml}");
        assert!(xml.contains(r#"<p:bldP grpId="0" spid="3"/>"#), "{xml}");
        let original = xml.find(r#"<p:cNvPr id="3" name="Animated""#);
        assert!(original.is_some(), "id 3 must stay on the original: {xml}");
    }

    #[test]
    fn edited_slide_keeps_its_transition_and_build_steps() {
        // Catches: saving an edited slide dropping or reordering the p14 transition (kept inside
        // mc:AlternateContent) or the p:timing tree, so the show plays no transition and no builds.
        let slide = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{}{}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr><mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" Requires="p14"><p:transition spd="med" p14:dur="700" advTm="4000"><p14:vortex dir="r"/></p:transition></mc:Choice><mc:Fallback><p:transition spd="med" advTm="4000"><p:fade/></p:transition></mc:Fallback></mc:AlternateContent><p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst><p:par><p:cTn id="3" fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="4" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="5" presetID="10" presetClass="entr" presetSubtype="0" fill="hold" nodeType="clickEffect"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn id="6" dur="500"/><p:tgtEl><p:spTgt spid="3"/></p:tgtEl></p:cBhvr></p:animEffect></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing></p:sld>"#,
            sp_xml(2, "A", 0),
            sp_xml(3, "Animated", 1_000_000)
        );
        let bytes = package_with_slide(slide.as_bytes());
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        let first = editor.session.host.slides[0].elements[0].id.clone();
        editor.select_elements([first]);
        editor
            .dispatch_command("home.duplicate", &serde_json::Value::Null)
            .expect("duplicate");
        let saved = save_pptx(&editor.session.host, bytes.as_slice()).expect("save");
        let xml = part_text(&saved, "ppt/slides/slide1.xml");
        let doc = nitro_xml_opc::xml::parse_xml_str(&xml).expect("saved slide parses");
        let show = crate::slide_show::parse_slide_show(&doc.root);
        let t = show.transition.expect("transition survives the save");
        assert_eq!(
            (t.kind.as_str(), t.dur_ms, t.adv_tm_ms),
            ("vortex", 700, Some(4000)),
            "{xml}"
        );
        assert_eq!(show.steps.len(), 1, "{xml}");
        assert_eq!(show.steps[0].effects[0].spid, "3");
        let (alt, timing) = (xml.find("<mc:AlternateContent"), xml.find("<p:timing"));
        assert!(
            alt < timing && alt > xml.find("</p:cSld>"),
            "schema order cSld, transition, timing: {xml}"
        );
        assert!(
            xml.contains("<mc:Fallback>"),
            "the fallback transition must stay: {xml}"
        );
        // Catches: `Requires="p14"` written with no `xmlns:p14` in scope (PowerPoint reports the slide as corrupt).
        let choice = &xml[xml.find("<mc:Choice").expect("choice")..];
        let tag = &choice[..choice.find('>').expect("tag end")];
        assert!(tag.contains("xmlns:p14="), "{tag}");
    }

    #[test]
    fn retimed_p14_transition_keeps_its_effect() {
        // Catches: changing only the duration or advance of a transition the Transitions tab does not offer (a p14
        // vortex) replacing the effect with another one or dropping its fallback.
        let slide = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{}{}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr><mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" Requires="p14"><p:transition spd="med" p14:dur="700" advTm="4000"><p14:vortex dir="r"/></p:transition></mc:Choice><mc:Fallback><p:transition spd="med" advTm="4000"><p:fade/></p:transition></mc:Fallback></mc:AlternateContent><p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst><p:par><p:cTn id="3" fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="4" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="5" presetID="10" presetClass="entr" presetSubtype="0" fill="hold" nodeType="clickEffect"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn id="6" dur="500"/><p:tgtEl><p:spTgt spid="3"/></p:tgtEl></p:cBhvr></p:animEffect></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing></p:sld>"#,
            sp_xml(2, "A", 0),
            sp_xml(3, "Animated", 1_000_000)
        );
        let bytes = package_with_slide(slide.as_bytes());
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        editor
            .dispatch_command("transitions.duration", &serde_json::json!({ "value": 2 }))
            .expect("duration");
        let saved = save_pptx(&editor.session.host, bytes.as_slice()).expect("save");
        let xml = part_text(&saved, "ppt/slides/slide1.xml");
        let doc = nitro_xml_opc::xml::parse_xml_str(&xml).expect("saved slide parses");
        let t = crate::slide_show::parse_slide_show(&doc.root)
            .transition
            .expect("transition");
        assert_eq!(
            (t.kind.as_str(), t.dur_ms, t.adv_tm_ms),
            ("vortex", 2000, Some(4000)),
            "{xml}"
        );
        assert!(
            xml.contains("<mc:Fallback><p:transition spd=\"slow\" advTm=\"4000\"><p:fade/>"),
            "{xml}"
        );
        assert_eq!(xml.matches("<p:timing>").count(), 1);
    }

    #[test]
    fn unedited_slide_with_repeated_nested_ids_keeps_its_bytes() {
        // Catches: save renumbering ids on a slide nobody edited (rewriting a file we only opened).
        let grp = format!(
            r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="5" name="Group"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1200000" cy="500000"/><a:chOff x="0" y="0"/><a:chExt cx="1200000" cy="500000"/></a:xfrm></p:grpSpPr>{}{}</p:grpSp>"#,
            sp_xml(6, "G1", 0),
            sp_xml(6, "G2", 600000)
        );
        let slide = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{grp}</p:spTree></p:cSld></p:sld>"#
        );
        let bytes = package_with_slide(slide.as_bytes());
        let host = PptxHost::open(&bytes).expect("open");
        let saved = save_pptx(&host, bytes.as_slice()).expect("save");
        assert_eq!(saved, bytes, "an unedited deck must save byte-identical");
    }

    #[test]
    fn multi_shape_clipboard_and_inserts_save_with_unique_ids() {
        // Catches: pasting or duplicating shapes twice reusing an element id (a later save then
        // writes two shapes with one cNvPr id, which PowerPoint repairs), a multi-selection
        // duplicate/delete taking several undo steps, and a repeated paste landing on its source.
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        for _ in 0..2 {
            editor
                .dispatch_command("insert.shape", &serde_json::Value::Null)
                .expect("seed shape");
        }
        // One shape that came from the file (it keeps its source XML) and one added in the session.
        let ids: Vec<String> = vec![
            editor.session.host.slides[0].elements[0].id.clone(),
            editor.session.host.slides[0]
                .elements
                .last()
                .unwrap()
                .id
                .clone(),
        ];
        let count = |e: &crate::editor::PptxEditor| e.session.host.slides[0].elements.len();
        let before = count(&editor);
        let null = serde_json::Value::Null;

        editor.select_elements(ids.clone());
        editor
            .dispatch_command("home.duplicate", &null)
            .expect("duplicate");
        assert_eq!(count(&editor), before + 2);
        assert_eq!(editor.selection.element_ids.len(), 2, "copies are selected");
        editor.session.undo().expect("undo");
        assert_eq!(count(&editor), before, "one undo takes back both copies");
        editor.select_elements(ids.clone());
        editor
            .dispatch_command("home.duplicate", &null)
            .expect("duplicate again");
        editor.select_elements(ids.clone());
        editor
            .dispatch_command("home.duplicate", &null)
            .expect("duplicate twice");

        let clip: Vec<_> = editor.session.host.slides[0]
            .elements
            .iter()
            .filter(|e| ids.contains(&e.id))
            .cloned()
            .collect();
        editor.paste_clipboard_shapes(&clip, 9.6).expect("paste");
        editor
            .paste_clipboard_shapes(&clip, 19.2)
            .expect("paste again");
        let last = editor.session.host.slides[0]
            .elements
            .last()
            .unwrap()
            .clone();
        let src = clip.last().unwrap();
        assert!(
            (last.x - src.x - 19.2).abs() < 1e-6,
            "second paste steps a further 0.1in"
        );
        editor.session.undo().expect("undo");
        assert_eq!(
            count(&editor),
            before + 4 + 2,
            "one undo takes back one whole paste"
        );
        editor.paste_clipboard_shapes(&clip, 19.2).expect("paste");

        editor
            .dispatch_command(
                "insert.text-box",
                &serde_json::json!({"x": 10.0, "y": 10.0}),
            )
            .expect("text box");
        editor
            .dispatch_command("insert.shape", &serde_json::json!({"shapeType": "ellipse"}))
            .expect("shape");

        let elements = &editor.session.host.slides[0].elements;
        let live: std::collections::HashSet<_> = elements.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(live.len(), elements.len(), "element ids must stay unique");
        let saved = save_pptx(&editor.session.host, bytes.as_slice()).expect("save");
        let path = editor.session.host.slides[0].path.clone();
        let xml = part_text(&saved, &path);
        let doc_ids: Vec<&str> = xml
            .match_indices("<p:cNvPr id=\"")
            .map(|(i, m)| {
                let rest = &xml[i + m.len()..];
                &rest[..rest.find('"').unwrap()]
            })
            .collect();
        let unique: std::collections::HashSet<_> = doc_ids.iter().collect();
        assert_eq!(
            unique.len(),
            doc_ids.len(),
            "saved cNvPr ids repeat: {doc_ids:?}"
        );
        let again = PptxHost::open(&saved).expect("reopen");
        assert_eq!(again.slides[0].elements.len(), count(&editor));

        editor.select_elements(ids);
        let n = count(&editor);
        editor
            .dispatch_command("home.delete", &null)
            .expect("delete");
        assert_eq!(count(&editor), n - 2);
        editor.session.undo().expect("undo");
        assert_eq!(count(&editor), n, "one undo restores every deleted shape");
    }

    #[test]
    fn empty_text_box_discard_leaves_no_history() {
        // Catches: an abandoned empty text box staying on the slide (invisible clutter), or its
        // removal leaving a redo entry that brings the empty box back.
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut editor = crate::editor::PptxEditor::open(bytes.as_slice()).expect("open");
        let before = editor.session.host.slides[0].elements.len();
        editor
            .dispatch_command("insert.text-box", &serde_json::Value::Null)
            .expect("text box");
        let id = editor.selection.primary_id().unwrap().to_owned();
        assert!(editor.discard_empty_text_box(&id).expect("discard"));
        assert_eq!(editor.session.host.slides[0].elements.len(), before);
        assert!(
            !editor.can_redo(),
            "the discarded insert must not be redoable"
        );

        editor
            .dispatch_command("insert.text-box", &serde_json::Value::Null)
            .expect("text box");
        let id = editor.selection.primary_id().unwrap().to_owned();
        editor
            .session
            .host
            .set_shape_text(0, Some(&id), None, "kept")
            .expect("text");
        assert!(!editor.discard_empty_text_box(&id).expect("discard"));
    }
}

#[cfg(test)]
mod rpr_save_tests {
    use super::tests::package_with_slide;
    use super::*;
    use crate::edit::host::{GeometryPatch, PptxHost, TextStylePatch};

    const RUNS_SLIDE: &[u8] = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Box"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="10000" y="20000"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="4000" b="1" i="1" kern="1200" spc="20" dirty="0"><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill><a:latin typeface="Calibri"/><a:hlinkClick r:id="rId9"/></a:rPr><a:t>Alpha </a:t></a:r><a:r><a:rPr lang="fr-FR" sz="2000" cap="small"><a:ln w="9525"><a:noFill/></a:ln><a:latin typeface="Arial"/></a:rPr><a:t>beta</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#;

    fn saved_slide(host: &PptxHost, bytes: &[u8]) -> String {
        let out = save_pptx(host, bytes).expect("save");
        let mut pkg = Package::open(&out).expect("reopen");
        pkg.text("ppt/slides/slide1.xml")
            .expect("read")
            .expect("slide1")
            .to_owned()
    }

    fn rprs(xml: &str) -> Vec<String> {
        xml.split("<a:rPr")
            .skip(1)
            .map(|rest| {
                let end = rest.find("</a:rPr>").expect("rPr end");
                rest[..end].to_owned()
            })
            .collect()
    }

    fn assert_run_props_untouched(rpr: &str, attrs: &[&str]) {
        for a in attrs {
            assert!(rpr.contains(a), "lost {a} in <a:rPr{rpr}");
        }
    }

    #[test]
    fn geometry_edit_keeps_every_run_property() {
        // Catches: a geometry-only save rebuilding a:rPr from the editor model, dropping b/i/lang/kern/spc/dirty/hlinkClick and putting a:latin before a:solidFill.
        let bytes = package_with_slide(RUNS_SLIDE);
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.patch_geometry(
            0,
            None,
            Some(0),
            GeometryPatch {
                x: Some(50.0),
                rotation: Some(15.0),
                ..GeometryPatch::default()
            },
        )
        .expect("geometry");
        let xml = saved_slide(&host, &bytes);
        let props = rprs(&xml);
        assert_eq!(props.len(), 2, "{xml}");
        assert_run_props_untouched(
            &props[0],
            &[
                "b=\"1\"",
                "i=\"1\"",
                "lang=\"en-US\"",
                "kern=\"1200\"",
                "spc=\"20\"",
                "dirty=\"0\"",
                "sz=\"4000\"",
            ],
        );
        let fill = props[0].find("<a:solidFill>").expect("solidFill");
        let latin = props[0].find("<a:latin").expect("latin");
        let link = props[0].find("<a:hlinkClick").expect("hlinkClick");
        assert!(fill < latin && latin < link, "{}", props[0]);
        assert_run_props_untouched(
            &props[1],
            &["cap=\"small\"", "lang=\"fr-FR\"", "sz=\"2000\""],
        );
        assert!(
            props[1].find("<a:ln").expect("ln") < props[1].find("<a:latin").expect("latin"),
            "{}",
            props[1]
        );
        assert_eq!(xml.matches("Alpha ").count(), 1, "{xml}");
        assert_eq!(xml.matches("beta").count(), 1, "{xml}");
    }

    #[test]
    fn color_edit_changes_only_the_fill_and_keeps_schema_order() {
        // Catches: a style edit rebuilding a:rPr so the untouched b, i, lang, kern and hyperlink are lost, or a new fill landing after a:latin.
        let bytes = package_with_slide(RUNS_SLIDE);
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_text_style(
            0,
            None,
            Some(0),
            TextStylePatch {
                color: Some("#112233"),
                ..TextStylePatch::default()
            },
        )
        .expect("color");
        let xml = saved_slide(&host, &bytes);
        let props = rprs(&xml);
        assert!(
            props[0].contains("112233") && !props[0].contains("FFFFFF"),
            "{}",
            props[0]
        );
        assert_run_props_untouched(
            &props[0],
            &[
                "b=\"1\"",
                "i=\"1\"",
                "lang=\"en-US\"",
                "kern=\"1200\"",
                "<a:hlinkClick",
            ],
        );
        assert!(
            props[0].find("<a:solidFill>") < props[0].find("<a:latin"),
            "{}",
            props[0]
        );
        assert!(
            props[1].contains("cap=\"small\"") && props[1].contains("Arial"),
            "{}",
            props[1]
        );
    }

    #[test]
    fn text_edit_of_one_run_leaves_the_sibling_run_untouched() {
        // Catches: a text edit writing the whole shape text into the first run, duplicating the second run's text and rewriting both a:rPr.
        let bytes = package_with_slide(RUNS_SLIDE);
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_shape_text(0, None, Some(0), "Alpha gamma")
            .expect("text");
        let xml = saved_slide(&host, &bytes);
        assert_eq!(xml.matches("<a:r>").count(), 2, "{xml}");
        assert!(xml.contains("<a:t>Alpha </a:t>"), "{xml}");
        assert!(xml.contains("<a:t>gamma</a:t>"), "{xml}");
        assert!(!xml.contains("beta"), "{xml}");
        let props = rprs(&xml);
        assert_run_props_untouched(&props[0], &["b=\"1\"", "kern=\"1200\"", "<a:hlinkClick"]);
        assert_run_props_untouched(&props[1], &["cap=\"small\"", "lang=\"fr-FR\""]);
    }

    const PARAS_SLIDE: &[u8] = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Box"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="10000" y="20000"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" b="1"/><a:t>Hello </a:t></a:r><a:r><a:rPr lang="fr-FR" i="1" kern="1200"/><a:t>world</a:t></a:r></a:p><a:p><a:pPr marL="285750" indent="-285750"/><a:r><a:rPr lang="de-DE" cap="small"/><a:t>Tail</a:t></a:r><a:endParaRPr lang="de-DE"/></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#;

    fn paragraphs(xml: &str) -> Vec<&str> {
        xml.split("<a:p>")
            .skip(1)
            .map(|rest| &rest[..rest.find("</a:p>").expect("p end")])
            .collect()
    }

    #[test]
    fn enter_split_adds_a_paragraph_and_keeps_every_run_property() {
        // Catches: a multi-paragraph text edit collapsing into the first run (paragraphs and later runs' rPr dropped) or the added paragraph losing the pPr and rPr of the paragraph it was split from.
        let bytes = package_with_slide(PARAS_SLIDE);
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_shape_text(0, None, Some(0), "Hello world\nNew\nTail")
            .expect("text");
        let xml = saved_slide(&host, &bytes);
        let paras = paragraphs(&xml);
        assert_eq!(paras.len(), 3, "{xml}");
        assert!(
            paras[0].contains("b=\"1\"") && paras[0].contains("fr-FR"),
            "{}",
            paras[0]
        );
        assert!(
            paras[0].contains("kern=\"1200\"") && paras[0].contains("i=\"1\""),
            "{}",
            paras[0]
        );
        assert!(paras[1].contains("<a:t>New</a:t>"), "{}", paras[1]);
        assert!(
            paras[1].contains("cap=\"small\"") && paras[1].contains("marL=\"285750\""),
            "{}",
            paras[1]
        );
        assert!(
            paras[2].contains("<a:t>Tail</a:t>") && paras[2].contains("marL=\"285750\""),
            "{}",
            paras[2]
        );
        assert_eq!(xml.matches("Hello ").count(), 1, "{xml}");
    }

    #[test]
    fn deleting_a_whole_run_keeps_the_remaining_run_and_paragraphs() {
        // Catches: deleting one run's text making the segment count differ from the file's runs, so the save drops the surviving run's a:rPr or the second paragraph.
        let bytes = package_with_slide(PARAS_SLIDE);
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_shape_text(0, None, Some(0), "Hello \nTail")
            .expect("text");
        let xml = saved_slide(&host, &bytes);
        let paras = paragraphs(&xml);
        assert_eq!(paras.len(), 2, "{xml}");
        assert!(
            paras[0].contains("<a:t>Hello </a:t>") && paras[0].contains("b=\"1\""),
            "{}",
            paras[0]
        );
        assert!(!paras[0].contains("world"), "{}", paras[0]);
        assert!(
            paras[1].contains("<a:t>Tail</a:t>") && paras[1].contains("cap=\"small\""),
            "{}",
            paras[1]
        );
        assert!(paras[1].contains("<a:endParaRPr"), "{}", paras[1]);
    }

    fn slide_without_text_body(nv_pr: &str) -> String {
        let with_body = String::from_utf8(PARAS_SLIDE.to_vec()).expect("utf8");
        let start = with_body.find("<p:txBody>").expect("txBody");
        let end = with_body.find("</p:txBody>").expect("txBody end") + "</p:txBody>".len();
        let mut slide = format!("{}{}", &with_body[..start], &with_body[end..]);
        if !nv_pr.is_empty() {
            slide = slide.replace(
                "<p:nvPr/></p:nvSpPr>",
                &format!("<p:nvPr>{nv_pr}</p:nvPr></p:nvSpPr>"),
            );
        }
        assert!(!slide.contains("txBody"), "fixture still has a text body");
        slide
    }

    fn typed_into_shape_without_body(nv_pr: &str) -> (String, PptxHost) {
        let slide = slide_without_text_body(nv_pr);
        let bytes = package_with_slide(slide.as_bytes());
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        host.set_shape_text(0, None, Some(0), "typed")
            .expect("a p:sp without a text body takes text");
        let xml = saved_slide(&host, &bytes);
        let reopened = PptxHost::open(&save_pptx(&host, &bytes).expect("save")).expect("reopen");
        assert_eq!(
            reopened.slides[0].elements[0].text.as_deref(),
            Some("typed")
        );
        (xml, reopened)
    }

    #[test]
    fn typing_into_a_rectangle_without_a_text_body_creates_one_in_schema_order() {
        // Catches: text typed into a p:sp that has no p:txBody (valid, the body is optional) being refused or dropped on save, or the new body landing before p:spPr.
        let (xml, _) = typed_into_shape_without_body("");
        let sp_pr = xml.find("<p:spPr>").expect("spPr");
        let body = xml.find("<p:txBody>").expect("txBody created");
        assert!(sp_pr < body, "{xml}");
        assert!(
            xml.contains("<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang=\"en-US\"/><a:t>typed</a:t></a:r></a:p></p:txBody>"),
            "{xml}"
        );
    }

    #[test]
    fn typing_into_a_placeholder_without_a_text_body_copies_no_layout_values() {
        // Catches: a created text body for a placeholder carrying bodyPr or list styles, which would override what the layout supplies.
        let (xml, _) = typed_into_shape_without_body(r#"<p:ph type="body" idx="1"/>"#);
        assert!(
            xml.contains("<p:ph") && xml.contains("type=\"body\""),
            "{xml}"
        );
        assert!(
            xml.contains("<p:txBody><a:bodyPr/><a:lstStyle/><a:p>"),
            "{xml}"
        );
    }

    #[test]
    fn set_text_on_a_picture_is_refused() {
        // Catches: setShapeText on a picture being accepted and dropped on save, so the typed text vanishes without an error.
        let pic = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:pic><p:nvPicPr><p:cNvPr id="2" name="Pic"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="10000" y="20000"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree></p:cSld></p:sld>"#;
        let bytes = package_with_slide(pic);
        let mut host = PptxHost::open(bytes.as_slice()).expect("open");
        assert_eq!(host.slides[0].elements[0].type_, "picture");
        let err = host
            .set_shape_text(0, None, Some(0), "typed")
            .expect_err("a picture cannot hold text");
        assert!(err.starts_with("text_body_missing"), "{err}");
        assert!(!host.is_dirty());
    }
}

#[cfg(test)]
mod paste_tests {
    use super::tests::package_with_slide;
    use super::*;
    use crate::edit::paste::{paste_lines, PASTE_MAX_BYTES};
    use crate::editor::PptxEditor;
    use serde_json::{json, Value};

    // Paragraph 0 "Hello world" (bold run, then an italic fr-FR run), no pPr; paragraph 1 "Tail"
    // with marL, a small-caps de-DE run and an endParaRPr. Flat offsets: 0..=11, then 12..=16.
    const SLIDE: &[u8] = br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Box"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="10000" y="20000"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" b="1"/><a:t>Hello </a:t></a:r><a:r><a:rPr lang="fr-FR" i="1" kern="1200"/><a:t>world</a:t></a:r></a:p><a:p><a:pPr marL="285750" indent="-285750"/><a:r><a:rPr lang="de-DE" cap="small"/><a:t>Tail</a:t></a:r><a:endParaRPr lang="de-DE"/></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#;

    fn open() -> (PptxEditor, Vec<u8>) {
        let bytes = package_with_slide(SLIDE);
        (PptxEditor::open(&bytes).expect("open"), bytes)
    }

    fn id(ed: &PptxEditor) -> String {
        ed.session.host.slides[0].elements[0].id.clone()
    }

    fn slide_xml(ed: &PptxEditor, bytes: &[u8]) -> String {
        let out = save_pptx(&ed.session.host, bytes).expect("save");
        let mut pkg = Package::open(&out).expect("reopen");
        pkg.text("ppt/slides/slide1.xml")
            .expect("read")
            .expect("slide1")
            .to_owned()
    }

    fn paste(ed: &mut PptxEditor, at: usize, end: Option<usize>, text: &str) {
        let mut args = json!({
            "slideIndex": 0, "elementId": id(ed), "offset": at, "text": text,
        });
        if let Some(e) = end {
            args["endOffset"] = json!(e);
        }
        ed.dispatch_command("pasteText", &args).expect("paste");
    }

    fn paragraphs(xml: &str) -> Vec<&str> {
        xml.split("<a:p>")
            .skip(1)
            .map(|rest| &rest[..rest.find("</a:p>").expect("p end")])
            .collect()
    }

    #[test]
    fn paste_counts_a_field_as_one_code_point_and_keeps_its_element() {
        // Catches: a paste measuring an a:fld by its cached text ("12" is two characters, the caret counts one), so text pasted after a slide-number field landed one character off, or the field was cut or duplicated.
        let slide = String::from_utf8(SLIDE.to_vec()).unwrap().replace(
            "<a:r><a:rPr lang=\"en-US\" b=\"1\"/><a:t>Hello </a:t></a:r><a:r><a:rPr lang=\"fr-FR\" i=\"1\" kern=\"1200\"/><a:t>world</a:t></a:r>",
            "<a:r><a:rPr lang=\"en-US\"/><a:t>Page </a:t></a:r><a:fld id=\"{B0F4B4A1-0000-4000-8000-000000000001}\" type=\"slidenum\"><a:rPr lang=\"en-US\"/><a:t>12</a:t></a:fld><a:r><a:rPr lang=\"en-US\"/><a:t> end</a:t></a:r>",
        );
        assert!(slide.contains("<a:fld"), "fixture edit did not apply");
        let bytes = package_with_slide(slide.as_bytes());
        let mut ed = PptxEditor::open(&bytes).expect("open");
        // "Page " is 0..5, the field is the one code point 5..6, " end" follows.
        paste(&mut ed, 6, None, "X\nY");
        let xml = slide_xml(&ed, &bytes);
        assert_eq!(xml.matches("<a:fld").count(), 1, "{xml}");
        let p = paragraphs(&xml);
        assert_eq!(p.len(), 3, "{xml}");
        assert!(
            p[0].contains("<a:t>Page </a:t>")
                && p[0].contains("<a:fld")
                && p[0].contains("<a:t>X</a:t>"),
            "{}",
            p[0]
        );
        assert!(
            p[1].contains("<a:t>Y</a:t>")
                && p[1].contains("<a:t> end</a:t>")
                && !p[1].contains("<a:fld"),
            "{}",
            p[1]
        );
    }

    #[test]
    fn paste_in_the_middle_of_the_body_keeps_every_paragraph_its_own_properties() {
        // Catches: a pasted paragraph (or the one after it) taking the pPr and rPr of the paragraph at the same position instead of the one it was split from, so "Tail" lost its indent and the split-off tail of the italic run turned bold.
        let (mut ed, bytes) = open();
        paste(&mut ed, 7, None, "X\nY");
        let xml = slide_xml(&ed, &bytes);
        let p = paragraphs(&xml);
        assert_eq!(p.len(), 3, "{xml}");
        assert!(
            p[0].contains("<a:t>Hello </a:t>") && p[0].contains("<a:t>wX</a:t>"),
            "{}",
            p[0]
        );
        assert!(
            p[0].contains("b=\"1\"") && p[0].contains("fr-FR"),
            "{}",
            p[0]
        );
        assert!(!p[0].contains("marL"), "{}", p[0]);
        assert!(p[1].contains("<a:t>Yorld</a:t>"), "{}", p[1]);
        assert!(
            p[1].contains("fr-FR") && p[1].contains("i=\"1\"") && p[1].contains("kern=\"1200\""),
            "{}",
            p[1]
        );
        assert!(
            !p[1].contains("b=\"1\"") && !p[1].contains("marL"),
            "{}",
            p[1]
        );
        assert!(
            p[2].contains("<a:t>Tail</a:t>")
                && p[2].contains("marL=\"285750\"")
                && p[2].contains("cap=\"small\""),
            "{}",
            p[2]
        );
    }

    #[test]
    fn paste_at_the_end_adds_paragraphs_that_copy_the_last_paragraph() {
        // Catches: paragraphs added by a paste at the end of the body losing the paragraph's pPr, run properties or endParaRPr.
        let (mut ed, bytes) = open();
        paste(&mut ed, 16, None, "!\nNext\n\nLast");
        let xml = slide_xml(&ed, &bytes);
        let p = paragraphs(&xml);
        assert_eq!(p.len(), 5, "{xml}");
        assert!(p[1].contains("<a:t>Tail!</a:t>"), "{}", p[1]);
        for (i, text) in [(2, "Next"), (4, "Last")] {
            assert!(p[i].contains(&format!("<a:t>{text}</a:t>")), "{}", p[i]);
            assert!(
                p[i].contains("marL=\"285750\"")
                    && p[i].contains("cap=\"small\"")
                    && p[i].contains("de-DE"),
                "{}",
                p[i]
            );
        }
        assert!(
            p[3].contains("marL=\"285750\"") && !p[3].contains("<a:t>"),
            "{}",
            p[3]
        );
    }

    #[test]
    fn control_characters_follow_powerpoints_table() {
        // Catches: a vertical tab pasted as a literal control character (invalid XML) or as a paragraph, a form feed or NUL kept, tabs dropped, or CR/CRLF not folded into paragraph breaks.
        let got = paste_lines("a\u{0}b\u{7}\u{C}c\u{B}d\r\ne\rf\tg\u{FFFE}\u{85}").expect("lines");
        assert_eq!(got.lines, ["abc\u{B}d", "e", "f\tg"]);
        assert_eq!(got.removed, 5);
        assert_eq!(got.char_count(), 5 + 1 + 3 + 2);

        let (mut ed, bytes) = open();
        paste(&mut ed, 3, None, "p\u{B}q\tr");
        let xml = slide_xml(&ed, &bytes);
        let p = paragraphs(&xml);
        assert_eq!(
            p.len(),
            2,
            "a vertical tab is a line break, not a paragraph: {xml}"
        );
        assert!(p[0].contains("<a:t>Help</a:t>"), "{}", p[0]);
        assert!(
            p[0].contains("<a:br><a:rPr b=\"1\" lang=\"en-US\"/></a:br>"),
            "{}",
            p[0]
        );
        assert!(p[0].contains("<a:t>q\tr"), "{}", p[0]);
        let reopened =
            PptxHost::open(&save_pptx(&ed.session.host, &bytes).expect("save")).expect("reopen");
        assert_eq!(
            reopened.slides[0].elements[0].text.as_deref(),
            Some("Help\nq\trlo world\nTail")
        );
    }

    #[test]
    fn a_paste_is_one_undo_step_and_undo_restores_the_slide_exactly() {
        // Catches: a multi-paragraph paste (or its selection replacement) being several history steps, or undo leaving a changed slide part.
        let (mut ed, bytes) = open();
        let original = slide_xml(&ed, &bytes);
        paste(&mut ed, 3, Some(14), "one\ntwo\nthree");
        assert_eq!(ed.session.history.done().len(), 1);
        assert_ne!(slide_xml(&ed, &bytes), original);
        ed.dispatch_command("edit.undo", &Value::Null)
            .expect("undo");
        assert_eq!(slide_xml(&ed, &bytes), original);
        ed.dispatch_command("edit.redo", &Value::Null)
            .expect("redo");
        assert!(slide_xml(&ed, &bytes).contains("<a:t>three"));
    }

    #[test]
    fn typing_after_a_paste_keeps_the_pasted_paragraphs_templates() {
        // Catches: the next typed character (a flat-text setShapeText) dropping the paste's record of which paragraph and run each segment came from, so the pasted paragraph and "Tail" fall back to the paragraph at their position.
        let (mut ed, bytes) = open();
        paste(&mut ed, 7, None, "X\nY");
        let shape = id(&ed);
        ed.session
            .run(
                "type",
                nitro_xml_opc::edit::ChangeKind::Other,
                vec![],
                |h: &mut PptxHost| {
                    h.set_shape_text(0, Some(&shape), None, "Hello wXa\nYorld\nTail")
                        .map_err(|message| nitro_xml_opc::edit::EditError::Other { message })
                },
            )
            .expect("type");
        let xml = slide_xml(&ed, &bytes);
        let p = paragraphs(&xml);
        assert_eq!(p.len(), 3, "{xml}");
        assert!(
            p[1].contains("<a:t>Yorld</a:t>") && p[1].contains("fr-FR") && !p[1].contains("marL"),
            "{}",
            p[1]
        );
        assert!(
            p[2].contains("marL=\"285750\"") && p[2].contains("cap=\"small\""),
            "{}",
            p[2]
        );
    }

    #[test]
    fn replacing_a_selection_across_paragraphs_merges_them_and_keeps_the_first_pprs() {
        // Catches: a replaced selection spanning two paragraphs leaving the paragraph break, taking the second paragraph's pPr, or losing the run formatting of the surviving tail.
        let (mut ed, bytes) = open();
        paste(&mut ed, 14, Some(6), "Z"); // reversed range: the same selection
        let xml = slide_xml(&ed, &bytes);
        let p = paragraphs(&xml);
        assert_eq!(p.len(), 1, "{xml}");
        assert!(
            p[0].contains("<a:t>Hello Z</a:t>") && p[0].contains("b=\"1\""),
            "{}",
            p[0]
        );
        assert!(
            p[0].contains("<a:t>il</a:t>") && p[0].contains("cap=\"small\""),
            "{}",
            p[0]
        );
        assert!(
            !p[0].contains("marL") && !p[0].contains("world"),
            "{}",
            p[0]
        );
    }

    #[test]
    fn paste_into_a_table_cell_writes_one_paragraph_per_line() {
        // Catches: a pasted line break landing inside one a:t of a table cell (a raw newline in the text run) instead of a new paragraph.
        let (mut ed, bytes) = open();
        ed.dispatch_command("insert.table", &Value::Null)
            .expect("table");
        let table = ed.session.host.slides[0]
            .elements
            .last()
            .expect("table")
            .id
            .clone();
        let cell = |at: usize, end: Option<usize>, text: &str| {
            json!({
                "slideIndex": 0, "elementId": table, "row": 0, "col": 1, "offset": at, "endOffset": end, "text": text,
            })
        };
        ed.dispatch_command("pasteText", &cell(0, None, "a\nb\u{B}c"))
            .expect("paste");
        ed.dispatch_command("pasteText", &cell(0, Some(1), "Q"))
            .expect("replace");
        let reopened =
            PptxHost::open(&save_pptx(&ed.session.host, &bytes).expect("save")).expect("reopen");
        let cell = reopened.slides[0]
            .elements
            .last()
            .and_then(|e| e.table.as_ref())
            .expect("table")
            .rows[0]
            .cells[1]
            .text
            .clone();
        assert_eq!(cell, "Q\nb\nc");
    }

    #[test]
    fn inserted_table_and_chart_take_the_empty_content_placeholder() {
        // Catches: Insert > Table drawing a narrow unstyled grid over the title and leaving "Click to add text" beside it;
        // Insert > Chart ignoring the empty placeholder; a second insert after that reusing the first one's id.
        let bytes =
            include_bytes!("../../../../../fixtures/product-test/pptx/pitch_deck.pptx").to_vec();
        let mut ed = crate::editor::PptxEditor::open(&bytes).expect("open");
        ed.dispatch_command("insert.slide", &json!({ "value": "Title and Content" }))
            .expect("slide");
        let at = ed.selection.slide_index as usize;
        let content = |ed: &crate::editor::PptxEditor| {
            let s = &ed.session.host.slides[at];
            s.elements
                .iter()
                .map(|e| (e.type_.clone(), e.x, e.y, e.width))
                .collect::<Vec<_>>()
        };
        let before = content(&ed);
        // Title, content, and the footer and slide number the deck shows.
        assert_eq!(before.len(), 4, "{before:?}");
        ed.dispatch_command("insert.table", &json!({ "rows": 3, "cols": 4 }))
            .expect("table");
        let after = content(&ed);
        assert_eq!(after.len(), 4, "{after:?}");
        assert_eq!(after[3].0, "table");
        assert_eq!(
            (after[3].1, after[3].2, after[3].3),
            (before[1].1, before[1].2, before[1].3)
        );
        // No placeholder left: the next table is centred, two thirds of the slide wide, under its own id.
        ed.dispatch_command("insert.table", &Value::Null)
            .expect("second table");
        let s = &ed.session.host.slides[at];
        let (sw, _) = ed.session.host.slide_px;
        let second = s.elements.last().expect("table");
        assert_ne!(second.id, s.elements[3].id);
        assert!((second.width - sw * 2.0 / 3.0).abs() < 0.5);
        assert!((second.x * 2.0 + second.width - sw).abs() < 0.5);
        let saved = save_pptx(&ed.session.host, &bytes).expect("save");
        let again = PptxHost::open(&saved).expect("reopen");
        let table = &again.slides[at].elements[3];
        assert_eq!(
            table
                .table_look
                .as_ref()
                .and_then(|l| l.style_id.as_deref()),
            Some("{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}")
        );
        // Deleting a shape and inserting again must not be refused as a duplicate id.
        ed.dispatch_command("insert.chart", &Value::Null)
            .expect("chart");
        ed.selection.select(std::iter::once(
            ed.session.host.slides[at].elements[0].id.clone(),
        ));
        ed.dispatch_command("home.delete", &Value::Null)
            .expect("delete");
        ed.dispatch_command("insert.chart", &Value::Null)
            .expect("second chart");
    }

    #[test]
    fn insert_table_makes_the_grid_asked_for_and_refuses_a_bad_size() {
        // Catches: the grid picker's N x M being ignored (always 2 x 2), or a zero, huge or half-given size being clamped
        // into some other table instead of refused.
        let (mut ed, bytes) = open();
        ed.dispatch_command("insert.table", &json!({ "rows": 3, "cols": 5 }))
            .expect("3 x 5");
        let sized = ed.session.host.slides[0]
            .elements
            .last()
            .and_then(|e| e.table.as_ref())
            .map(|t| (t.rows.len(), t.rows[0].cells.len(), t.column_widths.len()))
            .expect("table");
        assert_eq!(sized, (3, 5, 5));
        let done = ed.session.history.done().len();
        let xml = slide_xml(&ed, &bytes);
        for bad in [
            json!({ "rows": 0, "cols": 2 }),
            json!({ "rows": 2, "cols": 76 }),
            json!({ "rows": 2 }),
            json!({ "rows": "2", "cols": 2 }),
            json!({ "rows": 2.5, "cols": 2 }),
        ] {
            match ed.dispatch_command("insert.table", &bad) {
                Err(nitro_xml_opc::edit::EditError::Refused { code, .. }) => {
                    assert_eq!(code, "table_size_invalid", "{bad}");
                }
                other => panic!("{bad}: expected a refusal, got {other:?}"),
            }
        }
        assert_eq!(
            ed.session.history.done().len(),
            done,
            "a refusal added an undo step"
        );
        assert_eq!(slide_xml(&ed, &bytes), xml, "a refusal changed the slide");
    }

    #[test]
    fn every_bad_paste_is_refused_with_a_code_and_changes_nothing() {
        // Catches: a malformed paste being clamped or defaulted (offset past the end pasted at the end, a missing target using the selection) or leaving a half-applied edit and an undo step.
        let (mut ed, bytes) = open();
        ed.dispatch_command("insert.table", &Value::Null)
            .expect("table");
        let table = ed.session.host.slides[0]
            .elements
            .last()
            .expect("table")
            .id
            .clone();
        let before = ed.session.history.done().len();
        let xml_before = slide_xml(&ed, &bytes);
        let shape = id(&ed);
        let big = "x".repeat(PASTE_MAX_BYTES + 1);
        let ok = json!({ "slideIndex": 0, "elementId": shape, "offset": 1, "text": "x" });
        let with = |k: &str, v: Value| {
            let mut a = ok.clone();
            a[k] = v;
            a
        };
        let without = |k: &str| {
            let mut a = ok.clone();
            a.as_object_mut().unwrap().remove(k);
            a
        };
        let cases: Vec<(&str, Value, &str)> = vec![
            ("no text", without("text"), "paste_bad_argument"),
            (
                "text not a string",
                with("text", json!(5)),
                "paste_bad_argument",
            ),
            ("empty", with("text", json!("")), "paste_bad_argument"),
            (
                "only controls",
                with("text", json!("\u{0}\u{1b}")),
                "paste_bad_argument",
            ),
            ("too big", with("text", json!(big)), "paste_bad_argument"),
            ("no element", without("elementId"), "paste_bad_argument"),
            ("no slide", without("slideIndex"), "paste_bad_argument"),
            ("no offset", without("offset"), "paste_bad_argument"),
            (
                "negative offset",
                with("offset", json!(-1)),
                "paste_bad_argument",
            ),
            (
                "fractional offset",
                with("offset", json!(1.5)),
                "paste_bad_argument",
            ),
            (
                "string end",
                with("endOffset", json!("2")),
                "paste_bad_argument",
            ),
            (
                "row without col",
                with("row", json!(0)),
                "paste_bad_argument",
            ),
            (
                "offset past end",
                with("offset", json!(17)),
                "paste_bad_range",
            ),
            (
                "end past end",
                with("endOffset", json!(17)),
                "paste_bad_range",
            ),
            (
                "unknown element",
                with("elementId", json!("nope")),
                "paste_bad_target",
            ),
            (
                "unknown slide",
                with("slideIndex", json!(7)),
                "paste_bad_target",
            ),
            (
                "cell of a text shape",
                {
                    let mut a = ok.clone();
                    a["row"] = json!(0);
                    a["col"] = json!(0);
                    a
                },
                "paste_bad_target",
            ),
            (
                "table without a cell",
                with("elementId", json!(table)),
                "paste_bad_target",
            ),
            (
                "cell out of range",
                json!({ "slideIndex": 0, "elementId": table, "row": 0, "col": 9, "offset": 0, "text": "x" }),
                "paste_bad_range",
            ),
            (
                "cell offset past end",
                json!({ "slideIndex": 0, "elementId": table, "row": 0, "col": 0, "offset": 3, "text": "x" }),
                "paste_bad_range",
            ),
        ];
        for (what, args, code) in cases {
            let err = ed.dispatch_command("pasteText", &args).expect_err(what);
            assert_eq!(err.kind(), code, "{what}: {err}");
            assert_eq!(
                ed.session.history.done().len(),
                before,
                "{what} left a history step"
            );
            assert_eq!(
                slide_xml(&ed, &bytes),
                xml_before,
                "{what} changed the slide"
            );
        }
    }
}

#[cfg(test)]
mod line_save_tests {
    use super::*;
    use crate::edit::host::{GeometryPatch, NewShape, PptxHost};

    const LINES_DECK: &[u8] =
        include_bytes!("../../../../../fixtures/real/pptx/python-pptx-test_slides.pptx");

    fn slide_part(bytes: &[u8], path: &str) -> String {
        let mut pkg = Package::open(bytes).expect("package");
        pkg.text(path)
            .expect("read")
            .expect("slide part")
            .to_owned()
    }

    fn connectors(xml: &str) -> Vec<&str> {
        xml.match_indices("<p:cxnSp>")
            .map(|(at, _)| {
                let end = xml[at..].find("</p:cxnSp>").expect("cxnSp end");
                &xml[at..at + end + "</p:cxnSp>".len()]
            })
            .collect()
    }

    #[test]
    fn catches_untouched_deck_line_rewritten_when_a_neighbour_is_edited() {
        // Catches: saving a slide re-deriving a connector's xfrm (rot, flipH, flipV) from the editor model, so a
        // line nobody touched changes bytes (or loses its flip) when another shape on the slide is moved.
        // Slide 1 of this deck ends in a horizontal straightConnector1 (cy = 0) at the top level.
        let mut host = PptxHost::open(LINES_DECK).expect("open");
        let path = host.slides[0].path.clone();
        let before = slide_part(LINES_DECK, &path);
        let originals = connectors(&before);
        assert_eq!(originals.len(), 1, "fixture lost its connector");
        let neighbour = host.slides[0]
            .elements
            .iter()
            .find(|el| el.type_ == "shape" || el.type_ == "text")
            .expect("a neighbouring shape")
            .id
            .clone();
        host.patch_geometry(
            0,
            Some(&neighbour),
            None,
            GeometryPatch {
                x: Some(40.0),
                ..GeometryPatch::default()
            },
        )
        .expect("move neighbour");
        let saved = save_pptx(&host, LINES_DECK).expect("save");
        let after = slide_part(&saved, &path);
        assert_ne!(after, before, "the neighbour's move was not saved");
        assert_eq!(
            connectors(&after),
            originals,
            "the untouched line changed on save"
        );
    }

    #[test]
    fn catches_line_flips_dropped_or_stuck_on_save() {
        // Catches: an end-point drag that turns a line onto the other diagonal saving the new frame without its
        // flips (the line reopens on the old diagonal), and a flip that can never be switched back off.
        let mut host = PptxHost::open(LINES_DECK).expect("open");
        let path = host.slides[0].path.clone();
        host.add_shape(
            0,
            NewShape {
                shape_type: "line",
                x: 100.0,
                y: 60.0,
                width: 200.0,
                height: 0.0,
                id: Some("drawn-line"),
                flip_horizontal: true,
                flip_vertical: false,
                head_end: None,
                tail_end: None,
                office_style: false,
            },
        )
        .expect("add line");
        let saved = save_pptx(&host, LINES_DECK).expect("save");
        let xml = slide_part(&saved, &path);
        let drawn = connectors(&xml)
            .into_iter()
            .find(|sp| sp.contains("prst=\"line\""))
            .expect("the drawn line");
        assert!(drawn.contains("flipH=\"1\""), "{drawn}");
        assert!(!drawn.contains("flipV"), "{drawn}");
        let fill_at = drawn.find("<a:noFill/>").expect("a line has no fill");
        assert!(
            fill_at < drawn.find("<a:ln").expect("an outline"),
            "{drawn}"
        );
        assert!(drawn.contains("w=\"12700\""), "{drawn}");
        let reopened = PptxHost::open(&saved).expect("reopen");
        let line = reopened.slides[0]
            .elements
            .iter()
            .find(|el| el.shape_type.as_deref() == Some("line"))
            .expect("line");
        assert!(line.flip_horizontal && !line.flip_vertical);
        // Turn it onto the other diagonal and then upright again: the flips follow each save.
        host.patch_geometry(
            0,
            Some("drawn-line"),
            None,
            GeometryPatch {
                height: Some(80.0),
                flip_horizontal: Some(false),
                flip_vertical: Some(true),
                ..GeometryPatch::default()
            },
        )
        .expect("turn");
        let xml = slide_part(&save_pptx(&host, LINES_DECK).expect("save"), &path);
        let turned = connectors(&xml)
            .into_iter()
            .find(|sp| sp.contains("prst=\"line\""))
            .expect("the turned line");
        assert!(
            turned.contains("flipV=\"1\"") && !turned.contains("flipH"),
            "{turned}"
        );
    }
}
