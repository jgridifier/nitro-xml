// SPDX-License-Identifier: MIT
//! Empty-placeholder prompts ("Click to add title") for the editor, as PowerPoint shows them in Normal view.
//!
//! This is chrome, like the selection outline: it is painted into the overlay layer (a `.pptx-overlay`
//! sibling of the slide), only for an editable deck that is not in Slide Show. It is never part of the
//! slide's own paint, the saved file, a rail thumbnail (the live-thumbnail clone skips `.pptx-overlay`),
//! a print or export render, or a read-only viewer.

use super::context::{PaintContext, StringIntern};
use super::dom::{create_child, position_box, set_attr, set_style};
use super::selection::SelectionBox;
use super::text::{paint_text_body, TextBodyPaint};
use crate::presentation::Slide;
use crate::slide::DumpElement;

/// Muted grey of the prompt text and the dashed outline (PowerPoint draws both light and neutral).
const PROMPT_TEXT: &str = "#888888";
const PROMPT_OUTLINE: &str = "#b8b8b8";

/// Placeholder types that never show a prompt: header, footer, date and slide number carry fields or
/// are filled in by Header & Footer, so an empty one stays blank in PowerPoint.
pub(crate) fn prompt_applies(type_: Option<&str>) -> bool {
    !matches!(type_, Some("hdr" | "ftr" | "dt" | "sldnum"))
}

/// PowerPoint's own prompt for a placeholder type (lower-cased as parsed); `None` draws the outline only.
pub(crate) fn default_prompt(type_: Option<&str>) -> Option<&'static str> {
    match type_ {
        Some("title" | "ctrtitle") => Some("Click to add title"),
        Some("subtitle") => Some("Click to add subtitle"),
        None | Some("body" | "obj") => Some("Click to add text"),
        Some("pic") => Some("Click icon to add picture"),
        Some("chart") => Some("Click icon to add chart"),
        Some("tbl") => Some("Click icon to add table"),
        Some("dgm") => Some("Click icon to add SmartArt graphic"),
        Some("media") => Some("Click icon to add media"),
        Some("clipart") => Some("Click icon to add clip art"),
        Some(_) => None,
    }
}

/// True when the slide has an empty placeholder to mark.
pub fn any(slide: &Slide) -> bool {
    slide.elements.iter().any(|el| el.empty_placeholder)
}

/// Dashed outline and prompt for every empty placeholder of `slide`, as children of the overlay `layer`.
/// The prompt of the shape whose text is being edited is kept in place but hidden (`data-state=hidden`),
/// so the caret can sit where the first typed letter will land; a shape mid-drag shows its outline only.
pub fn paint<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    layer: u32,
    slide: &Slide,
    selected: &[String],
    live: &[SelectionBox],
    text_edit: bool,
) {
    let scale = ctx.scale.max(f64::EPSILON);
    for el in slide.elements.iter().filter(|el| el.empty_placeholder) {
        let live_box = live.iter().find(|l| l.id == el.id);
        let (x, y, w, h, rot) = match live_box {
            Some(b) => (b.x, b.y, b.width, b.height, b.rotation),
            None => (el.x, el.y, el.width, el.height, el.rotation.unwrap_or(0.0)),
        };
        let id = create_child(ctx, layer, "div");
        position_box(ctx, id, x, y, w, h);
        set_attr(ctx, id, "class", "pptx-ph-box");
        set_attr(ctx, id, "data-ph-for", &el.id);
        set_attr(ctx, id, "aria-hidden", "true");
        set_style(
            ctx,
            id,
            "border",
            &format!("{:.3}px dashed {PROMPT_OUTLINE}", 1.0 / scale),
        );
        set_style(ctx, id, "pointer-events", "none");
        set_style(ctx, id, "z-index", "5");
        if rot.abs() > f64::EPSILON {
            set_style(ctx, id, "transform", &format!("rotate({rot}deg)"));
        }
        if live_box.is_some() {
            continue;
        }
        let Some(prompt) = el
            .custom_prompt
            .as_deref()
            .or_else(|| default_prompt(el.placeholder_type.as_deref()))
        else {
            continue;
        };
        let editing = text_edit && selected.len() == 1 && selected[0] == el.id;
        paint_prompt(ctx, id, el, prompt, editing);
    }
}

/// The prompt text laid out with the placeholder's own text body (inset, anchor, font, size, alignment).
fn paint_prompt<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    parent: u32,
    el: &DumpElement,
    prompt: &str,
    hidden: bool,
) {
    let wrap = create_child(ctx, parent, "div");
    set_attr(ctx, wrap, "class", "pptx-ph-prompt");
    set_attr(
        ctx,
        wrap,
        "data-state",
        if hidden { "editing" } else { "idle" },
    );
    set_style(ctx, wrap, "position", "absolute");
    set_style(ctx, wrap, "inset", "0");
    set_style(ctx, wrap, "overflow", "hidden");
    set_style(ctx, wrap, "pointer-events", "none");
    set_style(ctx, wrap, "user-select", "none");
    // Upstream's editor-stage hint is `#888888` at half opacity (`placeholder-prompt.ts`).
    set_style(ctx, wrap, "opacity", "0.5");
    if hidden {
        set_style(ctx, wrap, "visibility", "hidden");
    }
    let mut paint = TextBodyPaint::from_element(el);
    paint.paragraphs = None;
    paint.text_color = Some(PROMPT_TEXT);
    paint.text_shadow = None;
    paint.text_stroke_width_px = None;
    paint.text_stroke_color = None;
    paint.text_warp_preset = None;
    paint_text_body(ctx, wrap, prompt, paint);
}
