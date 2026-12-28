// SPDX-License-Identifier: MIT
//! What a slide paints for a shape that is no plain box: preset outlines, freeforms, flips, shadows, and the text and
//! line laid over the fill.
mod common;
use common::{deck_with, inside, painted, slide_xml, Painted};
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::json;

/// A `p:sp` 200 by 100 px with `geom`, a blue fill, a 2 px red line, `sp_pr` after them, and the text `text`.
fn shape(xfrm: &str, geom: &str, sp_pr: &str, text: &str) -> Vec<u8> {
    deck_with(&format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="9" name="It"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm {xfrm}><a:off x="914400" y="914400"/><a:ext cx="1905000" cy="952500"/></a:xfrm>{geom}<a:solidFill><a:srgbClr val="4472C4"/></a:solidFill><a:ln w="19050"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill>{sp_pr}</p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>"#
    ))
}

fn preset(name: &str) -> String {
    format!(r#"<a:prstGeom prst="{name}"><a:avLst/></a:prstGeom>"#)
}

fn parts(bytes: &[u8]) -> (Painted, Vec<Painted>) {
    let all = painted(bytes);
    let root = all
        .iter()
        .find(|e| e.attr("data-pptx-name") == Some("It"))
        .expect("the shape")
        .clone();
    let within = inside(&all, root.id);
    (root, within)
}

fn fill(parts: &[Painted]) -> &Painted {
    parts
        .iter()
        .find(|e| e.style("clip-path").is_some())
        .expect("a fill cut to the outline")
}

fn line(parts: &[Painted]) -> &Painted {
    parts
        .iter()
        .find(|e| e.text.contains("stroke=\"#FF0000\""))
        .expect("the line")
}

// Catches: a freeform painted as a filled rectangle, which is what every drawn logo, icon and map in a deck was.
#[test]
fn a_freeform_is_painted_with_its_own_outline() {
    let geom = r#"<a:custGeom><a:avLst/><a:gdLst/><a:rect l="0" t="0" r="r" b="b"/><a:pathLst><a:path w="20" h="10"><a:moveTo><a:pt x="10" y="0"/></a:moveTo><a:lnTo><a:pt x="20" y="10"/></a:lnTo><a:lnTo><a:pt x="0" y="10"/></a:lnTo><a:close/></a:path></a:pathLst></a:custGeom>"#;
    let (_, parts) = parts(&shape("", geom, "</a:ln>", "Hi"));
    let d = "M 100 0 L 200 100 L 0 100 Z";
    let fill = fill(&parts);
    assert_eq!(
        fill.style("clip-path"),
        Some(format!("path(evenodd, '{d}')").as_str())
    );
    assert_eq!(fill.style("background-color"), Some("#4472C4"));
    assert!(line(&parts).text.contains(&format!("d=\"{d}\"")));
}

// Catches: the line, the shadow and the text cut off with the fill, because the clip was on the shape itself.
#[test]
fn only_the_fill_is_cut_to_the_outline() {
    let shadow = r#"</a:ln><a:effectLst><a:outerShdw blurRad="38100" dist="38100" dir="0"><a:srgbClr val="000000"/></a:outerShdw></a:effectLst>"#;
    let (root, parts) = parts(&shape("", &preset("heart"), shadow, "Hi"));
    assert_eq!(root.style("clip-path"), None);
    assert_eq!(root.style("overflow"), None);
    assert_eq!(root.style("background-color"), None);
    // A box shadow would be a rectangle behind a heart.
    assert_eq!(root.style("box-shadow"), None);
    let cast = parts
        .iter()
        .find(|e| e.style("filter").is_some())
        .expect("a shadow");
    assert_eq!(
        cast.style("filter"),
        Some("drop-shadow(4px 0px 2px #000000)")
    );
    let fill = fill(&parts);
    assert_eq!(fill.parent, cast.id);
    assert_eq!(line(&parts).parent, cast.id);
    let text = parts
        .iter()
        .find(|e| e.attr("class") == Some("pptxv-text"))
        .expect("text");
    assert_eq!(text.parent, root.id);
    // The layers under it are positioned: text that is not would be painted first, and hidden.
    assert_eq!(text.style("position"), Some("relative"));
    // Clicks land on the heart and on its text, not on the empty corners of its frame.
    assert_eq!(root.style("pointer-events"), Some("none"));
    assert_eq!(fill.style("pointer-events"), Some("auto"));
    let para = parts
        .iter()
        .find(|e| e.attr("class") == Some("pptxv-para"))
        .expect("paragraph");
    assert_eq!(para.style("pointer-events"), Some("auto"));
}

// Catches: a flipped arrow pointing the wrong way, its text mirrored with it, or left in the arrow's old text box.
#[test]
fn a_flip_turns_the_drawing_and_not_the_text() {
    let pad = |parts: &[Painted]| {
        let text = parts
            .iter()
            .find(|e| e.attr("class") == Some("pptxv-text"))
            .expect("text")
            .clone();
        let sides = (text.px("padding-left"), text.px("padding-right"));
        (sides, text.style("transform").map(str::to_owned))
    };
    let plain = parts(&shape("", &preset("homePlate"), "</a:ln>", "Hi")).1;
    let ((left, right), turned) = pad(&plain);
    assert!(right > left && turned.is_none());

    let (root, flipped) = parts(&shape(
        r#"flipH="1""#,
        &preset("homePlate"),
        "</a:ln>",
        "Hi",
    ));
    let drawing = flipped
        .iter()
        .find(|e| e.style("transform") == Some("scale(-1,1)"))
        .expect("a mirrored drawing");
    assert_eq!(drawing.parent, root.id);
    assert_eq!(fill(&flipped).parent, drawing.id);
    assert_eq!(pad(&flipped), ((right, left), None));

    // PowerPoint turns the text of a shape flipped top to bottom upside down.
    let upside = parts(&shape(
        r#"flipV="1""#,
        &preset("homePlate"),
        "</a:ln>",
        "Hi",
    ))
    .1;
    assert_eq!(pad(&upside).1.as_deref(), Some("rotate(180deg)"));
}

// Catches: a line callout, a bracket or an arc drawn as a closed, filled box, and an arc without its arrowhead.
#[test]
fn open_lines_stay_open() {
    let (_, bracket) = parts(&shape("", &preset("leftBracket"), "</a:ln>", ""));
    assert!(!line(&bracket).text.contains('Z'));
    let arrow = r#"<a:tailEnd type="triangle"/></a:ln>"#;
    let (_, arc) = parts(&shape("", &preset("arc"), arrow, ""));
    let line = &line(&arc).text;
    // A quarter turn, from the top to the right.
    assert!(
        line.contains("d=\"M 100 0 A 100 50 0 0 1 200 50\""),
        "{line}"
    );
    assert!(line.contains("marker-end=") && !line.contains("marker-start="));
}

// Catches: cylinders and snipped or partly rounded rectangles drawn as rounded boxes, and a cube in one flat colour.
#[test]
fn presets_are_not_stood_in_for_by_rounded_boxes() {
    for name in ["can", "snip1Rect", "round1Rect", "round2SameRect"] {
        let (root, parts) = parts(&shape("", &preset(name), "</a:ln>", ""));
        assert_eq!(root.style("border-radius"), None, "{name}");
        assert!(fill(&parts).style("clip-path").is_some());
    }
    let (_, cube) = parts(&shape("", &preset("cube"), "</a:ln>", ""));
    assert!(fill(&cube).text.contains("fill-opacity"));
}

// Catches: the words on a shape filled with a picture missing from the slide.
#[test]
fn a_shape_filled_with_a_picture_keeps_its_text() {
    let xml = r#"<p:sp><p:nvSpPr><p:cNvPr id="9" name="It"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1905000" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:blipFill><a:blip r:embed="rId9"/><a:stretch><a:fillRect/></a:stretch></a:blipFill></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Caption</a:t></a:r></a:p></p:txBody></p:sp>"#;
    let (root, parts) = parts(&deck_with(xml));
    assert_eq!(root.attr("data-pptx-kind"), Some("shape"));
    assert!(parts.iter().any(|e| e.text == "Caption"));
}

// Catches: Insert > Left Brace filling the area beside the brace.
#[test]
fn an_inserted_brace_is_a_line_without_a_fill() {
    let mut ed = PptxEditor::open(&deck_with("")).expect("open");
    let brace = json!({ "id": "b", "shapeType": "leftBrace", "officeStyle": true });
    ed.dispatch_command("insert.shape", &brace).expect("insert");
    let xml = slide_xml(&ed.save().expect("save"));
    let sp = &xml[xml.find("prst=\"leftBrace\"").expect("brace")..];
    assert!(
        sp.contains("<a:noFill/>") && sp.contains("<a:ln w=\"12700\""),
        "{sp}"
    );
}
