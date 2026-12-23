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

const PLAIN: &[u8] = include_bytes!("../../../../demo/samples/deck.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: serde_json::Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id} {args}: {e}"));
}

fn select(ed: &mut PptxEditor, ids: &[&str]) {
    ed.selection.select(ids.iter().map(|s| (*s).to_owned()));
}

fn last_ids(ed: &PptxEditor, slide: usize, n: usize) -> Vec<String> {
    let els = &ed.session.host.slides[slide].elements;
    els[els.len() - n..].iter().map(|e| e.id.clone()).collect()
}

fn group_last(ed: &mut PptxEditor, slide: usize, n: usize) {
    let ids = last_ids(ed, slide, n);
    select(ed, &ids.iter().map(String::as_str).collect::<Vec<_>>());
    run(ed, "home.group", json!({}));
}

#[test]
fn catches_shapes_losing_their_look_when_a_file_group_is_ungrouped() {
    // Catches: Ungroup writing the members of a group from the file from the edit model, so they lost their fill,
    // outline, theme style and name (a coloured dot turned invisible), also when they are grouped again.
    for regroup in [false, true] {
        let mut ed = PptxEditor::open(PITCH).expect("open");
        ed.set_slide(COMPETITION as u32).expect("slide");
        let id = group_id(&ed, 0);
        select(&mut ed, &[&id]);
        run(&mut ed, "home.ungroup", json!({}));
        // An Undo in between restores a snapshot, which has to know the members' places too.
        run(&mut ed, "edit.undo", json!({}));
        select(&mut ed, &[&id]);
        run(&mut ed, "home.ungroup", json!({}));
        if regroup {
            run(&mut ed, "home.group", json!({}));
        }
        let xml = slide_xml(&ed.save().expect("save"), COMPETITION + 1);
        assert!(!xml.contains("name=\"Competitor Lumen\""), "{xml}");
        let dot = &xml[xml.find("name=\"Oval 8\"").expect("name kept")..];
        let dot = &dot[..dot.find("</p:sp>").unwrap()];
        assert!(dot.contains("<a:srgbClr val=\"008C8C\"/>"), "{dot}");
        assert!(dot.contains("<a:ln><a:noFill/></a:ln>"), "{dot}");
        assert!(dot.contains("<p:style>"), "{dot}");
        if !regroup {
            // Exactly where it was.
            assert!(
                dot.contains("<a:off x=\"6837883\" y=\"2214676\"/>"),
                "{dot}"
            );
        }
        assert!(xml.contains("name=\"TextBox 9\""), "{xml}");
    }
}

#[test]
fn catches_second_group_on_a_slide_sharing_the_first_ones_id() {
    // Catches: every group made with Ctrl+G getting the same id, so moving or ungrouping the second changed the first.
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    ed.set_slide(1).expect("slide");
    let ids: Vec<String> = ed.session.host.slides[1]
        .elements
        .iter()
        .map(|e| e.id.clone())
        .collect();
    for pair in [&ids[1..3], &ids[4..6]] {
        select(&mut ed, &[&pair[0], &pair[1]]);
        run(&mut ed, "home.group", json!({}));
    }
    // The second group is the selected one: Ungroup takes it apart and leaves the first.
    run(&mut ed, "home.ungroup", json!({}));
    let els = &ed.session.host.slides[1].elements;
    let group = els
        .iter()
        .filter(|e| e.type_ == "group")
        .collect::<Vec<_>>();
    assert_eq!(group.len(), 1);
    assert_eq!(group[0].children[0].id, ids[1]);
    assert!(els.iter().any(|e| e.id == ids[4]));
}

#[test]
fn catches_new_pictures_charts_and_copies_lost_when_grouped() {
    // Catches: a picture, icon, chart, diagram or equation inserted this session, or a copy of a shape from the file,
    // saved without its image, data or formatting once it was grouped (it showed as a grey box right away).
    use nitro_xml_pptx::edit::picture::{encode_base64, INSERTED_PNG};
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    ed.set_slide(1).expect("slide");
    let png = encode_base64(INSERTED_PNG);
    let svg = encode_base64(b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><path d=\"M4 20h16\"/></svg>");
    run(&mut ed, "insert.picture", json!({ "data": png }));
    run(
        &mut ed,
        "insert.picture",
        json!({ "data": svg, "fallback": png, "width": 96 }),
    );
    run(&mut ed, "insert.chart", json!({ "kind": "column" }));
    run(
        &mut ed,
        "insert.smartart",
        json!({ "layout": "Basic Process", "text": "Plan\nShip" }),
    );
    run(&mut ed, "insert.equation", json!({ "linear": "a/b" }));
    let source = ed.session.host.slides[1].elements[1].id.clone();
    select(&mut ed, &[&source]);
    run(&mut ed, "home.duplicate", json!({}));
    group_last(&mut ed, 1, 6);
    let saved = ed.save().expect("save");
    let xml = slide_xml(&saved, 2);
    let group = &xml[xml.find("<p:grpSp>").expect("group")..xml.find("</p:grpSp>").expect("end")];
    assert!(!group.contains("r:embed=\"\""), "{group}");
    assert_eq!(group.matches("<p:pic>").count(), 2, "{group}");
    assert!(group.contains("svgBlip"), "{group}");
    assert!(
        !group.contains("r:id=\"\"") && group.contains("<c:chart "),
        "{group}"
    );
    assert!(group.contains("r:dm=\"rId"), "{group}");
    assert!(group.contains("mc:AlternateContent"), "{group}");
    // The copy has what its source has.
    let look = |x: &str, at: usize| {
        let sp = &x[x[..at].rfind("<p:sp>").unwrap()..];
        let sp = &sp[..sp.find("</p:sp>").unwrap()];
        sp[sp.find("<a:prstGeom").unwrap()..sp.find("</p:spPr>").unwrap()].to_owned()
    };
    let first = look(&xml, xml.match_indices("<a:prstGeom").nth(1).unwrap().0);
    let at = xml.find("<p:grpSp>").unwrap() + group.rfind("<a:prstGeom").unwrap();
    assert_eq!(look(&xml, at), first);
    // It all comes back.
    let back = PptxEditor::open(&saved).expect("reopen");
    let kids = &back.session.host.slides[1]
        .elements
        .iter()
        .find(|e| e.type_ == "group")
        .expect("group")
        .children;
    assert_eq!(kids.len(), 6);
    let mut pkg = Package::open(&saved).expect("package");
    let rels = pkg
        .text("ppt/slides/_rels/slide2.xml.rels")
        .expect("read")
        .expect("rels")
        .to_owned();
    for kind in ["/image\"", "/chart\"", "/diagramData\""] {
        assert!(rels.contains(kind), "{kind}: {rels}");
    }
}

#[test]
fn catches_ungrouping_a_turned_group_moving_its_members() {
    // Catches: Ungroup forgetting the group's own rotation and flip, so its members jumped back to where they were
    // before the group was turned.
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    ed.set_slide(1).expect("slide");
    for x in [100, 300] {
        run(
            &mut ed,
            "insert.shape",
            json!({ "shapeType": "rect", "x": x, "y": 100, "width": 100, "height": 50 }),
        );
    }
    let ids = last_ids(&ed, 1, 2);
    group_last(&mut ed, 1, 2);
    run(&mut ed, "format.rotation", json!({ "value": "90" }));
    run(&mut ed, "home.ungroup", json!({}));
    let els = &ed.session.host.slides[1].elements;
    let at = |id: &String| {
        let e = els.iter().find(|e| &e.id == id).unwrap();
        (e.x.round(), e.y.round(), e.rotation.round())
    };
    // The group's middle is (250, 125): the left shape is now above it, the right one below.
    assert_eq!(at(&ids[0]), (200.0, 0.0, 90.0));
    assert_eq!(at(&ids[1]), (200.0, 200.0, 90.0));
}

#[test]
fn catches_undo_changing_a_slide_nobody_sees() {
    // Catches: Undo and Redo of an edit on another slide leaving the view where it was, so nothing seemed to happen.
    let mut ed = PptxEditor::open(PLAIN).expect("open");
    ed.set_slide(1).expect("slide 2");
    let id = ed.session.host.slides[1].elements[1].id.clone();
    select(&mut ed, &[&id]);
    run(&mut ed, "home.delete", json!({}));
    ed.set_slide(3).expect("slide 4");
    run(&mut ed, "edit.undo", json!({}));
    assert_eq!(ed.selection.slide_index, 1);
    ed.set_slide(0).expect("slide 1");
    run(&mut ed, "edit.redo", json!({}));
    assert_eq!(ed.selection.slide_index, 1);
    // A change on the slide in view stays there.
    run(&mut ed, "edit.undo", json!({}));
    assert_eq!(ed.selection.slide_index, 1);
    // A deleted slide that comes back is shown.
    run(&mut ed, "home.delete-slide", json!({}));
    ed.set_slide(3).expect("last slide");
    run(&mut ed, "edit.undo", json!({}));
    assert_eq!(
        (ed.session.host.slides.len(), ed.selection.slide_index),
        (5, 1)
    );
}
