// SPDX-License-Identifier: MIT
//! Picture Format > Adjust: Corrections (brightness, contrast), Color (grayscale, washout, black and white) and
//! Transparency are written to the picture's `a:blip`, read back and painted; Reset Picture takes them off.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::picture_adjust::PictureAdjust;
use nitro_xml_pptx::Presentation;
use serde_json::{json, Value};

const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn blip(ed: &mut PptxEditor) -> String {
    let saved = ed.save().expect("save");
    let xml = Package::open(&saved)
        .expect("package")
        .text("ppt/slides/slide1.xml")
        .unwrap()
        .unwrap()
        .to_owned();
    let at = xml.find("<a:blip ").expect("blip");
    let end = xml[at..].find("</p:blipFill>").expect("blipFill end") + at;
    xml[at..end].to_owned()
}

fn picture(ed: &PptxEditor) -> String {
    ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == "picture")
        .expect("picture")
        .id
        .clone()
}

fn run(ed: &mut PptxEditor, id: &str, args: Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id} {args}: {e}"));
}

#[test]
fn catches_picture_corrections_color_or_transparency_not_saved_painted_or_reset() {
    // Catches: Corrections, Color or Transparency on a picture not reaching the file, not read back on open (so the
    // picture paints in its original colours), a washout left behind by No Recolor, Reset Picture keeping them, or
    // more than one undo step per change.
    let mut ed = PptxEditor::open(DECK).expect("open");
    ed.select_elements([picture(&ed)]);
    run(
        &mut ed,
        "picture.corrections",
        json!({ "brightness": 20, "contrast": -40 }),
    );
    run(&mut ed, "picture.color", json!({ "value": "grayscale" }));
    run(&mut ed, "picture.transparency", json!(50));
    let b = blip(&mut ed);
    assert!(
        b.contains(r#"<a:lum bright="20000" contrast="-40000"/>"#),
        "{b}"
    );
    assert!(
        b.contains("<a:grayscl/>") && b.contains(r#"<a:alphaModFix amt="50000"/>"#),
        "{b}"
    );

    let saved = ed.save().expect("save");
    let mut pres = Presentation::open(&saved).expect("reopen");
    let pic = pres
        .slide(0)
        .expect("slide")
        .elements
        .iter()
        .find(|e| e.type_ == "picture")
        .expect("picture")
        .clone();
    assert_eq!(
        pic.picture_adjust,
        Some(PictureAdjust {
            bright: 20_000,
            contrast: -40_000,
            grayscale: true,
            bilevel: None,
            alpha: Some(50_000),
        })
    );
    let filter = pic.effect_filter.as_deref().unwrap_or_default();
    assert!(
        filter.contains("grayscale(1)") && filter.contains("opacity(0.5)"),
        "{filter}"
    );

    run(&mut ed, "edit.undo", Value::Null);
    assert!(
        !blip(&mut ed).contains("alphaModFix"),
        "one undo step takes the transparency off"
    );

    run(&mut ed, "picture.color", json!("washout"));
    assert!(blip(&mut ed).contains(r#"<a:lum bright="70000" contrast="-70000"/>"#));
    run(&mut ed, "picture.color", json!({ "value": "color" }));
    let b = blip(&mut ed);
    assert!(
        !b.contains("<a:lum") && !b.contains("grayscl"),
        "No Recolor drops the washout: {b}"
    );
    run(&mut ed, "picture.color", json!("blackwhite"));
    assert!(blip(&mut ed).contains(r#"<a:biLevel thresh="50000"/>"#));
    run(&mut ed, "picture.reset", Value::Null);
    let b = blip(&mut ed);
    assert!(
        !b.contains("biLevel") && !b.contains("<a:lum"),
        "Reset Picture drops them: {b}"
    );
}

#[test]
fn catches_bad_picture_adjustments_taken_or_applied_to_shapes() {
    // Catches: an out-of-range or unknown value clamped or guessed at, a command with nothing to set, or a text box
    // taking a picture adjustment; each is refused and the file is unchanged.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let before = blip(&mut ed);
    ed.select_elements([picture(&ed)]);
    for (id, args) in [
        ("picture.corrections", json!({ "brightness": 150 })),
        ("picture.corrections", json!({ "contrast": "much" })),
        ("picture.corrections", json!({})),
        ("picture.color", json!({ "value": "sepia" })),
        ("picture.transparency", json!(-5)),
        ("picture.transparency", json!({ "value": 101 })),
    ] {
        assert!(ed.dispatch_command(id, &args).is_err(), "{id} {args}");
    }
    assert_eq!(blip(&mut ed), before);
    let text = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.name.as_deref() == Some("Title 1"))
        .expect("title")
        .id
        .clone();
    ed.select_elements([text]);
    let err = ed
        .dispatch_command("picture.color", &json!("grayscale"))
        .expect_err("not a picture");
    assert!(err.to_string().contains("picture"), "{err}");
}
