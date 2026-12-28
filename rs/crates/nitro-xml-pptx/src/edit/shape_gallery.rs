// SPDX-License-Identifier: MIT
//! The Shapes gallery (Home > Shapes, Insert > Shape): PowerPoint's categories, each preset with its PowerPoint name and
//! an icon drawn from the preset's own geometry (the same evaluator the slide renderer paints with).
//!
//! `addShape` accepts every preset the geometry table holds; the gallery lists the ones PowerPoint's own gallery has.

use std::sync::LazyLock;

use nitro_xml_opc::drawingml::evaluate_preset_shape;
use serde_json::{json, Value};

use super::line_end::LineEnd;
use super::shapes::OUTLINE_PRESETS;

/// One gallery category: its heading, the box its icons are evaluated in, and `(a:prstGeom preset, PowerPoint name)`.
struct Category {
    name: &'static str,
    /// Width and height the icon geometry is evaluated at (the icon scales to fit).
    size: (f64, f64),
    shapes: &'static [(&'static str, &'static str)],
}

const CATEGORIES: &[Category] = &[
    // Lines, in PowerPoint's order: Line, Arrow, Double Arrow (a straight connector with triangle ends, see
    // `ARROW_LINES`). The bent and curved connectors follow once they have handles and a hit test.
    Category {
        name: "Lines",
        size: (100.0, 100.0),
        shapes: &[
            ("line", "Line"),
            ("arrow", "Arrow"),
            ("doubleArrow", "Double Arrow"),
        ],
    },
    Category {
        name: "Rectangles",
        size: (100.0, 70.0),
        shapes: &[
            ("rect", "Rectangle"),
            ("roundRect", "Rectangle: Rounded Corners"),
            ("snip1Rect", "Rectangle: Single Corner Snipped"),
            ("snip2SameRect", "Rectangle: Top Corners Snipped"),
            ("snip2DiagRect", "Rectangle: Diagonal Corners Snipped"),
            (
                "snipRoundRect",
                "Rectangle: Top Corners, One Rounded and One Snipped",
            ),
            ("round1Rect", "Rectangle: Single Corner Rounded"),
            ("round2SameRect", "Rectangle: Top Corners Rounded"),
            ("round2DiagRect", "Rectangle: Diagonal Corners Rounded"),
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
            ("can", "Cylinder"),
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
            ("arc", "Arc"),
            ("bracketPair", "Double Bracket"),
            ("bracePair", "Double Brace"),
            ("leftBracket", "Left Bracket"),
            ("rightBracket", "Right Bracket"),
            ("leftBrace", "Left Brace"),
            ("rightBrace", "Right Brace"),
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

/// Gallery entries that are a line with arrowheads, not a preset of their own: `(id, arrowhead at the start too)`.
/// PowerPoint inserts them as a straight connector (`straightConnector1`) with a triangle `a:tailEnd`, and for the double
/// arrow a triangle `a:headEnd` as well, both at its default width and length.
const ARROW_LINES: &[(&str, bool)] = &[("arrow", false), ("doubleArrow", true)];
const ARROW_LINE_PRESET: &str = "straightConnector1";

/// The `a:prstGeom` preset a gallery entry inserts: the entry itself, or the straight connector an arrow entry is.
pub fn entry_preset(id: &str) -> &str {
    if ARROW_LINES.iter().any(|(arrow, _)| *arrow == id) {
        ARROW_LINE_PRESET
    } else {
        id
    }
}

/// The `(headEnd, tailEnd)` a gallery entry inserts with: none for a plain preset.
pub fn entry_ends(id: &str) -> (Option<LineEnd>, Option<LineEnd>) {
    match ARROW_LINES.iter().find(|(arrow, _)| *arrow == id) {
        Some((_, both)) => (both.then(LineEnd::triangle), Some(LineEnd::triangle())),
        None => (None, None),
    }
}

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
fn icon_svg(preset: &str, size: (f64, f64)) -> Option<String> {
    // In a square these have no shaft or arm left to see.
    let (w, h) = match preset {
        "leftRightArrow" => (100.0, 50.0),
        "upDownArrow" => (50.0, 100.0),
        "leftBracket" | "rightBracket" | "leftBrace" | "rightBrace" => (30.0, 100.0),
        _ => size,
    };
    let outline_only = OUTLINE_PRESETS.contains(&preset);
    // A line is open by nature: its icon is the diagonal stroke the slide paints, not a closed outline.
    if preset == "line" || ARROW_LINES.iter().any(|(arrow, _)| *arrow == preset) {
        let (head, tail) = entry_ends(preset);
        // A triangle 22 long and 18 wide on the 45 degree stroke of the 100 x 100 icon, tip on the end point.
        let mut heads = String::new();
        if tail.is_some() {
            heads.push_str("<path d=\"M100 100L78.1 90.8L90.8 78.1Z\" fill=\"currentColor\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linejoin=\"round\"/>");
        }
        if head.is_some() {
            heads.push_str("<path d=\"M0 0L21.9 9.2L9.2 21.9Z\" fill=\"currentColor\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linejoin=\"round\"/>");
        }
        return Some(format!(
            "<svg viewBox=\"-4 -4 {} {}\" aria-hidden=\"true\" focusable=\"false\"><path d=\"M0 0L{w} {h}\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"5\" stroke-linecap=\"round\"/>{heads}</svg>",
            w + 8.0,
            h + 8.0
        ));
    }
    let eval = evaluate_preset_shape(preset, w, h, None)?;
    if eval.svg_path.is_empty() || eval.fill_none {
        return None;
    }
    let mut body = String::new();
    let drawn = eval
        .paths
        .iter()
        .filter(|p| !p.d.is_empty() && !(outline_only && p.is_filled()));
    for path in drawn {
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
    // A callout's pointer reaches below its box, and the leader of a line callout to its left.
    let left = if preset.starts_with("borderCallout") {
        52.0
    } else {
        4.0
    };
    let below = if preset.contains("Callout") && !preset.contains("Arrow") {
        16.0
    } else {
        4.0
    };
    Some(format!(
        "<svg viewBox=\"-{left} -4 {} {}\" aria-hidden=\"true\" focusable=\"false\">{body}</svg>",
        left + w + 4.0,
        h + 4.0 + below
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
                .filter_map(|(id, name)| {
                    let svg = icon_svg(id, category.size);
                    if svg.is_none() {
                        dropped += 1;
                    }
                    // `id` names the tile, `prst` the preset it inserts; an arrow line also says which ends carry a head.
                    svg.map(|svg| {
                        let mut entry =
                            json!({ "id": id, "prst": entry_preset(id), "name": name, "svg": svg });
                        let (head, tail) = entry_ends(id);
                        for (key, end) in [("headEnd", head), ("tailEnd", tail)] {
                            if let Some(end) = end {
                                entry[key] = serde_json::to_value(end).expect("a line end is json");
                            }
                        }
                        entry
                    })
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

/// The gallery as JSON, `{"categories":[{"name","shapes":[{"id","prst","name","svg","headEnd"?,"tailEnd"?}]}]}`, built once
/// per process. Presets the engine cannot draw are left out, so every entry can be inserted with `insert.shape` (the
/// entry's `prst`, plus its `headEnd` and `tailEnd` when it has them).
pub fn gallery_json() -> &'static str {
    &GALLERY.0
}

/// The gallery's name of a preset (`rightArrow` is "Arrow: Right").
pub fn preset_label(preset: &str) -> Option<&'static str> {
    let mut all = CATEGORIES.iter().flat_map(|category| category.shapes);
    all.find(|(id, _)| *id == preset).map(|(_, label)| *label)
}

/// Every entry the gallery offers, in gallery order, as `(id, preset to insert)`.
pub fn gallery_presets() -> impl Iterator<Item = (&'static str, &'static str)> {
    CATEGORIES.iter().flat_map(|category| {
        category
            .shapes
            .iter()
            .map(|(id, _)| (*id, entry_preset(id)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catches_gallery_entry_the_renderer_cannot_draw() {
        // Catches: a gallery preset that is misspelt or has no evaluator geometry.
        assert_eq!(GALLERY.1, 0, "a gallery preset has no drawable geometry");
        let mut seen = HashSet::new();
        for category in CATEGORIES {
            for (preset, name) in category.shapes {
                assert!(seen.insert(*preset), "{preset} listed twice");
                assert!(!name.is_empty());
                let inserted = entry_preset(preset);
                assert_eq!(
                    nitro_xml_opc::drawingml::canonical_preset_name(inserted),
                    Some(inserted),
                    "{preset} is not the table spelling"
                );
            }
        }
    }

    #[test]
    fn catches_arrow_lines_missing_or_misordered_or_with_the_wrong_heads() {
        // Catches: the Lines row not reading Line, Arrow, Double Arrow, or an arrow entry that inserts a plain line or
        // gives the single Arrow a head at its start (PowerPoint: Arrow has a triangle at its end only, Double Arrow both).
        let value: Value = serde_json::from_str(gallery_json()).expect("json");
        let lines = value["categories"][0]["shapes"].as_array().expect("lines");
        let row: Vec<(&str, &str)> = lines
            .iter()
            .map(|s| (s["id"].as_str().unwrap(), s["name"].as_str().unwrap()))
            .collect();
        assert_eq!(
            row,
            [
                ("line", "Line"),
                ("arrow", "Arrow"),
                ("doubleArrow", "Double Arrow")
            ]
        );
        assert!(lines[0].get("tailEnd").is_none() && lines[0].get("headEnd").is_none());
        let triangle = json!({ "type": "triangle", "w": "med", "len": "med" });
        assert_eq!(lines[1]["prst"], "straightConnector1");
        assert_eq!(lines[1]["tailEnd"], triangle);
        assert!(lines[1].get("headEnd").is_none());
        assert_eq!(lines[2]["prst"], "straightConnector1");
        assert_eq!(lines[2]["tailEnd"], triangle);
        assert_eq!(lines[2]["headEnd"], triangle);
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
