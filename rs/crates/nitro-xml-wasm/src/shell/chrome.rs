// SPDX-License-Identifier: MIT
//! Trusted HTML for the Stage-6 shell chrome (#29). Generated in Rust so the
//! loader only assigns `innerHTML` and forwards events — no snapshot formatting
//! in JS (keeps the 16 KB brotli budget for docx/pptx viewers).

use super::state::{FormatKind, ShellState};
use crate::chrome::EditorChrome;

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

/// Hotkey table embedded in chrome (`data-hk`). Loader matches keydown against it.
const HOTKEYS: &str = "mf:find-open|mc:copy|m=:zoom-in|m+:zoom-in|m-:zoom-out|Escape:find-close|qEnter:find-next|qSEnter:find-prev|qEscape:find-close";
/// The same table without Ctrl+Plus / Ctrl+Minus: an editable workbook gives them to Insert / Delete Cells (#728), as Excel does.
const HOTKEYS_NO_ZOOM_KEYS: &str = "mf:find-open|mc:copy|m=:zoom-in|Escape:find-close|qEnter:find-next|qSEnter:find-prev|qEscape:find-close";
/// Pptx and docx bind arrow/page keys to page navigation (xlsx keeps arrows for the grid).
const PPTX_NAV: &str = "|ArrowRight:nav-next|ArrowLeft:nav-prev|PageDown:nav-next|PageUp:nav-prev";

/// Stage-6 shell plus optional editor ribbon (ribbon above toolbar when edit mode)
/// and any open dialog/menu overlay (#54).
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(test)]
use std::sync::{Mutex, MutexGuard};

#[cfg(test)]
static CHROME_REST_HTML_CALLS: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
static CHROME_REST_HTML_CALLS_LOCK: Mutex<()> = Mutex::new(());

/// Hold across reset → call → assert so parallel tests cannot interleave the counter.
#[cfg(test)]
pub fn chrome_rest_html_calls_lock() -> MutexGuard<'static, ()> {
    CHROME_REST_HTML_CALLS_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
pub fn chrome_rest_html_calls_reset() {
    CHROME_REST_HTML_CALLS.store(0, Ordering::Relaxed);
}

#[cfg(test)]
pub fn chrome_rest_html_calls() -> usize {
    CHROME_REST_HTML_CALLS.load(Ordering::Relaxed)
}

/// Ribbon, toolbar/find/tabs shell, and overlay — everything except the formula bar.
pub fn chrome_rest_html(state: &ShellState, editor: &EditorChrome) -> String {
    #[cfg(test)]
    CHROME_REST_HTML_CALLS.fetch_add(1, Ordering::Relaxed);
    // Empty office ribbon keeps the xlsx Home ribbon byte-for-byte.
    // While the JS Office frame (or the embedded toolbar) owns the chrome it hides this ribbon anyway, so an
    // xlsx editor sends only the command state it reads from it (`frame_chrome`; bare mode never sets it).
    let ribbon = if editor.office_ribbon().is_empty() {
        if state.frame_chrome && state.format == FormatKind::Xlsx {
            editor.ribbon_state_html()
        } else {
            editor.ribbon_html()
        }
    } else {
        editor.office_ribbon().to_owned()
    };
    let overlay = editor.overlay_html();
    // An editable docx keeps Left/Right for the caret, and an editable pptx for nudging the
    // selected shape (with none selected they still turn the slide); page keys always turn pages.
    let arrows =
        !(matches!(state.format, FormatKind::Docx | FormatKind::Pptx) && !editor.read_only());
    let zoom_keys = !(state.format == FormatKind::Xlsx && !editor.read_only());
    let shell = chrome_html_with(state, arrows, zoom_keys);
    format!("{ribbon}{shell}{overlay}")
}

pub fn combined_chrome_html(state: &ShellState, editor: &EditorChrome) -> String {
    let rest = chrome_rest_html(state, editor);
    let formula = editor.formula_html();
    format!("{rest}{formula}")
}

/// Full chrome fragment (toolbar, find, tabs, diagnostics) for the loader host.
#[cfg(test)]
pub fn chrome_html(state: &ShellState) -> String {
    chrome_html_with(state, true, true)
}

fn chrome_html_with(state: &ShellState, arrows_navigate: bool, zoom_keys: bool) -> String {
    let hotkeys = if zoom_keys {
        HOTKEYS
    } else {
        HOTKEYS_NO_ZOOM_KEYS
    };
    let hk = if state.format == FormatKind::Pptx || state.format == FormatKind::Docx {
        let nav = if arrows_navigate {
            PPTX_NAV
        } else {
            "|PageDown:nav-next|PageUp:nav-prev"
        };
        format!("{hotkeys}{nav}")
    } else {
        hotkeys.to_owned()
    };
    let zoom = state.zoom_pct.round().clamp(10.0, 400.0) as i32;
    let find_hidden = if state.find.open { "" } else { " hidden" };
    let find_autofocus = if state.find.open { " autofocus" } else { "" };
    let find_status = esc(&state.find.status());
    let find_query = esc(&state.find.query);
    let tabs_label = match state.format {
        FormatKind::Pptx => "Slides",
        FormatKind::Docx => "Pages",
        FormatKind::Xlsx => "Sheets",
        // Other formats keep a generic label until their shell inventory lands.
        _ => "Tabs",
    };
    let mut tabs = String::new();
    for (index, name) in &state.tabs {
        let cur = if *index == state.nav_index {
            " aria-current=\"true\""
        } else {
            ""
        };
        let view = if *index == state.nav_index {
            let (grid, heads) = state.view_hidden;
            let (formulas, color) = state.view_extra;
            format!(
                "{}{}{}{}{}{}",
                if state.page_layout.is_empty() {
                    String::new()
                } else {
                    format!(" data-pl=\"{}\"", esc(&state.page_layout))
                },
                if grid { " data-vg=\"0\"" } else { "" },
                if heads { " data-vh=\"0\"" } else { "" },
                if formulas { " data-vf=\"1\"" } else { "" },
                color.map_or(String::new(), |c| format!(" data-vc=\"{c}\"")),
                if state.view_frozen {
                    " data-vz=\"1\""
                } else {
                    ""
                }
            )
        } else {
            String::new()
        };
        let color = state
            .tab_colors
            .get(index)
            .map(|c| format!(" data-tc=\"{}\"", esc(c)))
            .unwrap_or_default();
        let key = state
            .tab_keys
            .get(*index as usize)
            .map(|k| format!(" data-sk=\"{}\"", esc(k)))
            .unwrap_or_default();
        tabs.push_str(&format!(
            "<button type=\"button\" role=\"tab\" data-a=\"sheet\" data-g=\"{index}\"{cur}{color}{key}{view}>{}</button>",
            esc(name)
        ));
    }
    for (index, name) in &state.hidden_tabs {
        tabs.push_str(&format!(
            "<span data-hid=\"{index}\" hidden>{}</span>",
            esc(name)
        ));
    }
    let diag_hidden = if state.diagnostics_open {
        ""
    } else {
        " hidden"
    };
    let d = &state.diagnostics;
    let mut diag_body = format!(
        "format: {}\nparse: {:.1} ms · paint: {:.1} ms\nwarnings: {}\nfont substitutions (#121): {}\nunsupported: {}\n",
        state.format.as_str(),
        d.parse_ms,
        d.paint_ms,
        d.warnings.len(),
        d.font_substitutions.len(),
        d.unsupported.len(),
    );
    let mut limit_banner = String::new();
    for item in d.warnings.iter().filter(|i| i.code == "limit_truncated") {
        limit_banner.push_str(&format!(
            "<span class=\"lim\" part=\"limit-notice\" role=\"status\" data-limit-code=\"limit_truncated\">{}</span>",
            esc(&item.message)
        ));
    }
    let repair_bar = repair_bar_html(state);
    for item in &d.font_substitutions {
        diag_body.push_str(&format!("· font: {}\n", esc(&item.message)));
    }
    for item in &d.warnings {
        diag_body.push_str(&format!("· {}: {}\n", esc(&item.code), esc(&item.message)));
    }
    for item in &d.unsupported {
        diag_body.push_str(&format!(
            "· unsupported: {}\n",
            esc(if item.message.is_empty() {
                &item.code
            } else {
                &item.message
            })
        ));
    }
    format!(
        r##"<div data-hk="{hk}"><style>
.b,.f,.t,.d{{display:flex;flex-wrap:wrap;gap:calc(var(--nx-space,8px)*0.5);align-items:center;padding:calc(var(--nx-space,8px)*0.5) calc(var(--nx-space,8px)*0.75);border-bottom:1px solid var(--nx-border,#e1dfdd);background:var(--nx-bg-subtle,#f3f2f1);color:var(--nx-ink,#242424);font:var(--nx-text-sm,12px)/1.35 var(--nx-font-sans,"Segoe UI",system-ui,sans-serif)}}
.b button,.f button,.t button{{font:inherit;padding:calc(var(--nx-space,8px)*0.25) calc(var(--nx-space,8px)*0.75)}}
.t button[aria-current=true]{{font-weight:700}}
.lim{{flex-basis:100%;padding:2px 6px;border:1px solid var(--nx-warn-border,#c19c00);background:var(--nx-warn-bg,#fff4ce);color:var(--nx-ink,#242424)}}
.rp{{display:flex;flex-wrap:wrap;gap:calc(var(--nx-space,8px)*0.5);align-items:center;padding:calc(var(--nx-space,8px)*0.5) calc(var(--nx-space,8px)*0.75);border-bottom:1px solid var(--nx-warn-border,#c19c00);background:var(--nx-warn-bg,#fff4ce);color:var(--nx-ink,#242424);font:var(--nx-text-sm,12px)/1.35 var(--nx-font-sans,"Segoe UI",system-ui,sans-serif)}}
.rp .rm{{flex:1 1 12rem}}
.rp button{{font:inherit;padding:calc(var(--nx-space,8px)*0.25) calc(var(--nx-space,8px)*0.75);border:1px solid var(--nx-warn-border,#c19c00);background:transparent;color:inherit;cursor:pointer}}
.rp button:focus-visible{{outline:2px solid var(--nx-focus,#005fcc);outline-offset:1px}}
.rp .rl{{flex-basis:100%;margin:0;padding-left:1.25em;max-height:8rem;overflow:auto}}
.rp .rl[hidden]{{display:none!important}}
.f[hidden],.d[hidden]{{display:none!important}}
.f input{{flex:1;min-width:6rem;font:inherit}}
.d{{align-items:flex-start;white-space:pre-wrap;max-height:8rem;overflow:auto;background:var(--nx-bg-subtle,#f7f7f7);font:var(--nx-text-xs,11px)/1.4 var(--nx-font-mono,ui-monospace,Consolas,monospace)}}
</style>
<div class="b" part="toolbar">
<button type="button" data-a="zoom-out" title="Zoom out" aria-label="Zoom out"><span aria-hidden="true">−</span></button>
<span class="z" part="zoom" aria-live="polite">{zoom}%</span>
<button type="button" data-a="zoom-in" title="Zoom in" aria-label="Zoom in"><span aria-hidden="true">+</span></button>
<button type="button" data-a="find-open">Find</button>
<button type="button" data-a="copy">Copy</button>
<button type="button" data-a="diagnostics-toggle">Diagnostics</button>
{limit_banner}
</div>
{repair_bar}
<div class="f" part="find"{find_hidden}>
<input class="q" type="search" placeholder="Find" aria-label="Find" value="{find_query}"{find_autofocus}/>
<button type="button" data-a="find-prev" aria-label="Find previous"><span aria-hidden="true">↑</span></button>
<button type="button" data-a="find-next" aria-label="Find next"><span aria-hidden="true">↓</span></button>
<span class="fs" part="find-status" aria-live="polite">{find_status}</span>
<button type="button" data-a="find-close" aria-label="Close find"><span aria-hidden="true">✕</span></button>
</div>
<div class="t" part="tabs" role="tablist" aria-label="{tabs_label}">{tabs}</div>
<pre class="d" part="diagnostics"{diag_hidden}>{diag}</pre></div>"##,
        hk = hk,
        zoom = zoom,
        find_hidden = find_hidden,
        find_query = find_query,
        find_autofocus = find_autofocus,
        find_status = find_status,
        tabs_label = tabs_label,
        tabs = tabs,
        diag_hidden = diag_hidden,
        diag = diag_body.trim_end(),
        repair_bar = repair_bar,
    )
}

/// Office's yellow message bar for a file that was repaired on open: what happened, a Details
/// list of parts, and a Dismiss button. A polite status region, so a screen reader reads it once.
/// The notes also ride along as JSON (`data-repair`) for the host's `nitro-repaired` event.
fn repair_bar_html(state: &ShellState) -> String {
    let repairs = &state.diagnostics.repairs;
    if repairs.is_empty() || state.repair_dismissed || state.hold_repair {
        return String::new();
    }
    let json = serde_json::to_string(
        &repairs
            .iter()
            .map(|r| serde_json::json!({"part": r.part, "what": r.what, "detail": r.detail}))
            .collect::<Vec<_>>(),
    )
    .unwrap_or_default();
    let mut list = String::new();
    for r in repairs {
        list.push_str(&format!(
            "<li><code>{}</code> {}: {}</li>",
            esc(&r.part),
            esc(&r.what),
            esc(&r.detail)
        ));
    }
    let (open, hidden) = if state.repair_open {
        ("true", "")
    } else {
        ("false", " hidden")
    };
    let saves = if state.diagnostics.repair_saves {
        " data-repair-save=\"1\""
    } else {
        ""
    };
    format!(
        "<div class=\"rp\" part=\"repair-notice\" role=\"status\" data-repair=\"{json}\"{saves}>\
<span class=\"rm\">This file was repaired. Some content couldn't be read.</span>\
<button type=\"button\" data-a=\"repair-details\" aria-expanded=\"{open}\" aria-controls=\"rpl\">Details</button>\
<button type=\"button\" data-a=\"repair-dismiss\" aria-label=\"Dismiss repair notice\"><span aria-hidden=\"true\">✕</span></button>\
<ul class=\"rl\" id=\"rpl\" part=\"repair-details\"{hidden}>{list}</ul></div>",
        json = esc(&json),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::state::{FindState, ShellState};

    #[test]
    fn chrome_escapes_tab_names() {
        // Catches: sheet names with <>& must not break chrome HTML injection.
        let state = ShellState {
            tabs: vec![(0, "A<B>&\"C".into())],
            ..Default::default()
        };
        let html = chrome_html(&state);
        assert!(html.contains("A&lt;B&gt;&amp;&quot;C"));
        assert!(!html.contains("A<B>"));
        assert!(html.contains("data-hk="));
    }

    #[test]
    fn chrome_autofocus_when_find_open() {
        // Catches: find open must request focus via HTML so JS stays apply-only.
        let state = ShellState {
            find: FindState {
                open: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let html = chrome_html(&state);
        assert!(html.contains(" autofocus"));
    }
}
