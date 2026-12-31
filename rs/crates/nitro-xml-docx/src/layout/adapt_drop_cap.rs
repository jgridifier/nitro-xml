// SPDX-License-Identifier: MIT
//! Drop caps: a paragraph with a `w:framePr` of its own (`dropCap` in the model) that stands beside the first lines of the
//! next one. [`super::section_flow`] lays the two out together.

use serde_json::Value;

use super::input::LayoutDropCap;
use super::units::twips_to_px;

pub fn drop_cap_of(paragraph: &Value) -> Option<LayoutDropCap> {
    let cap = paragraph.get("dropCap")?;
    let number = |key: &str| cap.get(key).and_then(Value::as_i64);
    Some(LayoutDropCap {
        lines: number("lines").unwrap_or(1).clamp(1, 10) as usize,
        margin: cap.get("kind").and_then(Value::as_str) == Some("margin"),
        distance_px: twips_to_px(number("distanceTwips").unwrap_or(0)),
    })
}
