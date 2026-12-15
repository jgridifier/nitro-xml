// SPDX-License-Identifier: MIT
//! Shared shell state for all viewer formats (#29).

use super::diagnostics::DiagnosticsState;

/// Which document format the shell is driving.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FormatKind {
    #[default]
    None,
    Xlsx,
    Docx,
    Pptx,
}

impl FormatKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FormatKind::None => "",
            FormatKind::Xlsx => "xlsx",
            FormatKind::Docx => "docx",
            FormatKind::Pptx => "pptx",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FindMatch {
    pub sheet: u32,
    pub row: u32,
    pub col: u32,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct FindState {
    pub open: bool,
    pub query: String,
    pub case_sensitive: bool,
    pub match_entire: bool,
    pub matches: Vec<FindMatch>,
    /// Index into `matches`, or `None` when empty.
    pub index: Option<usize>,
}

impl FindState {
    pub fn status(&self) -> String {
        if !self.open {
            return String::new();
        }
        if self.query.is_empty() {
            return String::new();
        }
        let n = self.matches.len();
        if n == 0 {
            return "0 results".into();
        }
        let i = self.index.map(|i| i + 1).unwrap_or(0);
        format!("{i} of {n}")
    }

    pub fn current(&self) -> Option<&FindMatch> {
        self.index.and_then(|i| self.matches.get(i))
    }
}

#[derive(Debug, Clone, Default)]
pub struct PendingHyperlink {
    pub target: Option<String>,
    pub location: Option<String>,
    pub open: bool,
    pub tooltip: Option<String>,
}

/// Viewer shell controller state (format-agnostic).
#[derive(Debug, Clone)]
pub struct ShellState {
    pub format: FormatKind,
    /// Zoom percent in \[10, 400\], matching upstream `zoom_percent`.
    pub zoom_pct: f64,
    pub find: FindState,
    pub diagnostics: DiagnosticsState,
    pub diagnostics_open: bool,
    /// The repair notice's details list is expanded.
    pub repair_open: bool,
    /// The user dismissed the repair notice (a later repair shows it again).
    pub repair_dismissed: bool,
    /// An editable open whose editor chrome has not loaded yet: the repair notice waits for it, so it shows
    /// once, in its final place (the ribbon that loads later pushes everything below it down, and a click in
    /// flight lands on the wrong control).
    pub hold_repair: bool,
    /// Active sheet / page / slide index (format-specific meaning).
    pub nav_index: u32,
    /// Visible tab labels for the chrome (xlsx sheets; later pages/slides).
    pub tabs: Vec<(u32, String)>,
    /// Hidden xlsx sheets `(workbook index, name)`; not tabs, listed for the Unhide menu (#684).
    pub hidden_tabs: Vec<(u32, String)>,
    /// `#RRGGBB` tab colours by tab index (xlsx `sheetPr/tabColor`).
    pub tab_colors: std::collections::HashMap<u32, String>,
    /// pptx: the package part of each slide tab (`data-sk`), empty for the other formats. Moving a slide keeps the
    /// labels ("Slide N") and the count, so this is what shows the order changed.
    pub tab_keys: Vec<String>,
    /// xlsx View > Show: `(gridlines hidden, headings hidden)` for the active sheet. Only the
    /// hidden state reaches the chrome HTML, so the default (both shown) leaves it unchanged.
    pub view_hidden: (bool, bool),
    /// xlsx View: Show Formulas on, and the sheet's custom gridline `colorId`, for the chrome.
    pub view_extra: (bool, Option<u32>),
    /// xlsx View > Window: the active sheet has frozen panes (the menu then offers Unfreeze Panes).
    pub view_frozen: bool,
    /// xlsx Page Layout: the active sheet's print setup as the JSON the tab's controls read (`data-pl`); empty without an editor.
    pub page_layout: String,
    /// Selection anchor for copy (xlsx A1-style; empty = A1).
    pub selection_ref: String,
    /// xlsx: the active cell inside `selection_ref` (a range's active cell is not always its top-left corner).
    pub active_cell: Option<String>,
    pub pending_hyperlink: Option<PendingHyperlink>,
    /// Last TSV produced by copy (for tests / parity dumps).
    pub last_copy: String,
    pub dirty_ui: bool,
    /// Ribbon/shell/tabs/find/overlay changed; formula-bar-only edits must not set this.
    pub dirty_chrome_rest: bool,
    /// A JS frame (Office frame or embedded toolbar) hides the core ribbon: send its command state, not its markup.
    pub frame_chrome: bool,
}

impl Default for ShellState {
    fn default() -> Self {
        Self {
            format: FormatKind::None,
            zoom_pct: 100.0,
            find: FindState::default(),
            diagnostics: DiagnosticsState::default(),
            diagnostics_open: false,
            repair_open: false,
            repair_dismissed: false,
            hold_repair: false,
            nav_index: 0,
            tabs: Vec::new(),
            hidden_tabs: Vec::new(),
            tab_colors: std::collections::HashMap::new(),
            tab_keys: Vec::new(),
            view_hidden: (false, false),
            view_extra: (false, None),
            view_frozen: false,
            page_layout: String::new(),
            selection_ref: "A1".into(),
            active_cell: None,
            pending_hyperlink: None,
            last_copy: String::new(),
            dirty_ui: true,
            dirty_chrome_rest: true,
            frame_chrome: false,
        }
    }
}

/// ASCII-only case fold. Length and char boundaries match JS `for...of` folding
/// of `A`–`Z`, so docx/pptx shell find stays aligned with the TS oracle.
pub fn fold_ascii(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_uppercase() {
                c.to_ascii_lowercase()
            } else {
                c
            }
        })
        .collect()
}

/// First `max_chars` Unicode scalars.
pub fn cap_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i >= max_chars {
            break;
        }
        out.push(c);
    }
    out
}

/// Record substring hits. `row` is a format-specific ordinal (cell row, paragraph, element).
pub fn push_text_hits(
    matches: &mut Vec<FindMatch>,
    sheet: u32,
    row: u32,
    text: &str,
    query: &str,
    case_sensitive: bool,
    match_entire: bool,
) {
    if query.is_empty() || text.is_empty() {
        return;
    }
    if match_entire {
        let ok = if case_sensitive {
            text == query
        } else {
            fold_ascii(text) == fold_ascii(query)
        };
        if ok {
            matches.push(FindMatch {
                sheet,
                row,
                col: 0,
                text: cap_chars(text, 180),
            });
        }
        return;
    }
    let hay = if case_sensitive {
        text.to_owned()
    } else {
        fold_ascii(text)
    };
    let needle = if case_sensitive {
        query.to_owned()
    } else {
        fold_ascii(query)
    };
    if needle.is_empty() {
        return;
    }
    let mut start = 0usize;
    while let Some(rel) = hay[start..].find(&needle) {
        let s = start + rel;
        let e = s + needle.len();
        if text.is_char_boundary(s) && text.is_char_boundary(e) {
            // Scalar index, not a byte offset, so the TS oracle's code-point walk agrees.
            let col = text[..s].chars().count() as u32;
            matches.push(FindMatch {
                sheet,
                row,
                col,
                text: cap_chars(&text[s..e], 180),
            });
        }
        start = s + needle.len().max(1);
        if start >= hay.len() {
            break;
        }
    }
}

impl ShellState {
    pub fn touch_ui(&mut self) {
        self.dirty_ui = true;
    }

    pub fn touch_chrome_rest(&mut self) {
        self.dirty_ui = true;
        self.dirty_chrome_rest = true;
    }

    pub fn clamp_zoom(z: f64) -> f64 {
        if !z.is_finite() || z <= 0.0 {
            return 100.0;
        }
        let percent = if z <= 4.0 { z * 100.0 } else { z };
        percent.clamp(10.0, 400.0)
    }

    pub fn set_zoom(&mut self, z: f64) {
        self.zoom_pct = Self::clamp_zoom(z);
        self.touch_chrome_rest();
    }

    /// Set an already-percent value, bypassing the factor heuristic of `set_zoom`.
    pub fn set_zoom_exact(&mut self, pct: f64) {
        self.zoom_pct = pct.clamp(10.0, 400.0);
        self.touch_chrome_rest();
    }

    pub fn zoom_in(&mut self) {
        self.set_zoom(self.zoom_pct + 10.0);
    }

    pub fn zoom_out(&mut self) {
        self.set_zoom(self.zoom_pct - 10.0);
    }

    pub fn open_find(&mut self) {
        self.find.open = true;
        self.touch_chrome_rest();
    }

    pub fn close_find(&mut self) {
        self.find.open = false;
        self.touch_chrome_rest();
    }

    pub fn toggle_diagnostics(&mut self) {
        self.diagnostics_open = !self.diagnostics_open;
        self.touch_chrome_rest();
    }

    pub fn toggle_repair_details(&mut self) {
        self.repair_open = !self.repair_open;
        self.touch_chrome_rest();
    }

    pub fn dismiss_repair(&mut self) {
        self.repair_dismissed = true;
        self.touch_chrome_rest();
    }

    pub fn set_tabs(&mut self, tabs: Vec<(u32, String)>, active: u32) {
        self.tabs = tabs;
        self.nav_index = active;
        self.touch_chrome_rest();
    }

    pub fn set_hidden_tabs(&mut self, hidden: Vec<(u32, String)>) {
        self.hidden_tabs = hidden;
        self.touch_chrome_rest();
    }

    pub fn set_view_hidden(&mut self, hidden: (bool, bool)) {
        if self.view_hidden != hidden {
            self.view_hidden = hidden;
            self.touch_chrome_rest();
        }
    }

    pub fn set_view_extra(&mut self, extra: (bool, Option<u32>)) {
        if self.view_extra != extra {
            self.view_extra = extra;
            self.touch_chrome_rest();
        }
    }

    pub fn set_page_layout(&mut self, state: String) {
        if self.page_layout != state {
            self.page_layout = state;
            self.touch_chrome_rest();
        }
    }

    pub fn set_view_frozen(&mut self, frozen: bool) {
        if self.view_frozen != frozen {
            self.view_frozen = frozen;
            self.touch_chrome_rest();
        }
    }

    /// Identity of each tab's slide (its package part), so the host can tell a reorder from an unchanged list.
    pub fn set_tab_keys(&mut self, keys: Vec<String>) {
        if self.tab_keys != keys {
            self.tab_keys = keys;
            self.touch_chrome_rest();
        }
    }

    pub fn set_tab_colors(&mut self, colors: std::collections::HashMap<u32, String>) {
        self.tab_colors = colors;
        self.touch_chrome_rest();
    }

    pub fn take_pending_hyperlink(&mut self) -> Option<PendingHyperlink> {
        self.touch_chrome_rest();
        self.pending_hyperlink.take()
    }
}
