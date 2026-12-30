// SPDX-License-Identifier: MIT
//! Shell action parsing and application (#29).

use super::state::ShellState;

/// Outbound side-effects the thin loader must perform after an action.
#[derive(Debug, Clone, Default)]
pub struct ShellActionResult {
    pub copy_text: Option<String>,
    /// xlsx copy: input texts and origin of the block (see `XlsxView::cell_inputs`).
    pub copy_cells: Option<serde_json::Value>,
    pub navigate_sheet: Option<u32>,
    pub scroll_to: Option<(u32, u32)>,
    pub reopen_paint: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoomFit {
    Width,
    Page,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ShellAction {
    ZoomIn,
    ZoomOut,
    ZoomSet(f64),
    /// Docx only: fit the widest page to the viewport width, or the active page
    /// to the whole viewport. Resolved by the handle (needs the viewport size).
    ZoomFit(ZoomFit),
    FindOpen,
    FindClose,
    FindQuery(String),
    FindNext,
    FindPrev,
    FindOpts {
        case_sensitive: bool,
        match_entire: bool,
    },
    Sheet(u32),
    /// Next/prev tab (sheet or slide).
    NavNext,
    NavPrev,
    Copy,
    /// Slide Show on or off (pptx; #921): slide fills the viewport, no selection chrome.
    Present(bool),
    /// Desk margin in CSS px around the pptx slide at fit (default 24; 0 fills the viewport).
    SlideMargin(f64),
    DiagnosticsToggle,
    /// Expand or collapse the details of the repair notice.
    RepairDetails,
    /// Dismiss the repair notice.
    RepairDismiss,
    SelectRef(String),
    /// Activate a hyperlink. Xlsx uses sheet cell coordinates. Docx uses
    /// `(row, col)` as paragraph ordinal and run index. Pptx has no link model
    /// (`TODO(#27)`).
    HyperlinkAt {
        sheet: u32,
        row: u32,
        col: u32,
    },
}

/// Whether the shell op `op` can change the document. Everything not named here is assumed to edit:
/// a view op missing from this list only costs a spurious "unsaved changes" prompt, while an edit
/// listed here would be dropped from a save. Ops that need the editable chrome to run (`fr-*`,
/// `spell-*`, `cmd`, the caret and selection edit ops) are never listed.
pub fn shell_op_edits(op: &str) -> bool {
    !(op.starts_with("host-")
        || matches!(
            op,
            "" | "ui"
                | "zoom-in"
                | "zoom-out"
                | "zoom-set"
                | "zoom-fit-width"
                | "zoom-fit-page"
                | "find-open"
                | "find-close"
                | "find-query"
                | "find-next"
                | "find-prev"
                | "find-opts"
                | "sheet"
                | "nav-next"
                | "nav-prev"
                | "nav-headings"
                | "copy"
                | "present"
                | "slide-margin"
                | "diagnostics-toggle"
                | "repair-details"
                | "repair-dismiss"
                | "select"
                | "hyperlink-at"
                | "hyperlink-block"
                | "review-changes"
                | "comments"
                | "quick-styles"
                | "docx-word-at"
                | "docx-copy"
                | "docx-relayout-stats"
                | "headings"
                | "gridlines"
                | "xlsx-pivots"
                | "view-filter"
        ))
}

impl ShellAction {
    /// Parse `op` + optional `arg` from the loader RPC.
    pub fn parse(op: &str, arg: &str) -> Option<Self> {
        match op {
            "zoom-in" => Some(Self::ZoomIn),
            "zoom-out" => Some(Self::ZoomOut),
            "zoom-set" => arg.parse().ok().map(Self::ZoomSet),
            "zoom-fit-width" => Some(Self::ZoomFit(ZoomFit::Width)),
            "zoom-fit-page" => Some(Self::ZoomFit(ZoomFit::Page)),
            "find-open" => Some(Self::FindOpen),
            "find-close" => Some(Self::FindClose),
            "find-query" => Some(Self::FindQuery(arg.to_owned())),
            "find-next" => Some(Self::FindNext),
            "find-prev" => Some(Self::FindPrev),
            "find-opts" => {
                // arg: "case=1&entire=0": both keys, each 0/1/true/false; anything else is refused.
                let mut case_sensitive = None;
                let mut match_entire = None;
                for part in arg.split('&') {
                    let (k, v) = part.split_once('=')?;
                    let on = match v {
                        "1" | "true" => true,
                        "0" | "false" => false,
                        _ => return None,
                    };
                    let slot = match k {
                        "case" => &mut case_sensitive,
                        "entire" => &mut match_entire,
                        _ => return None,
                    };
                    if slot.replace(on).is_some() {
                        return None;
                    }
                }
                Some(Self::FindOpts {
                    case_sensitive: case_sensitive?,
                    match_entire: match_entire?,
                })
            }
            "sheet" => arg.parse().ok().map(Self::Sheet),
            "nav-next" => Some(Self::NavNext),
            "nav-prev" => Some(Self::NavPrev),
            "copy" => Some(Self::Copy),
            "present" => Some(Self::Present(arg == "1")),
            "slide-margin" => arg
                .parse::<f64>()
                .ok()
                .filter(|m| m.is_finite() && *m >= 0.0)
                .map(Self::SlideMargin),
            "diagnostics-toggle" => Some(Self::DiagnosticsToggle),
            "repair-details" => Some(Self::RepairDetails),
            "repair-dismiss" => Some(Self::RepairDismiss),
            "select" => Some(Self::SelectRef(if arg.is_empty() {
                "A1".into()
            } else {
                arg.to_owned()
            })),
            "hyperlink-at" => {
                // arg: "sheet,row,col"
                let mut parts = arg.split(',');
                let sheet = parts.next()?.parse().ok()?;
                let row = parts.next()?.parse().ok()?;
                let col = parts.next()?.parse().ok()?;
                Some(Self::HyperlinkAt { sheet, row, col })
            }
            _ => None,
        }
    }
}

/// Apply a pure shell-state action (no document I/O). Document-backed ops
/// (find run, copy, sheet switch, hyperlink) are completed by the handle.
pub fn apply_action(state: &mut ShellState, action: &ShellAction) -> ShellActionResult {
    let mut out = ShellActionResult::default();
    match action {
        ShellAction::ZoomIn => {
            state.zoom_in();
            out.reopen_paint = true;
        }
        ShellAction::ZoomOut => {
            state.zoom_out();
            out.reopen_paint = true;
        }
        ShellAction::ZoomSet(z) => {
            state.set_zoom(*z);
            out.reopen_paint = true;
        }
        ShellAction::ZoomFit(_) => out.reopen_paint = true,
        ShellAction::FindOpen => state.open_find(),
        ShellAction::FindClose => state.close_find(),
        ShellAction::FindQuery(q) => {
            state.find.query = q.clone();
            state.touch_chrome_rest();
            // Matches filled by handle after search.
        }
        ShellAction::FindOpts {
            case_sensitive,
            match_entire,
        } => {
            state.find.case_sensitive = *case_sensitive;
            state.find.match_entire = *match_entire;
            state.touch_chrome_rest();
        }
        ShellAction::FindNext => {
            if !state.find.matches.is_empty() {
                let n = state.find.matches.len();
                let next = state.find.index.map(|i| (i + 1) % n).unwrap_or(0);
                state.find.index = Some(next);
                if let Some(m) = state.find.current() {
                    out.navigate_sheet = Some(m.sheet);
                    out.scroll_to = Some((m.row, m.col));
                }
                state.touch_chrome_rest();
            }
        }
        ShellAction::FindPrev => {
            if !state.find.matches.is_empty() {
                let n = state.find.matches.len();
                let prev = state
                    .find
                    .index
                    .map(|i| if i == 0 { n - 1 } else { i - 1 })
                    .unwrap_or(0);
                state.find.index = Some(prev);
                if let Some(m) = state.find.current() {
                    out.navigate_sheet = Some(m.sheet);
                    out.scroll_to = Some((m.row, m.col));
                }
                state.touch_chrome_rest();
            }
        }
        ShellAction::Sheet(i) => {
            state.nav_index = *i;
            out.navigate_sheet = Some(*i);
            out.reopen_paint = true;
            state.touch_chrome_rest();
        }
        ShellAction::NavNext => {
            if let Some(i) = state
                .tabs
                .iter()
                .position(|(idx, _)| *idx == state.nav_index)
            {
                if i + 1 < state.tabs.len() {
                    let next = state.tabs[i + 1].0;
                    state.nav_index = next;
                    out.navigate_sheet = Some(next);
                    out.reopen_paint = true;
                    state.touch_chrome_rest();
                }
            }
        }
        ShellAction::NavPrev => {
            if let Some(i) = state
                .tabs
                .iter()
                .position(|(idx, _)| *idx == state.nav_index)
            {
                if i > 0 {
                    let prev = state.tabs[i - 1].0;
                    state.nav_index = prev;
                    out.navigate_sheet = Some(prev);
                    out.reopen_paint = true;
                    state.touch_chrome_rest();
                }
            }
        }
        ShellAction::Copy => {
            // Text filled by handle.
            state.touch_ui();
        }
        ShellAction::Present(_) | ShellAction::SlideMargin(_) => {
            // Presenting state lives on the pptx view; handle applies it.
        }
        ShellAction::DiagnosticsToggle => state.toggle_diagnostics(),
        ShellAction::RepairDetails => state.toggle_repair_details(),
        ShellAction::RepairDismiss => state.dismiss_repair(),
        ShellAction::SelectRef(r) => {
            state.selection_ref = r.clone();
            state.touch_ui();
        }
        ShellAction::HyperlinkAt { .. } => {
            // Pending link filled by handle.
            state.touch_ui();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_ops_do_not_edit_and_unknown_ops_do() {
        // Catches: the repair notice's Details and Dismiss (or zoom, find) counted as document edits, and the
        // opposite slip, an editing op or an op nobody classified read as view-only and dropped from a save.
        for op in [
            "repair-details",
            "repair-dismiss",
            "zoom-in",
            "find-query",
            "host-range",
            "docx-copy",
            "ui",
        ] {
            assert!(!shell_op_edits(op), "{op} only changes the view");
        }
        for op in [
            "cmd",
            "docx-paste",
            "fr-xlsx-replace",
            "zoom-save",
            "not-an-op",
        ] {
            assert!(shell_op_edits(op), "{op} must count as an edit");
        }
    }

    use crate::shell::state::FindMatch;

    #[test]
    fn find_opts_refuses_anything_but_both_flags() {
        // Catches: a malformed find-opts arg silently turning into "match nothing special" instead of an error.
        let ok = ShellAction::parse("find-opts", "case=1&entire=false");
        assert!(matches!(
            ok,
            Some(ShellAction::FindOpts {
                case_sensitive: true,
                match_entire: false
            })
        ));
        for bad in [
            "",
            "case=1",
            "case=2&entire=0",
            "case=1&entire=0&x=1",
            "case=1&case=0",
            "case&entire=0",
        ] {
            assert!(ShellAction::parse("find-opts", bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn slide_margin_parses_non_negative_numbers_only() {
        // Catches: a bad margin arg silently reaching the fit (NaN / negative scale).
        assert!(
            matches!(ShellAction::parse("slide-margin", "0"), Some(ShellAction::SlideMargin(m)) if m == 0.0)
        );
        assert!(
            matches!(ShellAction::parse("slide-margin", "12.5"), Some(ShellAction::SlideMargin(m)) if m == 12.5)
        );
        assert!(ShellAction::parse("slide-margin", "-1").is_none());
        assert!(ShellAction::parse("slide-margin", "nan").is_none());
        assert!(ShellAction::parse("slide-margin", "").is_none());
    }

    #[test]
    fn nav_next_prev_walks_tabs() {
        // Catches: pptx/xlsx chrome arrow keys must move nav_index within tabs only.
        let mut state = ShellState::default();
        state.set_tabs(vec![(0, "A".into()), (1, "B".into()), (2, "C".into())], 0);
        let r = apply_action(&mut state, &ShellAction::NavNext);
        assert_eq!(state.nav_index, 1);
        assert_eq!(r.navigate_sheet, Some(1));
        let r = apply_action(&mut state, &ShellAction::NavPrev);
        assert_eq!(state.nav_index, 0);
        assert_eq!(r.navigate_sheet, Some(0));
        apply_action(&mut state, &ShellAction::NavPrev);
        assert_eq!(state.nav_index, 0);
    }

    #[test]
    fn find_next_wraps_around() {
        // Catches: Find Next at the last hit must wrap to the first (Office-style).
        let mut state = ShellState::default();
        state.find.matches = vec![
            FindMatch {
                sheet: 0,
                row: 0,
                col: 0,
                text: "a".into(),
            },
            FindMatch {
                sheet: 0,
                row: 1,
                col: 0,
                text: "ab".into(),
            },
        ];
        state.find.index = Some(1);
        let r = apply_action(&mut state, &ShellAction::FindNext);
        assert_eq!(state.find.index, Some(0));
        assert_eq!(r.scroll_to, Some((0, 0)));
    }

    #[test]
    fn zoom_clamps_to_office_range() {
        // Catches: shell zoom must stay in the same 10–400% band as grid metrics.
        let mut state = ShellState::default();
        apply_action(&mut state, &ShellAction::ZoomSet(0.5)); // factor form → 50%
        assert!((state.zoom_pct - 50.0).abs() < 1e-9);
        apply_action(&mut state, &ShellAction::ZoomSet(999.0));
        assert!((state.zoom_pct - 400.0).abs() < 1e-9);
        apply_action(&mut state, &ShellAction::ZoomSet(1.0)); // factor → 100%
        assert!((state.zoom_pct - 100.0).abs() < 1e-9);
    }
}
