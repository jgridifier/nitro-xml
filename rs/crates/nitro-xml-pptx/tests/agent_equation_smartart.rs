// SPDX-License-Identifier: MIT
//! The agent ops for equations and SmartArt (#1441, #1442): `addEquation`, `setEquation`, `addSmartArt`,
//! `setSmartArt`, through applyEdit and through an edit script.

use nitro_xml_pptx::editor::PptxEditor;
use serde_json::json;

const BASE: &[u8] = include_bytes!("../../../../fixtures/generated/pptx/painter_equation.pptx");

fn part(pptx: &[u8], name: &str) -> Option<String> {
    let mut pkg = nitro_xml_opc::opc::Package::open(pptx).expect("package");
    pkg.text(name).expect("read").map(str::to_owned)
}

// Catches: an agent's addEquation or setEquation not reaching the engine (no Office Math saved, the wrong equation, a
// gallery name not found), setEquation changing a shape that is not an equation, an empty equation going in, and a
// taken id reused.
#[test]
fn catches_agent_equation_ops_not_real() {
    let mut ed = PptxEditor::open(BASE).expect("open");
    let n = ed.session.host.slides[0].elements.len();
    assert!(ed
        .dispatch_command("addEquation", &json!({ "slideIndex": 0, "linear": "" }))
        .is_err_and(|e| e.to_string().contains("equation_empty")));
    ed.dispatch_command(
        "addEquation",
        &json!({ "slideIndex": 0, "linear": "e^(iπ)+1=0", "id": "euler", "x": 300, "y": 200 }),
    )
    .expect("add");
    assert_eq!(ed.session.host.slides[0].elements.len(), n + 1);
    assert!(ed
        .dispatch_command(
            "addEquation",
            &json!({ "slideIndex": 0, "linear": "x", "id": "euler" })
        )
        .is_err_and(|e| e.to_string().contains("id_in_use")));
    let first = ed.session.host.slides[0].elements[0].id.clone();
    assert!(ed
        .dispatch_command(
            "setEquation",
            &json!({ "slideIndex": 0, "elementId": first, "linear": "x" })
        )
        .is_err_and(|e| e.to_string().contains("equation_not_selected")));
    let xml = part(&ed.save().expect("save"), "ppt/slides/slide1.xml").expect("slide");
    assert!(
        xml.contains("<a14:m><m:oMathPara") && xml.contains("<m:sSup>"),
        "{xml}"
    );
    assert!(xml.contains("<a:t>e^(iπ)+1=0</a:t>"), "fallback: {xml}");

    ed.dispatch_command(
        "setEquation",
        &json!({ "slideIndex": 0, "elementId": "euler", "builtin": "Pythagorean Theorem" }),
    )
    .expect("set");
    let saved = ed.save().expect("save");
    let reopened = PptxEditor::open(&saved).expect("reopen");
    let q = reopened.session.host.slides[0]
        .elements
        .iter()
        .find_map(|e| e.equation.clone())
        .expect("an equation");
    assert_eq!(q.linear, "a^2+b^2=c^2");
}

// Catches: an agent's addSmartArt or setSmartArt not reaching the engine (no diagram parts, items with sub-levels
// lost, the layout not changing), setSmartArt changing a shape that is not a diagram, and an unknown layout or an empty
// outline going in.
#[test]
fn catches_agent_smartart_ops_not_real() {
    let mut ed = PptxEditor::open(BASE).expect("open");
    assert!(ed
        .dispatch_command(
            "addSmartArt",
            &json!({ "slideIndex": 0, "layout": "spiral" })
        )
        .is_err_and(|e| e.to_string().contains("smartart_layout")));
    assert!(ed
        .dispatch_command("addSmartArt", &json!({ "slideIndex": 0, "items": [] }))
        .is_err_and(|e| e.to_string().contains("smartart_empty")));
    ed.dispatch_command(
        "addSmartArt",
        &json!({
            "slideIndex": 0,
            "layout": "orgChart",
            "id": "org",
            "items": ["CEO", { "text": "CFO", "level": 1 }, { "text": "CTO", "level": 1 }]
        }),
    )
    .expect("add");
    let snap = ed
        .session
        .host
        .smartart_of(0, "org")
        .expect("a diagram")
        .clone();
    assert_eq!(snap.items.len(), 3);
    assert_eq!(snap.items[1].level, 1);
    let first = ed.session.host.slides[0].elements[0].id.clone();
    assert!(ed
        .dispatch_command(
            "setSmartArt",
            &json!({ "slideIndex": 0, "elementId": first, "layout": "venn" })
        )
        .is_err_and(|e| e.to_string().contains("smartart_not_selected")));
    ed.dispatch_command(
        "setSmartArt",
        &json!({ "slideIndex": 0, "elementId": "org", "layout": "process", "text": "Plan\nBuild\nShip" }),
    )
    .expect("set");
    let saved = ed.save().expect("save");
    let data = part(&saved, "ppt/diagrams/data1.xml").expect("data part");
    assert!(
        data.contains("layout/process1") && data.contains("Ship"),
        "{data}"
    );
    assert!(part(&saved, "ppt/diagrams/drawing1.xml").is_some());
}

// Catches: the four ops refused by an edit script (not in the schema's op list) or replayed as unsupported.
#[test]
fn catches_agent_ops_missing_from_edit_scripts() {
    let script = json!({
        "id": "agent-eq-smartart",
        "format": "pptx",
        "fixture": "painter_equation",
        "ops": [
            { "op": "addEquation", "slideIndex": 0, "builtin": "Area of Circle", "id": "eq" },
            { "op": "setEquation", "slideIndex": 0, "elementId": "eq", "linear": "E=mc^2" },
            { "op": "addSmartArt", "slideIndex": 0, "layout": "cycle", "id": "sa", "text": "A\nB\nC" },
            { "op": "setSmartArt", "slideIndex": 0, "elementId": "sa", "items": ["A", "B"] }
        ]
    });
    let (report, session) =
        nitro_xml_pptx::edit::replay_pptx_session(BASE, &script.to_string()).expect("replay");
    assert_eq!(report.status, "ok", "{report:?}");
    assert_eq!(
        session.host.equation_of(0, "eq").map(|q| q.linear.as_str()),
        Some("E=mc^2")
    );
    assert_eq!(
        session.host.smartart_of(0, "sa").map(|s| s.items.len()),
        Some(2)
    );
    let saved = nitro_xml_pptx::save_pptx(&session.host, BASE).expect("save");
    assert!(part(&saved, "ppt/diagrams/data1.xml").is_some());
}
