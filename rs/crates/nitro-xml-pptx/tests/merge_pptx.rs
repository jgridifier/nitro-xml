// SPDX-License-Identifier: MIT
// Catches: a PowerPoint three-way merge (#698) that loses either side's edit, lets an edit land on
// the wrong slide or shape after the other side added or removed slides, gives two new shapes or
// slides the same id, breaks a carried picture, or drops anything silently.

use nitro_xml_opc::opc::{relationships_part_for, Package};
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

/// The merged deck opens in the editor, as a check that it is still a valid deck.
fn opens(bytes: &[u8]) {
    PptxEditor::open(bytes).expect("merged deck should open");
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
