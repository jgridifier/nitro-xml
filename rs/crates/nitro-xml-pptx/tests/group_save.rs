// SPDX-License-Identifier: MIT
//! Grouped shapes from the file survive a save of their slide (found by the deck-builder product test).
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::json;

const PITCH: &[u8] = include_bytes!("../../../../fixtures/product-test/pptx/pitch_deck.pptx");
const COMPETITION: usize = 6;

fn slide_xml(bytes: &[u8], n: usize) -> String {
    let mut pkg = Package::open(bytes).expect("package");
    pkg.text(&format!("ppt/slides/slide{n}.xml"))
        .expect("read")
        .expect("part")
        .to_owned()
}

fn group_id(ed: &PptxEditor, nth: usize) -> String {
    ed.session.host.slides[COMPETITION]
        .elements
        .iter()
        .filter(|e| e.type_ == "group")
        .nth(nth)
        .expect("group")
        .id
        .clone()
}

#[test]
fn catches_file_groups_rebuilt_from_the_model_on_save() {
    // Catches: any edit on a slide with grouped shapes rebuilding every group from the edit model, so the group and
    // its children lose their names, ids, fills, outlines and theme style (the competition matrix's dots vanished).
    let mut ed = PptxEditor::open(PITCH).expect("open");
    let title = ed.session.host.slides[COMPETITION]
        .elements
        .iter()
        .find(|e| e.text.as_deref() == Some("Competition"))
        .expect("title")
        .id
        .clone();
    ed.dispatch_command(
        "setShapeText",
        &json!({ "slideIndex": COMPETITION, "id": title, "text": "Competitive landscape" }),
    )
    .expect("edit title");
    let saved = ed.save().expect("save");
    let xml = slide_xml(&saved, COMPETITION + 1);
    assert!(xml.contains("Competitive landscape"), "{xml}");
    for name in [
        "Competitor Lumen",
        "Competitor Excel",
        "Oval 8",
        "TextBox 9",
    ] {
        assert!(
            xml.contains(&format!("name=\"{name}\"")),
            "{name} lost: {xml}"
        );
    }
    // Lumen's dot keeps its teal fill; every grey dot keeps its own.
    assert_eq!(
        xml.matches("<a:srgbClr val=\"008C8C\"/>").count(),
        1,
        "{xml}"
    );
    let grey_dot = "<a:srgbClr val=\"6B7280\"/></a:solidFill><a:ln><a:noFill/></a:ln>";
    assert_eq!(xml.matches(grey_dot).count(), 5, "{xml}");
    assert!(
        !xml.contains("<a:chOff x=\"0\" y=\"0\"/>"),
        "group child space rewritten: {xml}"
    );
}

#[test]
fn catches_moved_file_group_dropping_its_children_or_child_space() {
    // Catches: moving or resizing a group from the file rewriting its children, instead of moving the group frame
    // and keeping chOff / chExt so the children follow (and scale) as in PowerPoint.
    let mut ed = PptxEditor::open(PITCH).expect("open");
    let id = group_id(&ed, 0);
    let (x, y, w) = {
        let g = ed.session.host.slides[COMPETITION]
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap();
        (g.x, g.y, g.width)
    };
    ed.dispatch_command(
        "patchShapeGeometry",
        &json!({ "slideIndex": COMPETITION, "elementId": id, "x": x + 96.0, "y": y + 48.0, "width": w * 2.0 }),
    )
    .expect("move group");
    let saved = ed.save().expect("save");
    let xml = slide_xml(&saved, COMPETITION + 1);
    let at = xml.find("name=\"Competitor Lumen\"").expect("group kept");
    let grp = &xml[at..at + 600];
    // 96 px right is 914400 EMU from 6837883 (to the pixel); child space untouched.
    let off_x: i64 = grp
        .split("<a:off x=\"")
        .nth(1)
        .and_then(|r| r.split('"').next())
        .and_then(|v| v.parse().ok())
        .expect("group a:off");
    assert!((off_x - 7_752_283).abs() <= 9525, "{grp}");
    assert!(
        grp.contains("<a:chOff x=\"6837883\" y=\"2168956\"/>"),
        "{grp}"
    );
    assert!(
        grp.contains("<a:chExt cx=\"1600200\" cy=\"365760\"/>"),
        "{grp}"
    );
    assert!(grp.contains("<a:ext cx=\"3200400\""), "{grp}");
    assert!(xml.contains("<a:srgbClr val=\"008C8C\"/>"), "{xml}");

    // Reopened, the group sits where it was moved and still holds its dot and label.
    let again = PptxEditor::open(&saved).expect("reopen");
    let g = again.session.host.slides[COMPETITION]
        .elements
        .iter()
        .find(|e| e.type_ == "group")
        .expect("group");
    assert!((g.x - (x + 96.0)).abs() < 0.5, "{} vs {}", g.x, x + 96.0);
    assert_eq!(g.children.len(), 2);
}
