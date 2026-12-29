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
}
