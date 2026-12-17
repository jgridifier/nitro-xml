// SPDX-License-Identifier: MIT
//! Design > Variants > Colors and Fonts (#1429): a deck given a built-in or custom colour scheme or
//! font scheme saves it into the theme its masters use, keeps it through later edits and a slide
//! size change, and undo puts the deck's own theme back.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::Presentation;
use serde_json::{json, Value};

/// A 4:3 deck whose theme is the Office 2007 - 2010 one, with Calibri headings and body.
const DECK: &[u8] = include_bytes!("../../../../fixtures/real/pptx/python-pptx-shp-shapes.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id} {args}: {e}"));
}

fn theme(bytes: &[u8]) -> String {
    Package::open(bytes)
        .expect("package")
        .text("ppt/theme/theme1.xml")
        .expect("read")
        .expect("theme part")
        .to_owned()
}

#[test]
fn catches_colors_and_fonts_not_reaching_the_saved_theme() {
    // Catches: a Variants choice that only changes the editor model, a saved theme missing a slot,
    // or a reopened deck still reporting the old colours and faces.
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(&mut ed, "design.colors", json!({"scheme": "Blue Warm"}));
    run(
        &mut ed,
        "design.fonts",
        json!({"scheme": "Franklin Gothic"}),
    );
    let saved = ed.save().expect("save");
    let xml = theme(&saved);
    assert!(xml.contains(r#"<a:clrScheme name="Blue Warm">"#), "{xml}");
    assert!(xml.contains(r#"<a:accent1><a:srgbClr val="4A66AC"/></a:accent1>"#));
    assert!(xml.contains(r#"<a:fontScheme name="Franklin Gothic">"#));
    assert!(xml.contains(r#"<a:majorFont><a:latin typeface="Franklin Gothic Medium"/>"#));
    assert!(xml.contains(r#"<a:minorFont><a:latin typeface="Franklin Gothic Book"/>"#));
    // The East Asian script faces stay as they were.
    assert!(xml.contains(r#"<a:font script="Jpan""#));

    let mut pres = Presentation::open(&saved).expect("reopen");
    assert_eq!(
        pres.theme_scheme_names(),
        (Some("Blue Warm"), Some("Franklin Gothic"))
    );
    pres.slide(0).expect("slide");
    // The colour picker's Accent 2 swatch follows.
    assert_eq!(pres.picker_theme_colors(0).expect("colours")[5], "629DD1");
    assert_eq!(
        pres.theme_latin_faces(),
        (
            Some("Franklin Gothic Medium".to_owned()),
            Some("Franklin Gothic Book".to_owned())
        )
    );
}

#[test]
fn catches_custom_colors_dropping_earlier_slots_or_undo_keeping_the_new_theme() {
    // Catches: Customize Colors replacing the whole scheme when only one slot is given, a variant
    // lost when a later edit or a slide size change saves the deck, and undo leaving it applied.
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(&mut ed, "design.colors", json!({"scheme": "Grayscale"}));
    run(
        &mut ed,
        "design.colors",
        json!({"colors": {"Accent 1": "#123456"}, "name": "Brand"}),
    );
    run(&mut ed, "design.slide-size", json!({"size": "16:9"}));
    let xml = theme(&ed.save().expect("save"));
    assert!(xml.contains(r#"<a:clrScheme name="Brand">"#), "{xml}");
    assert!(xml.contains(r#"<a:accent1><a:srgbClr val="123456"/></a:accent1>"#));
    assert!(xml.contains(r#"<a:accent2><a:srgbClr val="B2B2B2"/></a:accent2>"#));

    // The same choice again records nothing.
    run(
        &mut ed,
        "design.colors",
        json!({"colors": {"accent1": "123456"}, "name": "Brand"}),
    );
    run(&mut ed, "edit.undo", json!({}));
    run(&mut ed, "edit.undo", json!({}));
    let xml = theme(&ed.save().expect("save"));
    assert!(xml.contains(r#"<a:clrScheme name="Grayscale">"#), "{xml}");
    run(&mut ed, "edit.undo", json!({}));
    let xml = theme(&ed.save().expect("save"));
    assert!(xml.contains(r#"<a:clrScheme name="Office">"#), "{xml}");
    assert!(xml.contains(r#"<a:accent1><a:srgbClr val="4F81BD"/></a:accent1>"#));
    run(&mut ed, "edit.redo", json!({}));
    let xml = theme(&ed.save().expect("save"));
    assert!(xml.contains(r#"<a:clrScheme name="Grayscale">"#), "{xml}");
}

#[test]
fn catches_unknown_scheme_or_bad_colour_accepted() {
    // Catches: a typo saved as a scheme name with no colours, or a colour that is not a hex value.
    let mut ed = PptxEditor::open(DECK).expect("open");
    for (id, args) in [
        ("design.colors", json!({"scheme": "Plaid"})),
        ("design.colors", json!({"colors": {"accent9": "#000000"}})),
        ("design.colors", json!({"colors": {"accent1": "blue"}})),
        ("design.fonts", json!({"heading": "Arial"})),
        ("design.fonts", json!({"scheme": "Comic"})),
    ] {
        assert!(ed.dispatch_command(id, &args).is_err(), "{id} {args}");
    }
    assert!(ed.session.host.theme_variant.is_none());
}

#[test]
fn catches_a_theme_applying_only_half_or_taking_two_undo_steps() {
    // Catches: Design > Themes setting the colours without the fonts (or the other way round), taking two undo steps,
    // every built-in theme not naming a real colour and font set, or an unknown theme taken instead of refused.
    for (name, colors, fonts) in nitro_xml_pptx::edit::theme_variant::BUILTIN_THEMES {
        assert!(
            nitro_xml_pptx::edit::theme_variant::builtin_theme(name).is_some(),
            "{name}: {colors} / {fonts}"
        );
    }
    let mut ed = PptxEditor::open(DECK).expect("open");
    let before = theme(&ed.save().expect("save"));
    run(&mut ed, "design.theme", json!({"theme": "ocean"}));
    let xml = theme(&ed.save().expect("save"));
    assert!(xml.contains(r#"<a:clrScheme name="Blue">"#), "{xml}");
    assert!(
        xml.contains(r#"<a:fontScheme name="Century Gothic">"#),
        "{xml}"
    );
    assert_eq!(
        Presentation::open(&ed.save().expect("save"))
            .expect("reopen")
            .theme_scheme_names(),
        (Some("Blue"), Some("Century Gothic"))
    );
    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    assert_eq!(
        theme(&ed.save().expect("save")),
        before,
        "one undo puts the deck's own theme back"
    );
    assert!(ed
        .dispatch_command("design.theme", &json!({"theme": "Nope"}))
        .is_err());
    assert!(ed.dispatch_command("design.theme", &json!({})).is_err());
}
