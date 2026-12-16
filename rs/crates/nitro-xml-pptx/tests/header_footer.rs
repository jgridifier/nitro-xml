// SPDX-License-Identifier: MIT
//! Insert > Header & Footer (#1428): the date, slide number and footer placeholders. A slide number and a date that
//! updates are the layout's shapes with their fields; a fixed date and the footer are text. One undo step.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::edit::header_footer::HeaderFooterDate;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

/// Two slides (Title and Content, then Blank), neither showing a date, footer or slide number; the layouts have all
/// three placeholders.
const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) -> Result<(), String> {
    ed.dispatch_command(id, &args).map_err(|e| e.to_string())
}

fn slide_xml(bytes: &[u8], n: usize) -> String {
    let mut pkg = Package::open(bytes).expect("package");
    pkg.text(&format!("ppt/slides/slide{n}.xml"))
        .expect("read")
        .expect("slide part")
        .to_owned()
}

/// Where each `p:ph` of type `ty` starts.
fn ph_at(xml: &str, ty: &str) -> Vec<usize> {
    xml.match_indices("<p:ph ")
        .filter(|(at, _)| {
            let tag = &xml[*at..*at + xml[*at..].find('>').expect("tag end")];
            tag.contains(&format!("type=\"{ty}\""))
        })
        .map(|(at, _)| at)
        .collect()
}

/// The `p:sp` holding the `p:ph` of type `ty`, start to end.
fn placeholder(xml: &str, ty: &str) -> Option<String> {
    let at = *ph_at(xml, ty).first()?;
    let start = xml[..at].rfind("<p:sp>")?;
    let end = at + xml[at..].find("</p:sp>")? + "</p:sp>".len();
    Some(xml[start..end].to_owned())
}

#[test]
fn catches_header_footer_not_writing_live_fields_or_text() {
    // Catches: the slide number written as plain text (it would not renumber), the footer or a fixed date not saved, a
    // placeholder written twice, the change taking more than one undo step, or the saved deck not reading back.
    let mut ed = PptxEditor::open(DECK).expect("open");
    assert_eq!(
        ed.session.host.header_footer_state(0).expect("state"),
        Default::default()
    );
    run(
        &mut ed,
        "insert.header-footer",
        json!({ "slideNumber": true, "footer": "Acme Q3 review", "date": "fixed", "dateText": "December 16, 2026" }),
    )
    .expect("header and footer");
    let saved = ed.save().expect("save");
    let xml = slide_xml(&saved, 1);
    let num = placeholder(&xml, "sldNum").expect("slide number on slide 1");
    assert!(num.contains(r#"type="slidenum""#), "{num}");
    let ftr = placeholder(&xml, "ftr").expect("footer");
    assert!(ftr.contains("Acme Q3 review"), "{ftr}");
    let dt = placeholder(&xml, "dt").expect("date");
    assert!(
        dt.contains("December 16, 2026") && !dt.contains("<a:fld"),
        "{dt}"
    );
    assert_eq!(ph_at(&xml, "sldNum").len(), 1);
    // Slide 2 was not asked for.
    assert!(placeholder(&slide_xml(&saved, 2), "sldNum").is_none());

    let reopened = PptxEditor::open(&saved).expect("reopen");
    let state = reopened.session.host.header_footer_state(0).expect("state");
    assert!(state.slide_number);
    assert_eq!(state.footer.as_deref(), Some("Acme Q3 review"));
    assert_eq!(
        state.date,
        Some(HeaderFooterDate::Fixed("December 16, 2026".into()))
    );

    // Running it again with other choices changes the same shapes: the date updates now, the footer goes.
    run(
        &mut ed,
        "insert.header-footer",
        json!({ "slideNumber": true, "date": "auto" }),
    )
    .expect("again");
    let xml = slide_xml(&ed.save().expect("save"), 1);
    assert!(placeholder(&xml, "ftr").is_none(), "footer off");
    assert!(placeholder(&xml, "dt").expect("date").contains("<a:fld"));
    assert_eq!(ph_at(&xml, "dt").len(), 1);

    run(&mut ed, "edit.undo", Value::Null).expect("undo");
    let state = ed.session.host.header_footer_state(0).expect("state");
    assert_eq!(
        state.footer.as_deref(),
        Some("Acme Q3 review"),
        "one undo step"
    );
}

#[test]
fn catches_apply_to_all_showing_on_the_title_slide_or_bad_choices_changing_anything() {
    // Catches: Apply to All skipping slides, Don't show on title slide being ignored, or a malformed choice changing
    // the deck before it is refused.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let before = ed.save().expect("save");
    assert!(run(&mut ed, "insert.header-footer", json!({ "date": "fixed" })).is_err());
    assert!(run(
        &mut ed,
        "insert.header-footer",
        json!({ "applyTo": "some" })
    )
    .is_err());
    assert_eq!(ed.save().expect("save"), before, "refusals change nothing");

    run(
        &mut ed,
        "insert.header-footer",
        json!({ "slideNumber": true, "applyTo": "all", "notOnTitle": true }),
    )
    .expect("all");
    let saved = ed.save().expect("save");
    for n in 1..=ed.session.host.slides.len() {
        let title = ed.session.host.is_title_slide(n as u32 - 1);
        assert_eq!(
            placeholder(&slide_xml(&saved, n), "sldNum").is_some(),
            !title,
            "slide {n} (title slide: {title})"
        );
    }
}

#[test]
fn catches_header_footer_duplicating_or_keeping_placeholders_a_deck_already_shows() {
    // Catches: a deck that already shows a footer, date and slide number getting a second footer, keeping a slide
    // number that was turned off, or keeping the old footer text.
    const SHOWS: &[u8] =
        include_bytes!("../../../../fixtures/upstream/pptx/0c4571a8c30e_header-footer-shows.pptx");
    let mut ed = PptxEditor::open(SHOWS).expect("open");
    let state = ed.session.host.header_footer_state(0).expect("state");
    assert!(state.slide_number && state.footer.as_deref() == Some("Fixture Footer"));
    run(
        &mut ed,
        "insert.header-footer",
        json!({ "footer": "Board copy", "applyTo": "all" }),
    )
    .expect("all");
    let saved = ed.save().expect("save");
    for n in 1..=ed.session.host.slides.len() {
        let xml = slide_xml(&saved, n);
        assert_eq!(ph_at(&xml, "ftr").len(), 1, "slide {n}: one footer");
        assert!(placeholder(&xml, "ftr").unwrap().contains("Board copy"));
        assert!(!xml.contains("Fixture Footer"), "slide {n}");
        assert!(ph_at(&xml, "sldNum").is_empty(), "slide {n}: number off");
        assert!(ph_at(&xml, "dt").is_empty(), "slide {n}: date off");
    }
}
