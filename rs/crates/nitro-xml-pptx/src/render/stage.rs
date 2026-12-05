// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/pptx/dom/slide-stage.ts and
// src/ui/src/pptx/render/slide-background.ts (plus reading-surface aria attrs for #42);
// changes in PROVENANCE.md.

use super::context::{PaintContext, StringIntern};
use super::dispatch::paint_element;
use super::dom::{set_attr, stage_root_styles};
use super::placeholder;
use super::selection;
use crate::presentation::Slide;

const STAGE_ROOT_ID: u32 = 1;
/// Flex item that gives the scaled slide its real layout size, desk margin and auto-centring.
const STAGE_FRAME_ID: u32 = 0x7fff_fff0;

pub fn paint_slide_stage<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    slide: &Slide,
    selected: &[String],
    live: &[selection::SelectionBox],
    handles: bool,
    guides: &[selection::Guide],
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
    set_attr(ctx, STAGE_ROOT_ID, "aria-label", "Slide");
    for el in &slide.elements {
        paint_element(ctx, el, STAGE_ROOT_ID);
    }
    for (i, kind) in slide.other_kinds.iter().enumerate() {
        placeholder::paint_other_kind(ctx, kind, i, STAGE_ROOT_ID, ctx.canvas_w, ctx.canvas_h);
    }
    selection::paint(ctx, slide, selected, live, handles);
    selection::paint_guides(ctx, guides);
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
