// SPDX-License-Identifier: MIT
//! Picture Format > Adjust: Corrections (brightness and contrast), Color (grayscale, washout, black and white) and
//! picture Transparency. They live on `p:blipFill/a:blip` as `a:lum`, `a:grayscl`, `a:biLevel` and `a:alphaModFix`;
//! this reads them, paints them as a CSS `filter` on the picture, and writes them back.

use std::sync::Arc;

use nitro_xml_opc::xml::{ns, Attr, Element, Node};
use serde::{Deserialize, Serialize};

/// What the Adjust group sets on one picture. Percentages are thousandths of a percent, as the file has them
/// (`40000` is 40%).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PictureAdjust {
    /// `a:lum/@bright`, -100000..=100000.
    #[serde(default)]
    pub bright: i32,
    /// `a:lum/@contrast`, -100000..=100000.
    #[serde(default)]
    pub contrast: i32,
    /// `a:grayscl`.
    #[serde(default)]
    pub grayscale: bool,
    /// `a:biLevel/@thresh`: black and white at this threshold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bilevel: Option<i32>,
    /// `a:alphaModFix/@amt`: how opaque the picture is, 100000 being fully.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<i32>,
}

/// PowerPoint's Washout is `a:lum bright="70000" contrast="-70000"`.
pub const WASHOUT: (i32, i32) = (70_000, -70_000);

fn int_attr(el: &Element, name: &str) -> Option<i32> {
    el.attrs
        .iter()
        .find(|a| a.local == name && a.ns.is_none())
        .and_then(|a| a.value.trim().parse::<i32>().ok())
}

impl PictureAdjust {
    /// The adjustments on `blip` (`a:blip`).
    pub fn read(blip: &Element) -> Self {
        let mut out = Self::default();
        for c in &blip.children {
            let Node::Element(e) = c else { continue };
            if e.ns.as_deref() != Some(ns::A) {
                continue;
            }
            match e.local.as_str() {
                "lum" => {
                    out.bright = int_attr(e, "bright").unwrap_or(0).clamp(-100_000, 100_000);
                    out.contrast = int_attr(e, "contrast")
                        .unwrap_or(0)
                        .clamp(-100_000, 100_000);
                }
                "grayscl" => out.grayscale = true,
                "biLevel" => {
                    out.bilevel = Some(int_attr(e, "thresh").unwrap_or(50_000).clamp(0, 100_000))
                }
                "alphaModFix" => {
                    out.alpha = Some(int_attr(e, "amt").unwrap_or(100_000).clamp(0, 100_000))
                }
                _ => {}
            }
        }
        out
    }

    pub fn is_washout(&self) -> bool {
        (self.bright, self.contrast) == WASHOUT
    }

    /// The CSS `filter` that paints these adjustments, `None` when there are none.
    pub fn css_filter(&self) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        let f = |v: i32| f64::from(v) / 100_000.0;
        if self.grayscale || self.bilevel.is_some() {
            parts.push("grayscale(1)".into());
        }
        // Brightness moves every colour toward white (or black) by the amount; CSS brightness() only scales, so a
        // lighter picture is drawn as a darker negative turned back.
        let b = f(self.bright);
        if b > 0.0 {
            parts.push(format!(
                "invert(1) brightness({}) invert(1)",
                round(1.0 - b)
            ));
        } else if b < 0.0 {
            parts.push(format!("brightness({})", round(1.0 + b)));
        }
        let c = f(self.contrast);
        if c > 0.0 {
            parts.push(format!("contrast({})", round(1.0 / (1.0 - c).max(0.01))));
        } else if c < 0.0 {
            parts.push(format!("contrast({})", round(1.0 + c)));
        }
        if let Some(t) = self.bilevel {
            // Black and white: everything above the threshold goes white, the rest black.
            let t = f(t).clamp(0.01, 0.99);
            parts.push(format!("brightness({}) contrast(100)", round(0.5 / t)));
        }
        if let Some(a) = self.alpha.filter(|a| *a < 100_000) {
            parts.push(format!("opacity({})", round(f(a))));
        }
        (!parts.is_empty()).then(|| parts.join(" "))
    }

    /// Put these adjustments on `blip`, replacing the ones there; other effects on it stay where they are.
    pub fn write(&self, blip: &mut Element) {
        blip.children.retain(|c| {
            !matches!(c, Node::Element(e) if e.ns.as_deref() == Some(ns::A)
                && matches!(e.local.as_str(), "lum" | "grayscl" | "biLevel" | "alphaModFix"))
        });
        let mut add: Vec<Element> = Vec::new();
        if let Some(a) = self.alpha.filter(|a| *a < 100_000) {
            add.push(el("alphaModFix", &[("amt", a)]));
        }
        if let Some(t) = self.bilevel {
            add.push(el("biLevel", &[("thresh", t)]));
        }
        if self.grayscale {
            add.push(el("grayscl", &[]));
        }
        if self.bright != 0 || self.contrast != 0 {
            let mut attrs = Vec::new();
            if self.bright != 0 {
                attrs.push(("bright", self.bright));
            }
            if self.contrast != 0 {
                attrs.push(("contrast", self.contrast));
            }
            add.push(el("lum", &attrs));
        }
        // Effects go before `a:extLst`, the one child with a fixed place.
        let at = blip
            .children
            .iter()
            .position(|c| matches!(c, Node::Element(e) if e.local == "extLst"))
            .unwrap_or(blip.children.len());
        for (i, e) in add.into_iter().enumerate() {
            blip.children.insert(at + i, Node::Element(e));
        }
    }
}

fn round(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn el(local: &str, attrs: &[(&str, i32)]) -> Element {
    Element {
        ns: Some(Arc::from(ns::A)),
        local: local.to_owned(),
        attrs: attrs
            .iter()
            .map(|(k, v)| Attr {
                ns: None,
                local: (*k).to_owned(),
                value: v.to_string(),
            })
            .collect(),
        children: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_picture_adjustments_lost_between_read_and_write_or_painted_wrong() {
        // Catches: a brightness, contrast, grayscale, black and white or transparency setting dropped when written and
        // read back, an extLst pushed in front of the effects, or the paint ignoring them.
        let mut blip = el("blip", &[]);
        blip.children.push(Node::Element(el("extLst", &[])));
        blip.children
            .push(Node::Element(el("lum", &[("bright", 5)])));
        let want = PictureAdjust {
            bright: 20_000,
            contrast: -40_000,
            grayscale: true,
            bilevel: None,
            alpha: Some(60_000),
        };
        want.write(&mut blip);
        assert_eq!(PictureAdjust::read(&blip), want);
        let last = blip.children.last().unwrap();
        assert!(matches!(last, Node::Element(e) if e.local == "extLst"));
        let css = want.css_filter().unwrap();
        assert!(
            css.starts_with("grayscale(1) invert(1) brightness(0.8) invert(1) contrast(0.6)"),
            "{css}"
        );
        assert!(css.ends_with("opacity(0.6)"), "{css}");

        PictureAdjust::default().write(&mut blip);
        assert_eq!(PictureAdjust::read(&blip), PictureAdjust::default());
        assert_eq!(blip.children.len(), 1, "only extLst stays");
        assert_eq!(PictureAdjust::default().css_filter(), None);
    }
}
