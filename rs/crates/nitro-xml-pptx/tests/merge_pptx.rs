// SPDX-License-Identifier: MIT
// Catches: a PowerPoint three-way merge (#698) that loses either side's edit, lets an edit land on
// the wrong slide or shape after the other side added or removed slides, gives two new shapes or
// slides the same id, breaks a carried picture, or drops anything silently.

use nitro_xml_opc::merge_xml::{attr_spans, scan};
use nitro_xml_opc::opc::{relationships_part_for, resolve_part_path, Package, RelMode};
use nitro_xml_opc::write::{PackageWriter, PartWrite};
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::merge3::{merge3, MergeOptions, Prefer};
use serde_json::{json, Value};

fn fixture(rel: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures")
            .join(rel),
    )
    .unwrap()
}

fn deck() -> Vec<u8> {
    fixture("generated/pptx/slides_10.pptx")
}

/// Apply editor commands to `bytes` and save, as an app or agent would (`goto` selects a slide).
fn edit(bytes: &[u8], cmds: &[(&str, Value)]) -> Vec<u8> {
    let mut ed = PptxEditor::open(bytes).unwrap();
    for (cmd, args) in cmds {
        if *cmd == "goto" {
            ed.set_slide(args.as_u64().unwrap() as u32).unwrap();
            continue;
        }
        ed.dispatch_command(cmd, args)
            .unwrap_or_else(|e| panic!("{cmd} {args}: {e:?}"));
    }
    ed.save().unwrap()
}

fn merge(base: &[u8], mine: &[u8], theirs: &[u8], prefer: Prefer) -> (Vec<u8>, Value) {
    let out = merge3(base, mine, theirs, &MergeOptions { prefer }).unwrap();
    (out.bytes, out.report)
}

fn part_text(bytes: &[u8], part: &str) -> String {
    Package::open(bytes)
        .unwrap()
        .text(part)
        .unwrap()
        .unwrap_or_default()
        .to_owned()
}

/// Slide part names in presentation order.
fn slide_parts(bytes: &[u8]) -> Vec<String> {
    let mut pkg = Package::open(bytes).unwrap();
    let pres = "ppt/presentation.xml";
    let xml = pkg.text(pres).unwrap().unwrap().to_owned();
    let rels = pkg.rels(pres).unwrap().clone();
    let mut out = Vec::new();
    let mut rest = xml.as_str();
    while let Some(at) = rest.find("<p:sldId ") {
        let tag = &rest[at..at + rest[at..].find('>').unwrap()];
        let rid = tag
            .split("r:id=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        out.push(pkg.target(pres, &rels[rid]).unwrap());
        rest = &rest[at + 1..];
    }
    out
}

/// Slide ids in presentation order.
fn slide_ids(bytes: &[u8]) -> Vec<String> {
    let xml = part_text(bytes, "ppt/presentation.xml");
    xml.split("<p:sldId id=\"")
        .skip(1)
        .map(|s| s.split('"').next().unwrap().to_owned())
        .collect()
}

/// Each slide's text (every `a:t`, joined by `|`), in presentation order.
fn texts(bytes: &[u8]) -> Vec<String> {
    slide_parts(bytes)
        .iter()
        .map(|p| {
            let xml = part_text(bytes, p);
            xml.split("<a:t>")
                .skip(1)
                .map(|s| s.split("</a:t>").next().unwrap().to_owned())
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect()
}

/// Shape ids (`p:cNvPr/@id`) on a slide part.
fn shape_ids(bytes: &[u8], part: &str) -> Vec<String> {
    part_text(bytes, part)
        .split("<p:cNvPr id=\"")
        .skip(1)
        .map(|s| s.split('"').next().unwrap().to_owned())
        .collect()
}

fn set_text(slide: u32, text: &str) -> (&'static str, Value) {
    (
        "setShapeText",
        json!({"slideIndex": slide, "elementIndex": 0, "text": text}),
    )
}

fn add_box(slide: u32, x: f64) -> (&'static str, Value) {
    (
        "addShape",
        json!({"slideIndex": slide, "shapeType": "rect", "x": x, "y": 50.0, "width": 80.0, "height": 40.0}),
    )
}

/// The merged deck opens in the editor, and nothing in it would make PowerPoint repair it.
fn opens(bytes: &[u8]) {
    PptxEditor::open(bytes).expect("merged deck should open");
    if let Err(why) = check(bytes) {
        panic!("{why}");
    }
}

/// `(attribute name, value)` pairs of every element of a part, with its local name.
fn elements(xml: &str) -> Vec<(String, Vec<(String, String)>)> {
    scan(xml)
        .unwrap()
        .into_iter()
        .map(|t| {
            let attrs = attr_spans(&xml[t.start..t.open_end])
                .into_iter()
                .map(|(n, v, _)| (n, v))
                .collect();
            (t.qname.rsplit(':').next().unwrap().to_owned(), attrs)
        })
        .collect()
}

/// What PowerPoint repairs a deck for: relationships to missing parts, ids in the markup with no
/// relationship, parts with no content type or that nothing leads to, two slides, layouts or
/// shapes with one id, and sections that do not list the slides.
fn check(bytes: &[u8]) -> Result<(), String> {
    let pkg = Package::open(bytes).unwrap();
    let names: Vec<String> = pkg.part_names().map(str::to_owned).collect();
    let mut lead: std::collections::HashSet<String> = Default::default();
    let mut page_ids: Vec<String> = Vec::new();
    for name in &names {
        if name.ends_with(".rels") || name == "[Content_Types].xml" {
            continue;
        }
        if pkg.content_type(name).is_none() {
            return Err(format!("{name} has no content type"));
        }
        let raw = part_text(bytes, &relationships_part_for(name));
        let mut rels = std::collections::HashSet::new();
        for (local, attrs) in raw
            .contains("<Relationship")
            .then(|| elements(&raw))
            .into_iter()
            .flatten()
        {
            if local != "Relationship" {
                continue;
            }
            let get = |k: &str| attrs.iter().find(|a| a.0 == k).map(|a| a.1.clone());
            rels.insert(get("Id").unwrap());
            if get("TargetMode").as_deref() != Some("External") {
                let to = resolve_part_path(name, &get("Target").unwrap());
                let Some(to) = pkg.actual(&to).map(str::to_owned) else {
                    return Err(format!("{name} points at {to}, which is missing"));
                };
                lead.insert(to);
            }
        }
        if !name.ends_with(".xml") || !name.starts_with("ppt/") {
            continue;
        }
        let xml = part_text(bytes, name);
        let mut shapes = std::collections::HashSet::new();
        for (local, attrs) in elements(&xml) {
            for (n, v) in &attrs {
                if n.starts_with("r:") && !v.is_empty() && !rels.contains(v) {
                    return Err(format!("{name}: {local} {n}={v} has no relationship"));
                }
                let page = name.contains("/slide") || name.contains("/notes");
                if page && local == "cNvPr" && n == "id" && !shapes.insert(v.clone()) {
                    return Err(format!("{name}: two shapes with id {v}"));
                }
                if n == "id" && matches!(local.as_str(), "sldLayoutId" | "sldMasterId") {
                    page_ids.push(v.clone());
                }
            }
        }
    }
    let count = page_ids.len();
    page_ids.sort();
    page_ids.dedup();
    if page_ids.len() != count {
        return Err("two layouts or masters share an id".into());
    }
    if let Some(n) = names.iter().find(|n| {
        n.starts_with("ppt/")
            && !n.ends_with(".rels")
            && *n != "ppt/presentation.xml"
            && !lead.contains(*n)
    }) {
        return Err(format!("nothing leads to {n}"));
    }
    let pres = part_text(bytes, "ppt/presentation.xml");
    if let Some(at) = pres.find("sectionLst") {
        let mut listed: Vec<String> = pres[at..]
            .split(":sldId id=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap().to_owned())
            .collect();
        let mut slides = slide_ids(bytes);
        listed.sort();
        slides.sort();
        if listed != slides {
            return Err(format!("sections list {listed:?}, slides are {slides:?}"));
        }
    }
    Ok(())
}

#[test]
fn edits_to_different_slides_both_survive() {
    // Catches: an edit on one slide lost because the other side edited another slide.
    let base = deck();
    let mine = edit(&base, &[set_text(1, "Agent title")]);
    let theirs = edit(&base, &[set_text(6, "Colleague title")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let t = texts(&bytes);
    assert_eq!(t[1], "Agent title", "{t:?}");
    assert_eq!(t[6], "Colleague title", "{t:?}");
    assert_eq!(t[0], "Slide 1");
    assert_eq!(report["applied"]["shapesChanged"], 1, "{report}");
    assert_eq!(report["conflictCount"], 0, "{report}");
    assert!(
        report["unmerged"].as_array().unwrap().is_empty(),
        "{report}"
    );
    opens(&bytes);
}

#[test]
fn same_shape_changed_on_both_sides_is_a_conflict_the_stored_copy_wins() {
    // Catches: one side's text silently replacing the other's on the same shape, or `prefer`
    // being ignored.
    let base = deck();
    let mine = edit(&base, &[set_text(2, "Mine")]);
    let theirs = edit(&base, &[set_text(2, "Theirs")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(texts(&bytes)[2], "Theirs");
    let c = &report["conflicts"][0];
    assert_eq!(c["kind"], "shapeChangedBothSides", "{report}");
    assert_eq!(c["mine"], "Mine");
    assert_eq!(c["theirs"], "Theirs");
    assert_eq!(c["kept"], "theirs");
    let (bytes, _) = merge(&base, &mine, &theirs, Prefer::Mine);
    assert_eq!(texts(&bytes)[2], "Mine");
}

#[test]
fn shapes_added_to_one_slide_on_both_sides_keep_distinct_ids() {
    // Catches: two new shapes that both took the next free id, so PowerPoint repairs the file or
    // an edit addressed by id lands on the wrong shape.
    let base = deck();
    let mine = edit(&base, &[add_box(3, 10.0)]);
    let theirs = edit(&base, &[add_box(3, 300.0)]);
    let part = slide_parts(&base)[3].clone();
    assert_eq!(
        shape_ids(&mine, &part),
        shape_ids(&theirs, &part),
        "the test needs both sides to pick the same id"
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let ids = shape_ids(&bytes, &part);
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(ids.len(), unique.len(), "duplicate shape ids: {ids:?}");
    assert_eq!(ids.len(), shape_ids(&base, &part).len() + 2, "{ids:?}");
    assert_eq!(report["applied"]["shapesInserted"], 1, "{report}");
    opens(&bytes);
}

#[test]
fn slides_added_on_both_sides_both_arrive_in_place() {
    // Catches: a slide added here dropped, put at the end instead of after its neighbour, or
    // sharing a slide id or part name with the other side's new slide.
    let base = deck();
    let mine = edit(
        &base,
        &[
            ("goto", json!(1)),
            ("insert.slide", json!({})),
            add_box(2, 20.0),
        ],
    );
    let theirs = edit(&base, &[("goto", json!(9)), ("insert.slide", json!({}))]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let ids = slide_ids(&bytes);
    assert_eq!(ids.len(), 12, "{ids:?}");
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 12, "duplicate slide ids: {ids:?}");
    let parts = slide_parts(&bytes);
    let mut up = parts.clone();
    up.sort();
    up.dedup();
    assert_eq!(up.len(), 12, "two slides share a part: {parts:?}");
    let t = texts(&bytes);
    assert_eq!(t[1], "Slide 2", "{t:?}");
    assert_eq!(
        t[3], "Slide 3",
        "mine's slide should sit after slide 2: {t:?}"
    );
    // Mine's new slide has its box.
    let mine_part = &parts[2];
    assert!(
        part_text(&bytes, mine_part).contains("prst=\"rect\""),
        "{mine_part}"
    );
    assert_eq!(report["applied"]["slidesInserted"], 1, "{report}");
    opens(&bytes);
}

#[test]
fn slide_deleted_here_goes_unless_the_other_side_changed_it() {
    // Catches: a slide deleted here coming back, its relationship or part left dangling, or a
    // deletion here wiping out the other side's edit without a conflict.
    let base = deck();
    let mine = edit(
        &base,
        &[
            ("goto", json!(8)),
            ("home.delete-slide", json!({})),
            ("goto", json!(4)),
            ("home.delete-slide", json!({})),
        ],
    );
    let theirs = edit(&base, &[set_text(4, "Changed there")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let t = texts(&bytes);
    assert_eq!(t.len(), 9, "{t:?}");
    assert!(!t.contains(&"Slide 9".to_owned()), "{t:?}");
    assert!(t.contains(&"Changed there".to_owned()), "{t:?}");
    assert_eq!(report["applied"]["slidesDeleted"], 1, "{report}");
    assert_eq!(
        report["conflicts"][0]["kind"], "slideDeletedHereChangedThere",
        "{report}"
    );
    let rels = part_text(&bytes, &relationships_part_for("ppt/presentation.xml"));
    assert!(!rels.contains("slides/slide9.xml"), "{rels}");
    opens(&bytes);
    let (bytes, _) = merge(&base, &mine, &theirs, Prefer::Mine);
    assert_eq!(texts(&bytes).len(), 8);
}

#[test]
fn slide_order_changed_here_is_followed_when_the_other_side_kept_it() {
    // Catches: a reorder here lost, or the other side's new slide shuffled away from its place.
    let base = deck();
    let mine = edit(
        &base,
        &[("insert.move-slide-to", json!({"from": 0, "to": 3}))],
    );
    let theirs = edit(
        &base,
        &[
            set_text(7, "Edited there"),
            ("goto", json!(4)),
            ("insert.slide", json!({})),
        ],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let t = texts(&bytes);
    let pos = |s: &str| t.iter().position(|x| x == s).unwrap();
    assert!(pos("Slide 1") > pos("Slide 4"), "{t:?}");
    assert!(pos("Slide 1") < pos("Slide 5"), "{t:?}");
    assert!(t.contains(&"Edited there".to_owned()), "{t:?}");
    assert_eq!(t.len(), 11);
    assert!(
        report["applied"]["slidesMoved"].as_u64().unwrap() > 0,
        "{report}"
    );
    opens(&bytes);
}

#[test]
fn a_picture_added_here_arrives_with_its_image() {
    // Catches: a carried picture whose relationship id points at nothing (or at the other side's
    // picture) in the stored copy.
    let base = deck();
    let png = {
        // 1x1 PNG.
        let b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        decode_b64(b64)
    };
    let slide = slide_parts(&base)[5].clone();
    let rels_part = relationships_part_for(&slide);
    let mine = {
        let xml = part_text(&base, &slide).replace(
            "</p:spTree>",
            r#"<p:pic><p:nvPicPr><p:cNvPr id="9" name="Logo"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId2"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="100"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:spTree>"#,
        );
        let rels = part_text(&base, &rels_part).replace(
            "</Relationships>",
            r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/image1.png"/></Relationships>"#,
        );
        let mut w = PackageWriter::open(&base).unwrap();
        w.replace(&slide, xml.into_bytes());
        w.replace(&rels_part, rels.into_bytes());
        w.add(
            "ppt/media/image1.png",
            PartWrite::bytes(png.clone()).with_content_type("image/png"),
        );
        w.finish().unwrap()
    };
    // Theirs added a hyperlink-free shape with a relationship of its own at rId2.
    let theirs = {
        let rels = part_text(&base, &rels_part).replace(
            "</Relationships>",
            r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/" TargetMode="External"/></Relationships>"#,
        );
        let xml = part_text(&base, &slide).replace("Slide 6", "Slide 6 there");
        let mut w = PackageWriter::open(&base).unwrap();
        w.replace(&slide, xml.into_bytes());
        w.replace(&rels_part, rels.into_bytes());
        w.finish().unwrap()
    };
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let xml = part_text(&bytes, &slide);
    assert!(xml.contains("Slide 6 there"), "{xml}");
    let embed = xml
        .split("r:embed=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .expect("picture carried")
        .to_owned();
    assert_ne!(embed, "rId2", "theirs took rId2 for a link");
    let mut pkg = Package::open(&bytes).unwrap();
    let rel = pkg.rels(&slide).unwrap()[&embed].clone();
    let target = pkg.target(&slide, &rel).unwrap();
    assert_eq!(pkg.read(&target).unwrap().unwrap(), png);
    assert_eq!(report["applied"]["media"], 1, "{report}");
    opens(&bytes);
}

#[test]
fn notes_edited_here_are_carried() {
    // Catches: speaker notes typed here lost because the other side saved the deck first.
    let base = fixture("generated/pptx/painter_notes_print.pptx");
    let mine = edit(
        &base,
        &[(
            "setNotesText",
            json!({"slideIndex": 0, "text": "Say hello"}),
        )],
    );
    let theirs = edit(&base, &[set_text(0, "Edited there")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let notes: Vec<String> = Package::open(&bytes)
        .unwrap()
        .part_names()
        .filter(|n| n.contains("notesSlide") && !n.ends_with(".rels"))
        .map(str::to_owned)
        .collect();
    assert!(
        notes
            .iter()
            .any(|n| part_text(&bytes, n).contains("Say hello")),
        "{report}"
    );
    assert!(texts(&bytes)[0].contains("Edited there"));
    opens(&bytes);
}

#[test]
fn unchanged_side_returns_the_other_copy_byte_for_byte() {
    // Catches: a merge that rewrites a deck when only one side changed it.
    let base = deck();
    let mine = edit(&base, &[set_text(1, "Only here")]);
    let (bytes, report) = merge(&base, &mine, &base, Prefer::Theirs);
    assert_eq!(bytes, mine);
    assert_eq!(report["result"], "mine");
    let (bytes, report) = merge(&base, &base, &mine, Prefer::Theirs);
    assert_eq!(bytes, mine);
    assert_eq!(report["result"], "theirs");
}

#[test]
fn corpus_merge_keeps_both_sides_on_real_decks() {
    // Catches: the merge failing, dropping one side's text, or producing a deck that does not
    // open, on decks saved by PowerPoint and other tools.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/real/pptx");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".pptx"))
        .collect();
    names.sort();
    let mut exercised = Vec::new();
    for name in names {
        let base = std::fs::read(dir.join(&name)).unwrap();
        let Ok(mut ed) = PptxEditor::open(&base) else {
            continue;
        };
        if ed.session.host.slides.is_empty() {
            continue;
        }
        // Mine: add a box on the first slide, as an agent would.
        if ed
            .dispatch_command(add_box(0, 5.0).0, &add_box(0, 5.0).1)
            .is_err()
        {
            continue;
        }
        let Ok(mine) = ed.save() else { continue };
        // Theirs: change the last text run of the last slide, as PowerPoint would save it.
        let parts = slide_parts(&base);
        let Some((last, xml, at)) = parts.iter().rev().find_map(|p| {
            let xml = part_text(&base, p);
            let at = xml.rfind("</a:t>")?;
            Some((p.clone(), xml, at))
        }) else {
            continue;
        };
        let theirs_xml = format!("{}THEIRS{}", &xml[..at], &xml[at..]);
        let theirs = {
            let mut w = PackageWriter::open(&base).unwrap();
            w.replace(&last, theirs_xml.into_bytes());
            w.finish().unwrap()
        };
        let out = merge3(&base, &mine, &theirs, &MergeOptions::default())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let merged = out.bytes;
        assert!(
            part_text(&merged, &last).contains("THEIRS"),
            "{name}: theirs lost"
        );
        let first = &parts[0];
        let added = out.report["applied"]["shapesInserted"]
            .as_u64()
            .unwrap_or(0);
        let reported = out.report["unmerged"]
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["what"] == "shape" || u["what"] == "slide");
        assert!(
            added >= 1 || reported,
            "{name}: mine's shape neither carried nor reported: {}",
            out.report
        );
        // (An editor save can also replace a shape, which the merge carries as delete and add.)
        if added >= 1 && out.report["applied"]["shapesDeleted"] == 0 {
            assert!(
                part_text(&merged, first).matches("<p:sp>").count()
                    + part_text(&merged, first).matches("<p:sp ").count()
                    > part_text(&base, first).matches("<p:sp>").count()
                        + part_text(&base, first).matches("<p:sp ").count(),
                "{name}: shape count did not grow: {}",
                out.report
            );
        }
        PptxEditor::open(&merged).unwrap_or_else(|e| panic!("{name}: merged deck: {e}"));
        exercised.push(name);
    }
    assert!(
        exercised.len() >= 12,
        "too few decks exercised: {exercised:?}"
    );
}

fn decode_b64(s: &str) -> Vec<u8> {
    let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0;
    for c in s.bytes().filter(|c| *c != b'=') {
        let v = table.iter().position(|t| *t == c).unwrap() as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    out
}

// ---------------------------------------------------------------- layouts, masters, order, settings

/// Rewrite parts of a package with plain string edits, as PowerPoint or another tool saving it.
fn rewrite(bytes: &[u8], parts: &[&str], f: &dyn Fn(&str, String) -> String) -> Vec<u8> {
    let mut w = PackageWriter::open(bytes).unwrap();
    for part in parts {
        w.replace(part, f(part, part_text(bytes, part)).into_bytes());
    }
    w.finish().unwrap()
}

/// What PowerPoint does to a deck it saves: every relationship gets a new id, and slides, layouts,
/// charts, notes and pictures new part names.
fn powerpoint_save(bytes: &[u8]) -> Vec<u8> {
    let mut pkg = Package::open(bytes).unwrap();
    let names: Vec<String> = pkg
        .part_names()
        .filter(|n| *n != "[Content_Types].xml" && !n.ends_with(".rels"))
        .map(str::to_owned)
        .collect();
    let rename = |n: &str| -> String {
        let moves = [
            "ppt/slides/",
            "ppt/slideLayouts/",
            "ppt/charts/",
            "ppt/notesSlides/",
            "ppt/media/",
        ];
        if !moves.iter().any(|d| n.starts_with(d)) {
            return n.to_owned();
        }
        let (stem, ext) = n.rsplit_once('.').unwrap();
        let root = stem.trim_end_matches(|c: char| c.is_ascii_digit());
        let k: u32 = stem[root.len()..].parse().unwrap_or(0);
        format!("{root}{}.{ext}", k + 400)
    };
    let mut w = PackageWriter::open(bytes).unwrap();
    for n in &names {
        let to = rename(n);
        let mut data = pkg.read(n).unwrap().unwrap();
        let rels = pkg.rels(n).unwrap().clone();
        if n.ends_with(".xml") && !rels.is_empty() {
            let mut x = String::from_utf8(data).unwrap();
            for id in rels.keys() {
                x = x.replace(&format!("\"{id}\""), &format!("\"pp{id}\""));
            }
            data = x.into_bytes();
        }
        let ct = pkg.content_type(n).unwrap().to_owned();
        if to != *n {
            w.remove(n);
            w.remove(&relationships_part_for(n));
            w.content_types_mut().overrides.remove(&format!("/{n}"));
        }
        let mut part = PartWrite::bytes(data);
        if n.ends_with(".xml") {
            part = part.with_content_type(ct);
        }
        w.add(to.clone(), part);
        if !rels.is_empty() {
            let mut x = String::from("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
            for r in rels.values() {
                let (target, mode) = match r.mode {
                    RelMode::External => {
                        (r.target.replace('&', "&amp;"), " TargetMode=\"External\"")
                    }
                    RelMode::Internal => (format!("/{}", rename(&pkg.target(n, r).unwrap())), ""),
                };
                x.push_str(&format!(
                    "<Relationship Id=\"pp{}\" Type=\"{}\" Target=\"{target}\"{mode}/>",
                    r.id, r.type_
                ));
            }
            x.push_str("</Relationships>");
            w.add(
                relationships_part_for(&to),
                PartWrite::bytes(x.into_bytes()),
            );
        }
    }
    let out = w.finish().unwrap();
    opens(&out);
    out
}

fn no_loss(report: &Value) {
    assert_eq!(report["conflictCount"], 0, "{report}");
    assert_eq!(report["unmerged"], json!([]), "{report}");
}

const SLIDES: &str = "real/pptx/python-pptx-test_slides.pptx";
const LAYOUT2: &str = "ppt/slideLayouts/slideLayout2.xml";
const MASTER: &str = "ppt/slideMasters/slideMaster1.xml";
const MASTER_RELS: &str = "ppt/slideMasters/_rels/slideMaster1.xml.rels";

/// The span of the `n`th top-level shape of a page.
fn shape_span(xml: &str, n: usize) -> (usize, usize) {
    let tags = scan(xml).unwrap();
    let tree = tags.iter().position(|t| t.qname == "p:spTree").unwrap();
    let t = tags
        .iter()
        .filter(|t| {
            t.parent == Some(tree)
                && matches!(t.qname.as_str(), "p:sp" | "p:pic" | "p:graphicFrame")
        })
        .nth(n)
        .unwrap();
    (t.start, t.end)
}

fn add_shape_xml(xml: &str, id: u32, name: &str) -> String {
    xml.replacen(
        "</p:spTree>",
        &format!("<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/></p:sp></p:spTree>"),
        1,
    )
}

const BG: &str = "<p:bg><p:bgPr><a:solidFill><a:srgbClr val=\"C00000\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>";

#[test]
fn a_layout_changed_on_each_side_keeps_both_changes() {
    // Catches: a layout redesigned here lost because the other side saved first, or written over
    // the other side's change to the same layout, or put on another layout because PowerPoint
    // renumbered the files.
    let base = fixture(SLIDES);
    let mine = rewrite(&base, &[LAYOUT2, MASTER], &|p, x| {
        let x = add_shape_xml(&x, 900, "Mine box");
        if p == LAYOUT2 {
            x.replacen("<p:spTree>", &format!("{BG}<p:spTree>"), 1)
        } else {
            // The master's title text gets larger.
            let at = x.find("<p:titleStyle>").unwrap();
            let sz = at + x[at..].find("sz=\"").unwrap() + 4;
            let end = sz + x[sz..].find('"').unwrap();
            format!("{}6600{}", &x[..sz], &x[end..])
        }
    });
    let theirs = powerpoint_save(&rewrite(&base, &[LAYOUT2, MASTER], &|p, x| {
        let x = add_shape_xml(&x, 900, "Their box");
        if p == LAYOUT2 {
            let (a, b) = shape_span(&x, 0);
            format!("{}{}", &x[..a], &x[b..])
        } else {
            x
        }
    }));
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    no_loss(&report);
    assert_eq!(report["applied"]["layoutsChanged"], 1, "{report}");
    assert_eq!(report["applied"]["mastersChanged"], 1, "{report}");
    let l = part_text(&bytes, "ppt/slideLayouts/slideLayout402.xml");
    assert!(
        l.contains("Mine box") && l.contains("Their box") && l.contains(BG),
        "{l}"
    );
    assert_eq!(
        l.matches("<p:sp>").count(),
        part_text(&base, LAYOUT2).matches("<p:sp>").count() + 1
    );
    let m = part_text(&bytes, MASTER);
    assert!(
        m.contains("Mine box") && m.contains("Their box") && m.contains("sz=\"6600\""),
        "{m}"
    );
    opens(&bytes);
}

/// Add a layout named `name` after the first one, copied from layout 2, as Slide Master > Insert
/// Layout would, and put the first slide on it when asked.
fn with_layout(bytes: &[u8], name: &str, use_it: bool) -> Vec<u8> {
    let part = "ppt/slideLayouts/slideLayout12.xml";
    let xml = add_shape_xml(&part_text(bytes, LAYOUT2), 900, &format!("{name} box"));
    let at = xml.find("<p:cSld name=\"").unwrap() + 14;
    let end = at + xml[at..].find('"').unwrap();
    let xml = format!("{}{name}{}", &xml[..at], &xml[end..]);
    let slide = slide_parts(bytes)[0].clone();
    let slide_rels = relationships_part_for(&slide);
    let mut w = PackageWriter::open(bytes).unwrap();
    w.add_text(
        part,
        xml,
        Some("application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"),
    );
    w.replace(
        &relationships_part_for(part),
        part_text(bytes, &relationships_part_for(LAYOUT2)).into_bytes(),
    );
    w.replace(
        MASTER_RELS,
        part_text(bytes, MASTER_RELS)
            .replace("</Relationships>", "<Relationship Id=\"rId70\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout12.xml\"/></Relationships>")
            .into_bytes(),
    );
    let m = part_text(bytes, MASTER);
    let first = m.find("<p:sldLayoutId ").unwrap();
    let after = first + m[first..].find("/>").unwrap() + 2;
    w.replace(
        MASTER,
        format!(
            "{}<p:sldLayoutId id=\"2147483660\" r:id=\"rId70\"/>{}",
            &m[..after],
            &m[after..]
        )
        .into_bytes(),
    );
    if use_it {
        let r = part_text(bytes, &slide_rels);
        let at = r.find("slideLayouts/slideLayout").unwrap();
        let end = at + r[at..].find(".xml").unwrap();
        w.replace(
            &slide_rels,
            format!("{}slideLayouts/slideLayout12{}", &r[..at], &r[end..]).into_bytes(),
        );
    }
    let out = w.finish().unwrap();
    opens(&out);
    out
}

/// Names of the first master's layouts, in order.
fn layout_names(bytes: &[u8]) -> Vec<String> {
    let mut pkg = Package::open(bytes).unwrap();
    let rels = pkg.rels(MASTER).unwrap().clone();
    let m = part_text(bytes, MASTER);
    elements(&m)
        .into_iter()
        .filter(|(l, _)| l == "sldLayoutId")
        .map(|(_, a)| {
            let rid = &a.iter().find(|a| a.0 == "r:id").unwrap().1;
            let part = pkg.target(MASTER, &rels[rid]).unwrap();
            let x = part_text(bytes, &part);
            let at = x.find("<p:cSld name=\"").unwrap() + 14;
            x[at..at + x[at..].find('"').unwrap()].to_owned()
        })
        .collect()
}

fn layout_of_slide(bytes: &[u8], n: usize) -> String {
    let slide = slide_parts(bytes)[n].clone();
    let mut pkg = Package::open(bytes).unwrap();
    let rels = pkg.rels(&slide).unwrap().clone();
    let r = rels
        .values()
        .find(|r| r.type_.ends_with("/slideLayout"))
        .unwrap();
    let part = pkg.target(&slide, r).unwrap();
    let x = part_text(bytes, &part);
    let at = x.find("<p:cSld name=\"").unwrap() + 14;
    x[at..at + x[at..].find('"').unwrap()].to_owned()
}

#[test]
fn layouts_added_on_both_sides_both_arrive_with_their_slides() {
    // Catches: a new layout refused (and the slide on it with it), or two new layouts sharing the
    // part name and id both sides picked, so a slide lands on the other side's layout.
    let base = fixture(SLIDES);
    let mine = with_layout(&base, "Mine", true);
    let theirs = with_layout(&base, "Theirs", false);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    no_loss(&report);
    assert_eq!(report["applied"]["layoutsInserted"], 1, "{report}");
    let names = layout_names(&bytes);
    assert_eq!(names.len(), layout_names(&base).len() + 2, "{names:?}");
    assert!(names.contains(&"Mine".into()) && names.contains(&"Theirs".into()));
    assert_eq!(
        names[1], "Mine",
        "after the layout it follows here: {names:?}"
    );
    assert_eq!(layout_of_slide(&bytes, 0), "Mine");
    opens(&bytes);

    // The same new layout on both sides is one layout.
    let (bytes, report) = merge(
        &base,
        &mine,
        &powerpoint_save(&with_layout(&base, "Mine", false)),
        Prefer::Theirs,
    );
    no_loss(&report);
    assert_eq!(layout_names(&bytes).len(), layout_names(&base).len() + 1);
    assert_eq!(layout_of_slide(&bytes, 0), "Mine");
    opens(&bytes);
}

#[test]
fn a_new_slide_on_a_new_layout_arrives() {
    // Catches: a slide added here refused because the stored copy lacks its layout.
    let base = fixture(SLIDES);
    let mine = edit(
        &with_layout(&base, "Mine", true),
        &[("goto", json!(0)), ("insert.duplicate-slide", json!({}))],
    );
    let theirs = edit(
        &base,
        &[
            ("goto", json!(0)),
            ("insert.slide", json!({})),
            ("goto", json!(0)),
            ("home.delete-slide", json!({})),
        ],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    let n = slide_parts(&bytes).len();
    assert_eq!(n, 2, "{report}");
    assert!(
        (0..n).any(|i| layout_of_slide(&bytes, i) == "Mine"),
        "{report}"
    );
    opens(&bytes);
}

#[test]
fn a_slide_put_on_another_layout_here_stays_on_it() {
    // Catches: Home > Layout undone by the merge without a word.
    let base = fixture(SLIDES);
    let from = layout_of_slide(&base, 0);
    let names = layout_names(&base);
    let pick = |not: &[&String]| names.iter().position(|n| !not.contains(&n)).unwrap();
    let a = pick(&[&from]);
    let b = pick(&[&from, &names[a]]);
    let mine = edit(
        &base,
        &[("goto", json!(0)), ("home.layout", json!({"layout": a}))],
    );
    let theirs = edit(&base, &[add_box(0, 300.0)]);
    assert_eq!(layout_of_slide(&mine, 0), names[a]);
    let (bytes, report) = merge(&base, &mine, &powerpoint_save(&theirs), Prefer::Theirs);
    assert_eq!(layout_of_slide(&bytes, 0), names[a], "{report}");
    assert_eq!(report["conflictCount"], 0, "{report}");
    opens(&bytes);

    let theirs = edit(
        &base,
        &[("goto", json!(0)), ("home.layout", json!({"layout": b}))],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(layout_of_slide(&bytes, 0), names[b], "{report}");
    let kinds: Vec<&Value> = report["conflicts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| &c["kind"])
        .collect();
    assert!(
        kinds.contains(&&json!("slideLayoutChangedBothSides")),
        "{report}"
    );
    let (bytes, _) = merge(&base, &mine, &theirs, Prefer::Mine);
    assert_eq!(layout_of_slide(&bytes, 0), names[a]);
    opens(&bytes);
}

fn without_layout(bytes: &[u8], n: usize) -> Vec<u8> {
    let m = part_text(bytes, MASTER);
    let at = m.match_indices("<p:sldLayoutId ").nth(n).unwrap().0;
    let end = at + m[at..].find("/>").unwrap() + 2;
    let rid = m[at..end]
        .split("r:id=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_owned();
    let mut pkg = Package::open(bytes).unwrap();
    let rel = pkg.rels(MASTER).unwrap()[&rid].clone();
    let part = pkg.target(MASTER, &rel).unwrap();
    let r = part_text(bytes, MASTER_RELS);
    let ra = r
        .match_indices("<Relationship ")
        .map(|x| x.0)
        .find(|&i| {
            r[i..]
                .split("/>")
                .next()
                .unwrap()
                .contains(&format!("Id=\"{rid}\""))
        })
        .unwrap();
    let rb = ra + r[ra..].find("/>").unwrap() + 2;
    let mut w = PackageWriter::open(bytes).unwrap();
    w.replace(MASTER, format!("{}{}", &m[..at], &m[end..]).into_bytes());
    w.replace(
        MASTER_RELS,
        format!("{}{}", &r[..ra], &r[rb..]).into_bytes(),
    );
    w.remove(&part);
    w.remove(&relationships_part_for(&part));
    w.content_types_mut().overrides.remove(&format!("/{part}"));
    w.finish().unwrap()
}

#[test]
fn a_layout_deleted_here_goes_unless_a_slide_there_uses_it() {
    // Catches: a deleted layout coming back, its file left in the deck, or a slide left without
    // its layout (PowerPoint repairs the deck).
    let base = fixture(SLIDES);
    let names = layout_names(&base);
    let mine = without_layout(&base, 5);
    let theirs = edit(&base, &[add_box(0, 300.0)]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    no_loss(&report);
    assert_eq!(report["applied"]["layoutsDeleted"], 1, "{report}");
    assert!(!layout_names(&bytes).contains(&names[5]));
    opens(&bytes);

    let theirs = edit(
        &base,
        &[("goto", json!(0)), ("home.layout", json!({"layout": 5}))],
    );
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(report["unmerged"][0]["reason"], "in use", "{report}");
    assert_eq!(layout_names(&bytes), names);
    opens(&bytes);

    // Deleted there while a slide here moved to it: it comes back with the slide.
    let (bytes, report) = merge(&base, &theirs, &mine, Prefer::Theirs);
    assert_eq!(layout_of_slide(&bytes, 0), names[5], "{report}");
    opens(&bytes);
}

#[test]
fn a_new_order_of_layouts_is_listed() {
    // Catches: layouts dragged to a new place in the master put back without a word.
    let base = fixture(SLIDES);
    let mine = rewrite(&base, &[MASTER], &|_, x| {
        let at = x.find("<p:sldLayoutId ").unwrap();
        let end = at + x[at..].find("/>").unwrap() + 2;
        let last = x.find("</p:sldLayoutIdLst>").unwrap();
        format!("{}{}{}{}", &x[..at], &x[end..last], &x[at..end], &x[last..])
    });
    let theirs = powerpoint_save(&edit(&base, &[add_box(0, 300.0)]));
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(
        report["unmerged"],
        json!([{"what": "master", "part": MASTER, "change": "layoutOrder"}]),
        "{report}"
    );
    assert_eq!(layout_names(&bytes), layout_names(&base));
    let (_, report) = merge(&base, &theirs, &mine, Prefer::Theirs);
    no_loss(&report);
}

#[test]
fn a_master_added_here_arrives_with_its_theme_and_layouts() {
    // Catches: slides pasted with their own design dropped, or their master's layouts sharing ids
    // with the stored copy's.
    let mine = fixture("real/pptx/poi-bug64693.pptx");
    let pres = part_text(&mine, "ppt/presentation.xml");
    let rels_name = relationships_part_for("ppt/presentation.xml");
    let at = pres.rfind("<p:sldMasterId ").unwrap();
    let end = at + pres[at..].find("/>").unwrap() + 2;
    let rid = pres[at..end]
        .split("r:id=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_owned();
    let mut pkg = Package::open(&mine).unwrap();
    let rel = pkg.rels("ppt/presentation.xml").unwrap()[&rid].clone();
    let master = pkg.target("ppt/presentation.xml", &rel).unwrap();
    // The deck before the master came in, with its files gone.
    let base = {
        let mut w = PackageWriter::open(&mine).unwrap();
        w.replace(
            "ppt/presentation.xml",
            format!("{}{}", &pres[..at], &pres[end..]).into_bytes(),
        );
        let r = part_text(&mine, &rels_name);
        let ra = r
            .match_indices("<Relationship ")
            .map(|x| x.0)
            .find(|&i| {
                r[i..]
                    .split("/>")
                    .next()
                    .unwrap()
                    .contains(&format!("Id=\"{rid}\""))
            })
            .unwrap();
        let rb = ra + r[ra..].find("/>").unwrap() + 2;
        w.replace(&rels_name, format!("{}{}", &r[..ra], &r[rb..]).into_bytes());
        let mut gone = vec![master.clone()];
        for r in pkg.rels(&master).unwrap().clone().values() {
            gone.push(pkg.target(&master, r).unwrap());
        }
        for g in gone {
            w.remove(&g);
            w.remove(&relationships_part_for(&g));
            w.content_types_mut().overrides.remove(&format!("/{g}"));
        }
        w.finish().unwrap()
    };
    opens(&base);
    let theirs = powerpoint_save(&edit(&base, &[add_box(0, 10.0)]));
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    no_loss(&report);
    assert_eq!(report["applied"]["mastersInserted"], 1, "{report}");
    let count = |b: &[u8]| {
        part_text(b, "ppt/presentation.xml")
            .matches("<p:sldMasterId ")
            .count()
    };
    assert_eq!(count(&bytes), count(&mine));
    let layouts = |b: &[u8]| {
        Package::open(b)
            .unwrap()
            .part_names()
            .filter(|n| n.starts_with("ppt/slideLayouts/slideLayout"))
            .count()
    };
    assert_eq!(layouts(&bytes), layouts(&mine));
    opens(&bytes);
}

/// Names of the shapes on a slide, back to front.
fn stack(bytes: &[u8], n: usize) -> Vec<String> {
    let x = part_text(bytes, &slide_parts(bytes)[n]);
    elements(&x)
        .into_iter()
        .filter(|(l, _)| l == "cNvPr")
        .filter_map(|(_, a)| a.into_iter().find(|a| a.0 == "name").map(|a| a.1))
        .filter(|n| n.len() == 1)
        .collect()
}

/// A slide with boxes A to E, back to front.
fn boxes() -> Vec<u8> {
    let base = deck();
    let part = slide_parts(&base)[0].clone();
    rewrite(&base, &[&part], &|_, x| {
        ["A", "B", "C", "D", "E"]
            .iter()
            .enumerate()
            .fold(x, |x, (i, n)| add_shape_xml(&x, 20 + i as u32, n))
    })
}

fn lift(bytes: &[u8], name: &str, to: Option<&str>) -> Vec<u8> {
    let part = slide_parts(bytes)[0].clone();
    rewrite(bytes, &[&part], &|_, x| {
        let span = |x: &str, n: &str| {
            let at = x.find(&format!("name=\"{n}\"")).unwrap();
            (
                x[..at].rfind("<p:sp>").unwrap(),
                at + x[at..].find("</p:sp>").unwrap() + 7,
            )
        };
        let (a, b) = span(&x, name);
        let s = x[a..b].to_owned();
        let rest = format!("{}{}", &x[..a], &x[b..]);
        let at = match to {
            Some(n) => span(&rest, n).0,
            None => rest.find("</p:spTree>").unwrap(),
        };
        format!("{}{s}{}", &rest[..at], &rest[at..])
    })
}

#[test]
fn shapes_brought_to_the_front_here_stay_there() {
    // Catches: Bring to Front undone by the merge, or the other side's order or new shapes
    // shuffled by it.
    let base = boxes();
    let mine = lift(&base, "A", None);
    let theirs = lift(&base, "D", Some("B"));
    let part = slide_parts(&base)[0].clone();
    let theirs = rewrite(&theirs, &[&part], &|_, x| add_shape_xml(&x, 30, "T"));
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    no_loss(&report);
    assert_eq!(stack(&bytes, 0), ["D", "B", "C", "E", "A", "T"], "{report}");
    assert_eq!(report["applied"]["shapesMoved"], 1, "{report}");
    opens(&bytes);

    // Both moved the same shape elsewhere.
    let theirs = lift(&base, "A", Some("D"));
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(stack(&bytes, 0), stack(&theirs, 0));
    assert_eq!(
        report["conflicts"][0]["kind"], "shapeOrderChangedBothSides",
        "{report}"
    );
    let (bytes, _) = merge(&base, &mine, &theirs, Prefer::Mine);
    assert_eq!(stack(&bytes, 0), stack(&mine, 0));
}

#[test]
fn a_shape_moved_here_and_typed_in_there_keeps_both() {
    // Catches: a colleague's new text lost, or the shape put back, because both touched one shape.
    let base = deck();
    let mine = edit(
        &base,
        &[(
            "patchShapeGeometry",
            json!({"slideIndex": 2, "elementIndex": 0, "x": 77.0, "y": 55.0}),
        )],
    );
    let theirs = powerpoint_save(&edit(&base, &[set_text(2, "Their text")]));
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    no_loss(&report);
    assert_eq!(texts(&bytes)[2], "Their text");
    let off = |b: &[u8]| {
        let x = part_text(b, &slide_parts(b)[2]);
        let at = x.find("<a:off ")?;
        Some(x[at..at + x[at..].find("/>")?].to_owned())
    };
    assert_eq!(off(&bytes), off(&mine));
    assert_ne!(off(&bytes), off(&base));
    opens(&bytes);
}

#[test]
fn slide_settings_changed_here_are_carried() {
    // Catches: a transition, background, hidden slide or animation set here dropped (they were
    // only listed), an animation naming the wrong shape after its shape got a new id, or a slide
    // setting written out of PowerPoint's order.
    let base = deck();
    let part = slide_parts(&base)[4].clone();
    let timing = |id: u32| {
        format!("<p:timing><p:tnLst><p:par><p:cTn id=\"1\" dur=\"indefinite\"><p:childTnLst><p:animScale><p:cBhvr><p:cTn id=\"2\"/><p:tgtEl><p:spTgt spid=\"{id}\"/></p:tgtEl></p:cBhvr></p:animScale></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>")
    };
    let mine = rewrite(&base, &[&part], &|_, x| {
        add_shape_xml(&x, 900, "Mine")
            .replacen("<p:spTree>", &format!("{BG}<p:spTree>"), 1)
            .replacen("</p:sld>", &format!("{}</p:sld>", timing(900)), 1)
            .replacen("<p:sld ", "<p:sld show=\"0\" ", 1)
    });
    let theirs = rewrite(&base, &[&part], &|_, x| {
        add_shape_xml(&x, 900, "Theirs").replacen(
            "</p:sld>",
            "<p:transition><p:fade/></p:transition></p:sld>",
            1,
        )
    });
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    no_loss(&report);
    let x = part_text(&bytes, &part);
    assert!(x.contains(BG) && x.contains("show=\"0\""), "{x}");
    assert!(
        x.contains(&format!(
            "<p:transition><p:fade/></p:transition>{}</p:sld>",
            timing(901)
        )),
        "{x}"
    );
    assert!(x.contains("id=\"901\" name=\"Mine\""), "{x}");
    assert!(x.contains("id=\"900\" name=\"Theirs\""), "{x}");
    opens(&bytes);

    let theirs = rewrite(&base, &[&part], &|_, x| {
        x.replacen(
            "<p:spTree>",
            &format!("{}<p:spTree>", BG.replace("C00000", "00B050")),
            1,
        )
    });
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(
        report["conflicts"][0]["kind"], "slideChangedBothSides",
        "{report}"
    );
    assert_eq!(report["conflicts"][0]["settings"], json!(["cSld/bg"]));
    assert!(part_text(&bytes, &part).contains("00B050"));
}

#[test]
fn speaker_notes_arrive_with_new_slides_and_on_old_ones() {
    // Catches: notes typed on a slide added here, or the first notes in a deck, lost.
    let base = deck();
    let mine = edit(
        &base,
        &[
            ("goto", json!(1)),
            ("insert.duplicate-slide", json!({})),
            (
                "setNotesText",
                json!({"slideIndex": 2, "text": "Notes on the new slide"}),
            ),
            (
                "setNotesText",
                json!({"slideIndex": 5, "text": "First notes"}),
            ),
        ],
    );
    let theirs = edit(&base, &[set_text(8, "There")]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    no_loss(&report);
    assert_eq!(report["applied"]["notes"], 2, "{report}");
    let ed = PptxEditor::open(&bytes).unwrap();
    let notes: Vec<String> = ed
        .session
        .host
        .slides
        .iter()
        .map(|s| s.notes.clone().unwrap_or_default())
        .collect();
    assert_eq!(notes[2], "Notes on the new slide", "{notes:?}");
    assert_eq!(notes[5], "First notes", "{notes:?}");
    opens(&bytes);

    // The other side has notes of its own, so there is a notes master already.
    let theirs = edit(
        &theirs,
        &[(
            "setNotesText",
            json!({"slideIndex": 8, "text": "Their notes"}),
        )],
    );
    let (bytes, report) = merge(&base, &mine, &powerpoint_save(&theirs), Prefer::Theirs);
    no_loss(&report);
    let masters = Package::open(&bytes)
        .unwrap()
        .part_names()
        .filter(|n| n.starts_with("ppt/notesMasters/notesMaster"))
        .count();
    assert_eq!(masters, 1);
    opens(&bytes);
}

#[test]
fn charts_added_and_changed_here_are_carried() {
    // Catches: a chart an agent put on a slide left out because the stored copy lacks its file, a
    // chart's new numbers lost because the slide itself did not change, or the old chart's data
    // left in the deck.
    let base = fixture("real/pptx/python-pptx-cht-charts.pptx");
    let chart = Package::open(&base)
        .unwrap()
        .part_names()
        .find(|n| n.starts_with("ppt/charts/chart"))
        .unwrap()
        .to_owned();
    let mine = rewrite(&base, &[&chart], &|_, x| {
        let at = x.find("<c:v>").unwrap() + 5;
        let end = at + x[at..].find("</c:v>").unwrap();
        format!("{}Edited here{}", &x[..at], &x[end..])
    });
    let theirs = powerpoint_save(&edit(&base, &[add_box(0, 5.0)]));
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    no_loss(&report);
    let charts = |b: &[u8]| -> Vec<String> {
        let names: Vec<String> = Package::open(b)
            .unwrap()
            .part_names()
            .filter(|n| n.starts_with("ppt/charts/chart"))
            .map(str::to_owned)
            .collect();
        names.iter().map(|n| part_text(b, n)).collect()
    };
    let got = charts(&bytes);
    assert_eq!(got.len(), 1, "the old chart is gone");
    assert!(got[0].contains("Edited here"));
    opens(&bytes);

    let plain = deck();
    let mine = edit(
        &plain,
        &[("goto", json!(3)), ("insert.chart-bar", json!({}))],
    );
    assert_eq!(charts(&mine).len(), 1);
    let theirs = edit(&plain, &[set_text(3, "There")]);
    let (bytes, report) = merge(&plain, &mine, &theirs, Prefer::Theirs);
    no_loss(&report);
    assert_eq!(charts(&bytes), charts(&mine));
    assert_eq!(texts(&bytes)[3].split('|').next().unwrap(), "There");
    opens(&bytes);
}

#[test]
fn smartart_added_here_keeps_its_drawing() {
    // Catches: a SmartArt whose data points at the wrong relationship, so it shows as an empty
    // frame until PowerPoint draws it again.
    let base = deck();
    let mine = edit(
        &base,
        &[(
            "addSmartArt",
            json!({"slideIndex": 0, "layout": "cycle", "text": "A\nB\nC"}),
        )],
    );
    let theirs = edit(&base, &[add_box(0, 9.0)]);
    let theirs = powerpoint_save(&theirs);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    no_loss(&report);
    let slide = slide_parts(&bytes)[0].clone();
    let names: Vec<String> = Package::open(&bytes)
        .unwrap()
        .part_names()
        .map(str::to_owned)
        .collect();
    let data = names
        .iter()
        .find(|n| n.starts_with("ppt/diagrams/data"))
        .expect("diagram data");
    let x = part_text(&bytes, data);
    if let Some(at) = x.find("relId=\"") {
        let id = x[at + 7..].split('"').next().unwrap();
        let mut pkg = Package::open(&bytes).unwrap();
        let rels = pkg.rels(&slide).unwrap().clone();
        assert!(rels[id].type_.ends_with("/diagramDrawing"), "{id}");
    }
    opens(&bytes);
}

#[test]
fn a_deck_powerpoint_saved_is_not_all_changes() {
    // Catches: false conflicts on pictures, charts and slides because PowerPoint gave
    // relationships and files new names when it saved.
    for name in [
        "real/pptx/python-pptx-shp-shapes.pptx",
        "real/pptx/python-pptx-cht-chart-type.pptx",
        "real/pptx/poi-45541_Footer.pptx",
    ] {
        let base = fixture(name);
        let theirs = powerpoint_save(&base);
        let last = slide_parts(&base).len() as u32 - 1;
        let mine = edit(
            &base,
            &[
                ("goto", json!(last)),
                ("insert.duplicate-slide", json!({})),
                ("goto", json!(0)),
                ("home.delete-slide", json!({})),
            ],
        );
        let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
        no_loss(&report);
        assert_eq!(texts(&bytes), texts(&mine), "{name}");
        opens(&bytes);
    }
}

#[test]
fn slide_size_and_sections_changed_here_are_carried() {
    // Catches: Design > Slide Size dropped without a word, or the deck's sections naming slides it
    // no longer has (PowerPoint repairs it).
    let base = fixture("real/pptx/poi-60810.pptx");
    let last = slide_parts(&base).len() as u32 - 1;
    let mine = edit(
        &base,
        &[
            ("goto", json!(last)),
            ("home.delete-slide", json!({})),
            ("goto", json!(1)),
            ("insert.slide", json!({})),
            add_box(2, 20.0),
        ],
    );
    let mine = rewrite(&mine, &["ppt/presentation.xml"], &|_, x| {
        let at = x.find("<p:sldSz ").unwrap();
        let end = at + x[at..].find("/>").unwrap() + 2;
        format!(
            "{}<p:sldSz cx=\"12192000\" cy=\"6858000\"/>{}",
            &x[..at],
            &x[end..]
        )
    });
    let theirs = edit(&base, &[("goto", json!(6)), ("insert.slide", json!({}))]);
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    assert_eq!(report["conflictCount"], 0, "{report}");
    assert!(part_text(&bytes, "ppt/presentation.xml")
        .contains("<p:sldSz cx=\"12192000\" cy=\"6858000\"/>"));
    assert_eq!(
        slide_parts(&bytes).len(),
        slide_parts(&base).len() + 1,
        "{report}"
    );
    opens(&bytes);
}

#[test]
fn comments_from_both_sides_stay() {
    // Catches: a comment thread started here replacing the other side's on the same slide, or its
    // author missing.
    let base = deck();
    let say = |b: &[u8], slide: u32, who: &str, text: &str| {
        edit(
            b,
            &[
                ("goto", json!(slide)),
                ("review.comment-new", json!({"author": who, "text": text})),
            ],
        )
    };
    let mine = say(
        &say(&base, 1, "Agent", "From the agent"),
        2,
        "Agent",
        "Second",
    );
    let theirs = say(&base, 1, "Dana", "From Dana");
    let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
    no_loss(&report);
    let all: String = Package::open(&bytes)
        .unwrap()
        .part_names()
        .filter(|n| n.starts_with("ppt/comments/") || n.ends_with("authors.xml"))
        .map(|n| part_text(&bytes, n))
        .collect();
    for want in ["From the agent", "Second", "From Dana", "Agent", "Dana"] {
        assert!(all.contains(want), "{want} missing: {all}");
    }
    opens(&bytes);
}

#[test]
fn corpus_layouts_slides_and_order_merge_on_real_decks() {
    // Catches: the page merge losing either side or writing a deck PowerPoint repairs, on decks
    // saved by PowerPoint and other tools.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/real/pptx");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".pptx") || n.ends_with(".pptm"))
        .collect();
    names.sort();
    let (mut done, mut restacked) = (Vec::new(), 0);
    for name in names {
        let base = std::fs::read(dir.join(&name)).unwrap();
        // Decks that are broken to begin with prove nothing here.
        if PptxEditor::open(&base).is_err()
            || check(&base).is_err()
            || slide_parts(&base).is_empty()
        {
            continue;
        }
        let slides = slide_parts(&base);
        let layout = {
            let mut pkg = Package::open(&base).unwrap();
            let rels = pkg.rels(&slides[0]).unwrap().clone();
            let r = rels
                .values()
                .find(|r| r.type_.ends_with("/slideLayout"))
                .unwrap();
            pkg.target(&slides[0], r).unwrap()
        };
        // Here: a copy of the last slide with everything on it, the first slide's back shape
        // brought to the front, and a box on the first slide's layout.
        let last = slides.len() as u32 - 1;
        let mut ed = PptxEditor::open(&base).unwrap();
        ed.set_slide(last).unwrap();
        if ed
            .dispatch_command("insert.duplicate-slide", &json!({}))
            .is_err()
        {
            continue;
        }
        let mine = ed.save().unwrap();
        let first = slide_parts(&mine)[0].clone();
        let two = shape_ids(&base, &slides[0]).len() > 2 && {
            let x = part_text(&mine, &first);
            let tags = scan(&x).unwrap();
            let tree = tags.iter().position(|t| t.qname == "p:spTree").unwrap();
            tags.iter()
                .filter(|t| t.parent == Some(tree) && t.qname == "p:sp")
                .count()
                > 1
        };
        let mine = rewrite(&mine, &[&layout, &first], &|p, x| {
            if p == layout {
                return add_shape_xml(&x, 7001, "Mine box");
            }
            if !two {
                return x;
            }
            let tags = scan(&x).unwrap();
            let tree = tags.iter().position(|t| t.qname == "p:spTree").unwrap();
            let sp: Vec<(usize, usize)> = tags
                .iter()
                .filter(|t| t.parent == Some(tree) && t.qname == "p:sp")
                .map(|t| (t.start, t.end))
                .collect();
            let (a, b) = sp[0];
            let to = sp[sp.len() - 1].1;
            format!("{}{}{}{}", &x[..a], &x[b..to], &x[a..b], &x[to..])
        });
        // There: another box on the layout, text on the first slide, and PowerPoint's save.
        let theirs = powerpoint_save(&rewrite(&base, &[&layout, &slides[0]], &|_, x| {
            add_shape_xml(&x, 7001, "Their box")
        }));
        let (bytes, report) = merge(&base, &mine, &theirs, Prefer::Theirs);
        assert_eq!(report["conflictCount"], 0, "{name}: {report}");
        if let Err(why) = check(&bytes) {
            panic!("{name}: {why}: {report}");
        }
        PptxEditor::open(&bytes).unwrap_or_else(|e| panic!("{name}: merged deck: {e}"));
        assert_eq!(
            slide_parts(&bytes).len(),
            slides.len() + 1,
            "{name}: {report}"
        );
        assert_eq!(texts(&bytes), texts(&mine), "{name}: {report}");
        let l = {
            let slide = slide_parts(&bytes)[0].clone();
            let mut pkg = Package::open(&bytes).unwrap();
            let rels = pkg.rels(&slide).unwrap().clone();
            let r = rels
                .values()
                .find(|r| r.type_.ends_with("/slideLayout"))
                .unwrap();
            pkg.target(&slide, r).unwrap()
        };
        let l = part_text(&bytes, &l);
        assert!(
            l.contains("Mine box") && l.contains("Their box"),
            "{name}: {report}"
        );
        assert!(
            part_text(&bytes, &slide_parts(&bytes)[0]).contains("Their box"),
            "{name}"
        );
        if two {
            assert_eq!(report["applied"]["shapesMoved"], 1, "{name}: {report}");
            restacked += 1;
        }
        assert_eq!(report["unmerged"], json!([]), "{name}");
        done.push(name);
    }
    assert!(
        done.len() >= 15 && restacked >= 5,
        "too few decks exercised: {restacked}, {done:?}"
    );
}
