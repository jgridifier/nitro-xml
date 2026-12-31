// SPDX-License-Identifier: MIT
//! An empty paragraph holds the format of the text to come on its end mark (`a:endParaRPr`), as PowerPoint saves an
//! emptied or formatted box: what is typed there takes it, on the slide's shapes as in table cells.
mod common;

use common::{deck_with, slide_xml, sp};
use nitro_xml_pptx::edit::range::style_at;
use nitro_xml_pptx::editor::{shape_font_state, PptxEditor};
use serde_json::{json, Value};

const BOX: &str = r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#;

/// Slide 1 with one box holding `paras`, and the box's id.
fn open(paras: &str) -> (PptxEditor, String) {
    let deck = deck_with(&sp(2, "Box", BOX, (4_000_000, 1_000_000), paras));
    let ed = PptxEditor::open(&deck).expect("open");
    let id = ed.session.host.slides[0].elements[0].id.clone();
    (ed, id)
}

fn run(ed: &mut PptxEditor, id: &str, command: &str, mut args: Value) {
    args["slideIndex"] = json!(0);
    args["elementId"] = json!(id);
    ed.dispatch_command(command, &args)
        .unwrap_or_else(|e| panic!("{command}: {e}"));
}

/// The saved paragraphs of the box.
fn saved(ed: &mut PptxEditor) -> String {
    let xml = slide_xml(&ed.save().expect("save"));
    let from = xml.find("<a:lstStyle/>").expect("text") + "<a:lstStyle/>".len();
    xml[from..xml.find("</p:txBody>").expect("end")].to_owned()
}

#[test]
fn typed_text_takes_a_theme_colour_and_font_but_not_a_link() {
    // Catches: text typed in an empty box losing a theme colour, a typeface or spacing the box holds, or turning into a
    // link because the text deleted there was one.
    let look =
        r#"<a:solidFill><a:schemeClr val="accent2"/></a:solidFill><a:latin typeface="Georgia"/>"#;
    let (mut ed, id) = open(&format!(
        r#"<a:p><a:endParaRPr lang="en-US" spc="300" sz="2000">{look}<a:hlinkClick r:id="rId9"/></a:endParaRPr></a:p>"#
    ));
    run(&mut ed, &id, "setShapeText", json!({ "text": "New" }));
    let out = saved(&mut ed);
    let typed = format!(
        r#"<a:r><a:rPr lang="en-US" spc="300" sz="2000">{look}</a:rPr><a:t>New</a:t></a:r>"#
    );
    assert!(out.contains(&typed), "{out}");
}

#[test]
fn each_empty_paragraph_gives_its_own_format_and_text_after_a_run_keeps_the_runs() {
    // Catches: the end mark of one paragraph used for another, or used over the run the text was typed after.
    let (mut ed, id) = open(concat!(
        r#"<a:p><a:r><a:rPr lang="en-US" sz="1200"/><a:t>One</a:t></a:r><a:endParaRPr lang="en-US" sz="6000"/></a:p>"#,
        r#"<a:p><a:endParaRPr b="1" lang="en-US" sz="4000"/></a:p>"#,
    ));
    run(
        &mut ed,
        &id,
        "setShapeText",
        json!({ "text": "One more\nTwo" }),
    );
    let out = saved(&mut ed);
    for typed in [
        r#"<a:r><a:rPr lang="en-US" sz="1200"/><a:t>One more</a:t></a:r>"#,
        r#"<a:r><a:rPr b="1" lang="en-US" sz="4000"/><a:t>Two</a:t></a:r>"#,
    ] {
        assert!(out.contains(typed), "{typed} not in {out}");
    }
}

#[test]
fn a_format_changed_after_typing_wins_over_the_one_the_box_held() {
    // Catches: Bold turned off, or a new size or colour, on text typed in an empty box undone by the box's own format,
    // also once the edit added a paragraph.
    for text in ["New", "New\nline"] {
        let (mut ed, id) = open(
            r#"<a:p><a:endParaRPr b="1" lang="en-US" sz="3200"><a:solidFill><a:schemeClr val="accent2"/></a:solidFill></a:endParaRPr></a:p>"#,
        );
        run(&mut ed, &id, "setShapeText", json!({ "text": text }));
        run(
            &mut ed,
            &id,
            "setShapeRangeStyle",
            json!({ "from": 0, "to": 3, "bold": false, "fontSize": 16.0, "color": "#FF0000" }),
        );
        let out = saved(&mut ed);
        let run = &out[..out.find("<a:t>New</a:t>").expect("text")];
        assert!(!run.contains(r#"b="1""#), "{out}");
        assert!(run.contains(r#"sz="1200""#), "{out}");
        assert!(run.contains(r#"<a:srgbClr val="FF0000"/>"#), "{out}");
        assert!(!run.contains("schemeClr"), "{out}");
    }
}

#[test]
fn a_box_that_holds_no_format_stays_plain_and_is_not_rewritten() {
    // Catches: an inherited size written on text typed in an unformatted placeholder (it would stop following the
    // layout), and an empty paragraph changed by an edit elsewhere.
    let (mut ed, id) = open(r#"<a:p><a:endParaRPr lang="en-US"/></a:p>"#);
    run(&mut ed, &id, "setShapeText", json!({ "text": "Plain" }));
    let out = saved(&mut ed);
    assert!(
        out.contains(r#"<a:r><a:rPr lang="en-US"/><a:t>Plain</a:t></a:r>"#),
        "{out}"
    );

    let empty = r#"<a:p><a:endParaRPr b="1" lang="en-US" sz="3200"/></a:p>"#;
    let (mut ed, id) = open(empty);
    run(&mut ed, &id, "patchShapeGeometry", json!({ "x": 40.0 }));
    assert_eq!(saved(&mut ed), empty);
}

#[test]
fn the_ribbon_shows_what_the_empty_box_holds() {
    // Catches: Home > Font showing the default size, and Bold not pressed (so pressing it turned nothing off), with the
    // cursor in an empty bold 32 pt box.
    let (ed, id) = open(r#"<a:p><a:endParaRPr b="1" lang="en-US" sz="3200"/></a:p>"#);
    let (_, size) = shape_font_state(&ed.session, 0, &[&id], Some((0, 0)));
    assert_eq!(size, Some(32.0));
    let el = &ed.session.host.slides[0].elements[0];
    assert!(style_at(el, 0).bold);
}
