// SPDX-License-Identifier: MIT
//! What the ported chart painter leaves out, for the live viewers and editors (#1466): the second plot group of a combo
//! chart with its own value axis, data labels, axis titles, axis bounds and number formats, gridlines turned off, lines
//! without markers, scatter charts with lines, and bubble charts. It also takes over a chart whose labels the ported
//! painter would cut or overprint: here they wrap, turn or thin out ([`super::label_fit`]).
//!
//! The ported painter is compared with its reference drawing by drawing, so it stays as it is. A host that sets
//! `live_plots` gets this plot area instead, for the charts that need it ([`draws`]); title, legend and frame are the
//! ported ones either way.

use nitro_xml_opc::chart::{
    chart_source_values, ChartAxis, ChartDataLabels, ChartGroupKind, ChartPlotGroup, ChartSpace,
    ChartSpaceSeries,
};
use nitro_xml_opc::drawingml::{DrawingColor, DrawingFill};

use super::bar_cluster_geometry::clustered_bar_geometry;
use super::chart_scale::{format_axis_value, nice_scale, AxisScale, NiceScaleOptions};
use super::chart_view::{ChartSeriesView, ChartViewModel};
use super::label_fit::{
    category_plan, separate, text_turn, words_width, wrap_words, CategoryAsk, CategoryPlan,
    LabelBox, CATEGORY_SHARE, LINE,
};
use super::summary::{ChartSummary, ChartSummaryType};
use super::summary_from_space::{chart_summary_from_space, group_series};
use super::svg_appearance::{chart_area_rect, chart_stroke, chart_text_attributes};
use super::svg_radial::pie_svg;
use super::svg_util::{fit, line, n, rect, text, text_width, Rect, TextAttrs, TEXT_COLOR};
use super::undrawn_plot::group_shows_data_labels;
use crate::chart::number_format::format_chart_number;

const EMU_PER_PX: f64 = 9525.0;
/// Room between a mark and its label, and between an axis title and the labels beside it.
const GAP: f64 = 4.0;

#[derive(Clone, Debug)]
struct Label {
    lines: Vec<String>,
    pos: String,
    size: Option<f64>,
    fill: Option<String>,
    bold: bool,
}

#[derive(Clone, Debug, Default)]
struct Look {
    /// Joined by a line, and how it is drawn (px, dash array).
    line: Option<(f64, Option<String>)>,
    /// Marker radius in px.
    marker: Option<f64>,
    smooth: bool,
    labels: Vec<Option<Label>>,
    /// A bubble's radius as a share of the largest one a chart of this size draws; negative for a negative size.
    bubbles: Vec<Option<f64>>,
}

#[derive(Clone, Debug)]
struct Group {
    kind: ChartSummaryType,
    grouping: String,
    /// Its series, as indexes into the view model's.
    series: std::ops::Range<usize>,
    secondary: bool,
    gap: i32,
    overlap: i32,
}

impl Group {
    fn stacked(&self) -> bool {
        self.percent() || self.grouping == "stacked"
    }
    fn percent(&self) -> bool {
        self.grouping == "percentStacked"
    }
}

#[derive(Clone, Debug, Default)]
struct Axis {
    min: Option<f64>,
    max: Option<f64>,
    unit: Option<f64>,
    format: Option<String>,
    hidden: bool,
    title: Option<String>,
    gridlines: bool,
    reversed: bool,
    /// Drawn at the far end of the axis it crosses.
    far: bool,
    /// Where it stands on the axis it crosses, when not at zero.
    at: Option<f64>,
    ask: CategoryAsk,
}

/// The plot area of one chart, ready to draw over a [`ChartViewModel`] that holds the series of every group.
#[derive(Clone, Debug)]
pub struct LivePlot {
    groups: Vec<Group>,
    looks: Vec<Look>,
    /// Category labels, when they aren't the view model's own (dates).
    names: Option<Vec<String>>,
    category: Axis,
    value: Axis,
    second: Option<Axis>,
}

fn axis_of<'a>(space: &'a ChartSpace, g: &ChartPlotGroup, value: bool) -> Option<&'a ChartAxis> {
    let mut on = space
        .plot_area
        .axes
        .iter()
        .filter(|a| a.id.is_some_and(|id| g.axis_ids.contains(&(id as i64))));
    if by_value(g.kind) {
        let across = |a: &&ChartAxis| matches!(a.position.as_deref(), Some("b" | "t"));
        return on.find(|a| across(a) != value);
    }
    on.find(|a| (a.kind == "val") == value)
}

/// Charts with a value axis both ways.
fn by_value(kind: ChartGroupKind) -> bool {
    matches!(kind, ChartGroupKind::Scatter | ChartGroupKind::Bubble)
}

fn round(kind: ChartGroupKind) -> bool {
    matches!(kind, ChartGroupKind::Pie | ChartGroupKind::Doughnut)
}

/// A code that formats numbers, or `None` for General and codes this painter does not read (dates).
fn number_code(code: Option<&str>) -> Option<String> {
    code.filter(|c| format_chart_number(1234.5, Some(c)).is_some())
        .map(str::to_owned)
}

fn series_code(s: &ChartSpaceSeries) -> Option<String> {
    let source = s.values.as_ref().or(s.y_values.as_ref())?;
    number_code(source.cache.as_ref()?.format_code.as_deref())
}

fn axis_code(axis: Option<&ChartAxis>, group: &ChartPlotGroup) -> Option<String> {
    let own = axis.and_then(|a| a.number_format.as_ref());
    match own {
        Some(f) if f.source_linked != Some(true) => number_code(Some(&f.format_code)),
        _ => group.series.first().and_then(series_code),
    }
}

/// The number code of a scatter chart's horizontal axis.
fn across_code(axis: Option<&ChartAxis>, group: &ChartPlotGroup) -> Option<String> {
    if !by_value(group.kind) {
        return None;
    }
    match axis.and_then(|a| a.number_format.as_ref()) {
        Some(f) if f.source_linked != Some(true) => number_code(Some(&f.format_code)),
        _ => {
            let source = group.series.first()?.x_values.as_ref()?;
            number_code(source.cache.as_ref()?.format_code.as_deref())
        }
    }
}

/// The date code of the categories, when they are dates: the axis' own, else the one their numbers carry.
fn date_code(space: &ChartSpace, g: &ChartPlotGroup) -> Option<String> {
    if by_value(g.kind) {
        return None;
    }
    let cache = g.series.first()?.categories.as_ref()?.cache.as_ref()?;
    if cache.cache_type != "number" {
        return None;
    }
    let own = axis_of(space, g, false)
        .and_then(|a| a.number_format.as_ref())
        .filter(|f| f.source_linked != Some(true) && f.format_code != "General")
        .map(|f| f.format_code.clone());
    own.or_else(|| cache.format_code.clone())
        .filter(|c| date_text(1.0, c).is_some())
}

/// `serial` (days since 1900) in a date code such as `mmm-yy`, or `None` when `code` isn't one.
pub fn date_text(serial: f64, code: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    if !(1.0..2_958_466.0).contains(&serial) {
        return None;
    }
    let days = serial.floor() as i64;
    // Excel counts 29 February 1900, which never was: serials before 1 March 1900 are a day off.
    let z = days - if days < 60 { 25_568 } else { 25_569 } + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let mut out = String::new();
    let mut said = false;
    let chars: Vec<char> = code.split(';').next()?.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let run = chars[i..].iter().take_while(|x| **x == c).count();
        match c.to_ascii_lowercase() {
            'm' => {
                let name = MONTHS[(month - 1) as usize];
                out += &match run {
                    1 => month.to_string(),
                    2 => format!("{month:02}"),
                    3 => name[..3].to_owned(),
                    5 => name[..1].to_owned(),
                    _ => name.to_owned(),
                };
            }
            'd' => {
                let name = DAYS[(days - 1).rem_euclid(7) as usize];
                out += &match run {
                    1 => day.to_string(),
                    2 => format!("{day:02}"),
                    3 => name[..3].to_owned(),
                    _ => name.to_owned(),
                };
            }
            'y' if run <= 2 => out += &format!("{:02}", year.rem_euclid(100)),
            'y' => out += &year.to_string(),
            '[' => {
                // A locale or a colour; elapsed time is not a date.
                let end = chars[i..].iter().position(|x| *x == ']')?;
                i += end + 1;
                continue;
            }
            '"' => {
                let end = chars[i + 1..].iter().position(|x| *x == '"')?;
                out.extend(&chars[i + 1..i + 1 + end]);
                i += end + 2;
                continue;
            }
            '\\' => {
                out.extend(chars.get(i + 1));
                i += 2;
                continue;
            }
            '-' | '/' | ' ' | ',' | '.' | '\'' => out.push(c),
            '@' => {}
            _ => return None,
        }
        if matches!(c.to_ascii_lowercase(), 'm' | 'd' | 'y') {
            said = true;
            i += run;
        } else {
            i += 1;
        }
    }
    said.then_some(out)
}

fn line_hidden(s: &ChartSpaceSeries) -> bool {
    s.sp_pr
        .as_ref()
        .and_then(|p| p.line.as_ref())
        .is_some_and(|l| matches!(l.fill, Some(DrawingFill::None)))
}

fn marker_radius(g: &ChartPlotGroup, s: &ChartSpaceSeries) -> Option<f64> {
    let own = s.marker.as_ref();
    let shown = match own.and_then(|m| m.symbol.as_deref()) {
        Some("none") => false,
        Some(_) => true,
        None => g.kind == ChartGroupKind::Scatter || g.marker == Some(true),
    };
    // The file gives the marker's size across, in points.
    shown.then(|| own.and_then(|m| m.size).unwrap_or(5.0).clamp(2.0, 72.0) * 2.0 / 3.0)
}

fn axis_needs(axis: Option<&ChartAxis>, value: bool) -> bool {
    axis.is_some_and(|a| {
        a.title.is_some()
            || a.deleted == Some(true)
            || a.tick_label_position.as_deref() == Some("none")
            || (!value && a.scaling.orientation.as_deref() == Some("maxMin"))
            || (value
                && (a.scaling.min.is_some()
                    || a.scaling.max.is_some()
                    || a.major_unit.is_some()
                    || !a.major_gridlines))
    })
}

/// Whether this painter can draw `space` at all.
pub fn can_draw(space: &ChartSpace) -> bool {
    let groups = &space.plot_area.groups;
    let across = |g: &ChartPlotGroup| g.bar_direction.as_deref() == Some("bar");
    !groups.is_empty()
        && groups.iter().all(|g| {
            let single = groups.len() == 1;
            let picture = |s: &ChartSpaceSeries| {
                s.picture_options.is_some()
                    || matches!(
                        s.sp_pr.as_ref().and_then(|p| p.fill.as_ref()),
                        Some(DrawingFill::Picture { .. })
                    )
            };
            match g.kind {
                ChartGroupKind::Bar => {
                    !g.is3_d && (single || !across(g)) && !g.series.iter().any(picture)
                }
                // Drawn flat by either painter.
                ChartGroupKind::Line | ChartGroupKind::Area => true,
                ChartGroupKind::Scatter
                | ChartGroupKind::Bubble
                | ChartGroupKind::Pie
                | ChartGroupKind::Doughnut => single,
                _ => false,
            }
        })
}

/// Whether this painter can draw `space`, and draws something of it that the ported painter leaves out.
pub fn draws(space: &ChartSpace) -> bool {
    let groups = &space.plot_area.groups;
    let Some(first) = groups.first() else {
        return false;
    };
    can_draw(space)
        && (groups.len() > 1
            || group_shows_data_labels(first)
            || match first.kind {
                k if round(k) => false,
                _ if first.is3_d => false,
                ChartGroupKind::Line => first
                    .series
                    .iter()
                    .any(|s| marker_radius(first, s).is_none() || line_hidden(s)),
                ChartGroupKind::Scatter => first.series.iter().any(|s| !line_hidden(s)),
                ChartGroupKind::Bubble => true,
                // The ported painter lays the first of several areas over the others; Office the last.
                ChartGroupKind::Area => first.series.len() > 1,
                _ => false,
            }
            || (!round(first.kind)
                && (date_code(space, first).is_some()
                    || axis_needs(axis_of(space, first, false), false)
                    || axis_needs(axis_of(space, first, true), true)
                    || axis_code(axis_of(space, first, true), first).is_some())))
}

/// The chart's summary with the series of every plot group, in drawing order.
pub fn summary(space: &ChartSpace) -> ChartSummary {
    let mut summary = chart_summary_from_space(space);
    for g in space.plot_area.groups.iter().skip(1) {
        summary.series.extend(group_series(g));
    }
    summary
}

fn title_of(axis: Option<&ChartAxis>) -> Option<String> {
    let title = axis?.title.as_ref()?;
    title
        .text
        .clone()
        .or_else(|| title.tx.as_ref()?.text.clone())
        .filter(|t| !t.trim().is_empty())
}

fn axis_view(axis: Option<&ChartAxis>, code: Option<String>) -> Axis {
    let Some(a) = axis else {
        return Axis {
            hidden: true,
            ..Default::default()
        };
    };
    let finite = |v: Option<f64>| v.filter(|v| v.is_finite());
    Axis {
        min: finite(a.scaling.min),
        max: finite(a.scaling.max),
        unit: finite(a.major_unit).filter(|u| *u > 0.0),
        format: code,
        hidden: a.deleted == Some(true) || a.tick_label_position.as_deref() == Some("none"),
        title: title_of(Some(a)).filter(|_| a.deleted != Some(true)),
        gridlines: a.major_gridlines,
        reversed: a.scaling.orientation.as_deref() == Some("maxMin"),
        far: a.crosses.as_deref() == Some("max"),
        at: finite(a.crosses_at)
            .or_else(|| (a.crosses.as_deref() == Some("min")).then_some(f64::NEG_INFINITY)),
        ask: CategoryAsk {
            skip: finite(a.tick_label_skip)
                .filter(|k| *k >= 1.0)
                .map(|k| k as usize),
            angle: text_turn(a.tx_pr.as_ref()),
            ends: 6.0,
        },
    }
}

/// Every bubble's radius as a share of the largest one drawn at 100%: `c:sizeRepresents` makes the size its area (the
/// default) or its width, and `c:bubbleScale` scales them all. Zero and unshown negative sizes draw nothing.
fn bubble_radii(g: &ChartPlotGroup) -> Vec<Vec<Option<f64>>> {
    if g.kind != ChartGroupKind::Bubble {
        return vec![Vec::new(); g.series.len()];
    }
    let sizes: Vec<Vec<Option<f64>>> = g
        .series
        .iter()
        .map(|s| {
            let read: Vec<Option<f64>> = chart_source_values(s.bubble_sizes.as_ref())
                .iter()
                .map(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()))
                .collect();
            if read.is_empty() {
                // No sizes at all: every bubble is as big as the next.
                let points = chart_source_values(s.y_values.as_ref().or(s.values.as_ref()));
                return vec![Some(1.0); points.len()];
            }
            read
        })
        .collect();
    let negative = g.show_negative_bubbles == Some(true);
    let shown = |v: &f64| v.is_finite() && *v != 0.0 && (negative || *v > 0.0);
    let largest = sizes
        .iter()
        .flatten()
        .flatten()
        .filter(|v| shown(v))
        .map(|v| v.abs())
        .fold(0.0, f64::max);
    let scale = g.bubble_scale.unwrap_or(100.0).clamp(0.0, 300.0) / 100.0;
    let by_width = g.size_represents.as_deref() == Some("w");
    sizes
        .iter()
        .map(|s| {
            s.iter()
                .map(|v| {
                    let v = v.filter(|v| shown(v))?;
                    let part = v.abs() / largest;
                    let radius = scale * if by_width { part } else { part.sqrt() };
                    Some(radius.copysign(v))
                })
                .collect()
        })
        .collect()
}

fn labels_of(
    g: &ChartPlotGroup,
    s: &ChartSpaceSeries,
    view: &ChartSeriesView,
    categories: &[String],
    color: &dyn Fn(&DrawingColor) -> Option<String>,
) -> Vec<Option<Label>> {
    let Some(all): Option<&ChartDataLabels> = s.data_labels.as_ref().or(g.data_labels.as_ref())
    else {
        return Vec::new();
    };
    if all.options.deleted == Some(true) {
        return Vec::new();
    }
    let total: f64 = view.values.iter().flatten().map(|v| v.abs()).sum();
    let default_pos = match g.kind {
        ChartGroupKind::Bar => match g.grouping.as_deref() {
            Some("stacked" | "percentStacked") => "ctr",
            _ => "outEnd",
        },
        ChartGroupKind::Line | ChartGroupKind::Scatter | ChartGroupKind::Bubble => "r",
        ChartGroupKind::Pie => "bestFit",
        _ => "ctr",
    };
    (0..view.values.len())
        .map(|i| {
            let value = view.values[i]?;
            let own = all.labels.iter().find(|l| l.index == Some(i as i64));
            let o = own.map_or(&all.options, |l| &l.options);
            if o.deleted == Some(true) {
                return None;
            }
            let code = match &o.number_format {
                Some(f) if f.source_linked != Some(true) => Some(f.format_code.clone()),
                _ => None,
            };
            let mut parts: Vec<String> = Vec::new();
            if let Some(typed) = own.and_then(|l| l.tx.as_ref()).and_then(|t| t.text.clone()) {
                parts.push(typed);
            } else {
                if o.show_series_name == Some(true) {
                    parts.push(view.name.clone());
                }
                if o.show_category_name == Some(true) {
                    parts.push(categories.get(i).cloned().unwrap_or_default());
                }
                if o.show_value == Some(true) {
                    let code = code.clone().or_else(|| series_code(s));
                    parts.push(
                        format_chart_number(value, code.as_deref())
                            .unwrap_or_else(|| format_axis_value(value, false)),
                    );
                }
                if o.show_bubble_size == Some(true) && g.kind == ChartGroupKind::Bubble {
                    let size = chart_source_values(s.bubble_sizes.as_ref())
                        .get(i)
                        .and_then(|v| v.as_f64());
                    parts.extend(size.map(|v| {
                        format_chart_number(v, code.as_deref())
                            .unwrap_or_else(|| format_axis_value(v, false))
                    }));
                }
                if o.show_percent == Some(true) && round(g.kind) && total > 0.0 {
                    let share = value.abs() / total;
                    let code = code.filter(|c| c.contains('%'));
                    parts.push(
                        format_chart_number(share, Some(code.as_deref().unwrap_or("0%")))
                            .unwrap_or_default(),
                    );
                }
            }
            parts.retain(|p| !p.is_empty());
            if parts.is_empty() {
                return None;
            }
            let run = o
                .tx_pr
                .as_ref()
                .or(all.options.tx_pr.as_ref())
                .and_then(|t| t.body.paragraphs.first()?.default_properties.as_ref());
            Some(Label {
                lines: parts
                    .join(o.separator.as_deref().unwrap_or(", "))
                    .split('\n')
                    .map(str::to_owned)
                    .collect(),
                pos: o
                    .position
                    .clone()
                    .or_else(|| all.options.position.clone())
                    .unwrap_or_else(|| default_pos.to_owned()),
                size: run.and_then(|r| r.size_pt).map(|pt| pt * 4.0 / 3.0),
                fill: run.and_then(|r| r.color.as_ref()).and_then(color),
                bold: run.and_then(|r| r.bold).unwrap_or(false),
            })
        })
        .collect()
}

fn look_of(
    g: &ChartPlotGroup,
    s: &ChartSpaceSeries,
    labels: Vec<Option<Label>>,
    bubbles: Vec<Option<f64>>,
) -> Look {
    let own = s.sp_pr.as_ref().and_then(|p| p.line.as_ref());
    let joined =
        matches!(g.kind, ChartGroupKind::Line | ChartGroupKind::Scatter) && !line_hidden(s);
    let width = own
        .and_then(|l| l.width_emu)
        .map_or(2.25, |w| (w as f64 / EMU_PER_PX).clamp(0.5, 40.0));
    let dash = own.and_then(|l| l.dash.as_deref()).and_then(|d| {
        let pattern: &[f64] = match d {
            "dot" | "sysDot" => &[1.0, 2.0],
            "dash" | "sysDash" => &[4.0, 3.0],
            "lgDash" => &[8.0, 3.0],
            "dashDot" | "sysDashDot" => &[4.0, 3.0, 1.0, 3.0],
            "lgDashDot" => &[8.0, 3.0, 1.0, 3.0],
            "lgDashDotDot" | "sysDashDotDot" => &[8.0, 3.0, 1.0, 3.0, 1.0, 3.0],
            _ => return None,
        };
        Some(
            pattern
                .iter()
                .map(|p| n(p * width))
                .collect::<Vec<_>>()
                .join(" "),
        )
    });
    Look {
        line: joined.then_some((width, dash)),
        marker: matches!(g.kind, ChartGroupKind::Line | ChartGroupKind::Scatter)
            .then(|| marker_radius(g, s))
            .flatten(),
        smooth: s.smooth == Some(true),
        labels,
        bubbles,
    }
}

/// Read what `space` asks for; `model` holds the series of [`summary`].
pub fn plan(
    space: &ChartSpace,
    model: &ChartViewModel,
    color: &dyn Fn(&DrawingColor) -> Option<String>,
) -> LivePlot {
    let source = &space.plot_area.groups;
    let first = &source[0];
    let main_value = axis_of(space, first, true);
    let main_id = main_value.and_then(|a| a.id);
    let mut groups = Vec::new();
    let mut looks = Vec::new();
    let mut second = None;
    let mut at = 0;
    for g in source {
        let kind = match g.kind {
            ChartGroupKind::Bar if g.bar_direction.as_deref() == Some("bar") => {
                ChartSummaryType::Bar
            }
            ChartGroupKind::Bar => ChartSummaryType::Column,
            ChartGroupKind::Line => ChartSummaryType::Line,
            ChartGroupKind::Area => ChartSummaryType::Area,
            ChartGroupKind::Scatter => ChartSummaryType::Scatter,
            ChartGroupKind::Bubble => ChartSummaryType::Bubble,
            ChartGroupKind::Doughnut => ChartSummaryType::Doughnut,
            _ => ChartSummaryType::Pie,
        };
        let axis = axis_of(space, g, true);
        let secondary = axis.is_some_and(|a| a.id != main_id);
        if secondary && second.is_none() {
            second = Some(axis_view(axis, axis_code(axis, g)));
        }
        let grouping = g.grouping.clone().unwrap_or_else(|| "standard".into());
        let stacked = matches!(grouping.as_str(), "stacked" | "percentStacked");
        groups.push(Group {
            kind,
            series: at..at + g.series.len(),
            secondary,
            gap: g.gap_width.unwrap_or(150.0).clamp(0.0, 500.0) as i32,
            overlap: if stacked {
                100
            } else {
                g.overlap.unwrap_or(0.0).clamp(-100.0, 100.0) as i32
            },
            grouping,
        });
        for ((k, s), bubbles) in g.series.iter().enumerate().zip(bubble_radii(g)) {
            let labels = model
                .series
                .get(at + k)
                .map(|v| labels_of(g, s, v, &model.categories, color))
                .unwrap_or_default();
            looks.push(look_of(g, s, labels, bubbles));
        }
        at += g.series.len();
    }
    let category = axis_of(space, first, false);
    let names = date_code(space, first).map(|code| {
        model
            .categories
            .iter()
            .map(|c| {
                c.parse()
                    .ok()
                    .and_then(|v| date_text(v, &code))
                    .unwrap_or_else(|| c.clone())
            })
            .collect::<Vec<_>>()
    });
    LivePlot {
        names,
        groups,
        looks,
        category: axis_view(category, across_code(category, first)),
        value: axis_view(main_value, axis_code(main_value, first)),
        second,
    }
}

/// Lowest and highest value an axis has to reach.
fn extent(plot: &LivePlot, model: &ChartViewModel, secondary: bool) -> (f64, f64) {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for g in plot.groups.iter().filter(|g| g.secondary == secondary) {
        let series = &model.series[g.series.clone()];
        if !g.stacked() {
            for v in series.iter().flat_map(|s| s.values.iter().flatten()) {
                (lo, hi) = (lo.min(*v), hi.max(*v));
            }
            continue;
        }
        for i in 0..model.categories.len() {
            let (mut neg, mut pos) = (0.0, 0.0);
            for v in series
                .iter()
                .filter_map(|s| s.values.get(i).copied().flatten())
            {
                *(if v < 0.0 { &mut neg } else { &mut pos }) += v;
            }
            (lo, hi) = (lo.min(neg), hi.max(pos));
        }
    }
    if lo.is_finite() {
        (lo, hi)
    } else {
        (0.0, 1.0)
    }
}

fn ticks(min: f64, max: f64, unit: f64) -> AxisScale {
    let unit = if (max - min) / unit > 200.0 {
        (max - min) / 10.0
    } else {
        unit
    };
    let count = ((max - min) / unit + 1e-9).floor() as usize;
    AxisScale {
        min,
        max,
        major_unit: unit,
        ticks: (0..=count)
            .map(|k| super::chart_scale::clean(min + k as f64 * unit))
            .collect(),
    }
}

/// The axis' scale from the data, with the bounds and unit the chart sets.
fn scale_of(axis: &Axis, (lo, hi): (f64, f64)) -> AxisScale {
    let auto = nice_scale(lo, hi, NiceScaleOptions::default());
    if axis.min.is_none() && axis.max.is_none() && axis.unit.is_none() {
        return auto;
    }
    let (mut min, mut max) = (axis.min.unwrap_or(auto.min), axis.max.unwrap_or(auto.max));
    if max <= min {
        max = min + 1.0;
    }
    let unit = axis.unit.unwrap_or_else(|| {
        if axis.min.is_some() && axis.max.is_some() {
            nice_scale(
                min,
                max,
                NiceScaleOptions {
                    no_zero: true,
                    ..Default::default()
                },
            )
            .major_unit
        } else {
            auto.major_unit
        }
    });
    if axis.min.is_none() {
        min = (min / unit).floor() * unit;
    }
    if axis.max.is_none() {
        max = (max / unit).ceil() * unit;
    }
    ticks(min, max, unit)
}

/// `scale` with fewer ticks while their labels, each `need` px along the axis, don't fit in `length`. A unit or a bound the
/// file sets stays.
fn roomy(
    mut scale: AxisScale,
    axis: &Axis,
    length: f64,
    need: &dyn Fn(&AxisScale) -> f64,
) -> AxisScale {
    for _ in 0..8 {
        let gaps = scale.ticks.len().saturating_sub(1);
        if axis.unit.is_some() || gaps < 2 || need(&scale) <= length / gaps as f64 {
            break;
        }
        let power = 10f64.powf(scale.major_unit.log10().floor());
        let unit = [2.0, 5.0, 10.0, 20.0]
            .iter()
            .map(|k| k * power)
            .find(|u| *u > scale.major_unit * 1.001)
            .unwrap_or(scale.major_unit * 2.0);
        let min = axis.min.unwrap_or((scale.min / unit).floor() * unit);
        let max = axis.max.unwrap_or((scale.max / unit).ceil() * unit);
        scale = ticks(min, max, unit);
    }
    scale
}

fn percent_scale() -> AxisScale {
    ticks(0.0, 1.0, 0.1)
}

/// Where values and categories fall in the plot rectangle.
struct Place<'a> {
    plot: Rect,
    scale: &'a AxisScale,
    band: f64,
    count: usize,
    across: bool,
    reversed: bool,
}

impl Place<'_> {
    fn value(&self, v: f64) -> f64 {
        let part = (v - self.scale.min) / (self.scale.max - self.scale.min).max(1e-12);
        if self.across {
            self.plot.x + part * self.plot.w
        } else {
            self.plot.y + self.plot.h - part * self.plot.h
        }
    }
    fn band(&self, i: usize) -> f64 {
        let i = if self.reversed { self.count - 1 - i } else { i } as f64 + 0.5;
        if self.across {
            self.plot.y + self.plot.h - self.band * i
        } else {
            self.plot.x + self.band * i
        }
    }
}

fn tick_text(v: f64, axis: &Axis, percent: bool) -> String {
    if percent {
        return format_axis_value(v, true);
    }
    format_chart_number(v, axis.format.as_deref()).unwrap_or_else(|| format_axis_value(v, false))
}

/// White or dark text, whichever reads on `fill`.
fn on(fill: &str) -> &'static str {
    let h = fill.trim_start_matches('#');
    let part = |i: usize| h.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok());
    match (h.len(), part(0), part(2), part(4)) {
        (6, Some(r), Some(g), Some(b)) => {
            let light = 0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b);
            if light < 150.0 {
                "#FFFFFF"
            } else {
                "#404040"
            }
        }
        _ => "#404040",
    }
}

/// A label ready to draw, once it is clear of the others.
struct Spot {
    lines: Vec<String>,
    attrs: TextAttrs,
    x: f64,
    /// The middle of the label's lines.
    y: f64,
}

impl Spot {
    fn size(&self) -> f64 {
        self.attrs.size.unwrap_or(10.0)
    }
    /// From the anchor to the middle of the text.
    fn offset(&self, w: f64) -> f64 {
        match self.attrs.anchor {
            Some("middle") => 0.0,
            Some("end") => -w / 2.0,
            _ => w / 2.0,
        }
    }
    fn width(&self) -> f64 {
        self.lines
            .iter()
            .map(|l| text_width(l, self.size()))
            .fold(0.0, f64::max)
    }
    fn draw(&self, out: &mut Vec<String>) {
        let size = self.size();
        let top = self.y - (self.lines.len() as f64 - 1.0) * size * 0.6;
        for (k, l) in self.lines.iter().enumerate() {
            out.push(text(
                self.x,
                top + k as f64 * size * LINE + size * 0.35,
                l,
                &self.attrs,
            ));
        }
    }
}

/// Move labels that cover each other apart, inside `area`, and draw them.
fn draw_spots(mut spots: Vec<Spot>, area: Rect, out: &mut Vec<String>) {
    let mut boxes: Vec<LabelBox> = spots
        .iter()
        .map(|s| {
            let w = s.width();
            LabelBox {
                x: s.x + s.offset(w),
                y: s.y,
                w,
                h: ((s.lines.len() as f64 - 1.0) * LINE + 0.85) * s.size(),
            }
        })
        .collect();
    let before = boxes.clone();
    separate(&mut boxes, (area.x, area.y, area.w, area.h));
    for ((spot, was), now) in spots.iter_mut().zip(&before).zip(&boxes) {
        spot.x += now.x - was.x;
        spot.y += now.y - was.y;
        spot.draw(out);
    }
}

/// A label with its middle line at `y`; on a mark's own fill (`inside`) it takes the colour that reads there.
fn push_label(
    out: &mut Vec<Spot>,
    label: &Label,
    x: f64,
    y: f64,
    base: &TextAttrs,
    inside: Option<&str>,
) {
    let mut attrs = base.clone();
    attrs.size = label.size.or(base.size);
    attrs.fill = label
        .fill
        .clone()
        .or_else(|| inside.map(|f| on(f).to_owned()))
        .or_else(|| base.fill.clone())
        .or_else(|| Some(TEXT_COLOR.into()));
    if label.bold {
        attrs.weight = Some("bold");
    }
    out.push(Spot {
        lines: label.lines.clone(),
        attrs,
        x,
        y,
    });
}

fn label_size(label: &Label, base: &TextAttrs) -> (f64, f64) {
    let size = label.size.or(base.size).unwrap_or(10.0);
    (
        label
            .lines
            .iter()
            .map(|l| text_width(l, size))
            .fold(0.0, f64::max),
        label.lines.len() as f64 * size * 1.2,
    )
}

/// Every group's marks, then every label on top of them.
fn marks(
    plot: &LivePlot,
    model: &ChartViewModel,
    places: [&Place<'_>; 2],
    base: &TextAttrs,
    out: &mut Vec<String>,
) -> Vec<Spot> {
    let mut labels = Vec::new();
    let mut centred = base.clone();
    centred.anchor = Some("middle");
    // Areas lie under columns, and lines over both, whatever order the file has them in.
    let order = |g: &&Group| match g.kind {
        ChartSummaryType::Area => 0,
        ChartSummaryType::Line => 2,
        _ => 1,
    };
    let mut groups: Vec<&Group> = plot.groups.iter().collect();
    groups.sort_by_key(order);
    for g in groups {
        let place = places[usize::from(g.secondary)];
        let count = model.categories.len();
        let series = &model.series[g.series.clone()];
        let totals: Vec<f64> = (0..count)
            .map(|i| {
                series
                    .iter()
                    .filter_map(|s| s.values.get(i).copied().flatten())
                    .map(f64::abs)
                    .sum::<f64>()
                    .max(1e-12)
            })
            .collect();
        let value = |s: &ChartSeriesView, i: usize| -> Option<f64> {
            let v = s.values.get(i).copied().flatten()?;
            Some(if g.percent() { v / totals[i] } else { v })
        };
        let (mut up, mut down) = (vec![0.0; count], vec![0.0; count]);
        let zero = plot
            .category
            .at
            .filter(|_| !g.secondary)
            .unwrap_or(0.0)
            .clamp(place.scale.min, place.scale.max);
        let geometry = clustered_bar_geometry(
            place.band,
            if g.stacked() { 1 } else { series.len().max(1) },
            g.gap,
            g.overlap,
        );
        for (k, s) in series.iter().enumerate() {
            let si = g.series.start + k;
            let look = &plot.looks[si];
            let filter = s
                .shadow_filter
                .as_ref()
                .map(|f| format!(" filter=\"{f}\""))
                .unwrap_or_default();
            let color = |i: usize| -> &str {
                s.point_colors
                    .as_ref()
                    .and_then(|c| c.get(i))
                    .unwrap_or(&s.color)
            };
            // Where each point ends, and where it starts when it stands on others.
            let ends: Vec<Option<(f64, f64)>> = (0..count)
                .map(|i| {
                    let v = value(s, i).or((g.kind == ChartSummaryType::Area).then_some(0.0))?;
                    if !g.stacked() {
                        return Some((zero, v));
                    }
                    let acc = if v < 0.0 { &mut down } else { &mut up };
                    let from = acc[i];
                    acc[i] = from + v;
                    Some((from, acc[i]))
                })
                .collect();
            match g.kind {
                ChartSummaryType::Column | ChartSummaryType::Bar => {
                    let slot = if g.stacked() { 0 } else { k };
                    for (i, end) in ends.iter().enumerate() {
                        let Some((from, to)) = *end else { continue };
                        let (a, b) = (place.value(from), place.value(to));
                        let thick = geometry.single_bar_width;
                        let r = if place.across {
                            let y = place.band(i) + geometry.cluster_width / 2.0
                                - thick
                                - slot as f64 * geometry.step;
                            Rect {
                                x: a.min(b),
                                y,
                                w: (b - a).abs(),
                                h: thick,
                            }
                        } else {
                            let x = place.band(i) - geometry.cluster_width / 2.0
                                + slot as f64 * geometry.step;
                            Rect {
                                x,
                                y: a.min(b),
                                w: thick,
                                h: (b - a).abs(),
                            }
                        };
                        out.push(format!(
                            "<g data-chart-series=\"{si}\" data-chart-point=\"{i}\">{}</g>",
                            rect(r.x, r.y, r.w, r.h, color(i), s.shadow_filter.as_deref())
                        ));
                        let Some(Some(label)) = look.labels.get(i) else {
                            continue;
                        };
                        let (w, h) = label_size(label, base);
                        let back = to < from;
                        let inside = Some(color(i));
                        let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                        // How far the label's middle is from the bar's end, along the bar.
                        let half = if place.across {
                            w / 2.0 + GAP
                        } else {
                            h / 2.0 + 1.0
                        };
                        let along = |at: f64, by: f64| {
                            let sign = if place.across != back { by } else { -by };
                            if place.across {
                                (at + sign, y)
                            } else {
                                (x, at + sign)
                            }
                        };
                        let ((x, y), inside) = match label.pos.as_str() {
                            "ctr" => ((x, y), inside),
                            "inEnd" => (along(b, -half), inside),
                            "inBase" => (along(a, half), inside),
                            _ => (along(b, half), None),
                        };
                        push_label(&mut labels, label, x, y, &centred, inside);
                    }
                }
                ChartSummaryType::Area => {
                    let edge = |top: bool| {
                        ends.iter().enumerate().filter_map(move |(i, e)| {
                            let (from, to) = (*e)?;
                            Some(format!(
                                "{},{}",
                                n(place.band(i)),
                                n(place.value(if top { to } else { from }))
                            ))
                        })
                    };
                    let mut points: Vec<String> = edge(true).collect();
                    let mut back: Vec<String> = edge(false).collect();
                    back.reverse();
                    points.append(&mut back);
                    out.push(format!(
                        "<polygon points=\"{}\" fill=\"{}\"{filter}/>",
                        points.join(" "),
                        s.color
                    ));
                    for (i, end) in ends.iter().enumerate() {
                        if let (Some(Some(label)), Some((from, to))) = (look.labels.get(i), end) {
                            let y = (place.value(*from) + place.value(*to)) / 2.0;
                            push_label(
                                &mut labels,
                                label,
                                place.band(i),
                                y,
                                &centred,
                                Some(&s.color),
                            );
                        }
                    }
                }
                _ => {
                    let points: Vec<Option<(f64, f64)>> = ends
                        .iter()
                        .enumerate()
                        .map(|(i, e)| e.map(|(_, to)| (place.band(i), place.value(to))))
                        .collect();
                    joined(model, look, s, &points, &filter, base, out, &mut labels);
                }
            }
        }
    }
    labels
}

/// The radius of a chart's largest bubble at 100%: a quarter of the plot's shorter side across, as Office draws it.
fn largest_bubble(plot: Rect) -> f64 {
    plot.w.min(plot.h) / 8.0
}

/// The values a bubble chart's axis has to reach for its bubbles to fit: `(lo, hi)` of the points and room for each
/// one's radius. An axis from zero stays at zero, and any other chart's values stay as they are.
fn bubble_room(
    plot: &LivePlot,
    model: &ChartViewModel,
    area: Rect,
    across: bool,
    (lo, hi): (f64, f64),
) -> (f64, f64) {
    if plot.groups[0].kind != ChartSummaryType::Bubble {
        return (lo, hi);
    }
    let radius = largest_bubble(area);
    let share = radius / if across { area.w } else { area.h }.max(1.0);
    let span = hi.max(0.0) - lo.min(0.0);
    let (mut least, mut most) = (lo, hi);
    for (s, look) in model.series.iter().zip(&plot.looks) {
        let values = if across {
            s.x_values.as_deref().unwrap_or(&[])
        } else {
            &s.values
        };
        for (v, r) in values.iter().zip(&look.bubbles) {
            if let (Some(v), Some(r)) = (v, r) {
                let room = span * share * r.abs();
                least = least.min(v - room);
                most = most.max(v + room);
            }
        }
    }
    (if lo >= 0.0 { least.max(0.0) } else { least }, most)
}

/// One series of a bubble chart, in the file's order: a later bubble lies over an earlier one.
fn bubbles(
    (si, s): (usize, &ChartSeriesView),
    look: &Look,
    points: &[Option<(f64, f64)>],
    largest: f64,
    base: &TextAttrs,
    out: &mut Vec<String>,
    labels: &mut Vec<Spot>,
) {
    for (i, (p, r)) in points.iter().zip(&look.bubbles).enumerate() {
        let (Some((x, y)), Some(share)) = (*p, *r) else {
            continue;
        };
        let color = s
            .point_colors
            .as_ref()
            .and_then(|c| c.get(i))
            .unwrap_or(&s.color);
        let r = share.abs() * largest;
        // A negative size is drawn hollow.
        let paint = if share < 0.0 {
            format!("fill=\"#FFFFFF\" stroke=\"{color}\"")
        } else {
            format!("fill=\"{color}\"")
        };
        out.push(format!(
            "<g data-chart-series=\"{si}\" data-chart-point=\"{i}\"><circle cx=\"{}\" cy=\"{}\" r=\"{}\" {paint}/></g>",
            n(x),
            n(y),
            n(r)
        ));
        let Some(Some(label)) = look.labels.get(i) else {
            continue;
        };
        let (_, h) = label_size(label, base);
        let mut attrs = base.clone();
        let (x, y, anchor, inside) = match label.pos.as_str() {
            "t" => (x, y - r - h / 2.0, "middle", None),
            "b" => (x, y + r + h / 2.0, "middle", None),
            "l" => (x - r - GAP, y, "end", None),
            "ctr" => (x, y, "middle", (share > 0.0).then_some(color.as_str())),
            _ => (x + r + GAP, y, "start", None),
        };
        attrs.anchor = Some(anchor);
        push_label(labels, label, x, y, &attrs, inside);
    }
}

/// One series of a line or scatter chart: its line, its markers and its labels.
#[allow(clippy::too_many_arguments)]
fn joined(
    model: &ChartViewModel,
    look: &Look,
    s: &ChartSeriesView,
    points: &[Option<(f64, f64)>],
    filter: &str,
    base: &TextAttrs,
    out: &mut Vec<String>,
    labels: &mut Vec<Spot>,
) {
    if let Some((width, dash)) = &look.line {
        let mut runs: Vec<Vec<(f64, f64)>> = vec![Vec::new()];
        for p in points {
            match p {
                Some(p) => runs.last_mut().expect("one run").push(*p),
                None if model.span_blanks => {}
                None => runs.push(Vec::new()),
            }
        }
        let dash = dash
            .as_ref()
            .map(|d| format!(" stroke-dasharray=\"{d}\""))
            .unwrap_or_default();
        for run in runs.iter().filter(|r| r.len() > 1) {
            out.push(format!(
                "<path d=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" stroke-linejoin=\"round\"{dash}{filter}/>",
                path(run, look.smooth),
                s.color,
                n(*width)
            ));
        }
    }
    for (i, p) in points.iter().enumerate() {
        let Some((x, y)) = *p else { continue };
        let color = s
            .point_colors
            .as_ref()
            .and_then(|c| c.get(i))
            .unwrap_or(&s.color);
        if let Some(r) = look.marker {
            out.push(format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{color}\"{filter}/>",
                n(x),
                n(y),
                n(r)
            ));
        }
        let Some(Some(label)) = look.labels.get(i) else {
            continue;
        };
        let (_, h) = label_size(label, base);
        let off = look.marker.unwrap_or(1.0) + GAP;
        let mut attrs = base.clone();
        let (x, y, anchor) = match label.pos.as_str() {
            "t" => (x, y - off - h / 2.0, "middle"),
            "b" => (x, y + off + h / 2.0, "middle"),
            "l" => (x - off, y, "end"),
            "ctr" => (x, y, "middle"),
            _ => (x + off, y, "start"),
        };
        attrs.anchor = Some(anchor);
        push_label(labels, label, x, y, &attrs, None);
    }
}

fn path(points: &[(f64, f64)], smooth: bool) -> String {
    let at = |p: (f64, f64)| format!("{},{}", n(p.0), n(p.1));
    let mut d = format!("M{}", at(points[0]));
    for i in 1..points.len() {
        let (a, b) = (points[i - 1], points[i]);
        if !smooth {
            d.push_str(&format!(" L{}", at(b)));
            continue;
        }
        let before = points[i.saturating_sub(2)];
        let after = points[(i + 1).min(points.len() - 1)];
        let c1 = (a.0 + (b.0 - before.0) / 6.0, a.1 + (b.1 - before.1) / 6.0);
        let c2 = (b.0 - (after.0 - a.0) / 6.0, b.1 - (after.1 - a.1) / 6.0);
        d.push_str(&format!(" C{} {} {}", at(c1), at(c2), at(b)));
    }
    d
}

fn turned(x: f64, y: f64, angle: f64, content: &str, attrs: &TextAttrs) -> String {
    format!(
        "<g transform=\"translate({} {}) rotate({})\">{}</g>",
        n(x),
        n(y),
        n(angle),
        text(0.0, 0.0, content, attrs)
    )
}

/// The chart's own data-label text, else the text of `part`.
fn label_attrs(model: &ChartViewModel, part: &str) -> TextAttrs {
    let own = model
        .appearance
        .as_ref()
        .is_some_and(|a| a.contains_key("dataLabel"));
    chart_text_attributes(model, if own { "dataLabel" } else { part }, 10.0)
}

fn round_plot(plot: &LivePlot, model: &ChartViewModel, area: Rect) -> String {
    let mut base = label_attrs(model, "legend");
    base.anchor = None;
    let whole = area;
    // A long label breaks into lines rather than run off the chart.
    let looks: Vec<Vec<Option<Label>>> = plot
        .looks
        .iter()
        .map(|look| {
            look.labels
                .iter()
                .map(|l| {
                    let mut l = l.clone()?;
                    let size = l.size.or(base.size).unwrap_or(10.0);
                    let room = (area.w * 0.25).max(size * 4.0);
                    l.lines = l
                        .lines
                        .iter()
                        .flat_map(|t| wrap_words(t, room, &mut |t| text_width(t, size)))
                        .collect();
                    Some(l)
                })
                .collect()
        })
        .collect();
    let Some(first) = model.series.first() else {
        return pie_svg(model, area);
    };
    let doughnut = plot.groups[0].kind == ChartSummaryType::Doughnut;
    let sum = |s: &ChartSeriesView| s.values.iter().flatten().filter(|v| **v > 0.0).sum::<f64>();
    let labels = |si: usize| looks.get(si).map(Vec::as_slice).unwrap_or(&[]);
    let half = |a: Rect| (a.w.min(a.h) / 2.0 - 4.0).max(1.0);
    // A label goes outside when the chart says so, or when its slice has no room for it.
    let outside = |label: &Label, share: f64, r: f64| {
        let (w, h) = label_size(label, &base);
        match label.pos.as_str() {
            "outEnd" => true,
            "bestFit" => {
                let wide = 2.0 * r * 0.65 * (share * std::f64::consts::PI).min(1.5).sin();
                share < 0.5 && (w > wide.max(r * 0.2) || h > wide)
            }
            _ => false,
        }
    };
    let mut area = area;
    if !doughnut {
        let total = sum(first).max(1e-12);
        let out: Vec<(f64, f64)> = labels(0)
            .iter()
            .enumerate()
            .filter_map(|(i, l)| {
                let l = l.as_ref()?;
                let share = first.values.get(i).copied().flatten()?.max(0.0) / total;
                (share > 0.0 && outside(l, share, half(area))).then(|| label_size(l, &base))
            })
            .collect();
        if !out.is_empty() {
            let w = out.iter().map(|s| s.0).fold(0.0, f64::max) + GAP * 2.0;
            let h = out.iter().map(|s| s.1).fold(0.0, f64::max) + GAP;
            let spare = ((area.w - area.h) / 2.0).max(0.0);
            let dx = (w - spare).clamp(0.0, area.w * 0.25);
            let dy = h.min(area.h * 0.2);
            area = Rect {
                x: area.x + dx,
                y: area.y + dy,
                w: area.w - 2.0 * dx,
                h: area.h - 2.0 * dy,
            };
        }
    }
    let mut out = vec![pie_svg(model, area)];
    let mut spots = Vec::new();
    let (cx, cy, radius) = (area.x + area.w / 2.0, area.y + area.h / 2.0, half(area));
    let rings = if doughnut { model.series.len() } else { 1 };
    let ring = if doughnut {
        radius * 0.5 / rings as f64
    } else {
        radius
    };
    for (si, s) in model.series.iter().take(rings).enumerate() {
        let total = sum(s);
        let outer = radius - si as f64 * ring;
        let mut turn = 0.0;
        for (i, v) in s.values.iter().enumerate() {
            let share = v.unwrap_or(0.0).max(0.0) / total.max(1e-12);
            if share <= 0.0 {
                continue;
            }
            let mid = (turn + share / 2.0) * std::f64::consts::TAU;
            turn += share;
            let Some(Some(label)) = labels(si).get(i) else {
                continue;
            };
            let mut attrs = base.clone();
            attrs.anchor = Some("middle");
            let (w, h) = label_size(label, &base);
            let fill = s
                .point_colors
                .as_ref()
                .and_then(|c| c.get(i))
                .unwrap_or(&s.color);
            if !doughnut && outside(label, share, radius) {
                let r = radius + GAP;
                let x = cx + r * mid.sin() + w / 2.0 * mid.sin();
                let y = cy - r * mid.cos() - h / 2.0 * mid.cos();
                push_label(&mut spots, label, x, y, &attrs, None);
                continue;
            }
            let r = match (doughnut, label.pos.as_str()) {
                (true, _) => outer - ring / 2.0,
                (_, "ctr") => radius * 0.5,
                (_, "inEnd") => radius - h,
                _ => radius * 0.65,
            };
            push_label(
                &mut spots,
                label,
                cx + r * mid.sin(),
                cy - r * mid.cos(),
                &attrs,
                Some(fill),
            );
        }
    }
    draw_spots(spots, whole, &mut out);
    out.join("")
}

/// The plot area, in the ported painter's fonts and lines.
pub fn live_svg(plot: &LivePlot, model: &ChartViewModel, area: Rect) -> String {
    if matches!(
        plot.groups[0].kind,
        ChartSummaryType::Pie | ChartSummaryType::Doughnut
    ) {
        return round_plot(plot, model, area);
    }
    let bubble = plot.groups[0].kind == ChartSummaryType::Bubble;
    // Values both ways.
    let scatter = bubble || plot.groups[0].kind == ChartSummaryType::Scatter;
    let across = plot.groups[0].kind == ChartSummaryType::Bar;
    let value_attrs = chart_text_attributes(model, "valueAxis", 10.0);
    let category_attrs = chart_text_attributes(model, "categoryAxis", 10.0);
    let (vs, cs) = (
        value_attrs.size.unwrap_or(10.0),
        category_attrs.size.unwrap_or(10.0),
    );
    let title_attrs = |base: &TextAttrs| TextAttrs {
        anchor: Some("middle"),
        ..base.clone()
    };

    let on_axis = |secondary: bool| plot.groups.iter().filter(move |g| g.secondary == secondary);
    let percent = |secondary: bool| {
        on_axis(secondary).next().is_some() && on_axis(secondary).all(Group::percent)
    };
    let scale = |axis: &Axis, secondary: bool| {
        if percent(secondary) && axis.min.is_none() && axis.max.is_none() && axis.unit.is_none() {
            percent_scale()
        } else if percent(secondary) {
            scale_of(axis, (0.0, 1.0))
        } else {
            let (lo, hi) = extent(plot, model, secondary);
            scale_of(axis, bubble_room(plot, model, area, false, (lo, hi)))
        }
    };
    // Room for the labels under the plot, before it is known what they are.
    let tall = (area.h - GAP * 2.0 - cs * 1.4).max(1.0);
    let wide = area.w * 0.8;
    let thin = |s: AxisScale, axis: &Axis, p: bool, length: f64| {
        let need = |s: &AxisScale| {
            if across {
                s.ticks
                    .iter()
                    .map(|t| text_width(&tick_text(*t, axis, p), vs))
                    .fold(0.0, f64::max)
                    + vs * 0.4
            } else {
                vs
            }
        };
        roomy(s, axis, length, &need)
    };
    let length = if across { wide } else { tall };
    let mut main = thin(
        scale(&plot.value, false),
        &plot.value,
        percent(false),
        length,
    );
    let mut second = plot
        .second
        .as_ref()
        .map(|a| (a, thin(scale(a, true), a, percent(true), length)));
    let texts = |s: &AxisScale, a: &Axis, p: bool| -> Vec<String> {
        s.ticks.iter().map(|t| tick_text(*t, a, p)).collect()
    };
    let mut main_texts = texts(&main, &plot.value, percent(false));
    let mut second_texts = second.as_ref().map(|(a, s)| texts(s, a, percent(true)));
    let widest =
        |t: &[String], size: f64| t.iter().map(|l| text_width(l, size)).fold(8.0, f64::max);

    // The horizontal axis of a scatter chart has values, not categories.
    let x_scale = scatter.then(|| {
        let xs = model
            .series
            .iter()
            .flat_map(|s| s.x_values.iter().flatten().flatten());
        let (lo, hi) = xs.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(*v), hi.max(*v))
        });
        let seen = if lo.is_finite() { (lo, hi) } else { (0.0, 1.0) };
        let scale = scale_of(&plot.category, bubble_room(plot, model, area, true, seen));
        let need = |s: &AxisScale| {
            s.ticks
                .iter()
                .map(|t| text_width(&tick_text(*t, &plot.category, false), cs))
                .fold(0.0, f64::max)
                + cs * 0.4
        };
        roomy(scale, &plot.category, wide, &need)
    });
    let cat_texts: Vec<String> = match &x_scale {
        Some(s) => texts(s, &plot.category, false),
        None => plot
            .names
            .clone()
            .unwrap_or_else(|| model.categories.clone()),
    };
    let cats = model.categories.len().max(1);

    // Space on each side: titles outside, labels next to the plot.
    let (mut left, mut right, mut top, mut bottom) = (GAP, GAP, GAP, GAP);
    let title_room = |size: f64| size * 1.2 + GAP;
    let (left_title, bottom_title) = if across {
        (&plot.category.title, &plot.value.title)
    } else {
        (&plot.value.title, &plot.category.title)
    };
    if left_title.is_some() {
        left += title_room(cs);
    }
    if bottom_title.is_some() {
        bottom += title_room(cs);
    }
    if second.as_ref().is_some_and(|(a, _)| a.title.is_some()) {
        right += title_room(cs);
    }
    let labels_left = if across {
        !plot.category.hidden
    } else {
        !plot.value.hidden
    };
    let mut cat_w = 0.0;
    let mut cat_lines: Vec<Vec<String>> = Vec::new();
    if labels_left {
        let w = if across {
            cat_w = widest(&cat_texts, cs).min(area.w * 0.3);
            cat_w
        } else {
            widest(&main_texts, vs)
        };
        left += w + GAP;
    }
    if let (Some((a, _)), Some(t)) = (&second, &second_texts) {
        if !a.hidden {
            right += widest(t, vs) + GAP;
        }
    }
    // The first and last labels along a value axis at the bottom stand half outside the plot, which starts 8 px in.
    let along = if across && !plot.value.hidden {
        Some((&main_texts, vs))
    } else if scatter && !plot.category.hidden {
        Some((&cat_texts, cs))
    } else {
        None
    };
    if let Some((texts, size)) = along {
        let half = |t: Option<&String>| {
            t.map_or(0.0, |t| {
                // A percent sign is far wider than the estimate's average letter.
                let sign = if t.ends_with('%') { size * 0.3 } else { 0.0 };
                (text_width(t, size) + sign) / 2.0 - 9.2
            })
        };
        left = left.max(half(texts.first()));
        right = right.max(half(texts.last()));
    }
    let mut width = (area.w - left - right).max(1.0);
    let mut upright = CategoryPlan {
        lines: Vec::new(),
        angle: 0.0,
        step: 1,
        height: 0.0,
    };
    let value_on_top = across && plot.category.reversed && !plot.value.far;
    let mut step = 1usize;
    if across {
        if !plot.value.hidden {
            *(if value_on_top { &mut top } else { &mut bottom }) += vs * 1.4;
        }
        let row = (area.h - top - bottom).max(1.0) / cats as f64;
        step = plot
            .category
            .ask
            .skip
            .unwrap_or(((cs * 1.1 / row).ceil() as usize).max(1));
        // A long name takes as many lines as its bar has room for, then an ellipsis.
        let most = ((row * step as f64 / (cs * LINE)).floor() as usize).max(1);
        cat_lines = cat_texts
            .iter()
            .map(|t| {
                let lines = wrap_words(t, cat_w + 1.0, &mut |t| words_width(t, cs, None));
                if lines.len() > most {
                    let mut kept = lines[..most - 1].to_vec();
                    kept.push(lines[most - 1..].join(" "));
                    kept
                } else {
                    lines
                }
            })
            .collect();
    } else if !plot.category.hidden && scatter {
        bottom += cs * 1.4;
    } else if !plot.category.hidden {
        let fit_in = |width: f64| {
            category_plan(
                &cat_texts,
                width / cats as f64,
                area.h * CATEGORY_SHARE,
                cs,
                plot.category.ask,
                &mut |t| words_width(t, cs, None),
            )
        };
        upright = fit_in(width);
        // Turned labels reach left of the first category: the plot makes room for them.
        let reach = |p: &CategoryPlan, width: f64| {
            let band = width / cats as f64;
            p.lines
                .iter()
                .enumerate()
                .step_by(p.step)
                .map(|(i, l)| {
                    words_width(&l[0], cs, None) * p.angle.to_radians().cos()
                        - (i as f64 + 0.5) * band
                })
                .fold(0.0, f64::max)
        };
        if upright.angle < 0.0 {
            let more = (reach(&upright, width) - left - 4.0).clamp(0.0, area.w * 0.2);
            if more > 0.0 {
                left += more;
                width = (width - more).max(1.0);
                upright = fit_in(width);
            }
        }
        step = upright.step;
        bottom += if upright.angle == 0.0 {
            upright.height + cs * 0.2
        } else {
            upright.height
        };
    }
    let frame = Rect {
        x: area.x + left,
        y: area.y + top,
        w: width,
        h: (area.h - top - bottom).max(1.0),
    };
    // The labels under the plot may have left it shorter than it looked.
    let length = if across { frame.w } else { frame.h };
    main = thin(main, &plot.value, percent(false), length);
    second = second.map(|(a, s)| (a, thin(s, a, percent(true), length)));
    main_texts = texts(&main, &plot.value, percent(false));
    second_texts = second.as_ref().map(|(a, s)| texts(s, a, percent(true)));
    let place = |scale| Place {
        plot: frame,
        scale,
        band: (if across { frame.h } else { frame.w }) / cats as f64,
        count: cats,
        across,
        reversed: plot.category.reversed && !scatter,
    };
    let main_place = place(&main);
    let second_place = second.as_ref().map(|(_, s)| place(s));

    let mut out = vec![chart_area_rect(model, "plotArea", frame)];
    let grid = chart_stroke(model, "gridlineMajor");
    let axis_line = chart_stroke(model, "categoryAxis");
    for (t, label) in main.ticks.iter().zip(&main_texts) {
        let p = main_place.value(*t);
        if plot.value.gridlines {
            out.push(if across {
                line(p, frame.y, p, frame.y + frame.h, &grid.0, grid.1)
            } else {
                line(frame.x, p, frame.x + frame.w, p, &grid.0, grid.1)
            });
        }
        if plot.value.hidden {
            continue;
        }
        let mut a = value_attrs.clone();
        if across {
            a.anchor = Some("middle");
            let y = if value_on_top {
                frame.y - GAP
            } else {
                frame.y + frame.h + vs + 2.0
            };
            out.push(text(p, y, label, &a));
        } else {
            a.anchor = Some("end");
            out.push(text(frame.x - GAP, p + vs * 0.3, label, &a));
        }
    }
    if let Some(xs) = &x_scale {
        let x = |v: f64| frame.x + (v - xs.min) / (xs.max - xs.min).max(1e-12) * frame.w;
        let mut upright =
            |x: f64, s: &(String, f64)| out.push(line(x, frame.y, x, frame.y + frame.h, &s.0, s.1));
        if plot.category.gridlines {
            xs.ticks.iter().for_each(|t| upright(x(*t), &grid));
        }
        if !plot.value.hidden {
            let at = plot.value.at.unwrap_or(0.0).clamp(xs.min, xs.max);
            upright(x(at), &chart_stroke(model, "valueAxis"));
        }
    }
    if let (Some((a, s)), Some(t), Some(place)) = (&second, &second_texts, &second_place) {
        if !a.hidden {
            for (v, label) in s.ticks.iter().zip(t) {
                out.push(text(
                    frame.x + frame.w + GAP,
                    place.value(*v) + vs * 0.3,
                    label,
                    &value_attrs,
                ));
            }
        }
    }
    let cut = [&plot.value, &plot.category]
        .into_iter()
        .chain(second.as_ref().map(|(a, _)| *a))
        .any(|a| a.min.is_some() || a.max.is_some());
    let mut cut = cut;
    let mut drawn = Vec::new();
    let base = label_attrs(model, "valueAxis");
    let labels = match &x_scale {
        Some(xs) => {
            let mut labels = Vec::new();
            let largest = largest_bubble(frame);
            for (si, (s, look)) in model.series.iter().zip(&plot.looks).enumerate() {
                let points: Vec<Option<(f64, f64)>> = s
                    .values
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        let x = s.x_values.as_ref()?.get(i).copied().flatten()?;
                        let part = (x - xs.min) / (xs.max - xs.min).max(1e-12);
                        Some((frame.x + part * frame.w, main_place.value((*v)?)))
                    })
                    .collect();
                if bubble {
                    let r = |i: usize| look.bubbles.get(i).copied().flatten().unwrap_or(0.0).abs();
                    cut |= points.iter().enumerate().any(|(i, p)| {
                        p.is_some_and(|(x, y)| {
                            let r = r(i) * largest;
                            x - r < frame.x
                                || x + r > frame.x + frame.w
                                || y - r < frame.y
                                || y + r > frame.y + frame.h
                        })
                    });
                    bubbles(
                        (si, s),
                        look,
                        &points,
                        largest,
                        &base,
                        &mut drawn,
                        &mut labels,
                    );
                } else {
                    joined(model, look, s, &points, "", &base, &mut drawn, &mut labels);
                }
            }
            labels
        }
        None => marks(
            plot,
            model,
            [&main_place, second_place.as_ref().unwrap_or(&main_place)],
            &base,
            &mut drawn,
        ),
    };
    if cut {
        // Bounds that leave part of the data out cut it off at the plot's edge.
        out.push(format!(
            "<svg x=\"{0}\" y=\"{1}\" width=\"{2}\" height=\"{3}\" viewBox=\"{0} {1} {2} {3}\">{4}</svg>",
            n(frame.x),
            n(frame.y),
            n(frame.w),
            n(frame.h),
            drawn.join("")
        ));
    } else {
        out.append(&mut drawn);
    }
    let zero = plot.category.at.unwrap_or(0.0).clamp(main.min, main.max);
    let zero = main_place.value(zero);
    if !plot.category.hidden || !scatter {
        out.push(if across {
            line(
                zero,
                frame.y,
                zero,
                frame.y + frame.h,
                &axis_line.0,
                axis_line.1,
            )
        } else {
            line(
                frame.x,
                zero,
                frame.x + frame.w,
                zero,
                &axis_line.0,
                axis_line.1,
            )
        });
    }
    if !plot.category.hidden {
        for (i, label) in cat_texts.iter().enumerate().filter(|(i, _)| i % step == 0) {
            let mut a = category_attrs.clone();
            if across {
                a.anchor = Some("end");
                let y = main_place.band(i) + cs * 0.3;
                let Some(lines) = cat_lines.get(i) else {
                    continue;
                };
                let first = y - (lines.len() as f64 - 1.0) * cs * LINE / 2.0;
                for (k, l) in lines.iter().enumerate() {
                    let y = first + k as f64 * cs * LINE;
                    out.push(text(frame.x - GAP, y, &fit(l, cat_w + 1.0, cs), &a));
                }
                continue;
            }
            let x = match &x_scale {
                Some(s) => frame.x + (s.ticks[i] - s.min) / (s.max - s.min).max(1e-12) * frame.w,
                None => main_place.band(i),
            };
            let under = frame.y + frame.h;
            match upright.lines.get(i) {
                Some(lines) if upright.angle != 0.0 => {
                    let turn = upright.angle;
                    // Turned text ends (or starts) at its tick, its middle on it.
                    a.anchor = Some(if turn < 0.0 { "end" } else { "start" });
                    let sin = turn.to_radians().sin();
                    out.push(turned(
                        x - cs * 0.424 * sin,
                        under + cs * (1.0 - 0.7 * (sin.abs() - 0.708).max(0.0)),
                        turn,
                        &lines[0],
                        &a,
                    ));
                }
                Some(lines) => {
                    a.anchor = Some("middle");
                    for (k, l) in lines.iter().enumerate() {
                        out.push(text(x, under + cs + 3.0 + k as f64 * cs * LINE, l, &a));
                    }
                }
                None => {
                    a.anchor = Some("middle");
                    out.push(text(x, under + cs + 3.0, label, &a));
                }
            }
        }
    }
    let middle = (frame.x + frame.w / 2.0, frame.y + frame.h / 2.0);
    let mut title = title_attrs(&category_attrs);
    title.size = Some(cs);
    if let Some(t) = left_title {
        out.push(turned(
            area.x + cs,
            middle.1,
            -90.0,
            &fit(t, frame.h.max(cs * 4.0), cs),
            &title,
        ));
    }
    if let Some(t) = bottom_title {
        out.push(text(
            middle.0,
            area.y + area.h - GAP,
            &fit(t, frame.w, cs),
            &title,
        ));
    }
    if let Some(t) = second.as_ref().and_then(|(a, _)| a.title.as_ref()) {
        out.push(turned(
            area.x + area.w - cs * 0.4,
            middle.1,
            -90.0,
            &fit(t, frame.h.max(cs * 4.0), cs),
            &title,
        ));
    }
    draw_spots(labels, area, &mut out);
    out.join("")
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
