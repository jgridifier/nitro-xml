// SPDX-License-Identifier: MIT
//! Inline picture / drawing edits on paragraph runs (#79).
//!
//! `insert_picture` puts a run at the caret that names its image; the file's bytes are in `DocxHost::media`.
//! Save writes `w:drawing`, `word/media`, and the document image relationship.

use nitro_xml_opc::edit::EditError;
use serde_json::{json, Value};

use super::host::DocxHost;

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
    Wrap(Wrap),
    /// `left`, `center` or `right` between the margins; a picture in the line moves with its paragraph instead.
    Align(&'static str),
    /// CSS pixels right and down.
    Move(f64, f64),
    Alt(String),
    Change(NewPicture),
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
