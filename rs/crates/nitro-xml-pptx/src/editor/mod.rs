// SPDX-License-Identifier: MIT
//! PowerPoint editor UI: ribbon, shortcuts, selection chrome (#88).

pub mod align;
mod commands;
pub mod format;
pub mod format_view;
pub mod guides;
mod ribbon;
mod selection;
mod shortcuts;
pub mod undo_names;

pub use commands::{
    command_applies, hidden_slide_indexes, pressed_commands, pressed_commands_for,
    pressed_commands_many, shape_char_spacing_state, shape_font_state, shape_line_spacing_state,
    shape_link_state, shape_paragraph_state, shape_text_body_state, step_shape_font_px,
    table_look_state, CommandMeta, PptxCommandSurface, MAX_TYPEFACE_CHARS, PPTX_EDITOR_COMMANDS,
    SELECTION_COMMANDS,
};
pub use ribbon::{ribbon_html, slide_nav_html};
pub use selection::SelectionState;
pub use shortcuts::{find_shortcut, matches_keys, KeyEvent, Shortcut, ShortcutMatch, SHORTCUTS};

use std::sync::Arc;

use nitro_xml_opc::edit::{ChangeKind, EditError, EditHistory, EditScope, EditSession};
use serde_json::Value;

use crate::edit::find::{find_text, replace_text, MatchAt, TextQuery};
use crate::edit::host::PptxHost;
use crate::edit::shapes::register_shape_commands;
use crate::write::save_pptx;

/// Editable PowerPoint shell: edit session + chrome command surface.
pub struct PptxEditor {
    pub session: EditSession<PptxHost, EditHistory>,
    pub commands: PptxCommandSurface,
    pub selection: SelectionState,
    /// The package as first opened; the writer overlays the dirty slides onto it (#87). Shared
    /// with the wasm viewer `Arc` on `from_opened_host` so unlock does not duplicate the zip
    /// buffer. Every save is derived from it, never from an earlier save: `source_sp_index`,
    /// slide part paths and `clone_origin` (and the history snapshots that carry them) all index
    /// into this package, so they cannot go stale when a save reorders or drops shapes or
    /// renames slide parts.
    original: Arc<[u8]>,
    /// The bytes of the latest save, for [`PptxEditor::original_bytes`].
    saved: Option<Arc<[u8]>>,
    active_tab: String,
    read_only: bool,
}

impl PptxEditor {
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        let original: Arc<[u8]> = Arc::from(bytes);
        let host = PptxHost::open(original.as_ref())?;
        Ok(Self::from_opened_host(host, original))
    }

    /// Editor shell around a host already built from the open package (wasm soft-share).
    pub fn from_opened_host(host: PptxHost, original: Arc<[u8]>) -> Self {
        Self {
            session: EditSession::new(host, EditHistory::new()),
            commands: PptxCommandSurface::new(false),
            selection: SelectionState::new(0),
            saved: None,
            original,
            active_tab: "home".to_string(),
            read_only: false,
        }
    }

    /// Build an editor around an existing host (tests / in-memory fixtures).
    /// Save needs real package bytes — call [`PptxEditor::open`] for that path.
    pub fn from_host(host: PptxHost) -> Self {
        Self {
            session: EditSession::new(host, EditHistory::new()),
            commands: PptxCommandSurface::new(false),
            selection: SelectionState::new(0),
            original: Arc::from([]),
            saved: None,
            active_tab: "home".to_string(),
            read_only: false,
        }
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
        self.commands.set_read_only(read_only);
    }

    pub fn read_only(&self) -> bool {
        self.read_only
    }

    pub fn active_tab(&self) -> &str {
        &self.active_tab
    }

    pub fn set_active_tab(&mut self, tab: &str) {
        self.active_tab = tab.to_string();
    }

    pub fn slide_count(&self) -> usize {
        self.session.host.slides.len()
    }

    pub fn set_slide(&mut self, index: u32) -> Result<(), EditError> {
        if index as usize >= self.session.host.slides.len() {
            return Err(EditError::Other {
                message: format!("slide {index} missing"),
            });
        }
        self.selection.set_slide(index);
        Ok(())
    }

    pub fn select_elements(&mut self, ids: impl IntoIterator<Item = String>) {
        self.selection.select(ids);
    }

    /// One history step: insert every shape of a clip on the active slide, `nudge_px` right and
    /// down of its source, and select the copies.
    pub fn paste_clipboard_shapes(
        &mut self,
        snapshots: &[crate::edit::host::EditableElement],
        nudge_px: f64,
    ) -> Result<(), EditError> {
        if self.read_only {
            return Err(EditError::unsupported("home.paste"));
        }
        let slide = self.selection.slide_index;
        // Copies are written from their source XML; refuse now what could not be carried over.
        let opened = &self.original;
        if !opened.is_empty() {
            let dest = self
                .session
                .host
                .slide(slide)
                .map_err(|message| EditError::Other { message })?;
            crate::write::clones::check_paste(opened, dest, snapshots)
                .map_err(|message| EditError::Other { message })?;
        }
        let (ids, _) = self.session.run(
            "home.paste",
            ChangeKind::Structure,
            vec![EditScope::Workbook],
            |host| -> Result<Vec<String>, EditError> {
                let group = host
                    .new_copy_group(slide)
                    .map_err(|message| EditError::Other { message })?;
                snapshots
                    .iter()
                    .map(|snapshot| {
                        host.paste_shape_in(slide, snapshot, nudge_px, group)
                            .map_err(|message| EditError::Other { message })
                    })
                    .collect()
            },
        )?;
        self.selection.select(ids);
        Ok(())
    }

    /// One history step: copy each shape of `placements` (id, new left, new top) on the active slide, leaving the
    /// originals where they are, and select the copies (Ctrl+drag). Returns the copies' ids.
    pub fn duplicate_shapes_at(
        &mut self,
        placements: &[(String, f64, f64)],
    ) -> Result<Vec<String>, EditError> {
        if self.read_only || !self.commands.registry.is_enabled("duplicateShape") {
            return Err(EditError::unsupported("home.duplicate"));
        }
        if placements.is_empty() {
            return Err(EditError::Other {
                message: "duplicateShapesAt needs at least one shape".into(),
            });
        }
        let slide = self.selection.slide_index;
        let sources: Vec<(String, Option<(f64, f64)>)> = placements
            .iter()
            .map(|(id, x, y)| (id.clone(), Some((*x, *y))))
            .collect();
        let ids: Vec<String> = placements.iter().map(|(id, ..)| id.clone()).collect();
        let from = commands::top_lefts(&self.session, slide, &ids);
        let (copies, _) = self.session.run(
            "home.duplicate",
            ChangeKind::Structure,
            vec![EditScope::Workbook],
            |host| commands::duplicate_into(host, slide, &sources),
        )?;
        // Ctrl+D goes on with the spacing of a Ctrl+drag too.
        self.commands
            .start_duplicate_run(slide, &copies, from, &self.session);
        self.selection.select(copies.clone());
        Ok(copies)
    }

    /// Remove `id` when it is an empty text box (nothing typed into a fresh Insert > Text Box).
    /// A box whose insert is the newest history step is undone and dropped from redo, so the
    /// insert leaves no trace; otherwise the removal is its own undo step. Returns whether it went.
    pub fn discard_empty_text_box(&mut self, id: &str) -> Result<bool, EditError> {
        if self.read_only {
            return Ok(false);
        }
        let slide = self.selection.slide_index;
        let empty = self
            .session
            .host
            .slide(slide)
            .ok()
            .and_then(|s| s.elements.iter().find(|e| e.id == id))
            .is_some_and(|e| {
                e.type_ == "text"
                    && e.text.as_deref().is_none_or(str::is_empty)
                    && e.text_segments.iter().all(|seg| seg.text.is_empty())
            });
        if !empty {
            return Ok(false);
        }
        if self.session.history.undo_label()
            == undo_names::name_for("insert.text-box", None).as_deref()
        {
            self.session.undo()?;
            self.session.history.drop_last_undone();
        } else {
            self.session.run(
                "home.delete",
                ChangeKind::Structure,
                vec![EditScope::Workbook],
                |host| {
                    host.delete_shape(slide, Some(id), None)
                        .map_err(|message| EditError::Other { message })
                },
            )?;
        }
        self.selection.clear();
        Ok(true)
    }

    pub fn ribbon_html(&self) -> String {
        format!(
            "{}{}",
            ribbon::ribbon_html(&self.commands, &self.selection, &self.active_tab),
            ribbon::slide_nav_html(self.slide_count(), &self.selection),
        )
    }

    pub fn dispatch_command(&mut self, id: &str, args: &Value) -> Result<(), EditError> {
        if id == "file.save" {
            if self.read_only {
                return Err(EditError::unsupported("file.save"));
            }
            self.save()
                .map(|_| ())
                .map_err(|e| EditError::Other { message: e })?;
            self.commands.last_command = Some("file.save".into());
            return Ok(());
        }
        if id == "home.layout" {
            return self.layout_command(args);
        }
        let before = self.session.history.position();
        self.commands
            .dispatch(id, args, &mut self.selection, &mut self.session)?;
        // The step reads in PowerPoint's words in the Undo list ("Font Color", "Move Object"), not as the op that
        // ran: Bold and Font Color are both a `setShapeTextStyle`. Undo and Redo move the position too, and name
        // nothing.
        if !undo_names::NO_STEP.contains(&id) && self.session.history.position() != before {
            let name = if id == "patchShapeGeometry" {
                let name = undo_names::geometry_name([args]);
                self.keep_run_over(name, before);
                Some(name.to_owned())
            } else {
                undo_names::name_for(id, self.commands.label(undo_names::bare_id(id)))
            };
            if let Some(name) = name {
                self.session.history.relabel_last(name);
            }
        }
        Ok(())
    }

    /// `specs` (command id, args) applied as one undo step; any failure rolls the whole step back.
    pub fn dispatch_batch(
        &mut self,
        label: &str,
        specs: &[(String, Value)],
    ) -> Result<(), EditError> {
        let before = self.session.history.position();
        self.commands
            .dispatch_batch(label, specs, &self.selection, &mut self.session)?;
        if self.session.history.position() != before {
            let name = if label == "patchShapeGeometry" {
                let name = undo_names::geometry_name(specs.iter().map(|(_, args)| args));
                self.keep_run_over(name, before);
                Some(name.to_owned())
            } else {
                undo_names::name_for(label, None)
            };
            if let Some(name) = name {
                self.session.history.relabel_last(name);
            }
        }
        Ok(())
    }

    /// Moving the copies Duplicate just made sets the spacing the next Duplicate repeats; a resize or a turn ends it.
    fn keep_run_over(&mut self, step: &str, before: u64) {
        if step == "Move Object" {
            let now = self.session.history.position();
            self.commands.keep_duplicate_run(before, now);
        }
    }

    /// The Undo and Redo lists in PowerPoint's words, each newest first (the next Undo or Redo is the first entry).
    /// A step whose label has no name is an error, never an id on screen.
    pub fn history_labels(&self) -> Result<(Vec<String>, Vec<String>), EditError> {
        let name = |stored: &str| {
            undo_names::display_label(stored).ok_or_else(|| EditError::Other {
                message: format!("the undo step `{stored}` has no name for the history list"),
            })
        };
        let history = &self.session.history;
        Ok((
            history.done_labels().map(name).collect::<Result<_, _>>()?,
            history
                .undone_labels()
                .map(name)
                .collect::<Result<_, _>>()?,
        ))
    }

    /// Find & Replace's write over every slide's shape text (or only the match at `only`): one
    /// undo step. Nothing to replace means no undo step. Returns the number of replacements.
    pub fn replace_text(
        &mut self,
        q: &TextQuery,
        with: &str,
        only: Option<MatchAt<'_>>,
    ) -> Result<usize, EditError> {
        let any = find_text(&self.session.host, q).iter().any(|h| {
            only.is_none_or(|(s, id, st)| h.slide == s && h.shape_id == id && h.start == st)
        });
        if !any {
            return Ok(0);
        }
        let mut done = 0;
        self.session.run(
            "replaceText",
            ChangeKind::Other,
            vec![EditScope::Workbook],
            |host: &mut PptxHost| -> Result<(), EditError> {
                done = replace_text(host, q, with, only)
                    .map_err(|message| EditError::Other { message })?;
                Ok(())
            },
        )?;
        Ok(done)
    }

    /// Rewrite dirty slide parts over the opened package (`save_pptx`, #87).
    ///
    /// Each save is the whole edited state over the package as first opened, so the host keeps its
    /// dirty marks: a later save, an undo across this one, or a copy's `clone_origin` all stay in
    /// the one coordinate space the host indexes into.
    pub fn save(&mut self) -> Result<Vec<u8>, String> {
        if self.original.is_empty() {
            return Err("pptx editor save needs package bytes from open()".into());
        }
        let bytes = save_pptx(&self.session.host, self.original.as_ref())?;
        self.saved = Some(Arc::from(bytes.clone()));
        Ok(bytes)
    }

    /// `home.layout`: with `{"layout": <index or name>}` apply that layout to the current slide; with no argument (the
    /// embedded toolbar's button) cycle to the next one. A bad pick is refused and the deck is left as it was.
    fn layout_command(&mut self, args: &Value) -> Result<(), EditError> {
        if self.read_only {
            return Err(EditError::unsupported("home.layout"));
        }
        let Some(pick) = crate::edit::layouts::layout_pick("home.layout", args)? else {
            return self.cycle_layout();
        };
        let layout = self.session.host.resolve_layout(&pick)?;
        self.commands.last_command = Some("home.layout".into());
        let index = self.selection.slide_index;
        self.session
            .run(
                "home.layout",
                ChangeKind::Format,
                vec![EditScope::Workbook],
                |host| {
                    host.apply_layout(index, layout)
                        .map_err(|message| EditError::Other { message })
                },
            )
            .map(|_| ())
    }

    /// Cycle the active slide to the next layout part in the open package.
    /// A deck with one layout, or a click that would not change the target, does
    /// not record history and does not dirty the host.
    fn cycle_layout(&mut self) -> Result<(), EditError> {
        if self.read_only {
            return Err(EditError::unsupported("home.layout"));
        }
        self.commands.last_command = Some("home.layout".into());
        if self.original.is_empty() {
            return Ok(());
        }
        let index = self.selection.slide_index;
        let next =
            crate::write::next_layout_override(self.original.as_ref(), &self.session.host, index)
                .map_err(|message| EditError::Other { message })?;
        let Some(next) = next else {
            return Ok(());
        };
        self.session
            .run(
                "home.layout",
                ChangeKind::Format,
                vec![EditScope::Workbook],
                |host| {
                    host.set_layout_target(index, next.clone())
                        .map_err(|message| EditError::Other { message })
                },
            )
            .map(|_| ())
    }

    /// The latest saved package, or the opened one before the first save.
    pub fn original_bytes(&self) -> &[u8] {
        self.saved.as_ref().unwrap_or(&self.original).as_ref()
    }

    pub fn match_shortcut(&self, event: &KeyEvent, mac: bool) -> Option<ShortcutMatch> {
        if self.read_only && !shortcut_allowed_readonly(event, mac) {
            return None;
        }
        find_shortcut(event, mac)
    }

    pub fn handle_shortcut(&mut self, event: &KeyEvent, mac: bool) -> bool {
        let Some(m) = self.match_shortcut(event, mac) else {
            return false;
        };
        self.dispatch_command(m.command, &Value::Null).is_ok()
    }

    pub fn can_undo(&self) -> bool {
        self.session.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.session.can_redo()
    }

    /// Registry used for headless script replay from the same shape command set.
    pub fn shape_registry() -> nitro_xml_opc::edit::CommandRegistry {
        let mut registry = nitro_xml_opc::edit::CommandRegistry::new();
        register_shape_commands(&mut registry);
        registry
    }

    // TODO(#62): crash recovery snapshot / restore hooks for the editor shell.
    // TODO(#52): arm pptx edit-path perf gate once keystroke path is wired end-to-end.
}

fn shortcut_allowed_readonly(event: &KeyEvent, mac: bool) -> bool {
    let Some(m) = find_shortcut(event, mac) else {
        return false;
    };
    matches!(m.command, "home.select-all")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::host::{EditableElement, EditableSlide};
    use serde_json::json;

    fn stub_editor() -> PptxEditor {
        let host = PptxHost {
            slides: vec![EditableSlide {
                id: "ppt/slides/slide1.xml".into(),
                path: "ppt/slides/slide1.xml".into(),
                notes: None,
                elements: vec![{
                    let mut el = EditableElement::blank("el-a", "shape");
                    el.shape_type = Some("rect".into());
                    el.set_box(10.0, 20.0, 100.0, 50.0, 0.0);
                    el
                }],
                source_slide_id: None,
                layout_target: None,
                hidden: false,
                background: None,
                hide_master_shapes: None,
                transition: None,
                transition_dirty: false,
                animations: Vec::new(),
                animations_dirty: false,
                section: None,
                comments: Vec::new(),
                comments_dirty: false,
            }],
            new_slide_template: None,
            dirty_parts: Default::default(),
            notes_dirty: Default::default(),
            structure_dirty: false,
            catalog: Default::default(),
            slide_px: (960.0, 540.0),
            opened_emu: (9_144_000, 5_143_500),
            page: None,
            theme_variant: None,
            master_hf: None,
            sections: Vec::new(),
            sections_dirty: false,
            orig_show_setup: Default::default(),
            show_setup: None,
            media_store: Default::default(),
            chart_parts: Default::default(),
            chart_linked: Default::default(),
        };
        PptxEditor::from_host(host)
    }

    #[test]
    fn catches_mod_z_undo_after_delete() {
        // Catches: Mod+Z not undoing a ribbon/API delete in the pptx editor (#88).
        let mut editor = stub_editor();
        editor.select_elements(vec!["el-a".into()]);
        editor
            .dispatch_command("home.delete", &Value::Null)
            .expect("delete");
        assert!(editor.session.host.slides[0].elements.is_empty());
        let ev = KeyEvent {
            key: "z".into(),
            code: Some("KeyZ".into()),
            ctrl: true,
            meta: false,
            shift: false,
            alt: false,
        };
        assert!(editor.handle_shortcut(&ev, false));
        assert_eq!(editor.session.host.slides[0].elements.len(), 1);
        assert_eq!(editor.session.host.slides[0].elements[0].id, "el-a");
    }

    #[test]
    fn catches_ctrl_m_new_slide_and_ctrl_d_duplicate_via_shortcut() {
        // Catches: Ctrl+M / Ctrl+D mapped in the shortcut table but never reaching
        // dispatch (insert.slide / home.duplicate) through the editor API (#527).
        let mut editor = stub_editor();
        let new_slide = KeyEvent {
            key: "m".into(),
            code: Some("KeyM".into()),
            ctrl: true,
            meta: false,
            shift: false,
            alt: false,
        };
        assert!(editor.handle_shortcut(&new_slide, false));
        assert_eq!(editor.slide_count(), 2);
        assert_eq!(editor.selection.slide_index, 1);
        editor.set_slide(0).expect("back to slide 1");
        editor.select_elements(vec!["el-a".into()]);
        let dup = KeyEvent {
            key: "d".into(),
            code: Some("KeyD".into()),
            ctrl: true,
            meta: false,
            shift: false,
            alt: false,
        };
        assert!(editor.handle_shortcut(&dup, false));
        assert_eq!(editor.session.host.slides[0].elements.len(), 2);
    }

    /// Top-left of every shape of the first slide.
    fn places(editor: &PptxEditor) -> Vec<(f64, f64)> {
        editor.session.host.slides[0]
            .elements
            .iter()
            .map(|e| (e.x.round(), e.y.round()))
            .collect()
    }

    fn move_to(editor: &mut PptxEditor, x: f64, y: f64) {
        let id = editor.selection.primary_id().expect("selected").to_owned();
        editor
            .dispatch_command(
                "patchShapeGeometry",
                &json!({ "slideIndex": 0, "elementId": id, "x": x, "y": y }),
            )
            .expect("move");
    }

    #[test]
    fn catches_ctrl_d_forgetting_the_spacing_of_the_copy_just_placed() {
        // Catches: Ctrl+D after placing a copy putting the next one at the default nudge instead of the same distance
        // further on, or still repeating the spacing after another action.
        let mut editor = stub_editor();
        editor.select_elements(vec!["el-a".into()]);
        let duplicate = |editor: &mut PptxEditor| {
            editor
                .dispatch_command("home.duplicate", &Value::Null)
                .expect("duplicate");
        };
        duplicate(&mut editor);
        move_to(&mut editor, 160.0, 20.0);
        duplicate(&mut editor);
        duplicate(&mut editor);
        assert_eq!(
            places(&editor),
            [(10.0, 20.0), (160.0, 20.0), (310.0, 20.0), (460.0, 20.0)]
        );
        // One Ctrl+Z takes one copy back.
        editor
            .dispatch_command("edit.undo", &Value::Null)
            .expect("undo");
        assert_eq!(places(&editor).len(), 3);
        // Another action ends the run: the next copy is nudged as the first one was.
        let last = editor.session.host.slides[0].elements[2].id.clone();
        editor.select_elements(vec![last]);
        editor
            .dispatch_command("home.shape-fill", &json!({ "color": "00FF00" }))
            .expect("fill");
        duplicate(&mut editor);
        let at = places(&editor)[3];
        assert!(at.0 > 310.0 && at.0 < 340.0, "{at:?}");
    }

    #[test]
    fn catches_ctrl_d_after_a_ctrl_drag_or_over_several_shapes_losing_the_spacing() {
        // Catches: the spacing of a Ctrl+drag not being repeated, or several copies placed together losing their
        // arrangement in the next set.
        let mut editor = stub_editor();
        editor.select_elements(vec!["el-a".into()]);
        editor
            .duplicate_shapes_at(&[("el-a".into(), 10.0, 120.0)])
            .expect("ctrl+drag");
        editor
            .dispatch_command("home.duplicate", &Value::Null)
            .expect("duplicate");
        assert_eq!(places(&editor)[2], (10.0, 220.0));
        let mut ids: Vec<String> = editor.session.host.slides[0].elements[..2]
            .iter()
            .map(|e| e.id.clone())
            .collect();
        editor
            .duplicate_shapes_at(&[
                (ids[0].clone(), 210.0, 20.0),
                (ids[1].clone(), 210.0, 120.0),
            ])
            .expect("both");
        // The viewer may list the same shapes in another order.
        ids = editor.selection.element_ids.iter().rev().cloned().collect();
        editor.select_elements(ids);
        editor
            .dispatch_command("home.duplicate", &Value::Null)
            .expect("duplicate both");
        let mut last = places(&editor)[5..].to_vec();
        last.sort_by(|a, b| a.partial_cmp(b).expect("numbers"));
        assert_eq!(last, [(410.0, 20.0), (410.0, 120.0)]);
    }

    #[test]
    fn catches_insert_shape_ribbon_command() {
        // Catches: insert.shape not adding a shape through the editor API (#88).
        let mut editor = stub_editor();
        editor.set_active_tab("insert");
        editor
            .dispatch_command(
                "insert.shape",
                &json!({ "id": "new-1", "shapeType": "ellipse" }),
            )
            .expect("insert");
        assert_eq!(editor.session.host.slides[0].elements.len(), 2);
        assert!(editor
            .ribbon_html()
            .contains("data-command=\"insert.shape\""));
        assert_eq!(editor.selection.primary_id(), Some("new-1"));
    }

    #[test]
    fn catches_file_save_rewrites_dirty_slide_via_writer() {
        // Catches: file.save still stubbed after #87 writer landed on main (#88).
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut editor = PptxEditor::open(bytes.as_slice()).expect("open");
        let id = editor.session.host.slides[0].elements[0].id.clone();
        editor.select_elements(vec![id]);
        editor
            .dispatch_command(
                "setShapeText",
                &json!({ "text": "Saved via editor", "slideIndex": 0 }),
            )
            .expect("edit");
        assert!(editor.session.host.is_dirty());
        editor
            .dispatch_command("file.save", &Value::Null)
            .expect("save");
        let saved = editor.original_bytes();
        assert_ne!(saved, bytes.as_slice());
        let mut pkg = nitro_xml_opc::opc::Package::open(saved).expect("reopen");
        let xml = pkg
            .text("ppt/slides/slide1.xml")
            .expect("part")
            .expect("slide1");
        assert!(xml.contains("Saved via editor"), "{xml}");
    }

    #[test]
    fn catches_all_caps_leaving_small_caps_set_on_the_shape() {
        // Catches: All Caps leaving small caps set on the shape, so the next save keeps cap="small".
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut editor = PptxEditor::open(bytes.as_slice()).expect("open");
        let id = editor.session.host.slides[0].elements[0].id.clone();
        editor.select_elements(vec![id]);
        editor
            .dispatch_command("home.small-caps", &Value::Null)
            .expect("small caps");
        editor
            .dispatch_command("home.caps", &Value::Null)
            .expect("all caps");
        let runs = |editor: &PptxEditor| -> Vec<(bool, bool)> {
            editor.session.host.slides[0].elements[0]
                .text_segments
                .iter()
                .filter(|s| !s.text.is_empty() && !s.is_paragraph_break)
                .map(|s| (s.all_caps, s.small_caps))
                .collect()
        };
        assert!(!runs(&editor).is_empty());
        assert!(runs(&editor).iter().all(|r| *r == (true, false)));
        editor
            .dispatch_command("home.small-caps", &Value::Null)
            .expect("small caps again");
        assert!(runs(&editor).iter().all(|r| *r == (false, true)));
    }

    fn open_first_shape() -> PptxEditor {
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut editor = PptxEditor::open(bytes.as_slice()).expect("open");
        let id = editor.session.host.slides[0].elements[0].id.clone();
        editor.select_elements(vec![id]);
        editor
    }

    #[test]
    fn catches_font_name_and_size_args_ignored_or_written_in_the_wrong_unit() {
        // Catches: the ribbon's font boxes still running the Georgia / 32 px stubs, or a point size saved as px.
        let mut editor = open_first_shape();
        editor
            .dispatch_command("home.font-name", &json!({ "typeface": "Verdana" }))
            .expect("font name");
        editor
            .dispatch_command("home.font-size", &json!({ "size": 10.5 }))
            .expect("font size");
        editor
            .dispatch_command("file.save", &Value::Null)
            .expect("save");
        let mut pkg = nitro_xml_opc::opc::Package::open(editor.original_bytes()).expect("reopen");
        let xml = pkg
            .text("ppt/slides/slide1.xml")
            .expect("part")
            .expect("slide1");
        assert!(xml.contains("typeface=\"Verdana\""), "{xml}");
        assert!(xml.contains("sz=\"1050\""), "{xml}");
        let id = editor.session.host.slides[0].elements[0].id.clone();
        let (face, pt) = shape_font_state(&editor.session, 0, &[id.as_str()], None);
        assert_eq!(face.as_deref(), Some("Verdana"));
        assert_eq!(pt, Some(10.5));
    }

    #[test]
    fn catches_bad_font_name_or_size_being_clamped_or_defaulted() {
        // Catches: an empty or over-long typeface, or a size outside 1-4000 pt, non-finite or finer than
        // hundredths, being clamped or replaced by a default instead of refused (the deck must not change).
        let mut editor = open_first_shape();
        let before = editor.session.host.slides[0].elements[0].clone();
        let long = "x".repeat(MAX_TYPEFACE_CHARS + 1);
        for args in [
            json!({ "typeface": "" }),
            json!({ "typeface": "   " }),
            json!({ "typeface": long }),
            json!({ "typeface": 12 }),
            json!({ "typeface": "Bad\nName" }),
        ] {
            assert!(
                editor.dispatch_command("home.font-name", &args).is_err(),
                "{args}"
            );
        }
        for args in [
            json!({ "size": 0.5 }),
            json!({ "size": 4000.5 }),
            json!({ "size": -3 }),
            json!({ "size": "12" }),
            json!({ "size": null }),
            json!({ "size": 12.345 }),
        ] {
            assert!(
                editor.dispatch_command("home.font-size", &args).is_err(),
                "{args}"
            );
        }
        for ok in [1.0, 4000.0] {
            editor
                .dispatch_command("home.font-size", &json!({ "size": ok }))
                .expect("range ends are allowed");
        }
        let after = &editor.session.host.slides[0].elements[0];
        assert_eq!(before.text_segments.len(), after.text_segments.len());
        assert_eq!(
            after.text_style.as_ref().and_then(|t| t.typeface.clone()),
            before.text_style.as_ref().and_then(|t| t.typeface.clone())
        );
    }

    /// The first shape's `p:sp` in the saved slide, and the saved package reopened.
    fn saved_first_shape(editor: &mut PptxEditor) -> (String, Vec<u8>) {
        editor
            .dispatch_command("file.save", &Value::Null)
            .expect("save");
        let bytes = editor.original_bytes().to_vec();
        let mut pkg = nitro_xml_opc::opc::Package::open(&bytes).expect("reopen");
        let xml = pkg
            .text("ppt/slides/slide1.xml")
            .expect("part")
            .expect("slide1");
        let sp = xml.split("<p:sp>").nth(1).expect("a shape").to_owned();
        (sp, bytes)
    }

    #[test]
    fn catches_theme_colours_flattened_to_rgb_or_missing_their_luminance_steps_on_save() {
        // Catches: a theme colour picked from the grid saved as a:srgbClr (so it no longer follows the theme), or its
        // lumMod/lumOff children dropped, for the shape fill, the outline and the font colour.
        let mut editor = open_first_shape();
        editor
            .dispatch_command(
                "home.shape-fill",
                &json!({ "scheme": "accent1", "lumMod": 60000, "lumOff": 40000 }),
            )
            .expect("fill");
        editor
            .dispatch_command(
                "home.shape-outline",
                &json!({ "scheme": "accent2", "lumMod": 75000 }),
            )
            .expect("outline");
        editor
            .dispatch_command(
                "home.font-color",
                &json!({ "scheme": "tx1", "lumMod": 65000, "lumOff": 35000 }),
            )
            .expect("font colour");
        let (sp, bytes) = saved_first_shape(&mut editor);
        assert!(
            sp.contains(r#"<a:solidFill><a:schemeClr val="accent1"><a:lumMod val="60000"/><a:lumOff val="40000"/></a:schemeClr></a:solidFill>"#),
            "{sp}"
        );
        assert!(
            sp.contains(r#"<a:ln w="12700"><a:solidFill><a:schemeClr val="accent2"><a:lumMod val="75000"/></a:schemeClr></a:solidFill></a:ln>"#),
            "{sp}"
        );
        assert!(
            sp.contains(r#"<a:schemeClr val="tx1"><a:lumMod val="65000"/><a:lumOff val="35000"/></a:schemeClr>"#),
            "{sp}"
        );
        // Reopened, the painter resolves the theme colour and its steps to a concrete colour.
        let mut pres = crate::Presentation::open(&bytes).expect("reopen");
        let slide = pres.slide(0).expect("slide");
        let path = slide.path.clone();
        let el = slide
            .elements
            .iter()
            .find(|e| e.id.starts_with(&path))
            .expect("shape");
        // The deck's theme is Office 2007's: Accent 1 4F81BD, Accent 2 C0504D. PowerPoint shows "Lighter 40%" of the
        // first as 95B3D7 and "Darker 25%" of the second as 953735.
        assert_eq!(el.fill_color.as_deref(), Some("#95B3D7"));
        assert_eq!(el.stroke_color.as_deref(), Some("#953735"));
    }

    #[test]
    fn catches_grid_swatch_colours_differing_from_what_the_saved_tint_paints() {
        // Catches: the ribbon's tint math (loader/lazy/ribbon/color-menu.js `tint`) drifting from the painter's
        // lumMod/lumOff, so a grid swatch shows a colour other than the one the shape gets. The same five values are
        // asserted in the loader's color-menu test.
        let mut editor = open_first_shape();
        for (steps, want) in [
            (json!({"lumMod": 20000, "lumOff": 80000}), "#DCE6F2"),
            (json!({"lumMod": 40000, "lumOff": 60000}), "#B9CDE5"),
            (json!({"lumMod": 60000, "lumOff": 40000}), "#95B3D7"),
            (json!({"lumMod": 75000}), "#376092"),
            (json!({"lumMod": 50000}), "#254061"),
        ] {
            let mut args = steps;
            args["scheme"] = json!("accent1");
            editor
                .dispatch_command("home.shape-fill", &args)
                .expect("fill");
            let (_, bytes) = saved_first_shape(&mut editor);
            let mut pres = crate::Presentation::open(&bytes).expect("reopen");
            let slide = pres.slide(0).expect("slide");
            let path = slide.path.clone();
            let el = slide
                .elements
                .iter()
                .find(|e| e.id.starts_with(&path))
                .expect("shape");
            assert_eq!(el.fill_color.as_deref(), Some(want), "{args}");
        }
    }

    #[test]
    fn catches_picker_colour_forms_saving_the_wrong_element() {
        // Catches: an sRGB colour saved as a scheme colour or the reverse, "No Fill" writing a solid fill, and
        // "No Outline" leaving a line colour behind.
        let mut editor = open_first_shape();
        editor
            .dispatch_command("home.shape-fill", &json!({ "color": "#92d050" }))
            .expect("fill");
        editor
            .dispatch_command("home.shape-outline", &json!({ "none": true }))
            .expect("no outline");
        let (sp, _) = saved_first_shape(&mut editor);
        assert!(
            sp.contains(r#"<a:solidFill><a:srgbClr val="92D050"/></a:solidFill>"#),
            "{sp}"
        );
        assert!(sp.contains("<a:ln><a:noFill/></a:ln>"), "{sp}");
        editor
            .dispatch_command("home.shape-fill", &json!({ "none": true }))
            .expect("no fill");
        let (sp, _) = saved_first_shape(&mut editor);
        assert!(sp.contains("<a:noFill/>"), "{sp}");
        assert!(!sp.contains("92D050"), "{sp}");
    }

    #[test]
    fn catches_outline_weight_or_dash_edit_resetting_the_rest_of_the_line() {
        // Catches: picking a Weight or a Dash rebuilding a:ln from nothing, so the colour just chosen is lost; the
        // weight saved in the wrong unit; Solid leaving the old a:prstDash.
        let mut editor = open_first_shape();
        editor
            .dispatch_command("home.shape-outline", &json!({ "color": "0070C0" }))
            .expect("colour");
        editor
            .dispatch_command("home.shape-outline", &json!({ "weight": 2.25 }))
            .expect("weight");
        editor
            .dispatch_command("home.shape-dash", &json!({ "dash": "sysDash" }))
            .expect("dash");
        let (sp, _) = saved_first_shape(&mut editor);
        assert!(
            sp.contains(r#"<a:ln w="28575"><a:solidFill><a:srgbClr val="0070C0"/></a:solidFill><a:prstDash val="sysDash"/></a:ln>"#),
            "{sp}"
        );
        editor
            .dispatch_command("home.shape-dash", &json!({ "dash": "solid" }))
            .expect("solid");
        let (sp, _) = saved_first_shape(&mut editor);
        assert!(!sp.contains("prstDash"), "{sp}");
        assert!(sp.contains(r#"w="28575""#) && sp.contains("0070C0"), "{sp}");
    }

    #[test]
    fn catches_a_picture_that_takes_no_border_or_does_not_show_the_one_it_has() {
        // Catches: Picture Border doing nothing on a picture, a bordered photo of an opened deck drawn without its
        // border, a weight picked first drawing no line, and the border clipped away on a cropped picture.
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        for weight_first in [false, true] {
            let mut editor = PptxEditor::open(bytes.as_slice()).expect("open");
            let png = crate::edit::picture::INSERTED_PNG;
            let host = &mut editor.session.host;
            host.add_picture(0, "photo", png, None).expect("picture");
            editor.select_elements(["photo".to_owned()]);
            let mut steps = vec![json!({ "color": "0070C0" }), json!({ "weight": 3.0 })];
            if weight_first {
                steps = vec![json!({ "weight": 3.0 })];
            }
            for step in &steps {
                editor
                    .dispatch_command("home.shape-outline", step)
                    .expect("border");
            }
            let crop = json!({ "value": "1:1" });
            editor
                .dispatch_command("picture.crop-aspect", &crop)
                .expect("crop");
            let saved = editor.save().expect("save");
            let mut pres = crate::Presentation::open(&saved).expect("reopen");
            let slide = pres.slide(0).expect("slide");
            let pic = slide.elements.iter().find(|e| e.type_ == "picture");
            let pic = pic.expect("picture");
            assert_eq!(pic.stroke_width_px, Some(4.0));
            if !weight_first {
                assert_eq!(pic.stroke_color.as_deref(), Some("#0070C0"));
            }
            let painted = crate::render::painted_strings(pic);
            assert!(painted.iter().any(|s| s.contains("stroke-width=\"4\"")));
        }
    }

    #[test]
    fn catches_refused_colour_arguments_changing_the_deck() {
        // Catches: a bad hex, unknown scheme, out-of-range lumMod, absurd weight or unknown dash reaching the model
        // (saved, or half applied) instead of being refused with the deck untouched.
        let mut editor = open_first_shape();
        let (before, _) = saved_first_shape(&mut editor);
        for (id, args) in [
            ("home.font-color", json!({ "color": "C0000" })),
            ("home.shape-fill", json!({ "color": "red" })),
            ("home.shape-fill", json!({ "scheme": "accent7" })),
            (
                "home.shape-fill",
                json!({ "scheme": "accent1", "lumMod": 250000 }),
            ),
            ("home.shape-outline", json!({ "weight": -2 })),
            ("home.shape-outline", json!({ "weight": 5000 })),
            ("home.shape-outline", json!({ "weight": 1e308 })),
            (
                "home.shape-outline",
                json!({ "color": "00FF00", "dash": "wavy" }),
            ),
            ("home.shape-dash", json!({ "dash": "wavy" })),
            ("home.shape-dash", json!({ "none": true })),
        ] {
            assert!(editor.dispatch_command(id, &args).is_err(), "{id} {args}");
        }
        let (after, _) = saved_first_shape(&mut editor);
        assert_eq!(before, after);
    }

    #[test]
    fn catches_theme_grid_swatches_not_matching_what_a_scheme_colour_paints() {
        // Catches: the picker grid's ten swatches empty or not the deck's own theme colours, so a swatch would not
        // show the colour the scheme reference it sends paints.
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut pres = crate::Presentation::open(bytes.as_slice()).expect("open");
        pres.slide(0).expect("slide");
        let grid = pres.picker_theme_colors(0).expect("loaded slide");
        assert_eq!(
            grid,
            [
                "FFFFFF", "000000", "EEECE1", "1F497D", "4F81BD", "C0504D", "9BBB59", "8064A2",
                "4BACC6", "F79646"
            ]
        );
        assert_eq!(pres.picker_theme_colors(9), None);
    }

    #[test]
    fn catches_font_boxes_showing_one_value_for_a_mixed_selection() {
        // Catches: the ribbon's font boxes inventing a value when the selected text mixes faces or sizes.
        let mut editor = open_first_shape();
        let id = editor.session.host.slides[0].elements[0].id.clone();
        let segs = &mut editor.session.host.slides[0].elements[0].text_segments;
        assert!(!segs.is_empty());
        segs[0].typeface = Some("Verdana".into());
        segs[0].font_size = Some(20.0);
        let mut second = segs[0].clone();
        second.typeface = Some("Georgia".into());
        second.font_size = Some(40.0);
        segs.push(second);
        assert_eq!(
            shape_font_state(&editor.session, 0, &[id.as_str()], None),
            (None, None)
        );
        assert_eq!(
            shape_font_state(&editor.session, 0, &["no-such-shape"], None),
            (None, None)
        );
        // A shape-wide choice is written onto every run, so it is what the boxes show.
        editor
            .dispatch_command("home.font-name", &json!({ "typeface": "Tahoma" }))
            .expect("font name");
        editor
            .dispatch_command("home.font-size", &json!({ "size": 12 }))
            .expect("font size");
        let (face, pt) = shape_font_state(&editor.session, 0, &[id.as_str()], None);
        assert_eq!((face.as_deref(), pt), (Some("Tahoma"), Some(12.0)));
    }

    #[test]
    fn catches_double_strike_leaving_single_strike_set_on_the_shape() {
        // Catches: Double strikethrough leaving single strikethrough set, so the next save keeps strike="sngStrike".
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut editor = PptxEditor::open(bytes.as_slice()).expect("open");
        let id = editor.session.host.slides[0].elements[0].id.clone();
        editor.select_elements(vec![id]);
        editor
            .dispatch_command("home.strikethrough", &Value::Null)
            .expect("strike");
        editor
            .dispatch_command("home.double-strike", &Value::Null)
            .expect("double strike");
        let runs = |editor: &PptxEditor| -> Vec<(bool, bool)> {
            editor.session.host.slides[0].elements[0]
                .text_segments
                .iter()
                .filter(|s| !s.text.is_empty() && !s.is_paragraph_break)
                .map(|s| (s.strike, s.double_strike))
                .collect()
        };
        assert!(!runs(&editor).is_empty());
        assert!(runs(&editor).iter().all(|r| *r == (false, true)));
        editor
            .dispatch_command("home.strikethrough", &Value::Null)
            .expect("strike again");
        assert!(runs(&editor).iter().all(|r| *r == (true, false)));
    }

    #[test]
    fn catches_insert_shape_preset_lost_on_save_and_reopen() {
        // Catches: an Insert > Shape preset (rtTriangle, wedgeRectCallout, star5...) written to the slide
        // but not carried through save and reopen as its a:prstGeom/@prst, or a non-canonical
        // spelling ("HEART") saved verbatim instead of as the table name "heart".
        use crate::edit::shapes::INSERTABLE_SHAPE_PRESETS;
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut editor = PptxEditor::open(bytes.as_slice()).expect("open");
        editor
            .dispatch_command("insert.shape", &json!({ "shapeType": "HEART" }))
            .expect("HEART");
        for preset in INSERTABLE_SHAPE_PRESETS {
            editor
                .dispatch_command("insert.shape", &json!({ "shapeType": preset }))
                .expect(preset);
        }
        let saved = editor.save().expect("save");
        let reopened = crate::edit::host::PptxHost::open(&saved).expect("reopen");
        let types: Vec<Option<&str>> = reopened.slides[0]
            .elements
            .iter()
            .map(|el| el.shape_type.as_deref())
            .collect();
        let tail = &types[types.len() - INSERTABLE_SHAPE_PRESETS.len()..];
        for (got, want) in tail.iter().zip(INSERTABLE_SHAPE_PRESETS) {
            assert_eq!(*got, Some(want));
        }
        assert_eq!(
            types[types.len() - INSERTABLE_SHAPE_PRESETS.len() - 1],
            Some("heart")
        );
    }

    #[test]
    fn catches_unknown_insert_shape_preset_written_as_a_rect() {
        // Catches: an unknown Insert > Shape preset silently written as a rect instead of failing,
        // or a valid non-gallery OOXML preset (heart) rejected by addShape.
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut editor = PptxEditor::open(bytes.as_slice()).expect("open");
        editor
            .dispatch_command("insert.shape", &json!({ "shapeType": "heart" }))
            .expect("heart is a valid OOXML preset outside the gallery");
        let before = editor.session.host.slides[0].elements.len();
        let err = editor
            .dispatch_command("insert.shape", &json!({ "shapeType": "notAShape" }))
            .expect_err("unknown preset must fail");
        assert!(err.to_string().contains("notAShape"), "{err}");
        assert_eq!(editor.session.host.slides[0].elements.len(), before);
    }

    #[test]
    fn catches_gallery_shape_the_insert_command_refuses_or_saves_as_another_preset() {
        // Catches: a Shapes gallery entry (any category) that insert.shape refuses, or that is saved under a
        // different a:prstGeom preset than the one the icon showed.
        use crate::edit::shape_gallery::{entry_ends, gallery_presets};
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut editor = PptxEditor::open(bytes.as_slice()).expect("open");
        let entries: Vec<(&str, &str)> = gallery_presets().collect();
        let presets: Vec<&str> = entries.iter().map(|(_, preset)| *preset).collect();
        let before = editor.session.host.slides[0].elements.len();
        for (id, preset) in &entries {
            let mut spec = json!({ "shapeType": preset });
            let (head, tail) = entry_ends(id);
            for (key, end) in [("headEnd", head), ("tailEnd", tail)] {
                if let Some(end) = end {
                    spec[key] = serde_json::to_value(end).expect("json");
                }
            }
            editor
                .dispatch_command("insert.shape", &spec)
                .expect(preset);
        }
        let saved = editor.save().expect("save");
        let reopened = crate::edit::host::PptxHost::open(&saved).expect("reopen");
        let types: Vec<Option<&str>> = reopened.slides[0]
            .elements
            .iter()
            .map(|el| el.shape_type.as_deref())
            .collect();
        assert_eq!(types.len(), before + presets.len());
        for (got, want) in types[before..].iter().zip(&presets) {
            assert_eq!(*got, Some(*want));
        }
    }

    /// The saved `p:cxnSp` of every straight connector on the first slide.
    fn saved_connectors(editor: &mut PptxEditor) -> Vec<String> {
        editor
            .dispatch_command("file.save", &Value::Null)
            .expect("save");
        let mut pkg = nitro_xml_opc::opc::Package::open(editor.original_bytes()).expect("reopen");
        let xml = pkg
            .text("ppt/slides/slide1.xml")
            .expect("part")
            .expect("slide1");
        xml.split("<p:cxnSp>")
            .filter(|sp| sp.contains("prst=\"straightConnector1\""))
            .map(str::to_owned)
            .collect()
    }

    /// What the gallery sends for its Arrow entry (a triangle at the end).
    fn arrow_spec() -> Value {
        json!({
            "shapeType": "straightConnector1",
            "x": 100.0, "y": 100.0, "width": 200.0, "height": 80.0,
            "tailEnd": { "type": "triangle", "w": "med", "len": "med" },
        })
    }

    #[test]
    fn catches_arrow_saved_without_its_arrowheads_or_with_the_head_on_the_wrong_end() {
        // Catches: Insert > Arrow saving a plain line (no a:tailEnd), a head written at the start (a:headEnd) of a
        // single Arrow, a Double Arrow missing one end, the a:ln children out of schema order (a:headEnd before the
        // outline colour), or the arrowheads lost when the saved deck is opened again (so they no longer paint).
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut editor = PptxEditor::open(bytes.as_slice()).expect("open");
        editor
            .dispatch_command("insert.shape", &arrow_spec())
            .expect("arrow");
        let mut both = arrow_spec();
        both["headEnd"] = json!({ "type": "triangle", "w": "med", "len": "med" });
        editor
            .dispatch_command("insert.shape", &both)
            .expect("double arrow");
        let saved = saved_connectors(&mut editor);
        assert_eq!(saved.len(), 2);
        let (arrow, double) = (&saved[0], &saved[1]);
        assert!(
            arrow.contains(r#"<a:tailEnd type="triangle" w="med" len="med"/>"#),
            "{arrow}"
        );
        assert!(!arrow.contains("headEnd"), "{arrow}");
        let fill_at = arrow.find("<a:solidFill>").expect("outline colour");
        assert!(
            fill_at < arrow.find("<a:tailEnd").expect("tail end"),
            "{arrow}"
        );
        assert!(
            double.contains(r#"<a:headEnd type="triangle" w="med" len="med"/><a:tailEnd type="triangle" w="med" len="med"/>"#),
            "{double}"
        );
        let saved = editor.original_bytes().to_vec();
        let mut pres = crate::Presentation::open(&saved).expect("reopen as a viewer");
        let slide = pres.slide(0).expect("slide");
        let mut ends: Vec<(Option<&str>, Option<&str>)> = slide
            .elements
            .iter()
            .filter(|e| e.shape_type.as_deref() == Some("straightConnector1"))
            .map(|e| {
                (
                    e.connector_start_arrow.as_deref(),
                    e.connector_end_arrow.as_deref(),
                )
            })
            .collect();
        ends.sort();
        assert_eq!(
            ends,
            [
                (None, Some("triangle")),
                (Some("triangle"), Some("triangle"))
            ]
        );
    }

    #[test]
    fn catches_arrowhead_change_that_takes_two_undos_or_drops_the_authored_size() {
        // Catches: Shape Outline > Arrows being more than one undo step (a head and a tail change applied as two
        // edits), an end change that replaces the whole a:tailEnd so the size the arrow was inserted with is lost,
        // and Arrows accepted on a rectangle, which has no line ends.
        let bytes = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");
        let mut editor = PptxEditor::open(bytes.as_slice()).expect("open");
        editor
            .dispatch_command("insert.shape", &arrow_spec())
            .expect("arrow");
        let undo_depth =
            |editor: &PptxEditor| editor.session.history.undo_label().map(str::to_owned);
        editor
            .dispatch_command(
                "home.shape-outline",
                &json!({ "arrows": {
                    "head": { "type": "oval" },
                    "tail": { "type": "stealth" },
                } }),
            )
            .expect("arrows");
        assert_eq!(undo_depth(&editor).as_deref(), Some("Shape Outline"));
        let saved = saved_connectors(&mut editor);
        let sp = &saved[0];
        assert!(sp.contains(r#"<a:headEnd type="oval"/>"#), "{sp}");
        assert!(
            sp.contains(r#"<a:tailEnd type="stealth" w="med" len="med"/>"#),
            "{sp}"
        );
        // One undo returns to the Arrow as inserted.
        editor.session.undo().expect("undo");
        let after_undo = editor.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.shape_type.as_deref() == Some("straightConnector1"))
            .expect("arrow")
            .clone();
        assert_eq!(after_undo.head_end, None);
        assert_eq!(
            after_undo
                .tail_end
                .as_ref()
                .and_then(|e| e.type_.as_deref()),
            Some("triangle")
        );
        // A rectangle has no line ends: refused, nothing changes.
        let mut editor = open_first_shape();
        let err = editor
            .dispatch_command(
                "home.shape-outline",
                &json!({ "arrows": { "tail": { "type": "triangle" } } }),
            )
            .expect_err("a rectangle has no arrowheads");
        assert!(err.to_string().contains("not one"), "{err}");
        assert!(!editor.can_undo());
    }
}
