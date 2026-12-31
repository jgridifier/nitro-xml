// SPDX-License-Identifier: MIT
//! Word editor UI: ribbon, shortcuts, find/replace, print-layout edit hooks (#83).

mod commands;
mod print_edit;
mod ribbon;
mod search;
mod shortcuts;

pub use commands::{CommandMeta, DocxCommandSurface, SearchPanelFocus, DOCX_EDITOR_COMMANDS};
pub use print_edit::{
    consume_relayout_pending, schedule_relayout, CaretPosition, DocxViewMode, PrintEditState,
};
pub use ribbon::{ribbon_html, search_panel_html};
pub use search::{SearchController, SearchMatch, SearchStatus};
pub use shortcuts::{find_shortcut, matches_keys, KeyEvent, Shortcut, ShortcutMatch, SHORTCUTS};

use nitro_xml_opc::edit::{EditError, EditHistory, EditSession};
use serde_json::Value;

use crate::edit::host::DocxHost;
use crate::layout::{create_fake_measurer, layout_document_model, LayoutReviewOptions};

/// Index of the run holding the character before byte `offset` (the first run at offset 0),
/// so a caret at the end of a bold word reads as bold, as in Word.
fn run_at_offset(block: &Value, offset: usize) -> usize {
    let Some(runs) = block.get("runs").and_then(|r| r.as_array()) else {
        return 0;
    };
    let mut end = 0;
    let mut last = 0;
    for (i, run) in runs.iter().enumerate() {
        let len = run.get("text").and_then(|t| t.as_str()).map_or(0, str::len);
        if len == 0 {
            continue;
        }
        end += len;
        last = i;
        if offset <= end {
            return i;
        }
    }
    last
}

/// Editable Word document shell: edit session + chrome command surface.
pub struct DocxEditor {
    pub session: EditSession<DocxHost, EditHistory>,
    pub commands: DocxCommandSurface,
    pub print: PrintEditState,
    active_tab: String,
    read_only: bool,
    caret_run: usize,
    /// Character formats chosen with nothing selected, waiting at the caret for the next typed text.
    held: serde_json::Map<String, Value>,
    /// What the Format Painter picked up.
    pub painted: Option<crate::edit::home::Painted>,
}

impl DocxEditor {
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        Ok(Self::from_host(DocxHost::open(bytes)?))
    }

    pub fn from_host(host: DocxHost) -> Self {
        Self {
            session: EditSession::new(host, EditHistory::new()),
            commands: DocxCommandSurface::new(false),
            print: PrintEditState::default(),
            active_tab: "home".to_string(),
            read_only: false,
            caret_run: 0,
            held: serde_json::Map::new(),
            painted: None,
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

    pub fn caret(&self) -> &CaretPosition {
        &self.print.caret
    }

    pub fn set_caret_block(&mut self, block_index: usize, offset: usize) {
        let was = self.caret();
        if (was.block_index, was.offset) != (block_index, offset) {
            self.held.clear();
        }
        self.caret_run = self
            .session
            .host
            .block_at(block_index)
            .map_or(0, |b| run_at_offset(b, offset));
        let block_id = self
            .session
            .host
            .block_at(block_index)
            .and_then(|b| b.get("id"))
            .and_then(|id| id.as_str())
            .unwrap_or("")
            .to_string();
        self.print.set_caret(CaretPosition {
            block_index,
            block_id,
            offset,
        });
    }

    /// The run the caret is in, counted in its paragraph: what a caret with nothing selected reads its look from.
    pub fn caret_run(&self) -> usize {
        self.caret_run
    }

    /// The look of the next typed text: the caret's run with its styles, and what is held on top.
    pub fn caret_look(&self) -> Value {
        let mut look = crate::edit::format::resolved_run(
            &self.session.host,
            self.print.caret.block_index,
            self.caret_run,
        );
        if let Some(look) = look.as_object_mut() {
            crate::edit::home::merge_patch(look, &self.held);
        }
        look
    }

    /// Hold a character command at the caret for the next typed text (Word: Bold, then type).
    pub fn hold(&mut self, command: &crate::edit::home::Command) {
        let look = crate::edit::format::resolved_run(
            &self.session.host,
            self.print.caret.block_index,
            self.caret_run,
        );
        self.held = command.hold(&look, &self.held);
    }

    /// The formats held at the caret; it holds none after this.
    pub fn take_held(&mut self) -> serde_json::Map<String, Value> {
        std::mem::take(&mut self.held)
    }

    /// Hold `formats` at the caret (they move on with it: Enter keeps them for the new paragraph).
    pub fn hold_formats(&mut self, formats: serde_json::Map<String, Value>) {
        self.held = formats;
    }

    /// Home toggles on for the caret: the character toggles read the run the caret sits in (the
    /// run they flip); Subscript / Superscript read that run's `verticalAlign`; the alignment
    /// buttons read the caret paragraph's resolved alignment (direct, else its style, else Word's
    /// left, or right in a right-to-left paragraph); Bullets / Numbering read the list the
    /// paragraph is in, direct or from its style (#610).
    pub fn pressed_commands(&self) -> Vec<&'static str> {
        let block_index = self.print.caret.block_index;
        let Some(block) = self.session.host.block_at(block_index) else {
            return Vec::new();
        };
        let mut on = Vec::new();
        if block.get("runs").is_some() {
            let look = self.caret_look();
            on.extend(
                [
                    ("bold", "home.bold"),
                    ("italic", "home.italic"),
                    ("underline", "home.underline"),
                    ("strike", "home.strikethrough"),
                ]
                .into_iter()
                .filter(|(key, _)| look.get(*key).and_then(|v| v.as_bool()) == Some(true))
                .map(|(_, id)| id),
            );
            match look.get("verticalAlign").and_then(|v| v.as_str()) {
                Some("subscript") => on.push("home.subscript"),
                Some("superscript") => on.push("home.superscript"),
                _ => {}
            }
        }
        if block.get("runs").is_some() {
            on.push(match self.caret_paragraph_align() {
                "center" => "home.align-center",
                "right" => "home.align-right",
                "justify" => "home.align-justify",
                _ => "home.align-left",
            });
            match crate::edit::numbering::paragraph_list_kind(&self.session.host, block_index) {
                Some(true) => on.push("home.bullets"),
                Some(false) => on.push("home.numbering"),
                None => {}
            }
        }
        on
    }

    /// The caret paragraph's alignment as Word's buttons show it: `left`, `center`, `right` or
    /// `justify`, resolved through its paragraph style when it has no direct `w:jc`.
    fn caret_paragraph_align(&self) -> &'static str {
        let host = &self.session.host;
        let index = self.print.caret.block_index;
        let value = |key: &str| {
            crate::edit::home::paragraph_value(host, index, key, false)
                .and_then(|v| v.as_str().map(str::to_owned))
        };
        let rtl = value("direction").as_deref() == Some("rtl");
        match value("align").as_deref() {
            Some("center") => "center",
            Some("right") => "right",
            Some("justify") => "justify",
            Some("left") => "left",
            _ if rtl => "right",
            _ => "left",
        }
    }

    /// `styleId` of the caret's paragraph; `Normal` when it has no explicit `w:pStyle` (Styles
    /// gallery highlight, #928).
    pub fn caret_style_id(&self) -> String {
        self.session
            .host
            .block_at(self.print.caret.block_index)
            .and_then(|b| b.get("style"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Normal")
            .to_owned()
    }

    /// The font and the size in points that the caret's run shows (the ribbon's two font boxes). The font is empty
    /// when nothing names one.
    pub fn caret_font(&self) -> (String, f64) {
        use crate::edit::format::{run_font_family, run_font_pt};
        let run = self.caret_look();
        (run_font_family(&run).unwrap_or_default(), run_font_pt(&run))
    }

    pub fn ribbon_html(&self) -> String {
        format!(
            "{}{}",
            ribbon::ribbon_html(&self.commands, &self.active_tab),
            ribbon::search_panel_html(&self.commands)
        )
    }

    pub fn dispatch_command(&mut self, id: &str, args: &Value) -> Result<(), EditError> {
        let resolved = self.session.host.resolve_para_id_arg(args)?;
        let args = resolved.as_ref();
        let block = self.print.caret.block_index;
        let run = self.caret_run;
        // Typing and deleting inside one paragraph change that paragraph only: the undo snapshot
        // then reads that block instead of comparing the whole document.
        let local = match id {
            "insertText" | "deleteText" => args
                .get("blockIndex")
                .and_then(Value::as_u64)
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| self.session.host.top_level_block_of(i)),
            _ => None,
        };
        self.session.host.hint_local_edit(local);
        let result =
            self.commands
                .dispatch(id, args, &mut self.print, &mut self.session, block, run);
        self.session.host.hint_local_edit(None);
        result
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

    /// After edits, run a full layout when pending. Incremental path is TODO(#81).
    pub fn relayout_if_needed(&mut self) -> Option<crate::layout::LayoutResult> {
        if !consume_relayout_pending(&mut self.print) {
            return None;
        }
        let model = document_model_from_host(&self.session.host);
        let result = layout_document_model(
            &model,
            &create_fake_measurer(),
            LayoutReviewOptions::default(),
        );
        Some(result)
    }

    pub fn print_layout_click(&mut self, block_id: &str, offset: usize) -> Option<CaretPosition> {
        self.print
            .print_layout_click(&self.session.host, block_id, offset)
    }

    pub fn set_view_mode(&mut self, mode: DocxViewMode) {
        self.print.set_view_mode(mode);
    }

    pub fn view_mode(&self) -> DocxViewMode {
        self.print.mode
    }

    // TODO(#62): crash recovery snapshot / restore hooks for the editor shell.
}

fn shortcut_allowed_readonly(event: &KeyEvent, mac: bool) -> bool {
    let Some(m) = find_shortcut(event, mac) else {
        return false;
    };
    matches!(
        m.command,
        "find-and-replace" | "replace" | "print" | "layout-view"
    )
}

/// Minimal `DocumentModel` shape for [`layout_document_model`] after edits.
fn document_model_from_host(host: &DocxHost) -> crate::body::DocumentModel {
    crate::body::DocumentModel {
        format: host.format.clone(),
        blocks: host.blocks.clone(),
        page: host.page.clone().unwrap_or_default(),
        warnings: Vec::new(),
        paragraph_styles: host.paragraph_styles.clone(),
        character_styles: host.character_styles.clone(),
        table_styles: None,
        numbering_catalog: host.numbering_catalog.clone(),
        theme: None,
        sections: host.sections.as_ref().and_then(|v| v.as_array().cloned()),
        footnotes: None,
        endnotes: None,
        footnote_num_fmt: None,
        endnote_num_fmt: None,
        even_and_odd_headers: host.even_and_odd_headers,
        auto_hyphenation: false,
        paragraph_spacing: Default::default(),
        show_hidden: false,
        page_background: None,
        comments: host.comments.clone(),
        track_changes: None,
        track_formatting: None,
        track_moves: None,
        media_part_names: Vec::new(),
        source_document_xml: Some(host.source_document_xml.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catches_find_shortcut_opens_search_panel() {
        // Catches: Mod+F not wiring to find-and-replace (#83).
        let mut editor = DocxEditor {
            session: EditSession::new(
                DocxHost::stub(vec![
                    json!({ "type": "paragraph", "id": "p", "runs": [{ "text": "a" }] }),
                ]),
                EditHistory::new(),
            ),
            commands: DocxCommandSurface::new(false),
            print: PrintEditState::default(),
            active_tab: "home".into(),
            read_only: false,
            caret_run: 0,
            held: serde_json::Map::new(),
            painted: None,
        };
        let ev = KeyEvent {
            key: "f".into(),
            code: Some("KeyF".into()),
            ctrl: true,
            meta: false,
            shift: false,
            alt: false,
        };
        assert!(editor.handle_shortcut(&ev, false));
        assert!(editor.commands.search_panel_open);
        assert!(editor.ribbon_html().contains("Find and replace"));
    }

    #[test]
    fn caret_run_follows_the_character_before_the_caret() {
        // Catches: Bold toggled and read run 0 whatever the caret was in, so a caret at the
        // end of a bold word reported plain text (#762).
        let mut editor = DocxEditor::from_host(DocxHost::stub(vec![json!({
            "type": "paragraph", "id": "p",
            "runs": [{ "text": "ab" }, { "text": "cd", "bold": true }, { "text": "ef" }]
        })]));
        for (offset, bold) in [(0, false), (2, false), (3, true), (4, true), (5, false)] {
            editor.set_caret_block(0, offset);
            assert_eq!(
                editor.pressed_commands().contains(&"home.bold"),
                bold,
                "offset {offset}"
            );
        }
    }
}
