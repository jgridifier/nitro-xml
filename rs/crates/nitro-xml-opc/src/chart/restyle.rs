// SPDX-License-Identifier: MIT
//! Change a chart part in place: its type, title, legend, data labels, gridlines and axis titles (#1466, #1449).
//!
//! A chart that came with a file carries formatting this editor does not model (theme styles, extension lists, manual
//! layouts), so nothing is rebuilt from a model: each change rewrites only the elements it is about, in the order
//! CT_Chart wants them, and every other byte of the part stays as it was.

use crate::small_sort::SmallSort;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The chart types Change Chart Type offers, by the name the commands use.
pub const CHART_TYPES: &[&str] = &[
    "column",
    "column-stacked",
    "column-percent",
    "bar",
    "bar-stacked",
    "bar-percent",
    "line",
    "line-markers",
    "line-stacked",
    "area",
    "area-stacked",
    "area-percent",
    "pie",
    "doughnut",
    "scatter",
    "scatter-lines",
    "combo",
    "combo-secondary",
];

/// What Chart Design can change; a field that is `None` stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChartChange {
    /// One of [`CHART_TYPES`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// The chart title; empty text takes it off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// `none`, `right`, `top`, `left` or `bottom`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legend: Option<String>,
    /// `none`, `value` or `percent` (pie and doughnut).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<String>,
    /// The value axis' major gridlines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gridlines: Option<bool>,
    /// The horizontal (category) axis title; empty text takes it off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category_title: Option<String>,
    /// The vertical (value) axis title; empty text takes it off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_title: Option<String>,
}

impl ChartChange {
    /// From command arguments; an unknown value is refused with what is allowed.
    pub fn from_args(args: &Value) -> Result<Self, String> {
        let change: Self = serde_json::from_value(args.clone())
            .map_err(|e| format!("the chart change is not valid: {e}"))?;
        let one_of = |what: &str, v: &Option<String>, allowed: &[&str]| match v {
            Some(v) if !allowed.contains(&v.as_str()) => Err(format!(
                "unknown {what} `{v}`; one of {}",
                allowed.join(", ")
            )),
            _ => Ok(()),
        };
        one_of("chart type", &change.kind, CHART_TYPES)?;
        one_of(
            "legend position",
            &change.legend,
            &["none", "right", "top", "left", "bottom"],
        )?;
        one_of("data labels", &change.labels, &["none", "value", "percent"])?;
        for text in [&change.title, &change.category_title, &change.value_title]
            .into_iter()
            .flatten()
        {
            if text.chars().count() > 255 || text.chars().any(|c| c.is_control() && c != '\n') {
                return Err("a chart title holds at most 255 characters of text".into());
            }
        }
        Ok(change)
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// This change with `later` on top of it.
    pub fn then(&self, later: &Self) -> Self {
        let pick = |a: &Option<String>, b: &Option<String>| b.clone().or_else(|| a.clone());
        Self {
            kind: pick(&self.kind, &later.kind),
            title: pick(&self.title, &later.title),
            legend: pick(&self.legend, &later.legend),
            labels: pick(&self.labels, &later.labels),
            gridlines: later.gridlines.or(self.gridlines),
            category_title: pick(&self.category_title, &later.category_title),
            value_title: pick(&self.value_title, &later.value_title),
        }
    }
}

/// One element in the part's text: its local name and byte span, and the span between its tags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Span {
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub inner: (usize, usize),
}

pub(super) fn tag_end(xml: &str, from: usize) -> Option<usize> {
    let mut quote = None;
    for (i, b) in xml.as_bytes().iter().enumerate().skip(from) {
        match (quote, *b) {
            (Some(q), b) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') => quote = Some(*b),
            (None, b'>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// The elements directly between `from` and `to`, whatever their prefix.
pub(super) fn children(xml: &str, (from, to): (usize, usize)) -> Vec<Span> {
    let bytes = xml.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut open = (0usize, 0usize, String::new());
    let mut i = from;
    while let Some(lt) = xml.get(i..to).and_then(|s| s.find('<')).map(|p| i + p) {
        if xml[lt..].starts_with("<!--") {
            i = xml[lt..].find("-->").map_or(to, |p| lt + p + 3);
            continue;
        }
        if xml[lt..].starts_with("<![CDATA[") {
            i = xml[lt..].find("]]>").map_or(to, |p| lt + p + 3);
            continue;
        }
        let Some(gt) = tag_end(xml, lt) else { break };
        i = gt + 1;
        if matches!(bytes.get(lt + 1), Some(b'?' | b'!')) {
            continue;
        }
        if bytes.get(lt + 1) == Some(&b'/') {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                out.push(Span {
                    name: std::mem::take(&mut open.2),
                    start: open.0,
                    end: gt + 1,
                    inner: (open.1, lt),
                });
            }
            continue;
        }
        let empty = bytes[gt - 1] == b'/';
        if depth == 0 {
            let name: String = xml[lt + 1..gt]
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != '/')
                .collect();
            let local = name.rsplit(':').next().unwrap_or(&name).to_owned();
            if empty {
                out.push(Span {
                    name: local,
                    start: lt,
                    end: gt + 1,
                    inner: (gt + 1, gt + 1),
                });
            } else {
                open = (lt, gt + 1, local);
            }
        }
        if !empty {
            depth += 1;
        }
    }
    out
}

pub(super) fn attr_of<'a>(xml: &'a str, span: &Span, name: &str) -> Option<&'a str> {
    let end = tag_end(xml, span.start)?;
    let tag = &xml[span.start..end];
    let at = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    tag[at..].find('"').map(|n| &tag[at..at + n])
}

/// A chart part whose own elements have no prefix (openpyxl and other libraries write them so), with the `c:` Office
/// writes; everything here looks for that one. `None` when it needs none, or names more than one default namespace.
fn prefixed(xml: &str) -> Option<String> {
    const OWN: &str = " xmlns=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"";
    let root = xml.find("<chartSpace")?;
    if xml.matches(" xmlns=").count() != 1
        || !xml[root..tag_end(xml, root)?].contains(OWN)
        || xml.contains("<![CDATA[")
        || xml.contains("<!--")
    {
        return None;
    }
    let mut out = String::with_capacity(xml.len() * 5 / 4);
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        let name = rest[lt + 1..].strip_prefix('/').map_or(lt + 1, |_| lt + 2);
        let gt = tag_end(rest, lt)?;
        out.push_str(&rest[..name]);
        let end = rest[name..]
            .find(|c: char| c.is_whitespace() || matches!(c, '>' | '/'))
            .map_or(gt, |n| name + n);
        if !rest[name..end].contains(':') && !rest[name..].starts_with(['?', '!']) {
            out.push_str("c:");
        }
        out.push_str(&rest[name..=gt]);
        rest = &rest[gt + 1..];
    }
    out.push_str(rest);
    Some(out.replacen(OWN, &OWN.replace("xmlns=", "xmlns:c="), 1))
}

/// A chart part being edited. `path` lookups are done again after each change, so spans never go stale.
pub(super) struct Part {
    pub xml: String,
}

impl Part {
    pub(super) fn new(xml: &str) -> Result<Self, String> {
        let part = Self {
            xml: prefixed(xml).unwrap_or_else(|| xml.to_owned()),
        };
        let root = part.root()?;
        if !part.xml[root.start..].starts_with("<c:chartSpace") {
            return Err(
                "chart_not_editable: this chart part is written in a way the editor can't change"
                    .into(),
            );
        }
        part.chart()?;
        part.plot_area()?;
        Ok(part)
    }

    fn root(&self) -> Result<Span, String> {
        children(&self.xml, (0, self.xml.len()))
            .into_iter()
            .find(|s| s.name == "chartSpace")
            .ok_or_else(|| "chart_not_editable: not a chart part".into())
    }

    pub(super) fn child(&self, of: &Span, name: &str) -> Option<Span> {
        children(&self.xml, of.inner)
            .into_iter()
            .find(|s| s.name == name)
    }

    fn chart(&self) -> Result<Span, String> {
        self.child(&self.root()?, "chart")
            .ok_or_else(|| "chart_not_editable: the part has no chart".into())
    }

    fn plot_area(&self) -> Result<Span, String> {
        self.child(&self.chart()?, "plotArea")
            .ok_or_else(|| "chart_not_editable: the chart has no plot area".into())
    }

    pub(super) fn text(&self, span: &Span) -> &str {
        &self.xml[span.start..span.end]
    }

    fn replace(&mut self, span: &Span, with: &str) {
        self.xml.replace_range(span.start..span.end, with);
    }

    /// Put `new` (or nothing) where `parent`'s `name` child is, or where the schema wants it: before the first child
    /// whose name is not in `before`.
    fn put(&mut self, parent: &Span, name: &str, before: &[&str], new: &str) {
        if let Some(old) = self.child(parent, name) {
            self.replace(&old, new);
            return;
        }
        if new.is_empty() {
            return;
        }
        let at = children(&self.xml, parent.inner)
            .iter()
            .take_while(|s| before.contains(&s.name.as_str()))
            .last()
            .map_or(parent.inner.0, |s| s.end);
        self.xml.insert_str(at, new);
    }

    pub(super) fn plots(&self) -> Result<Vec<Span>, String> {
        Ok(children(&self.xml, self.plot_area()?.inner)
            .into_iter()
            .filter(|s| s.name.ends_with("Chart"))
            .collect())
    }

    pub(super) fn axes(&self) -> Result<Vec<Span>, String> {
        Ok(children(&self.xml, self.plot_area()?.inner)
            .into_iter()
            .filter(|s| s.name.ends_with("Ax"))
            .collect())
    }

    fn val_of(&self, parent: &Span, name: &str) -> Option<String> {
        self.child(parent, name)
            .and_then(|s| attr_of(&self.xml, &s, "val").map(str::to_owned))
    }

    /// The axes that name categories and values: `(category, value)`. Both are value axes on a scatter chart, where
    /// the one along the bottom counts as the category axis.
    fn main_axes(&self) -> Result<(Option<Span>, Option<Span>), String> {
        let axes = self.axes()?;
        if let Some(cat) = axes.iter().find(|a| a.name != "valAx") {
            let val = axes.iter().find(|a| a.name == "valAx").cloned();
            return Ok((Some(cat.clone()), val));
        }
        let across = |a: &&Span| matches!(self.val_of(a, "axPos").as_deref(), Some("b" | "t"));
        Ok((
            axes.iter().find(across).cloned(),
            axes.iter().find(|a| !across(a)).cloned(),
        ))
    }
}

pub(super) fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(super) fn unesc(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

const SOFT_TEXT: &str = "<a:solidFill><a:schemeClr val=\"tx1\"><a:lumMod val=\"65000\"/><a:lumOff val=\"35000\"/></a:schemeClr></a:solidFill>";

/// A `c:title` with `text`; what the old title's first paragraph and run looked like is kept.
fn title_xml(old: Option<&str>, text: &str, size: u32, rotate: bool) -> String {
    let piece = |name: &str| -> Option<String> {
        let xml = old?;
        let at = xml.find(&format!("<a:{name}"))?;
        let gt = tag_end(xml, at)?;
        if xml.as_bytes()[gt - 1] == b'/' {
            return Some(xml[at..=gt].to_owned());
        }
        let close = format!("</a:{name}>");
        xml[at..]
            .find(&close)
            .map(|n| xml[at..at + n + close.len()].to_owned())
    };
    let turn = if rotate {
        " rot=\"-5400000\" vert=\"horz\""
    } else {
        ""
    };
    let body = piece("bodyPr").unwrap_or_else(|| format!("<a:bodyPr{turn}/>"));
    let ppr = piece("pPr").unwrap_or_else(|| {
        format!("<a:pPr><a:defRPr sz=\"{size}\" b=\"0\">{SOFT_TEXT}</a:defRPr></a:pPr>")
    });
    let rpr = piece("rPr").unwrap_or_else(|| "<a:rPr lang=\"en-US\"/>".into());
    let paras: String = text
        .split('\n')
        .map(|line| format!("<a:p>{ppr}<a:r>{rpr}<a:t>{}</a:t></a:r></a:p>", esc(line)))
        .collect();
    format!(
        "<c:title><c:tx><c:rich>{body}<a:lstStyle/>{paras}</c:rich></c:tx><c:overlay val=\"0\"/></c:title>"
    )
}

fn title_text(xml: &str) -> String {
    // Paragraphs of a title are lines; runs of one paragraph join up.
    let mut lines = Vec::new();
    for para in xml.split("<a:p>").skip(1) {
        let mut line = String::new();
        for run in para.split("<a:t>").skip(1) {
            line.push_str(&unesc(run.split("</a:t>").next().unwrap_or_default()));
        }
        lines.push(line);
    }
    lines.join("\n")
}

fn set_title(part: &mut Part, text: &str) -> Result<(), String> {
    let chart = part.chart()?;
    let old = part
        .child(&chart, "title")
        .map(|s| part.text(&s).to_owned());
    let new = if text.is_empty() {
        String::new()
    } else {
        title_xml(old.as_deref(), text, 1400, false)
    };
    part.put(&chart, "title", &[], &new);
    let chart = part.chart()?;
    let deleted = format!(
        "<c:autoTitleDeleted val=\"{}\"/>",
        u8::from(text.is_empty())
    );
    part.put(&chart, "autoTitleDeleted", &["title"], &deleted);
    Ok(())
}

fn set_legend(part: &mut Part, side: &str) -> Result<(), String> {
    let chart = part.chart()?;
    let pos = match side {
        "none" => {
            part.put(&chart, "legend", &[], "");
            return Ok(());
        }
        "top" => "t",
        "left" => "l",
        "bottom" => "b",
        _ => "r",
    };
    let tag = format!("<c:legendPos val=\"{pos}\"/>");
    if let Some(legend) = part.child(&chart, "legend") {
        // A dragged legend keeps its own place; picking a side is asking for that side.
        part.put(&legend, "legendPos", &[], &tag);
        let chart = part.chart()?;
        if let Some(legend) = part.child(&chart, "legend") {
            part.put(&legend, "layout", &[], "");
        }
        return Ok(());
    }
    part.put(
        &chart,
        "legend",
        &[
            "title",
            "autoTitleDeleted",
            "pivotFmts",
            "view3D",
            "floor",
            "sideWall",
            "backWall",
            "plotArea",
        ],
        &format!("<c:legend>{tag}<c:overlay val=\"0\"/></c:legend>"),
    );
    Ok(())
}

const PLOT_HEAD: &[&str] = &[
    "barDir",
    "wireframe",
    "scatterStyle",
    "radarStyle",
    "ofPieType",
    "grouping",
    "varyColors",
    "ser",
];
const SER_HEAD: &[&str] = &[
    "idx",
    "order",
    "tx",
    "spPr",
    "invertIfNegative",
    "pictureOptions",
    "marker",
    "explosion",
    "dPt",
];

/// `above`: over the point, where a line's own label would otherwise lie on the line.
fn labels_xml(mode: &str, above: bool) -> String {
    let on = |b: bool| u8::from(b);
    let pos = if above { "<c:dLblPos val=\"t\"/>" } else { "" };
    format!(
        "<c:dLbls><c:spPr><a:noFill/><a:ln><a:noFill/></a:ln></c:spPr>{pos}<c:showLegendKey val=\"0\"/><c:showVal val=\"{}\"/><c:showCatName val=\"0\"/><c:showSerName val=\"0\"/><c:showPercent val=\"{}\"/><c:showBubbleSize val=\"0\"/></c:dLbls>",
        on(mode == "value"),
        on(mode == "percent"),
    )
}

fn set_labels(part: &mut Part, mode: &str) -> Result<(), String> {
    for n in 0..part.plots()?.len() {
        let plot = part.plots()?[n].clone();
        let round = matches!(
            plot.name.as_str(),
            "pieChart" | "doughnutChart" | "pie3DChart" | "ofPieChart"
        );
        let mode = if mode == "percent" && !round {
            "value"
        } else {
            mode
        };
        let new = if mode == "none" {
            String::new()
        } else {
            labels_xml(
                mode,
                matches!(plot.name.as_str(), "lineChart" | "scatterChart"),
            )
        };
        let series = |part: &Part| -> Result<Vec<Span>, String> {
            let plot = part.plots()?[n].clone();
            Ok(children(&part.xml, plot.inner)
                .into_iter()
                .filter(|s| s.name == "ser")
                .collect())
        };
        for k in 0..series(part)?.len() {
            let ser = series(part)?[k].clone();
            part.put(&ser, "dLbls", SER_HEAD, &new);
        }
        let plot = part.plots()?[n].clone();
        part.put(&plot, "dLbls", PLOT_HEAD, &new);
    }
    Ok(())
}

const AXIS_HEAD: &[&str] = &["axId", "scaling", "delete", "axPos"];
const GRIDLINES: &str = "<c:majorGridlines><c:spPr><a:ln w=\"9525\" cap=\"flat\"><a:solidFill><a:schemeClr val=\"tx1\"><a:lumMod val=\"15000\"/><a:lumOff val=\"85000\"/></a:schemeClr></a:solidFill><a:round/></a:ln></c:spPr></c:majorGridlines>";

fn set_gridlines(part: &mut Part, on: bool) -> Result<(), String> {
    let (_, Some(axis)) = part.main_axes()? else {
        return Ok(());
    };
    if on && part.child(&axis, "majorGridlines").is_some() {
        return Ok(());
    }
    part.put(
        &axis,
        "majorGridlines",
        AXIS_HEAD,
        if on { GRIDLINES } else { "" },
    );
    Ok(())
}

fn set_axis_title(part: &mut Part, category: bool, text: &str) -> Result<(), String> {
    let (cat, val) = part.main_axes()?;
    let Some(axis) = (if category { cat } else { val }) else {
        return Err("chart_no_axes: this chart type has no axes to name".into());
    };
    let upright = matches!(part.val_of(&axis, "axPos").as_deref(), Some("l" | "r"));
    let old = part.child(&axis, "title").map(|s| part.text(&s).to_owned());
    let new = if text.is_empty() {
        String::new()
    } else {
        title_xml(old.as_deref(), text, 1000, upright)
    };
    let head = [AXIS_HEAD, &["majorGridlines", "minorGridlines"]].concat();
    part.put(&axis, "title", &head, &new);
    Ok(())
}

const AX_CAT: &str = "500000001";
const AX_VAL: &str = "500000002";
const AX_CAT2: &str = "500000003";
const AX_VAL2: &str = "500000004";

fn axis(kind: &str, id: &str, cross: &str, pos: &str, extra: &str, tail: &str) -> String {
    format!(
        "<c:{kind}><c:axId val=\"{id}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{pos}\"/>{extra}<c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"none\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"{cross}\"/>{tail}</c:{kind}>"
    )
}

/// The fill of a series as it was: the shape's own fill, or its line's when it was drawn as a line.
fn series_fill(ser: &str, n: usize) -> String {
    let fallback = || {
        format!(
            "<a:solidFill><a:schemeClr val=\"accent{}\"/></a:solidFill>",
            n % 6 + 1
        )
    };
    let kids = children(ser, (0, ser.len()));
    let Some(pr) = kids.first().and_then(|s| {
        children(ser, s.inner)
            .into_iter()
            .find(|s| s.name == "spPr")
    }) else {
        return fallback();
    };
    let inside = children(ser, pr.inner);
    let solid = |list: &[Span]| {
        list.iter()
            .find(|s| s.name == "solidFill")
            .map(|s| ser[s.start..s.end].to_owned())
    };
    solid(&inside)
        .or_else(|| {
            let ln = inside.iter().find(|s| s.name == "ln")?;
            solid(&children(ser, ln.inner))
        })
        .or_else(|| {
            // A scatter series with no line keeps its colour in the marker.
            let marker = children(ser, kids.first()?.inner)
                .into_iter()
                .find(|s| s.name == "marker")?;
            let pr = children(ser, marker.inner)
                .into_iter()
                .find(|s| s.name == "spPr")?;
            solid(&children(ser, pr.inner))
        })
        .unwrap_or_else(fallback)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Draw {
    Bar,
    Line,
    LineMarkers,
    Area,
    Round,
    Dots,
    DotsLines,
}

/// Data labels for another kind of plot. Each kind allows its own places (`t` on a column makes Office call the file
/// damaged), so the old place goes, and a line's labels sit above it.
fn labels_as(labels: &str, draw: Draw) -> String {
    let mut out = String::new();
    let mut rest = labels;
    while let Some(at) = rest.find("<c:dLblPos") {
        out.push_str(&rest[..at]);
        rest = tag_end(rest, at).map_or("", |gt| &rest[gt + 1..]);
    }
    out.push_str(rest);
    if matches!(
        draw,
        Draw::Line | Draw::LineMarkers | Draw::Dots | Draw::DotsLines
    ) {
        out = out.replace("<c:showLegendKey", "<c:dLblPos val=\"t\"/><c:showLegendKey");
    }
    out
}

/// `ser` written again for another kind of plot: its name, data, labels and colour stay.
fn series_as(ser: &str, n: usize, draw: Draw) -> String {
    let outer = children(ser, (0, ser.len()));
    let Some(outer) = outer.first() else {
        return String::new();
    };
    let kids = children(ser, outer.inner);
    let take = |names: &[&str]| -> String {
        kids.iter()
            .filter(|s| names.contains(&s.name.as_str()))
            .map(|s| &ser[s.start..s.end])
            .collect()
    };
    let inner = |names: &[&str]| -> Option<String> {
        kids.iter()
            .find(|s| names.contains(&s.name.as_str()))
            .map(|s| ser[s.inner.0..s.inner.1].to_owned())
    };
    let fill = series_fill(ser, n);
    let look = match draw {
        Draw::Bar => format!("<c:spPr>{fill}</c:spPr><c:invertIfNegative val=\"0\"/>"),
        Draw::Area => format!("<c:spPr>{fill}</c:spPr>"),
        Draw::Line => format!(
            "<c:spPr><a:ln w=\"28575\" cap=\"rnd\">{fill}<a:round/></a:ln></c:spPr><c:marker><c:symbol val=\"none\"/></c:marker>"
        ),
        Draw::LineMarkers | Draw::DotsLines => format!(
            "<c:spPr><a:ln w=\"28575\" cap=\"rnd\">{fill}<a:round/></a:ln></c:spPr><c:marker><c:symbol val=\"circle\"/><c:size val=\"5\"/><c:spPr>{fill}</c:spPr></c:marker>"
        ),
        Draw::Dots => format!(
            "<c:spPr><a:ln w=\"25400\" cap=\"rnd\"><a:noFill/></a:ln></c:spPr><c:marker><c:symbol val=\"circle\"/><c:size val=\"5\"/><c:spPr>{fill}</c:spPr></c:marker>"
        ),
        // Slices take the theme's colours one by one (`varyColors`).
        Draw::Round => String::new(),
    };
    let dots = matches!(draw, Draw::Dots | Draw::DotsLines);
    let trend = if matches!(draw, Draw::Round) {
        String::new()
    } else {
        take(&["trendline", "errBars"])
    };
    let wrap = |tag: &str, body: Option<String>| {
        body.map(|b| format!("<c:{tag}>{b}</c:{tag}>"))
            .unwrap_or_default()
    };
    let (x, y) = (inner(&["cat", "xVal"]), inner(&["val", "yVal"]));
    let data = if dots {
        wrap("xVal", x) + &wrap("yVal", y)
    } else {
        wrap("cat", x) + &wrap("val", y)
    };
    let tail = if matches!(
        draw,
        Draw::Line | Draw::LineMarkers | Draw::Dots | Draw::DotsLines
    ) {
        "<c:smooth val=\"0\"/>"
    } else {
        ""
    };
    format!(
        "<c:ser>{}{look}{}{trend}{data}{tail}</c:ser>",
        take(&["idx", "order", "tx"]),
        labels_as(&take(&["dLbls"]), draw),
    )
}

fn plot_xml(kind: &str, draw: Draw, sers: &[String], from: usize, axes: &str) -> String {
    let body: String = sers
        .iter()
        .enumerate()
        .map(|(i, s)| series_as(s, from + i, draw))
        .collect();
    let stacked = kind.ends_with("-stacked");
    let percent = kind.ends_with("-percent");
    let grouping = |plain: &str| {
        format!(
            "<c:grouping val=\"{}\"/>",
            if stacked {
                "stacked"
            } else if percent {
                "percentStacked"
            } else {
                plain
            }
        )
    };
    match draw {
        Draw::Bar => format!(
            "<c:barChart><c:barDir val=\"{}\"/>{}<c:varyColors val=\"0\"/>{body}{}{axes}</c:barChart>",
            if kind.starts_with("bar") { "bar" } else { "col" },
            grouping("clustered"),
            if stacked || percent {
                "<c:gapWidth val=\"150\"/><c:overlap val=\"100\"/>"
            } else {
                "<c:gapWidth val=\"219\"/><c:overlap val=\"-27\"/>"
            }
        ),
        Draw::Line | Draw::LineMarkers => format!(
            "<c:lineChart>{}<c:varyColors val=\"0\"/>{body}<c:marker val=\"1\"/>{axes}</c:lineChart>",
            grouping("standard")
        ),
        Draw::Area => format!(
            "<c:areaChart>{}<c:varyColors val=\"0\"/>{body}{axes}</c:areaChart>",
            grouping("standard")
        ),
        Draw::Round if kind == "doughnut" => format!(
            "<c:doughnutChart><c:varyColors val=\"1\"/>{body}<c:firstSliceAng val=\"0\"/><c:holeSize val=\"75\"/></c:doughnutChart>"
        ),
        Draw::Round => format!(
            "<c:pieChart><c:varyColors val=\"1\"/>{body}<c:firstSliceAng val=\"0\"/></c:pieChart>"
        ),
        Draw::Dots | Draw::DotsLines => format!(
            "<c:scatterChart><c:scatterStyle val=\"lineMarker\"/><c:varyColors val=\"0\"/>{body}{axes}</c:scatterChart>"
        ),
    }
}

fn set_kind(part: &mut Part, kind: &str) -> Result<(), String> {
    if kind_of(part)?.as_deref() == Some(kind) {
        return Ok(());
    }
    let plots = part.plots()?;
    let (Some(first), Some(last)) = (plots.first(), plots.last()) else {
        return Err("chart_not_editable: the chart has no plot to change".into());
    };
    let mut sers: Vec<(usize, String)> = Vec::new();
    for plot in &plots {
        for ser in children(&part.xml, plot.inner)
            .into_iter()
            .filter(|s| s.name == "ser")
        {
            let order = part
                .val_of(&ser, "order")
                .and_then(|v| v.parse().ok())
                .unwrap_or(sers.len());
            sers.push((order, part.text(&ser).to_owned()));
        }
    }
    sers.small_sort_by_key(|(order, _)| *order);
    let sers: Vec<String> = sers.into_iter().map(|(_, s)| s).collect();
    if sers.is_empty() {
        return Err("chart_not_editable: the chart has no series".into());
    }
    let draw = match kind {
        "line" | "line-stacked" => Draw::Line,
        "line-markers" => Draw::LineMarkers,
        "area" | "area-stacked" | "area-percent" => Draw::Area,
        "pie" | "doughnut" => Draw::Round,
        "scatter" => Draw::Dots,
        "scatter-lines" => Draw::DotsLines,
        _ => Draw::Bar,
    };
    let ids = |a: &str, b: &str| format!("<c:axId val=\"{a}\"/><c:axId val=\"{b}\"/>");
    let combo = kind.starts_with("combo");
    let second = kind == "combo-secondary";
    let new_plots = if combo && sers.len() > 1 {
        let (bars, line) = sers.split_at(sers.len() - 1);
        plot_xml(kind, Draw::Bar, bars, 0, &ids(AX_CAT, AX_VAL))
            + &plot_xml(
                "line",
                Draw::LineMarkers,
                line,
                bars.len(),
                &if second {
                    ids(AX_CAT2, AX_VAL2)
                } else {
                    ids(AX_CAT, AX_VAL)
                },
            )
    } else {
        plot_xml(kind, draw, &sers, 0, &ids(AX_CAT, AX_VAL))
    };

    // The axes keep their look (number format, fonts, titles, scale) while there still are such axes.
    let sideways = kind.starts_with("bar");
    let (cat_pos, val_pos) = if sideways { ("l", "b") } else { ("b", "l") };
    let dots = matches!(draw, Draw::Dots | Draw::DotsLines);
    let new_axes = if draw == Draw::Round {
        String::new()
    } else {
        let (cat, val) = part.main_axes()?;
        let between = if draw == Draw::Area {
            "midCat"
        } else {
            "between"
        };
        let keep = |span: Option<Span>, id: &str, cross: &str, pos: &str, value: bool| {
            let span = span.filter(|s| value || dots == (s.name == "valAx"))?;
            let mut sub = Part {
                xml: part.text(&span).to_owned(),
            };
            let own = |sub: &Part| children(&sub.xml, (0, sub.xml.len())).into_iter().next();
            for (name, tag) in [
                ("axId", format!("<c:axId val=\"{id}\"/>")),
                ("axPos", format!("<c:axPos val=\"{pos}\"/>")),
                ("crossAx", format!("<c:crossAx val=\"{cross}\"/>")),
            ] {
                let axis = own(&sub)?;
                sub.child(&axis, name)?;
                sub.put(&axis, name, &[], &tag);
            }
            if value {
                let axis = own(&sub)?;
                if sub.child(&axis, "crossBetween").is_some() {
                    let tag = format!(
                        "<c:crossBetween val=\"{}\"/>",
                        if dots { "midCat" } else { between }
                    );
                    sub.put(&axis, "crossBetween", &[], &tag);
                }
            }
            Some(sub.xml)
        };
        let category = keep(cat, AX_CAT, AX_VAL, cat_pos, false).unwrap_or_else(|| {
            if dots {
                axis(
                    "valAx",
                    AX_CAT,
                    AX_VAL,
                    cat_pos,
                    "",
                    "<c:crosses val=\"autoZero\"/><c:crossBetween val=\"midCat\"/>",
                )
            } else {
                axis("catAx", AX_CAT, AX_VAL, cat_pos, "", "<c:crosses val=\"autoZero\"/><c:auto val=\"1\"/><c:lblAlgn val=\"ctr\"/><c:lblOffset val=\"100\"/><c:noMultiLvlLbl val=\"0\"/>")
            }
        });
        let value = keep(val, AX_VAL, AX_CAT, val_pos, true).unwrap_or_else(|| {
            axis(
                "valAx",
                AX_VAL,
                AX_CAT,
                val_pos,
                GRIDLINES,
                &format!(
                    "<c:crosses val=\"autoZero\"/><c:crossBetween val=\"{}\"/>",
                    if dots { "midCat" } else { between }
                ),
            )
        });
        let extra = if second && sers.len() > 1 {
            axis(
                "valAx",
                AX_VAL2,
                AX_CAT2,
                "r",
                "",
                "<c:crosses val=\"max\"/><c:crossBetween val=\"between\"/>",
            ) + &axis("catAx", AX_CAT2, AX_VAL2, "b", "", "<c:crosses val=\"autoZero\"/><c:auto val=\"1\"/><c:lblAlgn val=\"ctr\"/><c:lblOffset val=\"100\"/><c:noMultiLvlLbl val=\"0\"/>")
                .replace("<c:delete val=\"0\"/>", "<c:delete val=\"1\"/>")
        } else {
            String::new()
        };
        category + &value + &extra
    };
    let end = part
        .axes()?
        .last()
        .map_or(last.end, |a| a.end.max(last.end));
    let start = first.start;
    part.xml
        .replace_range(start..end, &format!("{new_plots}{new_axes}"));
    // A flat chart has no 3-D box.
    for name in ["view3D", "floor", "sideWall", "backWall"] {
        let chart = part.chart()?;
        part.put(&chart, name, &[], "");
    }
    Ok(())
}

/// The type of the chart as Change Chart Type names it; `None` for one it doesn't offer.
fn kind_of(part: &Part) -> Result<Option<String>, String> {
    let plots = part.plots()?;
    let Some(first) = plots.first() else {
        return Ok(None);
    };
    let grouping = part.val_of(first, "grouping");
    let tail = match grouping.as_deref() {
        Some("stacked") => "-stacked",
        Some("percentStacked") => "-percent",
        _ => "",
    };
    if let [a, b] = plots.as_slice() {
        if a.name == "barChart" && b.name == "lineChart" {
            let own = |p: &Span| part.val_of(p, "axId");
            return Ok(Some(
                if own(a) == own(b) {
                    "combo"
                } else {
                    "combo-secondary"
                }
                .into(),
            ));
        }
    }
    if plots.len() != 1 {
        return Ok(None);
    }
    // Whether the first series draws points or a line.
    let ser = children(&part.xml, first.inner)
        .into_iter()
        .find(|s| s.name == "ser");
    let marked = ser.as_ref().is_some_and(|s| {
        part.child(s, "marker")
            .is_none_or(|m| part.val_of(&m, "symbol").as_deref() != Some("none"))
    });
    let lined = ser.as_ref().is_some_and(|s| {
        part.child(s, "spPr")
            .and_then(|p| part.child(&p, "ln"))
            .is_none_or(|l| part.child(&l, "noFill").is_none())
    });
    Ok(match first.name.as_str() {
        "barChart" => {
            let base = if part.val_of(first, "barDir").as_deref() == Some("bar") {
                "bar"
            } else {
                "column"
            };
            Some(format!("{base}{tail}"))
        }
        "lineChart" => match tail {
            "" if marked => Some("line-markers".into()),
            "" => Some("line".into()),
            "-stacked" => Some("line-stacked".into()),
            _ => None,
        },
        "areaChart" => Some(format!("area{tail}")),
        "pieChart" => Some("pie".into()),
        "doughnutChart" => Some("doughnut".into()),
        "scatterChart" if lined => Some("scatter-lines".into()),
        "scatterChart" => Some("scatter".into()),
        _ => None,
    })
}

/// The part with `change` made to it.
pub fn change_chart(xml: &str, change: &ChartChange) -> Result<String, String> {
    let mut part = Part::new(xml)?;
    if let Some(kind) = &change.kind {
        set_kind(&mut part, kind)?;
    }
    if let Some(title) = &change.title {
        set_title(&mut part, title)?;
    }
    if let Some(side) = &change.legend {
        set_legend(&mut part, side)?;
    }
    if let Some(mode) = &change.labels {
        set_labels(&mut part, mode)?;
    }
    if let Some(on) = change.gridlines {
        set_gridlines(&mut part, on)?;
    }
    for (category, text) in [(true, &change.category_title), (false, &change.value_title)] {
        if let Some(text) = text {
            // A pie has no axes: a title kept from before it was one waits until it has them again.
            if text.is_empty() || part.axes()?.is_empty() {
                if !part.axes()?.is_empty() {
                    set_axis_title(&mut part, category, text)?;
                }
                continue;
            }
            set_axis_title(&mut part, category, text)?;
        }
    }
    Ok(part.xml)
}

/// What Chart Design shows for a chart: its type, title, legend side, labels, gridlines and axis titles.
pub fn describe_chart(xml: &str) -> Result<Value, String> {
    let part = Part::new(xml)?;
    let chart = part.chart()?;
    let title = part
        .child(&chart, "title")
        .map(|s| title_text(part.text(&s)));
    let legend = part.child(&chart, "legend").map_or("none", |l| {
        match part.val_of(&l, "legendPos").as_deref() {
            Some("t") => "top",
            Some("l") => "left",
            Some("b") => "bottom",
            _ => "right",
        }
    });
    let plots = part.plots()?;
    let labels = plots
        .iter()
        .flat_map(|p| {
            let sers = children(&part.xml, p.inner)
                .into_iter()
                .filter(|s| s.name == "ser");
            std::iter::once(p.clone()).chain(sers).collect::<Vec<_>>()
        })
        .filter_map(|s| part.child(&s, "dLbls"))
        .find_map(|d| {
            if part.val_of(&d, "showPercent").as_deref() == Some("1") {
                Some("percent")
            } else if part.val_of(&d, "showVal").as_deref() == Some("1") {
                Some("value")
            } else {
                None
            }
        })
        .unwrap_or("none");
    let (cat, val) = part.main_axes()?;
    let name = |axis: &Option<Span>| {
        axis.as_ref()
            .and_then(|a| part.child(a, "title"))
            .map(|t| title_text(part.text(&t)))
    };
    Ok(json!({
        "kind": kind_of(&part)?,
        "title": title,
        "legend": legend,
        "labels": labels,
        "gridlines": val.as_ref().is_some_and(|a| part.child(a, "majorGridlines").is_some()),
        "axes": !part.axes()?.is_empty(),
        "categoryTitle": name(&cat),
        "valueTitle": name(&val),
    }))
}

#[cfg(test)]
#[path = "restyle_tests.rs"]
mod tests;

#[cfg(test)]
pub(super) use tests::file_chart;
