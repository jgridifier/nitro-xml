// SPDX-License-Identifier: MIT
//! Shape Effects > Shadow, Shape Fill > Transparency and the Shape Styles gallery (#1285): saved the way PowerPoint
//! writes them, on every selected shape, as one undo step.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::edit::picture::{encode_base64, INSERTED_PNG};
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

const PLAIN: &[u8] = include_bytes!("../../../../demo/samples/deck.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id}: {e}"));
}

fn slide1(ed: &mut PptxEditor) -> String {
    let saved = ed.save().expect("save");
    let mut pkg = Package::open(&saved).expect("package");
    pkg.text("ppt/slides/slide1.xml")
        .expect("read")
        .expect("slide1")
        .to_owned()
}

/// The last two `p:sp` of the slide: the two rectangles the test added.
fn added(xml: &str) -> [&str; 2] {
    let mut all: Vec<&str> = Vec::new();
    let mut from = 0;
    while let Some(at) = xml[from..].find("<p:sp>") {
        let start = from + at;
        let end = start + xml[start..].find("</p:sp>").expect("sp end");
        all.push(&xml[start..end]);
        from = end;
    }
    assert!(all.len() >= 2, "{xml}");
    [all[all.len() - 2], all[all.len() - 1]]
}

/// Two new rectangles, both selected.
fn two_shapes() -> PptxEditor {
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    for id in ["fx-a", "fx-b"] {
        run(
            &mut ed,
            "insert.shape",
            json!({ "id": id, "shapeType": "rect" }),
        );
    }
    ed.select_elements(["fx-a".to_owned(), "fx-b".to_owned()]);
    ed
}

#[test]
fn catches_shadow_preset_not_saved_on_every_selected_shape_or_not_one_undo() {
    // Catches: Shadow landing on the first selected shape only, saved outside `a:effectLst` or after `a:ln` out of
    // schema order, the Offset: Bottom Right numbers differing from PowerPoint's, or the change taking two undos.
    let mut ed = two_shapes();
    run(
        &mut ed,
        "format.shadow",
        json!({ "value": "outer-bottom-right" }),
    );
    let xml = slide1(&mut ed);
    for shape in added(&xml) {
        let lst = &shape[shape.find("<a:effectLst>").expect("effectLst")..];
        assert!(
            lst.starts_with(
                r#"<a:effectLst><a:outerShdw blurRad="50800" dist="38100" dir="2700000" algn="tl" rotWithShape="0"><a:prstClr val="black"><a:alpha val="40000"/></a:prstClr></a:outerShdw></a:effectLst>"#
            ),
            "{shape}"
        );
        let sp_pr = &shape[shape.find("<p:spPr").unwrap()..shape.find("</p:spPr>").unwrap()];
        if let Some(ln) = sp_pr.find("<a:ln") {
            assert!(ln < sp_pr.find("<a:effectLst>").unwrap(), "{sp_pr}");
        }
    }
    run(&mut ed, "edit.undo", Value::Null);
    let xml = slide1(&mut ed);
    for shape in added(&xml) {
        assert!(!shape.contains("outerShdw"), "{xml}");
    }
}

#[test]
fn catches_no_shadow_leaving_the_style_shadow() {
    // Catches: Shadow > No Shadow writing nothing (so a shadow the theme style gives stays), an inner shadow saved as
    // an outer one or next to the old outer one, or an unknown preset accepted.
    let mut ed = two_shapes();
    run(&mut ed, "format.shadow", json!({ "value": "none" }));
    let xml = slide1(&mut ed);
    for shape in added(&xml) {
        assert!(
            shape.contains("<a:effectLst/>") || shape.contains("<a:effectLst></a:effectLst>"),
            "{shape}"
        );
    }
    run(&mut ed, "format.shadow", json!({ "value": "inner-center" }));
    let xml = slide1(&mut ed);
    let shape = added(&xml)[0];
    assert!(
        shape.contains(r#"<a:innerShdw blurRad="114300" dist="0" dir="0">"#),
        "{shape}"
    );
    assert!(!shape.contains("outerShdw"), "{shape}");
    let err = ed
        .dispatch_command("format.shadow", &json!({ "value": "sideways" }))
        .expect_err("unknown preset");
    assert!(err.to_string().contains("shadow_unknown"), "{err}");
}

#[test]
fn catches_fill_transparency_not_saved_as_alpha_on_the_fill_colour() {
    // Catches: Transparency 40% not written as `a:alpha val="60000"` on the solid fill's colour, a shape filled by
    // its theme style left opaque (no solid fill to carry the alpha), 0% leaving an alpha behind, or 140% accepted.
    let mut ed = two_shapes();
    run(&mut ed, "format.transparency", json!({ "value": "25" }));
    let xml = slide1(&mut ed);
    for shape in added(&xml) {
        let fill = &shape[shape
            .find("<a:solidFill>")
            .unwrap_or_else(|| panic!("style fill made solid: {shape}"))..];
        assert!(fill.contains(r#"<a:alpha val="75000"/>"#), "{shape}");
    }
    run(&mut ed, "home.shape-fill", json!({ "color": "00B050" }));
    run(&mut ed, "format.transparency", json!({ "value": "40" }));
    let xml = slide1(&mut ed);
    for shape in added(&xml) {
        assert!(
            shape.contains(r#"<a:solidFill><a:srgbClr val="00B050"><a:alpha val="60000"/></a:srgbClr></a:solidFill>"#),
            "{shape}"
        );
    }
    run(&mut ed, "format.transparency", json!({ "value": 0 }));
    let xml = slide1(&mut ed);
    assert!(!added(&xml)[0].contains("<a:alpha"), "{xml}");
    let err = ed
        .dispatch_command("format.transparency", &json!({ "value": "140" }))
        .expect_err("out of range");
    assert!(
        err.to_string().contains("transparency_out_of_range"),
        "{err}"
    );
}

#[test]
fn catches_shape_style_not_setting_fill_outline_text_and_shadow_together() {
    // Catches: a Shape Styles pick that sets the fill but not the outline, text colour or shadow, flattens the theme
    // colour to RGB (so a theme change no longer follows), or takes more than one undo.
    let mut ed = two_shapes();
    run(
        &mut ed,
        "format.shape-style",
        json!({ "value": "intense:accent2" }),
    );
    let xml = slide1(&mut ed);
    for shape in added(&xml) {
        assert!(
            shape.contains(r#"<a:solidFill><a:schemeClr val="accent2"><a:lumMod val="75000"/></a:schemeClr></a:solidFill>"#),
            "{shape}"
        );
        assert!(
            shape.contains("<a:ln><a:noFill/></a:ln>") || shape.contains("<a:noFill/></a:ln>"),
            "{shape}"
        );
        assert!(
            shape.contains(r#"<a:outerShdw blurRad="50800" dist="38100" dir="2700000""#),
            "{shape}"
        );
    }
    run(
        &mut ed,
        "format.shape-style",
        json!({ "value": "outline:dark" }),
    );
    let xml = slide1(&mut ed);
    let shape = added(&xml)[0];
    assert!(
        shape.contains(r#"<a:schemeClr val="bg1"/></a:solidFill>"#),
        "{shape}"
    );
    assert!(shape.contains(r#"<a:schemeClr val="tx1"/>"#), "{shape}");
    assert!(!shape.contains("outerShdw"), "{shape}");
    run(&mut ed, "edit.undo", Value::Null);
    let xml = slide1(&mut ed);
    assert!(
        added(&xml)[0].contains(r#"<a:schemeClr val="accent2"><a:lumMod val="75000"/>"#),
        "{xml}"
    );
    let err = ed
        .dispatch_command("format.shape-style", &json!({ "value": "loud:accent9" }))
        .expect_err("bad style");
    assert!(err.to_string().contains("shape_style_unknown"), "{err}");
}

#[test]
fn catches_gradient_not_made_from_the_fill_colour_or_no_gradient_not_going_back() {
    // Catches: Shape Fill > Gradient writing fixed colours (not the shape's own fill colour), PowerPoint's stops or
    // angle wrong, a solid fill left beside the gradient, transparency missing from the stops, No Gradient leaving the
    // gradient (or a colourless solid fill), or a later solid colour not replacing the gradient.
    let mut ed = two_shapes();
    run(&mut ed, "home.shape-fill", json!({ "scheme": "accent4" }));
    run(&mut ed, "format.gradient", json!({ "value": "light-down" }));
    let xml = slide1(&mut ed);
    for shape in added(&xml) {
        assert!(
            shape.contains(r#"<a:gradFill flip="none" rotWithShape="1"><a:gsLst><a:gs pos="0"><a:schemeClr val="accent4"><a:tint val="66000"/><a:satMod val="160000"/></a:schemeClr></a:gs>"#),
            "{shape}"
        );
        assert!(
            shape
                .contains(r#"<a:gs pos="100000"><a:schemeClr val="accent4"><a:tint val="23500"/>"#),
            "{shape}"
        );
        assert!(
            shape.contains(r#"<a:lin ang="5400000" scaled="1"/><a:tileRect/></a:gradFill>"#),
            "{shape}"
        );
        let sp_pr = &shape[shape.find("<p:spPr").unwrap()..shape.find("</p:spPr>").unwrap()];
        assert!(
            !sp_pr.contains("<a:solidFill>") || sp_pr.find("<a:solidFill>") > sp_pr.find("<a:ln"),
            "{sp_pr}"
        );
    }
    run(
        &mut ed,
        "format.gradient",
        json!({ "value": "dark-center" }),
    );
    run(&mut ed, "format.transparency", json!({ "value": 20 }));
    let xml = slide1(&mut ed);
    let shape = added(&xml)[0];
    assert!(shape.contains(r#"<a:schemeClr val="accent4"><a:shade val="30000"/><a:satMod val="115000"/><a:alpha val="80000"/></a:schemeClr>"#), "{shape}");
    assert!(shape.contains(r#"<a:path path="circle"><a:fillToRect l="50000" t="50000" r="50000" b="50000"/></a:path>"#), "{shape}");
    assert!(!shape.contains("tint"), "light stops left behind: {shape}");
    run(&mut ed, "format.gradient", json!({ "value": "none" }));
    let xml = slide1(&mut ed);
    let shape = added(&xml)[0];
    assert!(!shape.contains("gradFill"), "{shape}");
    assert!(shape.contains(r#"<a:solidFill><a:schemeClr val="accent4"><a:alpha val="80000"/></a:schemeClr></a:solidFill>"#), "{shape}");
    run(&mut ed, "format.gradient", json!({ "value": "dark-up" }));
    run(&mut ed, "home.shape-fill", json!({ "color": "FF0000" }));
    let xml = slide1(&mut ed);
    let shape = added(&xml)[0];
    assert!(
        !shape.contains("gradFill"),
        "a solid colour pick kept the gradient: {shape}"
    );
    let err = ed
        .dispatch_command("format.gradient", &json!({ "value": "rainbow" }))
        .expect_err("unknown gradient");
    assert!(err.to_string().contains("gradient_unknown"), "{err}");
}

#[test]
fn catches_picture_fill_without_its_image_part_or_left_behind_by_a_colour() {
    // Catches: Shape Fill > Picture saved without `a:blipFill` on each selected shape, the blip naming no image
    // relationship (PowerPoint repairs the file), the image bytes not written, a solid fill left beside it, or a later
    // colour pick keeping the picture (and its now-unused image part).
    let mut ed = two_shapes();
    run(
        &mut ed,
        "format.picture-fill",
        json!({ "data": encode_base64(INSERTED_PNG) }),
    );
    let saved = ed.save().expect("save");
    let mut pkg = Package::open(&saved).expect("package");
    let xml = pkg
        .text("ppt/slides/slide1.xml")
        .unwrap()
        .unwrap()
        .to_owned();
    let rels = pkg
        .text("ppt/slides/_rels/slide1.xml.rels")
        .unwrap()
        .unwrap()
        .to_owned();
    for shape in added(&xml) {
        let sp_pr = &shape[shape.find("<p:spPr").unwrap()..shape.find("</p:spPr>").unwrap()];
        let at = sp_pr
            .find("<a:blipFill")
            .unwrap_or_else(|| panic!("{sp_pr}"));
        assert!(
            !sp_pr.contains("<a:solidFill>") || sp_pr.find("<a:solidFill>") > sp_pr.find("<a:ln"),
            "{sp_pr}"
        );
        let embed = &sp_pr[at..];
        let a = embed.find("r:embed=\"").unwrap() + 9;
        let rid = &embed[a..a + embed[a..].find('"').unwrap()];
        let rel_at = rels
            .find(&format!("Id=\"{rid}\""))
            .unwrap_or_else(|| panic!("{rid} in {rels}"));
        let rel = &rels[rels[..rel_at].rfind('<').unwrap()..];
        let t = rel.find("Target=\"").unwrap() + 8;
        let target = &rel[t..t + rel[t..].find('"').unwrap()];
        assert!(rel[..rel.find("/>").unwrap()].contains("/image\""), "{rel}");
        let part = format!("ppt/slides/{target}");
        let part = part.replace("ppt/slides/../", "ppt/");
        assert_eq!(
            pkg.read(&part).unwrap().map(|b| b.to_vec()).as_deref(),
            Some(INSERTED_PNG),
            "{part}"
        );
        assert!(
            embed.contains("<a:stretch><a:fillRect/></a:stretch>"),
            "{embed}"
        );
    }
    run(&mut ed, "home.shape-fill", json!({ "color": "336699" }));
    let xml = slide1(&mut ed);
    for shape in added(&xml) {
        assert!(!shape.contains("blipFill"), "{shape}");
        assert!(shape.contains(r#"<a:srgbClr val="336699"/>"#), "{shape}");
    }
    let err = ed
        .dispatch_command(
            "format.picture-fill",
            &json!({ "data": "bm90IGFuIGltYWdl" }),
        )
        .expect_err("not an image");
    assert!(!err.to_string().is_empty());
}

#[test]
fn catches_typed_shadow_numbers_or_line_transparency_not_saved_as_powerpoint_writes_them() {
    // Catches: the Format Shape pane's shadow saved with a number in EMU or degrees left unconverted, its theme colour
    // written as a hex colour, or a line's transparency lost because only the shape's style draws the line.
    let mut ed = two_shapes();
    run(
        &mut ed,
        "format.shadow",
        json!({ "blur": 10, "distance": 5, "angle": 135, "size": 102, "transparency": 30, "scheme": "accent2", "lumMod": 75000 }),
    );
    run(
        &mut ed,
        "format.line-transparency",
        json!({ "value": "60" }),
    );
    let xml = slide1(&mut ed);
    for shape in added(&xml) {
        assert!(
            shape.contains(r#"<a:outerShdw blurRad="127000" dist="63500" dir="8100000" sx="102000" sy="102000" algn="tr" rotWithShape="0"><a:schemeClr val="accent2"><a:lumMod val="75000"/><a:alpha val="70000"/></a:schemeClr></a:outerShdw>"#),
            "{shape}"
        );
        let ln = &shape[shape.find("<a:ln").expect("ln")..shape.find("</a:ln>").expect("ln end")];
        assert!(ln.contains(r#"<a:alpha val="40000"/>"#), "{shape}");
    }
    for bad in [
        json!({ "blur": -1 }),
        json!({ "angle": 400 }),
        json!({ "transparency": "x" }),
        json!({ "type": "sideways" }),
        json!({ "color": "red" }),
    ] {
        assert!(ed.dispatch_command("format.shadow", &bad).is_err(), "{bad}");
    }
    assert_eq!(slide1(&mut ed), xml, "a refused shadow changed the slide");
}
