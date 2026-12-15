// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/pptx/dom/slide-stage.ts and
// src/ui/src/pptx/render/slide-background.ts (plus reading-surface aria attrs for #42);
// changes in PROVENANCE.md.

use super::context::{PaintContext, StringIntern};
use super::dispatch::paint_element;
use super::dom::{format_scale, set_attr, set_style, stage_root_styles};
use super::placeholder;
use super::placeholder_prompt;
use super::selection;
use crate::presentation::Slide;
use crate::slide::DumpElement;

const STAGE_ROOT_ID: u32 = 1;
/// Flex item that gives the scaled slide its real layout size, desk margin and auto-centring.
const STAGE_FRAME_ID: u32 = 0x7fff_fff0;
/// Selection chrome (outlines, handles, guides, marquee): a sibling of the slide inside the frame, so
/// the slide's `overflow: hidden` cannot clip handles of a shape that overhangs the slide edge.
const OVERLAY_LAYER_ID: u32 = 0x7fff_ffe0;
/// Wrappers of the shapes being dragged (`LIVE_WRAPPER_BASE + slide element index`); fixed ids keep the
/// ids of every other node the same as in a frame without a drag.
const LIVE_WRAPPER_BASE: u32 = 0x7fff_f000;

#[allow(clippy::too_many_arguments)]
pub fn paint_slide_stage<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    slide: &Slide,
    selected: &[String],
    live: &[selection::SelectionBox],
    copy: bool,
    chrome: selection::Chrome,
    guides: &[selection::Guide],
    marquee: Option<(f64, f64, f64, f64)>,
) {
    paint_stage_frame(ctx);
    stage_root_styles(
        ctx.buffer,
        ctx.intern,
        STAGE_ROOT_ID,
        STAGE_FRAME_ID,
        ctx.view_margin > 0.0,
        ctx.canvas_w,
        ctx.canvas_h,
        ctx.scale,
        slide.background_color.as_deref(),
        slide.background_gradient.as_deref(),
        slide.background_image.as_deref(),
    );
    // Reading-surface a11y (upstream slide-stage.ts when reading/interactive).
    set_attr(ctx, STAGE_ROOT_ID, "role", "region");
    set_attr(ctx, STAGE_ROOT_ID, "aria-roledescription", "slide");
    let label = slide_label(
        ctx.slide_index,
        ctx.slide_count,
        ctx.field_ctx.slide_title.as_deref(),
    );
    set_attr(ctx, STAGE_ROOT_ID, "aria-label", &label);
    for (i, el) in slide.elements.iter().enumerate() {
        // A shape mid-drag is painted as usual inside a zero-size wrapper that carries the preview
        // transform; the commit repaints it at its new geometry without the wrapper in the same frame.
        // A copy drag leaves the shape alone: its copies are painted after everything else (below).
        let live_box = live.iter().find(|l| l.id == el.id).filter(|_| !copy);
        paint_live(ctx, el, i, live_box);
    }
    for (i, kind) in slide.other_kinds.iter().enumerate() {
        placeholder::paint_other_kind(ctx, kind, i, STAGE_ROOT_ID, ctx.canvas_w, ctx.canvas_h);
    }
    if copy {
        for (i, el) in slide.elements.iter().enumerate() {
            if let Some(l) = live.iter().find(|l| l.id == el.id) {
                paint_live(ctx, el, i, Some(l));
            }
        }
    }
    let prompts = chrome.prompts && placeholder_prompt::any(slide);
    if selected.is_empty() && guides.is_empty() && marquee.is_none() && !prompts {
        return;
    }
    paint_overlay_layer(ctx);
    if prompts {
        placeholder_prompt::paint(
            ctx,
            OVERLAY_LAYER_ID,
            slide,
            selected,
            live,
            chrome.text_edit,
        );
    }
    selection::paint(
        ctx,
        OVERLAY_LAYER_ID,
        slide,
        selected,
        live,
        chrome.handles,
        chrome.text_edit,
    );
    selection::paint_guides(ctx, OVERLAY_LAYER_ID, guides);
    if let Some(m) = marquee {
        selection::paint_marquee(ctx, OVERLAY_LAYER_ID, m);
    }
}

/// Paint top-level element `el` (the `index`th of the slide) at its live drag geometry `live`, or as it is.
fn paint_live<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    el: &DumpElement,
    index: usize,
    live: Option<&selection::SelectionBox>,
) {
    // A line is repainted at the live geometry: a scale preview cannot turn it onto another corner (flips).
    if let Some(l) = live.filter(|l| l.end_point_handles) {
        let mut moved = el.clone();
        moved.x = l.x;
        moved.y = l.y;
        moved.width = l.width;
        moved.height = l.height;
        moved.rotation = Some(l.rotation);
        moved.flip_horizontal = l.flip_horizontal;
        moved.flip_vertical = l.flip_vertical;
        paint_element(ctx, &moved, STAGE_ROOT_ID);
        return;
    }
    let preview =
        live.and_then(|l| selection::preview_transform(&selection::SelectionBox::of(el), l));
    let Some(matrix) = preview else {
        paint_element(ctx, el, STAGE_ROOT_ID);
        return;
    };
    let wrapper = LIVE_WRAPPER_BASE + index as u32;
    let div = ctx.intern.intern("div");
    ctx.buffer.create_element(wrapper, div, STAGE_ROOT_ID);
    set_attr(ctx, wrapper, "data-pptx-live", &el.id);
    for (prop, val) in [
        ("position", "absolute"),
        ("left", "0"),
        ("top", "0"),
        ("width", "0"),
        ("height", "0"),
        ("transform-origin", "0 0"),
        ("transform", matrix.as_str()),
    ] {
        set_style(ctx, wrapper, prop, val);
    }
    paint_element(ctx, el, wrapper);
}

/// "Slide 3 of 12, Quarterly results": position first, then the title placeholder's text. A deck
/// whose size is unknown (0) keeps the position alone, and an untitled slide drops the comma part.
pub fn slide_label(index: usize, count: usize, title: Option<&str>) -> String {
    let mut label = if count > 0 {
        format!("Slide {} of {count}", index + 1)
    } else {
        format!("Slide {}", index + 1)
    };
    if let Some(t) = title.map(str::trim).filter(|t| !t.is_empty()) {
        label.push_str(", ");
        label.push_str(t);
    }
    label
}

/// Same box and scale as the slide, drawn above it and never clipped; hit-test transparent except for
/// the handles, which opt back in.
fn paint_overlay_layer<I: StringIntern>(ctx: &mut PaintContext<'_, I>) {
    let div = ctx.intern.intern("div");
    ctx.buffer
        .create_element(OVERLAY_LAYER_ID, div, STAGE_FRAME_ID);
    let margin = ctx.view_margin.max(0.0);
    set_attr(ctx, OVERLAY_LAYER_ID, "class", "pptx-overlay");
    for (prop, val) in [
        ("position", "absolute".to_owned()),
        ("left", format!("{margin}px")),
        ("top", format!("{margin}px")),
        ("width", format!("{}px", ctx.canvas_w.round())),
        ("height", format!("{}px", ctx.canvas_h.round())),
        ("transform", format!("scale({})", format_scale(ctx.scale))),
        ("transform-origin", "top left".to_owned()),
        ("pointer-events", "none".to_owned()),
        ("z-index", "20".to_owned()),
    ] {
        set_style(ctx, OVERLAY_LAYER_ID, prop, &val);
    }
}

/// The slide's scaled layout box (`transform` does not take layout space) wrapped in the desk
/// margin. `.dom` is a flex scroll container, so `margin: auto` centres the frame while it fits
/// and collapses to the margin once zoom makes it overflow, leaving every edge scrollable.
fn paint_stage_frame<I: StringIntern>(ctx: &mut PaintContext<'_, I>) {
    let div = ctx.intern.intern("div");
    ctx.buffer.create_element(STAGE_FRAME_ID, div, 0);
    let (w, h) = (
        (ctx.canvas_w * ctx.scale).round(),
        (ctx.canvas_h * ctx.scale).round(),
    );
    let margin = ctx.view_margin.max(0.0);
    for (prop, val) in [
        ("position", "relative".to_owned()),
        ("flex", "none".to_owned()),
        ("box-sizing", "content-box".to_owned()),
        // No desk (margin 0: Slide Show, parity hosts) keeps the slide flush at the top-left as before.
        ("margin", if margin > 0.0 { "auto" } else { "0" }.to_owned()),
        ("width", format!("{w}px")),
        ("height", format!("{h}px")),
        ("padding", format!("{margin}px")),
    ] {
        let p = ctx.intern.intern(prop);
        let v = ctx.intern.intern(&val);
        ctx.buffer.set_style(STAGE_FRAME_ID, p, v);
    }
}
