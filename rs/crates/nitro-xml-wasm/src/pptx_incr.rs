// SPDX-License-Identifier: MIT
//! Incremental view refresh for the pptx editor.
//!
//! After an edit the painted deck must show what a save of the edit session would reopen to. The
//! full refresh (`PptxState::refresh_view_full`) writes the whole package and opens it again,
//! which costs the size of the deck on every key. This rebuilds only the slides the edit changed:
//! it writes just those slide parts with the save's own writer, parses just those slides, and
//! splices them into the view. It applies only when that is provably the same view; otherwise the
//! caller runs the full refresh.
//!
//! A refresh over a package `V` (the bytes behind the view) matches the full one for a slide when
//! the slide's relationships, notes and the parts they point at are the same in `V` and in the new
//! save. That holds for a "plain" slide (no layout override, inserted picture or copy from another
//! slide, see `nitro_xml_pptx::write::slide_rewrite_is_plain`) whose notes are what `V` was
//! written with, and for a save that does not change the slide list. Anything else is the full path.
//!
//! Design > Slide Size and Variants rewrite the whole package before the edits go over it (the
//! save's `prepared_package`). The first refresh after one of them is the full one; later edits
//! that keep the same design are rebuilt over that prepared package, as the save writes them.
//!
//! One thing couples slides: a save numbers new shapes from one past the largest id in the
//! opened package, in slide order, so a slide's new ids depend on how many ids the dirty slides
//! before it used. A slide whose first id moves is rebuilt too.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Weak};

use nitro_xml_pptx::edit::host::{EditableSlide, PptxHost};
use nitro_xml_pptx::edit::slide_size::PageTransform;
use nitro_xml_pptx::edit::theme_variant::ThemeVariant;
use nitro_xml_pptx::write::{
    original_max_shape_id, original_slide_text, prepared_package, rewrite_plain_slide,
    slide_rewrite_is_plain,
};
use nitro_xml_pptx::{SaveIds, Slide};

/// The whole-deck design changes (Slide Size, Variants) a package was written with.
type Design = (Option<PageTransform>, Option<ThemeVariant>);

fn design_of(host: &PptxHost) -> Design {
    (host.page, host.theme_variant.clone())
}

/// What the view last showed, to tell which slides an edit changed.
pub(crate) struct IncrView {
    /// The opened package every save is written over (weak: the session owns it).
    original: Weak<[u8]>,
    /// The host slides as the view shows them.
    shadow: Vec<EditableSlide>,
    shadow_dirty: BTreeSet<String>,
    shadow_notes_dirty: BTreeSet<String>,
    /// `V` was written for a host with these slide properties. Plain slides only.
    base_plain: Vec<bool>,
    base_notes: Vec<Option<String>>,
    /// `V` came from a save that changed the slide list: slide parts are renamed, not rewritten.
    base_structure: bool,
    /// Largest numeric shape id in `original`'s slide parts (computed on first use).
    max_id: Option<i64>,
    /// `(first new id, ids used)` of every rewritten slide as of the view.
    ids: BTreeMap<String, (i64, i64)>,
    /// Slide parts of the package rewrites start from (`original`, or the prepared one).
    src: HashMap<String, String>,
    /// `V` was written with these design changes.
    base_design: Design,
    /// `original` with `base_design` applied, when there is any (built on first use).
    prepared: Option<Arc<[u8]>>,
    /// Refreshes served without rebuilding the package (diagnostics, and the oracle's proof that
    /// the incremental path is the one under test).
    pub(crate) hits: u32,
    /// Why the last refresh that was not provably incremental was the full one (diagnostics).
    pub(crate) miss: Option<&'static str>,
    /// Refreshes the full path served because the edit was not provably incremental.
    pub(crate) misses: u32,
    /// Refreshes where building the incremental view failed (the full path served them).
    pub(crate) errors: u32,
    /// The last such failure.
    pub(crate) last_error: Option<String>,
}

impl IncrView {
    /// `(hits, misses, errors)` of the refreshes so far, and the last failure.
    #[cfg(test)]
    pub(crate) fn stats(&self) -> ((u32, u32, u32), Option<&str>) {
        (
            (self.hits, self.misses, self.errors),
            self.last_error.as_deref(),
        )
    }

    /// Building the incremental view failed with `error`: keep the reason, and drop the cached
    /// slide sources so the next edit starts from the package again.
    pub(crate) fn failed(&mut self, error: String) {
        self.errors += 1;
        self.miss = Some("incremental build failed");
        self.last_error = Some(error);
        self.src.clear();
    }
}

/// Slides to rebuild and the id bookkeeping to keep once they are in.
pub(crate) struct Plan {
    /// `(slide index, part XML)` of every slide the save would write differently from `V`.
    pub(crate) parts: Vec<(usize, String)>,
    ids: BTreeMap<String, (i64, i64)>,
}

fn notes_state(host: &PptxHost, slide: &EditableSlide) -> Option<String> {
    host.notes_dirty
        .contains(&slide.path)
        .then(|| slide.notes.clone().unwrap_or_default())
}

impl IncrView {
    /// A view of `host` over `original`, as a freshly opened deck is (`V` is `original`).
    pub(crate) fn new(original: &Arc<[u8]>, host: &PptxHost) -> Self {
        let mut view = Self {
            original: Arc::downgrade(original),
            shadow: Vec::new(),
            shadow_dirty: BTreeSet::new(),
            shadow_notes_dirty: BTreeSet::new(),
            base_plain: Vec::new(),
            base_notes: Vec::new(),
            base_structure: false,
            max_id: None,
            ids: BTreeMap::new(),
            src: HashMap::new(),
            base_design: (None, None),
            prepared: None,
            hits: 0,
            miss: None,
            misses: 0,
            errors: 0,
            last_error: None,
        };
        view.rebase(host, None);
        view
    }

    /// The view was rebuilt from a save of `host` (the full refresh), which numbered new shapes
    /// as `ids` says.
    pub(crate) fn rebase(&mut self, host: &PptxHost, ids: Option<&SaveIds>) {
        self.shadow = host.slides.clone();
        self.shadow_dirty = host.dirty_parts.clone();
        self.shadow_notes_dirty = host.notes_dirty.clone();
        self.base_plain = host.slides.iter().map(slide_rewrite_is_plain).collect();
        self.base_notes = host.slides.iter().map(|s| notes_state(host, s)).collect();
        self.base_structure = host.structure_dirty;
        self.ids = ids
            .map(|ids| {
                ids.slides
                    .iter()
                    .map(|(path, first, next)| (path.clone(), (*first, next - first)))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(ids) = ids {
            self.max_id = Some(ids.max_id);
        }
        let design = design_of(host);
        if design != self.base_design {
            // Rewrites now start from another package.
            self.src.clear();
            self.prepared = None;
            self.base_design = design;
        }
    }

    /// Whether `original` is the very buffer this view was opened over.
    pub(crate) fn is_over(&self, original: &[u8]) -> bool {
        self.original.upgrade().is_some_and(|own| {
            std::ptr::eq(own.as_ptr(), original.as_ptr()) && own.len() == original.len()
        })
    }

    /// The slides to rebuild after the edits since the last refresh, `Ok(None)` when the full
    /// refresh must run (the edit is not one this can prove the same for). `slide_paths` are the
    /// view's slide parts.
    pub(crate) fn plan(
        &mut self,
        host: &PptxHost,
        slide_paths: &[String],
        original: &[u8],
    ) -> Result<Option<Plan>, String> {
        let n = host.slides.len();
        if design_of(host) != self.base_design {
            // Slide Size and Variants rewrite the whole package: the full refresh rebuilds it once.
            self.miss = Some("slide size or theme changed");
            return Ok(None);
        }
        // After one of them, the save writes the edits over the prepared package.
        let prepared = match (&self.prepared, &self.base_design) {
            (_, (None, None)) => None,
            (Some(prepared), _) => Some(Arc::clone(prepared)),
            (None, _) => {
                let prepared = prepared_package(original, host)?;
                self.prepared = Some(Arc::clone(&prepared));
                Some(prepared)
            }
        };
        let original: &[u8] = prepared.as_deref().unwrap_or(original);
        if host.structure_dirty
            || self.base_structure
            || self.shadow.len() != n
            || slide_paths.len() != n
        {
            self.miss = Some("slide list edited");
            return Ok(None);
        }
        // Slides are numbered from one past the largest id of the opened package.
        let max_id = match self.max_id {
            Some(max_id) => max_id,
            None => {
                let max_id = original_max_shape_id(host, original)?;
                self.max_id = Some(max_id);
                max_id
            }
        };
        let mut cursor = max_id + 1;
        let mut parts = Vec::new();
        let mut ids = BTreeMap::new();
        for (i, slide) in host.slides.iter().enumerate() {
            let dirty = host.dirty_parts.contains(&slide.path);
            let changed = *slide != self.shadow[i]
                || dirty != self.shadow_dirty.contains(&slide.path)
                || host.notes_dirty.contains(&slide.path)
                    != self.shadow_notes_dirty.contains(&slide.path);
            let first = cursor;
            let known = if dirty {
                self.ids.get(&slide.path).copied()
            } else {
                None
            };
            let rebuild = changed || (dirty && known.map(|k| k.0) != Some(first));
            if !rebuild {
                if let Some((first_id, used)) = known {
                    cursor += used;
                    ids.insert(slide.path.clone(), (first_id, used));
                }
                continue;
            }
            // This slide's part differs from `V`'s: only a plain slide, written over the same
            // relationships and notes `V` was, can be rebuilt without the rest of the package.
            if slide_paths[i] != slide.path {
                self.miss = Some("slide part renamed");
                return Ok(None);
            }
            if !self.base_plain[i] || !slide_rewrite_is_plain(slide) {
                self.miss = Some("slide rels edited (picture, layout, copy across slides)");
                return Ok(None);
            }
            if self.base_notes[i] != notes_state(host, slide) {
                self.miss = Some("notes edited");
                return Ok(None);
            }
            if !self.src.contains_key(&slide.path) {
                let xml = original_slide_text(original, &slide.path)?;
                self.src.insert(slide.path.clone(), xml);
            }
            let src = &self.src[&slide.path];
            if dirty {
                let (xml, next) = rewrite_plain_slide(original, slide, src, first)?;
                ids.insert(slide.path.clone(), (first, next - first));
                cursor = next;
                parts.push((i, xml));
            } else {
                // Clean again (an undo): the part is the opened one.
                parts.push((i, src.clone()));
            }
        }
        Ok(Some(Plan { parts, ids }))
    }

    /// The view now shows `plan` for `host`. Gives back the parts it shows.
    pub(crate) fn commit(&mut self, host: &PptxHost, plan: Plan) -> Vec<(usize, String)> {
        for (i, _) in &plan.parts {
            self.shadow[*i] = host.slides[*i].clone();
        }
        self.shadow_dirty = host.dirty_parts.clone();
        self.shadow_notes_dirty = host.notes_dirty.clone();
        self.ids = plan.ids;
        self.hits += 1;
        plan.parts
    }
}

/// Parse `plan`'s parts into the slides the view shows, over `pres`. Nothing is installed.
pub(crate) fn parse_plan(
    pres: &mut nitro_xml_pptx::Presentation<'static>,
    plan: &Plan,
) -> Result<Vec<(usize, Slide)>, String> {
    plan.parts
        .iter()
        .map(|(i, xml)| {
            pres.parse_slide_from_xml(*i, xml.clone())
                .map(|slide| (*i, slide))
                .map_err(|e| e.to_string())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use serde_json::json;

    use crate::pptx::PptxState;

    /// One user action, applied the same way to both views.
    enum Op {
        /// Select a shape and put the caret at `1` (or none: shape selected, not editing).
        Select(String, Option<usize>),
        Key(String),
        Chrome(String),
        Raw(String),
        Slide(usize),
        /// Answer the autofit measurement with this height and commit the refits.
        Refit(f64),
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n.max(1) as u64) as usize
        }
    }

    fn read(rel: &str) -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join(rel);
        std::fs::read(&path).unwrap_or_else(|e| panic!("{rel}: {e}"))
    }

    /// Two views of one deck driven by the same edits: `inc` refreshes incrementally, `full`
    /// always rebuilds the package.
    struct Twin {
        inc: PptxState,
        full: PptxState,
        original: Arc<[u8]>,
        edits: usize,
        misses: std::collections::BTreeMap<&'static str, usize>,
        /// A build failure of the incremental refresh is the point of the test.
        expect_errors: bool,
    }

    impl Twin {
        fn open(rel: &str) -> Self {
            let original: Arc<[u8]> = Arc::from(read(rel));
            let open = || {
                let mut state = PptxState::open(Arc::clone(&original)).expect("open");
                state.ensure_edit(&original).expect("ensure_edit");
                state
            };
            Self {
                inc: open(),
                full: open(),
                original,
                edits: 0,
                misses: Default::default(),
                expect_errors: false,
            }
        }

        fn apply(&mut self, op: &Op) {
            let run = |state: &mut PptxState| -> String {
                match op {
                    Op::Select(id, caret) => {
                        state.selected_ids = vec![id.clone()];
                        state.text_caret = None;
                        if let Some(at) = caret {
                            state.set_text_caret(id, *at);
                        }
                        String::new()
                    }
                    Op::Key(k) => format!("{:?}", state.type_key(k, false, false, false, false)),
                    Op::Chrome(id) => format!("{:?}", state.dispatch_chrome(id).map(|_| ())),
                    Op::Raw(spec) => format!("{:?}", state.apply_raw_edit(spec).map(|_| ())),
                    Op::Slide(i) => format!("{:?}", state.set_active_slide(*i)),
                    Op::Refit(h) => {
                        let mut reads = nitro_xml_render::LayoutReadBatch::default();
                        paint_into(state, &mut reads);
                        let (_, kinds, _) = reads.take_requests();
                        let mut values = vec![0.0; kinds.len() * 4];
                        for (i, kind) in kinds.iter().enumerate() {
                            if *kind
                                == nitro_xml_render::measure::LayoutReadKind::ScrollHeight as u8
                            {
                                values[i * 4] = *h;
                            }
                        }
                        reads.set_results(&values).expect("results");
                        paint_into(state, &mut reads);
                        format!("{:?}", state.commit_resolved_refits())
                    }
                }
            };
            let (a, b) = (run(&mut self.inc), run(&mut self.full));
            assert_eq!(a, b, "the two views answered an edit differently");
            if matches!(op, Op::Select(..) | Op::Slide(_)) {
                return;
            }
            self.edits += 1;
            let original = Arc::clone(&self.original);
            let hits = self.inc.incr.as_ref().map_or(0, |i| i.hits);
            self.inc
                .refresh_view(&original)
                .expect("incremental refresh");
            if let Some(i) = self.inc.incr.as_ref().filter(|i| i.hits == hits) {
                *self
                    .misses
                    .entry(i.miss.unwrap_or("not planned"))
                    .or_default() += 1;
            }
            self.full
                .refresh_view_full(&original)
                .expect("full refresh");
            if !self.expect_errors {
                let stats = self.inc.incr_stats();
                assert_eq!(
                    stats.as_ref().map(|s| s.1.clone()),
                    Some(None),
                    "the incremental refresh failed and the full one hid it: {stats:?}"
                );
            }
            self.same(false);
        }

        /// The two views agree on everything a refresh keeps or rebuilds. Slides not parsed yet
        /// in both stay unparsed (they are read lazily from the package behind each view) unless
        /// `all`; one parsed in only one view is skipped.
        fn same(&mut self, all: bool) {
            let n = self.inc.pres.slide_count();
            let shown: Vec<usize> = (0..n)
                .filter(|&i| {
                    all || i == self.inc.active
                        || (self.inc.pres.slide_if_loaded(i).is_some()
                            && self.full.pres.slide_if_loaded(i).is_some())
                })
                .collect();
            let (a, b) = (
                dump(&mut self.inc, &shown, &self.original),
                dump(&mut self.full, &shown, &self.original),
            );
            if a != b {
                let at = a
                    .bytes()
                    .zip(b.bytes())
                    .position(|(x, y)| x != y)
                    .unwrap_or(0);
                let from = at.saturating_sub(120);
                panic!(
                    "incremental view differs from the full refresh at byte {at}\n inc : {}\n full: {}",
                    &a[from..(at + 240).min(a.len())],
                    &b[from..(at + 240).min(b.len())]
                );
            }
        }
    }

    fn paint_with(
        state: &mut PptxState,
        strings: &mut crate::transport::StringTable,
        reads: &mut nitro_xml_render::LayoutReadBatch,
    ) {
        let mut commands = nitro_xml_render::CommandBuffer::new();
        let mut measures = nitro_xml_render::measure::MeasureBatch::default();
        let mut outlines = nitro_xml_render::measure::OutlineBatch::default();
        state.paint(strings, &mut commands, &mut measures, &mut outlines, reads);
    }

    fn paint_into(state: &mut PptxState, reads: &mut nitro_xml_render::LayoutReadBatch) {
        paint_with(state, &mut crate::transport::StringTable::new(), reads);
    }

    fn slide_dump(state: &mut PptxState, i: usize) -> String {
        let slide = state.pres.slide(i).expect("slide");
        format!(
            "{}|{:?}|{:?}|{:?}|{}|{:?}|{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
            slide.path,
            slide.layout_path,
            slide.master_path,
            slide.show_master_shapes,
            slide.has_notes,
            slide.notes_text,
            serde_json::to_string(&slide.elements).expect("elements"),
            slide.other_kinds,
            slide.other_kind_seq,
            slide.background_color,
            slide.background_gradient,
            slide.background_image,
            slide.scheme_colors,
        )
    }

    fn dump(state: &mut PptxState, shown: &[usize], original: &[u8]) -> String {
        let mut out = String::new();
        for &i in shown {
            out.push_str(&format!("slide {i}: {}\n", slide_dump(state, i)));
        }
        let caret = state
            .text_caret
            .as_ref()
            .map(|c| (c.shape_id.clone(), c.offset));
        let history = state.edit.as_ref().map(|e| {
            (
                e.session.history.done().len(),
                e.session.history.undone().len(),
            )
        });
        out.push_str(&format!(
            "active {} selected {:?} caret {:?} history {:?} text_edit {} presenting {} drag {} live {} guides {} \
             pending {} margin {} clip {:?} nudge {} fresh {:?} marks {:?} commits {} measure_return {:?} \
             notes_run {:?} refits {}\n",
            state.active,
            state.selected_ids,
            caret,
            history,
            state.text_edit,
            state.presenting,
            state.drag.is_some(),
            state.live.len(),
            state.guides.len(),
            state.pending_edits.len(),
            state.desk_margin,
            state.text_clip,
            state.clip_nudge,
            state.fresh_box,
            state.refit_marks,
            state.refit_commits,
            state.measure_return,
            state.notes_run,
            state.sp_autofit.pending_refits(state.active),
        ));
        // What the active slide paints, which carries every derived style the view feeds.
        let mut strings = crate::transport::StringTable::new();
        let mut reads = nitro_xml_render::LayoutReadBatch::default();
        paint_with(state, &mut strings, &mut reads);
        out.push_str(&format!(
            "paint {:?}\n",
            (0..strings.len())
                .filter_map(|id| strings.resolve(id))
                .collect::<Vec<_>>()
        ));
        out.push_str(&format!(
            "saved {:?}\n",
            state.save_bytes(original).map(|b| b.len())
        ));
        out
    }

    /// Shapes of the active slide the session owns (not layout decorations) that can be edited.
    fn shapes(state: &mut PptxState) -> Vec<(String, bool)> {
        let active = state.active;
        let Ok(slide) = state.pres.slide(active) else {
            return Vec::new();
        };
        let prefix = slide.path.clone();
        slide
            .elements
            .iter()
            .filter(|e| e.id.starts_with(&prefix))
            .map(|e| (e.id.clone(), e.text.is_some()))
            .collect()
    }

    fn pick(rng: &mut Rng, state: &mut PptxState, text_only: bool) -> Option<String> {
        let all = shapes(state);
        let from: Vec<&(String, bool)> = all.iter().filter(|(_, t)| *t || !text_only).collect();
        (!from.is_empty()).then(|| from[rng.below(from.len())].0.clone())
    }

    /// A random edit as the editor receives it, for the deck as `twin.inc` shows it now.
    fn next_ops(rng: &mut Rng, twin: &mut Twin) -> Vec<Op> {
        let state = &mut twin.inc;
        let slides = state.pres.slide_count();
        let active = state.active;
        let text_len = |state: &mut PptxState, id: &str| -> usize {
            let host = state.host_shape_id(state.active, id);
            state
                .shape_text_on_slide(state.active as u32, &host)
                .map_or(0, |t| t.chars().count())
        };
        let roll = rng.below(100);
        match roll {
            // Typing: put the caret in a text shape, then a few characters.
            0..=34 => {
                let Some(id) = pick(rng, state, true) else {
                    return vec![Op::Slide(rng.below(slides))];
                };
                let at = rng.below(text_len(state, &id) + 1);
                let mut ops = vec![Op::Select(id, Some(at))];
                for _ in 0..1 + rng.below(4) {
                    let ch = ["a", "b", " ", "Z", "\u{e9}", "9"][rng.below(6)];
                    ops.push(Op::Key(ch.to_owned()));
                }
                ops
            }
            35..=44 => {
                let Some(id) = pick(rng, state, true) else {
                    return vec![Op::Slide(rng.below(slides))];
                };
                let at = rng.below(text_len(state, &id) + 1);
                let key = if rng.below(4) == 0 {
                    "Enter"
                } else {
                    "Backspace"
                };
                vec![Op::Select(id, Some(at)), Op::Key(key.to_owned())]
            }
            45..=52 => match pick(rng, state, false) {
                Some(id) => {
                    let cmd = [
                        "home.bold",
                        "home.italic",
                        "home.underline",
                        "home.align-center",
                    ][rng.below(4)];
                    vec![Op::Select(id, None), Op::Chrome(cmd.to_owned())]
                }
                None => vec![Op::Slide(rng.below(slides))],
            },
            53..=62 => match pick(rng, state, false) {
                Some(id) => {
                    let key = ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"][rng.below(4)];
                    vec![
                        Op::Select(id, None),
                        Op::Key(format!("{key}*{}", 1 + rng.below(3))),
                    ]
                }
                None => vec![Op::Slide(rng.below(slides))],
            },
            63..=67 => match pick(rng, state, false) {
                Some(id) => {
                    let spec = json!({"command": "patchShapeGeometry", "slideIndex": active,
                        "elementId": state.host_shape_id(active, &id),
                        "x": 20.0 + rng.below(300) as f64, "y": 20.0 + rng.below(200) as f64,
                        "width": 40.0 + rng.below(400) as f64, "height": 30.0 + rng.below(200) as f64});
                    vec![Op::Raw(spec.to_string())]
                }
                None => vec![Op::Slide(rng.below(slides))],
            },
            68..=71 => {
                let shape_type = ["rect", "ellipse", "heart"][rng.below(3)];
                let spec = json!({"command": "addShape", "slideIndex": active,
                    "shapeType": shape_type,
                    "x": 30.0 + rng.below(300) as f64, "y": 30.0 + rng.below(200) as f64,
                    "width": 80.0 + rng.below(100) as f64, "height": 50.0 + rng.below(100) as f64});
                vec![Op::Raw(spec.to_string())]
            }
            72..=74 => match pick(rng, state, false) {
                Some(id) => vec![Op::Select(id, None), Op::Chrome("home.delete".to_owned())],
                None => vec![Op::Slide(rng.below(slides))],
            },
            // Copy and paste (also onto another slide), duplicate: copies carry their source XML.
            75..=79 => match pick(rng, state, false) {
                Some(id) => {
                    let mut ops = vec![Op::Select(id, None), Op::Chrome("home.copy".to_owned())];
                    if rng.below(2) == 0 {
                        ops.push(Op::Slide(rng.below(slides)));
                    }
                    ops.push(Op::Chrome("home.paste".to_owned()));
                    ops
                }
                None => vec![Op::Slide(rng.below(slides))],
            },
            80..=81 => match pick(rng, state, false) {
                Some(id) => vec![
                    Op::Select(id, None),
                    Op::Chrome("home.duplicate".to_owned()),
                ],
                None => vec![Op::Slide(rng.below(slides))],
            },
            82..=89 => vec![Op::Chrome(
                if rng.below(3) == 0 {
                    "edit.redo"
                } else {
                    "edit.undo"
                }
                .to_owned(),
            )],
            90..=92 => vec![Op::Refit(20.0 + rng.below(300) as f64)],
            93..=95 => {
                let spec = json!({"command": "setNotesText", "slideIndex": active,
                    "text": format!("note {}", rng.below(1000)), "merge": rng.below(2) == 0});
                vec![Op::Raw(spec.to_string())]
            }
            96..=98 => vec![Op::Slide(rng.below(slides))],
            // A slide-list edit: from here on every refresh is the full one.
            _ => vec![Op::Chrome(
                ["insert.slide", "insert.text-box", "insert.move-slide-down"][rng.below(3)]
                    .to_owned(),
            )],
        }
    }

    // Catches: a slide's new shape ids going stale when an earlier slide gains or loses new shapes (a
    // save numbers them in slide order from one past the largest id of the opened package).
    #[test]
    fn incremental_refresh_renumbers_later_slides_when_an_earlier_slide_gains_shapes() {
        let mut twin = Twin::open("fixtures/generated/pptx/slides_10.pptx");
        let add = |slide: usize, x: f64| {
            Op::Raw(
                json!({"command": "addShape", "slideIndex": slide, "shapeType": "rect",
                    "x": x, "y": 30.0, "width": 90.0, "height": 40.0})
                .to_string(),
            )
        };
        for op in [
            Op::Slide(3),
            add(3, 10.0),
            add(3, 20.0),
            Op::Slide(1),
            add(1, 30.0),
            add(1, 40.0),
            add(1, 50.0),
            Op::Slide(3),
            add(3, 60.0),
            Op::Slide(1),
            Op::Chrome("edit.undo".to_owned()),
            Op::Chrome("edit.undo".to_owned()),
            Op::Chrome("edit.undo".to_owned()),
        ] {
            twin.apply(&op);
        }
        twin.same(true);
        let hits = twin.inc.incr.as_ref().map_or(0, |i| i.hits);
        assert!(
            hits >= 8,
            "only {hits} refreshes were incremental: {:?}",
            twin.misses
        );
    }

    // Catches: every edit after Design > Slide Size or a Colors/Fonts variant paying the full
    // refresh (save and reopen the whole deck) until the deck is reopened, and an incremental
    // view after them that differs from the full one (a slide rebuilt over the unscaled package).
    #[test]
    fn edits_after_slide_size_and_variants_refresh_incrementally() {
        let mut twin = Twin::open("demo/samples/deck.pptx");
        let typed = |twin: &mut Twin, chars: &[&str]| {
            let id = shapes(&mut twin.inc)
                .into_iter()
                .find(|(_, text)| *text)
                .expect("a text shape")
                .0;
            twin.apply(&Op::Select(id, Some(0)));
            for c in chars {
                twin.apply(&Op::Key((*c).to_owned()));
            }
        };
        let hits = |twin: &Twin| twin.inc.incr.as_ref().map_or(0, |i| i.hits);
        for design in [
            r#"design.slide-size={"size":"4:3","scale":"fit"}"#,
            r#"design.colors={"scheme":"Green"}"#,
            r#"design.fonts={"scheme":"Georgia"}"#,
        ] {
            twin.apply(&Op::Chrome(design.to_owned()));
            let before = hits(&twin);
            typed(&mut twin, &["a", "b", "c"]);
            assert_eq!(hits(&twin), before + 3, "{design}: {:?}", twin.misses);
            twin.apply(&Op::Raw(
                json!({"command": "addShape", "slideIndex": twin.inc.active, "shapeType": "rect",
                    "x": 40.0, "y": 40.0, "width": 90.0, "height": 40.0})
                .to_string(),
            ));
            assert_eq!(hits(&twin), before + 4, "{design}: {:?}", twin.misses);
        }
        // Undo back past the variants and the resize: the deck goes back to its own design.
        for _ in 0..9 {
            twin.apply(&Op::Chrome("edit.undo".to_owned()));
        }
        typed(&mut twin, &["z"]);
        twin.same(true);
    }

    // Catches: a failed incremental build (a slide source that does not rewrite, or a slide that does
    // not parse) leaving the view stale, hiding behind the fallback, or leaving the incremental
    // state unusable so every later edit pays the full refresh.
    #[test]
    fn a_failed_incremental_build_falls_back_is_counted_and_the_next_edit_is_incremental_again() {
        let broken = [
            // Does not parse as XML: fails while the slide is rewritten.
            "<not xml".to_owned(),
            // Rewrites, but is no slide: fails while the rewritten slide is parsed.
            r#"<p:notSld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree/></p:cSld></p:notSld>"#.to_owned(),
        ];
        for bad in broken {
            let mut twin = Twin::open("demo/samples/deck.pptx");
            let id = shapes(&mut twin.inc)
                .into_iter()
                .find(|(_, text)| *text)
                .expect("a text shape")
                .0;
            let key = |c: &str| Op::Key(c.to_owned());
            twin.apply(&Op::Select(id, Some(0)));
            twin.apply(&key("a"));
            let hits = twin.inc.incr.as_ref().map_or(0, |i| i.hits);
            assert_eq!(hits, 1, "{:?}", twin.misses);
            let path = twin.inc.pres.slide_paths()[0].clone();
            twin.expect_errors = true;
            twin.inc
                .incr
                .as_mut()
                .expect("incr")
                .src
                .insert(path, bad.clone());
            // The full refresh serves the edit (the twins still agree) and the failure is kept.
            twin.apply(&key("b"));
            let (counts, last) = twin.inc.incr_stats().expect("stats");
            assert_eq!(counts, (1, 0, 1), "{bad}");
            assert!(last.is_some(), "the failure reason is kept");
            // The next edit starts clean: incremental again, no new error.
            twin.apply(&key("c"));
            let (counts, _) = twin.inc.incr_stats().expect("stats");
            assert_eq!(counts, (2, 0, 1), "{bad}");
            twin.same(true);
        }
    }

    fn run_script(rel: &str, seed: u64, steps: usize, structure: bool) -> (u32, usize) {
        let mut twin = Twin::open(rel);
        let mut rng = Rng(seed);
        for _ in 0..steps {
            // Structural edits are the last 1%: leave them out of runs that must stay incremental.
            let ops = loop {
                let ops = next_ops(&mut rng, &mut twin);
                let structural = ops.iter().any(|op| {
                    matches!(op, Op::Chrome(c) if c == "insert.slide" || c == "insert.move-slide-down")
                });
                if structure || !structural {
                    break ops;
                }
            };
            for op in &ops {
                twin.apply(op);
            }
        }
        twin.same(true);
        assert_eq!(
            twin.inc.incr_stats().map(|s| s.1),
            Some(None),
            "the incremental refresh failed in a script"
        );
        (twin.inc.incr.as_ref().map_or(0, |i| i.hits), twin.edits)
    }

    // Catches: an incremental view refresh that shows anything but what the full refresh (save
    // the package, open it again) shows: stale or double-numbered shape ids on a slide that
    // follows another edited slide, notes, layout or picture rels read from the wrong package,
    // an undo that leaves a slide on its edited XML, or selection and caret state dropped.
    #[test]
    fn incremental_refresh_matches_the_full_refresh_over_random_edit_scripts() {
        let mut served = 0;
        for (rel, seeds) in [
            ("demo/samples/deck.pptx", vec![2u64, 3]),
            ("fixtures/generated/pptx/slides_10.pptx", vec![4]),
            (
                "fixtures/real/pptx/python-pptx-ph-populated-placeholders.pptx",
                vec![14],
            ),
            ("fixtures/real/pptx/python-pptx-shp-shapes.pptx", vec![16]),
        ] {
            for seed in seeds {
                let (hits, _edits) =
                    run_script(rel, seed.wrapping_mul(0x9E37_79B9_7F4A_7C15), 45, false);
                served += hits;
            }
        }
        assert!(
            served > 120,
            "the incremental path was taken only {served} times"
        );
        // Slide-list edits fall back to the full refresh and stay equal.
        run_script(
            "demo/samples/deck.pptx",
            21u64.wrapping_mul(0x9E37_79B9_7F4A_7C15),
            45,
            true,
        );
    }
}
