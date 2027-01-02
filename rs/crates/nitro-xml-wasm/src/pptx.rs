// SPDX-License-Identifier: MIT
//! Pptx viewer state and engine API (#27).

use std::collections::BTreeSet;

use crate::events::{Event, MOD_CTRL, MOD_META, MOD_SHIFT};
use crate::shell::{push_text_hits, FindMatch};
use crate::transport::StringTable;
use nitro_xml_pptx::render::{
    contains_id, copy_text, fit_slide_scale_in, fit_slide_scale_up_in, hit_top_level,
    shape_paragraph_run_lens, top_level_ids, SpAutofitPaintState, StringIntern, TextExtents,
};
use nitro_xml_pptx::{paint_slide_frame, Presentation, SlidePaintViewport};
use serde_json::{json, Value};

const DEFAULT_W: i32 = 800;
const DEFAULT_H: i32 = 600;
/// Screen pixels around a line's stroke that still hit it, so a hairline can be clicked.
pub(crate) const LINE_HIT_PX: f64 = 4.0;

impl StringIntern for StringTable {
    fn intern(&mut self, s: &str) -> u32 {
        StringTable::intern(self, s)
    }
}

/// Character-level caret position within a text box shape (#561), or a table cell (`<table id>#<row>,<col>`).
#[derive(Clone)]
pub(crate) struct PptxTextCaret {
    pub shape_id: String,
    /// Code-point offset within the shape's flat text (paragraphs joined by '\n').
    pub offset: usize,
}

/// The text selection the ribbon reads its paragraph state from (which paragraphs the Bullets and Numbering buttons
/// press for, which Line Spacing value is checked). The loader keeps the selection's anchor; the engine only knows the
/// caret, so the loader tells it the range. Valid only while the caret is still at one end of it.
pub(crate) struct PptxRibbonSelection {
    pub shape_id: String,
    pub from: usize,
    pub to: usize,
}

/// The cells of a table selected as a range (a drag across cells, or Shift+click in another cell): the rectangle between
/// two corner cells, `(row, column)` 0-based. The loader draws and keeps the range; the engine only needs it to say what
/// Merge Cells and the cell alignments act on and when they are enabled. It goes with any edit and with the selection.
#[derive(Clone)]
pub(crate) struct PptxCellRange {
    pub table: String,
    pub from: (usize, usize),
    pub to: (usize, usize),
}

impl PptxCellRange {
    /// `(first row, first column, last row, last column)`.
    pub fn bounds(&self) -> (usize, usize, usize, usize) {
        (
            self.from.0.min(self.to.0),
            self.from.1.min(self.to.1),
            self.from.0.max(self.to.0),
            self.from.1.max(self.to.1),
        )
    }

    /// The range holds more than one cell.
    pub fn is_multi(&self) -> bool {
        self.from != self.to
    }
}

/// Clear desk around the slide in the Normal view, in CSS px (PowerPoint-style).
pub(crate) const VIEW_MARGIN_PX: f64 = 24.0;

/// Largest scale at which the whole slide fits the viewport, upscaling past 100% (Slide Show).
pub(crate) fn present_fit_scale(
    canvas_w: f64,
    canvas_h: f64,
    viewport_w: i32,
    viewport_h: i32,
) -> f64 {
    if viewport_w <= 0 || viewport_h <= 0 {
        return 1.0;
    }
    (f64::from(viewport_w) / canvas_w.max(1.0)).min(f64::from(viewport_h) / canvas_h.max(1.0))
}

pub struct PptxState {
    /// Keeps the package buffer alive for [`Presentation`]'s `Package` borrow.
    #[allow(dead_code)]
    package_bytes: std::sync::Arc<[u8]>,
    pub pres: Presentation<'static>,
    pub sp_autofit: SpAutofitPaintState,
    pub active: usize,
    pub viewport_w: i32,
    pub viewport_h: i32,
    pub scale: f64,
    /// Top-level element ids selected on the active slide, in click / select-all order.
    pub selected_ids: Vec<String>,
    /// Live editor session when the document is not read-only.
    pub edit: Option<nitro_xml_pptx::editor::PptxEditor>,
    /// Plain text captured by home.copy / home.cut for a later home.paste.
    pub(crate) text_clip: String,
    /// Shape or picture captured by home.copy. Paste inserts this, not just its text.
    pub(crate) shape_clip: Vec<nitro_xml_pptx::edit::host::EditableElement>,
    /// Formatting copied by Format Painter, painted by `home.format-paste`.
    pub(crate) format_clip: Option<nitro_xml_pptx::edit::painter::FormatClip>,
    /// How many 0.1in steps the next paste of `shape_clip` moves right and down (a cut starts at 0).
    pub(crate) clip_nudge: u32,
    /// The text box just placed by Insert > Text Box; it goes again if the user clicks away empty.
    pub(crate) fresh_box: Option<String>,
    /// The slide New Slide just added (its editor id): typing with nothing selected starts in its empty title.
    pub(crate) fresh_slide: Option<String>,
    /// The page is editing the selected shape's text (caret in it): its outline is drawn dashed.
    pub(crate) text_edit: bool,
    /// The deck is editable, so selections draw handles and drags commit.
    pub(crate) interactive: bool,
    /// The deck was opened for editing but the editor has not unlocked yet (it does so after the first paint):
    /// the first paint already fits up, so a small deck does not jump to its editor size a moment later.
    pub(crate) editable_open: bool,
    /// Next slide index `warm_edit` looks at once the slides around the active one are parsed.
    pub(crate) warm_cursor: usize,
    pub(crate) drag: Option<crate::pptx_drag::Drag>,
    /// Geometry of shapes mid-drag; only the selection chrome follows it.
    pub(crate) live: Vec<nitro_xml_pptx::render::SelectionBox>,
    /// Edit specs queued by a finished drag; `process_frame` applies them.
    pub(crate) pending_edits: Vec<String>,
    /// Smart guides for the move in progress.
    pub(crate) guides: Vec<nitro_xml_pptx::render::Guide>,
    /// Character-level text caret within a shape text box (#561).
    pub(crate) text_caret: Option<PptxTextCaret>,
    /// The selection range the ribbon's paragraph state follows (see [`PptxRibbonSelection`]).
    pub(crate) ribbon_selection: Option<PptxRibbonSelection>,
    /// The cells selected as a range in the selected table (see [`PptxCellRange`]).
    pub(crate) cell_range: Option<PptxCellRange>,
    /// Last coalescible edit (typing / deleting), see `pptx_edit`.
    pub(crate) typing: Option<crate::pptx_edit::PptxTyping>,
    /// Where the caret was and went for each table cell edit still in the undo list, so Undo and Redo put the
    /// selected cell back with its text.
    pub(crate) cell_marks: Vec<crate::pptx_edit::CellMark>,
    /// The marks of undone cell edits, for Redo.
    pub(crate) cell_redo: Vec<crate::pptx_edit::CellMark>,
    /// AutoCorrect as you type; `None` is off. The viewer turns it on (op `pptx-autocorrect`), so a host that drives the
    /// engine by keys gets exactly the characters it sends.
    pub(crate) autocorrect: Option<nitro_xml_pptx::autocorrect::Options>,
    /// A text edit just ran: the next `refresh_view` asks the shapes whose text changed to refit.
    pub(crate) text_edited: bool,
    /// Any edit ran: the next `refresh_view` asks the shapes that shrink their text to fit, where their look changed.
    pub(crate) fit_edited: bool,
    /// `(slide, painted id)` of an `a:spAutoFit` shape awaiting its measured height, with the
    /// history length right after the text edit that asked for it.
    /// Refits committed to the model since open.
    pub(crate) refit_commits: u32,
    /// Slide to return to once an off-screen measurement paint of another slide is done.
    pub(crate) measure_return: Option<usize>,
    pub(crate) refit_marks: std::collections::BTreeMap<(usize, String), (usize, String)>,
    /// Last `setNotesText` edit `(slide, history length after it)`, so a typing burst in the
    /// notes pane folds into one undo step (#541).
    pub(crate) notes_run: Option<(u32, usize)>,
    /// Slide Show (#921): the slide fills the viewport (upscaled past 100%), with no selection
    /// chrome, and pointer and key events no longer edit. Same painter as the editor view.
    pub(crate) presenting: bool,
    /// Desk margin around the slide in the Normal view (CSS px).
    pub(crate) desk_margin: f64,
    /// What the view last showed, so a refresh can rebuild only the slides an edit changed.
    pub(crate) incr: Option<crate::pptx_incr::IncrView>,
    /// What F4 and Ctrl+Y do again (see `pptx_repeat`).
    pub(crate) repeat: Option<crate::pptx_repeat::Repeat>,
}

impl PptxState {
    /// Open via the shared package `Arc` so we do not `Box::leak` a second zip copy.
    ///
    /// `Presentation` keeps a `Package` borrow for lazy slide loads; we hold the
    /// `Arc` for the life of this state and transmute the borrow to `'static`
    /// (same owning-ref pattern as a leaked box, without the extra allocation).
    pub(crate) fn package_arc(&self) -> &std::sync::Arc<[u8]> {
        &self.package_bytes
    }

    pub fn open(bytes: std::sync::Arc<[u8]>) -> Result<Self, String> {
        let slice: &[u8] = bytes.as_ref();
        // SAFETY: `package_bytes` is stored in this struct and dropped only after
        // `pres`. No other code replaces or truncates the Arc buffer.
        let leaked: &'static [u8] = unsafe { std::mem::transmute(slice) };
        let package_bytes = bytes;
        let pres = Presentation::open(leaked).map_err(|e| e.to_string())?;
        Ok(Self {
            package_bytes,
            pres,
            sp_autofit: SpAutofitPaintState::default(),
            active: 0,
            viewport_w: DEFAULT_W,
            viewport_h: DEFAULT_H,
            scale: 0.0,
            selected_ids: Vec::new(),
            edit: None,
            text_clip: String::new(),
            shape_clip: Vec::new(),
            format_clip: None,
            clip_nudge: 1,
            fresh_box: None,
            fresh_slide: None,
            text_edit: false,
            interactive: false,
            editable_open: false,
            warm_cursor: 0,
            drag: None,
            live: Vec::new(),
            pending_edits: Vec::new(),
            guides: Vec::new(),
            text_caret: None,
            ribbon_selection: None,
            cell_range: None,
            typing: None,
            cell_marks: Vec::new(),
            cell_redo: Vec::new(),
            autocorrect: None,
            text_edited: false,
            fit_edited: false,
            refit_marks: std::collections::BTreeMap::new(),
            refit_commits: 0,
            measure_return: None,
            notes_run: None,
            presenting: false,
            desk_margin: VIEW_MARGIN_PX,
            incr: None,
            repeat: None,
        })
    }

    /// Enter or leave Slide Show. Entering drops the selection, caret, typing run and any drag.
    pub fn set_presenting(&mut self, on: bool) {
        if on {
            self.selected_ids.clear();
            self.text_edit = false;
            self.text_caret = None;
            self.typing = None;
            self.drag = None;
            self.live.clear();
            self.guides.clear();
        }
        self.presenting = on;
    }

    pub fn set_active_slide(&mut self, index: usize) -> Result<(), String> {
        if index >= self.pres.slide_count() {
            return Err(format!("slide index {} out of range", index));
        }
        if self.active != index {
            self.selected_ids.clear();
            self.text_edit = false;
            self.text_caret = None;
            self.typing = None;
        }
        self.active = index;
        Ok(())
    }

    /// What the print path needs: the slide canvas (CSS px, from `p:sldSz`) and which slides are hidden
    /// (`show="0"`, skipped by PowerPoint's default print). Parses every slide.
    pub fn print_plan(&mut self) -> Result<Value, String> {
        self.pres.ensure_all_slides().map_err(|e| e.to_string())?;
        let (width, height) = self.pres.canvas_size();
        let mut hidden = Vec::with_capacity(self.pres.slide_count());
        for i in 0..self.pres.slide_count() {
            let slide = self.pres.slide(i).map_err(|e| e.to_string())?;
            hidden.push(slide.hidden);
        }
        Ok(json!({
            "format": "pptx",
            "width": width,
            "height": height,
            "active": self.active,
            "hidden": hidden,
        }))
    }

    /// Select one top-level element id on the active slide.
    pub fn select_element_id(&mut self, id: &str) -> bool {
        let active = self.active;
        let ok = self
            .pres
            .slide(active)
            .map(|slide| contains_id(slide, id))
            .unwrap_or(false);
        if ok {
            self.selected_ids = vec![id.to_owned()];
        }
        ok
    }

    /// Tab / Shift+Tab with no text being edited: select the next (or previous) top-level shape in z-order, wrapping
    /// round, as PowerPoint does. With nothing selected Tab takes the first (back-most) shape and Shift+Tab the last
    /// (front-most); with several selected it steps from the front-most (Tab) or back-most (Shift+Tab) of them.
    /// Returns the new shape's `(id, name)` (a shape may have no name), or `None` on a slide with no shapes. A selection that names a shape this
    /// slide does not have is refused rather than treated as "nothing selected".
    pub fn select_adjacent_shape(
        &mut self,
        backwards: bool,
    ) -> Result<Option<(String, Option<String>)>, String> {
        let active = self.active;
        let hidden = self.hidden_painted_ids(active);
        let slide = self.pres.slide(active).map_err(|e| e.to_string())?;
        let count = slide.elements.len();
        if count == 0 {
            return Ok(None);
        }
        let mut positions = Vec::with_capacity(self.selected_ids.len());
        for id in &self.selected_ids {
            let at = slide
                .elements
                .iter()
                .position(|el| &el.id == id)
                .ok_or_else(|| format!("selected shape `{id}` is not on slide {}", active + 1))?;
            positions.push(at);
        }
        let mut target = match (backwards, positions.iter().min(), positions.iter().max()) {
            (false, _, Some(last)) => (last + 1) % count,
            (true, Some(first), _) => (first + count - 1) % count,
            (false, _, None) => 0,
            (true, None, _) => count - 1,
        };
        // A shape hidden in the Selection Pane is passed over, as PowerPoint's Tab does.
        let mut tries = 0;
        while hidden.contains(&slide.elements[target].id) {
            tries += 1;
            if tries == count {
                return Ok(None);
            }
            target = if backwards {
                (target + count - 1) % count
            } else {
                (target + 1) % count
            };
        }
        let el = &slide.elements[target];
        let picked = (el.id.clone(), el.name.clone());
        self.selected_ids = vec![picked.0.clone()];
        self.text_edit = false;
        self.text_caret = None;
        Ok(Some(picked))
    }

    /// Joined text of the selected shapes, paint order, `\n` between elements.
    pub fn selected_text(&mut self) -> String {
        let ids = self.selected_ids.clone();
        let active = self.active;
        self.pres
            .slide(active)
            .map(|slide| copy_text(slide, &ids))
            .unwrap_or_default()
    }

    /// Host selection snapshot of one top-level element on the active slide (#561):
    /// `{ "shapeId", "shapeName", "shapeText", "paragraphs" }`, or `{}` when the id is not on the slide.
    /// `paragraphs` is `[[runLen, ...], ...]` (code-point length per run per paragraph).
    pub fn host_shape(&mut self, id: &str) -> Value {
        let active = self.active;
        // The edit session's runs are the live text; the painted deck's drop trailing empty paragraphs (#1254).
        let live = self.live_run_lens(id);
        let Ok(slide) = self.pres.slide(active) else {
            return json!({});
        };
        let Some(el) = slide.elements.iter().find(|el| el.id == id) else {
            return json!({});
        };
        json!({
            "shapeId": el.id,
            "shapeName": el.name,
            "shapeText": copy_text(slide, &[id.to_owned()]),
            "paragraphs": live.unwrap_or_else(|| shape_paragraph_run_lens(slide, id)),
        })
    }

    fn select_all(&mut self) {
        let active = self.active;
        self.selected_ids = self
            .pres
            .slide(active)
            .map(top_level_ids)
            .unwrap_or_default();
    }

    /// Shell selection label: the selected shape ids, or `A1` when nothing is selected.
    pub(crate) fn selection_label(&self) -> String {
        self.label()
    }

    fn label(&self) -> String {
        if self.selected_ids.is_empty() {
            "A1".into()
        } else {
            self.selected_ids.join(",")
        }
    }

    pub(crate) fn effective_scale(&self) -> f64 {
        if self.scale > 0.0 {
            return self.scale;
        }
        self.fit_scale()
    }

    fn fits_up(&self) -> bool {
        self.interactive || self.editable_open
    }

    /// The scale at which the whole slide fits the desk. The editor fits up like PowerPoint; the read-only
    /// viewer keeps the painter's cap at 100% (the parity and visual gates render that path).
    fn fit_scale(&self) -> f64 {
        let (w, h) = self.pres.canvas_size();
        if self.fits_up() {
            fit_slide_scale_up_in(w, h, self.viewport_w, self.viewport_h, self.margin())
        } else {
            fit_slide_scale_in(w, h, self.viewport_w, self.viewport_h, self.margin())
        }
    }

    /// Desk margin around the slide; Slide Show fills the viewport instead.
    pub(crate) fn margin(&self) -> f64 {
        if self.presenting {
            0.0
        } else {
            self.desk_margin
        }
    }

    /// Host override of the Normal-view desk margin (0 makes the slide fill the viewport exactly).
    pub fn set_desk_margin(&mut self, px: f64) {
        self.desk_margin = px.max(0.0);
    }

    pub(crate) fn hit_id(&mut self, x: f32, y: f32) -> Option<String> {
        let scale = self.effective_scale();
        if scale <= f64::EPSILON {
            return None;
        }
        let sx = f64::from(x) / scale;
        let sy = f64::from(y) / scale;
        let active = self.active;
        let slide = self.pres.slide(active).ok()?;
        let no_overflow = TextExtents::new();
        let extents = self.sp_autofit.text_extents(active).unwrap_or(&no_overflow);
        hit_top_level(slide, sx, sy, LINE_HIT_PX / scale, extents)
    }

    pub fn viewport(&self) -> SlidePaintViewport {
        SlidePaintViewport {
            slide_index: self.active,
            // The editor hands the painter its own (uncapped) fit; the viewer leaves 0 for the painter's capped rule.
            scale: if self.fits_up() {
                self.effective_scale()
            } else {
                self.scale
            },
            viewport_w: self.viewport_w,
            viewport_h: self.viewport_h,
            selected_ids: self.selected_ids.clone(),
            live: self.live.clone(),
            copy: self.copying(),
            guides: self.guides.clone(),
            marquee: self.marquee_box(),
            handles: self.interactive && !self.presenting,
            text_edit: self.text_edit,
            text_caret_id: self.text_caret.as_ref().map(|c| c.shape_id.clone()),
            prompts: self.interactive && !self.presenting,
            margin: self.margin(),
        }
    }

    pub fn paint(
        &mut self,
        strings: &mut StringTable,
        commands: &mut nitro_xml_render::CommandBuffer,
        measures: &mut nitro_xml_render::measure::MeasureBatch,
        outlines: &mut nitro_xml_render::measure::OutlineBatch,
        layout_reads: &mut nitro_xml_render::LayoutReadBatch,
    ) {
        let viewport = self.viewport();
        let _ = paint_slide_frame(
            commands,
            strings,
            measures,
            outlines,
            layout_reads,
            &mut self.pres,
            &mut self.sp_autofit,
            &viewport,
        );
    }

    /// Returns the selection label when the painted selection changed (`A1` when cleared).
    pub fn process_events(&mut self, events: &[Event], strings: &StringTable) -> Option<String> {
        let mut changed = false;
        for ev in events {
            if self.apply_event(ev, strings) {
                changed = true;
            }
        }
        if changed {
            Some(self.label())
        } else {
            None
        }
    }

    fn apply_event(&mut self, ev: &Event, strings: &StringTable) -> bool {
        // Slide Show only follows the viewport size; clicks and keys are the host overlay's.
        if self.presenting && !matches!(ev, Event::Resize { .. }) {
            return false;
        }
        match ev {
            Event::Resize { width, height, .. } => {
                self.viewport_w = (*width).max(1.0) as i32;
                self.viewport_h = (*height).max(1.0) as i32;
                false
            }
            Event::Pointer {
                type_,
                button,
                buttons,
                x,
                y,
                mods,
                ..
            } => match *type_ {
                0 if *button == 0 => self.pointer_down(*x, *y, *mods),
                1 => self.pointer_move(*x, *y, *buttons, *mods),
                2 => self.pointer_up(*button == 0, *mods),
                // The host cancelled the gesture (Escape): the shapes snap back, nothing is committed.
                3 => self.cancel_drag(),
                _ => false,
            },
            Event::Keyboard {
                type_,
                key_id,
                mods,
                ..
            } => {
                if *type_ != 0 {
                    return false;
                }
                let key = strings.resolve(*key_id).unwrap_or("");
                let ctrl = mods & (MOD_CTRL | MOD_META) != 0;
                let shift = mods & MOD_SHIFT != 0;
                if key == "Escape" && self.cancel_drag() {
                    return true;
                }
                if ctrl && !shift && (key == "a" || key == "A") {
                    self.select_all();
                    return true;
                }
                let before = self.active;
                if key == "ArrowRight" || key == "PageDown" {
                    let next = self.active + 1;
                    if next < self.pres.slide_count() {
                        self.active = next;
                    }
                } else if (key == "ArrowLeft" || key == "PageUp") && self.active > 0 {
                    self.active -= 1;
                }
                if self.active != before {
                    self.selected_ids.clear();
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// Shell zoom multiplies the fit-to-viewport scale (100% is fit).
    pub fn apply_shell_zoom(&mut self, zoom_pct: f64) {
        let (w, h) = self.pres.canvas_size();
        if self.presenting {
            // Slide Show fills the viewport (the editor fit stops at 100%); zoom does not apply.
            self.scale = present_fit_scale(w, h, self.viewport_w, self.viewport_h);
            return;
        }
        let fit = self.fit_scale();
        let factor = (zoom_pct / 100.0).clamp(0.1, 4.0);
        self.scale = fit * factor;
    }

    /// First top-level shape on the active slide whose visible text is non-empty.
    pub fn first_text_element_id(&mut self) -> Option<String> {
        let active = self.active;
        let slide = self.pres.slide(active).ok()?;
        let ids = top_level_ids(slide);
        ids.into_iter().find(|id| {
            let text = copy_text(slide, std::slice::from_ref(id));
            !text.is_empty()
        })
    }

    /// Visible shape text on every slide (`copy_text` per element).
    /// Table cell text and speaker notes are not on that path — TODO(#27).
    pub fn search(
        &mut self,
        query: &str,
        case_sensitive: bool,
        match_entire: bool,
    ) -> Result<Vec<FindMatch>, String> {
        self.pres.ensure_all_slides().map_err(|e| e.to_string())?;
        let mut matches = Vec::new();
        let n = self.pres.slide_count();
        for i in 0..n {
            let slide = self.pres.slide(i).map_err(|e| e.to_string())?;
            let ids = top_level_ids(slide);
            for (ei, id) in ids.iter().enumerate() {
                let text = copy_text(slide, std::slice::from_ref(id));
                push_text_hits(
                    &mut matches,
                    i as u32,
                    ei as u32,
                    &text,
                    query,
                    case_sensitive,
                    match_entire,
                );
            }
        }
        Ok(matches)
    }

    /// Kinds the slide parser did not turn into elements (unsupported content).
    ///
    /// Scans **already-loaded** slides only so viewer open stays O(visible).
    /// Full-deck search still calls [`Presentation::ensure_all_slides`] separately.
    pub fn unsupported_labels(&mut self) -> Result<Vec<String>, String> {
        let mut set = BTreeSet::new();
        let n = self.pres.slide_count();
        for i in 0..n {
            let Some(slide) = self.pres.slide_if_loaded(i) else {
                continue;
            };
            for kind in &slide.other_kinds {
                set.insert(kind.clone());
            }
        }
        Ok(set.into_iter().collect())
    }
}

pub fn is_pptx_extension(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "pptx" | "pptm" | "potx" | "potm")
}

pub(crate) fn process_frame(handle: &mut crate::handle::Handle) {
    let events: Vec<Event> = handle.events.pending_snapshot();
    let editable = !handle.editor.read_only();
    if let Some(ref mut pptx) = handle.pptx {
        pptx.interactive = editable;
        pptx.editable_open = handle.shell.hold_repair;
    }
    let selection = if let Some(ref mut pptx) = handle.pptx {
        pptx.process_events(&events, &handle.strings)
    } else {
        None
    };
    if let Some(r) = selection {
        if handle.shell.selection_ref != r {
            handle.shell.selection_ref = r;
            handle.shell.dirty_ui = true;
        }
    }
    handle.events.drain();
    // A finished drag commits through the edit path, which repaints the whole frame.
    let edits = handle
        .pptx
        .as_mut()
        .map(PptxState::take_pending_edits)
        .unwrap_or_default();
    if !edits.is_empty() {
        // Every shape of one drag lands in one undo step.
        match handle.apply_pptx_geometry_batch(&edits) {
            Ok(_) => handle.committed_geometry.extend(edits),
            Err(error) => handle.geometry_error = Some(error),
        }
        return;
    }
    if let Some(ref mut pptx) = handle.pptx {
        pptx.apply_shell_zoom(handle.shell.zoom_pct);
        pptx.paint(
            &mut handle.strings,
            &mut handle.commands,
            &mut handle.measures,
            &mut handle.outlines,
            &mut handle.layout_reads,
        );
    }
    // A measured `a:spAutoFit` height lands in the model as part of the text edit's undo step.
    let refits = handle
        .pptx
        .as_mut()
        .map(PptxState::commit_resolved_refits)
        .unwrap_or_else(|| Ok(Vec::new()));
    match refits {
        Ok(specs) if !specs.is_empty() => {
            handle.committed_geometry.extend(specs);
            if let Err(error) = handle.refresh_office_view() {
                handle.geometry_error = Some(error);
                return;
            }
            handle.sync_office_tabs();
            process_frame(handle);
        }
        Ok(_) => {}
        Err(error) => {
            handle.geometry_error = Some(wasm_bindgen::JsValue::from(
                crate::handle::OoxmlError::with_code("edit_failed", error),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn pptx_open_shares_handle_package_arc() {
        // Catches: PptxState::open Box::leak'ing a second copy of the package
        // instead of Arc-sharing the handle buffer (permanent +1× zip residency).
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/pptx/slides_10.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("fixture"));
        let before = Arc::strong_count(&bytes);
        let state = PptxState::open(Arc::clone(&bytes)).expect("open");
        assert_eq!(
            Arc::strong_count(&bytes),
            before + 1,
            "open must retain the shared Arc, not an owned leak copy"
        );
        drop(state);
        assert_eq!(Arc::strong_count(&bytes), before);
    }

    #[test]
    fn tab_cycles_shapes_in_z_order_and_wraps() {
        // Catches: Tab with nothing selected picking the last shape (or none), Shift+Tab not wrapping from the back-most shape
        // to the front-most, Tab not wrapping past the front-most, or a selection that is not on the slide being treated as
        // "nothing selected" instead of refused.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../demo/samples/deck.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("fixture"));
        let mut state = PptxState::open(bytes).expect("open");
        let ids = top_level_ids(state.pres.slide(0).expect("slide"));
        assert!(ids.len() >= 2, "the fixture slide has several shapes");
        let step = |state: &mut PptxState, back: bool| {
            state
                .select_adjacent_shape(back)
                .expect("step")
                .expect("a shape")
                .0
        };
        assert_eq!(step(&mut state, false), ids[0], "Tab from nothing");
        assert_eq!(step(&mut state, false), ids[1]);
        assert_eq!(step(&mut state, true), ids[0]);
        assert_eq!(
            step(&mut state, true),
            ids[ids.len() - 1],
            "Shift+Tab wraps"
        );
        assert_eq!(step(&mut state, false), ids[0], "Tab wraps");
        state.selected_ids.clear();
        assert_eq!(
            step(&mut state, true),
            ids[ids.len() - 1],
            "Shift+Tab from nothing"
        );
        state.selected_ids = vec!["no-such-shape".to_owned()];
        assert!(state.select_adjacent_shape(false).is_err());
    }

    #[test]
    fn slide_show_upscales_and_drops_selection_chrome() {
        // Catches: Slide Show reusing the editor fit (with a desk margin), so a 1080p screen shows a
        // 1280x720 slide in one corner; and selection handles drawn over a presented slide.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/pptx/slides_10.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("fixture"));
        let mut state = PptxState::open(bytes).expect("open");
        assert!(
            !state.viewport().prompts,
            "a read-only viewer shows no prompts"
        );
        state.interactive = true;
        state.viewport_w = 3840;
        state.viewport_h = 2160;
        state.apply_shell_zoom(100.0);
        let (cw, ch) = state.pres.canvas_size();
        let up = ((3840.0 - 2.0 * state.margin()) / cw).min((2160.0 - 2.0 * state.margin()) / ch);
        assert!(
            up > 1.0
                && (state.scale - up).abs() < 1e-9
                && (state.viewport().scale - up).abs() < 1e-9,
            "editor fit scales a small slide up to the desk, got {} want {up}",
            state.scale
        );
        let id = state.first_text_element_id().expect("text shape");
        assert!(state.select_element_id(&id));
        assert!(state.viewport().handles && !state.viewport().selected_ids.is_empty());
        assert!(
            state.viewport().prompts,
            "the editor in Normal view shows prompts"
        );

        state.set_presenting(true);
        state.apply_shell_zoom(400.0);
        let (w, h) = state.pres.canvas_size();
        let want = (3840.0 / w).min(2160.0 / h);
        assert!(
            want > 1.0 && (state.scale - want).abs() < 1e-9,
            "scale {} want {want}",
            state.scale
        );
        let vp = state.viewport();
        assert!(
            !vp.handles && !vp.prompts && vp.selected_ids.is_empty(),
            "selection chrome and placeholder prompts must be gone"
        );

        state.set_presenting(false);
        state.apply_shell_zoom(100.0);
        assert!(state.scale < want && state.scale > 1.0);
        state.interactive = false;
        state.apply_shell_zoom(100.0);
        assert!(
            state.scale <= 1.0,
            "the read-only viewer keeps the 100% cap"
        );
    }

    #[test]
    fn editor_fit_keeps_the_desk_margin_and_slide_show_does_not() {
        // Catches: the slide fitted edge-to-edge (flush at the viewport's top-left) instead of
        // leaving a 24px desk margin on every side, and Slide Show inheriting that margin.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/pptx/slides_10.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("fixture"));
        let mut state = PptxState::open(bytes).expect("open");
        let (w, h) = state.pres.canvas_size();
        state.viewport_w = (w * 0.5) as i32;
        state.viewport_h = (h * 0.5) as i32;
        state.apply_shell_zoom(100.0);
        let (vw, vh) = (f64::from(state.viewport_w), f64::from(state.viewport_h));
        let want = ((vw - 48.0) / w).min((vh - 48.0) / h);
        assert!(
            (state.scale - want).abs() < 1e-9,
            "scale {} want {want}",
            state.scale
        );
        assert!(w * state.scale <= vw - 48.0 + 1e-6 && h * state.scale <= vh - 48.0 + 1e-6);
        assert_eq!(state.viewport().margin, VIEW_MARGIN_PX);

        state.set_presenting(true);
        assert_eq!(
            state.viewport().margin,
            0.0,
            "Slide Show fills the viewport"
        );
    }

    #[test]
    fn zero_desk_margin_restores_the_edge_to_edge_fit() {
        // Catches: the visual-parity host (and any embedder) being unable to opt out of the desk
        // margin, so the slide no longer fills a viewer sized to it.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/pptx/slides_10.pptx");
        let bytes: Arc<[u8]> = Arc::from(std::fs::read(&path).expect("fixture"));
        let mut state = PptxState::open(bytes).expect("open");
        let (w, h) = state.pres.canvas_size();
        state.viewport_w = (w * 0.5) as i32;
        state.viewport_h = (h * 0.5) as i32;
        state.set_desk_margin(0.0);
        state.apply_shell_zoom(100.0);
        let previous =
            nitro_xml_pptx::render::fit_slide_scale(w, h, state.viewport_w, state.viewport_h);
        assert!(
            (state.scale - previous).abs() < 1e-12,
            "scale {} want {previous}",
            state.scale
        );
        assert_eq!(state.viewport().margin, 0.0);
    }
}
