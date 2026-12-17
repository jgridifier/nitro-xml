// SPDX-License-Identifier: MIT
//! A shape hidden in PowerPoint's Selection Pane (`p:cNvPr hidden="1"`) is not shown, can't be clicked and is left
//! out of Select All, as in PowerPoint; the file keeps it hidden.
use std::io::{Cursor, Read, Write};

use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::render::{hit_top_level, StringIntern, TextExtents};
use nitro_xml_pptx::{paint_slide_frame, Presentation, SlidePaintViewport};
use nitro_xml_render::measure::{MeasureBatch, OutlineBatch};
use nitro_xml_render::{CommandBuffer, LayoutReadBatch};
use serde_json::json;
use zip::write::SimpleFileOptions;

const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");
const PICTURE: &str = r#"<p:cNvPr id="4" name="Picture 3""#;

/// `DECK` with the slide-1 picture marked hidden.
fn deck_with_hidden_picture() -> Vec<u8> {
    let mut src = zip::ZipArchive::new(Cursor::new(DECK)).expect("zip");
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for i in 0..src.len() {
        let mut entry = src.by_index(i).expect("entry");
        let name = entry.name().expect("name").to_string();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).expect("read");
        if name == "ppt/slides/slide1.xml" {
            let text = String::from_utf8(bytes).expect("utf-8");
            assert!(text.contains(PICTURE), "fixture changed");
            bytes = text
                .replace(PICTURE, &format!(r#"{PICTURE} hidden="1""#))
                .into_bytes();
        }
        out.start_file(name, opts).expect("start");
        out.write_all(&bytes).expect("write");
    }
    out.finish().expect("finish").into_inner()
}

/// Every string the painter interns, in call order (repeats kept), so a style is seen as its name then its value.
struct Log(Vec<String>);

impl StringIntern for Log {
    fn intern(&mut self, s: &str) -> u32 {
        self.0.push(s.to_owned());
        (self.0.len() - 1) as u32
    }
}

/// How many times slide 1 paints `display: none`.
fn display_none_count(bytes: &[u8]) -> usize {
    let mut pres = Presentation::open(bytes).expect("open");
    let mut log = Log(Vec::new());
    paint_slide_frame(
        &mut CommandBuffer::new(),
        &mut log,
        &mut MeasureBatch::default(),
        &mut OutlineBatch::default(),
        &mut LayoutReadBatch::default(),
        &mut pres,
        &mut Default::default(),
        &SlidePaintViewport {
            slide_index: 0,
            scale: 1.0,
            ..SlidePaintViewport::default()
        },
    )
    .expect("paint");
    log.0
        .windows(2)
        .filter(|w| w[0] == "display" && w[1] == "none")
        .count()
}

/// The picture's id and the slide point at its centre.
fn picture_centre(pres: &mut Presentation) -> (String, f64, f64, bool) {
    let slide = pres.slide(0).expect("slide");
    let pic = slide
        .elements
        .iter()
        .find(|e| e.name.as_deref() == Some("Picture 3"))
        .expect("picture");
    (
        pic.id.clone(),
        pic.x + pic.width / 2.0,
        pic.y + pic.height / 2.0,
        pic.hidden,
    )
}

#[test]
fn catches_a_selection_pane_hidden_shape_painted_clickable_or_selected_by_select_all() {
    // Catches: a shape hidden in PowerPoint's Selection Pane painted on the slide and in the show, taken by a
    // click on the slide (or covering the shape behind it), picked up by Ctrl+A, or losing `hidden` on save.
    let hidden = deck_with_hidden_picture();

    let mut plain = Presentation::open(DECK).expect("open");
    let (id, x, y, was_hidden) = picture_centre(&mut plain);
    assert!(!was_hidden);
    let plain_hit = hit_top_level(plain.slide(0).unwrap(), x, y, 4.0, &TextExtents::new());
    assert_eq!(
        plain_hit.as_deref(),
        Some(id.as_str()),
        "a shown picture is hit"
    );

    let mut pres = Presentation::open(&hidden).expect("open");
    let (hid_id, x, y, is_hidden) = picture_centre(&mut pres);
    assert_eq!(hid_id, id, "the element keeps its id and place");
    assert!(is_hidden, "hidden=\"1\" read");
    let slide = pres.slide(0).unwrap();
    assert_eq!(
        slide.elements.iter().filter(|e| e.hidden).count(),
        1,
        "only the picture is hidden"
    );
    let hit = hit_top_level(slide, x, y, 4.0, &TextExtents::new());
    assert_ne!(hit.as_deref(), Some(id.as_str()), "a hidden picture is hit");

    assert_eq!(
        display_none_count(&hidden),
        display_none_count(DECK) + 1,
        "the hidden picture is painted, or something else was hidden with it"
    );

    let mut ed = PptxEditor::open(&hidden).expect("editor");
    ed.dispatch_command("home.select-all", &json!(null))
        .expect("select all");
    assert!(
        !ed.selection.element_ids.is_empty(),
        "Select All took nothing"
    );
    assert!(
        !ed.selection.element_ids.contains(&id),
        "Select All took the hidden picture"
    );
    // An edit and a save leave the picture hidden.
    let title = ed.selection.element_ids[0].clone();
    ed.select_elements([title]);
    ed.dispatch_command("home.bold", &json!(null))
        .expect("bold");
    let saved = ed.save().expect("save");
    let xml = Package::open(&saved)
        .expect("package")
        .text("ppt/slides/slide1.xml")
        .unwrap()
        .unwrap_or_default()
        .to_owned();
    let tag = xml
        .split("<p:cNvPr ")
        .find(|t| t.contains(r#"name="Picture 3""#))
        .and_then(|t| t.split('>').next())
        .expect("the picture's cNvPr");
    assert!(tag.contains(r#"hidden="1""#), "save dropped hidden: {tag}");
}

/// The `p:cNvPr` open tag of the shape named `name` on slide 1 of `bytes`.
fn c_nv_pr(bytes: &[u8], name: &str) -> Option<String> {
    let xml = Package::open(bytes)
        .expect("package")
        .text("ppt/slides/slide1.xml")
        .unwrap()
        .unwrap_or_default()
        .to_owned();
    xml.split("<p:cNvPr ")
        .find(|t| t.contains(&format!(r#"name="{name}""#)))
        .and_then(|t| t.split('>').next())
        .map(str::to_owned)
}

#[test]
fn catches_selection_pane_hide_show_or_rename_not_saving_undoing_or_taking_bad_input() {
    // Catches: Hide in the Selection Pane not reaching the file or the slide, a hidden shape left selected, Show All
    // missing a shape, a rename not saved, more than one undo step per change, and bad names or ids taken.
    let mut ed = PptxEditor::open(DECK).expect("editor");
    let pres_ids: Vec<(String, Option<String>)> = {
        let mut pres = Presentation::open(DECK).expect("open");
        pres.slide(0)
            .unwrap()
            .elements
            .iter()
            .map(|e| (e.id.clone(), e.name.clone()))
            .collect()
    };
    let pic = pres_ids
        .iter()
        .find(|(_, n)| n.as_deref() == Some("Picture 3"))
        .map(|(i, _)| i.clone())
        .expect("picture");
    let title = pres_ids
        .iter()
        .find(|(_, n)| n.as_deref() == Some("Title 1"))
        .map(|(i, _)| i.clone())
        .expect("title");

    // Hide the selected picture: it leaves the selection; the file and the paint hide it.
    ed.select_elements([pic.clone(), title.clone()]);
    ed.dispatch_command("home.shape-visibility", &json!({ "hidden": true }))
        .expect("hide");
    assert!(
        !ed.selection.element_ids.contains(&pic),
        "hidden shape still selected"
    );
    let saved = ed.save().expect("save");
    assert!(c_nv_pr(&saved, "Picture 3")
        .unwrap()
        .contains(r#"hidden="1""#));
    assert!(c_nv_pr(&saved, "Title 1")
        .unwrap()
        .contains(r#"hidden="1""#));
    assert!(display_none_count(&saved) >= display_none_count(DECK) + 2);

    // One undo step brings both back.
    ed.dispatch_command("edit.undo", &json!(null))
        .expect("undo");
    let saved = ed.save().expect("save");
    assert!(!c_nv_pr(&saved, "Picture 3").unwrap().contains("hidden"));
    assert!(!c_nv_pr(&saved, "Title 1").unwrap().contains("hidden"));

    // Hide one by id, then Show All.
    ed.dispatch_command(
        "home.shape-visibility",
        &json!({ "ids": [pic], "hidden": true }),
    )
    .expect("hide by id");
    assert!(c_nv_pr(&ed.save().unwrap(), "Picture 3")
        .unwrap()
        .contains(r#"hidden="1""#));
    ed.dispatch_command(
        "home.shape-visibility",
        &json!({ "all": true, "hidden": false }),
    )
    .expect("show all");
    let saved = ed.save().expect("save");
    assert!(!c_nv_pr(&saved, "Picture 3").unwrap().contains("hidden"));

    // Rename: saved on cNvPr, one undo step.
    ed.dispatch_command(
        "home.shape-rename",
        &json!({ "id": pic, "name": "  Company logo " }),
    )
    .expect("rename");
    let saved = ed.save().expect("save");
    assert!(
        c_nv_pr(&saved, "Company logo").is_some(),
        "rename not saved"
    );
    assert!(c_nv_pr(&saved, "Picture 3").is_none(), "old name kept");
    ed.dispatch_command("edit.undo", &json!(null))
        .expect("undo");
    assert!(
        c_nv_pr(&ed.save().unwrap(), "Picture 3").is_some(),
        "undo kept the new name"
    );

    // Bad input is refused with nothing changed.
    let before = ed.save().expect("save");
    for (cmd, args) in [
        ("home.shape-rename", json!({ "id": pic, "name": "  " })),
        (
            "home.shape-rename",
            json!({ "id": pic, "name": "two\nlines" }),
        ),
        (
            "home.shape-rename",
            json!({ "id": pic, "name": "x".repeat(256) }),
        ),
        ("home.shape-rename", json!({ "id": "nope", "name": "Logo" })),
        (
            "home.shape-visibility",
            json!({ "ids": ["nope"], "hidden": true }),
        ),
        ("home.shape-visibility", json!({ "ids": [pic] })),
        (
            "home.shape-visibility",
            json!({ "ids": [], "hidden": true }),
        ),
    ] {
        assert!(
            ed.dispatch_command(cmd, &args).is_err(),
            "{cmd} {args} taken"
        );
    }
    assert_eq!(
        ed.save().expect("save"),
        before,
        "a refused change changed the file"
    );
}
