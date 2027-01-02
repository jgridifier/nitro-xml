// SPDX-License-Identifier: MIT
//! F4 and Ctrl+Y (`edit.repeat`): with an undone step they redo it, otherwise they do the last action again on what is
//! selected now, as PowerPoint does. What ran is remembered with the history position it left, so typing or any other
//! edit since leaves nothing to repeat.

use nitro_xml_pptx::editor::{command_applies, undo_names, SELECTION_COMMANDS};
use serde_json::{json, Value};

use crate::office_edit::OfficeEffect;
use crate::pptx::PptxState;

/// The last action, and where it left the history.
pub(crate) struct Repeat {
    what: LastAction,
    at: u64,
}

#[derive(Clone, Debug, PartialEq)]
enum LastAction {
    /// A command with its choice but not its place: a toggle as the state it set (`home.bold=on`).
    Command(String),
    /// A drag or an arrow key. A move and a turn repeat by the same amount, a resize gives the same size.
    Geometry {
        by: (f64, f64),
        turn: f64,
        size: (Option<f64>, Option<f64>),
    },
}

/// The toggles a repeat sets rather than flips: `home.bold=on` and `home.bold=off` are their set forms.
const TOGGLES: &[&str] = &[
    "home.bold",
    "home.italic",
    "home.underline",
    "home.strikethrough",
    "home.double-strike",
    "home.small-caps",
    "home.caps",
    "home.subscript",
    "home.superscript",
    "home.bullets",
    "home.numbering",
];

/// `home.bold=on` / `=off` as the command and its `on` argument.
pub(crate) fn toggle_args(id: &str) -> Option<(&'static str, Value)> {
    let (base, state) = id.split_once('=')?;
    let on = match state {
        "on" => true,
        "off" => false,
        _ => return None,
    };
    let base = TOGGLES.iter().find(|t| **t == base)?;
    Some((base, json!({ "on": on })))
}

/// Whether F4 does command `base` again. Commands that name their target themselves (a slide list, a comment, a
/// section), carry a file, or only flip a setting have nothing to do again on another selection.
fn repeatable(base: &str) -> bool {
    match base.split_once('.') {
        Some(("home", name)) => {
            !(matches!(
                name,
                "cut" | "format-copy" | "format-painter" | "hide-slide" | "shape-visibility"
            ) || name == "shape-rename"
                || name.starts_with("section-")
                || name.ends_with("-slides"))
        }
        Some(("format", name)) => name != "lock-aspect",
        Some(("arrange" | "tablelayout" | "table" | "transitions", _)) => true,
        Some(("animations", name)) => matches!(
            name,
            "effect" | "add" | "options" | "start" | "duration" | "delay"
        ),
        Some(("picture", name)) => name != "change",
        _ => matches!(
            base,
            "insert.shape"
                | "insert.text-box"
                | "insert.slide"
                | "insert.duplicate-slide"
                | "insert.link"
                | "tabledesign.shading"
                | "tabledesign.borders"
                | "tabledesign.style"
        ),
    }
}

/// Whether command `base` acts on characters (`Some(true)`) or paragraphs (`Some(false)`) of a text range.
pub(crate) fn range_kind(base: &str) -> Option<bool> {
    match base {
        "home.bold" | "home.italic" | "home.underline" | "home.strikethrough"
        | "home.double-strike" | "home.small-caps" | "home.caps" | "home.subscript"
        | "home.superscript" | "home.font-name" | "home.font-size" | "home.font-color"
        | "home.grow-font" | "home.shrink-font" | "home.highlight" | "home.char-spacing"
        | "home.change-case" | "home.clear-format" | "insert.link" => Some(true),
        "home.indent"
        | "home.outdent"
        | "home.align-left"
        | "home.align-center"
        | "home.align-right"
        | "home.align-justify"
        | "home.bullets"
        | "home.numbering"
        | "home.line-spacing"
        | "home.paragraph"
        | "home.move-paragraph-up"
        | "home.move-paragraph-down" => Some(false),
        _ => None,
    }
}

impl PptxState {
    /// The state the edit history is at; `None` before the deck is editable.
    pub(crate) fn history_position(&self) -> Option<u64> {
        let edit = self.edit.as_ref()?;
        Some(edit.session.history.position())
    }

    /// Command `id` just ran from history position `before`: it is what F4 repeats, when it can be. A command that made
    /// no step (a selection, a copy) leaves the one before it.
    pub(crate) fn note_command(&mut self, id: &str, before: Option<u64>) -> Result<(), String> {
        let id = id.strip_suffix("@text").unwrap_or(id);
        let (command, place) = match id.split_once("@at:") {
            Some((command, place)) => (command, Some(place)),
            None => (id, None),
        };
        let base = undo_names::bare_id(command);
        let Some(at) = self.history_position().filter(|at| Some(*at) != before) else {
            return Ok(());
        };
        if matches!(base, "edit.undo" | "edit.redo") {
            return Ok(());
        }
        let on = self
            .edit
            .as_ref()
            .and_then(|e| e.commands.turned_on())
            .filter(|_| command == base && TOGGLES.contains(&base));
        let command = match on {
            Some(on) => format!("{base}={}", if on { "on" } else { "off" }),
            None => command.to_owned(),
        };
        // Space Before and After flip between none and 12 pt: what they would do next is the opposite of what they did.
        let command = match self.space_command(&command, place)? {
            Some(next) => match next.strip_suffix(":0") {
                Some(key) => format!("{key}:12"),
                None => next.trim_end_matches("12").to_owned() + "0",
            },
            None => command,
        };
        self.repeat = repeatable(undo_names::bare_id(&command)).then_some(Repeat {
            what: LastAction::Command(command),
            at,
        });
        Ok(())
    }

    /// The left, top and rotation of the session's shape that geometry edit `args` names.
    pub(crate) fn place_of(&self, args: &Value) -> Option<(f64, f64, f64)> {
        let slide = u32::try_from(args.get("slideIndex")?.as_u64()?).ok()?;
        let id = args.get("elementId")?.as_str()?;
        let host = &self.edit.as_ref()?.session.host;
        let el = host
            .slide(slide)
            .ok()?
            .elements
            .iter()
            .find(|e| e.id == id)?;
        Some((el.x, el.y, el.rotation))
    }

    /// The geometry edit `args` (the first of a gesture over several shapes) just moved its shape from `from`.
    pub(crate) fn note_geometry(
        &mut self,
        args: &Value,
        from: Option<(f64, f64, f64)>,
        before: Option<u64>,
    ) {
        let Some(at) = self.history_position().filter(|at| Some(*at) != before) else {
            return;
        };
        let number = |k: &str| args.get(k).and_then(Value::as_f64);
        let step = |k: &str, from: f64| number(k).map_or(0.0, |to| to - from);
        self.repeat = from
            // A dragged line end sets the flips too: it has no counterpart on another shape.
            .filter(|_| args.get("flipH").is_none() && args.get("flipV").is_none())
            .map(|(x, y, rotation)| {
                let size = (number("width"), number("height"));
                let resized = size.0.is_some() || size.1.is_some();
                Repeat {
                    what: LastAction::Geometry {
                        by: if resized {
                            (0.0, 0.0)
                        } else {
                            (step("x", x), step("y", y))
                        },
                        turn: step("rotation", rotation),
                        size,
                    },
                    at,
                }
            });
    }

    /// Run `edit` (a measured height or text scale written into the model) without ending what F4 repeats or the
    /// spacing Ctrl+D repeats: it finishes the edit before it and is no action of the user's.
    pub(crate) fn keep_repeat<T>(&mut self, edit: impl FnOnce(&mut Self) -> T) -> T {
        let before = self.history_position();
        let kept = self.repeat.take();
        let done = edit(self);
        let now = self.history_position();
        self.repeat = kept.map(|r| Repeat {
            at: match now {
                Some(now) if Some(r.at) == before => now,
                _ => r.at,
            },
            what: r.what,
        });
        if let (Some(edit), Some(before), Some(now)) = (self.edit.as_mut(), before, now) {
            edit.commands.keep_duplicate_run(before, now);
        }
        done
    }

    /// `edit.repeat`, with `@at:<from>:<to>` while text is edited. Nothing to repeat, or nothing here it can be done to,
    /// does nothing.
    pub(crate) fn repeat_last(&mut self, id: &str) -> Result<OfficeEffect, String> {
        if self.edit.as_ref().is_some_and(|e| e.can_redo()) {
            return self.dispatch_chrome("edit.redo");
        }
        let now = self.history_position();
        let Some(what) = self
            .repeat
            .as_ref()
            .filter(|r| Some(r.at) == now)
            .map(|r| r.what.clone())
        else {
            return Ok(OfficeEffect::Chrome);
        };
        let place = id.split_once("@at:").map(|(_, place)| place);
        let command = match what {
            LastAction::Command(command) => command,
            // While text is edited the shape around it is not what is selected.
            LastAction::Geometry { .. } if place.is_some() => return Ok(OfficeEffect::Chrome),
            LastAction::Geometry { by, turn, size } => return self.repeat_geometry(by, turn, size),
        };
        let base = undo_names::bare_id(&command);
        let id = match place {
            Some(place) if range_kind(base).is_some() => format!("{command}@at:{place}"),
            Some(place) if base == "home.format-paste" => format!("{command}@at:{place}@text"),
            Some(_)
                if matches!(
                    base,
                    "home.delete" | "home.duplicate" | "home.group" | "home.ungroup" | "home.paste"
                ) =>
            {
                return Ok(OfficeEffect::Chrome)
            }
            _ => command.clone(),
        };
        if SELECTION_COMMANDS.contains(&base) {
            self.sync_editor_selection();
            let slide = self.active as u32;
            let fits = !self.selected_ids.is_empty()
                && self.edit.as_ref().is_some_and(|edit| {
                    let ids: Vec<&str> = edit
                        .selection
                        .element_ids
                        .iter()
                        .map(String::as_str)
                        .collect();
                    command_applies(&edit.session, slide, &ids, base)
                });
            if !fits {
                return Ok(OfficeEffect::Chrome);
            }
        }
        self.dispatch_chrome(&id)
    }

    /// A move, turn or resize again, on every selected shape, as one undo step.
    fn repeat_geometry(
        &mut self,
        by: (f64, f64),
        turn: f64,
        size: (Option<f64>, Option<f64>),
    ) -> Result<OfficeEffect, String> {
        // Named as the painted deck names them, which is what the batch takes.
        let slide = self.active;
        let ids = self.selected_ids.clone();
        let specs: Vec<String> = ids
            .iter()
            .filter_map(|painted| {
                let host = self.host_shape_id(slide, painted);
                let (x, y, rotation) =
                    self.place_of(&json!({ "slideIndex": slide, "elementId": host }))?;
                let mut spec = json!({
                    "command": "patchShapeGeometry",
                    "slideIndex": slide,
                    "elementId": painted,
                });
                if by != (0.0, 0.0) {
                    spec["x"] = json!(x + by.0);
                    spec["y"] = json!(y + by.1);
                }
                if turn != 0.0 {
                    spec["rotation"] = json!((rotation + turn).rem_euclid(360.0));
                }
                for (key, v) in [("width", size.0), ("height", size.1)] {
                    if let Some(v) = v {
                        spec[key] = json!(v);
                    }
                }
                Some(spec.to_string())
            })
            .collect();
        if specs.is_empty() {
            return Ok(OfficeEffect::Chrome);
        }
        self.apply_geometry_batch(&specs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::sync::Arc;

    /// Slide 1 of the demo deck, its title selected. The title reads "Nitro XML", bold.
    fn deck() -> (PptxState, Vec<String>) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(path).expect("deck.pptx"));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("edit");
        let edit = state.edit.as_ref().expect("edit");
        let ids: Vec<String> = edit.session.host.slides[0]
            .elements
            .iter()
            .map(|e| e.id.clone())
            .collect();
        state.selected_ids = vec![ids[0].clone()];
        (state, ids)
    }

    fn element(state: &PptxState, id: &str) -> nitro_xml_pptx::edit::host::EditableElement {
        let edit = state.edit.as_ref().expect("edit");
        edit.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.id == id)
            .expect("shape")
            .clone()
    }

    fn steps(state: &PptxState) -> usize {
        let edit = state.edit.as_ref().expect("edit");
        edit.session.history.done().len()
    }

    /// The bold state of each character of the title.
    fn bold(state: &PptxState, id: &str) -> String {
        element(state, id)
            .text_segments
            .iter()
            .flat_map(|s| s.text.chars().map(move |_| if s.bold { 'b' } else { '-' }))
            .collect()
    }

    #[test]
    fn catches_f4_flipping_a_toggle_instead_of_setting_it_or_acting_on_the_old_place() {
        // Catches: F4 after un-bolding one word turning bold on in another, going to the word Bold was pressed on
        // instead of the one the caret is in now, or costing more than one undo step.
        let (mut state, ids) = deck();
        state.dispatch_chrome("home.bold@at:7:7").expect("unbold");
        assert_eq!(bold(&state, &ids[0]), "bbbbbb---");
        let before = steps(&state);
        state.dispatch_chrome("edit.repeat@at:2:2").expect("repeat");
        assert_eq!(bold(&state, &ids[0]), "-----b---");
        assert_eq!(steps(&state), before + 1);
        // Already plain: it stays plain.
        state.dispatch_chrome("edit.repeat@at:2:2").expect("again");
        assert_eq!(bold(&state, &ids[0]), "-----b---");
    }

    #[test]
    fn catches_f4_not_repeating_a_fill_or_a_move_on_the_shape_selected_now() {
        // Catches: F4 after a fill or a drag doing nothing, or putting the second shape where the first one went
        // instead of moving it by the same distance.
        let (mut state, ids) = deck();
        state
            .dispatch_chrome("home.shape-fill=C00000")
            .expect("fill");
        state.selected_ids = vec![ids[1].clone()];
        state.dispatch_chrome("edit.repeat").expect("repeat fill");
        assert_eq!(
            element(&state, &ids[1]).fill_color.as_deref(),
            Some("C00000")
        );

        let (a, b) = (element(&state, &ids[0]), element(&state, &ids[1]));
        state
            .apply_geometry_batch(&[json!({
                "command": "patchShapeGeometry", "slideIndex": 0, "elementId": ids[0],
                "x": a.x + 30.0, "y": a.y - 12.0,
            })
            .to_string()])
            .expect("move");
        state.selected_ids = vec![ids[1].clone()];
        state.dispatch_chrome("edit.repeat").expect("repeat move");
        let moved = element(&state, &ids[1]);
        assert!((moved.x - b.x - 30.0).abs() < 0.1 && (moved.y - b.y + 12.0).abs() < 0.1);
        assert!((moved.width - b.width).abs() < 0.1);
    }

    #[test]
    fn catches_ctrl_y_repeating_instead_of_redoing_or_repeating_what_typing_came_after() {
        // Catches: Ctrl+Y after an undo doing the last action a second time instead of bringing the undone one back,
        // and F4 after typing repeating the format from before it.
        let (mut state, ids) = deck();
        let was = element(&state, &ids[0]).fill_color;
        state
            .dispatch_chrome("home.shape-fill=C00000")
            .expect("fill");
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(element(&state, &ids[0]).fill_color, was);
        state.selected_ids = vec![ids[1].clone()];
        state.dispatch_chrome("edit.repeat").expect("redo");
        assert_eq!(
            element(&state, &ids[0]).fill_color.as_deref(),
            Some("C00000")
        );
        assert_ne!(
            element(&state, &ids[1]).fill_color.as_deref(),
            Some("C00000")
        );
        // Nothing left to redo: the same key repeats the fill.
        state.selected_ids = vec![ids[1].clone()];
        state.dispatch_chrome("edit.repeat").expect("repeat");
        assert_eq!(
            element(&state, &ids[1]).fill_color.as_deref(),
            Some("C00000")
        );

        state.selected_ids = vec![ids[0].clone()];
        state.set_text_caret(&ids[0], 9);
        state
            .type_key("x", false, false, false, false)
            .expect("type");
        let before = steps(&state);
        state.dispatch_chrome("edit.repeat@at:10:10").expect("none");
        assert_eq!(steps(&state), before, "typing is the last action");
    }

    #[test]
    fn catches_the_caret_staying_behind_when_its_paragraph_moves() {
        // Catches: Alt+Shift+Down leaving the caret in the paragraph that took the place, a triple-clicked paragraph
        // taking the next one along, or F4 not moving it on.
        let (mut state, ids) = deck();
        state.set_text_caret(&ids[0], 9);
        state
            .paste_text(Some((&ids[0], 0, Some(9))), "one\ntwo\nthree")
            .expect("paste");
        let text = |state: &PptxState| state.shape_text_on_slide(0, &ids[0]).expect("title");
        assert_eq!(text(&state), "one\ntwo\nthree");
        state.set_text_caret(&ids[0], 2);
        // `one` and its break are selected.
        state
            .dispatch_chrome("home.move-paragraph-down@at:0:4")
            .expect("down");
        assert_eq!(text(&state), "two\none\nthree");
        let caret = |state: &PptxState| state.text_caret.as_ref().map(|c| c.offset);
        assert_eq!(caret(&state), Some(6));
        state.dispatch_chrome("edit.repeat@at:6:6").expect("again");
        assert_eq!(text(&state), "two\nthree\none");
        assert_eq!(caret(&state), Some(12));
        state
            .dispatch_chrome("home.move-paragraph-down@at:12:12")
            .expect("nothing below");
        assert_eq!(
            (text(&state), caret(&state)),
            ("two\nthree\none".into(), Some(12))
        );
    }

    #[test]
    fn catches_an_id_that_names_its_own_target_being_repeated() {
        // Catches: F4 after Hide Slides or Rename Shape acting on the old slides or shape again.
        for id in [
            "home.hide-slides",
            "home.shape-rename",
            "home.cut",
            "insert.picture",
            "review.comment-new",
        ] {
            assert!(!repeatable(id), "{id}");
        }
        for id in [
            "home.font-size",
            "arrange.align-left",
            "format.width",
            "insert.slide",
            "home.delete",
        ] {
            assert!(repeatable(id), "{id}");
        }
        assert_eq!(
            toggle_args("home.bold=off"),
            Some(("home.bold", json!({ "on": false })))
        );
        assert_eq!(toggle_args("home.bullets=square"), None);
    }
}
