// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/ui/src/pptx/dom/elements/text-shape.ts; changes in PROVENANCE.md.

use super::connector_markers::build_marker_def;
use super::context::{PaintContext, StringIntern};
use super::dom::{create_child, position_box, set_attr, set_inner_markup_stub, set_style};
use super::pattern_tile::get_pattern_tile;
use super::prst_geom::{apply_corner_radius, fill_clip, shading_markup, shape_geometry};
use super::shape_autofit_resize::{queue_autofit_scroll_height, queue_text_extent_read};
use super::stroke_dash::{css_border_compound_style, svg_stroke_dasharray};
use super::text::{paint_text_body, TextBodyPaint};
use crate::slide::DumpElement;
use nitro_xml_opc::drawingml::{evaluate_preset_shape, PresetShapeEvaluationResult};

pub fn paint<I: StringIntern>(ctx: &mut PaintContext<'_, I>, el: &DumpElement, parent: u32) {
    let painted_h = el.height;
    let id = create_child(ctx, parent, "div");
    position_box(ctx, id, el.x, el.y, el.width, painted_h);
    set_attr(ctx, id, "data-pptx-element", "true");
    set_attr(ctx, id, "data-element-id", &el.id);
    set_attr(ctx, id, "data-pptx-kind", "shape");
    if let Some(name) = &el.name {
        set_attr(ctx, id, "data-pptx-name", name);
    }
    // Any other shape than a box, a rounded box or an oval is painted in layers: its fill, cut to the shape's outline, then
    // its line. Cut out itself, the element would lose half of its line, its shadow and the text that runs past it.
    let geometry = shape_geometry(el);
    let layers = match &geometry {
        Some(geometry) => paint_layers(ctx, id, el, geometry),
        None => Layers { root: id, fill: id },
    };
    paint_fill(ctx, layers.fill, el);
    if let Some(st) = &el.shape_type {
        set_attr(ctx, id, "data-shape-type", st);
    }
    if geometry.is_none() {
        apply_corner_radius(ctx, id, el);
    }
    // Upstream only paints an outline when `strokeWidth > 0`; an `a:ln` with
    // solidFill but no `@w` must not invent a 1px hairline (be4aaa).
    let stroke_width = el.stroke_width_px.unwrap_or(0.0).max(0.0);
    let wants_paint_server = matches!(
        el.stroke_fill_mode.as_deref(),
        Some("pattern") | Some("gradient")
    );
    if stroke_width > 0.0
        && (el.stroke_color.is_some() || wants_paint_server)
        && !matches!(el.stroke_fill_mode.as_deref(), Some("none"))
    {
        let color = el.stroke_color.as_deref().unwrap_or("#000000");
        // CSS border cannot express pattern/gradient lines — always SVG overlay
        // (matches upstream `stroke-outline.ts`).
        if geometry.is_none()
            && !wants_paint_server
            && stroke_uses_css_border(el.stroke_line_align.as_deref())
        {
            let style = css_border_compound_style(
                el.stroke_compound_line.as_deref(),
                el.stroke_dash.as_deref(),
            );
            set_style(
                ctx,
                id,
                "border",
                &format!("{}px {} {color}", format_px(stroke_width), style),
            );
        } else {
            paint_centered_stroke_overlay(
                ctx,
                layers.root,
                el,
                geometry.as_deref(),
                color,
                stroke_width,
            );
        }
    }
    // A box casts its shadow itself; `paint_layers` gives any other shape one of its own outline.
    let cast = el.box_shadow.as_deref().filter(|_| geometry.is_none());
    if let Some(shadow) = compose_box_shadow(el.material_box_shadow.as_deref(), cast) {
        set_style(ctx, layers.fill, "box-shadow", &shadow);
    }
    if let Some(filter) = el.effect_filter.as_deref() {
        set_style(ctx, id, "filter", filter);
    }
    if let Some(rot) = el.rotation {
        if rot.abs() > 0.01 {
            set_style(ctx, id, "transform", &format!("rotate({}deg)", rot));
        }
    }
    // Apply 3D camera transform if present with explicit rotation override
    if el.scene_3d_camera_rot_x.is_some()
        || el.scene_3d_camera_rot_y.is_some()
        || el.scene_3d_camera_rot_z.is_some()
    {
        let matrix3d = build_3d_camera_transform(el);
        if let Some(transform) = matrix3d {
            set_style(ctx, id, "transform", &transform);
            set_style(ctx, id, "transform-origin", "0 0");
        }
    }
    let text = el.text.as_deref().unwrap_or("");
    if !text.trim().is_empty() {
        let editing = ctx
            .is_text_edited(&el.id)
            .then(|| super::text::paragraphs_while_edited(el))
            .flatten();
        let mut body_paint = TextBodyPaint::from_element(el);
        if let Some(paragraphs) = editing.as_deref() {
            body_paint.paragraphs = Some(paragraphs);
        }
        // The text rectangle turns with the drawing; the text stays readable, but a shape flipped top to bottom has it
        // upside down, as in PowerPoint.
        if el.flip_horizontal != el.flip_vertical {
            let pad = &mut body_paint.geom_rect_padding;
            std::mem::swap(&mut pad.left, &mut pad.right);
        }
        ctx.text_takes_clicks = geometry.is_some();
        let block = paint_text_body(ctx, id, text, body_paint);
        ctx.text_takes_clicks = false;
        if geometry.is_some() {
            // The layers are positioned, which would lay them over text that is not.
            set_style(ctx, block, "position", "relative");
        }
        if el.flip_vertical {
            set_style(ctx, block, "transform", "rotate(180deg)");
        }
        queue_autofit_scroll_height(ctx, el, block, painted_h);
        queue_text_extent_read(ctx, el, id);
    }
    ctx.view_ir
        .push_painted(if el.type_ == "text" { "text" } else { "shape" }, el, None);
}

/// Where the parts of a shape go: `root` holds its line, `fill` is what its fill colours.
struct Layers {
    root: u32,
    fill: u32,
}

fn full_size_child<I: StringIntern>(ctx: &mut PaintContext<'_, I>, parent: u32) -> u32 {
    let id = create_child(ctx, parent, "div");
    set_style(ctx, id, "position", "absolute");
    set_style(ctx, id, "inset", "0");
    id
}

fn paint_layers<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    id: u32,
    el: &DumpElement,
    geometry: &PresetShapeEvaluationResult,
) -> Layers {
    // Clicks land on what is painted, not on the empty corners of the frame.
    set_style(ctx, id, "pointer-events", "none");
    let root = if el.box_shadow.is_some() || el.flip_horizontal || el.flip_vertical {
        let root = full_size_child(ctx, id);
        if let Some(shadow) = el.box_shadow.as_deref() {
            set_style(ctx, root, "filter", &format!("drop-shadow({shadow})"));
        }
        let scale = |flip: bool| if flip { "-1" } else { "1" };
        if el.flip_horizontal || el.flip_vertical {
            let (x, y) = (scale(el.flip_horizontal), scale(el.flip_vertical));
            set_style(ctx, root, "transform", &format!("scale({x},{y})"));
        }
        root
    } else {
        id
    };
    let fill = full_size_child(ctx, root);
    if let Some(clip) = fill_clip(geometry) {
        set_style(ctx, fill, "pointer-events", "auto");
        set_style(ctx, fill, "clip-path", &clip);
        let shading = shading_markup(geometry);
        if !shading.is_empty() && el.fill_mode.as_deref() != Some("none") {
            let markup = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" aria-hidden=\"true\" style=\"{STROKE_OUTLINE_SVG_STYLE}\">{shading}</svg>"
            );
            set_inner_markup_stub(ctx, fill, &markup);
        }
    }
    Layers { root, fill }
}

fn paint_fill<I: StringIntern>(ctx: &mut PaintContext<'_, I>, id: u32, el: &DumpElement) {
    if let Some(src) = el.image_src.as_deref() {
        set_style(ctx, id, "background-image", &format!("url({src})"));
        set_style(ctx, id, "background-size", "100% 100%");
        set_style(ctx, id, "background-repeat", "no-repeat");
    } else {
        let fill_bg = match el.fill_mode.as_deref() {
            Some("none") => None,
            Some("gradient") => el.fill_gradient.clone(),
            _ => None,
        };
        if let Some(bg) =
            compose_background_image(el.material_overlay.as_deref(), fill_bg.as_deref())
        {
            set_style(ctx, id, "background-image", &bg);
        }
        if fill_bg.is_none() {
            if let Some(color) = &el.fill_color {
                if !matches!(el.fill_mode.as_deref(), Some("none")) {
                    set_style(ctx, id, "background-color", color);
                }
            }
        }
    }
}

/// Material inset shadows first, then outer/drop shadows (matches upstream layering).
fn compose_box_shadow(material: Option<&str>, outer: Option<&str>) -> Option<String> {
    match (material, outer) {
        (Some(m), Some(o)) => Some(format!("{m}, {o}")),
        (Some(m), None) => Some(m.to_owned()),
        (None, Some(o)) => Some(o.to_owned()),
        (None, None) => None,
    }
}

/// Material gradient on top of fill gradient (TS `visual-3d-materials` order).
fn compose_background_image(overlay: Option<&str>, fill: Option<&str>) -> Option<String> {
    match (overlay, fill) {
        (Some(o), Some(f)) => Some(format!("{o}, {f}")),
        (Some(o), None) => Some(o.to_owned()),
        (None, Some(f)) => Some(f.to_owned()),
        (None, None) => None,
    }
}

fn format_px(v: f64) -> String {
    if !v.is_finite() {
        return "0".to_owned();
    }
    let rounded = v.round();
    if (v - rounded).abs() < 1e-6 {
        format!("{}", rounded as i64)
    } else {
        // Full float string so stroke/font lengths match upstream/Chromium (#27).
        format!("{}", v)
    }
}

/// CSS `border-box` borders match PowerPoint only when `a:ln/@algn="in"`.
fn stroke_uses_css_border(align: Option<&str>) -> bool {
    align == Some("in")
}

const STROKE_OUTLINE_SVG_STYLE: &str =
    "position:absolute;inset:0;width:100%;height:100%;min-width:1px;min-height:1px;overflow:visible;pointer-events:none";

pub(super) fn paint_centered_stroke_overlay<I: StringIntern>(
    ctx: &mut PaintContext<'_, I>,
    parent: u32,
    el: &DumpElement,
    geometry: Option<&PresetShapeEvaluationResult>,
    color: &str,
    stroke_width: f64,
) {
    let (width, height) = match geometry {
        // A freeform can be a flat line: the viewBox needs both sides all the same.
        Some(_) => (el.width.max(1.0), el.height.max(1.0)),
        None => (el.width, el.height),
    };
    if width < 1.0 || height < 1.0 {
        return;
    }
    let w = format_px(width);
    let h = format_px(height);
    let d = match geometry {
        Some(geometry) => geometry.stroke_path(),
        // A rounded rectangle or an oval follows its preset's outline too.
        None => el
            .shape_type
            .as_deref()
            .filter(|name| !name.eq_ignore_ascii_case("rect"))
            .and_then(|name| {
                evaluate_preset_shape(name, width, height, el.shape_adjustments.as_ref())
            })
            .map(|outline| outline.svg_path)
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| format!("M 0 0 L {w} 0 L {w} {h} L 0 {h} Z")),
    };
    if d.is_empty() {
        return;
    }

    // Compound line support: get offsets and widths for each strand
    let offsets = super::compound_line::get_compound_line_offsets(
        el.stroke_compound_line.as_deref(),
        stroke_width,
    );
    let widths = super::compound_line::get_compound_line_widths(
        el.stroke_compound_line.as_deref(),
        stroke_width,
    );

    let dash_attr = svg_stroke_dasharray(el.stroke_dash.as_deref(), stroke_width)
        .map(|da| format!(" stroke-dasharray=\"{da}\""))
        .unwrap_or_default();
    let paint_id = svg_paint_id(&el.id);
    let (mut defs, stroke_attr) = stroke_paint_server(el, color, &paint_id);
    // Arrowheads go on the ends of an open line, such as an arc or a drawn curve.
    let mut line_attrs = String::new();
    if geometry.is_some() {
        line_attrs.push_str(" pointer-events=\"stroke\"");
        if d.matches('M').count() == 1 && !d.contains('Z') {
            for (end, arrow) in [
                ("start", &el.connector_start_arrow),
                ("end", &el.connector_end_arrow),
            ] {
                if let Some(kind) = arrow {
                    let marker = format!("{paint_id}-{end}");
                    defs.push_str(&build_marker_def(&marker, kind, color));
                    line_attrs.push_str(&format!(" marker-{end}=\"url(#{marker})\""));
                }
            }
        }
    }
    let defs_block = if defs.is_empty() {
        String::new()
    } else {
        format!("<defs>{defs}</defs>")
    };

    // Emit one <path> per compound strand
    let mut paths = String::new();
    for (i, (&offset, &width)) in offsets.iter().zip(widths.iter()).enumerate() {
        let sw = format_px(width);
        let transform = if offset.abs() > 0.01 {
            format!(" style=\"transform: translate(0, {offset}px)\"")
        } else {
            String::new()
        };
        let dash_for_strand = if i > 0 && !dash_attr.is_empty() {
            // Only apply dasharray to first strand to avoid double-dashing compound lines
            String::new()
        } else {
            dash_attr.clone()
        };
        paths.push_str(&format!(
            "<path d=\"{d}\" fill=\"none\" stroke=\"{stroke}\" stroke-width=\"{sw}\"{dash}{line_attrs}{transform}/>",
            d = d,
            stroke = stroke_attr,
            sw = sw,
            dash = dash_for_strand,
            transform = transform,
        ));
    }

    let svg = format!(
        concat!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" class=\"pptx-vanilla-gradient-outline\" ",
            "aria-hidden=\"true\" viewBox=\"0 0 {w} {h}\" preserveAspectRatio=\"none\" ",
            "style=\"{style}\">{defs_block}{paths}</svg>"
        ),
        w = w,
        h = h,
        style = STROKE_OUTLINE_SVG_STYLE,
        defs_block = defs_block,
        paths = paths,
    );
    let overlay = create_child(ctx, parent, "div");
    set_attr(ctx, overlay, "aria-hidden", "true");
    set_style(ctx, overlay, "position", "absolute");
    set_style(ctx, overlay, "inset", "0");
    set_style(ctx, overlay, "width", "100%");
    set_style(ctx, overlay, "height", "100%");
    set_style(ctx, overlay, "min-width", "1px");
    set_style(ctx, overlay, "min-height", "1px");
    set_style(ctx, overlay, "overflow", "visible");
    set_style(ctx, overlay, "pointer-events", "none");
    set_inner_markup_stub(ctx, overlay, &svg);
}

fn svg_paint_id(element_id: &str) -> String {
    let seed: String = element_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("pptx-strokepat-{seed}")
}

/// `(defs_inner_markup, stroke_attribute_value)`.
fn stroke_paint_server(el: &DumpElement, color: &str, paint_id: &str) -> (String, String) {
    match el.stroke_fill_mode.as_deref() {
        Some("pattern") => {
            let preset = el.stroke_pattern_preset.as_deref().unwrap_or("");
            let bg = el.stroke_pattern_bg.as_deref().unwrap_or("#FFFFFF");
            if let Some(tile) = get_pattern_tile(preset, color, bg) {
                let markup = format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}">{}</svg>"#,
                    tile.w, tile.h, tile.inner
                );
                // Keep URI encoding minimal and stable (TS uses encodeURIComponent).
                let href = format!("data:image/svg+xml,{}", urlencoding_minimal(&markup));
                let defs = format!(
                    r#"<pattern id="{paint_id}" patternUnits="userSpaceOnUse" width="{tw}" height="{th}"><image href="{href}" width="{tw}" height="{th}"/></pattern>"#,
                    tw = tile.w,
                    th = tile.h,
                );
                return (defs, format!("url(#{paint_id})"));
            }
            (String::new(), color.to_owned())
        }
        Some("gradient") => {
            if let Some(stops) = el.stroke_gradient_stops.as_ref().filter(|s| s.len() >= 2) {
                let angle = el.stroke_gradient_angle.unwrap_or(0.0);
                let (x1, y1, x2, y2) = linear_gradient_endpoints(angle);
                let mut stop_markup = String::new();
                for (pos, stop_color) in stops {
                    let offset = (*pos / 100.0).clamp(0.0, 1.0);
                    stop_markup.push_str(&format!(
                        r#"<stop offset="{offset}" stop-color="{stop_color}"/>"#
                    ));
                }
                let defs = format!(
                    r#"<linearGradient id="{paint_id}" gradientUnits="objectBoundingBox" x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}">{stop_markup}</linearGradient>"#
                );
                return (defs, format!("url(#{paint_id})"));
            }
            (String::new(), color.to_owned())
        }
        _ => (String::new(), color.to_owned()),
    }
}

/// OOXML `a:lin/@ang` → objectBoundingBox endpoints (upstream `linearEndpoints`).
fn linear_gradient_endpoints(angle_degrees: f64) -> (f64, f64, f64, f64) {
    let radians = angle_degrees.to_radians();
    let dx = radians.cos();
    let dy = radians.sin();
    let span = (dx.abs() + dy.abs()) / 2.0;
    let round4 = |v: f64| (v * 10000.0).round() / 10000.0;
    (
        round4(0.5 - dx * span),
        round4(0.5 - dy * span),
        round4(0.5 + dx * span),
        round4(0.5 + dy * span),
    )
}

fn urlencoding_minimal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Build a matrix3d transform string for 3D camera with explicit rotation override.
fn build_3d_camera_transform(el: &DumpElement) -> Option<String> {
    use crate::visual_3d_camera_homography::homography_to_matrix3d;
    use crate::visual_3d_camera_parametric::{
        compute_parametric_camera_homography, sixty_thousandths_deg_to_rad, ParametricCameraParams,
    };

    // Only apply if we have explicit rotation overrides
    if el.scene_3d_camera_rot_x.is_none()
        && el.scene_3d_camera_rot_y.is_none()
        && el.scene_3d_camera_rot_z.is_none()
    {
        return None;
    }

    let lat_rad = sixty_thousandths_deg_to_rad(el.scene_3d_camera_rot_x);
    let lon_rad = sixty_thousandths_deg_to_rad(el.scene_3d_camera_rot_y);
    let rev_rad = sixty_thousandths_deg_to_rad(el.scene_3d_camera_rot_z);

    let params = ParametricCameraParams {
        lat_rad,
        lon_rad,
        rev_rad,
        fov_rad: 0.0, // Not used in orthographic parametric model
    };

    let h_unit = compute_parametric_camera_homography(params);
    let matrix3d = homography_to_matrix3d(&h_unit, el.width, el.height);
    Some(matrix3d)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;

    use nitro_xml_render::measure::{LayoutReadBatch, MeasureBatch, OutlineBatch};
    use nitro_xml_render::CommandBuffer;

    use super::super::context::{PaintContext, StringIntern};
    use super::super::view_ir::ViewIrCollector;
    use crate::slide::DumpElement;

    struct Intern(Vec<String>);

    impl StringIntern for Intern {
        fn intern(&mut self, s: &str) -> u32 {
            if let Some(i) = self.0.iter().position(|existing| existing == s) {
                return i as u32;
            }
            self.0.push(s.to_owned());
            (self.0.len() - 1) as u32
        }
    }

    fn shape_el(stroke_line_align: Option<String>) -> DumpElement {
        DumpElement {
            type_: "shape".to_owned(),
            id: "shp-1".to_owned(),
            shape_id: None,
            name: None,
            alt_text: None,
            alt_decorative: false,
            hidden: false,
            shape_link: None,
            picture_adjust: None,
            placeholder_type: None,
            placeholder_sz: None,
            placeholder_idx: None,
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 50.0,
            x_emu: None,
            y_emu: None,
            width_emu: None,
            height_emu: None,
            rotation: None,
            flip_horizontal: false,
            flip_vertical: false,
            inherited_transform: None,
            text: None,
            shape_type: None,
            table_row_count: None,
            table_data: None,
            children: None,
            fill_color: Some("#ffffff".to_owned()),
            fill_gradient: None,
            fill_mode: Some("solid".to_owned()),
            stroke_color: Some("#4472C4".to_owned()),
            stroke_width_px: Some(2.0),
            stroke_line_align,
            stroke_compound_line: None,
            stroke_dash: None,
            stroke_fill_mode: None,
            stroke_pattern_preset: None,
            stroke_pattern_bg: None,
            stroke_gradient_angle: None,
            stroke_gradient_stops: None,
            connector_start_arrow: None,
            connector_end_arrow: None,
            text_color: None,
            font_size_px: None,
            font_family: None,
            font_bold: false,
            font_italic: false,
            text_stroke_width_px: None,
            text_stroke_color: None,
            text_body_layout: None,
            text_paint_paragraphs: None,
            text_paint_edit_tail: None,
            inherited_level_bullets: Vec::new(),
            inherited_level_bullet_info: Vec::new(),
            inherited_level_text: Vec::new(),
            presentation_kinsoku: false,
            compat_line_spacing: false,
            auto_fit_mode: None,
            norm_fit: None,
            text_warp_preset: None,
            text_warp_adj: None,
            text_warp_adj2: None,
            editor_text: None,
            sp_effects: Default::default(),
            glue: [None, None],
            chart_r_id: None,
            chart_xml: None,
            chart_part_path: None,
            chart_image_urls: None,
            chart_minor_font: None,
            chart_user_shapes_xml: None,
            smartart_dm_r_id: None,
            smartart_lo_r_id: None,
            smartart_qs_r_id: None,
            smartart_cs_r_id: None,
            smartart_drawing_path: None,
            smartart_drawing_xml: None,
            smartart_data_xml: None,
            smartart_qs_xml: None,
            image_rel_id: None,
            image_rel_owner: None,
            ole_spid: None,
            ole_prog_id: None,
            ole_name: None,
            ole_cls_id: None,
            is_media: false,
            equation: None,
            media_rel_id: None,
            media_src: None,
            media_type: None,
            image_src: None,
            image_fit: None,
            image_tile: None,
            seq: 0,
            box_shadow: None,
            material_box_shadow: None,
            material_overlay: None,
            text_shadow: None,
            effect_filter: None,
            scene_3d_camera_preset: None,
            scene_3d_camera_rot_x: None,
            scene_3d_camera_rot_y: None,
            scene_3d_camera_rot_z: None,
            ink_data: None,
            content_part_ink_rel_id: None,
            custom_geometry: None,
            fill_image_rot_with_shape: None,
            empty_placeholder: false,
            custom_prompt: None,
            shape_adjustments: None,
            lock_aspect: None,
        }
    }

    /// Every string painting `el` writes (attribute values, styles, markup), for tests outside this file.
    pub(crate) fn painted_strings(el: &DumpElement) -> Vec<String> {
        paint_shape(el).0
    }

    fn paint_shape(el: &DumpElement) -> Intern {
        let mut buffer = CommandBuffer::new();
        let mut intern = Intern(Vec::new());
        let mut layout_reads = LayoutReadBatch::default();
        let mut view_ir = ViewIrCollector::default();
        let scheme = BTreeMap::new();
        let mut sp_autofit = crate::render::SpAutofitPaintState::default();
        let slide_autofit = sp_autofit.slide_mut(0);
        let mut measure = MeasureBatch::default();
        let mut outlines = OutlineBatch::default();
        let mut ctx = PaintContext::new(
            &mut buffer,
            &mut intern,
            &mut measure,
            &mut outlines,
            &mut layout_reads,
            &mut view_ir,
            1.0,
            960.0,
            540.0,
            &scheme,
            0,
            crate::render::FieldSubstitutionContext::default(),
            slide_autofit,
        );
        // Through the dispatcher, so a line preset reaches the line painter as it does on a real slide.
        super::super::dispatch::paint_element(&mut ctx, el, 1);
        intern
    }

    fn line_el(prst: &str, w: f64, h: f64, flip_h: bool, flip_v: bool) -> DumpElement {
        let mut el = shape_el(None);
        el.shape_type = Some(prst.to_owned());
        // A solid fill that a box painter would show, in a colour nothing else on the element uses.
        el.fill_color = Some("#FF00FF".to_owned());
        (el.width, el.height) = (w, h);
        el.flip_horizontal = flip_h;
        el.flip_vertical = flip_v;
        el
    }

    #[test]
    fn catches_line_painting_as_a_filled_box_or_on_the_wrong_diagonal() {
        // Catches: prst="line" painted as a filled rectangle (#1246), a flipH/flipV line drawn on the unflipped
        // diagonal, and a zero-height (horizontal) line dropped because its frame has no area.
        for (prst, fh, fv, w, h, want) in [
            (
                "line",
                false,
                false,
                200.0,
                120.0,
                "x1=\"0\" y1=\"0\" x2=\"200\" y2=\"120\"",
            ),
            (
                "line",
                true,
                false,
                200.0,
                120.0,
                "x1=\"200\" y1=\"0\" x2=\"0\" y2=\"120\"",
            ),
            (
                "line",
                false,
                true,
                200.0,
                120.0,
                "x1=\"0\" y1=\"120\" x2=\"200\" y2=\"0\"",
            ),
            (
                "line",
                true,
                true,
                200.0,
                120.0,
                "x1=\"200\" y1=\"120\" x2=\"0\" y2=\"0\"",
            ),
            (
                "line",
                false,
                false,
                200.0,
                0.0,
                "x1=\"0\" y1=\"0\" x2=\"200\" y2=\"0\"",
            ),
            (
                "line",
                false,
                false,
                0.0,
                90.0,
                "x1=\"0\" y1=\"0\" x2=\"0\" y2=\"90\"",
            ),
            (
                "straightConnector1",
                false,
                false,
                200.0,
                120.0,
                "x1=\"0\" y1=\"0\" x2=\"200\" y2=\"120\"",
            ),
        ] {
            let intern = paint_shape(&line_el(prst, w, h, fh, fv));
            let joined = intern.0.join("\n");
            assert!(
                joined.contains(&format!("<line {want}")) && joined.contains("stroke=\"#4472C4\""),
                "{prst} flip {fh}/{fv} {w}x{h}: no stroked line {want} in {joined}"
            );
            assert!(
                !intern.0.iter().any(|s| s.contains("#FF00FF")),
                "{prst} {w}x{h} painted its fill: {:?}",
                intern.0
            );
        }
    }

    #[test]
    fn catches_a_straight_horizontal_or_vertical_line_with_a_shadow_painting_nothing() {
        // Catches: the shadow filter's region given in percent of the line's box, which has no height for a horizontal line
        // and no width for a vertical one, so the browser draws neither the shadow nor the line.
        for (w, h) in [(200.0, 0.0), (0.0, 90.0), (200.0, 120.0)] {
            let mut el = line_el("line", w, h, false, false);
            el.box_shadow = Some("0px 2px 4px rgba(0, 0, 0, 0.38)".to_owned());
            el.stroke_width_px = Some(2.0);
            let joined = paint_shape(&el).0.join("\n");
            let filter = &joined[joined.find("<filter").expect("filter")..];
            let filter = &filter[..filter.find('>').expect("tag")];
            assert!(
                filter.contains("filterUnits=\"userSpaceOnUse\"") && !filter.contains('%'),
                "{filter}"
            );
            let number = |name: &str| -> f64 {
                let at = filter.find(&format!(" {name}=\"")).expect(name) + name.len() + 3;
                let rest = &filter[at..];
                rest[..rest.find('"').expect("quote")]
                    .parse()
                    .expect("number")
            };
            // The stroke, and its shadow 2 px lower and blurred over 4 px, fit on both sides of the line.
            assert!(number("x") <= -6.0 && number("y") <= -6.0, "{filter}");
            assert!(number("x") + number("width") >= w + 9.0, "{filter}");
            assert!(number("y") + number("height") >= h + 9.0, "{filter}");
        }
    }

    #[test]
    fn catches_line_ends_dropped_from_a_line_shape() {
        // Catches: head/tail ends on a prst="line" shape ignored, so an inserted arrow paints as a bare line.
        let mut el = line_el("line", 200.0, 0.0, false, false);
        el.connector_start_arrow = Some("diamond".to_owned());
        el.connector_end_arrow = Some("stealth".to_owned());
        let joined = paint_shape(&el).0.join("\n");
        assert!(
            joined.contains("marker-start=\"url(#shp-1-start)\"")
                && joined.contains("marker-end=\"url(#shp-1-end)\"")
                && joined.contains("<marker id=\"shp-1-start\"")
                && joined.contains("<marker id=\"shp-1-end\""),
            "{joined}"
        );
    }

    #[test]
    fn centered_stroke_uses_svg_overlay_not_css_border() {
        // Catches: default/centred `a:ln/@algn` still paints inset CSS `border` instead of SVG stroke overlay.
        let intern = paint_shape(&shape_el(None));
        assert!(
            !intern.0.iter().any(|s| s == "2px solid #4472C4"),
            "must not use CSS border for centred stroke, got {:?}",
            intern.0
        );
        assert!(
            intern
                .0
                .iter()
                .any(|s| s.contains("pptx-vanilla-gradient-outline")
                    && s.contains("stroke=\"#4472C4\"")),
            "expected SVG stroke overlay, got {:?}",
            intern.0
        );
    }

    #[test]
    fn inset_stroke_keeps_css_border() {
        let intern = paint_shape(&shape_el(Some("in".to_owned())));
        assert!(
            intern.0.iter().any(|s| s == "2px solid #4472C4"),
            "inset stroke should use CSS border, got {:?}",
            intern.0
        );
        assert!(
            !intern
                .0
                .iter()
                .any(|s| s.contains("pptx-vanilla-gradient-outline")),
            "inset stroke must not emit SVG overlay, got {:?}",
            intern.0
        );
    }

    #[test]
    fn catches_dash_preset_painting_a_solid_stroke() {
        // Catches: a:prstDash val="dash" drawn as a solid SVG stroke or a solid CSS border.
        let mut el = shape_el(None);
        el.stroke_dash = Some("dash".to_owned());
        let intern = paint_shape(&el);
        assert!(
            intern
                .0
                .iter()
                .any(|s| s.contains("stroke-dasharray=\"8 4\"")),
            "centred dash must set stroke-dasharray, got {:?}",
            intern.0
        );
        el.stroke_line_align = Some("in".to_owned());
        let inset = paint_shape(&el);
        assert!(
            inset.0.iter().any(|s| s == "2px dashed #4472C4"),
            "inset dash must use a dashed CSS border, got {:?}",
            inset.0
        );
    }

    #[test]
    fn catches_pattern_stroke_overlay_uses_svg_pattern_paint_server() {
        // Catches: a:ln/a:pattFill flattened to solid strokeColor so hatching disappears.
        let mut el = shape_el(None);
        el.id = "pattern-dkDnDiag".to_owned();
        el.shape_type = Some("rect".to_owned());
        el.stroke_fill_mode = Some("pattern".to_owned());
        el.stroke_pattern_preset = Some("dkDnDiag".to_owned());
        el.stroke_pattern_bg = Some("#FFF2CC".to_owned());
        el.stroke_color = Some("#1F4E79".to_owned());
        el.stroke_width_px = Some(8.0);
        let intern = paint_shape(&el);
        let joined = intern.0.join("\n");
        assert!(
            joined.contains("<pattern") && joined.contains("url(#pptx-strokepat-"),
            "expected SVG pattern paint server, got {joined}"
        );
        assert!(
            joined.contains("#FFF2CC") || joined.contains("%23FFF2CC"),
            "pattern bg must appear in tile/data URI, got {joined}"
        );
    }

    #[test]
    fn catches_gradient_stroke_overlay_uses_svg_linear_gradient() {
        // Catches: a:ln/a:gradFill flattened to first-stop solid so two-tone outlines disappear.
        let mut el = shape_el(None);
        el.id = "gradient-outline".to_owned();
        el.shape_type = Some("rect".to_owned());
        el.stroke_fill_mode = Some("gradient".to_owned());
        el.stroke_gradient_angle = Some(0.0);
        el.stroke_gradient_stops = Some(vec![
            (0.0, "#FF0000".to_owned()),
            (100.0, "#0000FF".to_owned()),
        ]);
        el.stroke_color = Some("#FF0000".to_owned());
        el.stroke_width_px = Some(8.0);
        let intern = paint_shape(&el);
        let joined = intern.0.join("\n");
        assert!(
            joined.contains("<linearGradient") && joined.contains("#0000FF"),
            "expected SVG linearGradient with both stops, got {joined}"
        );
    }
}
