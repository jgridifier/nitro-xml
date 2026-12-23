// SPDX-License-Identifier: MIT
use super::*;
use crate::chart::parse_chart_space_xml;

const NS: &str = "xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";

/// A two-series column chart as PowerPoint writes one, with formatting the editor doesn't model.
pub(in crate::chart) fn file_chart() -> String {
    let ser = |i: usize, name: &str, color: &str| {
        format!(
            "<c:ser><c:idx val=\"{i}\"/><c:order val=\"{i}\"/><c:tx><c:strRef><c:f>Sheet1!$B$1</c:f><c:strCache><c:ptCount val=\"1\"/><c:pt idx=\"0\"><c:v>{name}</c:v></c:pt></c:strCache></c:strRef></c:tx><c:spPr><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill><a:ln><a:noFill/></a:ln></c:spPr><c:invertIfNegative val=\"0\"/><c:cat><c:strRef><c:f>Sheet1!$A$2:$A$3</c:f><c:strCache><c:ptCount val=\"2\"/><c:pt idx=\"0\"><c:v>Q1</c:v></c:pt><c:pt idx=\"1\"><c:v>Q2</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:f>Sheet1!$B$2:$B$3</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val=\"2\"/><c:pt idx=\"0\"><c:v>4</c:v></c:pt><c:pt idx=\"1\"><c:v>5</c:v></c:pt></c:numCache></c:numRef></c:val><c:extLst><c:ext uri=\"{{X}}\"><c16:uniqueId xmlns:c16=\"http://schemas.microsoft.com/office/drawing/2014/chart\" val=\"{{0{i}}}\"/></c:ext></c:extLst></c:ser>"
        )
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<c:chartSpace {NS}><c:roundedCorners val=\"0\"/><c:chart><c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz=\"1800\" b=\"1\"/></a:pPr><a:r><a:rPr lang=\"en-GB\" sz=\"1800\"/><a:t>Revenue &amp; </a:t></a:r><a:r><a:rPr lang=\"en-GB\"/><a:t>costs</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title><c:autoTitleDeleted val=\"0\"/><c:plotArea><c:layout/><c:barChart><c:barDir val=\"col\"/><c:grouping val=\"clustered\"/><c:varyColors val=\"0\"/>{}{}<c:gapWidth val=\"80\"/><c:axId val=\"111\"/><c:axId val=\"222\"/></c:barChart><c:catAx><c:axId val=\"111\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"b\"/><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"none\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"222\"/><c:crosses val=\"autoZero\"/></c:catAx><c:valAx><c:axId val=\"222\"/><c:scaling><c:orientation val=\"minMax\"/><c:max val=\"9\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"l\"/><c:majorGridlines/><c:numFmt formatCode=\"$#,##0\" sourceLinked=\"0\"/><c:majorTickMark val=\"none\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"111\"/><c:crosses val=\"autoZero\"/><c:crossBetween val=\"between\"/></c:valAx><c:spPr><a:noFill/></c:spPr></c:plotArea><c:legend><c:legendPos val=\"b\"/><c:layout><c:manualLayout><c:x val=\"0.1\"/></c:manualLayout></c:layout><c:overlay val=\"0\"/></c:legend><c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"gap\"/></c:chart><c:externalData r:id=\"rId3\"><c:autoUpdate val=\"0\"/></c:externalData></c:chartSpace>",
        ser(0, "Rev", "112233"),
        ser(1, "Cost", "445566")
    )
}

fn change(args: Value) -> ChartChange {
    ChartChange::from_args(&args).expect("change")
}

fn run(xml: &str, args: Value) -> String {
    change_chart(xml, &change(args)).expect("change chart")
}

fn pos(xml: &str, needle: &str) -> usize {
    xml.find(needle)
        .unwrap_or_else(|| panic!("no {needle} in {xml}"))
}

#[test]
fn every_type_is_reached_from_every_other_and_keeps_names_data_and_colours() {
    // Catches: a type written with elements out of order or another type's leftovers (Office then repairs or drops the
    // chart), a series lost or recoloured on the way, axes missing after a pie, or a type the ribbon can't tick.
    let start = file_chart();
    for from in CHART_TYPES {
        let a = run(&start, json!({ "kind": from }));
        for to in CHART_TYPES {
            let b = run(&a, json!({ "kind": to }));
            let told = describe_chart(&b).expect("describe");
            assert_eq!(told["kind"], *to, "{from} -> {to}");
            assert_eq!(told["title"], "Revenue & costs");
            assert_eq!(b.matches("<c:ser>").count(), 2, "{from} -> {to}");
            for name in ["Rev", "Cost"] {
                assert!(
                    b.contains(&format!("<c:v>{name}</c:v>")),
                    "{from} -> {to}: {name}"
                );
            }
            let round = matches!(*to, "pie" | "doughnut");
            assert_eq!(told["axes"], !round, "{from} -> {to}");
            let parsed = parse_chart_space_xml(&b);
            assert!(
                parsed.issues.is_empty(),
                "{from} -> {to}: {:?}",
                parsed.issues
            );
            // Every axis a plot names is there once.
            for id in b.split("<c:axId val=\"").skip(1) {
                let id = id.split('"').next().unwrap();
                assert!(
                    b.contains(&format!("Ax><c:axId val=\"{id}\"/>")),
                    "{from} -> {to}: axis {id} is missing"
                );
            }
        }
        if !matches!(*from, "pie" | "doughnut") {
            assert!(
                a.contains("112233") && a.contains("445566"),
                "{from} keeps the file's colours"
            );
            assert!(a.contains("$#,##0"), "{from} keeps the value axis format");
        }
        assert!(
            a.contains("<c:externalData r:id=\"rId3\">"),
            "the link to the data stays"
        );
    }
}

#[test]
fn titles_legend_labels_and_gridlines_change_in_place() {
    // Catches: a new title losing the old one's font, `&` breaking the part, an element put where the schema doesn't
    // allow it, a dragged legend that ignores the side picked, or a label setting only some series follow.
    let start = file_chart();
    let xml = run(
        &start,
        json!({
            "title": "Q&A <2026>\nby quarter", "legend": "right", "labels": "value",
            "gridlines": false, "categoryTitle": "Quarter", "valueTitle": "$m",
        }),
    );
    let told = describe_chart(&xml).expect("describe");
    assert_eq!(
        told,
        json!({
            "kind": "column", "title": "Q&A <2026>\nby quarter", "legend": "right", "labels": "value",
            "gridlines": false, "axes": true, "categoryTitle": "Quarter", "valueTitle": "$m",
        })
    );
    assert!(
        xml.contains("sz=\"1800\" b=\"1\""),
        "the title keeps its font"
    );
    assert!(
        !xml.contains("manualLayout"),
        "the legend goes to the side picked"
    );
    assert_eq!(
        xml.matches("<c:dLbls>").count(),
        3,
        "both series and the plot"
    );
    let ser = &xml[pos(&xml, "<c:ser>")..pos(&xml, "</c:ser>")];
    assert!(
        pos(ser, "<c:invertIfNegative") < pos(ser, "<c:dLbls>")
            && pos(ser, "<c:dLbls>") < pos(ser, "<c:cat>")
    );
    let axis = &xml[pos(&xml, "<c:valAx>")..pos(&xml, "</c:valAx>")];
    assert!(
        pos(axis, "<c:axPos") < pos(axis, "<c:title>")
            && pos(axis, "<c:title>") < pos(axis, "<c:numFmt")
    );
    assert!(parse_chart_space_xml(&xml).issues.is_empty());

    let bare = run(
        &xml,
        json!({
            "title": "", "legend": "none", "labels": "none", "gridlines": true, "categoryTitle": "", "valueTitle": "",
        }),
    );
    let told = describe_chart(&bare).expect("describe");
    assert_eq!(
        (&told["title"], &told["legend"], &told["labels"]),
        (&Value::Null, &json!("none"), &json!("none"))
    );
    assert!(
        bare.contains("<c:autoTitleDeleted val=\"1\"/>"),
        "Excel would add the series name as a title"
    );
    assert!(!bare.contains("<c:dLbls>") && !bare.contains("<c:legend>"));
    let back = run(&bare, json!({ "legend": "top", "title": "Back" }));
    assert!(
        pos(&back, "</c:plotArea>") < pos(&back, "<c:legend>")
            && pos(&back, "<c:legend>") < pos(&back, "<c:plotVisOnly")
    );
    assert!(pos(&back, "<c:title>") < pos(&back, "<c:autoTitleDeleted"));
    // What isn't asked about stays byte for byte.
    assert_eq!(run(&start, json!({})), start);
    assert_eq!(run(&start, json!({ "kind": "column" })), start);
}

#[test]
fn labels_take_a_place_the_new_type_allows() {
    // Catches: a line's "above" label place left on columns or slices, where Office reports a damaged file.
    let mut xml = run(&file_chart(), json!({ "kind": "line", "labels": "value" }));
    assert_eq!(xml.matches("<c:dLblPos val=\"t\"/>").count(), 3);
    for (kind, places) in [
        ("column", 0),
        ("scatter", 2),
        ("pie", 0),
        ("combo", 1),
        ("area", 0),
    ] {
        xml = run(&xml, json!({ "kind": kind }));
        assert_eq!(
            xml.matches("<c:dLblPos val=\"t\"/>").count(),
            places,
            "{kind}"
        );
        assert_eq!(xml.matches("<c:dLblPos").count(), places, "{kind}");
        assert_eq!(describe_chart(&xml).expect("describe")["labels"], "value");
    }
}

#[test]
fn a_change_that_makes_no_sense_is_refused() {
    // Catches: an unknown type or side written into the file, or a part in another namespace prefix being mangled.
    for bad in [
        json!({ "kind": "sankey" }),
        json!({ "legend": "middle" }),
        json!({ "labels": "yes" }),
        json!({ "title": "x".repeat(300) }),
    ] {
        assert!(ChartChange::from_args(&bad).is_err(), "{bad}");
    }
    let other = file_chart()
        .replace("<c:", "<q:")
        .replace("</c:", "</q:")
        .replace("xmlns:c=", "xmlns:q=");
    assert!(change_chart(&other, &change(json!({ "legend": "top" })))
        .unwrap_err()
        .starts_with("chart_not_editable"));
}
