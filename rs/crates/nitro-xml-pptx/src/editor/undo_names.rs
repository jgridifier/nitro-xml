// SPDX-License-Identifier: MIT
//! The names the Undo and Redo lists show for presentation steps (PowerPoint's wording): "Typing", "Move Object",
//! "Font Color", "Insert Shape". One table, [`NAMES`], names every op and every command id that can push a step;
//! a command id with no entry falls back to its ribbon label.

use serde_json::Value;

/// A step's name by command id (a ribbon, shortcut or raw edit command) or op id. Commands whose ribbon label is
/// already what PowerPoint calls the step ("Bold", "Font Color", "Group") are left to that fallback.
pub const NAMES: &[(&str, &str)] = &[
    ("addEquation", "Insert Equation"),
    ("addShape", "Insert Shape"),
    ("addSmartArt", "Insert SmartArt"),
    ("addSlide", "New Slide"),
    ("bringForward", "Bring Forward"),
    ("bringToFront", "Bring to Front"),
    ("deleteShape", "Delete"),
    ("deleteSlide", "Delete Slide"),
    ("deleteSlideTableColumn", "Delete Columns"),
    ("deleteSlideTableRow", "Delete Rows"),
    ("duplicateShape", "Duplicate"),
    ("duplicateSlide", "Duplicate Slide"),
    ("groupShapes", "Group"),
    ("home.copy", "Copy"),
    ("home.cut", "Cut"),
    ("home.paste", "Paste"),
    ("home.delete", "Delete"),
    ("home.delete-slide", "Delete Slide"),
    ("home.delete-slides", "Delete Slides"),
    ("home.duplicate", "Duplicate"),
    ("home.hide-slide", "Hide Slide"),
    ("home.hide-slides", "Hide Slides"),
    ("home.layout", "Layout"),
    ("home.reset-slide", "Reset Slide"),
    ("insert.duplicate-slide", "Duplicate Slide"),
    ("insert.duplicate-slides", "Duplicate Slides"),
    ("insert.media", "Insert Media"),
    ("insert.move-slides-to", "Move Slides"),
    ("insert.slide", "New Slide"),
    ("insert.wordart", "Insert WordArt"),
    ("insertSlideTableColumn", "Insert Columns"),
    ("insertSlideTableRow", "Insert Rows"),
    ("insert.picture", "Insert Picture"),
    ("insert.shape", "Insert Shape"),
    ("insert.table", "Insert Table"),
    ("insert.text-box", "Insert Text Box"),
    ("paintShapeFormat", "Format Painter"),
    ("pasteText", "Paste"),
    ("patchShapeGeometry", "Move Object"),
    ("reorderSlide", "Move Slide"),
    ("replaceText", "Replace"),
    ("sendBackward", "Send Backward"),
    ("sendToBack", "Send to Back"),
    ("setCellParagraphsStyle", "Paragraph"),
    ("setCellRangeCase", "Change Case"),
    ("setCellRangeStyle", "Font"),
    ("setEquation", "Equation"),
    ("setNotesText", "Notes"),
    ("setShapeAutofit", "Autofit"),
    ("setShapeBullets", "Bullets"),
    ("setShapeEffects", "Shape Effects"),
    ("setShapeFill", "Shape Fill"),
    ("setShapeLine", "Shape Outline"),
    ("setShapeLineSpacing", "Line Spacing"),
    ("setShapeParagraphAlign", "Align Text"),
    ("setShapeParagraphIndent", "Indent"),
    ("setShapeParagraphLevel", "Indent"),
    ("setShapeParagraphsAlign", "Align Text"),
    ("setShapeRangeCase", "Change Case"),
    ("setShapeRangeStyle", "Font"),
    ("setShapeRunStyle", "Font"),
    ("setShapeText", "Typing"),
    ("setShapeTextStyle", "Font"),
    ("setSmartArt", "SmartArt"),
    ("setSlideCellText", "Typing"),
    ("setTextEffects", "Text Effects"),
    ("ungroupShapes", "Ungroup"),
];

/// Commands that never push an undo step (so they need no name): Save, the history moves themselves, a selection.
pub const NO_STEP: &[&str] = &["file.save", "edit.undo", "edit.redo", "home.select-all"];

/// A stored label is one of two things: an op or command id, which [`name_for`] names, or a name already in the app's
/// words, which passes through unchanged. Ids start in lower case and names with a capital; nothing else is looked at.
pub fn is_display_ready(label: &str) -> bool {
    label.chars().next().is_some_and(|c| c.is_ascii_uppercase())
}

/// The command or op id without a trailing value or range (`home.font-size=18`, `home.indent@at:1:4`).
pub fn bare_id(id: &str) -> &str {
    id.split(['=', '@']).next().unwrap_or(id)
}

/// The name for command or op `id`: the table's, else `ribbon_label` (the command's label in the ribbon).
pub fn name_for(id: &str, ribbon_label: Option<&str>) -> Option<String> {
    let id = bare_id(id);
    NAMES
        .iter()
        .find(|(known, _)| *known == id)
        .map(|(_, name)| (*name).to_owned())
        .or_else(|| {
            ribbon_label
                .filter(|l| is_display_ready(l))
                .map(str::to_owned)
        })
}

/// "Move Object", "Resize Object", "Rotate Object" or "Flip Object" for the `patchShapeGeometry` args of a gesture:
/// a size wins over a rotation, which wins over a flip, which wins over a plain move.
pub fn geometry_name<'a>(specs: impl IntoIterator<Item = &'a Value>) -> &'static str {
    let (mut sized, mut turned, mut flipped) = (false, false, false);
    for args in specs {
        sized |= args.get("width").is_some() || args.get("height").is_some();
        turned |= args.get("rotation").is_some();
        flipped |= args.get("flipH").is_some() || args.get("flipV").is_some();
    }
    if sized {
        "Resize Object"
    } else if turned {
        "Rotate Object"
    } else if flipped {
        "Flip Object"
    } else {
        "Move Object"
    }
}

/// What a list shows for a step stored under `stored`: the label itself when display-ready, else the table's name
/// for that id. `None` for a label that is neither (the caller reports it; nothing shows an id).
pub fn display_label(stored: &str) -> Option<String> {
    if is_display_ready(stored) {
        return Some(stored.to_owned());
    }
    name_for(stored, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::commands::{PptxCommandSurface, PPTX_EDITOR_COMMANDS};
    use nitro_xml_opc::edit::EditError;

    #[test]
    fn catches_a_command_or_op_that_pushes_an_undo_step_with_no_name_in_the_list() {
        // Catches: a command added to the editor or the registry with no name, so its Undo list entry shows an
        // internal id ("setShapeTextStyle", "home.shape-fill") or nothing. A ribbon label counts as a name.
        let surface = PptxCommandSurface::new(false);
        let mut missing = Vec::new();
        for m in PPTX_EDITOR_COMMANDS {
            if !m.editing || NO_STEP.contains(&m.id) {
                continue;
            }
            match name_for(m.id, surface.label(m.id)) {
                Some(name) if !name.trim().is_empty() => {}
                other => missing.push(format!("{} -> {other:?}", m.id)),
            }
        }
        for id in surface.registry.ids() {
            let command = surface.registry.get(id).expect("listed id");
            // A chrome id (a stub the editor dispatches itself) is covered above; an op of another format has no runner.
            if matches!(
                command.run(&mut (), &Value::Null),
                Err(EditError::Unsupported { .. })
            ) {
                continue;
            }
            match name_for(id, None) {
                Some(name) if !name.trim().is_empty() => {}
                other => missing.push(format!("{id} -> {other:?}")),
            }
        }
        assert!(missing.is_empty(), "steps with no list name: {missing:?}");
        for (id, name) in NAMES {
            assert!(is_display_ready(name), "`{id}` is named `{name}`");
        }
    }

    #[test]
    fn catches_a_push_site_whose_stored_label_has_no_name() {
        // Catches: a path that runs a step without the editor's dispatch relabelling it (Ctrl+drag copy stored
        // "home.duplicate"), so the whole history read fails on an id with no table entry.
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut literals = 0;
        let mut unnamed = Vec::new();
        for dir in ["src", "../nitro-xml-wasm/src"] {
            let sites = nitro_xml_opc::edit::push_sites::push_sites(&manifest.join(dir))
                .expect("read the sources");
            for site in &sites {
                // The wasm crate's other formats keep their own history; only its pptx batches reach this list.
                if dir != "src" && site.call != "dispatch_batch(" {
                    continue;
                }
                if let Some(id) = site.label.strip_prefix('"') {
                    literals += 1;
                    let id = id.trim_end_matches('"');
                    // Read with no ribbon label: that is all the list has for a label stored as it is.
                    if is_display_ready(id) || display_label(id).is_none() {
                        unnamed.push(format!("{}: `{id}`", site.at));
                    }
                } else {
                    // Each of these carries a command or op id (covered above) or a literal passed to
                    // `dispatch_batch` (a site of its own). Anything else needs looking at.
                    assert!(
                        matches!(
                            site.label.as_str(),
                            "id" | "id.to_string()" | "op" | "op.clone()" | "label"
                        ),
                        "{}: `{}{}` stores a label this test cannot follow",
                        site.at,
                        site.call,
                        site.label
                    );
                }
            }
        }
        assert!(
            unnamed.is_empty(),
            "stored ids with no list name: {unnamed:#?}"
        );
        assert!(literals > 10, "the scan found {literals} literal labels");
        let surface = PptxCommandSurface::new(false);
        let commands = PPTX_EDITOR_COMMANDS.iter().map(|m| m.id);
        for id in commands.chain(surface.registry.ids()) {
            assert!(!is_display_ready(id), "`{id}` would pass for a name");
        }
    }

    #[test]
    fn catches_a_resize_or_turn_reading_as_a_move() {
        // Catches: every drag of a shape reading "Move Object" in the list, because the one patchShapeGeometry op
        // carries a move, a resize and a rotation alike.
        let args = |v: Value| v;
        let moved = args(serde_json::json!({ "x": 1, "y": 2 }));
        let sized = args(serde_json::json!({ "x": 1, "y": 2, "width": 3, "height": 4 }));
        let turned = args(serde_json::json!({ "rotation": 90 }));
        assert_eq!(geometry_name([&moved]), "Move Object");
        assert_eq!(geometry_name([&moved, &sized]), "Resize Object");
        assert_eq!(geometry_name([&turned]), "Rotate Object");
    }
}
