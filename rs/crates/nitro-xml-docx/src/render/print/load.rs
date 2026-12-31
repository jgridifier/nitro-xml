// SPDX-License-Identifier: MIT
//! Open a package and the inputs Print Layout needs for one viewer session.

use std::collections::{HashMap, HashSet};

use nitro_xml_opc::chart::{parse_chart_space_xml, ChartSpaceParseResult};
use nitro_xml_opc::xml::parse_xml_str;
use nitro_xml_render::{CommandBuffer, MeasureBatch};
use serde_json::Value;

mod chrome;
mod incremental;

use super::chart_cache::chart_measure_specs;
use super::dom::StringIntern;
use super::line_numbers::{
    line_numbering_from_section, suppressed_line_number_ids, PrintLineNumbering,
};
use super::marks::MarksPaint;
use super::options::{PrintLayoutOptions, PrintNow};
use super::page_borders::{page_borders_from_section, PageBorders};
use super::pages::{
    paint_print_layout, paint_print_page_edits, paint_print_pages_spans, PageEdits, PagePaint,
    PageStack, PaintedPage,
};
use crate::body::{
    read_package_first_view, read_package_with_opts, BodyParseStats, BodyViewOpts, DocumentModel,
    LoadedDocument,
};
use crate::layout::{
    measure_font_css, prepare_layout_document_input_with_context, CachedMeasurer,
    LayoutDocumentInput, LayoutResult, LayoutReviewOptions, LayoutSession, MeasureCache,
    MeasureSample, PendingKind, PendingMeasure,
};
use crate::review_formatting_display::ReviewDisplayMode;

/// Top-level body blocks a viewer first view parses when the document has no hard page
/// break to stop at. Roughly the first few pages of a flowing document (about 16 blocks a
/// page in the 500-page corpus fixture); the full body is parsed right after first paint.
pub const FIRST_VIEW_BLOCK_CAP: usize = 96;

/// Pages laid out per `tick_measure` call once page 1 is paintable (background layout).
const BACKGROUND_PAGE_SLICE: usize = 32;
/// Distinct unmeasured probes collected over a background pass before the pass is cut short and
/// the batch is sent to the host (bounds the message; the next pass resumes with a warm cache).
const DISCOVERY_FLUSH: usize = 20_000;

/// MeasureBatch sizePx sentinels (loader `fillMeasureWidths`; createCanvasMeasurer).
const SIZE_LINE_HEIGHT: f32 = -1.0;
const SIZE_ASCENT: f32 = -2.0;

pub use incremental::{Relayout, RelayoutStats};

pub struct PrintSession {
    pub model: DocumentModel,
    pub result: LayoutResult,
    pub picture_urls: HashMap<String, String>,
    pub chart_spaces: HashMap<String, ChartSpaceParseResult>,
    pub chart_color_palettes: HashMap<String, i32>,
    pub line_numbers: Vec<Option<PrintLineNumbering>>,
    pub page_borders: Vec<Option<PageBorders>>,
    pub suppressed: HashSet<String>,
    pub warnings: Vec<String>,
    /// True when [`Self::open_first_view`] stopped before the end of `w:body`.
    pub body_truncated: bool,
    /// Truncation came from the block cap: the last laid-out page may end mid-flow, so
    /// it is withheld from paint until the full body lands (see `tick_measure`).
    truncated_by_block_cap: bool,
    /// Top-level body blocks parsed on the last open / ensure.
    pub blocks_parsed: usize,
    measure_cache: MeasureCache,
    measure_pending: Vec<PendingMeasure>,
    /// Background pass: probes the cache missed so far in this pass (deduped by `discovered_keys`).
    /// The pass keeps going on stand-in widths to find every probe it needs, then asks the host for
    /// all of them at once instead of restarting layout from page 1 for each batch.
    discovered: Vec<PendingMeasure>,
    discovered_keys: HashSet<(&'static str, String)>,
    layout_input: Option<LayoutDocumentInput>,
    /// Review display (All / Simple / Final / Original Markup); `All` paints redlines (#628).
    pub review_mode: ReviewDisplayMode,
    /// Paint redlines in All mode. Off until the host asks (`review.view-*`), so default and
    /// parity renders match upstream.
    pub review_markup: bool,
    /// Show the formatting marks: spaces, tabs, breaks and paragraph ends, and hidden text.
    pub(super) marks: bool,
    /// Highlight commented ranges (the comments pane turns it on).
    pub review_comments: bool,
    layout_session: Option<LayoutSession>,
    pub layout_ready: bool,
    layout_complete: bool,
    chart_svg_cache: HashMap<String, String>,
    charts_measured: bool,
    /// Bumps whenever laid-out pages may differ from an earlier layout of the same prefix (the full body
    /// replacing a first-view prefix), so a host that painted pages from an older epoch repaints them.
    pub epoch: u32,
    /// Whether a header or footer shows a total (`NUMPAGES` / `SECTIONPAGES`), which a later page changes.
    totals_in_chrome: std::cell::OnceCell<bool>,
    /// Headers and footers: their layouts, and what waits to be painted again.
    chrome: chrome::ChromeState,
    /// The clock the date and time fields of a header show.
    pub now: PrintNow,
    /// Some paragraph carries anchored floats: finishing the layout positions them and may re-flow pages
    /// already shown, so such a document repaints whole instead of appending pages.
    has_floats: bool,
    /// Edit-time re-layout bookkeeping (see [`incremental`]).
    incr: incremental::Incremental,
}

impl PrintSession {
    /// Full-body open (oracle / bench / ensure path).
    /// Callers may free or reuse `bytes` after this returns — the session does
    /// not retain the zip buffer (avoids a leaked second package copy).
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        let (loaded, stats) =
            read_package_with_opts(bytes, BodyViewOpts::default()).map_err(|e| e.to_string())?;
        Self::from_loaded(loaded, stats)
    }

    /// Parse only enough body blocks for the first N hard page breaks (viewer TTFV).
    /// Same ownership contract as [`Self::open`]: no retained zip buffer.
    pub fn open_first_view(
        bytes: &[u8],
        max_hard_page_breaks: usize,
        max_blocks: Option<usize>,
    ) -> Result<Self, String> {
        let (loaded, stats) = read_package_first_view(bytes, max_hard_page_breaks, max_blocks)
            .map_err(|e| e.to_string())?;
        Self::from_loaded(loaded, stats)
    }

    /// Replace a truncated model with a full `read_package` (deferred SeekTail analogue).
    pub fn ensure_body_complete(&mut self, bytes: &[u8]) -> Result<bool, String> {
        if !self.body_truncated {
            return Ok(false);
        }
        let mut full = Self::open(bytes)?;
        full.review_mode = self.review_mode;
        full.review_markup = self.review_markup;
        full.set_marks(self.marks);
        full.review_comments = self.review_comments;
        full.now = self.now;
        if self.model.paragraph_spacing == crate::layout::SpacingRule::Reference {
            full.space_as_reference();
        }
        // Widths are keyed by font and text, not by body: the first view's probes stay valid.
        let cache = std::mem::replace(&mut self.measure_cache, MeasureCache::new());
        let epoch = self.epoch.wrapping_add(1);
        *self = full;
        self.epoch = epoch;
        self.measure_cache = cache;
        Ok(true)
    }

    /// The text-width cache. Widths are keyed by font and text, not by the document, so a session
    /// that replaces another one (an edit's re-layout) starts with the cache of the one it replaces.
    pub fn take_measure_cache(&mut self) -> MeasureCache {
        std::mem::replace(&mut self.measure_cache, MeasureCache::new())
    }

    pub fn set_measure_cache(&mut self, cache: MeasureCache) {
        self.measure_cache = cache;
    }

    /// Replace top-level blocks of a fully parsed model and return the session to the state a fresh
    /// [`Self::open`] of the changed document starts in (nothing laid out), keeping the text-width
    /// cache and the review display. Only for blocks whose replacement changes nothing else the
    /// open derives from the body: pictures, charts, warnings, sections and line-number
    /// suppression (the caller guarantees that, see [`crate::view_refresh`]).
    pub fn replace_paragraph_blocks(&mut self, patches: Vec<(usize, Value)>) -> Result<(), String> {
        if self.body_truncated {
            return Err("cannot patch a truncated body".into());
        }
        if let Some((i, _)) = patches.iter().find(|(i, _)| *i >= self.model.blocks.len()) {
            return Err(format!("block {i} out of range"));
        }
        if !patches.is_empty() {
            // The full-body parse keeps `word/document.xml` text; a patched model no longer matches it.
            self.model.source_document_xml = None;
        }
        for (i, block) in patches {
            self.model.blocks[i] = block;
        }
        self.reset_layout();
        Ok(())
    }

    fn from_loaded(mut loaded: LoadedDocument<'_>, stats: BodyParseStats) -> Result<Self, String> {
        let picture_urls = collect_pictures(&mut loaded);
        let (chart_spaces, chart_color_palettes) = collect_charts(&mut loaded);
        let warnings = loaded.model.warnings.clone();
        let model = loaded.model;
        let blocks_parsed = if stats.blocks_parsed > 0 {
            stats.blocks_parsed
        } else {
            model.blocks.len()
        };
        let sections = model.sections.as_deref().unwrap_or(&[]);
        Ok(Self {
            line_numbers: sections.iter().map(line_numbering_from_section).collect(),
            page_borders: sections.iter().map(page_borders_from_section).collect(),
            suppressed: suppressed_line_number_ids(&model.blocks),
            model,
            result: LayoutResult {
                pages: Vec::new(),
                approximations: Vec::new(),
            },
            picture_urls,
            chart_spaces,
            chart_color_palettes,
            warnings,
            body_truncated: stats.body_truncated,
            truncated_by_block_cap: stats.truncated_by_block_cap,
            blocks_parsed,
            measure_cache: MeasureCache::new(),
            measure_pending: Vec::new(),
            discovered: Vec::new(),
            discovered_keys: HashSet::new(),
            layout_input: None,
            review_mode: ReviewDisplayMode::All,
            review_markup: false,
            marks: false,
            review_comments: false,
            layout_session: None,
            layout_ready: false,
            layout_complete: false,
            chart_svg_cache: HashMap::new(),
            charts_measured: false,
            epoch: 0,
            totals_in_chrome: std::cell::OnceCell::new(),
            chrome: chrome::ChromeState::default(),
            now: PrintNow::default(),
            has_floats: false,
            incr: incremental::Incremental::default(),
        })
    }

    pub fn charts_measured(&self) -> bool {
        self.charts_measured
    }

    pub fn chart_svg_cache_len(&self) -> usize {
        self.chart_svg_cache.len()
    }

    pub fn layout_complete(&self) -> bool {
        self.layout_complete
    }

    /// Drive one CachedMeasurer pass: absorb loader widths/metrics, re-layout, queue misses.
    ///
    /// Widths use `measure_font_css` (bold/italic). Line-height/ascent use sizePx sentinels
    /// `-1`/`-2` so the shared loader `fillMeasureWidths` reads fontBoundingBox like
    /// upstream `createCanvasMeasurer` — no docx-only loader branch.
    pub fn tick_measure<I: StringIntern>(
        &mut self,
        measures: &mut MeasureBatch,
        intern: &mut I,
    ) -> bool {
        if !self.measure_pending.is_empty()
            && measures.awaiting() == 0
            && measures.widths.len() == self.measure_pending.len()
        {
            let mut samples = Vec::with_capacity(self.measure_pending.len());
            for (probe, &width) in self.measure_pending.iter().zip(measures.widths.iter()) {
                samples.push(match probe.kind {
                    PendingKind::Width => MeasureSample {
                        width: Some(width),
                        ..MeasureSample::default()
                    },
                    PendingKind::LineHeight => MeasureSample {
                        line_height: Some(width),
                        ..MeasureSample::default()
                    },
                    PendingKind::Ascent => MeasureSample {
                        ascent: Some(width),
                        ..MeasureSample::default()
                    },
                });
            }
            self.measure_cache.absorb(&self.measure_pending, &samples);
            self.measure_pending.clear();
            measures.widths.clear();
            self.end_layout_pass();
        }

        if measures.awaiting() > 0 || !measures.is_empty() {
            return self.layout_ready;
        }

        let options = LayoutReviewOptions {
            review_display_mode: Some(self.review_mode),
            markup: self.review_markup,
            comments: self.review_comments,
        };
        // How tall the headers are decides where the text of every page starts. Page 1 of a document that is opening asks
        // for the widths of both at once; after that a changed header is measured on its own.
        let chrome_pending = self.prime_chrome(&options);
        if !chrome_pending.is_empty() && !self.result.pages.is_empty() {
            self.end_layout_pass();
            self.queue_pending(&chrome_pending, measures, intern);
            self.measure_pending = chrome_pending;
            return self.layout_ready;
        }
        if self.incr.resume_pending() {
            self.tick_resume(measures, intern);
            if self.layout_complete {
                self.tick_chart_measures(measures);
            }
            return self.layout_ready;
        }
        if self.layout_complete {
            // The layout is final and its input freed; only the chart bookkeeping is left.
            self.tick_chart_measures(measures);
            return self.layout_ready;
        }
        if self.layout_input.is_none() && self.layout_session.is_none() {
            let (input, review_notes, context) =
                prepare_layout_document_input_with_context(&self.model, options.clone());
            self.incr.context = Some(context);
            self.incr.simple_sections = incremental::simple_sections(&input);
            for note in review_notes {
                if !self.warnings.iter().any(|w| w == &note) {
                    self.warnings.push(note);
                }
            }
            self.has_floats = input.sections.iter().any(|section| {
                section.blocks.iter().any(|block| {
                    block
                        .get("floats")
                        .and_then(|f| f.as_array())
                        .is_some_and(|f| !f.is_empty())
                })
            });
            self.layout_input = Some(input);
        }

        if self.layout_session.is_none() {
            let mut input = self.layout_input.take().expect("layout input");
            self.chrome.layouts.apply(&mut input);
            let mut session = LayoutSession::new(input);
            // Page 1 first; once it is paintable the budget alone sets each slice.
            session.set_priority(0, if self.result.pages.is_empty() { 1 } else { 0 });
            session.set_uax9(false);
            session.record_steps();
            self.layout_session = Some(session);
        }

        // Match upstream Print Layout: no UAX #9 reorder on the paint path.
        let first_page_phase = self.result.pages.is_empty();
        let budget = if first_page_phase {
            1
        } else {
            BACKGROUND_PAGE_SLICE
        };
        let measurer = CachedMeasurer::new(&self.measure_cache);
        let status = self
            .layout_session
            .as_mut()
            .expect("layout session")
            .tick(&measurer, budget);
        let mut pending = measurer.take_pending();
        if first_page_phase && !chrome_pending.is_empty() {
            let asked: HashSet<_> = pending.iter().map(|p| (p.kind, p.key.clone())).collect();
            pending.extend(
                chrome_pending
                    .into_iter()
                    .filter(|p| !asked.contains(&(p.kind, p.key.clone()))),
            );
        }
        if !pending.is_empty() {
            if first_page_phase {
                // Page 1 needs these widths to be right: ask now and restart.
                self.end_layout_pass();
                self.queue_pending(&pending, measures, intern);
                self.measure_pending = pending;
                return self.layout_ready;
            }
            self.discover(pending);
            if self.discovered.len() >= DISCOVERY_FLUSH {
                return self.flush_discovered(measures, intern);
            }
        }
        if !self.discovered.is_empty() {
            if let Some(session) = self.layout_session.as_mut() {
                // Past the first miss this pass only collects probes; its pages are never shown.
                session.discard_committed_blocks();
            }
        }

        // Pages committed before this pass's first miss used only measured widths, so they are
        // final; anything laid out after a miss used stand-in widths and is never shown.
        if self.discovered.is_empty() {
            // Without floats the layout is final once committed, so the pages move here instead of being
            // copied (the float pass at the end is the only reader of pages already shown).
            let release = !self.has_floats;
            let (fresh, notes) = self
                .layout_session
                .as_mut()
                .expect("layout session")
                .committed_since(self.result.pages.len(), release);
            self.result.pages.extend(fresh);
            self.merge_notes(&notes);
            if !self.result.pages.is_empty() {
                self.layout_ready = true;
                if !self.charts_measured && chart_measure_specs(&self.result).is_empty() {
                    self.charts_measured = true;
                }
            }
        }

        if status.complete {
            if !self.discovered.is_empty() {
                return self.flush_discovered(measures, intern);
            }
            if let Some(mut session) = self.layout_session.take() {
                self.incr.steps = session.take_steps().unwrap_or_default();
                if self.has_floats {
                    if let Some(result) = session.take_result() {
                        self.result = result;
                    }
                } else {
                    // The pages shown so far are final; only the notes and any pages not yet committed remain.
                    let (rest, _) = session.committed_since(self.result.pages.len(), true);
                    self.result.pages.extend(rest);
                    if let Some(result) = session.take_result() {
                        self.merge_notes(&result.approximations);
                    }
                }
                if self.incr.retain_input {
                    self.layout_input = Some(session.into_input());
                }
            }
            self.layout_session = None;
            if self.truncated_by_block_cap && self.result.pages.len() > 1 {
                // The prefix ran out mid-page; that page would show a false end of document.
                self.result.pages.pop();
            }
            self.layout_complete = true;
            self.layout_ready = true;
            if chart_measure_specs(&self.result).is_empty() {
                self.charts_measured = true;
            }
        }

        if self.layout_complete {
            self.tick_chart_measures(measures);
        }

        self.layout_ready
    }

    /// Drop the running pass, keeping its input for the next one (a pass owns the input while it runs, so a
    /// long document is not held twice).
    fn end_layout_pass(&mut self) {
        if let Some(session) = self.layout_session.take() {
            self.layout_input = Some(session.into_input());
        }
    }

    fn discover(&mut self, pending: Vec<PendingMeasure>) {
        for probe in pending {
            if self
                .discovered_keys
                .insert((probe.kind.as_str(), probe.key.cache_key()))
            {
                self.discovered.push(probe);
            }
        }
    }

    /// Send every probe found in this pass and restart the pass once the host has answered.
    fn flush_discovered<I: StringIntern>(
        &mut self,
        measures: &mut MeasureBatch,
        intern: &mut I,
    ) -> bool {
        let batch = std::mem::take(&mut self.discovered);
        self.discovered_keys.clear();
        self.end_layout_pass();
        self.queue_pending(&batch, measures, intern);
        self.measure_pending = batch;
        self.layout_ready
    }

    fn tick_chart_measures(&mut self, measures: &mut MeasureBatch) {
        if self.charts_measured {
            return;
        }
        if measures.awaiting() > 0 {
            return;
        }
        if !measures.is_empty() || !self.measure_pending.is_empty() {
            return;
        }
        // Upstream `docxChartPaint` calls `renderChartSpaceSvg` without `measureText`; chart
        // labels use the S1 width estimates. Canvas measureText (Liberation via @font-face)
        // diverges from that oracle and regresses soft docx chart fixtures (#23).
        self.charts_measured = true;
    }

    fn merge_notes(&mut self, notes: &[String]) {
        for note in notes {
            if !self.warnings.iter().any(|w| w == note) {
                self.warnings.push(note.clone());
            }
            if !self.result.approximations.iter().any(|a| a == note) {
                self.result.approximations.push(note.clone());
            }
        }
    }

    fn queue_pending<I: StringIntern>(
        &self,
        pending: &[PendingMeasure],
        measures: &mut MeasureBatch,
        intern: &mut I,
    ) {
        // An edit can drop a pass whose widths were already on their way: they are not the answer to this one, and
        // taken for it "body" got the width of "bod", with the next word painted over its end (#1045).
        measures.widths.clear();
        for probe in pending {
            let font = probe.key.to_font_spec();
            let font_id = intern.intern(&measure_font_css(&font));
            let (size, text) = match probe.kind {
                PendingKind::Width => (probe.key.size_px() as f32, probe.key.text.as_str()),
                PendingKind::LineHeight => (SIZE_LINE_HEIGHT, ""),
                PendingKind::Ascent => (SIZE_ASCENT, ""),
            };
            let text_id = intern.intern(text);
            measures.push(font_id, size, text_id);
        }
    }

    pub fn paint<I: StringIntern>(
        &self,
        buf: &mut CommandBuffer,
        intern: &mut I,
        zoom: f64,
        current_page: Option<usize>,
        now: PrintNow,
    ) {
        let bars = self.change_bars();
        let marks = self.marks_paint();
        let options = self.paint_options(&bars, zoom, current_page, now, marks.as_ref());
        paint_print_layout(buf, intern, &self.result, &options);
    }

    /// Paint pages `paint.from..paint.to`, appending to an earlier frame's page stack when asked.
    pub fn paint_pages<I: StringIntern>(
        &self,
        buf: &mut CommandBuffer,
        intern: &mut I,
        zoom: f64,
        current_page: Option<usize>,
        now: PrintNow,
        paint: PagePaint,
    ) -> (PageStack, Vec<PaintedPage>) {
        let bars = self.change_bars();
        let marks = self.marks_paint();
        let options = self.paint_options(&bars, zoom, current_page, now, marks.as_ref());
        paint_print_pages_spans(buf, intern, &self.result, &options, paint)
    }

    /// Repaint pages of the stack a frame left in the DOM in place, and drop the ones past the end of
    /// the document. Returns the stack and the new node ids of each page in `edits.replace`.
    pub fn paint_page_edits<I: StringIntern>(
        &self,
        buf: &mut CommandBuffer,
        intern: &mut I,
        zoom: f64,
        current_page: Option<usize>,
        now: PrintNow,
        stack: PageStack,
        edits: PageEdits<'_>,
    ) -> (PageStack, Vec<PaintedPage>) {
        let bars = self.change_bars();
        let marks = self.marks_paint();
        let options = self.paint_options(&bars, zoom, current_page, now, marks.as_ref());
        paint_print_page_edits(buf, intern, &self.result, &options, stack, edits)
    }

    /// True when a page painted once stays right as later pages arrive. Line numbers carry a counter across pages, so those
    /// repaint whole. A total in a header or footer is painted again on its own ([`Self::totals_in_chrome`]), except as the
    /// upstream reference paints it.
    pub fn pages_paint_independently(&self) -> bool {
        !self.has_floats
            && !self.line_numbers.iter().any(Option::is_some)
            && (self.own_chrome() || !self.totals_in_chrome())
    }

    /// Whether some header or footer shows the number of pages.
    pub fn totals_in_chrome(&self) -> bool {
        *self.totals_in_chrome.get_or_init(|| {
            // Infallible: `sections` is `Option<Vec<serde_json::Value>>`; a `Value` has string keys only and no
            // non-finite number can be built, which are the only ways `to_string` errors. An error here would have
            // read as "no totals" and painted stale NUMPAGES text, so it must never be silently defaulted.
            let text = serde_json::to_string(&self.model.sections)
                .expect("serde_json::Value always serialises");
            text.contains("NUMPAGES") || text.contains("SECTIONPAGES")
        })
    }

    fn change_bars(&self) -> HashMap<String, String> {
        if self.review_markup
            && matches!(
                self.review_mode,
                ReviewDisplayMode::All | ReviewDisplayMode::Simple
            )
        {
            super::change_bars::changed_paragraphs(&self.model.blocks)
        } else {
            HashMap::new()
        }
    }

    fn marks_paint(&self) -> Option<MarksPaint> {
        self.marks
            .then(|| MarksPaint::of(self.model.sections.as_deref()))
    }

    fn paint_options<'a>(
        &'a self,
        bars: &'a HashMap<String, String>,
        zoom: f64,
        current_page: Option<usize>,
        now: PrintNow,
        marks: Option<&'a MarksPaint>,
    ) -> PrintLayoutOptions<'a> {
        PrintLayoutOptions {
            change_bars: bars,
            line_numbers: &self.line_numbers,
            page_borders: &self.page_borders,
            suppressed_line_number_paragraphs: &self.suppressed,
            picture_urls: &self.picture_urls,
            chart_spaces: &self.chart_spaces,
            chart_color_palettes: &self.chart_color_palettes,
            model: Some(&self.model),
            review_mode: ReviewDisplayMode::All,
            marks,
            now,
            page_color: self.model.page_background.as_deref(),
            zoom,
            current_page,
            chrome: self.chrome_paint(),
            chart_svg_cache: &self.chart_svg_cache,
        }
    }
}

fn collect_pictures(loaded: &mut LoadedDocument<'_>) -> HashMap<String, String> {
    let names = loaded.model.media_part_names.clone();
    let mut out = HashMap::new();
    for name in names {
        let bytes = match loaded.package.read(&name) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(e) => {
                crate::body::note_unreadable_media(&name, &e);
                continue;
            }
        };
        let mime = mime_of(&name);
        if !mime.starts_with("image/") {
            continue;
        }
        out.insert(name, format!("data:{mime};base64,{}", b64_encode(&bytes)));
    }
    out
}

const CHART_COLOR_STYLE_REL: &str =
    "http://schemas.microsoft.com/office/2011/relationships/chartColorStyle";

fn collect_charts(
    loaded: &mut LoadedDocument<'_>,
) -> (HashMap<String, ChartSpaceParseResult>, HashMap<String, i32>) {
    let names: Vec<String> = loaded.package.part_names().map(str::to_string).collect();
    let mut spaces = HashMap::new();
    let mut palettes = HashMap::new();
    for name in names {
        if !(name.contains("/charts/") && name.ends_with(".xml")) {
            continue;
        }
        let xml = match loaded.package.text(&name) {
            Ok(Some(xml)) => xml.to_string(),
            _ => continue,
        };
        spaces.insert(name.clone(), parse_chart_space_xml(&xml));
        if let Some(id) = chart_color_palette_for_part(loaded, &name) {
            palettes.insert(name, id);
        }
    }
    (spaces, palettes)
}

fn chart_color_palette_for_part(loaded: &mut LoadedDocument<'_>, chart_part: &str) -> Option<i32> {
    let colors_part = loaded
        .package
        .target_of_type(chart_part, CHART_COLOR_STYLE_REL)
        .ok()
        .flatten()?;
    let xml =
        nitro_xml_opc::opc::repair::ok_or_note(&colors_part, loaded.package.text(&colors_part))?;
    parse_chart_color_style_id(xml)
}

/// `cs:colorStyle/@id` from chart color-style parts (upstream `chartColorStyleId`).
fn parse_chart_color_style_id(xml: &str) -> Option<i32> {
    let doc = parse_xml_str(xml).ok()?;
    if doc.root.local != "colorStyle" {
        return None;
    }
    let id = doc
        .root
        .attrs
        .iter()
        .find(|a| a.local == "id")
        .map(|a| a.value.as_str())?;
    let id = id.parse::<i32>().ok()?;
    if id >= 0 {
        Some(id)
    } else {
        None
    }
}

fn mime_of(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        _ => "application/octet-stream",
    }
}

fn b64_encode(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let mut i = 0;
    while i + 3 <= data.len() {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | data[i + 2] as u32;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(T[((n >> 6) & 63) as usize] as char);
        out.push(T[(n & 63) as usize] as char);
        i += 3;
    }
    if i < data.len() {
        let rem = data.len() - i;
        let mut n = (data[i] as u32) << 16;
        if rem == 2 {
            n |= (data[i + 1] as u32) << 8;
        }
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        if rem == 2 {
            out.push(T[((n >> 6) & 63) as usize] as char);
            out.push('=');
        } else {
            out.push('=');
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod incremental_layout_tests {
    use super::*;
    use crate::body::DocumentModel;
    use crate::render::print::dom::StringIntern;
    use nitro_xml_render::MeasureBatch;
    use serde_json::json;

    struct TestIntern {
        next: u32,
        map: std::collections::HashMap<String, u32>,
    }

    impl TestIntern {
        fn new() -> Self {
            Self {
                next: 1,
                map: std::collections::HashMap::new(),
            }
        }
    }

    impl StringIntern for TestIntern {
        fn intern(&mut self, s: &str) -> u32 {
            if let Some(id) = self.map.get(s) {
                return *id;
            }
            let id = self.next;
            self.next += 1;
            self.map.insert(s.to_string(), id);
            id
        }
    }

    fn multi_page_model() -> DocumentModel {
        let blocks = (0..4)
            .map(|index| {
                json!({
                    "type": "paragraph",
                    "id": format!("p{index}"),
                    "pageBreakBefore": index > 0,
                    "widowControl": false,
                    "runs": [{ "text": format!("Paragraph {index} on its own page") }]
                })
            })
            .collect();
        DocumentModel {
            format: "docx".into(),
            blocks,
            page: json!({
                "width": 612.0,
                "height": 792.0,
                "marginTop": 72.0,
                "marginRight": 72.0,
                "marginBottom": 72.0,
                "marginLeft": 72.0
            }),
            warnings: Vec::new(),
            paragraph_styles: None,
            character_styles: None,
            table_styles: None,
            numbering_catalog: None,
            theme: None,
            sections: None,
            footnotes: None,
            endnotes: None,
            footnote_num_fmt: None,
            endnote_num_fmt: None,
            even_and_odd_headers: false,
            auto_hyphenation: false,
            paragraph_spacing: Default::default(),
            show_hidden: false,
            page_background: None,
            comments: None,
            track_changes: None,
            track_formatting: None,
            track_moves: None,
            media_part_names: Vec::new(),
            source_document_xml: None,
        }
    }

    fn test_session(model: DocumentModel) -> PrintSession {
        let blocks_parsed = model.blocks.len();
        PrintSession {
            model,
            result: LayoutResult {
                pages: Vec::new(),
                approximations: Vec::new(),
            },
            picture_urls: HashMap::new(),
            chart_spaces: HashMap::new(),
            chart_color_palettes: HashMap::new(),
            line_numbers: Vec::new(),
            page_borders: Vec::new(),
            suppressed: HashSet::new(),
            warnings: Vec::new(),
            body_truncated: false,
            truncated_by_block_cap: false,
            blocks_parsed,
            measure_cache: MeasureCache::new(),
            measure_pending: Vec::new(),
            discovered: Vec::new(),
            discovered_keys: HashSet::new(),
            layout_input: None,
            review_mode: ReviewDisplayMode::All,
            review_markup: false,
            marks: false,
            review_comments: false,
            layout_session: None,
            layout_ready: false,
            layout_complete: false,
            chart_svg_cache: HashMap::new(),
            charts_measured: false,
            epoch: 0,
            totals_in_chrome: std::cell::OnceCell::new(),
            chrome: chrome::ChromeState::default(),
            now: PrintNow::default(),
            has_floats: false,
            incr: incremental::Incremental::default(),
        }
    }

    fn resolve_measures(measures: &mut MeasureBatch) {
        if measures.is_empty() {
            return;
        }
        let n = measures.len();
        let _ = measures.take_requests();
        let widths: Vec<f64> = (0..n).map(|_| 48.0).collect();
        measures.set_results(&widths).expect("measure results");
    }

    #[test]
    fn open_first_view_stops_after_first_page_break() {
        // Catches: PrintSession::open_first_view still parsing every body block so
        // first view stays O(document) instead of O(visible page breaks).
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/docx/pages_10.docx");
        let bytes = std::fs::read(&path).expect("pages_10 fixture");
        let first = PrintSession::open_first_view(&bytes, 1, None).expect("first view");
        assert!(first.body_truncated, "expected truncated body");
        let full = PrintSession::open(&bytes).expect("full");
        assert!(!full.body_truncated);
        assert!(
            first.blocks_parsed < full.blocks_parsed,
            "first={} full={}",
            first.blocks_parsed,
            full.blocks_parsed
        );
        let mut ensured = PrintSession::open_first_view(&bytes, 1, None).expect("first");
        assert!(ensured.ensure_body_complete(&bytes).expect("ensure"));
        assert!(!ensured.body_truncated);
        assert_eq!(ensured.blocks_parsed, full.blocks_parsed);
    }

    #[test]
    fn docx_print_skips_chart_canvas_measure() {
        // Catches: print layout probing chart measureText (canvas) instead of upstream docxChartPaint estimates.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/real/docx/poi-61745.docx");
        let bytes = std::fs::read(&path).expect("fixture");
        let mut session = PrintSession::open(&bytes).expect("open");
        let mut measures = MeasureBatch::new();
        let mut intern = TestIntern::new();
        for _ in 0..256 {
            session.tick_measure(&mut measures, &mut intern);
            if !measures.is_empty() {
                resolve_measures(&mut measures);
            }
            if session.charts_measured() {
                break;
            }
        }
        assert!(
            session.charts_measured(),
            "expected charts_measured after layout without chart measure probes"
        );
        assert_eq!(
            session.chart_svg_cache_len(),
            0,
            "docx print charts paint from estimates, not a measured SVG cache"
        );
    }

    #[test]
    fn first_page_paintable_before_full_document_layout() {
        // Catches: PrintSession never paints until full multi-page measure finishes (poi-bug65649 hang).
        let mut session = test_session(multi_page_model());
        let mut measures = MeasureBatch::new();
        let mut intern = TestIntern::new();
        let mut saw_first_page = false;
        for _ in 0..64 {
            let ready = session.tick_measure(&mut measures, &mut intern);
            if ready && !session.result.pages.is_empty() && !session.layout_complete {
                saw_first_page = true;
                break;
            }
            resolve_measures(&mut measures);
        }
        assert!(
            saw_first_page,
            "expected layout_ready with at least one page before layout_complete"
        );
    }

    fn lay_out_first_page(session: &mut PrintSession) {
        let mut measures = MeasureBatch::new();
        let mut intern = TestIntern::new();
        for _ in 0..100_000 {
            session.tick_measure(&mut measures, &mut intern);
            if session.layout_ready && !session.result.pages.is_empty() {
                return;
            }
            resolve_measures(&mut measures);
        }
        panic!("no page became paintable");
    }

    #[test]
    fn catches_word_page_showing_equation_marker() {
        // Catches: a Word equation painted on the page as the text "[Equation]" instead of drawn built up, and
        // drawn without the label assistive tech reads.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/docx/painter_equation.docx");
        let bytes = std::fs::read(&path).expect("painter_equation fixture");
        let mut session = PrintSession::open(&bytes).expect("open");
        lay_out_first_page(&mut session);
        let mut buf = CommandBuffer::new();
        let mut intern = TestIntern::new();
        session.paint(&mut buf, &mut intern, 1.0, Some(0), PrintNow::default());
        let strings: Vec<&String> = intern.map.keys().collect();
        assert!(
            strings
                .iter()
                .any(|s| s.starts_with("<svg") && s.contains(">E</text>")),
            "an SVG equation: {strings:?}"
        );
        assert!(strings.iter().any(|s| s.as_str() == "dve-print-equation"));
        assert!(strings.iter().any(|s| s.as_str() == "math"));
        assert!(!strings.iter().any(|s| s.contains("[Equation]")));
    }

    #[test]
    fn block_capped_first_view_converges_to_full_model() {
        // Catches: a document whose hard-page-break limit is not reached parsing every body block before
        // first paint, and the capped first view leaving a different final pagination.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/docx/pages_100.docx");
        let bytes = std::fs::read(&path).expect("pages_100 fixture");
        let mut first =
            PrintSession::open_first_view(&bytes, usize::MAX, Some(FIRST_VIEW_BLOCK_CAP))
                .expect("first");
        assert!(
            first.body_truncated,
            "flowing doc must stop at the block cap"
        );
        assert_eq!(first.blocks_parsed, FIRST_VIEW_BLOCK_CAP);
        lay_out_first_page(&mut first);
        assert!(
            !first.result.pages.is_empty(),
            "first view must paint at least one page"
        );

        assert!(first.ensure_body_complete(&bytes).expect("ensure"));
        let full = PrintSession::open(&bytes).expect("full");
        assert!(!first.body_truncated);
        assert_eq!(
            serde_json::to_string(&first.model.blocks).unwrap(),
            serde_json::to_string(&full.model.blocks).unwrap(),
            "deferred full parse must give the same model, so the same pagination, as a full open"
        );
    }

    /// Answer queued probes with a deterministic width: text length x size (line height and
    /// ascent sentinels get fixed values). Returns the number of probes answered.
    fn answer_probes(measures: &mut MeasureBatch, intern: &TestIntern) -> usize {
        if measures.is_empty() {
            return 0;
        }
        let by_id: std::collections::HashMap<u32, &str> =
            intern.map.iter().map(|(t, id)| (*id, t.as_str())).collect();
        let (fonts, sizes, texts) = measures.take_requests();
        let widths: Vec<f64> = sizes
            .iter()
            .zip(&texts)
            .map(|(&size, text)| {
                if size == SIZE_LINE_HEIGHT {
                    18.0
                } else if size == SIZE_ASCENT {
                    14.0
                } else {
                    by_id[text].chars().count() as f64 * f64::from(size) * 0.5
                }
            })
            .collect();
        measures.set_results(&widths).expect("widths");
        fonts.len()
    }

    struct Drive {
        frames: usize,
        rounds: usize,
        /// Page count after each frame (valid pages only), for count-up checks.
        counts: Vec<usize>,
        /// Each page as it first appeared in `session.result`.
        shown: Vec<serde_json::Value>,
    }

    /// One `tick_measure` per frame, like the WASM `process_frame` loop, until `stop` is true.
    fn drive(session: &mut PrintSession, stop: impl Fn(&PrintSession) -> bool) -> Drive {
        let mut measures = MeasureBatch::new();
        let mut intern = TestIntern::new();
        let mut out = Drive {
            frames: 0,
            rounds: 0,
            counts: Vec::new(),
            shown: Vec::new(),
        };
        while !stop(session) {
            out.frames += 1;
            assert!(out.frames < 20_000, "layout did not settle");
            session.tick_measure(&mut measures, &mut intern);
            out.counts.push(session.result.pages.len());
            // The first look at each page, as a host that paints pages the moment they appear would have it.
            for page in session.result.pages.iter().skip(out.shown.len()) {
                out.shown.push(serde_json::to_value(page).unwrap());
            }
            if answer_probes(&mut measures, &intern) > 0 {
                out.rounds += 1;
            }
        }
        out
    }

    #[test]
    fn catches_the_visual_checks_comparing_words_spacing_with_a_reference_that_has_another() {
        // Catches: the switch of the visual checks not laying the page out again, or lost when the rest of the body loads,
        // so every document with a heading differed from the reference.
        const NOTES: &[u8] = include_bytes!("../../../../../../demo/samples/notes.docx");
        let heading = |s: &PrintSession| s.result.pages[0].columns[0].blocks[3]["yPx"].as_f64();
        let mut session = PrintSession::open(NOTES).expect("open");
        drive(&mut session, |s| s.layout_complete);
        let word = heading(&session).expect("heading");
        session.space_as_reference();
        session.body_truncated = true;
        session.ensure_body_complete(NOTES).expect("body");
        drive(&mut session, |s| s.layout_complete);
        let reference = heading(&session).expect("heading");
        // 480 twips before it, 200 after the paragraph above: 32 px in Word, 13 px in the reference, which draws them under it.
        assert_eq!((word - reference).round(), 19.0);
    }

    fn docx_fixtures() -> Vec<std::path::PathBuf> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures");
        let mut out = Vec::new();
        for dir in ["real/docx", "generated/docx"] {
            let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
                continue;
            };
            for e in entries.flatten() {
                let path = e.path();
                if path.extension().is_some_and(|x| x == "docx") {
                    out.push(path);
                }
            }
        }
        out.sort();
        out
    }

    #[test]
    fn background_layout_ends_with_the_eager_layout_on_every_docx_fixture() {
        // Catches: first-page-first / batched-probe background layout finishing with a different
        // page count or different page contents than a full layout of the same document.
        let fixtures = docx_fixtures();
        assert!(
            fixtures.len() >= 30,
            "fixture corpus missing: {}",
            fixtures.len()
        );
        let mut checked = 0;
        for path in fixtures {
            let bytes = std::fs::read(&path).expect("fixture");
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let Ok(mut session) =
                PrintSession::open_first_view(&bytes, 1, Some(FIRST_VIEW_BLOCK_CAP))
            else {
                continue;
            };
            let first = drive(&mut session, |s| s.layout_ready || s.layout_complete);
            assert!(
                !session.result.pages.is_empty(),
                "{name}: no paintable page after {} frames",
                first.frames
            );
            session.ensure_body_complete(&bytes).expect("ensure body");
            let run = drive(&mut session, |s| s.layout_complete);
            assert!(
                run.counts.windows(2).all(|w| w[0] <= w[1]),
                "{name}: page count went backwards while laying out: {:?}",
                run.counts
            );

            let (mut input, _, _) = prepare_layout_document_input_with_context(
                &session.model,
                LayoutReviewOptions {
                    review_display_mode: None,
                    ..Default::default()
                },
            );
            session.chrome.layouts.apply(&mut input);
            let measurer = CachedMeasurer::new(&session.measure_cache);
            let eager = crate::layout::layout_document(&input, &measurer);
            assert!(
                measurer.take_pending().is_empty(),
                "{name}: eager layout still needs widths the session never measured"
            );
            assert_eq!(
                session.result.pages.len(),
                eager.pages.len(),
                "{name}: page count"
            );
            assert_eq!(
                serde_json::to_value(&session.result.pages).unwrap(),
                serde_json::to_value(&eager.pages).unwrap(),
                "{name}: pages differ from the eager layout"
            );
            if !session.has_floats {
                // Catches: a page handed out while layout was still running changing before the end of it
                // (a continuous section carrying on in the last page of the one before), which a host that
                // paints each page once, as it appears, would leave stale on screen.
                for (i, shown) in run.shown.iter().enumerate() {
                    assert_eq!(
                        shown,
                        &serde_json::to_value(&eager.pages[i]).unwrap(),
                        "{name}: page {i} changed after it was first handed out"
                    );
                }
            }
            checked += 1;
        }
        assert!(checked >= 30, "only {checked} fixtures checked");
    }

    #[test]
    fn background_layout_asks_the_host_a_bounded_number_of_times() {
        // Catches: restarting layout from page 1 for every measured batch (one host round trip and
        // one full replay per page), which made a 100-page document take thousands of frames.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/docx/pages_100.docx");
        let bytes = std::fs::read(&path).expect("pages_100 fixture");
        let mut session = PrintSession::open(&bytes).expect("open");
        let run = drive(&mut session, |s| s.layout_complete);
        assert_eq!(session.result.pages.len(), 100);
        assert!(
            run.rounds <= 8,
            "{} host round trips for 100 pages",
            run.rounds
        );
        assert!(
            run.frames <= 120,
            "{} frames to lay out 100 pages",
            run.frames
        );
        assert!(
            run.counts.windows(2).all(|w| w[0] <= w[1]),
            "page count must only grow: {:?}",
            run.counts
        );
        assert!(
            run.counts.iter().filter(|&&n| n > 1).count() > 1,
            "count must grow over several frames, not jump to the end: {:?}",
            run.counts
        );
    }

    struct Strings(Vec<String>);
    impl StringIntern for Strings {
        fn intern(&mut self, s: &str) -> u32 {
            self.0.push(s.to_owned());
            self.0.len() as u32 - 1
        }
    }

    #[test]
    fn formatting_marks_show_without_becoming_text() {
        // Catches: marks that end up in a copy or under the cursor, a paragraph, line, page or section end without one,
        // hidden text that stays hidden, or marks left behind when they are turned off.
        let mut model = multi_page_model();
        model.blocks = vec![
            json!({ "type": "paragraph", "id": "p0", "runs": [
                { "text": "one two\nthree" },
                { "text": " secret", "vanish": true },
            ] }),
            json!({ "type": "paragraph", "id": "p1", "runs": [{ "text": "" }] }),
            json!({ "type": "paragraph", "id": "p2", "runs": [
                { "text": "last" }, { "text": "", "break": "page" }, { "text": "next" },
            ] }),
        ];
        let mut session = test_session(model);
        let painted = |session: &mut PrintSession| {
            drive(session, |s| s.layout_complete);
            let mut strings = Strings(Vec::new());
            let mut buf = CommandBuffer::new();
            session.paint(&mut buf, &mut strings, 1.0, None, PrintNow::default());
            strings.0
        };
        let has = |all: &[String], what: &str| all.iter().any(|s| s == what);
        let plain = painted(&mut session);
        assert!(!has(&plain, "data-m") && !has(&plain, "secret"));
        session.set_marks(true);
        let marked = painted(&mut session);
        for mark in ["\u{b6}", "\u{21b5}", "Page Break", "secret", "hidden", "sp"] {
            assert!(has(&marked, mark), "{mark}: {marked:?}");
        }
        session.set_marks(false);
        let after = painted(&mut session);
        assert!(!has(&after, "data-m") && !has(&after, "secret"));
        let marks = MarksPaint::of(Some(&[
            json!({ "endsAtBlockId": "p1" }),
            json!({ "endsAtBlockId": "p2", "type": "continuous" }),
        ]));
        assert_eq!(marks.sections["p1"], "Section Break (Continuous)");
        assert_eq!(marks.sections.len(), 1);
    }

    fn prose_model(paragraphs: usize) -> DocumentModel {
        let mut model = multi_page_model();
        model.blocks = (0..paragraphs)
            .map(|i| prose_block(i, prose_words(i)))
            .collect();
        model
    }

    fn prose_words(index: usize) -> usize {
        20 + (index * 7) % 90
    }

    fn prose_block(index: usize, words: usize) -> serde_json::Value {
        let text: Vec<String> = (0..words)
            .map(|w| format!("word{}x{}", index % 13, w % 7))
            .collect();
        json!({
            "type": "paragraph",
            "id": format!("p{index}"),
            "runs": [{ "text": text.join(" ") }]
        })
    }

    #[test]
    fn incremental_relayout_after_random_edits_is_the_full_relayout() {
        // Catches: a restarted layout pass that stops too early, or restarts from a stale page, so
        // pages after an edit differ from laying the edited document out from page 1.
        let mut session = test_session(prose_model(150));
        // The browser demo runs with redlines and comment tints on; they must not push edits off the fast path.
        session.review_markup = true;
        session.review_comments = true;
        session.retain_layout_input();
        drive(&mut session, |s| s.layout_complete);
        let first_pages = session.result.pages.len();
        assert!(first_pages > 10, "{first_pages} pages");
        let mut words: Vec<usize> = (0..150).map(prose_words).collect();
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = |bound: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 33) as usize) % bound
        };
        for round in 0..24 {
            let count = 1 + next(2);
            let mut patches = Vec::new();
            for _ in 0..count {
                let index = next(150);
                if patches.iter().any(|(i, _)| *i == index) {
                    continue;
                }
                // Mostly a few words more or fewer (typing); now and then a rewrite that moves the page breaks.
                words[index] = if next(5) == 0 {
                    1 + next(260)
                } else {
                    (words[index] + next(5)).saturating_sub(2).max(1)
                };
                patches.push((index, prose_block(index, words[index])));
            }
            session.edit_paragraph_blocks(patches).expect("edit");
            drive(&mut session, |s| s.layout_complete);
            let mut model = prose_model(0);
            model.blocks = session.model.blocks.clone();
            let mut fresh = test_session(model);
            drive(&mut fresh, |s| s.layout_complete);
            assert_eq!(
                session.result.pages.len(),
                fresh.result.pages.len(),
                "round {round}: page count"
            );
            for (i, (a, b)) in session
                .result
                .pages
                .iter()
                .zip(&fresh.result.pages)
                .enumerate()
            {
                assert_eq!(
                    serde_json::to_value(a).unwrap(),
                    serde_json::to_value(b).unwrap(),
                    "round {round}: page {i}"
                );
            }
        }
        let stats = session.relayout_stats();
        assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
        assert!(stats.converged >= 8, "{stats:?}");
    }
    /// 100 paragraphs in three sections (next-page breaks after p39 and p79), with a page break before
    /// p20, p60 and p90: every restart point near those is anchored to a page start.
    fn sectioned_model(paragraphs: usize) -> DocumentModel {
        let mut model = prose_model(paragraphs);
        for index in [20, 60, 90] {
            if let Some(block) = model.blocks.get_mut(index) {
                block["pageBreakBefore"] = json!(true);
            }
        }
        model.sections = Some(vec![
            json!({ "endsAtBlockId": "p39" }),
            json!({ "type": "nextPage", "endsAtBlockId": "p79" }),
            json!({ "type": "nextPage" }),
        ]);
        model
    }

    /// The edited paragraph as the editor would send it: new text, same id and paragraph properties.
    fn reworded(session: &PrintSession, index: usize, words: usize) -> serde_json::Value {
        let mut block = prose_block(index, words);
        if let Some(true) = session.model.blocks[index]
            .get("pageBreakBefore")
            .and_then(|v| v.as_bool())
        {
            block["pageBreakBefore"] = json!(true);
        }
        block
    }

    fn assert_is_the_full_layout(session: &PrintSession, label: &str) {
        let mut model = sectioned_model(0);
        model.blocks = session.model.blocks.clone();
        let mut fresh = test_session(model);
        drive(&mut fresh, |s| s.layout_complete);
        assert_eq!(
            session.result.pages.len(),
            fresh.result.pages.len(),
            "{label}: page count"
        );
        for (i, (a, b)) in session
            .result
            .pages
            .iter()
            .zip(&fresh.result.pages)
            .enumerate()
        {
            assert_eq!(
                serde_json::to_value(a).unwrap(),
                serde_json::to_value(b).unwrap(),
                "{label}: page {i}"
            );
        }
    }

    #[test]
    fn incremental_relayout_restarts_correctly_around_section_and_page_breaks() {
        // Catches: a restart anchored on a section start or a page-break-before paragraph resuming with
        // the wrong open page or section state, or converging across the break onto stale pages.
        let mut session = test_session(sectioned_model(100));
        session.retain_layout_input();
        drive(&mut session, |s| s.layout_complete);
        // Paragraphs just before, at and after each break, grown, shrunk and put back.
        let edits: [(usize, usize); 14] = [
            (39, 70),
            (40, 70),
            (19, 5),
            (20, 90),
            (21, 3),
            (59, 120),
            (60, 2),
            (79, 60),
            (80, 60),
            (89, 200),
            (90, 40),
            (39, 1),
            (20, 30),
            (0, 150),
        ];
        for (round, (index, words)) in edits.into_iter().enumerate() {
            let patch = reworded(&session, index, words);
            session
                .edit_paragraph_blocks(vec![(index, patch)])
                .expect("edit");
            drive(&mut session, |s| s.layout_complete);
            assert_is_the_full_layout(&session, &format!("round {round} (p{index})"));
        }
        let stats = session.relayout_stats();
        assert!(stats.fallbacks.is_empty(), "{:?}", stats.fallbacks);
        assert!(stats.converged >= 3, "{stats:?}");
    }

    #[test]
    fn an_edit_made_while_the_restarted_pass_is_running_never_adopts_the_pages_it_handed_over() {
        // Catches: a second edit that lands while the first edit's restarted pass is still running
        // converging onto a page the first pass already replaced, so the document ends with pages of the
        // first edit that the second edit (here: undoing it) should have removed.
        for ticks_before_second_edit in 1..=2 {
            for undo in [true, false] {
                let mut session = test_session(prose_model(400));
                session.retain_layout_input();
                drive(&mut session, |s| s.layout_complete);
                let original = session.model.blocks[8].clone();
                // A long rewrite early in the document moves every later page break: the pass runs to the end.
                let big = reworded(&session, 8, 400);
                session
                    .edit_paragraph_blocks(vec![(8, big)])
                    .expect("first edit");
                let seen = std::cell::Cell::new(0);
                drive(&mut session, |_| {
                    seen.set(seen.get() + 1);
                    seen.get() > ticks_before_second_edit
                });
                assert!(
                    !session.layout_complete,
                    "the first pass finished before the second edit: the test needs a longer document"
                );
                let second = if undo {
                    original
                } else {
                    reworded(&session, 9, 3)
                };
                let at = if undo { 8 } else { 9 };
                session
                    .edit_paragraph_blocks(vec![(at, second)])
                    .expect("second edit");
                drive(&mut session, |s| s.layout_complete);
                let mut model = prose_model(0);
                model.blocks = session.model.blocks.clone();
                let mut fresh = test_session(model);
                drive(&mut fresh, |s| s.layout_complete);
                assert_eq!(
                    serde_json::to_value(&session.result.pages).unwrap(),
                    serde_json::to_value(&fresh.result.pages).unwrap(),
                    "{ticks_before_second_edit} ticks, undo={undo}"
                );
            }
        }
    }
}
