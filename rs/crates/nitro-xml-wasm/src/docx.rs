// SPDX-License-Identifier: MIT
//! Docx Print Layout viewer state (#23).

use std::collections::BTreeMap;

use crate::events::Event;
use crate::shell::{push_text_hits, FindMatch, PendingHyperlink, ZoomFit};
use crate::transport::StringTable;
use nitro_xml::opc::opc::hyperlink_policy;
use nitro_xml_docx::{
    PageEdits, PagePaint, PageStack, PaintedPage, PrintNow, PrintSession, PrintStringIntern,
    ReviewDisplayMode, FIRST_VIEW_BLOCK_CAP,
};
use serde_json::Value;

impl PrintStringIntern for StringTable {
    fn intern(&mut self, s: &str) -> u32 {
        StringTable::intern(self, s)
    }
}

/// Breathing room kept on each side of the page by fit-width / fit-page (matches the page gap).
pub(crate) const FIT_MARGIN_PX: f64 = 24.0;

pub struct DocxState {
    pub session: PrintSession,
    pub active: usize,
    pub zoom: f64,
    /// Viewport (`.v`) client size from the last Resize event; `0` until one arrives.
    viewport_w: f64,
    viewport_h: f64,
    /// Sticky fit mode: re-applied on every viewport resize until an explicit zoom.
    pub(crate) fit: Option<ZoomFit>,
    /// Live editor session when the document is not read-only.
    pub edit: Option<nitro_xml_docx::DocxEditor>,
    /// Defer full-body parse until after first paint (xlsx SeekTail analogue).
    pending_body_complete: bool,
    /// Last coalescible edit (typing / deleting), see `docx_edit`.
    pub(crate) typing: Option<crate::docx_edit::Typing>,
    /// Plain text captured by home.copy / home.cut for a later home.paste.
    pub(crate) text_clip: String,
    /// Author for tracked changes (host-settable, #628).
    pub(crate) review_author: String,
    /// What the last frame painted; lets a viewer skip repainting an unchanged, still-growing layout.
    painted: Option<PaintStamp>,
    /// The node ids of each page in the DOM, in page order (what replacing a page frees).
    painted_spans: Vec<PaintedPage>,
    /// Pages the DOM held when a refresh dropped `painted`: the repaint after it covers at least this
    /// many in one replace, so an edit never shrinks the page stack (the browser would clamp scrollTop).
    pub(crate) painted_floor: usize,
    /// The full body replaced the first-view model: shell diagnostics still need a resync.
    pending_resync: bool,
    /// Selection start a key handler set for the loader (Tab selects the cell it enters); the
    /// caret is the other end. Taken once by the next key response.
    pub(crate) key_anchor: Option<Value>,
    /// The picture picked with the pointer (Picture Format acts on it).
    pub(crate) picked: Option<crate::docx_ribbon::Picked>,
    /// A table of contents was just written: its page numbers are corrected once the pages are laid out.
    pub(crate) toc_pending: bool,
    /// What the painted view was last built from, so the next refresh can rebuild only what an edit
    /// changed (see `docx_refresh`). `None` until a full refresh has set it.
    pub(crate) view_sync: Option<crate::docx_refresh::ViewSync>,
    /// The header or footer being typed in (see `docx_story`).
    pub(crate) story: Option<crate::docx_story::Story>,
    /// The undo or redo just taken was a step of a header's or footer's text.
    pub(crate) story_stepped: bool,
    /// In a header's own state: what the ids of its blocks start with on the page.
    pub(crate) id_prefix: String,
    /// In a header's own state: the number of the page it is edited on, how many there are, and how many in its section.
    pub(crate) shown_fields: Option<[String; 3]>,
    /// AutoCorrect as you type (see `docx_autocorrect`); `None` is off. The viewer turns it on, so a host that drives the
    /// engine itself gets the text it sends.
    pub(crate) autocorrect: Option<nitro_xml_pptx::autocorrect::Options>,
}

/// Smallest page-count growth that repaints a whole-document viewer while its layout is still growing.
const PAINT_GROWTH_MIN_PAGES: usize = 32;

/// Most pages one frame paints while the DOM is still being filled, so a long document reaches the
/// screen in slices a few milliseconds apiece instead of one multi-hundred-millisecond apply.
const PAINT_PAGES_PER_FRAME: usize = 8;

/// Most headers and footers one frame paints again after they changed (the page being typed in is always first).
const CHROME_PER_FRAME: usize = 16;

/// What decides how the pages already in the DOM were painted. Pages painted under one key stay right
/// as later pages are appended; any other key repaints the page stack from the first page.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PaintKey {
    zoom_bits: u64,
    active: usize,
    epoch: u32,
    review_mode: ReviewDisplayMode,
    review_markup: bool,
    review_comments: bool,
    marks: bool,
}

/// The pages a frame left in the DOM.
#[derive(Clone, Copy)]
struct PaintStamp {
    key: PaintKey,
    pages: usize,
    stack: PageStack,
    /// The page total every painted page's "Page N of M" label reads, when they all agree.
    labeled_total: Option<usize>,
}

impl DocxState {
    /// Open with a body prefix (first hard page break) so first paint stays O(visible).
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        // Borrow the handle's package Arc during parse only — PrintSession owns
        // its model/media after open (no Box::leak second copy of the zip).
        let session = PrintSession::open_first_view(bytes, 1, Some(FIRST_VIEW_BLOCK_CAP))?;
        let pending_body_complete = session.body_truncated;
        Ok(Self {
            session,
            active: 0,
            zoom: 1.0,
            viewport_w: 0.0,
            viewport_h: 0.0,
            fit: None,
            edit: None,
            pending_body_complete,
            typing: None,
            key_anchor: None,
            picked: None,
            toc_pending: false,
            text_clip: String::new(),
            review_author: String::new(),
            painted: None,
            painted_spans: Vec::new(),
            painted_floor: 0,
            pending_resync: false,
            view_sync: None,
            story: None,
            story_stepped: false,
            id_prefix: String::new(),
            autocorrect: None,
            shown_fields: None,
        })
    }

    /// The fields a fresh [`Self::open`] starts with that a refresh does not carry over (it keeps
    /// the zoom, the edit session, the typing run, the text clipboard and the review author).
    pub(crate) fn reset_unkept_view_fields(&mut self) {
        self.active = 0;
        self.viewport_w = 0.0;
        self.viewport_h = 0.0;
        self.fit = None;
        self.pending_body_complete = false;
        self.painted_floor = self.painted_pages();
        self.painted = None;
        self.painted_spans.clear();
        self.pending_resync = false;
        self.key_anchor = None;
    }

    /// After an incremental re-layout: the same resets as [`Self::reset_unkept_view_fields`], except that
    /// the pages painted stay what the DOM holds (the changed ones are replaced in place) and the
    /// active page is the one on screen.
    pub(crate) fn reset_view_fields_keeping_paint(&mut self) {
        self.viewport_w = 0.0;
        self.viewport_h = 0.0;
        self.fit = None;
        self.pending_body_complete = false;
        self.pending_resync = false;
        self.key_anchor = None;
    }

    /// Pages the DOM holds now, or the floor a refresh carried over while nothing is painted yet.
    pub(crate) fn painted_pages(&self) -> usize {
        self.painted.map_or(self.painted_floor, |p| p.pages)
    }

    /// Everything the painted view is built from, as JSON, for the refresh oracle.
    #[cfg(test)]
    pub(crate) fn view_dump(&self) -> Value {
        let m = &self.session.model;
        let sorted = |s: &std::collections::HashSet<String>| {
            let mut v: Vec<_> = s.iter().cloned().collect();
            v.sort();
            v
        };
        serde_json::json!({
            "model": {
                "format": m.format, "blocks": m.blocks, "page": m.page, "warnings": m.warnings,
                "paragraphStyles": m.paragraph_styles, "characterStyles": m.character_styles,
                "tableStyles": m.table_styles, "numberingCatalog": m.numbering_catalog,
                "theme": m.theme, "sections": m.sections, "footnotes": m.footnotes,
                "endnotes": m.endnotes, "footnoteNumFmt": m.footnote_num_fmt,
                "endnoteNumFmt": m.endnote_num_fmt, "evenOdd": m.even_and_odd_headers,
                "autoHyphenation": m.auto_hyphenation, "pageBackground": m.page_background, "comments": m.comments,
                "trackChanges": m.track_changes, "trackFormatting": m.track_formatting,
                "trackMoves": m.track_moves, "media": m.media_part_names,
            },
            "session": {
                "pictureUrls": self.session.picture_urls.iter().collect::<std::collections::BTreeMap<_, _>>(),
                "charts": self.session.chart_spaces.keys().collect::<std::collections::BTreeSet<_>>(),
                "palettes": self.session.chart_color_palettes.iter().collect::<std::collections::BTreeMap<_, _>>(),
                "lineNumbers": format!("{:?}", self.session.line_numbers),
                "pageBorders": format!("{:?}", self.session.page_borders),
                "suppressed": sorted(&self.session.suppressed),
                "warnings": self.session.warnings,
                "bodyTruncated": self.session.body_truncated,
                "blocksParsed": self.session.blocks_parsed,
                "reviewMode": format!("{:?}", self.session.review_mode),
                "reviewMarkup": self.session.review_markup,
                "reviewComments": self.session.review_comments,
                "layoutReady": self.session.layout_ready,
                "layoutComplete": self.session.layout_complete(),
                "pages": self.session.result.pages,
                "approximations": self.session.result.approximations,
            },
            "state": {
                "active": self.active, "zoom": self.zoom,
                "viewport": [self.viewport_w, self.viewport_h],
                "fit": format!("{:?}", self.fit),
                "pendingBody": self.pending_body_complete,
                "typing": self.typing.is_some(),
                "clip": self.text_clip, "author": self.review_author,
                "painted": self.painted.is_some(), "resync": self.pending_resync,
                "anchor": self.key_anchor,
            },
        })
    }

    /// Run deferred `ensure_body_complete` once after first paint.
    pub fn flush_pending_body(&mut self, bytes: &[u8]) -> Result<bool, String> {
        if !self.pending_body_complete {
            return Ok(false);
        }
        self.pending_body_complete = false;
        self.session.ensure_body_complete(bytes)
    }

    /// True when the print session already holds the full body (soft-share `ensure_edit`).
    pub(crate) fn viewer_model_complete(&self) -> bool {
        !self.pending_body_complete && !self.session.body_truncated
    }

    pub fn page_count(&self) -> usize {
        self.session.result.pages.len()
    }

    /// True when layout and chart canvas measures (if any) are ready to paint.
    pub fn paint_ready(&self) -> bool {
        self.session.layout_ready && self.session.charts_measured()
    }

    fn paint_key(&self) -> PaintKey {
        PaintKey {
            zoom_bits: self.zoom.to_bits(),
            active: self.active,
            epoch: self.session.epoch,
            review_mode: self.session.review_mode,
            review_markup: self.session.review_markup,
            review_comments: self.session.review_comments,
            marks: self.session.marks(),
        }
    }

    /// True while laid-out pages remain that the DOM has not been given.
    pub(crate) fn paint_pending(&self) -> bool {
        self.painted.is_none_or(|p| {
            p.key != self.paint_key()
                || p.pages < self.page_count()
                || !self.session.changed_pages().is_empty()
                || self.session.chrome_stale()
                || (p.pages > self.page_count() && self.session.layout_complete())
                || (p.pages == self.page_count()
                    && self.session.layout_complete()
                    && p.labeled_total != Some(self.page_count()))
        })
    }

    /// True when the DOM holds every page of the current layout.
    pub(crate) fn paint_caught_up(&self) -> bool {
        !self.paint_pending()
    }

    /// Nothing to paint this frame. A page-by-page viewer is done once the DOM holds every laid-out page; it
    /// never shrinks the DOM below what is already painted either (the full-body relayout rebuilds from
    /// page 1 and must not blank pages on screen). A document that has to repaint whole (see
    /// `pages_paint_independently`) waits for a quarter more pages while the layout is still growing.
    pub(crate) fn skip_paint(&self) -> bool {
        let n = self.page_count();
        let Some(prev) = self.painted else {
            // A refresh dropped the stamp while its relayout is still short of the pages on screen:
            // painting now would shrink the stack.
            return self.painted_floor > n && !self.session.layout_complete();
        };
        if self.session.pages_paint_independently() {
            if n < prev.pages && prev.key.epoch != self.session.epoch {
                return true;
            }
            return !self.paint_pending() && n == prev.pages;
        }
        if self.edit.is_some() || self.session.layout_complete() {
            return false;
        }
        if n < prev.pages {
            return true;
        }
        prev.key == self.paint_key()
            && n < prev.pages + (prev.pages / 4).max(PAINT_GROWTH_MIN_PAGES)
    }

    pub fn set_active_page(&mut self, index: usize) -> Result<(), String> {
        let n = self.page_count();
        if n == 0 {
            self.active = 0;
            return Ok(());
        }
        if index >= n {
            return Err(format!("page index {index} out of range"));
        }
        self.active = index;
        Ok(())
    }

    pub fn set_zoom(&mut self, zoom_pct: f64) {
        self.zoom = (zoom_pct / 100.0).clamp(0.1, 4.0);
    }

    /// Zoom percent that fits `mode` into the viewport minus `FIT_MARGIN_PX` per side.
    /// Width fits the widest page (no page overflows horizontally); Page fits the
    /// active page entirely. Errors until the host has reported a viewport size.
    pub fn fit_zoom_pct(&self, mode: ZoomFit) -> Result<f64, String> {
        if self.viewport_w <= 0.0 || self.viewport_h <= 0.0 {
            return Err("viewport size unknown: no resize event received yet".into());
        }
        let pages = &self.session.result.pages;
        let avail_w = (self.viewport_w - 2.0 * FIT_MARGIN_PX).max(1.0);
        let avail_h = (self.viewport_h - 2.0 * FIT_MARGIN_PX).max(1.0);
        let ratio = match mode {
            ZoomFit::Width => {
                let widest = pages.iter().map(|p| p.width_px).fold(0.0, f64::max);
                if widest <= 0.0 {
                    return Err("document has no laid-out pages".into());
                }
                avail_w / widest
            }
            ZoomFit::Page => {
                let page = pages
                    .get(self.active)
                    .filter(|p| p.width_px > 0.0 && p.height_px > 0.0)
                    .ok_or_else(|| "document has no laid-out pages".to_string())?;
                (avail_w / page.width_px).min(avail_h / page.height_px)
            }
        };
        Ok((ratio * 100.0).clamp(10.0, 400.0))
    }

    /// Paint the next slice of pages. Returns true when the commands append to the page stack already
    /// in the DOM (the loader keeps its nodes) and false when they replace it.
    pub fn paint(
        &mut self,
        strings: &mut StringTable,
        commands: &mut nitro_xml_render::CommandBuffer,
    ) -> bool {
        let key = self.paint_key();
        let total = self.page_count();
        let independent = self.session.pages_paint_independently();
        if let Some(prev) = self
            .painted
            .filter(|p| independent && p.key == key && self.painted_spans.len() == p.pages)
        {
            // An edit re-laid some pages out: they are repainted in place, and pages the document no
            // longer has are dropped once the layout is complete.
            let mut changed = self.session.take_changed_pages();
            changed.sort_unstable();
            changed.dedup();
            let replace: Vec<(usize, PaintedPage)> = changed
                .into_iter()
                .filter(|&i| i < prev.pages.min(total))
                .map(|i| (i, self.painted_spans[i]))
                .collect();
            let drop_from = if prev.pages > total && self.session.layout_complete() {
                total
            } else {
                prev.pages
            };
            let remove: Vec<PaintedPage> = self.painted_spans[drop_from..].to_vec();
            for (i, _) in &replace {
                self.session.chrome_painted(*i..*i + 1);
            }
            let chrome: Vec<(usize, PaintedPage)> = self
                .session
                .take_stale_chrome(drop_from, CHROME_PER_FRAME)
                .into_iter()
                .map(|i| (i, self.painted_spans[i]))
                .collect();
            if !replace.is_empty() || !remove.is_empty() || !chrome.is_empty() {
                let (stack, spans) = self.session.paint_page_edits(
                    commands,
                    strings,
                    self.zoom,
                    Some(self.active),
                    print_now(),
                    prev.stack,
                    PageEdits {
                        replace: &replace,
                        remove: &remove,
                        chrome: &chrome,
                        relabel: &[],
                    },
                );
                for ((i, _), span) in replace.iter().chain(&chrome).zip(spans) {
                    self.painted_spans[*i] = span;
                }
                self.painted_spans.truncate(drop_from);
                self.painted = Some(PaintStamp {
                    key,
                    pages: drop_from,
                    stack,
                    labeled_total: prev.labeled_total,
                });
            }
        }
        let append = self
            .painted
            .filter(|p| independent && p.key == key && p.pages <= total);
        let (from, to, stack) = match append {
            Some(p) => (
                p.pages,
                total.min(p.pages + PAINT_PAGES_PER_FRAME),
                Some(p.stack),
            ),
            None if independent => {
                // A repaint never leaves fewer pages on screen than before (zoom on a loaded document).
                let keep = self.painted_pages();
                (0, total.min(keep.max(PAINT_PAGES_PER_FRAME)), None)
            }
            None => (0, total, None),
        };
        if append.is_none() {
            self.session.take_changed_pages();
            self.painted_spans.clear();
        }
        let (stack, spans) = self.session.paint_pages(
            commands,
            strings,
            self.zoom,
            Some(self.active),
            print_now(),
            PagePaint {
                from,
                to,
                append: stack,
            },
        );
        self.painted_spans.extend(spans);
        self.session.chrome_painted(from..to);
        // Pages painted now read the current total; the ones painted before read the total of their frame.
        let labeled_total = match append {
            Some(p) => p.labeled_total.filter(|t| *t == total),
            None => Some(total),
        };
        self.painted = Some(PaintStamp {
            key,
            pages: to,
            stack,
            labeled_total,
        });
        self.painted_floor = 0;
        self.relabel_pages(key, total, strings, commands);
        // A whole repaint is one even after pages were edited in place: it starts the commands over.
        append.is_some()
    }

    /// Once the layout is whole and every page is in the DOM, tell the pages painted under an older page
    /// total (an edit added or removed a page, or the document grew while it loaded) the final one: one
    /// attribute per page, not a repaint.
    fn relabel_pages(
        &mut self,
        key: PaintKey,
        total: usize,
        strings: &mut StringTable,
        commands: &mut nitro_xml_render::CommandBuffer,
    ) {
        let Some(prev) = self.painted else {
            return;
        };
        if !self.session.layout_complete()
            || prev.pages != total
            || self.painted_spans.len() != total
            || prev.labeled_total == Some(total)
        {
            return;
        }
        let relabel: Vec<(usize, PaintedPage)> =
            self.painted_spans.iter().copied().enumerate().collect();
        let (stack, _) = self.session.paint_page_edits(
            commands,
            strings,
            self.zoom,
            Some(self.active),
            print_now(),
            prev.stack,
            PageEdits {
                replace: &[],
                remove: &[],
                chrome: &[],
                relabel: &relabel,
            },
        );
        if self.session.totals_in_chrome() {
            // "Page 3 of 12": painted while there were 11.
            self.session.mark_chrome_stale();
        }
        self.painted = Some(PaintStamp {
            key,
            pages: total,
            stack,
            labeled_total: Some(total),
        });
    }

    pub fn process_events(&mut self, events: &[Event], strings: &StringTable) {
        let n = self.page_count();
        for ev in events {
            if let Event::Resize { width, height, .. } = ev {
                self.viewport_w = f64::from(*width);
                self.viewport_h = f64::from(*height);
            }
            if let Event::Keyboard { type_, key_id, .. } = ev {
                if *type_ != 0 || n == 0 {
                    continue;
                }
                let key = strings.resolve(*key_id).unwrap_or("");
                if key == "ArrowRight" || key == "PageDown" {
                    let next = self.active + 1;
                    if next < n {
                        self.active = next;
                    }
                } else if (key == "ArrowLeft" || key == "PageUp") && self.active > 0 {
                    self.active -= 1;
                }
            }
        }
    }

    pub fn page_tabs(&self) -> Vec<(u32, String)> {
        let n = self.page_count().max(1);
        (0..n)
            .map(|i| (i as u32, format!("Page {}", i + 1)))
            .collect()
    }

    /// Body find over paragraph plain text, including table cells.
    /// Page index comes from the print layout when a block has been placed.
    pub(crate) fn search_body(
        &self,
        query: &str,
        case_sensitive: bool,
        match_entire: bool,
    ) -> Vec<FindMatch> {
        let paras = body_paragraphs(&self.session.model.blocks);
        let pages = block_page_map(&self.session.result);
        let mut matches = Vec::new();
        for para in &paras {
            let sheet = pages.get(&para.block_id).copied().unwrap_or(0);
            push_text_hits(
                &mut matches,
                sheet,
                para.ordinal,
                &para.text,
                query,
                case_sensitive,
                match_entire,
            );
        }
        matches
    }

    /// Plain text for interactive copy: the selected paragraph only.
    /// No selection → empty (DOM text selection is the host's job; shell dump
    /// uses [`Self::body_plain`] so Ctrl+C without a block id does not dump the page).
    pub(crate) fn copy_plain(&self, selection_id: &str) -> String {
        let paras = body_paragraphs(&self.session.model.blocks);
        if selection_id.is_empty() || selection_id == "A1" {
            return String::new();
        }
        paras
            .iter()
            .find(|p| p.block_id == selection_id)
            .map(|p| p.text.clone())
            .unwrap_or_default()
    }

    /// Whole-body plain text for the #29 shell differential (`copySample`).
    pub(crate) fn body_plain(&self) -> String {
        body_paragraphs(&self.session.model.blocks)
            .iter()
            .map(|p| p.text.as_str())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(crate) fn has_block_id(&self, id: &str) -> bool {
        body_paragraphs(&self.session.model.blocks)
            .iter()
            .any(|p| p.block_id == id)
    }

    /// Host selection run lengths for paragraph `bid` (#561): `{ "runs": [len0, ...] }`
    /// or `{}` when `bid` is not found. Read-only; never mutates document or dirty state.
    pub(crate) fn host_paragraph_runs(&self, bid: &str) -> Value {
        if let Some(story) = self.story_ref().filter(|_| self.in_story(bid)) {
            return story.host_paragraph_runs(bid);
        }
        if let Some(edit) = self.edit.as_ref() {
            if let Some(bi) = self.block_index_from_view(bid) {
                if let Some(block) = edit.session.host.block_at(bi) {
                    return serde_json::json!({ "runs": paragraph_run_lens(block) });
                }
            }
        }
        let block = find_paragraph_by_id(&self.session.model.blocks, bid).or_else(|| {
            self.edit
                .as_ref()
                .and_then(|e| find_paragraph_by_id(&e.session.host.blocks, bid))
        });
        let Some(block) = block else {
            return serde_json::json!({});
        };
        serde_json::json!({ "runs": paragraph_run_lens(block) })
    }

    /// `w:lang` of the first run of paragraph `bid` that sets one (spelling proofing language, #685).
    pub(crate) fn paragraph_language(&self, bid: &str) -> Option<String> {
        let block = find_paragraph_by_id(&self.session.model.blocks, bid).or_else(|| {
            self.edit
                .as_ref()
                .and_then(|e| find_paragraph_by_id(&e.session.host.blocks, bid))
        })?;
        block
            .get("runs")?
            .as_array()?
            .iter()
            .find_map(|r| r.get("language").and_then(|l| l.as_str()))
            .map(str::to_string)
    }

    pub(crate) fn hyperlink_block_at(&self, block: &str, run: u32) -> Option<DocxHyperlinkHit> {
        let paras = body_paragraphs(&self.session.model.blocks);
        let row = paras.iter().find(|p| p.block_id == block)?.ordinal;
        self.hyperlink_at(row, run)
    }

    /// Safe-href / bookmark target at paragraph ordinal `row`, run `col`.
    pub(crate) fn hyperlink_at(&self, row: u32, col: u32) -> Option<DocxHyperlinkHit> {
        let paras = body_paragraphs(&self.session.model.blocks);
        let para = paras.iter().find(|p| p.ordinal == row)?;
        let link = para.links.iter().find(|l| l.run == col)?;
        let pending = pending_from_link(link)?;
        let page = if let Some(anchor) = link.anchor.as_deref() {
            bookmark_page(&paras, &block_page_map(&self.session.result), anchor)
        } else {
            None
        };
        let block_id = if pending.location.is_some() {
            paras
                .iter()
                .find(|p| {
                    p.bookmarks
                        .iter()
                        .any(|b| Some(b.as_str()) == pending.location.as_deref())
                })
                .map(|p| p.block_id.clone())
        } else {
            None
        };
        Some(DocxHyperlinkHit {
            pending,
            page,
            block_id,
        })
    }

    /// Heading list for the Navigation pane (#607). Returns paragraphs with style Title/Heading1-3.
    /// Reads the live editor blocks when editing (so typing, style changes and undo show up),
    /// otherwise the viewer model, which the caller must have completed past the first page.
    pub(crate) fn nav_headings_json(&self) -> serde_json::Value {
        let mut out = Vec::new();
        match &self.edit {
            Some(edit) => nav_walk_blocks(&edit.session.host.blocks, &mut out),
            None => nav_walk_blocks(&self.session.model.blocks, &mut out),
        }
        serde_json::json!(out)
    }

    /// Styles gallery list (#928): the document's quick paragraph styles from the catalog
    /// parsed with styles.xml, read against the paragraphs in use. `None` when there is no catalog.
    pub(crate) fn quick_styles_json(
        &self,
        bytes: &[u8],
    ) -> Result<Option<Vec<serde_json::Value>>, String> {
        let (catalog, blocks) = match &self.edit {
            Some(edit) => (
                edit.session.host.paragraph_styles.as_ref(),
                edit.session.host.blocks.as_slice(),
            ),
            None => (
                self.session.model.paragraph_styles.as_ref(),
                self.session.model.blocks.as_slice(),
            ),
        };
        if catalog.is_none() {
            return Ok(None);
        }
        // The quick-style metadata is read from the package, not the shared paragraph catalog.
        let quick = nitro_xml_docx::quick_style_catalog_from_package(bytes)?;
        let used = nitro_xml_docx::used_paragraph_style_ids(blocks);
        Ok(Some(nitro_xml_docx::quick_paragraph_styles(&quick, &used)))
    }

    pub(crate) fn hyperlinks_json(&self) -> Vec<serde_json::Value> {
        let paras = body_paragraphs(&self.session.model.blocks);
        let mut out = Vec::new();
        for para in &paras {
            for link in &para.links {
                let Some(pending) = pending_from_link(link) else {
                    continue;
                };
                let mut m = serde_json::Map::new();
                m.insert("row".into(), serde_json::json!(para.ordinal));
                m.insert("run".into(), serde_json::json!(link.run));
                m.insert("open".into(), serde_json::json!(pending.open));
                if let Some(t) = &pending.target {
                    m.insert("target".into(), serde_json::Value::String(t.clone()));
                }
                if let Some(l) = &pending.location {
                    m.insert("location".into(), serde_json::Value::String(l.clone()));
                }
                if let Some(tip) = &pending.tooltip {
                    m.insert("tooltip".into(), serde_json::Value::String(tip.clone()));
                }
                out.push(serde_json::Value::Object(m));
            }
        }
        out
    }
}

pub(crate) struct DocxHyperlinkHit {
    pub pending: PendingHyperlink,
    pub page: Option<u32>,
    pub block_id: Option<String>,
}

struct ParaRec {
    ordinal: u32,
    block_id: String,
    text: String,
    bookmarks: Vec<String>,
    links: Vec<RunLink>,
}

struct RunLink {
    run: u32,
    href: Option<String>,
    anchor: Option<String>,
    tooltip: Option<String>,
}

fn body_paragraphs(blocks: &[Value]) -> Vec<ParaRec> {
    let mut out = Vec::new();
    walk_blocks(blocks, &mut out);
    out
}

fn walk_blocks(blocks: &[Value], out: &mut Vec<ParaRec>) {
    for block in blocks {
        let ty = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if ty == "paragraph" {
            let ordinal = out.len() as u32;
            out.push(ParaRec {
                ordinal,
                block_id: block
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_owned(),
                text: paragraph_plain(block),
                bookmarks: string_list(block.get("bookmarks")),
                links: run_links(block),
            });
        } else if ty == "table" {
            let Some(rows) = block.get("rows").and_then(|v| v.as_array()) else {
                continue;
            };
            for row in rows {
                let Some(cells) = row.as_array() else {
                    continue;
                };
                for cell in cells {
                    if let Some(paras) = cell.get("paragraphs").and_then(|v| v.as_array()) {
                        walk_blocks(paras, out);
                    }
                    if let Some(nested) = cell.get("nestedTables").and_then(|v| v.as_array()) {
                        walk_blocks(nested, out);
                    }
                }
            }
        }
    }
}

pub(crate) fn nav_heading_level(style: &str) -> Option<i64> {
    match style {
        "Title" => Some(0),
        "Heading1" | "Heading 1" | "heading 1" | "heading1" => Some(1),
        "Heading2" | "Heading 2" | "heading 2" | "heading2" => Some(2),
        "Heading3" | "Heading 3" | "heading 3" | "heading3" => Some(3),
        _ => None,
    }
}

fn nav_walk_blocks(blocks: &[Value], out: &mut Vec<serde_json::Value>) {
    for block in blocks {
        let ty = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if ty == "paragraph" {
            let style = block.get("style").and_then(|v| v.as_str()).unwrap_or("");
            let Some(level) = nav_heading_level(style) else {
                continue;
            };
            let id = block
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_owned();
            let text = paragraph_plain(block);
            out.push(serde_json::json!({ "id": id, "level": level, "text": text }));
        } else if ty == "table" {
            if let Some(rows) = block.get("rows").and_then(|v| v.as_array()) {
                for row in rows {
                    if let Some(cells) = row.as_array() {
                        for cell in cells {
                            if let Some(paras) = cell.get("paragraphs").and_then(|v| v.as_array()) {
                                nav_walk_blocks(paras, out);
                            }
                        }
                    }
                }
            }
        }
    }
}

pub(crate) fn paragraph_run_lens(block: &Value) -> Vec<usize> {
    block
        .get("runs")
        .and_then(|r| r.as_array())
        .map(|rs| {
            rs.iter()
                .map(|r| {
                    r.get("text")
                        .and_then(|t| t.as_str())
                        .unwrap_or("")
                        .chars()
                        .count()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn find_paragraph_by_id<'a>(blocks: &'a [Value], bid: &str) -> Option<&'a Value> {
    for block in blocks {
        let ty = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if ty == "paragraph" {
            if block.get("id").and_then(|v| v.as_str()) == Some(bid) {
                return Some(block);
            }
        } else if ty == "table" {
            let Some(rows) = block.get("rows").and_then(|v| v.as_array()) else {
                continue;
            };
            for row in rows {
                let Some(cells) = row.as_array() else {
                    continue;
                };
                for cell in cells {
                    if let Some(paras) = cell.get("paragraphs").and_then(|v| v.as_array()) {
                        if let Some(found) = find_paragraph_by_id(paras, bid) {
                            return Some(found);
                        }
                    }
                    if let Some(nested) = cell.get("nestedTables").and_then(|v| v.as_array()) {
                        if let Some(found) = find_paragraph_by_id(nested, bid) {
                            return Some(found);
                        }
                    }
                }
            }
        }
    }
    None
}

pub(crate) fn paragraph_plain(block: &Value) -> String {
    block
        .get("runs")
        .and_then(|r| r.as_array())
        .map(|rs| {
            rs.iter()
                .map(|r| r.get("text").and_then(|t| t.as_str()).unwrap_or(""))
                .collect::<String>()
        })
        .unwrap_or_default()
}

fn string_list(v: Option<&Value>) -> Vec<String> {
    v.and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn run_links(block: &Value) -> Vec<RunLink> {
    let Some(runs) = block.get("runs").and_then(|r| r.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (i, run) in runs.iter().enumerate() {
        let Some(link) = run.get("link") else {
            continue;
        };
        out.push(RunLink {
            run: i as u32,
            href: nonempty_str(link.get("href")),
            anchor: nonempty_str(link.get("anchor")),
            tooltip: nonempty_str(link.get("tooltip")),
        });
    }
    out
}

fn nonempty_str(v: Option<&Value>) -> Option<String> {
    v.and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn pending_from_link(link: &RunLink) -> Option<PendingHyperlink> {
    let anchor = link.anchor.clone().filter(|s| !s.is_empty());
    let href = link.href.clone().filter(|s| !s.is_empty());
    let allowed = anchor.is_some() || hyperlink_policy(href.as_deref()).store;
    if !allowed {
        return None;
    }
    let open = anchor.is_some() || hyperlink_policy(href.as_deref()).open;
    Some(PendingHyperlink {
        target: if anchor.is_some() { None } else { href },
        location: anchor,
        open,
        tooltip: link.tooltip.clone(),
    })
}

fn bookmark_page(paras: &[ParaRec], pages: &BTreeMap<String, u32>, anchor: &str) -> Option<u32> {
    let para = paras
        .iter()
        .find(|p| p.bookmarks.iter().any(|b| b == anchor))?;
    pages.get(&para.block_id).copied()
}

fn block_page_map(result: &nitro_xml_docx::LayoutResult) -> BTreeMap<String, u32> {
    let Ok(value) = serde_json::to_value(result) else {
        return BTreeMap::new();
    };
    let mut map = BTreeMap::new();
    let Some(pages) = value.get("pages").and_then(|v| v.as_array()) else {
        return map;
    };
    for page in pages {
        let index = page.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let Some(columns) = page.get("columns").and_then(|v| v.as_array()) else {
            continue;
        };
        for column in columns {
            let Some(blocks) = column.get("blocks").and_then(|v| v.as_array()) else {
                continue;
            };
            for block in blocks {
                collect_block_ids(block, index, &mut map);
            }
        }
    }
    map
}

fn collect_block_ids(block: &Value, page: u32, map: &mut BTreeMap<String, u32>) {
    if let Some(id) = block.get("blockId").and_then(|v| v.as_str()) {
        map.entry(id.to_owned()).or_insert(page);
    }
    if let Some(rows) = block.get("rows").and_then(|v| v.as_array()) {
        for row in rows {
            let Some(cells) = row.get("cells").and_then(|v| v.as_array()) else {
                continue;
            };
            for cell in cells {
                let Some(paras) = cell.as_array() else {
                    continue;
                };
                for para in paras {
                    collect_block_ids(para, page, map);
                }
            }
        }
    }
}

pub fn is_docx_extension(name: &str) -> bool {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "docx" | "docm" | "dotx" | "dotm")
}

fn print_now() -> PrintNow {
    #[cfg(target_arch = "wasm32")]
    {
        let d = js_sys::Date::new_0();
        return PrintNow {
            year: d.get_full_year() as i32,
            month: d.get_month() as u32 + 1,
            day: d.get_date() as u32,
            hour: d.get_hours() as u32,
            minute: d.get_minutes() as u32,
        };
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        PrintNow::default()
    }
}

pub(crate) fn process_frame(handle: &mut crate::handle::Handle) {
    let events: Vec<Event> = handle.events.pending_snapshot();
    if let Some(ref mut docx) = handle.docx {
        docx.process_events(&events, &handle.strings);
        if let Some(mode) = docx.fit {
            // A resize (or first viewport report) re-fits; no viewport yet keeps the old zoom.
            if let Ok(pct) = docx.fit_zoom_pct(mode) {
                handle.shell.set_zoom_exact(pct);
            }
        }
        docx.set_zoom(handle.shell.zoom_pct);
    }
    handle.events.drain();

    let was_ready = handle
        .docx
        .as_ref()
        .map(|d| d.paint_ready())
        .unwrap_or(false);
    let prev_page_count = handle.docx.as_ref().map(|d| d.page_count()).unwrap_or(0);

    // After first paint is ready, finish the truncated body (SeekTail analogue).
    let mut body_just_completed = false;
    if was_ready {
        let bytes = std::sync::Arc::clone(&handle.bytes);
        if let Some(ref mut docx) = handle.docx {
            body_just_completed = docx.flush_pending_body(bytes.as_ref()).unwrap_or(false);
            docx.pending_resync |= body_just_completed;
        }
    }

    let layout_ready = if let Some(ref mut docx) = handle.docx {
        docx.session.now = print_now();
        docx.session
            .tick_measure(&mut handle.measures, &mut handle.strings)
    } else {
        false
    };

    // A view that has to change again is painted by the pass that lays it out.
    if handle.docx.as_mut().is_some_and(|d| d.settle_toc()) && handle.refresh_office_view().is_err()
    {
        // The table is in the document; the view keeps the numbers it had until the next edit.
        handle.shell.dirty_ui = true;
    }

    let paint_ready = handle
        .docx
        .as_ref()
        .map(|d| d.paint_ready())
        .unwrap_or(false);

    if !layout_ready || !paint_ready {
        // What an earlier pass left pending still goes to the page: `painted` counts on it.
        return;
    }

    // Nothing new to paint: commands an earlier pass left pending stay for the next take.
    if handle.docx.as_ref().is_some_and(|d| d.skip_paint()) {
        return;
    }

    let mut new_warnings: Vec<String> = Vec::new();
    let mut tabs: Option<(Vec<(u32, String)>, u32)> = None;
    if let Some(ref mut docx) = handle.docx {
        let page_count = docx.page_count();
        if !was_ready || page_count != prev_page_count || handle.shell.tabs.len() != page_count {
            tabs = Some((docx.page_tabs(), docx.active as u32));
        }
        if !was_ready || body_just_completed {
            for w in &docx.session.warnings {
                new_warnings.push(w.clone());
            }
        }
        let pending = !handle.commands.is_empty();
        let appended = docx.paint(&mut handle.strings, &mut handle.commands);
        // Appended to commands still pending: the frame is as much an append as the pending part was.
        handle.frame_append = if pending && appended {
            handle.frame_append
        } else {
            appended
        };
    }
    if let Some((tabs, idx)) = tabs {
        handle.shell.set_tabs(tabs, idx);
        handle.shell.dirty_ui = true;
    }
    let resync = handle
        .docx
        .as_mut()
        .is_some_and(|d| std::mem::take(&mut d.pending_resync));
    if resync {
        // Truncated open ingested a prefix of warnings; replace with the full set.
        handle.resync_docx_shell_diagnostics();
    } else {
        for w in new_warnings {
            if handle.shell.diagnostics.has_message(&w) {
                continue;
            }
            let code = crate::shell::open_diagnostic_code(&w, "docx_warning");
            handle.shell.diagnostics.ingest_warning(code, &w, None);
            handle.push_warning(code.into(), w, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catches_docx_find_table_cells_and_script_hrefs() {
        // Catches: docx shell find skipping table-cell text, and javascript: hrefs stored as openable.
        let blocks = vec![
            json!({
                "type": "paragraph",
                "id": "p0",
                "runs": [
                    {"text": "See "},
                    {"text": "docs", "link": {"href": "javascript:alert(1)"}},
                    {"text": " and "},
                    {"text": "ok", "link": {"href": "https://example.com/a", "tooltip": "Ex"}}
                ]
            }),
            json!({
                "type": "table",
                "id": "t0",
                "rows": [[{
                    "paragraphs": [{
                        "type": "paragraph",
                        "id": "p1",
                        "bookmarks": ["_Intro"],
                        "runs": [
                            {"text": "cell alpha", "link": {"anchor": "_Intro"}}
                        ]
                    }]
                }]]
            }),
        ];
        let paras = body_paragraphs(&blocks);
        assert_eq!(paras.len(), 2);
        assert_eq!(paras[1].text, "cell alpha");
        let mut hits = Vec::new();
        push_text_hits(
            &mut hits,
            0,
            paras[1].ordinal,
            &paras[1].text,
            "alpha",
            false,
            false,
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].text, "alpha");
        let stored: Vec<_> = paras
            .iter()
            .flat_map(|p| p.links.iter().filter_map(pending_from_link))
            .collect();
        assert!(stored
            .iter()
            .all(|l| l.target.as_deref() != Some("javascript:alert(1)")));
        assert!(stored
            .iter()
            .any(|l| l.target.as_deref() == Some("https://example.com/a") && l.open));
        assert!(stored
            .iter()
            .any(|l| l.location.as_deref() == Some("_Intro") && l.target.is_none()));
    }
}
