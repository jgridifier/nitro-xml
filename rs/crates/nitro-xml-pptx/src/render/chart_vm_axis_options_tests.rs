// SPDX-License-Identifier: MIT
//! Axis options (`c:scaling`, `c:majorUnit`, `c:delete`, gridline flags, `c:crossesAt`) through the
//! pptx chart view-model, end to end from chart XML to SVG.

use std::collections::HashMap;

use super::chart_vm::{render, VmTheme};

/// A two-category chart (values 2 and 8) with an authored axis fragment on each axis.
fn chart(group: &str, cat_ax: &str, val_ax: &str, val_scaling: &str, grid: &str) -> String {
    let (open, body, close) = match group {
        "line" => (
            "<c:lineChart><c:grouping val=\"standard\"/>",
            "",
            "</c:lineChart>",
        ),
        _ => (
            "<c:barChart><c:barDir val=\"col\"/><c:grouping val=\"clustered\"/>",
            "",
            "</c:barChart>",
        ),
    };
    format!(
        r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
 xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:layout/>
{open}<c:ser><c:idx val="0"/><c:order val="0"/>
<c:cat><c:strRef><c:f>S!$A$2:$A$3</c:f><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>catA</c:v></c:pt><c:pt idx="1"><c:v>catB</c:v></c:pt></c:strCache></c:strRef></c:cat>
<c:val><c:numRef><c:f>S!$B$2:$B$3</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>2</c:v></c:pt><c:pt idx="1"><c:v>8</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>{body}
<c:axId val="1"/><c:axId val="2"/>{close}
<c:catAx><c:axId val="1"/><c:scaling><c:orientation val="minMax"/></c:scaling>{cat_ax}<c:axPos val="b"/><c:crossAx val="2"/></c:catAx>
<c:valAx><c:axId val="2"/><c:scaling><c:orientation val="minMax"/>{val_scaling}</c:scaling><c:delete val="0"/><c:axPos val="l"/>{grid}{val_ax}<c:crossAx val="1"/></c:valAx>
</c:plotArea></c:chart></c:chartSpace>"#
    )
}

fn draw(xml: &str) -> Option<String> {
    let space = nitro_xml_opc::chart::parse_chart_space_xml(xml).chart_space;
    let theme = VmTheme {
        picture_id_prefix: "t".into(),
        scheme: HashMap::new(),
        minor_latin: None,
    };
    render(&space, 400, 300, &theme, &HashMap::new(), None)
}

const GRID: &str = "<c:majorGridlines/>";
const DEL0: &str = "<c:delete val=\"0\"/>";

fn texts(svg: &str) -> Vec<String> {
    svg.split("</text>")
        .filter_map(|t| t.rsplit_once('>').map(|(_, s)| s.to_string()))
        .collect()
}

#[test]
fn line_chart_honours_value_axis_min_max_and_major_unit() {
    // Catches: a line chart with an authored `c:min`/`c:max` bailing to the shared painter (which
    // scales from the data), or `c:majorUnit` being ignored on the tick labels.
    let svg = draw(&chart(
        "line",
        DEL0,
        "",
        "<c:max val=\"20\"/><c:min val=\"-10\"/>",
        GRID,
    ))
    .expect("view-model draws bounds on a line chart");
    let t = texts(&svg);
    assert!(
        t.contains(&"-10".to_string()) && t.contains(&"20".to_string()),
        "{t:?}"
    );
    let with_unit = draw(&chart(
        "col",
        DEL0,
        "<c:majorUnit val=\"5\"/>",
        "<c:max val=\"20\"/><c:min val=\"0\"/>",
        GRID,
    ))
    .expect("bounds and unit on a column chart");
    let t = texts(&with_unit);
    for v in ["0", "5", "10", "15", "20"] {
        assert!(t.contains(&v.to_string()), "{v} in {t:?}");
    }
    assert!(!t.contains(&"2".to_string()));
}

#[test]
fn deleted_category_axis_drops_labels_but_deleted_value_axis_still_falls_back() {
    // Catches: a deleted category axis still printing its labels, and a deleted value axis (which
    // upstream's view-model draws regardless) being drawn here instead of left to the shared painter.
    let drawn = draw(&chart("col", DEL0, "", "", GRID)).expect("draws");
    assert!(texts(&drawn).contains(&"catA".to_string()));
    let svg = draw(&chart("col", "<c:delete val=\"1\"/>", "", "", GRID))
        .expect("a deleted category axis is drawn");
    let t = texts(&svg);
    assert!(
        !t.contains(&"catA".to_string()) && !t.contains(&"catB".to_string()),
        "{t:?}"
    );
    assert!(
        t.contains(&"8".to_string()),
        "value axis labels stay: {t:?}"
    );
    let value_deleted = chart("col", DEL0, "", "", GRID).replace(
        "</c:scaling><c:delete val=\"0\"/><c:axPos val=\"l\"/>",
        "</c:scaling><c:delete val=\"1\"/><c:axPos val=\"l\"/>",
    );
    assert!(draw(&value_deleted).is_none());
}

#[test]
fn gridline_flags_drive_major_and_minor_lines() {
    // Catches: major gridlines drawn with no `c:majorGridlines`, and minor gridlines (from
    // `c:minorUnit`, minus the positions of major ticks) never drawn.
    let none = draw(&chart("col", DEL0, "", "", "")).expect("draws");
    assert!(!none.contains("stroke=\"#e2e8f0\""), "{none}");
    let major = draw(&chart("col", DEL0, "", "", GRID)).expect("draws");
    assert!(major.contains("stroke=\"#e2e8f0\" stroke-width=\"1\""));
    let minor = draw(&chart(
        "col",
        DEL0,
        "<c:majorUnit val=\"4\"/><c:minorUnit val=\"2\"/>",
        "<c:max val=\"8\"/><c:min val=\"0\"/>",
        "<c:minorGridlines/>",
    ))
    .expect("draws minor gridlines");
    assert_eq!(
        minor
            .matches("stroke-dasharray=\"1 2\" opacity=\"0.5\"")
            .count(),
        2,
        "minor at 2 and 6 only (0, 4, 8 are major): {minor}"
    );
}

#[test]
fn category_axis_follows_value_axis_crosses_at() {
    // Catches: `c:crossesAt` sending a chart to the shared painter, or the category labels staying
    // on the bottom edge instead of at the crossing value.
    let bottom = draw(&chart(
        "col",
        DEL0,
        "",
        "<c:max val=\"10\"/><c:min val=\"-10\"/>",
        GRID,
    ))
    .expect("draws");
    let at = draw(&chart(
        "col",
        DEL0,
        "<c:crossesAt val=\"5\"/>",
        "<c:max val=\"10\"/><c:min val=\"-10\"/>",
        GRID,
    ))
    .expect("crossesAt is drawn");
    let y_of = |svg: &str| {
        let i = svg.find(">catA<").expect("label");
        let head = &svg[svg[..i].rfind("<text").expect("text element")..i];
        let y = head.split("y=\"").nth(1).expect("y");
        y.split('"')
            .next()
            .expect("y value")
            .parse::<f64>()
            .expect("number")
    };
    assert!(
        y_of(&at) < y_of(&bottom),
        "{} !< {}",
        y_of(&at),
        y_of(&bottom)
    );
    let top = draw(&chart("col", DEL0, "<c:crosses val=\"max\"/>", "", GRID)).expect("draws");
    assert!(y_of(&top) < y_of(&bottom));
    let horizontal = chart("col", DEL0, "<c:crossesAt val=\"5\"/>", "", GRID)
        .replace("<c:barDir val=\"col\"/>", "<c:barDir val=\"bar\"/>");
    assert!(
        draw(&horizontal).is_none(),
        "horizontal bar crossing is not ported"
    );
}

#[test]
fn a_line_on_the_plots_edges_is_left_to_the_painter_that_draws_it_there() {
    // Catches: a line whose axis crosses "on tick marks" drawn half a category in from both edges.
    let line = |between: &str| {
        let own = format!("<c:crossBetween val=\"{between}\"/>");
        draw(&chart("line", DEL0, &own, "", GRID))
    };
    assert!(line("between").is_some());
    assert!(line("midCat").is_none());
}
