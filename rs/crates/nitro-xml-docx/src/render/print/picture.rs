// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/docx/print-picture.ts; changes listed in PROVENANCE.md.

use std::collections::HashMap;

use nitro_xml_opc::chart::ChartSpaceParseResult;
use serde_json::Value;

use super::chart_cache::chart_svg_key;
use super::dom::{js_num, Dom, StringIntern};
use crate::layout::{LayoutChart, LayoutLook};
use crate::render::chart::docx_chart_svg;
use nitro_xml_render::chart::chart_space_kind;

pub struct PicturePaint<'a> {
    pub part_name: &'a str,
    pub content_type: &'a str,
    pub width_px: f64,
    pub height_px: f64,
    pub chart: Option<&'a LayoutChart>,
    pub alt: &'a str,
    /// Marked decorative: hidden from assistive tech.
    pub decorative: bool,
    /// Cropped, turned or mirrored, and its own box: `width_px` and `height_px` are the room it covers.
    pub look: Option<LayoutLook>,
}

pub fn paint_picture<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    parent: u32,
    picture: &PicturePaint<'_>,
    urls: &HashMap<String, String>,
    charts: &HashMap<String, ChartSpaceParseResult>,
    chart_color_palettes: &HashMap<String, i32>,
    chart_svg_cache: &HashMap<String, String>,
    docx_theme: Option<&Value>,
) -> u32 {
    if let Some(chart) = picture.chart {
        return paint_chart(
            dom,
            parent,
            picture,
            chart,
            charts,
            chart_color_palettes,
            chart_svg_cache,
            docx_theme,
        );
    }
    let url = if picture.part_name.is_empty() {
        None
    } else {
        urls.get(picture.part_name)
    };
    let look = picture.look.filter(|_| url.is_some());
    let crop = look.map(|l| l.look.shares()).filter(|c| *c != [0.0; 4]);
    if let (Some(url), Some([l, t, r, b])) = (url, crop) {
        // A window on the picture, which keeps its scale behind it.
        let window = dom.el(parent, "div");
        dom.class(window, "dve-print-picture");
        dom.style(window, "overflow", "hidden");
        let img = dom.el(window, "img");
        dom.attr(img, "src", url);
        dom.attr(
            img,
            "alt",
            if picture.decorative { "" } else { picture.alt },
        );
        if picture.decorative {
            dom.attr(img, "aria-hidden", "true");
        }
        dom.style(img, "position", "absolute");
        dom.style(img, "max-width", "none");
        let percent = |n: f64| format!("{}%", js_num((n * 1e6).round() / 1e4));
        let (w, h) = (1.0 - l - r, 1.0 - t - b);
        dom.style(img, "width", &percent(1.0 / w));
        dom.style(img, "height", &percent(1.0 / h));
        dom.style(img, "left", &percent(-l / w));
        dom.style(img, "top", &percent(-t / h));
        turn(dom, window, picture, look);
        return window;
    }
    let tag = if url.is_some() { "img" } else { "div" };
    let el = dom.el(parent, tag);
    if let Some(url) = url {
        dom.attr(el, "src", url);
        // An empty `alt` already marks the image presentational; `aria-hidden` covers the flagged case.
        dom.attr(el, "alt", if picture.decorative { "" } else { picture.alt });
    } else {
        dom.class(el, "dve-print-picture-missing dve-print-picture");
        mark_missing_picture(dom, el, picture);
    }
    if picture.decorative {
        dom.attr(el, "aria-hidden", "true");
    }
    if url.is_some() {
        dom.class(el, "dve-print-picture");
    }
    turn(dom, el, picture, look);
    let _ = picture.content_type;
    el
}

/// Size the picture, and turn and mirror it about its middle.
fn turn<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    el: u32,
    picture: &PicturePaint<'_>,
    look: Option<LayoutLook>,
) {
    let Some(own) = look else {
        return size_picture(dom, el, picture.width_px, picture.height_px);
    };
    size_picture(dom, el, own.width_px, own.height_px);
    let look = own.look;
    let mut transform = Vec::new();
    if look.rot != 0 {
        transform.push(format!("rotate({}deg)", js_num(look.degrees())));
        // It turns in the middle of the room it covers.
        let middle = |room: f64, side: f64| (room - side) / 2.0;
        dom.px(el, "margin-left", middle(picture.width_px, own.width_px));
        dom.px(el, "margin-top", middle(picture.height_px, own.height_px));
    }
    if look.flip_h || look.flip_v {
        let side = |on: bool| if on { "-1" } else { "1" };
        transform.push(format!(
            "scale({},{})",
            side(look.flip_h),
            side(look.flip_v)
        ));
    }
    if !transform.is_empty() {
        dom.style(el, "transform", &transform.join(" "));
    }
}

/// A picture whose bytes did not load is a plain box: give it the image role when it has a description.
fn mark_missing_picture<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    el: u32,
    picture: &PicturePaint<'_>,
) {
    if picture.decorative || picture.alt.is_empty() {
        dom.attr(el, "aria-hidden", "true");
    } else {
        dom.attr(el, "role", "img");
        dom.attr(el, "aria-label", picture.alt);
    }
}

fn paint_chart<I: StringIntern>(
    dom: &mut Dom<'_, I>,
    parent: u32,
    picture: &PicturePaint<'_>,
    chart: &LayoutChart,
    charts: &HashMap<String, ChartSpaceParseResult>,
    chart_color_palettes: &HashMap<String, i32>,
    chart_svg_cache: &HashMap<String, String>,
    docx_theme: Option<&Value>,
) -> u32 {
    let el = dom.el(parent, "div");
    // A chart reads as one labelled image; its SVG text is not exposed piece by piece.
    dom.attr(el, "role", "img");
    dom.attr(el, "aria-label", &chart.label);
    let chart_part = chart
        .part_name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(picture.part_name);
    if let Some(parsed) = charts.get(chart_part) {
        let space = &parsed.chart_space;
        let (_, drawn) = chart_space_kind(space);
        if !drawn {
            dom.class(
                el,
                "dve-print-picture dve-print-picture-missing dve-print-chart-frame",
            );
            dom.attr(el, "data-docx-chart", "frame");
            dom.attr(el, "title", &chart.label);
            dom.text(el, &chart.label);
            size_picture(dom, el, picture.width_px, picture.height_px);
            return el;
        }
        nitro_xml_render::chart::note_undrawn_shared(chart_part, space);
        nitro_xml_render::chart::note_unmodelled_elements(chart_part, &parsed.issues);
        if !nitro_xml_render::chart::draws_live(space) {
            nitro_xml_render::chart::note_undrawn_axis_options(chart_part, space);
        }
        dom.class(el, "dve-print-picture dve-print-chart");
        dom.attr(el, "data-docx-chart", "1");
        dom.attr(el, "title", &chart.label);
        let w = picture.width_px.round().max(1.0) as u32;
        let h = picture.height_px.round().max(1.0) as u32;
        let key = chart_svg_key(chart_part, w, h);
        let palette = chart_color_palettes.get(chart_part).copied();
        let svg = chart_svg_cache
            .get(&key)
            .cloned()
            .unwrap_or_else(|| docx_chart_svg(space, w, h, &[], docx_theme, palette));
        dom.markup(el, &svg);
    } else if let Some(svg) = chart.svg.as_deref().filter(|s| !s.is_empty()) {
        dom.class(el, "dve-print-picture dve-print-chart");
        dom.attr(el, "data-docx-chart", "1");
        dom.attr(el, "title", &chart.label);
        dom.markup(el, svg);
    } else {
        dom.class(
            el,
            "dve-print-picture dve-print-picture-missing dve-print-chart-frame",
        );
        dom.attr(el, "data-docx-chart", "frame");
        dom.text(el, &chart.label);
    }
    size_picture(dom, el, picture.width_px, picture.height_px);
    el
}

fn size_picture<I: StringIntern>(dom: &mut Dom<'_, I>, el: u32, width: f64, height: f64) {
    dom.style(el, "position", "absolute");
    dom.px(el, "width", width);
    dom.px(el, "height", height);
}
