// SPDX-License-Identifier: MIT
//! Picture Format basics (#1424): Change Picture, Crop (sides and aspect ratio), Reset Picture and Alt Text. Each is
//! one undo step, saves as the markup PowerPoint reads (`a:srcRect`, a new image part, `p:cNvPr/@descr`) and keeps what
//! the edit did not touch.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

/// Slide 1: a title, a content placeholder, the 192 x 96 px picture "Picture 3" (alt text "sample.png") and a table.
const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) -> Result<(), String> {
    ed.dispatch_command(id, &args).map_err(|e| e.to_string())
}

fn picture(ed: &PptxEditor) -> (String, [f64; 4], Option<[f64; 4]>) {
    let el = ed.session.host.slides[0]
        .elements
        .iter()
        .find(|e| e.type_ == "picture")
        .expect("a picture on slide 1");
    (el.id.clone(), [el.x, el.y, el.width, el.height], el.crop)
}

/// The `p:pic` element named `name` in slide 1 of `bytes`, and the slide's relationships part.
fn pic_xml(bytes: &[u8], name: &str) -> (String, String) {
    let mut pkg = Package::open(bytes).expect("package");
    let xml = pkg
        .text("ppt/slides/slide1.xml")
        .expect("read")
        .expect("slide part")
        .to_owned();
    let at = xml.find(&format!("name=\"{name}\"")).expect(name);
    let start = xml[..at].rfind("<p:pic>").expect("p:pic");
    let end = at + xml[at..].find("</p:pic>").expect("end") + "</p:pic>".len();
    let rels = pkg
        .text("ppt/slides/_rels/slide1.xml.rels")
        .expect("read")
        .expect("rels")
        .to_owned();
    (xml[start..end].to_owned(), rels)
}

/// A PNG header of `w` x `h`: all that sizing a changed picture reads.
fn png(w: u32, h: u32) -> String {
    let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
    b.extend_from_slice(b"IHDR");
    b.extend_from_slice(&w.to_be_bytes());
    b.extend_from_slice(&h.to_be_bytes());
    b.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    b.extend_from_slice(&[0, 0, 0, 0]);
    b.extend_from_slice(b"IEND");
    b.extend_from_slice(&[0xAE, 0x42, 0x60, 0x82]);
    nitro_xml_pptx::edit::picture::encode_base64(&b)
}

fn close(a: [f64; 4], b: [f64; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01)
}

#[test]
fn catches_crop_and_alt_text_not_saving_not_undoing_in_one_step_or_moving_the_image() {
    // Catches: Crop changing only the model (no a:srcRect on save), the image sliding or stretching when a side is
    // cropped (the box must follow the visible part), Reset not bringing the whole image back, a crop not read back on
    // reopen, Alt Text not landing in descr, and any of these taking more than one undo step.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let (id, start, crop) = picture(&ed);
    assert_eq!(crop, None);
    ed.select_elements([id.clone()]);

    run(&mut ed, "picture.crop", json!({ "left": 25 })).expect("crop left");
    let (_, after, crop) = picture(&ed);
    assert!(
        close(
            after,
            [
                start[0] + start[2] * 0.25,
                start[1],
                start[2] * 0.75,
                start[3]
            ]
        ),
        "the left edge comes in by a quarter of the image, the rest stays: {start:?} -> {after:?}"
    );
    assert_eq!(crop, Some([0.25, 0.0, 0.0, 0.0]));
    // Cropping the right too keeps the left crop and the image's scale.
    run(&mut ed, "picture.crop", json!({ "right": 25 })).expect("crop right");
    let (_, after, _) = picture(&ed);
    assert!(
        close(
            after,
            [
                start[0] + start[2] * 0.25,
                start[1],
                start[2] * 0.5,
                start[3]
            ]
        ),
        "{after:?}"
    );
    run(&mut ed, "edit.undo", Value::Null).expect("undo");
    assert_eq!(
        picture(&ed).2,
        Some([0.25, 0.0, 0.0, 0.0]),
        "one undo takes back one crop"
    );

    run(
        &mut ed,
        "format.alt-text",
        json!({ "value": "Sales by region" }),
    )
    .expect("alt text");
    let saved = ed.save().expect("save");
    let (pic, _) = pic_xml(&saved, "Picture 3");
    assert!(pic.contains("<a:srcRect l=\"25000\"/>"), "{pic}");
    assert!(pic.contains("descr=\"Sales by region\""), "{pic}");
    assert!(pic.contains("<a:stretch>"), "the fill mode stays: {pic}");

    // Reopened, the crop is read back; Reset brings the whole image and its box back, and the alt text can be cleared.
    let mut again = PptxEditor::open(&saved).expect("reopen");
    let (id, reopened, crop) = picture(&again);
    assert!(close(reopened, after_left(start)), "{reopened:?}");
    assert!(crop.is_some_and(|c| (c[0] - 0.25).abs() < 1e-9), "{crop:?}");
    again.select_elements([id]);
    run(&mut again, "picture.reset", Value::Null).expect("reset");
    assert!(close(picture(&again).1, start), "{:?}", picture(&again).1);
    run(&mut again, "format.alt-text", json!({ "value": "" })).expect("clear alt");
    let resaved = again.save().expect("resave");
    let (pic, _) = pic_xml(&resaved, "Picture 3");
    assert!(
        !pic.contains("srcRect ") && !pic.contains("srcRect>"),
        "no crop left (an empty a:srcRect, as PowerPoint writes it): {pic}"
    );
    assert!(!pic.contains("descr="), "{pic}");
    assert!(
        pic.contains("<a:ext cx=\"1828800\" cy=\"914400\"/>"),
        "{pic}"
    );
}

fn after_left(start: [f64; 4]) -> [f64; 4] {
    [
        start[0] + start[2] * 0.25,
        start[1],
        start[2] * 0.75,
        start[3],
    ]
}

#[test]
fn catches_crop_to_shape_and_change_picture_stretching_or_losing_the_picture_settings() {
    // Catches: Crop to 1:1 stretching the image instead of trimming the sides, Change Picture squashing a new image of
    // another shape into the old box, keeping the old crop, still pointing at the old image on save, or dropping the
    // alt text; and a picture command acting on a shape that is not a picture.
    let mut ed = PptxEditor::open(DECK).expect("open");
    let (id, start, _) = picture(&ed);
    ed.select_elements([id.clone()]);
    run(&mut ed, "picture.crop-aspect", json!({ "value": "1:1" })).expect("square");
    let (_, sq, crop) = picture(&ed);
    assert_eq!(crop, Some([0.25, 0.0, 0.25, 0.0]));
    assert!(close(sq, [start[0] + 48.0, start[1], 96.0, 96.0]), "{sq:?}");

    // A tall image (1 x 2) goes in the old box at its own shape, centred, with no crop.
    run(&mut ed, "picture.change", json!({ "data": png(100, 200) })).expect("change");
    let (_, changed, crop) = picture(&ed);
    assert_eq!(crop, None);
    assert!(
        close(changed, [sq[0] + 24.0, sq[1], 48.0, 96.0]),
        "{changed:?}"
    );
    let saved = ed.save().expect("save");
    let (pic, rels) = pic_xml(&saved, "Picture 3");
    let embed = pic
        .split("r:embed=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .expect("blip");
    assert_ne!(embed, "rId3", "the picture points at the new image: {pic}");
    assert!(rels.contains(&format!("Id=\"{embed}\"")), "{rels}");
    assert!(!pic.contains("srcRect"), "{pic}");
    assert!(pic.contains("descr=\"sample.png\""), "{pic}");
    run(&mut ed, "edit.undo", Value::Null).expect("undo");
    assert_eq!(
        picture(&ed).2,
        Some([0.25, 0.0, 0.25, 0.0]),
        "one undo brings the old image and crop back"
    );

    // Not a picture: refused, nothing changes. Bad values are refused too.
    let title = ed.session.host.slides[0].elements[0].id.clone();
    ed.select_elements([title]);
    assert!(run(&mut ed, "picture.crop", json!({ "left": 10 })).is_err());
    ed.select_elements([id]);
    assert!(run(&mut ed, "picture.crop", json!({ "left": 60, "right": 50 })).is_err());
    assert!(run(&mut ed, "picture.crop-aspect", json!({ "value": "wide" })).is_err());
    assert!(
        run(&mut ed, "picture.crop", Value::Null).is_err(),
        "Crop with no side is no edit"
    );
    assert!(run(
        &mut ed,
        "picture.change",
        json!({ "data": "bm90IGFuIGltYWdl" })
    )
    .is_err());
    assert_eq!(picture(&ed).2, Some([0.25, 0.0, 0.25, 0.0]));
}

#[test]
fn a_turned_or_flipped_picture_stays_in_place_while_it_is_cropped() {
    // Catches: cropping a turned picture sliding what is left of it across the slide, a flipped one losing the wrong
    // side, and dragging the image behind its box moving the box.
    for (turn, flip) in [(90.0, false), (30.0, true)] {
        let mut ed = PptxEditor::open(DECK).expect("open");
        let (id, start, _) = picture(&ed);
        ed.select_elements([id.clone()]);
        {
            let el = &mut ed.session.host.slides[0].elements;
            let el = el.iter_mut().find(|e| e.id == id).expect("picture");
            el.rotation = turn;
            el.flip_horizontal = flip;
        }
        run(&mut ed, "picture.crop", json!({ "left": 50 })).expect("crop");
        let (_, after, _) = picture(&ed);
        // Half the image is left: its centre is a quarter of the width along the picture's own axis.
        let along = start[2] / 4.0 * if flip { -1.0 } else { 1.0 };
        let (sin, cos) = f64::sin_cos(f64::to_radians(turn));
        let (cx, cy) = (start[0] + start[2] / 2.0, start[1] + start[3] / 2.0);
        let (w, h) = (start[2] / 2.0, start[3]);
        let want = [cx + along * cos - w / 2.0, cy + along * sin - h / 2.0, w, h];
        assert!(close(after, want), "{turn} {flip}: {after:?}, not {want:?}");

        let pan = json!({ "left": 20, "right": 30, "keepBox": true });
        run(&mut ed, "picture.crop", pan).expect("pan");
        assert!(close(picture(&ed).1, want));
        assert_eq!(picture(&ed).2, Some([0.2, 0.0, 0.3, 0.0]));
        run(&mut ed, "edit.undo", Value::Null).expect("undo");
        run(&mut ed, "picture.reset", Value::Null).expect("reset");
        assert!(close(picture(&ed).1, start), "{:?}", picture(&ed).1);
    }
}
