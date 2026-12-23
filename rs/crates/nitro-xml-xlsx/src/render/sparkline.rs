// SPDX-License-Identifier: MIT
//! A sparkline inside its cell (#1466): one SVG behind the cell's text, drawn from the unit-box layout of
//! [`crate::view::sparkline_view`].

use std::fmt::Write;

use crate::write::xml_out::escape_attr;

use crate::view::sparkline_view::SparklineView;

/// Space kept free on each side of the cell, in pixels at 100%.
const INSET: f64 = 3.0;

fn num(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The SVG's content for a cell of `w` by `h` pixels; `scale` is the zoom (1 at 100%).
pub fn body(view: &SparklineView, w: f64, h: f64, scale: f64) -> String {
    let inset = INSET * scale;
    // A marker or a thick line at the edge stays inside the cell.
    let line = (view.line_weight_pt * 96.0 / 72.0 * scale).max(0.5);
    let dot = (line * 1.6).max(1.6 * scale);
    let pad = if view.columns.is_empty() {
        inset
            + if view.markers.is_empty() {
                line / 2.0
            } else {
                dot
            }
    } else {
        inset
    };
    let (iw, ih) = ((w - 2.0 * pad).max(1.0), (h - 2.0 * pad).max(1.0));
    let x = |v: f64| num(pad + v * iw);
    let y = |v: f64| num(pad + v * ih);
    let mut out = String::new();
    for c in &view.columns {
        // The smallest column still shows.
        let height = (c.h * ih).max(1.0);
        let top = pad + c.y * ih
            - if c.h * ih < 1.0 && c.y > 0.5 {
                1.0
            } else {
                0.0
            };
        let _ = write!(
            out,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\"/>",
            x(c.x),
            num(top),
            num(c.w * iw),
            num(height),
            escape_attr(&c.color)
        );
    }
    if let Some(axis) = &view.axis {
        let _ = write!(
            out,
            "<path d=\"M{} {}H{}\" stroke=\"{}\" stroke-width=\"{}\"/>",
            x(0.0),
            y(axis.y),
            x(1.0),
            escape_attr(&axis.color),
            num(scale.max(0.5))
        );
    }
    for segment in &view.lines {
        let mut d = String::new();
        for (i, p) in segment.iter().enumerate() {
            let _ = write!(d, "{}{} {}", if i == 0 { 'M' } else { 'L' }, x(p.x), y(p.y));
        }
        // One lone value has no line to draw: a dot of the line's width stands for it.
        if segment.len() == 1 {
            d.push_str("h0.01");
        }
        let _ = write!(
            out,
            "<path d=\"{d}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{}\" stroke-linejoin=\"round\" stroke-linecap=\"round\"/>",
            escape_attr(&view.color),
            num(line)
        );
    }
    for m in &view.markers {
        let _ = write!(
            out,
            "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{}\"/>",
            x(m.x),
            y(m.y),
            num(dot),
            escape_attr(&m.color)
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::sparkline_view::{
        SparklineColumnView, SparklineMarkerView, SparklinePointView,
    };

    fn view() -> SparklineView {
        SparklineView {
            type_: "line".into(),
            color: "#376092".into(),
            line_weight_pt: 0.75,
            lines: Vec::new(),
            markers: Vec::new(),
            columns: Vec::new(),
            axis: None,
        }
    }

    #[test]
    fn catches_a_sparkline_that_leaves_its_cell_or_loses_a_small_value() {
        // Catches: points drawn past the cell's edge at any zoom, and a column too low to be seen.
        let mut line = view();
        line.lines = vec![vec![
            SparklinePointView { x: 0.0, y: 1.0 },
            SparklinePointView { x: 1.0, y: 0.0 },
        ]];
        line.markers = vec![SparklineMarkerView {
            x: 1.0,
            y: 0.0,
            color: "#D00000".into(),
        }];
        let svg = body(&line, 64.0, 20.0, 1.0);
        let d = svg.split("d=\"").nth(1).unwrap().split('"').next().unwrap();
        for n in d
            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .filter(|n| !n.is_empty())
        {
            assert!((0.0..=64.0).contains(&n.parse::<f64>().unwrap()), "{d}");
        }
        assert!(svg.contains("<circle") && svg.contains("#D00000"));
        let mut cols = view();
        cols.columns = vec![SparklineColumnView {
            x: 0.0,
            y: 0.99,
            w: 0.1,
            h: 0.001,
            color: "#000".into(),
        }];
        assert!(body(&cols, 64.0, 20.0, 1.0).contains("height=\"1\""));
    }
}
