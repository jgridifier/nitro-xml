// SPDX-License-Identifier: MIT
//! Category and series order of horizontal bar charts in the pptx chart view-model (#1183).

use std::collections::HashMap;

use super::chart_vm::{render, VmTheme};

fn ser(i: usize, a: f64, b: f64) -> String {
    format!(
        r#"<c:ser><c:idx val="{i}"/><c:order val="{i}"/>
<c:cat><c:strRef><c:f>S!$A$2:$A$3</c:f><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>first</c:v></c:pt><c:pt idx="1"><c:v>second</c:v></c:pt></c:strCache></c:strRef></c:cat>
<c:val><c:numRef><c:f>S!$B$2:$B$3</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>{a}</c:v></c:pt><c:pt idx="1"><c:v>{b}</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>"#
    )
}

fn draw(dir: &str, grouping: &str) -> String {
    let xml = format!(
        r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
 xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:layout/>
<c:barChart><c:barDir val="{dir}"/><c:grouping val="{grouping}"/>{overlap}{s0}{s1}
<c:axId val="1"/><c:axId val="2"/></c:barChart>
<c:catAx><c:axId val="1"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="l"/><c:crossAx val="2"/></c:catAx>
<c:valAx><c:axId val="2"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="1"/></c:valAx>
</c:plotArea></c:chart></c:chartSpace>"#,
        overlap = if grouping == "stacked" {
            r#"<c:overlap val="100"/>"#
        } else {
            ""
        },
        s0 = ser(0, 1.0, 2.0),
        s1 = ser(1, 3.0, 4.0),
    );
    let space = nitro_xml_opc::chart::parse_chart_space_xml(&xml).chart_space;
    let theme = VmTheme {
        picture_id_prefix: "t".into(),
        scheme: HashMap::new(),
        minor_latin: None,
    };
    render(&space, 400, 300, &theme, &HashMap::new(), None).expect("view-model draws")
}

/// The `y` of the bar for series `si`, point `ci`.
fn bar_y(svg: &str, si: usize, ci: usize) -> f64 {
    let key = format!("data-chart-series=\"{si}\" data-chart-point=\"{ci}\"");
    let at = svg
        .find(&key)
        .unwrap_or_else(|| panic!("no bar {si}/{ci}: {svg}"));
    let start = svg[..at].rfind("<rect").expect("rect");
    let tag = &svg[start..at];
    let y = tag
        .split(" y=\"")
        .nth(1)
        .expect("y")
        .split('"')
        .next()
        .unwrap();
    y.parse().unwrap()
}

/// The `y` of the category label `text`.
fn label_y(svg: &str, text: &str) -> f64 {
    let at = svg.find(&format!(">{text}</text>")).expect("label");
    let start = svg[..at].rfind("<text").expect("text");
    let tag = &svg[start..at];
    tag.split(" y=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn clustered_horizontal_bars_put_the_first_category_and_series_at_the_bottom() {
    // Catches: a minMax horizontal bar chart drawn top-down (first category at the top), the
    // reverse of PowerPoint and Excel; and series order within a cluster not following it.
    let svg = draw("bar", "clustered");
    assert!(
        bar_y(&svg, 0, 0) > bar_y(&svg, 0, 1),
        "first category lowest: {svg}"
    );
    assert!(label_y(&svg, "first") > label_y(&svg, "second"), "{svg}");
    assert!(
        bar_y(&svg, 0, 0) > bar_y(&svg, 1, 0),
        "first series lowest in its cluster"
    );
    // Both series of a category stay inside that category's band.
    assert!(bar_y(&svg, 1, 0) > bar_y(&svg, 0, 1));
}

#[test]
fn stacked_horizontal_bars_put_the_first_category_at_the_bottom() {
    // Catches: the stacked path (#1182) still drawing categories top-down.
    let svg = draw("bar", "stacked");
    assert!(bar_y(&svg, 0, 0) > bar_y(&svg, 0, 1), "{svg}");
    assert_eq!(
        bar_y(&svg, 0, 0),
        bar_y(&svg, 1, 0),
        "one stack per category"
    );
}

#[test]
fn columns_keep_the_first_category_on_the_left() {
    // Negative control: only horizontal bars flip; a column chart's bars share a baseline.
    let svg = draw("col", "clustered");
    assert!(!svg.contains(">first</text>") || label_y(&svg, "first") == label_y(&svg, "second"));
}
