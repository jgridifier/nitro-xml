// SPDX-License-Identifier: MIT
//! Insert > SmartArt, the Text Pane and Change Layout (#1442).

use nitro_xml_pptx::editor::PptxEditor;
use serde_json::json;

const BASE: &[u8] = include_bytes!("../../../../fixtures/generated/pptx/painter_equation.pptx");
const PPT_DIAGRAMS: &[u8] =
    include_bytes!("../../../../fixtures/upstream/pptx/61fc791e15c0_three-d-smartart.pptx");

fn part(pptx: &[u8], name: &str) -> Option<String> {
    let mut pkg = nitro_xml_opc::opc::Package::open(pptx).expect("package");
    pkg.text(name).expect("read").map(str::to_owned)
}

// Catches: Insert > SmartArt not saving a diagram PowerPoint opens as SmartArt (the five parts with their content
// types and slide relationships, the frame naming them, the data naming its drawing), the diagram not reopening as the
// same outline, the Text Pane, Change Layout and a resize not reaching the saved parts, and undo leaving it.
#[test]
fn catches_inserted_smartart_not_real() {
    let mut ed = PptxEditor::open(BASE).expect("open");
    let n = ed.session.host.slides[0].elements.len();
    assert!(ed
        .dispatch_command("insert.smartart", &json!({ "layout": "Nope" }))
        .is_err_and(|e| e.to_string().contains("smartart_layout")));
    assert!(ed
        .dispatch_command("smartart.text", &json!({ "text": "x" }))
        .is_err());
    ed.dispatch_command(
        "insert.smartart",
        &json!({ "layout": "Basic Process", "text": "Plan\n\tScope\nBuild\nShip" }),
    )
    .expect("insert");
    assert_eq!(ed.session.host.slides[0].elements.len(), n + 1);
    let saved = ed.save().expect("save");
    let slide = part(&saved, "ppt/slides/slide1.xml").expect("slide");
    assert!(
        slide.contains("<dgm:relIds") && slide.contains(r#"r:dm="rId"#),
        "{slide}"
    );
    let rels = part(&saved, "ppt/slides/_rels/slide1.xml.rels").expect("rels");
    for t in [
        "diagramData",
        "diagramLayout",
        "diagramQuickStyle",
        "diagramColors",
        "diagramDrawing",
    ] {
        assert!(rels.contains(t), "{t}: {rels}");
    }
    let ct = part(&saved, "[Content_Types].xml").expect("content types");
    for t in [
        "diagramData+xml",
        "diagramLayout+xml",
        "diagramStyle+xml",
        "diagramColors+xml",
        "diagramDrawing+xml",
    ] {
        assert!(ct.contains(t), "{t}: {ct}");
    }
    let data = part(&saved, "ppt/diagrams/data1.xml").expect("data");
    assert!(data.contains("layout/process1") && data.contains("<a:t>Scope</a:t>"));
    let drawing = part(&saved, "ppt/diagrams/drawing1.xml").expect("drawing");
    assert_eq!(
        drawing.matches(r#"prst="roundRect""#).count(),
        3,
        "{drawing}"
    );
    assert_eq!(drawing.matches(r#"prst="rightArrow""#).count(), 2);

    let again = PptxEditor::open(&saved).expect("reopen");
    let snap = again.session.host.slides[0]
        .elements
        .iter()
        .find_map(|e| e.smartart.clone())
        .expect("the diagram reopens as one");
    assert_eq!(snap.items.len(), 4);
    assert_eq!(snap.items[1].text, "Scope");
    assert_eq!(snap.items[1].level, 1);

    // Text Pane, then Change Layout, then a resize: the saved parts follow each.
    ed.dispatch_command("smartart.text", &json!({ "text": "One\nTwo\nThree\nFour" }))
        .expect("text");
    ed.dispatch_command("smartart.layout", &json!({ "value": "cycle" }))
        .expect("layout");
    let saved = ed.save().expect("save");
    let data = part(&saved, "ppt/diagrams/data1.xml").expect("data");
    assert!(
        data.contains("layout/cycle2")
            && data.contains("<a:t>Four</a:t>")
            && !data.contains("Scope"),
        "{data}"
    );
    assert_eq!(
        part(&saved, "ppt/diagrams/drawing1.xml")
            .expect("drawing")
            .matches(r#"prst="ellipse""#)
            .count(),
        4
    );
    let reopened = PptxEditor::open(&saved).expect("reopen");
    let snap = reopened.session.host.slides[0]
        .elements
        .iter()
        .find_map(|e| e.smartart.clone())
        .expect("diagram");
    assert_eq!(
        snap.layout,
        nitro_xml_pptx::edit::smartart::SmartLayout::Cycle
    );

    for _ in 0..3 {
        ed.dispatch_command("edit.undo", &json!(null))
            .expect("undo");
    }
    assert_eq!(ed.session.host.slides[0].elements.len(), n);
}

// Catches: a diagram saved by desktop PowerPoint (Basic Block List) not opening as an editable outline, its Text Pane
// edit not reaching its own data and drawing parts (or reaching another diagram's), and its layout part replaced when
// the layout did not change.
#[test]
fn catches_powerpoint_diagram_not_editable() {
    let mut ed = PptxEditor::open(PPT_DIAGRAMS).expect("open");
    let el = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == "smartArt")
        .cloned()
        .expect("slide 1 has a diagram");
    let snap = el
        .smartart
        .clone()
        .expect("Basic Block List reads as an outline");
    assert_eq!(
        snap.layout,
        nitro_xml_pptx::edit::smartart::SmartLayout::BlockList
    );
    assert_eq!(
        snap.items
            .iter()
            .map(|i| i.text.as_str())
            .collect::<Vec<_>>(),
        ["Alpha", "Beta", "Gamma", "Delta"]
    );
    ed.selection.slide_index = 0;
    ed.selection.select(std::iter::once(el.id.clone()));
    ed.dispatch_command(
        "smartart.text",
        &json!({ "text": "Alpha\nBeta\nGamma\nDelta\nEpsilon" }),
    )
    .expect("text pane");
    let before_layout = part(PPT_DIAGRAMS, "ppt/diagrams/layout1.xml");
    let saved = ed.save().expect("save");
    let data = part(&saved, "ppt/diagrams/data1.xml").expect("data");
    assert!(data.contains("<a:t>Epsilon</a:t>"), "{data}");
    let drawing = part(&saved, "ppt/diagrams/drawing1.xml").expect("drawing");
    assert_eq!(drawing.matches("<dsp:sp ").count(), 5, "{drawing}");
    assert_eq!(part(&saved, "ppt/diagrams/layout1.xml"), before_layout);
    assert_eq!(
        part(&saved, "ppt/diagrams/data2.xml"),
        part(PPT_DIAGRAMS, "ppt/diagrams/data2.xml")
    );
}
