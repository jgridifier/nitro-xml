// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/dialog/dialog.ts and
// src/ui/src/xlsx/dialogs/frame.ts (modal shell + OK/Cancel footer); changes listed in PROVENANCE.md.
//! Modal / non-modal dialog chrome HTML and close reasons (#54).
//!
//! Concrete dialog bodies (paste-special, format-cells, …) stay TODO for later
//! command issues; this module owns the frame, focus trap hooks and restore.

use super::focus::{should_prevent_tab, trap_tab, TrapTab};

/// Why a dialog closed (mirrors `OfficeDialogCloseReason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogCloseReason {
    Escape,
    CloseButton,
    Backdrop,
    Ok,
    Cancel,
    Api,
}

impl DialogCloseReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Escape => "escape",
            Self::CloseButton => "close-button",
            Self::Backdrop => "backdrop",
            Self::Ok => "ok",
            Self::Cancel => "cancel",
            Self::Api => "api",
        }
    }
}

/// Spec for a chrome dialog frame (heading + body HTML + footer).
#[derive(Clone, Debug)]
pub struct DialogSpec {
    pub name: String,
    pub heading: String,
    pub body_html: String,
    pub ok_label: Option<String>,
    pub cancel_label: String,
    pub wide: bool,
    pub modal: bool,
    pub dismissible: bool,
}

impl DialogSpec {
    pub fn simple(name: &str, heading: &str, body_html: &str) -> Self {
        Self {
            name: name.to_string(),
            heading: heading.to_string(),
            body_html: body_html.to_string(),
            ok_label: Some("OK".into()),
            cancel_label: "Cancel".into(),
            wide: false,
            modal: true,
            dismissible: true,
        }
    }
}

/// Open dialog state held by [`super::EditorChrome`].
#[derive(Clone, Debug)]
pub struct OpenDialog {
    pub spec: DialogSpec,
    /// Index of the initially focused control (0 = first footer/body control).
    pub focus_index: usize,
    pub focusable_count: usize,
}

impl OpenDialog {
    pub fn new(spec: DialogSpec) -> Self {
        // Close + Cancel + optional OK → at least 2 focusables in the frame.
        let focusable_count = 1 + 1 + usize::from(spec.ok_label.is_some());
        Self {
            spec,
            focus_index: 0,
            focusable_count,
        }
    }

    pub fn on_tab(&mut self, shift: bool) -> TrapTab {
        let next = trap_tab(Some(self.focus_index), self.focusable_count, shift);
        if let TrapTab::MoveTo(i) = next {
            self.focus_index = i;
        }
        next
    }

    pub fn should_prevent_tab(&self, shift: bool) -> bool {
        should_prevent_tab(Some(self.focus_index), self.focusable_count, shift)
    }

    /// Whether `reason` may close this dialog.
    pub fn accepts_close(&self, reason: DialogCloseReason) -> bool {
        match reason {
            DialogCloseReason::Escape | DialogCloseReason::Backdrop => self.spec.dismissible,
            _ => true,
        }
    }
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

const CLOSE_SVG: &str = "<svg width=\"16\" height=\"16\" viewBox=\"0 0 24 24\" aria-hidden=\"true\" focusable=\"false\"><path d=\"M6 6l12 12M18 6L6 18\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.5\" stroke-linecap=\"round\" stroke-linejoin=\"round\" vector-effect=\"non-scaling-stroke\"/></svg>";

const DIALOG_CSS: &str = "<style>\
.xve-dialog-root{position:fixed;inset:0;z-index:60;display:grid;place-items:center;padding:calc(var(--nx-space,8px)*2);font:var(--nx-text-md,13px)/1.4 var(--nx-font-sans,\"Segoe UI\",system-ui,sans-serif);color:var(--nx-ink,#242424)}\
.xve-dialog-backdrop{position:absolute;inset:0;background:color-mix(in srgb,var(--nx-ink,#000) 42%,transparent)}\
.xve-cmd-dialog{position:relative;z-index:1;width:min(440px,100%);background:var(--nx-bg,#fff);color:var(--nx-ink,#242424);border:1px solid var(--nx-border,#e1dfdd);border-radius:calc(var(--nx-radius,4px)+2px);box-shadow:var(--nx-shadow,0 8px 24px rgba(0,0,0,.22));overflow:hidden}\
.xve-cmd-dialog-wide{width:min(620px,100%)}\
.xve-cmd-dialog>header{display:flex;align-items:center;justify-content:space-between;gap:var(--nx-space,8px);padding:calc(var(--nx-space,8px)*1.5) calc(var(--nx-space,8px)*2);border-bottom:1px solid var(--nx-border,#e1dfdd)}\
.xve-cmd-dialog>header h2{margin:0;font-size:var(--nx-text-lg,18px);font-weight:600;line-height:1.3}\
.xve-cmd-dialog .close{all:unset;box-sizing:border-box;display:grid;place-items:center;width:28px;height:28px;border-radius:var(--nx-radius,4px);color:var(--nx-ink-muted,#605e5c);cursor:pointer}\
.xve-cmd-dialog .close:hover{background:color-mix(in srgb,var(--nx-ink,#242424) 8%,var(--nx-bg,#fff));color:var(--nx-ink,#242424)}\
.xve-cmd-dialog .close:focus-visible,.xve-btn:focus-visible{outline:2px solid var(--nx-accent,#107c41);outline-offset:-2px}\
.xve-dialog-body{padding:calc(var(--nx-space,8px)*2);font-size:var(--nx-text-md,13px);line-height:1.4}\
.xve-dialog-footer{display:flex;justify-content:flex-end;gap:var(--nx-space,8px);padding:calc(var(--nx-space,8px)*1.5) calc(var(--nx-space,8px)*2);background:var(--nx-bg-subtle,#f3f2f1);border-top:1px solid var(--nx-border,#e1dfdd)}\
.xve-btn{all:unset;box-sizing:border-box;padding:calc(var(--nx-space,8px)*0.75) calc(var(--nx-space,8px)*1.5);border:1px solid var(--nx-border,#e1dfdd);border-radius:var(--nx-radius,4px);background:var(--nx-bg,#fff);color:var(--nx-ink,#242424);font:var(--nx-text-md,13px)/1.3 var(--nx-font-sans,\"Segoe UI\",system-ui,sans-serif);cursor:pointer}\
.xve-btn:hover{background:color-mix(in srgb,var(--nx-ink,#242424) 8%,var(--nx-bg,#fff))}\
.xve-btn-primary{background:var(--nx-accent,#107c41);border-color:var(--nx-accent,#107c41);color:var(--nx-accent-contrast,#fff)}\
.xve-btn-primary:hover{background:color-mix(in srgb,var(--nx-accent,#107c41) 88%,#000)}\
</style>";

/// Render the open dialog as trusted HTML for the loader host.
pub fn dialog_html(open: &OpenDialog) -> String {
    let spec = &open.spec;
    let modal = if spec.modal { "true" } else { "false" };
    let wide = if spec.wide {
        " xve-cmd-dialog-wide"
    } else {
        ""
    };
    let dismiss = if spec.dismissible { "true" } else { "false" };
    let mut footer = String::new();
    footer.push_str(&format!(
        "<button type=\"button\" class=\"xve-btn\" data-a=\"dialog-cancel\" data-dialog-focus=\"1\">{}</button>",
        esc(&spec.cancel_label)
    ));
    if let Some(ok) = &spec.ok_label {
        footer.push_str(&format!(
            "<button type=\"button\" class=\"xve-btn xve-btn-primary\" data-a=\"dialog-ok\" data-dialog-focus=\"2\">{}</button>",
            esc(ok)
        ));
    }
    format!(
        "<div class=\"xve-dialog-root\" data-dialog-host=\"1\" data-dialog=\"{name}\">\
           {css}\
           <div class=\"xve-dialog-backdrop\" data-a=\"dialog-backdrop\" aria-hidden=\"true\"></div>\
           <div class=\"xve-cmd-dialog{wide} box\" role=\"dialog\" aria-modal=\"{modal}\" \
                aria-labelledby=\"xve-dialog-title\" tabindex=\"-1\" data-dismissible=\"{dismiss}\" \
                data-dialog-focus=\"0\">\
             <header>\
               <h2 id=\"xve-dialog-title\">{heading}</h2>\
               <button type=\"button\" class=\"close\" data-a=\"dialog-close\" aria-label=\"Close\" data-dialog-focus=\"0\">{close}</button>\
             </header>\
             <div class=\"xve-dialog-body\">{body}</div>\
             <div class=\"xve-dialog-footer\" slot=\"footer\">{footer}</div>\
           </div>\
         </div>",
        css = DIALOG_CSS,
        name = esc(&spec.name),
        heading = esc(&spec.heading),
        close = CLOSE_SVG,
        body = spec.body_html,
        footer = footer,
        wide = wide,
        modal = modal,
        dismiss = dismiss,
    )
}

#[cfg(test)]
mod tests {
    use super::super::focus::{FocusRestore, FocusStack};
    use super::*;

    #[test]
    fn catches_non_dismissible_ignores_escape_and_backdrop() {
        // Catches: dismissible=false must keep the dialog open on Escape/backdrop.
        let mut spec = DialogSpec::simple("opts", "Options", "<p>body</p>");
        spec.dismissible = false;
        let open = OpenDialog::new(spec);
        let mut focus = FocusStack::new();
        focus.push("opener");
        assert!(!open.accepts_close(DialogCloseReason::Escape));
        assert!(!open.accepts_close(DialogCloseReason::Backdrop));
        assert!(open.accepts_close(DialogCloseReason::Ok));
        assert!(!focus.is_empty());
        let _ = focus.pop();
        assert!(focus.is_empty());
        let _ = FocusRestore {
            target_id: "opener".into(),
        };
    }

    #[test]
    fn catches_dialog_html_exposes_aria_modal_and_labelledby() {
        // Catches: dialog frame must expose role=dialog, aria-modal, and labelled heading.
        let open = OpenDialog::new(DialogSpec::simple("confirm", "Confirm?", "<p>Sure?</p>"));
        let html = dialog_html(&open);
        assert!(html.contains("role=\"dialog\""));
        assert!(html.contains("aria-modal=\"true\""));
        assert!(html.contains("aria-labelledby=\"xve-dialog-title\""));
        assert!(html.contains("Confirm?"));
        assert!(html.contains("data-dialog=\"confirm\""));
    }
}
