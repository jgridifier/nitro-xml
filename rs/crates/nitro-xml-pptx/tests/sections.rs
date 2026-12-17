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

/// Two slides, no sections.
const PLAIN: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

/// The section names and how many slides each holds, as the editor sees them.
fn runs(ed: &PptxEditor) -> Vec<(String, usize, usize)> {
    ed.session
        .host
        .section_runs()
        .into_iter()
        .map(|(s, first, n)| (s.name.clone(), first, n))
        .collect()
}

#[test]
fn catches_section_edits_not_saved() {
    // Catches: Add Section not putting the slides before it in Default Section, a rename or move not reaching the
    // saved sectionLst, slides not following their section on Move Section, a section id PowerPoint cannot read, or
    // Remove All leaving an empty extension behind.
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    run(&mut ed, "insert.slide", Value::Null);
    ed.set_slide(1).expect("slide 2");
    run(&mut ed, "home.section-add", json!({ "name": "Results" }));
    assert_eq!(
        runs(&ed),
        [("Default Section".into(), 0, 1), ("Results".into(), 1, 2)]
    );
    let saved = ed.save().expect("save");
    let (slides, sections) = deck(&saved);
    assert_consistent(&slides, &sections);
    assert_eq!(sections.len(), 2);
    let xml = {
        let mut pkg = Package::open(&saved).expect("package");
        pkg.text("ppt/presentation.xml")
            .unwrap()
            .unwrap()
            .to_owned()
    };
    assert!(
        xml.contains(r#"uri="{521415D9-36F7-43E2-AB2F-B90AF26B5E84}""#),
        "{xml}"
    );
    let at = xml.find("<p:extLst>").expect("extLst");
    assert!(
        xml[at..]
            .trim_end()
            .ends_with("</p:extLst></p:presentation>"),
        "extLst is last"
    );

    // Reopened, the sections read back; rename and move them.
    let mut ed = PptxEditor::open(&saved).expect("reopen");
    assert_eq!(runs(&ed).len(), 2);
    let first_slide = ed.session.host.slides[0].id.clone();
    ed.set_slide(0).expect("slide 1");
    run(
        &mut ed,
        "home.section-rename",
        json!({ "name": "Intro & Goals" }),
    );
    run(&mut ed, "home.section-move-down", Value::Null);
    assert_eq!(
        runs(&ed),
        [("Results".into(), 0, 2), ("Intro & Goals".into(), 2, 1)]
    );
    assert_eq!(
        ed.session.host.slides[2].id, first_slide,
        "the slides follow their section"
    );
    let (slides, sections) = deck(&ed.save().expect("save"));
    assert_consistent(&slides, &sections);
    assert_eq!(sections[1].0, "Intro &amp; Goals");

    // A slide added inside a section stays there when the slide before it is deleted.
    ed.set_slide(0).expect("slide 1");
    run(&mut ed, "home.section-remove", json!({ "section": 1 }));
    assert_eq!(runs(&ed), [("Results".into(), 0, 3)]);
    run(&mut ed, "home.section-remove-all", Value::Null);
    let saved = ed.save().expect("save");
    let xml = {
        let mut pkg = Package::open(&saved).expect("package");
        pkg.text("ppt/presentation.xml")
            .unwrap()
            .unwrap()
            .to_owned()
    };
    assert!(
        !xml.contains("sectionLst") && !xml.contains("<p:extLst></p:extLst>"),
        "{xml}"
    );

    for _ in 0..4 {
        run(&mut ed, "edit.undo", Value::Null);
    }
    assert_eq!(runs(&ed).len(), 2, "undo brings the sections back");
}

#[test]
fn catches_bad_section_args_accepted() {
    // Catches: section commands on a deck without sections, or an index past the end, changing anything.
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    for (id, args) in [
        ("home.section-rename", json!({ "name": "x" })),
        ("home.section-remove", Value::Null),
        ("home.section-move-up", Value::Null),
    ] {
        let e = ed
            .dispatch_command(id, &args)
            .expect_err("refused")
            .to_string();
        assert!(e.contains("section_none"), "{e}");
    }
    run(&mut ed, "home.section-add", Value::Null);
    assert_eq!(runs(&ed), [("Untitled Section".into(), 0, 2)]);
    let e = ed
        .dispatch_command("home.section-remove", &json!({ "section": 3 }))
        .expect_err("refused")
        .to_string();
    assert!(e.contains("section_args"), "{e}");
    let e = ed
        .dispatch_command("home.section-move-up", &Value::Null)
        .expect_err("refused")
        .to_string();
    assert!(e.contains("section_args"), "{e}");
}
