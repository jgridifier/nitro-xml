// SPDX-License-Identifier: MIT
//! Insert > Equation and equations from desktop PowerPoint (#1441).

use std::io::{Cursor, Read, Write};

use nitro_xml_pptx::editor::PptxEditor;
use serde_json::json;

const BASE: &[u8] = include_bytes!("../../../../fixtures/generated/pptx/painter_equation.pptx");

fn sp(id: u32, name: &str, body: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{}" y="0"/><a:ext cx="900000" cy="400000"/></a:xfrm></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p>{body}</a:p></p:txBody></p:sp>"#,
        id * 100_000
    )
}

/// The painter fixture with three shapes: text, an equation as PowerPoint saves one (in `mc:AlternateContent`), text.
fn deck_with_saved_equation() -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(Cursor::new(BASE)).expect("zip");
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).expect("entry");
        let name = f.name().expect("name").to_string();
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).expect("read");
        if name == "ppt/slides/slide1.xml" {
            let s = String::from_utf8(bytes).expect("utf8");
            let eq = r#"<a14:m><m:oMathPara><m:oMath><m:f><m:num><m:r><a:rPr lang="en-US" i="1"><a:latin typeface="Cambria Math"/></a:rPr><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f></m:oMath></m:oMathPara></a14:m>"#;
            let alt = format!(
                r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" Requires="a14">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>"#,
                sp(3, "Eq", eq),
                sp(3, "Eq", r#"<a:r><a:t>a/b</a:t></a:r>"#)
            );
            let start = s.find("<p:sp>").expect("sp");
            let end = s.find("</p:spTree>").expect("tree");
            let slide = format!(
                "{}{}{alt}{}{}",
                &s[..start],
                sp(2, "One", "<a:r><a:t>one</a:t></a:r>"),
                sp(4, "Two", "<a:r><a:t>two</a:t></a:r>"),
                &s[end..]
            );
            bytes = slide.into_bytes();
        }
        out.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
            .expect("start");
        out.write_all(&bytes).expect("write");
    }
    out.finish().expect("finish").into_inner()
}

fn slide_xml(pptx: &[u8]) -> String {
    let mut pkg = nitro_xml_opc::opc::Package::open(pptx).expect("package");
    pkg.text("ppt/slides/slide1.xml")
        .expect("read")
        .expect("slide")
        .to_owned()
}

// Catches: a slide holding an equation from desktop PowerPoint failing to save after any edit on it (the writer
// counted the slide's shapes without the one inside mc:AlternateContent, so every later shape pointed one past), and
// the equation or its Fallback lost or left behind when the shape moves.
#[test]
fn catches_slide_with_saved_equation_not_saving() {
    let mut ed = PptxEditor::open(&deck_with_saved_equation()).expect("open");
    let els = &ed.session.host.slides[0].elements;
    assert_eq!(els.len(), 3);
    let eq = els[1].equation.clone().expect("the equation shape is one");
    assert_eq!(eq.linear, "a/b");
    assert_eq!(els[1].text.as_deref(), Some("a/b"));
    let two = els[2].id.clone();
    let eq_id = els[1].id.clone();
    ed.session
        .host
        .set_shape_text(0, Some(&two), None, "TWO")
        .expect("type");
    ed.session
        .host
        .patch_geometry(
            0,
            Some(&eq_id),
            None,
            nitro_xml_pptx::edit::host::GeometryPatch {
                x: Some(200.0),
                ..Default::default()
            },
        )
        .expect("move");
    let saved = ed.save().expect("a slide with an equation saves");
    let xml = slide_xml(&saved);
    assert!(xml.contains("<a:t>TWO</a:t>"), "{xml}");
    assert_eq!(xml.matches("<mc:AlternateContent").count(), 1, "{xml}");
    assert!(xml.contains("<a14:m><m:oMathPara"), "{xml}");
    // Both branches moved together.
    assert_eq!(xml.matches(r#"<a:off x="1905000""#).count(), 2, "{xml}");
    let again = PptxEditor::open(&saved).expect("reopen");
    let els = &again.session.host.slides[0].elements;
    assert_eq!(els.len(), 3);
    assert_eq!(
        els[1].equation.as_ref().map(|q| q.linear.as_str()),
        Some("a/b")
    );
    assert_eq!(els[2].text.as_deref(), Some("TWO"));
}

// Catches: Insert > Equation not saving a real Office equation (Choice with a14:m, Fallback with the linear text), the
// equation not coming back as one on reopen, editing it (by command or by typing in it) not changing it, a built-in
// name not found, an empty equation going in, and undo leaving the box.
#[test]
fn catches_inserted_equation_not_real() {
    let mut ed = PptxEditor::open(BASE).expect("open");
    let n = ed.session.host.slides[0].elements.len();
    assert!(ed
        .dispatch_command("insert.equation", &json!({ "linear": " " }))
        .is_err_and(|e| e.to_string().contains("equation_empty")));
    assert!(ed
        .dispatch_command("insert.equation", &json!({ "builtin": "Nope" }))
        .is_err_and(|e| e.to_string().contains("equation_builtin")));
    assert!(ed
        .dispatch_command("equation.edit", &json!({ "linear": "x" }))
        .is_err());
    ed.dispatch_command(
        "insert.equation",
        &json!({ "builtin": "quadratic formula" }),
    )
    .expect("insert");
    assert_eq!(ed.session.host.slides[0].elements.len(), n + 1);
    let xml = slide_xml(&ed.save().expect("save"));
    assert!(
        xml.contains(r#"<mc:Choice Requires="a14""#) || xml.contains("Requires=\"a14\""),
        "{xml}"
    );
    assert!(xml.contains("<a14:m><m:oMathPara"), "{xml}");
    assert!(xml.contains("<m:rad>") && xml.contains("<m:f>"), "{xml}");
    assert!(
        xml.contains("<a:t>x=(-b±√(b^2-4ac))/2a</a:t>"),
        "fallback text: {xml}"
    );

    ed.dispatch_command("equation.edit", &json!({ "linear": "E=mc^2" }))
        .expect("edit");
    let saved = ed.save().expect("save");
    let reopened = PptxEditor::open(&saved).expect("reopen");
    let q = reopened.session.host.slides[0]
        .elements
        .iter()
        .find_map(|e| e.equation.clone())
        .expect("an equation");
    assert_eq!(q.linear, "E=mc^2");
    assert!(q.display);

    // Typing in the equation is editing its linear text.
    let id = ed.session.host.slides[0].elements[n].id.clone();
    ed.session
        .host
        .set_shape_text(0, Some(&id), None, "a^2+b^2=c^2")
        .expect("type");
    let xml = slide_xml(&ed.save().expect("save"));
    assert!(xml.contains("<m:sSup>") && !xml.contains("mc^2"), "{xml}");

    ed.dispatch_command("edit.undo", &json!(null))
        .expect("undo edit");
    ed.dispatch_command("edit.undo", &json!(null))
        .expect("undo insert");
    assert_eq!(ed.session.host.slides[0].elements.len(), n);
}
