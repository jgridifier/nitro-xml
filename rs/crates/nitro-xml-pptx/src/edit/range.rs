// SPDX-License-Identifier: MIT
//! Formatting a range of one shape's text: character formatting on the characters a selection covers, and paragraph
//! alignment on the paragraphs it touches.
//!
//! Offsets are code points of the shape's flat text, the unit the caret uses: paragraphs are joined by one `\n`, a
//! line break (`a:br`) and a field (`a:fld`) are one code point each.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use super::host::{EditableElement, PptxHost, TextStylePatch};
use super::shapes::{
    arg_bool_opt, arg_f64_opt, arg_id, arg_str, arg_u32, arg_u32_opt, host_mut, map_err,
    TextSegmentSnap,
};
use crate::editor::step_shape_font_px;

/// Which way Grow Font / Shrink Font steps each run's size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontStep {
    Grow,
    Shrink,
}

fn is_separator(seg: &TextSegmentSnap) -> bool {
    seg.is_paragraph_break || (seg.text == "\n" && !seg.is_line_break)
}

/// Whether the segment is run text a character format applies to (not a break, a separator or a field).
fn is_styled_text(seg: &TextSegmentSnap) -> bool {
    !is_separator(seg)
        && !seg.is_list_marker
        && !seg.is_line_break
        && seg.field.is_none()
        && !seg.text.is_empty()
}

/// Code points the segment takes in the flat text. A list marker takes none: the caret never counts it (it is drawn,
/// not typed), so the offsets a selection carries skip it.
fn width(seg: &TextSegmentSnap) -> usize {
    if seg.is_list_marker {
        0
    } else if is_separator(seg) || seg.is_line_break || seg.field.is_some() {
        1
    } else {
        seg.text.chars().count()
    }
}

/// How many code points the shape's flat text has.
pub fn text_len(el: &EditableElement) -> usize {
    el.text_segments.iter().map(width).sum()
}

fn check_range(el: &EditableElement, from: usize, to: usize) -> Result<(), String> {
    let total = text_len(el);
    if from > to || to > total {
        return Err(format!(
            "text range {from}..{to} is outside the shape's {total} code points"
        ));
    }
    Ok(())
}

/// Whether every run the range `from..to` covers satisfies `has` (what a toggle such as Bold reads: all on turns off,
/// anything else turns on). `false` when the range covers no run text.
pub fn range_all(
    el: &EditableElement,
    from: usize,
    to: usize,
    has: impl Fn(&TextSegmentSnap) -> bool,
) -> Result<bool, String> {
    check_range(el, from, to)?;
    let mut pos = 0;
    let mut any = false;
    for seg in &el.text_segments {
        let (start, end) = (pos, pos + width(seg));
        pos = end;
        if is_styled_text(seg) && start < to && end > from {
            any = true;
            if !has(seg) {
                return Ok(false);
            }
        }
    }
    Ok(any)
}

/// Record on every segment which run of the opened package it came from, so a run split in two still finds its
/// `a:rPr` (and the runs after it do not slide onto their neighbour's) when the shape is written.
fn stamp_run_sources(el: &mut EditableElement) {
    let paragraphs = 1 + el.text_segments.iter().filter(|s| is_separator(s)).count();
    let mapped = el.para_src.len() == paragraphs;
    let (mut para, mut run) = (0usize, 0usize);
    for seg in &mut el.text_segments {
        if is_separator(seg) {
            para += 1;
            run = 0;
            continue;
        }
        if seg.is_list_marker {
            continue;
        }
        let origin = if mapped { el.para_src[para] } else { para };
        seg.src.get_or_insert((origin, run));
        run += 1;
    }
}

/// Split the runs at both edges of `from..to` and return the indices of the segments that are exactly the range's
/// run text. A run cut in two keeps its formatting on both sides, and only the first piece keeps the paragraph's
/// properties.
pub fn isolate_range(
    el: &mut EditableElement,
    from: usize,
    to: usize,
) -> Result<Vec<usize>, String> {
    check_range(el, from, to)?;
    let mut pos = 0;
    let mut splits = false;
    for seg in &el.text_segments {
        let (start, end) = (pos, pos + width(seg));
        pos = end;
        if is_styled_text(seg) && ((start < from && from < end) || (start < to && to < end)) {
            splits = true;
        }
    }
    if splits {
        stamp_run_sources(el);
    }
    let mut out: Vec<TextSegmentSnap> = Vec::with_capacity(el.text_segments.len() + 2);
    let mut hit = Vec::new();
    let mut pos = 0;
    for seg in std::mem::take(&mut el.text_segments) {
        let (start, end) = (pos, pos + width(&seg));
        pos = end;
        if !is_styled_text(&seg) || end <= from || start >= to {
            out.push(seg);
            continue;
        }
        let chars: Vec<char> = seg.text.chars().collect();
        let cut_a = from.saturating_sub(start);
        let cut_b = to.min(end) - start;
        let mut first = true;
        for (lo, hi, inside) in [
            (0, cut_a, false),
            (cut_a, cut_b, true),
            (cut_b, chars.len(), false),
        ] {
            if lo >= hi {
                continue;
            }
            let mut piece = seg.clone();
            piece.text = chars[lo..hi].iter().collect();
            if !first {
                piece.align = None;
                piece.bullet_info = None;
                piece.indent_left_emu = None;
                piece.level = None;
                piece.line_spacing_pct = None;
            }
            first = false;
            if inside {
                hit.push(out.len());
            }
            out.push(piece);
        }
    }
    el.text_segments = out;
    Ok(hit)
}

/// Apply a character format to the run text of `from..to`. `step` moves each run's own size one Office step; a run
/// with no authored size starts from the shape's (`fallback_px`).
pub fn style_range(
    el: &mut EditableElement,
    from: usize,
    to: usize,
    patch: &TextStylePatch<'_>,
    step: Option<FontStep>,
) -> Result<(), String> {
    if !super::text::has_text_properties(el) {
        return Err("setShapeRangeStyle: element has no text".into());
    }
    let fallback_px = el.text_style.as_ref().and_then(|s| s.font_size);
    let hit = isolate_range(el, from, to)?;
    if hit.is_empty() {
        return Err(format!(
            "setShapeRangeStyle: the range {from}..{to} covers no text"
        ));
    }
    for i in hit {
        let seg = &mut el.text_segments[i];
        if let Some(v) = patch.bold {
            seg.bold = v;
        }
        if let Some(v) = patch.italic {
            seg.italic = v;
        }
        if let Some(v) = patch.underline {
            seg.underline = v;
        }
        if let Some(v) = patch.strike {
            seg.strike = v;
        }
        if let Some(v) = patch.double_strike {
            seg.double_strike = v;
        }
        if let Some(v) = patch.small_caps {
            seg.small_caps = v;
        }
        if let Some(v) = patch.all_caps {
            seg.all_caps = v;
        }
        if let Some(v) = patch.baseline {
            seg.baseline = (v != 0).then_some(v);
        }
        if let Some(v) = patch.typeface {
            seg.typeface = Some(v.to_owned());
        }
        if let Some(v) = patch.color {
            seg.color = Some(v.to_owned());
        }
        if let Some(v) = patch.font_size {
            seg.font_size = Some(v);
        }
        if let Some(step) = step {
            seg.font_size = Some(step_shape_font_px(
                seg.font_size.or(fallback_px),
                step == FontStep::Grow,
            ));
        }
    }
    Ok(())
}

/// Align the paragraphs `from..=to` (all of them when none is named).
pub fn align_paragraphs(
    el: &mut EditableElement,
    from: Option<u32>,
    to: Option<u32>,
    align: &str,
) -> Result<(), String> {
    if !matches!(
        align,
        "left" | "center" | "right" | "justify" | "justLow" | "dist" | "thaiDist"
    ) {
        return Err(format!("setShapeParagraphAlign align {align}"));
    }
    if !super::text::has_text_properties(el) {
        return Err("setShapeParagraphAlign: element has no text".into());
    }
    if el.text_segments.is_empty() {
        el.text_segments.push(TextSegmentSnap::default());
    }
    // Each paragraph's first segment carries its properties; an empty paragraph gets a placeholder segment for it.
    for range in super::text::paragraph_ranges(&el.text_segments)
        .into_iter()
        .rev()
    {
        if range.is_empty() {
            el.text_segments
                .insert(range.start, TextSegmentSnap::default());
        }
    }
    let firsts: Vec<usize> = super::text::paragraph_ranges(&el.text_segments)
        .into_iter()
        .map(|r| r.start)
        .collect();
    let (lo, hi) = match (from, to) {
        (Some(f), Some(t)) => (f as usize, t as usize),
        (None, None) => (0, firsts.len() - 1),
        _ => return Err("fromParagraph and toParagraph go together".into()),
    };
    if lo > hi || hi >= firsts.len() {
        return Err(format!(
            "paragraphs {lo}..={hi} are outside the shape's {} paragraph(s)",
            firsts.len()
        ));
    }
    for &i in &firsts[lo..=hi] {
        el.text_segments[i].align = Some(align.to_owned());
    }
    Ok(())
}

fn range_args(args: &Value) -> Result<(usize, usize), EditError> {
    let get = |key: &str| {
        args.get(key)
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| EditError::Other {
                message: format!("setShapeRangeStyle: `{key}` must be a code point offset"),
            })
    };
    Ok((get("from")?, get("to")?))
}

fn cs(label: &str) -> ChangeSet {
    ChangeSet::new(ChangeKind::Format, label)
}

pub fn register_range_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("setShapeRangeStyle", "setShapeRangeStyle").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let (from, to) = range_args(args)?;
            let step = match args.get("fontStep").and_then(Value::as_str) {
                None => None,
                Some("grow") => Some(FontStep::Grow),
                Some("shrink") => Some(FontStep::Shrink),
                Some(other) => {
                    return Err(EditError::Other {
                        message: format!(
                            "setShapeRangeStyle: fontStep `{other}` is not grow or shrink"
                        ),
                    })
                }
            };
            let color = args.get("color").and_then(Value::as_str);
            let typeface = args.get("typeface").and_then(Value::as_str);
            let patch = TextStylePatch {
                bold: arg_bool_opt(args, "bold"),
                italic: arg_bool_opt(args, "italic"),
                font_size: arg_f64_opt(args, "fontSize"),
                color,
                underline: arg_bool_opt(args, "underline"),
                strike: arg_bool_opt(args, "strike"),
                double_strike: arg_bool_opt(args, "doubleStrike"),
                small_caps: arg_bool_opt(args, "smallCaps"),
                all_caps: arg_bool_opt(args, "allCaps"),
                baseline: args
                    .get("baseline")
                    .and_then(Value::as_i64)
                    .and_then(|n| i32::try_from(n).ok()),
                typeface,
            };
            h.style_range(
                slide,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                from,
                to,
                &patch,
                step,
            )
            .map_err(map_err)?;
            Ok(cs("setShapeRangeStyle"))
        }),
    );
    // The paragraph form of `setShapeParagraphAlign`: `fromParagraph` / `toParagraph`, or every paragraph.
    registry.register(
        Command::stub("setShapeParagraphsAlign", "setShapeParagraphsAlign").with_runner(
            |host, args| {
                let h = host_mut(host)?;
                let slide = arg_u32(args, "slideIndex")?;
                let align = arg_str(args, "align")?.to_owned();
                h.align_paragraphs(
                    slide,
                    arg_id(args),
                    arg_u32_opt(args, "elementIndex"),
                    arg_u32_opt(args, "fromParagraph"),
                    arg_u32_opt(args, "toParagraph"),
                    &align,
                )
                .map_err(map_err)?;
                Ok(cs("setShapeParagraphsAlign"))
            },
        ),
    );
}

impl PptxHost {
    #[allow(clippy::too_many_arguments)]
    pub fn style_range(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        from: usize,
        to: usize,
        patch: &TextStylePatch<'_>,
        step: Option<FontStep>,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            style_range(&mut slide.elements[idx], from, to, patch, step)?;
        }
        self.touch(slide_index)
    }

    pub fn align_paragraphs(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        from: Option<u32>,
        to: Option<u32>,
        align: &str,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let idx = Self::resolve_index(slide, element_id, element_index)?;
            align_paragraphs(&mut slide.elements[idx], from, to, align)?;
        }
        self.touch(slide_index)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::editor::PptxEditor;

    const DECK: &[u8] = include_bytes!("../../../../../fixtures/real/pptx/poi-60810.pptx");

    /// poi-60810 slide 1: the body has twelve paragraphs, "Purpose: " first, three of them at list level 1.
    fn open_body(bytes: &[u8]) -> (PptxEditor, String) {
        let mut ed = PptxEditor::open(bytes).expect("open");
        let id = ed.session.host.slides[0]
            .elements
            .iter()
            .find(|e| {
                e.text_segments
                    .first()
                    .is_some_and(|s| s.text.starts_with("Purpose"))
            })
            .expect("body")
            .id
            .clone();
        ed.select_elements(vec![id.clone()]);
        (ed, id)
    }

    fn body<'a>(ed: &'a PptxEditor, id: &str) -> &'a EditableElement {
        ed.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.id == id)
            .expect("shape")
    }

    fn pt(px: f64) -> f64 {
        (px * 72.0 / 96.0 * 100.0).round() / 100.0
    }

    /// `(text, size in points)` of every run with text.
    fn sizes(el: &EditableElement) -> Vec<(String, Option<f64>)> {
        el.text_segments
            .iter()
            .filter(|s| is_styled_text(s))
            .map(|s| (s.text.clone(), s.font_size.map(pt)))
            .collect()
    }

    /// The first segment of each paragraph, which carries its properties.
    fn firsts(el: &EditableElement) -> Vec<&TextSegmentSnap> {
        super::super::text::paragraph_ranges(&el.text_segments)
            .into_iter()
            .map(|r| &el.text_segments[r.start])
            .collect()
    }

    fn reopened(ed: &mut PptxEditor) -> (PptxEditor, String) {
        let saved = ed.save().expect("save");
        open_body(&saved)
    }

    #[test]
    fn catches_grow_and_shrink_font_on_a_selection_stepping_the_whole_shape() {
        // Catches: Increase / Decrease Font Size with some text selected stepping the whole shape (the old shape-level
        // step), and with nothing selected stepping only the first run, so the runs the user did not select change or
        // the ones they did not skip stay behind.
        let (mut ed, id) = open_body(DECK);
        let before = sizes(body(&ed, &id));
        assert_eq!(before[0], ("Purpose: ".to_owned(), Some(16.0)));
        // "Purpose" selected: only that word steps, 16 -> 18.
        ed.dispatch_command("home.grow-font", &json!({ "rangeFrom": 0, "rangeTo": 7 }))
            .expect("grow");
        let grown = sizes(body(&ed, &id));
        assert_eq!(grown[0], ("Purpose".to_owned(), Some(18.0)));
        assert_eq!(grown[1], (": ".to_owned(), Some(16.0)));
        assert_eq!(
            grown[2..],
            before[1..],
            "runs outside the selection are untouched"
        );
        // It survives a save: the split run is two runs in the file.
        let (again, id2) = reopened(&mut ed);
        assert_eq!(sizes(body(&again, &id2))[..2], grown[..2]);
        // A step down from 18 lands on 16 again.
        ed.dispatch_command("home.shrink-font", &json!({ "rangeFrom": 0, "rangeTo": 7 }))
            .expect("shrink");
        assert_eq!(sizes(body(&ed, &id))[0], ("Purpose".to_owned(), Some(16.0)));
        // The shape selected, no text selection: every run steps by its own size (16 -> 18, 14 -> 16, 12 -> 14).
        let split = sizes(body(&ed, &id));
        ed.dispatch_command("home.grow-font", &Value::Null)
            .expect("grow all");
        let all = sizes(body(&ed, &id));
        let stepped: Vec<Option<f64>> = all.iter().map(|(_, s)| *s).collect();
        assert_eq!(all.len(), split.len(), "no run was split or lost");
        for ((text, was), now) in split.iter().zip(&stepped) {
            let want = match was {
                Some(16.0) => Some(18.0),
                Some(14.0) => Some(16.0),
                Some(12.0) => Some(14.0),
                other => panic!("run {text:?} has unexpected size {other:?}"),
            };
            assert_eq!(*now, want, "run {text:?}");
        }
    }

    #[test]
    fn catches_a_format_on_part_of_a_run_lost_on_save_or_not_toggling_off() {
        // Catches: Bold on some characters of a run changing only the model (the split run saved as one run, so the
        // reopened file has no bold word), and a second Bold on the same word turning it on again instead of off.
        let (mut ed, id) = open_body(DECK);
        let range = json!({ "rangeFrom": 0, "rangeTo": 7 });
        ed.dispatch_command("home.bold", &range).expect("bold");
        let (again, id2) = reopened(&mut ed);
        let runs: Vec<(String, bool)> = body(&again, &id2)
            .text_segments
            .iter()
            .filter(|s| is_styled_text(s))
            .take(2)
            .map(|s| (s.text.clone(), s.bold))
            .collect();
        assert_eq!(
            runs,
            vec![("Purpose".to_owned(), true), (": ".to_owned(), false)]
        );
        ed.dispatch_command("home.bold", &range).expect("unbold");
        assert!(body(&ed, &id).text_segments.iter().all(|s| !s.bold));
    }

    #[test]
    fn catches_paragraph_commands_reaching_only_the_first_paragraph_of_a_selection() {
        // Catches: Center and Increase List Level acting on paragraph 1 (the old `paragraphIndex: 0`) or on a single
        // paragraph when the selection spans several, and Center rewriting the first paragraph's pPr from a later one.
        let (mut ed, id) = open_body(DECK);
        let span = json!({ "fromParagraph": 5, "toParagraph": 7 });
        ed.dispatch_command("home.align-center", &span)
            .expect("center");
        ed.dispatch_command("home.indent", &span).expect("indent");
        let (again, id2) = reopened(&mut ed);
        let paras = firsts(body(&again, &id2));
        assert_eq!(paras.len(), 12);
        let aligned: Vec<bool> = paras
            .iter()
            .map(|s| s.align.as_deref() == Some("center"))
            .collect();
        assert_eq!(
            aligned,
            (0..12).map(|i| (5..=7).contains(&i)).collect::<Vec<_>>()
        );
        let levels: Vec<u8> = paras.iter().map(|s| s.level.unwrap_or(0)).collect();
        assert_eq!(levels, vec![0, 0, 0, 0, 0, 2, 2, 2, 0, 0, 0, 0]);
        // The shape selected with no paragraph named: all of its paragraphs.
        ed.dispatch_command("home.align-right", &Value::Null)
            .expect("right");
        assert!(firsts(body(&ed, &id))
            .iter()
            .all(|s| s.align.as_deref() == Some("right")));
    }

    #[test]
    fn catches_partial_run_format_in_a_bulleted_paragraph_failing_the_save() {
        // Catches: Bold or Grow Font on part of a run in a paragraph whose list marker segment is in the model failing
        // the save with "runs were written for N text segments" (the marker is a segment but never a run), or the
        // bullet / the other runs' formatting being lost.
        let (mut ed, id) = open_body(DECK);
        ed.session
            .host
            .set_bullets(0, Some(&id), None, "bullet", Some(0), Some(0))
            .expect("bullets");
        let el = body(&ed, &id);
        assert!(
            el.text_segments.iter().any(|s| s.is_list_marker),
            "a list marker segment"
        );
        let before = el
            .text_segments
            .iter()
            .filter(|s| is_styled_text(s))
            .count();
        // The marker is drawn, not typed, so it has no offsets: "Purp" is 0..4 of the flat text.
        let range = json!({ "rangeFrom": 0, "rangeTo": 4 });
        ed.dispatch_command("home.bold", &range).expect("bold");
        ed.dispatch_command("home.grow-font", &range).expect("grow");
        let saved = ed.save().expect("save with a bulleted partial format");
        let again = PptxEditor::open(&saved).expect("reopen");
        let el = again.session.host.slides[0]
            .elements
            .iter()
            .find(|e| e.text_segments.iter().any(|s| s.text == "Purp"))
            .expect("body");
        let first =
            &el.text_segments[super::super::text::paragraph_ranges(&el.text_segments)[0].start];
        assert!(first.bullet_info.is_some(), "the bullet survived the save");
        let runs: Vec<&TextSegmentSnap> = el
            .text_segments
            .iter()
            .filter(|s| is_styled_text(s))
            .collect();
        let purp = runs.iter().find(|s| s.text == "Purp").expect("Purp run");
        assert!(purp.bold);
        assert_eq!(purp.font_size.map(pt), Some(18.0));
        let rest = runs
            .iter()
            .find(|s| s.text == "ose: ")
            .expect("rest of the run");
        assert!(!rest.bold);
        assert_eq!(rest.font_size.map(pt), Some(16.0));
        assert_eq!(runs.len(), before + 1, "one run split into two, none lost");
    }
}
