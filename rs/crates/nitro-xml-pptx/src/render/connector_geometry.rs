// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/pptx/core/geometry/connector-geometry.ts,
// connector-preset-geometry.ts; changes listed in PROVENANCE.md.

/// Whether the connector preset needs an SVG `<path>` rather than a `<line>`.
pub fn connector_needs_path(shape_type: Option<&str>) -> bool {
    connector_kind(shape_type) != ConnectorKind::Straight
}

/// A straight stroke from the frame's top-left to its bottom-right: `line` and `straightConnector1`.
/// PowerPoint selects these by their two end points and never fills them.
pub fn is_straight_line_preset(shape_type: Option<&str>) -> bool {
    shape_type.is_some_and(|t| {
        t.eq_ignore_ascii_case("line") || t.eq_ignore_ascii_case("straightConnector1")
    })
}

/// Presets drawn as an open stroke (a line or a bent or curved connector), whether the element is a
/// `p:cxnSp` or a `p:sp`. They go through the connector painter: stroke only, never a fill.
pub fn is_open_line_preset(shape_type: Option<&str>) -> bool {
    is_straight_line_preset(shape_type) || shape_type.is_some_and(is_bent_or_curved_preset)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConnectorKind {
    Straight,
    Bent,
    Curved,
}

fn connector_kind(shape_type: Option<&str>) -> ConnectorKind {
    let t = shape_type.unwrap_or("").to_ascii_lowercase();
    if t.contains("bentconnector") {
        ConnectorKind::Bent
    } else if t.contains("curvedconnector") {
        ConnectorKind::Curved
    } else {
        ConnectorKind::Straight
    }
}

fn is_bent_or_curved_preset(shape_type: &str) -> bool {
    let t = shape_type.to_ascii_lowercase();
    if !t.starts_with("bentconnector") && !t.starts_with("curvedconnector") {
        return false;
    }
    let n = t.chars().last().and_then(|c| c.to_digit(10));
    matches!(n, Some(2) | Some(3) | Some(4) | Some(5))
}

fn format_coord(value: f64) -> String {
    format!("{}", (value * 1e12).round() / 1e12)
}

/// The path of a bent or curved connector, as ECMA-376's preset definitions give it (`presetShapeDefinitions.xml`). An
/// adjustment is not held between 0 and 100%: PowerPoint goes outside the box to lead a connector around its shapes.
fn connector_path(
    shape_type: &str,
    (w, h): (f64, f64),
    adjustments: Option<&crate::slide::ShapeAdjustments>,
    (flip_h, flip_v): (bool, bool),
) -> Option<String> {
    let adj = |name: &str| {
        let own = adjustments.and_then(|a| a.get(name).copied());
        own.filter(|v| v.is_finite()).unwrap_or(50_000.0) / 100_000.0
    };
    let mid = |a: f64, b: f64| (a + b) / 2.0;
    let kind = shape_type.to_ascii_lowercase();
    let (command, points) = match kind.as_str() {
        "bentconnector2" => ("L", vec![(w, 0.0), (w, h)]),
        "bentconnector3" => {
            let x = w * adj("adj1");
            ("L", vec![(x, 0.0), (x, h), (w, h)])
        }
        "bentconnector4" => {
            let (x, y) = (w * adj("adj1"), h * adj("adj2"));
            ("L", vec![(x, 0.0), (x, y), (w, y), (w, h)])
        }
        "bentconnector5" => {
            let (x1, y, x3) = (w * adj("adj1"), h * adj("adj2"), w * adj("adj3"));
            ("L", vec![(x1, 0.0), (x1, y), (x3, y), (x3, h), (w, h)])
        }
        "curvedconnector2" => ("C", vec![(w / 2.0, 0.0), (w, h / 2.0), (w, h)]),
        "curvedconnector3" => {
            let x = w * adj("adj1");
            let points = vec![
                (x / 2.0, 0.0),
                (x, h / 4.0),
                (x, h / 2.0),
                (x, h * 0.75),
                (mid(x, w), h),
                (w, h),
            ];
            ("C", points)
        }
        "curvedconnector4" => {
            let (x2, y4) = (w * adj("adj1"), h * adj("adj2"));
            let (x3, y1) = (mid(w, x2), y4 / 2.0);
            let points = vec![
                (x2 / 2.0, 0.0),
                (x2, y1 / 2.0),
                (x2, y1),
                (x2, mid(y1, y4)),
                (mid(x2, x3), y4),
                (x3, y4),
                (mid(x3, w), y4),
                (w, mid(h, y4)),
                (w, h),
            ];
            ("C", points)
        }
        "curvedconnector5" => {
            let (x3, y4, x6) = (w * adj("adj1"), h * adj("adj2"), w * adj("adj3"));
            let (x1, y1, y5) = (mid(x3, x6), y4 / 2.0, mid(h, y4));
            let points = vec![
                (x3 / 2.0, 0.0),
                (x3, y1 / 2.0),
                (x3, y1),
                (x3, mid(y1, y4)),
                (mid(x3, x1), y4),
                (x1, y4),
                (mid(x6, x1), y4),
                (x6, mid(y5, y4)),
                (x6, y5),
                (x6, mid(y5, h)),
                (mid(x6, w), h),
                (w, h),
            ];
            ("C", points)
        }
        _ => return None,
    };
    let point = |(x, y): (f64, f64)| {
        let x = if flip_h { w - x } else { x };
        let y = if flip_v { h - y } else { y };
        format!("{} {}", format_coord(x), format_coord(y))
    };
    let mut d = format!("M {}", point((0.0, 0.0)));
    for group in points.chunks(if command == "C" { 3 } else { 1 }) {
        d.push_str(&format!(" {command}"));
        for p in group {
            d.push(' ');
            d.push_str(&point(*p));
        }
    }
    Some(d)
}

pub struct ConnectorStrokeGeometry {
    /// SVG fragment: either `<line .../>` or `<path d="..." .../>`.
    pub markup: String,
}

/// Build connector stroke geometry from element box and xfrm flips (upstream `getConnectorPathGeometry`).
#[allow(clippy::too_many_arguments)]
pub fn connector_stroke_geometry(
    shape_type: Option<&str>,
    width: f64,
    height: f64,
    adjustments: Option<&crate::slide::ShapeAdjustments>,
    flip_h: bool,
    flip_v: bool,
    stroke: &str,
    stroke_width: f64,
    stroke_dash: Option<&str>,
) -> ConnectorStrokeGeometry {
    let w = if width.is_finite() && width > 0.0 {
        width
    } else {
        0.0
    };
    let h = if height.is_finite() && height > 0.0 {
        height
    } else {
        0.0
    };
    let start_x = if flip_h { w } else { 0.0 };
    let start_y = if flip_v { h } else { 0.0 };
    let end_x = if flip_h { 0.0 } else { w };
    let end_y = if flip_v { 0.0 } else { h };

    let dash_attr = super::stroke_dash::svg_stroke_dasharray(stroke_dash, stroke_width)
        .map(|da| format!(" stroke-dasharray=\"{}\"", xml_escape_attr(&da)))
        .unwrap_or_default();
    let stroke_attrs = format!(
        "fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"{}",
        xml_escape_attr(stroke),
        stroke_width,
        dash_attr
    );

    if let Some(st) = shape_type {
        if is_bent_or_curved_preset(st) {
            if let Some(path_d) = connector_path(st, (w, h), adjustments, (flip_h, flip_v)) {
                let markup = format!(
                    "<path d=\"{}\" {}/>",
                    xml_escape_attr(&path_d),
                    stroke_attrs
                );
                return ConnectorStrokeGeometry { markup };
            }
        }
    }

    if connector_needs_path(shape_type) {
        let path_d = format!(
            "M {} {} L {} {}",
            format_coord(start_x),
            format_coord(start_y),
            format_coord(end_x),
            format_coord(end_y)
        );
        let markup = format!(
            "<path d=\"{}\" {}/>",
            xml_escape_attr(&path_d),
            stroke_attrs
        );
        return ConnectorStrokeGeometry { markup };
    }

    let markup = format!(
        "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" {}/>",
        format_coord(start_x),
        format_coord(start_y),
        format_coord(end_x),
        format_coord(end_y),
        stroke_attrs
    );
    ConnectorStrokeGeometry { markup }
}

fn xml_escape_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}
