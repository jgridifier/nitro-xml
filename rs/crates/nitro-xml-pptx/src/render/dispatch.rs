// SPDX-License-Identifier: MIT
//! Element-kind dispatch (never silently skip).

use super::chart;
use super::connector;
use super::connector_geometry::is_open_line_preset;
use super::content_part;
use super::context::{PaintContext, StringIntern};
use super::dom::{set_attr, set_style};
use super::group;
use super::ink;
use super::ole;
use super::picture;
use super::placeholder;
use super::shape;
use super::smartart;
use super::table;
use super::text;
use crate::slide::DumpElement;

pub fn paint_element<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    el: &DumpElement,
    parent: u32,
) {
    // Every painter creates its element first, so this is the node the shape's a11y attrs belong on.
    let root = ctx.peek_next_id();
    paint_kind(ctx, el, parent);
    apply_a11y(ctx, el, root);
    // Hidden in the Selection Pane: PowerPoint shows it neither in the editor nor in the show. The node stays so
    // the element keeps its place.
    if el.hidden {
        set_style(ctx, root, "display", "none");
    }
    // A link on the whole shape: the slide show (and a read-only viewer) follows it on a click, as PowerPoint does;
    // the editor leaves a click to select the shape.
    if let Some(href) = el.shape_link.as_deref() {
        set_attr(ctx, root, "data-nitro-shape-href", href);
    }
}

/// Screen-reader semantics from `p:cNvPr` (spTree order is already the DOM order, as in PowerPoint's
/// reading order): alt text becomes an image or group name, decoration and wordless filler are hidden,
/// text is left to expose itself.
fn apply_a11y<I: StringIntern>(ctx: &mut PaintContext<'_, I>, el: &DumpElement, root: u32) {
    let has_text = el.text.as_deref().is_some_and(|t| !t.trim().is_empty())
        || el.table_row_count.is_some()
        || el.children.is_some();
    let alt = el.alt_text.as_deref();
    if el.alt_decorative {
        set_attr(ctx, root, "aria-hidden", "true");
        return;
    }
    match (alt, has_text) {
        (Some(alt), false) => {
            set_attr(ctx, root, "role", "img");
            set_attr(ctx, root, "aria-label", alt);
        }
        (Some(alt), true) => {
            set_attr(ctx, root, "role", "group");
            set_attr(ctx, root, "aria-label", alt);
        }
        (None, false) => match el.type_.as_str() {
            // A picture without a description is read by its name, as Office does.
            "picture" | "image" => {
                if let Some(name) = el.name.as_deref() {
                    set_attr(ctx, root, "role", "img");
                    set_attr(ctx, root, "aria-label", name);
                }
            }
            // Charts, SmartArt, media and OLE objects carry their own labels or are interactive.
            "chart" | "smartArt" | "video" | "audio" | "ole" | "model3d" | "ink"
            | "contentPart" => {}
            // Lines and text-less shapes are visual filler.
            _ => set_attr(ctx, root, "aria-hidden", "true"),
        },
        (None, true) => {}
    }
}

fn paint_kind<I: StringIntern>(ctx: &mut PaintContext<'_, I>, el: &DumpElement, parent: u32) {
    match el.type_.as_str() {
        // A Line on a `p:sp` is an open stroke like a `p:cxnSp` connector: it must not paint as a filled box.
        "shape" if is_open_line_preset(el.shape_type.as_deref()) => {
            connector::paint(ctx, el, parent)
        }
        "shape" => shape::paint(ctx, el, parent),
        "text" => text::paint(ctx, el, parent),
        "picture" | "image" => picture::paint(ctx, el, parent),
        "group" => group::paint(ctx, el, parent),
        "connector" => connector::paint(ctx, el, parent),
        "table" => table::paint(ctx, el, parent),
        "chart" => chart::paint(ctx, el, parent),
        "smartArt" => smartart::paint(ctx, el, parent),
        "video" | "audio" => placeholder::paint_typed_stub(ctx, &el.type_, el, parent, "[media]"),
        "ole" => ole::paint(ctx, el, parent),
        "model3d" => placeholder::paint_typed_stub(ctx, "model3d", el, parent, "[3D Model]"),
        "ink" => ink::paint(ctx, el, parent),
        "contentPart" => content_part::paint(ctx, el, parent),
        _ => placeholder::paint_unknown_element(ctx, el, parent),
    }
}
