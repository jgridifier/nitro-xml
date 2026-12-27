// SPDX-License-Identifier: MIT
use super::*;
use crate::chart::{render_chart_space_svg, ChartSvgOptions, RenderChartSpaceOptions};
use nitro_xml_opc::chart::parse_chart_space_xml;

const NS: &str = "xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"";

fn ser(i: usize, name: &str, values: &[f64], extra: &str) -> String {
    let pts = |list: Vec<String>| -> String {
        list.iter()
            .enumerate()
            .map(|(k, v)| format!("<c:pt idx=\"{k}\"><c:v>{v}</c:v></c:pt>"))
            .collect()
    };
    let n = values.len();
    format!(
        "<c:ser><c:idx val=\"{i}\"/><c:order val=\"{i}\"/><c:tx><c:v>{name}</c:v></c:tx>{extra}<c:cat><c:strLit><c:ptCount val=\"{n}\"/>{}</c:strLit></c:cat><c:val><c:numLit><c:formatCode>General</c:formatCode><c:ptCount val=\"{n}\"/>{}</c:numLit></c:val></c:ser>",
        pts((0..n).map(|k| format!("Q{}", k + 1)).collect()),
        pts(values.iter().map(f64::to_string).collect()),
    )
}

fn axis(kind: &str, id: u32, cross: u32, pos: &str, extra: &str) -> String {
    format!("<c:{kind}><c:axId val=\"{id}\"/><c:scaling><c:orientation val=\"minMax\"/>{extra}<c:crossAx val=\"{cross}\"/></c:{kind}>")
        .replace("AXPOS", &format!("<c:axPos val=\"{pos}\"/>"))
}

const SHOWN: &str = "</c:scaling><c:delete val=\"0\"/>AXPOS";

fn space(plot: &str, axes: &str) -> ChartSpace {
    let xml = format!("<c:chartSpace {NS}><c:chart><c:autoTitleDeleted val=\"1\"/><c:plotArea><c:layout/>{plot}{axes}</c:plotArea></c:chart></c:chartSpace>");
    let parsed = parse_chart_space_xml(&xml);
    assert!(parsed.issues.is_empty(), "{:?}", parsed.issues);
    parsed.chart_space
}

fn draw(space: &ChartSpace, live_plots: bool) -> String {
    render_chart_space_svg(
        space,
        &RenderChartSpaceOptions {
            width: 480,
            height: 320,
            svg: ChartSvgOptions {
                live_plots,
                ..Default::default()
            },
        },
    )
}

fn has_text(svg: &str, text: &str) -> bool {
    svg.contains(&format!(">{text}</text>"))
}

fn columns(extra: &str) -> String {
    format!(
        "<c:barChart><c:barDir val=\"col\"/><c:grouping val=\"clustered\"/><c:varyColors val=\"0\"/>{}<c:axId val=\"1\"/><c:axId val=\"2\"/></c:barChart>",
        ser(0, "Revenue", &[100.0, 200.0, 300.0], extra)
    )
}

#[test]
fn a_combo_chart_draws_both_groups_and_the_second_axis() {
    // Catches: the line of a columns-and-line chart, its legend entry and its own axis left out.
    let line = format!(
        "<c:lineChart><c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>{}<c:marker val=\"1\"/><c:axId val=\"3\"/><c:axId val=\"4\"/></c:lineChart>",
        ser(1, "Margin", &[0.1, 0.2, 0.4], "")
    );
    let axes = [
        axis("catAx", 1, 2, "b", SHOWN),
        axis("valAx", 2, 1, "l", &format!("{SHOWN}<c:majorGridlines/>")),
        axis(
            "valAx",
            4,
            3,
            "r",
            &format!("{SHOWN}<c:numFmt formatCode=\"0%\" sourceLinked=\"0\"/>"),
        ),
        axis("catAx", 3, 4, "b", "</c:scaling><c:delete val=\"1\"/>AXPOS"),
    ]
    .concat();
    let space = space(&(columns("") + &line), &axes);
    let svg = draw(&space, true);
    assert_eq!(svg.matches("data-chart-series=\"0\"").count(), 3);
    assert_eq!(svg.matches("<path d=\"M").count(), 1, "{svg}");
    assert_eq!(svg.matches("<circle").count(), 3, "{svg}");
    assert!(has_text(&svg, "40%") && has_text(&svg, "300"), "{svg}");
    // The reference painter is compared with upstream drawing by drawing: it stays as it is.
    let old = draw(&space, false);
    assert!(!old.contains("<path d=\"M") && !has_text(&old, "40%"));
}

#[test]
fn labels_bounds_gridlines_and_titles_are_drawn_as_the_chart_says() {
    // Catches: data labels missing or in the wrong format, an axis that ignores its minimum and maximum, gridlines that
    // stay when turned off, a missing axis title, or bars drawn past the plot when the axis cuts them.
    let labels = "<c:invertIfNegative val=\"0\"/><c:dLbls><c:numFmt formatCode=\"&quot;$&quot;#,##0&quot;m&quot;\" sourceLinked=\"0\"/><c:showLegendKey val=\"0\"/><c:showVal val=\"1\"/><c:showCatName val=\"0\"/><c:showSerName val=\"0\"/><c:showPercent val=\"0\"/><c:showBubbleSize val=\"0\"/></c:dLbls>";
    let title = "<c:title><c:tx><c:rich><a:bodyPr/><a:p><a:r><a:t>USD</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title>";
    let axes = [
        axis("catAx", 1, 2, "b", SHOWN),
        axis(
            "valAx",
            2,
            1,
            "l",
            &format!(
                "<c:max val=\"250\"/><c:min val=\"50\"/>{SHOWN}{title}<c:majorUnit val=\"50\"/>"
            ),
        ),
    ]
    .concat();
    let axes = axes.replace(
        "<c:majorUnit val=\"50\"/><c:crossAx val=\"1\"/>",
        "<c:crossAx val=\"1\"/><c:majorUnit val=\"50\"/>",
    );
    let svg = draw(&space(&columns(labels), &axes), true);
    for t in ["$100m", "$300m", "USD", "50", "250"] {
        assert!(has_text(&svg, t), "{t}: {svg}");
    }
    assert!(!has_text(&svg, "300") && !has_text(&svg, "0"), "{svg}");
    assert_eq!(svg.matches("<line ").count(), 1, "only the axis: {svg}");
    assert!(
        svg.contains("viewBox=\"") && svg.matches("<svg").count() == 2,
        "cut at the plot's edge"
    );
}

#[test]
fn an_ordinary_chart_keeps_the_reference_painter() {
    // Catches: every chart of a file moving to the new painter, and with it every drawing compared with Office's.
    let axes = axis("catAx", 1, 2, "b", SHOWN)
        + &axis("valAx", 2, 1, "l", &format!("{SHOWN}<c:majorGridlines/>"));
    let plain = space(&columns(""), &axes);
    assert!(!draws(&plain));
    assert_eq!(draw(&plain, true), draw(&plain, false));
}

#[test]
fn date_categories_read_as_dates() {
    // Catches: a monthly chart with 45292 under each point instead of Jan-24.
    for (serial, code, text) in [
        (45292.0, "mmm-yy", "Jan-24"),
        (45292.0, "m/d/yy", "1/1/24"),
        (45351.0, "yyyy-mm-dd", "2024-02-29"),
        (45351.0, "[$-409]ddd d mmmm", "Thu 29 February"),
        (59.0, "d-mmm-yyyy", "28-Feb-1900"),
        (61.0, "d-mmm-yyyy", "1-Mar-1900"),
    ] {
        assert_eq!(date_text(serial, code).as_deref(), Some(text), "{code}");
    }
    for code in ["General", "0.0%", "#,##0", "h:mm"] {
        assert_eq!(date_text(45292.0, code), None, "{code}");
    }
}

#[test]
fn a_scatter_chart_keeps_its_horizontal_axis_settings() {
    // Catches: a map of longitudes without degree signs, without its upright gridlines, and with the axis line through
    // the middle where the file puts it at the bottom.
    let nums = |tag: &str, v: &[f64]| {
        let pts: String = v
            .iter()
            .enumerate()
            .map(|(i, v)| format!("<c:pt idx=\"{i}\"><c:v>{v}</c:v></c:pt>"))
            .collect();
        format!("<c:{tag}><c:numLit><c:formatCode>General</c:formatCode><c:ptCount val=\"{}\"/>{pts}</c:numLit></c:{tag}>", v.len())
    };
    let plot = format!(
        "<c:scatterChart><c:scatterStyle val=\"lineMarker\"/><c:varyColors val=\"0\"/><c:ser><c:idx val=\"0\"/><c:order val=\"0\"/>{}{}</c:ser><c:axId val=\"1\"/><c:axId val=\"2\"/></c:scatterChart>",
        nums("xVal", &[-90.0, 120.0]),
        nums("yVal", &[-40.0, 60.0])
    );
    let bounds = |b: f64, unit: f64, pos: &str, id: u32, cross: u32| {
        format!("<c:valAx><c:axId val=\"{id}\"/><c:scaling><c:orientation val=\"minMax\"/><c:max val=\"{b}\"/><c:min val=\"-{b}\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{pos}\"/><c:majorGridlines/><c:numFmt formatCode=\"0&quot;°&quot;\" sourceLinked=\"0\"/><c:crossAx val=\"{cross}\"/><c:crossesAt val=\"-180\"/><c:majorUnit val=\"{unit}\"/></c:valAx>")
    };
    let axes = bounds(180.0, 60.0, "b", 1, 2) + &bounds(90.0, 45.0, "l", 2, 1);
    let svg = draw(&space(&plot, &axes), true);
    assert!(has_text(&svg, "-120°") && has_text(&svg, "45°"), "{svg}");
    let lines: Vec<[f64; 4]> = svg
        .split("<line ")
        .skip(1)
        .map(|l| {
            ["x1=\"", "y1=\"", "x2=\"", "y2=\""].map(|k| {
                let from = l.find(k).unwrap() + k.len();
                l[from..].split('"').next().unwrap().parse().unwrap()
            })
        })
        .collect();
    let upright = lines.iter().filter(|l| l[0] == l[2]).count();
    assert_eq!(upright, 8, "seven gridlines and the axis: {lines:?}");
    let bottom = lines.iter().map(|l| l[3]).fold(0.0, f64::max);
    let flat = lines.iter().filter(|l| l[1] == l[3] && l[1] == bottom);
    assert_eq!(
        flat.count(),
        2,
        "the lowest gridline and the axis: {lines:?}"
    );
}

/// Every circle's centre and radius.
fn circles(svg: &str) -> Vec<(f64, f64, f64)> {
    svg.split("<circle ")
        .skip(1)
        .map(|c| {
            let v = ["cx=\"", "cy=\"", "r=\""].map(|k| {
                let from = c.find(k).unwrap() + k.len();
                c[from..].split('"').next().unwrap().parse::<f64>().unwrap()
            });
            (v[0], v[1], v[2])
        })
        .collect()
}

fn bubbles_of(sizes: &str, options: &str) -> ChartSpace {
    let nums = |tag: &str, v: &str| {
        let list: Vec<&str> = v.split(' ').collect();
        let pts: String = list
            .iter()
            .enumerate()
            .map(|(i, v)| format!("<c:pt idx=\"{i}\"><c:v>{v}</c:v></c:pt>"))
            .collect();
        format!("<c:{tag}><c:numLit><c:formatCode>General</c:formatCode><c:ptCount val=\"{}\"/>{pts}</c:numLit></c:{tag}>", list.len())
    };
    let plot = format!(
        "<c:bubbleChart><c:varyColors val=\"0\"/><c:ser><c:idx val=\"0\"/><c:order val=\"0\"/><c:tx><c:v>Segments</c:v></c:tx><c:invertIfNegative val=\"0\"/>{}{}{}</c:ser>{options}<c:axId val=\"1\"/><c:axId val=\"2\"/></c:bubbleChart>",
        nums("xVal", "20 45 70 85"),
        nums("yVal", "1.31 1.17 0.96 0.91"),
        nums("bubbleSize", sizes)
    );
    let axes = axis("valAx", 1, 2, "b", SHOWN)
        + &axis("valAx", 2, 1, "l", &format!("{SHOWN}<c:majorGridlines/>"));
    space(&plot, &axes)
}

#[test]
fn a_bubble_chart_draws_its_bubbles_sized_by_area_unless_the_file_says_width() {
    // Catches: a bubble chart drawn as "bubble charts are not drawn", radii in proportion to the size instead of its
    // square root, a bubble scale or `sizeRepresents` ignored, and bubbles past the ends of the axes.
    let drawn = |sizes: &str, options: &str| circles(&draw(&bubbles_of(sizes, options), true));
    let area = drawn("100 400 900 1600", "<c:bubbleScale val=\"100\"/>");
    let ratio = |c: &[(f64, f64, f64)], i: usize| c[i].2 / c[3].2;
    assert_eq!(area.len(), 4);
    for (i, want) in [0.25, 0.5, 0.75].into_iter().enumerate() {
        assert!((ratio(&area, i) - want).abs() < 0.01, "{area:?}");
    }
    let half = drawn("100 400 900 1600", "<c:bubbleScale val=\"50\"/>");
    assert!((half[3].2 / area[3].2 - 0.5).abs() < 0.03, "{half:?}");
    let wide = drawn("100 400 900 1600", "<c:sizeRepresents val=\"w\"/>");
    assert!((ratio(&wide, 1) - 0.25).abs() < 0.01, "{wide:?}");
    // The values go right and down, as the points do.
    assert!(area.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1));
    assert!(area.iter().all(|c| c.0 + c.2 < 480.0 && c.1 - c.2 > 0.0));
    // A negative or an empty bubble is no bubble, unless the file shows them.
    assert_eq!(drawn("100 -400 0 1600", "").len(), 2);
    assert_eq!(
        drawn("100 -400 0 1600", "<c:showNegBubbles val=\"1\"/>").len(),
        3
    );
    // The reference painter stays as it is.
    assert!(draw(&bubbles_of("1 2 3 4", ""), false).contains("bubble charts are not drawn"));
}

/// The chart of `space` with text at `pt` points throughout, as PowerPoint's decks have it.
fn with_text(mut space: ChartSpace, pt: u32, legend: &str) -> ChartSpace {
    let xml = format!("<c:chartSpace {NS}><c:chart><c:plotArea/>{legend}</c:chart><c:txPr><a:bodyPr/><a:p><a:pPr><a:defRPr sz=\"{pt}00\"/></a:pPr></a:p></c:txPr></c:chartSpace>");
    let text = parse_chart_space_xml(&xml).chart_space;
    space.tx_pr = text.tx_pr;
    space.legend = text.legend;
    space
}

/// `(x, y, size, text)` of the text drawn upright, less what stands in a turned group.
fn upright(svg: &str) -> Vec<(f64, f64, f64, String)> {
    svg.split("<text ")
        .skip(1)
        .map(|t| {
            let v = ["x=\"", "y=\"", "font-size=\""].map(|k| {
                let from = t.find(k).unwrap() + k.len();
                t[from..].split('"').next().unwrap().parse::<f64>().unwrap()
            });
            let text = t.split_once('>').unwrap().1.split('<').next().unwrap();
            (v[0], v[1], v[2], text.to_owned())
        })
        .collect()
}

#[test]
fn a_crowded_chart_turns_its_labels_instead_of_cutting_them() {
    // Catches: nine months under a small line chart cut to "Jan-…", and the chart-wide text size left out of the axes.
    let mut plot = columns("");
    for (i, m) in ["Jan-26", "Feb-26", "Mar-26"].iter().enumerate() {
        plot = plot.replace(
            &format!("<c:v>Q{}</c:v>", i + 1),
            &format!("<c:v>{m}-average</c:v>"),
        );
    }
    let axes = axis("catAx", 1, 2, "b", SHOWN)
        + &axis("valAx", 2, 1, "l", &format!("{SHOWN}<c:majorGridlines/>"));
    let plain = space(&plot, &axes);
    let svg = draw(&with_text(plain.clone(), 18, ""), true);
    assert!(!svg.contains('…'), "{svg}");
    assert_eq!(svg.matches("rotate(-45)").count(), 3, "{svg}");
    assert!(svg.contains("Mar-26-average"));
    let sizes: Vec<f64> = upright(&svg).iter().map(|t| t.2).collect();
    assert!(sizes.iter().all(|s| (s - 24.0).abs() < 0.01), "{sizes:?}");
    // Small enough to fit, it is the reference painter's drawing again.
    let small = with_text(plain, 7, "");
    assert!(!draw(&small, true).contains("rotate("));
}

#[test]
fn a_legend_keeps_its_own_space_drops_deleted_entries_and_overlays_only_when_told() {
    // Catches: legend text at 18 pt over the axis labels, an entry the file deletes still listed, and `c:overlay`
    // ignored.
    let line = |i: usize, name: &str| ser(i, name, &[1.0, 2.0, 3.0], "");
    let plot = format!(
        "<c:lineChart><c:grouping val=\"standard\"/>{}{}{}<c:marker val=\"1\"/><c:axId val=\"1\"/><c:axId val=\"2\"/></c:lineChart>",
        line(0, "North America"),
        line(1, "Europe and the Middle East"),
        line(2, "Asia")
    );
    let axes = axis("catAx", 1, 2, "b", SHOWN)
        + &axis("valAx", 2, 1, "l", &format!("{SHOWN}<c:majorGridlines/>"));
    let with = |inner: &str| {
        let legend = format!("<c:legend><c:legendPos val=\"b\"/>{inner}</c:legend>");
        upright(&draw(&with_text(space(&plot, &axes), 18, &legend), true))
    };
    let at =
        |t: &[(f64, f64, f64, String)], text: &str| t.iter().find(|t| t.3 == text).map(|t| t.1);
    let full = with("<c:overlay val=\"0\"/>");
    let axis_labels = at(&full, "Q1").unwrap();
    for name in ["North America", "Europe and the Middle East", "Asia"] {
        let y = at(&full, name).unwrap_or_else(|| panic!("{name}: {full:?}"));
        assert!(
            y - 24.0 * 0.75 > axis_labels && y < 320.0,
            "{name} at {y}: {full:?}"
        );
    }
    let fewer = with("<c:legendEntry><c:idx val=\"1\"/><c:delete val=\"1\"/></c:legendEntry>");
    assert!(at(&fewer, "Asia").is_some() && at(&fewer, "Europe and the Middle East").is_none());
    let over = with("<c:overlay val=\"1\"/>");
    assert!(
        at(&over, "Q1").unwrap() > axis_labels,
        "the plot keeps the room"
    );
}

#[test]
fn a_title_takes_the_size_the_file_gives_it() {
    // Catches: every title drawn at 18 pt bold: the chart-wide size scaled by 1.2, a size and weight of its own, and the
    // name of a lone series Office puts over its chart.
    let axes = axis("catAx", 1, 2, "b", SHOWN)
        + &axis("valAx", 2, 1, "l", &format!("{SHOWN}<c:majorGridlines/>"));
    let title = |space: &ChartSpace, text: &str| {
        let svg = draw(space, true);
        upright(&svg).into_iter().find(|t| t.3 == text).map(|t| t.2)
    };
    let mut chart = with_text(space(&columns(""), &axes), 15, "");
    chart.auto_title_deleted = None;
    assert_eq!(title(&chart, "Revenue"), Some(24.0), "15 pt x 1.2");
    chart.auto_title_deleted = Some(true);
    assert_eq!(title(&chart, "Revenue"), None);
    let own = format!("<c:chartSpace {NS}><c:chart><c:title><c:tx><c:rich><a:bodyPr/><a:p><a:pPr><a:defRPr sz=\"1400\" b=\"0\"/></a:pPr><a:r><a:t>Sales</a:t></a:r></a:p></c:rich></c:tx></c:title><c:plotArea/></c:chart></c:chartSpace>");
    chart.title = parse_chart_space_xml(&own).chart_space.title;
    chart.auto_title_deleted = None;
    let size = title(&chart, "Sales").expect("title");
    assert!((size - 14.0 * 4.0 / 3.0).abs() < 0.01, "{size}");
}
