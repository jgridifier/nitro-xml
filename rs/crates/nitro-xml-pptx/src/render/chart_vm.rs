// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/pptx/render/chart-cartesian.ts,
// chart-cartesian-bars.ts, chart-view-model-layout.ts, chart-view-model-chrome.ts,
// chart-axis-render.ts, chart-category-axis.ts, chart-legend-build.ts, chart-legend-layout.ts,
// chart-style-palette.ts and chart-view-model-dom.ts (clustered column subset);
// changes listed in PROVENANCE.md.
//! pptx chart view-model engine (flat clustered columns, 2D stacked / percentStacked column and
//! bar in `chart_vm_stacked.rs`, radar; pie / doughnut in
//! `chart_vm_pie.rs`). `render` returns `None` for any chart feature not yet ported so the
//! caller falls back to the S1 SVG painter.

use std::collections::HashMap;
use std::fmt::Write as _;

use nitro_xml_opc::chart::{ChartAxis, ChartGroupKind, ChartSpace, ChartTextBody};
use nitro_xml_opc::drawingml::{resolve_drawing_color, DrawingFill};
use nitro_xml_render::chart::label_fit::{
    category_plan, text_turn, words_width, wrap_words, CategoryAsk, CategoryPlan, CATEGORY_SHARE,
    LINE,
};
use nitro_xml_render::chart::{chart_date_text, group_shows_data_labels, THEME_SLOTS};

use super::font_substitution::substitute_font_family_stack;

#[path = "chart_vm_fit.rs"]
mod fit;
#[path = "chart_vm_labels.rs"]
mod labels;
#[path = "chart_vm_line.rs"]
mod line;
#[path = "chart_vm_pie.rs"]
mod pie;
#[path = "chart_vm_pie_labels.rs"]
mod pie_labels;
#[path = "chart_vm_stacked.rs"]
mod stacked;

const PX_PER_PT: f64 = 4.0 / 3.0;
const DEFAULT_TEXT_PX: f64 = 10.0 * PX_PER_PT;
const AXIS_LABEL_COLOR: &str = "#64748b";
const GRIDLINE_COLOR: &str = "#e2e8f0";
const OFFICE_ACCENTS: [&str; 6] = [
    "#4472C4", "#ED7D31", "#A5A5A5", "#FFC000", "#5B9BD5", "#70AD47",
];

#[derive(Clone, Default)]
struct TextStyle {
    size_pt: Option<f64>,
    color: Option<String>,
    bold: Option<bool>,
    italic: Option<bool>,
    family: Option<String>,
}

fn merge(base: &TextStyle, over: &TextStyle) -> TextStyle {
    TextStyle {
        size_pt: over.size_pt.or(base.size_pt),
        color: over.color.clone().or_else(|| base.color.clone()),
        bold: over.bold.or(base.bold),
        italic: over.italic.or(base.italic),
        family: over.family.clone().or_else(|| base.family.clone()),
    }
}

/// Theme inputs the chart needs beyond the chart part.
pub struct VmTheme {
    /// Unique prefix for SVG pattern ids (the slide element id).
    pub picture_id_prefix: String,
    pub scheme: HashMap<String, String>,
    pub minor_latin: Option<String>,
}

pub fn theme_accents(scheme: &HashMap<String, String>) -> Option<Vec<String>> {
    let v: Vec<String> = (1..=6)
        .filter_map(|i| scheme.get(&format!("accent{i}")).cloned())
        .collect();
    (v.len() == 6).then_some(v)
}

fn def_rpr(tx: Option<&ChartTextBody>, scheme: &HashMap<String, String>) -> Option<TextStyle> {
    let p = tx?.body.paragraphs.first()?.default_properties.as_ref()?;
    let color = p.color.as_ref().and_then(|c| {
        resolve_drawing_color(c, Some(scheme), None).and_then(|r| (r.alpha == 1.0).then_some(r.hex))
    });
    Some(TextStyle {
        size_pt: p.size_pt,
        color,
        bold: p.bold,
        italic: p.italic,
        family: p
            .typeface
            .clone()
            .filter(|f| !f.starts_with('+') && !f.is_empty()),
    })
}

fn family_css(face: &Option<String>) -> Option<String> {
    face.as_ref().map(|f| substitute_font_family_stack(Some(f)))
}

fn hex_rgb(h: &str) -> Option<[f64; 3]> {
    let h = h.trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok().map(f64::from);
    Some([p(0)?, p(2)?, p(4)?])
}
fn rgb_hex(c: [f64; 3]) -> String {
    let f = |v: f64| (v + 0.5).floor().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", f(c[0]), f(c[1]), f(c[2]))
}
fn tint(h: &str, a: f64) -> String {
    let c = hex_rgb(h).unwrap_or([0.0; 3]);
    rgb_hex(c.map(|v| v + (255.0 - v) * a))
}
fn shade(h: &str, a: f64) -> String {
    let c = hex_rgb(h).unwrap_or([0.0; 3]);
    rgb_hex(c.map(|v| v * (1.0 - a)))
}
fn ramp(base: &str) -> Vec<String> {
    vec![
        shade(base, 0.5),
        shade(base, 0.35),
        shade(base, 0.15),
        base.to_string(),
        tint(base, 0.2),
        tint(base, 0.4),
        tint(base, 0.6),
        tint(base, 0.8),
    ]
}

fn style_palette(style_id: Option<f64>, accents: Option<Vec<String>>) -> Vec<String> {
    let acc: Vec<String> = match accents {
        Some(a) if a.iter().all(|c| hex_rgb(c).is_some() && c.starts_with('#')) => a,
        _ => OFFICE_ACCENTS.iter().map(|s| s.to_string()).collect(),
    };
    let extras = ["#FF0000", "#00B0F0"];
    match style_id {
        Some(id) if (1.0..=48.0).contains(&id) => {
            let col = ((id.trunc() as i64) - 1).rem_euclid(8) as usize;
            match col {
                0 => ramp("#7F7F7F"),
                1 => acc
                    .iter()
                    .cloned()
                    .chain(acc.iter().map(|a| shade(a, 0.4)))
                    .collect(),
                n => ramp(&acc[n - 2]),
            }
        }
        _ => acc.into_iter().chain(extras.map(String::from)).collect(),
    }
}

struct Series {
    name: String,
    values: Vec<f64>,
    color: Option<String>,
    /// `a:blipFill` series fill: (image URL, `a:alphaModFix` opacity).
    picture: Option<(String, Option<f64>)>,
    invert: bool,
}

struct Layout {
    w: f64,
    h: f64,
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}
impl Layout {
    fn pw(&self) -> f64 {
        (self.right - self.left).max(1.0)
    }
}

struct Range {
    min: f64,
    max: f64,
    span: f64,
    unit: Option<f64>,
    reverse: bool,
}
fn value_y(v: f64, r: &Range, top: f64, bottom: f64) -> f64 {
    let ratio = (v - r.min) / r.span;
    if r.reverse {
        top + ratio * (bottom - top)
    } else {
        bottom - ratio * (bottom - top)
    }
}

/// Raw cache point text by index (`ptCount` slots, missing points empty).
fn cache_texts(src: Option<&nitro_xml_opc::chart::ChartDataSource>) -> Vec<String> {
    let Some(cache) = src.and_then(|s| s.cache.as_ref().or_else(|| s.levels.as_ref()?.first()))
    else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for (i, p) in cache.points.iter().enumerate() {
        let idx = p.index.unwrap_or(i as i64).max(0) as usize;
        if out.len() <= idx {
            out.resize(idx + 1, String::new());
        }
        out[idx] = p.value.clone();
    }
    out
}

/// The date code of categories that are day numbers: the axis' own, else the one their cache carries.
fn date_code(
    source: Option<&nitro_xml_opc::chart::ChartDataSource>,
    axis: &ChartAxis,
) -> Option<String> {
    let cache = source?
        .cache
        .as_ref()
        .filter(|c| c.cache_type == "number")?;
    axis.number_format
        .as_ref()
        .filter(|f| f.source_linked != Some(true) && f.format_code != "General")
        .map(|f| f.format_code.clone())
        .or_else(|| cache.format_code.clone())
        .filter(|code| chart_date_text(1.0, code).is_some())
}

/// Plain-title subset: no authored run/title formatting, layout or overlay.
fn title_supported(space: &ChartSpace) -> bool {
    let Some(t) = &space.title else { return true };
    let plain = |p: &nitro_xml_opc::drawingml::DrawingTextRunProperties| {
        p.size_pt.is_none()
            && p.bold.is_none()
            && p.italic.is_none()
            && p.color.is_none()
            && p.typeface.is_none()
    };
    let rich_plain = t.tx.as_ref().and_then(|x| x.rich.as_ref()).is_none_or(|r| {
        r.body.paragraphs.iter().all(|p| {
            p.default_properties.as_ref().is_none_or(plain)
                && p.runs.iter().all(|r| {
                    r.size_pt.is_none()
                        && r.bold.is_none()
                        && r.italic.is_none()
                        && r.color.is_none()
                        && r.typeface.is_none()
                })
        })
    });
    rich_plain
        && t.tx_pr.is_none()
        && t.sp_pr.is_none()
        && t.overlay != Some(true)
        && t.layout
            .as_ref()
            .is_none_or(|l| l.manual.x.is_none() && l.manual.y.is_none())
        && title_text(space).is_some()
}

fn title_text(space: &ChartSpace) -> Option<String> {
    let t = space.title.as_ref()?;
    t.text
        .clone()
        .or_else(|| {
            t.tx.as_ref().and_then(|x| {
                x.text
                    .clone()
                    .or_else(|| x.rich.as_ref().map(|r| r.body.text.clone()))
            })
        })
        .filter(|s| !s.is_empty())
}

/// `buildRadarViewModel` primitives and labels (flat radar, no data labels).
fn radar_body(
    o: &mut String,
    g: &nitro_xml_opc::chart::ChartPlotGroup,
    series: &[Series],
    categories: &[String],
    l: &Layout,
    palette: &[String],
    text: (&TextStyle, f64),
) {
    let cx = l.left + l.pw() / 2.0;
    let ph = (l.bottom - l.top).max(1.0);
    let cy = l.top + ph / 2.0;
    let cat_count = categories.len().max(1);
    let max_val = series
        .iter()
        .flat_map(|s| s.values.iter().map(|v| v.abs()))
        .fold(1.0, f64::max);
    let angle = |i: usize| {
        std::f64::consts::PI * 2.0 * i as f64 / cat_count as f64 - std::f64::consts::PI / 2.0
    };
    let (style, size) = text;
    let name = |i: usize| categories.get(i).map(String::as_str).unwrap_or("");
    // Where a label's middle stands beyond the rim: its near edge clears the web.
    let out = |i: usize| {
        let half = estimate_text_width(name(i), size) / 2.0;
        10f64.max(4.0 + half * angle(i).cos().abs() + size * 0.4 * angle(i).sin().abs())
    };
    // The web shrinks until every label is inside the plot area.
    let radius = (0..cat_count)
        .flat_map(|i| {
            let (cos, sin) = (angle(i).cos().abs(), angle(i).sin().abs());
            let half = estimate_text_width(name(i), size) / 2.0;
            [
                (cos > 0.01).then(|| (l.pw() / 2.0 + 6.0 - half) / cos - out(i)),
                (sin > 0.01).then(|| (ph / 2.0 + 6.0 - size * 0.45) / sin - out(i)),
            ]
        })
        .flatten()
        .fold(l.pw().min(ph) / 2.0 - 4.0, f64::min)
        .max(1.0);
    let family = family_css(&style.family);
    // Perimeter labels come before the primitives in the DOM projector.
    for i in 0..cat_count {
        let a = angle(i);
        push_text(
            o,
            &Text {
                x: cx + (radius + out(i)) * a.cos(),
                y: cy + (radius + out(i)) * a.sin(),
                text: name(i),
                anchor: "middle",
                size,
                fill: style.color.as_deref().unwrap_or(AXIS_LABEL_COLOR),
                bold: style.bold,
                family: &family,
                baseline: Some("central"),
            },
        );
    }
    for r in 1..=4 {
        let rr = radius * r as f64 / 4.0;
        let pts: Vec<String> = (0..cat_count)
            .map(|i| {
                format!(
                    "{:.2},{:.2}",
                    cx + rr * angle(i).cos(),
                    cy + rr * angle(i).sin()
                )
            })
            .collect();
        let _ = write!(
            o,
            "<polygon points=\"{}\" fill=\"none\" stroke=\"#cbd5e1\" stroke-width=\"0.5\" opacity=\"1\"{}></polygon>",
            pts.join(" "),
            if r < 4 { " stroke-dasharray=\"3 2\"" } else { "" }
        );
    }
    for i in 0..cat_count {
        let a = angle(i);
        let _ = write!(
            o,
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"#94a3b8\" stroke-width=\"0.5\" opacity=\"1\"></line>",
            n(cx),
            n(cy),
            n(cx + radius * a.cos()),
            n(cy + radius * a.sin())
        );
    }
    let style = g.radar_style.as_deref().unwrap_or("marker");
    for (si, s) in series.iter().enumerate() {
        let c = s
            .color
            .clone()
            .unwrap_or_else(|| palette[si % palette.len()].clone());
        let pts: Vec<(f64, f64)> = s
            .values
            .iter()
            .take(cat_count)
            .enumerate()
            .map(|(i, v)| {
                let r = v.abs() / max_val * radius;
                (cx + r * angle(i).cos(), cy + r * angle(i).sin())
            })
            .collect();
        if pts.is_empty() {
            continue;
        }
        let ps: Vec<String> = pts
            .iter()
            .map(|p| format!("{:.2},{:.2}", p.0, p.1))
            .collect();
        let (fill, opacity) = match style {
            "standard" => ("none".to_string(), 1.0),
            "filled" => (c.clone(), 0.6),
            _ => (c.clone(), 0.2),
        };
        let _ = write!(
            o,
            "<polygon points=\"{}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"1.5\" opacity=\"{}\" data-chart-part=\"series\" data-chart-series=\"{si}\">{}</polygon>",
            ps.join(" "),
            fill,
            c,
            n(opacity),
            if s.name.is_empty() { String::new() } else { format!("<title>{}</title>", esc(&s.name)) }
        );
        if style == "marker" {
            for (vi, p) in pts.iter().enumerate() {
                let cat = categories.get(vi).map(String::as_str).unwrap_or("");
                let tip = tooltip(&s.name, cat, s.values.get(vi).copied().unwrap_or(0.0));
                let _ = write!(
                    o,
                    "<circle cx=\"{}\" cy=\"{}\" r=\"3\" fill=\"{}\" opacity=\"1\" data-chart-part=\"dataPoint\" data-chart-series=\"{si}\" data-chart-point=\"{vi}\"><title>{}</title></circle>",
                    n(p.0),
                    n(p.1),
                    c,
                    esc(&tip)
                );
            }
        }
    }
}

/// `withAxisBounds` (chart-axis-range.ts), linear axes only.
fn with_axis_bounds(auto: Range, axis: &ChartAxis) -> Range {
    let valid = |v: Option<f64>| v.filter(|x| x.is_finite());
    let (vmin, vmax) = (valid(axis.scaling.min), valid(axis.scaling.max));
    let min = vmin.unwrap_or(auto.min);
    let mut max = vmax.unwrap_or(auto.max);
    let unit = if vmin.is_none() && vmax.is_none() {
        auto.unit
    } else {
        None
    };
    if max <= min {
        max = min + 1.0;
    }
    Range {
        min,
        max,
        span: (max - min).max(f64::EPSILON),
        unit,
        reverse: axis.scaling.orientation.as_deref() == Some("maxMin"),
    }
}

/// `generateIntervalTicks` (chart-axis-range.ts): every multiple of `unit` inside the range, at
/// most 2000. Empty for an absent, non-finite or non-positive unit.
fn interval_ticks(range: &Range, unit: Option<f64>) -> Vec<f64> {
    let Some(u) = unit.filter(|u| u.is_finite() && *u > 0.0) else {
        return Vec::new();
    };
    let tol = 1f64.max(range.min.abs()).max(range.max.abs()) * 1e-12;
    let first = ((range.min - tol) / u).ceil() as i64;
    let last = ((range.max + tol) / u).floor() as i64;
    let count = (last - first + 1).clamp(0, 2000);
    (0..count).map(|i| (first + i) as f64 * u).collect()
}

/// `generateAxisTicks`: an authored `c:majorUnit` first, then the automatic unit, then five even steps.
fn axis_ticks(range: &Range, axis: &ChartAxis) -> Vec<f64> {
    let explicit = interval_ticks(range, axis.major_unit);
    if !explicit.is_empty() {
        return explicit;
    }
    let automatic = interval_ticks(range, range.unit);
    if !automatic.is_empty() {
        return automatic;
    }
    (0..=5)
        .map(|i| range.min + range.span / 5.0 * i as f64)
        .collect()
}

/// `generateMinorAxisTicks`: the `c:minorUnit` ticks, less those on a major unit.
fn minor_ticks(range: &Range, axis: &ChartAxis) -> Vec<f64> {
    let minor = interval_ticks(range, axis.minor_unit);
    let Some(major) = axis.major_unit.filter(|m| m.is_finite() && *m > 0.0) else {
        return minor;
    };
    let tol = 1f64.max(range.min.abs()).max(range.max.abs()) * 1e-10;
    minor
        .into_iter()
        .filter(|v| (v / major - (v / major).round()).abs() > tol)
        .collect()
}

fn n(v: f64) -> String {
    format!("{v}")
}
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn tooltip(series: &str, cat: &str, val: f64) -> String {
    let label = [series, cat]
        .iter()
        .filter(|p| !p.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if label.is_empty() {
        fmt_axis(val)
    } else {
        format!("{label}: {}", fmt_axis(val))
    }
}

/// `estimateTextWidth` (text-wrap-estimate.ts).
fn estimate_text_width(text: &str, size: f64) -> f64 {
    text.chars()
        .map(|c| {
            let r = if ('\u{300}'..='\u{36f}').contains(&c) {
                0.0
            } else if c.is_whitespace() {
                0.33
            } else if matches!(c as u32, 0x3400..=0x9fff | 0x3040..=0x30ff | 0xac00..=0xd7af | 0x1f300..=0x1faff) {
                1.0
            } else if c.is_ascii_uppercase() {
                0.65
            } else if c.is_ascii_lowercase() || c.is_ascii_digit() {
                0.55
            } else if ",.;:!?()[]{}'\"`-_/\\".contains(c) {
                0.35
            } else {
                0.6
            };
            r * size
        })
        .sum()
}

/// Vertical value-axis tick: the axis `c:numFmt` through the chart number formatter
/// (`formatTick` in `chart-axis-render.ts`), else the compact `fmt_axis` text.
fn fmt_val_tick(v: f64, axis: &ChartAxis) -> String {
    nitro_xml_render::chart::format_chart_number(
        v,
        axis.number_format.as_ref().map(|f| f.format_code.as_str()),
    )
    .unwrap_or_else(|| fmt_axis(v))
}

fn fmt_axis(v: f64) -> String {
    if v.abs() >= 1_000_000.0 {
        format!("{:.1}M", v / 1_000_000.0)
    } else if v.abs() >= 1000.0 {
        format!("{:.1}K", v / 1000.0)
    } else if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v:.1}")
    }
}

struct Text<'a> {
    x: f64,
    y: f64,
    text: &'a str,
    anchor: &'a str,
    size: f64,
    fill: &'a str,
    bold: Option<bool>,
    family: &'a Option<String>,
    baseline: Option<&'a str>,
}
fn push_text(o: &mut String, t: &Text) {
    let _ = write!(
        o,
        "<text x=\"{}\" y=\"{}\" text-anchor=\"{}\" font-size=\"{}\" fill=\"{}\" font-weight=\"{}\" font-style=\"normal\"",
        n(t.x), n(t.y), t.anchor, n(t.size), t.fill,
        if t.bold == Some(true) { "bold" } else { "normal" }
    );
    if let Some(f) = t.family {
        let _ = write!(o, " font-family=\"{}\"", esc(f));
    }
    if let Some(b) = t.baseline {
        let _ = write!(o, " dominant-baseline=\"{b}\"");
    }
    let _ = write!(o, " opacity=\"1\">{}</text>", esc(t.text));
}
fn push_line(o: &mut String, x1: f64, y1: f64, x2: f64, y2: f64, stroke: &str) {
    let _ = write!(
        o,
        "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{stroke}\" stroke-width=\"1\" opacity=\"1\"></line>",
        n(x1), n(y1), n(x2), n(y2)
    );
}

/// Value-axis tick (`buildVerticalTickMark`, left side): offsets from the axis x.
fn val_tick(placement: Option<&str>, len: f64) -> Option<(f64, f64)> {
    match placement {
        None | Some("none") => None,
        Some("cross") => Some((-len, len)),
        Some("out") => Some((0.0, -len)),
        _ => Some((0.0, len)),
    }
}

/// Category-axis tick (`tickLine`, bottom axis): offsets from the axis y.
fn cat_tick(placement: Option<&str>, len: f64, top: bool) -> Option<(f64, f64)> {
    match placement {
        None | Some("none") => None,
        Some("cross") => Some((-len, len)),
        Some("in") => Some((0.0, if top { len } else { -len })),
        _ => Some((0.0, if top { -len } else { len })),
    }
}

/// The data-label features of `space`'s first group that [`render`] leaves out when it draws the
/// chart (label boxes, leader lines, legend keys, cell ranges, run formatting), for a notice.
pub fn undrawn_data_labels(space: &ChartSpace) -> Vec<&'static str> {
    space
        .plot_area
        .groups
        .first()
        .filter(|g| group_shows_data_labels(g))
        .map(labels::undrawn_features)
        .unwrap_or_default()
}

/// Render the chart, or `None` when it uses a feature this port does not cover yet.
pub fn render(
    space: &ChartSpace,
    w: u32,
    h: u32,
    theme: &VmTheme,
    images: &HashMap<String, String>,
    user_shapes_xml: Option<&str>,
) -> Option<String> {
    let pa = &space.plot_area;
    if pa
        .groups
        .first()
        .is_some_and(|g| matches!(g.kind, ChartGroupKind::Pie | ChartGroupKind::Doughnut))
    {
        return pie::render(space, w, h, theme);
    }
    if space.user_shapes_rel_id.is_some() && user_shapes_xml.is_none() {
        return None;
    }
    if pa.groups.len() != 1
        || pa.data_table.is_some()
        // The DOM projector paints no plot-area border or fill rect, only the chart area.
        || pa.sp_pr
            .as_ref()
            .is_some_and(|p| !matches!(p.fill, None | Some(DrawingFill::None)))
        || space
            .sp_pr
            .as_ref()
            .is_some_and(|p| {
                !matches!(p.fill, None | Some(DrawingFill::None)) || p.effects_xml.is_some()
            })
        || !title_supported(space)
        || space.rounded_corners == Some(true)
    {
        return None;
    }
    let g = &pa.groups[0];
    let horizontal = g.bar_direction.as_deref() == Some("bar");
    let is_radar = g.kind == ChartGroupKind::Radar;
    let is_line = g.kind == ChartGroupKind::Line;
    let stacked = is_line && g.grouping.as_deref() == Some("stacked");
    // 2D stacked / percentStacked column and bar (`buildBars`, `buildHorizontalBarViewModel`).
    let bar_stack = match (g.kind == ChartGroupKind::Bar, g.grouping.as_deref()) {
        (true, Some("stacked")) => Some(stacked::Mode::Stacked),
        (true, Some("percentStacked")) => Some(stacked::Mode::Percent),
        _ => None,
    };
    if !(is_radar || is_line || g.kind == ChartGroupKind::Bar)
        || g.is3_d
        || !(if is_line {
            matches!(
                g.grouping.as_deref(),
                None | Some("standard") | Some("stacked")
            )
        } else {
            bar_stack.is_some() || matches!(g.grouping.as_deref(), None | Some("clustered"))
        })
        || g.vary_colors == Some(true)
        // Radar labels are not ported: the shared painter draws the chart, without labels.
        || (is_radar && group_shows_data_labels(g))
    {
        return None;
    }
    let cat_ax: &ChartAxis = pa.axes.iter().find(|a| a.kind == "cat")?;
    let val_ax: &ChartAxis = pa.axes.iter().find(|a| a.kind == "val")?;
    if pa.axes.len() != 2
        || (!is_radar
            && (false
                // Upstream's category axis drops its labels and tick marks when `c:delete` is set
                // (`buildCategoryAxisPlan`), but its horizontal-bar axis and every value axis
                // ignore `c:delete`: those keep falling back to the shared painter.
                || (horizontal && cat_ax.deleted == Some(true))
                || val_ax.deleted == Some(true)
                || val_ax.position.as_deref() == Some("r")
                || cat_ax.scaling.orientation.as_deref() == Some("maxMin")
                || val_ax.scaling.log_base.is_some()
                || val_ax.display_units.is_some()
                || val_ax
                    .minor_tick_mark
                    .as_deref()
                    .is_some_and(|m| m != "none")
                || cat_ax
                    .minor_tick_mark
                    .as_deref()
                    .is_some_and(|m| m != "none")
                || [cat_ax, val_ax].iter().any(|a| {
                    a.sp_pr.is_some()
                        || a.major_gridlines_sp_pr.is_some()
                        || a.title.is_some()
                        || a.tick_label_skip.is_some()
                        || a.tick_mark_skip.is_some()
                        || matches!(a.tick_label_position.as_deref(), Some("high") | Some("low"))
                })
                // Where the category axis crosses the value axis (`horizontalAxisY`) is read from
                // the value axis for a column or line chart; the value axis' own x position
                // (`verticalAxisX`, read from the category axis) and the horizontal bar axes
                // are not ported.
                || cat_ax.crosses_at.is_some()
                || matches!(cat_ax.crosses.as_deref(), Some("max") | Some("min"))
                || (horizontal
                    && (val_ax.crosses_at.is_some()
                        || matches!(val_ax.crosses.as_deref(), Some("max") | Some("min"))))
                || (horizontal && val_ax.major_unit.is_some())
                // Minor gridlines are drawn from `c:minorUnit` (`generateMinorAxisTicks`) with
                // the default style only; a styled minor line or horizontal bars are not ported.
                || (horizontal && val_ax.minor_unit.is_some())
                || (val_ax.minor_gridlines && val_ax.minor_gridlines_sp_pr.is_some())
                || val_ax.tick_label_position.as_deref() == Some("none")
                || cat_ax.tick_label_position.as_deref() == Some("none")
                || cat_ax.label_align.as_deref().is_some_and(|a| a != "ctr")))
    {
        return None;
    }
    if is_line
        && (space.style.is_some()
            // Points on the plot's edges (`c:crossBetween="midCat"`) are the shared painter's.
            || val_ax.cross_between.as_deref() == Some("midCat")
            || [cat_ax, val_ax].iter().any(|a| {
                a.major_tick_mark.as_deref().is_some_and(|m| m != "none")
            })
            // A category axis' own bounds are a date-axis feature, not ported.
            || cat_ax.scaling.min.is_some()
            || cat_ax.scaling.max.is_some())
    {
        return None;
    }
    if space.legend.as_ref().is_some_and(|l| {
        !l.entries.is_empty() || l.layout.as_ref().is_some_and(|x| x.manual.x.is_some())
    }) {
        return None;
    }

    let labels_shown = group_shows_data_labels(g);
    let mut series = Vec::new();
    let mut line_series: Vec<line::LineSeries> = Vec::new();
    let mut categories: Vec<String> = Vec::new();
    for (i, s) in g.series.iter().enumerate() {
        let ls = if is_line {
            Some(line::parse_series(s, i, &theme.scheme, labels_shown)?)
        } else {
            None
        };
        if !is_line
            && (!s.data_points.is_empty()
                || (s.data_labels.is_some() && !labels_shown)
                || s.picture_options.is_some())
        {
            return None;
        }
        let mut picture = None;
        // Stacked segments are not painted with picture fills here.
        if bar_stack.is_some()
            && s.sp_pr
                .as_ref()
                .is_some_and(|p| matches!(p.fill, Some(DrawingFill::Picture { .. })))
        {
            return None;
        }
        let color = match s.sp_pr.as_ref().and_then(|p| p.fill.as_ref()) {
            _ if ls.is_some() => ls.as_ref().and_then(|l| l.color.clone()),
            None => None,
            Some(DrawingFill::Solid { color }) => Some(
                resolve_drawing_color(color, Some(&theme.scheme), None)
                    .filter(|r| r.alpha == 1.0)?
                    .hex,
            ),
            Some(DrawingFill::Picture { rel_id, opacity }) => {
                picture = Some((images.get(rel_id.as_deref()?)?.clone(), *opacity));
                None
            }
            Some(_) => return None,
        };
        // `a:ln/a:noFill` draws nothing, as an absent line does.
        if !is_line
            && s.sp_pr.as_ref().is_some_and(|p| {
                p.effects_xml.is_some()
                    || p.line.as_ref().is_some_and(|ln| {
                        ln.width_emu.is_some() || !matches!(ln.fill, None | Some(DrawingFill::None))
                    })
            })
        {
            return None;
        }
        let vals = nitro_xml_opc::chart::chart_source_values(s.values.as_ref());
        if is_line && vals.iter().any(|v| v.as_f64().is_none()) {
            return None;
        }
        let values: Vec<f64> = vals.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect();
        let cats = nitro_xml_opc::chart::chart_source_values(s.categories.as_ref());
        let _ = cats;
        if categories.is_empty() {
            categories = cache_texts(s.categories.as_ref());
            if let Some(code) = date_code(s.categories.as_ref(), cat_ax) {
                for c in &mut categories {
                    if let Some(day) = c.parse().ok().and_then(|v| chart_date_text(v, &code)) {
                        *c = day;
                    }
                }
            }
        }
        let name =
            s.tx.as_ref()
                .and_then(|t| {
                    t.value.clone().or_else(|| t.text.clone()).or_else(|| {
                        nitro_xml_opc::chart::chart_source_values(t.reference.as_ref())
                            .first()
                            .and_then(|v| v.as_str().map(String::from))
                    })
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Series {}", i + 1));
        series.push(Series {
            name,
            values,
            color,
            picture,
            invert: s.invert_if_negative == Some(true),
        });
        if let Some(l) = ls {
            line_series.push(l);
        }
    }
    if series.is_empty() {
        return None;
    }
    // withAutoTitle: a lone named series gets an automatic title (not ported).
    if series.len() == 1 && space.title.is_none() && space.auto_title_deleted != Some(true) {
        return None;
    }
    let longest = series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    if categories.is_empty() {
        categories = (1..=longest).map(|i| i.to_string()).collect();
    }

    // Text styles (chart-wide txPr over theme minor font, then each level's own).
    let mut chart_style = TextStyle {
        family: theme.minor_latin.clone(),
        ..Default::default()
    };
    let space_rpr = def_rpr(space.tx_pr.as_ref(), &theme.scheme);
    if let Some(s) = &space_rpr {
        chart_style = merge(&chart_style, s);
    }
    let axis_style = |a: &ChartAxis| {
        let own = def_rpr(a.tx_pr.as_ref(), &theme.scheme).unwrap_or_default();
        merge(&chart_style, &own)
    };
    let cat_style = axis_style(cat_ax);
    let val_style = axis_style(val_ax);
    let px = |s: &TextStyle| s.size_pt.map(|p| p * PX_PER_PT).unwrap_or(DEFAULT_TEXT_PX);
    let (cat_px, val_px) = (px(&cat_style), px(&val_style));

    // computePlotLayout
    let (wf, hf) = (w.max(1) as f64, h.max(1) as f64);
    let offset = 4.0 + 8.0 * (cat_ax.label_offset.unwrap_or(100.0) / 100.0);
    let cat_top = cat_ax.position.as_deref() == Some("t");
    let title = title_text(space)
        .filter(|_| space.title.is_some())
        .map(|t| fit::Title::new(&t, wf, &chart_style, space_rpr.as_ref()));
    let title_band = title.as_ref().map(|t| t.height);
    let palette = style_palette(space.style, theme_accents(&theme.scheme));
    let legend = space.legend.as_ref().map(|source| {
        let own = def_rpr(source.tx_pr.as_ref(), &theme.scheme);
        let entries = series
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let color = s
                    .color
                    .clone()
                    .unwrap_or_else(|| palette[i % palette.len()].clone());
                let key = line_series.get(i).map(|ls| line::legend_swatch(ls, &color));
                (color, s.name.clone(), key)
            })
            .collect();
        let style = merge(&chart_style, &own.or(space_rpr.clone()).unwrap_or_default());
        fit::Legend::new(source, style, entries, (wf, hf), title_band, false)
    });
    // A horizontal bar chart's names down the left: a long one breaks into lines before it takes the plot's place.
    let name_width = |t: &str| estimate_text_width(t, cat_px);
    let names: Vec<Vec<String>> = if horizontal {
        categories
            .iter()
            .map(|c| wrap_words(c, wf * 0.35, &mut |t| name_width(t)))
            .collect()
    } else {
        Vec::new()
    };
    let widest_label = names
        .iter()
        .flatten()
        .map(|c| name_width(c))
        .fold(0.0, f64::max);
    // The band under a horizontal bar chart holds the value axis' text, elsewhere the categories'.
    let under = if horizontal {
        cat_px.max(val_px)
    } else {
        cat_px
    };
    let mut l = Layout {
        w: wf,
        h: hf,
        left: if is_radar {
            8.0
        } else {
            8.0 + (if horizontal { widest_label + 4.0 } else { 0.0 }).max(40.0)
        },
        top: 8.0,
        right: wf - 8.0,
        bottom: if is_radar {
            hf - 8.0
        } else {
            hf - (24f64).max(offset + under * LINE)
        },
    };
    if cat_top {
        // The lowest tick label stands half below the plot.
        l.bottom = hf - (val_px * 0.45).max(8.0);
        l.top += (24f64).max(offset + cat_px * LINE);
    }
    l.top += title_band.unwrap_or(0.0);
    if title_band.is_none() && !is_radar && !horizontal && !cat_top {
        // The top tick label stands half above the plot.
        l.top = l.top.max(val_px * 0.45);
    }
    let mut free_right = wf;
    if let Some(legend) = &legend {
        if legend.side == 'r' {
            free_right -= legend.reserve;
        }
        match legend.side {
            'b' => l.bottom -= legend.reserve,
            't' => l.top += legend.reserve,
            'r' => l.right -= legend.reserve,
            _ => l.left += legend.reserve,
        }
    }
    // Category labels that don't fit side by side break into lines, turn or thin out; the plot gives them the height.
    let cat_deleted = cat_ax.deleted == Some(true);
    let cat_family = cat_style.family.as_deref();
    let slots = if is_line {
        (categories.len().max(2) - 1) as f64
    } else {
        categories.len().max(1) as f64
    };
    let plan_categories = |l: &Layout| -> CategoryPlan {
        category_plan(
            &categories,
            l.pw() / slots,
            hf * CATEGORY_SHARE,
            cat_px,
            CategoryAsk {
                skip: None,
                angle: text_turn(cat_ax.tx_pr.as_ref()),
                // A line chart's first and last points stand on the plot's edges.
                ends: if is_line { f64::INFINITY } else { 8.0 },
            },
            &mut |t| words_width(t, cat_px, cat_family),
        )
    };
    let upright = !is_radar && !horizontal && !cat_deleted;
    let flat_band = (24f64).max(offset + cat_px * LINE);
    // Give the labels their height in place of `before`, which the plot already leaves them.
    let cat_band = |l: &mut Layout, plan: &CategoryPlan, before: f64| -> f64 {
        let band = (24f64).max(offset + plan.height);
        if cat_top {
            l.top += band - before;
        } else {
            l.bottom -= band - before;
        }
        band
    };
    let mut cat_plan = plan_categories(&l);
    let mut band = flat_band;
    if upright {
        band = cat_band(&mut l, &cat_plan, band);
    }
    // The file sets the plot area itself, without its axis labels.
    let mut inner = false;
    let auto_ph = (l.bottom - l.top).max(1.0);
    let ph = if horizontal { l.pw() } else { auto_ph };
    // `c:plotArea/c:layout/c:manualLayout`: an `outer` target keeps the axis bands inside it.
    if let (false, Some(pl)) = (is_radar, pa.layout.as_ref()) {
        if let Some(r) = nitro_xml_render::chart::resolve_manual_layout_rect(
            Some(&pl.manual),
            wf,
            hf,
            nitro_xml_render::chart::ChartLayoutRect {
                x: l.left,
                y: l.top,
                width: l.right - l.left,
                height: l.bottom - l.top,
            },
        ) {
            l.left = r.x;
            l.top = r.y;
            l.right = r.x + r.width;
            l.bottom = r.y + r.height;
            band = flat_band;
            if pl.manual.layout_target.as_deref() == Some("inner") {
                inner = true;
            } else {
                l.left += (if horizontal { widest_label + 4.0 } else { 0.0 }).max(40.0);
                l.bottom -= (24f64).max(offset + under * LINE) - 8.0;
            }
        }
    }

    // Value range
    let line_cat_count = categories.len().max(1);
    let stacked_cum = stacked.then(|| {
        let vals: Vec<Vec<f64>> = series.iter().map(|s| s.values.clone()).collect();
        line::stacked_cumulative(&vals, line_cat_count)
    });
    let series_values: Vec<Vec<f64>> = series.iter().map(|s| s.values.clone()).collect();
    let all: Vec<f64> = if stacked || bar_stack == Some(stacked::Mode::Stacked) {
        // computeStackedValueRange: per-category positive / negative totals, anchored at zero.
        let (lo, hi) = stacked::extent(&series_values, line_cat_count);
        vec![lo, hi]
    } else {
        series
            .iter()
            .flat_map(|s| s.values.iter().copied())
            .collect()
    };
    let range = if all.is_empty() {
        Range {
            min: 0.0,
            max: 1.0,
            span: 1.0,
            unit: None,
            reverse: false,
        }
    } else {
        let lo = all.iter().cloned().fold(f64::INFINITY, f64::min);
        let hi = all.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let b = nitro_xml_render::chart::nice_value_axis_bounds(
            lo,
            hi,
            nitro_xml_render::chart::axis_target_intervals(ph),
            nitro_xml_render::chart::VALUE_AXIS_HEADROOM,
        );
        Range {
            min: b.min,
            max: b.max,
            span: (b.max - b.min).max(f64::EPSILON),
            unit: Some(b.major_unit),
            reverse: false,
        }
    };
    // percentStacked runs 0 to 100 whatever the axis bounds say.
    let range = if bar_stack == Some(stacked::Mode::Percent) {
        stacked::percent_range(
            &series_values,
            line_cat_count,
            ph,
            val_ax.scaling.orientation.as_deref() == Some("maxMin"),
        )
    } else {
        with_axis_bounds(range, val_ax)
    };

    let val_ticks = axis_ticks(&range, val_ax);
    if upright {
        if !inner {
            // The value axis' band is as wide as its widest label, 40 px at least.
            let widest = val_ticks
                .iter()
                .map(|v| estimate_text_width(&fmt_val_tick(*v, val_ax), val_px))
                .fold(0.0, f64::max);
            l.left += (widest + 6.0 - 40.0).max(0.0);
        }
        cat_plan = plan_categories(&l);
        if is_line && cat_plan.angle == 0.0 {
            // A line chart's last label stands half outside the plot.
            let last = cat_plan
                .lines
                .last()
                .filter(|_| (cat_plan.lines.len() - 1) % cat_plan.step == 0)
                .into_iter()
                .flatten()
                .map(|t| words_width(t, cat_px, cat_family))
                .fold(0.0, f64::max);
            l.right = l.right.min(free_right - last / 2.0 - 1.0).max(l.left + 1.0);
        }
        if cat_plan.angle < 0.0 && !inner {
            // Turned labels reach left of the first category, or right of the last from an axis at the top.
            let turn = cat_plan.angle.to_radians().cos();
            let pitch = l.pw() / slots;
            let first = if is_line { 0.0 } else { 0.5 };
            let count = categories.len();
            let reach = (0..count)
                .step_by(cat_plan.step)
                .map(|i| {
                    let beyond = if cat_top { count - 1 - i } else { i };
                    let w = words_width(&cat_plan.lines[i][0], cat_px, cat_family);
                    w * turn - (beyond as f64 + first) * pitch
                })
                .fold(0.0, f64::max);
            let most = wf * 0.2;
            if cat_top {
                l.right -= (reach + cat_px * 0.5 - (free_right - l.right)).clamp(0.0, most);
            } else {
                l.left += (reach + 2.0 - l.left).clamp(0.0, most);
            }
            cat_plan = plan_categories(&l);
        }
        cat_band(&mut l, &cat_plan, band);
    }

    if horizontal {
        // So does the last tick label under horizontal bars.
        let last = val_ticks
            .last()
            .map_or(0.0, |v| estimate_text_width(&fmt_axis(*v), val_px));
        l.right = l.right.min(free_right - last / 2.0 - 1.0).max(l.left + 1.0);
    }

    let label_series: Vec<(&str, &[f64])> = series
        .iter()
        .map(|s| (s.name.as_str(), s.values.as_slice()))
        .collect();
    let data_labels = labels::DataLabels::new(
        g,
        &label_series,
        &categories,
        chart_style.clone(),
        &theme.scheme,
        (wf, hf),
    );
    let mut placed: Vec<labels::Placed> = Vec::new();

    let mut o = String::new();
    let mut defs = String::new();
    let _ = write!(
        o,
        "<svg class=\"pptxv-chart-svg\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" preserveAspectRatio=\"none\" style=\"width: 100%; height: 100%; display: block;\">",
        n(l.w), n(l.h)
    );
    let defs_at = o.len();

    if let Some(t) = &title {
        t.draw(&mut o, l.w);
    }

    if is_radar {
        radar_body(
            &mut o,
            g,
            &series,
            &categories,
            &l,
            &palette,
            (&cat_style, cat_px),
        );
    } else if !horizontal {
        // Value axis (buildPrimaryAxis / buildGridlinesAndLabels)
        let show_grid = val_ax.major_gridlines;
        // `buildPrimaryAxis`: minor gridlines come before the major ticks, from `c:minorUnit`.
        if val_ax.minor_gridlines {
            for v in minor_ticks(&range, val_ax) {
                let y = value_y(v, &range, l.top, l.bottom);
                let _ = write!(
                    o,
                    "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{GRIDLINE_COLOR}\" stroke-width=\"0.5\" stroke-dasharray=\"1 2\" opacity=\"0.5\"></line>",
                    n(l.left), n(y), n(l.right), n(y)
                );
            }
        }
        let mut labels = String::new();
        let val_fam = family_css(&val_style.family);
        let val_fill = val_style
            .color
            .clone()
            .unwrap_or_else(|| AXIS_LABEL_COLOR.into());
        let major_tick = val_ax.major_tick_mark.as_deref();
        for v in &val_ticks {
            let y = value_y(*v, &range, l.top, l.bottom);
            if show_grid {
                push_line(&mut o, l.left, y, l.right, y, GRIDLINE_COLOR);
            }
            if let Some((a, b)) = val_tick(major_tick, 4.0) {
                push_line(&mut o, l.left + a, y, l.left + b, y, AXIS_LABEL_COLOR);
            }
            push_text(
                &mut labels,
                &Text {
                    x: l.left - 4.0,
                    y,
                    text: &fmt_val_tick(*v, val_ax),
                    anchor: "end",
                    size: val_px,
                    fill: &val_fill,
                    bold: val_style.bold,
                    family: &val_fam,
                    baseline: Some("central"),
                },
            );
        }
        o.push_str(&labels);
        if range.min < 0.0 && range.max > 0.0 {
            let y = value_y(0.0, &range, l.top, l.bottom);
            push_line(&mut o, l.left, y, l.right, y, "#94a3b8");
        }

        // Category labels (buildMultiLevelCategoryLabels) at the zero crossing
        // `horizontalAxisY`: the value axis' `c:crosses` / `c:crossesAt` place the category axis.
        let axis_y = match (val_ax.crosses.as_deref(), val_ax.crosses_at) {
            (Some("max"), _) => l.top,
            (Some("min"), _) => l.bottom,
            (crosses, at) if at.is_some() || crosses == Some("autoZero") => value_y(
                at.unwrap_or(0.0).clamp(range.min, range.max),
                &range,
                l.top,
                l.bottom,
            ),
            _ if cat_top => l.top,
            _ => l.bottom,
        };
        let cat_count = categories.len().max(1);
        let group_w = l.pw() / cat_count as f64;
        let cat_fam = family_css(&cat_style.family);
        let cat_fill = cat_style
            .color
            .clone()
            .unwrap_or_else(|| AXIS_LABEL_COLOR.into());
        // `buildCategoryAxisPlan`: a deleted category axis draws no labels (nor tick marks).
        for (i, c) in categories.iter().enumerate().step_by(cat_plan.step) {
            if c.is_empty() || cat_deleted {
                continue;
            }
            let lines = &cat_plan.lines[i];
            let x = if is_line {
                l.left + l.pw() * i as f64 / (cat_count.max(2) - 1) as f64
            } else {
                l.left + group_w * (i as f64 + 0.5)
            };
            let label = |o: &mut String, at: (f64, f64), text: &str, anchor: &str| {
                push_text(
                    o,
                    &Text {
                        x: at.0,
                        y: at.1,
                        text,
                        anchor,
                        size: cat_px,
                        fill: &cat_fill,
                        bold: cat_style.bold,
                        family: &cat_fam,
                        baseline: None,
                    },
                );
            };
            if cat_plan.angle == 0.0 {
                let rows = lines.len() as f64 - 1.0;
                for (k, line) in lines.iter().enumerate() {
                    let y = if cat_top {
                        axis_y - offset - 0.2 * cat_px - (rows - k as f64) * cat_px * LINE
                    } else {
                        axis_y + offset + 0.8 * cat_px + k as f64 * cat_px * LINE
                    };
                    label(&mut o, (x, y), line, "middle");
                }
                continue;
            }
            // Turned text starts or ends at its tick, its middle on it.
            let sin = cat_plan.angle.to_radians().sin();
            let y = if cat_top {
                axis_y - offset + cat_px * 0.2
            } else {
                axis_y + offset + cat_px * (0.35 + 0.35 * (1.0 - sin.abs()))
            };
            let _ = write!(
                o,
                "<g transform=\"translate({:.2} {:.2}) rotate({})\">",
                x - cat_px * 0.35 * sin,
                y,
                n(cat_plan.angle)
            );
            let ends = (cat_plan.angle < 0.0) != cat_top;
            label(
                &mut o,
                (0.0, 0.0),
                &lines[0],
                if ends { "end" } else { "start" },
            );
            o.push_str("</g>");
        }

        // Lines (buildLines): each series at its own (or running-sum) heights.
        if is_line {
            let esc_fn = |t: &str| esc(t);
            for (si, (s, ls)) in series.iter().zip(&line_series).enumerate() {
                let plot_vals = stacked_cum
                    .as_ref()
                    .map(|c| c[si].clone())
                    .unwrap_or_else(|| s.values.clone());
                let n_pts = line_cat_count;
                let xs: Vec<f64> = (0..plot_vals.len())
                    .map(|i| l.left + l.pw() * i as f64 / (n_pts.max(2) - 1) as f64)
                    .collect();
                let ys: Vec<f64> = plot_vals
                    .iter()
                    .map(|v| value_y(*v, &range, l.top, l.bottom))
                    .collect();
                let color = s
                    .color
                    .clone()
                    .unwrap_or_else(|| palette[si % palette.len()].clone());
                if let Some(dl) = &data_labels {
                    for (i, (x, y)) in xs.iter().zip(&ys).enumerate() {
                        let own = s.values.get(i).copied().unwrap_or(0.0);
                        dl.line_label(si, i, own, (*x, *y), &mut placed);
                    }
                }
                line::series_markup(
                    &mut o,
                    ls,
                    si,
                    &color,
                    &s.name,
                    &categories,
                    &s.values,
                    &xs,
                    &ys,
                    &esc_fn,
                    &fmt_axis,
                );
            }
        }
        // Bars (clustered)
        let gap = g.gap_width.unwrap_or(150.0) as i32;
        let overlap = g.overlap.unwrap_or(0.0) as i32;
        let geo = nitro_xml_render::chart::clustered_bar_geometry(
            group_w,
            series.len().max(1),
            gap,
            overlap,
        );
        let offs = (group_w - geo.cluster_width) / 2.0;
        if let Some(mode) = bar_stack {
            // One bar per category, sized by `c:gapWidth` alone (`stackedBarWidth`).
            let bar_w = stacked::bar_width(group_w, gap);
            let bar_x = (group_w - bar_w) / 2.0;
            let min_size = if mode == stacked::Mode::Stacked {
                1.0
            } else {
                0.5
            };
            for seg in stacked::segments(&series_values, cat_count, mode, &range, min_size, |v| {
                value_y(v, &range, l.top, l.bottom)
            }) {
                let (si, ci) = (seg.series, seg.point);
                let s = &series[si];
                let x = l.left + group_w * ci as f64 + bar_x;
                let base = s
                    .color
                    .clone()
                    .unwrap_or_else(|| palette[si % palette.len()].clone());
                let fill = if seg.raw < 0.0 && s.invert {
                    tint(&base, 0.5)
                } else {
                    base
                };
                let cat = categories.get(ci).map(String::as_str).unwrap_or("");
                let tip = tooltip(&s.name, cat, seg.raw);
                stacked::push_rect(
                    &mut o,
                    (x, seg.start, bar_w, seg.size),
                    &fill,
                    u8::from(mode == stacked::Mode::Stacked),
                    (si, ci),
                    &tip,
                );
                if let Some(dl) = &data_labels {
                    match mode {
                        stacked::Mode::Stacked => dl.column_label(
                            si,
                            ci,
                            seg.raw,
                            (x, seg.start, bar_w, seg.size),
                            Some("ctr"),
                            &mut placed,
                        ),
                        stacked::Mode::Percent => dl.percent_label(
                            si,
                            ci,
                            seg.share,
                            (x + bar_w / 2.0, seg.start + seg.size / 2.0 + 3.0),
                            false,
                            &mut placed,
                        ),
                    }
                }
            }
        }
        for ci in 0..(if is_line || bar_stack.is_some() {
            0
        } else {
            cat_count
        }) {
            for (si, s) in series.iter().enumerate() {
                let val = s.values.get(ci).copied().unwrap_or(0.0);
                let x = l.left + group_w * ci as f64 + offs + geo.step * si as f64;
                let zero_y = value_y(0.0, &range, l.top, l.bottom);
                let vy = value_y(val, &range, l.top, l.bottom);
                let base = s
                    .color
                    .clone()
                    .unwrap_or_else(|| palette[si % palette.len()].clone());
                let fill = if val < 0.0 && s.invert {
                    tint(&base, 0.5)
                } else {
                    base
                };
                let cat = categories.get(ci).map(String::as_str).unwrap_or("");
                let tip = [s.name.as_str(), cat]
                    .iter()
                    .filter(|p| !p.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                let tip = if tip.is_empty() {
                    fmt_axis(val)
                } else {
                    format!("{tip}: {}", fmt_axis(val))
                };
                let (ry, rh) = (zero_y.min(vy), (zero_y - vy).abs().max(1.0));
                if let Some(dl) = &data_labels {
                    dl.column_label(
                        si,
                        ci,
                        val,
                        (x, ry, geo.single_bar_width, rh),
                        None,
                        &mut placed,
                    );
                }
                let (fill, opacity) = match &s.picture {
                    Some((href, alpha)) => {
                        // buildPictureFillPatternDef: a stretch pattern over the mark's own box.
                        let id = format!("{}-chart-dpt-pic-{si}-{ci}", theme.picture_id_prefix);
                        let _ = write!(
                            defs,
                            "<pattern id=\"{id}\" patternUnits=\"userSpaceOnUse\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"><image href=\"{}\" x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\"></image></pattern>",
                            n(x), n(ry), n(geo.single_bar_width), n(rh), esc(href), n(geo.single_bar_width), n(rh)
                        );
                        (format!("url(#{id})"), alpha.unwrap_or(1.0))
                    }
                    None => (fill, 1.0),
                };
                let _ = write!(
                o,
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\" rx=\"1\" opacity=\"{}\" data-chart-part=\"dataPoint\" data-chart-series=\"{si}\" data-chart-point=\"{ci}\"><title>{}</title></rect>",
                n(x), n(ry), n(geo.single_bar_width), n(rh), fill, n(opacity), esc(&tip)
            );
            }
        }
        // Category tick marks
        if let Some((a, b)) =
            cat_tick(cat_ax.major_tick_mark.as_deref(), 4.0, cat_top).filter(|_| !cat_deleted)
        {
            for i in 0..cat_count {
                let x = l.left + group_w * (i as f64 + 0.5);
                push_line(&mut o, x, axis_y + a, x, axis_y + b, AXIS_LABEL_COLOR);
            }
        }
    } else {
        // buildHorizontalBarViewModel: categories down the left, values along the bottom.
        let x_of = |v: f64| {
            let ratio = (v - range.min) / range.span;
            if range.reverse {
                l.right - ratio * (l.right - l.left)
            } else {
                l.left + ratio * (l.right - l.left)
            }
        };
        let unit = range.unit.filter(|u| u.is_finite() && *u > 0.0);
        let ticks: Vec<f64> = match unit {
            Some(u)
                if ((range.max - range.min) / u).round() >= 1.0
                    && ((range.max - range.min) / u).round() <= 100.0 =>
            {
                let steps = ((range.max - range.min) / u).round() as usize;
                (0..=steps).map(|i| range.min + u * i as f64).collect()
            }
            _ => (0..=5)
                .map(|i| range.min + range.span / 5.0 * i as f64)
                .collect(),
        };
        let val_fam = family_css(&val_style.family);
        let val_fill = val_style.color.as_deref().unwrap_or(AXIS_LABEL_COLOR);
        if val_ax.major_gridlines {
            for v in &ticks {
                let x = x_of(*v);
                push_line(&mut o, x, l.top, x, l.bottom, GRIDLINE_COLOR);
            }
        }
        // Every tick label that has room beside its neighbours.
        let widest = ticks
            .iter()
            .map(|v| estimate_text_width(&fmt_axis(*v), val_px))
            .fold(0.0, f64::max);
        let pitch = l.pw() / (ticks.len().max(2) - 1) as f64;
        let every = (((widest + val_px * 0.3) / pitch).ceil() as usize).max(1);
        for v in ticks.iter().step_by(every) {
            push_text(
                &mut o,
                &Text {
                    x: x_of(*v),
                    y: l.bottom + 12.0 + (val_px - DEFAULT_TEXT_PX).max(0.0) * 0.85,
                    text: &fmt_axis(*v),
                    anchor: "middle",
                    size: val_px,
                    fill: val_fill,
                    bold: val_style.bold,
                    family: &val_fam,
                    baseline: None,
                },
            );
        }
        if range.min < 0.0 && range.max > 0.0 {
            let x = x_of(0.0);
            push_line(&mut o, x, l.top, x, l.bottom, "#94a3b8");
        }
        let cat_count = categories.len().max(1);
        let band = (l.bottom - l.top).max(1.0) / cat_count as f64;
        // PowerPoint and Excel draw a `minMax` category axis on a bar chart from the bottom up:
        // the first category sits at the bottom, and within a cluster the first series is the
        // lowest bar (#1183). `maxMin` charts go to the shared painter above. The upstream
        // reference draws top-down; that difference is listed in parity/visual/intended-diffs.json.
        let row_top = |ci: usize| l.top + band * (cat_count - 1 - ci.min(cat_count - 1)) as f64;
        let series_slots = series.len().max(1);
        let cat_fam = family_css(&cat_style.family);
        // Names thin out where a row is shorter than its text.
        let every = ((cat_px / band).ceil() as usize).max(1);
        let most = ((band * every as f64 / (cat_px * LINE)).floor() as usize).max(1);
        for (i, lines) in names.iter().enumerate().step_by(every) {
            let shown = lines.len().min(most);
            for (k, line) in lines[..shown].iter().enumerate() {
                let line = if k + 1 == most && lines.len() > most {
                    format!("{line}…")
                } else {
                    line.clone()
                };
                push_text(
                    &mut o,
                    &Text {
                        x: l.left - 4.0,
                        y: row_top(i)
                            + band * 0.5
                            + (k as f64 - (shown as f64 - 1.0) / 2.0) * cat_px * LINE,
                        text: &line,
                        anchor: "end",
                        size: cat_px,
                        fill: cat_style.color.as_deref().unwrap_or(AXIS_LABEL_COLOR),
                        bold: cat_style.bold,
                        family: &cat_fam,
                        baseline: Some("central"),
                    },
                );
            }
        }
        let gap = g.gap_width.unwrap_or(150.0) as i32;
        let overlap = g.overlap.unwrap_or(0.0) as i32;
        let geo = nitro_xml_render::chart::clustered_bar_geometry(
            band,
            series.len().max(1),
            gap,
            overlap,
        );
        let offs = (band - geo.cluster_width) / 2.0;
        let zero_x = x_of(0.0);
        if let Some(mode) = bar_stack {
            let bar_h = stacked::bar_width(band, gap);
            let bar_y = (band - bar_h) / 2.0;
            for seg in stacked::segments(&series_values, cat_count, mode, &range, 0.5, x_of) {
                let (si, ci) = (seg.series, seg.point);
                let s = &series[si];
                let y = row_top(ci) + bar_y;
                let fill = s
                    .color
                    .clone()
                    .unwrap_or_else(|| palette[si % palette.len()].clone());
                let cat = categories.get(ci).map(String::as_str).unwrap_or("");
                let tip = tooltip(&s.name, cat, seg.raw);
                stacked::push_rect(
                    &mut o,
                    (seg.start, y, seg.size, bar_h),
                    &fill,
                    1,
                    (si, ci),
                    &tip,
                );
                if let Some(dl) = &data_labels {
                    match mode {
                        stacked::Mode::Stacked => dl.bar_label(
                            si,
                            ci,
                            seg.raw,
                            (seg.start, y, seg.size, bar_h),
                            Some("ctr"),
                            &mut placed,
                        ),
                        stacked::Mode::Percent => dl.percent_label(
                            si,
                            ci,
                            seg.share,
                            (seg.start + seg.size / 2.0, y + bar_h / 2.0),
                            true,
                            &mut placed,
                        ),
                    }
                }
            }
        }
        for ci in 0..(if bar_stack.is_some() { 0 } else { cat_count }) {
            for (si, s) in series.iter().enumerate() {
                let val = s.values.get(ci).copied().unwrap_or(0.0);
                let vx = x_of(val);
                let base = s
                    .color
                    .clone()
                    .unwrap_or_else(|| palette[si % palette.len()].clone());
                let fill = if val < 0.0 && s.invert {
                    tint(&base, 0.5)
                } else {
                    base
                };
                let cat = categories.get(ci).map(String::as_str).unwrap_or("");
                let tip = tooltip(&s.name, cat, val);
                let (bx, by, bw) = (
                    zero_x.min(vx),
                    row_top(ci)
                        + offs
                        + geo.step * (series_slots - 1 - si.min(series_slots - 1)) as f64,
                    (vx - zero_x).abs().max(1.0),
                );
                if let Some(dl) = &data_labels {
                    dl.bar_label(
                        si,
                        ci,
                        val,
                        (bx, by, bw, geo.single_bar_width),
                        None,
                        &mut placed,
                    );
                }
                let _ = write!(
                    o,
                    "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\" rx=\"1\" opacity=\"1\" data-chart-part=\"dataPoint\" data-chart-series=\"{si}\" data-chart-point=\"{ci}\"><title>{}</title></rect>",
                    n(bx),
                    n(by),
                    n(bw),
                    n(geo.single_bar_width),
                    fill,
                    esc(&tip)
                );
            }
        }
    }

    // `c:userShapes` drawing overlay (layered after the marks, before the legend).
    if let Some(xml) = user_shapes_xml {
        o.push_str(&super::chart_user_shapes::overlay_svg(
            xml,
            l.w,
            l.h,
            &theme.scheme,
        ));
    }
    // Data labels paint over the marks and the user-shape overlay, under the legend.
    let above = title_band.unwrap_or(0.0);
    let below = legend
        .as_ref()
        .filter(|legend| legend.side == 'b')
        .map_or(0.0, |legend| legend.reserve);
    labels::spread(&mut placed, (0.0, above, l.w, l.h - above - below));
    labels::write_labels(&mut o, &placed);
    // Legend (buildLegend + computeChartLegendLayout)
    if let Some(legend) = &legend {
        legend.draw(&mut o);
    }
    if !defs.is_empty() {
        o.insert_str(defs_at, &format!("<defs>{defs}</defs>"));
    }
    o.push_str("</svg>");
    let _ = THEME_SLOTS;
    Some(o)
}
