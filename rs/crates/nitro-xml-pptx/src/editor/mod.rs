// SPDX-License-Identifier: MIT
//! PowerPoint editor UI: ribbon, shortcuts, selection chrome (#88).

pub mod align;
mod commands;
pub mod guides;
mod ribbon;
mod selection;
mod shortcuts;

pub use commands::{step_shape_font_px, CommandMeta, PptxCommandSurface, PPTX_EDITOR_COMMANDS};
pub use ribbon::{ribbon_html, slide_nav_html};
pub use selection::SelectionState;
pub use shortcuts::{find_shortcut, matches_keys, KeyEvent, Shortcut, ShortcutMatch, SHORTCUTS};

use std::sync::Arc;

use nitro_xml_opc::edit::{ChangeKind, EditError, EditHistory, EditScope, EditSession};
use serde_json::Value;

use crate::edit::host::PptxHost;
use crate::edit::shapes::register_shape_commands;
use crate::write::save_pptx;

/// Editable PowerPoint shell: edit session + chrome command surface.
pub struct PptxEditor {
    pub session: EditSession<PptxHost, EditHistory>,
    pub commands: PptxCommandSurface,
    pub selection: SelectionState,
    /// Package bytes the writer overlays dirty slides onto (#87). Shared with the wasm
    /// viewer `Arc` on `from_opened_host` so unlock does not duplicate the zip buffer.
    original: Arc<[u8]>,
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
            active_tab: "home".to_string(),
            read_only: false,
        }
    }

    /// Replace shape text without flattening segment styles, in one undo step.
    pub fn replace_text(&mut self, args: &Value, all: bool) -> Result<usize, EditError> {
        use nitro_xml_opc::edit::search::TextSearch;
        if self.read_only {
            return Err(EditError::unsupported("search.replaceAll"));
        }
        let search = TextSearch::from_args(args, all);
        let mut changes = Vec::new();
        let mut ordinal = 0;
        let mut count = 0;
        for (si, slide) in self.session.host.slides.iter().enumerate() {
            for (ei, element) in slide.elements.iter().enumerate() {
                let Some(text) = &element.text else {
                    continue;
                };
                let ranges: Vec<_> = search
                    .ranges(text)
                    .into_iter()
                    .filter(|_| {
                        let selected = search.index.is_none_or(|i| i == ordinal);
                        ordinal += 1;
                        selected
                    })
                    .collect();
                if !ranges.is_empty() {
                    count += ranges.len();
                    changes.push((si, ei, ranges));
                }
            }
        }
        if changes.is_empty() {
            return Ok(0);
        }
        self.session.run(
            "Replace",
            ChangeKind::Batch,
            vec![EditScope::Workbook],
            |host| {
                for (si, ei, ranges) in &changes {
                    let element = &mut host.slides[*si].elements[*ei];
                    for range in ranges.iter().rev() {
                        let mut pos = 0;
                        let mut inserted = false;
                        for segment in &mut element.text_segments {
                            let end = pos + segment.text.len();
                            if end > range.start && pos < range.end {
                                let start = range.start.saturating_sub(pos);
                                let stop = (range.end - pos).min(segment.text.len());
                                segment.text.replace_range(
                                    start..stop,
                                    if inserted { "" } else { search.replacement },
                                );
                                inserted = true;
                            }
                            pos = end;
                        }
                        element
                            .text
                            .as_mut()
                            .expect("matched text")
                            .replace_range(range.clone(), search.replacement);
                    }
                    host.touch(*si as u32)
                        .map_err(|message| EditError::Other { message })?;
                }
                Ok(())
            },
        )?;
        Ok(count)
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

    /// One history step: insert `snapshot` on the active slide and select it.
    pub fn paste_clipboard_shape(
        &mut self,
        snapshot: &crate::edit::host::EditableElement,
    ) -> Result<(), EditError> {
        if self.read_only {
            return Err(EditError::unsupported("home.paste"));
        }
        let slide = self.selection.slide_index;
        let (id, _) = self.session.run(
            "home.paste",
            ChangeKind::Structure,
            vec![EditScope::Workbook],
            |host| {
                host.paste_shape(slide, snapshot)
                    .map_err(|message| EditError::Other { message })
            },
        )?;
        self.selection.select(std::iter::once(id));
        Ok(())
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
            return self.cycle_layout();
        }
        self.commands
            .dispatch(id, args, &mut self.selection, &mut self.session)
    }

    /// Rewrite dirty slide parts over the open package (`save_pptx`, #87).
    pub fn save(&mut self) -> Result<Vec<u8>, String> {
        if self.original.is_empty() {
            return Err("pptx editor save needs package bytes from open()".into());
        }
        let bytes = save_pptx(&self.session.host, self.original.as_ref())?;
        self.original = Arc::from(bytes.clone());
        self.session.host.dirty_parts.clear();
        self.session.host.structure_dirty = false;
        for slide in &mut self.session.host.slides {
            slide.layout_target = None;
        }
        Ok(bytes)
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

    pub fn original_bytes(&self) -> &[u8] {
        self.original.as_ref()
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
            }],
            new_slide_template: None,
            dirty_parts: Default::default(),
            structure_dirty: false,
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
        assert!(!editor.session.host.is_dirty());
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
        let style = editor.session.host.slides[0].elements[0]
            .text_style
            .as_ref()
            .expect("style");
        assert_eq!(style.all_caps, Some(true));
        assert_eq!(style.small_caps, Some(false));
        editor
            .dispatch_command("home.small-caps", &Value::Null)
            .expect("small caps again");
        let style = editor.session.host.slides[0].elements[0]
            .text_style
            .as_ref()
            .expect("style");
        assert_eq!(style.small_caps, Some(true));
        assert_eq!(style.all_caps, Some(false));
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
        let style = editor.session.host.slides[0].elements[0]
            .text_style
            .as_ref()
            .expect("style");
        assert_eq!(style.double_strike, Some(true));
        assert_eq!(style.strike, Some(false));
        editor
            .dispatch_command("home.strikethrough", &Value::Null)
            .expect("strike again");
        let style = editor.session.host.slides[0].elements[0]
            .text_style
            .as_ref()
            .expect("style");
        assert_eq!(style.strike, Some(true));
        assert_eq!(style.double_strike, Some(false));
    }
}
