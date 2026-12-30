// SPDX-License-Identifier: MIT
//! How a picture is cropped, turned and mirrored: `image.look` in the model, `a:srcRect` and `a:xfrm` in the file.
//!
//! The file's own units are kept, so that what is read is what is written: a crop side is in 1/100000 of the image, a turn in
//! 1/60000 of a degree. `widthPx` and `heightPx` of the image are its own box; the page gives a turned one the room it covers.

use nitro_xml_opc::xml::{ns, Attr, Element, Node};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const TURN: i64 = 360 * 60_000;

/// A picture that is not just its whole file, upright.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PictureLook {
    /// Left, top, right and bottom, in 1/100000 of the image; below zero there is a margin around it.
    #[serde(default, skip_serializing_if = "is_whole")]
    pub crop: [i64; 4],
    /// Clockwise, in 1/60000 of a degree, from 0 up to a full turn.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rot: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_h: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_v: bool,
}

fn is_whole(crop: &[i64; 4]) -> bool {
    *crop == [0; 4]
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

impl PictureLook {
    /// The look of `image`; the plain one when it has none.
    pub fn of(image: &Value) -> Self {
        let look = image.get("look").cloned();
        look.and_then(|l| serde_json::from_value(l).ok())
            .unwrap_or_default()
    }

    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    /// Keep it on `image`: a plain picture has no `look`.
    pub fn put(self, image: &mut Value) {
        let Some(image) = image.as_object_mut() else {
            return;
        };
        if self.is_plain() {
            image.remove("look");
        } else {
            image.insert("look".into(), json!(self));
        }
    }

    /// The crop as shares of the image.
    pub fn shares(&self) -> [f64; 4] {
        self.crop.map(|n| n as f64 / 100_000.0)
    }

    pub fn degrees(&self) -> f64 {
        self.rot as f64 / 60_000.0
    }

    pub fn turned_to(mut self, degrees: f64) -> Self {
        self.rot = ((degrees * 60_000.0).round() as i64).rem_euclid(TURN);
        self
    }

    /// The room a `width` by `height` box covers once it is turned.
    pub fn bounds(&self, width: f64, height: f64) -> (f64, f64) {
        match self.rot % (TURN / 2) {
            0 => return (width, height),
            r if r == TURN / 4 => return (height, width),
            _ => {}
        }
        let (sin, cos) = self.degrees().to_radians().sin_cos();
        let (sin, cos) = (sin.abs(), cos.abs());
        (width * cos + height * sin, width * sin + height * cos)
    }

    /// Read it from a `pic:pic`.
    pub(crate) fn read(picture: &Element) -> Self {
        let mut look = Self::default();
        let number = |e: &Element, name: &str| -> i64 {
            let raw = e.attrs.iter().find(|a| a.ns.is_none() && a.local == name);
            let raw = raw.map_or("", |a| a.value.trim());
            match raw.strip_suffix('%') {
                Some(percent) => (percent.parse::<f64>().unwrap_or(0.0) * 1000.0).round() as i64,
                None => raw.parse().unwrap_or(0),
            }
        };
        if let Some(rect) = descend(picture, &["blipFill", "srcRect"]) {
            look.crop = ["l", "t", "r", "b"].map(|side| number(rect, side));
            // Nothing would be left of it: the file is wrong, the picture is not.
            if look.crop[0] + look.crop[2] >= 100_000 || look.crop[1] + look.crop[3] >= 100_000 {
                look.crop = [0; 4];
            }
        }
        if let Some(xfrm) = descend(picture, &["spPr", "xfrm"]) {
            look.rot = number(xfrm, "rot").rem_euclid(TURN);
            let on = |name: &str| {
                let is = |a: &&Attr| a.ns.is_none() && a.local == name;
                xfrm.attrs
                    .iter()
                    .find(is)
                    .is_some_and(|a| matches!(a.value.as_str(), "1" | "true"))
            };
            (look.flip_h, look.flip_v) = (on("flipH"), on("flipV"));
        }
        look
    }

    /// Write it into the `w:drawing` of a picture `width` by `height` EMU large.
    pub(crate) fn write(&self, drawing: &mut Element, width: i64, height: i64) {
        let set = |e: &mut Element, name: &str, value: Option<String>| {
            e.attrs.retain(|a| a.ns.is_some() || a.local != name);
            e.attrs.extend(value.map(|value| Attr {
                ns: None,
                local: name.to_owned(),
                value,
            }));
        };
        each(drawing, &mut |e| match e.local.as_str() {
            "blipFill" => {
                e.children
                    .retain(|c| !matches!(c, Node::Element(c) if c.local == "srcRect"));
                if self.crop != [0; 4] {
                    let mut rect = bare(ns::A, "srcRect");
                    for (side, n) in ["l", "t", "r", "b"].into_iter().zip(self.crop) {
                        set(&mut rect, side, (n != 0).then(|| n.to_string()));
                    }
                    // Right after the blip, where the schema has it.
                    let blip = |c: &Node| matches!(c, Node::Element(c) if c.local == "blip");
                    let at = e.children.iter().position(blip).map_or(0, |i| i + 1);
                    e.children.insert(at, Node::Element(rect));
                }
            }
            "xfrm" => {
                set(e, "rot", (self.rot != 0).then(|| self.rot.to_string()));
                set(e, "flipH", self.flip_h.then(|| "1".to_owned()));
                set(e, "flipV", self.flip_v.then(|| "1".to_owned()));
            }
            // How far the turned picture stands out of its box, which Word keeps free for it.
            "inline" | "anchor" => {
                let (w, h) = self.bounds(width as f64, height as f64);
                let [x, y] = [(w - width as f64) / 2.0, (h - height as f64) / 2.0]
                    .map(|n| n.max(0.0).round() as i64);
                let effect = |c: &Node| matches!(c, Node::Element(c) if c.local == "effectExtent");
                let had = e.children.iter().any(effect);
                e.children.retain(|c| !effect(c));
                let extent = |c: &Node| matches!(c, Node::Element(c) if c.local == "extent");
                if let (true, Some(at)) = (had || x + y > 0, e.children.iter().position(extent)) {
                    let mut room = bare(ns::WP, "effectExtent");
                    for (side, n) in [("l", x), ("t", y), ("r", x), ("b", y)] {
                        set(&mut room, side, Some(n.to_string()));
                    }
                    e.children.insert(at + 1, Node::Element(room));
                }
            }
            _ => {}
        });
    }
}

/// Take every look and drop cap out of `blocks`: the upstream reference draws each picture whole and upright, and a drop
/// cap as a paragraph like any other.
pub fn drop_looks(blocks: &mut [Value]) {
    for block in blocks.iter_mut().filter_map(Value::as_object_mut) {
        block.remove("dropCap");
    }
    fn walk(v: &mut Value) {
        match v {
            Value::Object(o) => {
                if let Some(image) = o.get_mut("image").and_then(Value::as_object_mut) {
                    image.remove("look");
                }
                o.values_mut().for_each(walk);
            }
            Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    blocks.iter_mut().for_each(walk);
}

fn descend<'e>(from: &'e Element, path: &[&str]) -> Option<&'e Element> {
    let mut at = from;
    for name in path {
        at = at.children.iter().find_map(|n| match n {
            Node::Element(e) if e.local == *name => Some(e),
            _ => None,
        })?;
    }
    Some(at)
}

fn each(e: &mut Element, f: &mut dyn FnMut(&mut Element)) {
    f(e);
    for child in &mut e.children {
        if let Node::Element(c) = child {
            each(c, f);
        }
    }
}

fn bare(uri: &str, local: &str) -> Element {
    Element {
        ns: Some(uri.into()),
        local: local.to_owned(),
        attrs: Vec::new(),
        children: Vec::new(),
    }
}
