// SPDX-License-Identifier: MIT
//! Bent and curved connectors of a file (#1267).
mod common;

use common::{deck_with, painted, slide_xml};

fn connector(prst: &str, adj: &str, size: (i64, i64)) -> String {
    format!(
        r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="4" name="Elbow Connector 3"/><p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm><a:off x="914400" y="914400"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="{prst}"><a:avLst>{adj}</a:avLst></a:prstGeom><a:ln w="12700"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:ln></p:spPr></p:cxnSp>"#,
        size.0, size.1
    )
}

/// The `d` of the painted connector's path.
fn path(prst: &str, adj: &str, size: (i64, i64)) -> String {
    let all = painted(&deck_with(&connector(prst, adj, size)));
    let svg = &all
        .iter()
        .find(|e| e.text.contains("<path"))
        .expect("a path")
        .text;
    let d = &svg[svg.find("d=\"").expect("d") + 3..];
    d[..d.find('"').expect("end")].to_owned()
}

#[test]
fn catches_a_bent_connector_turning_in_the_middle_whatever_the_file_says() {
    // Catches: `a:avLst` of a bent or curved connector not read, so an elbow PowerPoint draws at 20% of the width is
    // drawn halfway, through the boxes it goes around.
    let size = (1_905_000, 952_500); // 200 by 100 px
    assert!(path("bentConnector3", "", size).contains("100 0"));
    let at = path(
        "bentConnector3",
        r#"<a:gd name="adj1" fmla="val 20000"/>"#,
        size,
    );
    assert!(at.contains("40 0") && at.contains("40 100"), "{at}");
    // Around the outside: a negative value turns left of the start.
    let around = path(
        "bentConnector3",
        r#"<a:gd name="adj1" fmla="val -10000"/>"#,
        size,
    );
    assert!(around.contains("-20 0"), "{around}");
    let curved = path(
        "curvedConnector3",
        r#"<a:gd name="adj1" fmla="val 20000"/>"#,
        size,
    );
    assert_ne!(curved, path("curvedConnector3", "", size));
}

#[test]
fn catches_a_level_bent_connector_drawn_with_a_step() {
    // Catches: a bent connector between two points at the same height stretched to 1 px high, which draws a step in it.
    let d = path("bentConnector3", "", (1_905_000, 0));
    let ys: Vec<f64> = d
        .split_whitespace()
        .filter_map(|t| t.parse::<f64>().ok())
        .skip(1)
        .step_by(2)
        .collect();
    assert!(!ys.is_empty() && ys.iter().all(|y| *y == 0.0), "{d}");
}

#[test]
fn catches_an_inserted_line_saved_as_a_text_shape_with_a_made_up_name() {
    // Catches: Insert > Line or Arrow saving a `p:sp` with a text box in it, named "Line 3" or "Shape 3", where PowerPoint
    // writes a `p:cxnSp` named "Straight Connector 3" / "Straight Arrow Connector 3" (its Selection Pane shows the name, and
    // only a connector's ends can be glued to shapes).
    let mut ed = nitro_xml_pptx::editor::PptxEditor::open(&deck_with("")).expect("open");
    for shape in ["line", "straightConnector1"] {
        ed.dispatch_command(
            "insert.shape",
            &serde_json::json!({
                "shapeType": shape, "x": 100.0, "y": 100.0, "width": 200.0, "height": 80.0
            }),
        )
        .expect("insert");
    }
    let saved = ed.save().expect("save");
    let xml = slide_xml(&saved);
    assert!(!xml.contains("<p:sp>") && !xml.contains("txBody"), "{xml}");
    let lines: Vec<&str> = xml.split("<p:cxnSp>").skip(1).collect();
    assert_eq!(lines.len(), 2, "{xml}");
    assert!(lines[0].contains(r#"name="Straight Connector "#), "{xml}");
    assert!(
        lines[1].contains(r#"name="Straight Arrow Connector "#),
        "{xml}"
    );
    for line in lines {
        assert!(
            line.contains("<p:cNvCxnSpPr/>") && line.contains("<a:srgbClr val=\"2F528F\"/>"),
            "{line}"
        );
        assert!(
            line.contains(r#"<a:ext cx="1905000" cy="762000"/>"#),
            "{line}"
        );
    }
    // Saved again after an edit they stay connectors.
    let mut ed = nitro_xml_pptx::editor::PptxEditor::open(&saved).expect("reopen");
    let ids: Vec<String> = ed.session.host.slides[0]
        .elements
        .iter()
        .map(|e| e.id.clone())
        .collect();
    ed.select_elements(ids);
    ed.dispatch_command("home.group", &serde_json::Value::Null)
        .expect("group");
    let xml = slide_xml(&ed.save().expect("save"));
    assert_eq!(xml.matches("<p:cxnSp>").count(), 2, "{xml}");
    assert!(
        xml.contains("<p:grpSp>") && xml.contains(r#"name="Straight Arrow Connector "#),
        "{xml}"
    );
}

/// An elbow connector from shape 2 to shape 3 as PowerPoint writes it: glued ends, an adjustment, an arrow and theme styles.
const GLUED: &str = r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="4" name="Elbow Connector 3" descr="flow"/><p:cNvCxnSpPr><a:stCxn id="2" idx="3"/><a:endCxn id="3" idx="1"/></p:cNvCxnSpPr><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm flipV="1"><a:off x="3914400" y="914400"/><a:ext cx="1000000" cy="600000"/></a:xfrm><a:prstGeom prst="bentConnector3"><a:avLst><a:gd name="adj1" fmla="val 70000"/></a:avLst></a:prstGeom><a:ln><a:tailEnd type="arrow" w="lg"/></a:ln></p:spPr><p:style><a:lnRef idx="2"><a:schemeClr val="accent3"/></a:lnRef><a:fillRef idx="0"><a:schemeClr val="accent3"/></a:fillRef><a:effectRef idx="1"><a:schemeClr val="accent3"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="tx1"/></a:fontRef></p:style></p:cxnSp>"#;

fn assert_glued(xml: &str) {
    for part in [
        r#"name="Elbow Connector 3""#,
        r#"descr="flow""#,
        r#"<a:stCxn id="2" idx="3"/><a:endCxn id="3" idx="1"/>"#,
        r#"fmla="val 70000""#,
        r#"flipV="1""#,
        r#"<a:tailEnd type="arrow" w="lg"/>"#,
        r#"<a:lnRef idx="2"><a:schemeClr val="accent3"/></a:lnRef>"#,
    ] {
        assert!(xml.contains(part), "missing {part}: {xml}");
    }
}

#[test]
fn catches_a_connector_in_a_group_losing_its_ends_and_look_on_save() {
    // Catches: grouping a connector of the file, moving that group, or ungrouping it again, writing the connector from the
    // edit model: its glued ends, adjustment, arrow size, theme line or name lost.
    let para = "<a:p><a:endParaRPr/></a:p>";
    let rect = r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#;
    let shapes = [
        common::sp(2, "A", rect, (3_000_000, 900_000), para),
        common::sp(3, "B", rect, (3_000_000, 900_000), para),
        GLUED.to_owned(),
    ];
    let mut ed =
        nitro_xml_pptx::editor::PptxEditor::open(&deck_with(&shapes.concat())).expect("open");
    let ids = |ed: &nitro_xml_pptx::editor::PptxEditor| -> Vec<String> {
        ed.session.host.slides[0]
            .elements
            .iter()
            .map(|e| e.id.clone())
            .collect()
    };
    let null = serde_json::Value::Null;
    ed.select_elements(ids(&ed));
    ed.dispatch_command("home.group", &null).expect("group");
    let grouped = ed.save().expect("save");
    assert!(slide_xml(&grouped).contains("<p:grpSp>"));
    assert_glued(&slide_xml(&grouped));

    let mut ed = nitro_xml_pptx::editor::PptxEditor::open(&grouped).expect("reopen");
    let id = ids(&ed)[0].clone();
    ed.dispatch_command(
        "patchShapeGeometry",
        &serde_json::json!({ "slideIndex": 0, "elementId": id, "x": 20.0, "y": 30.0 }),
    )
    .expect("move");
    let moved = ed.save().expect("save");
    assert_glued(&slide_xml(&moved));

    let mut ed = nitro_xml_pptx::editor::PptxEditor::open(&moved).expect("reopen");
    ed.select_elements(ids(&ed));
    ed.dispatch_command("home.ungroup", &null).expect("ungroup");
    let xml = slide_xml(&ed.save().expect("save"));
    assert!(!xml.contains("<p:grpSp>"), "{xml}");
    assert_glued(&xml);
}
