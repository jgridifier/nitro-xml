// SPDX-License-Identifier: MIT
//! What the ported chart painter leaves out, for the live viewers and editors (#1466): the second plot group of a combo
//! chart with its own value axis, data labels, axis titles, axis bounds and number formats, logarithmic, reversed and date
//! axes, display units, gridlines turned off, line and marker styles, scatter charts with lines, bubble charts, and a pie's
//! angle, exploded slices and hole. It also takes over a chart whose labels the ported
//! painter would cut or overprint: here they wrap, turn or thin out ([`super::label_fit`]).
//!
//! The ported painter is compared with its reference drawing by drawing, so it stays as it is. A host that sets
//! `live_plots` gets this plot area instead, for the charts that need it ([`draws`]); title, legend and frame are the
//! ported ones either way.

use nitro_xml_opc::chart::{
    chart_source_values, ChartAxis, ChartDataLabels, ChartGroupKind, ChartMarker, ChartPlotGroup,
    ChartSpace, ChartSpaceSeries,
};
use nitro_xml_opc::drawingml::{DrawingColor, DrawingFill};
use nitro_xml_opc::small_sort::SmallSort;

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
use super::svg_radial::{pie_svg, slice_path};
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
    marker: Option<Marker>,
    /// The points whose marker is not the series' own (`None`: no marker).
    point_markers: Vec<(usize, Option<Marker>)>,
    smooth: bool,
    /// How far each slice of a pie stands out, as a share of its radius.
    apart: Vec<f64>,
    labels: Vec<Option<Label>>,
    /// A bubble's radius as a share of the largest one a chart of this size draws; negative for a negative size.
    bubbles: Vec<Option<f64>>,
}

#[derive(Clone, Debug)]
struct Marker {
    /// Half its size across, in px.
    r: f64,
    shape: Shape,
    /// Its own colours; the series' otherwise. `Some(None)` is no fill or no outline.
    fill: Option<Option<String>>,
    line: Option<Option<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shape {
    Circle,
    Square,
    Diamond,
    Triangle,
    /// Strokes from the middle: a cross, a plus or a star.
    Rays(&'static [(f64, f64)]),
    /// A bar this share of the marker's half size wide.
    Bar(f64),
}

fn shape_of(symbol: &str) -> Shape {
    const X: &[(f64, f64)] = &[(-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (1.0, -1.0)];
    const PLUS: &[(f64, f64)] = &[(0.0, -1.0), (0.0, 1.0), (-1.0, 0.0), (1.0, 0.0)];
    const STAR: &[(f64, f64)] = &[
        (-1.0, -1.0),
        (1.0, 1.0),
        (-1.0, 1.0),
        (1.0, -1.0),
        (0.0, -1.0),
        (0.0, 1.0),
    ];
    match symbol {
        "square" | "picture" => Shape::Square,
        "diamond" => Shape::Diamond,
        "triangle" => Shape::Triangle,
        "x" => Shape::Rays(X),
        "plus" => Shape::Rays(PLUS),
        "star" => Shape::Rays(STAR),
        "dash" => Shape::Bar(1.0),
        "dot" => Shape::Bar(0.5),
        _ => Shape::Circle,
    }
}

impl Marker {
    fn draw(&self, (x, y): (f64, f64), color: &str, filter: &str) -> String {
        let r = self.r;
        let none = "none".to_owned();
        let fill = self
            .fill
            .clone()
            .map_or_else(|| color.to_owned(), |f| f.unwrap_or(none));
        let edge = match &self.line {
            Some(Some(c)) => format!(" stroke=\"{c}\" stroke-width=\"1\""),
            _ => String::new(),
        };
        let polygon = |points: &[(f64, f64)]| {
            let at: Vec<String> = points
                .iter()
                .map(|(dx, dy)| format!("{},{}", n(x + dx * r), n(y + dy * r)))
                .collect();
            format!(
                "<polygon points=\"{}\" fill=\"{fill}\"{edge}{filter}/>",
                at.join(" ")
            )
        };
        match self.shape {
            Shape::Circle => format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{fill}\"{edge}{filter}/>",
                n(x),
                n(y),
                n(r)
            ),
            Shape::Square => polygon(&[(-0.89, -0.89), (0.89, -0.89), (0.89, 0.89), (-0.89, 0.89)]),
            Shape::Diamond => polygon(&[(0.0, -1.2), (1.2, 0.0), (0.0, 1.2), (-1.2, 0.0)]),
            Shape::Triangle => polygon(&[(0.0, -1.0), (1.1, 0.9), (-1.1, 0.9)]),
            Shape::Bar(w) => polygon(&[(-w, -0.25), (w, -0.25), (w, 0.25), (-w, 0.25)]),
            Shape::Rays(rays) => {
                let d: String = rays
                    .iter()
                    .map(|(dx, dy)| {
                        format!("M{},{}L{},{}", n(x), n(y), n(x + dx * r), n(y + dy * r))
                    })
                    .collect();
                let ink = match &self.line {
                    Some(Some(c)) => c.as_str(),
                    _ => color,
                };
                format!(
                    "<path d=\"{d}\" fill=\"none\" stroke=\"{ink}\" stroke-width=\"1.5\"{filter}/>"
                )
            }
        }
    }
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
    /// Side by side in depth: the first series stands in front of the others.
    deep: bool,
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
    /// Fainter lines between the gridlines, this far apart (0: a fifth of the major unit).
    minor: Option<f64>,
    /// Their own colour.
    minor_color: Option<String>,
    reversed: bool,
    /// The base of a logarithmic scale.
    log: Option<f64>,
    /// Its values are written in units of this many.
    per: f64,
    /// Its labels stand at the far end of the axis it crosses.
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
    /// A date axis: the slot each category falls in, and the label of every slot.
    days: Option<Days>,
    /// The first and last category stand on the edges of the plot, not half a category in.
    edge: bool,
    /// Where a pie starts, in turns from the top.
    turn: f64,
    /// The hole of a doughnut as a share of its radius.
    hole: f64,
    category: Axis,
    value: Axis,
    second: Option<Axis>,
}

#[derive(Clone, Debug)]
struct Days {
    slots: Vec<Option<usize>>,
    /// How many slots there are.
    count: usize,
    /// The slots with a label, evenly spread and no more than a chart has room for.
    labels: Vec<(usize, String)>,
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

/// A code that formats numbers or dates, or `None` for General and codes this painter does not read.
fn number_code(code: Option<&str>) -> Option<String> {
    code.filter(|c| {
        format_chart_number(1234.5, Some(c)).is_some() || date_text(1234.5, c).is_some()
    })
    .map(str::to_owned)
}

/// `value` in a number or date code.
fn coded(value: f64, code: Option<&str>) -> Option<String> {
    format_chart_number(value, code).or_else(|| date_text(value, code?))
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

/// The code of the categories, when they are numbers or dates: the axis' own, else the one their numbers carry.
fn category_code(space: &ChartSpace, g: &ChartPlotGroup) -> Option<String> {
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
    number_code(own.or_else(|| cache.format_code.clone()).as_deref())
}

/// The categories as the chart writes them, when they are numbers in a format of their own (dates, percents).
pub fn category_names(space: &ChartSpace, categories: &[String]) -> Option<Vec<String>> {
    let code = category_code(space, space.plot_area.groups.first()?)?;
    let named = |c: &String| {
        let value = c.parse().ok();
        value
            .and_then(|v| coded(v, Some(&code)))
            .unwrap_or_else(|| c.clone())
    };
    Some(categories.iter().map(named).collect())
}

/// Most slots a date axis is laid out in; one with more is drawn with a place for each point.
const MAX_SLOTS: i64 = 20_000;
/// Most labels a date axis is measured with.
const MAX_LABELS: usize = 200;
/// Most dates written at an angle, as the labels of an axis with few of them are.
const MOST_TURNED: usize = 14;
/// Fainter than a major gridline.
const MINOR_COLOR: &str = "#F2F2F2";

/// The slots of a date axis (`c:dateAx`): one for every day, month or year from the first date to the last, whether it
/// has a point or not. `None` for any other axis.
fn days_of(space: &ChartSpace, g: &ChartPlotGroup) -> Option<Days> {
    let axis = axis_of(space, g, false).filter(|a| a.kind == "date")?;
    let code = category_code(space, g)?;
    date_text(1.0, &code)?;
    let serials: Vec<Option<f64>> = chart_source_values(g.series.first()?.categories.as_ref())
        .iter()
        .map(|v| {
            v.as_f64()
                .or_else(|| v.as_str()?.trim().parse().ok())
                .filter(|d| (1.0..2_958_466.0).contains(d))
        })
        .collect();
    let mut known: Vec<i64> = serials.iter().flatten().map(|d| d.floor() as i64).collect();
    known.sort_unstable();
    known.dedup();
    let (first, last) = (*known.first()?, *known.last()?);
    let base = match axis.base_time_unit.as_deref() {
        Some(unit) => unit,
        // As Excel does without one: the smallest step between two dates decides.
        None => match known.windows(2).map(|w| w[1] - w[0]).min() {
            Some(364..) => "years",
            Some(28..) => "months",
            _ => "days",
        },
    };
    let month = |d: i64| {
        let (y, m, _) = civil(d);
        y * 12 + m - 1
    };
    type Slot<'a> = Box<dyn Fn(i64) -> i64 + 'a>;
    let (slot, date): (Slot, Slot) = match base {
        "years" => (
            Box::new(move |d| civil(d).0),
            Box::new(|at| serial(at, 1, 1)),
        ),
        "months" => (
            Box::new(month),
            Box::new(|at| serial(at.div_euclid(12), at.rem_euclid(12) + 1, 1)),
        ),
        _ => (Box::new(|d| d), Box::new(|at| at)),
    };
    let from = slot(first);
    let count = slot(last) - from + 1;
    if count > MAX_SLOTS {
        return None;
    }
    // Days whose label names no day get one label a month.
    let monthly = !matches!(base, "years" | "months") && !code.to_ascii_lowercase().contains('d');
    let mut named: Vec<i64> = if monthly {
        let starts = month(first) + 1..=month(last);
        std::iter::once(0)
            .chain(starts.map(|m| serial(m.div_euclid(12), m.rem_euclid(12) + 1, 1) - from))
            .collect()
    } else {
        (0..count).collect()
    };
    let every = named.len().div_ceil(MAX_LABELS);
    named = named.into_iter().step_by(every).collect();
    Some(Days {
        slots: serials
            .iter()
            .map(|d| Some((slot(d.as_ref()?.floor() as i64) - from) as usize))
            .collect(),
        count: count as usize,
        labels: named
            .into_iter()
            .map(|k| {
                let text = date_text(date(from + k) as f64, &code);
                (k as usize, text.unwrap_or_default())
            })
            .collect(),
    })
}

/// Year, month and day of an Excel date serial.
fn civil(days: i64) -> (i64, i64, i64) {
    // Excel counts 29 February 1900, which never was: serials before 1 March 1900 are a day off.
    let z = days - if days < 60 { 25_568 } else { 25_569 } + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// The Excel serial of a date from March 1900 on.
fn serial(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468 + 25_569
}

/// `serial` (days since 1900) in a date or time code such as `mmm-yy` or `h:mm`, or `None` when `code` isn't one.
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
    if !(0.0..2_958_466.0).contains(&serial) {
        return None;
    }
    let chars: Vec<char> = code.split(';').next()?.chars().collect();
    let lower: String = chars.iter().collect::<String>().to_ascii_lowercase();
    let half_day = ["am/pm", "a/p"].into_iter().find(|t| lower.contains(t));
    // To the second: a time is a fraction no float holds.
    let seconds = (serial.fract() * 86_400.0).round() as i64;
    let days = serial.floor() as i64 + seconds / 86_400;
    let seconds = seconds % 86_400;
    let (hour, minute, second) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let mut out = String::new();
    let (mut said, mut dated) = (false, false);
    // `m` is minutes after an hour or before seconds, and a month anywhere else.
    let mut last = ' ';
    let mut i = 0;
    let (year, month, day) = civil(days.max(1));
    while i < chars.len() {
        let c = chars[i];
        let low = c.to_ascii_lowercase();
        let run = chars[i..]
            .iter()
            .take_while(|x| x.eq_ignore_ascii_case(&c))
            .count();
        let rest: String = chars[i..].iter().collect::<String>().to_ascii_lowercase();
        if let Some(mark) = half_day.filter(|t| rest.starts_with(t)) {
            let whole = mark == "am/pm";
            out += match (hour >= 12, whole) {
                (true, true) => "PM",
                (true, false) => "P",
                (false, true) => "AM",
                (false, false) => "A",
            };
            i += mark.len();
            continue;
        }
        let two = |v: i64| match run {
            1 => v.to_string(),
            _ => format!("{v:02}"),
        };
        let minutes = low == 'm'
            && run <= 2
            && (last == 'h'
                || rest[run..]
                    .chars()
                    .find(|x| x.is_ascii_alphabetic())
                    .is_some_and(|x| x == 's'));
        match low {
            'h' => {
                out += &two(match half_day {
                    Some(_) => (hour + 11) % 12 + 1,
                    None => hour,
                })
            }
            'm' if minutes => out += &two(minute),
            's' => out += &two(second),
            'm' => {
                let name = MONTHS[(month - 1) as usize];
                out += &match run {
                    1 | 2 => two(month),
                    3 => name[..3].to_owned(),
                    5 => name[..1].to_owned(),
                    _ => name.to_owned(),
                };
                dated = true;
            }
            'd' => {
                let name = DAYS[(days - 1).rem_euclid(7) as usize];
                out += &match run {
                    1 | 2 => two(day),
                    3 => name[..3].to_owned(),
                    _ => name.to_owned(),
                };
                dated = true;
            }
            'y' => {
                out += &match run {
                    1 | 2 => format!("{:02}", year.rem_euclid(100)),
                    _ => year.to_string(),
                };
                dated = true;
            }
            '[' => {
                // A locale or a colour; elapsed time is not a date.
                let end = chars[i..].iter().position(|x| *x == ']')?;
                if matches!(
                    chars.get(i + 1).map(char::to_ascii_lowercase),
                    Some('h' | 'm' | 's')
                ) {
                    return None;
                }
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
            '-' | '/' | ' ' | ',' | '.' | '\'' | ':' => {
                out.push(c);
                i += 1;
                continue;
            }
            '@' => {
                i += 1;
                continue;
            }
            _ => return None,
        }
        said = true;
        last = if minutes { ' ' } else { low };
        i += run;
    }
    (said && (!dated || days >= 1)).then_some(out)
}

fn line_hidden(s: &ChartSpaceSeries) -> bool {
    s.sp_pr
        .as_ref()
        .and_then(|p| p.line.as_ref())
        .is_some_and(|l| matches!(l.fill, Some(DrawingFill::None)))
}

/// The marker a series asks for, or `None` for none.
fn marker_of(
    g: &ChartPlotGroup,
    s: &ChartSpaceSeries,
    own: Option<&ChartMarker>,
    color: &dyn Fn(&DrawingColor) -> Option<String>,
) -> Option<Marker> {
    let symbol = own.and_then(|m| m.symbol.as_deref());
    let shown = match symbol {
        Some("none") => false,
        Some(_) => true,
        None => {
            s.marker.is_some() && own.is_none()
                || g.kind == ChartGroupKind::Scatter
                || g.marker == Some(true)
        }
    };
    let ink = |fill: Option<&DrawingFill>| match fill {
        Some(DrawingFill::None) => Some(None),
        Some(DrawingFill::Solid { color: c }) => color(c).map(Some),
        _ => None,
    };
    let look = own.and_then(|m| m.sp_pr.as_ref());
    shown.then(|| Marker {
        // The file gives the marker's size across, in points.
        r: own.and_then(|m| m.size).unwrap_or(5.0).clamp(2.0, 72.0) * 2.0 / 3.0,
        shape: shape_of(symbol.unwrap_or("circle")),
        fill: ink(look.and_then(|p| p.fill.as_ref())),
        line: ink(look
            .and_then(|p| p.line.as_ref())
            .and_then(|l| l.fill.as_ref())),
    })
}

/// Whether a line series is drawn another way than the ported painter does: a line of one width with a dot on every point.
fn styled(g: &ChartPlotGroup, s: &ChartSpaceSeries) -> bool {
    let line = s.sp_pr.as_ref().and_then(|p| p.line.as_ref());
    let plain = |m: &Marker| {
        m.shape == Shape::Circle && (2.0..=5.0).contains(&m.r) && !matches!(m.fill, Some(None))
    };
    !marker_of(g, s, s.marker.as_ref(), &|_| None).is_some_and(|m| plain(&m))
        || line_hidden(s)
        || s.smooth == Some(true)
        || s.data_points.iter().any(|p| p.marker.is_some())
        || line.is_some_and(|l| {
            l.dash.as_deref().is_some_and(|d| d != "solid")
                || l.width_emu.is_some_and(|w| !(19_050..=28_575).contains(&w))
        })
}

fn axis_needs(axis: Option<&ChartAxis>, value: bool) -> bool {
    axis.is_some_and(|a| {
        a.title.is_some()
            || a.deleted == Some(true)
            || a.tick_label_position.as_deref() == Some("none")
            || a.scaling.orientation.as_deref() == Some("maxMin")
            || a.crosses.as_deref() == Some("max")
            || a.crosses_at.is_some()
            || matches!(a.tick_label_position.as_deref(), Some("high" | "low"))
            || (!value && a.major_gridlines)
            || (value
                && (a.scaling.log_base.is_some()
                    || a.display_units.is_some()
                    || a.minor_gridlines
                    || a.cross_between.as_deref() == Some("midCat")))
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
                k if round(k) => {
                    first.first_slice_angle.is_some_and(|a| a != 0.0)
                        || first.hole_size.is_some_and(|h| h != 50.0)
                        || (first.kind == ChartGroupKind::Doughnut && first.series.len() > 1)
                        || first.series.iter().any(|s| {
                            s.explosion.is_some_and(|e| e > 0.0)
                                || s.data_points
                                    .iter()
                                    .any(|p| p.explosion.is_some_and(|e| e > 0.0))
                        })
                }
                _ if first.is3_d => false,
                ChartGroupKind::Line => first.series.iter().any(|s| styled(first, s)),
                ChartGroupKind::Scatter => first.series.iter().any(|s| !line_hidden(s)),
                ChartGroupKind::Bubble => true,
                // The ported painter lays the first of several areas over the others; Office the last.
                ChartGroupKind::Area => first.series.len() > 1,
                _ => false,
            }
            || (!round(first.kind)
                && (days_of(space, first).is_some()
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

/// What a value axis divides its numbers by (`c:dispUnits`), and the words that say so when the chart shows them.
fn units_of(axis: &ChartAxis) -> (f64, Option<String>) {
    let Some(units) = &axis.display_units else {
        return (1.0, None);
    };
    let (per, name) = match units.built_in_unit.as_deref() {
        Some("hundreds") => (1e2, "Hundreds"),
        Some("thousands") => (1e3, "Thousands"),
        Some("tenThousands") => (1e4, "x 10000"),
        Some("hundredThousands") => (1e5, "x 100000"),
        Some("millions") => (1e6, "Millions"),
        Some("tenMillions") => (1e7, "x 10000000"),
        Some("hundredMillions") => (1e8, "x 100000000"),
        Some("billions") => (1e9, "Billions"),
        Some("trillions") => (1e12, "Trillions"),
        _ => match units.custom_unit.filter(|u| u.is_finite() && *u > 0.0) {
            Some(u) => (u, ""),
            None => return (1.0, None),
        },
    };
    let label = units.label.as_ref().map(|l| {
        let typed = l.tx.as_ref().and_then(|t| t.text.clone());
        typed.unwrap_or_else(|| match name {
            "" => format!("x {}", format_axis_value(per, false)),
            _ => name.to_owned(),
        })
    });
    (per, label.filter(|l| !l.trim().is_empty()))
}

fn axis_view(axis: Option<&ChartAxis>, code: Option<String>) -> Axis {
    let Some(a) = axis else {
        return Axis {
            hidden: true,
            per: 1.0,
            ..Default::default()
        };
    };
    let finite = |v: Option<f64>| v.filter(|v| v.is_finite());
    let (per, said) = units_of(a);
    let title = title_of(Some(a)).filter(|_| a.deleted != Some(true));
    let log = finite(a.scaling.log_base).filter(|b| (2.0..=1000.0).contains(b));
    Axis {
        min: finite(a.scaling.min),
        max: finite(a.scaling.max),
        unit: finite(a.major_unit).filter(|u| *u > 0.0 && log.is_none()),
        format: code,
        hidden: a.deleted == Some(true) || a.tick_label_position.as_deref() == Some("none"),
        title: match (title, said) {
            (Some(t), Some(u)) => Some(format!("{t} ({u})")),
            (t, u) => t.or(u.filter(|_| a.deleted != Some(true))),
        },
        gridlines: a.major_gridlines,
        minor: a.minor_gridlines.then(|| {
            finite(a.minor_unit)
                .filter(|u| *u > 0.0 && log.is_none())
                .unwrap_or(0.0)
        }),
        minor_color: None,
        reversed: a.scaling.orientation.as_deref() == Some("maxMin"),
        log,
        per,
        far: match a.tick_label_position.as_deref() {
            Some("high") => true,
            Some("low") => false,
            _ => a.crosses.as_deref() == Some("max"),
        },
        at: match a.crosses.as_deref() {
            Some("max") => Some(f64::INFINITY),
            Some("min") => Some(f64::NEG_INFINITY),
            _ => finite(a.crosses_at),
        },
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
    per: f64,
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
                    // An axis in thousands writes the labels of its series in thousands too.
                    let value = value / per;
                    parts.push(
                        coded(value, code.as_deref())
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
    color: &dyn Fn(&DrawingColor) -> Option<String>,
) -> Look {
    let own = s.sp_pr.as_ref().and_then(|p| p.line.as_ref());
    let pointed = matches!(g.kind, ChartGroupKind::Line | ChartGroupKind::Scatter);
    let joined = pointed && !line_hidden(s);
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
        marker: marker_of(g, s, s.marker.as_ref(), color).filter(|_| pointed),
        point_markers: s
            .data_points
            .iter()
            .filter(|_| pointed)
            .filter_map(|p| {
                let own = p.marker.as_ref()?;
                let at = usize::try_from(p.index?).ok()?;
                Some((at, marker_of(g, s, Some(own), color)))
            })
            .collect(),
        smooth: s.smooth == Some(true),
        apart: {
            let share = |e: Option<f64>| e.map(|e| e.clamp(0.0, 400.0) / 100.0);
            let whole = share(s.explosion).unwrap_or(0.0);
            let count = chart_source_values(s.values.as_ref()).len();
            let mut apart = vec![whole; if round(g.kind) { count } else { 0 }];
            for p in &s.data_points {
                let at = p.index.and_then(|i| usize::try_from(i).ok());
                if let (Some(slot), Some(e)) =
                    (at.and_then(|i| apart.get_mut(i)), share(p.explosion))
                {
                    *slot = e;
                }
            }
            apart
        },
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
        let per = axis.map_or(1.0, |a| units_of(a).0);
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
            deep: g.is3_d && g.kind == ChartGroupKind::Area && !stacked,
            grouping,
        });
        for ((k, s), bubbles) in g.series.iter().enumerate().zip(bubble_radii(g)) {
            let labels = model
                .series
                .get(at + k)
                .map(|v| labels_of(g, s, v, &model.categories, color, per))
                .unwrap_or_default();
            looks.push(look_of(g, s, labels, bubbles, color));
        }
        at += g.series.len();
    }
    let category = axis_of(space, first, false);
    let edge = main_value.is_some_and(|a| a.cross_between.as_deref() == Some("midCat"))
        && source
            .iter()
            .all(|g| matches!(g.kind, ChartGroupKind::Line | ChartGroupKind::Area));
    let ruled = |mut view: Axis, axis: Option<&ChartAxis>| {
        let line = axis
            .and_then(|a| a.minor_gridlines_sp_pr.as_ref())
            .and_then(|p| p.line.as_ref());
        if let Some(DrawingFill::Solid { color: c }) = line.and_then(|l| l.fill.as_ref()) {
            view.minor_color = color(c);
        }
        view
    };
    LivePlot {
        days: days_of(space, first),
        edge,
        turn: first.first_slice_angle.unwrap_or(0.0).rem_euclid(360.0) / 360.0,
        hole: first.hole_size.unwrap_or(50.0).clamp(1.0, 90.0) / 100.0,
        groups,
        looks,
        category: ruled(axis_view(category, across_code(category, first)), category),
        value: ruled(
            axis_view(main_value, axis_code(main_value, first)),
            main_value,
        ),
        second,
    }
}

/// Lowest and highest value an axis has to reach.
fn extent(plot: &LivePlot, model: &ChartViewModel, secondary: bool, log: bool) -> (f64, f64) {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    // A logarithmic axis has no place for zero or less.
    let fits = |v: &&f64| !log || **v > 0.0;
    for g in plot.groups.iter().filter(|g| g.secondary == secondary) {
        let series = &model.series[g.series.clone()];
        if !g.stacked() {
            let all = series.iter().flat_map(|s| s.values.iter().flatten());
            for v in all.filter(fits) {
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
            (lo, hi) = (lo.min(if log { pos } else { neg }), hi.max(pos));
        }
    }
    if lo.is_finite() {
        (lo, hi)
    } else {
        (0.0, 1.0)
    }
}

/// `v` without the noise of its last digits, on a scale in steps of `unit`.
fn tidy(v: f64, unit: f64) -> f64 {
    if v != 0.0 && unit.abs() < 1e-9 {
        (v / unit * 1e6).round() / 1e6 * unit
    } else {
        super::chart_scale::clean(v)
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
            .map(|k| tidy(min + k as f64 * unit, unit))
            .collect(),
    }
}

/// A logarithmic scale: a tick at every power of `base` (fewer, once they are many).
fn log_scale(axis: &Axis, base: f64, (lo, hi): (f64, f64)) -> AxisScale {
    let power = |v: f64| v.ln() / base.ln();
    let positive = |v: Option<f64>| v.filter(|v| *v > 0.0);
    let (lo, hi) = (
        if lo > 0.0 { lo } else { 1.0 },
        if hi > 0.0 { hi } else { base },
    );
    // Office starts at 1 unless the values are smaller.
    let from = positive(axis.min).map_or_else(|| (power(lo) + 1e-9).floor().min(0.0), power);
    let to = positive(axis.max).map_or_else(|| (power(hi) - 1e-9).ceil(), power);
    let to = if to > from { to } else { from + 1.0 };
    let first = (from - 1e-9).ceil();
    let step = ((to - first) / 12.0).ceil().max(1.0);
    let count = ((to - first) / step + 1e-9).floor() as usize;
    AxisScale {
        min: base.powf(from),
        max: base.powf(to),
        major_unit: base,
        ticks: (0..=count)
            .map(|k| base.powf(first + k as f64 * step))
            .map(|v| tidy(v, v))
            .collect(),
    }
}

/// The axis' scale from the data, with the bounds and unit the chart sets.
fn scale_of(axis: &Axis, (lo, hi): (f64, f64)) -> AxisScale {
    if let Some(base) = axis.log {
        return log_scale(axis, base, (lo, hi));
    }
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
    for _ in 0..if axis.log.is_some() { 0 } else { 8 } {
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

/// How far along its axis `v` lies: 0 at the axis' start, 1 at its end.
fn part_of(v: f64, scale: &AxisScale, axis: &Axis) -> f64 {
    let part = if axis.log.is_some() {
        let from = scale.min.ln();
        (v.max(scale.min).ln() - from) / (scale.max.ln() - from).max(1e-12)
    } else {
        (v - scale.min) / (scale.max - scale.min).max(1e-12)
    };
    if axis.reversed {
        1.0 - part
    } else {
        part
    }
}

/// Where the fainter gridlines of an axis fall.
fn minor_ticks(scale: &AxisScale, axis: &Axis) -> Vec<f64> {
    let Some(unit) = axis.minor else {
        return Vec::new();
    };
    if let Some(base) = axis.log {
        return scale
            .ticks
            .iter()
            .flat_map(|t| (2..base as usize).map(move |k| t * k as f64))
            .filter(|v| *v < scale.max)
            .collect();
    }
    let unit = if unit > 0.0 {
        unit
    } else {
        scale.major_unit / 5.0
    };
    if (scale.max - scale.min) / unit > 500.0 {
        return Vec::new();
    }
    ticks(scale.min, scale.max, unit)
        .ticks
        .into_iter()
        .filter(|v| !scale.ticks.iter().any(|t| (t - v).abs() < unit * 1e-6))
        .collect()
}

/// Where values and categories fall in the plot rectangle.
struct Place<'a> {
    plot: Rect,
    scale: &'a AxisScale,
    axis: &'a Axis,
    band: f64,
    count: usize,
    across: bool,
    reversed: bool,
    /// See [`LivePlot::edge`].
    edge: bool,
    /// The slot of each category on a date axis.
    slots: Option<&'a [Option<usize>]>,
}

impl Place<'_> {
    fn value(&self, v: f64) -> f64 {
        let part = part_of(v, self.scale, self.axis);
        if self.across {
            self.plot.x + part * self.plot.w
        } else {
            self.plot.y + self.plot.h - part * self.plot.h
        }
    }
    /// The middle of slot `i`.
    fn slot(&self, i: usize) -> f64 {
        let i = if self.reversed {
            self.count.saturating_sub(1 + i)
        } else {
            i
        } as f64
            + if self.edge { 0.0 } else { 0.5 };
        if self.across {
            self.plot.y + self.plot.h - self.band * i
        } else {
            self.plot.x + self.band * i
        }
    }
    /// The middle of category `i`; one without a date has none.
    fn category(&self, i: usize) -> Option<f64> {
        match self.slots {
            Some(slots) => Some(self.slot(slots.get(i).copied().flatten()?)),
            None => Some(self.slot(i)),
        }
    }
}

fn tick_text(v: f64, axis: &Axis, percent: bool) -> String {
    if percent {
        return format_axis_value(v, true);
    }
    let v = tidy(v / axis.per, v / axis.per);
    coded(v, axis.format.as_deref()).unwrap_or_else(|| format_axis_value(v, false))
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
    groups.small_sort_by_key(order);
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
        // Points on a date axis join in the order of their dates.
        let mut along: Vec<usize> = (0..count)
            .filter(|i| place.category(*i).is_some())
            .collect();
        if let Some(slots) = place.slots {
            along.small_sort_by_key(|i| slots[*i]);
        }
        let geometry = clustered_bar_geometry(
            place.band,
            if g.stacked() { 1 } else { series.len().max(1) },
            g.gap,
            g.overlap,
        );
        for k in 0..series.len() {
            let k = if g.deep { series.len() - 1 - k } else { k };
            let s = &series[k];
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
                        let (Some((from, to)), Some(middle)) = (*end, place.category(i)) else {
                            continue;
                        };
                        let (a, b) = (place.value(from), place.value(to));
                        let thick = geometry.single_bar_width;
                        let r = if place.across {
                            let y = middle + geometry.cluster_width / 2.0
                                - thick
                                - slot as f64 * geometry.step;
                            Rect {
                                x: a.min(b),
                                y,
                                w: (b - a).abs(),
                                h: thick,
                            }
                        } else {
                            let x =
                                middle - geometry.cluster_width / 2.0 + slot as f64 * geometry.step;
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
                        let back = (to < from) != place.axis.reversed;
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
                    let (ends, along) = (&ends, &along);
                    let edge = |top: bool| {
                        along.iter().filter_map(move |i| {
                            let (from, to) = ends[*i]?;
                            Some(format!(
                                "{},{}",
                                n(place.category(*i)?),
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
                        if let (Some(Some(label)), Some((from, to)), Some(x)) =
                            (look.labels.get(i), end, place.category(i))
                        {
                            let y = (place.value(*from) + place.value(*to)) / 2.0;
                            push_label(&mut labels, label, x, y, &centred, Some(&s.color));
                        }
                    }
                }
                _ => {
                    let points: Vec<Option<(f64, f64)>> = ends
                        .iter()
                        .enumerate()
                        .map(|(i, e)| Some((place.category(i)?, place.value((*e)?.1))))
                        .collect();
                    joined(
                        model,
                        look,
                        s,
                        (&points, &along),
                        &filter,
                        base,
                        out,
                        &mut labels,
                    );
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

/// Where a point is drawn, if it is.
type Spotted = Option<(f64, f64)>;

/// One series of a line or scatter chart: its line, its markers and its labels.
#[allow(clippy::too_many_arguments)]
fn joined(
    model: &ChartViewModel,
    look: &Look,
    s: &ChartSeriesView,
    (points, order): (&[Spotted], &[usize]),
    filter: &str,
    base: &TextAttrs,
    out: &mut Vec<String>,
    labels: &mut Vec<Spot>,
) {
    if let Some((width, dash)) = &look.line {
        let mut runs: Vec<Vec<(f64, f64)>> = vec![Vec::new()];
        for p in order.iter().map(|i| &points[*i]) {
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
        let marker = match look.point_markers.iter().find(|(at, _)| *at == i) {
            Some((_, own)) => own.as_ref(),
            None => look.marker.as_ref(),
        };
        if let Some(marker) = marker {
            out.push(marker.draw((x, y), color, filter));
        }
        let Some(Some(label)) = look.labels.get(i) else {
            continue;
        };
        let (_, h) = label_size(label, base);
        let off = marker.map_or(1.0, |m| m.r) + GAP;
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
    let mut out = vec![chart_area_rect(model, "plotArea", area)];
    let mut spots = Vec::new();
    let rings = if doughnut { model.series.len() } else { 1 };
    // Slices that stand out make the pie smaller, so they stay in its place. Only the outer ring's can.
    let apart = |si: usize, i: usize| {
        let look = plot.looks.get(si).filter(|_| si + 1 == rings);
        look.and_then(|l| l.apart.get(i)).copied().unwrap_or(0.0)
    };
    let furthest = (0..model.series[rings - 1].values.len())
        .map(|i| apart(rings - 1, i))
        .fold(0.0, f64::max);
    let (cx, cy, radius) = (
        area.x + area.w / 2.0,
        area.y + area.h / 2.0,
        half(area) / (1.0 + furthest),
    );
    let ring = if doughnut {
        radius * (1.0 - plot.hole) / rings as f64
    } else {
        radius
    };
    for (si, s) in model.series.iter().take(rings).enumerate() {
        let total = sum(s);
        // The first series is the innermost ring.
        let outer = radius - (rings - 1 - si) as f64 * ring;
        let inner = if doughnut { outer - ring } else { 0.0 };
        let filter = s
            .shadow_filter
            .as_ref()
            .map(|f| format!(" filter=\"{f}\""))
            .unwrap_or_default();
        let mut turn = plot.turn;
        for (i, v) in s.values.iter().enumerate() {
            let share = v.unwrap_or(0.0).max(0.0) / total.max(1e-12);
            if share <= 0.0 {
                continue;
            }
            let mid = (turn + share / 2.0) * std::f64::consts::TAU;
            let from = turn * std::f64::consts::TAU;
            let to = from + share * std::f64::consts::TAU;
            turn += share;
            let fill = s
                .point_colors
                .as_ref()
                .and_then(|c| c.get(i))
                .unwrap_or(&s.color);
            let out_by = radius * apart(si, i);
            let (cx, cy) = (cx + out_by * mid.sin(), cy - out_by * mid.cos());
            out.push(format!(
                "<path d=\"{}\" fill=\"{fill}\" stroke=\"#FFFFFF\" stroke-width=\"1\"{filter}/>",
                slice_path(cx, cy, outer, inner, from, to)
            ));
            let Some(Some(label)) = labels(si).get(i) else {
                continue;
            };
            let mut attrs = base.clone();
            attrs.anchor = Some("middle");
            let (w, h) = label_size(label, &base);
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
            let (lo, hi) = extent(plot, model, secondary, axis.log.is_some());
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
            .flat_map(|s| s.x_values.iter().flatten().flatten())
            .filter(|v| plot.category.log.is_none() || **v > 0.0);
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
    // A date axis with many slots names as many as stand side by side.
    let dates: Vec<&(usize, String)> = plot.days.as_ref().map_or_else(Vec::new, |days| {
        let most = if across {
            tall / (cs * LINE)
        } else {
            let widest = days.labels.iter().map(|(_, l)| text_width(l, cs));
            wide / (widest.fold(1.0, f64::max) + cs)
        };
        let every = match days.labels.len() {
            0..=MOST_TURNED => 1,
            n => (n as f64 / most.max(1.0)).ceil() as usize,
        };
        days.labels.iter().step_by(every).collect()
    });
    let cat_texts: Vec<String> = match &x_scale {
        Some(s) => texts(s, &plot.category, false),
        None => match &plot.days {
            Some(_) => dates.iter().map(|(_, l)| l.clone()).collect(),
            None => model.categories.clone(),
        },
    };
    let cats = match &plot.days {
        Some(days) => days.count,
        None => model.categories.len().max(1),
    };
    let rows = cat_texts.len().max(1);
    // Each axis' labels stand at the low end of the other axis, unless the chart says otherwise or that axis is reversed.
    let values_far = plot.value.far != plot.category.reversed;
    let names_far = plot.category.far != plot.value.reversed;

    // Space on each side: titles outside, labels next to the plot.
    let (mut left, mut right, mut top, mut bottom) = (GAP, GAP, GAP, GAP);
    let title_room = |size: f64| size * 1.2 + GAP;
    let (left_title, bottom_title) = if across {
        (&plot.category.title, &plot.value.title)
    } else {
        (&plot.value.title, &plot.category.title)
    };
    // The axis up the side stands on the right, and the one along the plot on top.
    let (side_far, along_far) = if across {
        (names_far, values_far)
    } else {
        (values_far, names_far)
    };
    let (near, beyond) = if side_far {
        (&mut right, &mut left)
    } else {
        (&mut left, &mut right)
    };
    if left_title.is_some() {
        *near += title_room(cs);
    }
    if bottom_title.is_some() {
        *(if along_far { &mut top } else { &mut bottom }) += title_room(cs);
    }
    if second.as_ref().is_some_and(|(a, _)| a.title.is_some()) {
        *beyond += title_room(cs);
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
        *near += w + GAP;
    }
    if let (Some((a, _)), Some(t)) = (&second, &second_texts) {
        if !a.hidden {
            *beyond += widest(t, vs) + GAP;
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
        let (mut first, mut last) = (texts.first(), texts.last());
        if (if across { &plot.value } else { &plot.category }).reversed {
            std::mem::swap(&mut first, &mut last);
        }
        left = left.max(half(first));
        right = right.max(half(last));
    }
    if plot.edge && !plot.category.hidden {
        // The last name is centred on the plot's edge.
        let last = cat_texts.last().map_or(0.0, |t| text_width(t, cs));
        right = right.max((last / 2.0).min(area.w * 0.1));
    }
    let mut width = (area.w - left - right).max(1.0);
    let mut upright = CategoryPlan {
        lines: Vec::new(),
        angle: 0.0,
        step: 1,
        height: 0.0,
    };
    let mut step = 1usize;
    if across {
        if !plot.value.hidden {
            *(if along_far { &mut top } else { &mut bottom }) += vs * 1.4;
        }
        let row = (area.h - top - bottom).max(1.0) / rows as f64;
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
        *(if along_far { &mut top } else { &mut bottom }) += cs * 1.4;
    } else if !plot.category.hidden {
        let fit_in = |width: f64| {
            category_plan(
                &cat_texts,
                width / (rows - usize::from(plot.edge && rows > 1)) as f64,
                area.h * CATEGORY_SHARE,
                cs,
                plot.category.ask,
                &mut |t| words_width(t, cs, None),
            )
        };
        upright = fit_in(width);
        // Turned labels reach left of the first category: the plot makes room for them.
        let reach = |p: &CategoryPlan, width: f64| {
            let edge = plot.edge && rows > 1;
            let band = width / (rows - usize::from(edge)) as f64;
            let half = if edge { 0.0 } else { 0.5 };
            p.lines
                .iter()
                .enumerate()
                .step_by(p.step)
                .map(|(i, l)| {
                    words_width(&l[0], cs, None) * p.angle.to_radians().cos()
                        - (i as f64 + half) * band
                })
                .fold(0.0, f64::max)
        };
        if upright.angle < 0.0 && !along_far {
            let more = (reach(&upright, width) - left - 4.0).clamp(0.0, area.w * 0.2);
            if more > 0.0 {
                left += more;
                width = (width - more).max(1.0);
                upright = fit_in(width);
            }
        }
        step = upright.step;
        *(if along_far { &mut top } else { &mut bottom }) += if upright.angle == 0.0 {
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
    let edge = plot.edge && cats > 1 && !scatter;
    let place = |axis, scale| Place {
        plot: frame,
        scale,
        axis,
        band: (if across { frame.h } else { frame.w }) / (cats - usize::from(edge)) as f64,
        count: cats,
        across,
        reversed: plot.category.reversed && !scatter,
        edge,
        slots: plot.days.as_ref().map(|d| d.slots.as_slice()),
    };
    let main_place = place(&plot.value, &main);
    let second_place = second.as_ref().map(|(a, s)| place(a, s));

    let mut out = vec![chart_area_rect(model, "plotArea", frame)];
    let grid = chart_stroke(model, "gridlineMajor");
    let axis_line = chart_stroke(model, "categoryAxis");
    // A gridline through `p` of the axis that runs along the plot, or up its side.
    let rule = |along: bool, p: f64, ink: &(String, f64)| {
        if along {
            line(p, frame.y, p, frame.y + frame.h, &ink.0, ink.1)
        } else {
            line(frame.x, p, frame.x + frame.w, p, &ink.0, ink.1)
        }
    };
    let faint = |a: &Axis| {
        let own = a.minor_color.clone();
        (own.unwrap_or_else(|| MINOR_COLOR.to_owned()), grid.1)
    };
    let ink = faint(&plot.value);
    let minor = minor_ticks(&main, &plot.value);
    out.extend(
        minor
            .iter()
            .map(|t| rule(across, main_place.value(*t), &ink)),
    );
    if plot.category.gridlines && !scatter {
        // Between the categories, not through them.
        let lines = cats + usize::from(!edge);
        let every = lines.div_ceil(MAX_LABELS);
        for i in (0..lines).step_by(every) {
            let from = if across { frame.y + frame.h } else { frame.x };
            let along = main_place.band * i as f64;
            out.push(rule(
                !across,
                if across { from - along } else { from + along },
                &grid,
            ));
        }
    }
    for (t, label) in main.ticks.iter().zip(&main_texts) {
        let p = main_place.value(*t);
        if plot.value.gridlines {
            out.push(rule(across, p, &grid));
        }
        if plot.value.hidden {
            continue;
        }
        let mut a = value_attrs.clone();
        if across {
            a.anchor = Some("middle");
            let y = if values_far {
                frame.y - GAP
            } else {
                frame.y + frame.h + vs + 2.0
            };
            out.push(text(p, y, label, &a));
        } else {
            let (x, anchor) = if values_far {
                (frame.x + frame.w + GAP, "start")
            } else {
                (frame.x - GAP, "end")
            };
            a.anchor = Some(anchor);
            out.push(text(x, p + vs * 0.3, label, &a));
        }
    }
    if let Some(xs) = &x_scale {
        let x = |v: f64| frame.x + part_of(v, xs, &plot.category) * frame.w;
        let mut upright =
            |x: f64, s: &(String, f64)| out.push(line(x, frame.y, x, frame.y + frame.h, &s.0, s.1));
        for t in minor_ticks(xs, &plot.category) {
            upright(x(t), &faint(&plot.category));
        }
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
            let mut attrs = value_attrs.clone();
            let mut x = frame.x + frame.w + GAP;
            if values_far {
                attrs.anchor = Some("end");
                x = frame.x - GAP;
            }
            for (v, label) in s.ticks.iter().zip(t) {
                out.push(text(x, place.value(*v) + vs * 0.3, label, &attrs));
            }
        }
    }
    let cut = [&plot.value, &plot.category]
        .into_iter()
        .chain(second.as_ref().map(|(a, _)| *a))
        .any(|a| a.min.is_some() || a.max.is_some() || a.log.is_some());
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
                        let part = part_of(x, xs, &plot.category);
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
                    let order: Vec<usize> = (0..points.len()).collect();
                    joined(
                        model,
                        look,
                        s,
                        (&points, &order),
                        "",
                        &base,
                        &mut drawn,
                        &mut labels,
                    );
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
        let slot = |i: usize| match &plot.days {
            Some(_) => main_place.slot(dates[i].0),
            None => main_place.slot(i),
        };
        for (i, label) in cat_texts.iter().enumerate().filter(|(i, _)| i % step == 0) {
            let mut a = category_attrs.clone();
            if across {
                let (x, anchor) = if names_far {
                    (frame.x + frame.w + GAP, "start")
                } else {
                    (frame.x - GAP, "end")
                };
                a.anchor = Some(anchor);
                let y = slot(i) + cs * 0.3;
                let Some(lines) = cat_lines.get(i) else {
                    continue;
                };
                let first = y - (lines.len() as f64 - 1.0) * cs * LINE / 2.0;
                for (k, l) in lines.iter().enumerate() {
                    let y = first + k as f64 * cs * LINE;
                    out.push(text(x, y, &fit(l, cat_w + 1.0, cs), &a));
                }
                continue;
            }
            let x = match &x_scale {
                Some(s) => frame.x + part_of(s.ticks[i], s, &plot.category) * frame.w,
                None => slot(i),
            };
            // Labels on top end where labels under the plot would start.
            let under = if !names_far {
                frame.y + frame.h
            } else if scatter {
                frame.y - cs * 1.4
            } else {
                frame.y - upright.height - cs * 0.4
            };
            match upright.lines.get(i) {
                Some(lines) if upright.angle != 0.0 => {
                    let turn = upright.angle;
                    // Turned text ends (or starts) at its tick, its middle on it. Above the plot it leaves the other way.
                    a.anchor = Some(if (turn < 0.0) != names_far {
                        "end"
                    } else {
                        "start"
                    });
                    let sin = turn.to_radians().sin();
                    let y = if names_far {
                        frame.y - cs * 0.4
                    } else {
                        under + cs * (1.0 - 0.7 * (sin.abs() - 0.708).max(0.0))
                    };
                    out.push(turned(x - cs * 0.424 * sin, y, turn, &lines[0], &a));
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
    let sides = [area.x + cs, area.x + area.w - cs * 0.4];
    if let Some(t) = left_title {
        out.push(turned(
            sides[usize::from(side_far)],
            middle.1,
            -90.0,
            &fit(t, frame.h.max(cs * 4.0), cs),
            &title,
        ));
    }
    if let Some(t) = bottom_title {
        out.push(text(
            middle.0,
            if along_far {
                area.y + cs
            } else {
                area.y + area.h - GAP
            },
            &fit(t, frame.w, cs),
            &title,
        ));
    }
    if let Some(t) = second.as_ref().and_then(|(a, _)| a.title.as_ref()) {
        out.push(turned(
            sides[usize::from(!side_far)],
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
