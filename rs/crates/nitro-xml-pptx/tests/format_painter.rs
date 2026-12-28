// SPDX-License-Identifier: MIT
//! What Format Painter carries from one place of a deck to another (#1471): a table cell's fill, borders and margins, a
//! text outline, a picture bullet, namespaced attributes and the theme effects of a shape.
mod common;

use common::{cells, deck_with, slide_xml, sp, table};
use nitro_xml_pptx::edit::painter::{capture, capture_cell, CaptureScope, FormatClip, PaintTarget};
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::Presentation;

const RECT: &str = r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#;

fn plain_sp(id: u32, name: &str) -> String {
    let paras = r#"<a:p><a:r><a:rPr lang="en-US" sz="1800"/><a:t>Target words</a:t></a:r></a:p>"#;
    sp(id, name, RECT, (3_000_000, 900_000), paras)
}

/// Copies `scope` of the shape `from` on slide 1 and paints it onto the shape `to`: the saved deck.
fn paint(
    bytes: &[u8],
    from: usize,
    scope: CaptureScope,
    to: usize,
    target: PaintTarget,
) -> Vec<u8> {
    let mut pres = Presentation::open(bytes).expect("open");
    let el = pres.slide(0).expect("slide").elements[from].clone();
    let mut ed = PptxEditor::open(bytes).expect("open");
    let path = ed.session.host.slides[0].path.clone();
    let clip = capture(&el, scope).expect("copy").copied_on(&path);
    // As the viewer sends it: through JSON.
    let clip = FormatClip::from_json(&clip.to_json()).expect("clip");
    let id = ed.session.host.slides[0].elements[to].id.clone();
    ed.session
        .host
        .paint_format(0, &[id], &clip, &target)
        .expect("paint");
    ed.save().expect("save")
}

/// The XML of the shape named `name`.
fn shape<'a>(xml: &'a str, name: &str) -> &'a str {
    let at = xml.find(&format!(r#"name="{name}""#)).expect("the shape");
    &xml[at..at + xml[at..].find("</p:sp>").expect("its end")]
}

#[test]
fn catches_a_painted_table_cell_missing_the_fill_borders_and_margins() {
    // Catches: Format Painter from one table cell to another carrying the text format alone: the target cell keeping its
    // own fill, borders and margins; and its text, or the cell next to it, changing.
    let source = r#"<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr algn="ctr"><a:spcBef><a:spcPts val="600"/></a:spcBef></a:pPr><a:r><a:rPr lang="en-US" sz="1400" b="1" kern="1200"><a:solidFill><a:schemeClr val="accent2"/></a:solidFill></a:rPr><a:t>From</a:t></a:r></a:p></a:txBody><a:tcPr marL="182880" marT="91440" anchor="ctr"><a:lnB w="38100"><a:solidFill><a:srgbClr val="C00000"/></a:solidFill><a:prstDash val="dash"/></a:lnB><a:solidFill><a:schemeClr val="accent1"><a:lumMod val="40000"/><a:lumOff val="60000"/></a:schemeClr></a:solidFill></a:tcPr></a:tc>"#;
    let plain = r#"<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="1800"/><a:t>To</a:t></a:r></a:p></a:txBody><a:tcPr/></a:tc>"#;
    let bytes = deck_with(&table(
        "<a:tblPr/>",
        &format!(
            r#"<a:tr h="370840">{source}{plain}</a:tr><a:tr h="370840">{plain}{plain}</a:tr>"#
        ),
    ));
    let mut pres = Presentation::open(&bytes).expect("open");
    let painted_id = pres.slide(0).expect("slide").elements[0].id.clone();
    let tc = pres
        .table_cell_xml(0, &painted_id, (0, 0))
        .expect("read")
        .expect("the cell");
    let mut ed = PptxEditor::open(&bytes).expect("open");
    let id = ed.session.host.slides[0].elements[0].id.clone();
    let clip = capture_cell(&tc, Some((1, 1))).expect("copy");
    let clip = FormatClip::from_json(&clip.to_json()).expect("clip");
    let target = PaintTarget {
        range: Some((0, 2)),
        word: false,
        cell: Some((1, 1)),
        cells: None,
    };
    ed.session
        .host
        .paint_format(0, &[id], &clip, &target)
        .expect("paint");
    let tcs = cells(&ed.save().expect("save"));
    let to = &tcs[3];
    for part in [
        r#"marL="182880""#,
        r#"marT="91440""#,
        r#"w="38100""#,
        r#"<a:srgbClr val="C00000"/>"#,
        r#"<a:prstDash val="dash"/>"#,
        r#"<a:schemeClr val="accent1"><a:lumMod val="40000"/><a:lumOff val="60000"/></a:schemeClr>"#,
        r#"<a:schemeClr val="accent2"/>"#,
        r#"algn="ctr""#,
        r#"<a:spcPts val="600"/>"#,
        r#"kern="1200""#,
        r#"b="1""#,
        "<a:t>To</a:t>",
    ] {
        assert!(to.contains(part), "missing {part}: {to}");
    }
    assert!(
        !tcs[2].contains("accent1") && !tcs[2].contains("marL"),
        "{}",
        tcs[2]
    );
    assert!(tcs[0].contains("<a:t>From</a:t>") && tcs[0].contains(r#"marL="182880""#));
}

#[test]
fn catches_a_painted_text_outline_or_namespaced_attribute_lost() {
    // Catches: Format Painter leaving out the outline of the copied text, or any colour or effect that carries an
    // attribute of another namespace (what newer PowerPoint versions write).
    let source = sp(
        2,
        "From",
        RECT,
        (3_000_000, 900_000),
        r#"<a:p><a:r><a:rPr lang="en-US" sz="4000"><a:ln w="12700"><a:solidFill><a:srgbClr val="00B050"/></a:solidFill></a:ln><a:solidFill><a:schemeClr val="accent3" xmlns:x="urn:example" x:mark="7"/></a:solidFill></a:rPr><a:t>Outlined</a:t></a:r></a:p>"#,
    );
    let bytes = deck_with(&format!("{source}{}", plain_sp(3, "To")));
    let word = PaintTarget {
        range: Some((0, 6)),
        word: true,
        cell: None,
        cells: None,
    };
    let saved = paint(&bytes, 0, CaptureScope::Text(Some((2, 2))), 1, word);
    let xml = slide_xml(&saved);
    let to = shape(&xml, "To");
    let run = &to[to.find("<a:r>").expect("run")..to.find("<a:t>Target").expect("the word")];
    assert!(
        run.contains(
            r#"<a:ln w="12700"><a:solidFill><a:srgbClr val="00B050"/></a:solidFill></a:ln>"#
        ),
        "{run}"
    );
    assert!(
        run.contains(r#"mark="7""#) && run.contains("urn:example"),
        "{run}"
    );
    // The outline comes before the fill, as the schema has it, and the other word has neither.
    assert!(run.find("<a:ln ") < run.find("accent3"), "{run}");
    let rest = &to[to.find("<a:t>Target").expect("the word")..];
    assert!(
        !rest.contains("<a:ln ") && !rest.contains("accent3"),
        "{rest}"
    );
}

#[test]
fn catches_a_painted_picture_bullet_lost_or_left_pointing_at_nothing() {
    // Catches: Format Painter turning a picture bullet into no bullet on the same slide, or, on another slide, writing a
    // picture reference that slide does not have (PowerPoint then repairs the file).
    let source = sp(
        2,
        "From",
        RECT,
        (3_000_000, 900_000),
        r#"<a:p><a:pPr marL="342900" indent="-342900"><a:buBlip><a:blip r:embed="rId3"/></a:buBlip></a:pPr><a:r><a:rPr lang="en-US" sz="1800"/><a:t>Point</a:t></a:r></a:p>"#,
    );
    let bytes = deck_with(&format!("{source}{}", plain_sp(3, "To")));
    let saved = paint(&bytes, 0, CaptureScope::Shape, 1, PaintTarget::default());
    let xml = slide_xml(&saved);
    let to = shape(&xml, "To");
    assert!(
        to.contains(r#"<a:buBlip><a:blip r:embed="rId3"/></a:buBlip>"#),
        "{to}"
    );

    let mut pres = Presentation::open(&bytes).expect("open");
    let el = pres.slide(0).expect("slide").elements[0].clone();
    let clip = capture(&el, CaptureScope::Shape)
        .expect("copy")
        .copied_on("ppt/slides/slide9.xml");
    let mut ed = PptxEditor::open(&bytes).expect("open");
    let id = ed.session.host.slides[0].elements[1].id.clone();
    ed.session
        .host
        .paint_format(0, &[id], &clip, &PaintTarget::default())
        .expect("paint");
    let xml = slide_xml(&ed.save().expect("save"));
    let to = shape(&xml, "To");
    assert!(!to.contains("buBlip") && to.contains("<a:buChar"), "{to}");
}

#[test]
fn catches_a_shapes_theme_effects_not_painted() {
    // Catches: Format Painter dropping the shadow a shape takes from the theme (`p:style/a:effectRef`), or leaving the
    // target's own one when the source has none.
    let style = |idx: u32| {
        format!(
            r#"<p:style><a:lnRef idx="1"><a:schemeClr val="accent1"/></a:lnRef><a:fillRef idx="3"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="{idx}"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></p:style>"#
        )
    };
    let with =
        |shape: String, idx: u32| shape.replace("<p:txBody>", &format!("{}<p:txBody>", style(idx)));
    let bytes = deck_with(&format!(
        "{}{}{}",
        with(plain_sp(2, "Shadow"), 2),
        plain_sp(3, "NoStyle"),
        with(plain_sp(4, "Flat"), 0)
    ));
    let saved = paint(&bytes, 0, CaptureScope::Shape, 1, PaintTarget::default());
    let xml = slide_xml(&saved);
    assert!(
        shape(&xml, "NoStyle").contains(r#"<a:effectRef idx="2">"#),
        "{xml}"
    );
    let saved = paint(&bytes, 2, CaptureScope::Shape, 0, PaintTarget::default());
    let xml = slide_xml(&saved);
    assert!(
        shape(&xml, "Shadow").contains(r#"<a:effectRef idx="0""#),
        "{xml}"
    );
    assert!(!shape(&xml, "Shadow").contains(r#"<a:effectRef idx="2">"#));
}
