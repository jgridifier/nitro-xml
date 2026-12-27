// SPDX-License-Identifier: MIT
//! Bent and curved connectors of a file (#1267).
mod common;

use common::{deck_with, painted};

fn connector(prst: &str, adj: &str, size: (i64, i64)) -> String {
    format!(
        r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="4" name="Elbow Connector 3"/><p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm><a:off x="914400" y="914400"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="{prst}"><a:avLst>{adj}</a:avLst></a:prstGeom><a:ln w="12700"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></a:ln></p:spPr></p:cxnSp>"#,
        size.0, size.1
    )
}

/// The `d` of the painted connector's path.
fn path(prst: &str, adj: &str, size: (i64, i64)) -> String {
    let all = painted(&deck_with(&connector(prst, adj, size)));
    let svg = &all
        .iter()
        .find(|e| e.text.contains("<path"))
        .expect("a path")
        .text;
    let d = &svg[svg.find("d=\"").expect("d") + 3..];
    d[..d.find('"').expect("end")].to_owned()
}

#[test]
fn catches_a_bent_connector_turning_in_the_middle_whatever_the_file_says() {
    // Catches: `a:avLst` of a bent or curved connector not read, so an elbow PowerPoint draws at 20% of the width is
    // drawn halfway, through the boxes it goes around.
    let size = (1_905_000, 952_500); // 200 by 100 px
    assert!(path("bentConnector3", "", size).contains("100 0"));
    let at = path(
        "bentConnector3",
        r#"<a:gd name="adj1" fmla="val 20000"/>"#,
        size,
    );
    assert!(at.contains("40 0") && at.contains("40 100"), "{at}");
    // Around the outside: a negative value turns left of the start.
    let around = path(
        "bentConnector3",
        r#"<a:gd name="adj1" fmla="val -10000"/>"#,
        size,
    );
    assert!(around.contains("-20 0"), "{around}");
    let curved = path(
        "curvedConnector3",
        r#"<a:gd name="adj1" fmla="val 20000"/>"#,
        size,
    );
    assert_ne!(curved, path("curvedConnector3", "", size));
}

#[test]
fn catches_a_level_bent_connector_drawn_with_a_step() {
    // Catches: a bent connector between two points at the same height stretched to 1 px high, which draws a step in it.
    let d = path("bentConnector3", "", (1_905_000, 0));
    let ys: Vec<f64> = d
        .split_whitespace()
        .filter_map(|t| t.parse::<f64>().ok())
        .skip(1)
        .step_by(2)
        .collect();
    assert!(!ys.is_empty() && ys.iter().all(|y| *y == 0.0), "{d}");
}
