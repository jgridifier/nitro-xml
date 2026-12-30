// SPDX-License-Identifier: MIT
//! The Picture Format tab, on the picture picked with the pointer. The changes are the docx crate's
//! (`nitro_xml_docx::edit::drawing`).

use nitro_xml_docx::edit::drawing::{
    edit_picture, is_picture, picture_runs, NewPicture, PictureEdit, Wrap,
};
use nitro_xml_docx::edit::host::DocxHost;
use nitro_xml_docx::picture_look::PictureLook;
use serde_json::{json, Value};

use super::Item;
use crate::docx::DocxState;
use crate::office_edit::{esc, OfficeEffect};

/// CSS pixels to the inch.
const PX: f64 = 96.0;
/// The largest side of a picture Word takes, 22 inches.
const SIDE_MAX: f64 = 22.0 * PX;

pub(super) const ITEMS: &[Item] = &[
    ("picture.change", "Change Picture"),
    ("picture.size", "Picture Size"),
    ("picture.wrap", "Wrap Text"),
    ("picture.position", "Position"),
    ("picture.move", "Move Picture"),
    ("picture.delete", "Delete Picture"),
    ("picture.crop", "Crop"),
    ("picture.crop-aspect", "Crop to Aspect Ratio"),
    ("picture.reset", "Reset Picture"),
    ("arrange.rotate-right", "Rotate Right 90\u{b0}"),
    ("arrange.rotate-left", "Rotate Left 90\u{b0}"),
    ("arrange.flip-horizontal", "Flip Horizontal"),
    ("arrange.flip-vertical", "Flip Vertical"),
    ("format.rotation", "Rotation"),
    ("format.alt-text", "Alt Text"),
    ("format.height", "Height"),
    ("format.width", "Width"),
    ("format.height-step", "Height"),
    ("format.width-step", "Width"),
];

/// The picked picture: its paragraph's id and the run that holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Picked {
    paragraph: String,
    run: usize,
}

impl DocxState {
    /// Pick the picture the pointer is on: `<paragraph id>:<n>` is the n-th one in the lines of a paragraph,
    /// `float:<page>:<n>` the n-th one beside the text of a page, anything else none. Whether one is picked now.
    pub fn pick_picture(&mut self, at: &str) -> bool {
        if let Some(story) = self.story_mut() {
            return story.pick_picture(at);
        }
        self.picked = self.find_picture(at);
        self.picked.is_some()
    }

    fn find_picture(&self, at: &str) -> Option<Picked> {
        let (place, n) = at.rsplit_once(':')?;
        let n: usize = n.parse().ok()?;
        let (view_id, anchored, n) = match place.strip_prefix("float:") {
            Some(page) => {
                let page: usize = page.parse().ok()?;
                let floats = self.session.result.pages.get(page)?.floats.as_ref()?;
                let id = &floats.get(n)?.block_id;
                let before = floats[..n].iter().filter(|f| f.block_id == *id).count();
                (id.as_str(), true, before)
            }
            None => (place, false, n),
        };
        let host = &self.edit.as_ref()?.session.host;
        let block = host.block_at(self.block_index_from_view(view_id)?)?;
        let run = *picture_runs(block, anchored).get(n)?;
        is_picture(block.get("runs")?.get(run)?).then(|| Picked {
            paragraph: block["id"].as_str().unwrap_or("").to_owned(),
            run,
        })
    }

    /// The picked picture's paragraph, run and image; `None` once an edit or undo took it away.
    fn picked_image(&self) -> Option<(usize, usize, &Value)> {
        let picked = self.picked.as_ref()?;
        let host = &self.edit.as_ref()?.session.host;
        let id = Some(picked.paragraph.as_str());
        let block = host
            .blocks
            .iter()
            .position(|b| b.get("id").and_then(Value::as_str) == id)
            .or_else(|| host.cell_index(host.find_cell_paragraph(&picked.paragraph)?))?;
        let run = host.block_at(block)?.get("runs")?.get(picked.run)?;
        is_picture(run).then(|| (block, picked.run, &run["image"]))
    }

    pub(super) fn picture_command(
        &mut self,
        name: &str,
        arg: Option<&str>,
    ) -> Option<Result<OfficeEffect, String>> {
        if !ITEMS.iter().any(|(id, _)| *id == name) {
            return None;
        }
        Some(self.run_picture(name, arg.unwrap_or("")))
    }

    fn run_picture(&mut self, name: &str, arg: &str) -> Result<OfficeEffect, String> {
        let Some((block, run, image)) = self.picked_image() else {
            return Ok(OfficeEffect::Refused {
                code: "picture_not_selected".into(),
                message: "Click a picture first.".into(),
            });
        };
        let px = |key: &str| {
            image
                .get(key)
                .and_then(Value::as_f64)
                .unwrap_or(PX)
                .max(1.0)
        };
        let (w, h) = (px("widthPx"), px("heightPx"));
        let (label, edit) = match name {
            // The boxes keep the picture's proportions, as Word does.
            "format.height" => {
                let to = side(arg)?;
                ("picture size", PictureEdit::Size(w * to / h, to))
            }
            "format.width" => {
                let to = side(arg)?;
                ("picture size", PictureEdit::Size(to, h * to / w))
            }
            // A press of a box's arrows: a tenth of an inch more or less.
            "format.height-step" => {
                let to = stepped(h, arg)?;
                ("picture size", PictureEdit::Size(w * to / h, to))
            }
            "format.width-step" => {
                let to = stepped(w, arg)?;
                ("picture size", PictureEdit::Size(to, h * to / w))
            }
            "picture.size" => {
                // From a handle at the top or left the corner moves too: `width,height,right,down`.
                let four: Vec<f64> = arg
                    .split(',')
                    .filter_map(|n| n.trim().parse().ok())
                    .collect();
                let [w, h, dx, dy] = match four[..] {
                    [w, h] => [w, h, 0.0, 0.0],
                    [w, h, dx, dy] => [w, h, dx, dy],
                    _ => return Err("picture_size_invalid: two numbers of pixels".into()),
                };
                let fits = |n: f64| (1.0..=SIDE_MAX).contains(&n);
                if !fits(w) || !fits(h) {
                    return Err("picture_size_invalid: a side is 1 to 2112 pixels".into());
                }
                ("picture size", PictureEdit::SizeAt([w, h, dx, dy]))
            }
            "picture.move" => {
                let [dx, dy] = pair(arg)?;
                ("move picture", PictureEdit::Move(dx, dy))
            }
            "picture.wrap" => {
                let (_, wrap) = Wrap::ALL.iter().find(|(n, _)| *n == arg).ok_or(
                    "picture_wrap_invalid: inline, square, tight, top-bottom, behind or front",
                )?;
                ("wrap text", PictureEdit::Wrap(*wrap))
            }
            "picture.position" => {
                let side = ["left", "center", "right"].into_iter().find(|s| *s == arg);
                let side = side.ok_or("picture_position_invalid: left, center or right")?;
                ("picture position", PictureEdit::Align(side))
            }
            "format.alt-text" => ("alt text", PictureEdit::Alt(arg.trim().to_owned())),
            "picture.crop" => {
                let (crop, keep_box) = crop_arg(arg, PictureLook::of(image).shares())?;
                ("crop", PictureEdit::Crop(crop, keep_box))
            }
            "picture.crop-aspect" => {
                let shape = arg.split_once(':').and_then(|(w, h)| {
                    let n = |s: &str| s.trim().parse::<f64>().ok().filter(|n| *n > 0.0);
                    Some(n(w)? / n(h)?).filter(|n| n.is_finite() && *n > 0.0)
                });
                let shape = shape.ok_or("crop_invalid: a shape such as 16:9 or 1:1")?;
                ("crop", PictureEdit::CropTo(shape))
            }
            "picture.reset" => ("reset picture", PictureEdit::Reset),
            "arrange.rotate-right" => ("rotate picture", PictureEdit::Turn(90.0)),
            "arrange.rotate-left" => ("rotate picture", PictureEdit::Turn(-90.0)),
            "arrange.flip-horizontal" => ("flip picture", PictureEdit::Flip(false)),
            "arrange.flip-vertical" => ("flip picture", PictureEdit::Flip(true)),
            "format.rotation" => {
                let degrees = arg
                    .trim()
                    .trim_end_matches('\u{b0}')
                    .trim_end()
                    .parse::<f64>();
                let degrees = degrees.ok().filter(|n| n.abs() <= 3600.0);
                let degrees =
                    degrees.ok_or("picture_rotation_invalid: type an angle, such as 45")?;
                ("rotate picture", PictureEdit::TurnTo(degrees))
            }
            "picture.change" => ("change picture", PictureEdit::Change(new_picture(arg)?)),
            _ => ("delete picture", PictureEdit::Delete),
        };
        let edit_session = self.edit.as_mut().ok_or("no edit session")?;
        edit_session
            .session
            .batch(label, |host: &mut DocxHost| {
                edit_picture(host, block, run, &edit)
            })
            .map_err(crate::docx_edit::edit_err)?;
        if matches!(edit, PictureEdit::Delete) {
            self.picked = None;
            // Typing goes on where the picture was.
            let host = &self.edit.as_ref().ok_or("no edit session")?.session.host;
            let runs = host.block_at(block).and_then(|b| b["runs"].as_array());
            let before = runs.into_iter().flatten().take(run);
            let off = before
                .filter_map(|r| r["text"].as_str())
                .map(str::len)
                .sum();
            self.set_caret(block, off);
        }
        Ok(OfficeEffect::Applied)
    }

    /// What the tab shows for the picked picture: `data-pfh` / `data-pfw` its size in inches, `data-wpwrap` how text
    /// flows around it, `data-wpalt` its description. Nothing when none is picked.
    pub(super) fn picture_state(&self) -> String {
        let Some((block, run, image)) = self.picked_image() else {
            return String::new();
        };
        let inch = |key: &str| {
            let px = image.get(key).and_then(Value::as_f64).unwrap_or(0.0);
            ((px / PX * 100.0).round() / 100.0).to_string()
        };
        let host = self.edit.as_ref().map(|e| &e.session.host);
        let side = image
            .get("placement")
            .and_then(|p| p.get("align")?.as_str())
            .map(str::to_owned)
            .or_else(|| {
                image.get("anchored").is_none().then_some(())?;
                let align =
                    nitro_xml_docx::edit::home::paragraph_value(host?, block, "align", false);
                Some(align?.as_str()?.to_owned())
            });
        let look = PictureLook::of(image);
        let crop = json!({ "id": self.picture_key(block, run), "crop": look.shares() });
        format!(
            "<span hidden data-pformat data-wpic=\"1\" data-pfr=\"{}\" data-pcrop=\"{}\" data-pfh=\"{}\" data-pfw=\"{}\" data-wpwrap=\"{}\" data-wpside=\"{}\" data-wpalt=\"{}\"></span>",
            (look.degrees() * 100.0).round() / 100.0,
            esc(&crop.to_string()),
            inch("heightPx"),
            inch("widthPx"),
            Wrap::of(image),
            esc(side.as_deref().unwrap_or("left")),
            esc(image.get("altText").and_then(Value::as_str).unwrap_or("")),
        )
    }

    /// The picked picture for the loader's frame around it: `{"picked":true,"free":<can be dragged>,"key"}` or `{}`.
    pub fn picked_json(&self) -> Value {
        if let Some(story) = self.story_ref() {
            return story.picked_json();
        }
        match self.picked_image() {
            Some((block, run, image)) => json!({
                "picked": true,
                "free": Wrap::of(image) != "inline",
                "key": self.picture_key(block, run),
            }),
            None => json!({}),
        }
    }

    /// Where the picture is on the page now, as [`Self::pick_picture`] takes it.
    fn picture_key(&self, block: usize, run: usize) -> Option<String> {
        let view_id = self.view_block_id(block);
        let paragraph = self.edit.as_ref()?.session.host.block_at(block)?;
        let nth = |anchored| {
            let all = picture_runs(paragraph, anchored);
            all.into_iter().position(|r| r == run)
        };
        if let Some(n) = nth(false) {
            return Some(format!("{view_id}:{n}"));
        }
        let mut left = nth(true)?;
        for (p, page) in self.session.result.pages.iter().enumerate() {
            for (n, float) in page.floats.iter().flatten().enumerate() {
                if float.block_id != view_id {
                    continue;
                }
                if left == 0 {
                    return Some(format!("float:{p}:{n}"));
                }
                left -= 1;
            }
        }
        None
    }
}

/// A typed side in inches (`2`, `2 in`, `5 cm`, `72 pt`) as CSS pixels.
fn side(text: &str) -> Result<f64, String> {
    let bare = text.trim().trim_end_matches('"').trim();
    let (bare, per) = [
        ("in", PX),
        ("cm", PX / 2.54),
        ("mm", PX / 25.4),
        ("pt", PX / 72.0),
    ]
    .iter()
    .find_map(|(unit, per)| Some((bare.strip_suffix(unit)?.trim(), *per)))
    .unwrap_or((bare, PX));
    bare.parse::<f64>()
        .ok()
        .map(|n| n * per)
        .filter(|n| (1.0..=SIDE_MAX).contains(n))
        .ok_or_else(|| "picture_size_invalid: type a size up to 22 inches, such as 2.5".into())
}

/// `{"left","top","right","bottom"}` in percent of the image, a side not given staying as it is, and `keepBox`.
fn crop_arg(arg: &str, mut crop: [f64; 4]) -> Result<([f64; 4], bool), String> {
    let bad = || "crop_invalid: {\"left\",\"top\",\"right\",\"bottom\"} in percent".to_owned();
    let spec: Value = serde_json::from_str(arg).map_err(|_| bad())?;
    for (side, key) in crop.iter_mut().zip(["left", "top", "right", "bottom"]) {
        if let Some(percent) = spec.get(key) {
            *side = percent.as_f64().ok_or_else(bad)? / 100.0;
        }
    }
    Ok((crop, spec.get("keepBox") == Some(&json!(true))))
}

fn stepped(side: f64, inches: &str) -> Result<f64, String> {
    let by = inches.trim().parse::<f64>().ok().filter(|n| n.is_finite());
    let by = by.ok_or("picture_size_invalid: a number of inches")?;
    Ok((side + by * PX).clamp(PX / 10.0, SIDE_MAX))
}

fn pair(arg: &str) -> Result<[f64; 2], String> {
    let two = arg.split_once(',').and_then(|(a, b)| {
        let n = |s: &str| s.trim().parse::<f64>().ok().filter(|n| n.is_finite());
        Some([n(a)?, n(b)?])
    });
    two.ok_or_else(|| "picture_size_invalid: two numbers of pixels".into())
}

/// `{"data","fallback"}` as `insert.picture` takes it.
fn new_picture(arg: &str) -> Result<NewPicture, String> {
    let spec: Value = serde_json::from_str(arg)
        .map_err(|_| "picture_data_invalid: picture.change needs {\"data\"}".to_owned())?;
    super::insert::read_picture(&spec).map(|(picture, _)| picture)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTES: &[u8] = include_bytes!("../../../../../demo/samples/notes.docx");
    const PNG: &[u8] = include_bytes!("../../../../../fixtures/agent-generated/sample.png");

    fn run(s: &mut DocxState, id: &str) {
        s.dispatch_chrome(id)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        s.refresh_view(NOTES).expect("refresh");
    }

    #[test]
    fn a_picked_picture_takes_the_tab_s_commands() {
        // Catches: Picture Format doing nothing, the frame losing its picture once the text flows around it, or the size boxes stretching it.
        let mut s = DocxState::open(NOTES).expect("open");
        s.ensure_edit(NOTES).expect("edit");
        let data = nitro_xml_pptx::edit::picture::encode_base64(PNG);
        let spec = json!({ "data": data, "width": 200, "height": 100 });
        run(&mut s, &format!("insert.picture={spec}"));
        let id = s
            .session
            .model
            .blocks
            .iter()
            .find(|b| !picture_runs(b, false).is_empty())
            .and_then(|b| b["id"].as_str())
            .expect("the picture's paragraph")
            .to_owned();
        assert!(s.picture_state().is_empty());
        assert!(!s.pick_picture(&format!("{id}:7")));
        assert!(s.pick_picture(&format!("{id}:0")));
        run(&mut s, "format.width=1");
        let shown = s.picture_state();
        assert!(
            shown.contains("data-pfw=\"1\"") && shown.contains("data-pfh=\"0.5\""),
            "{shown}"
        );
        run(&mut s, "picture.wrap=square");
        run(&mut s, "picture.move=40,10");
        let shown = s.picture_state();
        assert!(shown.contains("data-wpwrap=\"square\""), "{shown}");
        // It is beside the text now, and still the picked one.
        assert_eq!(s.picked_json()["free"], true);
        crate::docx_refresh::tests::settle(&mut s);
        assert_eq!(s.picked_json()["key"], "float:0:0");
        // The text goes around it.
        let page = serde_json::to_value(&s.session.result.pages[0]).expect("page");
        let of = |v: &Value, key: &str| v[key].as_f64().unwrap_or(0.0);
        let float = &page["floats"][0];
        let (fx, fy) = (of(float, "xPx"), of(float, "yPx"));
        let mut beside = 0;
        for block in page["columns"][0]["blocks"].as_array().expect("blocks") {
            for line in block["lines"].as_array().into_iter().flatten() {
                let y = of(&page, "marginTopPx") + of(block, "yPx") + of(line, "yPx");
                if y + of(line, "heightPx") <= fy || y >= fy + of(float, "heightPx") {
                    continue;
                }
                for word in line["fragments"].as_array().into_iter().flatten() {
                    let x = of(&page, "marginLeftPx") + of(word, "xPx");
                    let clear = x + of(word, "widthPx") <= fx || x >= fx + of(float, "widthPx");
                    assert!(clear, "{word} runs under the picture");
                    beside += 1;
                }
            }
        }
        assert!(beside > 0, "no text beside the picture");
        assert!(s.pick_picture("float:0:0"));
        // Turned, the picture keeps its size, and the frame and the boxes of the tab know the angle.
        run(&mut s, "picture.crop={\"left\":50}");
        run(&mut s, "arrange.rotate-right");
        run(&mut s, "format.height-step=0.1");
        let shown = s.picture_state();
        for part in ["data-pfr=\"90\"", "[0.5,0.0,0.0,0.0]", "data-pfh=\"0.6\""] {
            assert!(shown.contains(part), "{part}: {shown}");
        }
        assert!(s.dispatch_chrome("picture.crop={\"left\":101}").is_err());
        run(&mut s, "picture.reset");
        assert!(s.picture_state().contains("data-pfr=\"0\""));
        run(&mut s, "format.alt-text=A sample");
        assert!(s.picture_state().contains("data-wpalt=\"A sample\""));
        run(&mut s, "picture.delete");
        assert!(s.picture_state().is_empty());
        for _ in 0..10 {
            run(&mut s, "edit.undo");
        }
        assert_eq!(s.save_bytes(NOTES).expect("save"), NOTES);
        assert!(matches!(
            s.dispatch_chrome("picture.wrap=square"),
            Ok(OfficeEffect::Refused { .. })
        ));
    }
}
