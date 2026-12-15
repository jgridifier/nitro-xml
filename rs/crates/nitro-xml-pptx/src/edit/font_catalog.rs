// SPDX-License-Identifier: MIT
//! The Font box's list of faces for one presentation: the theme's Headings and Body faces, and every face the slides
//! name on a shape or a run. The list the box shows is built from these in the loader (it adds the common Office faces
//! and the session's recent picks); the engine owns what the deck itself says.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::host::{EditableElement, PptxHost};

fn add_face(into: &mut BTreeSet<String>, face: Option<&str>) {
    let Some(face) = face.map(str::trim) else {
        return;
    };
    // `+mj-lt` / `+mn-lt` are theme references, not faces: the theme's own entries stand for them.
    if face.is_empty() || face.starts_with('+') {
        return;
    }
    into.insert(face.to_owned());
}

fn collect(element: &EditableElement, into: &mut BTreeSet<String>) {
    add_face(
        into,
        element
            .text_style
            .as_ref()
            .and_then(|s| s.typeface.as_deref()),
    );
    for segment in &element.text_segments {
        add_face(into, segment.typeface.as_deref());
    }
    for child in &element.children {
        collect(child, into);
    }
}

/// Every explicit Latin face on the deck's shapes and runs, sorted, without theme references.
pub fn used_typefaces(host: &PptxHost) -> Vec<String> {
    let mut faces = BTreeSet::new();
    for slide in &host.slides {
        for element in &slide.elements {
            collect(element, &mut faces);
        }
    }
    faces.into_iter().collect()
}

/// `{"major": <Headings face | null>, "minor": <Body face | null>, "used": [..]}`.
pub fn font_catalog_json(major: Option<String>, minor: Option<String>, host: &PptxHost) -> Value {
    json!({ "major": major, "minor": minor, "used": used_typefaces(host) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_theme_reference_or_grouped_run_face_in_the_used_list() {
        // Catches: `+mj-lt` listed as if it were an installed face, and a face on a run inside a group missed.
        let element: EditableElement = serde_json::from_value(json!({
            "id": "g", "type": "group", "x": 0, "y": 0, "width": 10, "height": 10,
            "text_style": { "typeface": "+mj-lt" },
            "children": [{
                "id": "c", "type": "text", "x": 0, "y": 0, "width": 10, "height": 10,
                "text_segments": [
                    { "text": "a", "typeface": " Georgia " },
                    { "text": "b", "typeface": "+mn-lt" },
                    { "text": "c", "typeface": "" }
                ]
            }]
        }))
        .expect("element");
        let mut faces = BTreeSet::new();
        collect(&element, &mut faces);
        assert_eq!(faces.into_iter().collect::<Vec<_>>(), ["Georgia"]);
    }
}
