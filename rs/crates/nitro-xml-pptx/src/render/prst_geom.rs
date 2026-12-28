// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/pptx/render/shape-geometry-cascade.ts,
// src/core/pptx/core/geometry/shape-geometry.ts, src/core/geometry/preset-clip-paths-core.ts;
// changes listed in PROVENANCE.md.

use std::sync::Arc;

use nitro_xml_opc::drawingml::{
    canonical_preset_name, evaluate_preset_shape, PresetShapeEvaluationResult,
};

use super::context::{PaintContext, StringIntern};
use super::dom::set_style;
use crate::slide::DumpElement;

/// OOXML default `roundRect` adjustment (16667 / 50000).
const ROUND_RECT_DEFAULT_ADJ: f64 = 16667.0 / 50000.0;

/// Canonical OOXML preset name (table spelling) for `name`, or `None` if `evaluate_preset_shape`
/// has no geometry for it. Same lookup as the renderer, so the result always has geometry.
pub fn canonical_preset(name: &str) -> Option<&'static str> {
    canonical_preset_name(name)
}

const MIN_ROUND_RECT_RADIUS_PX: f64 = 0.01;

/// The paths a shape is drawn with: its preset's, or its own (`a:custGeom`). `None` for what CSS draws as a box: a
/// rectangle, a rounded rectangle, an oval, and a preset nobody knows.
pub fn shape_geometry(el: &DumpElement) -> Option<Arc<PresetShapeEvaluationResult>> {
    let name = el.shape_type.as_deref()?;
    if !el.width.is_finite() || !el.height.is_finite() || el.width.max(el.height) <= 0.0 {
        return None;
    }
    let geometry = match name.to_ascii_lowercase().as_str() {
        "custom" => el.custom_geometry.as_ref()?.evaluate(el.width, el.height),
        "rect" | "roundrect" | "ellipse" | "oval" | "line" => return None,
        _ => Arc::new(evaluate_preset_shape(
            name,
            el.width,
            el.height,
            el.shape_adjustments.as_ref(),
        )?),
    };
    (!geometry.svg_path.is_empty()).then_some(geometry)
}

/// Round the corners of node `id` as a rounded rectangle or an oval does. Nothing for any other shape.
pub fn apply_corner_radius<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    id: u32,
    el: &DumpElement,
) {
    match el
        .shape_type
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("roundrect") => {
            let radius = round_rect_radius_px(
                el.width,
                el.height,
                el.shape_adjustments
                    .as_ref()
                    .and_then(|a| a.get("adj").copied()),
            );
            if radius > MIN_ROUND_RECT_RADIUS_PX {
                set_style(ctx, id, "border-radius", &format_radius_px(radius));
            }
        }
        Some("ellipse" | "oval") => set_style(ctx, id, "border-radius", "50%"),
        _ => {}
    }
}

/// CSS `clip-path` that keeps what the shape's fill covers; `None` when nothing of the shape is filled (an open line).
/// One path is filled as Office fills it, a hole wherever it crosses itself; several are laid over each other.
pub fn fill_clip(geometry: &PresetShapeEvaluationResult) -> Option<String> {
    let mut filled = geometry
        .paths
        .iter()
        .filter(|p| p.is_filled() && !p.d.is_empty());
    let first = filled.next()?;
    Some(match filled.next() {
        None => format!("path(evenodd, '{}')", first.d),
        Some(_) => format!("path('{}')", geometry.fill_path()),
    })
}

/// SVG paths over the fill for the faces a preset draws lighter or darker (the side of a cube, the folds of a ribbon, the
/// picture on an action button); empty when it has none.
pub fn shading_markup(geometry: &PresetShapeEvaluationResult) -> String {
    let mut out = String::new();
    for path in geometry.paths.iter().filter(|p| !p.d.is_empty()) {
        let (color, opacity) = match path.fill.as_deref() {
            Some("darken") => ("#000", "0.4"),
            Some("darkenLess") => ("#000", "0.2"),
            Some("lighten") => ("#fff", "0.4"),
            Some("lightenLess") => ("#fff", "0.2"),
            _ => continue,
        };
        out.push_str(&format!(
            "<path d=\"{}\" fill=\"{color}\" fill-opacity=\"{opacity}\" fill-rule=\"evenodd\"/>",
            path.d
        ));
    }
    out
}

fn round_rect_radius_px(width: f64, height: f64, adj: Option<f64>) -> f64 {
    let normalized_adj = adj
        .map(|a| a.clamp(0.0, 50_000.0) / 50_000.0)
        .unwrap_or(ROUND_RECT_DEFAULT_ADJ);
    let short_side = width.max(1.0).min(height.max(1.0));
    short_side * 0.5 * normalized_adj
}

fn format_radius_px(v: f64) -> String {
    if (v - v.round()).abs() < 0.05 {
        format!("{}px", v.round() as i64)
    } else {
        let s = format!("{v:.2}");
        format!("{}px", s.trim_end_matches('0').trim_end_matches('.'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: roundRect menu buttons painted square when default OOXML adj radius is skipped.
    #[test]
    fn round_rect_default_radius_uses_ooxml_adj() {
        let r = round_rect_radius_px(207.0, 57.0, None);
        assert!(r > 8.0 && r < 12.0);
    }

    // Catches: a striped arrow filled as one solid polygon, its stripes gone.
    #[test]
    fn striped_arrow_clip_keeps_its_stripes() {
        let geometry =
            evaluate_preset_shape("stripedRightArrow", 330.0, 88.0, None).expect("arrow");
        let clip = fill_clip(&geometry).expect("clip");
        assert!(
            clip.matches('M').count() >= 3,
            "expected stripes, got {clip}"
        );
    }

    // Catches: an Insert > Shape preset with no evaluator geometry, so it paints as an empty path.
    #[test]
    fn every_insertable_preset_has_a_non_empty_path() {
        use crate::edit::shapes::INSERTABLE_SHAPE_PRESETS;
        for name in INSERTABLE_SHAPE_PRESETS {
            let eval = evaluate_preset_shape(name, 200.0, 120.0, None)
                .unwrap_or_else(|| panic!("no preset geometry for {name}"));
            assert!(!eval.svg_path.is_empty(), "empty path for {name}");
        }
    }

    // Catches: a cube drawn as one flat colour.
    #[test]
    fn shaded_faces_are_laid_over_the_fill() {
        let cube = evaluate_preset_shape("cube", 100.0, 100.0, None).expect("cube");
        let shading = shading_markup(&cube);
        assert!(
            shading.contains("#fff") && shading.contains("#000"),
            "{shading}"
        );
        let star = evaluate_preset_shape("star5", 100.0, 100.0, None).expect("star");
        assert_eq!(shading_markup(&star), "");
    }
}
