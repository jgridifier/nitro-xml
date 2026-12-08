// SPDX-License-Identifier: MIT
//! Value-axis label text of the pptx chart view-model through `c:numFmt`.

use std::collections::HashMap;

use super::chart_vm::{render, VmTheme};

fn chart(dir: &str, val_fmt: &str, cat_fmt: &str) -> String {
    format!(
        r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"
 xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:layout/>
<c:barChart><c:barDir val="{dir}"/><c:grouping val="clustered"/><c:ser><c:idx val="0"/><c:order val="0"/>
<c:cat><c:strRef><c:f>S!$A$2:$A$3</c:f><c:strCache><c:ptCount val="2"/><c:pt idx="0"><c:v>a</c:v></c:pt><c:pt idx="1"><c:v>b</c:v></c:pt></c:strCache></c:strRef></c:cat>
<c:val><c:numRef><c:f>S!$B$2:$B$3</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>{a}</c:v></c:pt><c:pt idx="1"><c:v>{b}</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser>
<c:axId val="1"/><c:axId val="2"/></c:barChart>
<c:catAx><c:axId val="1"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="b"/>{cat_fmt}<c:crossAx val="2"/></c:catAx>
<c:valAx><c:axId val="2"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="l"/>{val_fmt}<c:crossAx val="1"/></c:valAx>
</c:plotArea></c:chart></c:chartSpace>"#,
        a = 0.2,
        b = 0.8
    )
}

fn labels(xml: &str) -> Option<String> {
    let space = nitro_xml_opc::chart::parse_chart_space_xml(xml).chart_space;
    let theme = VmTheme {
        picture_id_prefix: "t".into(),
        scheme: HashMap::new(),
        minor_latin: None,
    };
    render(&space, 400, 300, &theme, &HashMap::new(), None)
}

#[test]
fn column_value_axis_uses_its_number_format() {
    // Catches: a clustered-column chart whose value axis has a non-General `c:numFmt`
    // bailing to the shared painter (or drawing 0.2 raw) instead of "20%".
    let svg = labels(&chart(
        "col",
        r#"<c:numFmt formatCode="0%" sourceLinked="0"/>"#,
        "",
    ))
    .expect("view-model draws a non-General value axis");
    assert!(svg.contains(">20%<") && svg.contains(">80%<"), "{svg}");
    assert!(!svg.contains(">0.2<"));
}

#[test]
fn general_and_horizontal_axes_stay_raw() {
    // Catches: formatting leaking into the horizontal bar axis, which upstream draws with
    // `formatAxisValue(val)` and no format code.
    let svg = labels(&chart(
        "bar",
        r#"<c:numFmt formatCode="0%" sourceLinked="0"/>"#,
        "",
    ))
    .expect("horizontal draws");
    assert!(svg.contains(">0.2<") && !svg.contains(">20%<"), "{svg}");
    let svg = labels(&chart(
        "col",
        r#"<c:numFmt formatCode="General" sourceLinked="1"/>"#,
        "",
    ))
    .expect("draws");
    assert!(svg.contains(">0.2<"), "{svg}");
}
