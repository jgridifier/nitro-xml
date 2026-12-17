// SPDX-License-Identifier: MIT
//! Insert > Link (#558): the selected text links to a web or mail address through an external hyperlink rel, one undo
//! step, and Remove Link takes it off again.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id} {args}: {e}"));
}

fn part(ed: &mut PptxEditor, name: &str) -> String {
    let saved = ed.save().expect("save");
    Package::open(&saved)
        .expect("package")
        .text(name)
        .unwrap()
        .unwrap_or_default()
        .to_owned()
}

/// The last `p:sp` of the slide: the shape the test inserted.
fn last_shape(xml: &str) -> String {
    let at = xml.rfind("<p:sp>").expect("a shape");
    xml[at..at + xml[at..].find("</p:sp>").unwrap()].to_owned()
}

/// The `r:id` of the run whose text is `text`, if it links.
fn link_of(sp: &str, text: &str) -> Option<String> {
    let end = sp.find(&format!(">{text}</a:t>"))?;
    let run = &sp[sp[..end].rfind("<a:r>")?..end];
    let at = run.find("<a:hlinkClick r:id=\"")? + "<a:hlinkClick r:id=\"".len();
    Some(run[at..at + run[at..].find('"')?].to_owned())
}

#[test]
fn catches_link_missing_its_rel_reaching_other_text_or_taking_several_undo_steps() {
    // Catches: Insert > Link writing a:hlinkClick with no matching TargetMode="External" hyperlink rel (PowerPoint
    // repairs the file), linking the whole paragraph instead of the selected characters, a bare www. address saved
    // without a scheme, an & in the address left unescaped in the rels, Remove Link leaving the a:hlinkClick, or the
    // link taking more than one undo step.
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(
        &mut ed,
        "insert.text-box",
        json!({ "text": "See the report now" }),
    );
    let before = part(&mut ed, "ppt/slides/slide1.xml");
    run(
        &mut ed,
        "insert.link",
        json!({ "url": "www.example.com/q?a=1&b=2", "rangeFrom": 8, "rangeTo": 14 }),
    );
    let xml = part(&mut ed, "ppt/slides/slide1.xml");
    let sp = last_shape(&xml);
    let id = link_of(&sp, "report").unwrap_or_else(|| panic!("report links: {sp}"));
    assert!(link_of(&sp, "See the ").is_none(), "{sp}");
    assert!(link_of(&sp, " now").is_none(), "{sp}");
    let rels = part(&mut ed, "ppt/slides/_rels/slide1.xml.rels");
    assert!(
        rels.contains(&format!(
            r#"Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://www.example.com/q?a=1&amp;b=2" TargetMode="External""#
        )),
        "{rels}"
    );
    // A second save keeps one rel per address.
    assert_eq!(
        part(&mut ed, "ppt/slides/_rels/slide1.xml.rels")
            .matches(&id)
            .count(),
        1
    );

    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    assert_eq!(
        part(&mut ed, "ppt/slides/slide1.xml"),
        before,
        "one undo takes the link off"
    );
    ed.dispatch_command("edit.redo", &Value::Null)
        .expect("redo");

    // Remove Link with the shape selected unlinks all its text too.
    run(&mut ed, "insert.link", json!({ "remove": true }));
    let sp = last_shape(&part(&mut ed, "ppt/slides/slide1.xml"));
    assert!(!sp.contains("hlinkClick"), "{sp}");
}

#[test]
fn catches_a_selected_shape_or_picture_not_linking_as_a_whole_or_bad_links_taken() {
    // Catches: Insert > Link with a shape selected linking its text instead of the shape (PowerPoint puts the link on
    // p:cNvPr, so a click anywhere on the shape follows it), a picture refused (no text), a mailto: address refused,
    // Remove Link leaving the shape's link, or a javascript:/file: address, an empty address, a caret at a word's end
    // or a table cell taken.
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(&mut ed, "insert.text-box", json!({ "text": "Write to us" }));
    run(
        &mut ed,
        "insert.link",
        json!({ "value": "mailto:team@example.com" }),
    );
    let sp = last_shape(&part(&mut ed, "ppt/slides/slide1.xml"));
    assert!(
        link_of(&sp, "Write to us").is_none(),
        "the text stays plain: {sp}"
    );
    let c_nv =
        &sp[sp.find("<p:cNvPr").unwrap()..sp.find("</p:cNvPr>").expect("cNvPr has the link")];
    let at = c_nv.find("<a:hlinkClick r:id=\"").expect("hlinkClick") + 20;
    let id = &c_nv[at..at + c_nv[at..].find('"').unwrap()];
    let rels = part(&mut ed, "ppt/slides/_rels/slide1.xml.rels");
    assert!(
        rels.contains(&format!(r#"Id="{id}""#)) && rels.contains("mailto:team@example.com"),
        "{rels}"
    );
    run(&mut ed, "insert.link", json!({ "remove": true }));
    let sp = last_shape(&part(&mut ed, "ppt/slides/slide1.xml"));
    assert!(!sp.contains("hlinkClick"), "{sp}");

    // A picture links too.
    let pic = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == "picture")
        .expect("a picture")
        .id
        .clone();
    ed.select_elements([pic]);
    run(
        &mut ed,
        "insert.link",
        json!({ "url": "https://example.com/logo" }),
    );
    let xml = part(&mut ed, "ppt/slides/slide1.xml");
    let p = &xml[xml.find("<p:pic>").expect("pic")..];
    let p = &p[..p.find("</p:nvPicPr>").unwrap()];
    assert!(p.contains("<a:hlinkClick r:id="), "{p}");

    for args in [
        json!({ "url": "javascript:alert(1)" }),
        json!({ "url": "file:///etc/passwd" }),
        json!({ "url": "" }),
        json!({ "url": "https://example.com", "caretAt": 2 }),
        json!({ "url": "https://example.com", "cellRow": 0, "cellCol": 0 }),
    ] {
        assert!(
            ed.dispatch_command("insert.link", &args).is_err(),
            "refused: {args}"
        );
    }
}
