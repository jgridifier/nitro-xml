// SPDX-License-Identifier: MIT
//! Inline picture / drawing edits on paragraph runs (#79).
//!
//! `insert_picture` puts a run at the caret that names its image; the file's bytes are in `DocxHost::media`.
//! Save writes `w:drawing`, `word/media`, and the document image relationship.

use nitro_xml_opc::edit::EditError;
use serde_json::{json, Value};

use super::host::DocxHost;
use crate::picture_look::PictureLook;

/// Attach or replace an inline image descriptor on a run.
///
/// `image` is the JSON object shape produced by the parser (`run.image`).
pub fn set_run_image(
    host: &mut DocxHost,
    block_index: usize,
    run_index: usize,
    image: Value,
) -> Result<(), EditError> {
    let block = host
        .paragraph_mut(block_index)
        .map_err(|e| EditError::Other { message: e })?;
    let runs = block
        .get_mut("runs")
        .and_then(|r| r.as_array_mut())
        .ok_or_else(|| EditError::Other {
            message: format!("runs missing on block {block_index}"),
        })?;
    let run = runs.get_mut(run_index).ok_or_else(|| EditError::Other {
        message: format!("run {run_index} missing on block {block_index}"),
    })?;
    if let Some(obj) = run.as_object_mut() {
        obj.insert("image".into(), image);
    }
    host.mark_touched(block_index);
    Ok(())
}

/// Remove an inline image from a run (keeps text).
pub fn clear_run_image(
    host: &mut DocxHost,
    block_index: usize,
    run_index: usize,
) -> Result<(), EditError> {
    let block = host
        .paragraph_mut(block_index)
        .map_err(|e| EditError::Other { message: e })?;
    let runs = block
        .get_mut("runs")
        .and_then(|r| r.as_array_mut())
        .ok_or_else(|| EditError::Other {
            message: format!("runs missing on block {block_index}"),
        })?;
    let run = runs.get_mut(run_index).ok_or_else(|| EditError::Other {
        message: format!("run {run_index} missing"),
    })?;
    if let Some(obj) = run.as_object_mut() {
        obj.remove("image");
    }
    host.mark_touched(block_index);
    Ok(())
}

/// A picture to put in: the file's bytes, its extension and the size it is shown at, in CSS pixels (96 to the inch).
#[derive(Debug, Clone)]
pub struct NewPicture {
    pub bytes: Vec<u8>,
    pub ext: String,
    pub width_px: f64,
    pub height_px: f64,
    /// The SVG a PNG copy stands in for.
    pub svg: Option<Vec<u8>>,
    pub alt: String,
}

impl NewPicture {
    pub fn new(bytes: Vec<u8>, ext: &str, width_px: f64, height_px: f64) -> Self {
        Self {
            bytes,
            ext: ext.to_owned(),
            width_px,
            height_px,
            svg: None,
            alt: String::new(),
        }
    }
}

/// Put `picture` in line with the text at a byte `offset`. Returns the new run's index.
pub fn insert_picture(
    host: &mut DocxHost,
    block: usize,
    offset: usize,
    picture: NewPicture,
) -> Result<usize, EditError> {
    let mut image = json!({
        "inserted": true,
        "docPrId": next_drawing_id(host),
        "contentType": crate::write::refs::content_type(&format!(".{}", picture.ext)),
        "partName": store(host, picture.bytes, &picture.ext),
        "widthPx": picture.width_px,
        "heightPx": picture.height_px,
    });
    if let Some(svg) = picture.svg {
        image["svgPartName"] = json!(store(host, svg, "svg"));
    }
    if !picture.alt.is_empty() {
        image["altText"] = json!(picture.alt);
    }
    super::text::insert_atom_run(host, block, offset, "image", image)
}

/// Where a picture that text flows around sits; `Inline` is in the line, as a letter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrap {
    Inline,
    Square,
    Tight,
    TopAndBottom,
    Behind,
    InFront,
}

impl Wrap {
    pub const ALL: [(&'static str, Self); 6] = [
        ("inline", Self::Inline),
        ("square", Self::Square),
        ("tight", Self::Tight),
        ("top-bottom", Self::TopAndBottom),
        ("behind", Self::Behind),
        ("front", Self::InFront),
    ];

    /// How the picture sits now, by its command name.
    pub fn of(image: &Value) -> &'static str {
        if image.get("anchored").and_then(Value::as_bool) != Some(true) {
            return "inline";
        }
        let at = image.get("placement");
        let behind = at.and_then(|p| p.get("behindText")?.as_bool()) == Some(true);
        match at.and_then(|p| p.get("wrap")?.as_str()) {
            Some("square") => "square",
            Some("tight" | "through") => "tight",
            Some("topAndBottom") => "top-bottom",
            _ if behind => "behind",
            _ => "front",
        }
    }
}

/// What a Picture Format command changes.
#[derive(Debug, Clone)]
pub enum PictureEdit {
    /// CSS pixels.
    Size(f64, f64),
    /// CSS pixels, and how far the corner of a picture beside the text goes with it, right and down.
    SizeAt([f64; 4]),
    Wrap(Wrap),
    /// `left`, `center` or `right` between the margins; a picture in the line moves with its paragraph instead.
    Align(&'static str),
    /// CSS pixels right and down.
    Move(f64, f64),
    Alt(String),
    Change(NewPicture),
    /// The shares of the whole image cut off at the left, top, right and bottom. The frame follows and the image keeps its
    /// scale; with `true` the frame stays and the image moves behind it.
    Crop([f64; 4], bool),
    /// The whole image cut to this shape (width over height), as much from both sides.
    CropTo(f64),
    /// Clockwise, in degrees.
    Turn(f64),
    /// Turn it to this many degrees.
    TurnTo(f64),
    /// Mirror it as it stands on the page: left to right, or with `true` top to bottom.
    Flip(bool),
    /// The whole image, upright.
    Reset,
    Delete,
}

/// The picture runs of a paragraph the page shows in the line (`anchored == false`) or beside the text.
pub fn picture_runs(block: &Value, anchored: bool) -> Vec<usize> {
    let runs = block.get("runs").and_then(Value::as_array);
    runs.into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, r)| {
            r.get("image").is_some_and(|i| {
                (i.get("anchored").and_then(Value::as_bool) == Some(true)) == anchored
            })
        })
        .map(|(i, _)| i)
        .collect()
}

/// Whether the run holds a picture the commands can change: not a chart or a drawing.
pub fn is_picture(run: &Value) -> bool {
    run.get("image").is_some_and(|i| {
        let named = i.get("partName").and_then(Value::as_str);
        named.is_some_and(|p| !p.is_empty())
            && ["chart", "diagram", "unsupported"]
                .iter()
                .all(|k| i.get(*k).is_none())
    })
}

/// Change the picture of run `run` of paragraph `block`.
pub fn edit_picture(
    host: &mut DocxHost,
    block: usize,
    run: usize,
    edit: &PictureEdit,
) -> Result<(), EditError> {
    super::text::ensure_rewritable(host, block)?;
    let missing = || EditError::refused("picture_not_selected", "Select a picture first");
    let paragraph = host.paragraph(block).map_err(|_| missing())?;
    let picked = paragraph.get("runs").and_then(|r| r.get(run));
    let picked = picked.filter(|r| is_picture(r)).ok_or_else(missing)?;
    let mut image = picked["image"].clone();
    // A picture in the old VML form (`v:imagedata`) has no drawing to change.
    let id = image.get("relId").and_then(Value::as_str).unwrap_or("");
    let embedded = || {
        host.source_document_xml
            .contains(&format!("embed=\"{id}\""))
    };
    if !id.is_empty() && !matches!(edit, PictureEdit::Delete) && !embedded() {
        return Err(EditError::refused(
            "picture_locked",
            "This picture is in an old format that cannot be changed here; delete it and insert it again",
        ));
    }
    let number = |image: &Value, key: &str| {
        let at = image.get("placement").and_then(|p| p.get(key)?.as_f64());
        at.unwrap_or(0.0)
    };
    let mut align = None;
    match edit {
        PictureEdit::Size(w, h) => {
            image["widthPx"] = json!(w.round().max(1.0) as i64);
            image["heightPx"] = json!(h.round().max(1.0) as i64);
        }
        PictureEdit::SizeAt([w, h, dx, dy]) => {
            image["widthPx"] = json!(w.round().max(1.0) as i64);
            image["heightPx"] = json!(h.round().max(1.0) as i64);
            for (key, by) in [("offsetXPx", dx), ("offsetYPx", dy)] {
                let at = image.get("placement").and_then(|p| p.get(key)?.as_f64());
                if let Some(at) = at {
                    image["placement"][key] = json!((at + by).round() as i64);
                }
            }
        }
        PictureEdit::Wrap(Wrap::Inline) => {
            if let Some(image) = image.as_object_mut() {
                image.remove("anchored");
                image.remove("placement");
            }
        }
        PictureEdit::Wrap(wrap) => {
            let was = image.get("placement").cloned();
            let mut at = was.unwrap_or_else(
                || json!({ "relativeFrom": "column", "offsetXPx": 0, "offsetYPx": 0 }),
            );
            at["wrap"] = json!(match wrap {
                Wrap::Tight => "tight",
                Wrap::TopAndBottom => "topAndBottom",
                Wrap::Behind | Wrap::InFront => "none",
                Wrap::Inline | Wrap::Square => "square",
            });
            if *wrap == Wrap::Behind {
                at["behindText"] = json!(true);
            } else if let Some(at) = at.as_object_mut() {
                at.remove("behindText");
            }
            image["anchored"] = json!(true);
            image["placement"] = at;
        }
        PictureEdit::Align(side) => {
            if image.get("anchored").is_some() && image.get("placement").is_some() {
                image["placement"]["relativeFrom"] = json!("margin");
                image["placement"]["align"] = json!(side);
                if let Some(at) = image["placement"].as_object_mut() {
                    at.remove("offsetXPx");
                }
            } else {
                align = Some(*side);
            }
        }
        PictureEdit::Move(dx, dy) => {
            if image.get("placement").is_none() {
                return Err(EditError::refused(
                    "picture_in_line",
                    "This picture is in the line of text. Pick another text wrapping to move it freely",
                ));
            }
            let (x, y) = (number(&image, "offsetXPx"), number(&image, "offsetYPx"));
            let at = &mut image["placement"];
            at["offsetXPx"] = json!((x + dx).round() as i64);
            at["offsetYPx"] = json!((y + dy).round() as i64);
            if let Some(at) = at.as_object_mut() {
                at.remove("align");
            }
        }
        PictureEdit::Crop(crop, keep_box) => crop_to(&mut image, *crop, *keep_box)?,
        PictureEdit::CropTo(shape) => {
            let [l, t, r, b] = PictureLook::of(&image).shares();
            let have =
                side(&image, "widthPx") / (1.0 - l - r) * (1.0 - t - b) / side(&image, "heightPx");
            let (x, y) = if have > *shape {
                ((1.0 - shape / have) / 2.0, 0.0)
            } else {
                (0.0, (1.0 - have / shape) / 2.0)
            };
            crop_to(&mut image, [x, y, x, y], false)?;
        }
        PictureEdit::Turn(by) => {
            let look = PictureLook::of(&image);
            look.turned_to(look.degrees() + by).put(&mut image);
        }
        PictureEdit::TurnTo(degrees) => PictureLook::of(&image).turned_to(*degrees).put(&mut image),
        PictureEdit::Flip(vertical) => {
            // Mirrored on the page, a turned picture is turned the other way.
            let look = PictureLook::of(&image);
            let mut look = look.turned_to(-look.degrees());
            if *vertical {
                look.flip_v = !look.flip_v;
            } else {
                look.flip_h = !look.flip_h;
            }
            look.put(&mut image);
        }
        PictureEdit::Reset => {
            crop_to(&mut image, [0.0; 4], false)?;
            PictureLook::default().put(&mut image);
        }
        PictureEdit::Alt(text) => {
            if text.is_empty() {
                if let Some(image) = image.as_object_mut() {
                    image.remove("altText");
                }
            } else {
                image["altText"] = json!(text);
            }
        }
        PictureEdit::Change(new) => {
            // It keeps its width; the height follows the new file's shape.
            let width = image.get("widthPx").and_then(Value::as_f64).unwrap_or(64.0);
            let height = width * new.height_px / new.width_px.max(1.0);
            image["heightPx"] = json!(height.round().max(1.0) as i64);
            image["contentType"] =
                json!(crate::write::refs::content_type(&format!(".{}", new.ext)));
            image["partName"] = json!(store(host, new.bytes.clone(), &new.ext));
            image["inserted"] = json!(true);
            // The crop was for the old file.
            let mut look = PictureLook::of(&image);
            look.crop = [0; 4];
            look.put(&mut image);
            let svg = new.svg.clone().map(|svg| store(host, svg, "svg"));
            match (svg, image.as_object_mut()) {
                (Some(svg), Some(image)) => {
                    image.insert("svgPartName".into(), json!(svg));
                }
                (None, Some(image)) => {
                    image.remove("svgPartName");
                }
                _ => {}
            }
        }
        PictureEdit::Delete => {}
    }
    let paragraph = host
        .paragraph_mut(block)
        .map_err(|message| EditError::Other { message })?;
    if let Some(side) = align {
        paragraph["align"] = json!(side);
    }
    if let Some(runs) = paragraph.get_mut("runs").and_then(Value::as_array_mut) {
        if matches!(edit, PictureEdit::Delete) {
            runs.remove(run);
            if runs.is_empty() {
                runs.push(json!({ "text": "" }));
            }
        } else {
            runs[run]["image"] = image;
        }
    }
    host.mark_touched(block);
    Ok(())
}

fn side(image: &Value, key: &str) -> f64 {
    let px = image.get(key).and_then(Value::as_f64);
    px.unwrap_or(64.0).max(1.0)
}

/// Crop `image` to `crop` (see [`PictureEdit::Crop`]).
fn crop_to(image: &mut Value, crop: [f64; 4], keep_box: bool) -> Result<(), EditError> {
    let [l, t, r, b] = crop;
    if crop.iter().any(|v| !v.is_finite() || *v < 0.0) || l + r > 0.99 || t + b > 0.99 {
        return Err(EditError::refused(
            "crop_invalid",
            "Each side is 0% or more, and at least 1% of the picture stays each way",
        ));
    }
    let mut look = PictureLook::of(image);
    if !keep_box {
        let [ol, ot, or, ob] = look.shares();
        let (w, h) = (side(image, "widthPx"), side(image, "heightPx"));
        let (whole_w, whole_h) = (w / (1.0 - ol - or), h / (1.0 - ot - ob));
        let (to_w, to_h) = (whole_w * (1.0 - l - r), whole_h * (1.0 - t - b));
        // Beside the text the image stays where it is: its middle moves with the part that is left, along its own sides.
        let at = image.get("placement");
        let offset = |key: &str| at.and_then(|p| p.get(key)?.as_f64());
        if let (Some(x), Some(y)) = (offset("offsetXPx"), offset("offsetYPx")) {
            let way = |flip: bool| if flip { -1.0 } else { 1.0 };
            let dx = ((l - r) - (ol - or)) / 2.0 * whole_w * way(look.flip_h);
            let dy = ((t - b) - (ot - ob)) / 2.0 * whole_h * way(look.flip_v);
            let (sin, cos) = look.degrees().to_radians().sin_cos();
            let x = x + (w - to_w) / 2.0 + dx * cos - dy * sin;
            let y = y + (h - to_h) / 2.0 + dx * sin + dy * cos;
            image["placement"]["offsetXPx"] = json!(x.round() as i64);
            image["placement"]["offsetYPx"] = json!(y.round() as i64);
        }
        image["widthPx"] = json!(to_w.round().max(1.0) as i64);
        image["heightPx"] = json!(to_h.round().max(1.0) as i64);
    }
    look.crop = crop.map(|n| (n * 100_000.0).round() as i64);
    look.put(image);
    Ok(())
}

/// Keep `bytes` for the save, under a part name made of what they are: the same picture put in twice is one part.
fn store(host: &mut DocxHost, bytes: Vec<u8>, ext: &str) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for b in &bytes {
        hash = (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
    }
    let name = format!("word/media/image-{hash:016x}.{ext}");
    host.media
        .entry(name.clone())
        .or_insert_with(|| std::sync::Arc::from(bytes));
    name
}

/// An id for `wp:docPr` past the ones this session gave; Word's own count from 1.
fn next_drawing_id(host: &DocxHost) -> i64 {
    fn walk(v: &Value, max: &mut i64) {
        match v {
            Value::Object(o) => {
                if let Some(n) = o.get("docPrId").and_then(Value::as_i64) {
                    *max = (*max).max(n);
                }
                o.values().for_each(|v| walk(v, max));
            }
            Value::Array(a) => a.iter().for_each(|v| walk(v, max)),
            _ => {}
        }
    }
    let mut max = 100_000;
    host.blocks.iter().for_each(|b| walk(b, &mut max));
    max + 1
}

/// Placeholder image JSON used by unit tests (not a real media part).
pub fn stub_image(part_name: &str, width_emu: u64, height_emu: u64) -> Value {
    json!({
        "partName": part_name,
        "widthEmu": width_emu,
        "heightEmu": height_emu,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catches_set_run_image_attaches_descriptor_without_dropping_text() {
        // Catches: picture edit replacing the run instead of attaching `image` (#79).
        let mut host = DocxHost::stub(vec![json!({
            "type": "paragraph",
            "id": "p0",
            "runs": [{ "text": "cap" }],
        })]);
        set_run_image(
            &mut host,
            0,
            0,
            stub_image("word/media/image1.png", 100, 200),
        )
        .unwrap();
        assert_eq!(host.blocks[0]["runs"][0]["text"], "cap");
        assert_eq!(
            host.blocks[0]["runs"][0]["image"]["partName"],
            "word/media/image1.png"
        );
    }

    const PNG: &[u8] = include_bytes!("../../../../../fixtures/agent-generated/sample.png");

    fn with_picture() -> (Vec<u8>, DocxHost, usize) {
        let bytes = include_bytes!("../../../../../fixtures/generated/docx/pages_10.docx").to_vec();
        let mut host = DocxHost::open(&bytes).expect("open");
        host.ensure_base_blocks();
        let p = (0..host.blocks.len())
            .find(|i| host.blocks[*i]["type"] == "paragraph")
            .expect("paragraph");
        let run = insert_picture(
            &mut host,
            p,
            0,
            NewPicture::new(PNG.to_vec(), "png", 100.0, 50.0),
        );
        run.expect("insert");
        let saved = crate::write::save_docx(&host, &bytes).expect("save");
        let host = DocxHost::open(&saved).expect("reopen");
        (saved, host, p)
    }

    fn edit(host: &mut DocxHost, p: usize, edits: &[PictureEdit]) {
        for e in edits {
            let run = [false, true].map(|a| picture_runs(host.paragraph(p).unwrap(), a));
            let run = run.concat()[0];
            edit_picture(host, p, run, e).expect("edit");
        }
    }

    fn image_of(host: &DocxHost, p: usize) -> Value {
        let runs = host.blocks[p]["runs"].as_array().expect("runs");
        let mut image = runs
            .iter()
            .find_map(|r| r.get("image"))
            .expect("image")
            .clone();
        let image_map = image.as_object_mut().expect("object");
        // What only names it: a picture put in here gets its names on save.
        for key in ["relId", "partName", "inserted", "docPrId", "contentType"] {
            image_map.remove(key);
        }
        image
    }

    #[test]
    fn catches_a_crop_or_turn_lost_on_save_or_moving_the_image() {
        // Catches: a cropped, turned or mirrored picture that the saved file shows whole, upright or at another scale, for a
        // picture that came with the file and for one put in just now.
        let (saved, from_file, p) = with_picture();
        let mut fresh = DocxHost::open(&saved).expect("open");
        fresh.ensure_base_blocks();
        let picture = NewPicture::new(PNG.to_vec(), "png", 100.0, 50.0);
        edit(&mut fresh, p, &[PictureEdit::Delete]);
        insert_picture(&mut fresh, p, 0, picture).expect("insert");
        for mut host in [from_file, fresh] {
            host.ensure_base_blocks();
            let quarter = PictureEdit::Crop([0.25, 0.0, 0.0, 0.1], false);
            edit(
                &mut host,
                p,
                &[quarter, PictureEdit::Turn(90.0), PictureEdit::Flip(false)],
            );
            let image = image_of(&host, p);
            assert_eq!(
                (&image["widthPx"], &image["heightPx"]),
                (&json!(75), &json!(45))
            );
            let look = PictureLook::of(&image);
            assert_eq!(look.crop, [25_000, 0, 0, 10_000]);
            // Mirrored left to right on the page, a quarter turn right is one to the left.
            assert_eq!((look.degrees(), look.flip_h), (270.0, true));
            let out = crate::write::save_docx(&host, &saved).expect("save");
            let mut again = DocxHost::open(&out).expect("reopen");
            again.ensure_base_blocks();
            assert_eq!(image_of(&again, p), image);
            // Beside the text, the image stays put while its left edge is cut.
            edit(
                &mut again,
                p,
                &[PictureEdit::Reset, PictureEdit::Wrap(Wrap::Square)],
            );
            let whole = image_of(&again, p);
            assert_eq!(
                (&whole["widthPx"], &whole["heightPx"]),
                (&json!(100), &json!(50))
            );
            assert!(whole.get("look").is_none());
            edit(
                &mut again,
                p,
                &[PictureEdit::Crop([0.2, 0.0, 0.0, 0.0], false)],
            );
            assert_eq!(image_of(&again, p)["placement"]["offsetXPx"], 20);
            edit(
                &mut again,
                p,
                &[PictureEdit::Crop([0.1, 0.0, 0.1, 0.0], true)],
            );
            assert_eq!(image_of(&again, p)["placement"]["offsetXPx"], 20);
            edit(&mut again, p, &[PictureEdit::CropTo(1.0)]);
            let square = image_of(&again, p);
            assert_eq!(square["widthPx"], square["heightPx"]);
            let too_much = PictureEdit::Crop([0.6, 0.0, 0.5, 0.0], false);
            let run = picture_runs(again.paragraph(p).unwrap(), true)[0];
            assert!(edit_picture(&mut again, p, run, &too_much).is_err());
        }
    }

    #[test]
    fn catches_picture_format_changes_missing_from_a_picture_that_came_with_the_file() {
        // Catches: a resized, wrapped, moved or described picture written back as it was, a refused save, or an anchor Word calls damaged.
        let (bytes, mut host, p) = with_picture();
        host.ensure_base_blocks();
        let run = picture_runs(&host.blocks[p], false)[0];
        for edit in [
            PictureEdit::Size(200.0, 100.0),
            PictureEdit::Alt("A \"red\" dot".into()),
            PictureEdit::Wrap(Wrap::Square),
            PictureEdit::Move(30.0, 20.0),
            PictureEdit::Move(-10.0, 0.0),
        ] {
            edit_picture(&mut host, p, run, &edit).unwrap_or_else(|e| panic!("{edit:?}: {e}"));
        }
        let saved = crate::write::save_docx(&host, &bytes).expect("save");
        let mut again = DocxHost::open(&saved).expect("reopen");
        let image = again.blocks[p]["runs"][run]["image"].clone();
        assert_eq!(image["widthPx"], 200);
        assert_eq!(image["altText"], "A \"red\" dot");
        assert_eq!(image["placement"]["wrap"], "square");
        assert_eq!(image["placement"]["offsetXPx"], 20);
        assert_eq!(image["placement"]["offsetYPx"], 20);
        // Back in the line, then away.
        again.ensure_base_blocks();
        edit_picture(&mut again, p, run, &PictureEdit::Wrap(Wrap::Inline)).expect("inline");
        let e = edit_picture(&mut again, p, run, &PictureEdit::Move(1.0, 1.0)).unwrap_err();
        assert_eq!(e.kind(), "picture_in_line");
        let inline = crate::write::save_docx(&again, &saved).expect("save");
        let mut last = DocxHost::open(&inline).expect("reopen");
        assert!(last.blocks[p]["runs"][run]["image"]
            .get("anchored")
            .is_none());
        last.ensure_base_blocks();
        edit_picture(&mut last, p, run, &PictureEdit::Delete).expect("delete");
        let gone = crate::write::save_docx(&last, &inline).expect("save");
        let gone = DocxHost::open(&gone).expect("reopen");
        assert!(picture_runs(&gone.blocks[p], false).is_empty());
    }

    #[test]
    fn catches_change_picture_keeping_the_old_file_or_stretching_the_new_one() {
        // Catches: Change Picture saving the old image, or squeezing the new one into the old one's shape.
        let (bytes, mut host, p) = with_picture();
        host.ensure_base_blocks();
        let run = picture_runs(&host.blocks[p], false)[0];
        let new = NewPicture::new(b"GIF89a-other".to_vec(), "gif", 10.0, 20.0);
        edit_picture(&mut host, p, run, &PictureEdit::Change(new)).expect("change");
        let saved = crate::write::save_docx(&host, &bytes).expect("save");
        let again = DocxHost::open(&saved).expect("reopen");
        let image = &again.blocks[p]["runs"][run]["image"];
        assert_eq!(image["contentType"], "image/gif");
        assert_eq!(image["widthPx"], 100);
        assert_eq!(image["heightPx"], 200);
    }
}
