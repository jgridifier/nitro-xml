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
        (45292.75, "h:mm", "18:00"),
        (45292.75, "m/d/yy h:mm AM/PM", "1/1/24 6:00 PM"),
        (0.5, "mm:ss", "00:00"),
        (0.000023148, "[$-409]h:mm:ss AM/PM", "12:00:02 AM"),
    ] {
        assert_eq!(date_text(serial, code).as_deref(), Some(text), "{code}");
    }
    for code in ["General", "0.0%", "#,##0", "[h]:mm"] {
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

/// The lone number that is the `y` (or `x`) of the text `label`.
fn text_at(svg: &str, label: &str) -> (f64, f64) {
    let end = svg
        .find(&format!(">{label}</text>"))
        .unwrap_or_else(|| panic!("{label} in {svg}"));
    let tag = &svg[svg[..end].rfind("<text").unwrap()..end];
    let get = |name: &str| {
        let from = tag.find(&format!(" {name}=\"")).unwrap() + name.len() + 3;
        tag[from..].split('"').next().unwrap().parse().unwrap()
    };
    (get("x"), get("y"))
}

fn axes(category: &str, value: &str) -> String {
    let shown = |rest: &str| format!("{SHOWN}{rest}<c:tickLblPos val=\"nextTo\"/>");
    axis("catAx", 1, 2, "b", &shown(category)) + &axis("valAx", 2, 1, "l", &shown(value))
}

fn line_chart(ser: &str) -> String {
    format!("<c:lineChart><c:grouping val=\"standard\"/>{ser}<c:marker val=\"1\"/><c:axId val=\"1\"/><c:axId val=\"2\"/></c:lineChart>")
}

const GRID: &str = "<c:majorGridlines/>";

#[test]
fn a_logarithmic_axis_spaces_its_powers_evenly() {
    // Catches: a log-scale chart drawn on a plain scale, its small values flat on the axis (#1108).
    let mut chart = space(&columns(""), &axes("", GRID));
    chart
        .plot_area
        .axes
        .iter_mut()
        .find(|a| a.kind == "val")
        .unwrap()
        .scaling
        .log_base = Some(10.0);
    let svg = draw(&chart, true);
    let at = |t: &str| text_at(&svg, t).1;
    assert!(!has_text(&svg, "0"), "{svg}");
    let step = at("1") - at("10");
    assert!(step > 20.0);
    assert!((at("10") - at("100") - step).abs() < 0.1, "{svg}");
    assert!((at("100") - at("1,000") - step).abs() < 0.1, "{svg}");
}

#[test]
fn display_units_shorten_the_numbers_and_name_themselves() {
    // Catches: an axis in thousands writing 3000 and saying nothing of thousands (#1108).
    let units = "<c:crossBetween val=\"between\"/><c:dispUnits><c:builtInUnit val=\"thousands\"/><c:dispUnitsLbl/></c:dispUnits>";
    let bars = format!(
        "<c:barChart><c:barDir val=\"col\"/><c:grouping val=\"clustered\"/>{}<c:axId val=\"1\"/><c:axId val=\"2\"/></c:barChart>",
        ser(0, "Revenue", &[1000.0, 2000.0, 3000.0], "")
    );
    let value = axis(
        "valAx",
        2,
        1,
        "l",
        &format!("{SHOWN}{GRID}<c:tickLblPos val=\"nextTo\"/>"),
    )
    .replace("</c:valAx>", &format!("{units}</c:valAx>"));
    let category = axis("catAx", 1, 2, "b", SHOWN);
    let svg = draw(&space(&bars, &(category + &value)), true);
    assert!(has_text(&svg, "3") && has_text(&svg, "2"), "{svg}");
    assert!(!has_text(&svg, "3,000") && !has_text(&svg, "3000"), "{svg}");
    assert!(has_text(&svg, "Thousands"), "{svg}");
}

#[test]
fn a_reversed_or_crossed_axis_moves_the_other_ones_labels() {
    // Catches: a value axis in reverse order drawn upwards with its categories underneath, and a value axis told to
    // cross at the last category still on the left (#1108).
    let mut chart = space(&columns(""), &axes("", GRID));
    let plain = draw(&chart, true);
    assert!(text_at(&plain, "Q1").1 > text_at(&plain, "0").1);
    assert!(text_at(&plain, "300").1 < text_at(&plain, "0").1);
    let value = |c: &mut ChartSpace, set: &dyn Fn(&mut ChartAxis)| {
        set(c
            .plot_area
            .axes
            .iter_mut()
            .find(|a| a.kind == "val")
            .unwrap())
    };
    value(&mut chart, &|a| {
        a.scaling.orientation = Some("maxMin".into())
    });
    let svg = draw(&chart, true);
    assert!(text_at(&svg, "300").1 > text_at(&svg, "0").1, "{svg}");
    assert!(text_at(&svg, "Q1").1 < text_at(&svg, "0").1, "{svg}");
    value(&mut chart, &|a| {
        a.scaling.orientation = None;
        a.crosses = Some("max".into());
    });
    let svg = draw(&chart, true);
    assert!(text_at(&svg, "300").0 > text_at(&svg, "Q3").0, "{svg}");
    assert!(text_at(&svg, "Q1").1 > text_at(&svg, "0").1, "{svg}");
}

#[test]
fn minor_gridlines_lie_between_the_major_ones() {
    // Catches: minor gridlines turned on and not drawn, or drawn once more over each major one (#1108).
    let horizontal = |svg: &str| svg.matches("<line").count();
    let major = draw(&space(&columns(""), &axes("", GRID)), true);
    let both = space(
        &columns(""),
        &axes("", "<c:majorGridlines/><c:minorGridlines/>"),
    );
    let svg = draw(&both, true);
    // 0 to 350 in steps of 50: seven gaps with four fainter lines in each.
    assert_eq!(horizontal(&svg), horizontal(&major) + 7 * 4, "{svg}");
}

#[test]
fn a_line_keeps_its_own_dash_width_curve_and_markers() {
    // Catches: every line of a chart drawn solid, straight and with the same round dots (#1111).
    let marker = |symbol: &str| {
        format!("<c:marker><c:symbol val=\"{symbol}\"/><c:size val=\"9\"/><c:spPr><a:solidFill><a:srgbClr val=\"FF0000\"/></a:solidFill></c:spPr></c:marker>")
    };
    let line = "<c:spPr><a:ln w=\"57150\"><a:prstDash val=\"dash\"/></a:ln></c:spPr>";
    let own = ser(
        0,
        "A",
        &[1.0, 3.0, 2.0],
        &format!("{line}{}", marker("square")),
    )
    .replace("</c:ser>", "<c:smooth val=\"1\"/></c:ser>");
    let svg = draw(&space(&line_chart(&own), &axes("", GRID)), true);
    assert!(svg.contains("stroke-dasharray"), "{svg}");
    assert!(svg.contains("stroke-width=\"6\""), "{svg}");
    let path = svg.split("<path d=\"").nth(1).unwrap();
    assert!(path[..path.find('"').unwrap()].contains('C'), "{svg}");
    assert_eq!(svg.matches("<polygon").count(), 3, "{svg}");
    assert_eq!(svg.matches("fill=\"#FF0000\"").count(), 3, "{svg}");
    // One point without the marker the others have.
    let point = "<c:dPt><c:idx val=\"1\"/><c:marker><c:symbol val=\"none\"/></c:marker></c:dPt>";
    let own = ser(0, "A", &[1.0, 3.0, 2.0], &(marker("diamond") + point));
    let svg = draw(&space(&line_chart(&own), &axes("", GRID)), true);
    assert_eq!(svg.matches("<polygon").count(), 2, "{svg}");
}

/// Every `M`, `L` and `A` end point of the slices, one list a slice.
fn slices(svg: &str) -> Vec<Vec<(f64, f64)>> {
    let pair = |t: &str| -> Option<(f64, f64)> {
        let mut last = t.split([',', ' ']).filter_map(|v| v.trim().parse().ok());
        let all: Vec<f64> = last.by_ref().collect();
        let n = all.len();
        (n >= 2).then(|| (all[n - 2], all[n - 1]))
    };
    svg.split("<path d=\"")
        .skip(1)
        .map(|p| {
            p[..p.find('"').unwrap()]
                .split(['M', 'L', 'A', 'Z'])
                .filter_map(pair)
                .collect()
        })
        .collect()
}

#[test]
fn a_pie_starts_at_its_angle_and_its_slices_stand_out() {
    // Catches: every pie starting at twelve o'clock with no slice pulled out, and every hole half the ring (#1111).
    let (cx, cy) = (240.0, 160.0);
    let far = |p: &(f64, f64)| (p.0 - cx).hypot(p.1 - cy);
    let pie = |extra: &str, tail: &str| {
        let plot = format!(
            "<c:pieChart><c:varyColors val=\"1\"/>{}{tail}</c:pieChart>",
            ser(0, "A", &[1.0, 1.0], extra)
        );
        slices(&draw(&space(&plot, ""), true))
    };
    // Two halves from three o'clock: the first is the lower one.
    let turned = pie("", "<c:firstSliceAng val=\"90\"/>");
    assert!(
        turned[0].iter().all(|p| p.1 >= cy - 0.1),
        "the lower half: {turned:?}"
    );
    let apart = pie(
        "<c:dPt><c:idx val=\"0\"/><c:explosion val=\"50\"/></c:dPt>",
        "<c:firstSliceAng val=\"0\"/>",
    );
    let nearest = |s: &[(f64, f64)]| s.iter().map(far).fold(f64::INFINITY, f64::min);
    assert!(nearest(&apart[0]) > 20.0, "{apart:?}");
    assert!(nearest(&apart[1]) < 1.0, "{apart:?}");

    // Two rings with a hole of 80%: the first series is the inner one, at 80% to 90% of the radius.
    let rings = format!(
        "<c:doughnutChart><c:varyColors val=\"1\"/>{}{}<c:firstSliceAng val=\"0\"/><c:holeSize val=\"80\"/></c:doughnutChart>",
        ser(0, "A", &[1.0, 1.0], ""),
        ser(1, "B", &[1.0, 1.0, 1.0], "")
    );
    let all = slices(&draw(&space(&rings, ""), true));
    assert_eq!(all.len(), 5);
    let radius = all.iter().flatten().map(far).fold(0.0, f64::max);
    let span = |s: &[(f64, f64)]| {
        let r = |f: fn(f64, f64) -> f64, from| s.iter().map(far).fold(from, f) / radius;
        (r(f64::min, f64::INFINITY), r(f64::max, 0.0))
    };
    let (inner, outer) = (span(&all[0]), span(&all[2]));
    assert!(
        (inner.0 - 0.8).abs() < 0.01 && (inner.1 - 0.9).abs() < 0.01,
        "{inner:?}"
    );
    assert!(
        (outer.0 - 0.9).abs() < 0.01 && (outer.1 - 1.0).abs() < 0.01,
        "{outer:?}"
    );
}

/// `chart` with its categories as numbers in `code`.
fn dated(plot: &str, serials: &[f64], code: &str) -> String {
    let from = plot.find("<c:cat>").unwrap() + 7;
    let to = plot.find("</c:cat>").unwrap();
    let points: String = serials
        .iter()
        .enumerate()
        .map(|(i, v)| format!("<c:pt idx=\"{i}\"><c:v>{v}</c:v></c:pt>"))
        .collect();
    format!(
        "{}<c:numRef><c:f>A</c:f><c:numCache><c:formatCode>{code}</c:formatCode><c:ptCount val=\"{}\"/>{points}</c:numCache></c:numRef>{}",
        &plot[..from],
        serials.len(),
        &plot[to..]
    )
}

#[test]
fn a_date_axis_leaves_room_for_the_days_without_a_point() {
    // Catches: points on 1, 2 and 11 January drawn the same distance apart (#1106).
    let dates = [45292.0, 45293.0, 45302.0];
    let plot = dated(
        &line_chart(&ser(0, "A", &[1.0, 1.0, 1.0], "")),
        &dates,
        "d-mmm",
    );
    let date_axis = axis("dateAx", 1, 2, "b", SHOWN)
        .replace("</c:dateAx>", "<c:baseTimeUnit val=\"days\"/></c:dateAx>");
    let value = axis("valAx", 2, 1, "l", &format!("{SHOWN}{GRID}"));
    let svg = draw(&space(&plot, &(date_axis + &value)), true);
    let x: Vec<f64> = circles(&svg).iter().map(|c| c.0).collect();
    assert_eq!(x.len(), 3, "{svg}");
    assert!(
        ((x[2] - x[1]) / (x[1] - x[0]) - 9.0).abs() < 0.01,
        "nine days against one: {x:?}"
    );
    assert!(svg.contains(">3-Jan<"), "a day without a point: {svg}");

    // A year of days in a code that names months only: one label a month, not twelve times the same.
    let days: Vec<f64> = (0..366).map(|i| 45292.0 + f64::from(i)).collect();
    let values: Vec<f64> = days.iter().map(|d| d - 45000.0).collect();
    let plot = dated(&line_chart(&ser(0, "A", &values, "")), &days, "mmm-yy");
    let axes = axis("dateAx", 1, 2, "b", SHOWN)
        .replace("</c:dateAx>", "<c:baseTimeUnit val=\"days\"/></c:dateAx>")
        + &axis("valAx", 2, 1, "l", &format!("{SHOWN}{GRID}"));
    let svg = draw(&space(&plot, &axes), true);
    for month in ["Jan-24", "Feb-24", "Dec-24"] {
        assert_eq!(
            svg.matches(&format!(">{month}</text>")).count(),
            1,
            "{month}"
        );
    }
}

#[test]
fn numbers_naming_the_categories_keep_their_format() {
    // Catches: a radar chart or a pie's legend with 45292 where the sheet shows Jan-24, and 0.25 for 25% (#1106).
    let radar = format!(
        "<c:radarChart><c:radarStyle val=\"standard\"/>{}<c:axId val=\"1\"/><c:axId val=\"2\"/></c:radarChart>",
        ser(0, "A", &[1.0, 2.0, 3.0], "")
    );
    let radar = dated(&radar, &[45292.0, 45323.0, 45352.0], "mmm-yy");
    let svg = draw(&space(&radar, &axes("", GRID)), true);
    assert!(has_text(&svg, "Feb-24") && !svg.contains("45323"), "{svg}");
    let bars = dated(&columns(""), &[0.25, 0.5, 0.75], "0%");
    let svg = draw(&space(&bars, &axes("", GRID)), true);
    assert!(has_text(&svg, "25%") && !has_text(&svg, "0.25"), "{svg}");
}

#[test]
fn a_line_reaches_the_plot_edges_when_the_axis_crosses_at_a_category() {
    // Catches: an axis set to cross "on tick marks" leaving half a category free on both sides (#1108).
    let own = line_chart(&ser(0, "A", &[1.0, 3.0, 2.0], ""));
    let value = axis("valAx", 2, 1, "l", &format!("{SHOWN}{GRID}"))
        .replace("</c:valAx>", "<c:crossBetween val=\"midCat\"/></c:valAx>");
    let chart = space(&own, &(axis("catAx", 1, 2, "b", SHOWN) + &value));
    let svg = draw(&chart, true);
    let x: Vec<f64> = circles(&svg).iter().map(|c| c.0).collect();
    let grid = svg.split("<line x1=\"").nth(1).unwrap();
    let left: f64 = grid.split('"').next().unwrap().parse().unwrap();
    assert!((x[0] - left).abs() < 0.1, "{x:?} from {left}");
}

#[test]
fn a_3d_area_chart_keeps_its_first_series_in_front() {
    // Catches: the tall last series of a 3-D area chart hiding the ones that stand before it.
    let first_drawn = |element: &str| {
        let plot = format!(
            "<c:{element}><c:grouping val=\"standard\"/>{}{}<c:axId val=\"1\"/><c:axId val=\"2\"/></c:{element}>",
            ser(0, "A", &[1.0, 2.0], ""),
            ser(1, "B", &[3.0, 4.0], "")
        );
        let value = axis("valAx", 2, 1, "l", &format!("{SHOWN}{GRID}"))
            .replace("</c:valAx>", "<c:crossBetween val=\"midCat\"/></c:valAx>");
        let chart = space(&plot, &(axis("catAx", 1, 2, "b", SHOWN) + &value));
        let svg = draw(&chart, true);
        let areas = &svg[svg.find("<polygon").unwrap()..];
        let fill = areas.split("fill=\"").nth(1).unwrap();
        fill[..7].to_owned()
    };
    assert_eq!(first_drawn("areaChart"), "#4472C4");
    assert_eq!(first_drawn("area3DChart"), "#ED7D31");
}

#[test]
fn very_small_and_very_large_values_get_an_axis_and_never_hang() {
    // Catches: a chart of values like 6.6e-34 searching for its axis' step for ever, so that the file never opened (#882).
    let drawn = |values: &[f64], live: bool| {
        let plot = format!(
            "<c:barChart><c:barDir val=\"col\"/><c:grouping val=\"clustered\"/>{}<c:axId val=\"1\"/><c:axId val=\"2\"/></c:barChart>",
            ser(0, "A", values, "")
        );
        draw(&space(&plot, &axes("", GRID)), live)
    };
    for live in [false, true] {
        let svg = drawn(&[2e-34, 6e-34], live);
        assert!(has_text(&svg, "6.00E-34"), "{svg}");
        assert!(text_at(&svg, "6.00E-34").1 < text_at(&svg, "2.00E-34").1);
        for values in [
            [1e-300, 0.0],
            [-1e308, 1e308],
            [f64::MAX, f64::MIN_POSITIVE],
            [f64::MAX, f64::MAX],
        ] {
            assert!(drawn(&values, live).ends_with("</svg>"));
        }
    }
}
