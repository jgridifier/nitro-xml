// SPDX-License-Identifier: MIT
//! Where the words of a deck's charts end up: every chart of the product-test decks, read back from the drawn SVG.
//! Boxes come from the painters' own width estimate, which runs a little wider than Calibri.

use super::chart::paint_pptx_chart_xml;
use crate::Presentation;
use nitro_xml_render::CommandBuffer;

#[derive(Clone, Debug)]
struct Word {
    text: String,
    size: f64,
    /// Corners, turned as the text is.
    quad: [(f64, f64); 4],
    legend: bool,
}

struct Drawn {
    svg: String,
    w: f64,
    h: f64,
    words: Vec<Word>,
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let key = format!(" {name}=\"");
    let from = tag.find(&key)? + key.len();
    Some(tag[from..].split('"').next()?.to_owned())
}

fn number(tag: &str, name: &str) -> f64 {
    attr(tag, name).and_then(|v| v.parse().ok()).unwrap_or(0.0)
}

fn width(text: &str, size: f64) -> f64 {
    text.chars()
        .map(|c| match c {
            ' ' => 0.28,
            '.' | ',' | '-' | '(' | ')' => 0.33,
            c if c.is_uppercase() => 0.6,
            _ => 0.52,
        })
        .sum::<f64>()
        * size
}

type Matrix = [f64; 6];

fn times(a: Matrix, b: Matrix) -> Matrix {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

fn transform(tag: &str) -> Matrix {
    let mut m = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    for part in attr(tag, "transform").unwrap_or_default().split(')') {
        let Some((name, args)) = part.split_once('(') else {
            continue;
        };
        let v: Vec<f64> = args
            .split([' ', ','])
            .filter_map(|a| a.parse().ok())
            .collect();
        m = times(
            m,
            match name.trim() {
                "translate" => [1.0, 0.0, 0.0, 1.0, v[0], v[1]],
                "scale" => [v[0], 0.0, 0.0, v[0], 0.0, 0.0],
                _ => {
                    let (s, c) = v[0].to_radians().sin_cos();
                    [c, s, -s, c, 0.0, 0.0]
                }
            },
        );
    }
    m
}

/// Every word of `svg` with its box, following the groups it is in.
fn words(svg: &str) -> Vec<Word> {
    let mut stack = vec![([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], false)];
    let mut out = Vec::new();
    for piece in svg.split('<').skip(1) {
        let (tag, body) = piece.split_once('>').unwrap_or((piece, ""));
        if tag.starts_with("/g") {
            stack.pop();
        } else if tag == "g" || tag.starts_with("g ") {
            let (m, legend) = *stack.last().unwrap();
            let own = tag.contains("legend");
            stack.push((times(m, transform(tag)), legend || own));
        } else if tag.starts_with("text ") && !body.trim().is_empty() {
            let (m, legend) = *stack.last().unwrap();
            let text = body.replace("&amp;", "&");
            let (x, y, size) = (number(tag, "x"), number(tag, "y"), number(tag, "font-size"));
            let w = width(&text, size);
            let left = match attr(tag, "text-anchor").as_deref() {
                Some("middle") => x - w / 2.0,
                Some("end") => x - w,
                _ => x,
            };
            let (top, bottom) = if tag.contains("dominant-baseline=\"central\"") {
                (y - size * 0.36, y + size * 0.36)
            } else {
                (y - size * 0.7, y + size * 0.02)
            };
            let at = |x: f64, y: f64| (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
            out.push(Word {
                text,
                size,
                quad: [
                    at(left, top),
                    at(left + w, top),
                    at(left + w, bottom),
                    at(left, bottom),
                ],
                legend,
            });
        }
    }
    out
}

/// Two turned boxes share more than half a pixel (separating axes).
fn hit(a: &Word, b: &Word) -> bool {
    [a, b].iter().all(|q| {
        (0..2).all(|i| {
            let (p, r) = (q.quad[i], q.quad[i + 1]);
            let (nx, ny) = (r.1 - p.1, p.0 - r.0);
            let l = nx.hypot(ny).max(1e-9);
            let span = |w: &Word| {
                w.quad.iter().fold((f64::MAX, f64::MIN), |(lo, hi), c| {
                    let v = (c.0 * nx + c.1 * ny) / l;
                    (lo.min(v), hi.max(v))
                })
            };
            let (s, t) = (span(a), span(b));
            s.1.min(t.1) - s.0.max(t.0) > 0.5
        })
    })
}

fn paint(xml: &str, w: f64, h: f64, scheme: &std::collections::BTreeMap<String, String>) -> Drawn {
    let mut svg = String::new();
    paint_pptx_chart_xml(
        xml,
        w.round() as u32,
        h.round() as u32,
        &mut CommandBuffer::new(),
        1,
        "t",
        Default::default(),
        None,
        Some("Calibri".into()),
        None,
        scheme,
        |s| {
            svg = s.to_owned();
            1
        },
    );
    Drawn {
        words: words(&svg),
        svg,
        w: w.round(),
        h: h.round(),
    }
}

/// `(slide, chart XML, drawing)` of every chart of a deck.
fn charts(deck: &str) -> Vec<(usize, String, Drawn)> {
    let path = format!("{}/../../../fixtures/{deck}", env!("CARGO_MANIFEST_DIR"));
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut deck = Presentation::open(&bytes).expect("open");
    let mut out = Vec::new();
    for i in 0..deck.slide_count() {
        for el in &deck.slide(i).expect("slide").elements {
            if let Some(xml) = &el.chart_xml {
                let drawn = paint(xml, el.width, el.height, &Default::default());
                out.push((i + 1, xml.clone(), drawn));
            }
        }
    }
    out
}

fn problems(d: &Drawn) -> Vec<String> {
    let mut out = Vec::new();
    for (i, a) in d.words.iter().enumerate() {
        if a.text.ends_with('…') {
            out.push(format!("cut: {}", a.text));
        }
        if a.quad
            .iter()
            .any(|c| c.0 < -2.0 || c.0 > d.w + 2.0 || c.1 < -2.0 || c.1 > d.h + 2.0)
        {
            out.push(format!("off the chart: {}", a.text));
        }
        for b in &d.words[..i] {
            if hit(a, b) {
                out.push(format!("{} over {}", a.text, b.text));
            }
        }
    }
    out
}

const DECKS: [&str; 2] = [
    "product-test/pptx/analytics_review.pptx",
    "product-test/pptx/pitch_deck.pptx",
];

#[test]
fn no_word_of_the_product_test_charts_is_cut_covered_or_off_the_chart() {
    // Catches: legends printed over the axis labels, neighbouring data labels over each other, months cut to "Jan-…",
    // and labels past the chart's edge, in any of the two decks' seventeen charts.
    let mut seen = 0;
    for deck in DECKS {
        for (slide, _, drawn) in charts(deck) {
            seen += 1;
            assert_eq!(
                problems(&drawn),
                Vec::<String>::new(),
                "{deck} slide {slide}"
            );
        }
    }
    assert_eq!(seen, 17);
}

#[test]
fn the_pie_legend_lists_every_slice_and_the_bubbles_are_drawn() {
    // Catches: the fifth reason of a pie missing from its legend, and a bubble chart left blank.
    let review = charts(DECKS[0]);
    let (_, _, pie) = review
        .iter()
        .find(|c| c.1.contains("pieChart>"))
        .expect("pie");
    let listed: Vec<&str> = pie
        .words
        .iter()
        .filter(|w| w.legend)
        .map(|w| w.text.as_str())
        .collect();
    assert_eq!(
        listed,
        [
            "Price",
            "Missing features",
            "Consolidation",
            "Went out of business",
            "Other"
        ]
    );
    let (_, _, bubble) = review
        .iter()
        .find(|c| c.1.contains("bubbleChart>"))
        .expect("bubbles");
    let radii: Vec<f64> = bubble
        .svg
        .split("<circle")
        .skip(1)
        .map(|c| number(c, "r"))
        .collect();
    // 460, 1200, 2840 and 9100 customers, by area.
    assert_eq!(radii.len(), 4);
    for (r, size) in radii.iter().zip([460.0f64, 1200.0, 2840.0, 9100.0]) {
        assert!(
            (r / radii[3] - (size / 9100.0).sqrt()).abs() < 0.01,
            "{radii:?}"
        );
    }
    assert!(radii[3] > 30.0, "{radii:?}");
}

#[test]
fn a_title_is_a_fifth_bigger_than_the_chart_text_in_both_painters() {
    // Catches: a 9 pt title over 18 pt labels, in the charts the view model draws and in the ones the shared painter does.
    for (slide, xml, drawn) in DECKS.iter().flat_map(|d| charts(d)) {
        if !xml.contains("<c:title>") {
            continue;
        }
        let biggest = drawn.words.iter().map(|w| w.size).fold(0.0, f64::max);
        assert!(
            (biggest - 18.0 * 1.2 * 4.0 / 3.0).abs() < 0.01,
            "slide {slide}: {biggest}"
        );
    }
}

fn columns(chart: &str) -> String {
    format!(
        r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart>{chart}<c:plotArea><c:layout/><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/>SERIES<c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="l"/><c:majorGridlines/><c:crossAx val="1"/></c:valAx></c:plotArea>LEGEND</c:chart></c:chartSpace>"#
    )
}

fn series(names: &[&str]) -> String {
    names
        .iter()
        .enumerate()
        .map(|(i, n)| format!(r#"<c:ser><c:idx val="{i}"/><c:order val="{i}"/><c:tx><c:v>{n}</c:v></c:tx><c:cat><c:strLit><c:ptCount val="2"/><c:pt idx="0"><c:v>A</c:v></c:pt><c:pt idx="1"><c:v>B</c:v></c:pt></c:strLit></c:cat><c:val><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>3</c:v></c:pt><c:pt idx="1"><c:v>5</c:v></c:pt></c:numLit></c:val></c:ser>"#))
        .collect()
}

#[test]
fn a_legend_that_fits_upstreams_cells_keeps_them_and_any_other_leaves_the_plot_alone() {
    // Catches: every ordinary legend moving off the drawing it is compared with, and a legend on any side, or in the
    // corner, lying over the columns or the title.
    let draw = |names: &[&str], position: &str, overlay: u8| {
        let legend = format!(
            r#"<c:legend><c:legendPos val="{position}"/><c:overlay val="{overlay}"/></c:legend>"#
        );
        let title = r#"<c:title><c:tx><c:rich><a:bodyPr/><a:p><a:r><a:t>Sales by region</a:t></a:r></a:p></c:rich></c:tx><c:overlay val="0"/></c:title>"#;
        let xml = columns(title)
            .replace("SERIES", &series(names))
            .replace("LEGEND", &legend);
        paint(&xml, 600.0, 360.0, &Default::default())
    };
    let small = draw(&["North", "South"], "b", 0);
    assert!(
        small.svg.contains("translate(220.0,352.0)")
            && small.svg.contains("translate(300.0,352.0)")
    );

    let long = [
        "Europe and the Middle East",
        "Latin America",
        "Asia Pacific",
    ];
    for position in ["b", "t", "l", "r", "tr"] {
        let d = draw(&long, position, 0);
        assert_eq!(problems(&d), Vec::<String>::new(), "{position}");
        let bars: Vec<[f64; 4]> = d
            .svg
            .split("<rect")
            .skip(1)
            .filter(|r| r.contains("dataPoint"))
            .map(|r| {
                let (x, y) = (number(r, "x"), number(r, "y"));
                [x, y, x + number(r, "width"), y + number(r, "height")]
            })
            .collect();
        assert_eq!(bars.len(), 6);
        let entries: Vec<&Word> = d.words.iter().filter(|w| w.legend).collect();
        let listed: Vec<&str> = entries.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(listed.join(" "), long.join(" "), "{position}");
        for w in entries {
            let (lt, rb) = (w.quad[0], w.quad[2]);
            assert!(
                bars.iter()
                    .all(|b| rb.0 <= b[0] || lt.0 >= b[2] || rb.1 <= b[1] || lt.1 >= b[3]),
                "{position}: {} lies on a column",
                w.text
            );
        }
    }
    // Told to overlay, it takes nothing from the plot.
    let top = |d: &Drawn| {
        let first = d.svg.split("dataPoint").next().unwrap();
        number(first.rsplit("<rect").next().unwrap(), "x")
    };
    assert!(top(&draw(&long, "l", 1)) < top(&draw(&long, "l", 0)) - 50.0);
}
