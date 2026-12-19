// SPDX-License-Identifier: MIT
//! Align to slide uses the slide's size as it is now (found by the deck-builder product test).
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::json;

const REVIEW: &[u8] =
    include_bytes!("../../../../fixtures/product-test/pptx/analytics_review.pptx");

fn tile(ed: &PptxEditor) -> (String, f64, f64) {
    let el = ed.session.host.slides[1]
        .elements
        .iter()
        .find(|e| e.name.as_deref().or(e.orig_name.as_deref()) == Some("KPI Revenue"))
        .expect("KPI tile");
    (el.id.clone(), el.x, el.width)
}

#[test]
fn catches_align_center_using_the_slide_width_from_before_slide_size() {
    // Catches: Align Center (one shape, so to the slide) centring on the 4:3 width the editor opened with after
    // Design > Slide Size made the deck 16:9, and "slide size unknown" when no canvas was ever set (agent kit, MCP).
    let mut ed = PptxEditor::open(REVIEW).expect("open");
    let opened = ed.session.host.slide_px;
    ed.commands.set_canvas(opened.0, opened.1);
    ed.dispatch_command("design.slide-size", &json!({ "size": "16:9" }))
        .expect("16:9");
    let wide = ed.session.host.slide_px.0;
    assert!(wide > opened.0 + 100.0, "{wide} vs {}", opened.0);
    ed.set_slide(1).expect("slide 2");
    let (id, _, _) = tile(&ed);
    ed.select_elements([id]);
    ed.dispatch_command("arrange.align-center", &json!({}))
        .expect("align center");
    let (_, x, w) = tile(&ed);
    assert!(
        (x + w / 2.0 - wide / 2.0).abs() < 1.0,
        "centre {} on a slide {wide} wide",
        x + w / 2.0
    );

    // A headless editor (no canvas) aligns to the slide too.
    let mut bare = PptxEditor::open(REVIEW).expect("open");
    bare.set_slide(1).expect("slide 2");
    let (id, _, _) = tile(&bare);
    bare.select_elements([id]);
    bare.dispatch_command("arrange.align-right", &json!({}))
        .expect("align right without a canvas");
    let (_, x, w) = tile(&bare);
    assert!((x + w - bare.session.host.slide_px.0).abs() < 1.0);
}
