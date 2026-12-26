// SPDX-License-Identifier: MIT
//! Room for the words of a chart the view model draws: the title at Office's size, a legend that keeps its own space,
//! and an axis band as wide as its labels. Upstream draws a 12 px title, 80 px legend cells and a 40 px axis band
//! whatever the text says; where that fits, the drawing here is the same as upstream's.

use std::fmt::Write as _;

use nitro_xml_render::chart::label_fit::{
    legend_plan, words_width, wrap_words, LegendPlan, LegendText, LINE,
};

use super::{esc, estimate_text_width, family_css, n, push_text, Text, TextStyle, PX_PER_PT};

/// A title nothing sets a size for, in points.
const TITLE_PT: f64 = 18.0;
/// A title's size over the chart-wide text size.
const TITLE_SCALE: f64 = 1.2;
const TITLE_COLOR: &str = "#1e293b";
/// A bold line is about this much wider than the estimate.
const BOLD: f64 = 1.06;

/// The chart title: its lines and the band they take at the top (`chartTitleBand`).
pub(super) struct Title {
    lines: Vec<String>,
    size: f64,
    family: Option<String>,
    color: Option<String>,
    baseline: f64,
    /// From the chart's top edge to the bottom of the band.
    pub(super) height: f64,
}

impl Title {
    /// `text` over a chart `w` wide whose own text is `chart`; `authored` is the chart-wide `c:txPr`.
    pub(super) fn new(text: &str, w: f64, chart: &TextStyle, authored: Option<&TextStyle>) -> Self {
        let size = PX_PER_PT
            * authored
                .and_then(|s| s.size_pt)
                .map_or(TITLE_PT, |pt| pt * TITLE_SCALE);
        let lines = wrap_words(text, w * 0.85, &mut |t| {
            words_width(t, size, chart.family.as_deref()) * BOLD
        });
        let baseline = 10.8 * PX_PER_PT + size * 0.95;
        let height =
            baseline + (lines.len() - 1) as f64 * size * LINE + size * 0.25 + 3.6 * PX_PER_PT;
        Self {
            lines,
            size,
            family: family_css(&chart.family),
            color: authored.and_then(|s| s.color.clone()),
            baseline,
            height,
        }
    }

    pub(super) fn draw(&self, o: &mut String, w: f64) {
        for (i, line) in self.lines.iter().enumerate() {
            let _ = write!(
                o,
                "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-size=\"{}\" font-weight=\"600\"",
                n(w / 2.0),
                n(self.baseline + i as f64 * self.size * LINE),
                n(self.size)
            );
            if let Some(f) = &self.family {
                let _ = write!(o, " font-family=\"{}\"", esc(f));
            }
            let _ = write!(
                o,
                " fill=\"{}\" data-chart-part=\"title\">{}</text>",
                self.color.as_deref().unwrap_or(TITLE_COLOR),
                esc(line)
            );
        }
    }
}

/// One legend entry: its colour, its text and the key drawn in place of a square.
pub(super) type Entry = (String, String, Option<String>);

enum Cells {
    /// Upstream's fixed cells (`computeChartLegendLayout`): 80 px across, 14 px down.
    Fixed {
        x: f64,
        y: f64,
        down: bool,
    },
    Planned(LegendPlan),
}

/// The legend, laid out before the plot so the plot can leave it its space.
pub(super) struct Legend {
    entries: Vec<Entry>,
    style: TextStyle,
    size: f64,
    cells: Cells,
    pub(super) side: char,
    /// What the plot area gives up on `side`.
    pub(super) reserve: f64,
}

/// Text and rows of upstream's fixed cells that don't touch their neighbours.
const CELL_TEXT_MAX: f64 = 13.4;
const CELL_W: f64 = 80.0;
const CELL_H: f64 = 14.0;

impl Legend {
    /// `(w, h)` is the chart and `top` where its title ends. A pie (`round`) has its side legend
    /// beside its middle.
    pub(super) fn new(
        source: &nitro_xml_opc::chart::ChartLegend,
        style: TextStyle,
        entries: Vec<Entry>,
        (w, h): (f64, f64),
        title: Option<f64>,
        round: bool,
    ) -> Self {
        // Office's default side, too, for a legend that names none.
        let position = source.position.as_deref().unwrap_or("r");
        let side = match position {
            "b" => 'b',
            "t" => 't',
            "l" => 'l',
            _ => 'r',
        };
        // 9 px when nothing styles it, as upstream.
        let size = style.size_pt.map_or(9.0, |p| p * PX_PER_PT);
        let across = matches!(side, 't' | 'b');
        let widest = entries
            .iter()
            .map(|e| estimate_text_width(&e.1, size))
            .fold(0.0, f64::max);
        let count = entries.len() as f64;
        let top = title.unwrap_or(0.0) + 8.0;
        let fixed = size <= CELL_TEXT_MAX
            && !matches!(position, "tr" | "t")
            && !(round && !across)
            && if across {
                widest <= CELL_W - 14.0 && count * CELL_W <= w
            } else {
                widest <= CELL_W - 20.0 && count * CELL_H <= h - top - 24.0
            };
        let overlay = source.overlay == Some(true);
        if fixed {
            let (x, y) = match side {
                'r' => (w - 75.0, top),
                'l' => (4.0, top),
                _ => (w / 2.0, h - 8.0),
            };
            let reserve = if across { 20.0 } else { 80.0 };
            return Self {
                entries,
                style,
                size,
                cells: Cells::Fixed {
                    x,
                    y,
                    down: !across,
                },
                side,
                reserve: if overlay { 0.0 } else { reserve },
            };
        }
        let labels: Vec<String> = entries.iter().map(|e| e.1.clone()).collect();
        let area = (8.0, top, (w - 16.0).max(1.0), (h - top - 6.0).max(1.0));
        let plan = legend_plan(
            &labels,
            position,
            area,
            LegendText::new(size, 13.0 * key_scale(size)),
            &mut |t| words_width(t, size, style.family.as_deref()),
        );
        Self {
            entries,
            style,
            size,
            side,
            reserve: if overlay { 0.0 } else { plan.reserve },
            cells: Cells::Planned(plan),
        }
    }

    /// `appendChartLegendSvg`: a key and the text of each entry.
    pub(super) fn draw(&self, o: &mut String) {
        let fill = self.style.color.clone().unwrap_or_else(|| "#475569".into());
        let family = family_css(&self.style.family);
        let mut entry = |at: (f64, f64), index: usize, lines: &[String], planned: bool| {
            let (color, _, key) = &self.entries[index];
            let _ = write!(
                o,
                "<g class=\"pptxv-chart-legend-item\" transform=\"translate({:.1},{:.1})\">",
                at.0, at.1
            );
            let k = if planned { key_scale(self.size) } else { 1.0 };
            if planned {
                // The key, drawn around y = -2, goes to the middle of the first line, whose baseline is y = 3.
                let _ = write!(
                    o,
                    "<g transform=\"translate(0,{:.2}) scale({k:.3})\">",
                    3.0 - self.size * 0.33 + 2.0 * k
                );
            }
            match key {
                Some(markup) => o.push_str(markup),
                None => {
                    let _ = write!(
                        o,
                        "<rect x=\"0\" y=\"-7\" width=\"10\" height=\"10\" rx=\"2\" fill=\"{color}\"></rect>"
                    );
                }
            }
            if planned {
                o.push_str("</g>");
            }
            for (i, line) in lines.iter().enumerate() {
                push_text(
                    o,
                    &Text {
                        x: if planned {
                            (1300.0 * k).round() / 100.0
                        } else {
                            13.0
                        },
                        y: 3.0 + i as f64 * self.size * LINE,
                        text: line,
                        anchor: "start",
                        size: self.size,
                        fill: &fill,
                        bold: self.style.bold,
                        family: &family,
                        baseline: None,
                    },
                );
            }
            o.push_str("</g>");
        };
        match &self.cells {
            Cells::Fixed { x, y, down } => {
                let count = self.entries.len() as f64;
                for i in 0..self.entries.len() {
                    let at = if *down {
                        (*x, y + i as f64 * CELL_H)
                    } else {
                        (x - count * CELL_W / 2.0 + i as f64 * CELL_W, *y)
                    };
                    entry(at, i, std::slice::from_ref(&self.entries[i].1), false);
                }
            }
            Cells::Planned(plan) => {
                for item in &plan.items {
                    entry((item.x, item.baseline - 3.0), item.index, &item.lines, true);
                }
            }
        }
    }
}

/// How much bigger than upstream's 10 px key the key is drawn beside text of `size`.
fn key_scale(size: f64) -> f64 {
    (size / 14.0).clamp(1.0, 1.6)
}
