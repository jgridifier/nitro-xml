// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/xlsx/formula-bar/index.ts,
// formula-input.ts and styles.ts; changes listed in PROVENANCE.md.
//! Formula bar HTML: name box, cancel / enter / fx, and a Rust-owned text surface.
//!
//! The field is a `role="textbox"` div, not a `<textarea>`. Caret and text live
//! on [`super::CellEditor`]; the wasm host feeds keys through `text::apply_key`.

use super::formula_refs;

/// Snapshot the chrome fragment is rendered from.
#[derive(Debug, Clone)]
pub struct FormulaBarView {
    pub read_only: bool,
    /// The active sheet's name. The page compares it with the sheet its own selection is on (`data-sheet`).
    pub sheet: String,
    /// The selection's address, always.
    pub name: String,
    /// The active cell's address: what the Name Box shows for a selection of several cells.
    pub active: String,
    /// The defined name the selection is exactly, which the Name Box shows instead of the address.
    pub defined_name: Option<String>,
    pub text: String,
    pub caret: usize,
    pub editing: bool,
    /// Ready, Enter, Edit or Point: what the status bar says (`data-mode`).
    pub mode: super::cell_editor::EditorMode,
    pub expanded: bool,
}

/// Name box + actions + formula field. Empty in read-only mode (negative control).
pub fn formula_bar_html(view: &FormulaBarView) -> String {
    if view.read_only {
        return String::new();
    }
    let editing = if view.editing { " xfb-editing" } else { "" };
    let expanded = if view.expanded { " xfb-expanded" } else { "" };
    let (before, after) = field_html(view);
    let palette_css: String = formula_refs::PALETTE
        .iter()
        .enumerate()
        .map(|(i, c)| format!(".xfb-r{i}{{color:{c}}}"))
        .collect();
    let caret_hidden = if view.editing { "" } else { " hidden" };
    format!(
        r##"<div class="xfb{editing}{expanded}" data-mode="{mode}" data-sheet="{sheet}" part="formula-bar" role="group" aria-label="Formula Bar"><style>
.xfb{{position:relative;display:flex;align-items:stretch;gap:0;min-height:26px;padding:calc(var(--nx-space,8px)*0.375) calc(var(--nx-space,8px)*0.75);box-sizing:border-box;background:var(--nx-bg,#fff);border-bottom:1px solid var(--nx-border,#e1dfdd);font:var(--nx-text-sm,12px)/1.35 var(--nx-font-sans,"Segoe UI",system-ui,sans-serif);color:var(--nx-ink,#242424)}}
.xfb-name{{display:flex;align-items:center;width:110px;flex:none;border:1px solid var(--nx-border,#c8c6c4);border-radius:var(--nx-radius,2px);padding:0 calc(var(--nx-space,8px)*0.75);height:22px;box-sizing:border-box;overflow:hidden;white-space:nowrap;margin:0;font:inherit;color:inherit;background:var(--nx-bg,#fff)}}
.xfb-name:focus{{outline:none;border-color:var(--nx-accent,#107c41)}}
.xfb-nl{{width:18px}}
.xfb-actions{{display:flex;align-items:center;flex:none;padding:0 calc(var(--nx-space,8px)*0.5);margin-left:calc(var(--nx-space,8px)*0.5);border-left:1px solid var(--nx-border,#e1dfdd)}}
.xfb-btn{{border:0;background:transparent;color:inherit;width:24px;height:22px;padding:0;cursor:pointer}}
.xfb-cancel,.xfb-enter{{display:none}}
.xfb-editing .xfb-cancel,.xfb-editing .xfb-enter{{display:inline-flex;align-items:center;justify-content:center}}
.xfb-field{{flex:1;min-width:0;height:22px;border:1px solid transparent;border-radius:var(--nx-radius,2px);padding:1px calc(var(--nx-space,8px)*0.5);font:var(--nx-text-md,13px)/18px var(--nx-font-sans,"Segoe UI",system-ui,sans-serif);white-space:pre;overflow:hidden;box-sizing:border-box}}
.xfb-field:focus{{border-color:var(--nx-border,#e1dfdd);outline:none}}
.xfb-expanded .xfb-field{{height:76px;white-space:pre-wrap}}
{palette_css}
.xfb-b{{font-weight:700}}
.xfb-caret{{display:inline-block;width:1px;height:1em;background:var(--nx-ink,#242424);vertical-align:text-bottom}}
.xfb-caret[hidden]{{display:none}}
.xfb-save{{margin-left:calc(var(--nx-space,8px)*0.5);font:inherit;padding:0 calc(var(--nx-space,8px)*0.75)}}
</style>
<input class="xfb-name" part="name-box" type="text" spellcheck="false" autocomplete="off" aria-label="Name Box" value="{shown}" data-addr="{name}"{data_name}>
<button type="button" class="xfb-btn xfb-nl" data-a="name-list" aria-label="Name Box list" aria-haspopup="listbox" title="Name Box list"><span aria-hidden="true">▾</span></button>
<div class="xfb-actions">
<button type="button" class="xfb-btn xfb-cancel" data-a="formula-cancel" aria-label="Cancel" title="Cancel"><span aria-hidden="true">✕</span></button>
<button type="button" class="xfb-btn xfb-enter" data-a="formula-commit" aria-label="Enter" title="Enter"><span aria-hidden="true">✓</span></button>
<button type="button" class="xfb-btn xfb-fx" data-a="formula-fx" aria-label="fx Insert Function" title="Insert Function"><i aria-hidden="true">fx</i></button>
</div>
<div class="xfb-field" part="formula-input" role="textbox" tabindex="0" data-a="formula-focus" aria-label="Formula Bar" aria-multiline="{multiline}">{before}<span class="xfb-caret" aria-hidden="true"{caret_hidden}></span>{after}</div>
<button type="button" class="xfb-btn xfb-expand" data-a="formula-expand" aria-label="{expand_label}" title="{expand_label}" aria-expanded="{expanded_attr}"><span aria-hidden="true">▾</span></button>
<button type="button" class="xfb-save" data-a="save" aria-label="Save">Save</button>
</div>"##,
        editing = editing,
        mode = view.mode.label(),
        sheet = esc(&view.sheet),
        expanded = expanded,
        name = esc(&view.name),
        shown = esc(view.defined_name.as_deref().unwrap_or(&view.active)),
        data_name = view
            .defined_name
            .as_deref()
            .map_or_else(String::new, |n| format!(" data-name=\"{}\"", esc(n))),
        before = before,
        after = after,
        palette_css = palette_css,
        caret_hidden = caret_hidden,
        multiline = if view.expanded { "true" } else { "false" },
        expand_label = if view.expanded {
            "Collapse Formula Bar"
        } else {
            "Expand Formula Bar"
        },
        expanded_attr = if view.expanded { "true" } else { "false" },
    )
}

/// The field's text left and right of the caret as escaped HTML. While a formula is edited each
/// reference is a span in its colour (`xfb-r<n>`), as Excel colours them to match the grid, and
/// the bracket pair next to the caret is bold (`xfb-b`).
fn field_html(view: &FormulaBarView) -> (String, String) {
    let text = view.text.as_str();
    let mut caret = view.caret.min(text.len());
    while caret > 0 && !text.is_char_boundary(caret) {
        caret -= 1;
    }
    let tokens = if view.editing {
        formula_refs::ref_tokens(text)
    } else {
        Vec::new()
    };
    let pair = if view.editing {
        formula_refs::paren_pair(text, caret)
    } else {
        None
    };
    let side = |lo: usize, hi: usize| -> String {
        formula_refs::runs(text, &tokens, pair, lo, hi)
            .into_iter()
            .map(|run| {
                let piece = esc(&text[run.start..run.end]);
                let colour = run.colour.map(|i| format!("xfb-r{i}"));
                let class = match (colour, run.bold) {
                    (Some(c), true) => format!("{c} xfb-b"),
                    (Some(c), false) => c,
                    (None, true) => "xfb-b".to_owned(),
                    (None, false) => return piece,
                };
                format!("<span class=\"{class}\">{piece}</span>")
            })
            .collect()
    };
    (side(0, caret), side(caret, text.len()))
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readonly_formula_bar_html_is_empty() {
        // Catches: readonly viewers must not mount formula-bar chrome.
        let view = FormulaBarView {
            sheet: "Sheet1".into(),
            read_only: true,
            name: "A1".into(),
            active: "A1".into(),
            defined_name: None,
            text: "=A1".into(),
            caret: 3,
            editing: true,
            expanded: false,
            mode: crate::editor::EditorMode::Ready,
        };
        let html = formula_bar_html(&view);
        assert!(html.is_empty(), "readonly formula bar must be empty");
        assert!(!html.contains("xfb"));
        assert!(!html.contains("textarea"));
    }

    #[test]
    fn formula_bar_is_a_text_surface_not_a_textarea() {
        // Catches: shipped formula bar must not mount a DOM textarea.
        let view = FormulaBarView {
            sheet: "Sheet1".into(),
            read_only: false,
            name: "A1".into(),
            active: "A1".into(),
            defined_name: None,
            text: "=SUM(A1)".into(),
            caret: 4,
            editing: true,
            expanded: false,
            mode: crate::editor::EditorMode::Ready,
        };
        let html = formula_bar_html(&view);
        assert!(html.contains("part=\"formula-bar\""));
        assert!(html.contains("role=\"textbox\""));
        assert!(html.contains("data-a=\"formula-commit\""));
        assert!(html.contains("data-a=\"save\""));
        assert!(!html.to_ascii_lowercase().contains("<textarea"));
        // The Name Box is the one native input (it must take focus on a press in WebKit); the formula text is not.
        assert_eq!(html.to_ascii_lowercase().matches("<input").count(), 1);
        assert!(html.contains("<input class=\"xfb-name\""));
    }

    #[test]
    fn formula_bar_icon_glyphs_are_aria_hidden() {
        // Catches: bare ✕/✓/fx/▾ text vs aria-label fails axe label-content-name-mismatch at 375px.
        let view = FormulaBarView {
            sheet: "Sheet1".into(),
            read_only: false,
            name: "B2".into(),
            active: "B2".into(),
            defined_name: None,
            text: "1".into(),
            caret: 1,
            editing: false,
            expanded: false,
            mode: crate::editor::EditorMode::Ready,
        };
        let html = formula_bar_html(&view);
        assert!(html.contains("aria-label=\"Name Box\" value=\"B2\" data-addr=\"B2\">"));
        assert!(html.contains("<span aria-hidden=\"true\">✕</span>"));
        assert!(html.contains("<span aria-hidden=\"true\">✓</span>"));
        assert!(html.contains("<i aria-hidden=\"true\">fx</i>"));
        assert!(
            html.contains("aria-label=\"fx Insert Function\""),
            "accessible name must include visible fx text for axe label-content-name-mismatch"
        );
        assert!(html.contains("<span aria-hidden=\"true\">▾</span>"));
    }

    #[test]
    fn name_box_shows_the_active_cell_of_a_range_and_the_name_of_an_exact_match() {
        // Catches: the Name Box reading "H2:I4" for a selected range (Excel shows the active cell "H2"), or the defined
        // name losing to the active cell when the selection is exactly that name.
        let mut view = FormulaBarView {
            sheet: "Sheet1".into(),
            read_only: false,
            name: "H2:I4".into(),
            active: "I3".into(),
            defined_name: None,
            text: String::new(),
            caret: 0,
            editing: false,
            expanded: false,
            mode: crate::editor::EditorMode::Ready,
        };
        let html = formula_bar_html(&view);
        assert!(html.contains("value=\"I3\" data-addr=\"H2:I4\">"), "{html}");
        view.defined_name = Some("Region".into());
        let html = formula_bar_html(&view);
        assert!(
            html.contains("value=\"Region\" data-addr=\"H2:I4\" data-name=\"Region\">"),
            "{html}"
        );
    }
}
