// SPDX-License-Identifier: MIT
//! Arrowheads on a line: `a:ln/a:headEnd` (the line's start) and `a:ln/a:tailEnd` (its end).
//!
//! The editor model carries a [`LineEnd`] as a patch: each field that is `Some` is written onto the file's own
//! `a:headEnd` / `a:tailEnd` (created when the line has none) and a field that is `None` leaves the file's value alone, so
//! changing only the type of a line keeps the width and length it was authored with.

use nitro_xml_opc::edit::EditError;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `a:headEnd/@type` values (`ST_LineEndType`).
pub const END_TYPES: &[&str] = &["none", "triangle", "stealth", "diamond", "oval", "arrow"];
/// `a:headEnd/@w` and `@len` values (`ST_LineEndWidth`, `ST_LineEndLength`).
pub const END_SIZES: &[&str] = &["sm", "med", "lg"];

/// One end of a line, as authored this session. See the module docs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineEnd {
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub type_: Option<String>,
    /// `a:headEnd/@w`: `sm`, `med` or `lg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<String>,
    /// `a:headEnd/@len`: `sm`, `med` or `lg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub len: Option<String>,
}

impl LineEnd {
    /// A triangle at PowerPoint's default size: what its Arrow and Double Arrow lines carry.
    pub fn triangle() -> Self {
        Self {
            type_: Some("triangle".to_owned()),
            w: Some("med".to_owned()),
            len: Some("med".to_owned()),
        }
    }

    /// Read `{ "type", "w", "len" }`. Anything else, and any value `a:headEnd` does not allow, is refused.
    pub fn parse(what: &str, v: &Value) -> Result<Self, EditError> {
        let obj = v.as_object().ok_or_else(|| EditError::Other {
            message: format!("{what} must be an object with type, w and len"),
        })?;
        let pick = |key: &str, allowed: &[&str]| -> Result<Option<String>, EditError> {
            match obj.get(key) {
                None => Ok(None),
                Some(Value::String(s)) if allowed.contains(&s.as_str()) => Ok(Some(s.clone())),
                Some(_) => Err(EditError::Other {
                    message: format!("{what}.{key} must be one of {}", allowed.join(", ")),
                }),
            }
        };
        if let Some(key) = obj
            .keys()
            .find(|k| !matches!(k.as_str(), "type" | "w" | "len"))
        {
            return Err(EditError::Other {
                message: format!("{what}.{key} is not an arrowhead property"),
            });
        }
        Ok(Self {
            type_: pick("type", END_TYPES)?,
            w: pick("w", END_SIZES)?,
            len: pick("len", END_SIZES)?,
        })
    }

    /// Lay `other` over this one: its `Some` fields win.
    pub fn merge(&mut self, other: &LineEnd) {
        if other.type_.is_some() {
            self.type_.clone_from(&other.type_);
        }
        if other.w.is_some() {
            self.w.clone_from(&other.w);
        }
        if other.len.is_some() {
            self.len.clone_from(&other.len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catches_arrowhead_value_that_a_headend_cannot_hold() {
        // Catches: a made-up arrowhead type or size accepted and written as `a:headEnd/@type`, which PowerPoint
        // would then refuse to open.
        for bad in [
            json!({ "type": "Triangle" }),
            json!({ "type": "open" }),
            json!({ "w": "medium" }),
            json!({ "len": 3 }),
            json!({ "width": "sm" }),
            json!("triangle"),
        ] {
            assert!(LineEnd::parse("headEnd", &bad).is_err(), "{bad}");
        }
        let ok = LineEnd::parse("tailEnd", &json!({ "type": "stealth", "w": "lg" })).expect("ok");
        assert_eq!(ok.type_.as_deref(), Some("stealth"));
        assert_eq!(ok.len, None);
    }

    #[test]
    fn catches_a_second_arrowhead_edit_that_forgets_the_first() {
        // Catches: changing an arrow's size after its type replacing the whole end, so the type falls back to none.
        let mut end = LineEnd::triangle();
        end.merge(&LineEnd {
            type_: Some("oval".to_owned()),
            ..LineEnd::default()
        });
        end.merge(&LineEnd {
            w: Some("lg".to_owned()),
            ..LineEnd::default()
        });
        assert_eq!(end.type_.as_deref(), Some("oval"));
        assert_eq!(end.w.as_deref(), Some("lg"));
        assert_eq!(end.len.as_deref(), Some("med"));
    }
}
