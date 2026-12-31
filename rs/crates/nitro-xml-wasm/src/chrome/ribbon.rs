// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/xlsx/ribbon/tabs/home.ts and home-groups.ts; changes listed in PROVENANCE.md.

//! Declarative Home ribbon HTML (#53). Galleries render as menu stubs (TODO(#54)).

use super::ribbon_icons::{command_icon, icon_path, menu_icon, ribbon_icon_svg};
use super::EditorChrome;

const RIBBON_SKIN: &str = include_str!("ribbon_skin.css");

const RIBBON_VARS: &str = r#"--xl:#217346;--ink:#444444;--muted:#666666;--line:#e1e1e1;--surface:#ffffff;--chrome:#f5f5f5;--accent-soft:rgb(33 115 70 / 0.12);"#;

/// The palette of the Fill Color and Font Color menus; Format Cells offers the same colours.
pub(crate) const COLOR_SWATCHES: &[(&str, &str)] = &[
    ("FFFFFF", "White"),
    ("000000", "Black"),
    ("FF0000", "Red"),
    ("FF6600", "Orange"),
    ("FFFF00", "Yellow"),
    ("00FF00", "Lime"),
    ("00FFFF", "Cyan"),
    ("0000FF", "Blue"),
    ("FF00FF", "Magenta"),
    ("808080", "Gray"),
    ("F2F2F2", "Light Gray"),
    ("C00000", "Dark Red"),
    ("ED7D31", "Orange2"),
    ("FFC000", "Gold"),
    ("70AD47", "Green"),
    ("00B0F0", "Sky Blue"),
    ("0070C0", "Dark Blue"),
    ("7030A0", "Purple"),
    ("4472C4", "Accent Blue"),
    ("A5A5A5", "Medium Gray"),
];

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

#[derive(Clone, Copy)]
enum ControlKind {
    Button,
    Toggle,
    Split,
    Menu,
    Select,
    Color,
    Stack,
    Separator,
    Gallery,
}

struct Control {
    kind: ControlKind,
    command: Option<&'static str>,
    label: Option<&'static str>,
    menu: &'static [MenuEntry],
}

enum MenuEntry {
    Sep,
    Cmd(&'static str),
}

struct Group {
    label: &'static str,
    controls: &'static [Control],
}

const MENU: &[MenuEntry] = &[];
const CLIPBOARD_PASTE_MENU: &[MenuEntry] = &[
    MenuEntry::Cmd("home.paste"),
    MenuEntry::Cmd("home.paste-values"),
    MenuEntry::Cmd("home.paste-formulas"),
    MenuEntry::Cmd("home.paste-formatting"),
    MenuEntry::Cmd("home.paste-transpose"),
    MenuEntry::Cmd("home.paste-values-number"),
    MenuEntry::Cmd("home.paste-values-source"),
    MenuEntry::Cmd("home.paste-formulas-number"),
    MenuEntry::Cmd("home.paste-no-borders"),
    MenuEntry::Cmd("home.paste-column-widths"),
    MenuEntry::Cmd("home.paste-link"),
    MenuEntry::Sep,
    MenuEntry::Cmd("home.paste-special"),
];
const UNDERLINE_MENU: &[MenuEntry] = &[
    MenuEntry::Cmd("home.underline"),
    MenuEntry::Cmd("home.underline-double"),
];
const MERGE_MENU: &[MenuEntry] = &[
    MenuEntry::Cmd("home.merge-center"),
    MenuEntry::Cmd("home.merge-across"),
    MenuEntry::Cmd("home.merge-cells"),
    MenuEntry::Cmd("home.unmerge"),
];
const BORDERS_MENU: &[MenuEntry] = &[
    MenuEntry::Cmd("home.border-bottom"),
    MenuEntry::Cmd("home.border-top"),
    MenuEntry::Cmd("home.border-left"),
    MenuEntry::Cmd("home.border-right"),
    MenuEntry::Sep,
    MenuEntry::Cmd("home.border-none"),
    MenuEntry::Cmd("home.border-all"),
    MenuEntry::Cmd("home.border-outside"),
    MenuEntry::Cmd("home.border-thick-box"),
    MenuEntry::Sep,
    MenuEntry::Cmd("home.border-bottom-double"),
    MenuEntry::Cmd("home.border-thick-bottom"),
    MenuEntry::Cmd("home.border-top-bottom"),
];
const INSERT_MENU: &[MenuEntry] = &[
    MenuEntry::Cmd("cells.insert"),
    MenuEntry::Cmd("cells.insert-rows"),
    MenuEntry::Cmd("cells.insert-columns"),
    MenuEntry::Cmd("sheet.insert"),
];
const DELETE_MENU: &[MenuEntry] = &[
    MenuEntry::Cmd("cells.delete"),
    MenuEntry::Cmd("cells.delete-rows"),
    MenuEntry::Cmd("cells.delete-columns"),
    MenuEntry::Cmd("sheet.delete"),
];
const FORMAT_MENU: &[MenuEntry] = &[
    MenuEntry::Cmd("format.row-height"),
    MenuEntry::Cmd("format.autofit-rows"),
    MenuEntry::Cmd("format.column-width"),
    MenuEntry::Cmd("format.autofit-columns"),
    MenuEntry::Cmd("format.default-width"),
    MenuEntry::Sep,
    MenuEntry::Cmd("format.hide-rows"),
    MenuEntry::Cmd("format.hide-columns"),
    MenuEntry::Cmd("sheet.hide"),
    MenuEntry::Cmd("format.unhide-rows"),
    MenuEntry::Cmd("format.unhide-columns"),
    MenuEntry::Cmd("sheet.unhide"),
    MenuEntry::Sep,
    MenuEntry::Cmd("sheet.rename"),
    MenuEntry::Cmd("sheet.move-copy"),
    MenuEntry::Cmd("sheet.tab-color"),
    MenuEntry::Sep,
    MenuEntry::Cmd("review.protect-sheet"),
    MenuEntry::Cmd("format.lock-cell"),
    MenuEntry::Cmd("format.cells"),
];
const AUTOSUM_MENU: &[MenuEntry] = &[
    MenuEntry::Cmd("home.autosum"),
    MenuEntry::Cmd("home.autosum-average"),
    MenuEntry::Cmd("home.autosum-count"),
    MenuEntry::Cmd("home.autosum-max"),
    MenuEntry::Cmd("home.autosum-min"),
    MenuEntry::Sep,
    MenuEntry::Cmd("home.autosum-more"),
];
const FILL_MENU: &[MenuEntry] = &[
    MenuEntry::Cmd("home.fill-down"),
    MenuEntry::Cmd("home.fill-right"),
    MenuEntry::Cmd("home.fill-up"),
    MenuEntry::Cmd("home.fill-left"),
    MenuEntry::Sep,
    MenuEntry::Cmd("home.fill-series"),
];
const CLEAR_MENU: &[MenuEntry] = &[
    MenuEntry::Cmd("home.clear-all"),
    MenuEntry::Cmd("home.clear-formats"),
    MenuEntry::Cmd("home.clear-contents"),
    MenuEntry::Cmd("home.clear-comments"),
    MenuEntry::Cmd("home.clear-hyperlinks"),
];
const SORT_FILTER_MENU: &[MenuEntry] = &[
    MenuEntry::Cmd("data.sort-asc"),
    MenuEntry::Cmd("data.sort-desc"),
    MenuEntry::Cmd("data.sort-custom"),
    MenuEntry::Sep,
    MenuEntry::Cmd("data.filter"),
    MenuEntry::Cmd("data.filter-clear"),
    MenuEntry::Cmd("data.filter-reapply"),
];
const FIND_MENU: &[MenuEntry] = &[
    MenuEntry::Cmd("home.find"),
    MenuEntry::Cmd("home.replace"),
    MenuEntry::Cmd("home.go-to"),
    MenuEntry::Cmd("home.go-to-special"),
    MenuEntry::Sep,
    MenuEntry::Cmd("home.select-formulas"),
    MenuEntry::Cmd("home.select-comments"),
    MenuEntry::Cmd("home.select-conditional"),
    MenuEntry::Cmd("home.select-constants"),
    MenuEntry::Cmd("home.select-validation"),
];
const CF_MENU: &[MenuEntry] = &[
    MenuEntry::Cmd("home.cf-quick"),
    MenuEntry::Sep,
    MenuEntry::Cmd("home.cf-data-bar"),
    MenuEntry::Sep,
    MenuEntry::Cmd("home.cf-color-scale"),
    MenuEntry::Sep,
    MenuEntry::Cmd("home.cf-icon-set"),
    MenuEntry::Sep,
    MenuEntry::Cmd("home.cf-new-rule"),
    MenuEntry::Cmd("home.cf-clear-selection"),
    MenuEntry::Cmd("home.cf-clear-sheet"),
    // TODO(#618): Manage Rules dialog — still an unwired stub; menu entry only.
    MenuEntry::Cmd("home.cf-manage"),
];
const STACK_CLIP: &[Control] = &[
    Control {
        kind: ControlKind::Button,
        command: Some("home.cut"),
        label: None,
        menu: MENU,
    },
    Control {
        kind: ControlKind::Button,
        command: Some("home.copy"),
        label: None,
        menu: MENU,
    },
    Control {
        kind: ControlKind::Toggle,
        command: Some("home.format-painter"),
        label: None,
        menu: MENU,
    },
];

const HOME_GROUPS: &[Group] = &[
    Group {
        label: "Clipboard",
        controls: &[
            Control {
                kind: ControlKind::Split,
                command: Some("home.paste"),
                label: None,
                menu: CLIPBOARD_PASTE_MENU,
            },
            Control {
                kind: ControlKind::Stack,
                command: None,
                label: None,
                menu: MENU,
            },
        ],
    },
    Group {
        label: "Font",
        controls: &[
            Control {
                kind: ControlKind::Select,
                command: Some("home.font-name"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Select,
                command: Some("home.font-size"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Button,
                command: Some("home.grow-font"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Button,
                command: Some("home.shrink-font"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Separator,
                command: None,
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Toggle,
                command: Some("home.bold"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Toggle,
                command: Some("home.italic"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Split,
                command: Some("home.underline"),
                label: None,
                menu: UNDERLINE_MENU,
            },
            Control {
                kind: ControlKind::Toggle,
                command: Some("home.strikethrough"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Split,
                command: Some("home.borders"),
                label: None,
                menu: BORDERS_MENU,
            },
            Control {
                kind: ControlKind::Color,
                command: Some("home.fill-color"),
                label: Some("Fill Color"),
                menu: MENU,
            },
            Control {
                kind: ControlKind::Color,
                command: Some("home.font-color"),
                label: Some("Font Color"),
                menu: MENU,
            },
        ],
    },
    Group {
        label: "Alignment",
        controls: &[
            Control {
                kind: ControlKind::Toggle,
                command: Some("home.align-top"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Toggle,
                command: Some("home.align-middle"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Toggle,
                command: Some("home.align-bottom"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Menu,
                command: None,
                label: Some("Orientation"),
                menu: MENU,
            },
            Control {
                kind: ControlKind::Toggle,
                command: Some("home.wrap-text"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Separator,
                command: None,
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Toggle,
                command: Some("home.align-left"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Toggle,
                command: Some("home.align-center"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Toggle,
                command: Some("home.align-right"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Button,
                command: Some("home.indent-decrease"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Button,
                command: Some("home.indent-increase"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Split,
                command: Some("home.merge-center"),
                label: None,
                menu: MERGE_MENU,
            },
        ],
    },
    Group {
        label: "Number",
        controls: &[
            Control {
                kind: ControlKind::Select,
                command: Some("home.number-format"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Split,
                command: Some("home.accounting"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Button,
                command: Some("home.percent"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Button,
                command: Some("home.comma"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Button,
                command: Some("home.decimal-increase"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Button,
                command: Some("home.decimal-decrease"),
                label: None,
                menu: MENU,
            },
        ],
    },
    Group {
        label: "Styles",
        controls: &[
            Control {
                kind: ControlKind::Menu,
                command: None,
                label: Some("Conditional Formatting"),
                menu: CF_MENU,
            },
            Control {
                kind: ControlKind::Gallery,
                command: Some("home.format-as-table"),
                label: None,
                menu: MENU,
            },
            Control {
                kind: ControlKind::Gallery,
                command: Some("home.cell-styles"),
                label: None,
                menu: MENU,
            },
        ],
    },
    Group {
        label: "Cells",
        controls: &[
            Control {
                kind: ControlKind::Split,
                command: Some("cells.insert-split"),
                label: None,
                menu: INSERT_MENU,
            },
            Control {
                kind: ControlKind::Split,
                command: Some("cells.delete-split"),
                label: None,
                menu: DELETE_MENU,
            },
            Control {
                kind: ControlKind::Menu,
                command: None,
                label: Some("Format"),
                menu: FORMAT_MENU,
            },
        ],
    },
    Group {
        label: "Editing",
        controls: &[
            Control {
                kind: ControlKind::Split,
                command: Some("home.autosum"),
                label: None,
                menu: AUTOSUM_MENU,
            },
            Control {
                kind: ControlKind::Menu,
                command: None,
                label: Some("Fill"),
                menu: FILL_MENU,
            },
            Control {
                kind: ControlKind::Menu,
                command: None,
                label: Some("Clear"),
                menu: CLEAR_MENU,
            },
            Control {
                kind: ControlKind::Menu,
                command: None,
                label: Some("Sort & Filter"),
                menu: SORT_FILTER_MENU,
            },
            Control {
                kind: ControlKind::Menu,
                command: None,
                label: Some("Find & Select"),
                menu: FIND_MENU,
            },
        ],
    },
];

fn control_is_large(c: &Control) -> bool {
    match c.kind {
        ControlKind::Split => matches!(
            c.command,
            Some("home.paste") | Some("cells.insert-split") | Some("cells.delete-split")
        ),
        // Upstream: Orientation/Fill/Clear are small; CF/Format/Sort/Find are large.
        ControlKind::Menu => matches!(
            c.label,
            Some("Conditional Formatting")
                | Some("Format")
                | Some("Sort & Filter")
                | Some("Find & Select")
        ),
        // format-as-table / cell-styles galleries are large (upstream default size).
        ControlKind::Gallery => true,
        _ => false,
    }
}

/// Upstream `isSmall`: small buttons/toggles/splits/menus, plus color/select.
fn control_is_small(c: &Control) -> bool {
    match c.kind {
        ControlKind::Button | ControlKind::Toggle | ControlKind::Split | ControlKind::Menu => {
            !control_is_large(c)
        }
        ControlKind::Color | ControlKind::Select => true,
        ControlKind::Separator | ControlKind::Stack | ControlKind::Gallery => false,
    }
}

/// Upstream `layoutSmall`: separators break rows; leading select gets its own row; else columns of 3.
fn layout_small(chrome: &EditorChrome, run: &[&Control], out: &mut String) {
    if run.is_empty() {
        return;
    }
    let has_sep = run.iter().any(|c| matches!(c.kind, ControlKind::Separator));
    let lead_select = matches!(run[0].kind, ControlKind::Select)
        && run.iter().any(|c| !matches!(c.kind, ControlKind::Select));

    if has_sep || lead_select {
        let mut lines: Vec<Vec<&Control>> = vec![Vec::new()];
        if has_sep {
            for c in run {
                if matches!(c.kind, ControlKind::Separator) {
                    lines.push(Vec::new());
                } else {
                    lines.last_mut().unwrap().push(*c);
                }
            }
        } else {
            let lead = run
                .iter()
                .position(|c| !matches!(c.kind, ControlKind::Select))
                .unwrap_or(run.len());
            lines = vec![run[..lead].to_vec(), run[lead..].to_vec()];
        }
        out.push_str("<div class=\"ribbon-stack\">");
        for line in lines.into_iter().filter(|l| !l.is_empty()) {
            out.push_str("<div class=\"ribbon-stack\">");
            for c in line {
                render_control(chrome, c, out);
            }
            out.push_str("</div>");
        }
        out.push_str("</div>");
        return;
    }

    for chunk in run.chunks(3) {
        out.push_str("<div class=\"ribbon-stack\">");
        for c in chunk {
            render_control(chrome, c, out);
        }
        out.push_str("</div>");
    }
}

fn render_group(chrome: &EditorChrome, group: &Group, out: &mut String) {
    out.push_str("<div class=\"ribbon-group\" part=\"ribbon-group\" data-label=\"");
    out.push_str(&esc(group.label));
    out.push_str("\" data-caption=\"");
    out.push_str(&esc(group.label));
    out.push_str("\" role=\"group\" aria-label=\"");
    out.push_str(&esc(group.label));
    out.push_str("\">");
    let mut run: Vec<&Control> = Vec::new();
    for c in group.controls {
        if control_is_small(c) || matches!(c.kind, ControlKind::Separator) {
            run.push(c);
            continue;
        }
        if !run.is_empty() {
            layout_small(chrome, &run, out);
            run.clear();
        }
        render_control(chrome, c, out);
    }
    if !run.is_empty() {
        layout_small(chrome, &run, out);
    }
    // Dialog launchers (upstream Font / Alignment / Number).
    if let Some((id, label)) = group_launcher(group.label) {
        let path = icon_path("launcher").unwrap_or("M14 4v6h6M10 14H4v6");
        out.push_str(&format!(
            "<button type=\"button\" class=\"ribbon-launcher\" data-a=\"cmd\" data-g=\"{}\" aria-label=\"{}\" data-launcher=\"\">{}</button>",
            esc(id),
            esc(label),
            ribbon_icon_svg(path, 10, "launcher"),
        ));
    }
    out.push_str("</div>");
}

/// The dialog launcher a group ends with: `(command, label)`.
fn group_launcher(group: &str) -> Option<(&'static str, &'static str)> {
    match group {
        "Font" => Some(("home.font-settings", "Font Settings")),
        "Alignment" => Some(("home.alignment-settings", "Format Cell Alignment")),
        "Number" => Some(("home.number-settings", "Number Format Settings")),
        _ => None,
    }
}

fn icon_markup(command: &str, label: &str, large: bool) -> String {
    let size = if large { 28 } else { 16 };
    let path = command_icon(command).or_else(|| menu_icon(label));
    path.map(|p| ribbon_icon_svg(p, size, command))
        .unwrap_or_default()
}

fn popup_id(cmd_id: &str) -> String {
    format!("xve-{}", cmd_id.replace('.', "-"))
}

fn caret_button() -> String {
    let p = icon_path("caret").unwrap_or("M7 10l5 5 5-5");
    format!(
        "<button type=\"button\" class=\"ribbon-caret\" aria-label=\"Open menu\" aria-haspopup=\"menu\">{}</button>",
        ribbon_icon_svg(p, 10, "caret"),
    )
}

fn cmd_button(
    chrome: &EditorChrome,
    id: &str,
    pressed: Option<bool>,
    large: bool,
    show_label: bool,
) -> String {
    let label = chrome.commands.label(id).unwrap_or(id);
    // Upstream titles: "Paste (Ctrl+V)" when a shortcut exists.
    let title = chrome
        .commands
        .shortcut_display(id)
        .map(|s| format!(" title=\"{} ({})\"", esc(label), esc(&s)))
        .unwrap_or_else(|| format!(" title=\"{}\"", esc(label)));
    let pressed_attr = match pressed {
        Some(true) => " aria-pressed=\"true\"",
        Some(false) => " aria-pressed=\"false\"",
        None => "",
    };
    let disabled = if chrome.is_enabled(id) {
        ""
    } else {
        " disabled"
    };
    let cls = if large {
        "ribbon-large"
    } else if show_label {
        "ribbon-small ribbon-labelled"
    } else {
        "ribbon-small"
    };
    let mut body = icon_markup(id, label, large);
    if show_label && (large || !icon_markup(id, label, large).is_empty()) {
        body.push_str(&format!("<span>{}</span>", esc(label)));
    } else if show_label {
        body.push_str(&esc(label));
    }
    format!(
        "<button type=\"button\" class=\"{cls}\" data-a=\"cmd\" data-g=\"{id}\" aria-label=\"{lbl}\"{pressed}{title}{disabled}>{body}</button>",
        cls = cls,
        id = esc(id),
        lbl = esc(label),
        pressed = pressed_attr,
        title = title,
        disabled = disabled,
        body = body,
    )
}

fn render_select(chrome: &EditorChrome, id: &str, width: u32) -> String {
    let label = chrome.commands.label(id).unwrap_or(id);
    // Static defaults until selection sync (#53 follow-up). 10 matches poi-45544 A1.
    let value = if id == "home.font-name" {
        "Arial"
    } else if id == "home.font-size" {
        "10"
    } else {
        "General"
    };
    format!(
        r#"<span class="ribbon-combo" style="width:{w}px"><input type="text" data-a="cmd" data-g="{id}" aria-label="{lbl}" value="{val}" />{caret}</span>"#,
        w = width,
        id = esc(id),
        lbl = esc(label),
        val = esc(value),
        caret = caret_button(),
    )
}

fn render_control(chrome: &EditorChrome, c: &Control, out: &mut String) {
    match c.kind {
        ControlKind::Separator => {
            out.push_str("<span class=\"ribbon-separator\" aria-hidden=\"true\"></span>")
        }
        ControlKind::Stack => {
            out.push_str("<div class=\"ribbon-stack\">");
            for sc in STACK_CLIP {
                render_control(chrome, sc, out);
            }
            out.push_str("</div>");
        }
        ControlKind::Button => {
            if let Some(id) = c.command {
                // Home icon buttons are glyph-only (aria-label carries the name), matching upstream.
                let show_label = command_icon(id).is_none();
                out.push_str(&cmd_button(chrome, id, None, false, show_label));
            }
        }
        ControlKind::Color => {
            if let Some(id) = c.command {
                let lbl = c.label.unwrap_or("Color");
                let is_fill = id == "home.fill-color";
                let bar_color = if is_fill {
                    format!("#{}", chrome.last_fill_color)
                } else if chrome.last_font_color == "auto" {
                    "transparent".to_string()
                } else {
                    format!("#{}", chrome.last_font_color)
                };
                let pid = popup_id(id);
                out.push_str("<span class=\"ribbon-split\">");
                out.push_str(&format!(
                    "<button type=\"button\" class=\"ribbon-small ribbon-color\" data-a=\"cmd\" data-g=\"{id}\" aria-label=\"{lbl}\" style=\"--bar:{bar}\">{body}</button>",
                    id = esc(id),
                    lbl = esc(lbl),
                    bar = esc(&bar_color),
                    body = icon_markup(id, lbl, false),
                ));
                out.push_str(&format!(
                    "<button type=\"button\" class=\"ribbon-caret\" aria-label=\"{lbl} options\" aria-haspopup=\"menu\" popovertarget=\"{pid}\">{icon}</button>",
                    lbl = esc(lbl),
                    pid = esc(&pid),
                    icon = ribbon_icon_svg(icon_path("caret").unwrap_or("M7 10l5 5 5-5"), 10, "caret"),
                ));
                out.push_str("</span>");
                let palette_op = if is_fill { "fill-color" } else { "font-color" };
                out.push_str(&format!(
                    "<div id=\"{pid}\" popover class=\"rb-palette\">",
                    pid = esc(&pid)
                ));
                out.push_str("<div class=\"rb-palette-swatches\">");
                for (hex, name) in COLOR_SWATCHES {
                    out.push_str(&format!(
                        "<button type=\"button\" class=\"rb-swatch\" style=\"background:#{hex}\" aria-label=\"{name}\" data-a=\"{op}\" data-g=\"{hex}\" title=\"{name}\"></button>",
                        hex = hex,
                        name = esc(name),
                        op = palette_op,
                    ));
                }
                out.push_str("</div>");
                if is_fill {
                    out.push_str("<button type=\"button\" class=\"rb-palette-special\" data-a=\"fill-color\" data-g=\"none\" aria-label=\"No Fill\">No Fill</button>");
                } else {
                    out.push_str("<button type=\"button\" class=\"rb-palette-special\" data-a=\"font-color\" data-g=\"auto\" aria-label=\"Automatic\">Automatic</button>");
                }
                out.push_str("</div>");
            }
        }
        ControlKind::Select => {
            if let Some(id) = c.command {
                let w = if id == "home.font-name" {
                    130
                } else if id == "home.font-size" {
                    52
                } else {
                    96
                };
                out.push_str(&render_select(chrome, id, w));
            }
        }
        ControlKind::Toggle => {
            if let Some(id) = c.command {
                let pressed = Some(chrome.is_checked(id));
                out.push_str(&cmd_button(chrome, id, pressed, false, false));
            }
        }
        ControlKind::Split => {
            if let Some(id) = c.command {
                let large = control_is_large(c);
                let split_cls = if large {
                    "ribbon-split ribbon-split-large"
                } else {
                    "ribbon-split"
                };
                out.push_str(&format!("<div class=\"{}\">", split_cls));
                // Only toggles carry aria-pressed; split mains (Paste/Borders/…) omit it,
                // except Underline, whose main button is a plain on/off toggle.
                let pressed = (id == "home.underline").then(|| chrome.is_checked(id));
                out.push_str(&cmd_button(chrome, id, pressed, large, false));
                let label = chrome.commands.label(id).unwrap_or(id);
                let caret_path = icon_path("caret").unwrap_or("M7 10l5 5 5-5");
                let pid = popup_id(id);
                let pt = if !c.menu.is_empty() {
                    format!(" popovertarget=\"{}\"", esc(&pid))
                } else {
                    String::new()
                };
                if large {
                    out.push_str(&format!(
                        "<button type=\"button\" class=\"ribbon-caret\" aria-label=\"{lbl} options\" title=\"{lbl} options\" aria-haspopup=\"true\"{pt}><span class=\"ribbon-caption\">{lbl}</span>{icon}</button>",
                        lbl = esc(label),
                        icon = ribbon_icon_svg(caret_path, 12, "caret"),
                        pt = pt,
                    ));
                } else {
                    out.push_str(&format!(
                        "<button type=\"button\" class=\"ribbon-caret\" aria-label=\"{lbl} options\" title=\"{lbl} options\" aria-haspopup=\"true\"{pt}>{icon}</button>",
                        lbl = esc(label),
                        icon = ribbon_icon_svg(caret_path, 10, "caret"),
                        pt = pt,
                    ));
                }
                out.push_str("</div>");
                if !c.menu.is_empty() {
                    out.push_str(&format!(
                        "<div id=\"{}\" popover class=\"rb-popup-menu\">",
                        esc(&pid)
                    ));
                    for entry in c.menu {
                        render_menu_entry(chrome, entry, out);
                    }
                    out.push_str("</div>");
                }
            }
        }
        ControlKind::Menu | ControlKind::Gallery => {
            let lbl = c
                .label
                .or(c.command.and_then(|id| chrome.commands.label(id)))
                .unwrap_or("Menu");
            let large = control_is_large(c);
            // Upstream `renderMenu`: ribbon-menu-button + trailing caret (12px).
            let cls = if large {
                "ribbon-large ribbon-menu-button"
            } else {
                "ribbon-small ribbon-labelled ribbon-menu-button"
            };
            let cmd_attr = c
                .command
                .map(|id| format!(" data-g=\"{}\"", esc(id)))
                .unwrap_or_default();
            let icon = menu_icon(lbl)
                .or_else(|| c.command.and_then(command_icon))
                .map(|p| ribbon_icon_svg(p, if large { 28 } else { 16 }, lbl))
                .unwrap_or_default();
            let caret = ribbon_icon_svg(icon_path("caret").unwrap_or("M7 10l5 5 5-5"), 12, "caret");
            out.push_str(&format!(
                "<button type=\"button\" class=\"{cls}\" data-a=\"cmd\"{cmd} aria-label=\"{lbl}\" aria-haspopup=\"true\" aria-expanded=\"false\">{icon}<span>{text}</span>{caret}</button>",
                cls = cls,
                cmd = cmd_attr,
                lbl = esc(lbl),
                icon = icon,
                text = esc(lbl),
                caret = caret,
            ));
            if !c.menu.is_empty() {
                out.push_str("<span class=\"rb-menu-stub\" hidden>");
                for entry in c.menu {
                    render_menu_entry(chrome, entry, out);
                }
                out.push_str("</span>");
            }
        }
    }
}

fn render_menu_entry(chrome: &EditorChrome, entry: &MenuEntry, out: &mut String) {
    match entry {
        MenuEntry::Sep => out.push_str("<span class=\"rb-menu-sep\"></span>"),
        MenuEntry::Cmd(id) => {
            let label = chrome.commands.label(id).unwrap_or(id);
            out.push_str(&format!(
                "<button type=\"button\" data-a=\"cmd\" data-g=\"{}\" aria-label=\"{}\"{}>{}</button>",
                esc(id),
                esc(label),
                match (*id == LOCK_CELL, chrome.is_checked(id)) {
                    (false, _) => "",
                    (true, true) => " aria-pressed=\"true\"",
                    (true, false) => " aria-pressed=\"false\"",
                },
                esc(label),
            ));
        }
    }
}

/// Home tab ribbon fragment, or empty when hidden.
pub fn ribbon_html(chrome: &EditorChrome) -> String {
    if chrome.read_only() || !chrome.loaded() {
        return String::new();
    }
    let mut groups = String::new();
    for g in HOME_GROUPS {
        render_group(chrome, g, &mut groups);
    }
    let tab = esc(chrome.active_tab());
    format!(
        r##"<div class="xve-ribbon rb" part="ribbon" role="toolbar" aria-label="Ribbon" style="{vars}"><style>.xve-ribbon{{{vars}}}{skin}.rb-menu-stub{{display:none!important}}</style><div role="tablist" part="ribbon-tabs" aria-label="Ribbon tabs"><button type="button" role="tab" aria-selected="true" aria-label="Home" data-tab="{tab}">Home</button></div><div class="ribbon-panel" part="ribbon-panel" id="xve-panel-{tab}" data-tab="{tab}" data-ribbon-tab="{tab}" data-label="Home">{groups}</div></div>"##,
        vars = RIBBON_VARS,
        skin = RIBBON_SKIN,
        tab = tab,
        groups = groups,
    )
}

/// The one menu entry that is on or off (Home > Format): checked while the active cell is locked.
const LOCK_CELL: &str = "format.lock-cell";

/// Command-state flags for [`ribbon_state_html`].
const ST_ENABLED: u8 = 1;
const ST_PRESSED: u8 = 2;
/// The rendered control carries an `aria-pressed` attribute (a toggle, or a mode radio).
const ST_PRESSABLE: u8 = 4;

fn push_state(id: &'static str, flags: u8, out: &mut Vec<(&'static str, u8)>) {
    // `querySelector` finds the first control for an id, so the first one decides.
    if !out.iter().any(|(seen, _)| *seen == id) {
        out.push((id, flags));
    }
}

fn collect_state(chrome: &EditorChrome, c: &Control, out: &mut Vec<(&'static str, u8)>) {
    let enabled = |id: &str| if chrome.is_enabled(id) { ST_ENABLED } else { 0 };
    let toggle = |id: &str| ST_PRESSABLE | if chrome.is_checked(id) { ST_PRESSED } else { 0 };
    match c.kind {
        ControlKind::Separator => {}
        ControlKind::Stack => {
            for sc in STACK_CLIP {
                collect_state(chrome, sc, out);
            }
        }
        ControlKind::Button => {
            if let Some(id) = c.command {
                push_state(id, enabled(id), out);
            }
        }
        // Colour and select controls render without a `disabled` attribute.
        ControlKind::Color | ControlKind::Select => {
            if let Some(id) = c.command {
                push_state(id, ST_ENABLED, out);
            }
        }
        ControlKind::Toggle => {
            if let Some(id) = c.command {
                push_state(id, enabled(id) | toggle(id), out);
            }
        }
        ControlKind::Split => {
            if let Some(id) = c.command {
                let pressed = if id == "home.underline" {
                    toggle(id)
                } else {
                    0
                };
                push_state(id, enabled(id) | pressed, out);
            }
        }
        ControlKind::Menu | ControlKind::Gallery => {
            if let Some(id) = c.command {
                push_state(id, ST_ENABLED, out);
            }
        }
    }
    if matches!(
        c.kind,
        ControlKind::Split | ControlKind::Menu | ControlKind::Gallery
    ) {
        for entry in c.menu {
            if let MenuEntry::Cmd(id) = entry {
                let pressed = if *id == LOCK_CELL { toggle(id) } else { 0 };
                push_state(id, ST_ENABLED | pressed, out);
            }
        }
    }
}

/// What the Office frame and the embedded toolbar read from the Home ribbon, without the ribbon's markup:
/// one hidden element whose `data-cs` lists `id:flags` per command (1 enabled, 2 pressed, 4 has `aria-pressed`),
/// first control per id, as `querySelector` would find it. Empty when the ribbon itself is empty.
pub fn ribbon_state_html(chrome: &EditorChrome) -> String {
    if chrome.read_only() || !chrome.loaded() {
        return String::new();
    }
    let mut entries = Vec::new();
    for g in HOME_GROUPS {
        for c in g.controls {
            collect_state(chrome, c, &mut entries);
        }
        if let Some((id, _)) = group_launcher(g.label) {
            push_state(id, ST_ENABLED, &mut entries);
        }
    }
    let list: Vec<String> = entries
        .iter()
        .map(|(id, flags)| format!("{id}:{flags}"))
        .collect();
    // The colour menus read the workbook's theme colours from here (`data-ptheme`, as the pptx strip does).
    let theme = if chrome.picker_theme.is_empty() {
        String::new()
    } else {
        format!(" data-ptheme=\"{}\"", esc(&chrome.picker_theme))
    };
    // The Font and Font Size boxes read the active cell's face and size from here (`data-pfont` / `data-psize`).
    let (face, size) = chrome.cell_font();
    format!(
        "<i class=\"nx-cs\" hidden data-cs=\"{}\" data-nf=\"{}\" data-pfont=\"{}\" data-psize=\"{}\"{theme}></i>",
        esc(&list.join(" ")),
        esc(chrome.number_format()),
        esc(face),
        esc(size)
    )
}

#[cfg(test)]
pub(super) fn all_ribbon_command_ids() -> Vec<&'static str> {
    let mut ids = Vec::new();
    for g in HOME_GROUPS {
        for c in g.controls {
            if matches!(c.kind, ControlKind::Stack) {
                for sc in STACK_CLIP {
                    if let Some(id) = sc.command {
                        ids.push(id);
                    }
                }
            } else if !matches!(c.kind, ControlKind::Select) {
                if let Some(id) = c.command {
                    ids.push(id);
                }
            }
            for entry in c.menu {
                if let MenuEntry::Cmd(id) = entry {
                    ids.push(id);
                }
            }
        }
    }
    ids.extend_from_slice(&[
        "home.font-settings",
        "home.alignment-settings",
        "home.number-settings",
    ]);
    ids
}

#[cfg(test)]
pub(super) fn all_ribbon_menu_labels() -> Vec<&'static str> {
    let mut labels = Vec::new();
    for g in HOME_GROUPS {
        for c in g.controls {
            if matches!(c.kind, ControlKind::Menu) {
                if let Some(lbl) = c.label {
                    labels.push(lbl);
                }
            }
        }
    }
    labels
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chrome::EditorChrome;

    #[test]
    fn ribbon_visible_when_loaded_editable() {
        // Catches: edit-mode chrome must expose Home ribbon controls + a11y toolbar/tablist.
        let mut chrome = EditorChrome::new();
        chrome.load();
        chrome.set_read_only(false);
        let html = ribbon_html(&chrome);
        assert!(html.contains("ribbon-panel"));
        assert!(html.contains("data-g=\"home.bold\""));
        assert!(html.contains("role=\"toolbar\""));
        assert!(html.contains("aria-label=\"Ribbon\""));
        assert!(html.contains("role=\"tablist\""));
        // Catches: Font/Alignment must use layoutSmall stacks (else edit-chrome ~3.5% drift).
        assert!(html.contains("class=\"ribbon-stack\""));
        assert!(html.contains("data-label=\"Font\""));
        // Catches: Excel default bottom valign must press Bottom Align on open.
        assert!(html.contains(
            "data-g=\"home.align-bottom\" aria-label=\"Bottom Align\" aria-pressed=\"true\""
        ));
    }

    #[test]
    fn state_strip_matches_rendered_ribbon() {
        // Catches: the frame's command-state strip drifting from the ribbon it replaces (a command shown
        // enabled or pressed in the Office frame that the engine reports otherwise).
        let mut chrome = EditorChrome::new();
        chrome.load();
        chrome.set_read_only(false);
        let html = ribbon_html(&chrome);
        let strip = ribbon_state_html(&chrome);
        let data = strip
            .split("data-cs=\"")
            .nth(1)
            .and_then(|r| r.split('"').next())
            .expect("strip carries data-cs");
        let mut seen = std::collections::HashSet::new();
        let mut at = 0;
        while let Some(i) = html[at..].find("data-a=\"cmd\"") {
            let i = at + i;
            at = i + 1;
            let start = html[..i].rfind('<').unwrap();
            let end = i + html[i..].find('>').unwrap();
            let tag = &html[start..end];
            let Some(g) = tag
                .split("data-g=\"")
                .nth(1)
                .and_then(|r| r.split('"').next())
            else {
                continue;
            };
            if !seen.insert(g.to_owned()) {
                continue;
            }
            let mut want = if tag.contains(" disabled") {
                0
            } else {
                ST_ENABLED
            };
            if tag.contains("aria-pressed=\"") {
                want |= ST_PRESSABLE;
            }
            if tag.contains("aria-pressed=\"true\"") {
                want |= ST_PRESSED;
            }
            let entry = data
                .split(' ')
                .find(|e| e.rsplit_once(':').is_some_and(|(id, _)| id == g))
                .unwrap_or_else(|| panic!("{g} missing from the state strip"));
            assert_eq!(entry, format!("{g}:{want}"), "state of {g}");
        }
        assert!(seen.len() > 40);
        assert_eq!(data.split(' ').count(), seen.len());
    }

    #[test]
    fn ribbon_hidden_in_readonly() {
        // Catches: readonly viewers must not leak editor ribbon HTML (negative control).
        let mut chrome = EditorChrome::new();
        chrome.load();
        chrome.set_read_only(true);
        assert!(ribbon_html(&chrome).is_empty());
    }

    #[test]
    fn formula_bar_cleared_when_readonly() {
        // Catches: readonly chrome must not keep formula-bar HTML after leaving edit mode.
        let mut chrome = EditorChrome::new();
        chrome.load();
        chrome.set_read_only(false);
        chrome.set_formula_html("<div class=\"xfb\"></div>".into());
        assert!(chrome.formula_html().contains("xfb"));
        chrome.set_read_only(true);
        assert!(
            chrome.formula_html().is_empty(),
            "readonly must drop the formula bar"
        );
        chrome.set_formula_html("<div class=\"xfb\"></div>".into());
        assert!(chrome.formula_html().is_empty());
    }
}
