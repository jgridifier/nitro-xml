// SPDX-License-Identifier: MIT
//! The Shapes gallery (Home > Shapes, Insert > Shape): PowerPoint's categories, each preset with its PowerPoint name and
//! an icon drawn from the preset's own geometry (the same evaluator the slide renderer paints with).
//!
//! `addShape` accepts every preset the geometry table holds, so what the gallery lists is decided here by what the
//! renderer draws as the preset itself. The table has presets the painter still draws as something else (the snipped and
//! single-corner-rounded rectangles go through the round-rect radius, `can` through a rounded box) or draws open (arcs,
//! brackets, connectors); those are left out until the painter draws them.

use std::sync::LazyLock;

use nitro_xml_opc::drawingml::evaluate_preset_shape;
use serde_json::{json, Value};

/// One gallery category: its heading, the box its icons are evaluated in, and `(a:prstGeom preset, PowerPoint name)`.
struct Category {
    name: &'static str,
    /// Width and height the icon geometry is evaluated at (the icon scales to fit).
    size: (f64, f64),
    shapes: &'static [(&'static str, &'static str)],
}

const CATEGORIES: &[Category] = &[
    // Lines: the painter strokes a `line` preset (#1246). The arrow lines wait for the edit model to write a:headEnd/a:tailEnd.
    Category {
        name: "Lines",
        size: (100.0, 100.0),
        shapes: &[("line", "Line")],
    },
    Category {
        name: "Rectangles",
        size: (100.0, 70.0),
        shapes: &[
            ("rect", "Rectangle"),
            ("roundRect", "Rectangle: Rounded Corners"),
        ],
    },
    Category {
        name: "Basic Shapes",
        size: (100.0, 100.0),
        shapes: &[
            ("ellipse", "Oval"),
            ("triangle", "Isosceles Triangle"),
            ("rtTriangle", "Right Triangle"),
            ("parallelogram", "Parallelogram"),
            ("trapezoid", "Trapezoid"),
            ("diamond", "Diamond"),
            ("pentagon", "Regular Pentagon"),
            ("hexagon", "Hexagon"),
            ("heptagon", "Heptagon"),
            ("octagon", "Octagon"),
            ("decagon", "Decagon"),
            ("dodecagon", "Dodecagon"),
            ("pie", "Partial Circle"),
            ("chord", "Chord"),
            ("teardrop", "Teardrop"),
            ("frame", "Frame"),
            ("halfFrame", "Half Frame"),
            ("corner", "L-Shape"),
            ("diagStripe", "Diagonal Stripe"),
            ("plus", "Cross"),
            ("plaque", "Plaque"),
            ("cube", "Cube"),
            ("bevel", "Bevel"),
            ("donut", "Donut"),
            ("noSmoking", "No Symbol"),
            ("blockArc", "Block Arc"),
            ("foldedCorner", "Folded Corner"),
            ("smileyFace", "Smiley Face"),
            ("heart", "Heart"),
            ("lightningBolt", "Lightning Bolt"),
            ("sun", "Sun"),
            ("moon", "Moon"),
            ("cloud", "Cloud"),
        ],
    },
    Category {
        name: "Block Arrows",
        size: (100.0, 100.0),
        shapes: &[
            ("rightArrow", "Arrow: Right"),
            ("leftArrow", "Arrow: Left"),
            ("upArrow", "Arrow: Up"),
            ("downArrow", "Arrow: Down"),
            ("leftRightArrow", "Arrow: Left-Right"),
            ("upDownArrow", "Arrow: Up-Down"),
            ("quadArrow", "Arrow: Quad"),
            ("leftRightUpArrow", "Arrow: Left-Right-Up"),
            ("bentArrow", "Arrow: Bent"),
            ("uturnArrow", "Arrow: U-Turn"),
            ("leftUpArrow", "Arrow: Left-Up"),
            ("bentUpArrow", "Arrow: Bent-Up"),
            ("curvedRightArrow", "Arrow: Curved Right"),
            ("curvedLeftArrow", "Arrow: Curved Left"),
            ("curvedUpArrow", "Arrow: Curved Up"),
            ("curvedDownArrow", "Arrow: Curved Down"),
            ("stripedRightArrow", "Arrow: Striped Right"),
            ("notchedRightArrow", "Arrow: Notched Right"),
            ("homePlate", "Arrow: Pentagon"),
            ("chevron", "Arrow: Chevron"),
            ("rightArrowCallout", "Arrow: Right with Callout"),
            ("leftArrowCallout", "Arrow: Left with Callout"),
            ("upArrowCallout", "Arrow: Up with Callout"),
            ("downArrowCallout", "Arrow: Down with Callout"),
            ("leftRightArrowCallout", "Arrow: Left-Right with Callout"),
            ("upDownArrowCallout", "Arrow: Up-Down with Callout"),
            ("quadArrowCallout", "Arrow: Quad with Callout"),
            ("circularArrow", "Arrow: Circular"),
        ],
    },
    Category {
        name: "Equation Shapes",
        size: (100.0, 100.0),
        shapes: &[
            ("mathPlus", "Plus Sign"),
            ("mathMinus", "Minus Sign"),
            ("mathMultiply", "Multiplication Sign"),
            ("mathDivide", "Division Sign"),
            ("mathEqual", "Equal Sign"),
            ("mathNotEqual", "Not Equal"),
        ],
    },
    Category {
        name: "Flowchart",
        size: (100.0, 70.0),
        shapes: &[
            ("flowChartProcess", "Flowchart: Process"),
            ("flowChartAlternateProcess", "Flowchart: Alternate Process"),
            ("flowChartDecision", "Flowchart: Decision"),
            ("flowChartInputOutput", "Flowchart: Data"),
            (
                "flowChartPredefinedProcess",
                "Flowchart: Predefined Process",
            ),
            ("flowChartInternalStorage", "Flowchart: Internal Storage"),
            ("flowChartDocument", "Flowchart: Document"),
            ("flowChartMultidocument", "Flowchart: Multidocument"),
            ("flowChartTerminator", "Flowchart: Terminator"),
            ("flowChartPreparation", "Flowchart: Preparation"),
            ("flowChartManualInput", "Flowchart: Manual Input"),
            ("flowChartManualOperation", "Flowchart: Manual Operation"),
            ("flowChartConnector", "Flowchart: Connector"),
            ("flowChartOffpageConnector", "Flowchart: Off-page Connector"),
            ("flowChartPunchedCard", "Flowchart: Card"),
            ("flowChartPunchedTape", "Flowchart: Punched Tape"),
            ("flowChartSummingJunction", "Flowchart: Summing Junction"),
            ("flowChartOr", "Flowchart: Or"),
            ("flowChartCollate", "Flowchart: Collate"),
            ("flowChartSort", "Flowchart: Sort"),
            ("flowChartExtract", "Flowchart: Extract"),
            ("flowChartMerge", "Flowchart: Merge"),
            ("flowChartOnlineStorage", "Flowchart: Stored Data"),
            ("flowChartDelay", "Flowchart: Delay"),
            (
                "flowChartMagneticTape",
                "Flowchart: Sequential Access Storage",
            ),
            ("flowChartMagneticDisk", "Flowchart: Magnetic Disk"),
            ("flowChartMagneticDrum", "Flowchart: Direct Access Storage"),
            ("flowChartDisplay", "Flowchart: Display"),
        ],
    },
    Category {
        name: "Stars and Banners",
        size: (100.0, 100.0),
        shapes: &[
            ("irregularSeal1", "Explosion: 8 Points"),
            ("irregularSeal2", "Explosion: 14 Points"),
            ("star4", "Star: 4 Points"),
            ("star5", "Star: 5 Points"),
            ("star6", "Star: 6 Points"),
            ("star7", "Star: 7 Points"),
            ("star8", "Star: 8 Points"),
            ("star10", "Star: 10 Points"),
            ("star12", "Star: 12 Points"),
            ("star16", "Star: 16 Points"),
            ("star24", "Star: 24 Points"),
            ("star32", "Star: 32 Points"),
            ("ribbon2", "Banner: Ribbon Tilted Up"),
            ("ribbon", "Banner: Ribbon Tilted Down"),
            ("ellipseRibbon2", "Banner: Curved and Tilted Up"),
            ("ellipseRibbon", "Banner: Curved and Tilted Down"),
            ("verticalScroll", "Scroll: Vertical"),
            ("horizontalScroll", "Scroll: Horizontal"),
            ("wave", "Wave"),
            ("doubleWave", "Double Wave"),
        ],
    },
    Category {
        name: "Callouts",
        size: (100.0, 70.0),
        shapes: &[
            ("wedgeRectCallout", "Speech Bubble: Rectangle"),
            (
                "wedgeRoundRectCallout",
                "Speech Bubble: Rectangle with Corners Rounded",
            ),
            ("wedgeEllipseCallout", "Speech Bubble: Oval"),
            ("cloudCallout", "Thought Bubble: Cloud"),
            ("borderCallout1", "Callout: Line"),
            ("borderCallout2", "Callout: Bent Line"),
            ("borderCallout3", "Callout: Double Bent Line"),
        ],
    },
    Category {
        name: "Action Buttons",
        size: (100.0, 100.0),
        shapes: &[
            (
                "actionButtonBackPrevious",
                "Action Button: Go Back or Previous",
            ),
            (
                "actionButtonForwardNext",
                "Action Button: Go Forward or Next",
            ),
            ("actionButtonBeginning", "Action Button: Go to Beginning"),
            ("actionButtonEnd", "Action Button: Go to End"),
            ("actionButtonHome", "Action Button: Go Home"),
            ("actionButtonInformation", "Action Button: Information"),
            ("actionButtonReturn", "Action Button: Return"),
            ("actionButtonMovie", "Action Button: Movie"),
            ("actionButtonDocument", "Action Button: Document"),
            ("actionButtonSound", "Action Button: Sound"),
            ("actionButtonHelp", "Action Button: Help"),
            ("actionButtonBlank", "Action Button: Custom"),
        ],
    },
];

/// Round every number in an SVG path to one decimal: the evaluator prints full `f64`s, and an icon needs no more.
fn compact_path(d: &str) -> String {
    d.split_whitespace()
        .map(|token| match token.parse::<f64>() {
            Ok(n) => {
                let s = format!("{n:.1}");
                s.strip_suffix(".0").map_or(s.clone(), str::to_owned)
            }
            Err(_) => token.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The icon for one preset, or `None` when the evaluator has no geometry for it, draws nothing, or only an open line
/// (a preset the slide renderer would paint as an empty or unfilled shape).
fn icon_svg(preset: &str, (w, h): (f64, f64)) -> Option<String> {
    // A line is open by nature: its icon is the diagonal stroke the slide paints, not a closed outline.
    if preset == "line" {
        return Some(format!(
            "<svg viewBox=\"-4 -4 {} {}\" aria-hidden=\"true\" focusable=\"false\"><path d=\"M0 0L{w} {h}\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"5\" stroke-linecap=\"round\"/></svg>",
            w + 8.0,
            h + 8.0
        ));
    }
    let eval = evaluate_preset_shape(preset, w, h, None)?;
    if eval.svg_path.is_empty() || eval.fill_none {
        return None;
    }
    let mut body = String::new();
    for path in eval.paths.iter().filter(|p| !p.d.is_empty()) {
        let fill = match path.fill.as_deref() {
            Some("none") => " fill=\"none\"",
            Some("darken") | Some("darkenLess") => " fill=\"currentColor\" fill-opacity=\"0.5\"",
            Some("lighten") | Some("lightenLess") => " fill=\"currentColor\" fill-opacity=\"0.12\"",
            _ => " fill=\"currentColor\" fill-opacity=\"0.25\"",
        };
        let stroke = if path.stroke == Some(false) {
            " stroke=\"none\""
        } else {
            " stroke=\"currentColor\" stroke-width=\"5\" stroke-linejoin=\"round\" stroke-linecap=\"round\""
        };
        body.push_str(&format!(
            "<path d=\"{}\"{fill}{stroke}/>",
            compact_path(&path.d)
        ));
    }
    Some(format!(
        "<svg viewBox=\"-4 -4 {} {}\" aria-hidden=\"true\" focusable=\"false\">{body}</svg>",
        w + 8.0,
        h + 8.0
    ))
}

fn build() -> (Value, usize) {
    let mut dropped = 0;
    let categories: Vec<Value> = CATEGORIES
        .iter()
        .map(|category| {
            let shapes: Vec<Value> = category
                .shapes
                .iter()
                .filter_map(|(preset, name)| {
                    let svg = icon_svg(preset, category.size);
                    if svg.is_none() {
                        dropped += 1;
                    }
                    svg.map(|svg| json!({ "prst": preset, "name": name, "svg": svg }))
                })
                .collect();
            json!({ "name": category.name, "shapes": shapes })
        })
        .collect();
    (json!({ "categories": categories }), dropped)
}

static GALLERY: LazyLock<(String, usize)> = LazyLock::new(|| {
    let (value, dropped) = build();
    (value.to_string(), dropped)
});

/// The gallery as JSON, `{"categories":[{"name","shapes":[{"prst","name","svg"}]}]}`, built once per process. Presets the
/// engine cannot draw are left out, so every entry can be inserted with `insert.shape`.
pub fn gallery_json() -> &'static str {
    &GALLERY.0
}

/// Every preset the gallery offers, in gallery order.
pub fn gallery_presets() -> impl Iterator<Item = &'static str> {
    CATEGORIES
        .iter()
        .flat_map(|category| category.shapes.iter().map(|(preset, _)| *preset))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catches_gallery_entry_the_renderer_cannot_draw_or_would_draw_as_another_shape() {
        // Catches: a gallery preset that is misspelt, has no evaluator geometry, or is one the painter draws as another
        // shape (snipped corners as round corners, `can` as a rounded box), so the icon promises
        // a shape the slide lacks.
        assert_eq!(GALLERY.1, 0, "a gallery preset has no drawable geometry");
        let mut seen = HashSet::new();
        for category in CATEGORIES {
            for (preset, name) in category.shapes {
                assert!(seen.insert(*preset), "{preset} listed twice");
                assert!(!name.is_empty());
                let lower = preset.to_ascii_lowercase();
                assert!(
                    !matches!(
                        lower.as_str(),
                        "round1rect"
                            | "round2samerect"
                            | "round2diagrect"
                            | "sniproundrect"
                            | "snip1rect"
                            | "snip2diagrect"
                            | "snip2samerect"
                            | "can"
                            | "cylinder"
                    ),
                    "{preset} is painted as a different shape"
                );
                assert_eq!(
                    nitro_xml_opc::drawingml::canonical_preset_name(preset),
                    Some(*preset),
                    "{preset} is not the table spelling"
                );
            }
        }
    }

    #[test]
    fn catches_gallery_json_missing_a_powerpoint_category() {
        // Catches: a category dropped or reordered, so the gallery no longer reads like PowerPoint's.
        let value: Value = serde_json::from_str(gallery_json()).expect("json");
        let names: Vec<&str> = value["categories"]
            .as_array()
            .expect("categories")
            .iter()
            .map(|c| c["name"].as_str().expect("name"))
            .collect();
        assert_eq!(
            names,
            [
                "Lines",
                "Rectangles",
                "Basic Shapes",
                "Block Arrows",
                "Equation Shapes",
                "Flowchart",
                "Stars and Banners",
                "Callouts",
                "Action Buttons"
            ]
        );
    }
}
