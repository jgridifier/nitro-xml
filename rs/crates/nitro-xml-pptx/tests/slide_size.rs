// SPDX-License-Identifier: MIT
//! Design > Slide Size (#1429): a deck resized to 16:9, 4:3 or a custom size has every slide, layout and master
//! scaled the way PowerPoint scales them (Ensure Fit or Maximize), edits made afterwards land on the new size, and
//! undo puts the old size back.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

/// A 4:3 deck with a placeholder, a picture, a table and a group on its first slide.
const STANDARD_DECK: &[u8] =
    include_bytes!("../../../../fixtures/real/pptx/python-pptx-shp-shapes.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id} {args}: {e}"));
}

fn part(bytes: &[u8], name: &str) -> String {
    Package::open(bytes)
        .expect("package")
        .text(name)
        .expect("read")
        .unwrap_or_else(|| panic!("missing {name}"))
        .to_owned()
}

fn slide_size(bytes: &[u8]) -> String {
    let pres = part(bytes, "ppt/presentation.xml");
    let at = pres.find("<p:sldSz").expect("sldSz");
    pres[at..at + pres[at..].find('>').expect("end") + 1].to_owned()
}

/// The model element holding `text`, on the first slide.
fn element_with<'a>(
    ed: &'a PptxEditor,
    text: &str,
) -> &'a nitro_xml_pptx::edit::host::EditableElement {
    ed.session.host.slides[0]
        .elements
        .iter()
        .find(|el| el.text.as_deref().is_some_and(|t| t.contains(text)))
        .unwrap_or_else(|| panic!("no element with {text}"))
}

#[test]
fn catches_slide_size_change_leaving_shapes_tables_or_fonts_at_the_old_size() {
    // Catches: a resized deck saving the new p:sldSz with every shape, table and font where it was, a layout left
    // at the old size, or a group's children moved twice.
    let mut ed = PptxEditor::open(STANDARD_DECK).expect("open");
    run(
        &mut ed,
        "design.slide-size",
        json!({"size": "16:9", "scale": "maximize"}),
    );
    let saved = ed.save().expect("save");
    assert_eq!(
        slide_size(&saved),
        r#"<p:sldSz cx="12192000" cy="6858000"/>"#
    );

    // Maximize from 10 x 7.5 in to 13.333 x 7.5 in: scale 4/3, centred (the top and bottom run off by 1.25 in).
    let slide = part(&saved, "ppt/slides/slide1.xml");
    assert!(
        slide.contains(r#"<a:off x="624417" y="1028700"/><a:ext cx="5471583" cy="2304289"/>"#),
        "placeholder box: {slide}"
    );
    assert!(
        slide.contains(r#"sz="2667""#),
        "font 20 pt -> 26.67 pt: {slide}"
    );
    assert!(
        slide.contains(r#"<a:gridCol w="2544283"/>"#) && slide.contains(r#"<a:tr h="494453">"#),
        "table grid: {slide}"
    );
    let original = part(STANDARD_DECK, "ppt/slides/slide1.xml");
    for child in original.split("<a:chOff ").skip(1) {
        let ch = &child[..child.find("/>").expect("end")];
        assert!(
            slide.contains(&format!("<a:chOff {ch}/>")),
            "group child space kept: {ch}"
        );
    }

    let layout = part(&saved, "ppt/slideLayouts/slideLayout1.xml");
    let layout_before = part(STANDARD_DECK, "ppt/slideLayouts/slideLayout1.xml");
    assert_ne!(layout, layout_before, "layouts follow the new size");

    // The reopened deck has the new size, and the model of the open editor agrees with it.
    let again = PptxEditor::open(&saved).expect("reopen");
    assert_eq!(again.session.host.slide_size_emu(), (12_192_000, 6_858_000));
    let reopened = element_with(&again, "shapes[1]");
    let live = element_with(&ed, "shapes[1]");
    // Exact in EMU; the opened model rounds its pixel box, so pixels agree within one.
    assert_eq!((reopened.x_emu, reopened.y_emu), (live.x_emu, live.y_emu));
    assert!((reopened.x - live.x).abs() < 1.0 && (reopened.width - live.width).abs() < 1.0);
    assert!((live.x - 624_417.0 / 9525.0).abs() < 0.01, "{}", live.x);
}

#[test]
fn catches_edit_after_resize_scaled_twice_or_undo_keeping_the_new_size() {
    // Catches: a shape edited after the resize written back at its old position (or scaled a second time), and undo
    // leaving the deck at the new size.
    let mut ed = PptxEditor::open(STANDARD_DECK).expect("open");
    run(&mut ed, "design.slide-size", json!({"size": "widescreen"}));
    // Ensure Fit from 4:3 to 16:9: the same scale, moved right by 1 2/3 in to stay centred.
    let id = element_with(&ed, "shapes[1]").id.clone();
    ed.select_elements(vec![id]);
    run(&mut ed, "home.bold", json!({}));
    let saved = ed.save().expect("save");
    let slide = part(&saved, "ppt/slides/slide1.xml");
    assert!(
        slide.contains(r#"<a:off x="1992313" y="1628775"/><a:ext cx="4103687" cy="1728217"/>"#),
        "{slide}"
    );
    assert!(slide.contains(r#"b="1""#), "the edit is kept: {slide}");

    run(&mut ed, "edit.undo", json!({}));
    run(&mut ed, "edit.undo", json!({}));
    let back = ed.save().expect("save after undo");
    assert_eq!(slide_size(&back), slide_size(STANDARD_DECK));
    assert_eq!(
        part(&back, "ppt/slides/slide1.xml"),
        part(STANDARD_DECK, "ppt/slides/slide1.xml")
    );
    assert_eq!(ed.session.host.slide_px, (960.0, 720.0));

    run(&mut ed, "edit.redo", json!({}));
    assert_eq!(ed.session.host.slide_size_emu(), (12_192_000, 6_858_000));
    assert_eq!(ed.session.host.slide_px, (1280.0, 720.0));
}

#[test]
fn catches_custom_size_refused_or_out_of_range_size_accepted() {
    // Catches: a custom width and height in centimetres ignored, and a slide smaller than an inch accepted.
    let mut ed = PptxEditor::open(STANDARD_DECK).expect("open");
    run(
        &mut ed,
        "design.slide-size",
        json!({"width": 25.4, "height": 19.05, "unit": "cm", "scale": "fit"}),
    );
    // 25.4 x 19.05 cm is the 4:3 size already: nothing to do, no undo step.
    assert!(ed.session.host.page.is_none());
    run(
        &mut ed,
        "design.slide-size",
        json!({"width": 20, "height": 7.5}),
    );
    let saved = ed.save().expect("save");
    assert_eq!(
        slide_size(&saved),
        r#"<p:sldSz cx="18288000" cy="6858000"/>"#
    );
    assert!(ed
        .dispatch_command("design.slide-size", &json!({"width": 0.5, "height": 7.5}))
        .is_err());
    assert!(ed
        .dispatch_command("design.slide-size", &json!({"size": "poster"}))
        .is_err());
}
