// SPDX-License-Identifier: MIT
//! Sections (#1433): adding, deleting and moving slides keeps PowerPoint's sections (`p14:sectionLst`) in step with
//! the slide list, so PowerPoint opens the saved deck without repairing it.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

const ONE_SLIDE_FOUR_SECTIONS: &[u8] =
    include_bytes!("../../../../fixtures/real/pptx/poi-bug64693.pptx");
const ONE_SECTION: &[u8] = include_bytes!("../../../../fixtures/real/pptx/poi-60810.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id} {args}: {e}"));
}

fn ids_in(xml: &str, tag: &str) -> Vec<u32> {
    xml.split(tag)
        .skip(1)
        .filter_map(|rest| rest.split("id=\"").nth(1)?.split('"').next()?.parse().ok())
        .collect()
}

/// The deck's slide ids in order, and each section's name with its slide ids.
fn deck(bytes: &[u8]) -> (Vec<u32>, Vec<(String, Vec<u32>)>) {
    let mut pkg = Package::open(bytes).expect("package");
    let xml = pkg
        .text("ppt/presentation.xml")
        .expect("read")
        .expect("presentation part")
        .to_owned();
    let list = xml
        .split("<p:sldIdLst>")
        .nth(1)
        .and_then(|r| r.split("</p:sldIdLst>").next())
        .unwrap_or_default();
    let slides = ids_in(list, "<p:sldId ");
    let sections = xml
        .split("<p14:section ")
        .skip(1)
        .map(|s| {
            let s = s.split("</p14:section>").next().unwrap_or_default();
            let name = s
                .split("name=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            (name.to_owned(), ids_in(s, "<p14:sldId "))
        })
        .collect();
    (slides, sections)
}

/// Every slide is in exactly one section, the sections list them in deck order, and no section names a slide the deck
/// no longer has.
fn assert_consistent(slides: &[u32], sections: &[(String, Vec<u32>)]) {
    let listed: Vec<u32> = sections.iter().flat_map(|(_, ids)| ids.clone()).collect();
    assert_eq!(
        listed, slides,
        "sections {sections:?} out of step with slides {slides:?}"
    );
}

#[test]
fn catches_new_slide_left_out_of_its_section() {
    // Catches: a duplicated slide written into no section, a deleted slide still named by its section, or a slide
    // moved into the wrong section, each of which makes PowerPoint repair the file.
    let mut ed = PptxEditor::open(ONE_SLIDE_FOUR_SECTIONS).expect("open");
    let (start, _) = deck(&ed.save().expect("save"));
    assert_eq!(start, vec![306]);

    run(&mut ed, "insert.duplicate-slide", Value::Null);
    let (slides, sections) = deck(&ed.save().expect("save"));
    assert_eq!(slides.len(), 2);
    assert_consistent(&slides, &sections);
    assert_eq!(
        sections[2].1, slides,
        "the copy joins the section of the slide it was made from"
    );
    assert!(sections[0].1.is_empty() && sections[1].1.is_empty() && sections[3].1.is_empty());
    assert_eq!(sections.len(), 4, "empty sections are kept");

    run(&mut ed, "home.delete-slides", json!({ "slides": [0] }));
    let (slides, sections) = deck(&ed.save().expect("save"));
    assert_eq!(slides.len(), 1);
    assert!(!slides.contains(&306));
    assert_consistent(&slides, &sections);
    assert_eq!(sections[2].1, slides);
}

#[test]
fn catches_deleted_slides_still_listed_in_a_section() {
    // Catches: deleted slides kept in the section list, or a move reordering the deck but not its section.
    let mut ed = PptxEditor::open(ONE_SECTION).expect("open");
    let (start, sections) = deck(&ed.save().expect("save"));
    assert_consistent(&start, &sections);

    run(&mut ed, "home.delete-slides", json!({ "slides": [0, 1] }));
    let (slides, sections) = deck(&ed.save().expect("save"));
    assert_eq!(slides, start[2..].to_vec());
    assert_consistent(&slides, &sections);

    run(
        &mut ed,
        "insert.move-slides-to",
        json!({ "slides": [0], "to": 3 }),
    );
    let (moved, sections) = deck(&ed.save().expect("save"));
    assert_eq!(moved[3], slides[0]);
    assert_consistent(&moved, &sections);
    assert_eq!(sections.len(), 1);
}
