// SPDX-License-Identifier: MIT
//! PowerPoint polish (#1214): the Line Spacing menu's values and Hide Slide, through the editor and the saved package.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

/// Two slides; slide 1 is "Title and Content" with a title and a body.
const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn part(bytes: &[u8], name: &str) -> String {
    Package::open(bytes)
        .expect("open")
        .text(name)
        .expect("read")
        .unwrap_or_else(|| panic!("no part {name}"))
        .to_owned()
}

fn run(ed: &mut PptxEditor, id: &str, args: Value) -> Result<(), String> {
    ed.dispatch_command(id, &args).map_err(|e| e.to_string())
}

/// The `a:lnSpc/a:spcPct` value of each `a:p` of the text body that holds "one", in order (`None` where it has none).
fn spacings(saved: &[u8]) -> Vec<Option<u32>> {
    let xml = part(saved, "ppt/slides/slide1.xml");
    let at = xml.find("<a:t>one</a:t>").expect("the edited text");
    let start = xml[..at].rfind("<p:txBody>").expect("body start");
    let end = at + xml[at..].find("</p:txBody>").expect("body end");
    xml[start..end]
        .split("<a:p>")
        .skip(1)
        .map(|p| {
            let m = p.find("<a:lnSpc><a:spcPct val=\"")? + "<a:lnSpc><a:spcPct val=\"".len();
            p[m..m + p[m..].find('"')?].parse().ok()
        })
        .collect()
}

/// Select the first shape of slide 1 that holds text and give it three paragraphs.
fn three_paragraphs(ed: &mut PptxEditor) -> String {
    let id = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.text.as_deref().is_some_and(|t| !t.is_empty()))
        .map(|e| e.id.clone())
        .expect("a text shape");
    run(
        ed,
        "setShapeText",
        json!({ "slideIndex": 0, "elementId": id, "text": "one\ntwo\nthree" }),
    )
    .expect("three paragraphs");
    ed.select_elements([id.clone()]);
    id
}

#[test]
fn catches_line_spacing_hitting_only_the_first_paragraph_or_taking_several_undo_steps() {
    // Catches: a menu pick (`home.line-spacing` with a value) writing a:lnSpc on the first paragraph only (the old cycle did), a
    // single-paragraph pick spilling onto the others, an unusable value being guessed at, or the write being more than one undo step.
    let mut ed = PptxEditor::open(DECK).expect("open");
    three_paragraphs(&mut ed);

    run(&mut ed, "home.line-spacing", json!({ "spacing": 1.15 })).expect("whole shape");
    let saved = ed.save().expect("save");
    assert_eq!(
        spacings(&saved),
        vec![Some(115_000), Some(115_000), Some(115_000)],
        "every paragraph"
    );

    run(
        &mut ed,
        "home.line-spacing",
        json!({ "spacing": 2.5, "paragraph": 1 }),
    )
    .expect("one paragraph");
    let saved = ed.save().expect("save");
    assert_eq!(
        spacings(&saved),
        vec![Some(115_000), Some(250_000), Some(115_000)],
        "only the caret's paragraph"
    );

    for bad in [
        json!({ "spacing": 0 }),
        json!({ "spacing": 10 }),
        json!({ "spacing": 1.234 }),
        json!({ "spacing": "wide" }),
        json!({ "spacing": 1.5, "paragraph": 3 }),
        json!({ "spacing": 1.5, "paragraph": "last" }),
    ] {
        run(&mut ed, "home.line-spacing", bad.clone())
            .expect_err(&format!("{bad} must be refused"));
    }
    assert_eq!(ed.save().expect("save"), saved, "a refusal changes nothing");

    run(&mut ed, "edit.undo", Value::Null).expect("undo paragraph");
    assert_eq!(spacings(&ed.save().expect("save")), vec![Some(115_000); 3]);
    run(&mut ed, "edit.undo", Value::Null).expect("undo whole");
    assert_eq!(spacings(&ed.save().expect("save")), vec![None; 3]);
    // The text edit that made the paragraphs is the only step left.
    run(&mut ed, "edit.undo", Value::Null).expect("undo text");
    assert_eq!(ed.save().expect("save"), DECK);
}

#[test]
fn catches_hide_slide_not_reaching_the_file_not_reading_back_or_not_undoing() {
    // Catches: Hide Slide not writing show="0" on p:sld, a hidden slide not reading back as hidden after reopening, a
    // second Hide Slide not showing it again (the attribute left behind), or undo leaving the slide hidden.
    let mut ed = PptxEditor::open(DECK).expect("open");
    assert!(!ed.session.host.slides[0].hidden);
    run(&mut ed, "home.hide-slide", Value::Null).expect("hide");
    let saved = ed.save().expect("save");
    let sld = part(&saved, "ppt/slides/slide1.xml");
    assert!(
        sld[..sld.find("<p:cSld").expect("cSld")].contains(" show=\"0\""),
        "p:sld carries show=0"
    );
    assert!(
        !part(&saved, "ppt/slides/slide2.xml").contains("show=\"0\""),
        "only the current slide"
    );
    let again = PptxEditor::open(&saved).expect("reopen");
    assert!(again.session.host.slides[0].hidden, "reads back hidden");
    assert!(!again.session.host.slides[1].hidden);

    run(&mut ed, "edit.undo", Value::Null).expect("undo");
    assert!(!ed.session.host.slides[0].hidden);
    assert_eq!(ed.save().expect("save"), DECK, "undo restores the file");

    run(&mut ed, "home.hide-slide", Value::Null).expect("hide again");
    run(&mut ed, "home.hide-slide", Value::Null).expect("show");
    let shown = part(&ed.save().expect("save"), "ppt/slides/slide1.xml");
    assert!(!shown.contains("show=\"0\""), "shown again: {shown}");
}
