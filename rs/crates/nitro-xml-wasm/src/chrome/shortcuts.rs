// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/xlsx/keyboard.ts; changes listed in PROVENANCE.md.

//! Global keyboard shortcuts for the xlsx editor chrome (#53).

/// `Mod` is Cmd on Apple platforms and Ctrl elsewhere; `code:` matches `KeyboardEvent.code`.
pub type KeySpec = &'static str;

pub type ShellAction = &'static str; // 'help' | 'keytips' | 'next-region' | 'previous-region' | 'context-menu' | 'formula-expand'

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub keys: &'static [KeySpec],
    pub label: &'static str,
    pub command: Option<&'static str>,
    pub arg: Option<&'static str>,
    pub action: Option<ShellAction>,
    /// True: also works while typing in a text field (formula bar, dialogs).
    pub global: bool,
}

/// Excel's shortcuts, mapped to command ids (`file.*` and `sheet.next/previous` are the shell's).
pub const SHORTCUTS: &[Shortcut] = &[
    Shortcut {
        keys: &["Mod+S"],
        label: "Save",
        command: Some("file.save"),
        arg: None,
        action: None,
        global: true,
    },
    Shortcut {
        keys: &["Mod+O"],
        label: "Open",
        command: Some("file.open"),
        arg: None,
        action: None,
        global: true,
    },
    Shortcut {
        keys: &["Mod+N"],
        label: "New workbook",
        command: Some("file.new"),
        arg: None,
        action: None,
        global: true,
    },
    Shortcut {
        keys: &["Mod+P"],
        label: "Print",
        command: Some("file.print"),
        arg: None,
        action: None,
        global: true,
    },
    Shortcut {
        keys: &["Mod+F"],
        label: "Find",
        command: Some("home.find"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+H"],
        label: "Replace",
        command: Some("home.replace"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+G", "F5"],
        label: "Go To",
        command: Some("home.go-to"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Z"],
        label: "Undo",
        command: Some("edit.undo"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Y", "Mod+Shift+Z"],
        label: "Redo",
        command: Some("edit.redo"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Alt+V"],
        label: "Paste Special",
        command: Some("home.paste-special"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+C"],
        label: "Copy Formatting",
        command: Some("home.format-copy"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+V"],
        label: "Paste Formatting",
        command: Some("home.format-paste"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+1"],
        label: "Format Cells",
        command: Some("format.cells"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+D"],
        label: "Fill Down",
        command: Some("home.fill-down"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+R"],
        label: "Fill Right",
        command: Some("home.fill-right"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+B", "Mod+2"],
        label: "Bold",
        command: Some("home.bold"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+I", "Mod+3"],
        label: "Italic",
        command: Some("home.italic"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+U", "Mod+4"],
        label: "Underline",
        command: Some("home.underline"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+5"],
        label: "Strikethrough",
        command: Some("home.strikethrough"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+~", "Mod+Shift+code:Backquote"],
        label: "General number format",
        command: Some("home.format-general"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+$", "Mod+Shift+code:Digit4"],
        label: "Currency format",
        command: Some("home.format-currency"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+%", "Mod+Shift+code:Digit5"],
        label: "Percentage format",
        command: Some("home.format-percent"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+^", "Mod+Shift+code:Digit6"],
        label: "Scientific format",
        command: Some("home.format-scientific"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+#", "Mod+Shift+code:Digit3"],
        label: "Date format",
        command: Some("home.format-date"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+@", "Mod+Shift+code:Digit2"],
        label: "Time format",
        command: Some("home.format-time"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+!", "Mod+Shift+code:Digit1"],
        label: "Number format",
        command: Some("home.format-number"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+;"],
        label: "Insert the current date",
        command: Some("edit.insert-date"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+:", "Mod+Shift+;"],
        label: "Insert the current time",
        command: Some("edit.insert-time"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+`", "Mod+code:Backquote"],
        label: "Show Formulas",
        command: Some("formulas.show-formulas"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Alt+="],
        label: "AutoSum",
        command: Some("home.autosum"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+ "],
        label: "Select the entire column",
        command: Some("edit.select-column"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Shift+ "],
        label: "Select the entire row",
        command: Some("edit.select-row"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+PageUp"],
        label: "Previous sheet",
        command: Some("sheet.previous"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+PageDown"],
        label: "Next sheet",
        command: Some("sheet.next"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+L"],
        label: "Filter",
        command: Some("data.filter"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+E"],
        label: "Flash Fill",
        command: Some("data.flash-fill"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+T", "Mod+L"],
        label: "Create a table",
        command: Some("insert.table"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Alt+Shift+ArrowRight"],
        label: "Group rows or columns",
        command: Some("data.group"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Alt+Shift+ArrowLeft"],
        label: "Ungroup rows or columns",
        command: Some("data.ungroup"),
        arg: None,
        action: None,
        global: false,
    },
    // Excel's Alt+F1: the default (clustered column) chart of the current region, embedded on this sheet. F11 (a chart on its
    // own chart sheet) is not bound: the editor cannot add a chart sheet, and an embedded chart would not be what F11 does.
    Shortcut {
        keys: &["Alt+F1"],
        label: "Insert an embedded chart",
        command: Some("insert.chart-column"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+K"],
        label: "Insert link",
        command: Some("insert.link"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Shift+F2"],
        label: "New note",
        command: Some("review.new-note"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+F2"],
        label: "New comment",
        command: Some("review.new-comment"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+-"],
        label: "Delete cells",
        command: Some("cells.delete"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift++", "Mod++", "Mod+Shift+="],
        label: "Insert cells",
        command: Some("cells.insert"),
        arg: None,
        action: None,
        global: false,
    },
    // Home > Cells > Format and Borders, on the keys Excel gives them. `code:` keys cover layouts where the shifted
    // digit is another glyph. The browser keeps Ctrl+0 (zoom reset) and Ctrl+9 (last tab) unless the page cancels the key
    // before the engine answers, which the input proxy does for these chords; Ctrl+Shift+P stays a private window in
    // Firefox, which no page can cancel.
    Shortcut {
        keys: &["Mod+9"],
        label: "Hide the selected rows",
        command: Some("format.hide-rows"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+(", "Mod+Shift+code:Digit9"],
        label: "Unhide the hidden rows in the selection",
        command: Some("format.unhide-rows"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+0"],
        label: "Hide the selected columns",
        command: Some("format.hide-columns"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+)", "Mod+Shift+code:Digit0"],
        label: "Unhide the hidden columns in the selection",
        command: Some("format.unhide-columns"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+&", "Mod+Shift+code:Digit7"],
        label: "Outline border",
        command: Some("home.border-outside"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+_", "Mod+Shift+code:Minus"],
        label: "Remove borders",
        command: Some("home.border-none"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+F", "Mod+Shift+P"],
        label: "Format Cells, Font tab",
        command: Some("format.cells-font"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+Shift+U"],
        label: "Expand or collapse the formula bar",
        command: None,
        arg: None,
        action: Some("formula-expand"),
        global: false,
    },
    Shortcut {
        keys: &["F9"],
        label: "Calculate Now",
        command: Some("formulas.calculate-now"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["F4"],
        label: "Repeat the last action, or cycle a reference in a formula",
        command: Some("edit.repeat"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Shift+F3"],
        label: "Insert Function",
        command: Some("formulas.insert-function"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Alt+Shift+F10"],
        label: "Error Checking Menu",
        command: Some("formulas.error-menu"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+F3"],
        label: "Name Manager",
        command: Some("formulas.name-manager"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+["],
        label: "Go To Precedents",
        command: Some("formulas.go-to-precedents"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["Mod+]"],
        label: "Go To Dependents",
        command: Some("formulas.go-to-dependents"),
        arg: None,
        action: None,
        global: false,
    },
    Shortcut {
        keys: &["F6"],
        label: "Move to the next region",
        command: None,
        arg: None,
        action: Some("next-region"),
        global: true,
    },
    Shortcut {
        keys: &["Shift+F6"],
        label: "Move to the previous region",
        command: None,
        arg: None,
        action: Some("previous-region"),
        global: true,
    },
    Shortcut {
        keys: &["F10", "Alt"],
        label: "Show KeyTips",
        command: None,
        arg: None,
        action: Some("keytips"),
        global: true,
    },
    Shortcut {
        keys: &["Shift+F10", "ContextMenu"],
        label: "Open the context menu",
        command: None,
        arg: None,
        action: Some("context-menu"),
        global: false,
    },
    Shortcut {
        keys: &["Mod+/", "F1"],
        label: "Keyboard shortcuts",
        command: None,
        arg: None,
        action: Some("help"),
        global: true,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEventLike<'a> {
    pub key: &'a str,
    pub code: Option<&'a str>,
    pub ctrl_key: bool,
    pub meta_key: bool,
    pub alt_key: bool,
    pub shift_key: bool,
}

struct Parsed {
    mod_key: bool,
    shift: bool,
    alt: bool,
    key: String,
    code: Option<String>,
    tap: bool,
}

fn parse(spec: KeySpec) -> Parsed {
    let parts: Vec<&str> = spec.split('+').collect();
    let mut key = parts.last().unwrap_or(&"").to_string();
    if key.is_empty() && spec.ends_with('+') {
        key = "+".to_string();
    }
    let modifiers: std::collections::HashSet<String> = parts
        .iter()
        .take(parts.len().saturating_sub(1))
        .map(|p| p.to_lowercase())
        .filter(|p| !p.is_empty())
        .collect();
    let code = key
        .strip_prefix("code:")
        .map(|stripped| stripped.to_string());
    Parsed {
        mod_key: modifiers.contains("mod"),
        shift: modifiers.contains("shift"),
        alt: modifiers.contains("alt"),
        key: if code.is_some() {
            String::new()
        } else {
            key.to_lowercase()
        },
        code,
        tap: key == "Alt" && modifiers.is_empty(),
    }
}

#[allow(dead_code)]
const DISPLAY: &[(&str, &str)] = &[
    (" ", "Space"),
    ("escape", "Esc"),
    ("contextmenu", "Menu"),
    ("pageup", "PgUp"),
    ("pagedown", "PgDn"),
];

/// Exact modifier match: Ctrl on a Mac, or Cmd elsewhere, never satisfies `Mod`.
pub fn matches_keys(event: &KeyEventLike<'_>, spec: KeySpec, mac: bool) -> bool {
    let wanted = parse(spec);
    if wanted.tap {
        return false;
    }
    let mod_key = if mac { event.meta_key } else { event.ctrl_key };
    let foreign = if mac { event.ctrl_key } else { event.meta_key };
    if mod_key != wanted.mod_key
        || foreign
        || event.alt_key != wanted.alt
        || event.shift_key != wanted.shift
    {
        return false;
    }
    if let Some(ref code) = wanted.code {
        return event.code == Some(code.as_str());
    }
    event.key.to_lowercase() == wanted.key
}

/// Human-readable key text (`Ctrl+Shift+L`, `Cmd+S` on a Mac). Legends are not translated.
#[allow(dead_code)]
pub fn format_keys(spec: KeySpec, mac: bool) -> String {
    let parsed = parse(spec);
    let key = parsed.code.clone().unwrap_or_else(|| {
        if spec.ends_with('+') {
            "+".to_string()
        } else {
            spec.split('+').next_back().unwrap_or("").to_string()
        }
    });
    let display_key = DISPLAY
        .iter()
        .find(|(k, _)| *k == key.to_lowercase())
        .map(|(_, v)| v.to_string())
        .unwrap_or_else(|| {
            if key.len() == 1 {
                key.to_uppercase()
            } else {
                key.clone()
            }
        });
    let names = [
        if parsed.mod_key {
            if mac {
                "Cmd"
            } else {
                "Ctrl"
            }
        } else {
            ""
        },
        if parsed.alt {
            if mac {
                "Option"
            } else {
                "Alt"
            }
        } else {
            ""
        },
        if parsed.shift { "Shift" } else { "" },
        display_key.as_str(),
    ];
    names
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("+")
}

const fn cmd(keys: &'static [KeySpec], label: &'static str, command: &'static str) -> Shortcut {
    Shortcut {
        keys,
        label,
        command: Some(command),
        arg: None,
        action: None,
        global: false,
    }
}

const fn shell(
    keys: &'static [KeySpec],
    label: &'static str,
    action: ShellAction,
    global: bool,
) -> Shortcut {
    Shortcut {
        keys,
        label,
        command: None,
        arg: None,
        action: Some(action),
        global,
    }
}

/// Word and PowerPoint: the keys both editors share. The xlsx table (Ctrl+1 Format Cells,
/// Ctrl+Shift+L AutoFilter, Ctrl+2..5 as bold/italic/underline/strike) never applies here (#538).
const OFFICE_SHORTCUTS: &[Shortcut] = &[
    Shortcut {
        global: true,
        ..cmd(&["Mod+S"], "Save", "file.save")
    },
    Shortcut {
        global: true,
        ..cmd(&["Mod+O"], "Open", "file.open")
    },
    Shortcut {
        global: true,
        ..cmd(&["Mod+N"], "New", "file.new")
    },
    Shortcut {
        global: true,
        ..cmd(&["Mod+P"], "Print", "file.print")
    },
    cmd(&["Mod+F"], "Find", "home.find"),
    cmd(&["Mod+H"], "Replace", "home.replace"),
    cmd(&["Mod+Z"], "Undo", "edit.undo"),
    cmd(&["Mod+Y", "Mod+Shift+Z"], "Redo", "edit.redo"),
    cmd(&["Mod+B"], "Bold", "home.bold"),
    cmd(&["Mod+I"], "Italic", "home.italic"),
    cmd(&["Mod+U"], "Underline", "home.underline"),
    shell(&["F6"], "Move to the next region", "next-region", true),
    shell(
        &["Shift+F6"],
        "Move to the previous region",
        "previous-region",
        true,
    ),
    shell(&["F10", "Alt"], "Show KeyTips", "keytips", true),
    shell(
        &["Shift+F10", "ContextMenu"],
        "Open the context menu",
        "context-menu",
        false,
    ),
    shell(&["Mod+/", "F1"], "Keyboard shortcuts", "help", true),
];

/// Word paragraph shortcuts; each id is the ribbon command of the same name.
const WORD_SHORTCUTS: &[Shortcut] = &[
    cmd(&["Mod+E"], "Center", "home.align-center"),
    cmd(&["Mod+L"], "Align Left", "home.align-left"),
    cmd(&["Mod+R"], "Align Right", "home.align-right"),
    cmd(&["Mod+J"], "Justify", "home.align-justify"),
    cmd(&["Mod+M"], "Increase Indent", "home.indent"),
    cmd(&["Mod+Shift+M"], "Decrease Indent", "home.outdent"),
    cmd(&["Mod+Alt+M"], "New comment", "review.new-comment"),
    cmd(&["Mod+Shift+L"], "Bullets", "home.bullets"),
    cmd(
        &["Mod+1"],
        "Single line spacing",
        "home.line-spacing-single",
    ),
    cmd(
        &["Mod+2"],
        "Double line spacing",
        "home.line-spacing-double",
    ),
    cmd(&["Mod+5"], "1.5 line spacing", "home.line-spacing-1-5"),
    cmd(&["Mod+Alt+1"], "Heading 1", "home.style-heading-1"),
    cmd(&["Mod+Alt+2"], "Heading 2", "home.style-heading-2"),
    cmd(&["Mod+Alt+3"], "Heading 3", "home.style-heading-3"),
    // Ctrl+Shift+V is the browser's paste without formatting, which is Word's Keep Text Only (lazy/input-proxy.js).
    cmd(
        &["Mod+Alt+C", "Mod+Shift+C"],
        "Copy Formatting",
        "home.format-copy",
    ),
    cmd(&["Mod+Alt+V"], "Paste Formatting", "home.format-paste"),
    cmd(
        &["Mod+Shift+>", "Mod+Shift+.", "Mod+]"],
        "Increase Font Size",
        "home.grow-font",
    ),
    cmd(
        &["Mod+Shift+<", "Mod+Shift+,", "Mod+["],
        "Decrease Font Size",
        "home.shrink-font",
    ),
    cmd(&["Mod+ "], "Clear All Formatting", "home.clear-format"),
    cmd(
        &["Mod+Shift+*", "Mod+Shift+code:Digit8"],
        "Show/Hide \u{b6}",
        "home.marks",
    ),
    // The caret's own chunk (lazy/docx-caret.js) selects: a selection is made over the painted lines.
    cmd(&["Mod+A"], "Select All", "home.select-all"),
    cmd(&["Mod+K"], "Link", "insert.link"),
    cmd(&["Mod+Enter"], "Page Break", "insert.page-break"),
];

/// PowerPoint shortcuts; each id is the ribbon command of the same name.
/// Ctrl+M is New Slide here, not Word's Increase Indent (#527).
/// Ctrl+G is Group here, not Excel's Go To (#713).
const PPTX_SHORTCUTS: &[Shortcut] = &[
    // Before the shared Redo row: with nothing to redo, Ctrl+Y repeats the last action, as F4 does.
    cmd(&["F4", "Mod+Y"], "Repeat, or redo", "edit.repeat"),
    cmd(&["Mod+K"], "Link", "insert.link"),
    cmd(&["Mod+M"], "New Slide", "insert.slide"),
    cmd(&["Mod+D"], "Duplicate", "home.duplicate"),
    cmd(&["Mod+A"], "Select All", "home.select-all"),
    cmd(&["Mod+G"], "Group", "home.group"),
    cmd(&["Mod+Shift+G"], "Ungroup", "home.ungroup"),
    // Opens a draft in the comments pane (lazy/pptx-comments.js); the engine command needs its text.
    cmd(&["Mod+Alt+M"], "New Comment", "review.comment-new"),
    cmd(&["Mod+Shift+C"], "Copy Formatting", "home.format-copy"),
    cmd(&["Mod+Shift+V"], "Paste Formatting", "home.format-paste"),
    cmd(&["Mod+E"], "Center", "home.align-center"),
    cmd(&["Mod+L"], "Align Left", "home.align-left"),
    cmd(&["Mod+R"], "Align Right", "home.align-right"),
    cmd(&["Mod+J"], "Justify", "home.align-justify"),
    // Ctrl+Shift+> arrives as key ">" or, on layouts where Shift+. is another glyph, as key "." with Shift.
    cmd(
        &["Mod+Shift+>", "Mod+Shift+.", "Mod+]"],
        "Increase Font Size",
        "home.grow-font",
    ),
    cmd(
        &["Mod+Shift+<", "Mod+Shift+,", "Mod+["],
        "Decrease Font Size",
        "home.shrink-font",
    ),
];

/// Shortcut tables live for one format: `xlsx` gets the Excel table, `docx` the shared Office
/// keys plus the Word paragraph keys, `pptx` the shared Office keys plus the PowerPoint keys.
pub fn shortcut_tables(format: &str) -> [&'static [Shortcut]; 2] {
    match format {
        "docx" => [OFFICE_SHORTCUTS, WORD_SHORTCUTS],
        "pptx" => [PPTX_SHORTCUTS, OFFICE_SHORTCUTS],
        _ => [SHORTCUTS, &[]],
    }
}

pub fn find_shortcut(
    event: &KeyEventLike<'_>,
    mac: bool,
    format: &str,
) -> Option<&'static Shortcut> {
    shortcut_tables(format)
        .into_iter()
        .flatten()
        .find(|shortcut| {
            shortcut
                .keys
                .iter()
                .any(|spec| matches_keys(event, spec, mac))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_b_matches_bold_non_mac() {
        // Catches: Mod+B must map to home.bold with Ctrl on non-Mac.
        let ev = KeyEventLike {
            key: "b",
            code: Some("KeyB"),
            ctrl_key: true,
            meta_key: false,
            alt_key: false,
            shift_key: false,
        };
        assert!(matches_keys(&ev, "Mod+B", false));
        let s = find_shortcut(&ev, false, "xlsx").expect("shortcut");
        assert_eq!(s.command, Some("home.bold"));
    }

    #[test]
    fn ctrl_on_mac_does_not_match_mod() {
        // Catches: Ctrl+B on Mac must not satisfy Mod+B (foreign modifier).
        let ev = KeyEventLike {
            key: "b",
            code: Some("KeyB"),
            ctrl_key: true,
            meta_key: false,
            alt_key: false,
            shift_key: false,
        };
        assert!(!matches_keys(&ev, "Mod+B", true));
    }

    fn press(key: &'static str, code: &'static str, shift: bool) -> KeyEventLike<'static> {
        KeyEventLike {
            key,
            code: Some(code),
            ctrl_key: true,
            meta_key: false,
            alt_key: false,
            shift_key: shift,
        }
    }

    fn command_for(
        format: &str,
        key: &'static str,
        code: &'static str,
        shift: bool,
    ) -> Option<&'static str> {
        find_shortcut(&press(key, code, shift), false, format).and_then(|s| s.command)
    }

    #[test]
    fn excel_only_keys_are_not_bound_outside_xlsx() {
        // Catches: Ctrl+1 / Ctrl+Shift+L / Ctrl+T dispatching Excel ops (format.cells,
        // data.filter, insert.table) in the Word and PowerPoint editors (#538).
        assert_eq!(
            command_for("xlsx", "1", "Digit1", false),
            Some("format.cells")
        );
        assert_eq!(command_for("xlsx", "L", "KeyL", true), Some("data.filter"));
        for format in ["docx", "pptx"] {
            for (key, code, shift) in [("t", "KeyT", false), ("5", "Digit5", true)] {
                assert_eq!(
                    command_for(format, key, code, shift),
                    None,
                    "{format} {key}"
                );
            }
            let all = shortcut_tables(format).into_iter().flatten();
            for sc in all {
                let id = sc.command.unwrap_or("");
                assert!(
                    ![
                        "format.cells",
                        "data.filter",
                        "insert.table",
                        "formulas.show-formulas"
                    ]
                    .contains(&id),
                    "{format} binds xlsx command {id}"
                );
            }
        }
        assert_eq!(command_for("pptx", "1", "Digit1", false), None);
    }

    #[test]
    fn home_cells_keys_run_their_commands_on_any_layout_and_only_in_excel() {
        // Catches: Ctrl+9 / Ctrl+0 / Ctrl+Shift+& / Ctrl+Shift+_ / Ctrl+Shift+F / Ctrl+Shift+P staying dead, the shifted
        // digit keys missing on layouts where Shift+7 or Shift+9 is not `&` or `(` (the physical key must match), and
        // Word or PowerPoint answering Excel's hide-rows and border keys.
        let table = [
            ("9", "Digit9", false, "format.hide-rows"),
            ("(", "Digit9", true, "format.unhide-rows"),
            ("9", "Digit9", true, "format.unhide-rows"),
            ("0", "Digit0", false, "format.hide-columns"),
            (")", "Digit0", true, "format.unhide-columns"),
            ("&", "Digit7", true, "home.border-outside"),
            ("/", "Digit7", true, "home.border-outside"),
            ("_", "Minus", true, "home.border-none"),
            ("F", "KeyF", true, "format.cells-font"),
            ("P", "KeyP", true, "format.cells-font"),
        ];
        for (key, code, shift, want) in table {
            assert_eq!(command_for("xlsx", key, code, shift), Some(want), "{key}");
            for format in ["docx", "pptx"] {
                assert_ne!(
                    command_for(format, key, code, shift),
                    Some(want),
                    "{format} {key}"
                );
            }
        }
        // Plain Ctrl+F stays Find and Ctrl+P stays Print: only the Shift chords are Format Cells.
        assert_eq!(command_for("xlsx", "f", "KeyF", false), Some("home.find"));
        assert_eq!(command_for("xlsx", "p", "KeyP", false), Some("file.print"));
        assert_eq!(
            command_for("xlsx", "-", "Minus", false),
            Some("cells.delete")
        );
    }

    #[test]
    fn alt_f1_inserts_the_chart_and_does_not_swallow_help_or_f11() {
        // Catches: Alt+F1 opening the shortcut help (F1 matched without its modifiers), Alt+F1 answered in Word or
        // PowerPoint, and F11 bound to an embedded chart (Excel's F11 makes a chart sheet, which the editor cannot).
        let f = |key: &'static str, alt: bool| KeyEventLike {
            key,
            code: Some(key),
            ctrl_key: false,
            meta_key: false,
            alt_key: alt,
            shift_key: false,
        };
        let cmd = |format: &str, ev: &KeyEventLike<'static>| {
            find_shortcut(ev, false, format).and_then(|s| s.command)
        };
        assert_eq!(cmd("xlsx", &f("F1", true)), Some("insert.chart-column"));
        let plain = find_shortcut(&f("F1", false), false, "xlsx").expect("F1");
        assert_eq!(plain.action, Some("help"));
        assert!(find_shortcut(&f("F11", false), false, "xlsx").is_none());
        for format in ["docx", "pptx"] {
            assert_ne!(cmd(format, &f("F1", true)), Some("insert.chart-column"));
        }
    }

    #[test]
    fn pptx_new_slide_and_duplicate_keys() {
        // Catches: Ctrl+M / Ctrl+D doing nothing in the PowerPoint editor because the
        // pptx chrome table only carried the shared Office keys (#527).
        assert_eq!(
            command_for("pptx", "m", "KeyM", false),
            Some("insert.slide")
        );
        assert_eq!(
            command_for("pptx", "d", "KeyD", false),
            Some("home.duplicate")
        );
        // No cross-talk: Word keeps Ctrl+M as indent, Excel keeps Ctrl+D as fill down.
        assert_eq!(command_for("docx", "m", "KeyM", false), Some("home.indent"));
        assert_eq!(
            command_for("xlsx", "d", "KeyD", false),
            Some("home.fill-down")
        );
    }

    #[test]
    fn pptx_link_and_repeat_keys() {
        // Catches: Ctrl+K doing nothing in the PowerPoint editor although it has the Link dialog, and Ctrl+Y only ever
        // redoing there, so it does nothing once the redo list is empty.
        assert_eq!(command_for("pptx", "k", "KeyK", false), Some("insert.link"));
        assert_eq!(command_for("pptx", "y", "KeyY", false), Some("edit.repeat"));
        assert_eq!(command_for("pptx", "Z", "KeyZ", true), Some("edit.redo"));
        assert_eq!(command_for("docx", "y", "KeyY", false), Some("edit.redo"));
    }

    #[test]
    fn pptx_select_all_group_ungroup_keys() {
        // Catches: Ctrl+A / Ctrl+G / Ctrl+Shift+G doing nothing in the PowerPoint editor
        // because the pptx chrome table only carried the shared Office keys (#713).
        assert_eq!(
            command_for("pptx", "a", "KeyA", false),
            Some("home.select-all")
        );
        assert_eq!(command_for("pptx", "g", "KeyG", false), Some("home.group"));
        assert_eq!(command_for("pptx", "G", "KeyG", true), Some("home.ungroup"));
        // No cross-talk: Excel keeps Ctrl+G as Go To and has no Select All key;
        // Word has no Group key, and its Select All is the same command.
        assert_eq!(command_for("xlsx", "g", "KeyG", false), Some("home.go-to"));
        assert_eq!(command_for("xlsx", "a", "KeyA", false), None);
        assert_eq!(command_for("docx", "g", "KeyG", false), None);
        assert_eq!(
            command_for("docx", "a", "KeyA", false),
            Some("home.select-all")
        );
    }

    #[test]
    fn word_paragraph_keys_map_to_ribbon_commands() {
        // Catches: Word paragraph shortcuts (incl. Ctrl+E, #524) missing or mapped to a different command than the ribbon (#538).
        let table = [
            ("e", "KeyE", false, "home.align-center"),
            ("l", "KeyL", false, "home.align-left"),
            ("r", "KeyR", false, "home.align-right"),
            ("j", "KeyJ", false, "home.align-justify"),
            ("m", "KeyM", false, "home.indent"),
            ("M", "KeyM", true, "home.outdent"),
            ("L", "KeyL", true, "home.bullets"),
            ("1", "Digit1", false, "home.line-spacing-single"),
            ("2", "Digit2", false, "home.line-spacing-double"),
            ("5", "Digit5", false, "home.line-spacing-1-5"),
            ("k", "KeyK", false, "insert.link"),
            ("Enter", "Enter", false, "insert.page-break"),
        ];
        for (key, code, shift, want) in table {
            assert_eq!(command_for("docx", key, code, shift), Some(want), "{key}");
        }
        assert_eq!(command_for("docx", "b", "KeyB", false), Some("home.bold"));
        // Ctrl+2 is bold in Excel, double spacing in Word.
        assert_eq!(command_for("xlsx", "2", "Digit2", false), Some("home.bold"));
    }
}
