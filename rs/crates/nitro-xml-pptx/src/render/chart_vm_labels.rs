// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/pptx/render/chart-data-label-text.ts,
// chart-data-label-anchor.ts, chart-label-lines.ts, chart-manual-layout.ts (`applyLabelManualLayout`),
// chart-pie-labels.ts (pie text, font and drag hooks) and the label paths of chart-cartesian-bars.ts, chart-horizontal-bars.ts and
// chart-cartesian-line-area.ts; changes listed in PROVENANCE.md.
//! Data labels (`c:dLbls`) for the pptx bar / column / line / pie view model: what a label says
//! (`c:showSerName`, `c:showCatName`, `c:showVal`, `c:showPercent`, `c:separator`, the
//! point-then-series-then-chart-type cascade and its number format), where it sits (`c:dLblPos`,
//! a per-point `c:dLbl/c:layout` drag) and how it is drawn (the `txPr` cascade over the chart
//! text style).
//!
//! Label boxes, callouts, leader lines, legend keys, value-from-cells ranges and the run
//! formatting of a custom label are not drawn; [`undrawn_features`] names them for a notice.

use std::collections::HashMap;
use std::fmt::Write as _;

use nitro_xml_opc::chart::{
    ChartDataLabel, ChartDataLabelOptions, ChartPlotGroup, ChartSpaceSeries,
};
use nitro_xml_render::chart::label_fit::{separate, Area, LabelBox};
use nitro_xml_render::chart::{
    format_chart_number_with_color, group_shows_data_labels, resolve_manual_layout_rect,
    ChartLayoutRect,
};

use super::{def_rpr, esc, family_css, fmt_axis, merge, n, TextStyle, PX_PER_PT};

/// `DEFAULT_CHART_DATA_LABEL_PX`: PowerPoint's 9 pt data-label size in px.
const DEFAULT_LABEL_PX: f64 = 9.0 * PX_PER_PT;
/// `DATA_LABEL_LINE_HEIGHT`: one line box as a fraction of the font size.
const LINE_HEIGHT: f64 = 1.2207;
const DEFAULT_SEPARATOR: &str = ", ";
const CATEGORY_PERCENT_SEPARATOR: &str = "\n";
const LABEL_FILL: &str = "#334155";
/// `resolveMarkerLabelAnchor`'s default offset from the marker.
const MARKER_OFFSET: f64 = 7.0;

/// One series' label inputs.
struct SeriesLabels<'a> {
    name: &'a str,
    values: &'a [f64],
    /// `series.numberFormat`: the series' `c:dLbls/c:numFmt`, else its value cache's format code.
    number_format: Option<String>,
    /// `series.dataLabelOptions`: present only when the series' `c:dLbls` carries any option.
    options: Option<&'a ChartDataLabelOptions>,
    points: &'a [ChartDataLabel],
    style: Option<TextStyle>,
}

/// The resolved data labels of the first plot group.
pub(super) struct DataLabels<'a> {
    chart: Option<&'a ChartDataLabelOptions>,
    chart_style: Option<TextStyle>,
    series: Vec<SeriesLabels<'a>>,
    categories: &'a [String],
    scheme: &'a HashMap<String, String>,
    /// `chartData.style.textStyle`: chart-wide `txPr` over the theme minor font.
    base: TextStyle,
    /// The chart element's pixel box, which a manual layout's fractions are measured against.
    frame: (f64, f64),
}

/// A label ready to paint (an `SvgText`).
pub(super) struct Placed {
    x: f64,
    y: f64,
    text: String,
    size: f64,
    fill: String,
    anchor: &'static str,
    central: bool,
    bold: Option<bool>,
    italic: Option<bool>,
    family: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Anchor {
    x: f64,
    y: f64,
    anchor: &'static str,
    central: bool,
}

const POSITIONS: [&str; 9] = [
    "bestFit", "b", "ctr", "inBase", "inEnd", "l", "outEnd", "r", "t",
];

fn position(p: &Option<String>) -> Option<&str> {
    p.as_deref().filter(|p| POSITIONS.contains(p))
}

fn trimmed_format(o: &ChartDataLabelOptions) -> Option<String> {
    o.number_format
        .as_ref()
        .map(|f| f.format_code.trim().to_string())
        .filter(|f| !f.is_empty())
}

/// Whether `parseChartDataLabelOptions` would have produced any field for this group, which is
/// when upstream attaches it to the series at all.
fn has_options(o: &ChartDataLabelOptions) -> bool {
    o.show_value.is_some()
        || o.show_category_name.is_some()
        || o.show_series_name.is_some()
        || o.show_percent.is_some()
        || o.show_legend_key.is_some()
        || o.show_bubble_size.is_some()
        || position(&o.position).is_some()
        || o.separator.is_some()
        || trimmed_format(o).is_some()
        || o.tx_pr.is_some()
        || o.sp_pr.is_some()
        || o.ext_lst.is_some()
}

impl<'a> DataLabels<'a> {
    /// The labels of `group` (`series` are its `(name, values)` as the view model draws them), or
    /// `None` when the group shows no labels (`style.hasDataLabels`).
    pub(super) fn new(
        group: &'a ChartPlotGroup,
        series: &[(&'a str, &'a [f64])],
        categories: &'a [String],
        base: TextStyle,
        scheme: &'a HashMap<String, String>,
        frame: (f64, f64),
    ) -> Option<Self> {
        if !group_shows_data_labels(group) {
            return None;
        }
        let style_of = |o: &ChartDataLabelOptions| def_rpr(o.tx_pr.as_ref(), scheme);
        let series = group
            .series
            .iter()
            .zip(series)
            .map(|(s, (name, values))| series_labels(s, name, values, &style_of))
            .collect();
        let chart = group.data_labels.as_ref().map(|d| &d.options);
        Some(Self {
            chart,
            chart_style: chart.and_then(style_of),
            series,
            categories,
            scheme,
            base,
            frame,
        })
    }

    fn point(&self, si: usize, pi: usize) -> Option<&'a ChartDataLabel> {
        self.series[si]
            .points
            .iter()
            .find(|l| l.index == Some(pi as i64))
    }

    /// `resolveDataLabelContent`'s `c:dLbl` > `c:ser/c:dLbls` > `c:*Chart/c:dLbls` cascade of a flag.
    fn pick(
        &self,
        si: usize,
        pi: usize,
        get: impl Fn(&ChartDataLabelOptions) -> Option<bool>,
    ) -> Option<bool> {
        self.point(si, pi)
            .and_then(|p| get(&p.options))
            .or_else(|| self.series[si].options.and_then(&get))
            .or_else(|| self.chart.and_then(&get))
    }

    /// `buildDataLabelText`: the label's text and the number format's `[Red]`-style colour, or
    /// `None` when the label is deleted or says nothing.
    fn text(&self, si: usize, pi: usize, value: f64) -> Option<(String, Option<&'static str>)> {
        let s = &self.series[si];
        let point = self.point(si, pi);
        if point.is_some_and(|p| p.options.deleted == Some(true)) {
            return None;
        }
        if let Some(custom) = point.and_then(custom_text) {
            return Some((custom, None));
        }
        let show_val = self.pick(si, pi, |o| o.show_value);
        let show_cat = self.pick(si, pi, |o| o.show_category_name);
        let show_ser = self.pick(si, pi, |o| o.show_series_name);
        let show_pct = self.pick(si, pi, |o| o.show_percent);
        let any_declared = [
            show_val,
            show_cat,
            show_ser,
            show_pct,
            self.show_bubble(si, pi),
        ]
        .iter()
        .any(Option::is_some);
        // Labels switched on by one series' own `c:dLbls` must not leak onto a sibling that
        // declares nothing.
        let sibling_owns = !any_declared
            && self.chart.is_none()
            && s.options.is_none()
            && self
                .series
                .iter()
                .enumerate()
                .any(|(i, o)| i != si && o.options.is_some());
        let show_value = if any_declared {
            show_val == Some(true)
        } else {
            !sibling_owns
        };
        let separator = point
            .and_then(|p| p.options.separator.clone())
            .or_else(|| s.options.and_then(|o| o.separator.clone()))
            .or_else(|| self.chart.and_then(|o| o.separator.clone()))
            .unwrap_or_else(|| {
                if show_cat == Some(true) && show_pct == Some(true) {
                    CATEGORY_PERCENT_SEPARATOR.to_string()
                } else {
                    DEFAULT_SEPARATOR.to_string()
                }
            });
        let format = point
            .and_then(|p| trimmed_format(&p.options))
            .or_else(|| s.options.and_then(trimmed_format))
            .or_else(|| self.chart.and_then(trimmed_format))
            .or_else(|| s.number_format.clone());

        let mut parts: Vec<String> = Vec::new();
        let mut value_color = None;
        if show_ser == Some(true) && !s.name.is_empty() {
            parts.push(s.name.to_string());
        }
        if show_cat == Some(true) {
            if let Some(c) = self.categories.get(pi).filter(|c| !c.is_empty()) {
                parts.push(c.clone());
            }
        }
        if show_value {
            match format_chart_number_with_color(value, format.as_deref()) {
                Some((text, color)) => {
                    parts.push(text);
                    value_color = color;
                }
                None => parts.push(fmt_axis(value)),
            }
        }
        if show_pct == Some(true) {
            let base: f64 = s.values.iter().map(|v| v.abs()).sum();
            parts.push(if base > 0.0 {
                format!("{}%", (value.abs() / base * 100.0 + 0.5).floor())
            } else {
                "0%".to_string()
            });
        }
        // `c:showBubbleSize` has no bubble sizes to show on a bar or a line.
        let text = parts.join(&separator);
        if text.is_empty() {
            return None;
        }
        let color = (parts.len() == 1 && show_value)
            .then_some(value_color)
            .flatten();
        Some((text, color))
    }

    fn show_bubble(&self, si: usize, pi: usize) -> Option<bool> {
        self.pick(si, pi, |o| o.show_bubble_size)
    }

    /// `c:dLblPos` through the cascade; `default` applies when no level authors one.
    fn position(&self, si: usize, pi: usize, default: Option<&'static str>) -> Option<&str> {
        self.point(si, pi)
            .and_then(|p| position(&p.options.position))
            .or_else(|| self.series[si].options.and_then(|o| position(&o.position)))
            .or_else(|| self.chart.and_then(|o| position(&o.position)))
            .or(default)
    }

    /// The label font: chart text style, then the group, series and point `txPr`
    /// (`resolveDataLabelTextStyle`); a field no level sets keeps the label default.
    fn font(&self, si: usize, pi: usize) -> TextStyle {
        let point = self
            .point(si, pi)
            .and_then(|p| def_rpr(p.options.tx_pr.as_ref(), self.scheme));
        let mut style = self.base.clone();
        for level in [
            self.chart_style.as_ref(),
            self.series[si].style.as_ref(),
            point.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            style = merge(&style, level);
        }
        style
    }

    /// `applyLabelManualLayout`: the per-point `c:dLbl/c:layout` drag, on top of the anchor.
    fn dragged(&self, si: usize, pi: usize, anchor: Anchor) -> Anchor {
        let Some(layout) = self.point(si, pi).and_then(|p| p.layout.as_ref()) else {
            return anchor;
        };
        match resolve_manual_layout_rect(
            Some(&layout.manual),
            self.frame.0,
            self.frame.1,
            ChartLayoutRect {
                x: anchor.x,
                y: anchor.y,
                width: 1.0,
                height: 1.0,
            },
        ) {
            Some(r) => Anchor {
                x: r.x,
                y: r.y,
                ..anchor
            },
            None => anchor,
        }
    }

    fn place(&self, si: usize, pi: usize, text: String, color: Option<&str>, a: Anchor) -> Placed {
        let font = self.font(si, pi);
        Placed {
            x: a.x,
            y: a.y,
            text,
            size: font.size_pt.map_or(DEFAULT_LABEL_PX, |p| p * PX_PER_PT),
            fill: font
                .color
                .clone()
                .unwrap_or_else(|| color.unwrap_or(LABEL_FILL).to_string()),
            anchor: a.anchor,
            central: a.central,
            bold: font.bold,
            italic: font.italic,
            family: family_css(&font.family),
        }
    }

    /// A column's label (`buildBars`, `pushStackedBarLabels`): `rect` is the bar or segment
    /// `(x, y, w, h)`; `default` is the position when no level authors one (none for a clustered
    /// column, `ctr` for a stacked segment).
    pub(super) fn column_label(
        &self,
        si: usize,
        pi: usize,
        value: f64,
        rect: (f64, f64, f64, f64),
        default: Option<&'static str>,
        out: &mut Vec<Placed>,
    ) {
        let Some((text, color)) = self.text(si, pi, value) else {
            return;
        };
        let a = bar_anchor(self.position(si, pi, default), rect, value, true);
        let a = self.dragged(si, pi, a);
        out.push(self.place(si, pi, text, color, a));
    }

    /// A horizontal bar's label (`buildHorizontalBarViewModel`): upstream prints the value in the
    /// series number format here, whatever the label flags say. `default` is the position when no
    /// level authors one (none for a clustered bar, `ctr` for a stacked segment).
    pub(super) fn bar_label(
        &self,
        si: usize,
        pi: usize,
        value: f64,
        rect: (f64, f64, f64, f64),
        default: Option<&'static str>,
        out: &mut Vec<Placed>,
    ) {
        let s = &self.series[si];
        let text = match format_chart_number_with_color(value, s.number_format.as_deref()) {
            Some((text, _)) => text,
            None => fmt_axis(value),
        };
        let a = bar_anchor(self.position(si, pi, default), rect, value, false);
        let a = self.dragged(si, pi, a);
        out.push(self.place(si, pi, text, None, a));
    }

    /// A percentStacked segment's label (`buildPercentStackedBars`, `buildHorizontalBarViewModel`):
    /// the rounded share in white bold, centred on the segment whatever the flags, position and
    /// text say; only the `txPr` cascade restyles it. `at` is the label's anchor; `central` is the
    /// horizontal bar's `dominant-baseline`, a column's label is nudged down by the caller instead.
    pub(super) fn percent_label(
        &self,
        si: usize,
        pi: usize,
        share: f64,
        at: (f64, f64),
        central: bool,
        out: &mut Vec<Placed>,
    ) {
        let font = self.font(si, pi);
        // `Math.round`: halves go up; `as i64` also turns -0 into 0.
        let text = format!("{}%", (share + 0.5).floor() as i64);
        out.push(Placed {
            x: at.0,
            y: at.1,
            text,
            size: font.size_pt.map_or(DEFAULT_LABEL_PX, |p| p * PX_PER_PT),
            fill: font.color.clone().unwrap_or_else(|| "#ffffff".to_string()),
            anchor: "middle",
            central,
            bold: font.bold.or(Some(true)),
            italic: font.italic,
            family: family_css(&font.family),
        });
    }

    /// A line marker's label (`buildLineArea`): `point` is the marker; `value` the point's own
    /// value (not its running sum on a stacked line). Right of the marker unless authored.
    pub(super) fn line_label(
        &self,
        si: usize,
        pi: usize,
        value: f64,
        point: (f64, f64),
        out: &mut Vec<Placed>,
    ) {
        let Some((text, color)) = self.text(si, pi, value) else {
            return;
        };
        let a = marker_anchor(self.position(si, pi, Some("r")), point, MARKER_OFFSET);
        let a = self.dragged(si, pi, a);
        out.push(self.place(si, pi, text, color, a));
    }

    /// A pie slice's label text (`labelText` of `buildPieViewModel`) and the number format's
    /// colour; `None` when the point's label is deleted or says nothing.
    pub(super) fn pie_text(&self, pi: usize, value: f64) -> Option<(String, Option<&'static str>)> {
        self.text(0, pi, value)
    }

    /// The slice's `c:dLblPos` through the point > series > chart cascade.
    pub(super) fn pie_position(&self, pi: usize) -> Option<&str> {
        self.position(0, pi, None)
    }

    /// `applyManualDrag`: the point's `c:dLbl/c:layout` drag applied in frame space. The pie lays
    /// out on an `svg`-sized square letterboxed inside the element box, so the offset is converted.
    pub(super) fn pie_drag(&self, pi: usize, (x, y): (f64, f64), svg: (f64, f64)) -> (f64, f64) {
        let off = ((self.frame.0 - svg.0) / 2.0, (self.frame.1 - svg.1) / 2.0);
        let a = self.dragged(
            0,
            pi,
            Anchor {
                x: x + off.0,
                y: y + off.1,
                anchor: "middle",
                central: true,
            },
        );
        (a.x - off.0, a.y - off.1)
    }

    /// A pie label ready to paint (`labelTextStyle`): the size and family come from the `txPr`
    /// cascade, `default_bold` applies unless a `txPr` sets the weight, and the number-format
    /// colour wins over the `txPr` colour, which wins over `default_fill`. Italic is not carried
    /// over, as upstream's `labelTextStyle` drops it.
    pub(super) fn pie_place(
        &self,
        pi: usize,
        text: String,
        number_color: Option<&str>,
        default_fill: &str,
        default_bold: Option<bool>,
        at: ((f64, f64), &'static str),
    ) -> Placed {
        let font = self.font(0, pi);
        Placed {
            x: (at.0).0,
            y: (at.0).1,
            text,
            size: font.size_pt.map_or(DEFAULT_LABEL_PX, |p| p * PX_PER_PT),
            fill: number_color
                .map(String::from)
                .or_else(|| font.color.clone())
                .unwrap_or_else(|| default_fill.to_string()),
            anchor: at.1,
            central: true,
            bold: font.bold.or(default_bold),
            italic: None,
            family: family_css(&font.family),
        }
    }
}

impl Placed {
    /// `dataLabelBoxSize` (px): the widest line plus padding, by the line count.
    pub(super) fn box_size(&self) -> (f64, f64) {
        let lines: Vec<&str> = self.text.split('\n').collect();
        let widest = lines
            .iter()
            .map(|l| estimate_text_width(l, self.size))
            .fold(f64::NEG_INFINITY, f64::max);
        (
            widest + PAD_X * 2.0,
            lines.len() as f64 * self.size * LINE_HEIGHT + PAD_Y * 2.0,
        )
    }

    pub(super) fn at(mut self, (x, y): (f64, f64)) -> Self {
        self.x = x;
        self.y = y;
        self
    }
}

/// Keep the labels inside `area` and off each other ([`separate`]).
pub(super) fn spread(labels: &mut [Placed], area: Area) {
    let mut boxes: Vec<LabelBox> = labels
        .iter()
        .map(|l| {
            let lines = l.text.split('\n').count() as f64;
            let w = l
                .text
                .split('\n')
                .map(|t| super::estimate_text_width(t, l.size))
                .fold(0.0, f64::max);
            // A label not centred on its line stands on it.
            let middle = if l.central {
                l.y
            } else {
                l.y - l.size * 0.35 + (lines - 1.0) * l.size * LINE_HEIGHT / 2.0
            };
            LabelBox {
                x: match l.anchor {
                    "middle" => l.x,
                    "end" => l.x - w / 2.0,
                    _ => l.x + w / 2.0,
                },
                y: middle,
                w,
                h: ((lines - 1.0) * LINE_HEIGHT + 0.85) * l.size,
            }
        })
        .collect();
    let before = boxes.clone();
    separate(&mut boxes, area);
    for ((l, was), now) in labels.iter_mut().zip(&before).zip(&boxes) {
        l.x += now.x - was.x;
        l.y += now.y - was.y;
    }
}

/// `DATA_LABEL_PAD_X` / `DATA_LABEL_PAD_Y`: COM's 3 pt and 1.5 pt of padding around a label.
const PAD_X: f64 = 3.0 * PX_PER_PT;
const PAD_Y: f64 = 1.5 * PX_PER_PT;

/// `estimateChartTextWidth`, upstream's no-canvas fallback of `measureChartTextWidth` (this port
/// has no canvas to measure with); `text.length` counts UTF-16 code units.
fn estimate_text_width(text: &str, size: f64) -> f64 {
    text.encode_utf16().count() as f64 * size * 0.52
}

fn series_labels<'a>(
    s: &'a ChartSpaceSeries,
    name: &'a str,
    values: &'a [f64],
    style_of: &impl Fn(&ChartDataLabelOptions) -> Option<TextStyle>,
) -> SeriesLabels<'a> {
    let group = s.data_labels.as_ref();
    let options = group.map(|d| &d.options).filter(|o| has_options(o));
    let source_format = s
        .values
        .as_ref()
        .filter(|v| v.kind.as_deref() == Some("numRef"))
        .and_then(|v| v.cache.as_ref())
        .and_then(|c| c.format_code.as_deref())
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .map(String::from);
    SeriesLabels {
        name,
        values,
        number_format: options.and_then(trimmed_format).or(source_format),
        options,
        points: group.map_or(&[], |d| d.labels.as_slice()),
        style: group.and_then(|d| style_of(&d.options)),
    }
}

/// A point's literal `c:dLbl/c:tx/c:rich` text, which replaces every other component.
fn custom_text(p: &ChartDataLabel) -> Option<String> {
    let rich = p.tx.as_ref()?.rich.as_ref()?;
    let text: String = rich
        .body
        .paragraphs
        .iter()
        .flat_map(|para| para.runs.iter().map(|r| r.text.as_str()))
        .collect();
    (!text.is_empty()).then_some(text)
}

/// `resolveBarLabelAnchor`.
fn bar_anchor(
    position: Option<&str>,
    (x, y, w, h): (f64, f64, f64, f64),
    value: f64,
    vertical: bool,
) -> Anchor {
    let positive = value >= 0.0;
    let at = |x, y, anchor, central| Anchor {
        x,
        y,
        anchor,
        central,
    };
    if vertical {
        let mid_x = x + w / 2.0;
        return match position {
            Some("ctr") => at(mid_x, y + h / 2.0, "middle", true),
            Some("inBase") => at(
                mid_x,
                if positive { y + h - 4.0 } else { y + 10.0 },
                "middle",
                false,
            ),
            Some("inEnd") => at(
                mid_x,
                if positive { y + 10.0 } else { y + h - 4.0 },
                "middle",
                false,
            ),
            // outEnd / bestFit / absent: beyond the value end.
            _ => at(
                mid_x,
                if positive { y - 4.0 } else { y + h + 10.0 },
                "middle",
                false,
            ),
        };
    }
    let mid_y = y + h / 2.0;
    match position {
        Some("ctr") => at(x + w / 2.0, mid_y, "middle", true),
        Some("inBase") => at(
            if positive { x + 4.0 } else { x + w - 4.0 },
            mid_y,
            if positive { "start" } else { "end" },
            true,
        ),
        Some("inEnd") => at(
            if positive { x + w - 4.0 } else { x + 4.0 },
            mid_y,
            if positive { "end" } else { "start" },
            true,
        ),
        _ => at(
            if positive { x + w + 4.0 } else { x - 4.0 },
            mid_y,
            if positive { "start" } else { "end" },
            true,
        ),
    }
}

/// `resolveMarkerLabelAnchor`.
fn marker_anchor(position: Option<&str>, (x, y): (f64, f64), offset: f64) -> Anchor {
    let at = |x, y, anchor, central| Anchor {
        x,
        y,
        anchor,
        central,
    };
    match position {
        Some("ctr") => at(x, y, "middle", true),
        Some("b") => at(x, y + offset + 4.0, "middle", false),
        Some("l") => at(x - offset - 3.0, y, "end", true),
        Some("r") => at(x + offset + 3.0, y, "start", true),
        // t / bestFit / inBase / inEnd / outEnd: above the marker.
        _ => at(x, y - offset, "middle", false),
    }
}

/// Paint the labels as `<text>` elements. A label with a line break (a `\n` separator) paints
/// one element per line (`splitLabelLines`).
pub(super) fn write_labels(o: &mut String, labels: &[Placed]) {
    for l in labels {
        let lines: Vec<&str> = l
            .text
            .split('\n')
            .map(|s| s.trim_end_matches('\r'))
            .collect();
        let step = l.size * LINE_HEIGHT;
        let top = if lines.len() > 1 && l.central {
            l.y - (lines.len() - 1) as f64 * step / 2.0
        } else {
            l.y
        };
        for (i, line) in lines.iter().enumerate() {
            let y = if lines.len() > 1 {
                top + i as f64 * step
            } else {
                l.y
            };
            let _ = write!(
                o,
                "<text x=\"{}\" y=\"{}\" text-anchor=\"{}\" font-size=\"{}\" fill=\"{}\" font-weight=\"{}\" font-style=\"{}\"",
                n(l.x),
                n(y),
                l.anchor,
                n(l.size),
                l.fill,
                if l.bold == Some(true) { "bold" } else { "normal" },
                if l.italic == Some(true) { "italic" } else { "normal" },
            );
            if let Some(f) = &l.family {
                let _ = write!(o, " font-family=\"{}\"", esc(f));
            }
            if l.central {
                o.push_str(" dominant-baseline=\"central\"");
            }
            let _ = write!(o, " opacity=\"1\">{}</text>", esc(line));
        }
    }
}

/// What the group's labels ask for that this port does not draw, for a notice.
pub(super) fn undrawn_features(group: &ChartPlotGroup) -> Vec<&'static str> {
    let mut levels: Vec<&ChartDataLabelOptions> = Vec::new();
    let mut points: Vec<&ChartDataLabel> = Vec::new();
    let mut leader_lines = false;
    for d in group
        .data_labels
        .iter()
        .chain(group.series.iter().filter_map(|s| s.data_labels.as_ref()))
    {
        levels.push(&d.options);
        points.extend(d.labels.iter());
        leader_lines |=
            d.show_leader_lines == Some(true) && d.labels.iter().any(|l| l.layout.is_some());
    }
    let everything = || {
        levels
            .iter()
            .copied()
            .chain(points.iter().map(|p| &p.options))
    };
    let mut out = Vec::new();
    let boxed = |o: &ChartDataLabelOptions| {
        o.sp_pr.as_ref().is_some_and(|p| {
            !matches!(
                p.fill,
                None | Some(nitro_xml_opc::drawingml::DrawingFill::None)
            ) || p.line.is_some()
        }) || o.ext_lst.as_deref().is_some_and(|x| x.contains("prstGeom"))
    };
    if everything().any(boxed) {
        out.push("data label boxes and callouts");
    }
    if leader_lines {
        out.push("leader lines from moved data labels");
    }
    if everything().any(|o| o.show_legend_key == Some(true)) {
        out.push("legend keys in data labels");
    }
    if everything().any(|o| {
        o.ext_lst
            .as_deref()
            .is_some_and(|x| x.contains("datalabelsRange"))
    }) {
        out.push("data label values from cells");
    }
    if points
        .iter()
        .any(|p| p.tx.as_ref().is_some_and(|t| t.rich.is_some()))
    {
        out.push("rich-text data label formatting (the text is drawn, its run formatting is not)");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use nitro_xml_opc::chart::parse_chart_space_xml;

    fn space(
        group: &str,
        series_labels: &str,
        cat_labels: &str,
    ) -> nitro_xml_opc::chart::ChartSpace {
        let xml = format!(
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:plotArea><c:layout/><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:v>Sales</c:v></c:tx>{series_labels}<c:cat><c:strLit><c:ptCount val="2"/><c:pt idx="0"><c:v>North</c:v></c:pt><c:pt idx="1"><c:v>South</c:v></c:pt></c:strLit></c:cat><c:val><c:numRef><c:f>S!A1</c:f><c:numCache><c:formatCode>0.0</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>1234.5</c:v></c:pt><c:pt idx="1"><c:v>-3</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>{group}{cat_labels}<c:axId val="1"/><c:axId val="2"/></c:barChart></c:plotArea></c:chart></c:chartSpace>"#
        );
        parse_chart_space_xml(&xml).chart_space
    }

    static VALUES: [f64; 2] = [1234.5, -3.0];

    fn labels<'a>(
        space: &'a nitro_xml_opc::chart::ChartSpace,
        cats: &'a [String],
        scheme: &'a HashMap<String, String>,
    ) -> DataLabels<'a> {
        DataLabels::new(
            &space.plot_area.groups[0],
            &[("Sales", &VALUES)],
            cats,
            TextStyle::default(),
            scheme,
            (400.0, 300.0),
        )
        .expect("labels shown")
    }

    fn cats() -> Vec<String> {
        vec!["North".into(), "South".into()]
    }

    #[test]
    fn explicit_positions_anchor_on_the_value_end_of_the_bar() {
        // Catches: every dLblPos falling back to outEnd, and a negative bar's labels sitting on
        // its top edge instead of past its bottom (the value end).
        let rect = (10.0, 20.0, 30.0, 100.0);
        let a = |p, v| bar_anchor(Some(p), rect, v, true);
        assert_eq!((a("ctr", 1.0).y, a("ctr", 1.0).central), (70.0, true));
        assert_eq!(a("inEnd", 1.0).y, 30.0);
        assert_eq!(a("inBase", 1.0).y, 116.0);
        assert_eq!(a("outEnd", 1.0).y, 16.0);
        assert_eq!(a("outEnd", -1.0).y, 130.0);
        assert_eq!(a("inEnd", -1.0).y, 116.0);
        let h = |p| bar_anchor(Some(p), (10.0, 20.0, 80.0, 30.0), 1.0, false);
        assert_eq!((h("outEnd").x, h("outEnd").anchor), (94.0, "start"));
        assert_eq!((h("inEnd").x, h("inEnd").anchor), (86.0, "end"));
        // Line markers: right by default, above for `t`, centred for `ctr`.
        let m = |p| marker_anchor(p, (50.0, 50.0), 7.0);
        assert_eq!((m(Some("r")).x, m(Some("r")).anchor), (60.0, "start"));
        assert_eq!(m(Some("t")).y, 43.0);
        assert_eq!(m(Some("b")).y, 61.0);
        assert_eq!(m(Some("l")).x, 40.0);
        assert!(m(Some("ctr")).central);
    }

    #[test]
    fn stacked_default_position_is_centred_but_an_authored_one_wins() {
        // Catches: a stacked segment's label defaulting to outEnd (off the segment) and the
        // fallback overriding an authored dLblPos.
        let sp = space(
            "",
            r#"<c:dLbls><c:dLblPos val="inEnd"/><c:showVal val="1"/></c:dLbls>"#,
            "",
        );
        let (cats, scheme) = (cats(), HashMap::new());
        let l = labels(&sp, &cats, &scheme);
        assert_eq!(l.position(0, 0, Some("ctr")), Some("inEnd"));
        let plain = space("", "", r#"<c:dLbls><c:showVal val="1"/></c:dLbls>"#);
        let l = labels(&plain, &cats, &scheme);
        assert_eq!(l.position(0, 0, Some("ctr")), Some("ctr"));
        assert_eq!(l.position(0, 0, None), None);
    }

    #[test]
    fn label_number_format_cascade_and_source_format() {
        // Catches: the label printing the raw value (1234.5) instead of its numFmt, a series
        // format winning over a point's own, and the source format being ignored.
        let (cats, scheme) = (cats(), HashMap::new());
        let sp = space(
            "",
            r##"<c:dLbls><c:dLbl><c:idx val="1"/><c:numFmt formatCode="0.00" sourceLinked="0"/><c:showVal val="1"/></c:dLbl><c:numFmt formatCode="#,##0" sourceLinked="0"/><c:showVal val="1"/></c:dLbls>"##,
            "",
        );
        let l = labels(&sp, &cats, &scheme);
        assert_eq!(l.text(0, 0, 1234.5).unwrap().0, "1,235");
        assert_eq!(l.text(0, 1, -3.0).unwrap().0, "-3.00");
        // Chart-level labels without a numFmt use the series' value-cache format (`0.0`).
        let sp = space("", "", r#"<c:dLbls><c:showVal val="1"/></c:dLbls>"#);
        let l = labels(&sp, &cats, &scheme);
        assert_eq!(l.text(0, 0, 1234.5).unwrap().0, "1234.5");
        // A `[Red]` section colours a label that is only the value.
        let sp = space(
            "",
            r##"<c:dLbls><c:numFmt formatCode="0;[Red]-0" sourceLinked="0"/><c:showVal val="1"/></c:dLbls>"##,
            "",
        );
        let l = labels(&sp, &cats, &scheme);
        assert_eq!(
            l.text(0, 1, -3.0),
            Some(("-3".to_string(), Some("#FF0000")))
        );
    }

    #[test]
    fn show_flags_join_in_series_category_value_order_with_the_separator() {
        // Catches: components in the wrong order, the separator ignored, and category + percent
        // not defaulting to a line break.
        let (cats, scheme) = (cats(), HashMap::new());
        let sp = space(
            "",
            r#"<c:dLbls><c:showSerName val="1"/><c:showCatName val="1"/><c:showVal val="1"/></c:dLbls>"#,
            "",
        );
        let l = labels(&sp, &cats, &scheme);
        assert_eq!(l.text(0, 0, 1234.5).unwrap().0, "Sales, North, 1234.5");
        let sp = space(
            "",
            r#"<c:dLbls><c:separator> | </c:separator><c:showSerName val="1"/><c:showVal val="1"/></c:dLbls>"#,
            "",
        );
        assert_eq!(
            labels(&sp, &cats, &scheme).text(0, 0, 2.0).unwrap().0,
            "Sales | 2.0"
        );
        let sp = space(
            "",
            r#"<c:dLbls><c:showCatName val="1"/><c:showPercent val="1"/></c:dLbls>"#,
            "",
        );
        assert_eq!(
            labels(&sp, &cats, &scheme).text(0, 0, 618.75).unwrap().0,
            "North\n50%"
        );
    }

    #[test]
    fn point_delete_and_override_beat_the_series_labels() {
        // Catches: a deleted point still labelled, and a per-point flag/text override ignored.
        let (cats, scheme) = (cats(), HashMap::new());
        let sp = space(
            "",
            r#"<c:dLbls><c:dLbl><c:idx val="0"/><c:delete val="1"/></c:dLbl><c:dLbl><c:idx val="1"/><c:showVal val="0"/><c:showCatName val="1"/></c:dLbl><c:showVal val="1"/></c:dLbls>"#,
            "",
        );
        let l = labels(&sp, &cats, &scheme);
        assert_eq!(l.text(0, 0, 1.0), None);
        assert_eq!(l.text(0, 1, 1.0).unwrap().0, "South");
        let sp = space(
            "",
            r#"<c:dLbls><c:dLbl><c:idx val="0"/><c:tx><c:rich><a:bodyPr/><a:p><a:r><a:t>Peak</a:t></a:r></a:p></c:rich></c:tx><c:showVal val="1"/></c:dLbl><c:showVal val="1"/></c:dLbls>"#,
            "",
        );
        assert_eq!(
            labels(&sp, &cats, &scheme).text(0, 0, 1.0).unwrap().0,
            "Peak"
        );
    }

    #[test]
    fn an_all_zero_chart_group_shows_nothing_and_a_series_group_does_not_leak() {
        // Catches: PowerPoint's all-zero chart-level dLbls printing a value on every bar, and one
        // series' labels leaking onto a sibling that declares nothing.
        let zero = space(
            r#"<c:dLbls><c:showVal val="0"/><c:showCatName val="0"/></c:dLbls>"#,
            "",
            "",
        );
        assert!(!group_shows_data_labels(&zero.plot_area.groups[0]));
        let (cats, scheme) = (cats(), HashMap::new());
        let sp = space("", "", r#"<c:dLbls><c:showVal val="0"/></c:dLbls>"#);
        assert!(DataLabels::new(
            &sp.plot_area.groups[0],
            &[("Sales", &[1.0, 2.0])],
            &cats,
            TextStyle::default(),
            &scheme,
            (1.0, 1.0)
        )
        .is_none());
    }

    #[test]
    fn multi_line_labels_split_into_one_text_per_line() {
        // Catches: a "\n" separator painted as a literal newline inside one <text> (collapsed to a
        // space by SVG), and a centred label's lines not being centred on its anchor.
        let label = |central| Placed {
            x: 10.0,
            y: 100.0,
            text: "a\nb".into(),
            size: 10.0,
            fill: "#000".into(),
            anchor: "middle",
            central,
            bold: None,
            italic: None,
            family: None,
        };
        let mut o = String::new();
        write_labels(&mut o, &[label(false)]);
        assert_eq!(o.matches("<text ").count(), 2);
        assert!(
            o.contains("y=\"100\"") && o.contains("y=\"112.207\""),
            "{o}"
        );
        let mut o = String::new();
        write_labels(&mut o, &[label(true)]);
        assert!(
            o.contains("y=\"93.8965\"") && o.contains("y=\"106.1035\""),
            "{o}"
        );
    }
}
