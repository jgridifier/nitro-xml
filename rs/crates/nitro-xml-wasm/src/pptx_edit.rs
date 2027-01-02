// SPDX-License-Identifier: MIT
//! Wasm glue for the pptx editor session: open, chrome commands, headless edits, save.

use nitro_xml_pptx::edit::host::PptxHost;
use nitro_xml_pptx::editor::PptxEditor;
use nitro_xml_pptx::render::{FitText, Refit};
use nitro_xml_pptx::save_pptx;
use serde_json::Value;

use crate::office_edit::{
    command_ribbon_pressed, edit_plain, esc, is_text_key, OfficeEffect, RibbonItem, PRESSABLE,
};
use crate::pptx::PptxState;

/// 0.1in in slide px: how far each paste of the same clip moves, like PowerPoint.
const PASTE_STEP_PX: f64 = 9.6;

/// Text formatting commands: a table cell's text is flat in the model, so they are refused on a selected table.
const TABLE_TEXT_COMMANDS: &[&str] = &[
    "home.bold",
    "home.italic",
    "home.underline",
    "home.strikethrough",
    "home.double-strike",
    "home.small-caps",
    "home.caps",
    "home.align-left",
    "home.align-center",
    "home.align-right",
    "home.align-justify",
    "home.bullets",
    "home.numbering",
    "home.font-size",
    "home.grow-font",
    "home.shrink-font",
    "home.font-color",
    "home.font-name",
    "home.indent",
    "home.outdent",
    "home.line-spacing",
    "home.subscript",
    "home.superscript",
    "home.highlight",
    "home.char-spacing",
    "home.change-case",
    "home.clear-format",
    "insert.link",
];

/// A table, one of its cells, and a range of the cell's text.
type CellText<'a> = (
    &'a nitro_xml_pptx::edit::host::EditableElement,
    &'a nitro_xml_pptx::edit::table::TableCellModel,
    (usize, usize),
);

/// What Space Before and Space After add, as in Word.
const PARAGRAPH_SPACE_PT: f64 = 12.0;

/// The last coalescible pptx edit, mirroring the docx `Typing` tracker: consecutive
/// typing / deleting in one shape folds into a single undo step (#527). A plain-text paste is
/// its own step: the `pptx-paste` op runs one `pasteText` command, which ends any typing run.
pub(crate) struct PptxTyping {
    kind: &'static str,
    shape_id: String,
    offset: usize,
    done_len: usize,
}

/// The shapes with text before an edit, and whether it was a text edit.
type FitBefore = (Vec<FitText>, bool);

/// The caret before and after one table cell edit, and the undo-list length once the edit was in it.
/// Undo puts the caret back where it was before the edit (the cell and the offset), Redo where it went.
pub(crate) struct CellMark {
    done_len: usize,
    before: crate::pptx::PptxTextCaret,
    after: crate::pptx::PptxTextCaret,
}

/// A table cell as the caret and the text edits name it: `<table element id>#<row>,<column>`.
pub(crate) fn cell_id(table: &str, row: usize, col: usize) -> String {
    format!("{table}#{row},{col}")
}

/// The table id, row and column of a cell id; `None` for the id of a shape.
pub(crate) fn split_cell_id(id: &str) -> Option<(&str, usize, usize)> {
    let (table, at) = id.rsplit_once('#')?;
    let (row, col) = at.split_once(',')?;
    Some((table, row.parse().ok()?, col.parse().ok()?))
}

/// Refusal codes of table cell edits (`code: message` in the error text).
const CELL_REFUSAL_CODES: &[&str] = &[
    "table_cell_merged",
    "table_cell_rich",
    "table_cell_range",
    "table_cell_format",
    "table_row_range",
    "table_not_table",
    "table_merge_single",
    "table_merge_shape",
    "table_merge_partial",
    "table_split_size",
    "table_split_unsupported",
];

/// A table cell refusal (possibly wrapped by the history's `rolled back ...: `) as `(code, message)`.
/// It is an answer, not a failure: it travels in the result (`pe`) so the viewer can say why.
pub(crate) fn cell_refusal(e: &str) -> Option<(String, String)> {
    CELL_REFUSAL_CODES.iter().find_map(|code| {
        let at = e.find(&format!("{code}: "))?;
        Some(((*code).to_owned(), e[at + code.len() + 2..].to_owned()))
    })
}

/// Where the caret or selection a Format Painter command acts on is, inside one shape's (or table cell's) text.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PainterPlace {
    /// `(from, to)` code points as the loader sent them; collapsed for a caret.
    sel: (usize, usize),
    /// The word under a collapsed caret.
    word: Option<(usize, usize)>,
    /// `(row, column)` of the table cell the text is in.
    cell: Option<(u32, u32)>,
}

/// `tablelayout.split=<columns>x<rows>` (the Split Cells dialog's answer) as the command and its arguments. A size that
/// is not two whole numbers goes to the engine as it was, which refuses it.
fn split_args(id: &str) -> Option<(&'static str, Value)> {
    let size = id.strip_prefix("tablelayout.split=")?;
    let number = |n: Option<&str>| n.and_then(|n| n.trim().parse::<u64>().ok());
    let mut parts = size.split('x');
    let (cols, rows) = (number(parts.next()), number(parts.next()));
    let extra = parts.next().is_some();
    Some((
        "tablelayout.split",
        serde_json::json!({
            "cols": if extra { None } else { cols },
            "rows": if extra { None } else { rows },
        }),
    ))
}

/// `home.font-color=<v>`, `home.shape-fill=<v>`, `home.shape-outline=<v>` and `home.shape-dash=<preset>` carry their
/// choice in the id. `<v>` is `none`, `scheme:<name>[:<lumMod>[:<lumOff>]]`, `weight:<points>`, `dash:<preset>` or a
/// hex colour. Anything unparseable goes to the engine as the argument it was, so the engine refuses it.
fn colour_args(id: &str) -> Option<(&'static str, Value)> {
    use serde_json::json;
    let (base, value) = id.split_once('=')?;
    let base = [
        "home.font-color",
        "home.highlight",
        "home.shape-fill",
        "home.shape-outline",
        "home.shape-dash",
        "tabledesign.shading",
        "format.text-outline",
    ]
    .into_iter()
    .find(|b| *b == base)?;
    let num = |s: &str| -> Value {
        let s = s.trim();
        s.parse::<u64>().map(Value::from).unwrap_or_else(|_| {
            s.parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
                .map_or_else(|| json!(s), Value::Number)
        })
    };
    let args = if base == "home.shape-dash" {
        json!({ "dash": value })
    } else if value == "none" {
        json!({ "none": true })
    } else if let Some(rest) = value.strip_prefix("scheme:") {
        let mut parts = rest.split(':');
        let mut args = json!({ "scheme": parts.next().unwrap_or_default() });
        for key in ["lumMod", "lumOff"] {
            if let Some(v) = parts.next() {
                args[key] = num(v);
            }
        }
        if parts.next().is_some() {
            args["lumExtra"] = json!(true);
        }
        args
    } else if let Some(w) = value.strip_prefix("weight:") {
        json!({ "weight": num(w) })
    } else if let Some(d) = value.strip_prefix("dash:") {
        json!({ "dash": d })
    } else if let Some(spec) = value.strip_prefix("arrows:") {
        // `arrows:head.type=triangle+tail.type=none`: each `<end>.<field>=<value>` joined by `+`. A piece that does not
        // read this way is sent on as a field the engine does not know, so it is refused there.
        let mut ends = serde_json::Map::new();
        for piece in spec.split('+') {
            let (end, field, val) = piece
                .split_once('=')
                .and_then(|(path, val)| path.split_once('.').map(|(e, f)| (e, f, val)))
                .unwrap_or((piece, "", ""));
            ends.entry(end.to_owned())
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .expect("an object")
                .insert(field.to_owned(), json!(val));
        }
        json!({ "arrows": ends })
    } else {
        json!({ "color": value })
    };
    Some((base, args))
}

/// `home.char-spacing=<points>` (Character Spacing: -3, -1.5, 0, 3, 6 or a typed value) and `home.change-case=<mode>`
/// (`sentence`, `lower`, `upper`, `each-word`, `toggle`). A spacing that is no number goes to the engine as the text it
/// is, which refuses it, like the mode it does not know.
fn char_format_args(id: &str) -> Option<(&'static str, Value)> {
    if let Some(value) = id.strip_prefix("home.char-spacing=") {
        let points = match value
            .trim()
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
        {
            Some(n) => Value::Number(n),
            None => Value::from(value),
        };
        return Some(("home.char-spacing", serde_json::json!({ "points": points })));
    }
    let mode = id.strip_prefix("home.change-case=")?;
    Some(("home.change-case", serde_json::json!({ "mode": mode })))
}

/// `insert.slide=<v>` and `home.layout=<v>` name a layout: a whole number is its index in the deck's layout list, anything
/// else (including nothing) is a name. The engine resolves it and refuses what it cannot.
fn layout_args(id: &str) -> Option<(&'static str, Value)> {
    let (base, value) = id.split_once('=')?;
    let base = ["insert.slide", "home.layout"]
        .into_iter()
        .find(|b| *b == base)?;
    let layout = match value.parse::<u64>() {
        Ok(i) if value.bytes().all(|b| b.is_ascii_digit()) => Value::from(i),
        _ => Value::from(value),
    };
    Some((base, serde_json::json!({ "layout": layout })))
}

/// `home.line-spacing=<v>`: the Line Spacing menu's pick, `v` lines (1.5 is one and a half). A value that is no number
/// goes to the engine as the text it is, which refuses it.
fn line_spacing_args(id: &str) -> Option<(&'static str, Value)> {
    let value = id.strip_prefix("home.line-spacing=")?;
    let spacing = match value
        .trim()
        .parse::<f64>()
        .ok()
        .and_then(serde_json::Number::from_f64)
    {
        Some(n) => Value::Number(n),
        None => Value::from(value),
    };
    Some((
        "home.line-spacing",
        serde_json::json!({ "spacing": spacing }),
    ))
}

/// `format.height=<text>`, `format.width=<text>`, `format.rotation=<text>`: the Shape Format size boxes carry what was
/// typed in the id (`2 in`, `5 cm`, `45`), and `format.height-step=<inches>` / `format.width-step=<inches>` a signed step.
/// The engine reads and refuses the text; nothing is guessed here. The text box menus (#1423) carry their pick the same
/// way: `home.align-text=middle`, `home.text-direction=rotate-90`, `format.autofit=shrink-text`, `format.wrap-text=off`,
/// `format.text-margins=narrow`. Picture Format (#1424): `picture.crop-aspect=16:9`, `format.alt-text=<text>`. The list
/// galleries (#1425): `home.bullets=check`, `home.numbering=alphaLcParenR`.
fn format_args(id: &str) -> Option<(&'static str, Value)> {
    let (base, value) = id.split_once('=')?;
    let base = [
        "format.height",
        "format.width",
        "format.height-step",
        "format.width-step",
        "format.rotation",
        "format.position",
        "format.line-transparency",
        "home.align-text",
        "home.text-direction",
        "format.autofit",
        "format.wrap-text",
        "format.text-margins",
        "home.columns",
        "picture.crop",
        "picture.crop-aspect",
        "picture.corrections",
        "picture.color",
        "picture.transparency",
        "format.alt-text",
        "home.bullets",
        "home.numbering",
        "tabledesign.style",
        "format.change-shape",
        "transitions.effect",
        "transitions.options",
        "transitions.duration",
        "transitions.on-click",
        "transitions.after",
        "animations.effect",
        "animations.add",
        "animations.options",
        "animations.start",
        "animations.duration",
        "animations.delay",
        "animations.move-earlier",
        "animations.move-later",
        "animations.remove",
        "animations.reorder",
        "insert.equation",
        "equation.edit",
        "insert.smartart",
        "smartart.text",
        "smartart.layout",
        "home.section-add",
        "home.section-rename",
        "tabledesign.header-row",
        "tabledesign.total-row",
        "tabledesign.banded-rows",
        "tabledesign.first-column",
        "tabledesign.last-column",
        "tabledesign.banded-columns",
        "tabledesign.borders",
        "tablelayout.height",
        "tablelayout.width",
        "tablelayout.margins",
        "format.shadow",
        "format.transparency",
        "format.shape-style",
        "format.gradient",
        "format.text-shadow",
        "format.wordart-style",
        "insert.wordart",
        "insert.link",
        "home.shape-visibility",
        "home.shape-rename",
        "slideshow.setup",
        "slideshow.use-timings",
    ]
    .into_iter()
    .find(|b| *b == base)?;
    // A dialog's answer is a JSON object (the Bullets and Numbering dialog: `{"value":"filled-square","size":120}`);
    // anything else is the picked value.
    match serde_json::from_str::<Value>(value) {
        Ok(v @ Value::Object(_)) => Some((base, v)),
        _ => Some((base, serde_json::json!({ "value": value }))),
    }
}

/// `home.paragraph=<key>:<points>;...` from the Paragraph dialog (#1426): `before`, `after`, `exact` (line spacing in
/// points), `multiple` (line spacing as a multiple), `indent` (before text) and `first` (negative hangs). Text that is
/// not a number goes to the engine as text, which refuses it.
fn paragraph_args(id: &str) -> Option<(&'static str, Value)> {
    let value = id.strip_prefix("home.paragraph=")?;
    let mut args = serde_json::Map::new();
    for part in value.split(';').filter(|p| !p.trim().is_empty()) {
        let (key, v) = part.split_once(':').unwrap_or((part, ""));
        let key = match key.trim() {
            "before" => "spaceBefore",
            "after" => "spaceAfter",
            "exact" => "lineExact",
            "multiple" => "lineMultiple",
            "indent" => "indentBefore",
            "first" => "firstLine",
            other => {
                args.insert(other.to_owned(), Value::from(v.trim()));
                continue;
            }
        };
        let v = v.trim();
        let n = v
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map_or_else(|| Value::from(v), Value::Number);
        args.insert(key.to_owned(), n);
    }
    Some(("home.paragraph", Value::Object(args)))
}

/// `<id>=<json object>` from a dialog: the object is the command's args. The Header & Footer dialog (#1428) sends
/// `insert.header-footer` (`date`, `dateText`, `footer`, `slideNumber`, `applyTo`, `notOnTitle`); Format Background
/// (#1429) sends `design.background` (`color`, `gradient`, `data`, `reset`, `hideGraphics`, `applyTo`); Shape Fill >
/// Picture sends `format.picture-fill` (`data`); Slide Size (#1429) sends
/// `design.slide-size` (`size` or `width`/`height`/`unit`, `scale`); Themes sends `design.theme` (`theme`); Variants sends `design.colors` /
/// `design.fonts` (`scheme`, or custom `colors` / `heading` + `body`). Text that is not an object goes to
/// the engine as `value`, which refuses it.
fn header_footer_args(id: &str) -> Option<(&'static str, Value)> {
    let (base, value) = id.split_once('=')?;
    let base = [
        "insert.header-footer",
        "design.background",
        "format.picture-fill",
        "design.slide-size",
        "design.theme",
        "design.colors",
        "design.fonts",
        "insert.chart",
        "chart.edit-data",
        "chart.type",
        "chart.legend",
        "chart.labels",
        "chart.gridlines",
        "chart.titles",
        "transitions.set",
        "review.comment-new",
        "review.comment-reply",
        "review.comment-edit",
        "review.comment-resolve",
        "review.comment-delete",
    ]
    .into_iter()
    .find(|b| *b == base)?;
    let mut args = match serde_json::from_str::<Value>(value) {
        Ok(v @ Value::Object(_)) => v,
        _ => serde_json::json!({ "value": value }),
    };
    // Comments (#1432): a new thread or reply is dated now unless the caller gave a time.
    if base.starts_with("review.comment-") && args.get("created").is_none() {
        args["created"] = Value::from(crate::docx_review::now_iso());
    }
    Some((base, args))
}

impl PptxState {
    /// Parse the slides that turning on editing needs, a few at a time, so that `ensure_edit` finds them parsed
    /// and does not stop a long deck for seconds right after its first paint (#1399). The active slide and its
    /// neighbours go first, then the rest in order. `over` says when this slice's time is up; at least one slide
    /// is parsed per call. Returns the percent of slides parsed, or -1 when there is nothing left to do (all
    /// parsed, the editor already exists, or a slide failed to parse: `ensure_edit` reports that one itself).
    pub fn warm_edit(&mut self, mut over: impl FnMut() -> bool) -> i32 {
        let n = self.pres.slide_count();
        if self.edit.is_some() || n == 0 {
            return -1;
        }
        let a = self.active.min(n - 1);
        let near = [Some(a), a.checked_add(1), a.checked_sub(1)];
        let mut todo = near.into_iter().flatten().filter(|&i| i < n);
        loop {
            let next = todo
                .find(|&i| self.pres.slide_if_loaded(i).is_none())
                .or_else(|| {
                    while self.warm_cursor < n
                        && self.pres.slide_if_loaded(self.warm_cursor).is_some()
                    {
                        self.warm_cursor += 1;
                    }
                    (self.warm_cursor < n).then_some(self.warm_cursor)
                });
            let Some(i) = next else { return -1 };
            if self.pres.slide(i).is_err() {
                return -1;
            }
            if over() {
                let parsed = (0..n)
                    .filter(|&i| self.pres.slide_if_loaded(i).is_some())
                    .count();
                return if parsed == n {
                    -1
                } else {
                    (parsed * 100 / n) as i32
                };
            }
        }
    }

    pub fn ensure_edit(&mut self, bytes: &[u8]) -> Result<(), String> {
        if self.edit.is_some() {
            self.sync_editor_selection();
            return Ok(());
        }
        // Reuse the viewer `Presentation` (no second `Presentation::open`). When slides are
        // not all parsed yet, `from_presentation` finishes lazy loads on this deck only.
        let host = PptxHost::from_presentation(&mut self.pres)?;
        debug_assert_eq!(bytes, self.package_arc().as_ref());
        let mut edit =
            PptxEditor::from_opened_host(host, std::sync::Arc::clone(self.package_arc()));
        edit.set_read_only(false);
        let (cw, ch) = self.pres.canvas_size();
        edit.commands.set_canvas(cw, ch);
        let slide = self.active as u32;
        let _ = edit.set_slide(slide);
        self.incr = Some(crate::pptx_incr::IncrView::new(
            self.package_arc(),
            &edit.session.host,
        ));
        self.edit = Some(edit);
        self.sync_editor_selection();
        Ok(())
    }

    /// Point the editor at the viewer's active slide and selection.
    /// A shape command with nothing selected is refused by the editor (no first-shape fallback).
    pub fn sync_editor_selection(&mut self) {
        let slide = self.active as u32;
        let selected = self.editor_ids(slide as usize, &self.selected_ids.clone(), true);
        let Some(edit) = self.edit.as_mut() else {
            return;
        };
        let _ = edit.set_slide(slide);
        // An empty viewer selection leaves the editor's own (a shape just typed into); a click on empty slide clears both, see `pointer_down`.
        if !selected.is_empty() {
            edit.select_elements(selected);
        }
    }

    /// Ids of the active slide as the painted deck names them and as the edit session names them.
    /// They agree for shapes that came from the file; a shape added in the session (paste, duplicate,
    /// insert) gets a session id, while the painted deck re-reads it from the saved XML. Both lists
    /// follow the same z-order, so the position carries a selection across.
    fn id_spaces(&mut self, slide: usize) -> Option<(Vec<String>, Vec<String>)> {
        // Parse the slide first: the read-only form below only sees slides that are already loaded.
        self.pres.slide(slide).ok()?;
        self.id_spaces_loaded(slide)
    }

    /// `id_spaces` for a slide the painted deck has already parsed (the active slide always is).
    fn id_spaces_loaded(&self, slide: usize) -> Option<(Vec<String>, Vec<String>)> {
        let host: Vec<String> = self
            .edit
            .as_ref()?
            .session
            .host
            .slide(slide as u32)
            .ok()?
            .elements
            .iter()
            .map(|e| e.id.clone())
            .collect();
        let painted: Vec<String> = self
            .pres
            .slide_if_loaded(slide)?
            .own_elements()
            .map(|e| e.id.clone())
            .collect();
        (host.len() == painted.len()).then_some((host, painted))
    }

    /// Give the edit session what the painted slide's text inherits (size, font, alignment, list markers), so the ribbon
    /// and the font size steps know it for shapes the file did not have: a new slide's title, a new text box.
    fn adopt_inherited_text(&mut self, slide: usize) {
        let (Some(edit), Some(painted)) = (self.edit.as_mut(), self.pres.slide_if_loaded(slide))
        else {
            return;
        };
        let Some(host) = edit.session.host.slides.get_mut(slide) else {
            return;
        };
        if host.elements.len() != painted.own_elements().count() {
            return;
        }
        for (el, from) in host.elements.iter_mut().zip(painted.own_elements()) {
            if !from.inherited_level_text.is_empty() && el.level_text != from.inherited_level_text {
                el.level_text = from.inherited_level_text.clone();
            }
            if el.level_bullets.is_empty() && !from.inherited_level_bullets.is_empty() {
                el.level_bullets = from
                    .inherited_level_bullets
                    .iter()
                    .map(|k| (*k).to_owned())
                    .collect();
            }
        }
    }

    /// The viewer's selection as the edit session names it, for the ribbon (which only borrows `self`). A shape
    /// added in the session (an inserted table) has a session id the painted deck does not share, so reading
    /// `selected_ids` raw would leave it unselected as far as the ribbon is concerned.
    fn selected_session_ids(&self) -> Vec<String> {
        self.editor_ids_loaded(self.active, &self.selected_ids, true)
    }

    /// Translate ids between the painted deck (`to_host == true` maps painted to session ids) and the session.
    fn editor_ids(&mut self, slide: usize, ids: &[String], to_host: bool) -> Vec<String> {
        let spaces = self.id_spaces(slide);
        Self::translate_ids(spaces, ids, to_host)
    }

    /// `editor_ids` for the active slide from `&self` (the ribbon state is read without touching the deck).
    fn editor_ids_loaded(&self, slide: usize, ids: &[String], to_host: bool) -> Vec<String> {
        Self::translate_ids(self.id_spaces_loaded(slide), ids, to_host)
    }

    fn translate_ids(
        spaces: Option<(Vec<String>, Vec<String>)>,
        ids: &[String],
        to_host: bool,
    ) -> Vec<String> {
        let Some((host, painted)) = spaces else {
            return ids.to_vec();
        };
        let (from, to) = if to_host {
            (&painted, &host)
        } else {
            (&host, &painted)
        };
        let map = |id: &str| match from.iter().position(|f| f == id) {
            Some(i) => to[i].clone(),
            None => id.to_owned(),
        };
        ids.iter()
            .map(|id| match split_cell_id(id) {
                Some((table, row, col)) => cell_id(&map(table), row, col),
                None => map(id),
            })
            .collect()
    }

    /// A painted-deck shape id as the edit session names it (unchanged when it is already one).
    pub(crate) fn host_shape_id(&mut self, slide: usize, painted: &str) -> String {
        self.editor_ids(slide, &[painted.to_owned()], true)
            .pop()
            .unwrap_or_else(|| painted.to_owned())
    }

    /// An edit-session shape id as the painted deck names it (unchanged when it is already one).
    pub(crate) fn painted_shape_id(&mut self, slide: usize, host: &str) -> String {
        self.editor_ids(slide, &[host.to_owned()], false)
            .pop()
            .unwrap_or_else(|| host.to_owned())
    }

    /// The text caret as the viewer sees it: `[painted shape id, offset]`.
    pub(crate) fn caret_for_viewer(&mut self) -> Option<serde_json::Value> {
        let (shape_id, offset) = self
            .text_caret
            .as_ref()
            .map(|c| (c.shape_id.clone(), c.offset))?;
        let slide = self
            .edit
            .as_ref()
            .map(|e| e.selection.slide_index as usize)
            .unwrap_or(self.active);
        Some(serde_json::json!([
            self.painted_shape_id(slide, &shape_id),
            offset
        ]))
    }

    /// Whether the text caret stands at the start of a paragraph (an empty one too).
    pub(crate) fn caret_at_paragraph_start(&self) -> bool {
        let (Some(caret), Some(edit)) = (self.text_caret.as_ref(), self.edit.as_ref()) else {
            return false;
        };
        caret.offset == 0
            || self
                .shape_text_on_slide(edit.selection.slide_index, &caret.shape_id)
                .is_some_and(|text| text.chars().nth(caret.offset - 1) == Some('\n'))
    }

    fn pull_editor_selection(&mut self) {
        let Some(edit) = self.edit.as_ref() else {
            return;
        };
        // Session ids; `refresh_view` renames them for the repainted deck.
        self.selected_ids = edit.selection.element_ids.clone();
        let slide = edit.selection.slide_index as usize;
        // The session's count: a slide just added at the end is not in the view until its refresh.
        if slide < edit.session.host.slides.len() {
            self.active = slide;
        }
    }

    /// [`PptxState::save_bytes`], and how the save numbered new shapes (for the incremental refresh).
    fn save_bytes_reporting(
        &self,
        original: &[u8],
    ) -> Result<(Vec<u8>, Option<nitro_xml_pptx::SaveIds>), String> {
        match &self.edit {
            Some(edit) => nitro_xml_pptx::save_pptx_reporting(&edit.session.host, original),
            None => Ok((original.to_vec(), None)),
        }
    }

    pub fn save_bytes(&self, original: &[u8]) -> Result<Vec<u8>, String> {
        match &self.edit {
            // Rewrite from the package opened on the handle. The editor's own
            // `save()` swaps that baseline and would make a later undo save the
            // edited bytes again.
            Some(edit) => save_pptx(&edit.session.host, original),
            None => Ok(original.to_vec()),
        }
    }

    pub fn dispatch_chrome(&mut self, id: &str) -> Result<OfficeEffect, String> {
        if nitro_xml_pptx::editor::undo_names::bare_id(id) == "edit.repeat" {
            return self.repeat_last(id);
        }
        let before = self.history_position();
        let effect = self.run_chrome(id)?;
        self.note_command(id, before)?;
        Ok(effect)
    }

    fn run_chrome(&mut self, id: &str) -> Result<OfficeEffect, String> {
        self.typing = None;
        // The viewer appends `@text` to a clipboard command while text is being edited: it then
        // acts on the shape's text, otherwise on the selected shapes themselves.
        let (id, text_mode) = match id.strip_suffix("@text") {
            Some(base) => (base, true),
            None => (id, false),
        };
        // `home.indent@at:<from>:<to>`: the text being edited has its caret or selection at those code-point
        // offsets of the shape's flat text, so only the paragraphs they touch change level.
        let (id, at) = match id.split_once("@at:") {
            Some((base, at)) => (base, Some(at)),
            None => (id, None),
        };
        // Space Before / Space After of the ribbon Word and PowerPoint share: the Paragraph dialog's setting.
        let spaced = self.space_command(id, at)?;
        let id = spaced.as_deref().unwrap_or(id);
        // The font boxes carry their choice in the id: `home.font-name=<typeface>`, `home.font-size=<points>`.
        // Anything unparseable still goes to the engine as the argument, so it is refused there, not guessed at.
        let font_args = if let Some(face) = id.strip_prefix("home.font-name=") {
            Some(("home.font-name", serde_json::json!({ "typeface": face })))
        } else {
            id.strip_prefix("home.font-size=").map(|size| {
                let size = size
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .and_then(serde_json::Number::from_f64);
                ("home.font-size", serde_json::json!({ "size": size }))
            })
        };
        // A toggle set one way: `home.bold=on`, `home.bullets=off`.
        let font_args = font_args.or_else(|| crate::pptx_repeat::toggle_args(id));
        // The colour pickers do the same: `home.font-color=C00000`, `home.shape-fill=scheme:accent1:75000:25000`,
        // `home.shape-fill=none`, `home.shape-outline=weight:1.5`, `home.shape-dash=sysDash`.
        let font_args = font_args.or_else(|| colour_args(id));
        // So do the layout galleries: `insert.slide=<index or name>` adds a slide with that layout, `home.layout=<...>`
        // applies it to the current slide. Empty or unknown values go to the engine, which refuses them.
        let font_args = font_args.or_else(|| layout_args(id));
        // And Line Spacing: `home.line-spacing=1.15`.
        let font_args = font_args.or_else(|| line_spacing_args(id));
        // Character Spacing and Change Case: `home.char-spacing=-1.5`, `home.change-case=upper`.
        let font_args = font_args.or_else(|| char_format_args(id));
        // The Shape Format size boxes: `format.height=2 in`.
        let font_args = font_args.or_else(|| format_args(id));
        // The Paragraph dialog: `home.paragraph=before:6;after:12;exact:24;indent:36;first:-18`.
        let font_args = font_args
            .or_else(|| paragraph_args(id))
            .or_else(|| header_footer_args(id));
        // And Split Cells: `tablelayout.split=<columns>x<rows>`.
        let font_args = font_args.or_else(|| split_args(id));
        let (id, mut font_args) = match font_args {
            Some((base, args)) => (base, args),
            None => (id, Value::Null),
        };
        if matches!(
            id,
            "home.format-painter" | "home.format-copy" | "home.format-paste"
        ) {
            // While text is edited the loader says where the caret or selection is (`@at:<from>:<to>`).
            let place = if text_mode {
                self.painter_place(at)?
            } else {
                None
            };
            return if id == "home.format-paste" {
                self.paste_format(place)
            } else {
                self.copy_format(text_mode, place)
            };
        }
        self.sync_editor_selection();
        // The Selection Pane names shapes by their painted ids (as `pptx-shapes` lists them); the session has its own.
        if matches!(id, "home.shape-visibility" | "home.shape-rename") {
            let slide = self.active;
            if let Some(list) = font_args.get("ids").and_then(Value::as_array).cloned() {
                let painted: Vec<String> = list
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect();
                if painted.len() == list.len() {
                    font_args["ids"] = serde_json::json!(self.editor_ids(slide, &painted, true));
                }
            }
            if let Some(one) = font_args
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_owned)
            {
                font_args["id"] = Value::from(self.host_shape_id(slide, &one));
            }
        }
        // A text format in a table acts on the cell the caret is in (clicked, or Tab selected its text), on every cell
        // of a range picked by dragging, and with the table selected as a whole on all of its cells.
        let mut in_cell = None;
        let mut text_cells = None;
        if TABLE_TEXT_COMMANDS.contains(&id) {
            if let Some(table) = self.selected_table() {
                let picked = self.selected_cell_range().map(|r| r.bounds());
                let model = table.table.as_ref();
                let whole = model.map(|t| {
                    let (rows, cols) = (t.rows.len().max(1), t.column_widths.len().max(1));
                    (0, 0, rows - 1, cols - 1)
                });
                match picked.filter(|(r0, c0, r1, c1)| (r0, c0) != (r1, c1)) {
                    Some(range) => text_cells = Some(range),
                    None => {
                        in_cell = at.and_then(|_| self.caret_cell_of_selected_table());
                        if in_cell.is_none() {
                            text_cells = whole;
                        }
                    }
                }
            }
        }
        let at = if text_cells.is_some() { None } else { at };
        // While text is edited and the loader did not say where (`@at`), a paragraph command goes to the paragraph
        // with the caret; with a shape selected it goes to all of them.
        let caret_paragraphs = match id {
            "home.line-spacing" => font_args.get("spacing").is_some(),
            _ => spaced.is_some(),
        };
        if at.is_none() && caret_paragraphs {
            if let Some((from, to)) = self.touched_paragraphs() {
                font_args["fromParagraph"] = Value::from(from);
                font_args["toParagraph"] = Value::from(to);
            }
        }
        // Table Layout, Shading and Borders act on the cell the caret is in; with none (the table selected as a whole)
        // the engine takes the whole table.
        // These act on the picked cells and leave them picked.
        let cell_design = matches!(
            id,
            "tabledesign.shading"
                | "tabledesign.borders"
                | "tablelayout.height"
                | "tablelayout.width"
                | "tablelayout.distribute-rows"
                | "tablelayout.distribute-columns"
                | "tablelayout.margins"
        );
        let mut layout_cell = if id.starts_with("tablelayout.") || cell_design {
            self.caret_cell_of_selected_table()
        } else {
            None
        };
        // Merge Cells, the cell alignments, Shading and Borders act on the cells selected as a range, when there is one.
        let ranged = cell_design
            || matches!(
                id,
                "tablelayout.merge"
                    | "tablelayout.anchor-top"
                    | "tablelayout.anchor-middle"
                    | "tablelayout.anchor-bottom"
            );
        let range = if ranged {
            self.selected_cell_range().map(|r| r.bounds())
        } else {
            text_cells
        };
        if let Some((r0, c0, r1, c1)) = range {
            // The range goes next to the choice (a Shading colour, a Borders set).
            let mut args = match font_args.take() {
                Value::Object(args) => args,
                _ => serde_json::Map::new(),
            };
            for (key, v) in [
                ("fromRow", r0),
                ("fromCol", c0),
                ("toRow", r1),
                ("toCol", c1),
            ] {
                args.insert(key.to_owned(), Value::from(v));
            }
            font_args = Value::Object(args);
            if text_cells.is_none() {
                layout_cell = u32::try_from(r0).ok().zip(u32::try_from(c0).ok());
            }
        } else if let Some((row, col)) = layout_cell {
            let mut args = match font_args.take() {
                Value::Object(args) => args,
                _ => serde_json::Map::new(),
            };
            args.insert("cellRow".to_owned(), Value::from(row));
            args.insert("cellCol".to_owned(), Value::from(col));
            font_args = Value::Object(args);
        }
        let caret_before = self.text_caret.clone();
        if let Some(at) = at {
            self.remember_ribbon_selection(id, at)?;
        }
        let font_args = match at {
            Some(at) => {
                let mut range = self.text_range_args(id, at, in_cell)?;
                // The font boxes and colour pickers carry their choice next to the range.
                if let (Some(range), Some(choice)) = (range.as_object_mut(), font_args.as_object())
                {
                    range.extend(choice.clone());
                }
                // The cell the offsets are in.
                if let (Some(range), Some((row, col))) = (range.as_object_mut(), in_cell) {
                    range.insert("cellRow".to_owned(), Value::from(row));
                    range.insert("cellCol".to_owned(), Value::from(col));
                }
                range
            }
            None => font_args,
        };
        if id == "file.save" {
            return Ok(OfficeEffect::Save);
        }
        if matches!(id, "home.cut" | "home.copy" | "home.paste") {
            return self.clipboard_command(id, text_mode);
        }
        let caret_shift = self.paragraph_move_shift(id, &font_args);
        let history_move = matches!(id, "edit.undo" | "edit.redo");
        if !history_move {
            self.cell_redo.clear();
        }
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        // Undo brings back the size that went with the text.
        self.fit_edited = !history_move;
        if let Err(e) = edit.dispatch_command(id, &font_args) {
            let message = e.to_string();
            // A refusal (a cell with line breaks, a format with no cell picked) is an answer for the viewer, not a failure.
            return match cell_refusal(&message) {
                Some((code, message)) => Ok(OfficeEffect::Refused { code, message }),
                None => Err(message),
            };
        }
        if history_move {
            self.restore_cell_caret();
        }
        // The caret goes with the paragraph it is in.
        if let Some(caret) = self.text_caret.as_mut() {
            caret.offset = caret.offset.saturating_add_signed(caret_shift);
        }
        // An edit ends a cell range, which names cells as they were; the alignments, Shading, Borders, Cell Size,
        // Cell Margins and the text formats leave the cells selected.
        if !id.starts_with("tablelayout.anchor-") && !cell_design && text_cells.is_none() {
            self.cell_range = None;
        }
        if let (Some((row, col)), Some(before)) = (layout_cell, caret_before) {
            self.follow_table_layout(id, (row, col), before);
        }
        self.pull_editor_selection();
        self.note_fresh_box(id);
        if id == "insert.slide" {
            self.fresh_slide = self
                .edit
                .as_ref()
                .and_then(|e| e.session.host.slide(e.selection.slide_index).ok())
                .map(|s| s.id.clone());
        }
        Ok(OfficeEffect::Applied)
    }

    /// How far the text of the paragraphs a Move Paragraph command names moves, in code points: the length of the
    /// paragraph it passes, with its break. 0 at the top or bottom, and for every other command.
    fn paragraph_move_shift(&self, id: &str, args: &Value) -> isize {
        let up = match id {
            "home.move-paragraph-up" => true,
            "home.move-paragraph-down" => false,
            _ => return 0,
        };
        let n = |k: &str| args.get(k).and_then(Value::as_u64).map(|n| n as usize);
        let passed = if up {
            n("fromParagraph").and_then(|p| p.checked_sub(1))
        } else {
            n("toParagraph").map(|p| p + 1)
        };
        let Some((passed, edit)) = passed.zip(self.edit.as_ref()) else {
            return 0;
        };
        let text = edit
            .selection
            .primary_id()
            .and_then(|shape| self.shape_text_on_slide(edit.selection.slide_index, shape))
            .unwrap_or_default();
        let len = text
            .split('\n')
            .nth(passed)
            .map_or(0, |line| line.chars().count() as isize + 1);
        if up {
            -len
        } else {
            len
        }
    }

    /// `home.space-before` and `home.space-after` as the `home.paragraph` command they stand for: 12 pt of space, or none
    /// when every paragraph they act on has 12 pt already. `None` for any other command.
    pub(crate) fn space_command(
        &mut self,
        id: &str,
        at: Option<&str>,
    ) -> Result<Option<String>, String> {
        let before = match id {
            "home.space-before" => true,
            "home.space-after" => false,
            _ => return Ok(None),
        };
        self.sync_editor_selection();
        let paragraphs = match at {
            Some(at) => {
                let range = self.text_range_args("home.paragraph", at, None)?;
                let n = |k: &str| range[k].as_u64().and_then(|n| u32::try_from(n).ok());
                n("fromParagraph").zip(n("toParagraph"))
            }
            None => self.touched_paragraphs(),
        };
        let edit = self.edit.as_ref().ok_or("no edit session")?;
        let slide = edit.session.host.slide(edit.selection.slide_index)?;
        let mut texts = slide
            .elements
            .iter()
            .filter(|e| edit.selection.element_ids.contains(&e.id) && e.text_body)
            .peekable();
        let spaced = texts.peek().is_some()
            && texts.all(|el| {
                nitro_xml_pptx::edit::text::shared_paragraph(el, paragraphs).and_then(|p| {
                    if before {
                        p.before_pt
                    } else {
                        p.after_pt
                    }
                }) == Some(PARAGRAPH_SPACE_PT)
            });
        let points = if spaced { 0.0 } else { PARAGRAPH_SPACE_PT };
        let key = if before { "before" } else { "after" };
        Ok(Some(format!("home.paragraph={key}:{points}")))
    }

    /// Ctrl+Enter: selects the title or body placeholder after the one selected or edited (the first one from anywhere
    /// else) and names it as the painted deck does. `None` after the last one, where PowerPoint adds a slide.
    pub(crate) fn next_text_placeholder(&mut self) -> Option<String> {
        let active = self.active;
        let at = match &self.text_caret {
            Some(caret) => Some(caret.shape_id.clone()),
            None => self
                .selected_ids
                .first()
                .cloned()
                .map(|id| self.host_shape_id(active, &id)),
        };
        let slide = self.edit.as_ref()?.session.host.slide(active as u32).ok()?;
        let stops: Vec<&str> = slide
            .elements
            .iter()
            .filter(|e| {
                e.text_body
                    && e.placeholder.as_ref().is_some_and(|p| {
                        !matches!(
                            p.type_.to_ascii_lowercase().as_str(),
                            "dt" | "ftr" | "sldnum" | "hdr" | "pic"
                        )
                    })
            })
            .map(|e| e.id.as_str())
            .collect();
        let next = match at.and_then(|id| stops.iter().position(|s| *s == id)) {
            Some(i) => i + 1,
            None => 0,
        };
        let id = (*stops.get(next)?).to_owned();
        let painted = self.painted_shape_id(active, &id);
        // Keys edit the selected shape, wherever the caret was.
        self.selected_ids = vec![painted.clone()];
        self.text_caret = None;
        Some(painted)
    }

    /// Text typed with nothing selected on the slide New Slide just added starts in its title (the first empty
    /// placeholder that takes text when the layout has no title), as in PowerPoint: that shape is selected and gets the
    /// caret. On any other slide, or once the title has text, such keys have no shape to go to.
    fn enter_fresh_slide_title(&mut self) {
        let active = self.active;
        let Some(fresh) = self.fresh_slide.as_deref() else {
            return;
        };
        let Some(slide) = self
            .edit
            .as_ref()
            .filter(|e| e.selection.primary_id().is_none())
            .and_then(|e| e.session.host.slide(active as u32).ok())
            .filter(|s| s.id == fresh)
        else {
            return;
        };
        let kind = |e: &nitro_xml_pptx::edit::host::EditableElement| {
            e.placeholder.as_ref().map(|p| p.type_.to_ascii_lowercase())
        };
        let is_title = |k: &str| matches!(k, "title" | "ctrtitle");
        let target = slide
            .elements
            .iter()
            .find(|e| kind(e).is_some_and(|k| is_title(&k)))
            .or_else(|| {
                slide.elements.iter().find(|e| {
                    kind(e).is_some_and(|k| !matches!(k.as_str(), "dt" | "ftr" | "sldnum" | "pic"))
                })
            })
            .filter(|e| e.text_body && shape_plain(e).is_empty())
            .map(|e| e.id.clone());
        let Some(id) = target else { return };
        self.selected_ids = vec![self.painted_shape_id(active, &id)];
        self.sync_editor_selection();
        self.text_caret = Some(crate::pptx::PptxTextCaret {
            shape_id: id,
            offset: 0,
        });
        self.text_edit = true;
    }

    /// After Insert Above / Below / Left / Right the caret is in the new row or column, in the column or row it was in, so
    /// typing fills the new cells and never the old one. After the other Table Layout commands it stays in its cell. A deleted row or column leaves it in the cell that took its place (the last one when it was the
    /// last), and a deleted table leaves no caret. Undo and Redo bring the caret back as they do for any cell edit.
    fn follow_table_layout(
        &mut self,
        id: &str,
        (row, col): (u32, u32),
        before: crate::pptx::PptxTextCaret,
    ) {
        let Some(slide) = self.edit.as_ref().map(|e| e.selection.slide_index) else {
            return;
        };
        let Some((table, ..)) =
            split_cell_id(&before.shape_id).map(|(t, r, c)| (t.to_owned(), r, c))
        else {
            return;
        };
        let (row, col) = (row as usize, col as usize);
        let candidates: Vec<(usize, usize)> = match id {
            "tablelayout.row-above" => self.inserted_stops(slide, &table, (row, col), true),
            "tablelayout.row-below" => self.inserted_stops(slide, &table, (row + 1, col), true),
            "tablelayout.col-left" => self.inserted_stops(slide, &table, (row, col), false),
            "tablelayout.col-right" => self.inserted_stops(slide, &table, (row, col + 1), false),
            "tablelayout.delete-row" => vec![(row, col), (row.saturating_sub(1), col)],
            "tablelayout.delete-column" => vec![(row, col), (row, col.saturating_sub(1))],
            _ => vec![(row, col)],
        };
        // The cells an insert or a delete leaves the caret in take it at their start.
        let at_start = id.starts_with("tablelayout.delete")
            || id.starts_with("tablelayout.row-")
            || id.starts_with("tablelayout.col-");
        // A merged cell takes the caret, at the end of the text the merge gathered into it.
        let merged = id == "tablelayout.merge";
        let landed = candidates.into_iter().find_map(|(r, c)| {
            let cell = cell_id(&table, r, c);
            let len = self.shape_text_on_slide(slide, &cell)?.chars().count();
            Some((cell, len))
        });
        let Some((cell, len)) = landed else {
            self.text_caret = None;
            self.typing = None;
            return;
        };
        let after = crate::pptx::PptxTextCaret {
            shape_id: cell,
            offset: if at_start {
                0
            } else if merged {
                len
            } else {
                before.offset.min(len)
            },
        };
        self.mark_cell_edit(before, after.clone(), false);
        self.text_caret = Some(after);
    }

    /// Where the caret can go in a row (or column) just inserted at `at`: the cell `at` itself, else the first cell of that
    /// row or column. The ones a merge grew over are no cells of their own; when it grew over all of them the caret goes to
    /// the merged cell.
    fn inserted_stops(
        &self,
        slide: u32,
        table: &str,
        at: (usize, usize),
        is_row: bool,
    ) -> Vec<(usize, usize)> {
        let Some(rows) = self
            .edit
            .as_ref()
            .and_then(|e| e.session.host.slide(slide).ok())
            .and_then(|s| s.elements.iter().find(|e| e.id == table))
            .and_then(|e| e.table.as_ref())
            .map(|t| &t.rows)
        else {
            return Vec::new();
        };
        let own = |(r, c): (usize, usize)| {
            rows.get(r)
                .and_then(|row| row.cells.get(c))
                .is_some_and(|cell| !cell.h_merge && !cell.v_merge)
        };
        let line = if is_row {
            (0..rows.get(at.0).map_or(0, |row| row.cells.len()))
                .map(|c| (at.0, c))
                .collect::<Vec<_>>()
        } else {
            (0..rows.len()).map(|r| (r, at.1)).collect()
        };
        let mut stops: Vec<_> = std::iter::once(at)
            .chain(line)
            .filter(|cell| own(*cell))
            .collect();
        if stops.is_empty() {
            let before = if is_row {
                (0..at.0).rev().map(|r| (r, at.1)).find(|cell| own(*cell))
            } else {
                (0..at.1).rev().map(|c| (at.0, c)).find(|cell| own(*cell))
            };
            stops.extend(before);
        }
        stops
    }

    /// A command named by `home.indent@at:<from>:<to>` acts on a text range of the caret's shape: the ribbon's
    /// paragraph state follows that range until the caret moves off its ends.
    fn remember_ribbon_selection(&mut self, id: &str, at: &str) -> Result<(), String> {
        let bad = || format!("{id}@at:{at}: expected `<from>:<to>` offsets into the shape's text");
        let (from, to) = at.split_once(':').ok_or_else(bad)?;
        let (from, to): (usize, usize) = (
            from.parse().map_err(|_| bad())?,
            to.parse().map_err(|_| bad())?,
        );
        let shape_id = self
            .edit
            .as_ref()
            .and_then(|e| e.selection.primary_id())
            .map(str::to_owned);
        self.ribbon_selection =
            shape_id.map(|shape_id| crate::pptx::PptxRibbonSelection { shape_id, from, to });
        Ok(())
    }

    /// The range a command named by `home.indent@at:<from>:<to>` acts on (offsets into the selected shape's flat text,
    /// paragraphs joined by `\n`): the paragraphs they touch for a paragraph command, the characters themselves for a
    /// character format. A character format with only a caret acts on the word the caret is inside, else on the next
    /// typed text (`caretAt`). A malformed or out-of-range pair is refused.
    fn text_range_args(
        &self,
        id: &str,
        at: &str,
        in_cell: Option<(u32, u32)>,
    ) -> Result<Value, String> {
        let Some(characters) = crate::pptx_repeat::range_kind(id) else {
            return Err(format!("{id} does not take a text range"));
        };
        let bad = || format!("{id}@at:{at}: expected `<from>:<to>` offsets into the shape's text");
        let (from, to) = at.split_once(':').ok_or_else(bad)?;
        let from: usize = from.parse().map_err(|_| bad())?;
        let to: usize = to.parse().map_err(|_| bad())?;
        let edit = self.edit.as_ref().ok_or("no edit session")?;
        let element_id = edit
            .selection
            .primary_id()
            .ok_or_else(|| format!("{id} needs a selected shape"))?;
        let el = edit
            .session
            .host
            .slide(edit.selection.slide_index)?
            .elements
            .iter()
            .find(|e| e.id == element_id)
            .ok_or_else(|| format!("{id}: shape {element_id} is not on the slide"))?;
        // A table's offsets are those of the text of the cell the caret is in.
        let flat: Vec<char> = match in_cell {
            Some((row, col)) => nitro_xml_pptx::edit::cell_format::cell_ref(el, row, col)
                .ok_or_else(|| format!("table_cell_range: the table has no cell {row},{col}"))?
                .text
                .chars()
                .collect(),
            None => shape_plain(el).chars().collect(),
        };
        if from > to || to > flat.len() {
            return Err(format!(
                "{id}@at:{at}: the text has {} code points",
                flat.len()
            ));
        }
        if characters && from == to {
            let flat: String = flat.iter().collect();
            return Ok(match crate::word_nav::word_around_caret(&flat, from) {
                Some((start, end)) => serde_json::json!({ "rangeFrom": start, "rangeTo": end }),
                None => serde_json::json!({ "caretAt": from }),
            });
        }
        if characters {
            return Ok(serde_json::json!({ "rangeFrom": from, "rangeTo": to }));
        }
        // A paragraph selected with its break (a triple-click) moves alone: the selection only touches the next one.
        let to = if id.starts_with("home.move-paragraph-") && to > from && flat[to - 1] == '\n' {
            to - 1
        } else {
            to
        };
        let para = |offset: usize| flat[..offset].iter().filter(|c| **c == '\n').count();
        Ok(serde_json::json!({ "fromParagraph": para(from), "toParagraph": para(to) }))
    }

    /// Format Painter: remember the selected shape's formatting (`text_mode`: its first run only).
    /// Changes nothing in the deck.
    fn copy_format(
        &mut self,
        text_mode: bool,
        place: Option<PainterPlace>,
    ) -> Result<OfficeEffect, String> {
        // The caret or selection is in a table cell: its character and paragraph formats are the cell's.
        if let Some(PainterPlace {
            sel,
            cell: Some(cell),
            ..
        }) = place
        {
            let no_cell =
                || "painter_no_selection: Select a table cell to copy formatting from.".to_owned();
            let id = self
                .selected_table()
                .map(|t| t.id.clone())
                .ok_or_else(no_cell)?;
            let id = self.painted_shape_id(self.active, &id);
            // The cell as the slide has it now, edits included.
            let tc = self
                .pres
                .table_cell_xml(self.active, &id, (cell.0 as usize, cell.1 as usize))
                .map_err(|e| e.to_string())?
                .ok_or_else(no_cell)?;
            let clip = nitro_xml_pptx::edit::painter::capture_cell(&tc, Some(sel))
                .map_err(|e| e.to_string())?;
            self.format_clip = Some(self.on_active_slide(clip));
            return Ok(OfficeEffect::Clipboard {
                text: String::new(),
                changed: false,
            });
        }
        use nitro_xml_pptx::edit::painter::CaptureScope;
        let scope = match (text_mode, place) {
            (_, Some(place)) => CaptureScope::Text(Some(place.sel)),
            (true, None) => CaptureScope::Text(None),
            (false, None) => CaptureScope::Shape,
        };
        let id = self
            .selected_ids
            .first()
            .cloned()
            .or_else(|| self.text_caret.as_ref().map(|c| c.shape_id.clone()))
            .ok_or_else(|| {
                "painter_no_selection: Select a shape or some text to copy formatting from."
                    .to_owned()
            })?;
        let slide = self.pres.slide(self.active).map_err(|e| e.to_string())?;
        let el =
            slide.elements.iter().find(|e| e.id == id).ok_or_else(|| {
                format!("painter_no_selection: shape `{id}` is not on this slide.")
            })?;
        let clip = nitro_xml_pptx::edit::painter::capture(el, scope).map_err(|e| e.to_string())?;
        self.format_clip = Some(self.on_active_slide(clip));
        Ok(OfficeEffect::Clipboard {
            text: String::new(),
            changed: false,
        })
    }

    /// A picture bullet is a picture of the slide it was copied on: the clip remembers which.
    fn on_active_slide(
        &self,
        clip: nitro_xml_pptx::edit::painter::FormatClip,
    ) -> nitro_xml_pptx::edit::painter::FormatClip {
        let slides = self.edit.as_ref().map(|e| &e.session.host.slides);
        match slides.and_then(|s| s.get(self.active)) {
            Some(slide) => clip.copied_on(&slide.path),
            None => clip,
        }
    }

    /// Where the caret or selection a Format Painter command acts on is (`@at:<from>:<to>`): code points of the
    /// shape's flat text, or of the cell's when the caret is in a table cell.
    fn painter_place(&mut self, at: Option<&str>) -> Result<Option<PainterPlace>, String> {
        let Some(at) = at else { return Ok(None) };
        let bad = || {
            format!(
                "painter_bad_argument: expected `<from>:<to>` offsets into the shape's text, got `{at}`"
            )
        };
        let (from, to) = at.split_once(':').ok_or_else(bad)?;
        let (from, to): (usize, usize) = (
            from.parse().map_err(|_| bad())?,
            to.parse().map_err(|_| bad())?,
        );
        self.sync_editor_selection();
        let cell = self.caret_cell_of_selected_table();
        let flat: String = {
            let edit = self.edit.as_ref().ok_or("no edit session")?;
            let id = edit.selection.primary_id().ok_or_else(|| {
                "painter_no_selection: Select a shape or some text first.".to_owned()
            })?;
            let el = edit
                .session
                .host
                .slide(edit.selection.slide_index)?
                .elements
                .iter()
                .find(|e| e.id == id)
                .ok_or_else(|| {
                    format!("painter_no_selection: shape `{id}` is not on this slide.")
                })?;
            match cell {
                Some((row, col)) => nitro_xml_pptx::edit::cell_format::cell_ref(el, row, col)
                    .ok_or_else(|| {
                        format!("painter_no_selection: the table has no cell {row},{col}.")
                    })?
                    .text
                    .clone(),
                None => shape_plain(el),
            }
        };
        let total = flat.chars().count();
        if from > to || to > total {
            return Err(format!(
                "painter_bad_argument: the text has {total} code points, not {from}..{to}"
            ));
        }
        let word = (from == to)
            .then(|| crate::word_nav::word_under_click(&flat, from))
            .flatten();
        Ok(Some(PainterPlace {
            sel: (from, to),
            word,
            cell,
        }))
    }

    /// Format Painter: paint the remembered formatting onto the selected shapes, one undo step. With `place` (text
    /// being edited) the paint goes onto the selection, or the word under a collapsed caret.
    fn paste_format(&mut self, place: Option<PainterPlace>) -> Result<OfficeEffect, String> {
        let clip = self.format_clip.clone().ok_or_else(|| {
            "painter_nothing_copied: Copy formatting first: select a shape, then click Format Painter."
                .to_owned()
        })?;
        self.sync_editor_selection();
        // Cells dragged over (or picked before) are each painted whole.
        let cells = self
            .selected_cell_range()
            .filter(|r| r.is_multi())
            .map(|r| r.bounds());
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        let ids = edit.selection.element_ids.clone();
        let mut args = serde_json::json!({
            "slideIndex": edit.selection.slide_index,
            "elementIds": ids,
            "clip": clip.to_json(),
            "cells": cells,
        });
        if let Some(place) = place.filter(|_| cells.is_none()) {
            let range = match (place.sel, place.word) {
                ((from, to), None) if from != to => Some(((from, to), false)),
                (_, Some(word)) => Some((word, true)),
                // Between words of a cell, or in an empty one: the whole cell.
                (_, None) if place.cell.is_some() => None,
                _ => {
                    return Err(
                        "painter_no_text: Put the caret in a word, or select some text, to paint the formatting."
                            .to_owned(),
                    )
                }
            };
            if let Some(((from, to), word)) = range {
                args["range"] = serde_json::json!({ "from": from, "to": to, "word": word });
            }
            if let Some((row, col)) = place.cell {
                args["cell"] = serde_json::json!({ "row": row, "col": col });
            }
        }
        self.fit_edited = true;
        edit.dispatch_command("paintShapeFormat", &args)
            .map_err(|e| e.to_string())?;
        self.pull_editor_selection();
        Ok(OfficeEffect::Applied)
    }

    /// Copy, cut or paste. With shapes selected (the default) they are the clip: copy leaves the
    /// package alone, cut is copy plus one delete step, paste inserts the copies in one step,
    /// moving 0.1in further on each paste of the same clip. `text_mode` (text being edited)
    /// acts on the shape's plain text instead.
    fn clipboard_command(&mut self, id: &str, text_mode: bool) -> Result<OfficeEffect, String> {
        if !text_mode {
            return self.shape_clipboard_command(id);
        }
        self.sync_editor_selection();
        let (slide, element_id, text) = self.shape_plain_target()?;
        match id {
            "home.copy" => {
                self.text_clip = text.clone();
                Ok(OfficeEffect::Clipboard {
                    text,
                    changed: false,
                })
            }
            "home.cut" => {
                self.text_clip = text.clone();
                if text.is_empty() {
                    return Ok(OfficeEffect::Clipboard {
                        text,
                        changed: false,
                    });
                }
                self.set_shape_text(slide, &element_id, "")?;
                Ok(OfficeEffect::Clipboard {
                    text: self.text_clip.clone(),
                    changed: true,
                })
            }
            "home.paste" => {
                let clip = self.text_clip.clone();
                if clip.is_empty() {
                    return Ok(OfficeEffect::Clipboard {
                        text: String::new(),
                        changed: false,
                    });
                }
                let mut next = text;
                next.push_str(&clip);
                self.set_shape_text(slide, &element_id, &next)?;
                Ok(OfficeEffect::Applied)
            }
            _ => Err(format!("unknown clipboard command {id}")),
        }
    }

    /// The paragraphs `(from, to)` the caret or the text selection touches, while the selected shape's text is being
    /// edited: the count of paragraph breaks before each end of the range in the shape's flat text. The selection is
    /// the range the loader last reported (`pptx-sel-state`, or the `@at` of the last format command) while the caret
    /// is still at one of its ends, else just the caret. `None` when no text is being edited in the selected shape
    /// (the shape itself is selected: every paragraph).
    pub(crate) fn touched_paragraphs(&self) -> Option<(u32, u32)> {
        if !self.text_edit {
            return None;
        }
        let caret = self.text_caret.as_ref()?;
        let edit = self.edit.as_ref()?;
        if edit.selection.primary_id() != Some(caret.shape_id.as_str()) {
            return None;
        }
        let text = self.shape_text_on_slide(edit.selection.slide_index, &caret.shape_id)?;
        let (from, to) = match &self.ribbon_selection {
            Some(s)
                if s.shape_id == caret.shape_id
                    && (s.from == caret.offset || s.to == caret.offset) =>
            {
                (s.from.min(s.to), s.from.max(s.to))
            }
            _ => (caret.offset, caret.offset),
        };
        let paragraph = |offset: usize| {
            let breaks = text.chars().take(offset).filter(|c| *c == '\n').count();
            u32::try_from(breaks).ok()
        };
        Some((paragraph(from)?, paragraph(to)?))
    }

    /// While text is edited in a shape: the caret, or the selected text, as offsets into the shape's text.
    fn touched_text_range(&self) -> Option<(usize, usize)> {
        if !self.text_edit {
            return None;
        }
        let caret = self.text_caret.as_ref()?;
        let edit = self.edit.as_ref()?;
        if edit.selection.primary_id() != Some(caret.shape_id.as_str()) {
            return None;
        }
        Some(match &self.ribbon_selection {
            Some(s)
                if s.shape_id == caret.shape_id
                    && (s.from == caret.offset || s.to == caret.offset) =>
            {
                (s.from.min(s.to), s.from.max(s.to))
            }
            _ => (caret.offset, caret.offset),
        })
    }

    /// While text is edited in a table cell: whether every paragraph of the cell the caret or selection touches shows
    /// bullets, and whether every one shows numbering (what the Bullets and Numbering buttons read as pressed). `None`
    /// outside a cell. This only paints the ribbon; a range the cell does not have reads as nothing pressed, and the
    /// commands themselves refuse it.
    fn cell_list_state(&self) -> Option<(bool, bool)> {
        use nitro_xml_pptx::edit::cell_format::{cell_ref, touched_kinds, ListKind};
        if !self.text_edit {
            return None;
        }
        let caret = self.text_caret.as_ref()?;
        let (table, row, col) = split_cell_id(&caret.shape_id)?;
        let edit = self.edit.as_ref()?;
        let el = edit
            .session
            .host
            .slide(self.active as u32)
            .ok()?
            .elements
            .iter()
            .find(|e| e.id == table)?;
        let cell = cell_ref(el, u32::try_from(row).ok()?, u32::try_from(col).ok()?)?;
        let (from, to) = match &self.ribbon_selection {
            Some(s)
                if s.shape_id == caret.shape_id
                    && (s.from == caret.offset || s.to == caret.offset) =>
            {
                (s.from.min(s.to), s.from.max(s.to))
            }
            _ => (caret.offset, caret.offset),
        };
        let paragraph = |offset: usize| {
            let breaks = cell
                .text
                .chars()
                .take(offset)
                .filter(|c| *c == '\n')
                .count();
            u32::try_from(breaks).ok()
        };
        let kinds = touched_kinds(cell, paragraph(from)?, paragraph(to)?).ok();
        let all = |want: ListKind| {
            kinds
                .as_ref()
                .is_some_and(|k| !k.is_empty() && k.iter().all(|k| *k == want))
        };
        Some((all(ListKind::Bullet), all(ListKind::Numbered)))
    }

    /// While text is edited in a table cell: the table, the cell, and the caret or selection in its text.
    fn cell_text_at_caret(&self) -> Option<CellText<'_>> {
        let table = self.selected_table()?;
        let (row, col) = self.caret_cell_of_selected_table()?;
        let cell = nitro_xml_pptx::edit::cell_format::cell_ref(table, row, col)?;
        let caret = self.text_caret.as_ref()?;
        let range = match &self.ribbon_selection {
            Some(s)
                if s.shape_id == caret.shape_id
                    && (s.from == caret.offset || s.to == caret.offset) =>
            {
                (s.from.min(s.to), s.from.max(s.to))
            }
            _ => (caret.offset, caret.offset),
        };
        Some((table, cell, range))
    }

    /// While text is edited in a table cell: the font and size (points) the font boxes show, of the caret's or the selected
    /// text; one the selected text does not agree on is `None`. `None` altogether outside a cell.
    fn cell_font_state(&self) -> Option<(Option<String>, Option<f64>)> {
        use nitro_xml_pptx::edit::cell_format::{default_font_px, shown_fonts};
        let (table, cell, range) = self.cell_text_at_caret()?;
        let fonts = shown_fonts(cell, range, default_font_px(table));
        let (face, px) = fonts.first()?.clone();
        let points = (px * 72.0 / 96.0 * 100.0).round() / 100.0;
        Some((
            fonts.iter().all(|(f, _)| *f == face).then_some(face),
            fonts
                .iter()
                .all(|(_, p)| (p - px).abs() < 1e-6)
                .then_some(points),
        ))
    }

    /// Remember a text box that Insert > Text Box just placed (it is the selection).
    fn note_fresh_box(&mut self, command: &str) {
        if command == "insert.text-box" {
            self.fresh_box = self.selected_ids.first().cloned();
        }
    }

    fn shape_clipboard_command(&mut self, id: &str) -> Result<OfficeEffect, String> {
        // Selection comes from the viewer (what is painted selected); a click on empty slide
        // clears it, so cut and paste never act on a stale shape.
        self.sync_editor_selection();
        match id {
            "home.copy" | "home.cut" => {
                let (text, clip) = self.selection_clip()?;
                if clip.is_empty() {
                    return Err("no shape selected".to_string());
                }
                self.text_clip = text.clone();
                self.shape_clip = clip;
                if id == "home.cut" {
                    // The cut shapes come back where they were on the first paste.
                    self.clip_nudge = 0;
                    self.dispatch_chrome("home.delete")?;
                    return Ok(OfficeEffect::Clipboard {
                        text,
                        changed: true,
                    });
                }
                self.clip_nudge = 1;
                Ok(OfficeEffect::Clipboard {
                    text,
                    changed: false,
                })
            }
            "home.paste" => {
                if self.shape_clip.is_empty() {
                    // Nothing copied from the deck: plain text goes into the selected shape.
                    return self.clipboard_command("home.paste", true);
                }
                let clip = self.shape_clip.clone();
                let nudge = f64::from(self.clip_nudge) * PASTE_STEP_PX;
                let edit = self
                    .edit
                    .as_mut()
                    .ok_or_else(|| "no edit session".to_string())?;
                edit.paste_clipboard_shapes(&clip, nudge)
                    .map_err(|e| e.to_string())?;
                self.clip_nudge += 1;
                self.pull_editor_selection();
                Ok(OfficeEffect::Applied)
            }
            _ => Err(format!("unknown clipboard command {id}")),
        }
    }

    /// Plain text and snapshots of the selected shapes, in slide order.
    fn selection_clip(
        &self,
    ) -> Result<(String, Vec<nitro_xml_pptx::edit::host::EditableElement>), String> {
        let edit = self
            .edit
            .as_ref()
            .ok_or_else(|| "no edit session".to_string())?;
        let slide = edit
            .session
            .host
            .slide(edit.selection.slide_index)
            .map_err(|e| e.to_string())?;
        let clip: Vec<_> = slide
            .elements
            .iter()
            .filter(|el| edit.selection.element_ids.contains(&el.id))
            .map(|el| slide.clip_copy(el))
            .collect();
        let text = clip
            .iter()
            .map(shape_plain)
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        Ok((text, clip))
    }

    /// Insert > Text Box left the box empty and the user clicked elsewhere: take it back out.
    /// Returns whether the box is still the selection (still being typed into).
    pub fn discard_fresh_box(&mut self) -> Result<(bool, bool), String> {
        let Some(id) = self.fresh_box.clone() else {
            return Ok((false, false));
        };
        self.sync_editor_selection();
        // The box is remembered by its session id; the viewer's selection has the painted one.
        let selected = self.editor_ids(self.active, &self.selected_ids.clone(), true);
        if selected == [id.clone()] {
            return Ok((false, true));
        }
        self.fresh_box = None;
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        let gone = edit
            .discard_empty_text_box(&id)
            .map_err(|e| e.to_string())?;
        if gone {
            self.pull_editor_selection();
        }
        Ok((gone, false))
    }

    fn shape_plain_target(&self) -> Result<(u32, String, String), String> {
        let edit = self
            .edit
            .as_ref()
            .ok_or_else(|| "no edit session".to_string())?;
        let slide = edit.selection.slide_index;
        let id = edit
            .selection
            .primary_id()
            .ok_or_else(|| "no shape".to_string())?
            .to_owned();
        let text = edit
            .session
            .host
            .slide(slide)
            .ok()
            .and_then(|s| s.elements.iter().find(|e| e.id == id))
            .map(shape_plain)
            .unwrap_or_default();
        Ok((slide, id, text))
    }

    fn set_shape_text(&mut self, slide: u32, id: &str, text: &str) -> Result<(), String> {
        let spec = serde_json::json!({
            "command": "setShapeText",
            "slideIndex": slide,
            "elementId": id,
            "text": text,
        });
        self.apply_raw_edit(&spec.to_string())?;
        Ok(())
    }

    /// `spec` with its `elementId` (a painted-deck id) as the edit session names that shape.
    fn geometry_spec_for_session(&mut self, spec: &str) -> Result<String, String> {
        let mut value: serde_json::Value =
            serde_json::from_str(spec).map_err(|e| format!("geometry edit is not JSON: {e}"))?;
        let slide = value
            .get("slideIndex")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| "geometry edit has no slideIndex".to_string())?;
        let painted = value
            .get("elementId")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        if let Some(painted) = painted {
            value["elementId"] = self.host_shape_id(slide as usize, &painted).into();
        }
        Ok(value.to_string())
    }

    /// The `patchShapeGeometry` specs of one gesture (a drag or an arrow press over several selected
    /// shapes) as ONE undo step. A single spec is just [`Self::apply_raw_edit`].
    pub fn apply_geometry_batch(&mut self, specs: &[String]) -> Result<OfficeEffect, String> {
        // A Ctrl+drag is one `duplicateShapesAt` spec, which names its shapes itself.
        if let [only] = specs {
            if crate::pptx_drag::is_duplicate_spec(only) {
                return self.apply_raw_edit(only);
            }
        }
        // A drag or nudge names shapes as the painted deck does; the session names one added this session otherwise.
        let specs = specs
            .iter()
            .map(|spec| self.geometry_spec_for_session(spec))
            .collect::<Result<Vec<String>, String>>()?;
        if let [only] = specs.as_slice() {
            return self.apply_raw_edit(only);
        }
        self.typing = None;
        self.cell_redo.clear();
        let mut parsed = Vec::with_capacity(specs.len());
        for spec in &specs {
            let (command, args) = crate::edit_spec::parse_edit_spec(spec)?;
            if command != "patchShapeGeometry" {
                return Err(format!(
                    "apply_geometry_batch: expected patchShapeGeometry, got {command}"
                ));
            }
            parsed.push((command, args));
        }
        if parsed.is_empty() {
            return Err("apply_geometry_batch: no edits".to_string());
        }
        self.sync_editor_selection();
        let (from, before) = (self.place_of(&parsed[0].1), self.history_position());
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        self.fit_edited = true;
        edit.dispatch_batch("patchShapeGeometry", &parsed)
            .map_err(|e| e.to_string())?;
        self.note_geometry(&parsed[0].1, from, before);
        self.notes_run = None;
        self.pull_editor_selection();
        Ok(OfficeEffect::Applied)
    }

    /// `duplicateShapesAt` `{slideIndex, shapes: [{elementId, x, y}]}`: a Ctrl+drag's copies, each placed with its
    /// top-left at `(x, y)`, as one undo step; the copies become the selection. The ids are the painted deck's.
    fn duplicate_shapes_at(&mut self, args: &serde_json::Value) -> Result<OfficeEffect, String> {
        let slide = args
            .get("slideIndex")
            .and_then(serde_json::Value::as_u64)
            .ok_or("duplicateShapesAt: slideIndex must be a number")?;
        if slide as usize != self.active {
            return Err(format!(
                "duplicateShapesAt: slide {slide} is not the shown slide {}",
                self.active
            ));
        }
        let shapes = args
            .get("shapes")
            .and_then(serde_json::Value::as_array)
            .ok_or("duplicateShapesAt: shapes must be a list")?;
        let mut placements = Vec::with_capacity(shapes.len());
        for shape in shapes {
            let id = shape
                .get("elementId")
                .and_then(serde_json::Value::as_str)
                .ok_or("duplicateShapesAt: a shape needs an elementId")?;
            let coord = |key: &str| {
                shape
                    .get(key)
                    .and_then(serde_json::Value::as_f64)
                    .ok_or_else(|| format!("duplicateShapesAt: a shape needs a numeric {key}"))
            };
            placements.push((
                self.host_shape_id(slide as usize, id),
                coord("x")?,
                coord("y")?,
            ));
        }
        self.sync_editor_selection();
        let before = self.history_position();
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.duplicate_shapes_at(&placements)
            .map_err(|e| e.to_string())?;
        self.note_command("home.duplicate", before)?;
        self.notes_run = None;
        self.pull_editor_selection();
        Ok(OfficeEffect::Applied)
    }

    pub fn apply_raw_edit(&mut self, spec: &str) -> Result<OfficeEffect, String> {
        self.typing = None;
        // A new edit ends the redo list: the cells' carets that went with it go too.
        self.cell_redo.clear();
        let (command, mut args) = crate::edit_spec::parse_edit_spec(spec)?;
        if command == "file.save" {
            return Ok(OfficeEffect::Save);
        }
        if command == "duplicateShapesAt" {
            return self.duplicate_shapes_at(&args);
        }
        // `merge: true` on `setNotesText` (notes-pane typing burst) folds the edit into the
        // previous notes edit on the same slide. It is a host hint, not a command argument.
        let merge_notes = command == "setNotesText"
            && args
                .as_object_mut()
                .and_then(|o| o.remove("merge"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        let notes_slide = args
            .get("slideIndex")
            .and_then(|v| v.as_u64())
            .map(|v| v as u32);
        self.sync_editor_selection();
        self.text_edited |= command == "setShapeText";
        self.fit_edited = true;
        let before = self.done_len();
        let (from, position) = (self.place_of(&args), self.history_position());
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.dispatch_command(&command, &args)
            .map_err(|e| e.to_string())?;
        if command == "patchShapeGeometry" {
            self.note_geometry(&args, from, position);
        }
        if command == "setNotesText" {
            let continues =
                merge_notes && notes_slide.is_some() && self.notes_run == notes_slide.zip(before);
            if continues {
                if let Some(edit) = self.edit.as_mut() {
                    edit.session.history.merge_last_into_previous();
                }
            }
            self.notes_run = notes_slide.zip(self.done_len());
        } else {
            self.notes_run = None;
        }
        self.pull_editor_selection();
        self.note_fresh_box(&command);
        Ok(OfficeEffect::Applied)
    }

    /// Slide Show data for `slide` (the position in the rail): its transition, build steps, the
    /// DOM element id of every build target and the speaker notes. After edits the slide's source
    /// part is looked up by path, so a reordered or duplicated slide keeps its own transition and
    /// builds; a slide without a source part (added this session) has none.
    pub fn slide_show(&mut self, slide: usize) -> Result<serde_json::Value, String> {
        let source = match self.edit.as_ref() {
            Some(edit) => {
                let s = edit.session.host.slide(slide as u32)?;
                match s.origin_part() {
                    Some(part) => Some(
                        self.pres
                            .slide_paths()
                            .iter()
                            .position(|p| p == part)
                            .ok_or_else(|| format!("slide part {part} is not in the package"))?,
                    ),
                    None => None,
                }
            }
            None => Some(slide),
        };
        let notes = self.notes_text(slide)?.unwrap_or_default();
        // Set Up Slide Show (#1443): how the player runs the show (loop, kiosk, timings, animations, range).
        let setup = match self.edit.as_ref() {
            Some(edit) => edit.session.host.current_show_setup().clone(),
            None => self.pres.show_setup(),
        };
        let mut out = serde_json::json!({
            "slide": slide,
            "notes": notes,
            "targets": {},
            "setup": setup,
        });
        let Some(idx) = source else {
            out["transition"] = serde_json::Value::Null;
            out["steps"] = serde_json::json!([]);
            out["debug"] = serde_json::json!([]);
            return Ok(out);
        };
        let s = self.pres.slide(idx).map_err(|e| e.to_string())?;
        let mut json = s.show.to_json();
        let targets: serde_json::Map<String, serde_json::Value> = s
            .elements
            .iter()
            .filter_map(|e| {
                e.shape_id
                    .as_ref()
                    .map(|id| (id.clone(), serde_json::json!(e.id)))
            })
            .collect();
        out["targets"] = serde_json::Value::Object(targets);
        out["transition"] = json["transition"].take();
        out["steps"] = json["steps"].take();
        out["debug"] = json["notes"].take();
        Ok(out)
    }

    /// Speaker notes of `slide` as the editor sees them (edits and undo included), else
    /// as parsed from the package. `None` when the slide has no notes text.
    pub fn notes_text(&mut self, slide: usize) -> Result<Option<String>, String> {
        if let Some(edit) = self.edit.as_ref() {
            return edit
                .session
                .host
                .slide(slide as u32)
                .map(|s| s.notes.clone());
        }
        self.pres
            .slide(slide)
            .map(|s| s.notes_text.clone())
            .map_err(|e| e.to_string())
    }

    /// Bring the painted deck up to the edit session: what a save would reopen to, keeping the
    /// edit session. Rebuilds only the slides the edit changed when it can prove that is the same
    /// view (see `pptx_incr`), else [`PptxState::refresh_view_full`].
    pub fn refresh_view(&mut self, original: &[u8]) -> Result<(), String> {
        match self.refresh_view_incremental(original) {
            Ok(true) => Ok(()),
            // Not an edit the incremental refresh proves the same: the full refresh rebuilds
            // everything.
            Ok(false) => {
                if let Some(incr) = self.incr.as_mut() {
                    incr.misses += 1;
                }
                self.refresh_view_full(original)
            }
            // It failed to build the slides: keep the reason (counted, see `incr_stats`), and let
            // the full refresh rebuild everything and report its own failure.
            Err(error) => {
                if let Some(incr) = self.incr.as_mut() {
                    incr.failed(error);
                }
                self.refresh_view_full(original)
            }
        }
    }

    /// Incremental refresh counters `(hits, misses, errors)` and the last build failure, for
    /// diagnostics and tests. `None` before the first edit session.
    #[cfg(test)]
    pub(crate) fn incr_stats(&self) -> Option<((u32, u32, u32), Option<String>)> {
        self.incr
            .as_ref()
            .map(|i| (i.stats().0, i.stats().1.map(str::to_owned)))
    }

    /// Splice the slides the edit changed into the view. `Ok(false)` leaves the view untouched
    /// and means the full refresh must run.
    fn refresh_view_incremental(&mut self, original: &[u8]) -> Result<bool, String> {
        let (Some(edit), Some(incr)) = (self.edit.as_ref(), self.incr.as_mut()) else {
            return Ok(false);
        };
        if !incr.is_over(original) {
            return Ok(false);
        }
        let host = &edit.session.host;
        let Some(plan) = incr.plan(host, self.pres.slide_paths(), original)? else {
            return Ok(false);
        };
        for (i, _) in &plan.parts {
            let links =
                nitro_xml_pptx::edit::slide_link::session_links(&host.slides[*i], &host.slides);
            self.pres.add_session_links(links);
        }
        let slides = crate::pptx_incr::parse_plan(&mut self.pres, &plan)?;
        // The view is rebuilt: nothing below fails.
        let texts_before = self.autofit_before_refresh();
        for (i, slide) in slides {
            self.pres.install_slide(i, slide);
            self.adopt_inherited_text(i);
        }
        if let (Some(edit), Some(incr)) = (self.edit.as_ref(), self.incr.as_mut()) {
            self.pres
                .keep_slide_xml(incr.commit(&edit.session.host, plan));
        }
        let selected = self.selected_ids.clone();
        let text_caret = self.text_caret.take();
        // The same view, rebuilt: a text edit in progress goes on (as in the full refresh below), so the caret's
        // paragraph still drives the Line Spacing check.
        let text_edit = self.text_edit;
        self.reset_transient_view_state();
        self.text_edit = text_edit && text_caret.is_some();
        self.settle_after_refresh(self.active, selected, text_caret, texts_before);
        Ok(true)
    }

    /// What a reopened view starts with: no drag, guides, text-edit outline or slide show.
    fn reset_transient_view_state(&mut self) {
        self.text_edit = false;
        self.presenting = false;
        self.drag = None;
        self.live = Vec::new();
        self.pending_edits = Vec::new();
        self.guides = Vec::new();
        self.desk_margin = crate::pptx::VIEW_MARGIN_PX;
    }

    /// Re-parse the painted deck from the bytes a save would produce, keeping the edit session.
    pub fn refresh_view_full(&mut self, original: &[u8]) -> Result<(), String> {
        let (bytes, save_ids) = self.save_bytes_reporting(original)?;
        let texts_before = self.autofit_before_refresh();
        let active = self.active;
        let selected = self.selected_ids.clone();
        let text_edit = self.text_edit;
        let vw = self.viewport_w;
        let vh = self.viewport_h;
        let scale = self.scale;
        let edit = self.edit.take();
        let interactive = self.interactive;
        let clip = self.text_clip.clone();
        let shape_clip = self.shape_clip.clone();
        let format_clip = self.format_clip.take();
        let clip_nudge = self.clip_nudge;
        let fresh_box = self.fresh_box.take();
        let fresh_slide = self.fresh_slide.take();
        let text_caret = self.text_caret.take();
        let typing = self.typing.take();
        let notes_run = self.notes_run.take();
        let mut incr = self.incr.take();
        let opened = Self::open(std::sync::Arc::<[u8]>::from(bytes));
        let mut next = match opened {
            Ok(state) => state,
            Err(e) => {
                self.edit = edit;
                self.text_caret = text_caret;
                self.typing = typing;
                self.notes_run = notes_run;
                self.incr = incr;
                return Err(e);
            }
        };
        // The reopened view keeps the refit bookkeeping (and any measurement in flight).
        next.sp_autofit = std::mem::take(&mut self.sp_autofit);
        next.refit_marks = std::mem::take(&mut self.refit_marks);
        next.refit_commits = self.refit_commits;
        next.measure_return = self.measure_return;
        next.edit = edit;
        if next.pres.slide(active).is_ok() {
            next.adopt_inherited_text(active);
        }
        // The view is now the save of this host: the slides' rebuilds start from there.
        if let (Some(edit), Some(incr)) = (next.edit.as_ref(), incr.as_mut()) {
            incr.rebase(&edit.session.host, save_ids.as_ref());
        }
        next.incr = incr;
        next.text_clip = clip;
        next.shape_clip = shape_clip;
        next.format_clip = format_clip;
        next.clip_nudge = clip_nudge;
        next.fresh_box = fresh_box;
        next.fresh_slide = fresh_slide;
        next.interactive = interactive;
        // The reopened view is still the same text edit: the caret stays in the shape, its outline stays dashed,
        // and an emptied placeholder keeps its prompt hidden until the user leaves.
        next.text_edit = text_edit;
        next.viewport_w = vw;
        next.viewport_h = vh;
        next.scale = scale;
        next.typing = typing;
        next.notes_run = notes_run;
        next.settle_after_refresh(active, selected, text_caret, texts_before);
        *self = next;
        Ok(())
    }

    /// The last steps of a refresh, over the rebuilt view: keep the active slide, selection and
    /// caret, and ask the shapes whose text changed for a measurement.
    fn settle_after_refresh(
        &mut self,
        active: usize,
        selected: Vec<String>,
        text_caret: Option<crate::pptx::PptxTextCaret>,
        (texts_before, text_edited): FitBefore,
    ) {
        let n = self.pres.slide_count();
        if n > 0 {
            self.active = active.min(n - 1);
        }
        self.selected_ids = self.editor_ids(self.active, &selected, false);
        self.text_caret = text_caret.and_then(|mut tc| {
            let slide = self.active as u32;
            let len = self
                .shape_text_on_slide(slide, &tc.shape_id)?
                .chars()
                .count();
            tc.offset = tc.offset.min(len);
            Some(tc)
        });
        // Upstream refits an `a:spAutoFit` box when a text edit commits: ask the shapes whose
        // text just changed for a measurement (the painter queues the read, the host applies it).
        if texts_before.is_empty() {
            return;
        }
        let done = self.done_len().unwrap_or(0);
        for now in self.autofit_texts() {
            let edited = texts_before
                .iter()
                .any(|before| before.id == now.id && before.wants_refit(&now, text_edited));
            if !edited {
                continue;
            }
            self.sp_autofit
                .slide_mut(self.active)
                .request_refit(&now.id);
            self.refit_marks
                .insert((self.active, now.id), (done, now.text));
        }
    }

    /// The autofit shapes as painted before a refresh, when the edit it shows can change how their text fits; else none.
    fn autofit_before_refresh(&mut self) -> FitBefore {
        let text_edited = std::mem::take(&mut self.text_edited);
        let edited = std::mem::take(&mut self.fit_edited);
        let shapes = if text_edited || edited {
            self.autofit_texts()
        } else {
            Vec::new()
        };
        (shapes, text_edited)
    }

    /// The active slide's shapes with text, as painted.
    fn autofit_texts(&mut self) -> Vec<FitText> {
        let Ok(slide) = self.pres.slide(self.active) else {
            return Vec::new();
        };
        let count = slide.elements.len();
        slide
            .elements
            .iter()
            .filter_map(|el| FitText::of(el, count))
            .collect()
    }

    /// Write each measured `a:spAutoFit` height and `a:normAutofit` text scale into the model. When the text edit that asked
    /// for it is still the newest history step the height folds into that step, so one Ctrl+Z
    /// reverts both; otherwise (another edit ran first) it is its own step, never dropped, so a
    /// save never carries a stale `a:ext/@cy`. Returns the applied edit specs.
    pub(crate) fn commit_resolved_refits(&mut self) -> Result<Vec<String>, String> {
        self.keep_repeat(Self::commit_refits)
    }

    fn commit_refits(&mut self) -> Result<Vec<String>, String> {
        let mut specs = Vec::new();
        for (slide, id, change) in self.sp_autofit.take_resolved() {
            let mark = self.refit_marks.remove(&(slide, id.clone()));
            // Painted ids are positions: a delete or reorder since the request can leave the
            // id on another shape. Only the shape that still holds the measured text is resized.
            let same_shape = match (&mark, self.pres.slide(slide)) {
                (Some((_, text)), Ok(painted)) => painted
                    .elements
                    .iter()
                    .any(|el| el.id == id && el.text.as_deref().unwrap_or_default() == text),
                _ => false,
            };
            if !same_shape {
                continue;
            }
            let host_id = self
                .editor_ids(slide, std::slice::from_ref(&id), true)
                .pop()
                .unwrap_or_else(|| id.clone());
            let exists = self
                .edit
                .as_ref()
                .and_then(|e| e.session.host.slide(slide as u32).ok())
                .is_some_and(|s| s.elements.iter().any(|el| el.id == host_id));
            if !exists {
                continue;
            }
            let spec = match change {
                Refit::Height(height) => serde_json::json!({
                    "command": "patchShapeGeometry",
                    "slideIndex": slide,
                    "elementId": host_id,
                    "height": height,
                }),
                Refit::Scale(font, line) => serde_json::json!({
                    "command": "setShapeAutofit",
                    "slideIndex": slide,
                    "elementId": host_id,
                    "mode": "normal",
                    "fontScale": font,
                    "lnSpcReduction": line,
                }),
            }
            .to_string();
            let folds = mark
                .as_ref()
                .is_some_and(|(done, _)| self.done_len() == Some(*done));
            // `apply_raw_edit` ends a typing run; the refit is part of it, so the run goes on.
            let typing = self.typing.take();
            let applied = self.apply_raw_edit(&spec);
            self.typing = typing;
            self.fit_edited = false;
            applied?;
            if folds {
                if let Some(edit) = self.edit.as_mut() {
                    edit.session.history.merge_last_into_previous();
                }
            }
            if let (Refit::Scale(..), Some((_, text))) = (change, mark) {
                // The next measurement, at this scale, says whether it was the right one.
                self.sp_autofit.slide_mut(slide).continue_refit(&id);
                self.refit_marks
                    .insert((slide, id), (self.done_len().unwrap_or(0), text));
            }
            self.refit_commits += 1;
            specs.push(spec);
        }
        Ok(specs)
    }

    /// Show slide `index` for a measurement paint (see `pptx-measure-slide`), remembering the
    /// slide to return to. Selection and caret are left alone.
    pub(crate) fn begin_measure_slide(&mut self, index: usize) {
        if index < self.pres.slide_count() {
            self.measure_return.get_or_insert(self.active);
            self.active = index;
        }
    }

    pub(crate) fn end_measure_slide(&mut self) {
        if let Some(back) = self.measure_return.take() {
            self.active = back;
        }
    }

    /// One key: typing edits the selected shape's text, corrected as it is typed when AutoCorrect is on.
    pub fn type_key(
        &mut self,
        key: &str,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
    ) -> Result<bool, String> {
        let typing = !(ctrl || meta || alt);
        if self.autocorrect.is_none() || !typing {
            return self.type_plain_key(key, ctrl, meta, alt, shift);
        }
        // Characters folded into one key land as if typed one by one: each one that could ask for a correction ends a
        // piece, so the correction is made before what was typed after it.
        if let Some(run) = key.strip_prefix("text:").filter(|r| r.chars().count() > 1) {
            let mut piece = String::from("text:");
            let last = run.chars().count() - 1;
            for (i, c) in run.chars().enumerate() {
                piece.push(c);
                if i == last || c.is_whitespace() || c.is_ascii_punctuation() {
                    if !self.type_plain_key(&piece, false, false, false, shift)? {
                        return Ok(false);
                    }
                    self.autocorrect_typed()?;
                    piece.truncate("text:".len());
                }
            }
            return Ok(true);
        }
        let handled = self.type_plain_key(key, ctrl, meta, alt, shift)?;
        if handled && (key == "Enter" || key.chars().count() == 1 || key.starts_with("text:")) {
            self.autocorrect_typed()?;
        }
        Ok(handled)
    }

    /// Correct what the character just typed ended: the word before it, a straight quote, a list marker at the start of the
    /// paragraph. The correction is an undo step of its own, so one Ctrl+Z takes it back and keeps the typing. Returns
    /// whether something was corrected.
    pub(crate) fn autocorrect_typed(&mut self) -> Result<bool, String> {
        use nitro_xml_pptx::autocorrect::{correct, list_start};
        let Some((opts, slide, id, caret, text)) = self.autocorrect_place() else {
            return Ok(false);
        };
        if let Some(list) = list_start(&text, caret, &opts) {
            if self.start_list(slide, &id, &text, &list)? {
                return Ok(true);
            }
        }
        match correct(&text, caret, &opts) {
            Some(fix) => self.make_fix(slide, &id, caret, &text, &fix).map(|()| true),
            None => Ok(false),
        }
    }

    /// Tab leaves a table cell: the word at its caret is done, though nothing was typed after it.
    fn autocorrect_cell_end(&mut self) -> Result<(), String> {
        let Some((opts, slide, id, caret, text)) = self.autocorrect_place() else {
            return Ok(());
        };
        // Only the text just typed: Tab through a finished table corrects nothing.
        let typed = self.typing.as_ref().is_some_and(|t| {
            t.kind == "ins"
                && t.shape_id == id
                && t.offset == caret
                && Some(t.done_len) == self.done_len()
        });
        match nitro_xml_pptx::autocorrect::correct_at_end(&text, caret, &opts) {
            Some(fix) if typed => self.make_fix(slide, &id, caret, &text, &fix),
            _ => Ok(()),
        }
    }

    /// The settings, slide, shape (or cell), caret and text AutoCorrect looks at; `None` when it is off or there is no
    /// text caret, and in an equation, whose text is not prose.
    #[allow(clippy::type_complexity)]
    fn autocorrect_place(
        &self,
    ) -> Option<(
        nitro_xml_pptx::autocorrect::Options,
        u32,
        String,
        usize,
        Vec<char>,
    )> {
        let opts = self.autocorrect.clone()?;
        let caret = self.text_caret.as_ref()?;
        let edit = self.edit.as_ref()?;
        let slide = edit.selection.slide_index;
        let equation = edit.session.host.slide(slide).ok().is_some_and(|s| {
            s.elements
                .iter()
                .any(|e| e.id == caret.shape_id && e.equation.is_some())
        });
        if equation {
            return None;
        }
        let text = self.shape_text_on_slide(slide, &caret.shape_id)?;
        Some((
            opts,
            slide,
            caret.shape_id.clone(),
            caret.offset,
            text.chars().collect(),
        ))
    }

    fn make_fix(
        &mut self,
        slide: u32,
        id: &str,
        caret: usize,
        text: &[char],
        fix: &nitro_xml_pptx::autocorrect::Fix,
    ) -> Result<(), String> {
        let with = fix.with.chars();
        let new_text: String = text[..fix.from]
            .iter()
            .copied()
            .chain(with.clone())
            .chain(text[fix.to..].iter().copied())
            .collect();
        let after = caret - (fix.to - fix.from) + with.count();
        self.write_text(slide, id, &new_text)?;
        self.autocorrected(id, caret, after, "AutoCorrect");
        Ok(())
    }

    /// The last step is a correction made at caret `before`, which left the caret at `after`.
    fn autocorrected(&mut self, id: &str, before: usize, after: usize, label: &str) {
        if let Some(edit) = self.edit.as_mut() {
            edit.session.history.relabel_last(label);
            // A format held for the next typed text (Ctrl+B with no word at the caret) moves with the caret.
            if edit.commands.pending_style_at(id, before).is_some() {
                edit.commands.pending_follows_typing(after);
            }
        }
        let place = |offset: usize| crate::pptx::PptxTextCaret {
            shape_id: id.to_owned(),
            offset,
        };
        self.typing = None;
        self.mark_cell_edit(place(before), place(after), false);
        self.text_caret = Some(place(after));
    }

    /// "* " or "1. " typed at the start of a paragraph: the characters go and the paragraph gets the marker, in one undo
    /// step. `false`, with nothing changed, where the paragraph has such a marker already or takes none.
    fn start_list(
        &mut self,
        slide: u32,
        id: &str,
        text: &[char],
        list: &nitro_xml_pptx::autocorrect::ListStart,
    ) -> Result<bool, String> {
        use nitro_xml_pptx::autocorrect::Marker;
        let paragraph = text[..list.at].iter().filter(|c| **c == '\n').count() as u32;
        let (command, value, blocked): (_, _, &[&str]) = match list.marker {
            Marker::Bullet(c) => ("home.bullets", c, &["home.bullets", "home.numbering"]),
            Marker::Number(scheme) => ("home.numbering", scheme, &["home.numbering"]),
        };
        let cell = split_cell_id(id).map(|(_, row, col)| (row, col));
        let has: Vec<&str> = match cell {
            Some(_) => {
                let (bullets, numbering) = self.cell_list_state().unwrap_or_default();
                [("home.bullets", bullets), ("home.numbering", numbering)]
                    .into_iter()
                    .filter_map(|(name, on)| on.then_some(name))
                    .collect()
            }
            None => self
                .edit
                .as_ref()
                .map(|e| {
                    nitro_xml_pptx::editor::pressed_commands_many(
                        &e.session,
                        slide,
                        &[id],
                        Some((paragraph, paragraph)),
                    )
                })
                .unwrap_or_default(),
        };
        if blocked.iter().any(|b| has.contains(b)) {
            return Ok(false);
        }
        let mut args = serde_json::json!({ "fromParagraph": paragraph, "toParagraph": paragraph });
        match cell {
            // A cell takes the plain marker of the button.
            Some((row, col)) => {
                args["cellRow"] = serde_json::json!(row);
                args["cellCol"] = serde_json::json!(col);
            }
            None => args["value"] = serde_json::json!(value),
        }
        let before = self.done_len();
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        // A paragraph that takes no marker keeps the typed characters.
        if edit.dispatch_command(command, &args).is_err() || self.done_len() == before {
            return Ok(false);
        }
        let rest: String = text[..list.at]
            .iter()
            .chain(&text[list.at + list.prefix..])
            .collect();
        self.write_text(slide, id, &rest)?;
        if let Some(edit) = self.edit.as_mut() {
            edit.session.history.merge_last_into_previous();
        }
        self.autocorrected(id, list.at + list.prefix, list.at, "AutoFormat");
        Ok(true)
    }

    /// Printable keys and Backspace/Delete edit the selected shape's text.
    fn type_plain_key(
        &mut self,
        key: &str,
        ctrl: bool,
        meta: bool,
        alt: bool,
        shift: bool,
    ) -> Result<bool, String> {
        if !meta && key.starts_with("Arrow") {
            // Plain arrows nudge, Shift+Arrow resizes, Alt+Left / Alt+Right rotate; any other mix is not ours.
            // Resize and rotate act on the selected shapes only (no slide turning) and never while text is edited,
            // where Shift+Arrow extends the text selection.
            #[derive(Clone, Copy, PartialEq)]
            enum Mode {
                Nudge,
                Resize,
                Rotate,
            }
            let mode = match (shift, alt) {
                (false, false) => Mode::Nudge,
                (true, false) => Mode::Resize,
                (false, true) if !ctrl => Mode::Rotate,
                _ => return Ok(false),
            };
            if mode != Mode::Nudge && self.text_edit {
                return Ok(false);
            }
            // `ArrowRight*3`: the loader folds arrow presses that piled up behind a slow commit into one key.
            // Each press is still its own edit (own undo step), exactly as if the keys had arrived one by one.
            let (key, reps) = match key.split_once('*') {
                None => (key, 1),
                Some((k, n)) => match n.parse::<usize>() {
                    Ok(n) if n > 1 => (k, n),
                    _ => return Ok(false),
                },
            };
            let aimed = |this: &mut Self, presses: usize| match mode {
                Mode::Nudge => this.nudge_by(key, ctrl, presses),
                Mode::Resize => this.resize_by(key, ctrl, presses),
                Mode::Rotate => this.rotate_by(key, presses),
            };
            if reps > 1 {
                // The view is not rebuilt between presses, so press `i` is aimed `i` steps from where it stands.
                for i in 1..=reps {
                    let Some(specs) = aimed(self, i) else {
                        return Ok(false);
                    };
                    self.apply_geometry_batch(&specs)?;
                }
                return Ok(true);
            }
            if mode != Mode::Nudge {
                let Some(specs) = aimed(self, 1) else {
                    return Ok(false);
                };
                self.apply_geometry_batch(&specs)?;
                return Ok(true);
            }
            let Some(specs) = self.nudge(key, ctrl) else {
                // Nothing to nudge: Left/Right keep turning slides.
                let step: isize = match key {
                    "ArrowRight" => 1,
                    "ArrowLeft" => -1,
                    _ => return Ok(false),
                };
                let next = self.active.saturating_add_signed(step);
                if next == self.active || self.set_active_slide(next).is_err() {
                    return Ok(false);
                }
                return Ok(true);
            };
            self.apply_geometry_batch(&specs)?;
            return Ok(true);
        }
        // Enter inserts a paragraph break (`\n` in the flat shape text, #527): the caret
        // wrapper already treats it as typing, but `edit_plain` drops it, so pasting two
        // paragraphs used to concatenate them — and undo them one character at a time.
        let is_enter = key == "Enter";
        // The loader folds characters typed while an earlier key is still in flight into one `text:` key (a name
        // no real key has); it lands exactly as the same characters typed one by one: one undo run, the caret
        // after the last of them.
        let run = key
            .strip_prefix("text:")
            .filter(|t| !t.is_empty() && t.chars().all(|c| !c.is_control() || c == '\t'));
        if ctrl || meta || alt || (!is_text_key(key) && !is_enter && run.is_none()) {
            return Ok(false);
        }
        // Keys only ever edit the shape that is selected: with nothing selected they do nothing, as in PowerPoint
        // (the first shape of the slide, usually its title, must never take them).
        self.sync_editor_selection();
        if !is_enter && !matches!(key, "Backspace" | "Delete") {
            self.enter_fresh_slide_title();
        }
        let (slide, id, text) = {
            let edit = self
                .edit
                .as_ref()
                .ok_or_else(|| "no edit session".to_string())?;
            let slide = edit.selection.slide_index;
            let Some(id) = edit.selection.primary_id().map(str::to_owned) else {
                return Ok(false);
            };
            let target = edit
                .session
                .host
                .slide(slide)
                .ok()
                .and_then(|s| s.elements.iter().find(|e| e.id == id));
            if target.is_some_and(|e| e.type_ == "table") {
                // A table takes the key in the cell the caret is in (clicked, or Tab moved to). With the table selected
                // as a whole there is no such cell, and the key does nothing: it is never an edit of a cell nobody picked.
                let Some(cell) = self
                    .text_caret
                    .as_ref()
                    .map(|tc| tc.shape_id.as_str())
                    .filter(|c| split_cell_id(c).is_some_and(|(t, ..)| t == id))
                    .map(str::to_owned)
                else {
                    return Ok(false);
                };
                let text = self
                    .shape_text_on_slide(slide, &cell)
                    .ok_or_else(|| format!("table_cell_range: the table has no cell {cell}"))?;
                (slide, cell, text)
            } else {
                // A picture, chart or group has no text body: typing is not an edit there, so the
                // key goes unhandled and the selection stays (no `text_body_missing` rollback).
                if target.is_some_and(|e| !e.text_body) {
                    return Ok(false);
                }
                let text = target.map(shape_plain).unwrap_or_default();
                (slide, id, text)
            }
        };
        // Use text_caret position for this shape; fall back to end of text (#561 insertion fix).
        let caret_cp = self
            .text_caret
            .as_ref()
            .filter(|tc| tc.shape_id == id)
            .map(|tc| tc.offset)
            .unwrap_or_else(|| text.chars().count());
        let byte_off = text
            .char_indices()
            .nth(caret_cp)
            .map(|(i, _)| i)
            .unwrap_or(text.len());
        let (kind, next) = if is_enter {
            // The text the key leaves behind is not used: Enter goes through the paste command, which keeps the
            // properties (list level, bullet, alignment) of the paragraph being split on both halves.
            // A table cell holds flat text, so there the break goes into the text itself.
            let mut s = String::new();
            if split_cell_id(&id).is_some() {
                s = text.clone();
                s.insert(byte_off, if shift { LINE_BREAK } else { '\n' });
            }
            ("ins", s)
        } else if let Some(typed) = run {
            let mut s = text.clone();
            s.insert_str(byte_off, typed);
            ("ins", s)
        } else {
            let Some(next) = edit_plain(&text, byte_off, key) else {
                return Ok(false);
            };
            (
                if matches!(key, "Backspace" | "Delete") {
                    "del"
                } else {
                    "ins"
                },
                next,
            )
        };
        let new_cp = match key {
            "Backspace" => caret_cp.saturating_sub(1),
            "Delete" => caret_cp.min(next.chars().count()),
            _ if run.is_some() => caret_cp + run.map_or(0, |t| t.chars().count()),
            _ => caret_cp + 1,
        };
        // Consecutive typing / deleting in the same shape at the adjacent caret folds
        // into one undo step, mirroring the docx `Typing` tracker (#527).
        let continues = self.typing.as_ref().is_some_and(|t| {
            t.kind == kind
                && t.shape_id == id
                && t.offset == caret_cp
                && Some(t.done_len) == self.done_len()
        });
        let id_for_caret = id.clone();
        if is_enter && split_cell_id(&id).is_none() {
            // Shift+Enter is a manual line break (`a:br`) inside the paragraph, not a new paragraph.
            let editing = self.text_edit;
            self.split_paragraph(slide, &id, caret_cp, if shift { "\u{b}" } else { "\n" })?;
            if shift {
                // The break leaves the text in edit (the caret is set below): the empty line after it is painted
                // only while the text is edited.
                self.text_edit = editing;
            }
        } else {
            self.write_text(slide, &id, &next)?;
        }
        if continues {
            if let Some(edit) = self.edit.as_mut() {
                edit.session.history.merge_last_into_previous();
            }
        }
        let in_cell = split_cell_id(&id).is_some();
        if in_cell {
            let before = crate::pptx::PptxTextCaret {
                shape_id: id_for_caret.clone(),
                offset: caret_cp,
            };
            let after = crate::pptx::PptxTextCaret {
                shape_id: id_for_caret.clone(),
                offset: new_cp,
            };
            self.mark_cell_edit(before, after, continues);
        }
        // A character format held for the caret (Ctrl+B at a word edge) goes on the text just typed, in the same undo
        // step as the typing. Enter and Shift+Enter take it along to the line they open; deleting moves the caret off it,
        // and it is dropped there.
        if kind == "ins" && !is_enter {
            self.format_typed_text(slide, &id_for_caret, caret_cp, new_cp)?;
        } else if let Some(edit) = self.edit.as_mut() {
            if is_enter
                && edit
                    .commands
                    .pending_style_at(&id_for_caret, caret_cp)
                    .is_some()
            {
                edit.commands.pending_follows_typing(new_cp);
            }
            edit.commands.caret_moved_to(&id_for_caret, new_cp);
        }
        self.ribbon_selection = None;
        self.text_caret = Some(crate::pptx::PptxTextCaret {
            shape_id: id_for_caret,
            offset: new_cp,
        });
        self.typing = Some(PptxTyping {
            kind,
            shape_id: id,
            offset: new_cp,
            done_len: self.done_len().unwrap_or(0),
        });
        Ok(true)
    }

    /// Text was typed at `from..to` of shape `id`: when a character format is held for that caret (Ctrl+B with no
    /// word under the caret), the typed text takes it, folded into the typing's own undo step (one Ctrl+Z takes both),
    /// and the held format moves on with the caret so the next character takes it too. A caret that is somewhere else
    /// drops the held format.
    fn format_typed_text(
        &mut self,
        slide: u32,
        id: &str,
        from: usize,
        to: usize,
    ) -> Result<(), String> {
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        let Some(style) = edit.commands.pending_style_at(id, from).cloned() else {
            edit.commands.caret_moved_to(id, to);
            return Ok(());
        };
        let mut args = Value::Object(style);
        args["slideIndex"] = serde_json::json!(slide);
        args["from"] = serde_json::json!(from);
        args["to"] = serde_json::json!(to);
        // A table cell takes it through its own command: the cell is named by table, row and column.
        let command = match split_cell_id(id) {
            Some((table, row, col)) => {
                args["elementId"] = serde_json::json!(table);
                args["row"] = serde_json::json!(row);
                args["col"] = serde_json::json!(col);
                "setCellRangeStyle"
            }
            None => {
                args["elementId"] = serde_json::json!(id);
                "setShapeRangeStyle"
            }
        };
        edit.dispatch_command(command, &args)
            .map_err(|e| e.to_string())?;
        edit.session.history.merge_last_into_previous();
        edit.commands.pending_follows_typing(to);
        Ok(())
    }

    /// Enter at code point `at` of a shape's text: a paragraph break (`brk` is `\n`), or with Shift a manual line
    /// break (`\u{b}`, an `a:br`). The paste command does the splitting, so both halves keep the `a:pPr` (list level,
    /// bullet, alignment) of the paragraph that was split.
    fn split_paragraph(
        &mut self,
        slide: u32,
        id: &str,
        at: usize,
        brk: &str,
    ) -> Result<(), String> {
        self.typing = None;
        self.text_edited = true;
        let args = serde_json::json!({
            "slideIndex": slide, "elementId": id, "offset": at, "text": brk,
        });
        let edit = self
            .edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?;
        edit.dispatch_command("pasteText", &args)
            .map_err(|e| e.to_string())?;
        // It is typing, and the text typed next folds into its step.
        edit.session.history.relabel_last("Typing");
        self.notes_run = None;
        self.pull_editor_selection();
        Ok(())
    }

    fn done_len(&self) -> Option<usize> {
        self.edit.as_ref().map(|e| e.session.history.done().len())
    }

    /// Replace the range [min(off1,off2), max(off1,off2)) in a shape's text with `ch`,
    /// atomically as a single undo step (#561).
    /// Returns the new caret position `[shape_id, from+1]`.
    pub(crate) fn replace_range_with_char(
        &mut self,
        shape_id: &str,
        off1: usize,
        off2: usize,
        ch: char,
    ) -> Result<serde_json::Value, String> {
        self.replace_range_with_text(shape_id, off1, off2, &ch.to_string())
    }

    /// Replace the code-point range with `insert` as one undo step (typing and spelling fixes).
    pub(crate) fn replace_range_with_text(
        &mut self,
        shape_id: &str,
        off1: usize,
        off2: usize,
        insert: &str,
    ) -> Result<serde_json::Value, String> {
        let slide = self
            .edit
            .as_ref()
            .map(|e| e.selection.slide_index)
            .unwrap_or(self.active as u32);
        let painted = shape_id;
        let host = self.host_shape_id(slide as usize, painted);
        let shape_id = host.as_str();
        let text = self
            .shape_text_on_slide(slide, shape_id)
            .ok_or_else(|| format!("shape {} not found", shape_id))?;
        let cps: Vec<char> = text.chars().collect();
        let from = off1.min(off2).min(cps.len());
        let to = off1.max(off2).min(cps.len());
        let new_text: String = cps[..from]
            .iter()
            .copied()
            .chain(insert.chars())
            .chain(cps[to..].iter().copied())
            .collect();
        self.write_text(slide, shape_id, &new_text)?;
        let new_offset = from + insert.chars().count();
        let after = crate::pptx::PptxTextCaret {
            shape_id: shape_id.to_owned(),
            offset: new_offset,
        };
        if split_cell_id(shape_id).is_some() {
            let before = crate::pptx::PptxTextCaret {
                shape_id: shape_id.to_owned(),
                offset: off1.min(off2).min(cps.len()),
            };
            self.mark_cell_edit(before, after.clone(), false);
        }
        self.text_caret = Some(after);
        Ok(serde_json::json!([painted, new_offset]))
    }

    /// Paste `text` as one `pasteText` command (one undo step): it replaces the code-point range
    /// `from..to` of a shape's text, or goes in at `from`. `at` is the viewer's `(shape, from, to)`;
    /// without it the engine's own text caret is used. Returns the caret after the text as
    /// `[shape_id, offset]` and the number of control characters removed. Refusals come back as
    /// `code: message`.
    pub(crate) fn paste_text(
        &mut self,
        at: Option<(&str, usize, Option<usize>)>,
        text: &str,
    ) -> Result<(serde_json::Value, usize), String> {
        let pasted = nitro_xml_pptx::edit::paste::paste_lines(text).map_err(|e| e.to_string())?;
        self.typing = None;
        self.cell_redo.clear();
        self.sync_editor_selection();
        let slide = self
            .edit
            .as_ref()
            .map(|e| e.selection.slide_index)
            .ok_or_else(|| "no edit session".to_string())?;
        let (painted, from, to) = match at {
            Some((id, from, to)) => (id.to_owned(), from, to),
            None => {
                let (shape, offset) = self
                    .text_caret
                    .as_ref()
                    .map(|tc| (tc.shape_id.clone(), tc.offset))
                    .ok_or_else(|| {
                        "paste_bad_range: there is no text caret to paste at".to_string()
                    })?;
                (self.painted_shape_id(slide as usize, &shape), offset, None)
            }
        };
        let host = self.host_shape_id(slide as usize, &painted);
        let mut args = match split_cell_id(&host) {
            Some((table, row, col)) => serde_json::json!({
                "slideIndex": slide, "elementId": table, "row": row, "col": col,
                "offset": from, "text": text,
            }),
            None => serde_json::json!({
                "slideIndex": slide, "elementId": host, "offset": from, "text": text,
            }),
        };
        if let (Some(to), Some(obj)) = (to, args.as_object_mut()) {
            obj.insert("endOffset".into(), to.into());
        }
        self.text_edited = true;
        self.edit
            .as_mut()
            .ok_or_else(|| "no edit session".to_string())?
            .dispatch_command("pasteText", &args)
            .map_err(|e| match e {
                nitro_xml::opc::edit::EditError::Rollback {
                    cause,
                    code: Some(_),
                    ..
                } => cause,
                e => {
                    let e = e.to_string();
                    // A merged cell is a refused paste target; the viewer reports `paste_*` codes without failing.
                    match cell_refusal(&e) {
                        Some((_, message)) => format!("paste_bad_target: {message}"),
                        None => e,
                    }
                }
            })?;
        self.notes_run = None;
        self.pull_editor_selection();
        let offset = from.min(to.unwrap_or(from)) + pasted.char_count();
        let after = crate::pptx::PptxTextCaret {
            shape_id: host,
            offset,
        };
        if split_cell_id(&after.shape_id).is_some() {
            let before = crate::pptx::PptxTextCaret {
                shape_id: after.shape_id.clone(),
                offset: from.min(to.unwrap_or(from)),
            };
            self.mark_cell_edit(before, after.clone(), false);
        }
        self.text_caret = Some(after);
        Ok((serde_json::json!([painted, offset]), pasted.removed))
    }

    pub fn ribbon_html(&self) -> String {
        let Some(edit) = &self.edit else {
            return String::new();
        };
        // The viewer's selection is the source of truth; the editor only mirrors it when a command runs.
        // The list buttons read the paragraphs the caret or selection touches (every paragraph of a selected shape).
        let paragraphs = self.touched_paragraphs();
        // The engine names a shape inserted in this session (a picture, a table) differently from the painted deck:
        // read the ribbon state from the session's own ids (#1287).
        let host_ids = self.selected_session_ids();
        let selected: Vec<&str> = host_ids.iter().map(String::as_str).collect();
        let mut pressed = nitro_xml_pptx::editor::pressed_commands_many(
            &edit.session,
            self.active as u32,
            &selected,
            paragraphs,
        );
        // In a table cell the list buttons read the cell's paragraphs the caret or selection touches.
        if let Some((bullets, numbering)) = self.cell_list_state() {
            pressed.retain(|id| !matches!(*id, "home.bullets" | "home.numbering"));
            if bullets {
                pressed.push("home.bullets");
            }
            if numbering {
                pressed.push("home.numbering");
            }
        }
        let to_slide = edit.commands.align_to_slide();
        let mut toggles: Vec<(&str, bool)> = PRESSABLE
            .iter()
            .map(|id| (*id, pressed.contains(id)))
            .collect();
        // The list buttons read as pressed when every selected paragraph shows that kind of marker, inherited or not.
        for id in ["home.bullets", "home.numbering"] {
            toggles.push((id, pressed.contains(&id)));
        }
        // In a table cell Bold, Italic and their like read the caret's or the selected text.
        if let Some((_, cell, range)) = self.cell_text_at_caret() {
            for (id, on) in &mut toggles {
                if let Some(has) = nitro_xml_pptx::edit::cell_format::mark_pressed(cell, range, id)
                {
                    *on = has;
                }
            }
        }
        // A character format held for the next typed text reads as pressed (and, held off over bold text, as released).
        if let Some(held) = edit.commands.pending_run_format() {
            for (id, on) in &mut toggles {
                if let Some(held_on) = held.pressed(id) {
                    *on = held_on;
                }
            }
        }
        toggles.push(("arrange.align-to-slide", to_slide));
        toggles.push(("arrange.align-to-selection", !to_slide));
        let hidden = nitro_xml_pptx::editor::hidden_slide_indexes(&edit.session);
        toggles.push(("home.hide-slide", hidden.contains(&self.active)));
        toggles.push((
            "slideshow.use-timings",
            edit.session.host.current_show_setup().timings,
        ));
        // Merge Cells needs a range of more than one cell; Split Cells needs the caret in a merged cell.
        let merge_enabled = self.selected_cell_range().is_some_and(|r| r.is_multi());
        let split_span = self.caret_merge_span();
        // Shape Format > Size: the selected shapes' shared height, width and rotation, and whether all are locked.
        let size = nitro_xml_pptx::editor::format::size_state(
            &edit.session,
            self.active as u32,
            &selected,
        );
        toggles.push(("format.lock-aspect", size.locked));
        let mut items = vec![
            RibbonItem {
                id: "file.save",
                label: "Save",
                enabled: true,
            },
            RibbonItem {
                id: "edit.undo",
                label: "Undo",
                enabled: edit.can_undo(),
            },
            RibbonItem {
                id: "edit.redo",
                label: "Redo",
                enabled: edit.can_redo(),
            },
            RibbonItem {
                id: "home.cut",
                label: "Cut",
                enabled: true,
            },
            RibbonItem {
                id: "home.copy",
                label: "Copy",
                enabled: true,
            },
            RibbonItem {
                id: "home.paste",
                label: "Paste",
                enabled: true,
            },
            RibbonItem {
                id: "home.format-painter",
                label: "Format Painter",
                enabled: true,
            },
            RibbonItem {
                id: "home.bold",
                label: "Bold",
                enabled: true,
            },
            RibbonItem {
                id: "home.italic",
                label: "Italic",
                enabled: true,
            },
            RibbonItem {
                id: "home.underline",
                label: "Underline",
                enabled: true,
            },
            RibbonItem {
                id: "home.strikethrough",
                label: "Strikethrough",
                enabled: true,
            },
            RibbonItem {
                id: "home.double-strike",
                label: "Double Strikethrough",
                enabled: true,
            },
            RibbonItem {
                id: "home.small-caps",
                label: "Small Caps",
                enabled: true,
            },
            RibbonItem {
                id: "home.caps",
                label: "All Caps",
                enabled: true,
            },
            RibbonItem {
                id: "home.align-left",
                label: "Align Left",
                enabled: true,
            },
            RibbonItem {
                id: "home.align-center",
                label: "Center",
                enabled: true,
            },
            RibbonItem {
                id: "home.align-right",
                label: "Align Right",
                enabled: true,
            },
            RibbonItem {
                id: "home.align-justify",
                label: "Justify",
                enabled: true,
            },
            RibbonItem {
                id: "home.bullets",
                label: "Bullets",
                enabled: true,
            },
            RibbonItem {
                id: "home.numbering",
                label: "Numbering",
                enabled: true,
            },
            RibbonItem {
                id: "home.font-size",
                label: "Font Size",
                enabled: true,
            },
            RibbonItem {
                id: "home.grow-font",
                label: "Grow Font",
                enabled: true,
            },
            RibbonItem {
                id: "home.shrink-font",
                label: "Shrink Font",
                enabled: true,
            },
            RibbonItem {
                id: "home.font-color",
                label: "Font Color",
                enabled: true,
            },
            RibbonItem {
                id: "home.font-name",
                label: "Font",
                enabled: true,
            },
            RibbonItem {
                id: "home.highlight",
                label: "Text Highlight Color",
                enabled: true,
            },
            RibbonItem {
                id: "home.char-spacing",
                label: "Character Spacing",
                enabled: true,
            },
            RibbonItem {
                id: "home.change-case",
                label: "Change Case",
                enabled: true,
            },
            RibbonItem {
                id: "home.clear-format",
                label: "Clear All Formatting",
                enabled: true,
            },
            RibbonItem {
                id: "home.subscript",
                label: "Subscript",
                enabled: true,
            },
            RibbonItem {
                id: "home.superscript",
                label: "Superscript",
                enabled: true,
            },
            RibbonItem {
                id: "home.indent",
                label: "Increase Indent",
                enabled: true,
            },
            RibbonItem {
                id: "home.outdent",
                label: "Decrease Indent",
                enabled: true,
            },
            RibbonItem {
                id: "home.line-spacing",
                label: "Line Spacing",
                enabled: true,
            },
            RibbonItem {
                id: "home.shape-fill",
                label: "Fill",
                enabled: true,
            },
            RibbonItem {
                id: "home.shape-outline",
                label: "Outline",
                enabled: true,
            },
            RibbonItem {
                id: "format.shadow",
                label: "Shadow",
                enabled: true,
            },
            RibbonItem {
                id: "format.transparency",
                label: "Transparency",
                enabled: true,
            },
            RibbonItem {
                id: "format.shape-style",
                label: "Shape Styles",
                enabled: true,
            },
            RibbonItem {
                id: "format.gradient",
                label: "Gradient",
                enabled: true,
            },
            RibbonItem {
                id: "format.picture-fill",
                label: "Picture Fill",
                enabled: true,
            },
            RibbonItem {
                id: "format.text-outline",
                label: "Text Outline",
                enabled: true,
            },
            RibbonItem {
                id: "format.text-shadow",
                label: "Text Shadow",
                enabled: true,
            },
            RibbonItem {
                id: "format.wordart-style",
                label: "WordArt Styles",
                enabled: true,
            },
            RibbonItem {
                id: "insert.link",
                label: "Link",
                enabled: true,
            },
            RibbonItem {
                id: "home.columns",
                label: "Columns",
                enabled: true,
            },
            RibbonItem {
                id: "home.shape-dash",
                label: "Dashed Outline",
                enabled: true,
            },
            RibbonItem {
                id: "home.layout",
                label: "Layout",
                enabled: true,
            },
            RibbonItem {
                id: "home.reset-slide",
                label: "Reset",
                enabled: true,
            },
            RibbonItem {
                id: "insert.shape",
                label: "Shape",
                enabled: true,
            },
            RibbonItem {
                id: "insert.text-box",
                label: "Text Box",
                enabled: true,
            },
            RibbonItem {
                id: "insert.wordart",
                label: "WordArt",
                enabled: true,
            },
            RibbonItem {
                id: "home.select-all",
                label: "Select All",
                enabled: true,
            },
            RibbonItem {
                id: "home.duplicate",
                label: "Duplicate",
                enabled: true,
            },
            RibbonItem {
                id: "home.delete",
                label: "Delete",
                enabled: true,
            },
            RibbonItem {
                id: "home.bring-forward",
                label: "Bring Forward",
                enabled: true,
            },
            RibbonItem {
                id: "home.send-backward",
                label: "Send Backward",
                enabled: true,
            },
            RibbonItem {
                id: "home.bring-to-front",
                label: "Bring to Front",
                enabled: true,
            },
            RibbonItem {
                id: "home.send-to-back",
                label: "Send to Back",
                enabled: true,
            },
            RibbonItem {
                id: "home.group",
                label: "Group",
                enabled: true,
            },
            RibbonItem {
                id: "home.ungroup",
                label: "Ungroup",
                enabled: true,
            },
            RibbonItem {
                id: "arrange.align-left",
                label: "Align Left",
                enabled: true,
            },
            RibbonItem {
                id: "arrange.align-center",
                label: "Align Center",
                enabled: true,
            },
            RibbonItem {
                id: "arrange.align-right",
                label: "Align Right",
                enabled: true,
            },
            RibbonItem {
                id: "arrange.align-top",
                label: "Align Top",
                enabled: true,
            },
            RibbonItem {
                id: "arrange.align-middle",
                label: "Align Middle",
                enabled: true,
            },
            RibbonItem {
                id: "arrange.align-bottom",
                label: "Align Bottom",
                enabled: true,
            },
            RibbonItem {
                id: "arrange.distribute-horizontal",
                label: "Distribute Horizontally",
                enabled: true,
            },
            RibbonItem {
                id: "arrange.distribute-vertical",
                label: "Distribute Vertically",
                enabled: true,
            },
            RibbonItem {
                id: "arrange.rotate-right",
                label: "Rotate Right 90°",
                enabled: true,
            },
            RibbonItem {
                id: "arrange.rotate-left",
                label: "Rotate Left 90°",
                enabled: true,
            },
            RibbonItem {
                id: "arrange.flip-vertical",
                label: "Flip Vertical",
                enabled: true,
            },
            RibbonItem {
                id: "arrange.flip-horizontal",
                label: "Flip Horizontal",
                enabled: true,
            },
            RibbonItem {
                id: "format.height",
                label: "Shape Height",
                enabled: true,
            },
            RibbonItem {
                id: "format.width",
                label: "Shape Width",
                enabled: true,
            },
            RibbonItem {
                id: "format.rotation",
                label: "Shape Rotation",
                enabled: true,
            },
            RibbonItem {
                id: "format.lock-aspect",
                label: "Lock Aspect Ratio",
                enabled: true,
            },
            RibbonItem {
                id: "home.align-text",
                label: "Align Text",
                enabled: true,
            },
            RibbonItem {
                id: "home.text-direction",
                label: "Text Direction",
                enabled: true,
            },
            RibbonItem {
                id: "format.autofit",
                label: "AutoFit Text",
                enabled: true,
            },
            RibbonItem {
                id: "format.wrap-text",
                label: "Wrap Text in Shape",
                enabled: true,
            },
            RibbonItem {
                id: "format.text-margins",
                label: "Text Box Margins",
                enabled: true,
            },
            RibbonItem {
                id: "picture.change",
                label: "Change Picture",
                enabled: true,
            },
            RibbonItem {
                id: "picture.crop",
                label: "Crop",
                enabled: true,
            },
            RibbonItem {
                id: "picture.crop-aspect",
                label: "Crop to Aspect Ratio",
                enabled: true,
            },
            RibbonItem {
                id: "picture.reset",
                label: "Reset Picture",
                enabled: true,
            },
            RibbonItem {
                id: "picture.corrections",
                label: "Corrections",
                enabled: true,
            },
            RibbonItem {
                id: "picture.color",
                label: "Color",
                enabled: true,
            },
            RibbonItem {
                id: "picture.transparency",
                label: "Picture Transparency",
                enabled: true,
            },
            RibbonItem {
                id: "format.alt-text",
                label: "Alt Text",
                enabled: true,
            },
            RibbonItem {
                id: "home.paragraph",
                label: "Paragraph",
                enabled: true,
            },
            RibbonItem {
                id: "arrange.align-to-slide",
                label: "Align to Slide",
                enabled: true,
            },
            RibbonItem {
                id: "arrange.align-to-selection",
                label: "Align Selected Objects",
                enabled: true,
            },
            RibbonItem {
                id: "insert.table",
                label: "Table",
                enabled: true,
            },
            RibbonItem {
                id: "insert.picture",
                label: "Picture",
                enabled: true,
            },
            RibbonItem {
                id: "insert.chart",
                label: "Chart",
                enabled: true,
            },
            RibbonItem {
                id: "chart.switch",
                label: "Switch Row/Column",
                enabled: true,
            },
            RibbonItem {
                id: "chart.edit-data",
                label: "Edit Data",
                enabled: true,
            },
            RibbonItem {
                id: "chart.type",
                label: "Change Chart Type",
                enabled: true,
            },
            RibbonItem {
                id: "chart.legend",
                label: "Legend",
                enabled: true,
            },
            RibbonItem {
                id: "chart.labels",
                label: "Data Labels",
                enabled: true,
            },
            RibbonItem {
                id: "chart.gridlines",
                label: "Gridlines",
                enabled: true,
            },
            RibbonItem {
                id: "chart.titles",
                label: "Chart Titles",
                enabled: true,
            },
            RibbonItem {
                id: "table.insert-row",
                label: "Insert Row",
                enabled: true,
            },
            RibbonItem {
                id: "table.delete-row",
                label: "Delete Row",
                enabled: true,
            },
            RibbonItem {
                id: "table.insert-column",
                label: "Insert Column",
                enabled: true,
            },
            RibbonItem {
                id: "table.delete-column",
                label: "Delete Column",
                enabled: true,
            },
            RibbonItem {
                id: "table.delete",
                label: "Delete Table",
                enabled: true,
            },
            RibbonItem {
                id: "tablelayout.row-above",
                label: "Insert Above",
                enabled: true,
            },
            RibbonItem {
                id: "tablelayout.row-below",
                label: "Insert Below",
                enabled: true,
            },
            RibbonItem {
                id: "tablelayout.col-left",
                label: "Insert Left",
                enabled: true,
            },
            RibbonItem {
                id: "tablelayout.col-right",
                label: "Insert Right",
                enabled: true,
            },
            RibbonItem {
                id: "tabledesign.header-row",
                label: "Header Row",
                enabled: true,
            },
            RibbonItem {
                id: "tabledesign.total-row",
                label: "Total Row",
                enabled: true,
            },
            RibbonItem {
                id: "tabledesign.banded-rows",
                label: "Banded Rows",
                enabled: true,
            },
            RibbonItem {
                id: "tabledesign.first-column",
                label: "First Column",
                enabled: true,
            },
            RibbonItem {
                id: "tabledesign.last-column",
                label: "Last Column",
                enabled: true,
            },
            RibbonItem {
                id: "tabledesign.banded-columns",
                label: "Banded Columns",
                enabled: true,
            },
            RibbonItem {
                id: "tabledesign.shading",
                label: "Shading",
                enabled: true,
            },
            RibbonItem {
                id: "tabledesign.borders",
                label: "Borders",
                enabled: true,
            },
            RibbonItem {
                id: "tabledesign.style",
                label: "Table Styles",
                enabled: true,
            },
            RibbonItem {
                id: "insert.media",
                label: "Video or Audio",
                enabled: true,
            },
            RibbonItem {
                id: "insert.header-footer",
                label: "Header & Footer",
                enabled: true,
            },
            RibbonItem {
                id: "insert.equation",
                label: "Equation",
                enabled: true,
            },
            RibbonItem {
                id: "insert.smartart",
                label: "SmartArt",
                enabled: true,
            },
            RibbonItem {
                id: "design.background",
                label: "Format Background",
                enabled: true,
            },
            RibbonItem {
                id: "design.slide-size",
                label: "Slide Size",
                enabled: true,
            },
            RibbonItem {
                id: "design.theme",
                label: "Themes",
                enabled: true,
            },
            RibbonItem {
                id: "design.colors",
                label: "Colors",
                enabled: true,
            },
            RibbonItem {
                id: "design.fonts",
                label: "Fonts",
                enabled: true,
            },
            RibbonItem {
                id: "format.change-shape",
                label: "Change Shape",
                enabled: true,
            },
            RibbonItem {
                id: "transitions.effect",
                label: "Transition to This Slide",
                enabled: true,
            },
            RibbonItem {
                id: "transitions.options",
                label: "Effect Options",
                enabled: true,
            },
            RibbonItem {
                id: "transitions.duration",
                label: "Transition Duration",
                enabled: true,
            },
            RibbonItem {
                id: "transitions.on-click",
                label: "Advance on Mouse Click",
                enabled: true,
            },
            RibbonItem {
                id: "transitions.after",
                label: "Advance After",
                enabled: true,
            },
            RibbonItem {
                id: "transitions.apply-all",
                label: "Apply To All",
                enabled: true,
            },
            RibbonItem {
                id: "transitions.set",
                label: "Set Transition",
                enabled: true,
            },
            RibbonItem {
                id: "animations.effect",
                label: "Animation Styles",
                enabled: true,
            },
            RibbonItem {
                id: "animations.add",
                label: "Add Animation",
                enabled: true,
            },
            RibbonItem {
                id: "animations.options",
                label: "Animation Effect Options",
                enabled: true,
            },
            RibbonItem {
                id: "animations.start",
                label: "Animation Start",
                enabled: true,
            },
            RibbonItem {
                id: "animations.duration",
                label: "Animation Duration",
                enabled: true,
            },
            RibbonItem {
                id: "animations.delay",
                label: "Animation Delay",
                enabled: true,
            },
            RibbonItem {
                id: "animations.move-earlier",
                label: "Move Earlier",
                enabled: true,
            },
            RibbonItem {
                id: "animations.move-later",
                label: "Move Later",
                enabled: true,
            },
            RibbonItem {
                id: "animations.remove",
                label: "Remove Animation",
                enabled: true,
            },
            RibbonItem {
                id: "review.comment-new",
                label: "New Comment",
                enabled: true,
            },
            RibbonItem {
                id: "review.comment-reply",
                label: "Reply to Comment",
                enabled: true,
            },
            RibbonItem {
                id: "review.comment-edit",
                label: "Edit Comment",
                enabled: true,
            },
            RibbonItem {
                id: "review.comment-resolve",
                label: "Resolve Comment",
                enabled: true,
            },
            RibbonItem {
                id: "review.comment-delete",
                label: "Delete Comment",
                enabled: true,
            },
            RibbonItem {
                id: "review.comment-delete-slide",
                label: "Delete All Comments on Slide",
                enabled: true,
            },
            RibbonItem {
                id: "review.comment-delete-all",
                label: "Delete All Comments in This Presentation",
                enabled: true,
            },
            RibbonItem {
                id: "home.section-add",
                label: "Add Section",
                enabled: true,
            },
            RibbonItem {
                id: "home.section-rename",
                label: "Rename Section",
                enabled: true,
            },
            RibbonItem {
                id: "home.section-remove",
                label: "Remove Section",
                enabled: true,
            },
            RibbonItem {
                id: "home.section-remove-all",
                label: "Remove All Sections",
                enabled: true,
            },
            RibbonItem {
                id: "home.section-move-up",
                label: "Move Section Up",
                enabled: true,
            },
            RibbonItem {
                id: "home.section-move-down",
                label: "Move Section Down",
                enabled: true,
            },
            RibbonItem {
                id: "tablelayout.delete-row",
                label: "Delete Rows",
                enabled: true,
            },
            RibbonItem {
                id: "tablelayout.delete-column",
                label: "Delete Columns",
                enabled: true,
            },
            RibbonItem {
                id: "tablelayout.merge",
                label: "Merge Cells",
                enabled: merge_enabled,
            },
            RibbonItem {
                id: "tablelayout.split",
                label: "Split Cells",
                enabled: split_span.is_some(),
            },
            RibbonItem {
                id: "tablelayout.anchor-top",
                label: "Align Top",
                enabled: true,
            },
            RibbonItem {
                id: "tablelayout.anchor-middle",
                label: "Center Vertically",
                enabled: true,
            },
            RibbonItem {
                id: "tablelayout.anchor-bottom",
                label: "Align Bottom",
                enabled: true,
            },
            RibbonItem {
                id: "tablelayout.height",
                label: "Height",
                enabled: true,
            },
            RibbonItem {
                id: "tablelayout.width",
                label: "Width",
                enabled: true,
            },
            RibbonItem {
                id: "tablelayout.distribute-rows",
                label: "Distribute Rows",
                enabled: true,
            },
            RibbonItem {
                id: "tablelayout.distribute-columns",
                label: "Distribute Columns",
                enabled: true,
            },
            RibbonItem {
                id: "tablelayout.margins",
                label: "Cell Margins",
                enabled: true,
            },
            RibbonItem {
                id: "insert.slide",
                label: "New Slide",
                enabled: true,
            },
            RibbonItem {
                id: "insert.duplicate-slide",
                label: "Duplicate Slide",
                enabled: true,
            },
            // The slide clipboard (#1422): the rail's Cut, Copy and Paste. Paste waits for a copied or cut slide.
            RibbonItem {
                id: "home.cut-slide",
                label: "Cut Slide",
                enabled: edit.session.host.slides.len() > 1,
            },
            RibbonItem {
                id: "home.copy-slide",
                label: "Copy Slide",
                enabled: true,
            },
            RibbonItem {
                id: "home.paste-slides",
                label: "Paste Slides",
                enabled: edit.commands.slide_clip_len() > 0,
            },
            RibbonItem {
                id: "insert.move-slide-up",
                label: "Move Slide Up",
                enabled: true,
            },
            RibbonItem {
                id: "insert.move-slide-down",
                label: "Move Slide Down",
                enabled: true,
            },
            RibbonItem {
                id: "home.delete-slide",
                label: "Delete Slide",
                enabled: true,
            },
            RibbonItem {
                id: "home.hide-slide",
                label: "Hide Slide",
                enabled: true,
            },
            RibbonItem {
                id: "slideshow.setup",
                label: "Set Up Slide Show",
                enabled: true,
            },
            RibbonItem {
                id: "slideshow.use-timings",
                label: "Use Timings",
                enabled: true,
            },
        ];
        // A shape command needs a selected shape that can take it: with nothing selected, or only shapes
        // that cannot (a picture has no text), its button is disabled, the same rule the editor refuses by.
        let ids = selected.clone();
        for item in &mut items {
            if nitro_xml_pptx::editor::SELECTION_COMMANDS.contains(&item.id) {
                item.enabled = nitro_xml_pptx::editor::command_applies(
                    &edit.session,
                    self.active as u32,
                    &ids,
                    item.id,
                );
            }
        }
        // Section menu (#1433): Rename, Remove and Move need a section; Move Up and Down need one above or below.
        {
            let host = &edit.session.host;
            let count = host.sections.len();
            let current = host.slide_sections().get(self.active).copied().flatten();
            for item in &mut items {
                match item.id {
                    "home.section-rename" | "home.section-remove" | "home.section-remove-all" => {
                        item.enabled = count > 0;
                    }
                    "home.section-move-up" => item.enabled = current.is_some_and(|i| i > 0),
                    "review.comment-delete-slide" => {
                        item.enabled = host
                            .comments(self.active as u32)
                            .is_some_and(|c| !c.is_empty());
                    }
                    "review.comment-delete-all" => {
                        item.enabled = host.slides.iter().any(|s| !s.comments.is_empty());
                    }
                    "home.section-move-down" => {
                        item.enabled = current.is_some_and(|i| i + 1 < count);
                    }
                    _ => {}
                }
            }
        }
        // Table Layout > Alignment: the button for where the caret's cell sits its text is pressed.
        {
            use nitro_xml_pptx::edit::table::CellAnchor;
            let anchor = self.caret_cell_anchor();
            toggles.push(("tablelayout.anchor-top", anchor == Some(CellAnchor::Top)));
            toggles.push((
                "tablelayout.anchor-middle",
                anchor == Some(CellAnchor::Middle),
            ));
            toggles.push((
                "tablelayout.anchor-bottom",
                anchor == Some(CellAnchor::Bottom),
            ));
        }
        let strip = command_ribbon_pressed("Presentation", &items, &toggles);
        // The selected shapes' shared font name and size (points) ride the same chrome refresh as the
        // toggles; the ribbon's boxes read them: what the caret's run, the selected text or the whole shape shows,
        // inherited values included. Absent for a mixed selection.
        let (mut face, mut pt) = self.cell_font_state().unwrap_or_else(|| {
            nitro_xml_pptx::editor::shape_font_state(
                &edit.session,
                self.active as u32,
                &ids,
                self.touched_text_range(),
            )
        });
        // A font or size held for the next typed text shows at once.
        if let Some(held) = edit.commands.pending_run_format() {
            if let Some(f) = held.style.get("typeface").and_then(Value::as_str) {
                face = Some(f.to_owned());
            }
            if let Some(px) = held.style.get("fontSize").and_then(Value::as_f64) {
                pt = Some((px * 72.0 / 96.0 * 100.0).round() / 100.0);
            }
        }
        // A theme font reference (`+mj-lt`, `+mn-lt`) shows as the theme's face, as PowerPoint's box does; the
        // reference rides along (`data-pfontref`) so the Font list marks its Theme Fonts entry (#1245).
        let (face, face_ref) = match face {
            Some(f) if f.trim().starts_with('+') => (
                self.pres.theme_reference_face(&f),
                Some(f.trim().to_ascii_lowercase()),
            ),
            other => (other, None),
        };
        // The Line Spacing menu's check: the paragraphs the caret or selection touches while text is edited, else the
        // whole shape.
        let spacing = nitro_xml_pptx::editor::shape_line_spacing_state(
            &edit.session,
            self.active as u32,
            &ids,
            paragraphs,
        );
        // The Character Spacing menu's check (points, 0 is Normal): the caret's run or the selected text while text is
        // edited, else the whole shape. Blank when the runs differ or there is no text.
        let char_spacing = nitro_xml_pptx::editor::shape_char_spacing_state(
            &edit.session,
            self.active as u32,
            &ids,
            self.touched_text_range(),
        );
        // Insert > Link starts from the link the caret or the selected shape already has (#558).
        let link = esc(&nitro_xml_pptx::editor::shape_link_state(
            &edit.session,
            self.active as u32,
            &ids,
            self.touched_text_range(),
        )
        .and_then(|link| nitro_xml_pptx::edit::slide_link::shown(&link, &edit.session.host.slides))
        .unwrap_or_default());
        // The slides hidden from the show (`data-phidden`, comma separated indexes) dim in the rail.
        let hidden_list = hidden
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(",");
        // The deck's theme colours for the colour grid, as ten `RRGGBB` values (Background 1 .. Accent 6).
        let theme = self
            .pres
            .picker_theme_colors(self.active)
            .map(|c| c.join(","))
            .unwrap_or_default();
        // The deck's layouts (names, for the New Slide and Layout galleries) and the current slide's place among them.
        let host = &edit.session.host;
        let names: Vec<&str> = host.layouts().iter().map(|l| l.name.as_str()).collect();
        let layouts = serde_json::to_string(&names).unwrap_or_else(|_| "[]".to_owned());
        let current = host.layout_index_of(self.active as u32);
        // A table (or a cell of one) is selected: the ribbon offers its Table Layout tab.
        let table = if host_ids.first().is_some_and(|id| {
            host.slide(self.active as u32)
                .is_ok_and(|s| s.elements.iter().any(|e| e.id == *id && e.type_ == "table"))
        }) {
            "1"
        } else {
            ""
        };
        // A picture is selected: the ribbon offers Picture Format. Something other than a picture or a table: Shape
        // Format (a table has Table Layout).
        let selected_type = |wanted: &dyn Fn(&str) -> bool| -> &'static str {
            let Ok(s) = host.slide(self.active as u32) else {
                return "";
            };
            let mut types = host_ids.iter().filter_map(|id| {
                let el = s.elements.iter().find(|e| e.id == *id)?;
                Some(el.type_.as_str())
            });
            if types.any(wanted) {
                "1"
            } else {
                ""
            }
        };
        let picture_format = selected_type(&|t| t == "picture");
        let shape_format = selected_type(&|t| !matches!(t, "table" | "picture"));
        // Crop's handles (pptx-crop.js): the one selected picture and its crop, left, top, right and bottom as fractions.
        // The page finds it on the slide, so by its id there.
        let crop = match (&host_ids[..], host.slide(self.active as u32)) {
            ([id], Ok(s)) if self.selected_ids.len() == 1 => (s.elements.iter())
                .find(|e| e.id == *id && e.type_ == "picture")
                .map(|e| {
                    let told =
                        serde_json::json!({ "id": self.selected_ids[0], "crop": e.crop.unwrap_or_default() });
                    esc(&told.to_string())
                })
                .unwrap_or_default(),
            _ => String::new(),
        };
        // Chart Design (#1434, #1449): what the selected chart shows (type, legend, labels, ...), as JSON; empty for
        // anything else and for a chart this editor can't change.
        let chart = host_ids
            .first()
            .and_then(|id| host.chart_xml(self.active as u32, id).ok())
            .and_then(|xml| nitro_xml::opc::chart::describe_chart(&xml).ok())
            .map(|told| esc(&told.to_string()))
            .unwrap_or_default();
        // The Align Text, Text Direction, AutoFit and Wrap checks (#1423).
        let [p_anchor, p_vert, p_fit, p_wrap] =
            nitro_xml_pptx::editor::shape_text_body_state(&edit.session, self.active as u32, &ids);
        let text_body = format!(
            " data-panchor=\"{}\" data-pvert=\"{}\" data-pautofit=\"{}\" data-pwrap=\"{}\"",
            p_anchor.unwrap_or(""),
            p_vert.unwrap_or(""),
            p_fit.unwrap_or(""),
            p_wrap.unwrap_or("")
        );
        // The Table Design checks and style (#1427): header row, total row, banded rows, first column, last column,
        // banded columns, each "1" when on; and the style's name.
        let table_look = match nitro_xml_pptx::editor::table_look_state(
            &edit.session,
            self.active as u32,
            &ids,
        ) {
            Some((flags, style)) => {
                let on = |b: bool| if b { "1" } else { "0" };
                format!(
                    " data-pthr=\"{}\" data-pttr=\"{}\" data-ptbr=\"{}\" data-ptfc=\"{}\" data-ptlc=\"{}\" data-ptbc=\"{}\" data-ptstyle=\"{}\"",
                    on(flags[0]),
                    on(flags[1]),
                    on(flags[2]),
                    on(flags[3]),
                    on(flags[4]),
                    on(flags[5]),
                    esc(&style)
                )
            }
            None => String::new(),
        };
        // Table Layout > Cell Size (#1427): the height of the picked cell's row and the width of its column, in inches
        // (the caret's cell, else the first of a cell range, else the first cell).
        let table_look = match self
            .selected_table()
            .and_then(|el| Some((el, el.table.as_ref()?)))
        {
            Some((el, t)) if !t.rows.is_empty() && !t.column_widths.is_empty() => {
                let (row, col) = self
                    .caret_cell_of_selected_table()
                    .map(|(r, c)| (r as usize, c as usize))
                    .or_else(|| {
                        self.selected_cell_range()
                            .map(|r| (r.bounds().0, r.bounds().1))
                    })
                    .unwrap_or((0, 0));
                let row = row.min(t.rows.len() - 1);
                let col = col.min(t.column_widths.len() - 1);
                let h = t.rows[row]
                    .height
                    .filter(|h| *h > 0.0)
                    .unwrap_or(nitro_xml_pptx::edit::table::DEFAULT_ROW_PX);
                let sum: f64 = t.column_widths.iter().sum();
                let w = if sum > 0.0 {
                    t.column_widths[col] / sum * el.width
                } else {
                    0.0
                };
                let inch = |px: f64| {
                    let s = format!("{:.2}", px / 96.0);
                    s.trim_end_matches('0').trim_end_matches('.').to_owned()
                };
                format!(
                    "{table_look} data-ptch=\"{}\" data-ptcw=\"{}\"",
                    inch(h),
                    inch(w)
                )
            }
            _ => table_look,
        };
        // What the Header & Footer dialog opens with for this slide (#1428): date (`auto`, `fixed` with its text),
        // slide number, footer (with its text).
        let header_footer = {
            use nitro_xml_pptx::edit::header_footer::HeaderFooterDate;
            let hf = host
                .header_footer_state(self.active as u32)
                .unwrap_or_default();
            let (date, date_text) = match &hf.date {
                Some(HeaderFooterDate::Auto) => ("auto", ""),
                Some(HeaderFooterDate::Fixed(t)) => ("fixed", t.as_str()),
                None => ("", ""),
            };
            format!(
                " data-phfd=\"{date}\" data-phfdt=\"{}\" data-phfn=\"{}\" data-phff=\"{}\" data-phfft=\"{}\" data-phftitle=\"{}\"",
                esc(date_text),
                if hf.slide_number { "1" } else { "" },
                if hf.footer.is_some() { "1" } else { "" },
                esc(hf.footer.as_deref().unwrap_or("")),
                if host.is_title_slide(self.active as u32) { "1" } else { "" }
            )
        };
        // The Paragraph dialog's starting values (#1426): before/after/exact in points, a line multiple, indentation
        // and first-line indent in points (negative hangs). Blank where the paragraphs differ or inherit.
        let paragraph = {
            let p = nitro_xml_pptx::editor::shape_paragraph_state(
                &edit.session,
                self.active as u32,
                &ids,
                paragraphs,
            )
            .unwrap_or_default();
            let n = |v: Option<f64>| {
                v.map(|n| ((n * 100.0).round() / 100.0).to_string())
                    .unwrap_or_default()
            };
            format!(
                " data-ppb=\"{}\" data-ppa=\"{}\" data-ppx=\"{}\" data-ppm=\"{}\" data-ppi=\"{}\" data-ppf=\"{}\"",
                n(p.before_pt),
                n(p.after_pt),
                n(p.line_exact_pt),
                n(p.line_multiple),
                n(p.indent_pt),
                n(p.first_line_pt)
            )
        };
        // Format Background (#1429): whether this slide hides the layout's and master's background graphics.
        let background = format!(
            " data-pbghide=\"{}\"",
            if self
                .pres
                .slide_if_loaded(self.active)
                .is_some_and(|s| s.show_master_shapes == Some(false))
            {
                "1"
            } else {
                ""
            }
        );
        // Slide Size (#1429): the deck's size in inches, for the menu's check and the custom size dialog.
        let slide_size = {
            let (cx, cy) = host.slide_size_emu();
            let inches =
                |emu: i64| ((emu as f64 / 914_400.0 * 1000.0).round() / 1000.0).to_string();
            format!(" data-pssw=\"{}\" data-pssh=\"{}\"", inches(cx), inches(cy))
        };
        // Variants (#1429): the theme's colour scheme and font scheme names, for the Colors and Fonts menu checks.
        let variants = {
            let (colors, fonts) = self.pres.theme_scheme_names();
            format!(
                " data-pthc=\"{}\" data-pthf=\"{}\"",
                esc(colors.unwrap_or("")),
                esc(fonts.unwrap_or(""))
            )
        };
        // Transitions tab (#1431): the slide's transition, its option, duration and advance, for the gallery checks and
        // the Timing group.
        let transition = {
            let t = host
                .transition_state(self.active as u32)
                .unwrap_or_default();
            let secs = |ms: u32| ((ms as f64 / 10.0).round() / 100.0).to_string();
            format!(
                " data-ptreffect=\"{}\" data-ptrdir=\"{}\" data-ptrorient=\"{}\" data-ptrdur=\"{}\" data-ptrclick=\"{}\" data-ptrafter=\"{}\"",
                esc(&t.effect),
                esc(t.dir.as_deref().unwrap_or("")),
                esc(t.orient.as_deref().unwrap_or("")),
                secs(t.duration_ms),
                if t.on_click { "1" } else { "0" },
                t.after_ms.map(secs).unwrap_or_default()
            )
        };
        // Sections (#1433): `[name, first slide, slide count]` per section in deck order for the rail's headers, and the
        // current slide's section for the Section menu.
        let sections = if host.sections.is_empty() {
            String::new()
        } else {
            let runs: Vec<(&str, usize, usize)> = host
                .section_runs()
                .into_iter()
                .map(|(s, first, count)| (s.name.as_str(), first, count))
                .collect();
            let current = host
                .slide_sections()
                .get(self.active)
                .copied()
                .flatten()
                .map(|i| i.to_string())
                .unwrap_or_default();
            format!(
                " data-psections=\"{}\" data-psec=\"{current}\"",
                esc(&serde_json::to_string(&runs).unwrap_or_default())
            )
        };
        // Set Up Slide Show (#1443): the dialog's starting values and the Use Timings box.
        let show = {
            let setup = host.current_show_setup();
            let json = serde_json::json!({
                "kind": setup.kind,
                "loop": setup.loop_,
                "timings": setup.timings,
                "animations": setup.animations,
                "from": setup.range.map(|r| r.0),
                "to": setup.range.map(|r| r.1),
                "count": host.slides.len(),
            });
            format!(
                " data-pstime=\"{}\" data-pshow=\"{}\"",
                if setup.timings { "1" } else { "0" },
                esc(&json.to_string())
            )
        };
        // Comments (#1432): the current slide's threads for the comments pane and the markers, and the slides that
        // have comments (`index:count`) for Previous and Next.
        let comments = {
            let list = host.comments(self.active as u32).unwrap_or_default();
            let view: Vec<Value> = list.iter().map(comment_json).collect();
            let on: Vec<String> = host
                .slides
                .iter()
                .enumerate()
                .filter(|(_, s)| !s.comments.is_empty())
                .map(|(i, s)| format!("{i}:{}", s.comments.len()))
                .collect();
            format!(
                " data-pcomments=\"{}\" data-pcmslides=\"{}\"",
                esc(&serde_json::to_string(&view).unwrap_or_default()),
                on.join(",")
            )
        };
        // Animations tab (#1431): the first selected shape's first effect (`class:name`, `custom` for one the gallery
        // does not offer), its direction, start, duration and delay, and its place among the slide's effects.
        let animation = {
            let list = host.animations(self.active as u32).unwrap_or_default();
            let picked: Vec<&str> = host_ids.iter().map(String::as_str).collect();
            let secs = |ms: u32| ((ms as f64 / 10.0).round() / 100.0).to_string();
            match nitro_xml_pptx::edit::animation::selected_animation(list, &picked) {
                Some((place, a)) => format!(
                    " data-paneff=\"{}\" data-pandir=\"{}\" data-panstart=\"{}\" data-pandur=\"{}\" data-pandelay=\"{}\" data-panorder=\"{place}/{}\"",
                    esc(&if a.effect == "custom" { "custom".to_owned() } else { format!("{}:{}", a.class, a.effect) }),
                    esc(a.dir.as_deref().unwrap_or("")),
                    esc(&a.start),
                    secs(a.duration_ms),
                    secs(a.delay_ms),
                    list.len()
                ),
                None => format!(" data-paneff=\"\" data-panorder=\"/{}\"", list.len()),
            }
        };
        let fmt_in = |v: Option<f64>| v.map(|n| format!("{n:.2}")).unwrap_or_default();
        let fmt_deg = |v: Option<f64>| {
            v.map(|n| ((n * 100.0).round() / 100.0).to_string())
                .unwrap_or_default()
        };
        // The columns and rows of the merged cell the caret is in (`<columns>x<rows>`), where Split Cells starts from.
        let span = split_span
            .map(|(cols, rows)| format!("{cols}x{rows}"))
            .unwrap_or_default();
        format!(
            "{strip}<span hidden data-pfont=\"{}\" data-psize=\"{}\" data-pspacing=\"{}\" data-pcharspacing=\"{}\" data-phidden=\"{}\" data-ptheme=\"{}\" data-player=\"{}\" data-playername=\"{}\" data-playouts=\"{}\" data-ptable=\"{table}\" data-pspan=\"{span}\" data-pformat=\"{shape_format}\" data-ppicture=\"{picture_format}\" data-pcrop=\"{crop}\" data-pchart=\"{chart}\" data-pfh=\"{}\" data-pfw=\"{}\" data-pfr=\"{}\" data-pfontref=\"{}\" data-plink=\"{link}\"{text_body}{paragraph}{table_look}{header_footer}{background}{slide_size}{variants}{transition}{animation}{sections}{show}{comments}></span>",
            esc(face.as_deref().unwrap_or("")),
            pt.map(|p| p.to_string()).unwrap_or_default(),
            spacing.map(|s| s.to_string()).unwrap_or_default(),
            char_spacing.map(|s| s.to_string()).unwrap_or_default(),
            hidden_list,
            esc(&theme),
            current.map(|i| i.to_string()).unwrap_or_default(),
            esc(current.map(|i| names[i]).unwrap_or("")),
            esc(&layouts),
            fmt_in(size.height_in),
            fmt_in(size.width_in),
            fmt_deg(size.rotation),
            esc(face_ref.as_deref().unwrap_or(""))
        )
    }
}

const LINE_BREAK: char = '\u{b}';

/// The shape's flat text: paragraphs joined by `\n`, a soft line break (`a:br`) one `U+000B`, so a
/// line break is one code point that is not a paragraph edge. The loader's caret offsets count the
/// same way. A field is one `U+FFFC` whatever its cached or painted text, so a caret never lands
/// inside it. Text already edited carries its `U+000B` and is returned as it is.
fn shape_plain(el: &nitro_xml_pptx::edit::host::EditableElement) -> String {
    // The caret's text: what the painted spans hold. The shape's stored `text` also spells out the bullet markers the
    // list style draws ("• " in front of each line), which the caret never counts, so it is not the caret's text.
    if !el.text_segments.is_empty() {
        return nitro_xml_pptx::edit::shapes::flat_text_of(&el.text_segments);
    }
    if let Some(text) = el.text.as_deref() {
        if text.contains(LINE_BREAK) {
            return text.to_owned();
        }
        let mut breaks = el
            .text_segments
            .iter()
            .filter(|s| s.text == "\n")
            .map(|s| s.is_line_break);
        if !el.text_segments.iter().any(|s| s.is_line_break) {
            return text.to_owned();
        }
        return text
            .chars()
            .map(|c| match c {
                '\n' if breaks.next().unwrap_or(false) => LINE_BREAK,
                c => c,
            })
            .collect();
    }
    el.text_segments
        .iter()
        .map(|s| {
            if s.is_line_break {
                "\u{b}"
            } else {
                s.text.as_str()
            }
        })
        .collect()
}

impl PptxState {
    /// Return the flat text of a shape on the current active slide.
    pub(crate) fn shape_text_on_slide(&self, slide: u32, shape_id: &str) -> Option<String> {
        let slide = self
            .edit
            .as_ref()
            .and_then(|e| e.session.host.slide(slide).ok())?;
        if let Some((table, row, col)) = split_cell_id(shape_id) {
            return slide
                .elements
                .iter()
                .find(|e| e.id == table)?
                .table
                .as_ref()?
                .rows
                .get(row)?
                .cells
                .get(col)
                .map(|c| c.text.clone());
        }
        slide
            .elements
            .iter()
            .find(|e| e.id == shape_id)
            .map(shape_plain)
    }

    /// Text editing ended: a caret in a table cell goes, so the table is selected as a whole and no key reaches a cell.
    pub(crate) fn drop_cell_caret(&mut self) {
        if self
            .text_caret
            .as_ref()
            .is_some_and(|tc| split_cell_id(&tc.shape_id).is_some())
        {
            self.text_caret = None;
            self.typing = None;
        }
    }

    /// The `(row, column)` of the cell the text caret is in, when the selected element is a table and the caret is in one
    /// of its cells.
    fn caret_cell_of_selected_table(&self) -> Option<(u32, u32)> {
        let table = self.selected_table()?;
        let caret = self.text_caret.as_ref()?;
        let (t, row, col) = split_cell_id(&caret.shape_id)?;
        if t != table.id {
            return None;
        }
        Some((u32::try_from(row).ok()?, u32::try_from(col).ok()?))
    }

    /// The cell range, while it is in the table that is selected (a range in another table, or with no table selected, is
    /// stale and names nothing).
    fn selected_cell_range(&self) -> Option<&crate::pptx::PptxCellRange> {
        let table = self.selected_table()?;
        self.cell_range.as_ref().filter(|r| r.table == table.id)
    }

    /// The loader's cell range (`<table id>:<row>:<col>:<row>:<col>`, painted ids and 0-based), or none for an empty
    /// argument. A range outside the table is refused.
    pub(crate) fn set_cell_range(&mut self, arg: &str) -> Result<(), String> {
        if arg.is_empty() {
            self.cell_range = None;
            return Ok(());
        }
        let bad =
            || format!("pptx-cell-range: expected <table>:<row>:<col>:<row>:<col>, got {arg}");
        let mut parts = arg.rsplitn(5, ':');
        let mut next = || -> Result<usize, String> {
            parts
                .next()
                .and_then(|n| n.parse::<usize>().ok())
                .ok_or_else(bad)
        };
        let (c1, r1, c0, r0) = (next()?, next()?, next()?, next()?);
        let painted = parts.next().ok_or_else(bad)?;
        let slide = self
            .edit
            .as_ref()
            .map(|e| e.selection.slide_index as usize)
            .unwrap_or(self.active);
        let table = self.host_shape_id(slide, painted);
        let (rows, cols) = self
            .edit
            .as_ref()
            .and_then(|e| e.session.host.slide(slide as u32).ok())
            .and_then(|s| {
                s.elements
                    .iter()
                    .find(|e| e.id == table && e.type_ == "table")
            })
            .and_then(|e| e.table.as_ref())
            .map(|t| (t.rows.len(), t.column_widths.len()))
            .ok_or_else(|| format!("table_not_table: {painted} is not a table of the slide"))?;
        if r0.max(r1) >= rows || c0.max(c1) >= cols {
            return Err(format!(
                "table_cell_range: the table has no cell at row {}, column {}",
                r0.max(r1) + 1,
                c0.max(c1) + 1
            ));
        }
        self.cell_range = Some(crate::pptx::PptxCellRange {
            table,
            from: (r0, c0),
            to: (r1, c1),
        });
        Ok(())
    }

    /// The selected table's cell the caret is in, with the number of columns and rows a merge makes it span, when the
    /// cell is the one a merge is anchored in. What the Split Cells button needs and the dialog starts from.
    fn caret_merge_span(&self) -> Option<(u32, u32)> {
        let table = self.selected_table()?;
        let (row, col) = self.caret_cell_of_selected_table()?;
        let cell = nitro_xml_pptx::edit::cell_format::cell_ref(table, row, col)?;
        (!cell.is_covered() && (cell.grid_span > 1 || cell.row_span > 1))
            .then(|| (cell.grid_span.max(1), cell.row_span.max(1)))
    }

    /// Where the text of the cell the caret is in sits (the top when the file names none), for the alignment buttons.
    fn caret_cell_anchor(&self) -> Option<nitro_xml_pptx::edit::table::CellAnchor> {
        let table = self.selected_table()?;
        let (row, col) = self.caret_cell_of_selected_table()?;
        let cell = nitro_xml_pptx::edit::cell_format::cell_ref(table, row, col)?;
        Some(
            cell.anchor
                .unwrap_or(nitro_xml_pptx::edit::table::CellAnchor::Top),
        )
    }

    /// The selected element when it is a table.
    fn selected_table(&self) -> Option<&nitro_xml_pptx::edit::host::EditableElement> {
        let edit = self.edit.as_ref()?;
        // The pointer press selects the table before the editor's own selection follows, so the viewer's selection leads.
        // A table inserted this session has a session id that differs from the painted one (#1287).
        let id = self.selected_session_ids().into_iter().next()?;
        edit.session
            .host
            .slide(self.active as u32)
            .ok()?
            .elements
            .iter()
            .find(|e| e.id == id && e.type_ == "table")
    }

    /// Tab (`back` false) or Shift+Tab in a table: the caret goes to the next (previous) cell in reading order,
    /// skipping the cells a merge covers, and Tab past the last cell adds a row after it, copying the last row's cell
    /// properties and height, as one undo step. Shift+Tab in the first cell stays there. Returns `[cell id, length of
    /// its text]` with the cell id as the viewer names it, so the viewer selects the whole text of the cell.
    pub(crate) fn move_cell(&mut self, back: bool) -> Result<serde_json::Value, String> {
        self.autocorrect_cell_end()?;
        self.typing = None;
        self.sync_editor_selection();
        let slide = self
            .edit
            .as_ref()
            .map(|e| e.selection.slide_index)
            .ok_or_else(|| "no edit session".to_string())?;
        let in_cell = self
            .text_caret
            .as_ref()
            .and_then(|tc| split_cell_id(&tc.shape_id).map(|(t, r, c)| (t.to_owned(), r, c)));
        let (table_id, here) = match in_cell {
            Some((table, row, col)) => (table, Some((row, col))),
            None => {
                let selected = self
                    .edit
                    .as_ref()
                    .and_then(|e| e.selection.primary_id())
                    .map(str::to_owned)
                    .ok_or_else(|| "table_not_table: no table is selected".to_string())?;
                (selected, None)
            }
        };
        // Which cells exist and which a merge covers (they are not stops).
        let covered: Vec<Vec<bool>> = self
            .edit
            .as_ref()
            .and_then(|e| e.session.host.slide(slide).ok())
            .and_then(|s| {
                s.elements
                    .iter()
                    .find(|e| e.id == table_id && e.type_ == "table")
            })
            .and_then(|e| e.table.as_ref())
            .map(|t| {
                t.rows
                    .iter()
                    .map(|r| r.cells.iter().map(|c| c.h_merge || c.v_merge).collect())
                    .collect()
            })
            .ok_or_else(|| "table_not_table: the selection is not a table".to_string())?;
        let stops: Vec<(usize, usize)> = covered
            .iter()
            .enumerate()
            .flat_map(|(r, row)| {
                row.iter()
                    .enumerate()
                    .filter(|(_, covered)| !**covered)
                    .map(move |(c, _)| (r, c))
            })
            .collect();
        let first = stops
            .first()
            .copied()
            .ok_or_else(|| "table_cell_range: the table has no cells".to_string())?;
        let at = here.and_then(|h| stops.iter().position(|s| *s == h));
        let (target, added) = match (at, back) {
            (None, _) => (first, false),
            (Some(i), true) => (stops[i.saturating_sub(1)], false),
            (Some(i), false) => match stops.get(i + 1) {
                Some(next) => (*next, false),
                None => ((covered.len(), 0), true),
            },
        };
        let before = here.map_or(
            crate::pptx::PptxTextCaret {
                shape_id: cell_id(&table_id, first.0, first.1),
                offset: 0,
            },
            |(r, c)| crate::pptx::PptxTextCaret {
                shape_id: cell_id(&table_id, r, c),
                offset: self.text_caret.as_ref().map_or(0, |tc| tc.offset),
            },
        );
        if added {
            let spec = serde_json::json!({
                "command": "insertSlideTableRow",
                "slideIndex": slide,
                "elementId": table_id,
                "row": covered.len() - 1,
                "position": "below",
                "copyRow": true,
            });
            self.apply_raw_edit(&spec.to_string())?;
        }
        let cell = cell_id(&table_id, target.0, target.1);
        let len = self
            .shape_text_on_slide(slide, &cell)
            .ok_or_else(|| format!("table_cell_range: the table has no cell {cell}"))?
            .chars()
            .count();
        let after = crate::pptx::PptxTextCaret {
            shape_id: cell.clone(),
            offset: len,
        };
        if added {
            self.mark_cell_edit(before, after.clone(), false);
        }
        self.text_caret = Some(after);
        Ok(serde_json::json!([
            self.painted_shape_id(slide as usize, &cell),
            len
        ]))
    }

    /// Replace the whole text of a shape, or of a table cell (`<table>#<row>,<col>`), as one edit.
    fn write_text(&mut self, slide: u32, id: &str, text: &str) -> Result<(), String> {
        let spec = match split_cell_id(id) {
            Some((table, row, col)) => serde_json::json!({
                "command": "setSlideCellText",
                "slideIndex": slide,
                "elementId": table,
                "row": row,
                "col": col,
                "text": text,
            }),
            None => serde_json::json!({
                "command": "setShapeText",
                "slideIndex": slide,
                "elementId": id,
                "text": text,
            }),
        };
        self.apply_raw_edit(&spec.to_string())?;
        Ok(())
    }

    /// Record the caret of a table cell edit that just landed (`before` it, `after` it) for Undo and Redo. An edit
    /// that folded into the previous undo step moves that step's `after` instead.
    fn mark_cell_edit(
        &mut self,
        before: crate::pptx::PptxTextCaret,
        after: crate::pptx::PptxTextCaret,
        folded: bool,
    ) {
        let done_len = self.done_len().unwrap_or(0);
        self.cell_redo.clear();
        self.cell_marks.retain(|m| m.done_len <= done_len);
        match self.cell_marks.last_mut() {
            Some(last) if folded && last.done_len == done_len => last.after = after,
            _ => self.cell_marks.push(CellMark {
                done_len,
                before,
                after,
            }),
        }
    }

    /// After Undo or Redo: the caret goes where it was before the undone cell edit, or where the redone one left it.
    fn restore_cell_caret(&mut self) {
        let now = self.done_len().unwrap_or(0);
        let mut caret = None;
        while self.cell_marks.last().is_some_and(|m| m.done_len > now) {
            if let Some(m) = self.cell_marks.pop() {
                caret = Some(m.before.clone());
                self.cell_redo.push(m);
            }
        }
        while self.cell_redo.last().is_some_and(|m| m.done_len <= now) {
            if let Some(m) = self.cell_redo.pop() {
                caret = Some(m.after.clone());
                self.cell_marks.push(m);
            }
        }
        if let Some(caret) = caret {
            self.text_caret = Some(caret);
        }
    }

    /// Set or update the pptx text caret, clamped to the shape text length.
    /// Returns `[shape_id, clamped_offset]` as a JSON value.
    pub(crate) fn set_text_caret(&mut self, shape_id: &str, offset: usize) -> serde_json::Value {
        self.set_text_caret_reporting(shape_id, offset).0
    }

    /// [`Self::set_text_caret`], and whether the move dropped a character format held for the next typed text (the
    /// ribbon's Bold must then let go, so the caller sends the chrome again).
    pub(crate) fn set_text_caret_reporting(
        &mut self,
        shape_id: &str,
        offset: usize,
    ) -> (serde_json::Value, bool) {
        let slide = self
            .edit
            .as_ref()
            .map(|e| e.selection.slide_index)
            .unwrap_or(self.active as u32);
        // The viewer names shapes as painted; the edit session may name the same shape differently
        // (a pasted or duplicated shape), so the caret is kept in session ids.
        let host = self.host_shape_id(slide as usize, shape_id);
        let text = self.shape_text_on_slide(slide, &host).unwrap_or_default();
        let clamped = offset.min(text.chars().count());
        let dropped = self
            .edit
            .as_mut()
            .is_some_and(|e| e.commands.caret_moved_to(&host, clamped));
        // A selection the loader reported stays valid only while the caret is at one of its ends.
        if self
            .ribbon_selection
            .as_ref()
            .is_some_and(|s| s.shape_id != host || (s.from != clamped && s.to != clamped))
        {
            self.ribbon_selection = None;
        }
        self.text_caret = Some(crate::pptx::PptxTextCaret {
            shape_id: host,
            offset: clamped,
        });
        (serde_json::json!([shape_id, clamped]), dropped)
    }

    /// Delete the character range `[from, to)` within a shape's text.
    /// Returns the new caret position `[shape_id, from]`.
    pub(crate) fn delete_text_range(
        &mut self,
        shape_id: &str,
        off1: usize,
        off2: usize,
    ) -> Result<serde_json::Value, String> {
        let slide = self
            .edit
            .as_ref()
            .map(|e| e.selection.slide_index)
            .unwrap_or(self.active as u32);
        let painted = shape_id;
        let host = self.host_shape_id(slide as usize, painted);
        let shape_id = host.as_str();
        let text = self
            .shape_text_on_slide(slide, shape_id)
            .ok_or_else(|| format!("shape {} not found", shape_id))?;
        let cps: Vec<char> = text.chars().collect();
        let from = off1.min(off2).min(cps.len());
        let to = off1.max(off2).min(cps.len());
        let new_text: String = cps[..from].iter().chain(&cps[to..]).collect();
        self.write_text(slide, shape_id, &new_text)?;
        let after = crate::pptx::PptxTextCaret {
            shape_id: shape_id.to_owned(),
            offset: from,
        };
        if split_cell_id(shape_id).is_some() {
            let before = crate::pptx::PptxTextCaret {
                shape_id: shape_id.to_owned(),
                offset: to,
            };
            self.mark_cell_edit(before, after.clone(), false);
        }
        self.text_caret = Some(after);
        Ok(serde_json::json!([painted, from]))
    }
}

/// One comment thread as the pane and `getComments()` read it (#1432). `pos` is in EMU from the slide's top left,
/// or null for a comment on the whole slide.
pub(crate) fn comment_json(c: &nitro_xml_pptx::edit::comments::SlideComment) -> Value {
    serde_json::json!({
        "id": c.id,
        "author": c.author,
        "initials": c.initials,
        "created": c.created,
        "text": c.text,
        "resolved": c.resolved,
        "pos": c.pos.map(|(x, y)| [x, y]),
        "replies": c.replies.iter().map(|r| serde_json::json!({
            "id": r.id,
            "author": r.author,
            "initials": r.initials,
            "created": r.created,
            "text": r.text,
        })).collect::<Vec<_>>(),
    })
}

impl PptxState {
    /// Every slide's comment threads, `{ schema: 1, comments: [{ slide, ...thread }] }` in slide order: from the
    /// editor when there is one (so unsaved edits show), else read from the package.
    /// The selected chart for Chart Design's dialogs (#1434, #1449): `{schema, chart: {kind, title, legend, ...,
    /// categories, series}}`, with `chart` null unless the selection is a chart this editor can change.
    pub fn chart_json(&mut self) -> Value {
        let ids = self.selected_session_ids();
        let chart = self.edit.as_ref().and_then(|ed| {
            let host = &ed.session.host;
            let id = ids.first()?;
            let xml = host.chart_xml(self.active as u32, id).ok()?;
            let mut told = nitro_xml::opc::chart::describe_chart(&xml).ok()?;
            let own = host
                .slide(self.active as u32)
                .ok()?
                .elements
                .iter()
                .find(|e| e.id == *id)?
                .new_chart
                .as_ref();
            // A pie made here keeps the series it doesn't show.
            let data = match own {
                Some(c) => serde_json::json!({ "categories": c.categories, "series": c.series }),
                None => serde_json::to_value(nitro_xml::opc::chart::chart_data(&xml).ok()?).ok()?,
            };
            told["categories"] = data["categories"].clone();
            told["series"] = data["series"].clone();
            Some(told)
        });
        serde_json::json!({ "schema": 1, "chart": chart })
    }

    /// Painted ids of the shapes on `slide` hidden in the Selection Pane, as the edit session has them (a Hide since the
    /// last repaint included) or, read-only, as the file has them.
    pub(crate) fn hidden_painted_ids(&mut self, slide: usize) -> Vec<String> {
        let host: Vec<String> = match self.edit.as_ref() {
            Some(ed) => ed
                .session
                .host
                .slide(slide as u32)
                .map(|s| {
                    s.elements
                        .iter()
                        .filter(|e| e.hidden)
                        .map(|e| e.id.clone())
                        .collect()
                })
                .unwrap_or_default(),
            None => {
                return self
                    .pres
                    .slide(slide)
                    .map(|s| {
                        s.elements
                            .iter()
                            .filter(|e| e.hidden)
                            .map(|e| e.id.clone())
                            .collect()
                    })
                    .unwrap_or_default()
            }
        };
        self.editor_ids(slide, &host, false)
    }

    /// The shapes of the shown slide a line can attach to, back to front, in slide pixels: `{ schema: 1, shapes:
    /// [[left, top, right, bottom, x0, y0, x1, y1, ...]] }`, the box the shape fills and then its connection points.
    pub fn sites_json(&mut self) -> Value {
        let active = self.active;
        let shapes: Vec<Vec<f64>> = self
            .pres
            .slide(active)
            .map(|s| nitro_xml_pptx::edit::connect::targets(s.own_elements()))
            .unwrap_or_default()
            .into_iter()
            .map(|t| {
                let f = t.frame;
                let (x0, y0, x1, y1) =
                    nitro_xml_pptx::editor::align::aabb(f.x, f.y, f.width, f.height, f.rotation);
                let mut row = vec![x0, y0, x1, y1];
                row.extend(t.points.into_iter().flat_map(|(x, y)| [x, y]));
                row
            })
            .collect();
        serde_json::json!({ "schema": 1, "shapes": shapes })
    }

    /// Each slide's title, for the Link dialog's list of slides: `{ schema: 1, titles: ["Agenda", ""] }`.
    pub fn slide_titles_json(&self) -> Value {
        let titles: Vec<String> = self
            .edit
            .iter()
            .flat_map(|e| &e.session.host.slides)
            .map(|s| {
                let title = s.elements.iter().find(|e| {
                    let type_ = match (&e.placeholder, &e.loaded_ph) {
                        (Some(ph), _) => Some(ph.type_.as_str()),
                        (None, Some(ph)) => ph.type_.as_deref(),
                        _ => None,
                    };
                    matches!(type_, Some("title" | "ctrTitle"))
                });
                title
                    .map(shape_plain)
                    .unwrap_or_default()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        serde_json::json!({ "schema": 1, "titles": titles })
    }

    /// The current slide's shapes for the Selection Pane, front to back (the top of the pane is the front of the
    /// slide), by their painted ids: `{ schema: 1, slide, shapes: [{ id, name, type, hidden, selected }] }`.
    pub fn shapes_json(&mut self) -> Value {
        let slide = self.active;
        let selected = self.selected_ids.clone();
        let mut shapes: Vec<Value> = Vec::new();
        let rows: Vec<(String, Option<String>, String, bool)> = match self.edit.as_ref() {
            Some(ed) => ed
                .session
                .host
                .slide(slide as u32)
                .map(|s| {
                    s.elements
                        .iter()
                        .map(|e| (e.id.clone(), e.name.clone(), e.type_.clone(), e.hidden))
                        .collect()
                })
                .unwrap_or_default(),
            None => self
                .pres
                .slide(slide)
                .map(|s| {
                    s.elements
                        .iter()
                        .map(|e| (e.id.clone(), e.name.clone(), e.type_.clone(), e.hidden))
                        .collect()
                })
                .unwrap_or_default(),
        };
        let edit = self.edit.is_some();
        for (id, name, type_, hidden) in rows.into_iter().rev() {
            let painted = if edit {
                self.painted_shape_id(slide, &id)
            } else {
                id
            };
            shapes.push(serde_json::json!({
                "id": painted,
                "name": name,
                "type": type_,
                "hidden": hidden,
                "selected": selected.contains(&painted),
            }));
        }
        serde_json::json!({ "schema": 1, "slide": slide, "shapes": shapes })
    }

    /// What the Format Shape pane shows for the selected shapes: their frame, fill, line, shadow, text box and picture
    /// settings, as `format_view` says them. Empty (`count: 0`) with nothing selected and outside an edit session.
    pub fn format_json(&mut self) -> Value {
        let ids = self.selected_ids.clone();
        let hosts = self.selected_session_ids();
        let active = self.active;
        // The slide is painted already; this only makes sure it is parsed before it is read beside the session.
        let _ = self.pres.slide(active);
        let elements = self.edit.as_ref().and_then(|e| {
            Some((
                e.session.host.slide(active as u32).ok()?,
                e.session.host.slide_px,
            ))
        });
        let (shapes, slide_px) = match (elements, self.pres.slide_if_loaded(active)) {
            (Some((slide, px)), Some(painted)) => (
                hosts
                    .iter()
                    .zip(&ids)
                    .filter_map(|(host, id)| {
                        let el = slide.elements.iter().find(|e| e.id == *host)?;
                        Some((el, painted.own_elements().find(|d| d.id == *id)?))
                    })
                    .collect::<Vec<_>>(),
                px,
            ),
            _ => (Vec::new(), (0.0, 0.0)),
        };
        nitro_xml_pptx::editor::format_view::format_view(&shapes, slide_px)
    }

    /// The current slide's effects in play order, for the Animation Pane:
    /// `{ schema: 1, slide, effects: [{ index, id, name, type, class, effect, label, dir, start, durationMs, delayMs,
    /// step, selected, part }] }`. `id` is the painted id of the shape it animates (empty with `part` true for an
    /// effect on part of a shape, which the pane can only move or remove); `step` is the click that plays it (0 for
    /// effects that run before the first click). Empty outside an edit session.
    pub fn animations_json(&mut self) -> Value {
        let slide = self.active;
        let selected = self.selected_ids.clone();
        let rows: Vec<(
            nitro_xml_pptx::edit::animation::SlideAnimation,
            Option<String>,
            String,
        )> = match self.edit.as_ref() {
            Some(ed) => {
                let host = &ed.session.host;
                let shapes = host.slide(slide as u32).ok().map(|s| &s.elements);
                host.animations(slide as u32)
                    .unwrap_or_default()
                    .iter()
                    .map(|a| {
                        let el = shapes.and_then(|els| {
                            els.iter()
                                .find(|e| !a.target.is_empty() && e.id == a.target)
                        });
                        (
                            a.clone(),
                            el.and_then(|e| e.name.clone()),
                            el.map(|e| e.type_.clone()).unwrap_or_default(),
                        )
                    })
                    .collect()
            }
            None => Vec::new(),
        };
        let mut step = 0u32;
        let mut effects = Vec::with_capacity(rows.len());
        for (index, (a, name, type_)) in rows.into_iter().enumerate() {
            if a.start == "click" {
                step += 1;
            }
            let painted = if a.target.is_empty() {
                String::new()
            } else {
                self.painted_shape_id(slide, &a.target)
            };
            effects.push(serde_json::json!({
                "index": index,
                "id": painted,
                "name": name,
                "type": type_,
                "class": a.class,
                "effect": a.effect,
                "label": a.label(),
                "dir": a.dir,
                "start": a.start,
                "durationMs": a.duration_ms,
                "delayMs": a.delay_ms,
                "step": step,
                "selected": !painted.is_empty() && selected.contains(&painted),
                "part": a.target.is_empty(),
            }));
        }
        serde_json::json!({ "schema": 1, "slide": slide, "effects": effects })
    }

    /// The selected equation for Insert > Equation's editor (#1441): `{linear, display}` of the one selected shape
    /// when it is an equation, else `null`; and the gallery's built-in equations.
    pub fn equation_json(&self) -> Value {
        let selected = self.edit.as_ref().and_then(|ed| {
            let sel = &ed.selection;
            match sel.element_ids.as_slice() {
                [one] => ed.session.host.equation_of(sel.slide_index, one),
                _ => None,
            }
        });
        let builtin: Vec<Value> = nitro_xml_pptx::edit::equation::BUILT_IN
            .iter()
            .map(|(name, linear)| serde_json::json!({ "name": name, "linear": linear }))
            .collect();
        serde_json::json!({
            "schema": 1,
            "selected": selected.map(|q| serde_json::json!({ "linear": q.linear, "display": q.display })),
            "builtin": builtin,
        })
    }

    /// The selected diagram for Insert > SmartArt and the Text Pane (#1442): `{layout, name, text}` of the one selected
    /// diagram this editor lays out, else `null`; and the six layouts.
    pub fn smartart_json(&self) -> Value {
        use nitro_xml_pptx::edit::smartart::{outline, SmartLayout};
        let selected = self.edit.as_ref().and_then(|ed| {
            let sel = &ed.selection;
            match sel.element_ids.as_slice() {
                [one] => ed.session.host.smartart_of(sel.slide_index, one),
                _ => None,
            }
        });
        let layouts: Vec<Value> = SmartLayout::ALL
            .iter()
            .map(|l| serde_json::json!({ "key": l.key(), "name": l.name(), "text": outline(&l.starter()) }))
            .collect();
        serde_json::json!({
            "schema": 1,
            "selected": selected.map(|s| serde_json::json!({
                "layout": s.layout.key(),
                "name": s.layout.name(),
                "text": outline(&s.items),
            })),
            "layouts": layouts,
        })
    }

    /// An SVG of `{layout, text, width, height}` (px) laid out and drawn as the slide would draw it, for the SmartArt
    /// dialog's preview as the user types (#1442).
    pub fn smartart_preview(&mut self, arg: &str) -> String {
        use nitro_xml_pptx::edit::smartart::{
            drawing_xml, emu, parse_outline, SmartArtSnap, SmartLayout,
        };
        let v: Value = serde_json::from_str(arg).unwrap_or(Value::Null);
        let layout = v
            .get("layout")
            .and_then(Value::as_str)
            .and_then(SmartLayout::parse)
            .unwrap_or(SmartLayout::BlockList);
        let items = parse_outline(v.get("text").and_then(Value::as_str).unwrap_or(""));
        let items = if items.is_empty() {
            layout.starter()
        } else {
            items
        };
        let w = v
            .get("width")
            .and_then(Value::as_f64)
            .unwrap_or(480.0)
            .clamp(40.0, 4000.0);
        let h = v
            .get("height")
            .and_then(Value::as_f64)
            .unwrap_or(270.0)
            .clamp(40.0, 4000.0);
        let snap = SmartArtSnap {
            layout,
            items: items
                .into_iter()
                .take(nitro_xml_pptx::edit::smartart::MAX_ITEMS)
                .collect(),
            dirty: true,
        };
        let drawing = drawing_xml(&snap, "preview", emu(w), emu(h));
        let scheme = self
            .pres
            .slide(self.active)
            .map(|s| s.scheme_colors.clone())
            .unwrap_or_default();
        nitro_xml_render::smartart::smartart_svg_with_scheme_pres_and_qs(
            Some(&drawing),
            w,
            h,
            Some(&scheme),
            None,
            None,
        )
    }

    pub fn comments_json(&mut self) -> Value {
        let mut out = Vec::new();
        if let Some(ed) = self.edit.as_ref() {
            for (i, s) in ed.session.host.slides.iter().enumerate() {
                for c in &s.comments {
                    let mut v = comment_json(c);
                    v["slide"] = i.into();
                    out.push(v);
                }
            }
        } else {
            for i in 0..self.pres.slide_count() {
                for c in self.pres.slide_comments(i) {
                    let mut v = comment_json(&c);
                    v["slide"] = i.into();
                    out.push(v);
                }
            }
        }
        serde_json::json!({ "schema": 1, "comments": out })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::sync::Arc;

    #[test]
    fn catches_ensure_edit_reuses_viewer_presentation_not_second_open() {
        // Catches: ensure_edit calling PptxHost::open / second Presentation::open while the
        // viewer already holds the package Arc (duplicate zip parse + peak heap).
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/pptx/slides_10.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("fixture"));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("viewer open");
        state
            .pres
            .ensure_all_slides()
            .expect("preload slides for soft-share gate");
        assert!(state.pres.all_slides_loaded());
        let refs_after_open = Arc::strong_count(&bytes);
        state.ensure_edit(bytes.as_ref()).expect("ensure_edit");
        let edit = state.edit.as_ref().expect("edit session");
        assert_eq!(
            edit.slide_count(),
            state.pres.slide_count(),
            "host slide count must match viewer deck"
        );
        assert_eq!(
            Arc::strong_count(&bytes),
            refs_after_open + 1,
            "ensure_edit must retain one more Arc ref on the package, not a duplicate Vec"
        );
    }

    #[test]
    fn catches_turning_on_editing_parsing_the_whole_deck_at_once() {
        // Catches: ensure_edit parsing every slide of a long deck in one go right after the first paint, which
        // stopped the worker for seconds (#1399). warm_edit parses it in slices, the open slide's neighbours
        // first, and the editor it leads to is the same as the one built in one go.
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/pptx/slides_50.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("fixture"));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("viewer open");
        let n = state.pres.slide_count();
        assert!(n > 10, "need a deck longer than a slice");
        state.active = 20;
        // One slide per slice: the active slide, then the one after, then the one before.
        assert!(state.warm_edit(|| true) >= 0);
        for (i, want) in [(20, true), (21, false), (19, false)] {
            assert_eq!(state.pres.slide_if_loaded(i).is_some(), want, "slide {i}");
        }
        assert!(state.warm_edit(|| true) >= 0);
        assert!(state.warm_edit(|| true) >= 0);
        assert!(
            state.pres.slide_if_loaded(21).is_some() && state.pres.slide_if_loaded(19).is_some()
        );
        let mut slices = 3;
        while state.warm_edit(|| true) != -1 {
            slices += 1;
            assert!(slices <= n + 1, "warm_edit never finished");
        }
        assert!(state.pres.all_slides_loaded());
        state.ensure_edit(bytes.as_ref()).expect("ensure_edit");
        let mut whole = PptxState::open(Arc::clone(&bytes)).expect("viewer open");
        whole.ensure_edit(bytes.as_ref()).expect("ensure_edit");
        let (a, b) = (state.edit.as_ref().unwrap(), whole.edit.as_ref().unwrap());
        assert_eq!(a.slide_count(), b.slide_count());
        for i in 0..n as u32 {
            assert_eq!(
                format!("{:?}", a.session.host.slide(i).expect("slide").elements),
                format!("{:?}", b.session.host.slide(i).expect("slide").elements),
                "slide {i} differs from the one-go editor"
            );
        }
        assert_eq!(
            state.warm_edit(|| false),
            -1,
            "nothing left once editing is on"
        );
    }

    fn deck_state() -> (PptxState, &'static str) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("deck.pptx"));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let shape_id = "ppt/slides/slide1.xml-shape-0";
        state.selected_ids = vec![shape_id.to_owned()];
        // Slide 1 title is "Nitro XML" (9 chars); caret at the end.
        state.set_text_caret(shape_id, 9);
        (state, shape_id)
    }

    fn type_str(state: &mut PptxState, keys: &[&str]) {
        for k in keys {
            assert!(
                state.type_key(k, false, false, false, false).expect("type"),
                "key {k} handled"
            );
        }
    }

    fn done_len(state: &PptxState) -> usize {
        state
            .edit
            .as_ref()
            .expect("edit")
            .session
            .history
            .done()
            .len()
    }

    #[test]
    fn catches_animation_not_reaching_the_chrome_or_the_show() {
        // Catches: the Animations tab's `animations.<id>=<value>` ids not reaching the engine, the chrome not
        // reporting the selected shape's effect back (so the gallery check and Timing boxes stay blank), or the
        // Slide Show still playing the slide's old builds after the edit.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(original.clone());
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        state.selected_ids = vec!["ppt/slides/slide1.xml-shape-0".to_owned()];
        state
            .dispatch_chrome("animations.effect=Fly In")
            .expect("fly in");
        state
            .dispatch_chrome("animations.options=left")
            .expect("left");
        state
            .dispatch_chrome("animations.start=after")
            .expect("after");
        state
            .dispatch_chrome("animations.duration=0.75")
            .expect("duration");
        state.refresh_view(&original).expect("refresh");
        let html = state.ribbon_html();
        assert!(
            html.contains(r#"data-paneff="entr:fly" data-pandir="left" data-panstart="after" data-pandur="0.75" data-pandelay="0" data-panorder="1/"#),
            "{html}"
        );
        let show = state.slide_show(0).expect("show");
        let steps = show["steps"].as_array().expect("steps");
        assert!(
            steps.iter().any(|s| s["fx"]
                .as_array()
                .is_some_and(|e| e.iter().any(|e| e["preset"] == 2 && e["sub"] == 8))),
            "{show}"
        );
    }

    #[test]
    fn catches_smartart_dialog_not_reaching_the_engine() {
        // Catches: Insert > SmartArt's JSON (layout and outline) not passed through, the dialog not seeing the new
        // diagram as the selected one (Update would insert another), its preview not drawing the typed outline, and
        // the refresh failing on a slide that holds one.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(original.clone());
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        assert_eq!(
            state.smartart_json()["layouts"].as_array().map(Vec::len),
            Some(6)
        );
        let svg = state.smartart_preview(
            r#"{"layout":"process","text":"Plan\nBuild\nShip","width":400,"height":200}"#,
        );
        assert!(svg.starts_with("<svg") && svg.contains(">Build<"), "{svg}");
        state
            .dispatch_chrome(r#"insert.smartart={"layout":"orgChart","text":"Lead\n\tA\n\tB"}"#)
            .expect("insert");
        state.refresh_view(&original).expect("refresh");
        let sel = state.smartart_json();
        assert_eq!(sel["selected"]["layout"].as_str(), Some("orgChart"));
        assert_eq!(sel["selected"]["text"].as_str(), Some("Lead\n\tA\n\tB"));
        state
            .dispatch_chrome(r#"smartart.text={"text":"Lead\n\tA"}"#)
            .expect("text pane");
        state
            .dispatch_chrome("smartart.layout=venn")
            .expect("layout");
        state.refresh_view(&original).expect("refresh again");
        assert_eq!(
            state.smartart_json()["selected"]["layout"].as_str(),
            Some("venn")
        );
    }

    #[test]
    fn catches_equation_editor_not_reaching_the_engine() {
        // Catches: Insert > Equation's JSON argument not passed through to the engine (it would arrive as a bare
        // `value`), the editor not seeing the inserted equation as the selected one (Edit would insert a second), an
        // edit from the editor not changing it, and the incremental refresh failing on a slide that holds one.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(original.clone());
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        assert!(state.equation_json()["selected"].is_null());
        assert_eq!(
            state.equation_json()["builtin"][5]["name"].as_str(),
            Some("Quadratic Formula")
        );
        state
            .dispatch_chrome(r#"insert.equation={"linear":"a^2+b^2=c^2"}"#)
            .expect("insert");
        state.refresh_view(&original).expect("refresh");
        assert_eq!(
            state.equation_json()["selected"]["linear"].as_str(),
            Some("a^2+b^2=c^2")
        );
        state
            .dispatch_chrome(r#"equation.edit={"linear":"E=mc^2"}"#)
            .expect("edit");
        state.refresh_view(&original).expect("refresh again");
        assert_eq!(
            state.equation_json()["selected"]["linear"].as_str(),
            Some("E=mc^2")
        );
        let bad = state.dispatch_chrome(r#"insert.equation={"linear":""}"#);
        assert!(
            matches!(&bad, Err(e) if e.starts_with("equation_empty")),
            "{bad:?}"
        );
    }

    #[test]
    fn catches_equation_saved_by_powerpoint_missing_from_the_slide() {
        // Catches: #1477, an equation in the last paragraph of a text box taken for an empty one and not painted; content
        // this reader does not know painting nothing, not even its Fallback; an equation painted at the text box's size instead of its own; and
        // typing beside one dropping it from the file.
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/product-test/pptx/equations.pptx");
        let original = std::fs::read(&path).expect("equations.pptx");
        let mut state = PptxState::open(Arc::from(original.clone())).expect("open");
        let strings = painted_strings(&mut state);
        let equations: Vec<&String> = strings.iter().filter(|s| s.starts_with("<math")).collect();
        assert_eq!(equations.len(), 4, "{equations:?}");
        assert!(equations.iter().any(|m| m.contains("munderover")));
        assert!(strings.iter().any(|s| s == "32px"), "24 pt equations");
        assert!(strings.iter().any(|s| s == "fallback"), "of new content");

        state.ensure_edit(&original).expect("ensure_edit");
        let id = "ppt/slides/slide1.xml-shape-4";
        state.selected_ids = vec![id.to_owned()];
        state.set_text_caret(id, 5);
        type_str(&mut state, &["!"]);
        let xml = slide1_xml(&mut state, &original);
        assert!(xml.contains("where!"), "{xml}");
        // The file's five, and one for the equation that had none (PowerPoint reads it only in one).
        assert_eq!(xml.matches("<mc:AlternateContent").count(), 6);
        assert_eq!(xml.matches("</m:oMath>").count(), 5, "{xml}");
    }

    #[test]
    fn catches_animation_pane_list_or_row_edits_not_reaching_the_engine() {
        // Catches: the Animation Pane listing the slide's effects out of play order, under session ids the painted
        // deck does not use (a row click would select nothing), without its click numbers, or its row edits
        // (`animations.<id>={"index":..}`) acting on the selection instead of the row.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(original.clone());
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let first = "ppt/slides/slide1.xml-shape-0".to_owned();
        state.selected_ids = vec![first.clone()];
        state
            .dispatch_chrome("animations.effect=fade")
            .expect("fade");
        state.dispatch_chrome("animations.add=spin").expect("spin");
        state
            .dispatch_chrome("animations.add=exit:fade")
            .expect("exit");
        state
            .dispatch_chrome(r#"animations.start={"value":"after","index":1}"#)
            .expect("row start");
        state.refresh_view(&original).expect("refresh");
        let list = state.animations_json();
        let rows = list["effects"].as_array().expect("effects");
        let seen: Vec<_> = rows
            .iter()
            .map(|r| {
                (
                    r["label"].as_str().unwrap_or_default().to_owned(),
                    r["start"].as_str().unwrap_or_default().to_owned(),
                    r["step"].as_u64().unwrap_or(99),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("Fade".to_owned(), "click".to_owned(), 1),
                ("Spin".to_owned(), "after".to_owned(), 1),
                ("Fade".to_owned(), "click".to_owned(), 2),
            ]
        );
        assert!(
            rows.iter()
                .all(|r| r["id"] == first.as_str() && r["selected"] == true),
            "{list}"
        );
        state
            .dispatch_chrome(r#"animations.reorder={"index":2,"to":0}"#)
            .expect("drag");
        state
            .dispatch_chrome(r#"animations.remove={"index":2}"#)
            .expect("row remove");
        state.refresh_view(&original).expect("refresh");
        let classes: Vec<_> = state.animations_json()["effects"]
            .as_array()
            .expect("effects")
            .iter()
            .map(|r| r["class"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(classes, ["exit", "entr"]);
        let past = state.dispatch_chrome(r#"animations.reorder={"index":5,"to":0}"#);
        assert!(
            matches!(&past, Err(e) if e.starts_with("animation_index")),
            "a row past the list is refused: {past:?}"
        );
    }

    #[test]
    fn catches_comments_not_reaching_the_pane() {
        // Catches: the comments pane's `review.comment-*=<json>` ids not reaching the engine (or reaching it undated),
        // the chrome not listing the slide's threads for the pane, or Delete All on Slide enabled with nothing to
        // delete.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(original.clone());
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        assert!(state
            .ribbon_html()
            .contains(r#"aria-label="Delete All Comments on Slide" disabled"#));
        state
            .dispatch_chrome(r#"review.comment-new={"text":"Shorter title?","author":"Ann Lee"}"#)
            .expect("new comment");
        state.refresh_view(&original).expect("refresh");
        let html = state.ribbon_html();
        assert!(html.contains(r#"data-pcmslides="0:1""#), "{html}");
        assert!(
            html.contains(r#"&quot;author&quot;:&quot;Ann Lee&quot;"#)
                && html.contains(r#"&quot;text&quot;:&quot;Shorter title?&quot;"#)
                && html.contains(r#"&quot;initials&quot;:&quot;AL&quot;"#),
            "{html}"
        );
        assert!(!html.contains(r#"aria-label="Delete All Comments on Slide" disabled"#));
        let created = &state.edit.as_ref().unwrap().session.host.slides[0].comments[0].created;
        assert!(!created.is_empty(), "dated by the app");
        let id = state.edit.as_ref().unwrap().session.host.slides[0].comments[0]
            .id
            .clone();
        state
            .dispatch_chrome(&format!(
                r#"review.comment-reply={{"id":"{id}","text":"Yes","author":"Bo"}}"#
            ))
            .expect("reply");
        // getComments(): every slide's threads, with their slide, unsaved edits included.
        let all = state.comments_json();
        assert_eq!(all["comments"].as_array().map(Vec::len), Some(1), "{all}");
        assert_eq!(all["comments"][0]["slide"], 0, "{all}");
        assert_eq!(all["comments"][0]["replies"][0]["text"], "Yes", "{all}");
        state
            .dispatch_chrome("review.comment-delete-slide")
            .expect("delete on slide");
        state.refresh_view(&original).expect("refresh");
        assert!(state
            .ribbon_html()
            .contains(r#"data-pcomments="[]" data-pcmslides="""#));
    }

    #[test]
    fn catches_sections_not_reaching_the_rail_or_the_menu() {
        // Catches: the Section dialog's `home.section-add=<name>` / `home.section-rename=<name>` ids not reaching the
        // engine, the chrome not listing the sections for the rail's headers, or the Section menu offering Rename and
        // Move on a deck with no sections (or Move Up on the first section).
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(original.clone());
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let html = state.ribbon_html();
        assert!(!html.contains("data-psections"), "no sections yet");
        assert!(
            html.contains(r#"data-g="home.section-rename" aria-label="Rename Section" disabled"#)
        );
        state.active = 2;
        state
            .dispatch_chrome("home.section-add=Results")
            .expect("add section");
        state.refresh_view(&original).expect("refresh");
        let html = state.ribbon_html();
        assert!(
            html.contains(r#"data-psections="[[&quot;Default Section&quot;,0,2],[&quot;Results&quot;,2,3]]" data-psec="1""#),
            "{html}"
        );
        assert!(!html.contains(r#"aria-label="Move Section Up" disabled"#));
        assert!(html.contains(r#"aria-label="Move Section Down" disabled"#));
        state
            .dispatch_chrome("home.section-rename=Findings")
            .expect("rename");
        state.refresh_view(&original).expect("refresh");
        assert!(state.ribbon_html().contains("[&quot;Findings&quot;,2,3]"));
        assert!(
            state.dispatch_chrome("home.section-rename= ").is_err(),
            "a blank name is refused"
        );
    }

    #[test]
    fn catches_header_footer_dialog_id_not_reaching_the_engine() {
        // Catches: the Header & Footer dialog's `insert.header-footer=<json>` id not being parsed into the command's
        // args (or the chrome not reporting the slide's footer back), so Apply does nothing or the dialog opens empty.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(original.clone());
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        state
            .dispatch_chrome(r#"insert.header-footer={"footer":"Q3 review","slideNumber":true,"date":"off","applyTo":"slide"}"#)
            .expect("header & footer");
        state.refresh_view(&original).expect("refresh");
        let html = state.ribbon_html();
        assert!(
            html.contains(r#"data-phff="1" data-phfft="Q3 review""#),
            "{html}"
        );
        assert!(html.contains(r#"data-phfn="1""#));
        assert!(
            state.dispatch_chrome("insert.header-footer=nope").is_err(),
            "text that is not an object is refused, not read as turn everything off"
        );
        assert!(state.dispatch_chrome("insert.header-footer").is_err());
        state
            .dispatch_chrome(r#"design.background={"color":"1F4E79","hideGraphics":true}"#)
            .expect("format background");
        state.refresh_view(&original).expect("refresh");
        assert!(state.ribbon_html().contains(r#"data-pbghide="1""#));
        state
            .dispatch_chrome("transitions.effect=Fade")
            .expect("fade");
        state
            .dispatch_chrome("transitions.duration=1.25")
            .expect("duration");
        state
            .dispatch_chrome(r#"transitions.set={"after":2,"onClick":false}"#)
            .expect("timing");
        state.refresh_view(&original).expect("refresh");
        let html = state.ribbon_html();
        assert!(
            html.contains(r#"data-ptreffect="fade" data-ptrdir="" data-ptrorient="" data-ptrdur="1.25" data-ptrclick="0" data-ptrafter="2""#),
            "{html}"
        );
        // Slide Size (#1429): the dialog's JSON reaches the engine and the chrome reports the new size; an edit after it
        // still refreshes (the whole package is rescaled, so it takes the full refresh).
        state
            .dispatch_chrome(r#"design.slide-size={"size":"4:3","scale":"fit"}"#)
            .expect("slide size");
        state.refresh_view(&original).expect("refresh");
        assert!(
            state
                .ribbon_html()
                .contains(r#"data-pssw="10" data-pssh="7.5""#),
            "{}",
            state.ribbon_html()
        );
        // Variants (#1429): a colour and font scheme reach the saved theme and the chrome names them.
        state
            .dispatch_chrome(r#"design.colors={"scheme":"Green"}"#)
            .expect("colors");
        state
            .dispatch_chrome(r#"design.fonts={"scheme":"Georgia"}"#)
            .expect("fonts");
        state
            .refresh_view(&original)
            .expect("refresh after variants");
        assert!(
            state
                .ribbon_html()
                .contains(r#"data-pthc="Green" data-pthf="Georgia""#),
            "{}",
            state.ribbon_html()
        );
        // Themes (#1429): one pick sets both, and the chrome names the theme's colour and font sets.
        state
            .dispatch_chrome(r#"design.theme={"theme":"Forest"}"#)
            .expect("theme");
        state.refresh_view(&original).expect("refresh after theme");
        assert!(
            state
                .ribbon_html()
                .contains(r#"data-pthc="Green" data-pthf="Gill Sans MT""#),
            "{}",
            state.ribbon_html()
        );
        state
            .dispatch_chrome(r#"design.background={"reset":true}"#)
            .expect("background after resize");
        state.refresh_view(&original).expect("refresh after resize");
        let saved = state.save_bytes(&original).expect("save");
        let again = nitro_xml_pptx::editor::PptxEditor::open(&saved).expect("reopen");
        assert_eq!(again.session.host.slide_size_emu(), (9_144_000, 6_858_000));
    }

    #[test]
    fn catches_set_up_slide_show_not_reaching_the_chrome_or_the_player() {
        // Catches: the Set Up Show dialog's JSON (`slideshow.setup={...}`) not reaching the engine, the chrome not
        // giving the dialog and the Use Timings box their starting values, or the player's snapshot missing the setup.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(original.clone());
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        assert_eq!(
            state.slide_show(0).expect("show")["setup"]["kind"],
            "speaker"
        );
        state.ensure_edit(&bytes).expect("ensure_edit");
        state.refresh_view(&original).expect("refresh");
        assert!(state.ribbon_html().contains(r#"data-pstime="1""#));
        state
            .dispatch_chrome(r#"slideshow.setup={"kind":"kiosk","from":1,"to":1}"#)
            .expect("setup");
        state
            .dispatch_chrome("slideshow.use-timings")
            .expect("timings");
        state.refresh_view(&original).expect("refresh");
        let html = state.ribbon_html();
        assert!(html.contains(r#"data-pstime="0""#), "{html}");
        assert!(
            html.contains("&quot;kind&quot;:&quot;kiosk&quot;"),
            "{html}"
        );
        assert!(html.contains("&quot;from&quot;:1"), "{html}");
        let show = state.slide_show(0).expect("show");
        assert_eq!(show["setup"]["kind"], "kiosk");
        assert_eq!(show["setup"]["timings"], false);
        assert_eq!(show["setup"]["range"], serde_json::json!([1, 1]));
        assert!(state
            .dispatch_chrome(r#"slideshow.setup={"kind":"cinema"}"#)
            .is_err());
    }

    #[test]
    fn catches_insert_link_dialog_with_no_current_link_in_the_chrome() {
        // Catches: the chrome not naming the selected shape's link (`data-plink`), so Insert Hyperlink opens blank
        // over a linked shape, or a removed link still offered.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(original.clone());
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        state.dispatch_chrome("insert.text-box").expect("text box");
        state.refresh_view(&original).expect("refresh");
        assert!(state.ribbon_html().contains(r#"data-plink="""#));
        state
            .dispatch_chrome(r#"insert.link={"url":"https://example.com/c?a=1&b=2"}"#)
            .expect("link");
        state.refresh_view(&original).expect("refresh");
        let html = state.ribbon_html();
        assert!(
            html.contains(r#"data-plink="https://example.com/c?a=1&amp;b=2""#),
            "{html}"
        );
        state
            .dispatch_chrome(r#"insert.link={"remove":true}"#)
            .expect("remove");
        state.refresh_view(&original).expect("refresh");
        assert!(state.ribbon_html().contains(r#"data-plink="""#));
    }

    #[test]
    fn catches_inserted_chart_without_chart_design_state() {
        // Catches: Insert > Chart from the ribbon not reaching the engine, the chrome not naming the selected chart's
        // type (no Chart Design tab), Edit Data's read (`pptx-chart`) empty, or a type change from the ribbon lost.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(original.clone());
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        state
            .dispatch_chrome("insert.chart=bar")
            .expect("insert chart");
        state.refresh_view(&original).expect("refresh");
        let html = state.ribbon_html();
        assert!(html.contains("&quot;kind&quot;:&quot;bar&quot;"), "{html}");
        let data = state.chart_json();
        assert_eq!(
            data["chart"]["series"].as_array().map(Vec::len),
            Some(3),
            "{data}"
        );
        state
            .dispatch_chrome(
                r#"chart.edit-data={"categories":["A"],"series":[{"name":"S","values":[1]}]}"#,
            )
            .expect("edit data");
        state.dispatch_chrome("chart.type=line").expect("type");
        state.refresh_view(&original).expect("refresh");
        assert!(state
            .ribbon_html()
            .contains("&quot;kind&quot;:&quot;line&quot;"));
        assert_eq!(
            state.chart_json()["chart"]["categories"],
            serde_json::json!(["A"])
        );
    }

    #[test]
    fn catches_caret_on_a_pasted_shape_landing_in_another_shape() {
        // Catches: the viewer's painted shape id ("...-shape-2" after a cut and paste moved the title last) being used as an edit-session id, so the caret clamps to 0 on the empty rectangle that owns that id and typing goes to the end of the title.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(original.clone());
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        state.selected_ids = vec!["ppt/slides/slide1.xml-shape-0".to_owned()];
        state.dispatch_chrome("home.cut").expect("cut");
        state.dispatch_chrome("home.paste").expect("paste");
        state.refresh_view(&original).expect("refresh");
        let painted_title = "ppt/slides/slide1.xml-shape-2";
        let k = state.set_text_caret(painted_title, 5);
        assert_eq!(k, serde_json::json!([painted_title, 5]));
        let caret = state.text_caret.as_ref().expect("caret");
        assert_eq!(caret.offset, 5);
        assert_eq!(
            state.shape_text_on_slide(0, &caret.shape_id).as_deref(),
            Some("Nitro XML"),
            "the caret must be on the title, not on {}",
            caret.shape_id
        );
    }

    #[test]
    fn catches_bullet_marker_counted_in_the_caret_text_after_toggling_bullets() {
        // Catches: the flat text the caret and typing use spelling out the list marker the Bullets toggle drew ("• "),
        // so Home / End / word nav / find land one or two code points off in a bulleted shape and typed text is spliced
        // inside the marker; the offsets must be the ones range.rs counts (a marker is zero width).
        let (mut state, shape_id) = deck_state();
        type_str(
            &mut state,
            &[
                "Enter", "S", "e", "c", "o", "n", "d", " ", "w", "o", "r", "d",
            ],
        );
        state.dispatch_chrome("home.bullets").expect("bullets");
        let el = |state: &PptxState| {
            let edit = state.edit.as_ref().expect("edit");
            let slide = edit.session.host.slide(0).expect("slide");
            slide
                .elements
                .iter()
                .find(|e| e.id == shape_id)
                .expect("shape")
                .clone()
        };
        let markers = el(&state)
            .text_segments
            .iter()
            .filter(|s| s.is_list_marker)
            .count();
        assert_eq!(markers, 2, "one marker segment per paragraph");
        let text = state.shape_text_on_slide(0, shape_id).expect("text");
        assert_eq!(
            text, "Nitro XML\nSecond word",
            "no marker in the caret text"
        );
        assert_eq!(
            text.chars().count(),
            nitro_xml_pptx::edit::range::text_len(&el(&state)),
            "the caret text and range.rs count the same code points"
        );
        // Home in the second paragraph is offset 10; a character typed there is the paragraph's first.
        let t = type_at(&mut state, shape_id, 10, &["X"]);
        assert_eq!(t, "Nitro XML\nXSecond word");
        let el = el(&state);
        assert_eq!(
            el.text_segments.iter().filter(|s| s.is_list_marker).count(),
            2,
            "typing keeps the list markers"
        );
        // Find reports the match in the caret's offsets.
        let q = nitro_xml_pptx::edit::find::TextQuery {
            query: "Second".into(),
            match_case: true,
            whole_word: false,
        };
        let edit = state.edit.as_ref().expect("edit");
        let hits = nitro_xml_pptx::edit::find::find_text(&edit.session.host, &q);
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].start, hits[0].end), (11, 17));
    }

    #[test]
    fn catches_typed_text_with_a_new_line_named_paste_in_the_undo_list() {
        // Catches: Enter and Shift+Enter leaving a "Paste" step, which the text typed after them then folds into.
        let (mut state, shape_id) = deck_state();
        state.set_text_caret(shape_id, 9);
        for shift in [false, true] {
            state
                .type_key("Enter", false, false, false, shift)
                .expect("enter");
            type_str(&mut state, &["a", "b"]);
            let (undo, _) = state
                .edit
                .as_ref()
                .expect("edit")
                .history_labels()
                .expect("labels");
            assert_eq!(undo.first().map(String::as_str), Some("Typing"), "{undo:?}");
            assert!(!undo.iter().any(|l| l == "Paste"), "{undo:?}");
        }
    }

    #[test]
    fn catches_typing_run_undoing_as_one_step() {
        // Catches: typing " Rocks" into a pptx title recording one undo step per
        // character, so Ctrl+Z removes only "s" instead of the whole run (#527).
        let (mut state, shape_id) = deck_state();
        type_str(&mut state, &[" ", "R", "o", "c", "k", "s"]);
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XML Rocks")
        );
        assert_eq!(done_len(&state), 1);
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XML")
        );
        assert!(!state.edit.as_ref().expect("edit").can_undo());
    }

    #[test]
    fn catches_paste_of_two_paragraphs_undoing_as_one_step() {
        // Catches: pasting two paragraphs into a pptx title recording one undo step
        // per character — and Enter dropping the paragraph break — so one Ctrl+Z
        // removes only the last character instead of the whole paste (#527).
        let (mut state, shape_id) = deck_state();
        type_str(
            &mut state,
            &["P", "a", "r", "a", "1", "Enter", "P", "a", "r", "a", "2"],
        );
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XMLPara1\nPara2")
        );
        assert_eq!(done_len(&state), 1);
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XML")
        );
        assert!(!state.edit.as_ref().expect("edit").can_undo());
    }

    #[test]
    fn catches_paste_text_caret_and_undo_depth_and_typing_after_it() {
        // Catches: pasteText leaving the caret where it was (so the next key lands before the pasted text), merging into the typing run before it, or needing more than one undo.
        let (mut state, shape_id) = deck_state();
        type_str(&mut state, &["!"]);
        let (k, removed) = state
            .paste_text(Some((shape_id, 10, None)), "\u{0}A\r\nB")
            .expect("paste");
        assert_eq!(removed, 1);
        assert_eq!(k, serde_json::json!([shape_id, 13]));
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XML!A\nB")
        );
        type_str(&mut state, &["C"]);
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XML!A\nBC")
        );
        assert_eq!(
            done_len(&state),
            3,
            "typing, paste and typing are three steps"
        );
        state.dispatch_chrome("edit.undo").expect("undo typing");
        state.dispatch_chrome("edit.undo").expect("undo paste");
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XML!")
        );
        let err = state
            .paste_text(Some((shape_id, 99, None)), "x")
            .expect_err("past the end");
        assert!(err.starts_with("paste_bad_range: "), "{err}");
    }

    /// Type `keys` with the caret at code-point `at`, then return the title text.
    fn type_at(state: &mut PptxState, shape_id: &str, at: usize, keys: &[&str]) -> String {
        state.set_text_caret(shape_id, at);
        type_str(state, keys);
        state.shape_text_on_slide(0, shape_id).expect("text")
    }

    fn undo_redo_roundtrip(state: &mut PptxState, shape_id: &str, typed: &str) {
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XML"),
            "one undo restores exactly the pre-typing text"
        );
        state.dispatch_chrome("edit.redo").expect("redo");
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some(typed)
        );
        state.dispatch_chrome("edit.undo").expect("undo again");
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XML")
        );
    }

    #[test]
    fn catches_undo_of_typing_at_start_middle_end_losing_original_text() {
        // Catches: the typing-run inverse restoring a range derived from the caret
        // offset instead of the pre-edit snapshot, so undo (or redo) of a run typed at
        // the start, middle or end of the title dropped original characters.
        for (at, expect) in [(0, "abNitro XML"), (5, "Nitroab XML"), (9, "Nitro XMLab")] {
            let (mut state, shape_id) = deck_state();
            let typed = type_at(&mut state, shape_id, at, &["a", "b"]);
            assert_eq!(typed, expect);
            assert_eq!(done_len(&state), 1, "one step for the run at {at}");
            undo_redo_roundtrip(&mut state, shape_id, expect);
        }
    }

    #[test]
    fn catches_undo_of_emoji_typing_using_byte_or_utf16_offsets() {
        // Catches: caret offsets treated as bytes or UTF-16 units, so typing after a
        // multi-byte character or an astral emoji split it (or panicked) and undo
        // restored the wrong text.
        let (mut state, shape_id) = deck_state();
        let t = type_at(&mut state, shape_id, 9, &["é", "😀", "x"]);
        assert_eq!(t, "Nitro XMLé😀x");
        // Caret now sits after the emoji's code point (offset 11); insert before "x".
        state.set_text_caret(shape_id, 11);
        type_str(&mut state, &["z"]);
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XMLé😀zx")
        );
        state.dispatch_chrome("edit.undo").expect("undo z");
        state.dispatch_chrome("edit.undo").expect("undo run");
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XML")
        );
        // Typing in the middle of the 4-byte emoji's neighbours keeps the text intact.
        let t = type_at(&mut state, shape_id, 4, &["😀"]);
        assert_eq!(t, "Nitr😀o XML");
        state.set_text_caret(shape_id, 5);
        type_str(&mut state, &["!"]);
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitr😀!o XML")
        );
    }

    #[test]
    fn catches_undo_after_typing_across_differently_formatted_runs() {
        // Catches: undo of a run typed at a bold/plain run boundary restoring the text
        // but flattening or merging the original runs, losing the title's formatting.
        let (mut state, shape_id) = deck_state();
        let before: Vec<(String, bool)> = {
            let edit = state.edit.as_mut().expect("edit");
            let slide = edit.session.host.slide_mut(0).expect("slide");
            let el = slide
                .elements
                .iter_mut()
                .find(|e| e.id == shape_id)
                .expect("title");
            let mut bold = el.text_segments[0].clone();
            bold.text = "Nitro".into();
            bold.bold = true;
            let mut plain = bold.clone();
            plain.text = " XML".into();
            plain.bold = false;
            el.text_segments = vec![bold, plain];
            el.text = Some("Nitro XML".into());
            el.text_segments
                .iter()
                .map(|s| (s.text.clone(), s.bold))
                .collect()
        };
        // Type exactly on the boundary (offset 5), then undo and redo.
        let typed = type_at(&mut state, shape_id, 5, &["a", "b"]);
        assert_eq!(typed.chars().count(), 11);
        state.dispatch_chrome("edit.undo").expect("undo");
        let after: Vec<(String, bool)> = state
            .edit
            .as_ref()
            .expect("edit")
            .session
            .host
            .slide(0)
            .expect("slide")
            .elements
            .iter()
            .find(|e| e.id == shape_id)
            .expect("title")
            .text_segments
            .iter()
            .map(|s| (s.text.clone(), s.bold))
            .collect();
        assert_eq!(after, before);
        state.dispatch_chrome("edit.redo").expect("redo");
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some(typed.as_str())
        );
    }

    #[test]
    fn catches_paste_undo_and_redo_not_round_tripping_whole_paste() {
        // Catches: redo after undoing a multi-paragraph paste re-applying only its
        // last character (the paste is folded into one step whose `after` is the whole
        // pasted text).
        let (mut state, shape_id) = deck_state();
        let keys = ["P", "1", "Enter", "P", "2"];
        let typed = type_at(&mut state, shape_id, 9, &keys);
        assert_eq!(typed, "Nitro XMLP1\nP2");
        undo_redo_roundtrip(&mut state, shape_id, &typed);
    }

    #[test]
    fn catches_backspace_run_undoing_separately_from_typing_run() {
        // Catches: a backspace run merging into the preceding typing run, so one
        // Ctrl+Z removes the typed text instead of restoring it first (#527).
        let (mut state, shape_id) = deck_state();
        type_str(&mut state, &["a", "b"]);
        assert_eq!(done_len(&state), 1);
        type_str(&mut state, &["Backspace", "Backspace"]);
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XML")
        );
        assert_eq!(done_len(&state), 2);
        state.dispatch_chrome("edit.undo").expect("undo del run");
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XMLab")
        );
        state.dispatch_chrome("edit.undo").expect("undo ins run");
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XML")
        );
    }

    #[test]
    fn catches_ribbon_command_breaking_typing_run() {
        // Catches: typing after a ribbon command folding into the earlier run, so one
        // Ctrl+Z removes text typed on both sides of the command (#527).
        let (mut state, shape_id) = deck_state();
        type_str(&mut state, &["a"]);
        state.dispatch_chrome("home.bold").expect("bold");
        type_str(&mut state, &["b"]);
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XMLab")
        );
        assert_eq!(done_len(&state), 3);
        state.dispatch_chrome("edit.undo").expect("undo b");
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XMLa")
        );
        assert_eq!(done_len(&state), 2);
    }

    #[test]
    fn catches_refresh_view_breaking_typing_run() {
        // Catches: refresh_view (run after every handled key) dropping the typing
        // tracker, so the second character of a run starts a new undo step (#527).
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("deck.pptx"));
        let (mut state, shape_id) = deck_state();
        type_str(&mut state, &["R"]);
        state.refresh_view(&bytes).expect("refresh_view");
        type_str(&mut state, &["o"]);
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XMLRo")
        );
        assert_eq!(done_len(&state), 1);
    }

    #[test]
    fn catches_coalesced_run_key_splitting_the_undo_run_or_misplacing_the_caret() {
        // Catches: the loader's folded `text:` key (characters typed while a key is in flight) becoming a second
        // undo step, leaving the caret one code point after the run, or a typed word such as "Home" being
        // read as the Home key (or the reverse).
        let (mut state, shape_id) = deck_state();
        type_str(&mut state, &["R"]);
        type_str(&mut state, &["text:ab\u{e9}", "c"]);
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro XMLRab\u{e9}c")
        );
        assert_eq!(state.text_caret.as_ref().map(|c| c.offset), Some(14));
        assert_eq!(done_len(&state), 1);
        assert!(!state
            .type_key("Home", false, false, false, false)
            .expect("Home"));
    }

    #[test]
    fn catches_folded_nudge_key_not_matching_the_same_presses_one_by_one() {
        // Catches: `ArrowRight*3` aiming all three edits from the same unrefreshed view (one nudge in total), or
        // recording fewer undo steps than three single presses (one Ctrl+Z must still revert one nudge).
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("deck.pptx"));
        let (mut folded, id) = deck_state();
        let (mut single, _) = deck_state();
        let x_of = |st: &mut PptxState| {
            let slide = st.pres.slide(0).expect("slide");
            slide.elements.iter().find(|e| e.id == id).expect("shape").x
        };
        let x0 = x_of(&mut folded);
        assert!(folded
            .type_key("ArrowRight*3", false, false, false, false)
            .expect("folded"));
        folded.refresh_view(&bytes).expect("refresh");
        for _ in 0..3 {
            assert!(single
                .type_key("ArrowRight", false, false, false, false)
                .expect("single"));
            single.refresh_view(&bytes).expect("refresh");
        }
        let (a, b) = (x_of(&mut folded), x_of(&mut single));
        assert_eq!(a, b);
        assert!((a - (x0 + 24.0)).abs() < 0.01, "moved {} px", a - x0);
        assert_eq!(done_len(&folded), done_len(&single));
    }

    /// `(x, y, width, height, rotation)` of the deck's first shape as the painted view has it.
    fn frame_of(state: &mut PptxState, id: &str) -> (f64, f64, f64, f64, f64) {
        let slide = state.pres.slide(0).expect("slide");
        let e = slide.elements.iter().find(|e| e.id == id).expect("shape");
        (e.x, e.y, e.width, e.height, e.rotation.unwrap_or(0.0))
    }

    #[test]
    fn catches_shift_arrow_resize_moving_the_corner_or_costing_more_than_one_undo_per_press() {
        // Catches: Shift+Arrow resizing from the centre (top-left drifting), the step ignoring Ctrl, a folded
        // `ArrowRight*3` aiming every press from the same view, a press taking more than one undo step, or the
        // resize firing while text is edited (where Shift+Arrow extends the text selection).
        let bytes: Arc<[u8]> = Arc::from(
            std::fs::read(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx"),
            )
            .expect("deck.pptx"),
        );
        let (mut state, id) = deck_state();
        let (x, y, w, h, _) = frame_of(&mut state, id);
        assert!(state
            .type_key("ArrowRight", false, false, false, true)
            .expect("grow"));
        state.refresh_view(&bytes).expect("refresh");
        assert_eq!(frame_of(&mut state, id), (x, y, w + 8.0, h, 0.0));
        assert_eq!(done_len(&state), 1);
        assert!(state
            .type_key("ArrowDown", true, false, false, true)
            .expect("grow 1px"));
        state.refresh_view(&bytes).expect("refresh");
        assert_eq!(frame_of(&mut state, id), (x, y, w + 8.0, h + 1.0, 0.0));
        assert!(state
            .type_key("ArrowLeft*3", false, false, false, true)
            .expect("shrink x3"));
        state.refresh_view(&bytes).expect("refresh");
        assert_eq!(
            frame_of(&mut state, id),
            (x, y, w + 8.0 - 24.0, h + 1.0, 0.0)
        );
        assert_eq!(done_len(&state), 5, "one undo step per press");
        let before = done_len(&state);
        state.text_edit = true;
        assert!(!state
            .type_key("ArrowRight", false, false, false, true)
            .expect("text edit"));
        assert!(!state
            .type_key("ArrowRight", false, false, true, false)
            .expect("text edit"));
        assert_eq!(done_len(&state), before);
    }

    #[test]
    fn catches_alt_arrow_rotate_turning_the_wrong_way_or_taking_extra_undo_steps() {
        // Catches: Alt+Right turning counter-clockwise (or Alt+Left clockwise), the angle not wrapping into
        // 0..360, a press costing more than one undo step, or Alt with Up/Down rotating.
        let bytes: Arc<[u8]> = Arc::from(
            std::fs::read(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx"),
            )
            .expect("deck.pptx"),
        );
        let (mut state, id) = deck_state();
        assert!(state
            .type_key("ArrowRight", false, false, true, false)
            .expect("cw"));
        state.refresh_view(&bytes).expect("refresh");
        assert_eq!(frame_of(&mut state, id).4, 15.0);
        assert!(state
            .type_key("ArrowLeft*2", false, false, true, false)
            .expect("ccw x2"));
        state.refresh_view(&bytes).expect("refresh");
        assert_eq!(frame_of(&mut state, id).4, 345.0);
        assert_eq!(done_len(&state), 3);
        assert!(!state
            .type_key("ArrowUp", false, false, true, false)
            .expect("alt up"));
        assert_eq!(done_len(&state), 3);
    }

    #[test]
    fn catches_shape_commands_with_nothing_selected_acting_on_the_first_shape_or_staying_enabled() {
        // Catches: Bold / Fill / Rotate with no selection silently landing on the slide's first shape (the old
        // fallback), or their ribbon buttons staying enabled so the click does nothing visible.
        let (mut state, _) = deck_state();
        state.selected_ids.clear();
        state
            .edit
            .as_mut()
            .expect("edit")
            .select_elements(Vec::<String>::new());
        for id in [
            "home.bold",
            "home.shape-fill",
            "arrange.rotate-right",
            "home.bring-to-front",
        ] {
            let err = state.dispatch_chrome(id).expect_err(id);
            assert!(err.contains("no_selection"), "{id}: {err}");
        }
        assert_eq!(done_len(&state), 0);
        let strip = state.ribbon_html();
        for id in ["home.bold", "arrange.flip-horizontal"] {
            let at = strip.find(&format!("data-g=\"{id}\"")).expect(id);
            let tag_end = strip[at..].find('>').expect("tag end");
            assert!(
                strip[at..at + tag_end].contains("disabled"),
                "{id} enabled: {strip}"
            );
        }
    }

    #[test]
    fn catches_refresh_view_dropping_pptx_text_caret() {
        // Catches: refresh_view resetting text_caret to None so typing/Backspace after
        // replace_range_with_char or mid-box type_key jumps to the end of the shape (#561).
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("deck.pptx"));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let shape_id = "ppt/slides/slide1.xml-shape-0";
        state.selected_ids = vec![shape_id.to_owned()];
        state
            .replace_range_with_char(shape_id, 0, 4, 'Q')
            .expect("replace");
        state.refresh_view(&bytes).expect("refresh_view");
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Qo XML")
        );
        assert_eq!(state.text_caret.as_ref().map(|c| c.offset), Some(1));
        assert!(state
            .type_key("Backspace", false, false, false, false)
            .expect("bs"));
        state.refresh_view(&bytes).expect("refresh_view 2");
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("o XML")
        );
        assert_eq!(state.text_caret.as_ref().map(|c| c.offset), Some(0));
    }

    /// Every string the first paint of `state` interns (style values, tags, text).
    fn painted_strings(state: &mut PptxState) -> Vec<String> {
        let mut strings = crate::transport::StringTable::new();
        let mut commands = nitro_xml_render::CommandBuffer::new();
        let mut measures = nitro_xml_render::measure::MeasureBatch::default();
        let mut outlines = nitro_xml_render::measure::OutlineBatch::default();
        let mut reads = nitro_xml_render::LayoutReadBatch::default();
        state.paint(
            &mut strings,
            &mut commands,
            &mut measures,
            &mut outlines,
            &mut reads,
        );
        (0..strings.len())
            .filter_map(|id| strings.resolve(id).map(str::to_owned))
            .collect()
    }

    /// Slide 1 of the sample deck with its title emptied; the end mark `end` is what holds the format.
    fn empty_title_state(end: &str) -> (PptxState, Arc<[u8]>) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let bytes = std::fs::read(&path).expect("deck.pptx");
        let name = "ppt/slides/slide1.xml";
        let xml = slide_text(&bytes);
        let from = xml.find("<a:p>").expect("paragraph");
        let to = from + xml[from..].find("</a:p>").expect("end") + "</a:p>".len();
        let xml = format!("{}<a:p>{end}</a:p>{}", &xml[..from], &xml[to..]);
        let bytes: Arc<[u8]> = Arc::from(crate::chart_notice_tests::swap_part(
            &bytes,
            name,
            xml.as_bytes(),
        ));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let id = "ppt/slides/slide1.xml-shape-0";
        state.selected_ids = vec![id.to_owned()];
        state.set_text_caret(id, 0);
        (state, bytes)
    }

    fn slide_text(bytes: &[u8]) -> String {
        let mut p = nitro_xml::opc::opc::Package::open(bytes).expect("package");
        p.text("ppt/slides/slide1.xml")
            .expect("read")
            .expect("slide")
            .to_owned()
    }

    #[test]
    fn catches_text_typed_in_an_empty_box_losing_the_format_the_box_holds() {
        // Catches: the first text of an empty box, and of the paragraph Enter adds, shown and saved in the default size
        // and weight though the box (its `a:endParaRPr`) holds 32 pt, bold, italic, a colour and a language.
        let props = r#"b="1" i="1" lang="de-DE" sz="3200"><a:solidFill><a:srgbClr val="154A82"/></a:solidFill>"#;
        let (mut state, original) =
            empty_title_state(&format!("<a:endParaRPr {props}</a:endParaRPr>"));
        type_str(&mut state, &["a", "b", "Enter", "c"]);
        state.refresh_view(&original).expect("refresh_view");
        state.selected_ids.clear();
        let shown = painted_strings(&mut state);
        for look in ["42.6667px", "#154a82", "italic"] {
            assert!(
                shown.iter().any(|s| s.eq_ignore_ascii_case(look)),
                "{look} is not on the slide: {shown:?}"
            );
        }
        let saved = state.save_bytes(&original).expect("save");
        let xml = slide_text(&saved);
        for text in ["ab", "c"] {
            let run = format!("<a:r><a:rPr {props}</a:rPr><a:t>{text}</a:t></a:r>");
            assert!(xml.contains(&run), "{text}: {xml}");
        }
        let reopened = painted_strings(&mut PptxState::open(Arc::from(saved)).unwrap());
        assert_eq!(shown, reopened);
    }

    #[test]
    fn catches_bold_unpressed_after_typing_in_an_empty_box_made_bold() {
        // Catches: Bold and Italic pressed for an empty box, then showing released once text is typed in it though the
        // text is bold and italic, so the next press did nothing.
        for end in [
            r#"<a:endParaRPr lang="de-DE" sz="3200"/>"#,
            r#"<a:endParaRPr lang="de-DE"/>"#,
            "",
        ] {
            let (mut state, original) = empty_title_state(end);
            let title = state.selected_ids[0].clone();
            let pressed = |state: &PptxState| {
                let edit = state.edit.as_ref().expect("edit");
                let on = nitro_xml_pptx::editor::pressed_commands(&edit.session, 0, Some(&title));
                ["home.bold", "home.italic"].map(|id| on.contains(&id))
            };
            assert_eq!(pressed(&state), [false, false], "{end}");
            state.dispatch_chrome("home.bold").expect("bold");
            state.dispatch_chrome("home.italic").expect("italic");
            assert_eq!(pressed(&state), [true, true], "{end}: empty");
            type_str(&mut state, &["a", "b"]);
            assert_eq!(pressed(&state), [true, true], "{end}: typed");
            let run = |state: &mut PptxState| {
                let xml = slide_text(&state.save_bytes(&original).expect("save"));
                let to = xml.find("<a:t>ab</a:t>").expect("the text");
                let from = xml[..to].rfind("<a:rPr").expect("its format");
                xml[from..to].to_owned()
            };
            let xml = run(&mut state);
            assert!(
                xml.contains(r#"b="1""#) && xml.contains(r#"i="1""#),
                "{end}: {xml}"
            );
            state.dispatch_chrome("home.bold").expect("off");
            assert_eq!(pressed(&state), [false, true], "{end}: bold off");
            let xml = run(&mut state);
            assert!(!xml.contains(r#"b="1""#), "{end}: {xml}");
        }
    }

    #[test]
    fn catches_a_format_picked_for_an_empty_box_lost_or_stuck() {
        // Catches: a size or Bold picked for an empty box that already holds one read back as the old one (Bold could not
        // be turned off again), and either lost when the deck was saved before anything was typed.
        let end = r#"<a:endParaRPr lang="de-DE" sz="3200"/>"#;
        let (mut state, original) = empty_title_state(end);
        let title = state.selected_ids[0].clone();
        let bold = |state: &PptxState| {
            let edit = state.edit.as_ref().expect("edit");
            nitro_xml_pptx::editor::pressed_commands(&edit.session, 0, Some(&title))
                .contains(&"home.bold")
        };
        let mark = |state: &mut PptxState| {
            let xml = slide_text(&state.save_bytes(&original).expect("save"));
            let from = xml.find("<a:endParaRPr").expect("the end mark");
            let to = from + xml[from..].find('>').expect("its end");
            xml[from..to].to_owned()
        };
        assert_eq!(mark(&mut state), end.trim_end_matches('>'), "untouched");
        for on in [true, false, true] {
            state.dispatch_chrome("home.bold").expect("bold");
            assert_eq!(bold(&state), on);
        }
        state.dispatch_chrome("home.font-size=44").expect("size");
        let el = |state: &PptxState| {
            let edit = state.edit.as_ref().expect("edit");
            edit.session.host.slide(0).expect("slide").elements[0].clone()
        };
        let px = nitro_xml_pptx::edit::range::style_at(&el(&state), 0).font_size;
        assert!((px.expect("size") - 44.0 * 96.0 / 72.0).abs() < 0.01);
        let saved = mark(&mut state);
        for attr in [r#"lang="de-DE""#, r#"sz="4400""#, r#"b="1""#] {
            assert!(saved.contains(attr), "{attr}: {saved}");
        }
        type_str(&mut state, &["a", "Backspace"]);
        assert!(bold(&state), "emptied");
        let saved = mark(&mut state);
        for attr in [r#"sz="4400""#, r#"b="1""#] {
            assert!(saved.contains(attr), "emptied, {attr}: {saved}");
        }
    }

    #[test]
    fn catches_rotated_text_box_unrotated_and_autofit_height_changing_after_a_geometry_edit() {
        // Catches: a rotated text box painted without `rotate(..)` (the text kept its
        // unrotated pose after the rotate handle was released, and on reopen), and a
        // spAutoFit box painted at the measured height on open but at another height after an
        // edit, so the in-session view and a reopen of the saved bytes disagree.
        let (mut state, shape_id) = deck_state();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let opened = painted_strings(&mut PptxState::open(Arc::from(original.clone())).unwrap());
        assert!(
            opened.iter().any(|s| s == "154px"),
            "spAutoFit title keeps its authored a:ext height on open"
        );
        assert!(!opened.iter().any(|s| s.starts_with("rotate(")));

        let spec = serde_json::json!({
            "command": "patchShapeGeometry",
            "slideIndex": 0,
            "elementId": shape_id,
            "rotation": 30.0,
        });
        state.apply_raw_edit(&spec.to_string()).expect("rotate");
        state.refresh_view(&original).expect("refresh_view");
        state.selected_ids.clear();
        let in_session = painted_strings(&mut state);
        let saved = state.save_bytes(&original).expect("save");
        let reopened = painted_strings(&mut PptxState::open(Arc::from(saved)).unwrap());

        assert!(
            in_session.iter().any(|s| s == "rotate(30deg)"),
            "rotated text box must paint a rotate transform"
        );
        assert!(in_session.iter().any(|s| s == "154px"));
        assert_eq!(
            in_session, reopened,
            "in-session paint must equal a reopen of the saved bytes"
        );
    }

    #[test]
    fn catches_autofit_refit_needing_a_second_undo_or_missing_from_the_saved_cy() {
        // Catches: the measured spAutoFit height written as its own history step (Ctrl+Z restored
        // the text but left the grown box, or took two presses), not folded into the text edit, and
        // a refit that never reached the model so a save wrote the old a:ext/@cy.
        let (mut state, shape_id) = deck_state();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        type_str(&mut state, &["!"]);
        assert_eq!(done_len(&state), 1);
        state.refresh_view(&original).expect("refresh_view");
        // The painter queues a ScrollHeight read for the edited title; answer it with 200px.
        let mut strings = crate::transport::StringTable::new();
        let mut commands = nitro_xml_render::CommandBuffer::new();
        let mut measures = nitro_xml_render::measure::MeasureBatch::default();
        let mut outlines = nitro_xml_render::measure::OutlineBatch::default();
        let mut reads = nitro_xml_render::LayoutReadBatch::default();
        state.paint(
            &mut strings,
            &mut commands,
            &mut measures,
            &mut outlines,
            &mut reads,
        );
        let (nodes, kinds, _) = reads.take_requests();
        assert!(!nodes.is_empty());
        let mut values = vec![0.0; nodes.len() * 4];
        let mut measured = 0;
        for (i, kind) in kinds.iter().enumerate() {
            if *kind == nitro_xml_render::measure::LayoutReadKind::ScrollHeight as u8 {
                values[i * 4] = 200.0;
                measured += 1;
            }
        }
        assert_eq!(measured, 1, "only the edited spAutoFit title is measured");
        reads.set_results(&values).expect("results");
        state.paint(
            &mut strings,
            &mut commands,
            &mut measures,
            &mut outlines,
            &mut reads,
        );
        let specs = state.commit_resolved_refits().expect("refit");
        assert_eq!(specs.len(), 1);
        assert_eq!(done_len(&state), 1, "text and height are one undo step");
        let saved = state.save_bytes(&original).expect("save");
        let reopened = painted_strings(&mut PptxState::open(Arc::from(saved)).unwrap());
        assert!(
            reopened.iter().any(|s| s == "200px"),
            "saved cy carries the refit"
        );
        state
            .edit
            .as_mut()
            .expect("edit")
            .session
            .undo()
            .expect("undo");
        let undone = state.save_bytes(&original).expect("save");
        let undone = painted_strings(&mut PptxState::open(Arc::from(undone)).unwrap());
        assert!(undone.iter().any(|s| s == "154px") && !undone.iter().any(|s| s == "200px"));
        let _ = shape_id;
    }

    /// Paint once; answer every queued ScrollHeight read with `height`; paint again so the
    /// answers apply; then commit what was decided. Returns the number of commits.
    fn measure_and_commit(state: &mut PptxState, height: f64) -> usize {
        let mut strings = crate::transport::StringTable::new();
        let mut commands = nitro_xml_render::CommandBuffer::new();
        let mut measures = nitro_xml_render::measure::MeasureBatch::default();
        let mut outlines = nitro_xml_render::measure::OutlineBatch::default();
        let mut reads = nitro_xml_render::LayoutReadBatch::default();
        state.paint(
            &mut strings,
            &mut commands,
            &mut measures,
            &mut outlines,
            &mut reads,
        );
        let (_, kinds, _) = reads.take_requests();
        let mut values = vec![0.0; kinds.len() * 4];
        for (i, kind) in kinds.iter().enumerate() {
            if *kind == nitro_xml_render::measure::LayoutReadKind::ScrollHeight as u8 {
                values[i * 4] = height;
            }
        }
        reads.set_results(&values).expect("results");
        state.paint(
            &mut strings,
            &mut commands,
            &mut measures,
            &mut outlines,
            &mut reads,
        );
        state.commit_resolved_refits().expect("refit").len()
    }

    /// The demo deck with its first title shrinking its text on overflow, `room` px high, after `text` was typed.
    fn norm_fit_state(text: &[&str]) -> (PptxState, Vec<u8>) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let (mut state, shape_id) = deck_state();
        let spec = serde_json::json!({
            "command": "setShapeAutofit", "slideIndex": 0, "elementId": shape_id, "mode": "normal",
        });
        state.apply_raw_edit(&spec.to_string()).expect("autofit");
        state.refresh_view(&original).expect("refresh_view");
        assert_eq!(pending(&state), 1, "turning it on fits the text");
        assert_eq!(measure_and_commit(&mut state, 60.0), 0);
        type_str(&mut state, text);
        state.refresh_view(&original).expect("refresh_view");
        (state, original)
    }

    fn slide1_xml(state: &mut PptxState, original: &[u8]) -> String {
        let saved = state.save_bytes(original).expect("save");
        let mut zip = nitro_xml::opc::zip::ZipPackage::open(&saved).expect("zip");
        let xml = zip.read("ppt/slides/slide1.xml").expect("read");
        String::from_utf8(xml.expect("part")).expect("utf8")
    }

    #[test]
    fn catches_shrink_text_on_overflow_not_shrinking_while_typing() {
        // Catches: text typed into a "Shrink text on overflow" box running over its end at full size, the scale missing
        // from the saved file, or a scale that takes an undo step of its own.
        let (mut state, original) = norm_fit_state(&["a"]);
        let done = done_len(&state);
        assert_eq!(pending(&state), 1);
        // Too high: a smaller size is tried, then measured again and kept.
        assert_eq!(measure_and_commit(&mut state, 190.0), 1);
        assert_eq!(pending(&state), 1, "the new size is measured too");
        state.refresh_view(&original).expect("refresh_view");
        let xml = slide1_xml(&mut state, &original);
        let scale = xml
            .split("<a:normAutofit fontScale=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .and_then(|v| v.parse::<u32>().ok())
            .expect("the file states the scale");
        assert!((25_000..100_000).contains(&scale), "{scale}");
        assert_eq!(done_len(&state), done, "part of the typing's undo step");
        assert_eq!(measure_and_commit(&mut state, 153.0), 0);
        assert_eq!(pending(&state), 0);
        let edit = state.edit.as_mut().expect("edit");
        edit.session.undo().expect("undo");
        assert!(!slide1_xml(&mut state, &original).contains("fontScale"));
    }

    #[test]
    fn catches_a_larger_font_overflowing_a_box_that_shrinks_its_text() {
        // Catches: a font size, a smaller box or a paste that no longer fits leaving the text at full size, because only
        // typing asked for a measurement.
        let (mut state, original) = norm_fit_state(&["a"]);
        assert_eq!(measure_and_commit(&mut state, 60.0), 0);
        let id = state.selected_ids[0].clone();
        let spec = serde_json::json!({
            "command": "patchShapeGeometry", "slideIndex": 0, "elementId": id, "height": 40.0,
        });
        state.apply_raw_edit(&spec.to_string()).expect("resize");
        state.refresh_view(&original).expect("refresh_view");
        assert_eq!(pending(&state), 1);
        assert_eq!(measure_and_commit(&mut state, 60.0), 1);
        // A move changes nothing about the fit.
        state.refresh_view(&original).expect("refresh_view");
        while pending(&state) > 0 {
            measure_and_commit(&mut state, 39.0);
            state.refresh_view(&original).expect("refresh_view");
        }
        let spec = serde_json::json!({
            "command": "patchShapeGeometry", "slideIndex": 0, "elementId": id, "x": 40.0,
        });
        state.apply_raw_edit(&spec.to_string()).expect("move");
        state.refresh_view(&original).expect("refresh_view");
        assert_eq!(pending(&state), 0);
    }

    fn pending(state: &PptxState) -> usize {
        state.sp_autofit.pending_refits(state.active)
    }

    #[test]
    fn catches_coalesced_typing_run_leaving_a_refit_pending_forever() {
        // Catches: a typing run of several keys (each one re-opening the view) leaving a refit
        // request that no measurement ever answers, so a save waits for it until it gives up.
        let (mut state, _) = deck_state();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        for key in ["a", "b", "c"] {
            type_str(&mut state, &[key]);
            state.refresh_view(&original).expect("refresh_view");
        }
        assert_eq!(pending(&state), 1);
        assert_eq!(measure_and_commit(&mut state, 200.0), 1);
        assert_eq!(pending(&state), 0);
        assert_eq!(
            done_len(&state),
            1,
            "the whole run and its refit are one step"
        );
    }

    #[test]
    fn catches_refit_for_a_deleted_shape_staying_pending() {
        // Catches: an edited autofit shape removed before it is measured (delete, or undo of its
        // insert) keeping its request forever, since no paint ever queues a read for it.
        let (mut state, shape_id) = deck_state();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        type_str(&mut state, &["a"]);
        state.refresh_view(&original).expect("refresh_view");
        assert_eq!(pending(&state), 1);
        let spec = serde_json::json!({
            "command": "deleteShape", "slideIndex": 0, "elementId": shape_id,
        });
        state.apply_raw_edit(&spec.to_string()).expect("delete");
        state.refresh_view(&original).expect("refresh_view");
        assert_eq!(measure_and_commit(&mut state, 200.0), 0);
        assert_eq!(pending(&state), 0);
    }

    #[test]
    fn catches_refit_on_another_slide_holding_back_a_save() {
        // Catches: an edit on one slide followed by a switch to another leaving a request that
        // only that slide's paint can answer. The save on the other slide must still resolve, and
        // write the same height as editing and saving on the edited slide directly.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).expect("deck.pptx");
        let saved_title = |state: &mut PptxState| {
            let saved = state.save_bytes(&original).expect("save");
            painted_strings(&mut PptxState::open(Arc::from(saved)).unwrap())
        };
        // Direct: edit slide 0, measure on it, save.
        let (mut direct, _) = deck_state();
        type_str(&mut direct, &["a"]);
        direct.refresh_view(&original).expect("refresh_view");
        assert_eq!(measure_and_commit(&mut direct, 200.0), 1);
        let want = saved_title(&mut direct);
        assert!(want.iter().any(|s| s == "200px"));
        // Switched: edit slide 0, show slide 1 before the refit lands, then measure slide 0 in a
        // measurement paint (what save does) and return to slide 1.
        let (mut state, _) = deck_state();
        type_str(&mut state, &["a"]);
        state.refresh_view(&original).expect("refresh_view");
        state.set_active_slide(1).expect("switch");
        assert_eq!(pending(&state), 0, "nothing pending on the shown slide");
        assert_eq!(state.sp_autofit.pending_other_slides(1), vec![0]);
        state.begin_measure_slide(0);
        assert_eq!(measure_and_commit(&mut state, 200.0), 1);
        state.end_measure_slide();
        assert_eq!(state.active, 1);
        assert!(state.sp_autofit.pending_other_slides(1).is_empty());
        assert_eq!(
            saved_title(&mut state),
            want,
            "slide 0 cy matches a direct edit"
        );
    }

    #[test]
    fn catches_typing_after_a_line_break_turning_it_into_a_paragraph_break() {
        // Catches: any edit of a shape holding an `a:br` rewriting the break as a new paragraph
        // (the flat text had one `\n` for both), so a title split with Shift+Enter fell in two.
        let (mut state, shape_id) = deck_state();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(&path).unwrap();
        {
            let edit = state.edit.as_mut().unwrap();
            let slide = edit.session.host.slide_mut(0).unwrap();
            let el = slide
                .elements
                .iter_mut()
                .find(|e| e.id == shape_id)
                .unwrap();
            let mut a = el.text_segments[0].clone();
            a.text = "Nitro".into();
            let mut br = a.clone();
            br.text = "\n".into();
            br.is_line_break = true;
            let mut b = a.clone();
            b.text = " XML".into();
            el.text_segments = vec![a, br, b];
            el.text = Some("Nitro\n XML".into());
        }
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some("Nitro\u{b} XML"),
            "a line break is one U+000B, not a paragraph edge"
        );
        state.set_text_caret(shape_id, 6);
        type_str(&mut state, &["Q"]);
        let saved = state.save_bytes(&original).unwrap();
        let mut zip = nitro_xml::opc::zip::ZipPackage::open(&saved).unwrap();
        let xml = String::from_utf8(zip.read("ppt/slides/slide1.xml").unwrap().unwrap()).unwrap();
        let body = &xml[xml.find("<p:txBody>").unwrap()..];
        let body = &body[..body.find("</p:txBody>").unwrap()];
        assert_eq!(
            body.matches("<a:p>").count(),
            1,
            "still one paragraph: {body}"
        );
        assert_eq!(
            body.matches("<a:br").count(),
            1,
            "the line break survives: {body}"
        );
        assert!(body.contains("<a:t>Q XML</a:t>") && body.contains("<a:t>Nitro</a:t>"));
    }

    fn table_rows(state: &PptxState, table: &str) -> usize {
        let host = &state.edit.as_ref().expect("edit").session.host;
        host.slide(0)
            .expect("slide")
            .elements
            .iter()
            .find(|e| e.id == table)
            .and_then(|e| e.table.as_ref())
            .expect("table")
            .rows
            .len()
    }

    #[test]
    fn catches_undo_of_a_cell_edit_or_tab_row_losing_the_selected_cell() {
        // Catches: Undo restoring a table cell's text or removing Tab's new row but leaving the caret on a cell that
        // is gone (or on none), so the next key lands in the wrong cell or nowhere; and Redo not returning it.
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/agent-generated/pptxgenjs.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("pptxgenjs.pptx"));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let table = state
            .edit
            .as_ref()
            .expect("edit")
            .session
            .host
            .slide(0)
            .expect("slide")
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .expect("the fixture has a table")
            .id
            .clone();
        state.selected_ids = vec![table.clone()];
        let last = cell_id(&table, 1, 1);
        state.set_text_caret(&last, 2);
        type_str(&mut state, &["7"]);
        assert_eq!(state.shape_text_on_slide(0, &last).as_deref(), Some("427"));
        // Tab in the last cell: one more row, the caret in its first cell.
        state.move_cell(false).expect("tab");
        assert_eq!(table_rows(&state, &table), 3);
        let new_cell = cell_id(&table, 2, 0);
        assert_eq!(
            state.text_caret.as_ref().map(|c| c.shape_id.as_str()),
            Some(new_cell.as_str())
        );
        state.dispatch_chrome("edit.undo").expect("undo row");
        assert_eq!(table_rows(&state, &table), 2, "Undo leaves Tab's row");
        let caret = state.text_caret.as_ref().expect("caret after undo");
        assert_eq!(
            (caret.shape_id.as_str(), caret.offset),
            (last.as_str(), 3),
            "Undo of the row did not put the caret back in the last cell"
        );
        state.dispatch_chrome("edit.undo").expect("undo text");
        assert_eq!(state.shape_text_on_slide(0, &last).as_deref(), Some("42"));
        let caret = state.text_caret.as_ref().expect("caret after undo");
        assert_eq!((caret.shape_id.as_str(), caret.offset), (last.as_str(), 2));
        state.dispatch_chrome("edit.redo").expect("redo text");
        assert_eq!(state.shape_text_on_slide(0, &last).as_deref(), Some("427"));
        assert_eq!(
            state.text_caret.as_ref().map(|c| c.offset),
            Some(3),
            "Redo did not return the caret"
        );
        state.dispatch_chrome("edit.redo").expect("redo row");
        assert_eq!(table_rows(&state, &table), 3);
        assert_eq!(
            state.text_caret.as_ref().map(|c| c.shape_id.as_str()),
            Some(new_cell.as_str())
        );
    }

    #[test]
    fn catches_typing_after_insert_row_or_column_going_into_the_old_cell() {
        // Catches: the caret staying mid-word in the old cell after Insert Above / Below / Left / Right, so the text typed for
        // the new row or column corrupts the old one (#1479); and a caret put in a cell a merge covers.
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/agent-generated/pptxgenjs.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("pptxgenjs.pptx"));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let table = state
            .edit
            .as_ref()
            .expect("edit")
            .session
            .host
            .slide(0)
            .expect("slide")
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .expect("the fixture has a table")
            .id
            .clone();
        state.selected_ids = vec![table.clone()];
        let caret = |state: &PptxState| {
            let c = state.text_caret.as_ref().expect("caret");
            (c.shape_id.clone(), c.offset)
        };
        let alpha = cell_id(&table, 1, 0);
        for (id, new_cell, old_cell) in [
            ("tablelayout.row-above", (1, 0), (2, 0)),
            ("tablelayout.row-below", (2, 0), (1, 0)),
            ("tablelayout.col-left", (1, 0), (1, 1)),
            ("tablelayout.col-right", (1, 1), (1, 0)),
        ] {
            state.set_text_caret(&alpha, 2);
            state.dispatch_chrome(id).expect("insert");
            let new_cell = cell_id(&table, new_cell.0, new_cell.1);
            assert_eq!(caret(&state), (new_cell.clone(), 0), "{id}");
            type_str(&mut state, &["Q"]);
            assert_eq!(
                state.shape_text_on_slide(0, &new_cell).as_deref(),
                Some("Q")
            );
            let old_cell = cell_id(&table, old_cell.0, old_cell.1);
            assert_eq!(
                state.shape_text_on_slide(0, &old_cell).as_deref(),
                Some("Alpha"),
                "{id}"
            );
            state.dispatch_chrome("edit.undo").expect("undo typing");
            state.dispatch_chrome("edit.undo").expect("undo insert");
            assert_eq!(caret(&state), (alpha.clone(), 2), "undo of {id}");
        }
        // Column 1 merged down both rows: a row inserted inside the merge has no cell of its own there.
        state
            .set_cell_range(&format!("{table}:0:0:1:0"))
            .expect("range");
        state.set_text_caret(&cell_id(&table, 0, 0), 0);
        state.dispatch_chrome("tablelayout.merge").expect("merge");
        state
            .dispatch_chrome("tablelayout.row-below")
            .expect("insert in the merge");
        assert_eq!(caret(&state), (cell_id(&table, 1, 1), 0));
    }

    fn caret_of(state: &PptxState) -> (String, usize) {
        let c = state.text_caret.as_ref().expect("a caret");
        (c.shape_id.clone(), c.offset)
    }

    /// The pptxgenjs table with AutoCorrect on, and the table's id.
    fn autocorrect_table() -> (PptxState, String) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/agent-generated/pptxgenjs.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("pptxgenjs.pptx"));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        state.autocorrect = Some(Default::default());
        let slide = state.edit.as_ref().expect("edit").session.host.slide(0);
        let table = slide
            .expect("slide")
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .expect("the fixture has a table")
            .id
            .clone();
        state.selected_ids = vec![table.clone()];
        (state, table)
    }

    #[test]
    fn catches_a_press_in_a_new_text_box_dropping_it_or_its_selection() {
        // Catches: the first press on a box just drawn (a right-click on it) losing the selection once it has text, or
        // taking the box away while it is empty, because the painted deck names a new shape differently from the session.
        for text in ["", "third box"] {
            let path =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
            let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("deck.pptx"));
            let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
            state.ensure_edit(&bytes).expect("ensure_edit");
            state.dispatch_chrome("insert.text-box").expect("text box");
            let id = state.selected_ids[0].clone();
            state.write_text(0, &id, text).expect("text");
            state.refresh_view(&bytes).expect("refresh");
            let painted = state.selected_ids.clone();
            assert_ne!(painted, [id], "the view renames a new shape");
            let shapes = state.pres.slide(0).expect("slide").elements.len();
            assert_eq!(state.discard_fresh_box(), Ok((false, true)), "{text:?}");
            assert_eq!(state.selected_ids, painted, "{text:?}");
            // A press on empty slide leaves the box: an empty one goes, one with text stays.
            state.selected_ids.clear();
            state.edit.as_mut().expect("edit").selection.clear();
            assert_eq!(state.discard_fresh_box(), Ok((text.is_empty(), false)));
            state.refresh_view(&bytes).expect("refresh");
            let left = state.pres.slide(0).expect("slide").elements.len();
            assert_eq!(left, shapes - usize::from(text.is_empty()), "{text:?}");
        }
    }

    /// A new text box on the first slide of deck.pptx with the caret in it, AutoCorrect on.
    fn autocorrect_box() -> (PptxState, String) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("deck.pptx"));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        state.autocorrect = Some(Default::default());
        state.dispatch_chrome("insert.text-box").expect("text box");
        let id = state.selected_ids[0].clone();
        let all = state.shape_text_on_slide(0, &id).expect("text");
        if !all.is_empty() {
            state.write_text(0, &id, "").expect("empty it");
        }
        state.set_text_caret(&id, 0);
        (state, id)
    }

    #[test]
    fn catches_autocorrect_not_reaching_typed_text_or_its_undo_losing_the_typing() {
        // Catches: AutoCorrect not running on keys the browser folds into one ("text:..."), the caret left short of the
        // text it lengthened, or one Ctrl+Z taking back what was typed along with the correction.
        for folded in [false, true] {
            let (mut state, id) = autocorrect_box();
            let typed = "teh plan. alot of \"it\" ";
            if folded {
                type_str(&mut state, &[&format!("text:{typed}")]);
            } else {
                for c in typed.chars() {
                    type_str(&mut state, &[&c.to_string()]);
                }
            }
            let text = |s: &PptxState| s.shape_text_on_slide(0, &id).expect("text");
            assert_eq!(text(&state), "The plan. A lot of “it” ", "folded: {folded}");
            assert_eq!(caret_of(&state).1, text(&state).chars().count());

            type_str(&mut state, &["d", "o", "n", "t", " "]);
            assert_eq!(text(&state), "The plan. A lot of “it” don’t ");
            let end = caret_of(&state).1;
            state.dispatch_chrome("edit.undo").expect("undo");
            assert_eq!(text(&state), "The plan. A lot of “it” dont ");
            assert_eq!(caret_of(&state).1, end - 1, "the caret after the undo");
            type_str(&mut state, &["w"]);
            assert_eq!(text(&state), "The plan. A lot of “it” dont w");
        }
    }

    #[test]
    fn catches_a_typed_list_marker_staying_text_or_needing_two_undos() {
        // Catches: "* " or "1. " at the start of a paragraph staying characters, the marker landing on another paragraph,
        // or one Ctrl+Z leaving the paragraph half changed; and a text box's list saved with no hanging indent, its
        // marker touching the text in PowerPoint, or losing it a level in.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx");
        let original = std::fs::read(path).expect("deck.pptx");
        let (mut state, id) = autocorrect_box();
        type_str(&mut state, &["O", "k", "Enter", "*", " "]);
        let text = |s: &PptxState| s.shape_text_on_slide(0, &id).expect("text");
        let pressed = |s: &PptxState, p: u32| {
            nitro_xml_pptx::editor::pressed_commands_many(
                &s.edit.as_ref().expect("edit").session,
                0,
                &[id.as_str()],
                Some((p, p)),
            )
        };
        assert_eq!(text(&state), "Ok\n");
        assert_eq!(caret_of(&state).1, 3);
        assert!(pressed(&state, 1).contains(&"home.bullets"));
        assert!(!pressed(&state, 0).contains(&"home.bullets"));
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(text(&state), "Ok\n* ");
        assert!(!pressed(&state, 1).contains(&"home.bullets"));
        assert_eq!(caret_of(&state).1, 5);
        // The bullet back, then "1. " in a paragraph of its own is a number; in the bulleted one it stays text.
        state.dispatch_chrome("edit.redo").expect("redo");
        type_str(&mut state, &["1", ".", " "]);
        assert_eq!(text(&state), "Ok\n");
        assert!(pressed(&state, 1).contains(&"home.numbering"));
        type_str(&mut state, &["1", ".", " "]);
        assert_eq!(text(&state), "Ok\n1. ", "numbered already");
        // Off again, then a bullet with text and the paragraph after it: both hang off their markers, one level in too.
        state
            .dispatch_chrome("home.numbering=none@at:3:3")
            .expect("off");
        type_str(
            &mut state,
            &[
                "Backspace",
                "Backspace",
                "Backspace",
                "*",
                " ",
                "a",
                "Enter",
                "b",
            ],
        );
        state.dispatch_chrome("home.indent@at:5:5").expect("indent");
        let xml = slide1_xml(&mut state, &original);
        let body = &xml[xml.rfind("<p:txBody>").expect("text")..];
        assert_eq!(body.matches(r#"marL="285750""#).count(), 1, "{body}");
        assert_eq!(body.matches(r#"marL="742950""#).count(), 1, "{body}");
        assert_eq!(body.matches(r#"indent="-285750""#).count(), 2, "{body}");
    }

    #[test]
    fn catches_tab_leaving_a_table_cell_uncorrected_or_changing_a_finished_one() {
        // Catches: a word typed in a cell and left with Tab keeping its small first letter (no space ends it), or Tab
        // through cells nobody typed in rewriting them; and "- " in a cell not starting a list.
        let (mut state, table) = autocorrect_table();
        let text = |s: &PptxState, r, c| s.shape_text_on_slide(0, &cell_id(&table, r, c));
        state.text_edit = true;
        state.set_text_caret(&cell_id(&table, 1, 0), 0);
        let len = text(&state, 1, 0).expect("cell").chars().count();
        for _ in 0..len {
            type_str(&mut state, &["Delete"]);
        }
        type_str(&mut state, &["t", "o", "t", "a", "l"]);
        state.move_cell(false).expect("tab");
        assert_eq!(text(&state, 1, 0).as_deref(), Some("Total"));
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(text(&state, 1, 0).as_deref(), Some("total"));
        state.set_text_caret(&cell_id(&table, 1, 0), 5);
        state.move_cell(false).expect("tab");
        assert_eq!(text(&state, 1, 0).as_deref(), Some("total"));

        state.set_text_caret(&cell_id(&table, 1, 0), 5);
        for _ in 0..5 {
            type_str(&mut state, &["Backspace"]);
        }
        type_str(&mut state, &["-", " "]);
        assert_eq!(text(&state, 1, 0).as_deref(), Some(""));
        assert_eq!(state.cell_list_state(), Some((true, false)));
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(text(&state, 1, 0).as_deref(), Some("- "));
    }

    #[test]
    fn catches_a_format_held_in_a_table_cell_missing_the_typed_text_or_taking_two_undo_steps() {
        // Catches: Italic at the end of a cell's text being dropped because the cell's text path held no format (the typed
        // text plain), reaching the "42" already there, or leaving two undo steps (the typing, then the format).
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/agent-generated/pptxgenjs.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("pptxgenjs.pptx"));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let table = state
            .edit
            .as_ref()
            .expect("edit")
            .session
            .host
            .slide(0)
            .expect("slide")
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .expect("the fixture has a table")
            .id
            .clone();
        state.selected_ids = vec![table.clone()];
        let cell = cell_id(&table, 1, 1);
        state.set_text_caret(&cell, 2);
        let before = done_len(&state);
        state
            .dispatch_chrome("home.italic@at:2:2")
            .expect("italic at the end of 42");
        assert_eq!(done_len(&state), before, "holding a format is no edit");
        type_str(&mut state, &["7", "8"]);
        assert_eq!(state.shape_text_on_slide(0, &cell).as_deref(), Some("4278"));
        let formats = || {
            state
                .edit
                .as_ref()
                .expect("edit")
                .session
                .host
                .slide(0)
                .expect("slide")
                .elements
                .iter()
                .find(|e| e.id == table)
                .and_then(|e| e.table.as_ref())
                .expect("table")
                .rows[1]
                .cells[1]
                .formats
                .iter()
                .filter(|f| !f.opened)
                .map(|f| (f.from, f.to, f.style.get("italic").and_then(Value::as_bool)))
                .collect::<Vec<_>>()
        };
        let held = formats();
        assert!(
            !held.is_empty()
                && held
                    .iter()
                    .all(|f| f.2 == Some(true) && f.0 >= 2 && f.1 <= 4),
            "the held Italic is not exactly on the typed text: {held:?}"
        );
        assert_eq!(
            done_len(&state),
            before + 1,
            "the typing and its format are not one undo step"
        );
    }

    #[test]
    fn catches_blank_font_boxes_with_the_caret_in_a_table_cell() {
        // Catches: the Font and Font Size boxes empty while a cell is edited, not following what is picked for its text, or
        // still showing the old size after one is picked for the text to be typed.
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/agent-generated/pptxgenjs.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("pptxgenjs.pptx"));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let table = state
            .edit
            .as_ref()
            .expect("edit")
            .session
            .host
            .slide(0)
            .expect("slide")
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .expect("the fixture has a table")
            .id
            .clone();
        state.selected_ids = vec![table.clone()];
        let boxes = |state: &PptxState| {
            let html = state.ribbon_html();
            let read = |name: &str| {
                let at = html.find(name).expect(name) + name.len();
                html[at..].split('"').next().unwrap_or("").to_owned()
            };
            (read("data-pfont=\""), read("data-psize=\""))
        };
        assert_eq!(boxes(&state).1, "", "the table as a whole");
        state.text_edit = true;
        state.set_text_caret(&cell_id(&table, 1, 0), 2);
        let (face, size) = boxes(&state);
        assert!(!face.is_empty() && !face.starts_with('+'), "{face}");
        assert_eq!(size, "12");
        // The first two letters of "Alpha" get their own font and size: the caret in each part, then all of it.
        for id in ["home.font-name=Georgia", "home.font-size=20"] {
            state
                .dispatch_chrome(&format!("{id}@at:0:2"))
                .expect("format");
        }
        state.ribbon_selection = None;
        state.set_text_caret(&cell_id(&table, 1, 0), 1);
        assert_eq!(boxes(&state), ("Georgia".to_owned(), "20".to_owned()));
        state.set_text_caret(&cell_id(&table, 1, 0), 5);
        assert_eq!(boxes(&state), (face, "12".to_owned()));
        state.ribbon_selection = Some(crate::pptx::PptxRibbonSelection {
            shape_id: cell_id(&table, 1, 0),
            from: 0,
            to: 5,
        });
        assert_eq!(boxes(&state), (String::new(), String::new()));
        state.ribbon_selection = None;
        state
            .dispatch_chrome("home.font-size=32@at:5:5")
            .expect("hold");
        assert_eq!(boxes(&state).1, "32");
        // Tab in the last cell: the new row holds the 12 pt of the row above, before and after typing, and Increase Font
        // Size steps from there (it said 18, PowerPoint's default for tables, and stepped to 20).
        state.set_text_caret(&cell_id(&table, 1, 1), 2);
        state.move_cell(false).expect("tab");
        assert_eq!(boxes(&state).1, "20", "below the part set to 20");
        state.move_cell(false).expect("tab");
        assert_eq!(boxes(&state).1, "12", "a row added with Tab");
        type_str(&mut state, &["7"]);
        assert_eq!(boxes(&state).1, "12", "text typed into it");
        state
            .type_key("Backspace", false, false, false, false)
            .expect("Backspace");
        assert_eq!(boxes(&state).1, "12", "emptied again");
        state.dispatch_chrome("home.grow-font").expect("grow");
        assert_eq!(boxes(&state).1, "14");
    }

    #[test]
    fn catches_typing_on_a_table_with_no_cell_picked_editing_the_first_cell() {
        // Catches: a key on a table selected as a whole (no cell clicked, or the cell left with Esc) silently editing
        // cell (0,0), a cell the user never picked.
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/agent-generated/pptxgenjs.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("pptxgenjs.pptx"));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let table = state
            .edit
            .as_ref()
            .expect("edit")
            .session
            .host
            .slide(0)
            .expect("slide")
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .expect("the fixture has a table")
            .id
            .clone();
        state.selected_ids = vec![table.clone()];
        let first = cell_id(&table, 0, 0);
        let before = state.shape_text_on_slide(0, &first);
        for key in ["x", "Enter", "Backspace"] {
            assert!(
                !state
                    .type_key(key, false, false, false, false)
                    .expect("type"),
                "key {key} was taken by a table with no cell picked"
            );
        }
        assert_eq!(
            state.shape_text_on_slide(0, &first),
            before,
            "keys on a table with no cell picked edited cell (0,0)"
        );
        // A cell caret that editing left (Esc) must not keep taking keys either.
        let cell = cell_id(&table, 1, 0);
        state.set_text_caret(&cell, 5);
        state.drop_cell_caret();
        assert!(!state
            .type_key("y", false, false, false, false)
            .expect("type"));
        assert_eq!(
            state.shape_text_on_slide(0, &cell).as_deref(),
            Some("Alpha"),
            "a key after the cell was left edited it"
        );
    }

    #[test]
    fn catches_enter_in_a_table_cell_replacing_the_cell_text_with_nothing() {
        // Catches: Enter in a table cell writing the (unused, empty) text of the shape Enter path, so the cell is
        // emptied instead of split into two paragraphs at the caret, and typing then lands in the wrong place.
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/agent-generated/pptxgenjs.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("pptxgenjs.pptx"));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let table = state
            .edit
            .as_ref()
            .expect("edit")
            .session
            .host
            .slide(0)
            .expect("slide")
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .expect("the fixture has a table")
            .id
            .clone();
        state.selected_ids = vec![table.clone()];
        let cell = cell_id(&table, 1, 0);
        assert_eq!(
            state.shape_text_on_slide(0, &cell).as_deref(),
            Some("Alpha")
        );
        state.set_text_caret(&cell, 2);
        type_str(&mut state, &["Enter"]);
        assert_eq!(
            state.shape_text_on_slide(0, &cell).as_deref(),
            Some("Al\npha"),
            "Enter did not split the cell at the caret"
        );
        assert_eq!(state.text_caret.as_ref().map(|c| c.offset), Some(3));
        type_str(&mut state, &["x"]);
        assert_eq!(
            state.shape_text_on_slide(0, &cell).as_deref(),
            Some("Al\nxpha"),
            "typing after Enter did not go into the second paragraph"
        );
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(
            state.shape_text_on_slide(0, &cell).as_deref(),
            Some("Alpha"),
            "one Undo did not restore the cell text"
        );
    }

    /// poi-60810 slide 1: shape 1 is the body, with level-1 paragraphs (`<a:pPr lvl="1"/>`) and `buNone` ones.
    fn bullets_state() -> (PptxState, Vec<u8>, &'static str) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/real/pptx/poi-60810.pptx");
        let original = std::fs::read(&path).expect("poi-60810.pptx");
        let bytes: Arc<[u8]> = Arc::from(original.clone());
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let shape_id = "ppt/slides/slide1.xml-shape-1";
        state.selected_ids = vec![shape_id.to_owned()];
        (state, original, shape_id)
    }

    /// The body's `p:txBody` XML after a save.
    fn saved_body(state: &PptxState, original: &[u8]) -> String {
        let saved = state.save_bytes(original).expect("save");
        let mut zip = nitro_xml::opc::zip::ZipPackage::open(&saved).expect("zip");
        let xml = String::from_utf8(zip.read("ppt/slides/slide1.xml").unwrap().unwrap()).unwrap();
        let from = xml.find("Content Placeholder").expect("body shape");
        let body = &xml[from..];
        body[..body.find("</p:txBody>").expect("end")].to_owned()
    }

    /// The code-point offset where `needle` ends in the shape's text.
    fn end_of(state: &PptxState, shape_id: &str, needle: &str) -> usize {
        let text = state.shape_text_on_slide(0, shape_id).expect("text");
        let at = text.find(needle).expect("needle");
        text[..at + needle.len()].chars().count()
    }

    #[test]
    fn catches_enter_in_a_level_one_line_making_a_level_zero_paragraph() {
        // Catches: Enter inside or at the end of an indented line (#1223) creating the new paragraph at level 0 with
        // no pPr, or shifting every later paragraph's pPr down one place.
        let (mut state, original, shape_id) = bullets_state();
        let before = saved_body(&state, &original);
        assert_eq!(before.matches("lvl=\"1\"").count(), 3);
        // End of "What we do and why we do it", then a second Enter in the middle of "Each stage".
        let at = end_of(&state, shape_id, "What we do and why we do it");
        state.set_text_caret(shape_id, at);
        type_str(&mut state, &["Enter", "N", "e", "w"]);
        let at = end_of(&state, shape_id, "Each ");
        state.set_text_caret(shape_id, at);
        type_str(&mut state, &["Enter"]);
        let body = saved_body(&state, &original);
        assert_eq!(
            body.matches("lvl=\"1\"").count(),
            5,
            "both new paragraphs keep level 1: {body}"
        );
        assert!(
            body.contains("<a:pPr lvl=\"1\"/><a:r>") && body.contains("<a:t>New</a:t>"),
            "{body}"
        );
        assert_eq!(
            body.matches("<a:buNone/>").count(),
            before.matches("<a:buNone/>").count(),
            "later paragraphs keep their own pPr: {body}"
        );
        // Enter after a bulletless `buNone` line copies that pPr too.
        let at = end_of(&state, shape_id, "Purpose: ");
        state.set_text_caret(shape_id, at);
        type_str(&mut state, &["Enter"]);
        let body = saved_body(&state, &original);
        assert_eq!(
            body.matches("<a:buNone/>").count(),
            before.matches("<a:buNone/>").count() + 1,
            "{body}"
        );
        assert_eq!(body.matches("lvl=\"1\"").count(), 5, "{body}");
    }

    #[test]
    fn catches_tab_in_a_new_empty_bullet_not_changing_its_level() {
        // Catches: the caret in the empty bullet Enter just made not reported as at a paragraph start (so Tab typed a tab
        // character), and a level given to an empty paragraph lost by the text typed into it.
        let (mut state, original, shape_id) = bullets_state();
        let len = |state: &PptxState| {
            state
                .shape_text_on_slide(0, shape_id)
                .expect("text")
                .chars()
                .count()
        };
        state.set_text_caret(shape_id, 3);
        assert!(!state.caret_at_paragraph_start());
        for at in [
            end_of(&state, shape_id, "Each stage of the process"),
            len(&state),
        ] {
            let before = saved_body(&state, &original);
            state.set_text_caret(shape_id, at);
            type_str(&mut state, &["Enter"]);
            assert!(state.caret_at_paragraph_start());
            let at = at + 1;
            state
                .dispatch_chrome(&format!("home.indent@at:{at}:{at}"))
                .expect("indent");
            state.set_text_caret(shape_id, at);
            type_str(&mut state, &["Q"]);
            let body = saved_body(&state, &original);
            let q = &body[..body.find("<a:t>Q</a:t>").expect("typed")];
            let level = |xml: &str| {
                let ppr = &xml[xml.rfind("<a:p>").expect("paragraph")..];
                ppr.split("lvl=\"")
                    .nth(1)
                    .map_or(0, |l| l[..1].parse::<u32>().expect("level"))
            };
            let above = level(&q[..q.rfind("<a:p>").expect("paragraph above")]);
            assert_eq!(level(q), above + 1, "{body}");
            state
                .dispatch_chrome(&format!("home.outdent@at:{at}:{at}"))
                .expect("outdent");
            let body = saved_body(&state, &original);
            let q = &body[..body.find("<a:t>Q</a:t>").expect("typed")];
            assert_eq!(level(q), above, "{body}");
            for _ in 0..4 {
                state.dispatch_chrome("edit.undo").expect("undo");
            }
            assert_eq!(saved_body(&state, &original), before);
        }
    }

    #[test]
    fn catches_shift_enter_splitting_the_paragraph_instead_of_inserting_a_line_break() {
        // Catches: Shift+Enter (#1113) acting as Enter: a new paragraph (new bullet, spacing) instead of an `a:br`
        // in the same paragraph, with the caret after the break so typing lands on the line it opens.
        let (mut state, original, shape_id) = bullets_state();
        let before = saved_body(&state, &original);
        let at = end_of(&state, shape_id, "What we do and why we do it");
        let flat_before = state.shape_text_on_slide(0, shape_id).expect("text");
        state.set_text_caret(shape_id, at);
        assert!(state
            .type_key("Enter", false, false, false, true)
            .expect("shift+enter"));
        assert_eq!(state.text_caret.as_ref().map(|c| c.offset), Some(at + 1));
        type_str(&mut state, &["Z"]);
        let flat = state.shape_text_on_slide(0, shape_id).expect("text");
        assert_eq!(
            flat.chars().count(),
            flat_before.chars().count() + 2,
            "one break and one letter were added: {flat:?}"
        );
        assert_eq!(
            flat.matches('\n').count(),
            flat_before.matches('\n').count()
        );
        assert!(
            flat.contains("What we do and why we do it\u{b}Z"),
            "{flat:?}"
        );
        let body = saved_body(&state, &original);
        assert_eq!(
            body.matches("<a:br").count(),
            before.matches("<a:br").count() + 1
        );
        assert_eq!(
            body.matches("<a:p>").count() + body.matches("<a:p ").count(),
            before.matches("<a:p>").count() + before.matches("<a:p ").count()
        );
    }

    #[test]
    fn catches_paste_of_several_lines_into_a_level_one_line_dropping_the_level() {
        // Catches: a multi-line paste into an indented line (#1223) starting its later paragraphs at level 0.
        let (mut state, original, shape_id) = bullets_state();
        let at = end_of(&state, shape_id, "Each stage of the process");
        state
            .paste_text(Some((shape_id, at, None)), "one\ntwo\nthree")
            .expect("paste");
        let body = saved_body(&state, &original);
        assert_eq!(body.matches("lvl=\"1\"").count(), 5, "{body}");
    }

    #[test]
    fn catches_keys_with_nothing_selected_editing_the_first_shape() {
        // Catches: typing, Enter and Delete with no shape selected (#1213 item 3, #1047) landing in the slide's first
        // shape (its title) because the engine selected "the first shape" for them.
        let (mut state, original, shape_id) = bullets_state();
        state.selected_ids.clear();
        let text = state.shape_text_on_slide(0, shape_id).expect("text");
        let title = "ppt/slides/slide1.xml-shape-0";
        let title_text = state.shape_text_on_slide(0, title).expect("title");
        for key in ["End", "Enter", "x", "Backspace", "Delete"] {
            assert!(
                !state
                    .type_key(key, false, false, false, false)
                    .expect("key"),
                "{key} must be left unhandled with nothing selected"
            );
        }
        assert_eq!(
            state.shape_text_on_slide(0, shape_id).as_deref(),
            Some(text.as_str())
        );
        assert_eq!(
            state.shape_text_on_slide(0, title).as_deref(),
            Some(title_text.as_str())
        );
        assert_eq!(done_len(&state), 0);
        assert!(saved_body(&state, &original).contains("Purpose"));
    }

    #[test]
    fn catches_ctrl_enter_not_walking_the_placeholders() {
        // Catches: Ctrl+Enter staying where it is instead of going title, body, then (`None`) on to a new slide.
        let (mut state, original, _) = bullets_state();
        state.dispatch_chrome("insert.slide").expect("new slide");
        state.refresh_view(&original).expect("refresh");
        let mut seen = Vec::new();
        while let Some(id) = state.next_text_placeholder() {
            assert!(!seen.contains(&id) && seen.len() < 10, "{id} twice");
            state.set_text_caret(&id, 0);
            // ... and the text typed next going to the placeholder the caret came from.
            let typed = format!("Typed {}", seen.len());
            type_str(&mut state, &[&format!("text:{typed}")]);
            let host = state.host_shape_id(1, &id);
            assert_eq!(state.shape_text_on_slide(1, &host), Some(typed));
            seen.push(id);
        }
        assert!(seen.len() >= 2, "{seen:?}");
    }

    #[test]
    fn catches_text_typed_right_after_new_slide_lost() {
        // Catches: characters typed after Ctrl+M dropped because nothing is selected on the new slide, where PowerPoint
        // starts typing in its title; and that rule reaching a slide that is not new, or a title that has text.
        let (mut state, original, _) = bullets_state();
        state.dispatch_chrome("insert.slide").expect("new slide");
        state.refresh_view(&original).expect("refresh");
        assert_eq!((state.active, state.selected_ids.len()), (1, 0));
        type_str(&mut state, &["N", "text:ew "]);
        state.refresh_view(&original).expect("refresh");
        type_str(&mut state, &["d"]);
        let caret = state.text_caret.clone().expect("caret");
        assert_eq!(
            state.shape_text_on_slide(1, &caret.shape_id).as_deref(),
            Some("New d")
        );
        assert_eq!(caret.offset, 5);
        assert!(state.text_edit && state.selected_ids.len() == 1);
        let title = {
            let host = &state.edit.as_ref().expect("edit").session.host;
            let slide = host.slide(1).expect("slide");
            let el = slide
                .elements
                .iter()
                .find(|e| e.id == caret.shape_id)
                .expect("title");
            el.placeholder.as_ref().map(|p| p.type_.clone())
        };
        assert!(
            title
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case("title")),
            "{title:?}"
        );
        // Nothing selected again: the title has text, so no shape takes the key.
        state.selected_ids.clear();
        state.text_caret = None;
        if let Some(e) = state.edit.as_mut() {
            e.selection.clear();
        }
        assert!(!state
            .type_key("X", false, false, false, false)
            .expect("key"));
    }

    #[test]
    fn catches_an_inserted_shape_lost_on_a_deck_with_a_logo_on_its_master() {
        // Catches: the painted slide counting the master's picture as a shape of its own, so on a deck with a logo a shape
        // added in the session was never matched with its edit: the ribbon said nothing was selected, its text had no
        // inherited font, and a command on it was refused.
        let (mut state, original, _) = bullets_state();
        let bytes: Arc<[u8]> = Arc::from(original);
        state.dispatch_chrome("insert.shape").expect("insert");
        state.refresh_view(&bytes).expect("view");
        let edit = state.edit.as_ref().expect("edit");
        let added = edit.session.host.slide(0).expect("slide").elements.last();
        let added = added.expect("shape").id.clone();
        assert_eq!(state.selected_session_ids(), std::slice::from_ref(&added));
        assert_ne!(
            state.selected_ids,
            std::slice::from_ref(&added),
            "the view has its own name for it"
        );
        state.dispatch_chrome("home.bold").expect("bold");
        let edit = state.edit.as_ref().expect("edit");
        let el = edit.session.host.slide(0).expect("slide").elements.last();
        let el = el.expect("shape");
        assert!(!el.level_text.is_empty(), "what typed text inherits");
        assert!(el.text_style.as_ref().is_some_and(|t| t.bold));
    }

    #[test]
    fn catches_bold_from_the_master_that_cannot_be_turned_off() {
        // Catches: a title the master makes bold showing Bold unpressed and staying bold however often it is pressed,
        // because only bold written on the run itself counted.
        let (mut state, original, _) = bullets_state();
        state
            .refresh_view(&Arc::from(original.clone()))
            .expect("view");
        let title = "ppt/slides/slide1.xml-shape-0".to_owned();
        state.selected_ids = vec![title.clone()];
        let pressed = |state: &PptxState| {
            let edit = state.edit.as_ref().expect("edit");
            nitro_xml_pptx::editor::pressed_commands(&edit.session, 0, Some(&title))
                .contains(&"home.bold")
        };
        let painted = |state: &PptxState| {
            let slide = state.pres.slide_if_loaded(0).expect("painted");
            let el = slide.elements.iter().find(|e| e.id == title);
            el.expect("title").font_bold
        };
        assert!(painted(&state));
        assert!(pressed(&state), "the title shows bold");
        state.dispatch_chrome("home.bold").expect("off");
        state
            .refresh_view(&Arc::from(original.clone()))
            .expect("view");
        assert!(!pressed(&state));
        assert!(!painted(&state));
        let saved = state.save_bytes(&original).expect("save");
        let again = PptxState::open(Arc::from(saved)).expect("reopen");
        assert!(!painted(&again), "b=\"0\" is in the file");
        state.dispatch_chrome("home.bold").expect("on");
        assert!(pressed(&state));
        state.dispatch_chrome("edit.undo").expect("undo");
        state.dispatch_chrome("edit.undo").expect("undo");
        state
            .refresh_view(&Arc::from(original.clone()))
            .expect("view");
        assert!(pressed(&state) && painted(&state));
        assert!(
            !title_bold_mask(&state).contains('b'),
            "back to what the file said"
        );
    }

    /// The title's text with a `b` under each bold letter and a `-` under each plain one (spaces stay spaces).
    fn title_bold_mask(state: &PptxState) -> String {
        title_mask(state, 'b', |s| s.bold)
    }

    /// The same for italics, `i` under each italic letter.
    fn title_italic_mask(state: &PptxState) -> String {
        title_mask(state, 'i', |s| s.italic)
    }

    fn title_mask(
        state: &PptxState,
        mark: char,
        on: fn(&nitro_xml_pptx::edit::shapes::TextSegmentSnap) -> bool,
    ) -> String {
        let edit = state.edit.as_ref().expect("edit");
        edit.session.host.slide(0).expect("slide").elements[0]
            .text_segments
            .iter()
            .flat_map(|s| {
                s.text
                    .chars()
                    .map(|c| match (c, on(s)) {
                        (' ', _) => ' ',
                        (_, true) => mark,
                        (_, false) => '-',
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn catches_columns_from_the_ribbon_not_reaching_the_selected_shape() {
        // Catches: Home > Columns (`home.columns=<n>`) or More Columns… (`home.columns={"value":..,"spacing":..}`) not
        // reaching the engine, or the spacing in points not landing as EMU.
        let (mut state, shape_id) = deck_state();
        state.selected_ids = vec![shape_id.to_owned()];
        state
            .dispatch_chrome("home.columns=2")
            .expect("two columns");
        state
            .dispatch_chrome(r#"home.columns={"value":"3","spacing":9}"#)
            .expect("more columns");
        let edit = state.edit.as_ref().expect("edit");
        let body = &edit.session.host.slide(0).expect("slide").elements[0].body;
        assert_eq!((body.columns, body.column_gap), (Some(3), Some(114_300)));
    }

    #[test]
    fn catches_the_selection_pane_listing_or_acting_on_the_wrong_shapes() {
        // Catches: the Selection Pane list (`pptx-shapes`) not front to back, naming session ids the painted deck
        // doesn't use, or Hide / Rename by a painted id (`home.shape-visibility={"ids":[..]}`) missing the shape.
        let (mut state, shape_id) = deck_state();
        state.selected_ids.clear();
        let list = state.shapes_json();
        let shapes = list["shapes"].as_array().expect("shapes");
        assert!(shapes.len() > 1, "a slide with several shapes");
        let painted: Vec<String> = state
            .pres
            .slide(0)
            .expect("slide")
            .elements
            .iter()
            .map(|e| e.id.clone())
            .collect();
        let listed: Vec<String> = shapes
            .iter()
            .map(|s| s["id"].as_str().expect("id").to_owned())
            .collect();
        assert_eq!(
            listed,
            painted.iter().rev().cloned().collect::<Vec<_>>(),
            "front to back, painted ids"
        );
        assert!(shapes.iter().all(|s| s["hidden"] == false));
        state
            .dispatch_chrome(&format!(
                r#"home.shape-visibility={{"ids":["{shape_id}"],"hidden":true}}"#
            ))
            .expect("hide");
        let edit = state.edit.as_ref().expect("edit");
        assert!(edit.session.host.slide(0).expect("slide").elements[0].hidden);
        let row = |state: &mut PptxState| {
            state.shapes_json()["shapes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["id"] == shape_id)
                .cloned()
                .expect("listed")
        };
        assert_eq!(row(&mut state)["hidden"], true);
        // Tab passes the hidden shape over, as PowerPoint does.
        state.selected_ids.clear();
        let tabbed = state
            .select_adjacent_shape(false)
            .expect("tab")
            .expect("a shape")
            .0;
        assert_eq!(tabbed, painted[1], "Tab landed on the hidden shape");
        state
            .dispatch_chrome(&format!(
                r#"home.shape-rename={{"id":"{shape_id}","name":"Deck title"}}"#
            ))
            .expect("rename");
        assert_eq!(row(&mut state)["name"], "Deck title");
    }

    #[test]
    fn catches_ctrl_k_with_the_caret_in_a_word_not_linking_that_word_or_the_link_not_saved() {
        // Catches: Insert > Link from the ribbon (`insert.link=<address>@at:<from>:<to>`, #558) not reaching the engine,
        // a caret inside a word linking the whole title instead of the word, a caret between words taken (nothing to
        // link), or the saved slide missing the a:hlinkClick or its hyperlink rel.
        let (mut state, shape_id) = deck_state();
        let before = done_len(&state);
        state.set_text_caret(shape_id, 3);
        state
            .dispatch_chrome("insert.link=https://example.com/a@at:3:3")
            .expect("link");
        assert_eq!(
            title_mask(&state, 'L', |s| s
                .link
                .as_deref()
                .is_some_and(|l| !l.is_empty())),
            "LLLLL ---",
            "only the word under the caret links"
        );
        assert_eq!(done_len(&state), before + 1, "one undo step");
        let between = state.dispatch_chrome("insert.link=https://example.com/a@at:5:5");
        assert!(
            matches!(&between, Err(e) if e.starts_with("link_needs_text")),
            "a caret at a word's end links nothing: {between:?}"
        );
        assert_eq!(done_len(&state), before + 1);
        let original = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx"),
        )
        .expect("deck.pptx");
        let saved = state.save_bytes(&original).expect("save");
        let mut zip = nitro_xml::opc::zip::ZipPackage::open(&saved).expect("zip");
        let xml = String::from_utf8(zip.read("ppt/slides/slide1.xml").unwrap().unwrap()).unwrap();
        let rels = String::from_utf8(
            zip.read("ppt/slides/_rels/slide1.xml.rels")
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        let id = nitro_xml_pptx::write::link_rel_id("https://example.com/a");
        assert!(
            xml.contains(&format!(r#"<a:hlinkClick r:id="{id}"/>"#)),
            "{xml}"
        );
        assert!(
            rels.contains(&format!(r#"Id="{id}""#))
                && rels.contains(r#"Target="https://example.com/a" TargetMode="External""#),
            "{rels}"
        );
    }

    /// The deck's title is bold throughout; unbold "XML" so the next steps have a plain word at the end.
    fn plain_title(state: &mut PptxState, shape_id: &str) {
        assert_eq!(title_bold_mask(state), "bbbbb bbb", "the deck's title");
        state.set_text_caret(shape_id, 7);
        state.dispatch_chrome("home.bold@at:7:7").expect("unbold");
        assert_eq!(title_bold_mask(state), "bbbbb ---");
    }

    fn italic_pressed(state: &PptxState) -> bool {
        state
            .ribbon_html()
            .contains("data-g=\"home.italic\" aria-label=\"Italic\" aria-pressed=\"true\"")
    }

    #[test]
    fn catches_format_painter_with_a_caret_painting_the_whole_shape_or_taking_two_undo_steps() {
        // Catches: Ctrl+Shift+V with only a caret in a word (the loader sends `@at:7:7@text`) restyling the whole shape
        // instead of the word, a copy from the caret reading another run, and the word paint needing more than one Ctrl+Z.
        let (mut state, shape_id) = deck_state();
        plain_title(&mut state, shape_id);
        state.set_text_caret(shape_id, 2);
        state
            .dispatch_chrome("home.format-copy@at:2:2@text")
            .expect("copy from the bold word");
        let before = done_len(&state);
        state.set_text_caret(shape_id, 7);
        state
            .dispatch_chrome("home.format-paste@at:7:7@text")
            .expect("paint the word");
        assert_eq!(
            title_bold_mask(&state),
            "bbbbb bbb",
            "the plain word turned bold"
        );
        assert_eq!(done_len(&state), before + 1, "one undo step");
    }

    /// The pptxgenjs deck with its table selected: the state, its bytes and the table's id.
    fn table_state() -> (PptxState, Arc<[u8]>, String) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/agent-generated/pptxgenjs.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("pptxgenjs.pptx"));
        let mut state = PptxState::open(Arc::clone(&bytes)).expect("open");
        state.ensure_edit(&bytes).expect("ensure_edit");
        let edit = state.edit.as_ref().expect("edit");
        let slide = edit.session.host.slide(0).expect("slide");
        let table = slide.elements.iter().find(|e| e.type_ == "table");
        let table = table.expect("the fixture has a table").id.clone();
        state.selected_ids = vec![table.clone()];
        (state, bytes, table)
    }

    /// The `a:tc` elements of slide 1 as `state` saves it.
    fn saved_cells(state: &PptxState, bytes: &[u8]) -> Vec<String> {
        let saved = state.save_bytes(bytes).expect("save");
        let mut zip = nitro_xml::opc::zip::ZipPackage::open(&saved).expect("zip");
        let xml = zip.read("ppt/slides/slide1.xml").unwrap().unwrap();
        let xml = String::from_utf8(xml).expect("utf8");
        xml.split("</a:tc>")
            .filter_map(|s| s.rfind("<a:tc>").map(|at| s[at..].to_owned()))
            .collect()
    }

    #[test]
    fn catches_format_painter_between_table_cells_leaving_the_fill_behind() {
        // Catches: Ctrl+Shift+C in a shaded cell and Ctrl+Shift+V in another one carrying the text format only, or the
        // shading made in this session missing from the copy.
        let (mut state, bytes, table) = table_state();
        state.set_text_caret(&cell_id(&table, 0, 0), 1);
        state
            .dispatch_chrome("tabledesign.shading=FFC000")
            .expect("shade the cell");
        state.refresh_view_full(&bytes).expect("refresh");
        state
            .dispatch_chrome("home.format-copy@at:1:1@text")
            .expect("copy");
        state.set_text_caret(&cell_id(&table, 1, 1), 1);
        let before = done_len(&state);
        state
            .dispatch_chrome("home.format-paste@at:1:1@text")
            .expect("paint");
        assert_eq!(done_len(&state), before + 1, "one undo step");
        let cells = saved_cells(&state, &bytes);
        let shaded: Vec<usize> = (0..cells.len())
            .filter(|i| cells[*i].contains("FFC000"))
            .collect();
        let columns = cells.len() / table_rows(&state, &table);
        assert_eq!(shaded, [0, columns + 1]);
    }

    #[test]
    fn catches_format_painter_refusing_a_range_of_cells_or_the_whole_table() {
        // Catches: the brush dragged over cells painting only the first one, a press on the table's frame answered with
        // a refusal that names an internal id, and a caret beside the words of a cell refused.
        let (mut state, bytes, table) = table_state();
        let columns = {
            let cells = saved_cells(&state, &bytes);
            cells.len() / table_rows(&state, &table)
        };
        let shaded = |state: &PptxState| -> Vec<usize> {
            let cells = saved_cells(state, &bytes);
            (0..cells.len())
                .filter(|i| cells[*i].contains("FFC000"))
                .collect()
        };
        state.set_text_caret(&cell_id(&table, 0, 0), 1);
        state
            .dispatch_chrome("tabledesign.shading=FFC000")
            .expect("shade the cell");
        state.refresh_view_full(&bytes).expect("refresh");
        state
            .dispatch_chrome("home.format-copy@at:1:1@text")
            .expect("copy");
        state.set_text_caret(&cell_id(&table, 1, 0), 0);
        state
            .set_cell_range(&format!("{table}:1:0:1:1"))
            .expect("pick two cells");
        let before = done_len(&state);
        state
            .dispatch_chrome("home.format-paste@at:0:0@text")
            .expect("paint the picked cells");
        assert_eq!(done_len(&state), before + 1, "one undo step");
        assert_eq!(shaded(&state), [0, columns, columns + 1]);
        state.dispatch_chrome("edit.undo").expect("undo");
        state.set_cell_range("").expect("no range");
        state
            .dispatch_chrome("home.format-paste")
            .expect("paint the whole table");
        assert_eq!(shaded(&state).len(), saved_cells(&state, &bytes).len());
    }

    #[test]
    fn catches_a_text_format_with_the_whole_table_selected_reaching_no_cell() {
        // Catches: Bold or Center with a table selected and no caret in it answered "pick a cell" or formatting the first
        // cell, and a range picked by dragging formatting one cell of it.
        let (mut state, bytes, table) = table_state();
        let before = done_len(&state);
        state.dispatch_chrome("home.italic").expect("italic");
        assert_eq!(done_len(&state), before + 1, "one undo step");
        let cells = saved_cells(&state, &bytes);
        assert!(cells.iter().all(|c| c.contains(r#"i="1""#)), "{cells:?}");
        state.dispatch_chrome("edit.undo").expect("undo");
        state
            .set_cell_range(&format!("{table}:0:0:1:0"))
            .expect("pick two cells");
        state.dispatch_chrome("home.italic").expect("italic");
        let cells = saved_cells(&state, &bytes);
        let columns = cells.len() / table_rows(&state, &table);
        let italic: Vec<usize> = (0..cells.len())
            .filter(|i| cells[*i].contains(r#"i="1""#))
            .collect();
        assert_eq!(italic, [0, columns]);
    }

    #[test]
    fn catches_bold_unpressed_with_the_caret_in_bold_cell_text() {
        // Catches: with the caret in a table cell, the Italic button released though the text there is italic (it read
        // the table, which has no text of its own), or pressed for a cell that is not.
        let (mut state, _, table) = table_state();
        state.set_text_caret(&cell_id(&table, 1, 1), 1);
        state.text_edit = true;
        assert!(!italic_pressed(&state));
        state.dispatch_chrome("home.italic@at:1:1").expect("italic");
        assert!(italic_pressed(&state));
        state.set_text_caret(&cell_id(&table, 1, 0), 1);
        assert!(!italic_pressed(&state));
    }

    #[test]
    fn catches_shift_enter_in_a_table_cell_starting_a_new_paragraph() {
        // Catches: Shift+Enter in a table cell doing what Enter does, so the cell gets a second paragraph (its own
        // spacing and bullet) instead of a line break.
        let (mut state, bytes, table) = table_state();
        state.set_text_caret(&cell_id(&table, 1, 1), 1);
        state.text_edit = true;
        assert!(state
            .type_key("Enter", false, false, false, true)
            .expect("key"));
        type_str(&mut state, &["x"]);
        let cells = saved_cells(&state, &bytes);
        let cell = cells.iter().find(|c| c.contains("<a:br"));
        let cell = cell.expect("a line break in the file");
        assert_eq!(cell.matches("<a:p>").count(), 1, "{cell}");
        assert!(
            cell.contains("<a:t>4</a:t>") && cell.contains("<a:t>x2</a:t>"),
            "{cell}"
        );
    }

    #[test]
    fn catches_space_before_or_after_doing_nothing_on_a_slide() {
        // Catches: `home.space-before` / `home.space-after` (the host ribbon's buttons) sent to a deck answered with an
        // error the ribbon drops, so nothing happens; and a second press not taking the space away again.
        let (mut state, _) = deck_state();
        let shown = |state: &PptxState| {
            let edit = state.edit.as_ref().expect("edit");
            let el = &edit.session.host.slides[0].elements[0];
            let p = nitro_xml_pptx::edit::text::shared_paragraph(el, None).expect("text");
            (p.before_pt, p.after_pt)
        };
        let before = done_len(&state);
        state.dispatch_chrome("home.space-before").expect("before");
        assert_eq!(shown(&state).0, Some(12.0));
        state
            .dispatch_chrome("home.space-after@at:2:2")
            .expect("after");
        assert_eq!(shown(&state), (Some(12.0), Some(12.0)));
        assert_eq!(done_len(&state), before + 2);
        state.dispatch_chrome("home.space-before").expect("before");
        assert_eq!(shown(&state), (Some(0.0), Some(12.0)));
        // With nothing selected it is refused, not ignored.
        state.selected_ids.clear();
        state.text_caret = None;
        let edit = state.edit.as_mut().expect("edit");
        edit.select_elements(Vec::<String>::new());
        assert!(state.dispatch_chrome("home.space-before").is_err());
    }

    #[test]
    fn catches_ctrl_b_with_the_caret_inside_a_word_formatting_the_whole_shape() {
        // Catches: Ctrl+B with only a caret (the loader sends `@at:3:3`) bolding the whole shape, or none of it, instead of
        // the word the caret is in; the caret and the next toggle being lost with it.
        let (mut state, shape_id) = deck_state();
        let before = done_len(&state);
        state.set_text_caret(shape_id, 7);
        state.dispatch_chrome("home.bold@at:7:7").expect("unbold");
        assert_eq!(
            title_bold_mask(&state),
            "bbbbb ---",
            "only the word under the caret, which was bold, turns plain"
        );
        assert_eq!(done_len(&state), before + 1, "one undo step");
        state.set_text_caret(shape_id, 3);
        state.dispatch_chrome("home.bold@at:3:3").expect("unbold");
        assert_eq!(title_bold_mask(&state), "----- ---");
        state.dispatch_chrome("home.bold@at:7:7").expect("bold");
        assert_eq!(title_bold_mask(&state), "----- bbb");
        // It reaches the file.
        let original = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../demo/samples/deck.pptx"),
        )
        .expect("deck.pptx");
        let saved = state.save_bytes(&original).expect("save");
        let again = nitro_xml_pptx::editor::PptxEditor::open(&saved).expect("reopen");
        let mut state_again = deck_state().0;
        state_again.edit = Some(again);
        assert_eq!(title_bold_mask(&state_again), "----- bbb");
    }

    #[test]
    fn catches_ctrl_b_at_a_word_edge_not_bolding_the_typed_text_or_taking_two_undo_steps() {
        // Catches: Ctrl+B at the end of a word (no word to format) doing nothing for the text typed next, bolding the
        // text already there, adding an undo step of its own, or typing with it needing two Ctrl+Z; and the ribbon's Bold not
        // reading the held format.
        let (mut state, shape_id) = deck_state();
        plain_title(&mut state, shape_id);
        state.set_text_caret(shape_id, 9);
        let edits = done_len(&state);
        state.dispatch_chrome("home.bold@at:9:9").expect("bold");
        assert_eq!(done_len(&state), edits, "a held format is no edit");
        assert_eq!(title_bold_mask(&state), "bbbbb ---");
        type_str(&mut state, &["a", "b"]);
        assert_eq!(
            title_bold_mask(&state),
            "bbbbb ---bb",
            "only the typed text is bold"
        );
        assert_eq!(
            done_len(&state),
            edits + 1,
            "the typing and its format are one undo step"
        );
        state.dispatch_chrome("edit.undo").expect("undo");
        assert_eq!(title_bold_mask(&state), "bbbbb ---");
        // Held format "off" over bold text types plain text.
        state.set_text_caret(shape_id, 5);
        state
            .dispatch_chrome("home.bold@at:5:5")
            .expect("hold plain");
        type_str(&mut state, &["z"]);
        assert_eq!(
            title_bold_mask(&state),
            "bbbbb- ---",
            "typed text at the end of a bold word follows the held format, not the word"
        );
    }

    #[test]
    fn catches_text_typed_with_a_held_format_reaching_the_file_plain() {
        // Catches: the held bold of Ctrl+B at the end of a paragraph being on the typed run in the edit model but not in
        // the saved `a:rPr`, so the file (and a reopened deck) shows the typed text plain.
        let (mut state, original, shape_id) = bullets_state();
        let end = end_of(&state, shape_id, "process for HRBPs");
        state.set_text_caret(shape_id, end);
        state
            .dispatch_chrome(&format!("home.bold@at:{end}:{end}"))
            .expect("hold bold");
        type_str(&mut state, &["X", "Y"]);
        let model: Vec<(String, bool)> = state
            .edit
            .as_ref()
            .expect("edit")
            .session
            .host
            .slide(0)
            .expect("slide")
            .elements[1]
            .text_segments
            .iter()
            .filter(|s| s.text == "X" || s.text == "Y")
            .map(|s| (s.text.clone(), s.bold))
            .collect();
        assert_eq!(
            model,
            [("X".to_owned(), true), ("Y".to_owned(), true)],
            "model"
        );
        let body = saved_body(&state, &original);
        let typed = body.find("<a:t>X</a:t>").expect("typed X is saved");
        let run_start = body[..typed].rfind("<a:r>").expect("its run");
        assert!(
            body[run_start..typed].contains(" b=\"1\""),
            "typed X is bold in the file: {}",
            &body[run_start..typed]
        );
        let typed = body.find("<a:t>Y</a:t>").expect("typed Y is saved");
        let run_start = body[..typed].rfind("<a:r>").expect("its run");
        assert!(
            body[run_start..typed].contains(" b=\"1\""),
            "typed Y is bold in the file"
        );
    }

    #[test]
    fn catches_the_typing_format_lost_after_a_line_break() {
        // Catches: Bold and a colour chosen for typing gone after Shift+Enter (or Enter): held and not typed with yet, typed
        // with, or simply the format of the text the break was put after.
        for shift in [true, false] {
            for (held_first, typed) in [(true, ""), (true, "X"), (false, "X")] {
                let (mut state, original, shape_id) = bullets_state();
                let end = end_of(&state, shape_id, "What we do and why we do it");
                state.set_text_caret(shape_id, end);
                for id in ["home.bold", "home.font-color=C00000"] {
                    state
                        .dispatch_chrome(&format!("{id}@at:{end}:{end}"))
                        .expect("hold");
                }
                let mut at = end;
                for c in typed.chars() {
                    type_str(&mut state, &[&c.to_string()]);
                    at += 1;
                }
                if !held_first {
                    // The caret left and came back: nothing is held, the text before it is still bold and red.
                    state.set_text_caret(shape_id, 0);
                    state.set_text_caret(shape_id, at);
                }
                state
                    .type_key("Enter", false, false, false, shift)
                    .expect("break");
                type_str(&mut state, &["Y", "text:es"]);
                let body = saved_body(&state, &original);
                let what = format!("shift {shift}, held {held_first}, typed {typed:?}");
                let y = body.find("<a:t>Y").expect(&what);
                let run = &body[body[..y].rfind("<a:r>").expect("run")..y];
                assert!(
                    run.contains(" b=\"1\"") && run.contains("C00000"),
                    "{what}: {run}"
                );
            }
        }
    }

    #[test]
    fn catches_bold_on_one_line_undone_by_enter_in_another() {
        // Catches: a whole line's Bold missing from the saved (and painted) text once Enter anywhere in the shape added a
        // paragraph, because changed formats were placed by position and the positions no longer matched.
        let (mut state, original, shape_id) = bullets_state();
        let line = "To provide an overview of the Talent Review process for HRBPs";
        let end = end_of(&state, shape_id, line);
        let start = end - line.chars().count();
        state
            .dispatch_chrome(&format!("home.bold@at:{start}:{end}"))
            .expect("bold");
        let bold = |state: &PptxState| {
            let body = saved_body(state, &original);
            let at = body.find(&format!("<a:t>{line}</a:t>")).expect("line");
            body[body[..at].rfind("<a:r>").expect("run")..at].contains(" b=\"1\"")
        };
        assert!(bold(&state));
        let at = end_of(&state, shape_id, "Each stage");
        state.set_text_caret(shape_id, at);
        type_str(&mut state, &["Enter"]);
        assert!(bold(&state));
    }

    #[test]
    fn catches_a_held_format_surviving_a_caret_move() {
        // Catches: the format held for the next typed text still applying (and Italic still pressed) after the caret moved
        // away and back, instead of being dropped as PowerPoint drops it.
        let (mut state, shape_id) = deck_state();
        state.set_text_caret(shape_id, 9);
        state.dispatch_chrome("home.italic@at:9:9").expect("italic");
        assert!(italic_pressed(&state), "Italic reads the held format");
        let (_, released) = state.set_text_caret_reporting(shape_id, 9);
        assert!(
            !released,
            "the same caret position (a re-sync) keeps what is held"
        );
        assert!(italic_pressed(&state));
        let (_, released) = state.set_text_caret_reporting(shape_id, 8);
        assert!(released, "the move reports that it dropped the format");
        assert!(!italic_pressed(&state), "Italic lets go");
        state.set_text_caret(shape_id, 9);
        type_str(&mut state, &["q"]);
        assert_eq!(
            title_italic_mask(&state),
            "----- ----",
            "text typed after the caret came back is plain"
        );
    }
}
