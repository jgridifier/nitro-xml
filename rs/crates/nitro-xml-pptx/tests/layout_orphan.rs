// SPDX-License-Identifier: MIT
//! Change Layout keeps a placeholder that has no place on the new layout where it was (found by the deck-builder
//! product test).
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::json;

const REVIEW: &[u8] =
    include_bytes!("../../../../fixtures/product-test/pptx/analytics_review.pptx");

#[test]
fn catches_unmatched_placeholder_falling_back_to_the_master_body_box() {
    // Catches: Home > Layout from Content with Caption to Title and Content keeping the caption placeholder (idx 2,
    // which the new layout lacks) with no position of its own, so it inherited the master's body box and sat on top of
    // the content placeholder.
    let mut ed = PptxEditor::open(REVIEW).expect("open");
    let last = ed.slide_count() as u32 - 1;
    ed.set_slide(last).expect("methodology slide");
    let before = ed.session.host.slides[last as usize]
        .elements
        .iter()
        .find(|e| {
            e.text
                .as_deref()
                .is_some_and(|t| t.starts_with("Data: billing"))
        })
        .map(|e| (e.x, e.y, e.width, e.height))
        .expect("caption text");
    ed.dispatch_command("home.layout", &json!({ "layout": "Title and Content" }))
        .expect("layout");
    let saved = ed.save().expect("save");
    let mut pkg = Package::open(&saved).expect("package");
    let xml = pkg
        .text(&format!("ppt/slides/slide{}.xml", last + 1))
        .expect("read")
        .expect("part")
        .to_owned();
    let at = xml.find("Data: billing").expect("caption kept");
    let sp = &xml[xml[..at].rfind("<p:sp>").expect("shape")..at];
    assert!(
        sp.contains("<a:xfrm"),
        "the kept placeholder has no box of its own: {sp}"
    );
    let again = PptxEditor::open(&saved).expect("reopen");
    let after = again.session.host.slides[last as usize]
        .elements
        .iter()
        .find(|e| {
            e.text
                .as_deref()
                .is_some_and(|t| t.contains("Data: billing"))
        })
        .map(|e| (e.x, e.y, e.width, e.height))
        .expect("caption text after reopen");
    for (a, b) in [
        (before.0, after.0),
        (before.1, after.1),
        (before.2, after.2),
        (before.3, after.3),
    ] {
        assert!((a - b).abs() < 1.0, "{before:?} -> {after:?}");
    }
}
